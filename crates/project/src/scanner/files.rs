use std::cmp::Ordering;
use std::fs;
use std::path::{Component, Path, PathBuf};

use open_deveco_core::{CoreError, CoreResult, LanguageId, ProjectTreeItem};

pub(super) const MAX_SCAN_DEPTH: usize = 10;
const MAX_SCAN_ENTRIES: usize = 2500;
const MAX_READ_BYTES: u64 = 4 * 1024 * 1024;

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

fn resolve_safe_relative(workspace_root: &Path, relative_path: &Path) -> CoreResult<PathBuf> {
    if relative_path.as_os_str().is_empty() {
        return Err(CoreError::InvalidInput("relative path cannot be empty".into()));
    }
    for comp in relative_path.components() {
        match comp {
            Component::Normal(_) | Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(CoreError::InvalidInput(format!(
                    "unsafe path outside workspace: {}",
                    relative_path.display()
                )));
            }
        }
    }
    Ok(workspace_root.join(relative_path))
}

/// 在工作区内创建新文件或目录（禁止路径逃逸出工程根目录）。
pub fn create_project_entry(
    workspace_root: &Path,
    relative_path: &Path,
    is_dir: bool,
) -> CoreResult<()> {
    let full = resolve_safe_relative(workspace_root, relative_path)?;
    if full.exists() {
        return Err(CoreError::InvalidInput(format!(
            "target already exists: {}",
            relative_path.display()
        )));
    }
    if is_dir {
        fs::create_dir_all(&full).map_err(|err| {
            CoreError::ProcessFailed(format!("failed to create directory {}: {err}", full.display()))
        })
    } else {
        if let Some(parent) = full.parent() {
            fs::create_dir_all(parent).map_err(|err| {
                CoreError::ProcessFailed(format!(
                    "failed to create parent directory {}: {err}",
                    parent.display()
                ))
            })?;
        }
        fs::write(&full, "").map_err(|err| {
            CoreError::ProcessFailed(format!("failed to create file {}: {err}", full.display()))
        })
    }
}

/// 删除工作区内的单个文件或目录（禁止删除根目录或路径逃逸）。
pub fn delete_project_entry(workspace_root: &Path, relative_path: &Path) -> CoreResult<()> {
    let full = resolve_safe_relative(workspace_root, relative_path)?;
    if !full.exists() {
        return Err(CoreError::InvalidInput(format!(
            "target does not exist: {}",
            relative_path.display()
        )));
    }
    if full.is_dir() {
        fs::remove_dir_all(&full).map_err(|err| {
            CoreError::ProcessFailed(format!("failed to delete directory {}: {err}", full.display()))
        })
    } else {
        fs::remove_file(&full).map_err(|err| {
            CoreError::ProcessFailed(format!("failed to delete file {}: {err}", full.display()))
        })
    }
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

pub(super) fn should_skip_entry(name: &str, is_dir: bool) -> bool {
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
        "rs" => Some(LanguageId::Rust),
        _ => None,
    }
}
