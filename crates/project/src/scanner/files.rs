use std::{
    collections::HashSet,
    fs,
    path::{Path, PathBuf},
};

use open_deveco_core::{
    CoreError, CoreResult, ExternalLibraryRoot, LanguageId, ModuleKind, ProjectDirectoryRole,
    ProjectTreeItem, ScratchFile, ToolchainSettings, path::expand_user_input_path,
};

use super::{
    changes::{invalid, io},
    entries,
};

const MAX_READ_BYTES: u64 = 4 * 1024 * 1024;

/// 从磁盘读取源码/配置文件内容（仅支持 UTF-8 文本且限制最大体积）。
pub fn read_project_file(file_path: &Path) -> CoreResult<String> {
    let meta = fs::metadata(file_path).map_err(|err| {
        CoreError::InvalidInput(format!("cannot access {}: {err}", file_path.display()))
    })?;
    if !meta.is_file() {
        return Err(CoreError::InvalidInput(format!(
            "not a regular file: {}",
            file_path.display()
        )));
    }
    if meta.len() > MAX_READ_BYTES {
        return Err(CoreError::InvalidInput(format!(
            "file too large to open in editor ({} bytes): {}",
            meta.len(),
            file_path.display()
        )));
    }
    fs::read_to_string(file_path).map_err(|err| {
        CoreError::InvalidInput(format!(
            "cannot read UTF-8 text from {}: {err}",
            file_path.display()
        ))
    })
}

/// Read raw file bytes as one immutable snapshot for callers such as
/// encoding detection and reload.
pub fn read_file_bytes(file_path: &Path) -> std::io::Result<Vec<u8>> {
    fs::read(file_path)
}

/// Write raw bytes (including UTF-8 BOM or legacy encoded payloads) through
/// the same error mapping as text saves.
pub fn write_project_file_bytes(file_path: &Path, content: &[u8]) -> CoreResult<()> {
    fs::write(file_path, content).map_err(|err| {
        CoreError::ProcessFailed(format!("failed to write {}: {err}", file_path.display()))
    })
}

pub(crate) fn should_skip_entry(name: &str, is_dir: bool) -> bool {
    if name == ".git" {
        return true;
    }
    if is_dir {
        matches!(
            name,
            ".hvigor"
                | ".idea"
                | ".cxx"
                | ".preview"
                | ".test"
                | "oh_modules"
                | "node_modules"
                | "build"
                | "target"
        )
    } else {
        matches!(name, ".DS_Store")
    }
}

/// Project tree default visibility matches DevEco Studio's Project view:
/// `.idea`, `.hvigor`, and `oh_modules` are visible as top-level/module rows,
/// while generated build/test/preview artifacts remain hidden by default.
fn should_skip_tree_entry(name: &str, is_dir: bool) -> bool {
    if name == ".git" {
        return true;
    }
    if is_dir {
        matches!(
            name,
            ".cxx" | ".preview" | ".test" | "node_modules" | "build" | "target"
        )
    } else {
        matches!(name, ".DS_Store")
    }
}

#[derive(Clone, Copy)]
enum View<'a> {
    Project,
    ProjectTree,
    IncludeExcluded,
    Library {
        root: &'a Path,
        visited: &'a HashSet<PathBuf>,
    },
}

impl View<'_> {
    fn skip(self, name: &str, dir: bool) -> bool {
        match self {
            Self::Project => should_skip_entry(name, dir),
            Self::ProjectTree => should_skip_tree_entry(name, dir),
            Self::IncludeExcluded => name == ".git",
            Self::Library { root, visited } => {
                matches!(name, ".git" | ".DS_Store")
                    || (visited.len() == 1
                        && root.ends_with("ets")
                        && (!dir || !matches!(name, "api" | "kits" | "component" | "arkts")))
            }
        }
    }
}

fn module_roots(root: &Path) -> Vec<(String, ModuleKind)> {
    super::detect::parse_modules(root)
        .into_iter()
        .filter_map(|module| {
            let rel = module.root.strip_prefix(root).ok()?;
            let rel = rel.to_string_lossy().replace('\\', "/");
            let rel = rel.trim_matches('/').to_owned();
            (!rel.is_empty()).then_some((rel, module.kind))
        })
        .collect()
}

