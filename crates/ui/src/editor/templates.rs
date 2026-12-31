//! Live templates, postfix completion and the Cmd+J / Cmd+Alt+J dialog.
//!
//! Template bodies come from the language service as plain text. Replacement
//! values are never interpreted as template syntax.
use crate::{plugins::EditorTarget, services::app_services, store};
use nsh_base::editor::{EditorApi, EditorEdit, EditorPosition, EditorRange, EditorSelection};
use nsh_core::prelude::*;
use open_deveco_core::model::{
    ExpansionKey, LiveTemplate, LiveTemplateVariable, LiveTemplates, effective_template_variables,
};
use open_deveco_core::{
    ExpandedTemplate, LiveTemplateItem, LiveTemplateVariables, TemplateTabstop, TextPosition,
};
use std::path::{Path, PathBuf};

fn push_units(out: &mut String, units: &mut usize, text: &str) {
    *units += text.encode_utf16().count();
    out.push_str(text);
}

fn builtin_value(name: &str, file: &Path, project: &str) -> Option<String> {
    match name {
        "NAME" => Some(
            file.file_stem()
                .and_then(|n| n.to_str())
                .unwrap_or_default()
                .to_owned(),
        ),
        "FILE_NAME" => Some(
            file.file_name()
                .and_then(|n| n.to_str())
                .unwrap_or_default()
                .to_owned(),
        ),
        "PROJECT_NAME" => Some(project.to_owned()),
        _ => None,
    }
}

fn ident_end(chars: &[char], start: usize) -> usize {
    let Some(first) = chars.get(start) else {
        return start;
    };
    if !(first.is_ascii_alphabetic() || *first == '_') {
        return start;
    }
    let mut end = start + 1;
    while end < chars.len() && (chars[end].is_ascii_alphanumeric() || chars[end] == '_') {
        end += 1;
    }
    end
}

fn render_default(default: &str, file: &Path, project: &str) -> String {
    let chars: Vec<char> = default.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '\\' && i + 1 < chars.len() && matches!(chars[i + 1], '$' | '\\' | '}') {
            out.push(chars[i + 1]);
            i += 2;
            continue;
        }
        if chars[i] == '$' {
            if chars.get(i + 1) == Some(&'$') {
                out.push('$');
                i += 2;
                continue;
            }
            let braced = chars.get(i + 1) == Some(&'{');
            let start = if braced { i + 2 } else { i + 1 };
            let end = ident_end(&chars, start);
            if end > start {
                let name: String = chars[start..end].iter().collect();
                let closed = if braced {
                    chars.get(end) == Some(&'}')
                } else {
                    chars.get(end) == Some(&'$')
                };
                if closed && let Some(value) = builtin_value(&name, file, project) {
                    out.push_str(&value);
                    i = end + 1;
                    continue;
                }
            }
        }
        out.push(chars[i]);
        i += 1;
    }
    out
}

fn render_template(
    text: &str,
    file: &Path,
    project: &str,
    live: bool,
    variables: &[LiveTemplateVariable],
) -> (ExpandedTemplate, Option<usize>) {
    let user: BTreeMap<String, (u32, String)> = variables
        .iter()
        .enumerate()
        .map(|(index, variable)| {
            (
                variable.name.clone(),
                (
                    index as u32 + 1,
                    render_default(&variable.default, file, project),
                ),
            )
        })
        .collect();
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::new();
    let mut units = 0usize;
    let mut stops = Vec::new();
    let mut caret = None;
    let mut i = 0;
    while i < chars.len() {
        let ch = chars[i];
        if ch == '\\' && i + 1 < chars.len() && matches!(chars[i + 1], '$' | '\\' | '}') {
            push_units(&mut out, &mut units, &chars[i + 1].to_string());
            i += 2;
            continue;
        }
        if ch != '$' {
            push_units(&mut out, &mut units, &ch.to_string());
            i += 1;
            continue;
        }
        if chars.get(i + 1) == Some(&'$') {
            if live {
                push_units(&mut out, &mut units, "$");
            } else {
                push_units(&mut out, &mut units, "$$");
            }
            i += 2;
            continue;
        }
        let braced = chars.get(i + 1) == Some(&'{');
        let start = if braced { i + 2 } else { i + 1 };
        let end = ident_end(&chars, start);
        if end > start {
            let name: String = chars[start..end].iter().collect();
            let closed = if braced {
                chars.get(end) == Some(&'}')
            } else {
                chars.get(end) == Some(&'$')
            };
            if closed {
                if !braced && name == "END" && live {
                    caret.get_or_insert(units);
                    i = end + 1;
                    continue;
                }
                if let Some(value) = builtin_value(&name, file, project) {
                    push_units(&mut out, &mut units, &value);
                    i = end + 1;
                    continue;
                }
                if let Some((index, default)) = user.get(&name) {
                    let stop_start = units;
                    push_units(&mut out, &mut units, default);
                    stops.push(TemplateTabstop {
                        index: *index,
                        start: stop_start,
                        end: units,
                    });
                    i = end + 1;
                    continue;
                }
            }
        }
        push_units(&mut out, &mut units, "$");
        i += 1;
    }
    stops.sort_by_key(|stop| stop.index);
    (
        ExpandedTemplate {
            text: out,
            tabstops: stops,
            end: caret.unwrap_or(units),
        },
        caret,
    )
}

/// Render a template body with built-in substitutions only.
pub(crate) fn render(
    text: &str,
    file: &Path,
    project: &str,
    live: bool,
) -> (String, Option<usize>) {
    let (expanded, caret) = render_template(text, file, project, live, &[]);
    (expanded.text, caret)
}

fn render_expanded(
    text: &str,
    file: &Path,
    project: &str,
    definitions: &[LiveTemplateVariable],
) -> ExpandedTemplate {
    let variables = effective_template_variables(text, definitions);
    render_template(text, file, project, true, &variables).0
}

