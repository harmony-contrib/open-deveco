//! Keyboard-driven Quick Documentation, Quick Definition, Type Info and
//! manual Parameter Info state, including pinned Documentation tool window.
use super::*;
use open_deveco_core::{DocumentationInfo, QuickDefinition, TypeInfo};
use std::path::PathBuf;

pub(crate) const MIN_FONT_STEP: i32 = -3;
pub(crate) const MAX_FONT_STEP: i32 = 5;

pub(crate) fn doc_font_size(step: i32) -> f32 {
    (13.0 + step.clamp(MIN_FONT_STEP, MAX_FONT_STEP) as f32 * 1.5).clamp(10.0, 24.0)
}

#[derive(Clone, Default)]
pub(crate) struct DocPage {
    pub info: DocumentationInfo,
    pub path: Option<PathBuf>,
}

#[derive(Clone, Default)]
pub(crate) struct DocView {
    pub current: Option<DocPage>,
    pub back: Vec<DocPage>,
    pub forward: Vec<DocPage>,
    pub font: i32,
}

#[derive(Clone, Default)]
pub(crate) struct QuickDocState {
    pub view: DocView,
    pub visible: bool,
    pub pinned: bool,
    pub revision: u64,
}

#[derive(Clone, Default)]
pub(crate) struct DocToolState {
    pub view: DocView,
}

#[derive(Clone, Default)]
pub(crate) struct QuickDefState {
    pub visible: bool,
    pub items: Vec<QuickDefinition>,
    pub selected: usize,
    pub revision: u64,
}

#[derive(Clone, Default)]
pub(crate) struct TypeInfoState {
    pub visible: bool,
    pub info: Option<TypeInfo>,
    pub revision: u64,
}

pub(crate) fn quick_doc() -> Signal<QuickDocState> {
    crate::projects::local::<QuickDocState>()
}
pub(crate) fn doc_tool() -> Signal<DocToolState> {
    crate::projects::local::<DocToolState>()
}
pub(crate) fn quick_def() -> Signal<QuickDefState> {
    crate::projects::local::<QuickDefState>()
}
pub(crate) fn type_info() -> Signal<TypeInfoState> {
    crate::projects::local::<TypeInfoState>()
}

pub(crate) fn quick_doc_open() -> bool {
    quick_doc().with(|s| s.visible)
}
pub(crate) fn quick_def_open() -> bool {
    quick_def().with(|s| s.visible)
}
pub(crate) fn type_info_open() -> bool {
    type_info().with(|s| s.visible)
}

/// Any transient cursor popup blocks shortcuts behind it.
pub(crate) fn quick_popups_open() -> bool {
    quick_doc_open() || quick_def_open() || type_info_open()
}

fn status(key: &'static str) {
    set_status_custom(crate::i18n::tr(key)());
}

pub(crate) fn close_quick_documentation() {
    Query::QuickDoc.cancel();
    Query::QuickDocLink.cancel();
    quick_doc().update(|s| {
        s.revision = s.revision.wrapping_add(1);
        s.visible = false;
        s.pinned = false;
        s.view = DocView {
            font: s.view.font,
            ..Default::default()
        };
    });
}

pub(crate) fn close_quick_definition() {
    Query::QuickDef.cancel();
    quick_def().update(|s| {
        s.revision = s.revision.wrapping_add(1);
        s.visible = false;
        s.items.clear();
        s.selected = 0;
    });
}

pub(crate) fn close_type_info() {
    Query::TypeInfo.cancel();
    type_info().update(|s| {
        s.revision = s.revision.wrapping_add(1);
        s.visible = false;
        s.info = None;
    });
}

pub(crate) fn close_editor_quick_popups() {
    close_quick_documentation();
    close_quick_definition();
    close_type_info();
}

fn font_step(value: i32, delta: i32) -> i32 {
    (value + delta).clamp(MIN_FONT_STEP, MAX_FONT_STEP)
}

// ---- Quick Documentation -------------------------------------------------

