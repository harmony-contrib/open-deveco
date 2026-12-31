//! Edit the focused source buffer through NSH, preserving its undo stack.
use crate::{
    plugins::{self, EditorTarget},
    projects::local,
    services::app_services,
    store,
};
use nsh_base::editor::{
    EditorApi, EditorCommand, EditorEdit, EditorPosition, EditorRange, EditorSelection,
};
use nsh_core::prelude::*;
use open_deveco_core::{Diagnostic, DiagnosticSeverity, KeymapPreset, TextPosition, TextRange};

pub(crate) fn target() -> EditorTarget {
    EditorTarget::active()
}

pub(crate) fn available() -> bool {
    plugins::source_open() && store::active_file_snapshot().is_some()
}

pub(crate) fn writable() -> bool {
    available() && !store::format::locked(store::focused_group())
}

pub(crate) fn run(command: EditorCommand) {
    let Some((_, api)) = target().api() else {
        return;
    };
    api.focus();
    api.run(command);
}

pub(crate) fn duplicate() {
    let Some((_, api)) = target().api() else {
        return;
    };
    api.focus();
    // DevEco duplicates a selection in place. Copy Line Down in VS Code
    // always duplicates the containing lines, including when text is selected.
    if crate::workbench::settings().preset == KeymapPreset::DevEco
        && let [s] = api.selections().as_slice()
        && s.anchor != s.head
    {
        let start = s.anchor.min(s.head);
        let end = s.anchor.max(s.head);
        let next = if start.line == end.line {
            EditorPosition::new(end.line, end.column + (end.column - start.column))
        } else {
            EditorPosition::new(end.line + (end.line - start.line), end.column)
        };
        api.edit(vec![EditorEdit::new(
            EditorRange::new(end, end),
            api.selected_text(),
        )]);
        api.set_selections(vec![EditorSelection::new(end, next)]);
    } else {
        api.run(EditorCommand::DuplicateLinesDown);
    }
}

/// Complete Current Statement (Cmd+Shift+Enter): close delimiters, add a
/// semicolon or block and move to an indented line.
pub(crate) fn complete_statement() {
    let target = target();
    if target.locked() {
        return;
    }
    let Some(path) = store::pane_path(target.split()) else {
        return;
    };
    let Some((revision, api)) = target.api() else {
        return;
    };
    let text = store::format::display(store::pane_content(target.split())).to_string();
    if api.value() != text.as_str() {
        return;
    }
    let Some(selection) = api.selections().last().copied() else {
        return;
    };
    let pos = TextPosition {
        line: selection.head.line,
        column: selection.head.column,
    };
    let transform = app_services()
        .lsp
        .complete_statement(&path, &text, pos)
        .ok()
        .flatten();
    let Some(transform) = transform else {
        return;
    };
    let Some((now, current)) = target.api() else {
        return;
    };
    if now != revision
        || store::pane_path(target.split()).as_deref() != Some(path.as_path())
        || current.value() != text.as_str()
        || current.selections().last() != Some(&selection)
    {
        return;
    }
    let range = nsh_base::editor::EditorRange::new(
        EditorPosition::new(transform.range.start.line, transform.range.start.column),
        EditorPosition::new(transform.range.end.line, transform.range.end.column),
    );
    current.edit(vec![EditorEdit::new(range, transform.new_text)]);
    if let Some(caret) = transform.caret {
        current.set_selections(vec![EditorSelection::caret(EditorPosition::new(
            caret.line,
            caret.column,
        ))]);
    }
    current.focus();
}

fn diagnostic_position(d: &Diagnostic) -> EditorPosition {
    d.range.map_or_else(
        || EditorPosition::new(d.line.saturating_sub(1), d.column.saturating_sub(1)),
        |r| EditorPosition::new(r.start.line, r.start.column),
    )
}

fn destination(
    diagnostics: &[Diagnostic],
    cursor: EditorPosition,
    next: bool,
) -> Option<EditorPosition> {
    let errors = diagnostics
        .iter()
        .any(|d| d.severity == DiagnosticSeverity::Error);
    let positions = diagnostics
        .iter()
        .filter(|d| !errors || d.severity == DiagnosticSeverity::Error)
        .map(diagnostic_position);
    if next {
        positions
            .clone()
            .filter(|&p| p > cursor)
            .min()
            .or_else(|| positions.min())
    } else {
        positions
            .clone()
            .filter(|&p| p < cursor)
            .max()
            .or_else(|| positions.max())
    }
}

