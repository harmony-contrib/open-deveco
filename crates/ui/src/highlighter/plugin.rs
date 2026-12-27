//! NSH requires static language definitions. Slots hold no plugin strings and
//! are shared across generations. Only an editor owns its dynamic rule data.
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{Mutex, OnceLock},
};

use nsh_base::editor::{EditorLanguage, EditorToken};
use onig::Regex;
use open_deveco_core::plugin::Language;

use super::Tokens;

#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
struct SlotKey {
    index: usize,
    parity: bool,
    tab_size: u32,
    hard_tabs: bool,
    line_comment: String,
    block_comment: Option<(String, String)>,
    brackets: Vec<(char, char)>,
    auto_close: Vec<(char, char)>,
    word_chars: String,
    string_quotes: String,
    indent_pattern: String,
    outdent_pattern: String,
}

const INDENT_SLOTS: usize = 64;

macro_rules! trampoline_array {
    ($table:ident; $($n:literal),+ $(,)?) => {
        [$(
            (|_line: &str, code: &str| -> bool {
                let Some(regex) = $table[$n].get() else {
                    return false;
                };
                code.len() <= 4096 && regex.is_match(code)
            }) as fn(&str, &str) -> bool
        ),+]
    };
}

static INDENT_REGEXES: [OnceLock<Regex>; INDENT_SLOTS] = [const { OnceLock::new() }; INDENT_SLOTS];
static OUTDENT_REGEXES: [OnceLock<Regex>; INDENT_SLOTS] = [const { OnceLock::new() }; INDENT_SLOTS];

static INDENT_FNS: [fn(&str, &str) -> bool; INDENT_SLOTS] = trampoline_array!(
    INDENT_REGEXES;
    0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15,
    16, 17, 18, 19, 20, 21, 22, 23, 24, 25, 26, 27, 28, 29, 30, 31,
    32, 33, 34, 35, 36, 37, 38, 39, 40, 41, 42, 43, 44, 45, 46, 47,
    48, 49, 50, 51, 52, 53, 54, 55, 56, 57, 58, 59, 60, 61, 62, 63
);

static OUTDENT_FNS: [fn(&str, &str) -> bool; INDENT_SLOTS] = trampoline_array!(
    OUTDENT_REGEXES;
    0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15,
    16, 17, 18, 19, 20, 21, 22, 23, 24, 25, 26, 27, 28, 29, 30, 31,
    32, 33, 34, 35, 36, 37, 38, 39, 40, 41, 42, 43, 44, 45, 46, 47,
    48, 49, 50, 51, 52, 53, 54, 55, 56, 57, 58, 59, 60, 61, 62, 63
);

fn intern_regex_rule(
    pattern: &str,
    map_cell: &OnceLock<Mutex<BTreeMap<String, usize>>>,
    table: &[OnceLock<Regex>; INDENT_SLOTS],
    fns: &[fn(&str, &str) -> bool; INDENT_SLOTS],
) -> Option<fn(&str, &str) -> bool> {
    if pattern.is_empty() || pattern.len() > 512 {
        return None;
    }
    let mut map = map_cell
        .get_or_init(Mutex::default)
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    if let Some(&idx) = map.get(pattern) {
        return Some(fns[idx]);
    }
    let next = map.len();
    if next >= INDENT_SLOTS {
        return None;
    }
    let compiled = Regex::new(pattern).ok()?;
    let _ = table[next].set(compiled);
    map.insert(pattern.to_owned(), next);
    Some(fns[next])
}

fn single_char(s: &str) -> Option<char> {
    let mut chars = s.chars();
    let ch = chars.next()?;
    chars.next().is_none().then_some(ch)
}

fn leak_str(s: String) -> &'static str {
    Box::leak(s.into_boxed_str())
}

fn leak_pairs(pairs: Vec<(char, char)>) -> &'static [(char, char)] {
    Box::leak(pairs.into_boxed_slice())
}

fn build_slot_key(index: usize, generation: u64, language: &Language) -> SlotKey {
    let line_comment = language
        .effective_line_comments()
        .into_iter()
        .map(str::trim)
        .find(|m| !m.is_empty() && m.len() <= 16 && !m.contains(['\r', '\n']))
        .unwrap_or_default()
        .to_owned();
    let block_comment = language.block_comment.as_ref().and_then(|(open, close)| {
        let o = open.trim();
        let c = close.trim();
        (!o.is_empty() && !c.is_empty() && o.len() <= 16 && c.len() <= 16)
            .then(|| (o.to_owned(), c.to_owned()))
    });
    let mut brackets = Vec::new();
    let mut auto_close = Vec::new();
    let mut quotes = String::new();
    if !language.brackets.is_empty() {
        for rule in &language.brackets {
            let (Some(start), Some(end)) = (single_char(&rule.start), single_char(&rule.end))
            else {
                continue;
            };
            if start != end && !brackets.contains(&(start, end)) {
                brackets.push((start, end));
            }
            if rule.close && !auto_close.contains(&(start, end)) {
                auto_close.push((start, end));
            }
            if start == end && !quotes.contains(start) {
                quotes.push(start);
            }
        }
    }
    if brackets.is_empty() {
        brackets = vec![('(', ')'), ('[', ']'), ('{', '}')];
    }
    if auto_close.is_empty() && language.brackets.is_empty() {
        auto_close = vec![('(', ')'), ('[', ']'), ('{', '}'), ('"', '"'), ('\'', '\'')];
    }
    if quotes.is_empty() {
        quotes = "\"'".to_owned();
    }
    let mut word_chars = String::new();
    for entry in &language.word_characters {
        for ch in entry.chars() {
            if !ch.is_control() && !word_chars.contains(ch) {
                word_chars.push(ch);
            }
        }
    }
    SlotKey {
        index,
        parity: generation & 1 != 0,
        tab_size: language.tab_size.clamp(1, 8),
        hard_tabs: language.hard_tabs,
        line_comment,
        block_comment,
        brackets,
        auto_close,
        word_chars,
        string_quotes: quotes,
        indent_pattern: language.increase_indent_pattern.clone(),
        outdent_pattern: language.decrease_indent_pattern.clone(),
    }
}