fn line_prefix(text: &str, cursor: EditorPosition) -> Option<&str> {
    let line = text
        .strip_prefix('\u{feff}')
        .unwrap_or(text)
        .split('\n')
        .nth(cursor.line as usize)?;
    let mut offset = 0;
    let mut column = 0;
    for ch in line.chars() {
        if column >= cursor.column {
            break;
        }
        column += ch.len_utf16() as u32;
        offset += ch.len_utf8();
    }
    (column == cursor.column).then_some(&line[..offset])
}

fn find<'a>(
    items: &'a LiveTemplates,
    language: &str,
    key: ExpansionKey,
    prefix: &str,
) -> Option<&'a LiveTemplate> {
    items.items.iter().find(|t| {
        t.enabled
            && t.key.unwrap_or(items.key) == key
            && !t.abbreviation.is_empty()
            && t.applies_to(language)
            && prefix.strip_suffix(&t.abbreviation).is_some_and(|before| {
                !before.ends_with(|ch: char| ch == '_' || ch == '$' || ch.is_alphanumeric())
            })
    })
}

fn is_script(path: &Path) -> bool {
    matches!(
        path.extension().and_then(|e| e.to_str()),
        Some("ets" | "ts" | "mts" | "cts" | "tsx" | "js" | "jsx" | "mjs" | "cjs")
    )
}

fn display_text(text: &SharedString) -> String {
    store::format::display(text.clone()).to_string()
}

fn position_at(base: EditorPosition, text: &str, target_units: usize) -> EditorPosition {
    let mut pos = base;
    let mut units = 0usize;
    for ch in text.chars() {
        if units >= target_units {
            break;
        }
        if ch == '\n' {
            pos.line += 1;
            pos.column = 0;
            units += 1;
        } else {
            let len = ch.len_utf16();
            pos.column += len as u32;
            units += len;
        }
    }
    pos
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ParsedSnippet {
    pub expanded: ExpandedTemplate,
    pub choices: Vec<(u32, Vec<String>)>,
    pub first_stop: Option<usize>,
}

/// Parse LSP/Zed snippet text (`$0`, `$n`, `${n}`, `${n:default}`, `${n|a,b|}`)
/// into expanded text and sorted UTF-16 tabstop offsets.
pub(crate) fn parse_snippet(input: &str) -> ParsedSnippet {
    let normalized = if input.contains('\r') {
        std::borrow::Cow::Owned(input.replace("\r\n", "\n").replace('\r', "\n"))
    } else {
        std::borrow::Cow::Borrowed(input)
    };
    let mut parser = SnippetParser {
        src: &normalized,
        at: 0,
        out: String::new(),
        raw_stops: Vec::new(),
        choices: BTreeMap::new(),
    };
    parser.parse_until(false);
    let mut end = None;
    let mut first_stop: Option<(u32, usize)> = None;
    let mut tabstops = Vec::new();
    for (index, start, stop_end) in &parser.raw_stops {
        if *index == 0 {
            end.get_or_insert(*start);
        } else {
            if first_stop.is_none_or(|(best_idx, _)| *index < best_idx) {
                first_stop = Some((*index, *start));
            }
            tabstops.push(TemplateTabstop {
                index: *index,
                start: *start,
                end: *stop_end,
            });
        }
    }
    tabstops.sort_by_key(|s| (s.index, s.start, s.end));
    let total_end = parser.out.encode_utf16().count();
    let choices = parser.choices.into_iter().collect();
    let first_stop = first_stop.map(|(_, pos)| pos).or(end);
    ParsedSnippet {
        expanded: ExpandedTemplate {
            text: parser.out,
            tabstops,
            end: end.unwrap_or(total_end),
        },
        choices,
        first_stop,
    }
}

struct SnippetParser<'a> {
    src: &'a str,
    at: usize,
    out: String,
    raw_stops: Vec<(u32, usize, usize)>,
    choices: std::collections::BTreeMap<u32, Vec<String>>,
}

