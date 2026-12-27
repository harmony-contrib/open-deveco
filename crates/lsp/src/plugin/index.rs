//! Disk-backed language inputs are selected by the IDE's project manifest.
//! No plugin-provided path is traversed, and no guest runs under an index lock.
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::Read;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

use open_deveco_core::{CoreError, CoreResult, LanguageId, WorkspaceSymbol, plugin::Catalog};

use super::{LspManager, inactive};
use crate::registry::{Method, Source};

const MAX_FILE: usize = 512 * 1024;
const MAX_INDEX_BYTES: usize = 16 * 1024 * 1024;
const MAX_INDEX_FILES: usize = 1024;
const MAX_INDEX_SYMBOLS: usize = 32768;

#[derive(Default)]
pub(super) struct FileIndex {
    pub(super) revision: i64,
    pub(super) generation: u64,
    pub(super) files: Arc<BTreeSet<PathBuf>>,
    pub(super) ready: bool,
    pub(super) entries: BTreeMap<PathBuf, Arc<Entry>>,
}

pub(super) struct Entry {
    text: String,
    pub(super) symbols: Vec<WorkspaceSymbol>,
}

pub(super) fn eligible(root: &Path, path: &Path, catalog: &Catalog) -> bool {
    let Ok(rel) = path.strip_prefix(root) else {
        return false;
    };
    rel.components().all(|component| {
        let Component::Normal(name) = component else {
            return false;
        };
        let name = name.to_string_lossy();
        !name.starts_with('.')
            && !matches!(
                name.as_ref(),
                "node_modules" | "oh_modules" | "target" | "build"
            )
    }) && (catalog
        .providers_for_path(path)
        .into_iter()
        .any(|l| l.workspace && l.index_workspace)
        || LanguageId::from_path(path, catalog) == LanguageId::Plugin
            && catalog
                .language_for_path(path)
                .is_some_and(|l| l.workspace && l.index_workspace))
}

fn regular(root: &Path, path: &Path) -> bool {
    let Ok(rel) = path.strip_prefix(root) else {
        return false;
    };
    let mut current = root.to_path_buf();
    for part in rel.components() {
        let Component::Normal(name) = part else {
            return false;
        };
        current.push(name);
        if !fs::symlink_metadata(&current).is_ok_and(|m| !m.is_symlink()) {
            return false;
        }
    }
    path.is_file()
        && root
            .canonicalize()
            .is_ok_and(|root| path.canonicalize().is_ok_and(|p| p.starts_with(root)))
}

pub(super) fn read(root: &Path, path: &Path) -> CoreResult<Option<String>> {
    if !regular(root, path) {
        return Ok(None);
    }
    let file = fs::File::open(path).map_err(|e| CoreError::InvalidInput(e.to_string()))?;
    let mut bytes = Vec::new();
    file.take((MAX_FILE + 1) as u64)
        .read_to_end(&mut bytes)
        .map_err(|e| CoreError::InvalidInput(e.to_string()))?;
    if bytes.len() > MAX_FILE {
        return Err(CoreError::InvalidInput(
            "plugin index file exceeds size limit".into(),
        ));
    }
    if !regular(root, path) || bytes.contains(&0) {
        return Ok(None);
    }
    Ok(String::from_utf8(bytes).ok())
}

impl LspManager {
    pub(crate) fn clear_disk_index(&self) {
        *self.plugins.disk.write().unwrap_or_else(|e| e.into_inner()) = FileIndex {
            revision: self.next_document_revision(),
            ..Default::default()
        };
    }

    pub(crate) fn replace_workspace_files(&self, root: &Path, paths: Vec<PathBuf>) {
        let Some(service) = &self.plugins.service else {
            return;
        };
        if self
            .workspace_root
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .as_deref()
            != Some(root)
        {
            return;
        }
        let catalog = service.catalog();
        self.set_stub_workspace_files(root, &paths);
        let files = paths
            .into_iter()
            .filter(|p| eligible(root, p, &catalog))
            .collect();
        let mut disk = self.plugins.disk.write().unwrap_or_else(|e| e.into_inner());
        disk.ready = false;
        disk.files = Arc::new(files);
        disk.revision = self.next_document_revision();
        if disk.generation != catalog.generation {
            disk.entries.clear();
        }
        disk.generation = catalog.generation;
    }

