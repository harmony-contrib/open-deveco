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

#[derive(Debug, Clone, PartialEq, Eq)]
struct FormatEdit {
    old_start: usize,
    old_end: usize,
    replacement: String,
}

#[derive(Clone, Copy)]
struct CharSource<'a>(&'a str);

impl Iterator for CharSource<'_> {
    type Item = char;

    fn next(&mut self) -> Option<char> {
        let ch = self.0.chars().next()?;
        self.0 = &self.0[ch.len_utf8()..];
        Some(ch)
    }
}

impl<'a> imara_diff::TokenSource for CharSource<'a> {
    type Token = char;
    type Tokenizer = CharSource<'a>;

    fn tokenize(&self) -> Self::Tokenizer {
        *self
    }

    fn estimate_tokens(&self) -> u32 {
        self.0.chars().count().min(u32::MAX as usize) as u32
    }
}

fn char_boundaries(text: &str) -> Vec<usize> {
    let mut offsets = Vec::with_capacity(text.len() + 1);
    offsets.push(0);
    offsets.extend(text.char_indices().map(|(index, ch)| index + ch.len_utf8()));
    offsets
}

fn utf16_to_byte_offset(text: &str, units: usize) -> usize {
    let mut seen = 0usize;
    for (index, ch) in text.char_indices() {
        if seen >= units {
            return index;
        }
        if seen + ch.len_utf16() > units {
            return index;
        }
        seen += ch.len_utf16();
    }
    text.len()
}

fn byte_to_utf16_offset(text: &str, bytes: usize) -> usize {
    let mut end = bytes.min(text.len());
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    text[..end].encode_utf16().count()
}

fn common_prefix_bytes(old: &str, new: &str) -> usize {
    let mut prefix = 0usize;
    for (a, b) in old.chars().zip(new.chars()) {
        if a != b {
            break;
        }
        prefix += a.len_utf8();
    }
    prefix
}

fn common_suffix_bytes(old: &str, new: &str, max: usize) -> usize {
    let mut suffix = 0usize;
    for (a, b) in old.chars().rev().zip(new.chars().rev()) {
        if a != b || suffix + a.len_utf8() > max {
            break;
        }
        suffix += a.len_utf8();
    }
    suffix
}

/// Format changes wholly inside `range_start..range_end` of `candidate`, where
/// `range_start..range_start + expanded_len` is the inserted template text.
fn formatted_range_edits(
    candidate: &str,
    formatted: &str,
    range_start: usize,
    range_end: usize,
) -> Vec<FormatEdit> {
    if candidate == formatted || range_start > range_end || range_end > candidate.len() {
        return Vec::new();
    }
    let prefix = common_prefix_bytes(candidate, formatted);
    let max_suffix = candidate.len().min(formatted.len()).saturating_sub(prefix);
    let suffix = common_suffix_bytes(&candidate[prefix..], &formatted[prefix..], max_suffix);
    let old_mid = &candidate[prefix..candidate.len() - suffix];
    let new_mid = &formatted[prefix..formatted.len() - suffix];
    if old_mid.is_empty() && new_mid.is_empty() {
        return Vec::new();
    }
    let old_bounds = char_boundaries(old_mid);
    let new_bounds = char_boundaries(new_mid);
    let input = imara_diff::InternedInput::new(CharSource(old_mid), CharSource(new_mid));
    let diff = imara_diff::Diff::compute(imara_diff::Algorithm::Histogram, &input);
    let mut edits = Vec::new();
    for hunk in diff.hunks() {
        let old_start = prefix + old_bounds[hunk.before.start as usize];
        let old_end = prefix + old_bounds[hunk.before.end as usize];
        let new_start = prefix + new_bounds[hunk.after.start as usize];
        let new_end = prefix + new_bounds[hunk.after.end as usize];
        if old_start < range_start || old_end > range_end {
            continue;
        }
        let Some(replacement) = formatted.get(new_start..new_end) else {
            continue;
        };
        edits.push(FormatEdit {
            old_start: old_start - range_start,
            old_end: old_end - range_start,
            replacement: replacement.to_owned(),
        });
    }
    edits.sort_by_key(|edit| (edit.old_start, edit.old_end));
    edits
}