impl SnippetParser<'_> {
    fn utf16_len(&self) -> usize {
        self.out.encode_utf16().count()
    }

    fn parse_until(&mut self, stop_at_brace: bool) {
        while let Some(ch) = self.src[self.at..].chars().next() {
            match ch {
                '}' if stop_at_brace => return,
                '\\' => self.parse_escape(false),
                '$' => self.parse_dollar(),
                _ => {
                    self.out.push(ch);
                    self.at += ch.len_utf8();
                }
            }
        }
    }

    fn parse_escape(&mut self, choice_mode: bool) {
        self.at += 1;
        match self.src[self.at..].chars().next() {
            Some(c @ ('$' | '}' | '\\')) => {
                self.out.push(c);
                self.at += c.len_utf8();
            }
            Some(c @ (',' | '|')) if choice_mode => {
                self.out.push(c);
                self.at += c.len_utf8();
            }
            _ => self.out.push('\\'),
        }
    }

    fn parse_dollar(&mut self) {
        let after = self.at + 1;
        let Some(next) = self.src.as_bytes().get(after).copied() else {
            self.out.push('$');
            self.at += 1;
            return;
        };
        if next.is_ascii_digit() {
            self.at = after;
            let num = self.read_number();
            let pos = self.utf16_len();
            self.raw_stops.push((num, pos, pos));
        } else if next == b'{' {
            self.parse_braced();
        } else if next.is_ascii_alphabetic() || next == b'_' {
            let start = self.at;
            self.at = after;
            while self
                .src
                .as_bytes()
                .get(self.at)
                .is_some_and(|b| b.is_ascii_alphanumeric() || *b == b'_')
            {
                self.at += 1;
            }
            // Leave unknown bare `$NAME` tokens untouched (matching live/legacy variables).
            self.out.push_str(&self.src[start..self.at]);
        } else {
            self.out.push('$');
            self.at += 1;
        }
    }

    fn parse_braced(&mut self) {
        let open = self.at;
        self.at += 2;
        match self.src.as_bytes().get(self.at).copied() {
            Some(b) if b.is_ascii_digit() => {
                let num = self.read_number();
                match self.src.as_bytes().get(self.at).copied() {
                    Some(b'}') => {
                        self.at += 1;
                        let pos = self.utf16_len();
                        self.raw_stops.push((num, pos, pos));
                    }
                    Some(b':') => {
                        self.at += 1;
                        let start = self.utf16_len();
                        self.parse_until(true);
                        if self.src.as_bytes().get(self.at) == Some(&b'}') {
                            self.at += 1;
                        }
                        let end = self.utf16_len();
                        self.raw_stops.push((num, start, end));
                    }
                    Some(b'|') => {
                        self.at += 1;
                        let start = self.utf16_len();
                        let opts = self.parse_choices();
                        if let Some(first) = opts.first() {
                            self.out.push_str(first);
                        }
                        let end = self.utf16_len();
                        self.raw_stops.push((num, start, end));
                        if !opts.is_empty() {
                            self.choices.entry(num).or_insert(opts);
                        }
                    }
                    _ => {
                        self.out.push_str("${");
                        self.at = open + 2;
                    }
                }
            }
            Some(b) if b.is_ascii_alphabetic() || b == b'_' => {
                let var_start = self.at;
                while self
                    .src
                    .as_bytes()
                    .get(self.at)
                    .is_some_and(|b| b.is_ascii_alphanumeric() || *b == b'_')
                {
                    self.at += 1;
                }
                match self.src.as_bytes().get(self.at).copied() {
                    Some(b'}') => {
                        self.at += 1;
                    }
                    Some(b':') => {
                        self.at += 1;
                        self.parse_until(true);
                        if self.src.as_bytes().get(self.at) == Some(&b'}') {
                            self.at += 1;
                        }
                    }
                    Some(b'|') => {
                        self.at += 1;
                        let opts = self.parse_choices();
                        if let Some(first) = opts.first() {
                            self.out.push_str(first);
                        }
                    }
                    _ => {
                        self.out.push_str(&self.src[open..=var_start]);
                        self.at = var_start + 1;
                    }
                }
            }
            _ => {
                self.out.push_str("${");
                self.at = open + 2;
            }
        }
    }

    fn read_number(&mut self) -> u32 {
        let mut n = 0u32;
        while let Some(b) = self.src.as_bytes().get(self.at).copied() {
            if !b.is_ascii_digit() {
                break;
            }
            n = n.saturating_mul(10).saturating_add(u32::from(b - b'0'));
            self.at += 1;
        }
        n
    }

    fn parse_choices(&mut self) -> Vec<String> {
        let mut items = Vec::new();
        let mut current = String::new();
        while let Some(ch) = self.src[self.at..].chars().next() {
            match ch {
                '|' => {
                    self.at += 1;
                    if self.src.as_bytes().get(self.at) == Some(&b'}') {
                        self.at += 1;
                    }
                    items.push(current);
                    return items;
                }
                ',' => {
                    self.at += 1;
                    items.push(std::mem::take(&mut current));
                }
                '\\' => {
                    let saved = self.out.len();
                    self.parse_escape(true);
                    current.push_str(&self.out[saved..]);
                    self.out.truncate(saved);
                }
                _ => {
                    current.push(ch);
                    self.at += ch.len_utf8();
                }
            }
        }
        items.push(current);
        items
    }
}

use std::collections::BTreeMap;

pub(crate) fn line_indent(text: &str, line: u32) -> String {
    text.split('\n')
        .nth(line as usize)
        .unwrap_or_default()
        .chars()
        .take_while(|c| *c == ' ' || *c == '\t')
        .collect()
}

pub(crate) fn indent_expanded(expanded: ExpandedTemplate, indent: &str) -> ExpandedTemplate {
    let ExpandedTemplate {
        text: raw_text,
        tabstops: raw_stops,
        end: raw_end,
    } = expanded;
    if indent.is_empty() || !raw_text.contains('\n') {
        return ExpandedTemplate {
            text: raw_text,
            tabstops: raw_stops,
            end: raw_end,
        };
    }
    let indent_units = indent.encode_utf16().count();
    let offset = |old: usize| -> usize {
        let mut seen = 0usize;
        let mut next = 0usize;
        for ch in raw_text.chars() {
            if seen >= old {
                break;
            }
            let units = ch.len_utf16();
            seen += units;
            next += units;
            if ch == '\n' {
                next += indent_units;
            }
        }
        next
    };
    let text = raw_text.replace('\n', &format!("\n{indent}"));
    let tabstops = raw_stops
        .into_iter()
        .map(|stop| TemplateTabstop {
            index: stop.index,
            start: offset(stop.start),
            end: offset(stop.end),
        })
        .collect();
    ExpandedTemplate {
        text,
        tabstops,
        end: offset(raw_end),
    }
}

#[derive(Clone, Default)]
struct SnippetStop {
    start: usize,
    end: usize,
    choices: Vec<String>,
    choice_index: usize,
}

#[derive(Clone, Default)]
struct TabSession {
    target: Option<EditorTarget>,
    path: Option<PathBuf>,
    stops: Vec<SnippetStop>,
    current: usize,
    end: usize,
    last_text: String,
}

fn session() -> Signal<TabSession> {
    crate::projects::local::<TabSession>()
}

fn utf16_offset_at(text: &str, pos: EditorPosition) -> usize {
    let mut line_start = 0usize;
    for (idx, part) in text.split_inclusive('\n').enumerate() {
        if idx as u32 == pos.line {
            let trimmed = part.strip_suffix('\n').unwrap_or(part);
            let mut units = 0u32;
            let mut byte_in_line = 0usize;
            for ch in trimmed.chars() {
                if units >= pos.column {
                    break;
                }
                units += ch.len_utf16() as u32;
                byte_in_line += ch.len_utf8();
            }
            return text[..line_start + byte_in_line].encode_utf16().count();
        }
        line_start += part.len();
    }
    text.encode_utf16().count()
}

fn position_at_utf16(text: &str, target_units: usize) -> EditorPosition {
    position_at(EditorPosition::default(), text, target_units)
}

