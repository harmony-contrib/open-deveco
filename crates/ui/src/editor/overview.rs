//! Clickable Overview Ruler markers and their proportional geometry.
use std::collections::BTreeMap;

use nsh_base::{
    editor::{
        Editor, EditorApi, EditorDecoration, EditorOverviewRulerLane, EditorOverviewRulerMark,
        EditorPosition, EditorRange, EditorSearch, EditorSelection,
    },
    theme,
};
use nsh_core::{element::StyleRefinement, prelude::*};
use open_deveco_core::{Diagnostic, TextPosition, plugin::vcs::GitLineChange};

use crate::{
    i18n::{diagnostic_message, tr},
    icons::{IconSpec, Lucide, Tone},
    store,
};

use super::inspection::ProblemKind;

pub(crate) const RULER_WIDTH: f32 = 14.0;
const MARK_MIN_HEIGHT: f32 = 6.0;
const HIT_MIN_HEIGHT: f32 = 12.0;
const SEARCH_LIMIT: usize = 4096;
const SNIPPET_CHARS: usize = 160;

/// One match of the editor's current find query, in zero-based UTF-16
/// coordinates. Search decorations and ruler markers share this list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct SearchMatch {
    pub(crate) line: u32,
    pub(crate) end_line: u32,
    pub(crate) start_column: u32,
    pub(crate) end_column: u32,
}

/// The current find query's matches in `text`, mirroring nsh-base search
/// options (plain text escaping, case folding, whole words and multi-line
/// regular expressions).
pub(crate) fn search_matches(text: &str, search: &EditorSearch) -> Vec<SearchMatch> {
    if search.query.is_empty() {
        return Vec::new();
    }
    let pattern = if search.regex {
        search.query.to_string()
    } else {
        regex::escape(&search.query.replace("\r\n", "\n").replace('\r', "\n"))
    };
    let Ok(regex) = regex::RegexBuilder::new(&pattern)
        .case_insensitive(!search.case_sensitive)
        .multi_line(true)
        .build()
    else {
        return Vec::new();
    };
    let line_starts = std::iter::once(0)
        .chain(
            text.bytes()
                .enumerate()
                .filter_map(|(offset, byte)| (byte == b'\n').then_some(offset + 1)),
        )
        .collect::<Vec<_>>();
    let position = |offset: usize| {
        let line = line_starts
            .partition_point(|&start| start <= offset)
            .saturating_sub(1);
        let line_start = line_starts.get(line).copied().unwrap_or(0).min(text.len());
        let column = text
            .get(line_start..offset)
            .map_or(0, |part| part.encode_utf16().count() as u32);
        (line as u32, column)
    };

    let mut matches = Vec::new();
    let mut at = 0usize;
    let mut last_end = None;
    while at <= text.len() && matches.len() < SEARCH_LIMIT {
        let Some(found) = regex.find_at(text, at) else {
            break;
        };
        let range = found.start()..found.end();
        let accepted = !(range.is_empty() && last_end == Some(range.start))
            && (!search.whole_word || is_whole_word(text, &range));
        if accepted {
            last_end = Some(range.end);
            let (line, start_column) = position(range.start);
            let (end_line, end_column) = position(range.end);
            matches.push(SearchMatch {
                line,
                end_line,
                start_column,
                end_column,
            });
            at = if range.is_empty() {
                next_char(text, range.end)
            } else {
                range.end
            };
        } else {
            at = next_char(text, range.start);
        }
    }
    matches
}

fn next_char(text: &str, offset: usize) -> usize {
    let clamped = offset.min(text.len());
    text.get(clamped..)
        .and_then(|rest| rest.chars().next())
        .map_or(clamped + 1, |ch| clamped + ch.len_utf8())
}

fn char_at(text: &str, offset: usize) -> Option<char> {
    text.get(offset..).and_then(|rest| rest.chars().next())
}

fn char_before(text: &str, offset: usize) -> Option<char> {
    text.get(..offset)
        .and_then(|prefix| prefix.chars().next_back())
}

fn is_word(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_'
}