pub(super) fn slot(index: usize, generation: u64, language: &Language) -> &'static EditorLanguage {
    static SLOTS: OnceLock<Mutex<BTreeMap<SlotKey, &'static EditorLanguage>>> = OnceLock::new();
    static INDENT_MAP: OnceLock<Mutex<BTreeMap<String, usize>>> = OnceLock::new();
    static OUTDENT_MAP: OnceLock<Mutex<BTreeMap<String, usize>>> = OnceLock::new();
    let key = build_slot_key(index, generation, language);
    let mut slots = SLOTS
        .get_or_init(Mutex::default)
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let next = slots.len();
    // Alternate two configurations so NSH recreates the parser when an
    // extension reloads, without retaining unbounded per-reload strings.
    slots.entry(key.clone()).or_insert_with(|| {
        // NSH has no unregister API. Only a bounded set of slot configs
        // survives removal and none of them contain user aliases.
        let name = format!("open-deveco-plugin-{}", next);
        let mut config = EditorLanguage::new(leak_str(name))
            .tab_size(key.tab_size)
            .hard_tabs(key.hard_tabs)
            .brackets(leak_pairs(key.brackets))
            .auto_close(leak_pairs(key.auto_close))
            .string_quotes(leak_str(key.string_quotes));
        if !key.line_comment.is_empty() {
            config = config.line_comment(leak_str(key.line_comment));
        }
        if let Some((open, close)) = key.block_comment {
            config = config.block_comment(leak_str(open), leak_str(close));
        }
        if !key.word_chars.is_empty() {
            config = config.word_chars(leak_str(key.word_chars));
        }
        if let Some(rule) = intern_regex_rule(
            &key.indent_pattern,
            &INDENT_MAP,
            &INDENT_REGEXES,
            &INDENT_FNS,
        ) {
            config = config.indent_after(rule);
        }
        if let Some(rule) = intern_regex_rule(
            &key.outdent_pattern,
            &OUTDENT_MAP,
            &OUTDENT_REGEXES,
            &OUTDENT_FNS,
        ) {
            config = config.outdent(rule);
        }
        Box::leak(Box::new(config))
    })
}

/// Only for a language declaring keywords but no grammar whatsoever.
/// Never layered onto Tree-sitter captures.
pub(super) struct Keywords {
    comments: Vec<String>,
    words: BTreeSet<String>,
}

impl From<&Language> for Keywords {
    fn from(language: &Language) -> Self {
        Self {
            comments: language
                .effective_line_comments()
                .into_iter()
                .map(|c| c.trim_end().to_owned())
                .filter(|c| !c.is_empty())
                .collect(),
            words: language.keywords.iter().cloned().collect(),
        }
    }
}

impl Keywords {
    pub(super) fn line(&self, source: &str) -> Tokens {
        let mut tokens = Vec::new();
        let mut chars = source.char_indices().peekable();
        while let Some((start, ch)) = chars.next() {
            if self
                .comments
                .iter()
                .any(|comment| source[start..].starts_with(comment))
            {
                tokens.push((start..source.len(), EditorToken::Comment));
                break;
            }
            if matches!(ch, '"' | '\'') {
                while let Some((_, next)) = chars.next() {
                    if next == ch {
                        break;
                    }
                    if next == '\\' {
                        chars.next();
                    }
                }
                let end = chars.peek().map_or(source.len(), |(pos, _)| *pos);
                tokens.push((start..end, EditorToken::String));
            } else if ch.is_alphanumeric() || matches!(ch, '_' | '$') {
                while chars
                    .next_if(|(_, c)| c.is_alphanumeric() || matches!(c, '_' | '$'))
                    .is_some()
                {}
                let end = chars.peek().map_or(source.len(), |(pos, _)| *pos);
                let word = &source[start..end];
                if self.words.contains(word) {
                    tokens.push((start..end, EditorToken::Keyword));
                } else if ch.is_ascii_digit() && word.bytes().all(|b| b.is_ascii_digit()) {
                    tokens.push((start..end, EditorToken::Number));
                }
            }
        }
        tokens
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plugin_keywords_respect_unicode_boundaries_and_strings() {
        let lang = Language {
            keywords: vec!["开始".into()],
            line_comment: "#".into(),
            ..Language::default()
        };
        let text = "开始 42 \"#\" # 开始";
        let tokens: Vec<_> = Keywords::from(&lang)
            .line(text)
            .into_iter()
            .map(|(range, token)| (&text[range], token))
            .collect();
        assert_eq!(
            tokens,
            vec![
                ("开始", EditorToken::Keyword),
                ("42", EditorToken::Number),
                ("\"#\"", EditorToken::String),
                ("# 开始", EditorToken::Comment)
            ]
        );
        assert!(!std::ptr::eq(slot(0, 1, &lang), slot(0, 2, &lang)));
        assert!(std::ptr::eq(slot(0, 1, &lang), slot(0, 3, &lang)));
    }
}