    pub(crate) fn index_plugin_files(
        &self,
        task: &open_deveco_core::TaskContext,
    ) -> CoreResult<usize> {
        task.check()?;
        let Some(service) = &self.plugins.service else {
            return Ok(0);
        };
        let registry = self.registry();
        let catalog = &registry.catalog;
        let (files, revision) = {
            let disk = self.plugins.disk.read().unwrap_or_else(|e| e.into_inner());
            if disk.files.is_empty() || disk.generation != catalog.generation {
                return Ok(0);
            }
            (disk.files.clone(), disk.revision)
        };
        let root = self
            .workspace_root
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
            .ok_or_else(inactive)?;
        let mut entries = BTreeMap::new();
        let mut total = 0;
        let mut bytes = 0;
        for (position, path) in files.iter().enumerate() {
            task.report(position, files.len())?;
            let kind = LanguageId::from_path(path, catalog);
            let providers = registry
                .chain(path, kind, Method::DocumentSymbol)
                .into_iter()
                .filter_map(|binding| {
                    let Source::Extension(index) = binding.source else {
                        return None;
                    };
                    let language = &catalog.languages[index];
                    // Authorize each reader independently. An opted-in provider
                    // cannot enable disk reads for other providers on this file.
                    (language.workspace
                        && language.index_workspace
                        && (!language.queries.outline.is_empty()
                            || language.providers.iter().any(|p| p == "documentSymbol")))
                    .then_some((index, binding.exclusive))
                })
                .collect::<Vec<_>>();
            if providers.is_empty() || !eligible(&root, path, catalog) {
                continue;
            }
            if service.catalog().generation != catalog.generation {
                return Err(inactive());
            }
            let cached = {
                let disk = self.plugins.disk.read().unwrap_or_else(|e| e.into_inner());
                if disk.revision != revision {
                    return Err(inactive());
                }
                disk.entries.get(path).cloned()
            };
            let text = match read(&root, path) {
                Ok(Some(text)) => text,
                Ok(None) => continue,
                Err(e) => {
                    log::warn!("Plugin index skipped {}: {e}", path.display());
                    continue;
                }
            };
            bytes += text.len();
            if bytes > MAX_INDEX_BYTES
                || entries.len() >= MAX_INDEX_FILES
                || total >= MAX_INDEX_SYMBOLS
            {
                log::warn!("Plugin symbol index reached capacity");
                break;
            }
            let entry = if let Some(cached) = cached.filter(|c| c.text == text) {
                cached
            } else {
                let mut symbols = Vec::new();
                for (index, exclusive) in providers {
                    task.check()?;
                    let doc = self.provider_document(path, &text, catalog.clone(), index)?;
                    match doc.read_symbols() {
                        Ok(result) if !result.index.is_empty() => {
                            symbols.extend(result.index);
                            if exclusive || symbols.len() >= MAX_INDEX_SYMBOLS - total {
                                break;
                            }
                        }
                        Ok(_) => {}
                        Err(err) => log::warn!("Plugin symbol index {}: {err}", path.display()),
                    }
                }
                if service.catalog().generation != catalog.generation {
                    return Err(inactive());
                }
                symbols.truncate(MAX_INDEX_SYMBOLS - total);
                Arc::new(Entry { text, symbols })
            };
            total += entry.symbols.len();
            entries.insert(path.clone(), entry);
        }
        let mut disk = self.plugins.disk.write().unwrap_or_else(|e| e.into_inner());
        if disk.revision != revision {
            return Err(inactive());
        }
        task.check()?;
        disk.entries = entries;
        disk.ready = true;
        Ok(total)
    }
}