/// Classify a directory relative to the workspace root using the module
/// layout from build-profile.json5.
fn classify_directory(
    relative: &str,
    modules: &[(String, ModuleKind)],
) -> (Option<ProjectDirectoryRole>, Option<ModuleKind>) {
    if relative.is_empty() {
        return (None, None);
    }
    let normalized = relative.replace('\\', "/");
    if let Some((_, kind)) = modules
        .iter()
        .find(|(module_rel, _)| normalized == module_rel.as_str())
    {
        return (None, Some(*kind));
    }
    let inside = modules
        .iter()
        .filter_map(|(module_rel, _)| {
            normalized
                .strip_prefix(module_rel.as_str())
                .and_then(|rest| rest.strip_prefix('/'))
        })
        .find(|_| true)
        .unwrap_or(normalized.as_str());
    let parts: Vec<_> = inside.split('/').collect();
    let last = parts.last().copied().unwrap_or_default();
    let role = if matches!(
        inside,
        "src/main/resources"
            | "src/ohosTest/resources"
            | "src/test/resources"
            | "resources"
            | "rawfile"
            | "resfile"
            | "AppScope/resources"
    ) || matches!(
        last.to_ascii_lowercase().as_str(),
        "resources" | "rawfile" | "resfile"
    ) {
        Some(ProjectDirectoryRole::Resources)
    } else if matches!(
        inside,
        "src/main/ets"
            | "src/main/js"
            | "src/main/cpp"
            | "src/main/cangjie"
            | "src/main/rust"
            | "ets"
            | "js"
            | "cpp"
            | "cangjie"
            | "rust"
    ) {
        Some(ProjectDirectoryRole::Source)
    } else if matches!(
        inside,
        "src/ohosTest" | "src/test" | "src/mock" | "ohosTest" | "test" | "mock"
    ) {
        Some(ProjectDirectoryRole::Test)
    } else if matches!(
        last.to_ascii_lowercase().as_str(),
        "generated"
            | "build"
            | "target"
            | "oh_modules"
            | "node_modules"
            | ".preview"
            | ".test"
            | ".cxx"
    ) {
        Some(ProjectDirectoryRole::Generated)
    } else if matches!(last, ".hvigor" | ".idea" | ".git") {
        Some(ProjectDirectoryRole::Excluded)
    } else {
        None
    };
    (role, None)
}

fn modified_ms(meta: &fs::Metadata) -> Option<u64> {
    meta.modified()
        .ok()?
        .duration_since(std::time::UNIX_EPOCH)
        .ok()
        .map(|d| d.as_millis() as u64)
}

/// Depth-first and directory-first, without an entry or recursion limit.
/// Open just one directory handle at a time, even on deeply nested projects.
pub fn list_project_files(workspace_root: &Path) -> CoreResult<Vec<ProjectTreeItem>> {
    list_project_files_excluding(workspace_root, &[])
}

/// Inventory that keeps unloaded module roots as rows but never descends into
/// their source trees, avoiding background indexing cost.
pub fn list_project_files_excluding(
    workspace_root: &Path,
    excluded_roots: &[PathBuf],
) -> CoreResult<Vec<ProjectTreeItem>> {
    let root = entries::directory(workspace_root)?;
    let excluded: Vec<PathBuf> = excluded_roots
        .iter()
        .filter_map(|path| path.canonicalize().ok().or_else(|| Some(path.clone())))
        .collect();
    let modules = module_roots(&root);
    let mut pending = children(&root, "", View::Project, &modules)?;
    pending.reverse();
    let mut items = Vec::new();
    while let Some(item) = pending.pop() {
        if item.is_dir {
            let dir = root.join(&item.relative_path);
            if !excluded.iter().any(|blocked| blocked == &dir) {
                match children(&dir, &item.relative_path, View::Project, &modules) {
                    Ok(rows) => pending.extend(rows.into_iter().rev()),
                    Err(e) => log::warn!("Cannot enumerate {}: {e}", dir.display()),
                }
            }
        }
        items.push(item);
    }
    Ok(items)
}