pub(crate) fn diagnostic(next: bool) {
    let Some((_, api)) = target().api() else {
        return;
    };
    let Some(cursor) = api.selections().last().map(|s| s.head) else {
        return;
    };
    let diagnostics = super::inspection::filter_current(store::focused_file_diagnostics());
    if let Some(to) = destination(&diagnostics, cursor, next) {
        api.focus();
        api.set_selections(vec![EditorSelection::caret(to)]);
    }
}

// Keep the exact starting selection (including its direction) to retrace
// an expansion. Coalesce repeated keys while the language service is busy.
#[derive(Clone, Default)]
struct Expansion {
    request: u64,
    target: EditorTarget,
    index: usize,
    source: SharedString,
    steps: Vec<EditorSelection>,
    level: usize,
    pending: bool,
}

impl Expansion {
    fn step(&mut self, grow: bool) -> Option<EditorSelection> {
        if grow {
            self.level += 1;
        } else {
            self.level = self.level.saturating_sub(1);
        }
        if self.pending {
            return None;
        }
        self.level = self.level.min(self.steps.len() - 1);
        Some(self.steps[self.level])
    }
}

fn levels(initial: EditorSelection, ranges: Vec<TextRange>) -> Vec<EditorSelection> {
    let pos = |p: TextPosition| EditorPosition::new(p.line, p.column);
    let mut steps = vec![initial];
    let (mut left, mut right) = (
        initial.anchor.min(initial.head),
        initial.anchor.max(initial.head),
    );
    for range in ranges {
        let (start, end) = (pos(range.start), pos(range.end));
        if start <= left && right <= end && (start < left || right < end) {
            steps.push(if initial.anchor > initial.head {
                EditorSelection::new(end, start)
            } else {
                EditorSelection::new(start, end)
            });
            (left, right) = (start, end);
        }
    }
    steps
}

fn fallback(api: &EditorApi, grow: bool) {
    api.run(if grow {
        EditorCommand::ExpandSelection
    } else {
        EditorCommand::ShrinkSelection
    });
}

pub(crate) fn expand(grow: bool) {
    let target = target();
    let Some((revision, api)) = target.api() else {
        return;
    };
    api.focus();
    let selections = api.selections();
    let [initial] = selections.as_slice() else {
        return fallback(&api, grow);
    };
    let initial = *initial;
    let Some(index) = target.index() else { return };
    let Some((path, source)) = store::active_file_snapshot() else {
        return;
    };
    let state = local::<Expansion>();
    let matches = state.with_untracked(|s| {
        target == s.target
            && index == s.index
            && s.source == source
            && s.steps.get(if s.pending { 0 } else { s.level }) == Some(&initial)
    });
    if matches {
        let mut next = None;
        state.update(|s| next = s.step(grow));
        if let Some(next) = next {
            api.set_selections(vec![next]);
        }
        return;
    }
    if !grow {
        return fallback(&api, false);
    }
    let request = state.with_untracked(|s| s.request + 1);
    state.set(Expansion {
        request,
        target,
        index,
        source: source.clone(),
        steps: vec![initial],
        level: 1,
        pending: true,
    });
    let start = initial.anchor.min(initial.head);
    let pos = TextPosition {
        line: start.line,
        column: start.column,
    };
    let lsp = app_services().lsp;
    plugins::background_task(
        move |_| {
            lsp.selection_ranges(&path, &store::format::display(source), pos)
                .map_err(|e| e.to_string())
        },
        move |result| {
            if state.with_untracked(|s| s.request != request) {
                return;
            }
            let Some((_, api)) = target.api().filter(|(r, _)| {
                *r == revision && target.index() == Some(index) && EditorTarget::active() == target
            }) else {
                state.set(Expansion {
                    request,
                    ..Default::default()
                });
                return;
            };
            let steps = match result {
                Ok(ranges) => levels(initial, ranges),
                Err(error) => {
                    store::set_status_custom(error);
                    vec![initial]
                }
            };
            if steps.len() == 1 {
                let level = state.with_untracked(|s| s.level);
                state.set(Expansion {
                    request,
                    ..Default::default()
                });
                for _ in 0..level {
                    fallback(&api, true);
                }
            } else {
                state.update(|s| {
                    s.pending = false;
                    s.steps = steps;
                    s.level = s.level.min(s.steps.len() - 1);
                });
                api.set_selections(vec![state.with_untracked(|s| s.steps[s.level])]);
            }
        },
    );
}

