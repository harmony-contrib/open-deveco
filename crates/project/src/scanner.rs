//! 真实磁盘工程解析、目录树扫描与文件读写。

use std::cmp::Ordering;
use std::fs;
use std::path::{Path, PathBuf};

use open_deveco_core::{
    CoreError, CoreResult, LanguageId, ModuleInfo, ModuleKind, ProjectInfo, ProjectTreeItem,
};
use serde::Deserialize;

const MAX_SCAN_DEPTH: usize = 10;
const MAX_SCAN_ENTRIES: usize = 2500;
const MAX_READ_BYTES: u64 = 4 * 1024 * 1024;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct AppScopeJson5 {
    app: Option<AppScopeInner>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct AppScopeInner {
    bundle_name: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct OhPackageJson5 {
    name: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct BuildProfileJson5 {
    modules: Option<Vec<BuildProfileModule>>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct BuildProfileModule {
    name: String,
    src_path: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ModuleJson5 {
    module: Option<ModuleJson5Inner>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ModuleJson5Inner {
    #[serde(rename = "type")]
    kind: Option<String>,
}

/// 识别并解析本地鸿蒙 / OpenHarmony 工程配置。
pub fn detect_project(workspace_root: &Path) -> CoreResult<ProjectInfo> {
    if !workspace_root.exists() || !workspace_root.is_dir() {
        return Err(CoreError::InvalidInput(format!(
            "project directory does not exist: {}",
            workspace_root.display()
        )));
    }

    let root = fs::canonicalize(workspace_root).unwrap_or_else(|_| workspace_root.to_path_buf());
    let folder_name = root
        .file_name()
        .and_then(|n| n.to_str())
        .filter(|n| !n.is_empty())
        .unwrap_or("unnamed-ohos-project")
        .to_owned();

    let package_name = parse_json5::<OhPackageJson5>(&root.join("oh-package.json5"))
        .and_then(|pkg| pkg.name)
        .filter(|n| !n.trim().is_empty());

    let bundle_name = parse_json5::<AppScopeJson5>(&root.join("AppScope").join("app.json5"))
        .and_then(|scope| scope.app)
        .and_then(|app| app.bundle_name);

    let modules = parse_modules(&root);

    Ok(ProjectInfo {
        name: package_name.unwrap_or(folder_name),
        root,
        bundle_name,
        modules,
    })
}

/// 递归扫描本地工程真实目录结构与源码文件。
pub fn list_project_files(workspace_root: &Path) -> CoreResult<Vec<ProjectTreeItem>> {
    if !workspace_root.exists() || !workspace_root.is_dir() {
        return Err(CoreError::InvalidInput(format!(
            "project directory does not exist: {}",
            workspace_root.display()
        )));
    }
    let root = fs::canonicalize(workspace_root).unwrap_or_else(|_| workspace_root.to_path_buf());
    let mut items = Vec::new();
    scan_dir(&root, None, 0, &mut items)?;
    Ok(items)
}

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

/// 在磁盘上重命名工程内的单个文件（仅同目录更名或显式目标路径）。
pub fn rename_project_file(old_path: &Path, new_path: &Path) -> CoreResult<()> {
    if old_path == new_path {
        return Ok(());
    }
    if !old_path.exists() {
        return Err(CoreError::InvalidInput(format!(
            "source file does not exist: {}",
            old_path.display()
        )));
    }
    if new_path.exists() {
        return Err(CoreError::InvalidInput(format!(
            "target already exists: {}",
            new_path.display()
        )));
    }
    fs::rename(old_path, new_path).map_err(|err| {
        CoreError::ProcessFailed(format!(
            "failed to rename {} -> {}: {err}",
            old_path.display(),
            new_path.display()
        ))
    })
}

fn scan_dir(
    dir_path: &Path,
    parent_rel: Option<&str>,
    depth: usize,
    out: &mut Vec<ProjectTreeItem>,
) -> CoreResult<()> {
    if depth >= MAX_SCAN_DEPTH || out.len() >= MAX_SCAN_ENTRIES {
        return Ok(());
    }

    let read_dir = match fs::read_dir(dir_path) {
        Ok(rd) => rd,
        Err(_) => return Ok(()),
    };

    let mut entries: Vec<(PathBuf, String, bool)> = Vec::new();
    for entry_res in read_dir {
        let Ok(entry) = entry_res else {
            continue;
        };
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().to_string();
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if file_type.is_symlink() {
            continue;
        }
        let is_dir = file_type.is_dir();
        if should_skip_entry(&name, is_dir) {
            continue;
        }
        entries.push((path, name, is_dir));
    }

    entries.sort_by(|a, b| match (a.2, b.2) {
        (true, false) => Ordering::Less,
        (false, true) => Ordering::Greater,
        _ => a.1.to_lowercase().cmp(&b.1.to_lowercase()),
    });

    for (path, name, is_dir) in entries {
        if out.len() >= MAX_SCAN_ENTRIES {
            break;
        }
        let rel = match parent_rel {
            Some(parent) => format!("{parent}/{name}"),
            None => name.clone(),
        };
        let language = if is_dir {
            None
        } else {
            detect_language(&path)
        };
        out.push(ProjectTreeItem {
            relative_path: rel.clone(),
            name,
            parent_relative_path: parent_rel.map(str::to_owned),
            depth,
            is_dir,
            language,
        });
        if is_dir {
            scan_dir(&path, Some(&rel), depth + 1, out)?;
        }
    }

    Ok(())
}

fn should_skip_entry(name: &str, is_dir: bool) -> bool {
    if is_dir {
        matches!(
            name,
            ".git"
                | ".hvigor"
                | ".idea"
                | ".cxx"
                | ".preview"
                | "oh_modules"
                | "node_modules"
                | "build"
                | "target"
        )
    } else {
        matches!(name, ".DS_Store")
    }
}

fn detect_language(path: &Path) -> Option<LanguageId> {
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    match ext.as_str() {
        "ets" => Some(LanguageId::ArkTs),
        "ts" | "tsx" | "js" | "jsx" | "mjs" | "cjs" => Some(LanguageId::TypeScript),
        "json5" | "json" => Some(LanguageId::Json5),
        "c" | "cc" | "cpp" | "cxx" | "h" | "hh" | "hpp" => Some(LanguageId::Cpp),
        "cj" => Some(LanguageId::Cangjie),
        _ => None,
    }
}

fn parse_modules(root: &Path) -> Vec<ModuleInfo> {
    let Some(profile) = parse_json5::<BuildProfileJson5>(&root.join("build-profile.json5")) else {
        return Vec::new();
    };
    let Some(mods) = profile.modules else {
        return Vec::new();
    };

    mods.into_iter()
        .map(|m| {
            let rel = m
                .src_path
                .unwrap_or_else(|| format!("./{}", m.name));
            let module_root = root.join(rel.trim_start_matches("./"));
            let kind = parse_module_kind(&module_root);
            ModuleInfo {
                name: m.name,
                kind,
                root: module_root,
            }
        })
        .collect()
}

fn parse_module_kind(module_root: &Path) -> ModuleKind {
    let kind_str = parse_json5::<ModuleJson5>(&module_root.join("src").join("main").join("module.json5"))
        .and_then(|m| m.module)
        .and_then(|inner| inner.kind);
    match kind_str.as_deref() {
        Some("feature") => ModuleKind::Feature,
        Some("har") => ModuleKind::Har,
        Some("hsp") => ModuleKind::Hsp,
        _ => ModuleKind::Entry,
    }
}

fn parse_json5<T: for<'de> Deserialize<'de>>(path: &Path) -> Option<T> {
    let raw = fs::read_to_string(path).ok()?;
    json5::from_str(&raw).ok()
}
