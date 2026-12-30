//! Interactive marks share the editor's measured row geometry. The built-in
//! line numbers, fold controls, Git and breakpoint strips stay clickable.
mod chooser;
mod rgb;
pub(crate) use rgb::opaque_picker;
mod git;
mod markers;

use std::{
    path::{Path, PathBuf},
    rc::Rc,
    sync::LazyLock,
    time::Duration,
};

use nsh_base::{
    OpenChangeReason, PopoverEvent,
    editor::{
        Editor, EditorApi, EditorEdit, EditorFoldRange, EditorPosition, EditorRange, EditorToken,
    },
    theme,
};
use nsh_core::{
    element::{ImageSrc, Style, StyleRefinement},
    prelude::*,
};
use open_deveco_core::{FoldingRange, MediaKind, ResourceEntry, TextPosition};
use regex::Regex;

use crate::{
    controls::{button, hint_tooltip, lucide_icon, popup},
    i18n::tr,
    icons::Lucide,
    services::app_services,
    store,
};

// Leave the lightbulb outside the native gutter. Reserve the icon column
// after the line numbers and fold controls, before the Git change strip.
pub(crate) const WIDTH: f32 = 18.;
/// Width of the author/date strip shown before the native line numbers.
pub(crate) const ANNOTATE_WIDTH: f32 = 136.;
const ICON_COLUMN: f32 = 16.;
pub(super) const SLOT_COLOR: usize = 0;
pub(super) const SLOT_TEST: usize = 1;
pub(super) const SLOT_PREVIEW: usize = 2;
pub(super) const SLOT_NAV: usize = 3;
pub(super) const SLOT_CPP: usize = 4;
pub(super) const SLOT_LINT: usize = 5;
pub(super) const SLOT_BREAKPOINT: usize = 6;
pub(super) const SLOT_PLUGIN: usize = 7;
const SLOTS: usize = 8;
type Handle = ComponentRef<Editor>;

pub(super) use markers::Layout;

pub(super) fn styles(annotated: bool, layout: Layout) -> nsh_base::editor::EditorStyles {
    let mut styles = nsh_base::editor::EditorStyles::default();
    let left = if annotated { ANNOTATE_WIDTH } else { 0. };
    let gutter: Style = StyleRefinement::default()
        .pl(px(left))
        .pr(px(4. + layout.width()))
        .into();
    styles.gutter = Some(gutter.into());
    styles
}

/// Left edge of a dedicated marker column. Slot 0 sits beside the Git strip;
/// higher slots move left without crossing line numbers or fold controls.
fn slot_left(view: &Viewport, slot: usize) -> Points {
    px(WIDTH) + view.gutter - px(ICON_COLUMN + 6. + ICON_COLUMN * slot as f32)
}

fn visible_row(api: &EditorApi, view: &Viewport, line: u32) -> Option<Points> {
    if line < view.first || line > view.last {
        return None;
    }
    if view
        .folded
        .iter()
        .any(|f| f.start_line < line && line <= f.end_line)
    {
        return None;
    }
    let bounds = row(api, line)?;
    Some(bounds.center().y - px(8.))
}

#[derive(Clone, PartialEq)]
pub(super) struct Viewport {
    pub(super) first: u32,
    pub(super) last: u32,
    pub(super) folded: Vec<EditorFoldRange>,
    pub(super) offset: Point<Points>,
    pub(super) row: Points,
    pub(super) gutter: Points,
    pub(super) caret: Points,
}

fn row(api: &EditorApi, line: u32) -> Option<Bounds<Points>> {
    let start = EditorPosition::new(line, 0);
    api.range_bounds(EditorRange::new(start, start))
        .first()
        .map(|r| r.bounds)
}

fn viewport(api: &EditorApi, syntax: Signal<(u32, u32)>) -> Option<Viewport> {
    let visible = api.visible_range();
    // Share the existing geometry poll. Buffer a page on either side and
    // only notify syntax subscribers when a page boundary is crossed.
    let first = visible.start.line / 32 * 32;
    let last = visible.end.line / 32 * 32;
    let pages = (first.saturating_sub(32), last.saturating_add(63));
    if syntax.get_untracked() != pages {
        syntax.set(pages);
    }
    let offset = api.scroll_offset();
    let bounds = row(api, visible.start.line)?;
    Some(Viewport {
        first: visible.start.line,
        last: visible.end.line,
        folded: api.folds(),
        offset,
        row: bounds.size.height,
        gutter: bounds.left() + offset.x,
        caret: api.caret_bounds()?.bounds.top(),
    })
}

