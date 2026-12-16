//! 真实磁盘工程解析、目录树扫描与文件读写。

use std::cmp::Ordering;
use std::fs;
use std::path::{Component, Path, PathBuf};

use open_deveco_core::{
    CoreError, CoreResult, LanguageId, ModuleInfo, ModuleKind, OutlineSymbol, ProjectInfo,
    ProjectTreeItem, ResourceEntry,
};
use serde::Deserialize;
use serde_json::Value;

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
    app: Option<BuildProfileApp>,
    modules: Option<Vec<BuildProfileModule>>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct BuildProfileApp {
    products: Option<Vec<BuildProfileProduct>>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct BuildProfileProduct {
    compile_sdk_version: Option<Value>,
    compatible_sdk_version: Option<Value>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct BuildProfileModule {
    name: String,
    src_path: Option<String>,
    targets: Option<Vec<BuildProfileTarget>>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct BuildProfileTarget {
    name: String,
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
    device_types: Option<Vec<String>>,
    abilities: Option<Vec<ModuleAbility>>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ModuleAbility {
    name: String,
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
        "rs" => Some(LanguageId::Rust),
        _ => None,
    }
}

fn parse_modules(root: &Path) -> Vec<ModuleInfo> {
    let Some(profile) = parse_json5::<BuildProfileJson5>(&root.join("build-profile.json5")) else {
        return Vec::new();
    };
    let (compile_sdk_version, compatible_sdk_version) = profile
        .app
        .and_then(|app| app.products)
        .and_then(|products| products.into_iter().next())
        .map(|p| {
            (
                p.compile_sdk_version.as_ref().and_then(json_value_as_string),
                p.compatible_sdk_version
                    .as_ref()
                    .and_then(json_value_as_string),
            )
        })
        .unwrap_or((None, None));

    let Some(mods) = profile.modules else {
        return Vec::new();
    };

    mods.into_iter()
        .map(|m| {
            let rel = m
                .src_path
                .unwrap_or_else(|| format!("./{}", m.name));
            let module_root = root.join(rel.trim_start_matches("./"));
            let mut targets: Vec<String> = m
                .targets
                .unwrap_or_default()
                .into_iter()
                .map(|t| t.name)
                .collect();
            if targets.is_empty() {
                targets.push("default".to_owned());
            }
            let (kind, device_types, abilities) = parse_module_metadata(&module_root);
            ModuleInfo {
                name: m.name,
                kind,
                root: module_root,
                targets,
                abilities,
                device_types,
                compile_sdk_version: compile_sdk_version.clone(),
                compatible_sdk_version: compatible_sdk_version.clone(),
            }
        })
        .collect()
}

fn parse_module_metadata(module_root: &Path) -> (ModuleKind, Vec<String>, Vec<String>) {
    let inner = parse_json5::<ModuleJson5>(&module_root.join("src").join("main").join("module.json5"))
        .and_then(|m| m.module);
    let Some(inner) = inner else {
        return (ModuleKind::Entry, Vec::new(), Vec::new());
    };
    let kind = match inner.kind.as_deref() {
        Some("feature") => ModuleKind::Feature,
        Some("har") => ModuleKind::Har,
        Some("hsp") => ModuleKind::Hsp,
        _ => ModuleKind::Entry,
    };
    let device_types = inner.device_types.unwrap_or_default();
    let abilities = inner
        .abilities
        .unwrap_or_default()
        .into_iter()
        .map(|a| a.name)
        .collect();
    (kind, device_types, abilities)
}

fn json_value_as_string(v: &Value) -> Option<String> {
    match v {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

/// 扫描工程全部模块与 `AppScope` 下的 `resources/` 目录，构建 `$r('app.xxx.xxx')` 索引。
pub fn index_resources(workspace_root: &Path) -> CoreResult<Vec<ResourceEntry>> {
    if !workspace_root.is_dir() {
        return Ok(Vec::new());
    }
    let root = fs::canonicalize(workspace_root).unwrap_or_else(|_| workspace_root.to_path_buf());
    let mut resource_roots: Vec<(String, PathBuf)> = Vec::new();

    let app_res = root.join("AppScope").join("resources");
    if app_res.is_dir() {
        resource_roots.push(("AppScope".to_owned(), app_res));
    }

    let modules = parse_modules(&root);
    if modules.is_empty() {
        let fallback_entry = root.join("entry").join("src").join("main").join("resources");
        if fallback_entry.is_dir() {
            resource_roots.push(("entry".to_owned(), fallback_entry));
        }
    } else {
        for module in modules {
            let src_dir = module.root.join("src");
            if let Ok(rd) = fs::read_dir(&src_dir) {
                for sub in rd.flatten() {
                    let res_dir = sub.path().join("resources");
                    if res_dir.is_dir() {
                        resource_roots.push((module.name.clone(), res_dir));
                    }
                }
            }
        }
    }

    let mut out = Vec::new();
    for (module_name, res_dir) in resource_roots {
        let Ok(qualifiers) = fs::read_dir(&res_dir) else {
            continue;
        };
        for q_entry in qualifiers.flatten() {
            let q_path = q_entry.path();
            if !q_path.is_dir() {
                continue;
            }
            let qualifier = q_entry.file_name().to_string_lossy().to_string();
            if qualifier == "rawfile" {
                collect_asset_dir(&module_name, "rawfile", &qualifier, &q_path, &q_path, &mut out);
                continue;
            }

            let element_dir = q_path.join("element");
            if element_dir.is_dir() {
                if let Ok(files) = fs::read_dir(&element_dir) {
                    for f in files.flatten() {
                        let path = f.path();
                        if path.is_file()
                            && matches!(
                                path.extension().and_then(|e| e.to_str()),
                                Some("json" | "json5")
                            )
                        {
                            collect_element_json(&module_name, &qualifier, &path, &mut out);
                        }
                    }
                }
            }

            let media_dir = q_path.join("media");
            if media_dir.is_dir() {
                collect_asset_dir(&module_name, "media", &qualifier, &media_dir, &media_dir, &mut out);
            }
        }
    }

    out.sort_by(|a, b| a.resource_expr.cmp(&b.resource_expr).then(a.qualifier.cmp(&b.qualifier)));
    Ok(out)
}

fn collect_element_json(
    module_name: &str,
    qualifier: &str,
    path: &Path,
    out: &mut Vec<ResourceEntry>,
) {
    let Ok(raw) = fs::read_to_string(path) else {
        return;
    };
    let Ok(Value::Object(map)) = json5::from_str::<Value>(&raw) else {
        return;
    };
    for (kind, items_val) in map {
        let Some(items) = items_val.as_array() else {
            continue;
        };
        for item in items {
            let Some(name) = item.get("name").and_then(|v| v.as_str()) else {
                continue;
            };
            let value = item
                .get("value")
                .map(|v| match v {
                    Value::String(s) => s.clone(),
                    other => other.to_string(),
                })
                .unwrap_or_default();
            let line = find_key_line(&raw, name);
            out.push(ResourceEntry {
                module_name: module_name.to_owned(),
                kind: kind.clone(),
                name: name.to_owned(),
                resource_expr: format!("$r('app.{kind}.{name}')"),
                value,
                qualifier: qualifier.to_owned(),
                file_path: path.to_path_buf(),
                line,
            });
        }
    }
}

fn collect_asset_dir(
    module_name: &str,
    kind: &str,
    qualifier: &str,
    base_dir: &Path,
    cur_dir: &Path,
    out: &mut Vec<ResourceEntry>,
) {
    let Ok(rd) = fs::read_dir(cur_dir) else {
        return;
    };
    for entry in rd.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_asset_dir(module_name, kind, qualifier, base_dir, &path, out);
        } else if path.is_file() {
            let rel = path.strip_prefix(base_dir).unwrap_or(&path);
            let name = if kind == "media" {
                path.file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or("unknown")
                    .to_owned()
            } else {
                rel.to_string_lossy().replace('\\', "/")
            };
            let expr = if kind == "media" {
                format!("$r('app.media.{name}')")
            } else {
                format!("$rawfile('{name}')")
            };
            out.push(ResourceEntry {
                module_name: module_name.to_owned(),
                kind: kind.to_owned(),
                name,
                resource_expr: expr,
                value: rel.to_string_lossy().replace('\\', "/"),
                qualifier: qualifier.to_owned(),
                file_path: path,
                line: 1,
            });
        }
    }
}

fn find_key_line(raw: &str, name: &str) -> u32 {
    let needle = format!("\"{name}\"");
    raw.lines()
        .enumerate()
        .find(|(_, line)| line.contains(&needle))
        .map(|(i, _)| (i + 1) as u32)
        .unwrap_or(1)
}

/// 根据 `$r('app.string.xxx')` 表达式查找资源定义位置或值。
pub fn resolve_resource(workspace_root: &Path, resource_expr: &str) -> CoreResult<Option<String>> {
    let normalized = resource_expr
        .trim()
        .trim_start_matches("$r(")
        .trim_end_matches(')')
        .trim_matches(|c| c == '\'' || c == '"');
    let Some(rest) = normalized.strip_prefix("app.") else {
        return Ok(None);
    };
    let Some((kind, name)) = rest.split_once('.') else {
        return Ok(None);
    };
    let entries = index_resources(workspace_root)?;
    let found = entries
        .into_iter()
        .find(|e| e.kind == kind && e.name == name)
        .map(|e| format!("{} ({}:{})", e.value, e.file_path.display(), e.line));
    Ok(found)
}

/// 提取源代码文件的结构化大纲符号（Structure 面板消费）。
pub fn extract_outline(file_path: &Path, content: &str) -> CoreResult<Vec<OutlineSymbol>> {
    let ext = file_path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();

    let mut symbols = Vec::new();
    match ext.as_str() {
        "json" | "json5" => {
            for (idx, raw_line) in content.lines().enumerate() {
                let indent = raw_line.chars().take_while(|c| *c == ' ').count();
                let trimmed = raw_line.trim();
                if indent <= 4 && trimmed.starts_with('"') {
                    if let Some((key, _)) = trimmed[1..].split_once('"') {
                        symbols.push(OutlineSymbol {
                            name: key.to_owned(),
                            kind: "key".to_owned(),
                            line: (idx + 1) as u32,
                            depth: usize::from(indent >= 2),
                        });
                    }
                }
            }
        }
        _ => {
            let mut pending_decorators: Vec<String> = Vec::new();
            let mut in_type_scope = false;
            for (idx, raw_line) in content.lines().enumerate() {
                let line_no = (idx + 1) as u32;
                let trimmed = raw_line.trim();
                if trimmed.is_empty() || trimmed.starts_with("//") || trimmed.starts_with("/*") {
                    continue;
                }
                if trimmed.starts_with('@') {
                    let dec = trimmed
                        .split(['(', ' '])
                        .next()
                        .unwrap_or(trimmed)
                        .to_owned();
                    pending_decorators.push(dec);
                    // 同行装饰器 + 声明（如 `@State count: number = 0;`）
                    if let Some((sym_kind, sym_name)) = parse_member_after_decorator(trimmed) {
                        symbols.push(OutlineSymbol {
                            name: sym_name,
                            kind: sym_kind,
                            line: line_no,
                            depth: usize::from(in_type_scope),
                        });
                        pending_decorators.clear();
                    }
                    continue;
                }

                let decl = trimmed.strip_prefix("export default ").or_else(|| trimmed.strip_prefix("export ")).unwrap_or(trimmed);
                if let Some((kw, name)) = parse_type_decl(decl) {
                    let kind = if pending_decorators.is_empty() {
                        kw.to_owned()
                    } else {
                        format!("{} {kw}", pending_decorators.join(" "))
                    };
                    symbols.push(OutlineSymbol {
                        name,
                        kind,
                        line: line_no,
                        depth: 0,
                    });
                    in_type_scope = true;
                    pending_decorators.clear();
                } else if let Some(fn_name) = parse_fn_decl(decl) {
                    let kind = if pending_decorators.is_empty() {
                        if in_type_scope { "method".to_owned() } else { "function".to_owned() }
                    } else {
                        format!("{} method", pending_decorators.join(" "))
                    };
                    symbols.push(OutlineSymbol {
                        name: fn_name,
                        kind,
                        line: line_no,
                        depth: usize::from(in_type_scope),
                    });
                    pending_decorators.clear();
                } else if trimmed == "}" && raw_line.starts_with('}') {
                    in_type_scope = false;
                    pending_decorators.clear();
                }
            }
        }
    }
    Ok(symbols)
}

fn parse_type_decl(line: &str) -> Option<(&'static str, String)> {
    for kw in ["struct", "class", "interface", "enum"] {
        if let Some(rest) = line.strip_prefix(kw) {
            if rest.starts_with(char::is_whitespace) {
                let ident = rest
                    .trim_start()
                    .split(|c: char| !c.is_alphanumeric() && c != '_')
                    .next()
                    .unwrap_or("")
                    .to_owned();
                if !ident.is_empty() {
                    return Some((kw, ident));
                }
            }
        }
    }
    None
}

fn parse_fn_decl(line: &str) -> Option<String> {
    for kw in ["async function ", "function ", "func ", "fn "] {
        if let Some(rest) = line.strip_prefix(kw) {
            let ident = rest
                .trim_start()
                .split(|c: char| !c.is_alphanumeric() && c != '_')
                .next()
                .unwrap_or("")
                .to_owned();
            if !ident.is_empty() {
                return Some(ident);
            }
        }
    }
    if (line.starts_with("build(")
        || line.starts_with("aboutToAppear(")
        || line.starts_with("aboutToDisappear(")
        || line.starts_with("onPageShow(")
        || line.starts_with("onPageHide(")
        || line.starts_with("private ")
        || line.starts_with("public ")
        || (line.contains('(') && line.ends_with('{')))
        && !line.starts_with("if")
        && !line.starts_with("for")
        && !line.starts_with("while")
        && !line.starts_with("switch")
    {
        let stripped = line
            .strip_prefix("private ")
            .or_else(|| line.strip_prefix("public "))
            .unwrap_or(line);
        let ident = stripped
            .split('(')
            .next()
            .unwrap_or("")
            .trim()
            .to_owned();
        if !ident.is_empty() && ident.chars().all(|c| c.is_alphanumeric() || c == '_') {
            return Some(ident);
        }
    }
    None
}

fn parse_member_after_decorator(trimmed: &str) -> Option<(String, String)> {
    let (dec, rest) = trimmed.split_once(char::is_whitespace)?;
    let rest = rest.trim_start();
    if let Some((kw, name)) = parse_type_decl(rest) {
        return Some((format!("{dec} {kw}"), name));
    }
    if let Some(name) = parse_fn_decl(rest) {
        return Some((dec.to_owned(), name));
    }
    let field_name = rest
        .split([':', '=', ' '])
        .next()
        .unwrap_or("")
        .trim()
        .to_owned();
    if !field_name.is_empty() && field_name.chars().all(|c| c.is_alphanumeric() || c == '_') {
        return Some((dec.to_owned(), field_name));
    }
    None
}

fn parse_json5<T: for<'de> Deserialize<'de>>(path: &Path) -> Option<T> {
    let raw = fs::read_to_string(path).ok()?;
    json5::from_str(&raw).ok()
}
