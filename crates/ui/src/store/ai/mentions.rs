//! Explicit chat attachments. Resolve only chosen sources and keep them
//! separate from the conversation transcript.
use super::*;
use std::{collections::BTreeSet, path::PathBuf};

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

#[derive(Clone)]
pub(crate) enum Choice {
    Command(Task),
    Category(&'static str),
    Attach(Item),
}

pub(crate) fn suffix(prompt: &str) -> Option<(usize, &str)> {
    if prompt.starts_with('/') && !prompt.contains(char::is_whitespace) {
        return Some((0, prompt));
    }
    let index = prompt.rfind('@')?;
    if index > 0 && !prompt[..index].ends_with(char::is_whitespace) {
        return None;
    }
    let word = &prompt[index..];
    (!word.contains('\n')).then_some((index, word))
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
    let mut attach = |value: &str, source: Source| {
        out.push(Choice::Attach(Item::new(
            format!("@{kind} {value}"),
            source,
        )))
    };
    match kind {
        "file" | "git-diff" => {
            for (name, path) in relative_files()
                .filter(|(name, _)| fuzzy(name, query))
                .filter(|(_, path)| kind == "file" || git::path_status(path).is_some())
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
                    if fuzzy(folder, query) {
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
        "docs" if !query.is_empty() => attach(query, Source::Docs(query.to_owned())),
        _ => {}
    }
    out
}

// The Add Context menu owns its search text. It must never parse or
// replace a draft's unfinished @mention or slash command.
pub(crate) fn context_items(docs: bool, query: &str) -> Vec<Item> {
    targets(if docs { "docs" } else { "file" }, query.trim())
        .into_iter()
        .filter_map(|choice| match choice {
            Choice::Attach(item) => Some(item),
            _ => None,
        })
        .collect()
}

pub(crate) fn attach(c: &mut Chat, item: Item) {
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
    if word.starts_with('/') {
        return COMMANDS
            .into_iter()
            .filter(|(cmd, _)| cmd.starts_with(word))
            .map(|(_, task)| Choice::Command(task))
            .collect();
    }
    let raw = &word[1..];
    if let Some((kind, q)) = raw.split_once(' ') {
        return targets(kind, q.trim());
    }
    let mut choices = KINDS
        .into_iter()
        .filter(|k| fuzzy(k, raw))
        .map(Choice::Category)
        .collect::<Vec<_>>();
    if choices.is_empty() && !raw.is_empty() {
        choices = targets("file", raw)
    }
    choices
}

pub(crate) fn pick(choice: &Choice) {
    let prompt = chat().with_untracked(|s| s.prompt.clone());
    let Some((at, _)) = suffix(&prompt) else {
        return;
    };
    let mut prefix = prompt[..at].to_owned();
    let mut choice = choice.clone();
    if let Choice::Category(kind @ ("problems" | "build-log")) = choice {
        let Some(entry) = targets(kind, "").into_iter().next() else {
            return;
        };
        choice = entry;
    }
    chat().update(|c| {
        match choice {
            Choice::Category(kind) => prefix.push_str(&format!("@{kind} ")),
            Choice::Command(task) => {
                c.task = task;
                c.error.clear();
            }
            Choice::Attach(item) => attach(c, item),
        }
        c.prompt = prefix;
    })
}

pub(super) fn resolve(
    request: &mut AiRequest,
    items: Vec<Item>,
    local: Option<&agent::Local>,
    services: &open_deveco_core::AppServices,
    cancel: &AtomicBool,
    too_large: &str,
    unavailable: &str,
) -> Result<(), String> {
    use std::fmt::Write;
    let mut data = String::new();
    for item in items {
        if cancel.load(Ordering::Acquire) {
            return Err(unavailable.to_owned());
        }
        let header = item.prompt_header();
        let value = match item.source {
            Source::Text(text) => text,
            Source::Screenshot(device) => {
                use base64::Engine as _;
                if request.context.screenshot.is_some() {
                    return Err(too_large.to_owned());
                }
                let screen = services
                    .device
                    .take_screenshot(&device)
                    .map_err(|e| e.to_string())?;
                if screen.png.len() > 768 * 1024 {
                    return Err(too_large.to_owned());
                }
                request.context.screenshot =
                    Some(base64::engine::general_purpose::STANDARD.encode(&screen.png));
                continue;
            }
            Source::File(_) | Source::Folder(_) => {
                let (tool, path) = match item.source {
                    Source::File(p) => ("read_file", p),
                    Source::Folder(p) => ("list_directory_tree", p),
                    _ => unreachable!(),
                };
                let params = serde_json::json!({"path":path}).to_string();
                local
                    .ok_or_else(|| unavailable.to_owned())?
                    .call(tool, &params, cancel)
                    .map_err(|e| e.to_string())?
            }
            Source::Patch(root, rel) => services
                .project
                .git_diff_file(&root, &rel, None)
                .map_err(|e| e.to_string())?,
            Source::Docs(query) => services
                .lsp
                .api_reference(&query)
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
        };
        if value.trim().is_empty() {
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
        writeln!(&mut data, "\n{}\n{}", header, value).expect("writing to a string");
    }
    request.context.tool_result.push_str(&data);
    Ok(())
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
        let attach = |req: &mut AiRequest| {
            resolve(
                req,
                items.clone(),
                Some(&local),
                &services,
                &cancel,
                "limit",
                "absent",
            )
        };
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
        resolve(
            &mut req,
            chat.attachments.clone(),
            None,
            &services,
            &cancel,
            "limit",
            "absent",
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
}