pub(crate) fn utf16_to_byte(text: &str, target: u32) -> Option<usize> {
    if target == 0 {
        return Some(0);
    }
    let mut units = 0u32;
    for (index, ch) in text.char_indices() {
        if units == target {
            return Some(index);
        }
        units += ch.len_utf16() as u32;
        if units == target {
            return Some(index + ch.len_utf8());
        }
        if units > target {
            return None;
        }
    }
    (units == target).then_some(text.len())
}

fn floor_char_boundary(text: &str, mut byte: usize) -> usize {
    byte = byte.min(text.len());
    while byte > 0 && !text.is_char_boundary(byte) {
        byte -= 1;
    }
    byte
}

pub(crate) fn byte_to_utf16(text: &str, byte: usize) -> u32 {
    let end = floor_char_boundary(text, byte);
    text[..end].encode_utf16().count() as u32
}

fn position_at_byte(text: &str, byte: usize) -> EditorPosition {
    let byte = floor_char_boundary(text, byte);
    let before = &text[..byte];
    let line = before.bytes().filter(|&b| b == b'\n').count() as u32;
    let start = before.rfind('\n').map_or(0, |index| index + 1);
    let column = text[start..byte].encode_utf16().count() as u32;
    EditorPosition::new(line, column)
}

fn is_word_char(ch: char) -> bool {
    ch.is_alphanumeric() || matches!(ch, '_' | '$' | '@')
}

fn word_bounds(text: &str, byte: usize) -> Option<(usize, usize)> {
    let mut byte = byte.min(text.len());
    while byte > 0 && !text.is_char_boundary(byte) {
        byte -= 1;
    }
    let anchor = if text[byte..].chars().next().is_some_and(is_word_char) {
        byte
    } else {
        let before = text[..byte].chars().next_back()?;
        if !is_word_char(before) {
            return None;
        }
        byte - before.len_utf8()
    };
    let mut start = anchor;
    while let Some(ch) = text[..start].chars().next_back() {
        if is_word_char(ch) {
            start -= ch.len_utf8();
        } else {
            break;
        }
    }
    let mut end = anchor;
    while let Some(ch) = text[end..].chars().next() {
        if is_word_char(ch) {
            end += ch.len_utf8();
        } else {
            break;
        }
    }
    (end > start).then_some((start, end))
}

fn title_case(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut word_start = true;
    for ch in text.chars() {
        if ch.is_alphabetic() {
            if word_start {
                out.extend(ch.to_uppercase());
                word_start = false;
            } else {
                out.extend(ch.to_lowercase());
            }
        } else {
            out.push(ch);
            if !ch.is_alphanumeric() {
                word_start = true;
            }
        }
    }
    out
}

fn cycle_case(text: &str) -> String {
    let letters: Vec<char> = text.chars().filter(|ch| ch.is_alphabetic()).collect();
    if letters.is_empty() {
        return text.to_owned();
    }
    if letters.iter().all(|ch| ch.is_lowercase()) {
        text.to_uppercase()
    } else if letters.iter().all(|ch| ch.is_uppercase()) {
        title_case(text)
    } else {
        text.to_lowercase()
    }
}