fn single_utf16_edit(old: &str, new: &str) -> Option<(usize, usize, usize)> {
    let prefix_bytes: usize = old
        .chars()
        .zip(new.chars())
        .take_while(|(a, b)| a == b)
        .map(|(c, _)| c.len_utf8())
        .sum();
    let suffix_bytes: usize = old[prefix_bytes..]
        .chars()
        .rev()
        .zip(new[prefix_bytes..].chars().rev())
        .take_while(|(a, b)| a == b)
        .map(|(c, _)| c.len_utf8())
        .sum();
    let old_end = old.len().checked_sub(suffix_bytes)?;
    let new_end = new.len().checked_sub(suffix_bytes)?;
    (old_end >= prefix_bytes && new_end >= prefix_bytes).then(|| {
        (
            old[..prefix_bytes].encode_utf16().count(),
            old[..old_end].encode_utf16().count(),
            new[..new_end].encode_utf16().count(),
        )
    })
}

fn selection_for_stop(text: &str, stop: &SnippetStop) -> EditorSelection {
    let start = position_at_utf16(text, stop.start);
    let end = position_at_utf16(text, stop.end);
    if start == end {
        EditorSelection::caret(start)
    } else {
        EditorSelection::new(start, end)
    }
}

fn sync_session_with_buffer(
    state: &mut TabSession,
    current_text: &str,
    selections: &[EditorSelection],
) -> bool {
    let [sel] = selections else {
        return false;
    };
    let Some(active) = state.stops.get(state.current).cloned() else {
        return false;
    };
    let sel_a = utf16_offset_at(current_text, sel.anchor);
    let sel_b = utf16_offset_at(current_text, sel.head);
    let (sel_start, sel_end) = (sel_a.min(sel_b), sel_a.max(sel_b));
    if current_text == state.last_text {
        return sel_start >= active.start && sel_end <= active.end;
    }
    let Some((edit_start, old_end, new_end)) = single_utf16_edit(&state.last_text, current_text)
    else {
        return false;
    };
    if edit_start < active.start || old_end > active.end {
        return false;
    }
    let delta = new_end as isize - old_end as isize;
    let updated_end = (active.end as isize + delta).max(active.start as isize) as usize;
    if sel_start < active.start || sel_end > updated_end {
        return false;
    }
    let old_stop_end = active.end;
    if let Some(current_stop) = state.stops.get_mut(state.current) {
        current_stop.end = updated_end;
    }
    for (idx, stop) in state.stops.iter_mut().enumerate() {
        if idx != state.current && stop.start >= old_stop_end {
            stop.start = (stop.start as isize + delta).max(0) as usize;
            stop.end = (stop.end as isize + delta).max(stop.start as isize) as usize;
        }
    }
    if state.end >= old_stop_end {
        state.end = (state.end as isize + delta).max(0) as usize;
    }
    state.last_text = current_text.to_owned();
    true
}

/// Start an interactive snippet tabstop session for an already-applied edit.
pub(crate) fn activate_snippet_session(
    target: EditorTarget,
    path: &Path,
    base_utf16: usize,
    expanded: ExpandedTemplate,
    choices: &[(u32, Vec<String>)],
) -> bool {
    let Some((_, api)) = target.api() else {
        return false;
    };
    let mut stops = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for stop in &expanded.tabstops {
        if stop.index == 0 || !seen.insert(stop.index) {
            continue;
        }
        let stop_choices = choices
            .iter()
            .find(|(idx, _)| *idx == stop.index)
            .map(|(_, list)| list.clone())
            .unwrap_or_default();
        stops.push(SnippetStop {
            start: base_utf16 + stop.start,
            end: base_utf16 + stop.end,
            choices: stop_choices,
            choice_index: 0,
        });
    }
    let end = base_utf16 + expanded.end;
    let current_text = api.value();
    let first = stops
        .first()
        .map(|stop| selection_for_stop(&current_text, stop))
        .unwrap_or_else(|| EditorSelection::caret(position_at_utf16(&current_text, end)));
    api.set_selections(vec![first]);
    api.focus();
    if stops.len() > 1
        || (stops.len() == 1 && end != stops[0].end)
        || stops.iter().any(|s| s.choices.len() > 1)
    {
        session().set(TabSession {
            target: Some(target),
            path: Some(path.to_path_buf()),
            stops,
            current: 0,
            end,
            last_text: current_text,
        });
    } else {
        session().set(TabSession::default());
    }
    true
}

/// Apply a rendered expansion at `range` and select its first tabstop.
fn apply_expanded(
    target: EditorTarget,
    path: &Path,
    range: EditorRange,
    mut expanded: ExpandedTemplate,
) -> bool {
    let Some((_, api)) = target.api() else {
        return false;
    };
    let text = display_text(&store::pane_content(target.split()));
    if api.value() != text.as_str() {
        return false;
    }
    let base_utf16 = utf16_offset_at(&text, range.start);
    let indent = line_indent(&text, range.start.line);
    expanded = indent_expanded(expanded, &indent);
    api.edit(vec![EditorEdit::new(range, expanded.text.clone())]);
    activate_snippet_session(target, path, base_utf16, expanded, &[])
}

pub(crate) fn has_session(target: EditorTarget) -> bool {
    let path = store::pane_path(target.split());
    session().with(|s| s.target == Some(target) && s.path == path && !s.stops.is_empty())
}

pub(crate) fn active_has_choices(target: EditorTarget) -> bool {
    let path = store::pane_path(target.split());
    session().with(|s| {
        s.target == Some(target)
            && s.path == path
            && s.stops
                .get(s.current)
                .is_some_and(|stop| stop.choices.len() > 1)
    })
}

/// Move to the next tabstop of the active template session.
pub(crate) fn advance_tabstop(target: EditorTarget) -> bool {
    step_tabstop(target, true)
}

/// Move to the previous tabstop of the active template session.
pub(crate) fn retreat_tabstop(target: EditorTarget) -> bool {
    step_tabstop(target, false)
}