fn is_whole_word(text: &str, range: &std::ops::Range<usize>) -> bool {
    let (first, last) = if range.is_empty() {
        (None, None)
    } else {
        (char_at(text, range.start), char_before(text, range.end))
    };
    let left = !char_before(text, range.start).is_some_and(is_word) || !first.is_some_and(is_word);
    let right = !char_at(text, range.end).is_some_and(is_word) || !last.is_some_and(is_word);
    left && right
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum RulerKind {
    Diagnostic(ProblemKind),
    Search,
    Bookmark,
    GitAdded,
    GitModified,
    GitRemoved,
}

impl RulerKind {
    fn priority(self) -> u8 {
        match self {
            Self::GitAdded | Self::GitModified | Self::GitRemoved => 0,
            Self::Search => 1,
            Self::Bookmark => 2,
            Self::Diagnostic(ProblemKind::WeakWarning | ProblemKind::Typo) => 3,
            Self::Diagnostic(ProblemKind::Warning) => 4,
            Self::Diagnostic(ProblemKind::Error) => 5,
        }
    }

    fn slug(self) -> &'static str {
        match self {
            Self::Diagnostic(kind) => match kind {
                ProblemKind::Error => "error",
                ProblemKind::Warning => "warning",
                ProblemKind::WeakWarning => "weak-warning",
                ProblemKind::Typo => "typo",
            },
            Self::Search => "search",
            Self::Bookmark => "bookmark",
            Self::GitAdded => "git-added",
            Self::GitModified => "git-modified",
            Self::GitRemoved => "git-removed",
        }
    }

    fn icon(self) -> IconSpec {
        let (glyph, tone) = match self {
            Self::Diagnostic(kind) => return kind.icon(),
            Self::Search => (Lucide::Search, Tone::Accent),
            Self::Bookmark => (Lucide::Bookmark, Tone::Accent),
            Self::GitAdded => (Lucide::Plus, Tone::Success),
            Self::GitModified => (Lucide::Pencil, Tone::Warning),
            Self::GitRemoved => (Lucide::Minus, Tone::Error),
        };
        IconSpec { glyph, tone }
    }
}

/// One marker in the overview ruler, in zero-based text positions.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct RulerMarker {
    pub(crate) kind: RulerKind,
    pub(crate) line: u32,
    pub(crate) end_line: u32,
    pub(crate) column: u32,
    pub(crate) end_column: Option<u32>,
    pub(crate) title: String,
    pub(crate) detail: String,
    pub(crate) snippet: String,
}

impl RulerMarker {
    fn test_id(&self) -> String {
        format!("overview-ruler-{}-{}", self.kind.slug(), self.line + 1)
    }

    fn label(&self) -> SharedString {
        let position = nsh_core::t!("inspection_widget.position")
            .replace("%{line}", &(self.line + 1).to_string())
            .replace("%{column}", &(self.column + 1).to_string());
        format!("{} — {position}", self.title).into()
    }
}

fn snippet_of(lines: &[&str], line: u32) -> String {
    lines
        .get(line as usize)
        .copied()
        .unwrap_or_default()
        .trim_end()
        .chars()
        .take(SNIPPET_CHARS)
        .collect()
}

fn line_starts(text: &str) -> Vec<&str> {
    text.split('\n').collect()
}