pub(crate) fn open_quick_documentation() {
    if crate::modals::is_open() {
        return;
    }
    let Some((path, text)) = active_file_snapshot() else {
        return;
    };
    let (line, column) = cursor_position();
    let pos = TextPosition { line, column };
    clear_hover_tooltip();
    hide_signature();
    close_quick_definition();
    close_type_info();
    Query::QuickDoc.cancel();
    let mut revision = 0;
    quick_doc().update(|s| {
        s.revision = s.revision.wrapping_add(1);
        revision = s.revision;
        s.visible = false;
    });
    let doc_path = path.clone();
    query_document(
        Query::QuickDoc,
        &path,
        &text,
        move |lsp, path, text| lsp.documentation(path, text, pos),
        move |result| {
            let current = quick_doc().with_untracked(|s| s.revision) == revision;
            if !current {
                return;
            }
            match result {
                Ok(Some(info)) if !info.is_empty() => {
                    quick_doc().update(|s| {
                        s.visible = true;
                        s.pinned = false;
                        s.view.back.clear();
                        s.view.forward.clear();
                        s.view.current = Some(DocPage {
                            info,
                            path: Some(doc_path),
                        });
                    });
                }
                Ok(_) => {
                    quick_doc().update(|s| {
                        s.visible = false;
                    });
                    status("documentation.no_documentation");
                }
                Err(error) => {
                    log::debug!("Quick Documentation failed: {error}");
                    quick_doc().update(|s| {
                        s.visible = false;
                    });
                    status("documentation.no_documentation");
                }
            }
        },
    );
}

pub(crate) fn dismiss_quick_documentation_outside() {
    if !quick_doc().with_untracked(|s| s.pinned) {
        close_quick_documentation();
    }
}

pub(crate) fn toggle_quick_doc_pin() {
    quick_doc().update(|s| s.pinned = !s.pinned);
}

pub(crate) fn quick_doc_font(delta: i32) {
    quick_doc().update(|s| s.view.font = font_step(s.view.font, delta));
}
pub(crate) fn quick_doc_font_reset() {
    quick_doc().update(|s| s.view.font = 0);
}

fn quick_doc_step(back: bool) {
    quick_doc().update(|s| {
        let (from, to) = if back {
            (&mut s.view.back, &mut s.view.forward)
        } else {
            (&mut s.view.forward, &mut s.view.back)
        };
        let Some(page) = from.pop() else {
            return;
        };
        if let Some(current) = s.view.current.replace(page) {
            to.push(current);
        }
    });
}
pub(crate) fn quick_doc_back() {
    quick_doc_step(true);
}
pub(crate) fn quick_doc_forward() {
    quick_doc_step(false);
}

fn open_internal_link(target: &str) {
    let target = target.trim();
    if target.is_empty() || target.starts_with('#') {
        return;
    }
    if target.starts_with("http://") || target.starts_with("https://") {
        drop(nsh_core::element::open_url(target.to_owned()));
        return;
    }
    let symbol = target.strip_prefix("symbol:").unwrap_or(target).to_owned();
    let context = quick_doc().with_untracked(|s| {
        s.view
            .current
            .as_ref()
            .and_then(|page| page.path.clone())
            .or_else(|| active_file_snapshot().map(|(path, _)| path))
    });
    Query::QuickDocLink.cancel();
    let services = app_services();
    let generation = services.plugins.catalog().generation;
    Query::QuickDocLink.schedule(
        move |plugins, ticket| {
            if plugins.catalog().generation != generation || ticket.cancelled() {
                return Err("registry changed".into());
            }
            services
                .lsp
                .documentation_for_symbol(context.as_deref(), &symbol)
                .map_err(|error| error.to_string())
        },
        move |result| match result {
            Ok(Some(info)) => {
                quick_doc().update(|s| {
                    if let Some(current) = s.view.current.take() {
                        s.view.back.push(current);
                    }
                    s.view.forward.clear();
                    s.view.current = Some(DocPage {
                        info,
                        ..Default::default()
                    });
                });
            }
            Ok(None) => status("documentation.symbol_not_found"),
            Err(error) => {
                log::debug!("Documentation link failed: {error}");
                status("documentation.symbol_not_found");
            }
        },
    );
}

pub(crate) fn quick_doc_link(target: String) {
    open_internal_link(&target);
}