pub(crate) fn project_children(
    root: &Path,
    dir: &Path,
    show_excluded: bool,
) -> CoreResult<Vec<ProjectTreeItem>> {
    let root = entries::directory(root)?;
    let relative = entries::relative(dir)?;
    let view = if show_excluded {
        View::IncludeExcluded
    } else {
        View::ProjectTree
    };
    let mut folder = root.clone();
    for part in relative.split('/').filter(|part| !part.is_empty()) {
        folder.push(part);
        if view.skip(part, true) || !folder.symlink_metadata().map_err(io)?.is_dir() {
            return Err(invalid("Expected a visible project directory"));
        }
    }
    let modules = module_roots(&root);
    children(&folder, &relative, view, &modules)
}

fn children(
    dir: &Path,
    parent: &str,
    view: View,
    modules: &[(String, ModuleKind)],
) -> CoreResult<Vec<ProjectTreeItem>> {
    let mut rows = Vec::new();
    let depth = if parent.is_empty() {
        0
    } else {
        1 + parent.matches('/').count()
    };
    for entry in fs::read_dir(dir).map_err(io)? {
        let entry = match entry {
            Ok(entry) => entry,
            Err(e) => {
                log::warn!("Cannot read an entry under {}: {e}", dir.display());
                continue;
            }
        };
        let Ok(name) = entry.file_name().into_string() else {
            log::warn!("Skipping non-UTF-8 directory entry under {}", dir.display());
            continue;
        };
        let path = entry.path();
        let mut kind = match entry.file_type() {
            Ok(kind) => kind,
            Err(e) => {
                log::warn!("Cannot inspect {}: {e}", path.display());
                continue;
            }
        };
        if kind.is_symlink()
            && let View::Library { root, visited } = view
        {
            // OHPM links installed packages to its in-tree .ohpm store.
            let Ok(real) = path.canonicalize() else {
                continue;
            };
            if !real.starts_with(root) || visited.contains(&real) {
                continue;
            }
            kind = real.metadata().map_err(io)?.file_type();
        }
        let is_dir = kind.is_dir();
        if (!is_dir && !kind.is_file()) || view.skip(&name, is_dir) {
            continue;
        }
        let relative_path = if parent.is_empty() {
            name.clone()
        } else {
            format!("{parent}/{name}")
        };
        let (directory_role, module_kind) = if is_dir
            && matches!(
                view,
                View::Project | View::ProjectTree | View::IncludeExcluded
            ) {
            classify_directory(&relative_path, modules)
        } else {
            (None, None)
        };
        let modified = entry.metadata().ok().as_ref().and_then(modified_ms);
        rows.push(ProjectTreeItem {
            relative_path,
            name,
            parent_relative_path: (!parent.is_empty()).then(|| parent.to_owned()),
            depth,
            is_dir,
            language: if is_dir {
                None
            } else {
                LanguageId::builtin(&path)
            },
            directory_role,
            module_kind,
            modified_ms: modified,
        });
    }
    rows.sort_by_cached_key(|r| (!r.is_dir, r.name.to_lowercase()));
    Ok(rows)
}

pub(crate) fn library_children(root: &Path, dir: &Path) -> CoreResult<Vec<ProjectTreeItem>> {
    let root = entries::directory(root)?;
    let relative = entries::relative(dir)?;
    let mut folder = root.clone();
    let mut visited = HashSet::from([root.clone()]);
    for part in relative.split('/').filter(|part| !part.is_empty()) {
        folder.push(part);
        let real = folder.canonicalize().map_err(io)?;
        if (View::Library {
            root: &root,
            visited: &visited,
        })
        .skip(part, true)
            || !real.starts_with(&root)
            || !visited.insert(real)
        {
            return Err(invalid(
                "Directory escapes the library or links to an ancestor",
            ));
        }
    }
    children(
        &folder,
        &relative,
        View::Library {
            root: &root,
            visited: &visited,
        },
        &[],
    )
}

fn scratch_name(name: &str) -> CoreResult<String> {
    let name = name.trim();
    if name.is_empty()
        || name == "."
        || name == ".."
        || name.len() > 255
        || name.contains(['/', '\\', '\0', '\n', '\r'])
        || name.chars().any(char::is_control)
    {
        return Err(invalid("Enter a valid scratch file name"));
    }
    Ok(name.to_owned())
}

