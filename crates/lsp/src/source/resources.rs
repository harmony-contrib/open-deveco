//! Resolve an element key in the declaring module, not by filename or by
//! global string equality. One declaration may be split across qualifiers.
mod syntax;
#[cfg(test)]
mod tests;

use super::invalid;
use crate::{
    LspManager,
    text::{offset_at, range_of},
};
use open_deveco_core::{CoreResult, FileEdit, LocationLink, TextEdit, TextPosition, WorkspaceEdit};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};
use syntax::{Key, Scope};

fn project_source(root: &Path, sdk: Option<&Path>, path: &Path) -> bool {
    if sdk.is_some_and(|sdk| path.starts_with(sdk)) {
        return false;
    }
    path.strip_prefix(root).is_ok_and(|rel| {
        rel.iter().all(|p| {
            !matches!(
                p.to_str(),
                Some(
                    ".." | ".git"
                        | ".idea"
                        | ".hvigor"
                        | ".cxx"
                        | ".preview"
                        | ".cache"
                        | "build"
                        | "oh_modules"
                        | "node_modules"
                        | "target"
                        | "dist"
                        | "rawfile"
                        | "resfile"
                )
            )
        })
    })
}

fn module_root<'a>(root: &Path, file: &'a Path) -> Option<&'a Path> {
    for dir in file.ancestors().take_while(|p| *p != root) {
        if dir.ends_with("src") {
            return dir.parent();
        }
        if dir.ends_with("AppScope") {
            return Some(dir);
        }
    }
    None
}

#[derive(Default)]
struct Modules(BTreeMap<PathBuf, String>);

impl Modules {
    fn read(lsp: &LspManager, root: &Path) -> CoreResult<Self> {
        let mut modules = Self::default();
        for entry in lsp
            .resources
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
        {
            if entry.file_path.starts_with(root)
                && let Some(owner) = module_root(root, &entry.file_path)
            {
                modules
                    .0
                    .entry(owner.into())
                    .or_insert_with(|| entry.module_name.clone());
            }
        }
        // An index can be absent when opening a project or working offline.
        // A logical module name need not match its directory name.
        let profile = root.join("build-profile.json5");
        if profile.is_file() && !profile.is_symlink() {
            let text = lsp.source_text(&profile)?;
            let config: serde_json::Value = json5::from_str(&text).map_err(invalid)?;
            for item in config["modules"].as_array().into_iter().flatten() {
                if let Some(name) = item["name"].as_str() {
                    let dir = item["srcPath"].as_str().unwrap_or(name);
                    modules
                        .0
                        .insert(root.join(dir.trim_start_matches("./")), name.into());
                }
            }
        }
        Ok(modules)
    }

    fn owner(&self, root: &Path, file: &Path) -> PathBuf {
        file.ancestors()
            .find(|p| self.0.contains_key(*p))
            .or_else(|| module_root(root, file))
            .unwrap_or(root)
            .into()
    }

    fn name<'a>(&'a self, module: &'a Path) -> Option<&'a str> {
        self.0
            .get(module)
            .map(String::as_str)
            .or_else(|| module.file_name()?.to_str())
    }
}

struct Hit {
    scope: Scope,
    owner: PathBuf,
    link: LocationLink,
}

#[derive(Default)]
struct Matches {
    hits: Vec<Hit>,
    declarations: BTreeSet<PathBuf>,
    conflicts: BTreeSet<PathBuf>,
}