/// Toggle Case cycles lowercase, uppercase and title case for every
/// selection (a caret toggles the word under it).
pub(crate) fn toggle_case() {
    let target = target();
    if target.locked() {
        return;
    }
    let Some((_, api)) = target.api() else {
        return;
    };
    let text = store::format::display(store::pane_content(target.split())).to_string();
    if api.value() != text {
        return;
    }
    let selections = api.selections();
    if selections.is_empty() {
        return;
    }
    let primary = selections.len() - 1;
    struct Planned {
        start: u32,
        end: u32,
        len: u32,
        index: usize,
        reversed: bool,
    }
    let mut planned = Vec::new();
    let mut edits = Vec::new();
    for (index, selection) in selections.iter().copied().enumerate() {
        let anchor = api.position_to_offset(selection.anchor);
        let head = api.position_to_offset(selection.head);
        let (start_u, end_u) = (anchor.min(head), anchor.max(head));
        let Some(start_b) = utf16_to_byte(&text, start_u) else {
            continue;
        };
        let Some(end_b) = utf16_to_byte(&text, end_u) else {
            continue;
        };
        let (range_start_u, range_end_u, range_start_b, range_end_b) = if start_u == end_u {
            let Some((start, end)) = word_bounds(&text, start_b) else {
                continue;
            };
            (
                byte_to_utf16(&text, start),
                byte_to_utf16(&text, end),
                start,
                end,
            )
        } else {
            (start_u, end_u, start_b, end_b)
        };
        let original = &text[range_start_b..range_end_b];
        let replacement = cycle_case(original);
        let changed = replacement != original;
        if changed {
            edits.push(EditorEdit::new(
                EditorRange::new(
                    api.offset_to_position(range_start_u),
                    api.offset_to_position(range_end_u),
                ),
                replacement.clone(),
            ));
        }
        let (map_start, map_end, map_len) = if changed {
            (
                range_start_u,
                range_end_u,
                replacement.encode_utf16().count() as u32,
            )
        } else {
            (start_u, end_u, end_u - start_u)
        };
        planned.push(Planned {
            start: map_start,
            end: map_end,
            len: map_len,
            index,
            reversed: selection.anchor > selection.head,
        });
    }
    if edits.is_empty() {
        return;
    }
    api.edit(edits);
    planned.sort_by_key(|item| (item.start, item.end));
    let mut delta = 0i64;
    let mut mapped: Vec<(bool, EditorSelection)> = Vec::with_capacity(planned.len());
    for item in planned {
        let new_start = (i64::from(item.start) + delta) as u32;
        let new_end = new_start.saturating_add(item.len);
        delta += i64::from(item.len) - i64::from(item.end - item.start);
        let (first, second) = (
            api.offset_to_position(new_start),
            api.offset_to_position(new_end),
        );
        let selection = if item.reversed {
            EditorSelection::new(second, first)
        } else {
            EditorSelection::new(first, second)
        };
        mapped.push((item.index == primary, selection));
    }
    mapped.sort_by_key(|(is_primary, _)| *is_primary);
    api.set_selections(mapped.into_iter().map(|(_, selection)| selection).collect());
    api.focus();
}

/// Fold or unfold ranges that hold comments/documentation (`pane_folds`).
pub(crate) fn fold_comments(collapse: bool) {
    let target = target();
    if target.locked() {
        return;
    }
    let Some((_, api)) = target.api() else {
        return;
    };
    let ranges: Vec<_> = store::pane_folds(target.split())
        .into_iter()
        .filter(|range| matches!(range.kind.as_deref(), Some("comment" | "documentation")))
        .collect();
    api.focus();
    for range in ranges {
        if collapse {
            api.fold(range.start_line);
        } else {
            api.unfold(range.start_line);
        }
    }
}

pub(crate) fn fold_level(level: u8) {
    let Some((_, api)) = target().api() else {
        return;
    };
    api.focus();
    api.fold_level(u32::from(level));
}