fn scratch_language(path: &Path) -> LanguageId {
    LanguageId::builtin(path).unwrap_or(LanguageId::PlainText)
}

fn scratch_file(root: &Path, path: &Path) -> CoreResult<ScratchFile> {
    let root = entries::directory(root)?;
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| invalid("Scratch file has no valid name"))?
        .to_owned();
    scratch_name(&name)?;
    let meta = path.symlink_metadata().map_err(io)?;
    if meta.file_type().is_symlink() || !meta.is_file() {
        return Err(invalid("Scratch path must be a regular file"));
    }
    let parent = path.parent().and_then(|parent| parent.canonicalize().ok());
    if parent.as_deref() != Some(root.as_path()) {
        return Err(invalid("Scratch file is outside the scratch directory"));
    }
    Ok(ScratchFile {
        name,
        path: path.to_owned(),
        language: scratch_language(path),
    })
}

/// List user scratch files in a stable, case-insensitive order.
pub fn list_scratch_files(dir: &Path) -> CoreResult<Vec<ScratchFile>> {
    fs::create_dir_all(dir).map_err(io)?;
    let root = entries::directory(dir)?;
    let mut files = Vec::new();
    for entry in fs::read_dir(&root).map_err(io)? {
        let entry = entry.map_err(io)?;
        let path = entry.path();
        if let Ok(file) = scratch_file(&root, &path) {
            files.push(file);
        }
    }
    files.sort_by_cached_key(|file| file.name.to_lowercase());
    Ok(files)
}

pub fn create_scratch_file(dir: &Path, name: &str) -> CoreResult<ScratchFile> {
    let name = scratch_name(name)?;
    fs::create_dir_all(dir).map_err(io)?;
    let root = entries::directory(dir)?;
    let path = root.join(&name);
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    options.open(&path).map_err(|err| {
        if err.kind() == std::io::ErrorKind::AlreadyExists {
            invalid("A scratch file with that name already exists")
        } else {
            CoreError::ProcessFailed(format!("failed to create scratch file: {err}"))
        }
    })?;
    scratch_file(&root, &path)
}

pub fn rename_scratch_file(dir: &Path, old: &Path, new_name: &str) -> CoreResult<ScratchFile> {
    let root = entries::directory(dir)?;
    let old = scratch_file(&root, old)?;
    let new_name = scratch_name(new_name)?;
    let next = root.join(&new_name);
    if next == old.path {
        return Ok(old);
    }
    if next.symlink_metadata().is_ok() {
        return Err(invalid("A scratch file with that name already exists"));
    }
    fs::rename(&old.path, &next).map_err(io)?;
    scratch_file(&root, &next)
}

pub fn delete_scratch_file(dir: &Path, path: &Path) -> CoreResult<()> {
    let root = entries::directory(dir)?;
    let file = scratch_file(&root, path)?;
    fs::remove_file(file.path).map_err(io)
}

/// Bind an external node only to the selected component, never to the
/// enclosing SDK or to a path outside the configured tree.
fn add_library(roots: &mut Vec<ExternalLibraryRoot>, base: &Path, path: PathBuf) {
    let Ok(real) = path.canonicalize() else {
        return;
    };
    if !real.is_dir()
        || !real.starts_with(base)
        || real == base
        || roots.iter().any(|r| r.root == real)
    {
        return;
    }
    let Ok(label) = path.strip_prefix(base) else {
        return;
    };
    roots.push(ExternalLibraryRoot {
        name: label.to_string_lossy().replace('\\', "/"),
        root: real,
    });
}

fn sdk_label(variant: &Path) -> String {
    let family = if variant.ends_with("hms") {
        "hms"
    } else {
        "openharmony"
    };
    let version = ["ets/oh-uni-package.json", "ets/uni-package.json"]
        .iter()
        .find_map(|file| {
            let manifest: serde_json::Value = super::parse_json5(&variant.join(file))?;
            manifest
                .get("platformVersion")
                .or_else(|| manifest.get("apiVersion"))?
                .as_str()
                .map(str::to_owned)
        })
        .or_else(|| {
            let name = variant.file_name()?.to_str()?;
            (name.starts_with("api") || name.chars().next()?.is_ascii_digit())
                .then(|| name.to_owned())
        });
    match version {
        Some(version) => format!("ArkTS-HarmonyOS-{version}({family})"),
        None => format!("ArkTS({family})"),
    }
}