fn apply_format_edits(old: &str, edits: &[FormatEdit]) -> String {
    let mut out = String::with_capacity(old.len());
    let mut cursor = 0usize;
    for edit in edits {
        if edit.old_start < cursor || edit.old_end > old.len() {
            continue;
        }
        if old.is_char_boundary(edit.old_start) && old.is_char_boundary(edit.old_end) {
            out.push_str(&old[cursor..edit.old_start]);
            out.push_str(&edit.replacement);
            cursor = edit.old_end;
        }
    }
    out.push_str(&old[cursor..]);
    out
}

fn map_format_offset(offset: usize, edits: &[FormatEdit]) -> usize {
    let mut delta = 0isize;
    for edit in edits {
        let start = edit.old_start;
        let end = edit.old_end;
        if offset < start {
            break;
        }
        if start == end {
            if offset == start {
                // Formatter-inserted indentation precedes the token (and its
                // tabstop) instead of becoming part of the placeholder.
                let after = edit.replacement.chars().all(char::is_whitespace);
                let shift = if after { edit.replacement.len() } else { 0 };
                return (offset as isize + delta).max(0) as usize + shift;
            }
            delta += edit.replacement.len() as isize;
            continue;
        }
        if offset <= end {
            if offset == start {
                return (start as isize + delta).max(0) as usize;
            }
            if offset == end {
                return (start as isize + delta).max(0) as usize + edit.replacement.len();
            }
            let inside = (offset - start).min(edit.replacement.len());
            return (start as isize + delta).max(0) as usize + inside;
        }
        delta += edit.replacement.len() as isize - (end - start) as isize;
    }
    (offset as isize + delta).max(0) as usize
}

fn map_after_markers(byte: usize, insertions: &[(usize, usize)]) -> usize {
    byte + insertions
        .iter()
        .filter(|(position, _)| *position < byte)
        .map(|(_, len)| *len)
        .sum::<usize>()
}

fn needs_marker(text: &str, position: usize) -> bool {
    if position > text.len() || !text.is_char_boundary(position) {
        return false;
    }
    let line_start = text[..position].rfind('\n').map_or(0, |index| index + 1);
    let line_end = text[position..]
        .find('\n')
        .map_or(text.len(), |index| position + index);
    if text[line_start..line_end].trim().is_empty() {
        return true;
    }
    let before = text[..position].trim_end().chars().next_back();
    let after = text[position..].trim_start().chars().next();
    before == Some('{') && after == Some('}')
}

fn strip_markers(text: &str, markers: &[String]) -> Option<(String, Vec<(usize, usize)>)> {
    let mut spans = Vec::with_capacity(markers.len());
    for marker in markers {
        let mut found = text.match_indices(marker);
        let (start, _) = found.next()?;
        if found.next().is_some() {
            return None;
        }
        spans.push((start, start + marker.len()));
    }
    spans.sort_unstable();
    if spans.windows(2).any(|pair| pair[0].1 > pair[1].0) {
        return None;
    }
    let mut out = String::with_capacity(text.len());
    let mut cursor = 0usize;
    for &(start, end) in &spans {
        out.push_str(&text[cursor..start]);
        cursor = end;
    }
    out.push_str(&text[cursor..]);
    Some((out, spans))
}

fn map_without_markers(offset: usize, spans: &[(usize, usize)]) -> usize {
    let mut removed = 0usize;
    for &(start, end) in spans {
        if offset <= start {
            break;
        }
        if offset < end {
            return start - removed;
        }
        removed += end - start;
    }
    offset.saturating_sub(removed)
}

struct ReformatInput<'a> {
    document: &'a str,
    start_byte: usize,
    end_byte: usize,
    expanded: &'a ExpandedTemplate,
    source_text: &'a str,
    insertions: &'a [(usize, usize)],
    markers: &'a [String],
}

