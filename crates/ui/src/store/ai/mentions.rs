//! Explicit chat attachments. Resolve only chosen sources and keep them
//! separate from the conversation transcript.
use super::*;
use std::{
    collections::{BTreeSet, HashMap},
    path::{Path, PathBuf},
};

pub(crate) const COMMANDS: [(&str, Task); 4] = [
    ("/explain", Task::Explain),
    ("/fix", Task::Fix),
    ("/test", Task::Tests),
    ("/arkui", Task::Component),
];
const KINDS: [&str; 8] = [
    "file",
    "folder",
    "symbol",
    "problems",
    "git-diff",
    "build-log",
    "docs",
    "screenshot",
];
const MAX_BYTES: usize = 256 * 1024;
pub(crate) const SYMBOL_FALLBACK_LINES: usize = 20;
pub(crate) const SYMBOL_MAX_LINES: usize = 200;
pub(crate) const SYMBOL_MAX_BYTES: usize = 32 * 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum LiveBuffer {
    Ready(String),
    TooLarge,
    Invalid,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct SymbolNotice {
    pub fallback: bool,
    pub truncated: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Source {
    File(String),
    Folder(String),
    Docs(String),
    PluginDocs {
        plugin_id: String,
        provider_id: String,
        package: String,
    },
    Screenshot(String),
    Patch(PathBuf, String),
    Text(String),
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Item {
    pub id: String,
    pub title: String,
    pub source: Source,
    pub module: Option<String>,
    pub notice: Option<SymbolNotice>,
}

impl Item {
    pub(crate) fn new(title: impl Into<String>, source: Source) -> Self {
        let title = title.into();
        Self {
            id: title.clone(),
            title,
            source,
            module: None,
            notice: None,
        }
    }

    pub(crate) fn prompt_header(&self) -> String {
        match &self.module {
            Some(module) => format!("[{module}] {}", self.title),
            None => self.title.clone(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Choice {
    Command(Task),
    PluginCommand(open_deveco_core::PluginSlashCommandSpec),
    SlashArgument {
        plugin_id: String,
        command: String,
        completion: open_deveco_core::PluginSlashCommandCompletion,
    },
    Category(&'static str),
    BlockedCategory {
        kind: &'static str,
        tool: &'static str,
    },
    Attach(Item),
    BlockedAttach {
        item: Item,
        tool: &'static str,
    },
}

impl Choice {
    pub(crate) fn blocked_tool(&self) -> Option<&'static str> {
        match self {
            Self::BlockedCategory { tool, .. } | Self::BlockedAttach { tool, .. } => Some(*tool),
            Self::Command(_)
            | Self::PluginCommand(_)
            | Self::SlashArgument { .. }
            | Self::Category(_)
            | Self::Attach(_) => None,
        }
    }
}

pub(crate) fn required_mcp_tool(source: &Source) -> Option<&'static str> {
    match source {
        Source::File(_) => Some("read_file"),
        Source::Folder(_) => Some("list_directory_tree"),
        Source::Docs(_)
        | Source::PluginDocs { .. }
        | Source::Screenshot(_)
        | Source::Patch(_, _)
        | Source::Text(_) => None,
    }
}

pub(crate) fn required_mcp_tool_for_kind(kind: &str) -> Option<&'static str> {
    match kind {
        "file" => Some("read_file"),
        "folder" => Some("list_directory_tree"),
        _ => None,
    }
}

pub(crate) fn mcp_tool_hidden(tool: &str) -> bool {
    state().with(|_| crate::store::mcp::hidden_tools().contains(tool))
}

pub(crate) fn blocked_mcp_tool(source: &Source) -> Option<&'static str> {
    let tool = required_mcp_tool(source)?;
    mcp_tool_hidden(tool).then_some(tool)
}

pub(crate) fn blocked_mcp_tool_for_kind(kind: &str) -> Option<&'static str> {
    let tool = required_mcp_tool_for_kind(kind)?;
    mcp_tool_hidden(tool).then_some(tool)
}

pub(crate) fn permission_error_for_tool(tool: &str) -> String {
    nsh_core::t!("ai.mcp_tool_disabled", tool = tool)
}

pub(crate) fn blocked_kind_in_prompt(prompt: &str) -> Option<&'static str> {
    let (_, word) = suffix(prompt)?;
    if word.starts_with('/') {
        return None;
    }
    let raw = &word[1..];
    if let Some((kind, _)) = raw.split_once(' ') {
        return blocked_mcp_tool_for_kind(kind);
    }
    let has_category = KINDS.into_iter().any(|k| fuzzy(k, raw));
    if has_category {
        if fuzzy("file", raw)
            && !fuzzy("folder", raw)
            && let Some(tool) = blocked_mcp_tool_for_kind("file")
        {
            return Some(tool);
        }
        if fuzzy("folder", raw)
            && !fuzzy("file", raw)
            && let Some(tool) = blocked_mcp_tool_for_kind("folder")
        {
            return Some(tool);
        }
        return None;
    }
    (!raw.is_empty())
        .then(|| blocked_mcp_tool_for_kind("file"))
        .flatten()
}

pub(crate) fn plugin_slash_commands() -> Vec<open_deveco_core::PluginSlashCommandSpec> {
    app_services()
        .ai
        .map(|s| s.plugin_slash_commands())
        .unwrap_or_default()
}

pub(crate) fn plugin_command_call(
    prompt: &str,
) -> Option<(open_deveco_core::PluginSlashCommandSpec, String)> {
    let trimmed = prompt.trim_start();
    let word = trimmed.split_whitespace().next()?;
    if !word.starts_with('/') || COMMANDS.iter().any(|(k, _)| *k == word) {
        return None;
    }
    let name = &word[1..];
    let spec = plugin_slash_commands()
        .into_iter()
        .find(|spec| spec.name == name)?;
    let args = trimmed[word.len()..].trim().to_owned();
    Some((spec, args))
}

pub(crate) fn suffix(prompt: &str) -> Option<(usize, &str)> {
    if prompt.starts_with('/') && !prompt.contains(char::is_whitespace) {
        return Some((0, prompt));
    }
    if let Some(index) = prompt.rfind('@')
        && (index == 0 || prompt[..index].ends_with(char::is_whitespace))
        && !prompt[index..].contains('\n')
    {
        return Some((index, &prompt[index..]));
    }
    if prompt.starts_with('/') && !prompt.contains('\n') && plugin_command_call(prompt).is_some() {
        return Some((0, prompt));
    }
    None
}

pub(crate) fn command(prompt: &str) -> Option<(Task, &str)> {
    let word = prompt.split_whitespace().next()?;
    COMMANDS
        .iter()
        .find(|(k, _)| *k == word)
        .map(|(_, task)| (*task, prompt.trim_start()[word.len()..].trim_start()))
}

fn fuzzy(label: &str, query: &str) -> bool {
    let lower = label.to_lowercase();
    let mut rest = lower.chars();
    query.to_lowercase().chars().all(|c| rest.any(|x| x == c))
}

fn relative_files() -> impl Iterator<Item = (String, PathBuf)> {
    let root = current_project_root();
    let mut files = project::search_files();
    // The current editor should be offered even when more than twelve
    // matching files precede it in the project tree.
    if let Some(index) = pane_file_index(focused_group())
        && let Some(prefix) = files.get_mut(..=index)
    {
        prefix.rotate_right(1);
    }
    files.into_iter().filter_map(move |(_, file)| {
        let name = open_deveco_core::path::to_posix_rel_path(&root, &file)?;
        Some((name, file))
    })
}

fn allowed_component(s: &str) -> bool {
    if s.is_empty()
        || s.len() > 255
        || s.starts_with('.')
        || s.ends_with([' ', '.'])
        || s.contains(['\\', ':', '<', '>', '|', '?', '*', '"', '~'])
        || s.chars().any(char::is_control)
    {
        return false;
    }
    let lower = s.to_ascii_lowercase();
    let stem = lower.split('.').next().unwrap_or("").trim_end();
    !matches!(
        stem,
        "con"
            | "conin$"
            | "conout$"
            | "prn"
            | "aux"
            | "nul"
            | "credentials"
            | "secrets"
            | "id_rsa"
            | "id_dsa"
            | "id_ed25519"
            | "id_ecdsa"
    ) && !["com", "lpt"].iter().any(|p| {
        stem.strip_prefix(p)
            .is_some_and(|rest| rest.chars().count() == 1 && rest.chars().all(char::is_numeric))
    }) && !matches!(
        lower.as_str(),
        "target"
            | "build"
            | "node_modules"
            | "oh_modules"
            | "local.properties"
            | "key.properties"
            | "build-profile.json5"
            | "signing-configs.json5"
    ) && !matches!(
        lower.rsplit('.').next(),
        Some(
            "pem"
                | "p12"
                | "pfx"
                | "key"
                | "jks"
                | "keystore"
                | "cer"
                | "crt"
                | "p7b"
                | "p8"
                | "db"
                | "sqlite"
        )
    )
}

fn allowed_workspace_path(rel_path: &str) -> bool {
    !rel_path.is_empty()
        && rel_path.len() <= 1024
        && rel_path.split('/').count() <= 32
        && rel_path.split('/').all(allowed_component)
}

fn is_module_profile_rel(s: &IdeState, rel_path: &str) -> bool {
    let Some(folder) = rel_path.strip_suffix("/build-profile.json5") else {
        return false;
    };
    !folder.is_empty()
        && allowed_workspace_path(folder)
        && s.project
            .modules
            .iter()
            .any(|m| relative_posix_path(&s.project.root, &m.root).as_deref() == Some(folder))
}

fn allowed_file_or_module_profile(rel_path: &str) -> bool {
    allowed_workspace_path(rel_path)
        || rel_path
            .strip_suffix("/build-profile.json5")
            .is_some_and(|folder| !folder.is_empty() && allowed_workspace_path(folder))
}

fn home_dir_path() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
}

fn verified_on_disk_workspace_file(root: &Path, rel_path: &str) -> bool {
    let Ok(canon_root) = open_deveco_core::path::canonicalize_clean(root) else {
        return false;
    };
    if home_dir_path()
        .and_then(|home| open_deveco_core::path::canonicalize_clean(&home).ok())
        .is_some_and(|canon_home| canon_root == canon_home)
    {
        return false;
    }
    let Ok(root_meta) = std::fs::symlink_metadata(root) else {
        return false;
    };
    if root_meta.file_type().is_symlink() || !root_meta.file_type().is_dir() {
        return false;
    }
    let mut cur = root.to_path_buf();
    let parts: Vec<&str> = rel_path.split('/').collect();
    for (idx, part) in parts.iter().enumerate() {
        cur.push(part);
        match std::fs::symlink_metadata(&cur) {
            Ok(meta) => {
                if meta.file_type().is_symlink() {
                    return false;
                }
                if idx + 1 < parts.len() {
                    if !meta.file_type().is_dir() {
                        return false;
                    }
                } else {
                    if !meta.file_type().is_file() || meta.len() > MAX_BYTES as u64 {
                        return false;
                    }
                    #[cfg(unix)]
                    {
                        use std::os::unix::fs::MetadataExt;
                        if meta.nlink() != 1 {
                            return false;
                        }
                    }
                }
            }
            // Allow synthetic in-memory workspace files (e.g. unit-test fixtures)
            // as long as no existing ancestor is a symlink and the normalized path
            // stays inside canonical workspace root; real sends still verify disk
            // reads via MCP `read_file`.
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                return open_deveco_core::path::normalize_workspace_path(&cur)
                    .starts_with(&canon_root);
            }
            Err(_) => return false,
        }
    }
    open_deveco_core::path::canonicalize_clean(&cur)
        .is_ok_and(|canon_file| canon_file.starts_with(&canon_root))
}