/// Expand folds up to `level`, keeping deeper levels folded.
pub(crate) fn expand_level(level: u8) {
    let Some((_, api)) = target().api() else {
        return;
    };
    api.focus();
    api.run(EditorCommand::UnfoldAll);
    for deeper in u32::from(level).saturating_add(1)..=16 {
        api.fold_level(deeper);
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Scan {
    Code,
    LineComment,
    BlockComment,
    String(u8),
}

/// The innermost `{ ... }` block enclosing `offset` (byte offsets).
fn code_block_span(text: &str, offset: usize) -> Option<(usize, usize)> {
    let bytes = text.as_bytes();
    let mut stack = Vec::new();
    let mut pairs = Vec::new();
    let mut state = Scan::Code;
    let mut at = 0;
    while at < bytes.len() {
        let byte = bytes[at];
        match state {
            Scan::LineComment => {
                if byte == b'\n' {
                    state = Scan::Code;
                }
                at += 1;
            }
            Scan::BlockComment => {
                if byte == b'*' && bytes.get(at + 1) == Some(&b'/') {
                    state = Scan::Code;
                    at += 2;
                } else {
                    at += 1;
                }
            }
            Scan::String(quote) => {
                if byte == b'\\' {
                    at += 2;
                    continue;
                }
                if byte == quote || (byte == b'\n' && quote != b'`') {
                    state = Scan::Code;
                }
                at += 1;
            }
            Scan::Code => match byte {
                b'/' if bytes.get(at + 1) == Some(&b'/') => {
                    state = Scan::LineComment;
                    at += 2;
                }
                b'/' if bytes.get(at + 1) == Some(&b'*') => {
                    state = Scan::BlockComment;
                    at += 2;
                }
                b'\'' | b'"' | b'`' => {
                    state = Scan::String(byte);
                    at += 1;
                }
                b'{' => {
                    stack.push(at);
                    at += 1;
                }
                b'}' => {
                    if let Some(open) = stack.pop() {
                        pairs.push((open, at));
                    }
                    at += 1;
                }
                _ => at += 1,
            },
        }
    }
    pairs
        .into_iter()
        .filter(|&(open, close)| open <= offset && offset <= close)
        .min_by_key(|&(open, close)| close - open)
}

pub(crate) fn code_block_start() {
    move_to_code_block(false);
}

pub(crate) fn code_block_end() {
    move_to_code_block(true);
}

fn move_to_code_block(end: bool) {
    let target = target();
    if target.locked() {
        return;
    }
    let Some((_, api)) = target.api() else {
        return;
    };
    let text = store::format::display(store::pane_content(target.split())).to_string();
    if api.value() != text {
        return;
    }
    let selections = api.selections();
    if selections.is_empty() {
        return;
    }
    let mut moved = Vec::with_capacity(selections.len());
    let mut changed = false;
    for selection in selections {
        let offset = api.position_to_offset(selection.head) as usize;
        let byte = utf16_to_byte(&text, offset as u32);
        let destination = byte
            .and_then(|byte| code_block_span(&text, byte))
            .map(|(open, close)| position_at_byte(&text, if end { close } else { open }));
        let position = destination.unwrap_or(selection.head);
        changed |= position != selection.head;
        moved.push(EditorSelection::caret(position));
    }
    if changed {
        api.focus();
        api.set_selections(moved);
    }
}

fn caret_page_bounds(api: &EditorApi, position: EditorPosition) -> Option<Bounds<Points>> {
    api.range_bounds(EditorRange::new(position, position))
        .into_iter()
        .next()
        .map(|bounds| bounds.page_bounds)
}

fn line_utf16_len(text: &str, line: u32) -> Option<u32> {
    text.split('\n')
        .nth(line as usize)
        .map(|line| line.encode_utf16().count() as u32)
}

/// The text position nearest `page` in the visible rows of an editor.
pub(crate) fn column_position(
    api: &EditorApi,
    text: &str,
    page: Point<Points>,
) -> Option<EditorPosition> {
    let visible = api.visible_range();
    let first = visible.start.line;
    let last = visible.end.line.max(first);
    let mut line = None;
    for candidate in first..=last {
        let Some(bounds) = caret_page_bounds(api, EditorPosition::new(candidate, 0)) else {
            continue;
        };
        if bounds.top() <= page.y {
            line = Some(candidate);
        } else {
            line.get_or_insert(candidate);
            break;
        }
    }
    let line = line.unwrap_or(first);
    let len = line_utf16_len(text, line).unwrap_or(0);
    let column = column_at_x(api, line, len, page);
    Some(EditorPosition::new(line, column))
}

fn column_at_x(api: &EditorApi, line: u32, len: u32, page: Point<Points>) -> u32 {
    if len == 0 {
        return 0;
    }
    let bounds = |column: u32| caret_page_bounds(api, EditorPosition::new(line, column));
    // First column whose caret row reaches `page.y`.
    let (mut low, mut high) = (0u32, len + 1);
    while low < high {
        let middle = low + (high - low) / 2;
        match bounds(middle.min(len)) {
            Some(bounds) if bounds.top().0 + bounds.size.height.0 > page.y.0 => high = middle,
            Some(_) => low = middle + 1,
            None => break,
        }
    }
    let row_column = low.min(len);
    let row_y = bounds(row_column)
        .or_else(|| bounds(len))
        .map_or(page.y.0, |bounds| bounds.top().0);
    // Last column on that row.
    let (mut low, mut high) = (0u32, len + 1);
    while low < high {
        let middle = low + (high - low) / 2;
        match bounds(middle.min(len)) {
            Some(bounds) if bounds.top().0 > row_y + 0.5 => high = middle,
            Some(_) => low = middle + 1,
            None => break,
        }
    }
    let row_end = low.saturating_sub(1).min(len);
    // First column at or right of the pointer, then pick the nearer caret.
    let x = |column: u32| bounds(column).map_or(f32::INFINITY, |bounds| bounds.left().0);
    let (mut low, mut high) = (row_column, row_end);
    while low < high {
        let middle = low + (high - low) / 2;
        if x(middle) < page.x.0 {
            low = middle + 1;
        } else {
            high = middle;
        }
    }
    let upper = low;
    if upper <= row_column {
        return row_column;
    }
    let lower = upper.saturating_sub(1);
    if (page.x.0 - x(lower)).abs() <= (x(upper) - page.x.0).abs() {
        lower
    } else {
        upper
    }
}

/// One selection per line in a rectangular block from `anchor` to `head`.
pub(crate) fn block_selections(
    anchor: EditorPosition,
    head: EditorPosition,
    text: &str,
) -> Vec<EditorSelection> {
    let lines: Vec<&str> = text.split('\n').collect();
    let count = lines.len().saturating_sub(1) as u32;
    let top = anchor.line.min(head.line).min(count);
    let bottom = anchor.line.max(head.line).min(count);
    let mut selections: Vec<EditorSelection> = (top..=bottom)
        .map(|line| {
            let len = lines
                .get(line as usize)
                .map_or(0, |text| text.encode_utf16().count() as u32);
            EditorSelection::new(
                EditorPosition::new(line, anchor.column.min(len)),
                EditorPosition::new(line, head.column.min(len)),
            )
        })
        .collect();
    if head.line < anchor.line && selections.len() > 1 {
        let primary = selections.remove(0);
        selections.push(primary);
    }
    selections
}

#[cfg(test)]
mod tests {
    use super::*;
    use nsh_base::editor::{EditorCompletionRequest, editor};
    use nsh_core::platform::Os;
    use nsh_testing::Headless;
    use open_deveco_core::KeymapSettings;

    #[component]
    fn EditingHarness() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        plugins::initialize();
        store::seed_plugin_editor_arkts("alpha\nbeta");
        crate::workbench::apply_keymap(KeymapSettings::default());
        crate::workbench::bind(false);
        let target = EditorTarget::Primary;
        let handle = target.mount();
        let focused = crate::editor::find::source_focus(target);
        let complete = signal(false);
        let selected = signal(false);
        view()
            .size_full()
            .flex_col()
            .child(text(|| {
                format!("Text {:?}", store::active_content().as_str())
            }))
            .child(text(move || {
                format!(
                    "Focus {} Completion {} Selection {}",
                    focused.get(),
                    complete.get(),
                    selected.get()
                )
            }))
            .child(
                nsh_base::button()
                    .on_press(move || {
                        crate::workbench::apply_keymap(KeymapSettings {
                            preset: KeymapPreset::VsCode,
                            ..Default::default()
                        });
                        target.focus_source();
                    })
                    .child(text("VS Code")),
            )
            .child(
                editor()
                    .auto_focus(true)
                    .component_ref(&handle)
                    .test_id("editing-harness-editor")
                    .w_full()
                    .flex_1()
                    .language(|| Some("typescript".into()))
                    .value(|| Some(store::active_content()))
                    .on_change(move |text: &SharedString| {
                        target.changed(None);
                        store::update_active_content(text.clone());
                    })
                    .on_focus(move || {
                        target.focused();
                        focused.set(true);
                    })
                    .on_blur(move || focused.set(false))
                    .on_selection_change(move |s: &Vec<EditorSelection>| {
                        target.changed(Some(s));
                        selected.set(s.iter().any(|s| s.head != s.anchor));
                    })
                    .completion(true)
                    .on_completion_request(move |_: &EditorCompletionRequest| complete.set(true)),
            )
    }

    fn start(os: Os) -> Headless {
        let mut cfg = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<EditingHarness>());
        cfg.environment.os = os;
        Headless::start(cfg).unwrap()
    }

    #[component]
    fn CommandHarness() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        plugins::initialize();
        store::seed_plugin_editor_arkts("foo foo\nfoo");
        crate::workbench::apply_keymap(KeymapSettings::default());
        crate::workbench::bind(false);
        let target = EditorTarget::Primary;
        let handle = target.mount();
        let focused = crate::editor::find::source_focus(target);
        view()
            .size_full()
            .flex_col()
            .child(text(|| {
                format!("Text {:?}", store::active_content().as_str())
            }))
            .child(text(move || format!("Focus {}", focused.get())))
            .child(
                nsh_base::button()
                    .on_press(|| (crate::workbench::action("editing.sort_ascending").run)())
                    .child(text("Sort ascending")),
            )
            .child(
                editor()
                    .auto_focus(true)
                    .component_ref(&handle)
                    .test_id("command-harness-editor")
                    .w_full()
                    .flex_1()
                    .language(|| Some("typescript".into()))
                    .value(|| Some(store::active_content()))
                    .on_change(move |text: &SharedString| {
                        target.changed(None);
                        store::update_active_content(text.clone());
                    })
                    .on_focus(move || {
                        target.focused();
                        focused.set(true);
                    })
                    .on_blur(move || focused.set(false))
                    .on_selection_change(move |s: &Vec<EditorSelection>| {
                        target.changed(Some(s));
                    }),
            )
    }

    fn start_command(os: Os) -> Headless {
        let mut cfg = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<CommandHarness>());
        cfg.environment.os = os;
        Headless::start(cfg).unwrap()
    }

    #[test]
    fn focused_line_commands_override_editor_defaults_and_keep_undo() -> Result<(), String> {
        let mut app = start(Os::Linux);
        app.wait_for("Focus true Completion false Selection false")?;
        app.press_key("ctrl+d")?;
        app.wait_for(r#"Text "alpha\nalpha\nbeta""#)?;
        app.press_key("alt+shift+down")?;
        app.wait_for(r#"Text "alpha\nbeta\nalpha""#)?;
        app.press_key("ctrl+/")?;
        app.wait_for(r#"Text "alpha\nbeta\n// alpha""#)?;
        app.press_key("ctrl+y")?;
        app.wait_for(r#"Text "alpha\nbeta""#)?;
        app.press_key("ctrl+z")?;
        app.wait_for(r#"Text "alpha\nbeta\n// alpha""#)?;
        app.press_key("ctrl+space")?;
        app.wait_for("Focus true Completion true Selection false")
    }

    #[test]
    fn switching_presets_releases_the_deveco_duplicate_shortcut() -> Result<(), String> {
        let mut app = start(Os::MacOs);
        app.wait_for("Focus true Completion false Selection false")?;
        app.press_key("cmd+d")?;
        app.wait_for(r#"Text "alpha\nalpha\nbeta""#)?;
        app.press("VS Code")?;
        app.wait_for("Focus true Completion false Selection false")?;
        app.press_key("cmd+d")?;
        app.wait_for("Focus true Completion false Selection true")?;
        app.wait_for(r#"Text "alpha\nalpha\nbeta""#)
    }

    #[test]
    fn syntax_expansion_skips_partial_nodes_and_retraces_backward_selection() {
        let p = |column| EditorPosition::new(0, column);
        let r = |start, end| TextRange {
            start: TextPosition {
                line: 0,
                column: start,
            },
            end: TextPosition {
                line: 0,
                column: end,
            },
        };
        let initial = EditorSelection::new(p(5), p(3));
        let mut state = Expansion {
            steps: levels(initial, vec![r(3, 4), r(3, 5), r(2, 7), r(0, 8)]),
            ..Default::default()
        };
        assert_eq!(state.step(true), Some(EditorSelection::new(p(7), p(2))));
        assert_eq!(state.step(true), Some(EditorSelection::new(p(8), p(0))));
        assert_eq!(state.step(false), Some(EditorSelection::new(p(7), p(2))));
        assert_eq!(state.step(false), Some(initial));
    }

    #[test]
    fn diagnostic_navigation_prefers_errors_and_wraps_in_both_directions() {
        let make = |line, severity| Diagnostic {
            line,
            column: 2,
            severity,
            file: "active.ets".into(),
            message: String::new(),
            code: None,
            range: None,
        };
        let mut rows = vec![
            make(6, DiagnosticSeverity::Error),
            make(3, DiagnosticSeverity::Warning),
            make(2, DiagnosticSeverity::Error),
        ];
        rows[0].range = Some(TextRange {
            start: TextPosition { line: 4, column: 5 },
            end: TextPosition { line: 4, column: 6 },
        });
        let first = EditorPosition::new(1, 1);
        let last = EditorPosition::new(4, 5);
        assert_eq!(destination(&rows, first, true), Some(last));
        assert_eq!(destination(&rows, last, true), Some(first));
        assert_eq!(destination(&rows, first, false), Some(last));
        assert_eq!(
            destination(&rows[1..2], first, true),
            Some(EditorPosition::new(2, 1))
        );
        assert_eq!(destination(&[], first, true), None);
    }

    #[test]
    fn case_toggle_cycles_lower_upper_and_title_without_changing_other_text() {
        assert_eq!(cycle_case("hello world"), "HELLO WORLD");
        assert_eq!(cycle_case("HELLO WORLD"), "Hello World");
        assert_eq!(cycle_case("Hello World"), "hello world");
        assert_eq!(cycle_case("snake_case"), "SNAKE_CASE");
        assert_eq!(cycle_case("中文"), "中文");
        assert_eq!(title_case("hello-world o'neil"), "Hello-World O'Neil");
    }

    #[test]
    fn word_bounds_handles_utf16_offsets_and_identifier_characters() {
        let text = "let 甲_$x = 1";
        let start = text.find('甲').unwrap();
        let end = start + "甲_$x".len();
        assert_eq!(word_bounds(text, start), Some((start, end)));
        assert_eq!(word_bounds(text, start + 1), Some((start, end)));
        assert_eq!(word_bounds(text, 0), Some((0, 3)));
        assert_eq!(word_bounds(text, 11), None);
        assert_eq!(utf16_to_byte("甲a", 1), Some(3));
        assert_eq!(byte_to_utf16("甲a", 3), 1);
    }

    #[test]
    fn code_block_span_skips_comments_and_strings() {
        let text = "fn f() {\n  // }\n  let s = \"}\";\n  if x {\n    y();\n  }\n}";
        let inner = text.find("y();").unwrap();
        let if_open = text.find("if x").unwrap() + "if x ".len();
        assert_eq!(
            code_block_span(text, inner),
            Some((if_open, text.rfind("  }").unwrap() + 2))
        );
        let outer = text.find("let s").unwrap();
        assert_eq!(
            code_block_span(text, outer),
            Some((text.find('{').unwrap(), text.rfind('}').unwrap()))
        );
        assert_eq!(code_block_span("let x = 1;", 0), None);
    }

    #[test]
    fn block_selections_keep_rectangular_columns_and_primary_row() {
        let text = "abcdef\nx\nabcdef";
        let block = block_selections(EditorPosition::new(0, 1), EditorPosition::new(2, 4), text);
        assert_eq!(
            block,
            vec![
                EditorSelection::new(EditorPosition::new(0, 1), EditorPosition::new(0, 4)),
                EditorSelection::new(EditorPosition::new(1, 1), EditorPosition::new(1, 1)),
                EditorSelection::new(EditorPosition::new(2, 1), EditorPosition::new(2, 4)),
            ]
        );
        let upward = block_selections(EditorPosition::new(2, 4), EditorPosition::new(0, 1), text);
        assert_eq!(upward.last().unwrap().head.line, 0);
        assert!(
            upward
                .iter()
                .all(|selection| selection.anchor >= selection.head)
        );
        assert!(
            upward
                .iter()
                .any(|selection| selection.anchor > selection.head)
        );
    }

    #[test]
    fn editor_commands_toggle_case_add_carets_and_select_occurrences() -> Result<(), String> {
        let mut app = start(Os::Linux);
        app.wait_for("Focus true Completion false Selection false")?;
        app.press_key("ctrl+a")?;
        app.press_key("alt+shift+u")?;
        app.wait_for(r#"Text "ALPHA\nBETA""#)?;
        app.press_key("alt+shift+u")?;
        app.wait_for(r#"Text "Alpha\nBeta""#)?;
        Ok(())
    }

    #[test]
    fn add_caret_below_applies_typing_to_every_caret() -> Result<(), String> {
        let mut app = start(Os::Linux);
        app.wait_for("Focus true Completion false Selection false")?;
        app.press_key("ctrl+home")?;
        app.press_key("ctrl+alt+down")?;
        app.press_key("x")?;
        app.wait_for(r#"Text "xalpha\nxbeta""#)
    }

    #[test]
    fn select_all_occurrences_and_sort_lines_dispatch_through_registered_actions()
    -> Result<(), String> {
        let mut app = start_command(Os::Linux);
        app.wait_for("Focus true")?;
        app.press_key("ctrl+alt+shift+j")?;
        for key in ["b", "a", "r"] {
            app.press_key(key)?;
        }
        app.wait_for(r#"Text "bar bar\nbar""#)?;
        app.press_key("ctrl+a")?;
        app.press("Sort ascending")?;
        app.wait_for(r#"Text "bar\nbar bar""#)
    }

    #[test]
    fn sort_lines_action_sorts_whole_document_from_a_single_caret() -> Result<(), String> {
        let mut app = start_command(Os::Linux);
        app.wait_for("Focus true")?;
        app.press("Sort ascending")?;
        app.wait_for(r#"Text "foo\nfoo foo""#)
    }
}