/// Build the ordered ruler markers for one pane. Later entries are drawn on
/// top and win pointer hits; errors therefore take precedence over warnings,
/// searches, bookmarks and Git changes on the same line.
pub(crate) fn markers(
    text: &str,
    diagnostics: &[Diagnostic],
    search: &[SearchMatch],
    bookmarks: &[u32],
    git_changes: &[GitLineChange],
) -> Vec<RulerMarker> {
    let lines = line_starts(text);
    let line_count = lines.len().max(1) as u32;
    let mut out = Vec::new();

    for change in git_changes {
        let line = change.start.min(line_count.saturating_sub(1));
        let end_line = line
            .saturating_add(change.added.saturating_sub(1))
            .min(line_count.saturating_sub(1));
        let kind = match (change.added, change.removed) {
            (0, _) => RulerKind::GitRemoved,
            (_, 0) => RulerKind::GitAdded,
            _ => RulerKind::GitModified,
        };
        let key = match kind {
            RulerKind::GitAdded => "inspection_widget.git_added",
            RulerKind::GitRemoved => "inspection_widget.git_removed",
            _ => "inspection_widget.git_modified",
        };
        out.push(RulerMarker {
            kind,
            line,
            end_line,
            column: 0,
            end_column: None,
            title: tr(key)().to_string(),
            detail: String::new(),
            snippet: if matches!(kind, RulerKind::GitRemoved) {
                change
                    .original
                    .trim_end()
                    .chars()
                    .take(SNIPPET_CHARS)
                    .collect()
            } else {
                snippet_of(&lines, line)
            },
        });
    }

    let mut last_search_line = None;
    for found in search {
        if last_search_line == Some(found.line) {
            continue;
        }
        last_search_line = Some(found.line);
        out.push(RulerMarker {
            kind: RulerKind::Search,
            line: found.line,
            end_line: found.end_line,
            column: found.start_column,
            end_column: (found.end_line == found.line).then_some(found.end_column),
            title: tr("inspection_widget.search_match")().to_string(),
            detail: String::new(),
            snippet: snippet_of(&lines, found.line),
        });
    }

    for line in bookmarks {
        let line = line.saturating_sub(1);
        if line >= line_count {
            continue;
        }
        out.push(RulerMarker {
            kind: RulerKind::Bookmark,
            line,
            end_line: line,
            column: 0,
            end_column: None,
            title: tr("inspection_widget.bookmark")().to_string(),
            detail: String::new(),
            snippet: snippet_of(&lines, line),
        });
    }

    for diagnostic in diagnostics {
        let kind = ProblemKind::of(diagnostic);
        let (line, column, end_line, end_column) = match diagnostic.range {
            Some(range) => (
                range.start.line,
                range.start.column,
                range.end.line,
                Some(range.end.column),
            ),
            None => (
                diagnostic.line.saturating_sub(1),
                diagnostic.column.saturating_sub(1),
                diagnostic.line.saturating_sub(1),
                None,
            ),
        };
        if line >= line_count {
            continue;
        }
        out.push(RulerMarker {
            kind: RulerKind::Diagnostic(kind),
            line,
            end_line: end_line.min(line_count.saturating_sub(1)),
            column,
            end_column,
            title: diagnostic_message(diagnostic),
            detail: diagnostic.code.clone().unwrap_or_default(),
            snippet: snippet_of(&lines, line),
        });
    }

    out.sort_by(|a, b| {
        (
            a.kind.priority(),
            a.line,
            a.column,
            &a.title,
            &a.detail,
            &a.snippet,
        )
            .cmp(&(
                b.kind.priority(),
                b.line,
                b.column,
                &b.title,
                &b.detail,
                &b.snippet,
            ))
    });
    out.dedup();
    out
}

pub(crate) fn problem_color(kind: ProblemKind) -> AdaptiveColor {
    match kind {
        ProblemKind::Error => theme().destructive,
        ProblemKind::Warning => crate::theme::warning(),
        ProblemKind::WeakWarning => theme().ring,
        ProblemKind::Typo => theme().color("icon-data").unwrap_or_else(|| theme().ring),
    }
}

/// Ruler marks for the current file's visible diagnostics. They share the
/// Full lane and are appended after Git, bookmark and search marks.
pub(crate) fn diagnostic_decorations(diagnostics: &[Diagnostic]) -> Vec<EditorDecoration> {
    let mut seen = std::collections::BTreeSet::new();
    let mut out = Vec::new();
    for diagnostic in diagnostics {
        let kind = ProblemKind::of(diagnostic);
        let (line, column, end_line, end_column) = match diagnostic.range {
            Some(range) => (
                range.start.line,
                range.start.column,
                range.end.line,
                range.end.column,
            ),
            None => (
                diagnostic.line.saturating_sub(1),
                diagnostic.column.saturating_sub(1),
                diagnostic.line.saturating_sub(1),
                diagnostic.column.saturating_sub(1),
            ),
        };
        if !seen.insert((line, kind)) {
            continue;
        }
        let mut mark = EditorOverviewRulerMark::default();
        mark.lane = EditorOverviewRulerLane::Full;
        mark.style = Some(StyleRefinement::default().bg(problem_color(kind)).into());
        let mut decoration = EditorDecoration::default();
        decoration.range = EditorRange::new(
            EditorPosition::new(line, column),
            EditorPosition::new(end_line, end_column),
        );
        decoration.overview_ruler = Some(mark);
        out.push(decoration);
    }
    out
}

