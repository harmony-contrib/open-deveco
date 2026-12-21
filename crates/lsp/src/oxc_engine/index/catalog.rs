//! Immutable disk generations. Buffer overlays live only for one request.
//! A watched-file event never has to wait for the cold SDK scan.
use super::{FileSummary, WorkspaceIndex, paths::Paths};
use crate::{LspManager, json5_validator::sdk};
use std::{
    collections::BTreeMap,
    fs,
    io::Read,
    path::{Component, Path, PathBuf},
    sync::{Arc, atomic::Ordering},
};

const MAX_FILE: u64 = 8 * 1024 * 1024;

pub(in crate::oxc_engine) fn read(path: &Path) -> Option<String> {
    let metadata = path.symlink_metadata().ok()?;
    if !metadata.is_file() || metadata.len() > MAX_FILE {
        return None;
    }
    let mut output = String::new();
    fs::File::open(path)
        .ok()?
        .take(MAX_FILE + 1)
        .read_to_string(&mut output)
        .ok()?;
    (output.len() <= MAX_FILE as usize && !output.contains('\0')).then_some(output)
}

#[derive(Default)]
pub(super) struct Catalog {
    revision: u64,
    pub(super) root: Option<PathBuf>,
    pub(super) paths: Paths,
    files: BTreeMap<PathBuf, Arc<FileSummary>>,
}

#[derive(Default)]
pub(crate) struct Snapshot {
    pub(super) disk: Arc<Catalog>,
    buffers: BTreeMap<PathBuf, FileSummary>,
}

pub(in crate::oxc_engine) fn sdk_dirs(root: &Path, sdk: &Path, product: &str) -> Vec<PathBuf> {
    let profile = read(&root.join("build-profile.json5"))
        .and_then(|s| json5::from_str::<serde_json::Value>(&s).ok());
    let api = profile.and_then(|v| {
        let selected = v["app"]["products"]
            .as_array()
            .and_then(|a| a.iter().find(|p| p["name"] == product))
            .or_else(|| sdk::product(&v));
        selected
            .and_then(|p| sdk::api(&p["compileSdkVersion"]))
            .or_else(|| sdk::api(&v["app"]["compileSdkVersion"]))
            .or_else(|| sdk::api(&v["compileSdkVersion"]))
    });
    let mut dirs = Vec::new();
    if sdk.ends_with("ets") {
        dirs.push(sdk.to_owned());
    }
    for hms in [false, true] {
        for candidate in sdk::roots_for(sdk, api, hms) {
            let ets = candidate.join("ets");
            if ets.is_dir() && !dirs.contains(&ets) {
                dirs.push(ets)
            }
        }
    }
    if dirs.is_empty() {
        let highest = sdk
            .read_dir()
            .ok()
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|p| {
                p.file_name()
                    .to_str()?
                    .trim_start_matches("API")
                    .parse::<u32>()
                    .ok()
            })
            .max();
        if highest.is_some() {
            for hms in [false, true] {
                for candidate in sdk::roots_for(sdk, highest, hms) {
                    let ets = candidate.join("ets");
                    if ets.is_dir() && !dirs.contains(&ets) {
                        dirs.push(ets)
                    }
                }
            }
        }
    }
    dirs
}

