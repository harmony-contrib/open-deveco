//! One pointer may inspect either pane without switching the active editor.
use super::*;
use crate::plugins::EditorTarget;
use nsh_base::editor::{EditorPosition, EditorSelection};
use std::{cell::RefCell, time::Duration};

fn system_resource(text: &str, pos: TextPosition) -> Option<&str> {
    static RE: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r#"\$r\(\s*['"](?P<name>sys\.[\w]+\.[\w.-]+)['"]\s*\)"#).unwrap()
    });
    let (left, _) = cursor_parts(text, pos.line, pos.column)?;
    let line = text.lines().nth(pos.line as usize)?;
    RE.captures_iter(line).find_map(|caps| {
        let key = caps.name("name")?;
        (key.start() <= left.len() && left.len() < key.end()).then(|| key.as_str())
    })
}

// Only identifiers and dotted access are safe to evaluate in a debug session.
fn hover_name(text: &str, line: u32, column: u32) -> Option<String> {
    let (left, right) = cursor_parts(text, line, column)?;
    if !is_symbol_char(right.chars().next()?) {
        return None;
    }
    let prefix = left.rsplit(|c| !is_symbol_char(c) && c != '.').next()?;
    let suffix = right.split(|c| !is_symbol_char(c)).next()?;
    let name = format!("{prefix}{suffix}");
    name.split('.')
        .all(|part| part.starts_with(|ch: char| ch.is_alphabetic() || matches!(ch, '_' | '$')))
        .then_some(name)
}

/// Dotted identifier at a zero-based source position, allowing the caret to
/// sit immediately after the last character.
pub(crate) fn expression_in_source(text: &str, line: u32, column: u32) -> Option<String> {
    hover_name(text, line, column).or_else(|| {
        column
            .checked_sub(1)
            .and_then(|column| hover_name(text, line, column))
    })
}

pub(crate) fn hover_name_at_cursor() -> Option<String> {
    let (_, text) = active_file_snapshot()?;
    let (line1, col1) = editor_cursor_pos();
    let line0 = line1.saturating_sub(1);
    let col0 = col1.saturating_sub(1);
    expression_in_source(&text, line0, col0)
}

fn lsp_position(mut pos: TextPosition, source: &str) -> TextPosition {
    if pos.line == 0 && source.starts_with('\u{feff}') {
        pos.column += 1;
    }
    pos
}

fn current(split: impl Into<GroupId>, index: usize, source: &SharedString) -> bool {
    let split = split.into();
    pane_file_index(split) == Some(index)
        && state().with(|s| {
            s.screen == AppScreen::Workspace
                && s.files
                    .get(index)
                    .and_then(|f| f.content.as_deref())
                    .is_some_and(|text| std::ptr::eq(text, source.as_str()))
        })
}