/// Search match bars in the Center lane, one per matching line.
pub(crate) fn search_decorations(matches: &[SearchMatch]) -> Vec<EditorDecoration> {
    let mut seen = std::collections::BTreeSet::new();
    let mut out = Vec::new();
    for found in matches {
        if !seen.insert(found.line) {
            continue;
        }
        let mut mark = EditorOverviewRulerMark::default();
        mark.lane = EditorOverviewRulerLane::Center;
        mark.style = Some(StyleRefinement::default().bg(theme().ring).into());
        let mut decoration = EditorDecoration::default();
        decoration.range = EditorRange::new(
            EditorPosition::new(found.line, found.start_column),
            EditorPosition::new(found.end_line, found.end_column),
        );
        decoration.overview_ruler = Some(mark);
        out.push(decoration);
    }
    out
}

/// Where a content range lands on an overview ruler `track` points tall.
/// This mirrors nsh-base's proportional placement and 6-point minimum.
pub(crate) fn place_mark(top: f32, height: f32, content: f32, track: f32) -> (f32, f32) {
    let content = content.max(track).max(1.0);
    let scale = track / content;
    let height = (height * scale).max(MARK_MIN_HEIGHT);
    let top = (top * scale).min((track - height).max(0.0));
    (top, height)
}

#[derive(Clone, Debug, PartialEq)]
struct RulerLayout {
    track: f32,
    rows_top: f32,
    rows_content: f32,
    content: f32,
}

#[derive(Clone, Debug, PartialEq)]
struct PlacedMarker {
    marker: RulerMarker,
    top: f32,
    hit_top: f32,
    hit_height: f32,
}

#[derive(Clone, Debug, Default, PartialEq)]
struct Placement {
    cursor_y: Option<f32>,
    markers: Vec<PlacedMarker>,
}

fn first_bounds(api: &EditorApi, position: EditorPosition) -> Option<Bounds<Points>> {
    api.range_bounds(EditorRange::new(position, position))
        .into_iter()
        .next()
        .map(|bounds| bounds.bounds)
}

fn measure_layout(
    api: &EditorApi,
    text: &str,
    track: f32,
    line_height: f32,
) -> Option<RulerLayout> {
    if track <= 0.0 {
        return None;
    }
    let scroll = api.scroll_offset().y.0;
    let first = first_bounds(api, EditorPosition::new(0, 0))?;
    let rows_top = first.top().0 + scroll;
    let lines = text.split('\n').collect::<Vec<_>>();
    let count = lines.len().max(1);
    let last_line = count.saturating_sub(1) as u32;
    let last_column = lines
        .last()
        .copied()
        .unwrap_or_default()
        .encode_utf16()
        .count() as u32;
    let last = first_bounds(api, EditorPosition::new(last_line, last_column))?;
    let rows_content = (last.bottom().0 + scroll - rows_top).max(line_height);
    let beyond = (track - line_height).max(0.0);
    Some(RulerLayout {
        track,
        rows_top,
        rows_content,
        content: rows_content + beyond,
    })
}

fn content_line(
    api: &EditorApi,
    layout: &RulerLayout,
    line: u32,
    cache: &mut BTreeMap<u32, (f32, f32)>,
) -> Option<(f32, f32)> {
    if let Some(&box_) = cache.get(&line) {
        return Some(box_);
    }
    let scroll = api.scroll_offset().y.0;
    let bounds = first_bounds(api, EditorPosition::new(line, 0))?;
    let top = (bounds.top().0 + scroll - layout.rows_top).max(0.0);
    let height = bounds.size.height.0.max(1.0);
    let value = (top, height);
    cache.insert(line, value);
    Some(value)
}