/// Pin / move the current Quick Documentation content into a preview tab of
/// the Documentation tool window.
pub(crate) fn pin_quick_doc_to_tool_window() {
    let state = quick_doc().with_untracked(|s| s.clone());
    let Some(page) = state.view.current else {
        return;
    };
    doc_tool().set(DocToolState {
        view: DocView {
            current: Some(page),
            back: state.view.back,
            forward: state.view.forward,
            font: state.view.font,
        },
    });
    crate::store::dock::ensure_tool(RightPanelTab::Documentation);
    close_quick_documentation();
}

pub(crate) fn quick_doc_open_definition() {
    let location = quick_doc().with_untracked(|s| {
        s.view
            .current
            .as_ref()
            .and_then(|page| page.info.location.clone())
    });
    if let Some(location) = location {
        close_quick_documentation();
        open_diagnostic_location(
            location.file,
            location.range.start.line.saturating_add(1),
            location.range.start.column.saturating_add(1),
        );
    } else {
        let (line, column) = cursor_position();
        close_quick_documentation();
        super::lookup_definition_async(line, column, true, |_| {});
    }
    crate::projects::after_render(|| crate::plugins::EditorTarget::active().focus_source());
}

pub(crate) fn quick_doc_show_in_api() {
    let symbol = quick_doc().with_untracked(|s| {
        s.view
            .current
            .as_ref()
            .and_then(|page| (!page.info.title.trim().is_empty()).then(|| page.info.title.clone()))
    });
    if let Some(symbol) = symbol {
        close_quick_documentation();
        crate::store::source::reference::open_query(symbol);
    }
    crate::projects::after_render(|| crate::plugins::EditorTarget::active().focus_source());
}

// ---- Documentation tool window ------------------------------------------

pub(crate) fn doc_tool_font(delta: i32) {
    doc_tool().update(|s| s.view.font = font_step(s.view.font, delta));
}
pub(crate) fn doc_tool_font_reset() {
    doc_tool().update(|s| s.view.font = 0);
}

fn doc_tool_step(back: bool) {
    doc_tool().update(|s| {
        let (from, to) = if back {
            (&mut s.view.back, &mut s.view.forward)
        } else {
            (&mut s.view.forward, &mut s.view.back)
        };
        let Some(page) = from.pop() else {
            return;
        };
        if let Some(current) = s.view.current.replace(page) {
            to.push(current);
        }
    });
}
pub(crate) fn doc_tool_back() {
    doc_tool_step(true);
}
pub(crate) fn doc_tool_forward() {
    doc_tool_step(false);
}

pub(crate) fn doc_tool_open_definition() {
    let location = doc_tool().with_untracked(|s| {
        s.view
            .current
            .as_ref()
            .and_then(|page| page.info.location.clone())
    });
    if let Some(location) = location {
        open_diagnostic_location(
            location.file,
            location.range.start.line.saturating_add(1),
            location.range.start.column.saturating_add(1),
        );
    }
}

pub(crate) fn doc_tool_show_in_api() {
    let symbol = doc_tool().with_untracked(|s| {
        s.view
            .current
            .as_ref()
            .and_then(|page| (!page.info.title.trim().is_empty()).then(|| page.info.title.clone()))
    });
    if let Some(symbol) = symbol {
        crate::store::source::reference::open_query(symbol);
    }
}

pub(crate) fn doc_tool_link(target: String) {
    let target = target.trim().to_owned();
    if target.is_empty() || target.starts_with('#') {
        return;
    }
    if target.starts_with("http://") || target.starts_with("https://") {
        drop(nsh_core::element::open_url(target));
        return;
    }
    let symbol = target.strip_prefix("symbol:").unwrap_or(&target).to_owned();
    let context =
        doc_tool().with_untracked(|s| s.view.current.as_ref().and_then(|page| page.path.clone()));
    Query::QuickDocLink.cancel();
    let services = app_services();
    let generation = services.plugins.catalog().generation;
    Query::QuickDocLink.schedule(
        move |plugins, ticket| {
            if plugins.catalog().generation != generation || ticket.cancelled() {
                return Err("registry changed".into());
            }
            services
                .lsp
                .documentation_for_symbol(context.as_deref(), &symbol)
                .map_err(|error| error.to_string())
        },
        move |result| match result {
            Ok(Some(info)) => doc_tool().update(|s| {
                if let Some(current) = s.view.current.take() {
                    s.view.back.push(current);
                }
                s.view.forward.clear();
                s.view.current = Some(DocPage {
                    info,
                    ..Default::default()
                });
            }),
            Ok(None) => status("documentation.symbol_not_found"),
            Err(error) => {
                log::debug!("Documentation link failed: {error}");
                status("documentation.symbol_not_found");
            }
        },
    );
}