impl Matches {
    fn collect(
        &mut self,
        owner: &Path,
        file: &Path,
        text: &str,
        target: &Key<'_>,
        new_name: Option<&str>,
    ) -> CoreResult<()> {
        let candidate = text.contains(target.name)
            || (syntax::element(file) && new_name.is_some_and(|name| text.contains(name)));
        if !candidate {
            return Ok(());
        }
        // A partial JSON5 parse can hide a second declaration or collision.
        // Refuse partial edits while a matching catalog is syntactically broken.
        if new_name.is_some() && syntax::element(file) {
            json5::from_str::<serde_json::Value>(text.trim_start_matches('\u{feff}'))
                .map_err(|e| invalid(format!("{}: {e}", file.display())))?;
        }
        for key in syntax::keys(file, text)? {
            if key.kind != target.kind {
                continue;
            }
            if key.scope == Scope::Definition {
                if Some(key.name) == new_name {
                    self.conflicts.insert(owner.into());
                }
                if key.name == target.name {
                    self.declarations.insert(owner.into());
                }
            }
            if key.name == target.name {
                self.hits.push(Hit {
                    scope: key.scope,
                    owner: owner.into(),
                    link: LocationLink {
                        file: file.into(),
                        range: range_of(text, &key.span),
                    },
                });
            }
        }
        Ok(())
    }

    fn resolve(
        self,
        modules: &Modules,
        root: &Path,
        origin: &Path,
        target: &Key<'_>,
        include: bool,
        new_name: Option<&str>,
    ) -> CoreResult<Vec<LocationLink>> {
        let app = root.join("AppScope");
        let local = |owner: &Path| {
            if self.declarations.contains(owner) {
                owner.to_owned()
            } else {
                app.clone()
            }
        };
        let module = match &target.scope {
            Scope::System => {
                return Ok(self
                    .hits
                    .into_iter()
                    .filter(|h| h.scope == Scope::System)
                    .map(|h| h.link)
                    .collect());
            }
            Scope::Definition => origin.to_owned(),
            Scope::App => local(origin),
            Scope::Module(name) => {
                let Some(owner) = self
                    .declarations
                    .iter()
                    .find(|owner| modules.name(owner) == Some(name.as_str()))
                else {
                    return Ok(Vec::new());
                };
                owner.clone()
            }
        };
        if !self.declarations.contains(&module) {
            return Ok(Vec::new());
        }
        // A module key must not shadow an existing application-wide value.
        let conflict = |owner: &Path| self.conflicts.contains(owner);
        if conflict(&module) || conflict(&app) {
            return Err(invalid("A resource with this name already exists"));
        }
        if let Some(name) = modules.name(&module)
            && self
                .declarations
                .iter()
                .any(|other| *other != module && modules.name(other) == Some(name))
            && self
                .hits
                .iter()
                .any(|hit| matches!(&hit.scope, Scope::Module(explicit) if explicit == name))
        {
            return Err(invalid(format!("Ambiguous resource module: {name}")));
        }
        let mut links = Vec::new();
        let mut qualifiers = BTreeSet::new();
        for hit in self.hits {
            let selected = match &hit.scope {
                Scope::Definition => include && hit.owner == module,
                Scope::App => local(&hit.owner) == module,
                Scope::Module(name) => modules.name(&module) == Some(name.as_str()),
                Scope::System => false,
            };
            if !selected {
                continue;
            }
            if new_name.is_some() {
                if hit.scope == Scope::Definition {
                    let directory = hit.link.file.parent().map(Path::to_owned);
                    if !qualifiers.insert(directory) {
                        return Err(invalid("Duplicate resource in a single qualifier"));
                    }
                }
                if hit.scope == Scope::App && conflict(&hit.owner) {
                    return Err(invalid("A module resource would shadow this name"));
                }
                if hit.link.file.exists()
                    && hit
                        .link
                        .file
                        .metadata()
                        .map_err(invalid)?
                        .permissions()
                        .readonly()
                {
                    return Err(invalid(format!(
                        "Read-only resource reference: {}",
                        hit.link.file.display()
                    )));
                }
            }
            links.push(hit.link);
        }
        Ok(links)
    }
}