fn place_markers(
    api: &EditorApi,
    layout: &RulerLayout,
    text: &str,
    markers: &[RulerMarker],
    cursor_line: u32,
) -> Placement {
    let line_count = text.split('\n').count().max(1) as u32;
    let scale = layout.track / layout.content.max(layout.track).max(1.0);
    let mut cache = BTreeMap::new();
    let mut placed = Vec::with_capacity(markers.len());
    for marker in markers {
        let line = marker.line.min(line_count.saturating_sub(1));
        let Some((top, _)) = content_line(api, layout, line, &mut cache) else {
            continue;
        };
        let end = marker.end_line.min(line_count.saturating_sub(1));
        let bottom = if end + 1 < line_count {
            content_line(api, layout, end + 1, &mut cache)
                .map(|(top, _)| top)
                .unwrap_or(layout.rows_content)
        } else {
            layout.rows_content
        };
        let height = (bottom - top).max(1.0);
        let (mark_top, mark_height) = place_mark(top, height, layout.content, layout.track);
        let hit_height = mark_height
            .max(HIT_MIN_HEIGHT)
            .min(layout.track.max(HIT_MIN_HEIGHT));
        let hit_top = (mark_top + mark_height / 2.0 - hit_height / 2.0)
            .clamp(0.0, (layout.track - hit_height).max(0.0));
        placed.push(PlacedMarker {
            marker: marker.clone(),
            top: mark_top,
            hit_top,
            hit_height,
        });
    }
    let cursor_y = (cursor_line < line_count)
        .then(|| content_line(api, layout, cursor_line, &mut cache))
        .flatten()
        .map(|(top, height)| ((top + height / 2.0) * scale).clamp(0.0, layout.track));
    Placement {
        cursor_y,
        markers: placed,
    }
}

#[derive(Clone, PartialEq)]
struct Hovered {
    marker: RulerMarker,
    top: f32,
}

fn navigate(split: bool, handle: ComponentRef<Editor>, marker: &RulerMarker) {
    store::focus_group(split);
    let Some(api) = handle.api::<EditorApi>() else {
        return;
    };
    api.focus();
    let line = marker.line;
    let column = marker.column;
    let position = EditorPosition::new(line, column);
    store::set_editor_cursor(line, column);
    store::set_editor_cursor_pos(line.saturating_add(1), column.saturating_add(1));
    if let Some(end_column) = marker
        .end_column
        .filter(|_| marker.end_line == marker.line && marker.kind == RulerKind::Search)
    {
        let end = EditorPosition::new(line, end_column.max(column));
        api.set_selections(vec![EditorSelection::new(position, end)]);
    } else {
        api.set_selections(vec![EditorSelection::caret(position)]);
    }
    api.scroll_to_line(line);
    api.reveal_position(position, true);
}

fn preview(hovered: Signal<Option<Hovered>>, extent: Signal<(f32, f32)>) -> impl IntoElement {
    view()
        .absolute()
        .inset_0()
        .pointer_events(PointerEvents::None)
        .child(dynamic(move || {
            let Some(hover) = hovered.get() else {
                return view().into_element();
            };
            let (_, height) = extent.get();
            let top = (hover.top - 10.0).clamp(4.0, (height - 120.0).max(4.0));
            let position = nsh_core::t!("inspection_widget.position")
                .replace("%{line}", &(hover.marker.line + 1).to_string())
                .replace("%{column}", &(hover.marker.column + 1).to_string());
            let mut card = view()
                .test_id("overview-ruler-tooltip")
                .absolute()
                .right(px(RULER_WIDTH + 6.))
                .top(px(top))
                .w(px(300.))
                .flex_col()
                .gap_1()
                .p_2()
                .rounded(px(5.))
                .bg(|| theme().popover)
                .border_1()
                .border_color(|| theme().border)
                .shadow_lg()
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap_1p5()
                        .child(crate::controls::semantic_icon(
                            hover.marker.kind.icon(),
                            14.,
                        ))
                        .child(
                            text(SharedString::from(hover.marker.title.clone()))
                                .flex_1()
                                .min_w(px(0.))
                                .text_size(px(12.))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(|| theme().popover_foreground),
                        )
                        .child(
                            text(SharedString::from(position))
                                .flex_shrink_0()
                                .text_size(px(11.))
                                .text_color(|| theme().muted_foreground),
                        ),
                );
            if !hover.marker.detail.is_empty() {
                card = card.child(
                    text(SharedString::from(hover.marker.detail.clone()))
                        .text_size(px(11.))
                        .text_color(|| theme().muted_foreground),
                );
            }
            if !hover.marker.snippet.is_empty() {
                card = card.child(
                    view()
                        .w_full()
                        .px_1p5()
                        .py_1()
                        .rounded(px(3.))
                        .bg(|| theme().muted)
                        .child(
                            text(SharedString::from(hover.marker.snippet.clone()))
                                .font_family(|| SharedString::from("monospace"))
                                .text_size(px(11.5))
                                .text_color(|| theme().foreground)
                                .truncate(),
                        ),
                );
            }
            card.into_element()
        }))
}