// ---- Quick Definition ----------------------------------------------------

fn open_buffer_snippet(file: &std::path::Path, line: u32) -> Option<String> {
    let content = state().with_untracked(|s| {
        s.files
            .iter()
            .find(|entry| {
                entry.full_path == file
                    || entry.full_path.ends_with(file)
                    || file.ends_with(&entry.full_path)
            })
            .and_then(|entry| entry.content.as_ref().map(ToString::to_string))
    })?;
    let lines: Vec<&str> = content.lines().collect();
    let start = (line.saturating_sub(1) as usize).min(lines.len().saturating_sub(1));
    let end = (start + 24).min(lines.len());
    let snippet = lines
        .get(start..end)
        .map(|slice| slice.join("\n").trim_end().to_owned())
        .unwrap_or_default();
    (!snippet.is_empty()).then_some(snippet)
}

pub(crate) fn open_quick_definition() {
    if crate::modals::is_open() {
        return;
    }
    let Some((path, text)) = active_file_snapshot() else {
        return;
    };
    let (line, column) = cursor_position();
    let pos = TextPosition { line, column };
    clear_hover_tooltip();
    hide_signature();
    close_quick_documentation();
    close_type_info();
    Query::QuickDef.cancel();
    let mut revision = 0;
    quick_def().update(|s| {
        s.revision = s.revision.wrapping_add(1);
        revision = s.revision;
        s.visible = false;
        s.items.clear();
    });
    query_document(
        Query::QuickDef,
        &path,
        &text,
        move |lsp, path, text| lsp.quick_definition(path, text, pos),
        move |result| {
            if quick_def().with_untracked(|s| s.revision) != revision {
                return;
            }
            match result {
                Ok(mut items) if !items.is_empty() => {
                    for item in &mut items {
                        if item.label.trim().is_empty() {
                            item.label = item
                                .file
                                .file_name()
                                .and_then(|name| name.to_str())
                                .unwrap_or("definition")
                                .to_owned();
                        }
                        if item.source.trim().is_empty()
                            && let Some(source) = open_buffer_snippet(&item.file, item.line)
                        {
                            item.source = source;
                        }
                    }
                    quick_def().update(|s| {
                        s.visible = true;
                        s.items = items;
                        s.selected = 0;
                    });
                }
                Ok(_) => {
                    quick_def().update(|s| {
                        s.visible = false;
                    });
                    status("documentation.no_definition");
                }
                Err(error) => {
                    log::debug!("Quick Definition failed: {error}");
                    quick_def().update(|s| {
                        s.visible = false;
                    });
                    status("documentation.no_definition");
                }
            }
        },
    );
}

pub(crate) fn quick_def_step(forward: bool) {
    quick_def().update(|s| {
        let len = s.items.len();
        if len > 1 {
            s.selected = (s.selected + if forward { 1 } else { len - 1 }) % len;
        }
    });
}

pub(crate) fn quick_def_open_selected() {
    let item = quick_def().with_untracked(|s| s.items.get(s.selected).cloned());
    let Some(item) = item else {
        return;
    };
    close_quick_definition();
    open_diagnostic_location(
        item.file,
        item.range.start.line.saturating_add(1),
        item.range.start.column.saturating_add(1),
    );
    crate::projects::after_render(|| crate::plugins::EditorTarget::active().focus_source());
}

// ---- Type Info -----------------------------------------------------------