impl LspManager {
    /// None delegates ordinary symbols to their provider. Some(empty) means
    /// this is a resource, but no writable definition exists in this project.
    pub(crate) fn resource_links(
        &self,
        path: &Path,
        text: &str,
        pos: TextPosition,
        include: bool,
        new_name: Option<&str>,
    ) -> CoreResult<Option<Vec<LocationLink>>> {
        if !syntax::supported(path) {
            return Ok(None);
        }
        let byte = offset_at(text, pos);
        let Some(target) = syntax::keys(path, text)?
            .into_iter()
            .find(|k| k.span.start <= byte && byte <= k.span.end)
        else {
            return Ok(None);
        };
        if target.scope == Scope::System && new_name.is_some() {
            return Ok(Some(Vec::new()));
        }
        if let Some(name) = new_name {
            if !syntax::valid(name) {
                return Err(invalid("Invalid resource name"));
            }
            if name == target.name {
                return Ok(Some(Vec::new()));
            }
        }
        let Some(root) = self
            .workspace_root_snapshot()
            .filter(|p| !p.as_os_str().is_empty())
        else {
            return Ok(Some(Vec::new()));
        };
        let sdk = self.sdk_root_snapshot();
        let allowed = |file: &Path| project_source(&root, sdk.as_deref(), file);
        if !allowed(path) {
            return Ok(Some(Vec::new()));
        }
        let mut modules = Modules::read(self, &root)?;
        let mut paths = BTreeSet::new();
        for entry in walkdir::WalkDir::new(&root)
            .follow_root_links(false)
            .into_iter()
            .filter_entry(|e| allowed(e.path()))
        {
            let entry = entry.map_err(invalid)?;
            if entry.file_type().is_file() && syntax::supported(entry.path()) {
                paths.insert(entry.into_path());
            }
        }
        // Keep in-memory files not yet present on disk. Never follow a
        // project symlink that the disk walk intentionally skipped.
        let mut buffers = BTreeMap::new();
        for (file, doc) in self.docs.read().unwrap_or_else(|e| e.into_inner()).iter() {
            if allowed(file) && syntax::supported(file) {
                buffers.insert(file.clone(), doc.content.clone());
            }
        }
        buffers.insert(path.into(), text.to_owned());
        paths.extend(
            buffers
                .keys()
                .filter(|p| {
                    !p.exists()
                        && !p
                            .ancestors()
                            .take_while(|a| a.starts_with(&root))
                            .any(Path::is_symlink)
                })
                .cloned(),
        );
        if !paths.contains(path) {
            return Ok(Some(Vec::new()));
        }
        // Infer module directories for projects whose profile hasn't yet
        // been generated. A script can live beside src/ as well as below it.
        for path in paths.iter().filter(|p| syntax::element(p)) {
            if let Some(owner) = module_root(&root, path)
                && let Some(name) = owner.file_name().and_then(|n| n.to_str())
            {
                modules
                    .0
                    .entry(owner.into())
                    .or_insert_with(|| name.to_owned());
            }
        }
        let mut matches = Matches::default();
        for file in paths {
            let source = match buffers.remove(&file) {
                Some(source) => source,
                None => self.source_text(&file)?,
            };
            matches.collect(
                &modules.owner(&root, &file),
                &file,
                &source,
                &target,
                new_name,
            )?;
        }
        matches
            .resolve(
                &modules,
                &root,
                &modules.owner(&root, path),
                &target,
                include,
                new_name,
            )
            .map(Some)
    }
}

pub(crate) fn resource_edit(links: Vec<LocationLink>, name: &str) -> Option<WorkspaceEdit> {
    let mut files = BTreeMap::<_, Vec<_>>::new();
    for link in links {
        files.entry(link.file).or_default().push(TextEdit {
            range: link.range,
            new_text: name.into(),
        });
    }
    (!files.is_empty()).then(|| WorkspaceEdit {
        file_edits: files
            .into_iter()
            .map(|(file, mut edits)| {
                edits.sort_by_key(|edit| (edit.range.start.line, edit.range.start.column));
                FileEdit { file, edits }
            })
            .collect(),
        snapshot: None,
    })
}