pub(crate) fn library_roots(
    workspace: &Path,
    tools: &ToolchainSettings,
) -> CoreResult<Vec<ExternalLibraryRoot>> {
    let root = entries::directory(workspace)?;
    let mut roots = Vec::new();
    add_library(&mut roots, &root, root.join("oh_modules"));
    let modules = super::detect::parse_modules(&root);
    if modules.is_empty() {
        add_library(&mut roots, &root, root.join("entry/oh_modules"));
    }
    for module in modules {
        add_library(&mut roots, &root, module.root.join("oh_modules"));
    }
    let configured = |value: &str| {
        if value.trim().is_empty() {
            return None;
        }
        expand_user_input_path(value).canonicalize().ok()
    };
    if let Some(sdk) = tools.sdk_path.as_deref().and_then(configured) {
        let mut variants = crate::toolchain::sdk_version_roots(&sdk);
        for suffix in [
            "",
            "default/openharmony",
            "default/hms",
            "openharmony",
            "hms",
        ] {
            let home = sdk.join(suffix);
            if let Ok(versions) = home.read_dir() {
                variants.extend(
                    versions
                        .flatten()
                        .filter(|entry| entry.file_name().to_string_lossy().parse::<u32>().is_ok())
                        .map(|e| e.path()),
                );
            }
            variants.push(home);
        }
        variants.sort();
        variants.dedup();
        for variant in variants {
            let ets = variant.join("ets");
            if ["api", "kits", "component", "arkts"]
                .iter()
                .any(|dir| ets.join(dir).is_dir())
            {
                let count = roots.len();
                add_library(&mut roots, &sdk, ets);
                if roots.len() > count {
                    roots[count].name = sdk_label(&variant);
                }
            }
            for component in ["native/sysroot/usr/include", "sysroot/usr/include"] {
                add_library(&mut roots, &sdk, variant.join(component));
            }
        }
    }
    if let Some(ndk) = tools.ndk_path.as_deref().and_then(configured) {
        add_library(&mut roots, &ndk, ndk.join("sysroot/usr/include"));
    }
    Ok(roots)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inventory_keeps_late_modules_and_deep_sources_without_scanning_excluded_trees() {
        let workspace = tempfile::tempdir().unwrap();
        let root = workspace.path();
        let deep = "z/src/main/ets/pages/a/b/c/d/e/f/g/h";
        for dir in ["a", deep, ".git", "build/outputs", ".hvigor", "oh_modules"] {
            fs::create_dir_all(root.join(dir)).unwrap();
        }
        for i in 0..3005 {
            fs::File::create(root.join(format!("a/{i}.ts"))).unwrap();
        }
        fs::write(root.join(deep).join("Index.ets"), "").unwrap();
        fs::write(root.join("build/outputs/entry.hap"), "").unwrap();
        let inventory = list_project_files(root).unwrap();
        assert_eq!(inventory.len(), 1 + 3005 + deep.split('/').count() + 1);
        let last = inventory.last().unwrap();
        assert_eq!(last.relative_path, format!("{deep}/Index.ets"));
        assert_eq!(last.parent_relative_path.as_deref(), Some(deep));
        assert_eq!(last.depth, deep.split('/').count());
        assert_eq!(last.language, Some(LanguageId::ArkTs));

        let expanded = project_children(root, Path::new(""), true).unwrap();
        assert!(
            expanded
                .iter()
                .all(|r| r.depth == 0 && r.parent_relative_path.is_none())
        );
        assert_eq!(
            names(&expanded),
            [".hvigor", "a", "build", "oh_modules", "z"]
        );
        assert!(project_children(root, Path::new("build"), false).is_err());
        let outputs = project_children(root, Path::new("build"), true).unwrap();
        assert_eq!(names(&outputs), ["outputs"]);
        assert_eq!(outputs[0].relative_path, "build/outputs");
        assert!(project_children(root, Path::new("../"), true).is_err());
    }

    fn names(rows: &[ProjectTreeItem]) -> Vec<&str> {
        rows.iter().map(|r| r.name.as_str()).collect()
    }

    #[test]
    fn library_roots_use_installed_sdk_versions_and_deduplicate_ndk_headers() {
        let workspace = tempfile::tempdir().unwrap();
        let root = workspace.path();
        let sdk = tempfile::tempdir().unwrap();
        let hms = sdk.path().join("default/hms/ets");
        let open = sdk.path().join("default/openharmony/ets");
        let ndk = sdk.path().join("default/openharmony/native");
        let include = ndk.join("sysroot/usr/include");
        for path in [
            root.join("oh_modules"),
            root.join("entry/oh_modules"),
            include.clone(),
            hms.join("api"),
            hms.join("kits"),
            hms.join("build-tools"),
            open.join("api"),
            open.join("arkts"),
            open.join("component"),
            open.join("kits"),
        ] {
            fs::create_dir_all(path).unwrap();
        }
        for file in [
            hms.join("uni-package.json"),
            open.join("oh-uni-package.json"),
        ] {
            fs::write(file, r#"{"platformVersion":"26.0.0"}"#).unwrap();
        }
        fs::write(open.join("api/Foo.d.ets"), "").unwrap();
        let tools = ToolchainSettings {
            sdk_path: Some(sdk.path().to_string_lossy().into_owned()),
            ndk_path: Some(ndk.to_string_lossy().into_owned()),
            ..Default::default()
        };
        let libraries = library_roots(root, &tools).unwrap();
        assert_eq!(libraries.len(), 5);
        assert!(libraries.iter().any(|s| s.name == "oh_modules"));
        assert!(libraries.iter().any(|s| s.name == "entry/oh_modules"));
        let headers = include.canonicalize().unwrap();
        assert_eq!(libraries.iter().filter(|s| s.root == headers).count(), 1);
        for (family, expected) in [
            ("hms", vec!["api", "kits"]),
            ("openharmony", vec!["api", "arkts", "component", "kits"]),
        ] {
            let lib = libraries
                .iter()
                .find(|s| s.name == format!("ArkTS-HarmonyOS-26.0.0({family})"))
                .unwrap();
            let children = library_children(&lib.root, Path::new("")).unwrap();
            assert_eq!(names(&children), expected);
        }
        let api = library_children(&open, Path::new("api")).unwrap();
        assert_eq!(api[0].relative_path, "api/Foo.d.ets");
        assert!(library_children(&hms, Path::new("build-tools")).is_err());
        assert!(library_children(&hms, Path::new("../")).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn dependency_links_must_stay_inside_library_and_avoid_cycles() {
        use std::os::unix::fs::symlink;
        let workspace = tempfile::tempdir().unwrap();
        let root = workspace.path().join("oh_modules");
        fs::create_dir_all(root.join(".ohpm/inner")).unwrap();
        fs::write(root.join(".ohpm/inner/index.ets"), "").unwrap();
        symlink(".ohpm/inner", root.join("pkg")).unwrap();
        symlink("../..", root.join(".ohpm/inner/back")).unwrap();
        symlink("..", root.join("outside")).unwrap();
        let rows = library_children(&root, Path::new("")).unwrap();
        assert_eq!(names(&rows), [".ohpm", "pkg"]);
        let pkg = library_children(&root, Path::new("pkg")).unwrap();
        assert_eq!(names(&pkg), ["index.ets"]);
        assert_eq!(pkg[0].relative_path, "pkg/index.ets");
        assert!(library_children(&root, Path::new("pkg/back")).is_err());
        assert!(library_children(&root, Path::new("outside")).is_err());
        assert!(project_children(&root, Path::new("pkg"), true).is_err());
    }
    #[test]
    fn inventory_classifies_modules_and_semantic_source_roots() {
        let workspace = tempfile::tempdir().unwrap();
        let root = workspace.path();
        let profile = r#"{ modules: [
            { name: 'entry', srcPath: './feature_pay' },
            { name: 'common_har', srcPath: './common_har' },
            { name: 'shared_hsp', srcPath: './shared_hsp' }
        ] }"#;
        fs::write(root.join("build-profile.json5"), profile).unwrap();
        for (module, kind) in [
            ("feature_pay", "entry"),
            ("common_har", "har"),
            ("shared_hsp", "hsp"),
        ] {
            let main = root.join(module).join("src/main");
            fs::create_dir_all(main.join("ets")).unwrap();
            fs::create_dir_all(main.join("resources/base")).unwrap();
            fs::create_dir_all(root.join(module).join("src/ohosTest/ets")).unwrap();
            fs::write(
                main.join("module.json5"),
                format!("{{ module: {{ type: '{kind}', deviceTypes: ['phone'] }} }}"),
            )
            .unwrap();
        }
        fs::create_dir_all(root.join("generated")).unwrap();
        fs::create_dir_all(root.join("build/outputs")).unwrap();
        fs::create_dir_all(root.join(".hvigor/cache")).unwrap();
        let inventory = list_project_files(root).unwrap();
        let find = |relative: &str| {
            inventory
                .iter()
                .find(|item| item.relative_path == relative)
                .unwrap_or_else(|| panic!("missing {relative}"))
        };
        assert_eq!(find("feature_pay").module_kind, Some(ModuleKind::Entry));
        assert_eq!(find("common_har").module_kind, Some(ModuleKind::Har));
        assert_eq!(find("shared_hsp").module_kind, Some(ModuleKind::Hsp));
        assert_eq!(
            find("feature_pay/src/main/ets").directory_role,
            Some(ProjectDirectoryRole::Source)
        );
        assert_eq!(
            find("common_har/src/main/resources").directory_role,
            Some(ProjectDirectoryRole::Resources)
        );
        assert_eq!(
            find("shared_hsp/src/ohosTest").directory_role,
            Some(ProjectDirectoryRole::Test)
        );
        assert_eq!(find("shared_hsp/src/ohosTest/ets").directory_role, None);
        assert_eq!(
            find("generated").directory_role,
            Some(ProjectDirectoryRole::Generated)
        );
        assert!(inventory.iter().all(|item| {
            item.relative_path != "build" && !item.relative_path.starts_with("build/")
        }));
        let expanded = project_children(root, Path::new(""), true).unwrap();
        let role = |relative: &str| {
            expanded
                .iter()
                .find(|item| item.relative_path == relative)
                .unwrap()
                .directory_role
        };
        assert_eq!(role("build"), Some(ProjectDirectoryRole::Generated));
        assert_eq!(role(".hvigor"), Some(ProjectDirectoryRole::Excluded));
        let trimmed = list_project_files_excluding(root, &[root.join("feature_pay")]).unwrap();
        assert!(
            trimmed
                .iter()
                .any(|item| item.relative_path == "feature_pay")
        );
        assert!(
            trimmed
                .iter()
                .all(|item| !item.relative_path.starts_with("feature_pay/src"))
        );
        assert!(
            trimmed
                .iter()
                .any(|item| item.relative_path == "common_har/src/main/ets")
        );
    }

    #[test]
    fn scratch_files_stay_inside_directory_and_do_not_overwrite() {
        let workspace = tempfile::tempdir().unwrap();
        let dir = workspace.path().join("scratches");
        let created = create_scratch_file(&dir, "notes.ets").unwrap();
        assert_eq!(created.name, "notes.ets");
        assert_eq!(created.language, LanguageId::ArkTs);
        assert!(create_scratch_file(&dir, "notes.ets").is_err());
        assert!(create_scratch_file(&dir, "../escape.ets").is_err());
        assert!(create_scratch_file(&dir, "bad/name.ets").is_err());
        assert!(create_scratch_file(&dir, "  ").is_err());
        let renamed = rename_scratch_file(&dir, &created.path, "draft.ts").unwrap();
        assert_eq!(renamed.name, "draft.ts");
        assert!(!created.path.exists());
        create_scratch_file(&dir, "other.ets").unwrap();
        assert!(rename_scratch_file(&dir, &renamed.path, "other.ets").is_err());
        assert!(delete_scratch_file(&dir, workspace.path().join("outside.txt").as_path()).is_err());
        let files = list_scratch_files(&dir).unwrap();
        assert_eq!(
            files.iter().map(|f| f.name.as_str()).collect::<Vec<_>>(),
            ["draft.ts", "other.ets"]
        );
        delete_scratch_file(&dir, &renamed.path).unwrap();
        assert_eq!(list_scratch_files(&dir).unwrap().len(), 1);
    }
}