#[derive(PartialEq)]
struct Document {
    path: PathBuf,
    text: SharedString,
    lines: Vec<usize>,
    revision: u64,
}

impl Document {
    fn new(path: PathBuf, text: SharedString, revision: u64) -> Self {
        let text = store::format::display(text);
        let lines = std::iter::once(0)
            .chain(text.match_indices('\n').map(|(i, _)| i + 1))
            .collect();
        Self {
            path,
            text,
            lines,
            revision,
        }
    }

    fn line(&self, line: u32) -> Option<&str> {
        let i = line as usize;
        let start = *self.lines.get(i)?;
        let end = self.lines.get(i + 1).copied().unwrap_or(self.text.len());
        Some(self.text[start..end].trim_end())
    }
}

// HarmonyOS stores alpha at the front, NSH's hex representation puts it last.
fn swatch(value: &str) -> Option<Hsla> {
    let hex = value.trim().strip_prefix('#')?;
    if !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    match hex.len() {
        6 => Hsla::parse_hex(hex).ok(),
        8 => Hsla::parse_hex(&format!("{}{}", &hex[2..], &hex[..2])).ok(),
        _ => None,
    }
}

fn literal(color: Hsla, explicit_alpha: bool) -> String {
    let hex = color.to_hex();
    if hex.len() == 9 {
        format!("#{}{}", &hex[7..], &hex[1..7])
    } else if explicit_alpha {
        format!("#FF{}", &hex[1..])
    } else {
        hex
    }
}

// CSS, unlike ArkUI source and HarmonyOS JSON resources, stores alpha last.
fn is_css(path: &Path) -> bool {
    path.extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("css"))
}

fn source_color(path: &Path, text: &str) -> Option<Hsla> {
    if is_css(path) {
        Hsla::parse_hex(text).ok()
    } else {
        swatch(text)
    }
}

fn source_literal(path: &Path, value: Hsla, explicit_alpha: bool) -> String {
    if !is_css(path) {
        return literal(value, explicit_alpha);
    }
    let mut hex = value.to_hex();
    if explicit_alpha && hex.len() == 7 {
        hex.push_str("FF");
    }
    hex
}

#[derive(Clone, PartialEq)]
struct Mark {
    path: PathBuf,
    line: u32,
    column: u32,
    text: String,
    entry: Option<ResourceEntry>,
}

static PREVIEW: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r##"#[[:xdigit:]]{6}(?:[[:xdigit:]]{2})?\b|\$r\(\s*['"]((?:app|\[[\w.-]+\])\.(?:color|media)\.[\w.-]+)['"]\s*\)"##).unwrap()
});

fn marker(path: &std::path::Path, line: u32, text: &str) -> Option<Mark> {
    PREVIEW.captures_iter(text).find_map(|found| {
        let token = found.get(0)?;
        let entry = match found.get(1) {
            Some(key) => Some(store::gutter::resource(
                path,
                &format!("$r('{}')", key.as_str()),
            )?),
            None => None,
        };
        Some(Mark {
            path: path.to_owned(),
            line,
            column: text[..token.start()].encode_utf16().count() as u32,
            text: token.as_str().to_owned(),
            entry,
        })
    })
}

fn media(path: PathBuf) -> impl IntoElement {
    let root = super::media::media_root(store::workspace_folders(), &path)
        .unwrap_or_else(store::current_project_root);
    let service = app_services().project;
    let source = signal(None::<ImageSrc>);
    let vector = MediaKind::from_path(&path) == Some(MediaKind::Svg);
    spawn(async move {
        let loaded = blocking(move || {
            if vector {
                service
                    .read_media_preview(&root, &path)
                    .map(|preview| preview.svg.as_deref().map(ImageSrc::svg_markup))
            } else {
                service
                    .resource_thumbnail(&root, &path)
                    .map(|t| Some(ImageSrc::rgba(t.width, t.height, t.rgba)))
            }
        })
        .await;
        match loaded {
            Ok(Ok(image)) => source.set(image),
            Ok(Err(err)) => log::debug!("Media thumbnail: {err}"),
            Err(err) => log::debug!("Media thumbnail task: {err}"),
        }
    });
    dynamic(move || match source.get() {
        Some(src) if vector => svg(src).size(px(14.)).into_element(),
        Some(src) => image(src)
            .size(px(14.))
            .object_fit(nsh_core::ResizeMode::Contain)
            .into_element(),
        None => lucide_icon(Lucide::Image, 14., || color(theme().muted_foreground)).into_element(),
    })
}