pub(crate) fn open_type_info() {
    if crate::modals::is_open() {
        return;
    }
    let Some((path, text)) = active_file_snapshot() else {
        return;
    };
    let (line, column) = cursor_position();
    let pos = TextPosition { line, column };
    clear_hover_tooltip();
    hide_signature();
    close_quick_documentation();
    close_quick_definition();
    Query::TypeInfo.cancel();
    let mut revision = 0;
    type_info().update(|s| {
        s.revision = s.revision.wrapping_add(1);
        revision = s.revision;
        s.visible = false;
        s.info = None;
    });
    query_document(
        Query::TypeInfo,
        &path,
        &text,
        move |lsp, path, text| lsp.type_info(path, text, pos),
        move |result| {
            if type_info().with_untracked(|s| s.revision) != revision {
                return;
            }
            match result {
                Ok(Some(info)) if !info.type_name.trim().is_empty() => {
                    type_info().update(|s| {
                        s.visible = true;
                        s.info = Some(info);
                    });
                }
                Ok(_) => {
                    type_info().update(|s| {
                        s.visible = false;
                    });
                    status("documentation.no_type_info");
                }
                Err(error) => {
                    log::debug!("Type Info failed: {error}");
                    type_info().update(|s| {
                        s.visible = false;
                    });
                    status("documentation.no_type_info");
                }
            }
        },
    );
}

// ---- Manual Parameter Info ----------------------------------------------

/// True when the caret is inside an unclosed call argument list outside strings/comments.
pub(crate) fn call_context_at(content: &str, line: u32, column: u32) -> bool {
    let mut depth = 0i32;
    for (line_idx, raw) in content.lines().enumerate() {
        if line_idx > line as usize {
            break;
        }
        let chars: Vec<char> = raw.chars().collect();
        let limit = if line_idx == line as usize {
            let mut units = 0;
            chars
                .iter()
                .take_while(|ch| {
                    units += ch.len_utf16();
                    units <= column as usize
                })
                .count()
        } else {
            chars.len()
        };
        let mut in_str: Option<char> = None;
        let mut escaped = false;
        let mut i = 0;
        while i < limit {
            let ch = chars[i];
            if let Some(q) = in_str {
                if escaped {
                    escaped = false;
                } else if ch == '\\' {
                    escaped = true;
                } else if ch == q {
                    in_str = None;
                }
                i += 1;
                continue;
            }
            if ch == '/' && chars.get(i + 1) == Some(&'/') {
                break;
            }
            if ch == '\'' || ch == '"' || ch == '`' {
                in_str = Some(ch);
                i += 1;
                continue;
            }
            match ch {
                '(' => depth += 1,
                ')' => depth = (depth - 1).max(0),
                _ => {}
            }
            i += 1;
        }
    }
    depth > 0
}

pub(crate) fn parameter_info_available() -> bool {
    let Some((_, content)) = active_file_snapshot() else {
        return false;
    };
    let (line, column) = cursor_position();
    call_context_at(&content, line, column)
}

pub(crate) fn show_parameter_info() {
    if crate::modals::is_open() {
        return;
    }
    super::show_parameter_info_request();
}

/// Parameter Info wins inside a call; otherwise the shared mod+p shortcut keeps
/// opening Search Everywhere.
pub(crate) fn parameter_info_shortcut() {
    if crate::modals::is_open() {
        return;
    }
    if parameter_info_available() {
        show_parameter_info();
    } else {
        crate::plugins::open_everywhere();
    }
}

pub(crate) fn type_info_shortcut() {
    if crate::modals::is_open() {
        return;
    }
    if active_file_snapshot().is_some() {
        open_type_info();
    } else {
        crate::plugins::open_palette();
    }
}

// ---- Hover documentation history / pinning -------------------------------