/// The clickable Overview Ruler hit layer, cursor line and hover preview.
/// It shares the gutter's measured viewport without blocking text selection
/// or the native scroll bar outside marker hit boxes.
pub(super) fn layer(
    split: bool,
    handle: ComponentRef<Editor>,
    _focused: Signal<bool>,
    viewport: Signal<Option<super::gutter::Viewport>>,
    display: Memo<SharedString>,
    markers: Memo<Vec<RulerMarker>>,
    cursor: Signal<TextPosition>,
) -> impl IntoElement {
    let extent = signal((0_f32, 0_f32));
    let hovered = signal(None::<Hovered>);
    let structural = computed(move || {
        viewport.with(|view| {
            view.as_ref()
                .map(|view| (view.folded.clone(), view.row, view.gutter))
        })
    });
    let layout = computed(move || {
        let text = display.get();
        let _ = structural.get();
        let _ = store::pane_wrap(split);
        let font = store::pane_font_size(split);
        let percent = store::editor_pref(|p| f32::from(p.line_height_percent));
        let (_, height) = extent.get();
        let api = handle.api::<EditorApi>()?;
        let line_height = (font * percent / 100.).max(1.0);
        measure_layout(&api, &text, height, line_height)
    });
    let placed = computed(move || {
        let Some(layout) = layout.get() else {
            return Placement::default();
        };
        let Some(api) = handle.api::<EditorApi>() else {
            return Placement::default();
        };
        let text = display.get();
        let markers = markers.get();
        let cursor_line = cursor.get().line;
        place_markers(&api, &layout, &text, &markers, cursor_line)
    });
    effect(move || {
        let _ = markers.get();
        hovered.set(None);
    });

    view()
        .absolute()
        .inset_0()
        .pointer_events(PointerEvents::BoxNone)
        .test_id("editor-overview-ruler")
        .on_layout(move |bounds: &Bounds<Points>| {
            extent.set((bounds.size.width.0, bounds.size.height.0));
        })
        .child(each(
            move || placed.get().markers,
            |placed| placed.marker.clone(),
            move |item, _| {
                let marker = item.get_untracked().marker;
                let id = marker.test_id();
                let label = marker.label();
                let key = marker.clone();
                let enter_marker = marker.clone();
                let press_marker = marker.clone();
                view()
                    .absolute()
                    .test_id(&id)
                    .accessible(true)
                    .label(label)
                    .right_0()
                    .w(px(RULER_WIDTH))
                    .top(move || px(item.get().hit_top))
                    .h(move || px(item.get().hit_height))
                    .cursor_pointer()
                    .hover(|s| s.bg(theme().foreground.opacity(0.14)))
                    .on_mouse_enter(move |_: &MouseEvent| {
                        let placed = item.get_untracked();
                        hovered.set(Some(Hovered {
                            marker: enter_marker.clone(),
                            top: placed.top,
                        }));
                    })
                    .on_mouse_leave(move |_: &MouseEvent| {
                        if hovered.with_untracked(|hover| {
                            hover.as_ref().is_some_and(|hover| hover.marker == key)
                        }) {
                            hovered.set(None);
                        }
                    })
                    .on_press(move |_: &PressEvent| {
                        navigate(split, handle, &press_marker);
                    })
            },
        ))
        .child(dynamic(move || {
            let Some(y) = placed.get().cursor_y else {
                return view().into_element();
            };
            view()
                .test_id("overview-ruler-cursor")
                .absolute()
                .right_0()
                .w(px(RULER_WIDTH))
                .top(px((y - 1.0).max(0.0)))
                .h(px(2.))
                .pointer_events(PointerEvents::None)
                .bg(|| theme().foreground.opacity(0.38))
                .into_element()
        }))
        .child(preview(hovered, extent))
}