fn try_reformat(
    format: &mut impl FnMut(&str) -> Option<String>,
    input: ReformatInput<'_>,
) -> Option<ExpandedTemplate> {
    let ReformatInput {
        document,
        start_byte,
        end_byte,
        expanded,
        source_text,
        insertions,
        markers,
    } = input;
    let range_end = start_byte + source_text.len();
    let mut candidate =
        String::with_capacity(document.len() - (end_byte - start_byte) + source_text.len());
    candidate.push_str(&document[..start_byte]);
    candidate.push_str(source_text);
    candidate.push_str(&document[end_byte..]);
    let formatted = format(&candidate)?;
    let edits = formatted_range_edits(&candidate, &formatted, start_byte, range_end);
    let new_marked = if edits.is_empty() {
        source_text.to_owned()
    } else {
        apply_format_edits(source_text, &edits)
    };
    let new_marked_len = new_marked.len();
    let (new_text, removed_spans) = if markers.is_empty() {
        (new_marked, Vec::new())
    } else {
        strip_markers(&new_marked, markers)?
    };
    let map_units = |units: usize| {
        let byte = utf16_to_byte_offset(&expanded.text, units);
        let marked = map_after_markers(byte, insertions);
        let mapped = if edits.is_empty() {
            marked
        } else {
            map_format_offset(marked, &edits)
        };
        let final_byte =
            map_without_markers(mapped.min(new_marked_len), &removed_spans).min(new_text.len());
        byte_to_utf16_offset(&new_text, final_byte)
    };
    let tabstops = expanded
        .tabstops
        .iter()
        .map(|stop| {
            let start = map_units(stop.start);
            let end = map_units(stop.end).max(start);
            TemplateTabstop {
                index: stop.index,
                start,
                end,
            }
        })
        .collect();
    let end = map_units(expanded.end).min(new_text.encode_utf16().count());
    Some(ExpandedTemplate {
        text: new_text,
        tabstops,
        end,
    })
}

fn reformat_expanded_with(
    expanded: ExpandedTemplate,
    document: &str,
    start_byte: usize,
    end_byte: usize,
    allow_markers: bool,
    mut format: impl FnMut(&str) -> Option<String>,
) -> ExpandedTemplate {
    if start_byte > end_byte
        || end_byte > document.len()
        || !document.is_char_boundary(start_byte)
        || !document.is_char_boundary(end_byte)
    {
        return expanded;
    }
    let mut marker_positions: Vec<usize> = Vec::new();
    if allow_markers {
        let mut consider = |units: usize| {
            let byte = utf16_to_byte_offset(&expanded.text, units);
            if needs_marker(&expanded.text, byte) {
                marker_positions.push(byte);
            }
        };
        for stop in &expanded.tabstops {
            if stop.start == stop.end {
                consider(stop.start);
            }
        }
        consider(expanded.end);
        marker_positions.sort_unstable();
        marker_positions.dedup();
    }
    let mut markers: Vec<String> = marker_positions
        .iter()
        .enumerate()
        .map(|(index, _)| format!("/*__opendeveco_live_template_marker_{index}__*/"))
        .collect();
    if markers
        .iter()
        .any(|marker| expanded.text.contains(marker.as_str()))
    {
        marker_positions.clear();
        markers.clear();
    }
    if !marker_positions.is_empty() {
        let mut source_text = String::with_capacity(
            expanded.text.len() + markers.iter().map(String::len).sum::<usize>(),
        );
        let insertions: Vec<(usize, usize)> = marker_positions
            .iter()
            .zip(&markers)
            .map(|(position, marker)| (*position, marker.len()))
            .collect();
        let mut cursor = 0usize;
        for ((position, _), marker) in insertions.iter().zip(&markers) {
            source_text.push_str(&expanded.text[cursor..*position]);
            source_text.push_str(marker);
            cursor = *position;
        }
        source_text.push_str(&expanded.text[cursor..]);
        if let Some(result) = try_reformat(
            &mut format,
            ReformatInput {
                document,
                start_byte,
                end_byte,
                expanded: &expanded,
                source_text: &source_text,
                insertions: &insertions,
                markers: &markers,
            },
        ) {
            return result;
        }
    }
    try_reformat(
        &mut format,
        ReformatInput {
            document,
            start_byte,
            end_byte,
            expanded: &expanded,
            source_text: &expanded.text,
            insertions: &[],
            markers: &[],
        },
    )
    .unwrap_or(expanded)
}