fn chip(value: Hsla) -> impl IntoElement {
    view()
        .size(px(9.))
        .border_1()
        .border_color(|| theme().foreground)
        .bg(AdaptiveColor::new(value, value))
}

fn picker(
    mark: Mark,
    split: crate::store::GroupId,
    handle: Handle,
    value: Hsla,
) -> impl IntoElement {
    // A native popover has its own event owner. Resolve both the document
    // guard and the editor update in the project that created this marker.
    let owner = Owner::current();
    let draft = signal(value);
    let opened = signal(false);
    let range = EditorRange::new(
        EditorPosition::new(mark.line, mark.column),
        EditorPosition::new(mark.line, mark.column + mark.text.len() as u32),
    );
    let alpha = mark.text.len() == 9;
    let expected = mark.text.clone();
    let cancel = move || {
        owner.run(|| {
            opened.set(false);
            if let Some(api) = handle.api::<EditorApi>() {
                api.focus();
            }
        })
    };
    let apply = move || {
        owner.run(|| {
            opened.set(false);
            if store::gutter::document(split).is_none_or(|(path, _, _)| path != mark.path) {
                return;
            }
            let Some(api) = handle.api::<EditorApi>() else {
                return;
            };
            let content = api.value();
            let pos = |column| open_deveco_core::TextPosition {
                line: mark.line,
                column,
            };
            let target = open_deveco_core::TextRange {
                start: pos(range.start.column),
                end: pos(range.end.column),
            };
            let Ok(bytes) = open_deveco_core::TextRange::byte_ranges(&content, [target]) else {
                return;
            };
            if content[bytes[0].clone()] != expected {
                return;
            }
            store::focus_group(split);
            api.focus();
            if draft.get_untracked() != value {
                api.edit(vec![EditorEdit::new(
                    range,
                    source_literal(&mark.path, draft.get_untracked(), alpha),
                )]);
            }
        })
    };
    popup(Placement::Right)
        .open(move || Some(opened.get()))
        .on_open_change(move |e: &PopoverEvent| match e {
            PopoverEvent::OpenChange(true, _) => {
                draft.set(value);
                opened.set(true);
            }
            PopoverEvent::OpenChange(false, OpenChangeReason::Cancel) => cancel(),
            PopoverEvent::OpenChange(false, _) => opened.set(false),
            _ => {}
        })
        .trigger(
            // The popover owns the press handler. A nested NSH button would
            // consume the press before the trigger can toggle the picker.
            view()
                .role(AccessibilityRole::Button)
                .accessible(true)
                .focusable(true)
                .cursor_pointer()
                .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
                .size(px(16.))
                .items_center()
                .justify_center()
                .label(SharedString::from(mark.text.clone()))
                .tooltip(hint_tooltip(SharedString::from(mark.text)))
                .child(chip(value)),
        )
        .child(when(
            move || opened.get(),
            move || chooser::content(draft, cancel, apply.clone()),
        ))
}

fn icon(mark: Mark, split: crate::store::GroupId, handle: Handle) -> AnyElement {
    if let Some(entry) = mark.entry {
        let glyph = if entry.kind == "media" {
            media(entry.file_path.clone()).into_element()
        } else if let Some(value) = swatch(&entry.value) {
            chip(value).into_element()
        } else {
            lucide_icon(Lucide::Palette, 14., || color(theme().muted_foreground)).into_element()
        };
        return button()
            .size(px(16.))
            .items_center()
            .justify_center()
            .accessibility_label(SharedString::from(mark.text.clone()))
            .tooltip(hint_tooltip(SharedString::from(mark.text)))
            .on_press(move || {
                store::focus_group(split);
                store::open_resource_entry(entry.clone());
            })
            .child(glyph)
            .into_element();
    }
    let Some(value) = source_color(&mark.path, &mark.text) else {
        return view().into_element();
    };
    picker(mark, split, handle, value).into_element()
}

fn visible_marks(doc: &Document, view: &Viewport, api: &EditorApi) -> Vec<(Mark, Points)> {
    let mut marks = vec![];
    let mut line = view.first;
    while line <= view.last {
        if let Some(fold) = view
            .folded
            .iter()
            .find(|f| f.start_line < line && line <= f.end_line)
        {
            line = fold.end_line + 1;
            continue;
        }
        let Some(text) = doc.line(line) else { break };
        if let Some(mark) = marker(&doc.path, line, text)
            && let Some(bounds) = row(api, line)
        {
            marks.push((mark, bounds.center().y - px(8.)));
        }
        line += 1;
    }
    marks
}

