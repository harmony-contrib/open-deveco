//! NSH requires static language definitions. Slots hold no plugin strings and
//! are shared across generations. Only an editor owns its dynamic rule data.
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{Mutex, OnceLock},
};

use nsh_base::editor::{EditorLanguage, EditorToken};
use open_deveco_core::plugin::Language;

use super::Tokens;

type SlotKey = (usize, bool, u32, &'static str);

pub(super) fn slot(index: usize, generation: u64, language: &Language) -> &'static EditorLanguage {
    static SLOTS: OnceLock<Mutex<BTreeMap<SlotKey, &'static EditorLanguage>>> = OnceLock::new();
    const MARKERS: &[&str] = &["//", "#", "--", ";", "%", "!", "'", ";;"];
    let marker = MARKERS
        .iter()
        .copied()
        .find(|m| *m == language.line_comment)
        .unwrap_or("");
    let size = language.tab_size.clamp(1, 8);
    let mut slots = SLOTS
        .get_or_init(Mutex::default)
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let next = slots.len();
    // Alternate two configurations so NSH recreates the parser when an
    // extension reloads, without retaining unbounded per-reload strings.
    slots
        .entry((index, generation & 1 != 0, size, marker))
        .or_insert_with(|| {
            // NSH has no unregister API. Only a bounded set of slot configs
            // survives removal and none of them contain user strings or aliases.
            let name = format!("open-deveco-plugin-{}", next);
            let mut config = EditorLanguage::new(Box::leak(name.into_boxed_str())).tab_size(size);
            if !marker.is_empty() {
                config = config.line_comment(marker);
            }
            Box::leak(Box::new(config))
        })
}

/// Only for a language declaring keywords but no grammar whatsoever.
/// Never layered onto Tree-sitter captures.
pub(super) struct Keywords {
    comment: String,
    words: BTreeSet<String>,
}

impl From<&Language> for Keywords {
    fn from(language: &Language) -> Self {
        Self {
            comment: language.line_comment.clone(),
            words: language.keywords.iter().cloned().collect(),
        }
    }
}

impl Keywords {
    pub(super) fn line(&self, source: &str) -> Tokens {
        let mut tokens = Vec::new();
        let mut chars = source.char_indices().peekable();
        while let Some((start, ch)) = chars.next() {
            if !self.comment.is_empty() && source[start..].starts_with(&self.comment) {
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