pub(crate) fn request_pane_hover(
    split: impl Into<GroupId>,
    line: u32,
    column: u32,
    diagnostics: &[String],
    page_x: f32,
    page_y: f32,
) {
    if crate::modals::is_open()
        || state().with_untracked(|s| s.hover_tooltip.as_ref().is_some_and(|tip| tip.doc_pinned))
    {
        return;
    }
    cancel_exit(false);
    let split = split.into();
    let Some(index) = pane_file_index(split) else {
        return;
    };
    let Some(file) = plugin_file(index) else {
        return;
    };
    let Some(source) = file.content else { return };
    let position = TextPosition { line, column };
    let pos = lsp_position(position, &source);
    let mut parts: Vec<String> = diagnostics
        .iter()
        .map(|d| d.trim())
        .filter(|d| !d.is_empty())
        .map(str::to_owned)
        .collect();
    let has_diagnostics = !parts.is_empty();
    let context = state().with_untracked(|s| {
        let snap = s.debug_snapshot.as_ref()?;
        Some((
            snap.session_id.clone(),
            snap.selected_frame_id?,
            snap.revision,
        ))
    });
    let debug = context.clone();
    let services = app_services();
    let generation = services.plugins.catalog().generation;
    let text = source.clone();
    let root = current_project_root();
    Query::Hover.schedule(
        move |plugins, ticket| {
            if plugins.catalog().generation != generation {
                return Err("registry changed".into());
            }
            let debug_var = debug.and_then(|(id, frame, _)| {
                let expr = hover_name(&text, pos.line, pos.column)?;
                services.dap.hover_variable(&id, frame, &expr).ok()
            });
            if ticket.cancelled() {
                return Err("superseded".into());
            }
            let symbol = symbol_word_at(&text, pos.line, pos.column);
            let mut doc = services
                .lsp
                .documentation(&file.full_path, &text, pos)
                .unwrap_or_else(|e| {
                    log::debug!("Language server documentation: {e}");
                    None
                });
            if doc.is_none()
                && let Some(key) = system_resource(&text, pos)
            {
                match services.project.resolve_resource(&root, key) {
                    Ok(Some(details)) => {
                        doc = Some(open_deveco_core::DocumentationInfo {
                            contents: format!("{key} — {details}"),
                            ..Default::default()
                        })
                    }
                    Err(e) => log::debug!("System resource lookup: {e}"),
                    Ok(None) => {}
                }
            }
            Ok((debug_var, doc, symbol))
        },
        move |result| {
            let Ok((debug_var, doc, symbol)) = result else {
                return;
            };
            if crate::modals::is_open()
                || app_services().plugins.catalog().generation != generation
                || !current(split, index, &source)
            {
                return;
            }
            let mut active_debug_var = None;
            if let Some((id, _, revision)) = context
                && let Some(var) = debug_var
                && state().with_untracked(|s| {
                    s.debug_snapshot
                        .as_ref()
                        .is_some_and(|snap| snap.session_id == id && snap.revision == revision)
                })
            {
                parts.insert(0, format!("{} = {}", var.name, var.value));
                active_debug_var = Some((var, revision));
            }
            if let Some(info) = &doc {
                let body = info.contents.trim();
                if !body.is_empty() && !parts.iter().any(|p| p == body) {
                    parts.push(body.to_owned());
                }
            }
            if parts.is_empty() && active_debug_var.is_none() {
                leave_hover_tooltip();
                return;
            }
            state().update(|s| {
                s.hover_tooltip = Some(HoverTooltip {
                    text: parts.join("\n\n").into(),
                    x: page_x,
                    y: page_y,
                    debug_var: active_debug_var,
                    has_diagnostics,
                    symbol: symbol.map(Into::into),
                    doc: doc.filter(|info| !info.is_empty()),
                    doc_pinned: false,
                    doc_font: 0,
                    doc_back: Vec::new(),
                    doc_forward: Vec::new(),
                    position,
                    split,
                    file: index,
                    source,
                });
            });
        },
    );
}

pub(crate) fn hover_tooltip() -> Option<HoverTooltip> {
    state()
        .with(|s| s.hover_tooltip.clone())
        .filter(|tip| current(tip.split, tip.file, &tip.source))
}

/// Source position of the hovered identifier, one-based for editor navigation.
pub(crate) fn hover_source_location() -> Option<(std::path::PathBuf, u32, u32)> {
    let tip = hover_tooltip()?;
    let path = state().with(|s| s.files.get(tip.file).map(|f| f.full_path.clone()))?;
    Some((
        path,
        tip.position.line.saturating_add(1),
        tip.position.column.saturating_add(1),
    ))
}

// A delayed exit spans the small gap between the hovered word and the
// overlay. Entering the overlay cancels both the exit and any newer query
// that started when the pointer crossed a neighboring line.
#[derive(Default)]
struct Exit {
    timer: Option<Spawned<()>>,
    inside: bool,
}

fn cancel_exit(inside: bool) {
    let timer = crate::projects::local::<RefCell<Exit>>().with_untracked(|exit| {
        let mut exit = exit.borrow_mut();
        exit.inside = inside;
        exit.timer.take()
    });
    if let Some(timer) = timer {
        timer.cancel();
    }
}

pub(crate) fn enter_hover_tooltip() {
    Query::Hover.cancel();
    cancel_exit(true);
}

pub(crate) fn exit_hover_tooltip() {
    cancel_exit(false);
    leave_hover_tooltip();
}