fn step_tabstop(target: EditorTarget, forward: bool) -> bool {
    let path = store::pane_path(target.split());
    let Some((_, api)) = target.api() else {
        return false;
    };
    let selections = api.selections();
    let current_text = api.value();
    let mut state = session().with_untracked(|s| s.clone());
    if state.target != Some(target) || state.path != path {
        return false;
    }
    if !sync_session_with_buffer(&mut state, &current_text, &selections) {
        session().set(TabSession::default());
        return false;
    }
    if forward {
        if let Some(next_stop) = state.stops.get(state.current + 1) {
            state.current += 1;
            let selection = selection_for_stop(&current_text, next_stop);
            api.set_selections(vec![selection]);
            session().set(state);
        } else {
            let end_pos = position_at_utf16(&current_text, state.end);
            api.set_selections(vec![EditorSelection::caret(end_pos)]);
            session().set(TabSession::default());
        }
    } else if state.current > 0 {
        state.current -= 1;
        let selection = selection_for_stop(&current_text, &state.stops[state.current]);
        api.set_selections(vec![selection]);
        session().set(state);
    } else {
        let selection = selection_for_stop(&current_text, &state.stops[0]);
        api.set_selections(vec![selection]);
        session().set(state);
    }
    api.focus();
    true
}

/// Cycle options on a `${n|a,b,c|}` choice placeholder within an active session.
pub(crate) fn cycle_choice(target: EditorTarget, forward: bool) -> bool {
    let path = store::pane_path(target.split());
    let Some((_, api)) = target.api() else {
        return false;
    };
    let selections = api.selections();
    let current_text = api.value();
    let mut state = session().with_untracked(|s| s.clone());
    if state.target != Some(target) || state.path != path {
        return false;
    }
    if !sync_session_with_buffer(&mut state, &current_text, &selections) {
        session().set(TabSession::default());
        return false;
    }
    let Some(stop) = state.stops.get(state.current).cloned() else {
        return false;
    };
    if stop.choices.len() < 2 {
        return false;
    }
    let len = stop.choices.len();
    let next_idx = if forward {
        (stop.choice_index + 1) % len
    } else {
        (stop.choice_index + len - 1) % len
    };
    let replacement = stop.choices[next_idx].clone();
    let new_units = replacement.encode_utf16().count();
    let old_end = stop.end;
    let delta = new_units as isize - (stop.end - stop.start) as isize;
    let range = EditorRange::new(
        position_at_utf16(&current_text, stop.start),
        position_at_utf16(&current_text, stop.end),
    );
    api.edit(vec![EditorEdit::new(range, replacement)]);
    let next_text = api.value();
    if let Some(active) = state.stops.get_mut(state.current) {
        active.end = active.start + new_units;
        active.choice_index = next_idx;
    }
    for (idx, other) in state.stops.iter_mut().enumerate() {
        if idx != state.current && other.start >= old_end {
            other.start = (other.start as isize + delta).max(0) as usize;
            other.end = (other.end as isize + delta).max(other.start as isize) as usize;
        }
    }
    if state.end >= old_end {
        state.end = (state.end as isize + delta).max(0) as usize;
    }
    state.last_text = next_text.clone();
    let sel = selection_for_stop(&next_text, &state.stops[state.current]);
    api.set_selections(vec![sel]);
    session().set(state);
    api.focus();
    true
}

/// Exit the active snippet tabstop session while preserving buffer text.
pub(crate) fn cancel_tabstop(target: EditorTarget) -> bool {
    let path = store::pane_path(target.split());
    let should_clear = session()
        .with_untracked(|s| s.target == Some(target) && s.path == path && !s.stops.is_empty());
    if !should_clear {
        return false;
    }
    if let Some((_, api)) = target.api() {
        if let Some(sel) = api.selections().first() {
            api.set_selections(vec![EditorSelection::caret(sel.head)]);
        }
        api.focus();
    }
    session().set(TabSession::default());
    true
}

fn try_postfix(target: EditorTarget, api: &EditorApi, key: &str, apply: bool) -> bool {
    if key != "tab" {
        return false;
    }
    let Some(path) = store::pane_path(target.split()) else {
        return false;
    };
    if !is_script(&path) {
        return false;
    }
    let selections = api.selections();
    let [selection] = selections.as_slice() else {
        return false;
    };
    if selection.anchor != selection.head {
        return false;
    }
    let text = display_text(&store::pane_content(target.split()));
    if api.value() != text.as_str() {
        return false;
    }
    let custom = store::editor_pref(|p| p.customization.postfix_templates.clone());
    let pos = TextPosition {
        line: selection.head.line,
        column: selection.head.column,
    };
    let expansion = app_services()
        .lsp
        .postfix_expansion(&path, &text, pos, &custom)
        .ok()
        .flatten();
    let Some(expansion) = expansion else {
        return false;
    };
    if !apply {
        return true;
    }
    let range = EditorRange::new(
        EditorPosition::new(expansion.range.start.line, expansion.range.start.column),
        EditorPosition::new(expansion.range.end.line, expansion.range.end.column),
    );
    apply_expanded(target, &path, range, expansion.expanded)
}

fn resolve(target: EditorTarget, key: &str, apply: bool) -> bool {
    let key_name = match key {
        "tab" => ExpansionKey::Tab,
        "enter" => ExpansionKey::Enter,
        "space" => ExpansionKey::Space,
        _ => return false,
    };
    if !target.visible() || target.locked() {
        return false;
    }
    let Some((_, api)) = target.api() else {
        return false;
    };
    if key == "tab" && try_postfix(target, &api, key, apply) {
        return true;
    }
    let language = store::pane_language(target.split());
    if !store::editor_pref(|p| {
        let list = &p.customization.live_templates;
        list.items.iter().any(|t| {
            t.enabled && t.key.unwrap_or(list.key) == key_name && t.applies_to(language.as_str())
        })
    }) {
        return false;
    }
    let selections = api.selections();
    let [selection] = selections.as_slice() else {
        return false;
    };
    if selection.anchor != selection.head {
        return false;
    }
    let text = store::pane_content(target.split());
    let Some(before) = line_prefix(&text, selection.head) else {
        return false;
    };
    let matched = store::editor_pref(|p| {
        find(&p.customization.live_templates, &language, key_name, before).cloned()
    });
    let Some(item) = matched else { return false };
    if !apply {
        return true;
    }
    let Some(path) = store::pane_path(target.split()) else {
        return false;
    };
    if api.value() != store::format::display(text.clone()).as_str() {
        return false;
    }
    let mut start = selection.head;
    start.column -= item.abbreviation.encode_utf16().count() as u32;
    let expanded = render_expanded(&item.text, &path, &store::project_name(), &item.variables);
    apply_expanded(
        target,
        &path,
        EditorRange::new(start, selection.head),
        expanded,
    )
}