fn workspace_file_allowed_in_state(s: &IdeState, rel_path: &str, full_path: &Path) -> bool {
    if !(allowed_workspace_path(rel_path) || is_module_profile_rel(s, rel_path))
        || super::source::blocked(s, full_path)
        || super::tree_view::readonly(s, full_path)
        || !super::format::is_text(full_path)
    {
        return false;
    }
    if !s.project.root.as_os_str().is_empty()
        && std::fs::symlink_metadata(&s.project.root).is_ok()
        && !verified_on_disk_workspace_file(&s.project.root, rel_path)
    {
        return false;
    }
    true
}

fn inspect_live_buffer(s: &IdeState, rel_path: &str) -> Option<LiveBuffer> {
    if !allowed_workspace_path(rel_path) {
        return None;
    }
    let file = s.files.iter().find(|file| {
        relative_posix_path(&s.project.root, &file.full_path).as_deref() == Some(rel_path)
    })?;
    if !file.dirty
        || super::source::blocked(s, &file.full_path)
        || super::tree_view::readonly(s, &file.full_path)
        || !super::format::is_text(&file.full_path)
    {
        return None;
    }
    if !s.project.root.as_os_str().is_empty()
        && std::fs::symlink_metadata(&s.project.root).is_ok()
        && !verified_on_disk_workspace_file(&s.project.root, rel_path)
    {
        return None;
    }
    let raw = file.content.as_ref()?.clone();
    let text = super::format::display(raw);
    if text.len() > MAX_BYTES {
        return Some(LiveBuffer::TooLarge);
    }
    if text.contains('\0') {
        return Some(LiveBuffer::Invalid);
    }
    Some(LiveBuffer::Ready(text.to_string()))
}

pub(crate) fn live_file_state(rel_path: &str) -> Option<LiveBuffer> {
    if mcp_tool_hidden("read_file") {
        return None;
    }
    state().with(|s| inspect_live_buffer(s, rel_path))
}

fn capture_live_buffers_in_state(s: &IdeState, items: &[Item]) -> HashMap<String, LiveBuffer> {
    let mut buffers = HashMap::new();
    for item in items {
        if let Source::File(path) = &item.source
            && !buffers.contains_key(path)
            && let Some(live) = inspect_live_buffer(s, path)
        {
            buffers.insert(path.clone(), live);
        }
    }
    buffers
}

pub(crate) fn capture_live_buffers(items: &[Item]) -> HashMap<String, LiveBuffer> {
    if mcp_tool_hidden("read_file") {
        return HashMap::new();
    }
    state().with_untracked(|s| capture_live_buffers_in_state(s, items))
}

fn unwrap_read_file_text(raw: String) -> String {
    if let Ok(serde_json::Value::Object(mut map)) = serde_json::from_str(&raw)
        && map.len() == 1
        && let Some(serde_json::Value::String(text)) = map.remove("text")
    {
        return text;
    }
    raw
}

fn text_item(kind: &str, data: String) -> Choice {
    Choice::Attach(Item::new(format!("@{kind}"), Source::Text(data)))
}

fn relative_posix_path(base: &std::path::Path, path: &std::path::Path) -> Option<String> {
    if let Some(rel) = open_deveco_core::path::to_posix_rel_path(base, path) {
        return Some(rel);
    }
    if base.is_absolute() || path.is_absolute() {
        let norm_base = open_deveco_core::path::normalize_workspace_path(base);
        let norm_path = open_deveco_core::path::normalize_workspace_path(path);
        return open_deveco_core::path::to_posix_rel_path(&norm_base, &norm_path);
    }
    None
}

fn resolve_symbol_location(
    path: &std::path::Path,
    project: &open_deveco_core::ProjectInfo,
) -> (Option<String>, String, String) {
    let rel_or_norm = if let Some(rel) = relative_posix_path(&project.root, path) {
        rel
    } else if path.is_relative() {
        open_deveco_core::path::to_posix_rel_path(std::path::Path::new(""), path)
            .unwrap_or_else(|| path.to_string_lossy().replace('\\', "/"))
    } else {
        open_deveco_core::path::normalize_workspace_path(path)
            .to_string_lossy()
            .replace('\\', "/")
    };
    let module = project
        .modules
        .iter()
        .filter(|m| !m.name.is_empty() && !m.root.as_os_str().is_empty())
        .filter_map(|m| {
            let inside = relative_posix_path(&m.root, path)?;
            let depth_score = m.root.to_string_lossy().len();
            Some((depth_score, inside.len(), m.name.clone()))
        })
        .max_by(|a, b| a.0.cmp(&b.0).then_with(|| b.1.cmp(&a.1)))
        .map(|(_, _, name)| name);
    (module, rel_or_norm.clone(), rel_or_norm)
}

fn slice_symbol_span(
    text: &str,
    symbol: &open_deveco_core::OutlineSymbol,
    all: &[open_deveco_core::OutlineSymbol],
) -> Option<(u32, u32, String, Option<SymbolNotice>)> {
    let lines: Vec<&str> = text.lines().collect();
    let total = lines.len() as u32;
    if total == 0 {
        return None;
    }
    let start_1 = symbol
        .start_line
        .unwrap_or(symbol.line)
        .clamp(1, symbol.line.max(1));
    if start_1 > total {
        return None;
    }
    let (target_end_1, fallback) = if symbol.range_exact
        && let Some(end) = symbol.end_line
        && end >= start_1
    {
        (end.min(total), end > total)
    } else {
        let next_sibling = all
            .iter()
            .filter(|other| other.line > symbol.line && other.depth <= symbol.depth)
            .map(|other| other.start_line.unwrap_or(other.line).max(1))
            .filter(|&line| line > start_1)
            .min();
        let fallback_cap = start_1
            .saturating_add(SYMBOL_FALLBACK_LINES as u32 - 1)
            .min(total);
        let bound = match next_sibling {
            Some(next_line) => next_line.saturating_sub(1).max(start_1).min(fallback_cap),
            None => fallback_cap,
        };
        (bound, true)
    };
    let start_idx = (start_1 - 1) as usize;
    let end_idx = (target_end_1 as usize).min(lines.len());
    let mut snippet = String::new();
    let mut taken = 0usize;
    let mut truncated = false;
    for &line in &lines[start_idx..end_idx] {
        if taken >= SYMBOL_MAX_LINES {
            truncated = true;
            break;
        }
        let added = line.len() + usize::from(!snippet.is_empty());
        if !snippet.is_empty() && snippet.len() + added > SYMBOL_MAX_BYTES {
            truncated = true;
            break;
        }
        if snippet.is_empty() && line.len() > SYMBOL_MAX_BYTES {
            let cut = line.floor_char_boundary(SYMBOL_MAX_BYTES);
            snippet.push_str(&line[..cut]);
            taken = 1;
            truncated = true;
            break;
        }
        if !snippet.is_empty() {
            snippet.push('\n');
        }
        snippet.push_str(line);
        taken += 1;
    }
    let display_end_1 = start_1 + taken.saturating_sub(1) as u32;
    let notice = (fallback || truncated).then_some(SymbolNotice {
        fallback,
        truncated,
    });
    Some((start_1, display_end_1, snippet, notice))
}

