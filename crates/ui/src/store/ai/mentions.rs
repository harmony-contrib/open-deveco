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
    pub title: String,
    pub source: Source,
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
    if let Some(index) = pane_file_index(split_focused())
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
    Choice::Attach(Item {
        title: format!("@{kind}"),
        source: Source::Text(data),
    })
}

fn targets(kind: &str, query: &str) -> Vec<Choice> {
    let mut out = Vec::new();
    let mut attach = |value: &str, source: Source| {
        out.push(Choice::Attach(Item {
            title: format!("@{kind} {value}"),
            source,
        }))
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
                let label = path.file_name().unwrap_or_default().to_string_lossy();
                for symbol in project::outline_symbols()
                    .into_iter()
                    .filter(|s| fuzzy(&s.name, query))
                    .take(12)
                {
                    let start = symbol.line.saturating_sub(1) as usize;
                    let block = text
                        .lines()
                        .skip(start)
                        .take(20)
                        .collect::<Vec<_>>()
                        .join("\n");
                    attach(
                        &format!("{} · {label}:{}", symbol.name, symbol.line),
                        Source::Text(block),
                    )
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
    if !c.attachments.iter().any(|m| m.title == item.title) {
        c.attachments.push(item);
    }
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
                if task != Task::Component && c.context == Context::None && c.attachments.is_empty()
                {
                    c.context = Context::File
                }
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
            return Err(format!("{unavailable} · {}", item.title));
        }
        if request.context.code.len()
            + request.context.tool_result.len()
            + data.len()
            + item.title.len()
            + value.len()
            + 3
            > MAX_BYTES
        {
            return Err(too_large.to_owned());
        }
        writeln!(&mut data, "\n{}\n{}", item.title, value).expect("writing to a string");
    }
    request.context.tool_result.push_str(&data);
    Ok(())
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
            Item {
                title: "@folder entry".into(),
                source: Source::Folder("entry".into()),
            },
            Item {
                title: "@file entry/main.ets".into(),
                source: Source::File("entry/main.ets".into()),
            },
            Item {
                title: "@problems".into(),
                source: Source::Text("missing symbol".into()),
            },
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
}