pub(crate) fn ready(target: EditorTarget, key: &str) -> bool {
    resolve(target, key, false)
}
pub(crate) fn expand(target: EditorTarget, key: &str) -> bool {
    resolve(target, key, true)
}

#[derive(Clone, Default)]
struct CatalogState {
    open: bool,
    surround: bool,
    query: String,
    items: Vec<LiveTemplateItem>,
}

fn catalog_state() -> Signal<CatalogState> {
    crate::projects::local::<CatalogState>()
}

fn filtered(state: &CatalogState) -> Vec<LiveTemplateItem> {
    let query = state.query.trim().to_ascii_lowercase();
    state
        .items
        .iter()
        .filter(|item| {
            query.is_empty()
                || item.abbreviation.to_ascii_lowercase().contains(&query)
                || item.description.to_ascii_lowercase().contains(&query)
        })
        .cloned()
        .collect()
}

fn class_name_at(content: &str, offset: usize) -> String {
    let prefix = &content[..offset.min(content.len())];
    let name_after = |text: &str, keyword: &str| -> Option<(usize, String)> {
        let idx = text.rfind(keyword)?;
        let rest = text[idx + keyword.len()..].trim_start();
        let name: String = rest
            .chars()
            .take_while(|c| c.is_alphanumeric() || *c == '_' || *c == '$')
            .collect();
        (!name.is_empty()).then_some((idx, name))
    };
    let nearest = ["struct ", "class ", "interface "]
        .into_iter()
        .filter_map(|keyword| name_after(prefix, keyword))
        .max_by_key(|(idx, _)| *idx)
        .or_else(|| {
            ["struct ", "class ", "interface "]
                .into_iter()
                .filter_map(|keyword| name_after(content, keyword))
                .max_by_key(|(idx, _)| *idx)
        });
    nearest.map(|(_, name)| name).unwrap_or_default()
}

fn byte_offset(text: &str, pos: EditorPosition) -> Option<usize> {
    let Some(line) = text.lines().nth(pos.line as usize) else {
        return (pos.column == 0 && text.ends_with('\n'))
            .then_some(text.len())
            .or_else(|| empty_line_offset(text, pos.line));
    };
    let line_start = line_start_offset(text, pos.line);
    let mut column = 0u32;
    for (idx, ch) in line.char_indices() {
        if column >= pos.column {
            return Some(line_start + idx);
        }
        if column + ch.len_utf16() as u32 > pos.column {
            return None;
        }
        column += ch.len_utf16() as u32;
    }
    (column == pos.column).then_some(line_start + line.len())
}

fn empty_line_offset(text: &str, line: u32) -> Option<usize> {
    let mut offset = 0usize;
    for (idx, part) in text.split_inclusive('\n').enumerate() {
        if idx as u32 == line {
            return Some(offset);
        }
        offset += part.len();
    }
    (line as usize == text.split('\n').count().saturating_sub(1)).then_some(text.len())
}

fn line_start_offset(text: &str, line: u32) -> usize {
    let mut offset = 0usize;
    for (idx, part) in text.split_inclusive('\n').enumerate() {
        if idx as u32 == line {
            return offset;
        }
        offset += part.len();
    }
    text.len()
}

/// Open the Insert Live Template (false) or Surround with Live Template (true) dialog.
pub(crate) fn open_catalog(surround: bool) {
    let target = EditorTarget::active();
    if !target.visible() || target.locked() {
        return;
    }
    let Some((_, api)) = target.api() else {
        return;
    };
    let Some(path) = store::pane_path(target.split()) else {
        return;
    };
    let text = display_text(&store::pane_content(target.split()));
    let Some(selection) = api.selections().last().copied() else {
        return;
    };
    let custom = store::editor_pref(|p| p.customization.live_templates.items.clone());
    let pos = TextPosition {
        line: selection.head.line,
        column: selection.head.column,
    };
    let mut items = app_services()
        .lsp
        .live_template_catalog(&path, &text, pos, &custom)
        .unwrap_or_default();
    if surround {
        items.retain(|item| item.body.contains("$SELECTION$"));
    }
    catalog_state().set(CatalogState {
        open: true,
        surround,
        query: String::new(),
        items,
    });
    api.blur();
}

pub(crate) fn catalog_open() -> bool {
    catalog_state().with(|c| c.open)
}
pub(crate) fn catalog_surround() -> bool {
    catalog_state().with(|c| c.surround)
}
pub(crate) fn catalog_query() -> String {
    catalog_state().with(|c| c.query.clone())
}
pub(crate) fn set_catalog_query(value: String) {
    catalog_state().update(|c| {
        c.query = value;
    });
}
pub(crate) fn catalog_matching() -> Vec<LiveTemplateItem> {
    catalog_state().with(filtered)
}
pub(crate) fn close_catalog() {
    catalog_state().update(|c| c.open = false);
    EditorTarget::active().focus_source();
}

/// Apply the item at `index` from the currently filtered dialog list.
pub(crate) fn choose_catalog(index: usize) {
    let state = catalog_state().with_untracked(|c| c.clone());
    let Some(item) = filtered(&state).get(index).cloned() else {
        return;
    };
    catalog_state().set(CatalogState::default());
    apply_item(item, state.surround);
}

fn local_fallback(
    body: &str,
    path: &Path,
    vars: &LiveTemplateVariables,
    definitions: &[LiveTemplateVariable],
) -> ExpandedTemplate {
    let replaced = body
        .replace("$SELECTION$", &vars.selection)
        .replace("$CLASS_NAME$", &vars.class_name)
        .replace("$FILE_NAME$", &vars.file_name)
        .replace("$PROJECT_NAME$", &vars.project_name);
    render_expanded(&replaced, path, &vars.project_name, definitions)
}