impl WorkspaceIndex {
    fn load(
        &mut self,
        root: &Path,
        sdk: Option<&Path>,
        product: &str,
        revision: u64,
    ) -> Arc<Catalog> {
        self.bind(root);
        if let Some(catalog) = &self.catalog
            && catalog.revision == revision
        {
            return catalog.clone();
        }
        let mut disk = Catalog {
            revision,
            root: Some(root.to_owned()),
            ..Default::default()
        };
        if let Some(sdk) = sdk {
            for dir in sdk_dirs(root, sdk, product) {
                for sub in ["kits", "api", "component", "arkts"] {
                    let dir = dir.join(sub);
                    if dir.is_symlink() {
                        continue;
                    }
                    for file in open_deveco_toolchain::discover(&dir, false, |n| {
                        n.ends_with(".d.ts") || n.ends_with(".d.ets")
                    }) {
                        if let Some(summary) = self.summary(&file) {
                            disk.paths.sdk_module(&file);
                            disk.files.insert(file, summary);
                        }
                    }
                }
            }
        }
        // Include OHPM's physical .ohpm store. Never follow project symlinks.
        let entries = walkdir::WalkDir::new(root)
            .follow_root_links(false)
            .max_depth(32)
            .sort_by_file_name()
            .into_iter()
            .filter_entry(|item| {
                if item.depth() == 0 {
                    return true;
                }
                if sdk.is_some_and(|s| item.path() == s) {
                    return false;
                }
                !item.file_type().is_dir()
                    || !matches!(
                        item.file_name().to_str(),
                        Some(
                            "node_modules"
                                | ".git"
                                | ".hvigor"
                                | ".idea"
                                | "target"
                                | "build"
                                | ".cxx"
                                | ".cargo"
                                | "dist"
                                | ".cache"
                        )
                    )
            });
        for entry in entries.filter_map(Result::ok) {
            let file = entry.path();
            if entry.file_type().is_symlink() {
                disk.paths.installed_link(root, file);
                continue;
            }
            if !entry.file_type().is_file() {
                continue;
            }
            match entry.file_name().to_str() {
                Some(
                    "oh-package.json5"
                    | "tsconfig.json"
                    | "build-profile.json5"
                    | "oh-package.json",
                ) => {
                    if let Some(text) = read(file) {
                        disk.paths.config(file, &text);
                    }
                }
                Some(name) if name.ends_with(".ets") || name.ends_with(".ts") => {
                    if let Some(summary) = self.summary(file) {
                        disk.paths.dependency(file);
                        disk.files.insert(entry.into_path(), summary);
                    }
                }
                _ => {}
            }
        }
        self.files.retain(|path, _| disk.files.contains_key(path));
        let disk = Arc::new(disk);
        self.catalog = Some(disk.clone());
        disk
    }
}

impl Snapshot {
    pub(crate) fn buffers(docs: &[(PathBuf, String)], current: Option<(&Path, &str)>) -> Self {
        let mut buffers = BTreeMap::new();
        for (path, text) in docs {
            if current.is_none_or(|(p, _)| p != path) {
                buffers.insert(path.clone(), FileSummary::parse(path, text));
            }
        }
        if let Some((path, text)) = current {
            buffers.insert(path.to_owned(), FileSummary::parse(path, text));
        }
        Self {
            buffers,
            ..Default::default()
        }
    }

    pub(crate) fn files(&self) -> impl Iterator<Item = (&Path, &FileSummary)> {
        self.buffers.iter().map(|(p, s)| (p.as_path(), s)).chain(
            self.disk
                .files
                .iter()
                .filter(|(p, _)| !self.buffers.contains_key(*p))
                .map(|(p, s)| (p.as_path(), s.as_ref())),
        )
    }
    pub(crate) fn file(&self, file: &Path) -> Option<&FileSummary> {
        self.buffers
            .get(file)
            .or_else(|| self.disk.files.get(file).map(Arc::as_ref))
    }
    pub(crate) fn editable(&self, file: &Path) -> bool {
        self.disk
            .root
            .as_ref()
            .is_none_or(|root| file.starts_with(root))
            && !self.disk.paths.is_sdk(file)
            && !file
                .components()
                .any(|c| c == Component::ParentDir || c.as_os_str() == "oh_modules")
            && !file.to_string_lossy().ends_with(".d.ets")
            && !file.to_string_lossy().ends_with(".d.ts")
    }
}

impl LspManager {
    pub(crate) fn invalidate_offline_index(&self) {
        self.offline_revision.fetch_add(1, Ordering::Release);
    }

    pub(crate) fn offline(
        &self,
        docs: &[(PathBuf, String)],
        current: Option<(&Path, &str)>,
    ) -> Snapshot {
        let mut snapshot = Snapshot::buffers(docs, current);
        let revision = self.offline_revision.load(Ordering::Acquire);
        let Some(root) = self
            .workspace_root_snapshot()
            .filter(|root| !root.as_os_str().is_empty())
        else {
            return snapshot;
        };
        let sdk = self
            .compatibility_context()
            .filter(|(workspace, _, sdk)| workspace == &root && sdk.is_absolute());
        let product = sdk
            .as_ref()
            .map(|(_, product, _)| product.as_str())
            .unwrap_or_default();
        let sdk = sdk.as_ref().map(|(_, _, sdk)| sdk.as_path());
        snapshot.disk = self
            .workspace_index
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .load(&root, sdk, product, revision);
        snapshot
    }
}