pub(crate) fn leave_hover_tooltip() {
    Query::Hover.cancel();
    let exit = crate::projects::local::<RefCell<Exit>>();
    if state().with_untracked(|s| s.hover_tooltip.as_ref().is_none_or(|tip| tip.doc_pinned))
        || exit.with_untracked(|e| {
            let e = e.borrow();
            e.inside || e.timer.is_some()
        })
    {
        return;
    }
    let timer = crate::plugins::app_owner().run(move || {
        set_timeout(Duration::from_millis(200), move || {
            exit.with_untracked(|e| e.borrow_mut().timer = None);
            state().update(|s| s.hover_tooltip = None);
        })
    });
    exit.with_untracked(|e| e.borrow_mut().timer = Some(timer));
}

pub(crate) fn clear_hover_tooltip() {
    Query::Hover.cancel();
    cancel_exit(false);
    if state().with_untracked(|s| s.hover_tooltip.is_some()) {
        state().update(|s| s.hover_tooltip = None);
    }
}

pub(crate) fn hover_fix() {
    let Some(tip) = hover_tooltip() else { return };
    clear_hover_tooltip();
    focus_group(tip.split);
    let target = EditorTarget::from_group(tip.split);
    if let Some((_, api)) = target.api() {
        api.focus();
        let position = EditorPosition::new(tip.position.line, tip.position.column);
        api.set_selections(vec![EditorSelection::caret(position)]);
    }
    let at = lsp_position(tip.position, &tip.source);
    request_code_actions(TextRange { start: at, end: at });
}

pub(crate) fn hover_reference() {
    let Some(tip) = hover_tooltip() else { return };
    let Some(symbol) = tip.symbol else { return };
    clear_hover_tooltip();
    focus_group(tip.split);
    crate::store::source::reference::open_query(symbol.to_string());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[component]
    fn HoverHarness() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        crate::plugins::initialize();
        crate::store::seed_plugin_editor();
        state().update(|s| {
            s.status_message = StatusText::Custom("Background work".into());
            s.files[1].content = Some("windowManager".into());
            let split = s
                .groups
                .split_group(GroupId::PRIMARY, SplitDirection::Right);
            if let Some(split) = split {
                s.join_group(1, split);
                s.set_group_active(split, Some(1));
            }
            s.split_mode = Some(SplitDirection::Right);
        });
        view()
            .size_full()
            .flex_col()
            .child(
                nsh_base::button()
                    .on_press(|| {
                        request_pane_hover(
                            GroupId::SPLIT,
                            0,
                            1,
                            &["**Diagnostic**".into()],
                            80.,
                            300.,
                        );
                    })
                    .child(text("Inspect other pane")),
            )
            .child(text(|| {
                format!(
                    "Split {} query {}",
                    split_focused(),
                    crate::store::source::reference::browser().with(|s| if s.query.is_empty() {
                        "-".to_owned()
                    } else {
                        s.query.clone()
                    })
                )
            }))
            .child(text(status_message))
            .child(when(
                || hover_tooltip().is_some(),
                crate::workspace::hover_tooltip_popup,
            ))
    }

    #[test]
    fn hovering_an_inactive_pane_only_focuses_it_on_action() -> Result<(), String> {
        let mut config =
            nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<HoverHarness>());
        config.environment.os = nsh_core::platform::Os::MacOs;
        config.viewport = nsh_engine::Size::new(px(1100.), px(750.));
        let mut ui = nsh_testing::Headless::start(config).expect("editor hover");
        ui.wait_for("Inspect other pane")?;
        ui.press("Inspect other pane")?;
        ui.wait_for("Quick Fix / Code Actions")?;
        ui.wait_for("Background work")?;
        ui.hover("Show in API Reference")?;
        ui.wait_for("Split false query -")?;
        ui.press("Show in API Reference")?;
        ui.wait_for("Split true query windowManager")?;
        ui.wait_for_gone("id:editor-hover", Duration::from_secs(1))
    }

    #[test]
    fn debug_expression_and_reference_use_utf16_at_the_hovered_word() {
        let text = "🚀 this.item.count";
        assert_eq!(hover_name(text, 0, 13).as_deref(), Some("this.item.count"));
        assert_eq!(symbol_word_at(text, 0, 13).as_deref(), Some("count"));
        assert_eq!(hover_name(text, 0, 1), None);
        assert_eq!(hover_name("obj().value", 0, 6), None);
        assert_eq!(hover_name("foo.bar = 3", 0, 8), None);
        assert_eq!(
            expression_in_source("let x = obj.count + 1;", 0, 15).as_deref(),
            Some("obj.count")
        );
    }
}