fn apply_item(item: LiveTemplateItem, surround: bool) {
    let target = EditorTarget::active();
    if !target.visible() || target.locked() {
        return;
    }
    let Some((_, api)) = target.api() else {
        return;
    };
    let Some(path) = store::pane_path(target.split()) else {
        return;
    };
    let text = display_text(&store::pane_content(target.split()));
    if api.value() != text.as_str() {
        return;
    }
    let Some(selection) = api.selections().last().copied() else {
        return;
    };
    let start = selection.anchor.min(selection.head);
    let end = selection.anchor.max(selection.head);
    let uses_selection = surround || item.body.contains("$SELECTION$");
    let range = if uses_selection {
        EditorRange::new(start, end)
    } else {
        EditorRange::new(selection.head, selection.head)
    };
    let selected = if start != end {
        byte_offset(&text, start)
            .zip(byte_offset(&text, end))
            .and_then(|(a, b)| text.get(a..b))
            .unwrap_or_default()
            .to_owned()
    } else {
        String::new()
    };
    let offset = byte_offset(&text, range.start).unwrap_or(0);
    let vars = LiveTemplateVariables {
        selection: selected,
        file_name: path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default()
            .to_owned(),
        class_name: class_name_at(&text, offset),
        project_name: store::project_name().to_string(),
    };
    let expanded = app_services()
        .lsp
        .expand_live_template_with_variables(&item.body, &vars, &item.variables)
        .unwrap_or_else(|_| local_fallback(&item.body, &path, &vars, &item.variables));
    apply_expanded(target, &path, range, expanded);
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn templates_are_scoped_and_substitutions_are_not_interpreted() {
        let mut items = LiveTemplates::default();
        let lang = "arkts";
        let tab = ExpansionKey::Tab;
        assert!(find(&items, lang, tab, "  logd").is_some());
        assert!(find(&items, "cpp", tab, "logd").is_none());
        assert!(find(&items, lang, tab, "catalogd").is_none());
        items.key = ExpansionKey::Enter;
        assert!(find(&items, lang, tab, "logd").is_none());
        items.items[0].key = Some(tab);
        assert!(find(&items, lang, tab, "logd").is_some());
        items.items[0].enabled = false;
        assert!(find(&items, lang, tab, "logd").is_none());
        assert_eq!(
            line_prefix("a\n😀 logd()", EditorPosition::new(1, 7)),
            Some("😀 logd")
        );
        assert_eq!(line_prefix("😀", EditorPosition::new(0, 1)), None);
        let (out, index) = render(
            "${PROJECT_NAME} ${NAME}($END$) $$",
            Path::new("entry/Test.ets"),
            "$END$",
            true,
        );
        assert_eq!(out, "$END$ Test() $");
        assert_eq!(index, Some(11));
    }

    #[test]
    fn templates_match_each_selected_context_and_skip_unset_ones() {
        use open_deveco_core::model::EVERYWHERE_CONTEXT;
        let tab = ExpansionKey::Tab;
        let template = |contexts: Vec<&str>, text: &str| LiveTemplate {
            contexts: contexts.into_iter().map(str::to_owned).collect(),
            abbreviation: "logd".into(),
            text: text.into(),
            ..Default::default()
        };
        let mut items = LiveTemplates {
            items: vec![
                template(vec![], "unset"),
                template(vec!["arkts"], "arkts"),
                template(vec!["typescript", "javascript"], "web"),
                template(vec![EVERYWHERE_CONTEXT], "every"),
            ],
            ..Default::default()
        };
        assert_eq!(find(&items, "arkts", tab, "logd").unwrap().text, "arkts");
        assert_eq!(find(&items, "typescript", tab, "logd").unwrap().text, "web");
        assert_eq!(find(&items, "javascript", tab, "logd").unwrap().text, "web");
        assert_eq!(find(&items, "cpp", tab, "logd").unwrap().text, "every");
        items.items.retain(|t| t.contexts != [EVERYWHERE_CONTEXT]);
        assert!(find(&items, "cpp", tab, "logd").is_none());
        assert_eq!(find(&items, "arkts", tab, "logd").unwrap().text, "arkts");
    }

    #[test]
    fn indenting_preserves_tabstop_offsets() {
        let expanded = ExpandedTemplate {
            text: "if (x) {\n  ${1}\n}".replace("${1}", "body"),
            tabstops: vec![TemplateTabstop {
                index: 1,
                start: 11,
                end: 15,
            }],
            end: 16,
        };
        let out = indent_expanded(expanded, "  ");
        assert_eq!(out.text, "if (x) {\n    body\n  }");
        let stop = out.tabstops[0];
        let offset = |units: usize| -> usize {
            let mut seen = 0usize;
            for (idx, ch) in out.text.char_indices() {
                if seen == units {
                    return idx;
                }
                seen += ch.len_utf16();
            }
            out.text.len()
        };
        assert_eq!(&out.text[offset(stop.start)..offset(stop.end)], "body");
        assert_eq!(&out.text[offset(out.end)..], "}");
    }

    #[test]
    fn fallback_expansion_substitutes_runtime_variables() {
        let vars = LiveTemplateVariables {
            selection: "selected".into(),
            file_name: "Index.ets".into(),
            class_name: "Home".into(),
            project_name: "Demo".into(),
        };
        let out = local_fallback(
            "$SELECTION$ in $CLASS_NAME$ ($FILE_NAME$) $END$",
            Path::new("Index.ets"),
            &vars,
            &[],
        );
        assert_eq!(out.text, "selected in Home (Index.ets) ");
        assert_eq!(out.end, out.text.encode_utf16().count());

        let with_vars = local_fallback(
            "$GREET$ $GREET$ $END$",
            Path::new("Index.ets"),
            &vars,
            &[LiveTemplateVariable {
                name: "GREET".into(),
                default: "Hi".into(),
            }],
        );
        assert_eq!(with_vars.text, "Hi Hi ");
        assert_eq!(with_vars.tabstops.len(), 2);
        assert!(with_vars.tabstops.iter().all(|stop| stop.index == 1));
        assert_eq!(with_vars.end, with_vars.text.encode_utf16().count());
    }

    #[test]
    fn render_expanded_applies_defaults_dock_order_repeats_and_escapes() {
        let definitions = vec![
            LiveTemplateVariable {
                name: "A".into(),
                default: "alpha".into(),
            },
            LiveTemplateVariable {
                name: "B".into(),
                default: "beta".into(),
            },
        ];
        let expanded = render_expanded(
            r"$B$ $A$ $B$ \$A$ $$B$ $END$",
            Path::new("Index.ets"),
            "Demo",
            &definitions,
        );
        assert_eq!(expanded.text, "beta alpha beta $A$ $B$ ");
        assert_eq!(expanded.end, expanded.text.encode_utf16().count());
        assert_eq!(expanded.tabstops.len(), 3);
        assert_eq!(expanded.tabstops[0].index, 1);
        assert_eq!(expanded.tabstops[0].start, 5);
        assert_eq!(expanded.tabstops[0].end, 10);
        assert_eq!(expanded.tabstops[1].index, 2);
        assert_eq!(
            (expanded.tabstops[1].start, expanded.tabstops[1].end),
            (0, 4)
        );
        assert_eq!(expanded.tabstops[2].index, 2);
        assert_eq!(
            (expanded.tabstops[2].start, expanded.tabstops[2].end),
            (11, 15)
        );

        // Newly typed variables append after configured ones; removed ones drop.
        let edited = render_expanded(
            "$B$ $C$ $END$",
            Path::new("Index.ets"),
            "Demo",
            &definitions,
        );
        assert_eq!(edited.text, "beta  ");
        let names: Vec<u32> = edited.tabstops.iter().map(|stop| stop.index).collect();
        assert_eq!(names, [1, 2]);
        assert_eq!(edited.tabstops[1].start, 5);
        assert_eq!(edited.tabstops[1].end, 5);
    }

    #[test]
    fn parse_snippet_extracts_nested_placeholders_choices_and_escapes() {
        let parsed = parse_snippet(r"match ${1:val} { ${2|ok,err|} => ${3:run($4)}, \$0 }");
        assert_eq!(parsed.expanded.text, "match val { ok => run(), $0 }");
        let text = &parsed.expanded.text;
        let stop_slice = |idx: u32| -> &str {
            let stop = parsed
                .expanded
                .tabstops
                .iter()
                .find(|s| s.index == idx)
                .unwrap();
            let a = utf16_to_byte(text, stop.start);
            let b = utf16_to_byte(text, stop.end);
            &text[a..b]
        };
        fn utf16_to_byte(s: &str, units: usize) -> usize {
            let mut seen = 0;
            for (idx, ch) in s.char_indices() {
                if seen >= units {
                    return idx;
                }
                seen += ch.len_utf16();
            }
            s.len()
        }
        assert_eq!(stop_slice(1), "val");
        assert_eq!(stop_slice(2), "ok");
        assert_eq!(stop_slice(3), "run()");
        assert_eq!(stop_slice(4), "");
        assert_eq!(
            parsed.choices,
            vec![(2, vec!["ok".to_owned(), "err".to_owned()])]
        );
    }

    #[test]
    fn single_edit_sync_tracks_live_placeholder_replacements() {
        let mut session = TabSession {
            target: Some(EditorTarget::Primary),
            path: Some(PathBuf::from("demo.ets")),
            stops: vec![
                SnippetStop {
                    start: 3,
                    end: 7,
                    choices: vec![],
                    choice_index: 0,
                },
                SnippetStop {
                    start: 8,
                    end: 11,
                    choices: vec![],
                    choice_index: 0,
                },
            ],
            current: 0,
            end: 13,
            last_text: "fn name(arg) {}".into(),
        };
        let edited = "fn greet(arg) {}";
        let ok = sync_session_with_buffer(
            &mut session,
            edited,
            &[EditorSelection::caret(EditorPosition::new(0, 8))],
        );
        assert!(ok);
        assert_eq!(session.stops[0].end, 8);
        assert_eq!((session.stops[1].start, session.stops[1].end), (9, 12));
        assert_eq!(session.end, 14);
    }
}