fn scopes(
    doc: &Document,
    folds: &[FoldingRange],
    first: u32,
    max_lines: usize,
) -> Vec<(u32, String)> {
    let mut scopes = folds
        .iter()
        .filter(|r| {
            r.start_line < first
                && first < r.end_line
                && !matches!(
                    r.kind.as_deref(),
                    Some("comment" | "documentation" | "header")
                )
        })
        .filter_map(|r| {
            let header = doc.line(r.start_line)?;
            let trimmed = header.trim();
            if trimmed.is_empty() || matches!(trimmed, "{" | "[" | "(") || trimmed.starts_with("//")
            {
                return None;
            }
            Some((r.start_line, header.chars().take(160).collect()))
        })
        .collect::<Vec<_>>();
    scopes.sort_unstable_by_key(|scope| scope.0);
    scopes.dedup_by_key(|scope| scope.0);
    if max_lines == 0 {
        return Vec::new();
    }
    if scopes.len() > max_lines {
        if max_lines == 1 {
            scopes = scopes.pop().into_iter().collect();
        } else {
            let last = scopes.pop();
            scopes.truncate(max_lines - 1);
            scopes.extend(last);
        }
    }
    scopes
}

fn utf16_col_to_byte(text: &str, column: u32) -> usize {
    let mut units = 0u32;
    for (index, ch) in text.char_indices() {
        if units >= column {
            return index;
        }
        let next = units + ch.len_utf16() as u32;
        if next > column {
            return index;
        }
        units = next;
    }
    text.len()
}

/// Byte ranges of `label` with the syntax token covering each range.
fn label_runs(
    label: &str,
    line: u32,
    tokens: &[(EditorRange, EditorToken)],
) -> Vec<(std::ops::Range<usize>, Option<EditorToken>)> {
    let length = label.encode_utf16().count() as u32;
    let mut runs = Vec::new();
    let mut cursor = 0usize;
    for (range, token) in tokens {
        if range.end.line < line || range.start.line > line {
            continue;
        }
        let start = if range.start.line == line {
            range.start.column
        } else {
            0
        };
        let end = if range.end.line == line {
            range.end.column
        } else {
            length
        };
        let (start, end) = (start.min(length), end.min(length));
        if end <= start {
            continue;
        }
        let (start, end) = (
            utf16_col_to_byte(label, start),
            utf16_col_to_byte(label, end),
        );
        if start < cursor || end <= start {
            continue;
        }
        if start > cursor {
            runs.push((cursor..start, None));
        }
        runs.push((start..end, Some(*token)));
        cursor = end;
    }
    if cursor < label.len() {
        runs.push((cursor..label.len(), None));
    }
    runs
}

fn token_style(token: Option<EditorToken>) -> (&'static str, bool) {
    match token {
        Some(EditorToken::Comment) => ("syntax-comment", true),
        Some(EditorToken::Keyword) => ("syntax-keyword", false),
        Some(EditorToken::String) => ("syntax-string", false),
        Some(EditorToken::Number) => ("syntax-number", false),
        Some(EditorToken::Title) => ("syntax-title", false),
        Some(EditorToken::Attr) => ("syntax-attribute", false),
        Some(EditorToken::Built) => ("syntax-type", false),
        Some(EditorToken::Deletion) => ("destructive", false),
        None => ("", false),
    }
}

fn token_color(token: Option<EditorToken>) -> AdaptiveColor {
    let (role, _) = token_style(token);
    if role.is_empty() {
        return crate::theme::role("editor-foreground");
    }
    theme()
        .color(role)
        .unwrap_or_else(|| crate::theme::role("editor-foreground"))
}

fn rich_label(
    label: String,
    line: u32,
    tokens: &[(EditorRange, EditorToken)],
    font: f32,
) -> AnyElement {
    let runs = label_runs(&label, line, tokens);
    let mut rich = text("").text_size(move || px(store::code_view_points(font)));
    for (range, token) in runs {
        let piece = SharedString::from(label[range].to_owned());
        let (_, italic) = token_style(token);
        let mut span = text(piece)
            .text_size(move || px(store::code_view_points(font)))
            .text_color(move || token_color(token));
        if italic {
            span = span.italic();
        }
        rich = rich.child(span);
    }
    rich.into_element()
}

