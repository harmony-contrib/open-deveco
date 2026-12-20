use std::{
    collections::HashSet,
    fs,
    path::{Path, PathBuf},
};

use open_deveco_core::{
    CoreError, CoreResult, ExternalLibraryRoot, LanguageId, ProjectTreeItem, ToolchainSettings,
    path::expand_user_input_path,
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

/// 将编辑器修改写回本地磁盘文件。
pub fn write_project_file(file_path: &Path, content: &str) -> CoreResult<()> {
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

#[derive(Clone, Copy)]
enum View<'a> {
    Project,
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

/// Depth-first and directory-first, without an entry or recursion limit.
/// Open just one directory handle at a time, even on deeply nested projects.
pub fn list_project_files(workspace_root: &Path) -> CoreResult<Vec<ProjectTreeItem>> {
    let root = entries::directory(workspace_root)?;
    let mut pending = children(&root, "", View::Project)?;
    pending.reverse();
    let mut items = Vec::new();
    while let Some(item) = pending.pop() {
        if item.is_dir {
            let dir = root.join(&item.relative_path);
            match children(&dir, &item.relative_path, View::Project) {
                Ok(rows) => pending.extend(rows.into_iter().rev()),
                Err(e) => log::warn!("Cannot enumerate {}: {e}", dir.display()),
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
        View::Project
    };
    let mut folder = root;
    for part in relative.split('/').filter(|part| !part.is_empty()) {
        folder.push(part);
        if view.skip(part, true) || !folder.symlink_metadata().map_err(io)?.is_dir() {
            return Err(invalid("Expected a visible project directory"));
        }
    }
    children(&folder, &relative, view)
}

fn children(dir: &Path, parent: &str, view: View) -> CoreResult<Vec<ProjectTreeItem>> {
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
        rows.push(ProjectTreeItem {
            relative_path: if parent.is_empty() {
                name.clone()
            } else {
                format!("{parent}/{name}")
            },
            name,
            parent_relative_path: (!parent.is_empty()).then(|| parent.to_owned()),
            depth,
            is_dir,
            language: if is_dir {
                None
            } else {
                LanguageId::builtin(&path)
            },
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
    )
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
}