fn targets(kind: &str, query: &str) -> Vec<Choice> {
    let mut out = Vec::new();
    let blocked_tool = blocked_mcp_tool_for_kind(kind);
    let mut attach = |value: &str, source: Source| {
        let item = Item::new(format!("@{kind} {value}"), source);
        if let Some(tool) = blocked_tool {
            out.push(Choice::BlockedAttach { item, tool });
        } else {
            out.push(Choice::Attach(item));
        }
    };
    match kind {
        "file" | "git-diff" => {
            for (name, path) in relative_files()
                .filter(|(name, _)| fuzzy(name, query))
                .filter(|(name, path)| {
                    if kind == "file" {
                        state().with_untracked(|s| workspace_file_allowed_in_state(s, name, path))
                    } else {
                        git::path_status(path).is_some()
                    }
                })
                .take(12)
            {
                if kind == "file" {
                    attach(&name, Source::File(name.clone()));
                } else if let Some((root, rel)) = git::locate(&path) {
                    attach(&name, Source::Patch(root, rel))
                }
            }
        }
        "folder" => {
            let mut unique = BTreeSet::new();
            for (name, _) in relative_files() {
                let mut parent = name.as_str();
                while let Some((folder, _)) = parent.rsplit_once('/') {
                    if allowed_workspace_path(folder) && fuzzy(folder, query) {
                        unique.insert(folder.to_owned());
                    }
                    parent = folder;
                }
                if unique.len() >= 12 {
                    break;
                }
            }
            for path in unique.into_iter().take(12) {
                attach(&path, Source::Folder(path.clone()))
            }
        }
        "symbol" => {
            if let Some((path, text)) = active_file_snapshot() {
                let project_info = project::project_info();
                let (module, display_path, canonical_path) =
                    resolve_symbol_location(&path, &project_info);
                let all = project::outline_symbols();
                for symbol in all.iter().filter(|s| fuzzy(&s.name, query)).take(12) {
                    if let Some((start_1, end_1, block, notice)) =
                        slice_symbol_span(&text, symbol, &all)
                    {
                        out.push(Choice::Attach(Item {
                            id: format!(
                                "symbol:{canonical_path}#{}:{}:{}:{start_1}-{end_1}",
                                symbol.kind, symbol.name, symbol.line
                            ),
                            title: format!(
                                "@symbol {} · {display_path}:{start_1}-{end_1}",
                                symbol.name
                            ),
                            source: Source::Text(block),
                            module: module.clone(),
                            notice,
                        }));
                    }
                }
            }
        }
        "problems" => {
            let root = current_project_root();
            let lines = crate::store::mcp::snapshot()
                .diagnostics
                .into_iter()
                .filter_map(|d| {
                    let name = open_deveco_core::path::to_posix_rel_path(&root, &d.file)?;
                    Some(format!("{name}:{}:{} {}", d.line, d.column, d.message))
                })
                .take(100)
                .collect::<Vec<_>>();
            out.push(text_item(kind, lines.join("\n")))
        }
        "build-log" => out.push(text_item(
            kind,
            crate::store::mcp::snapshot().build_log.join("\n"),
        )),
        "screenshot" => {
            for device in crate::store::device::devices()
                .into_iter()
                .filter(|d| {
                    d.state == open_deveco_core::DeviceState::Online
                        && (fuzzy(&d.id, query) || fuzzy(&d.name, query))
                })
                .take(12)
            {
                attach(
                    &format!("{} · {}", device.name, device.id),
                    Source::Screenshot(device.id),
                );
            }
        }
        "docs" => {
            let mut plugin_docs = Vec::new();
            if let Some(ai_svc) = app_services().ai {
                for provider in ai_svc.plugin_indexed_docs_providers() {
                    if let Ok(packages) = ai_svc
                        .suggest_plugin_docs_packages(&provider.plugin_id, &provider.provider_name)
                    {
                        for pkg in packages {
                            if query.is_empty() || fuzzy(&pkg, query) {
                                let mut item = Item::new(
                                    format!("{pkg} · {}", provider.provider_name),
                                    Source::PluginDocs {
                                        plugin_id: provider.plugin_id.clone(),
                                        provider_id: provider.provider_name.clone(),
                                        package: pkg.clone(),
                                    },
                                );
                                item.id = format!(
                                    "plugin-docs:{}:{}:{}",
                                    provider.plugin_id, provider.provider_name, pkg
                                );
                                item.module = Some(provider.provider_name.clone());
                                plugin_docs.push(Choice::Attach(item));
                            }
                        }
                    }
                }
            }
            if !query.is_empty() {
                attach(query, Source::Docs(query.to_owned()));
            }
            out.splice(0..0, plugin_docs);
        }
        _ => {}
    }
    out
}

// The Add Context menu owns its search text. It must never parse or
// replace a draft's unfinished @mention or slash command.
pub(crate) fn context_items(docs: bool, query: &str) -> Vec<Item> {
    if !docs && blocked_mcp_tool_for_kind("file").is_some() {
        return Vec::new();
    }
    targets(if docs { "docs" } else { "file" }, query.trim())
        .into_iter()
        .filter_map(|choice| match choice {
            Choice::Attach(item) => Some(item),
            _ => None,
        })
        .collect()
}

pub(crate) fn attach(c: &mut Chat, item: Item) {
    if c.failed_attachment_id.as_deref() == Some(item.id.as_str()) {
        c.failed_attachment_id = None;
    }
    if let Some(existing) = c.attachments.iter_mut().find(|m| m.id == item.id) {
        *existing = item;
    } else {
        c.attachments.push(item);
    }
    c.error.clear();
}

pub(crate) fn choices(prompt: &str) -> Vec<Choice> {
    let Some((_, word)) = suffix(prompt) else {
        return vec![];
    };
    if let Some(needle) = word.strip_prefix('/') {
        if let Some((spec, _)) = word
            .contains(char::is_whitespace)
            .then(|| plugin_command_call(word))
            .flatten()
        {
            let trimmed = word.trim_start();
            let prefix_len = 1 + spec.name.len();
            let raw_args = trimmed.get(prefix_len..).unwrap_or_default();
            let trailing_space = raw_args.ends_with(char::is_whitespace);
            let mut arg_tokens = shell_words::split(raw_args)
                .unwrap_or_else(|_| raw_args.split_whitespace().map(str::to_owned).collect());
            if arg_tokens.is_empty() || trailing_space {
                arg_tokens.push(String::new());
            }
            let completions = app_services()
                .ai
                .and_then(|s| {
                    s.complete_plugin_slash_command(&spec.plugin_id, &spec.name, &arg_tokens)
                        .ok()
                })
                .unwrap_or_default();
            return completions
                .into_iter()
                .map(|completion| Choice::SlashArgument {
                    plugin_id: spec.plugin_id.clone(),
                    command: spec.name.clone(),
                    completion,
                })
                .collect();
        }
        let mut out: Vec<Choice> = COMMANDS
            .into_iter()
            .filter(|(cmd, _)| cmd.starts_with(word))
            .map(|(_, task)| Choice::Command(task))
            .collect();
        for spec in plugin_slash_commands() {
            if spec.name.starts_with(needle) || fuzzy(&spec.name, needle) {
                out.push(Choice::PluginCommand(spec));
            }
        }
        return out;
    }
    let raw = &word[1..];
    if let Some((kind, q)) = raw.split_once(' ') {
        return targets(kind, q.trim());
    }
    let mut choices = KINDS
        .into_iter()
        .filter(|k| fuzzy(k, raw))
        .map(|kind| match blocked_mcp_tool_for_kind(kind) {
            Some(tool) => Choice::BlockedCategory { kind, tool },
            None => Choice::Category(kind),
        })
        .collect::<Vec<_>>();
    if choices.is_empty() && !raw.is_empty() {
        choices = targets("file", raw)
    }
    choices
}