fn reformat_expanded(
    path: &Path,
    document: &str,
    start_byte: usize,
    end_byte: usize,
    expanded: ExpandedTemplate,
) -> ExpandedTemplate {
    let options = store::formatting_options(path);
    let style = store::formatting_style(path);
    let services = app_services();
    let markers = is_script(path);
    reformat_expanded_with(
        expanded,
        document,
        start_byte,
        end_byte,
        markers,
        |candidate| {
            services
                .lsp
                .format_with_style(path, candidate, &options, style, false)
                .ok()
        },
    )
}

/// Apply a rendered expansion at `range` and select its first tabstop.
fn apply_expanded(
    target: EditorTarget,
    path: &Path,
    range: EditorRange,
    expanded: ExpandedTemplate,
    reformat: bool,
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
    let mut expanded = indent_expanded(expanded, &indent);
    if reformat
        && let (Some(start), Some(end)) = (
            byte_offset(&text, range.start),
            byte_offset(&text, range.end),
        )
    {
        expanded = reformat_expanded(path, &text, start, end, expanded);
    }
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
    apply_expanded(target, &path, range, expansion.expanded, false)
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
        item.reformat,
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
    apply_expanded(target, &path, range, expanded, item.reformat);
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
    fn reformat_formats_only_inserted_range_and_maps_tabstops_and_caret() {
        let document = "struct P {\n  build() {\n    slot\n    keep=1\n  }\n}\n";
        let start = document.find("slot").unwrap();
        let end = start + "slot".len();
        let expanded_text = "Row(){\n    body\n    }";
        let expanded_text_len = expanded_text.len();
        let body_start = expanded_text.find("body").unwrap();
        let expanded = ExpandedTemplate {
            text: expanded_text.into(),
            tabstops: vec![TemplateTabstop {
                index: 1,
                start: body_start,
                end: body_start + "body".len(),
            }],
            end: body_start + "body".len(),
        };
        let formatted =
            reformat_expanded_with(expanded, document, start, end, false, |candidate| {
                Some(
                    candidate
                        .replace("Row(){", "Row() {")
                        .replace("\n    body\n    }", "\n      body;\n    }")
                        .replace("keep=1", "keep = 1"),
                )
            });
        assert_eq!(formatted.text, "Row() {\n      body;\n    }");
        let body = &formatted.text[formatted.tabstops[0].start..formatted.tabstops[0].end];
        assert_eq!(body, "body");
        assert_eq!(&formatted.text[..formatted.end], "Row() {\n      body");
        assert_eq!(&formatted.text[formatted.end..], ";\n    }");

        let candidate = format!(
            "{}Row(){{\n    body\n    }}{}",
            &document[..start],
            &document[end..]
        );
        let formatted_doc = candidate
            .replace("Row(){", "Row() {")
            .replace("\n    body\n    }", "\n      body;\n    }")
            .replace("keep=1", "keep = 1");
        let edits =
            formatted_range_edits(&candidate, &formatted_doc, start, start + expanded_text_len);
        let applied = apply_format_edits("Row(){\n    body\n    }", &edits);
        assert_eq!(applied, "Row() {\n      body;\n    }");
    }

    #[test]
    fn reformat_keeps_empty_caret_line_through_formatter_marker() {
        let document = "struct P {\n  build() {\n    slot\n  }\n}\n";
        let start = document.find("slot").unwrap();
        let end = start + "slot".len();
        let expanded_text = "Row() {\n    \n    }";
        let caret = expanded_text.find("\n    }").unwrap();
        let marker = "/*__opendeveco_live_template_marker_0__*/";
        let formatted = reformat_expanded_with(
            ExpandedTemplate {
                text: expanded_text.into(),
                tabstops: Vec::new(),
                end: caret,
            },
            document,
            start,
            end,
            true,
            |candidate| {
                assert!(candidate.contains(marker), "{candidate}");
                Some(candidate.replace(&format!("    {marker}"), &format!("      {marker}")))
            },
        );
        assert_eq!(formatted.text, "Row() {\n      \n    }");
        assert_eq!(formatted.end, "Row() {\n      ".encode_utf16().count());
    }

    #[test]
    fn reformat_maps_empty_caret_when_formatter_collapses_block() {
        let document = "struct P {\n  build() {\n    slot\n  }\n}\n";
        let start = document.find("slot").unwrap();
        let end = start + "slot".len();
        let expanded_text = "Row(){\n    \n    }";
        let caret = expanded_text.find("\n    }").unwrap() + 5;
        let formatted = reformat_expanded_with(
            ExpandedTemplate {
                text: expanded_text.into(),
                tabstops: Vec::new(),
                end: caret,
            },
            document,
            start,
            end,
            false,
            |candidate| Some(candidate.replace("Row(){\n    \n    }", "Row() {}")),
        );
        assert_eq!(formatted.text, "Row() {}");
        let before = &formatted.text[..formatted.end];
        assert!(before.ends_with('{'), "{before:?}");
        assert!(formatted.text[formatted.end..].starts_with('}'));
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
    use open_deveco_core::model::unique_live_template_abbreviation;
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
    struct ReformatDouble;

    impl open_deveco_core::LspService for ReformatDouble {
        fn name(&self) -> &'static str {
            "reformat-double"
        }
        fn open_document(
            &self,
            _: &Path,
            _: open_deveco_core::LanguageId,
            _: &str,
        ) -> open_deveco_core::CoreResult<()> {
            Ok(())
        }
        fn format_document(&self, _: &Path, content: &str) -> open_deveco_core::CoreResult<String> {
            Ok(content.to_owned())
        }
        fn lint_document(
            &self,
            _: &Path,
            _: &str,
        ) -> open_deveco_core::CoreResult<Vec<open_deveco_core::Diagnostic>> {
            Ok(Vec::new())
        }
        fn format_with_style(
            &self,
            _: &Path,
            content: &str,
            _: &open_deveco_core::EditorConfigOptions,
            _: Option<open_deveco_core::model::LanguageStyle>,
            _: bool,
        ) -> open_deveco_core::CoreResult<String> {
            Ok(content
                .replace("Row(){", "Row() {")
                .replace("\n    Text()", "\n      Text();")
                .replace("outside=1", "outside = 1"))
        }
    }

    struct RestoreServices(open_deveco_core::AppServices);

    impl Drop for RestoreServices {
        fn drop(&mut self) {
            crate::services::set_app_services(self.0.clone());
        }
    }

    #[component]
    fn ReformatFixture() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::LanguageOption::En);
        crate::plugins::initialize();
        store::seed_plugin_editor_arkts(
            "struct Page {\n  build() {\n    row\n    outside=1\n  }\n}\n",
        );
        store::set_language(Some(open_deveco_core::LanguageId::ArkTs));
        let active = EditorTarget::Primary;
        let handle = active.mount();
        view()
            .size_full()
            .flex_col()
            .child(secondary_button("Prepare template", move || {
                store::quick_preference(|p| {
                    p.customization.live_templates.items = vec![LiveTemplate {
                        group: "ArkTS".into(),
                        contexts: vec!["arkts".into()],
                        abbreviation: "row".into(),
                        text: "Row(){\nText($END$)\n}".into(),
                        enabled: true,
                        key: None,
                        reformat: true,
                        ..Default::default()
                    }];
                });
            }))
            .child(secondary_button("Expand template", move || {
                let api = active.api().unwrap().1;
                api.set_selections(vec![EditorSelection::caret(EditorPosition::new(2, 7))]);
                assert!(expand(active, "tab"));
            }))
            .child(secondary_button("Check formatted expansion", move || {
                let api = active.api().unwrap().1;
                let content = api.value();
                assert_eq!(
                    content.as_str(),
                    "struct Page {\n  build() {\n    Row() {\n      Text();\n    }\n    outside=1\n  }\n}\n"
                );
                assert_eq!(
                    api.selections()[0].head,
                    EditorPosition::new(3, 11),
                    "caret after formatting"
                );
            }))
            .child(secondary_button("Undo expansion", move || {
                let api = active.api().unwrap().1;
                api.run(EditorCommand::Undo);
            }))
            .child(secondary_button("Check undo", move || {
                let api = active.api().unwrap().1;
                assert_eq!(
                    api.value().as_str(),
                    "struct Page {\n  build() {\n    row\n    outside=1\n  }\n}\n"
                );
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
    fn editor_reformats_only_inserted_template_and_undo_restores_once() -> Result<(), String> {
        let original = crate::services::default_services();
        let _restore = RestoreServices(original.clone());
        crate::services::set_app_services(open_deveco_core::AppServices {
            lsp: std::sync::Arc::new(ReformatDouble),
            ..original
        });
        let mut ui = Headless::start(nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<
            ReformatFixture,
        >()))
        .expect("Live template reformat editor");
        ui.wait_for("Prepare template")?;
        ui.press("Prepare template")?;
        ui.press("Expand template")?;
        ui.wait_for("Check formatted expansion")?;
        ui.press("Check formatted expansion")?;
        ui.press("Undo expansion")?;
        ui.wait_for("Check undo")?;
        ui.press("Check undo")?;
        Ok(())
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

    #[component]
    fn DuplicateTemplateFixture() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::LanguageOption::En);
        crate::plugins::initialize();
        store::seed_plugin_editor_arkts("logd_copy\nlogd_copy1\nlogd_copy2");
        store::set_language(Some(open_deveco_core::LanguageId::ArkTs));
        let active = EditorTarget::Primary;
        let handle = active.mount();
        let expand_at = move |line: u32, column: u32| {
            let api = active.api().unwrap().1;
            api.set_selections(vec![EditorSelection::caret(EditorPosition::new(
                line, column,
            ))]);
            assert!(!ready(active, "enter"));
            assert!(ready(active, "tab"));
            assert!(expand(active, "tab"));
        };
        view()
            .size_full()
            .flex_col()
            .child(secondary_button("Prepare copies", move || {
                store::quick_preference(|p| {
                    let mut templates = LiveTemplates::default();
                    let source = templates.items[0].clone();
                    for _ in 0..3 {
                        let mut copy = source.clone();
                        copy.abbreviation = unique_live_template_abbreviation(
                            &source.abbreviation,
                            &source.contexts,
                            &templates.items,
                        );
                        templates.items.push(copy);
                    }
                    p.customization.live_templates = templates;
                });
            }))
            .child(secondary_button("Expand logd_copy", move || {
                expand_at(0, 9)
            }))
            .child(secondary_button("Expand logd_copy1", move || {
                expand_at(1, 10)
            }))
            .child(secondary_button("Expand logd_copy2", move || {
                expand_at(2, 10)
            }))
            .child(text(|| {
                format!("content {}", store::active_content().replace('\n', " | "))
            }))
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
                    .on_selection_change(move |s: &Vec<EditorSelection>| {
                        active.changed(Some(s));
                    }),
            )
    }

    #[test]
    fn duplicated_live_templates_each_expand_by_their_generated_abbreviation() -> Result<(), String>
    {
        let mut ui = Headless::start(nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<
            DuplicateTemplateFixture,
        >()))
        .expect("Duplicate live template editor");
        ui.wait_for("Prepare copies")?;
        ui.press("Prepare copies")?;
        ui.press("Expand logd_copy")?;
        ui.wait_for("content console.debug() | logd_copy1 | logd_copy2")?;
        ui.press("Expand logd_copy1")?;
        ui.wait_for("content console.debug() | console.debug() | logd_copy2")?;
        ui.press("Expand logd_copy2")?;
        ui.wait_for("content console.debug() | console.debug() | console.debug()")?;
        Ok(())
    }
}