pub(crate) fn hover_doc_link(target: String) {
    let target = target.trim().to_owned();
    if target.is_empty() || target.starts_with('#') {
        return;
    }
    if target.starts_with("http://") || target.starts_with("https://") {
        drop(nsh_core::element::open_url(target));
        return;
    }
    let symbol = target.strip_prefix("symbol:").unwrap_or(&target).to_owned();
    let context = hover_tooltip().and_then(|tip| {
        state().with_untracked(|s| s.files.get(tip.file).map(|file| file.full_path.clone()))
    });
    Query::HoverDocLink.cancel();
    let services = app_services();
    let generation = services.plugins.catalog().generation;
    Query::HoverDocLink.schedule(
        move |plugins, ticket| {
            if plugins.catalog().generation != generation || ticket.cancelled() {
                return Err("registry changed".into());
            }
            services
                .lsp
                .documentation_for_symbol(context.as_deref(), &symbol)
                .map_err(|error| error.to_string())
        },
        move |result| {
            let Ok(Some(info)) = result else {
                return;
            };
            state().update(|s| {
                if let Some(tip) = &mut s.hover_tooltip {
                    if let Some(current) = tip.doc.take() {
                        tip.doc_back.push(current);
                    }
                    tip.doc_forward.clear();
                    tip.text = SharedString::from(info.contents.clone());
                    tip.doc = Some(info);
                }
            });
        },
    );
}

fn apply_hover_doc_history(back: bool) {
    state().update(|s| {
        let Some(tip) = &mut s.hover_tooltip else {
            return;
        };
        let (from, to) = if back {
            (&mut tip.doc_back, &mut tip.doc_forward)
        } else {
            (&mut tip.doc_forward, &mut tip.doc_back)
        };
        let Some(page) = from.pop() else {
            return;
        };
        if let Some(current) = tip.doc.replace(page.clone()) {
            to.push(current);
        }
        tip.text = SharedString::from(page.contents);
    });
}
pub(crate) fn hover_doc_back() {
    apply_hover_doc_history(true);
}
pub(crate) fn hover_doc_forward() {
    apply_hover_doc_history(false);
}

pub(crate) fn toggle_hover_doc_pin() {
    state().update(|s| {
        if let Some(tip) = &mut s.hover_tooltip {
            tip.doc_pinned = !tip.doc_pinned;
        }
    });
}

pub(crate) fn dismiss_hover_tooltip_outside() {
    let pinned =
        state().with_untracked(|s| s.hover_tooltip.as_ref().is_some_and(|tip| tip.doc_pinned));
    if !pinned {
        clear_hover_tooltip();
    }
}

#[cfg(test)]
pub(crate) fn hover_doc_pinned() -> bool {
    state().with(|s| s.hover_tooltip.as_ref().is_some_and(|tip| tip.doc_pinned))
}

pub(crate) fn hover_open_source() {
    let Some(tip) = hover_tooltip() else {
        return;
    };
    if let Some(location) = tip.doc.as_ref().and_then(|doc| doc.location.clone()) {
        clear_hover_tooltip();
        open_diagnostic_location(
            location.file,
            location.range.start.line.saturating_add(1),
            location.range.start.column.saturating_add(1),
        );
        return;
    }
    let position = tip.position;
    clear_hover_tooltip();
    super::lookup_definition_async(position.line, position.column, true, |_| {});
}

pub(crate) fn hover_pin_to_tool_window() {
    let Some(tip) = hover_tooltip() else {
        return;
    };
    let Some(doc) = tip.doc.clone() else {
        return;
    };
    let path = state().with_untracked(|s| s.files.get(tip.file).map(|file| file.full_path.clone()));
    doc_tool().set(DocToolState {
        view: DocView {
            current: Some(DocPage { info: doc, path }),
            font: tip.doc_font,
            ..Default::default()
        },
    });
    crate::store::dock::ensure_tool(RightPanelTab::Documentation);
    clear_hover_tooltip();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn call_context_detects_caret_inside_arguments_only() {
        let text = "router.pushUrl({ url: 'pages/Index' }, callback);";
        assert!(call_context_at(text, 0, 20));
        assert!(call_context_at(text, 0, 46));
        assert!(!call_context_at(text, 0, 3));
        assert!(!call_context_at(text, 0, text.len() as u32));
        assert!(!call_context_at("show('a, (b)');", 0, 15));
        assert!(!call_context_at("// pushUrl(\nconst x = 1;", 1, 5));
    }

    #[test]
    fn doc_font_steps_stay_bounded() {
        assert_eq!(doc_font_size(MIN_FONT_STEP), 10.0);
        assert!(doc_font_size(0) > doc_font_size(-1));
        assert!(doc_font_size(MAX_FONT_STEP) <= 24.0);
    }
}