pub(crate) fn pick(choice: &Choice) {
    if choice.blocked_tool().is_some() {
        return;
    }
    let prompt = chat().with_untracked(|s| s.prompt.clone());
    let Some((at, _)) = suffix(&prompt) else {
        return;
    };
    let prefix = prompt[..at].to_owned();
    let mut choice = choice.clone();
    if let Choice::Category(kind @ ("problems" | "build-log")) = choice {
        let Some(entry) = targets(kind, "").into_iter().next() else {
            return;
        };
        choice = entry;
    }
    if choice.blocked_tool().is_some()
        || matches!(&choice, Choice::Attach(item) if blocked_mcp_tool(&item.source).is_some())
    {
        return;
    }
    let mut run_immediately = false;
    chat().update(|c| {
        let mut next_prompt = prefix;
        match choice {
            Choice::Category(kind) => next_prompt.push_str(&format!("@{kind} ")),
            Choice::Command(task) => {
                c.task = task;
                c.error.clear();
            }
            Choice::PluginCommand(spec) => {
                next_prompt = if spec.requires_argument {
                    format!("/{} ", spec.name)
                } else {
                    format!("/{}", spec.name)
                };
                c.task = Task::Ask;
                c.error.clear();
            }
            Choice::SlashArgument {
                command,
                completion,
                ..
            } => {
                run_immediately = completion.run_command;
                next_prompt = if completion.new_text.starts_with('/') {
                    completion.new_text
                } else {
                    format!("/{command} {}", completion.new_text)
                };
                c.task = Task::Ask;
                c.error.clear();
            }
            Choice::Attach(item) => attach(c, item),
            Choice::BlockedCategory { .. } | Choice::BlockedAttach { .. } => {}
        }
        c.prompt = next_prompt;
    });
    if run_immediately {
        super::send();
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct ResolveFailure {
    pub item_id: Option<String>,
    pub item_title: Option<String>,
    pub message: String,
    pub cancelled: bool,
}

impl ResolveFailure {
    pub(super) fn cancelled(message: impl Into<String>) -> Self {
        Self {
            item_id: None,
            item_title: None,
            message: message.into(),
            cancelled: true,
        }
    }

    fn item(item: &Item, header: &str, message: impl Into<String>) -> Self {
        Self {
            item_id: Some(item.id.clone()),
            item_title: Some(header.to_owned()),
            message: message.into(),
            cancelled: false,
        }
    }

    pub(super) fn display_message(&self) -> String {
        match &self.item_title {
            Some(title) if !title.is_empty() && !self.message.contains(title.as_str()) => {
                format!("{} · {title}", self.message)
            }
            _ => self.message.clone(),
        }
    }
}

pub(super) struct ResolveEnv<'a> {
    pub local: Option<&'a agent::Local>,
    pub live_buffers: &'a HashMap<String, LiveBuffer>,
    pub hidden_tools: &'a BTreeSet<String>,
    pub services: &'a open_deveco_core::AppServices,
    pub cancel: &'a AtomicBool,
    pub too_large: &'a str,
    pub unavailable: &'a str,
    pub disabled_read_file: &'a str,
    pub disabled_list_tree: &'a str,
}

fn resolve_item(
    request: &mut AiRequest,
    data: &str,
    item: &Item,
    header: &str,
    env: &ResolveEnv<'_>,
) -> Result<Option<String>, String> {
    let ResolveEnv {
        local,
        live_buffers,
        hidden_tools,
        services,
        cancel,
        too_large,
        unavailable,
        disabled_read_file,
        disabled_list_tree,
    } = *env;
    let value = match &item.source {
        Source::Text(text) => text.clone(),
        Source::Screenshot(device) => {
            use base64::Engine as _;
            if request.context.screenshot.is_some() {
                return Err(too_large.to_owned());
            }
            let screen = services
                .device
                .take_screenshot(device)
                .map_err(|e| e.to_string())?;
            if screen.png.len() > 768 * 1024 {
                return Err(too_large.to_owned());
            }
            request.context.screenshot =
                Some(base64::engine::general_purpose::STANDARD.encode(&screen.png));
            return Ok(None);
        }
        Source::File(path) => {
            if hidden_tools.contains("read_file") {
                return Err(disabled_read_file.to_owned());
            }
            if !allowed_file_or_module_profile(path) {
                return Err(format!("{unavailable} · {header}"));
            }
            let params = serde_json::json!({"path": path}).to_string();
            let disk = local
                .ok_or_else(|| unavailable.to_owned())?
                .call("read_file", &params, cancel)
                .map_err(|e| e.to_string())?;
            match live_buffers.get(path) {
                Some(LiveBuffer::Ready(text)) if allowed_workspace_path(path) => text.clone(),
                Some(LiveBuffer::TooLarge) => return Err(too_large.to_owned()),
                Some(LiveBuffer::Invalid) | Some(LiveBuffer::Ready(_)) => {
                    return Err(format!("{unavailable} · {header}"));
                }
                None => unwrap_read_file_text(disk),
            }
        }
        Source::Folder(path) => {
            if hidden_tools.contains("list_directory_tree") {
                return Err(disabled_list_tree.to_owned());
            }
            if !allowed_workspace_path(path) {
                return Err(format!("{unavailable} · {header}"));
            }
            let params = serde_json::json!({"path": path}).to_string();
            local
                .ok_or_else(|| unavailable.to_owned())?
                .call("list_directory_tree", &params, cancel)
                .map_err(|e| e.to_string())?
        }
        Source::Patch(root, rel) => services
            .project
            .git_diff_file(root, rel, None)
            .map_err(|e| e.to_string())?,
        Source::Docs(query) => services
            .lsp
            .api_reference(query)
            .map_err(|e| e.to_string())?
            .into_iter()
            .take(12)
            .map(|e| {
                format!(
                    "{} {} {}\n{}",
                    e.module, e.site.label, e.signature, e.summary
                )
            })
            .collect::<Vec<_>>()
            .join("\n"),
        Source::PluginDocs {
            plugin_id,
            provider_id,
            package,
        } => {
            if cancel.load(Ordering::Acquire) {
                return Err(unavailable.to_owned());
            }
            services
                .ai
                .as_ref()
                .ok_or_else(|| unavailable.to_owned())?
                .index_plugin_docs(plugin_id, provider_id, package)
                .map_err(|e| e.to_string())?
                .into_iter()
                .map(|(k, v)| format!("### {k}\n{v}"))
                .collect::<Vec<_>>()
                .join("\n\n")
        }
    };
    if value.trim().is_empty() || value.contains('\0') {
        return Err(format!("{unavailable} · {header}"));
    }
    if request.context.code.len()
        + request.context.tool_result.len()
        + data.len()
        + header.len()
        + value.len()
        + 3
        > MAX_BYTES
    {
        return Err(too_large.to_owned());
    }
    Ok(Some(value))
}

pub(super) fn resolve_detailed(
    request: &mut AiRequest,
    items: Vec<Item>,
    env: &ResolveEnv<'_>,
) -> Result<(), ResolveFailure> {
    use std::fmt::Write;
    let mut data = String::new();
    for item in items {
        if env.cancel.load(Ordering::Acquire) {
            return Err(ResolveFailure::cancelled(env.unavailable));
        }
        let header = item.prompt_header();
        match resolve_item(request, &data, &item, &header, env) {
            Ok(Some(value)) => {
                writeln!(&mut data, "\n{}\n{}", header, value).expect("writing to a string");
            }
            Ok(None) => {}
            Err(err) => {
                if env.cancel.load(Ordering::Acquire) {
                    return Err(ResolveFailure::cancelled(env.unavailable));
                }
                return Err(ResolveFailure::item(&item, &header, err));
            }
        }
    }
    request.context.tool_result.push_str(&data);
    Ok(())
}

#[cfg(test)]
pub(super) fn resolve(
    request: &mut AiRequest,
    items: Vec<Item>,
    env: &ResolveEnv<'_>,
) -> Result<(), String> {
    resolve_detailed(request, items, env).map_err(|failure| failure.message)
}

#[cfg(test)]
pub(crate) fn seed_symbol_files(
    files: Vec<(PathBuf, String, String)>,
    active: usize,
    outline: Vec<open_deveco_core::OutlineSymbol>,
) {
    use open_deveco_core::LanguageId;
    state().update(|s| {
        s.screen = AppScreen::Workspace;
        let len = files.len();
        s.files = files
            .into_iter()
            .map(|(full_path, rel, content)| FileEntry {
                display_name: full_path
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned()
                    .into(),
                full_path,
                path: rel.into(),
                language: LanguageId::Plugin,
                content: Some(content.into()),
                dirty: false,
                pinned: false,
            })
            .collect();
        s.open_tabs = (0..len).collect();
        s.active_file_index = Some(active);
        s.outline = outline;
    });
}

#[cfg(test)]
pub(crate) fn select_symbol_file(active: usize, outline: Vec<open_deveco_core::OutlineSymbol>) {
    state().update(|s| {
        s.active_file_index = Some(active);
        s.outline = outline;
    });
}

#[cfg(test)]
pub(crate) fn workspace_read_allowed(root: &Path, rel_path: &str) -> bool {
    allowed_file_or_module_profile(rel_path) && verified_on_disk_workspace_file(root, rel_path)
}

#[cfg(test)]
pub(crate) fn seed_file_workspace(root: PathBuf, entries: Vec<(PathBuf, String, String, bool)>) {
    use open_deveco_core::{LanguageId, ModuleInfo, ModuleKind};
    state().update(|s| {
        s.screen = AppScreen::Workspace;
        s.project.root = root.clone();
        s.project.name = "app".into();
        s.project.modules = vec![ModuleInfo {
            name: "entry".into(),
            kind: ModuleKind::Entry,
            root: root.join("entry"),
            targets: vec![],
            abilities: vec![],
            device_types: vec![],
        }];
        let len = entries.len();
        s.files = entries
            .into_iter()
            .map(|(full_path, rel, content, dirty)| FileEntry {
                display_name: full_path
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned()
                    .into(),
                full_path,
                path: rel.into(),
                language: LanguageId::ArkTs,
                content: Some(content.into()),
                dirty,
                pinned: false,
            })
            .collect();
        s.open_tabs = (0..len).collect();
        s.active_file_index = (len > 0).then_some(0);
    });
}

#[cfg(test)]
pub(crate) fn set_file_buffer_state(rel: &str, content: &str, dirty: bool) {
    let text: SharedString = content.to_owned().into();
    state().update(|s| {
        if let Some(entry) = s.files.iter_mut().find(|file| {
            relative_posix_path(&s.project.root, &file.full_path).as_deref() == Some(rel)
        }) {
            entry.content = Some(text);
            entry.dirty = dirty;
        }
    });
}

#[cfg(test)]
pub(crate) fn attach_for_test(item: Item) {
    chat().update(|c| attach(c, item));
}

#[cfg(test)]
mod tests {
    use super::*;
    #[component]
    fn FilePicker() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        seed_plugin_editor();
        state().update(|s| {
            s.active_file_index = Some(1);
            for file in &mut s.files {
                file.full_path = s.project.root.join(&file.full_path);
            }
        });
        crate::panels::assistant::panel()
    }

    #[test]
    fn context_menu_keeps_draft_and_attachments_across_files_docs_and_cancel() -> Result<(), String>
    {
        let mut cfg = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<FilePicker>());
        cfg.environment.os = nsh_core::platform::Os::MacOs;
        cfg.viewport = nsh_engine::Size::new(px(520.), px(820.));
        let mut ui = nsh_testing::Headless::start(cfg).unwrap();
        let field = "id:assistant-prompt";
        let trigger = "id:assistant-context";
        let menu = "id:assistant-context-menu";
        let search = "id:assistant-context-search";
        let timeout = std::time::Duration::from_secs(1);
        ui.wait_for(field)?;
        ui.type_text(field, "Question @prob")?;
        ui.press_key("tab")?;
        ui.wait_for("@problems")?;
        ui.type_text(field, "draft")?;
        ui.press(trigger)?;
        ui.wait_for(menu)?;
        assert!(ui.screen().selected("id:ai.context_files")?);
        ui.press_key("down")?;
        assert!(ui.screen().selected("id:ai.context_docs")?);
        ui.press_key("up")?;
        ui.press_key("right")?;
        ui.wait_for(search)?;
        assert!(
            ui.screen()
                .selected("id:assistant-context-@file inactive.rs")?
        );
        let current = ui.screen().layout("inactive.rs")?.unwrap();
        let next = ui.screen().layout("active.ets")?.unwrap();
        assert!(!current.clipped && current.bounds.origin.y < next.bounds.origin.y);
        ui.type_text(search, ".ets")?;
        ui.wait_for_gone("inactive.rs", timeout)?;
        ui.press_key("escape")?;
        ui.wait_for_gone(menu, timeout)?;
        assert_eq!(ui.screen().input_text(field)?, Some("Question draft"));
        ui.press(trigger)?;
        ui.press("Files")?;
        ui.wait_for(search)?;
        ui.press_key("down")?;
        ui.press_key("enter")?;
        ui.wait_for_gone(menu, timeout)?;
        ui.wait_for("@file active.ets")?;
        ui.press(trigger)?;
        ui.press("Docs")?;
        ui.wait_for("Enter an SDK API name")?;
        ui.type_text(search, "TextInput")?;
        ui.press_key("enter")?;
        ui.wait_for_gone(menu, timeout)?;
        ui.wait_for("@docs TextInput")?;
        for (id, title) in [
            ("id:ai.file", "Current file"),
            ("id:ai.selection", "Selected code"),
            ("id:ai.remove", "Add Context"),
        ] {
            ui.press(trigger)?;
            ui.press(id)?;
            ui.wait_for_gone(menu, timeout)?;
            ui.wait_for(title)?;
        }
        ui.wait_for("@problems")?;
        ui.wait_for("@file active.ets")?;
        ui.wait_for("@docs TextInput")?;
        assert_eq!(ui.screen().input_text(field)?, Some("Question draft"));
        assert!(!ui.screen().matches("id:assistant-error")?);
        Ok(())
    }

    #[test]
    fn enter_opens_file_choices_with_the_active_editor_first() -> Result<(), String> {
        let mut cfg = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<FilePicker>());
        cfg.environment.os = nsh_core::platform::Os::MacOs;
        cfg.viewport = nsh_engine::Size::new(px(520.), px(820.));
        let mut ui = nsh_testing::Headless::start(cfg).unwrap();
        let field = "id:assistant-prompt";
        ui.wait_for(field)?;
        ui.type_text(field, "@")?;
        assert!(ui.screen().selected("id:assistant-choice-0")?);
        ui.press_key("enter")?;
        ui.wait_for("@file inactive.rs")?;
        assert!(ui.screen().selected("id:assistant-choice-0")?);
        let first = ui
            .screen()
            .layout("@file inactive.rs")?
            .unwrap()
            .bounds
            .origin
            .y;
        let next = ui
            .screen()
            .layout("@file active.ets")?
            .unwrap()
            .bounds
            .origin
            .y;
        assert!(first < next);
        ui.press_key("down")?;
        assert!(ui.screen().selected("id:assistant-choice-1")?);
        ui.press_key("escape")?;
        ui.wait_for_gone("id:assistant-choices", std::time::Duration::from_secs(1))?;
        assert_eq!(ui.screen().input_text(field)?, Some("@file "));
        ui.wait_for_gone("id:assistant-error", std::time::Duration::from_secs(1))
    }

    #[test]
    fn only_an_explicit_suffix_starts_a_picker() {
        assert_eq!(suffix("编译 @file Index"), Some((7, "@file Index")));
        assert!(suffix("me@example.org").is_none());
        assert!(suffix("email @file a\nmore").is_none());
        assert!(fuzzy("entry/src/Index.ets", "enIx"));
        assert!(!fuzzy("entry", "ert"));
        assert_eq!(command("/test login"), Some((Task::Tests, "login")));
        assert_eq!(command("/arkui"), Some((Task::Component, "")));
        assert_eq!(command("/testing"), None);
    }

    struct Files;
    impl open_deveco_core::mcp::AgentSession for Files {
        fn tools(&self) -> Vec<open_deveco_core::ai::McpTool> {
            vec![]
        }
        fn call(
            &self,
            name: &str,
            arguments: &str,
            cancel: &AtomicBool,
        ) -> open_deveco_core::CoreResult<String> {
            assert!(!cancel.load(Ordering::Acquire));
            let args: serde_json::Value = serde_json::from_str(arguments).unwrap();
            match name {
                "read_file" => {
                    assert_eq!(args["path"], "entry/main.ets");
                    Ok("build() {}".into())
                }
                "list_directory_tree" => {
                    assert_eq!(args["path"], "entry");
                    Ok("main.ets".into())
                }
                other => panic!("unexpected tool {other}"),
            }
        }
        fn poll(
            &self,
            _: &mut dyn FnMut() -> open_deveco_core::mcp::View,
        ) -> Option<open_deveco_core::mcp::Approval> {
            None
        }
        fn decide(&self, _: u64, _: bool) {
            panic!("unexpected permission request")
        }
        fn stop(&self) {}
    }

    #[test]
    fn explicit_context_is_ordered_atomic_bounded_and_cancellable() {
        let services = crate::services::default_services();
        let local: agent::Local = Arc::new(Files);
        let cancel = AtomicBool::new(false);
        let items = vec![
            Item::new("@folder entry", Source::Folder("entry".into())),
            Item::new(
                "@file entry/main.ets",
                Source::File("entry/main.ets".into()),
            ),
            Item::new("@problems", Source::Text("missing symbol".into())),
        ];
        let mut req = AiRequest::default();
        req.context.tool_result = "prior".into();
        let empty_buffers = HashMap::new();
        let empty_hidden = BTreeSet::new();
        let env = ResolveEnv {
            local: Some(&local),
            live_buffers: &empty_buffers,
            hidden_tools: &empty_hidden,
            services: &services,
            cancel: &cancel,
            too_large: "limit",
            unavailable: "absent",
            disabled_read_file: "read_file disabled",
            disabled_list_tree: "list_directory_tree disabled",
        };
        let attach = |req: &mut AiRequest| resolve(req, items.clone(), &env);
        req.context.code = "a".repeat(MAX_BYTES - 45);
        assert_eq!(attach(&mut req).unwrap_err(), "limit");
        assert_eq!(req.context.tool_result, "prior");
        req.context.code.clear();
        attach(&mut req).unwrap();
        let result = "prior\n@folder entry\nmain.ets\n\n@file entry/main.ets\nbuild() {}\n\n@problems\nmissing symbol\n";
        assert_eq!(req.context.tool_result, result);
        cancel.store(true, Ordering::Release);
        assert_eq!(attach(&mut req).unwrap_err(), "absent");
        assert_eq!(req.context.tool_result, result);
    }

    #[test]
    fn symbol_slicing_uses_exact_spans_and_flags_fallback_or_capped_symbols() {
        use open_deveco_core::OutlineSymbol;

        let mut lines = vec![
            "fn short_fn() {".to_owned(),
            "    let a = 1;".to_owned(),
            "}".to_owned(),
            "fn SISTER_MARKER() {".to_owned(),
            "    let secret = 2;".to_owned(),
            "}".to_owned(),
        ];
        let long_start = (lines.len() + 1) as u32;
        lines.push("fn long_fn() {".to_owned());
        for i in 1..=26 {
            lines.push(format!("    let v{i} = {i};"));
        }
        lines.push("    LONG_TAIL_OK".to_owned());
        lines.push("}".to_owned());
        let long_end = lines.len() as u32;

        let giant_start = (lines.len() + 1) as u32;
        lines.push("fn giant_fn() {".to_owned());
        for i in 1..=220 {
            lines.push(format!("    let g{i} = {i};"));
        }
        lines.push("    GIANT_DROPPED_TAIL".to_owned());
        lines.push("}".to_owned());
        let giant_end = lines.len() as u32;

        let fallback_start = (lines.len() + 1) as u32;
        lines.push("fn unclosed_eof() {".to_owned());
        lines.push("    EOF_FALLBACK_LINE".to_owned());

        let text = lines.join("\n");
        let symbols = vec![
            OutlineSymbol {
                name: "short_fn".into(),
                kind: "function".into(),
                line: 1,
                depth: 0,
                start_line: Some(1),
                end_line: Some(3),
                range_exact: true,
            },
            OutlineSymbol {
                name: "SISTER_MARKER".into(),
                kind: "function".into(),
                line: 4,
                depth: 0,
                start_line: Some(4),
                end_line: Some(6),
                range_exact: true,
            },
            OutlineSymbol {
                name: "long_fn".into(),
                kind: "function".into(),
                line: long_start,
                depth: 0,
                start_line: Some(long_start),
                end_line: Some(long_end),
                range_exact: true,
            },
            OutlineSymbol {
                name: "giant_fn".into(),
                kind: "function".into(),
                line: giant_start,
                depth: 0,
                start_line: Some(giant_start),
                end_line: Some(giant_end),
                range_exact: true,
            },
            OutlineSymbol {
                name: "unclosed_eof".into(),
                kind: "function".into(),
                line: fallback_start,
                depth: 0,
                start_line: Some(fallback_start),
                end_line: None,
                range_exact: false,
            },
        ];

        let short = slice_symbol_span(&text, &symbols[0], &symbols).unwrap();
        assert_eq!(short.0, 1);
        assert_eq!(short.1, 3);
        assert_eq!(short.3, None);
        assert!(!short.2.contains("SISTER_MARKER"));
        assert!(short.2.ends_with('}'));

        let long = slice_symbol_span(&text, &symbols[2], &symbols).unwrap();
        assert_eq!(long.0, long_start);
        assert_eq!(long.1, long_end);
        assert_eq!(long.3, None);
        assert!(long.2.contains("LONG_TAIL_OK"));
        assert_eq!(long.2.lines().count(), (long_end - long_start + 1) as usize);

        let giant = slice_symbol_span(&text, &symbols[3], &symbols).unwrap();
        assert_eq!(giant.0, giant_start);
        assert_eq!(giant.1, giant_start + SYMBOL_MAX_LINES as u32 - 1);
        assert_eq!(
            giant.3,
            Some(SymbolNotice {
                fallback: false,
                truncated: true,
            })
        );
        assert!(!giant.2.contains("GIANT_DROPPED_TAIL"));

        let fallback = slice_symbol_span(&text, &symbols[4], &symbols).unwrap();
        assert_eq!(fallback.0, fallback_start);
        assert_eq!(fallback.1, fallback_start + 1);
        assert_eq!(
            fallback.3,
            Some(SymbolNotice {
                fallback: true,
                truncated: false,
            })
        );
        assert!(fallback.2.contains("EOF_FALLBACK_LINE"));
    }

    #[test]
    fn canonical_symbol_identity_separates_modules_deduplicates_exact_and_normalizes_external() {
        use open_deveco_core::{ModuleInfo, ModuleKind, ProjectInfo};

        let project = ProjectInfo {
            arkui_x: None,
            name: "app".into(),
            root: PathBuf::from("/ws/app"),
            bundle_name: None,
            modules: vec![
                ModuleInfo {
                    name: "app".into(),
                    kind: ModuleKind::Entry,
                    root: PathBuf::from("/ws/app"),
                    targets: vec![],
                    abilities: vec![],
                    device_types: vec![],
                },
                ModuleInfo {
                    name: "entry".into(),
                    kind: ModuleKind::Entry,
                    root: PathBuf::from("/ws/app/entry"),
                    targets: vec![],
                    abilities: vec![],
                    device_types: vec![],
                },
                ModuleInfo {
                    name: "feature".into(),
                    kind: ModuleKind::Hsp,
                    root: PathBuf::from("/ws/app/feature"),
                    targets: vec![],
                    abilities: vec![],
                    device_types: vec![],
                },
            ],
            products: vec![],
            build_modes: vec![],
        };

        let (entry_mod, entry_disp, entry_canon) = resolve_symbol_location(
            std::path::Path::new("/ws/app/entry/src/main/ets/pages/Index.ets"),
            &project,
        );
        assert_eq!(entry_mod.as_deref(), Some("entry"));
        assert_eq!(entry_disp, "entry/src/main/ets/pages/Index.ets");
        assert_eq!(entry_canon, "entry/src/main/ets/pages/Index.ets");

        let (feat_mod, feat_disp, feat_canon) = resolve_symbol_location(
            std::path::Path::new("/ws/app/feature/src/main/ets/pages/Index.ets"),
            &project,
        );
        assert_eq!(feat_mod.as_deref(), Some("feature"));
        assert_eq!(feat_disp, "feature/src/main/ets/pages/Index.ets");
        assert_eq!(feat_canon, "feature/src/main/ets/pages/Index.ets");

        let (ext_mod, ext_disp, ext_canon) =
            resolve_symbol_location(std::path::Path::new("/external/shared/Index.ets"), &project);
        assert_eq!(ext_mod, None);
        assert_eq!(ext_disp, "/external/shared/Index.ets");
        assert_eq!(ext_canon, "/external/shared/Index.ets");

        let mut chat = Chat::default();
        let entry_item = Item {
            id: format!("symbol:{entry_canon}#method:build:10:10-14"),
            title: format!("@symbol build · {entry_disp}:10-14"),
            source: Source::Text("build() { ENTRY_373 }".into()),
            module: entry_mod,
            notice: None,
        };
        let feature_item = Item {
            id: format!("symbol:{feat_canon}#method:build:10:10-14"),
            title: format!("@symbol build · {feat_disp}:10-14"),
            source: Source::Text("build() { FEATURE_373 }".into()),
            module: feat_mod,
            notice: None,
        };
        let mut entry_refresh = entry_item.clone();
        entry_refresh.source = Source::Text("build() { ENTRY_REFRESHED_373 }".into());

        attach(&mut chat, entry_item.clone());
        attach(&mut chat, feature_item.clone());
        attach(&mut chat, entry_refresh);
        assert_eq!(chat.attachments.len(), 2);
        assert_eq!(
            chat.attachments[0].source,
            Source::Text("build() { ENTRY_REFRESHED_373 }".into())
        );

        let services = crate::services::default_services();
        let cancel = AtomicBool::new(false);
        let mut req = AiRequest::default();
        let empty_buffers = HashMap::new();
        let empty_hidden = BTreeSet::new();
        resolve(
            &mut req,
            chat.attachments.clone(),
            &ResolveEnv {
                local: None,
                live_buffers: &empty_buffers,
                hidden_tools: &empty_hidden,
                services: &services,
                cancel: &cancel,
                too_large: "limit",
                unavailable: "absent",
                disabled_read_file: "read_file disabled",
                disabled_list_tree: "list_directory_tree disabled",
            },
        )
        .unwrap();
        assert!(
            req.context
                .tool_result
                .contains("[entry] @symbol build · entry/src/main/ets/pages/Index.ets:10-14\nbuild() { ENTRY_REFRESHED_373 }")
        );
        assert!(
            req.context
                .tool_result
                .contains("[feature] @symbol build · feature/src/main/ets/pages/Index.ets:10-14\nbuild() { FEATURE_373 }")
        );

        chat.attachments.retain(|a| a.id != entry_item.id);
        assert_eq!(chat.attachments, vec![feature_item]);
    }

    struct WorkspaceGateFiles {
        root: PathBuf,
        read_paths: std::sync::Mutex<Vec<String>>,
    }

    impl open_deveco_core::mcp::AgentSession for WorkspaceGateFiles {
        fn tools(&self) -> Vec<open_deveco_core::ai::McpTool> {
            vec![]
        }

        fn call(
            &self,
            name: &str,
            arguments: &str,
            cancel: &AtomicBool,
        ) -> open_deveco_core::CoreResult<String> {
            assert!(!cancel.load(Ordering::Acquire));
            assert_eq!(name, "read_file");
            let args: serde_json::Value = serde_json::from_str(arguments).unwrap();
            let rel = args["path"].as_str().unwrap_or("");
            self.read_paths.lock().unwrap().push(rel.to_owned());
            if !workspace_read_allowed(&self.root, rel) {
                return Err(open_deveco_core::CoreError::ProcessFailed(
                    "Invalid or protected relative file path".into(),
                ));
            }
            let disk = std::fs::read_to_string(self.root.join(rel))
                .map_err(|e| open_deveco_core::CoreError::ProcessFailed(e.to_string()))?;
            if disk.contains('\0') {
                return Err(open_deveco_core::CoreError::ProcessFailed(
                    "Not a supported text document".into(),
                ));
            }
            Ok(serde_json::json!({"text": disk}).to_string())
        }

        fn poll(
            &self,
            _: &mut dyn FnMut() -> open_deveco_core::mcp::View,
        ) -> Option<open_deveco_core::mcp::Approval> {
            None
        }

        fn decide(&self, _: u64, _: bool) {
            panic!("unexpected permission request")
        }

        fn stop(&self) {}
    }

    #[test]
    fn unsaved_file_mentions_prefer_live_buffers_clean_reads_disk_and_protected_fail() {
        use open_deveco_core::{LanguageId, ModuleInfo, ModuleKind};

        let holder = tempfile::tempdir().unwrap();
        let root = holder.path().join("workspace");
        let outside = holder.path().join("outside");
        std::fs::create_dir_all(root.join("entry/src")).unwrap();
        std::fs::create_dir_all(root.join("secrets")).unwrap();
        std::fs::create_dir_all(root.join("node_modules/pkg")).unwrap();
        std::fs::create_dir_all(&outside).unwrap();

        let disk_source = root.join("entry/src/Index.ets");
        let dotenv_path = root.join(".env");
        let local_props_path = root.join("local.properties");
        let signing_path = root.join("signing-configs.json5");
        let secret_path = root.join("secrets/token.txt");
        let pem_path = root.join("cert.pem");
        let nm_path = root.join("node_modules/pkg/index.js");
        let root_profile_path = root.join("build-profile.json5");
        let module_profile_path = root.join("entry/build-profile.json5");
        let outside_secret = outside.join("secret_outside.txt");

        std::fs::write(&disk_source, "DISK_SAVED_V1").unwrap();
        std::fs::write(&dotenv_path, "DOTENV_DISK_SECRET").unwrap();
        std::fs::write(&local_props_path, "sdk.dir=/secret").unwrap();
        std::fs::write(&signing_path, r#"{"password":"secret"}"#).unwrap();
        std::fs::write(&secret_path, "API_SECRET").unwrap();
        std::fs::write(&pem_path, "PRIVATE_PEM").unwrap();
        std::fs::write(&nm_path, "PKG_CODE").unwrap();
        std::fs::write(&root_profile_path, r#"{"app":{}}"#).unwrap();
        std::fs::write(&module_profile_path, r#"{"apiType":"stageMode"}"#).unwrap();
        std::fs::write(&outside_secret, "OUTSIDE_SECRET").unwrap();

        let base_entries = vec![
            (
                disk_source.clone(),
                "entry/src/Index.ets".into(),
                "DISK_SAVED_V1".into(),
                false,
            ),
            (
                dotenv_path,
                ".env".into(),
                "DIRTY_SECRET_DOTENV".into(),
                true,
            ),
            (
                local_props_path,
                "local.properties".into(),
                "DIRTY_SECRET_PROPS".into(),
                true,
            ),
            (
                signing_path,
                "signing-configs.json5".into(),
                "DIRTY_SECRET_SIGNING".into(),
                true,
            ),
            (
                secret_path,
                "secrets/token.txt".into(),
                "DIRTY_SECRET_TOKEN".into(),
                true,
            ),
            (pem_path, "cert.pem".into(), "DIRTY_SECRET_PEM".into(), true),
            (
                nm_path,
                "node_modules/pkg/index.js".into(),
                "DIRTY_SECRET_NM".into(),
                true,
            ),
            (
                root_profile_path,
                "build-profile.json5".into(),
                "DIRTY_SECRET_ROOT_PROFILE".into(),
                true,
            ),
            (
                module_profile_path,
                "entry/build-profile.json5".into(),
                "// DIRTY_SECRET_COMMENT\n{\"signing\":{\"password\":\"leak\"}}".into(),
                true,
            ),
            (
                outside_secret.clone(),
                "../outside/secret_outside.txt".into(),
                "DIRTY_SECRET_OUTSIDE".into(),
                true,
            ),
        ];

        #[cfg(unix)]
        let entries = {
            let mut list = base_entries;
            let symlink_path = root.join("entry/leak.ets");
            std::os::unix::fs::symlink(&outside_secret, &symlink_path).unwrap();
            list.push((
                symlink_path,
                "entry/leak.ets".into(),
                "DIRTY_SECRET_SYMLINK".into(),
                true,
            ));
            list
        };
        #[cfg(not(unix))]
        let entries = base_entries;

        let files = entries
            .into_iter()
            .map(
                |(full_path, rel, content, dirty): (PathBuf, String, String, bool)| FileEntry {
                    display_name: full_path
                        .file_name()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .into_owned()
                        .into(),
                    full_path,
                    path: rel.into(),
                    language: LanguageId::ArkTs,
                    content: Some(content.into()),
                    dirty,
                    pinned: false,
                },
            )
            .collect();
        let mut ide = IdeState {
            screen: AppScreen::Workspace,
            project: open_deveco_core::ProjectInfo {
                arkui_x: None,
                name: "app".into(),
                root: root.clone(),
                bundle_name: None,
                modules: vec![ModuleInfo {
                    name: "entry".into(),
                    kind: ModuleKind::Entry,
                    root: root.join("entry"),
                    targets: vec![],
                    abilities: vec![],
                    device_types: vec![],
                }],
                products: Vec::new(),
                build_modes: Vec::new(),
            },
            files,
            ..Default::default()
        };
        let update_file = |ide: &mut IdeState, rel: &str, text: &str, dirty: bool| {
            if let Some(entry) = ide.files.iter_mut().find(|file| {
                relative_posix_path(&ide.project.root, &file.full_path).as_deref() == Some(rel)
            }) {
                entry.content = Some(text.to_owned().into());
                entry.dirty = dirty;
            }
        };

        // 1. Workspace file filter never surfaces protected, hidden, secret, or symlinked files.
        let offered: Vec<String> = ide
            .files
            .iter()
            .filter_map(|file| {
                let rel = relative_posix_path(&ide.project.root, &file.full_path)?;
                workspace_file_allowed_in_state(&ide, &rel, &file.full_path).then_some(rel)
            })
            .collect();
        assert!(offered.contains(&"entry/src/Index.ets".to_owned()));
        assert!(offered.contains(&"entry/build-profile.json5".to_owned()));
        for blocked in [
            ".env",
            "local.properties",
            "signing-configs.json5",
            "secrets/token.txt",
            "cert.pem",
            "node_modules/pkg/index.js",
            "build-profile.json5",
            "../outside/secret_outside.txt",
            "entry/leak.ets",
        ] {
            assert!(!offered.contains(&blocked.to_owned()), "leaked {blocked}");
        }

        let services = crate::services::default_services();
        let cancel = AtomicBool::new(false);
        let gate = Arc::new(WorkspaceGateFiles {
            root: root.clone(),
            read_paths: Default::default(),
        });
        let local: agent::Local = gate.clone();

        // 2. Clean file reads saved disk content.
        assert_eq!(inspect_live_buffer(&ide, "entry/src/Index.ets"), None);
        let attachment = vec![Item::new(
            "@file entry/src/Index.ets",
            Source::File("entry/src/Index.ets".into()),
        )];
        let live_clean = capture_live_buffers_in_state(&ide, &attachment);
        assert!(live_clean.is_empty());
        let mut req = AiRequest::default();
        let empty_hidden = BTreeSet::new();
        let resolve_with =
            |req: &mut AiRequest, items: Vec<Item>, live_buffers: &HashMap<String, LiveBuffer>| {
                resolve(
                    req,
                    items,
                    &ResolveEnv {
                        local: Some(&local),
                        live_buffers,
                        hidden_tools: &empty_hidden,
                        services: &services,
                        cancel: &cancel,
                        too_large: "too large",
                        unavailable: "unavailable",
                        disabled_read_file: "read_file disabled",
                        disabled_list_tree: "list_directory_tree disabled",
                    },
                )
            };
        resolve_with(&mut req, attachment.clone(), &live_clean).unwrap();
        assert!(req.context.tool_result.contains("DISK_SAVED_V1"));

        // 3. Unsaved dirty edits (including edits made AFTER creating attachment) are preferred over disk.
        update_file(&mut ide, "entry/src/Index.ets", "LIVE_BUFFER_V2", true);
        assert_eq!(
            inspect_live_buffer(&ide, "entry/src/Index.ets"),
            Some(LiveBuffer::Ready("LIVE_BUFFER_V2".into()))
        );
        update_file(&mut ide, "entry/src/Index.ets", "LIVE_BUFFER_V3", true);
        let live_dirty = capture_live_buffers_in_state(&ide, &attachment);
        let mut req = AiRequest::default();
        resolve_with(&mut req, attachment.clone(), &live_dirty).unwrap();
        assert!(req.context.tool_result.contains("LIVE_BUFFER_V3"));
        assert!(!req.context.tool_result.contains("DISK_SAVED_V1"));
        assert!(!req.context.tool_result.contains("LIVE_BUFFER_V2"));
        assert!(
            gate.read_paths
                .lock()
                .unwrap()
                .iter()
                .filter(|p| p.as_str() == "entry/src/Index.ets")
                .count()
                >= 2
        );

        // 4. Saving cleans the buffer and resumes reading from disk.
        std::fs::write(&disk_source, "DISK_SAVED_V4").unwrap();
        update_file(&mut ide, "entry/src/Index.ets", "DISK_SAVED_V4", false);
        assert_eq!(inspect_live_buffer(&ide, "entry/src/Index.ets"), None);
        let live_saved = capture_live_buffers_in_state(&ide, &attachment);
        let mut req = AiRequest::default();
        resolve_with(&mut req, attachment.clone(), &live_saved).unwrap();
        assert!(req.context.tool_result.contains("DISK_SAVED_V4"));

        // 5. Oversized, NUL-binary, or whitespace dirty buffers fail instead of silently falling back to disk.
        update_file(
            &mut ide,
            "entry/src/Index.ets",
            &"X".repeat(MAX_BYTES + 1),
            true,
        );
        assert_eq!(
            inspect_live_buffer(&ide, "entry/src/Index.ets"),
            Some(LiveBuffer::TooLarge)
        );
        let err = resolve_with(
            &mut AiRequest::default(),
            attachment.clone(),
            &capture_live_buffers_in_state(&ide, &attachment),
        )
        .unwrap_err();
        assert_eq!(err, "too large");

        update_file(&mut ide, "entry/src/Index.ets", "bad\0binary", true);
        assert_eq!(
            inspect_live_buffer(&ide, "entry/src/Index.ets"),
            Some(LiveBuffer::Invalid)
        );
        assert!(
            resolve_with(
                &mut AiRequest::default(),
                attachment.clone(),
                &capture_live_buffers_in_state(&ide, &attachment),
            )
            .is_err()
        );

        update_file(&mut ide, "entry/src/Index.ets", "   \n  ", true);
        assert!(
            resolve_with(
                &mut AiRequest::default(),
                attachment.clone(),
                &capture_live_buffers_in_state(&ide, &attachment),
            )
            .is_err()
        );

        // 6. Protected, secret, hidden, and symlink dirty buffers NEVER bypass workspace protection.
        for protected in [
            ".env",
            "local.properties",
            "signing-configs.json5",
            "secrets/token.txt",
            "cert.pem",
            "node_modules/pkg/index.js",
            "build-profile.json5",
            "../outside/secret_outside.txt",
            "entry/leak.ets",
        ] {
            assert_eq!(inspect_live_buffer(&ide, protected), None, "{protected}");
            let items = vec![Item::new(
                format!("@file {protected}"),
                Source::File(protected.into()),
            )];
            let captured = capture_live_buffers_in_state(&ide, &items);
            assert!(captured.is_empty(), "{protected}");
            let mut req = AiRequest::default();
            assert!(
                resolve_with(&mut req, items, &captured).is_err(),
                "{protected}"
            );
            assert!(!req.context.tool_result.contains("DIRTY_SECRET_"));
        }

        // Dirty module build-profile.json5 never overrides MCP sanitization with raw dirty secrets/comments.
        assert_eq!(inspect_live_buffer(&ide, "entry/build-profile.json5"), None);
        let profile_items = vec![Item::new(
            "@file entry/build-profile.json5",
            Source::File("entry/build-profile.json5".into()),
        )];
        let mut req = AiRequest::default();
        resolve_with(
            &mut req,
            profile_items.clone(),
            &capture_live_buffers_in_state(&ide, &profile_items),
        )
        .unwrap();
        assert!(!req.context.tool_result.contains("DIRTY_SECRET_COMMENT"));
        assert!(!req.context.tool_result.contains("leak"));
        assert!(req.context.tool_result.contains("stageMode"));
    }

    #[test]
    fn resolve_detailed_attributes_exact_failed_item_across_read_oversized_nul_and_empty_failures()
    {
        let services = crate::services::default_services();
        let cancel = AtomicBool::new(false);
        let empty_buffers = HashMap::new();

        struct ReadResultSession;
        impl open_deveco_core::mcp::AgentSession for ReadResultSession {
            fn tools(&self) -> Vec<open_deveco_core::ai::McpTool> {
                Vec::new()
            }
            fn call(
                &self,
                name: &str,
                args: &str,
                _: &AtomicBool,
            ) -> open_deveco_core::CoreResult<String> {
                assert_eq!(name, "read_file");
                let path = serde_json::from_str::<serde_json::Value>(args).unwrap()["path"]
                    .as_str()
                    .unwrap_or("")
                    .to_owned();
                match path.as_str() {
                    "entry/ok.ets" => Ok("valid source".into()),
                    "entry/broken.ets" => Err(open_deveco_core::CoreError::ProcessFailed(
                        "Permission denied".into(),
                    )),
                    "entry/nul.ets" => Ok("bad\0disk".into()),
                    "entry/huge.ets" => Ok("A".repeat(MAX_BYTES + 1)),
                    _ => Err(open_deveco_core::CoreError::NotImplemented("read_file")),
                }
            }
            fn poll(
                &self,
                _: &mut dyn FnMut() -> open_deveco_core::mcp::View,
            ) -> Option<open_deveco_core::mcp::Approval> {
                None
            }
            fn decide(&self, _: u64, _: bool) {}
            fn stop(&self) {}
        }

        let local: agent::Local = Arc::new(ReadResultSession);
        let empty_hidden = BTreeSet::new();
        let env = ResolveEnv {
            local: Some(&local),
            live_buffers: &empty_buffers,
            hidden_tools: &empty_hidden,
            services: &services,
            cancel: &cancel,
            too_large: "Context exceeds limit",
            unavailable: "Context unavailable",
            disabled_read_file: "read_file disabled",
            disabled_list_tree: "list_directory_tree disabled",
        };

        // 1. Valid file + unreadable file identifies the unreadable file without partial append.
        let mut req = AiRequest::default();
        let err = resolve_detailed(
            &mut req,
            vec![
                Item::new("@file entry/ok.ets", Source::File("entry/ok.ets".into())),
                Item::new(
                    "@file entry/broken.ets",
                    Source::File("entry/broken.ets".into()),
                ),
            ],
            &env,
        )
        .unwrap_err();
        assert!(!err.cancelled);
        assert_eq!(err.item_id.as_deref(), Some("@file entry/broken.ets"));
        assert_eq!(err.item_title.as_deref(), Some("@file entry/broken.ets"));
        assert_eq!(
            err.display_message(),
            "process failed: Permission denied · @file entry/broken.ets"
        );
        assert!(req.context.tool_result.is_empty());

        // 2. Oversized file identifies the oversized item.
        let err = resolve_detailed(
            &mut AiRequest::default(),
            vec![
                Item::new("@file entry/ok.ets", Source::File("entry/ok.ets".into())),
                Item::new(
                    "@file entry/huge.ets",
                    Source::File("entry/huge.ets".into()),
                ),
            ],
            &env,
        )
        .unwrap_err();
        assert_eq!(err.item_id.as_deref(), Some("@file entry/huge.ets"));
        assert_eq!(
            err.display_message(),
            "Context exceeds limit · @file entry/huge.ets"
        );

        // 3. Empty build log fails naming @build-log.
        let err = resolve_detailed(
            &mut AiRequest::default(),
            vec![Item::new("@build-log", Source::Text("   \n".into()))],
            &env,
        )
        .unwrap_err();
        assert_eq!(err.item_id.as_deref(), Some("@build-log"));
        assert_eq!(err.display_message(), "Context unavailable · @build-log");

        // 4. NUL byte disk content fails naming the bad file.
        let err = resolve_detailed(
            &mut AiRequest::default(),
            vec![Item::new(
                "@file entry/nul.ets",
                Source::File("entry/nul.ets".into()),
            )],
            &env,
        )
        .unwrap_err();
        assert_eq!(err.item_id.as_deref(), Some("@file entry/nul.ets"));
        assert_eq!(
            err.display_message(),
            "Context unavailable · @file entry/nul.ets"
        );

        // 5. Cancellation clears item attribution.
        cancel.store(true, Ordering::Release);
        let err = resolve_detailed(
            &mut AiRequest::default(),
            vec![Item::new(
                "@file entry/ok.ets",
                Source::File("entry/ok.ets".into()),
            )],
            &env,
        )
        .unwrap_err();
        assert!(err.cancelled);
        assert_eq!(err.item_id, None);
    }

    #[test]
    fn resolve_detailed_enforces_hidden_mcp_tools_without_calling_session_or_live_buffers() {
        use std::sync::atomic::AtomicUsize;
        let services = crate::services::default_services();
        let cancel = AtomicBool::new(false);
        let calls = Arc::new(AtomicUsize::new(0));

        struct SpySession(Arc<AtomicUsize>);
        impl open_deveco_core::mcp::AgentSession for SpySession {
            fn tools(&self) -> Vec<open_deveco_core::ai::McpTool> {
                Vec::new()
            }
            fn call(
                &self,
                _: &str,
                _: &str,
                _: &AtomicBool,
            ) -> open_deveco_core::CoreResult<String> {
                self.0.fetch_add(1, Ordering::AcqRel);
                Ok("should never be called".into())
            }
            fn poll(
                &self,
                _: &mut dyn FnMut() -> open_deveco_core::mcp::View,
            ) -> Option<open_deveco_core::mcp::Approval> {
                None
            }
            fn decide(&self, _: u64, _: bool) {}
            fn stop(&self) {}
        }

        let local: agent::Local = Arc::new(SpySession(calls.clone()));
        let mut live_buffers = HashMap::new();
        live_buffers.insert(
            "entry/Index.ets".to_owned(),
            LiveBuffer::Ready("UNSAVED_SECRET_MUST_NOT_BYPASS".into()),
        );

        let hidden_file: BTreeSet<String> = ["read_file".to_owned()].into_iter().collect();
        let err = resolve_detailed(
            &mut AiRequest::default(),
            vec![Item::new(
                "@file entry/Index.ets",
                Source::File("entry/Index.ets".into()),
            )],
            &ResolveEnv {
                local: Some(&local),
                live_buffers: &live_buffers,
                hidden_tools: &hidden_file,
                services: &services,
                cancel: &cancel,
                too_large: "limit",
                unavailable: "unavailable",
                disabled_read_file: "MCP tool read_file is disabled",
                disabled_list_tree: "MCP tool list_directory_tree is disabled",
            },
        )
        .unwrap_err();
        assert_eq!(err.item_id.as_deref(), Some("@file entry/Index.ets"));
        assert!(err.display_message().contains("read_file"));
        assert_eq!(calls.load(Ordering::Acquire), 0);

        let hidden_folder: BTreeSet<String> =
            ["list_directory_tree".to_owned()].into_iter().collect();
        let err = resolve_detailed(
            &mut AiRequest::default(),
            vec![Item::new("@folder entry", Source::Folder("entry".into()))],
            &ResolveEnv {
                local: Some(&local),
                live_buffers: &live_buffers,
                hidden_tools: &hidden_folder,
                services: &services,
                cancel: &cancel,
                too_large: "limit",
                unavailable: "unavailable",
                disabled_read_file: "MCP tool read_file is disabled",
                disabled_list_tree: "MCP tool list_directory_tree is disabled",
            },
        )
        .unwrap_err();
        assert_eq!(err.item_id.as_deref(), Some("@folder entry"));
        assert!(err.display_message().contains("list_directory_tree"));
        assert_eq!(calls.load(Ordering::Acquire), 0);
    }
}