#[cfg(test)]
mod integration {
    use super::*;
    use crate::controls::secondary_button;
    use nsh_base::editor::EditorCommand;
    use nsh_testing::Headless;
    #[component]
    fn TemplateFixture() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::LanguageOption::En);
        crate::plugins::initialize();
        store::seed_plugin_editor_arkts("  logd");
        store::set_language(Some(open_deveco_core::LanguageId::ArkTs));
        let active = EditorTarget::Primary;
        let handle = active.mount();
        view()
            .size_full()
            .flex_col()
            .child(secondary_button("Expand template", move || {
                let api = active.api().unwrap().1;
                api.set_selections(vec![EditorSelection::caret(EditorPosition::new(0, 6))]);
                assert!(!ready(active, "enter"));
                assert!(ready(active, "tab"));
                assert!(expand(active, "tab"));
            }))
            .child(secondary_button("Undo expansion", move || {
                let api = active.api().unwrap().1;
                assert_eq!(api.selections()[0].head, EditorPosition::new(0, 16));
                api.run(EditorCommand::Undo);
            }))
            .child(text(|| format!("content {}", store::active_content())))
            .child(
                nsh_base::editor()
                    .component_ref(&handle)
                    .w_full()
                    .h(px(250.))
                    .value(|| Some(store::active_content()))
                    .on_change(move |s: &SharedString| {
                        active.changed(None);
                        store::update_active_content(s.clone());
                    })
                    .on_selection_change(move |s: &Vec<EditorSelection>| active.changed(Some(s))),
            )
    }
    #[test]
    fn editor_expansion_moves_caret_and_undo_preserves_indentation() -> Result<(), String> {
        let mut ui = Headless::start(nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<
            TemplateFixture,
        >()))
        .expect("Live template editor");
        ui.wait_for("Expand template")?;
        ui.press("Expand template")?;
        ui.wait_for("content   console.debug()")?;
        ui.press("Undo expansion")?;
        ui.wait_for("content   logd")?;
        Ok(())
    }
}