#[cfg(test)]
mod tests {
    use super::*;
    use open_deveco_core::DiagnosticSeverity;

    fn line_change(start: u32, added: u32, removed: u32) -> GitLineChange {
        GitLineChange {
            start,
            added,
            removed,
            original: if removed > 0 { "old line" } else { "" }.into(),
        }
    }

    fn diagnostic(line: u32, severity: DiagnosticSeverity, code: &str) -> Diagnostic {
        Diagnostic {
            file: "active.ets".into(),
            line,
            column: 1,
            severity,
            code: Some(code.into()),
            message: format!("message {line}"),
            range: None,
        }
    }

    #[test]
    fn search_matches_follow_plain_whole_word_regex_and_case_options() {
        let text = "fox Fox fox\nfoxes fox";
        let plain = EditorSearch::new("fox");
        assert_eq!(
            search_matches(text, &plain)
                .iter()
                .map(|m| (m.line, m.start_column))
                .collect::<Vec<_>>(),
            vec![(0, 0), (0, 4), (0, 8), (1, 0), (1, 6)]
        );
        let mut case = EditorSearch::new("Fox");
        case.case_sensitive = true;
        assert_eq!(
            search_matches(text, &case)
                .iter()
                .map(|m| (m.line, m.start_column))
                .collect::<Vec<_>>(),
            vec![(0, 4)]
        );
        let mut whole = EditorSearch::new("fox");
        whole.whole_word = true;
        assert_eq!(
            search_matches(text, &whole)
                .iter()
                .map(|m| (m.line, m.start_column))
                .collect::<Vec<_>>(),
            vec![(0, 0), (0, 4), (0, 8), (1, 6)]
        );
        let whole_text = "xfox fox";
        let mut whole = EditorSearch::new("fox");
        whole.whole_word = true;
        assert_eq!(
            search_matches(whole_text, &whole)
                .iter()
                .map(|m| m.start_column)
                .collect::<Vec<_>>(),
            vec![5]
        );
        let mut regex = EditorSearch::new(r"\b(fox|dog)\b");
        regex.regex = true;
        assert_eq!(search_matches("fox dog fox", &regex).len(), 3);
    }

    #[test]
    fn search_matches_use_utf16_columns_and_handle_multiline_regex() {
        let emoji = EditorSearch::new("😀");
        let matches = search_matches("a😀b", &emoji);
        assert_eq!(matches.len(), 1);
        assert_eq!(matches[0].start_column, 1);
        assert_eq!(matches[0].end_column, 3);

        let mut regex = EditorSearch::new(r"a\nb");
        regex.regex = true;
        let matches = search_matches("xa\nby", &regex);
        assert_eq!(matches.len(), 1);
        assert_eq!((matches[0].line, matches[0].end_line), (0, 1));
    }

    #[test]
    fn place_mark_scales_content_and_enforces_monaco_minimum_height() {
        let (top, height) = place_mark(50.0, 20.0, 200.0, 100.0);
        assert_eq!((top, height), (25.0, 10.0));
        let (top, height) = place_mark(0.0, 1.0, 10000.0, 100.0);
        assert_eq!(top, 0.0);
        assert_eq!(height, MARK_MIN_HEIGHT);
        let (top, height) = place_mark(9900.0, 20.0, 10000.0, 100.0);
        assert!(top + height <= 100.0 + 0.001);
    }