pub(crate) fn sticky_menu_items() -> Vec<crate::controls::FloatingMenuItem> {
    use crate::controls::FloatingMenuItem;
    let key = if store::sticky_lines_enabled() {
        "editor.sticky_lines_hide"
    } else {
        "editor.sticky_lines_show"
    };
    let max = store::sticky_lines_max();
    let mut items = vec![FloatingMenuItem::action(
        Some(Lucide::StickyNote),
        tr(key)(),
        None,
        false,
        store::toggle_sticky_lines,
    )];
    let levels = (1..=10u8)
        .map(|value| {
            FloatingMenuItem::radio(value == max, value.to_string(), None, false, move || {
                store::set_sticky_lines_max(value)
            })
        })
        .collect();
    items.push(FloatingMenuItem::submenu(
        Some(Lucide::Rows3),
        tr("editor.sticky_lines_max")(),
        levels,
    ));
    items
}

#[derive(Clone, PartialEq)]
struct Sticky {
    headers: Vec<(u32, String)>,
    tokens: crate::highlighter::TokenSpans,
    height: Points,
    gutter: Points,
    scroll_x: Points,
}

fn sticky(split: crate::store::GroupId, handle: Handle, state: Sticky) -> View {
    let Sticky {
        headers,
        tokens,
        height,
        gutter,
        scroll_x,
    } = state;
    let mut stack = view()
        .absolute()
        .top_0()
        .left_0()
        .right_0()
        .flex_col()
        .font_family(|| {
            store::editor_pref(|p| {
                if p.editor_font.is_empty() {
                    SharedString::from("monospace")
                } else {
                    SharedString::from(p.editor_font.clone())
                }
            })
        })
        .bg(|| crate::theme::role("editor-background"));
    if !headers.is_empty() {
        stack = stack
            .border_b_1()
            .border_color(|| theme().border)
            .shadow_sm();
    }
    let font = store::pane_font_size(split);
    let fold_left = px(WIDTH) + (gutter - px(16.)).max(px(0.));
    for (line, label) in headers {
        let folded = handle
            .api::<EditorApi>()
            .is_some_and(|api| api.folds().iter().any(|f| f.start_line == line));
        let label_tokens = tokens.clone();
        let title = label.clone();
        stack = stack.child(
            view()
                .relative()
                .w_full()
                .h(height)
                .on_context_menu(move |event: &ContextMenuEvent| {
                    crate::controls::show_floating_context_menu(
                        event.page_position,
                        sticky_menu_items(),
                    );
                })
                .child(
                    view()
                        .w_full()
                        .h_full()
                        .flex_row()
                        .items_center()
                        .cursor_pointer()
                        .hover(|s| s.bg(|| theme().accent))
                        .on_press(move || {
                            store::focus_group(split);
                            if let Some(api) = handle.api::<EditorApi>() {
                                api.focus();
                                api.go_to_line(line);
                                api.reveal_position(EditorPosition::new(line, 0), true);
                            }
                        })
                        .child(
                            text((line + 1).to_string())
                                .w(px(WIDTH) + gutter)
                                .pl_2()
                                .text_size(move || px(store::code_view_points(font)))
                                .text_color(|| theme().muted_foreground),
                        )
                        .child(
                            view()
                                .flex_1()
                                .min_w(px(0.))
                                .h_full()
                                .overflow_hidden()
                                .flex_row()
                                .items_center()
                                .child(
                                    view()
                                        .translate_x(px(-scroll_x.max(px(0.)).0))
                                        .flex_row()
                                        .child(rich_label(
                                            title,
                                            line,
                                            label_tokens.as_ref(),
                                            font,
                                        )),
                                ),
                        ),
                )
                .child(
                    button()
                        .test_id(&format!("sticky-fold-{line}"))
                        .accessibility_label(tr(if folded {
                            "editing.unfold"
                        } else {
                            "editing.fold"
                        }))
                        .tooltip(hint_tooltip(tr(if folded {
                            "editing.unfold"
                        } else {
                            "editing.fold"
                        })))
                        .absolute()
                        .left(fold_left)
                        .top_0()
                        .h(height)
                        .w(px(16.))
                        .items_center()
                        .justify_center()
                        .rounded(px(3.))
                        .hover(|s| s.bg(|| theme().accent))
                        .on_press(move || {
                            store::focus_group(split);
                            if let Some(api) = handle.api::<EditorApi>() {
                                api.focus();
                                if api.folds().iter().any(|f| f.start_line == line) {
                                    api.unfold(line);
                                } else {
                                    api.fold(line);
                                }
                            }
                        })
                        .child(lucide_icon(
                            if folded {
                                Lucide::ChevronRight
                            } else {
                                Lucide::ChevronDown
                            },
                            12.,
                            || color(theme().muted_foreground),
                        )),
                ),
        );
    }
    stack
}

pub(super) fn overlay(
    layout: Layout,
    handle: Handle,
    focused: Signal<bool>,
    syntax: Signal<(u32, u32)>,
    display: Memo<SharedString>,
    markers: Memo<Vec<super::overview::RulerMarker>>,
    cursor: Signal<TextPosition>,
) -> impl IntoElement {
    let split = layout.split;
    store::gutter::watch_markers(split);
    let viewport_state = signal(None::<Viewport>);
    // EditorApi reports scroll and visible rows via snapshot reads only.
    // Check geometry independently of the (debounced) document requests.
    let _poll = set_interval(Duration::from_millis(64), move || {
        let next = handle
            .api::<EditorApi>()
            .and_then(|api| viewport(&api, syntax));
        if viewport_state.with_untracked(|current| *current != next) {
            viewport_state.set(next);
        }
    });
    let file = computed(move || store::gutter::document(split));
    let doc = computed(move || {
        file.get()
            .map(|(path, text, revision)| Rc::new(Document::new(path, text, revision)))
    });
    let marks = computed(move || {
        let (Some(doc), Some(view), Some(api)) =
            (doc.get(), viewport_state.get(), handle.api::<EditorApi>())
        else {
            return vec![];
        };
        visible_marks(&doc, &view, &api)
    });
    let bulb = store::gutter::lightbulb(split);
    let icon_left = computed(move || {
        viewport_state.with(|view| {
            view.as_ref()
                .map_or(px(0.), |view| slot_left(view, SLOT_COLOR))
        })
    });
    let folds = computed(move || store::pane_folds(split));
    let language = computed(move || store::pane_language(split));
    let headers = computed(move || {
        if !store::sticky_lines_enabled() {
            return None;
        }
        let view = viewport_state.get()?;
        let doc = doc.get()?;
        let max = usize::from(store::sticky_lines_max());
        let mut headers = scopes(&doc, &folds.get(), view.first, max);
        if store::focused_group() == split && view.caret >= px(0.) && view.row > px(0.) {
            headers.truncate((view.caret.0 / view.row.0) as usize);
        }
        if headers.is_empty() {
            return None;
        }
        let tokens = crate::highlighter::syntax_tokens(&language.get(), &doc.text);
        Some(Sticky {
            headers,
            tokens,
            height: view.row,
            gutter: view.gutter,
            scroll_x: view.offset.x,
        })
    });
    view()
        .test_id(if split.is_primary() {
            "editor-gutter"
        } else {
            "editor-gutter.split"
        })
        .absolute()
        .inset_0()
        .overflow_hidden()
        .pointer_events(PointerEvents::BoxNone)
        .child(git::layer(split, handle, focused, viewport_state, doc))
        .child(each(
            move || marks.get(),
            |(mark, _)| mark.line,
            move |item, _| {
                let mark = computed(move || item.with(|(mark, _)| mark.clone()));
                view()
                    .absolute()
                    .left(move || icon_left.get())
                    .top(move || item.with(|(_, y)| *y))
                    .child(dynamic(move || icon(mark.get(), split, handle)))
            },
        ))
        .child(markers::layer(layout, handle, viewport_state))
        .child(dynamic(move || {
            let Some(range) = bulb.get() else {
                return view().into_element();
            };
            let Some(visible) = viewport_state.get() else {
                return view().into_element();
            };
            if !(visible.first..=visible.last).contains(&range.start.line) {
                return view().into_element();
            }
            button()
                .test_id("editor-lightbulb")
                .accessibility_label(tr("modals.code_actions_title"))
                .absolute()
                .left(px(1.))
                .top(visible.caret + visible.row / 2. - px(8.))
                .size(px(16.))
                .rounded(px(3.))
                .items_center()
                .justify_center()
                .tooltip(hint_tooltip(tr("modals.code_actions_title")))
                .bg(|| theme().popover)
                .hover(|s| s.bg(|| theme().accent))
                .on_press(move || {
                    store::focus_group(split);
                    store::request_code_actions(range);
                })
                .child(lucide_icon(Lucide::Lightbulb, 15., || {
                    color(crate::theme::warning())
                }))
                .into_element()
        }))
        .child(super::overview::layer(
            split,
            handle,
            focused,
            viewport_state,
            display,
            markers,
            cursor,
        ))
        .child(dynamic(move || {
            let Some(state) = headers.get() else {
                return view();
            };
            sticky(split, handle, state)
        }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn css_keeps_trailing_alpha_and_harmony_sources_keep_leading_alpha() {
        for (path, initial, translucent, opaque) in [
            ("style.css", "#3478E580", "#11223340", "#112233FF"),
            ("Page.ets", "#803478E5", "#40112233", "#FF112233"),
            ("color.json", "#803478E5", "#40112233", "#FF112233"),
        ] {
            let path = Path::new(path);
            let color = source_color(path, initial).unwrap();
            assert_eq!(literal(color, true), "#803478E5");
            assert_eq!(source_literal(path, color, true), initial);
            assert_eq!(
                source_literal(path, swatch("#40112233").unwrap(), true),
                translucent
            );
            assert_eq!(
                source_literal(path, swatch("#FF112233").unwrap(), true),
                opaque
            );
            assert_eq!(
                source_literal(path, swatch("#FF112233").unwrap(), false),
                "#112233"
            );
        }
    }

    #[component]
    fn ColorEditor() -> impl IntoElement {
        crate::projects::test_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        crate::plugins::initialize();
        store::seed_plugin_editor_arkts("const tint = '#3478E5'");
        view()
            .size_full()
            .flex_col()
            .child(crate::controls::secondary_button("CSS", || {
                store::seed_dirty_project_file("main.css");
                store::update_active_content("p { color: #3478E580; }".into());
            }))
            .child(crate::controls::secondary_button("JSON", || {
                store::seed_dirty_project_file("color.json");
                store::update_active_content(r##"{"value":"#803478E5"}"##.into());
            }))
            .child(text(store::active_content))
            .child(text(|| {
                let (line, column) = store::editor_cursor_pos();
                format!("Cursor {line}:{column}")
            }))
            .child(crate::editor::editor_pane())
    }

    #[test]
    fn color_area_and_both_sliders_have_visible_thumbs_and_drive_the_hex_field()
    -> Result<(), String> {
        use nsh_core::geometry::point;
        use nsh_testing::DragOptions;

        let mut config = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<ColorEditor>());
        config.viewport = nsh_engine::Size::new(px(900.), px(600.));
        config.environment.os = nsh_core::platform::Os::MacOs;
        let mut app = nsh_testing::Headless::start(config).unwrap();
        app.wait_for("role:button[#3478E5]")?;
        app.press("role:button[#3478E5]")?;
        let area = "role:adjustable[Saturation and brightness]";
        let hue = "role:adjustable[Hue]";
        let alpha = "role:adjustable[Opacity (%)]";
        for selector in [area, hue, alpha] {
            app.wait_for(selector)?;
            let size = app.screen().layout(selector)?.unwrap().bounds.size;
            assert!(size.width.0 >= 12. && size.height.0 >= 12., "{selector}");
        }
        app.drag(hue, point(px(-100.), px(0.)), DragOptions::default())?;
        assert_ne!(
            app.screen().input_text("id:gutter-color")?,
            Some("FF3478E5")
        );
        app.drag(alpha, point(px(-152.), px(0.)), DragOptions::default())?;
        assert_eq!(app.screen().input_text("id:gutter-alpha")?, Some("50"));
        app.drag(area, point(px(-320.), px(-150.)), DragOptions::default())?;
        for field in ["id:gutter-red", "id:gutter-green", "id:gutter-blue"] {
            assert_eq!(app.screen().input_text(field)?, Some("255"));
        }
        app.press_key("escape")?;
        app.wait_for_gone("id:gutter-color", Duration::from_secs(1))?;
        app.wait_for("const tint = '#3478E5'")
    }

    #[test]
    fn clicking_a_swatch_edits_only_the_source_literal_on_apply() -> Result<(), String> {
        let mut config = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<ColorEditor>());
        config.viewport = nsh_engine::Size::new(px(900.), px(600.));
        config.environment.os = nsh_core::platform::Os::Linux;
        let mut app = nsh_testing::Headless::start(config).unwrap();
        app.wait_for("Cursor 1:1")?;
        for action in ["Escape", "Cancel", "OK"] {
            app.wait_for("role:button[#3478E5]")?;
            app.press("role:button[#3478E5]")?;
            app.wait_for("Choose color")?;
            for (field, value) in [
                ("id:gutter-red", "52"),
                ("id:gutter-green", "120"),
                ("id:gutter-blue", "229"),
                ("id:gutter-alpha", "100"),
                ("id:gutter-color", "FF3478E5"),
            ] {
                assert_eq!(app.screen().input_text(field)?, Some(value), "{field}");
            }
            app.clear("id:gutter-red")?;
            app.type_text("id:gutter-red", "200")?;
            app.submit("id:gutter-red")?;
            assert_eq!(
                app.screen().input_text("id:gutter-color")?,
                Some("FFC878E5")
            );
            app.clear("id:gutter-color")?;
            app.type_text("id:gutter-color", "BAD!")?;
            assert!(!app.screen().enabled("id:gutter-apply")?);
            app.clear("id:gutter-color")?;
            app.type_text("id:gutter-color", "80ABCDEF")?;
            for (field, value) in [
                ("id:gutter-red", "171"),
                ("id:gutter-green", "205"),
                ("id:gutter-blue", "239"),
                ("id:gutter-alpha", "50"),
            ] {
                assert_eq!(app.screen().input_text(field)?, Some(value), "{field}");
            }
            app.wait_for("const tint = '#3478E5'")?;
            if action == "Escape" {
                app.press_key("escape")?;
            } else {
                app.press(action)?;
            }
            app.wait_for_gone("id:gutter-color", Duration::from_secs(1))?;
            if action != "OK" {
                app.wait_for("Cursor 1:1")?;
                app.wait_for("const tint = '#3478E5'")?;
                app.press_key("right")?;
                app.wait_for("Cursor 1:2")?;
                app.press_key("left")?;
                app.wait_for("Cursor 1:1")?;
            }
        }
        app.wait_for("const tint = '#80ABCDEF'")?;
        app.wait_for("role:button[#80ABCDEF]")?;
        for (tab, initial, expected) in [
            ("CSS", "#3478E580", "p { color: #ABCDEF40; }"),
            ("JSON", "#803478E5", r##"{"value":"#40ABCDEF"}"##),
        ] {
            app.press(tab)?;
            let trigger = format!("role:button[{initial}]");
            app.wait_for(&trigger)?;
            app.press(&trigger)?;
            app.wait_for("Choose color")?;
            assert_eq!(
                app.screen().input_text("id:gutter-color")?,
                Some("803478E5")
            );
            app.clear("id:gutter-color")?;
            app.type_text("id:gutter-color", "40ABCDEF")?;
            app.press("id:gutter-apply")?;
            app.wait_for(expected)?;
        }
        Ok(())
    }

    #[test]
    fn color_markers_keep_utf16_columns_and_arkui_alpha_order() {
        let path = std::path::Path::new("Page.ets");
        let mark = marker(path, 5, "🍊 '#80556677'").unwrap();
        assert_eq!(mark.column, 4);
        assert_eq!(literal(swatch(&mark.text).unwrap(), true), "#80556677");
        assert_eq!(literal(swatch("#FF223344").unwrap(), false), "#223344");
        assert!(marker(path, 2, "#1234567").is_none());
        assert!(PREVIEW.is_match("$r( \"app.media.logo\" )"));
    }

    #[test]
    fn sticky_label_runs_keep_utf16_token_columns_aligned() {
        let label = "let 甲 = 1";
        let tokens = vec![
            (
                EditorRange::new(EditorPosition::new(0, 0), EditorPosition::new(0, 3)),
                EditorToken::Keyword,
            ),
            (
                EditorRange::new(EditorPosition::new(0, 4), EditorPosition::new(0, 5)),
                EditorToken::String,
            ),
            (
                EditorRange::new(EditorPosition::new(0, 8), EditorPosition::new(0, 9)),
                EditorToken::Number,
            ),
        ];
        let runs = label_runs(label, 0, &tokens);
        let pieces: Vec<_> = runs
            .iter()
            .map(|(range, token)| (&label[range.start..range.end], *token))
            .collect();
        assert_eq!(
            pieces,
            vec![
                ("let", Some(EditorToken::Keyword)),
                (" ", None),
                ("甲", Some(EditorToken::String)),
                (" = ", None),
                ("1", Some(EditorToken::Number)),
            ]
        );
    }

    #[test]
    fn sticky_scopes_only_include_enclosing_open_headers() {
        let text = "struct Page {\n  build() {\n    Column() {\n      Text('x')\n    }\n  }\n}";
        let doc = Document::new("Page.ets".into(), text.into(), 0);
        let folds = [(0, 6), (1, 5), (2, 4)].map(|(start_line, end_line)| FoldingRange {
            start_line,
            end_line,
            kind: None,
        });
        assert!(scopes(&doc, &folds, 0, 5).is_empty());
        assert_eq!(scopes(&doc, &folds, 3, 5).len(), 3);
        assert_eq!(
            scopes(&doc, &folds, 5, 5),
            [(0, "struct Page {".to_owned())]
        );
        assert_eq!(scopes(&doc, &folds, 3, 2).len(), 2);
        assert_eq!(scopes(&doc, &folds, 3, 1).last().unwrap().0, 2);
    }
}