    #[component]
    fn MarkerProbe() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        let source = "line0\nline1\nline2\nline3\nline4\nline5";
        let diags = [
            diagnostic(2, DiagnosticSeverity::Error, "oxc-parse"),
            diagnostic(4, DiagnosticSeverity::Warning, "@arkui/foreach-key"),
        ];
        let search = search_matches(source, &EditorSearch::new("line3"));
        let markers = markers(
            source,
            &diags,
            &search,
            &[2],
            &[
                line_change(0, 1, 0),
                line_change(1, 1, 1),
                line_change(5, 0, 1),
            ],
        );
        let has = |kind: RulerKind| markers.iter().any(|m| m.kind == kind);
        let priorities = markers
            .iter()
            .map(|m| m.kind.priority())
            .collect::<Vec<_>>();
        let sorted = priorities.windows(2).all(|pair| pair[0] <= pair[1]);
        let last_error = markers.last().is_some_and(|m| m.kind.priority() == 5);
        let search_count = markers
            .iter()
            .filter(|m| m.kind == RulerKind::Search)
            .count();
        let ok = has(RulerKind::GitAdded)
            && has(RulerKind::GitModified)
            && has(RulerKind::GitRemoved)
            && has(RulerKind::Search)
            && has(RulerKind::Bookmark)
            && has(RulerKind::Diagnostic(ProblemKind::Error))
            && has(RulerKind::Diagnostic(ProblemKind::Warning))
            && sorted
            && last_error
            && search_count == 1;
        text(format!("markers={ok}"))
    }

    #[test]
    fn markers_include_every_source_and_priority_orders_errors_last() -> Result<(), String> {
        let mut config = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<MarkerProbe>());
        config.viewport = nsh_engine::Size::new(px(400.), px(200.));
        let mut ui = nsh_testing::Headless::start(config).unwrap();
        ui.wait_for("markers=true")
    }

    #[component]
    fn DecorationProbe() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        let diags = [
            diagnostic(1, DiagnosticSeverity::Error, "oxc-parse"),
            diagnostic(1, DiagnosticSeverity::Error, "oxc-parse"),
            diagnostic(2, DiagnosticSeverity::Hint, "hint"),
        ];
        let decos = diagnostic_decorations(&diags);
        let full = decos.iter().all(|deco| {
            deco.overview_ruler.as_ref().is_some_and(|mark| {
                mark.lane == EditorOverviewRulerLane::Full && mark.style.is_some()
            })
        });
        let matches = search_matches("fox fox\nfox", &EditorSearch::new("fox"));
        let search = search_decorations(&matches);
        let center = search.iter().all(|deco| {
            deco.overview_ruler
                .as_ref()
                .is_some_and(|mark| mark.lane == EditorOverviewRulerLane::Center)
        });
        text(format!(
            "decos={} full={full} search={} center={center}",
            decos.len(),
            search.len()
        ))
    }

    #[test]
    fn diagnostic_decorations_dedupe_lines_and_use_full_lane() -> Result<(), String> {
        let mut config =
            nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<DecorationProbe>());
        config.viewport = nsh_engine::Size::new(px(400.), px(200.));
        let mut ui = nsh_testing::Headless::start(config).unwrap();
        ui.wait_for("decos=2 full=true search=2 center=true")
    }

    #[component]
    fn MarkerIdProbe() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        let marker = RulerMarker {
            kind: RulerKind::Diagnostic(ProblemKind::Error),
            line: 9,
            end_line: 9,
            column: 4,
            end_column: Some(5),
            title: "Error".into(),
            detail: "E1".into(),
            snippet: "snippet".into(),
        };
        view()
            .flex_col()
            .child(text(marker.test_id()))
            .child(text(marker.label()))
    }

    #[test]
    fn marker_test_ids_name_kind_and_one_based_line() -> Result<(), String> {
        let mut config =
            nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<MarkerIdProbe>());
        config.viewport = nsh_engine::Size::new(px(400.), px(200.));
        let mut ui = nsh_testing::Headless::start(config).unwrap();
        ui.wait_for("overview-ruler-error-10")?;
        ui.wait_for("text:/Error.*Line 10, column 5/")
    }
}
