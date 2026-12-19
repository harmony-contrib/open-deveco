//! Resolve only language qualifiers. Screen, color and density variants are not translations.
use std::{path::Path, sync::LazyLock};

use icu_locale::{Locale, LocaleDirectionality, LocaleExpander};
use icu_plurals::{PluralCategory, PluralRules};
use icu_properties::{CodePointMapData, props::Script};
use regex::Regex;

pub(super) fn locale(name: &str) -> Option<Locale> {
    let language = name.split(['_', '-']).next()?;
    if matches!(language, "car" | "tv")
        || !(2..=3).contains(&language.len())
        || !language.bytes().all(|b| b.is_ascii_lowercase())
    {
        return None;
    }
    let locale = name.replace('_', "-").parse::<Locale>().ok()?;
    (locale.id.variants.is_empty() && locale.extensions.is_empty()).then_some(locale)
}

pub(super) fn rtl(qualifier: &str) -> bool {
    locale(qualifier)
        .is_some_and(|loc| LocaleDirectionality::new_extended().is_right_to_left(&loc.id))
}

pub(crate) fn rtl_directory(path: &Path) -> bool {
    path.parent().is_some_and(|p| p.ends_with("resources"))
        && path.file_name().and_then(|s| s.to_str()).is_some_and(rtl)
}

pub(super) struct Language {
    script: Option<icu_locale::subtags::Script>,
    pub quantities: Vec<&'static str>,
}

impl Language {
    pub fn new(locale: Locale) -> Self {
        let mut id = locale.id.clone();
        LocaleExpander::new_extended().maximize(&mut id);
        let quantities = PluralRules::try_new_cardinal(locale.into())
            .map(|rules| {
                rules
                    .categories()
                    .map(|category| match category {
                        PluralCategory::Zero => "zero",
                        PluralCategory::One => "one",
                        PluralCategory::Two => "two",
                        PluralCategory::Few => "few",
                        PluralCategory::Many => "many",
                        PluralCategory::Other => "other",
                    })
                    .collect()
            })
            .unwrap_or_else(|_| vec!["other"]);
        Self {
            script: id.script,
            quantities,
        }
    }

    pub fn hybrid(&self, text: &str, allow: &[String]) -> bool {
        let Some(script) = self.script else {
            return false;
        };
        let mut text = ARG.replace_all(text, "").into_owned();
        for term in allow {
            text = text.replace(term, "");
        }
        let scripts = CodePointMapData::<Script>::new();
        let mut native = false;
        let mut other = false;
        for ch in text.chars().filter(|c| c.is_alphabetic()) {
            let s = scripts.get(ch);
            if matches!(s, Script::Common | Script::Inherited | Script::Unknown) {
                continue;
            }
            let expected = match script.as_str() {
                "Jpan" => matches!(s, Script::Hiragana | Script::Katakana | Script::Han),
                "Kore" => matches!(s, Script::Hangul | Script::Han),
                "Hans" | "Hant" => matches!(s, Script::Han | Script::Bopomofo),
                _ => s == Script::from(script),
            };
            native |= expected;
            other |= !expected;
            if native && other {
                return true;
            }
        }
        false
    }
}

// Escapes consume no argument. An explicit slot allows languages to reorder
// their placeholders without changing either the binding or the type.
static ARG: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"%%|%(?:([1-9]\d*)\$)?[-+0#]*\d*(?:\.\d+)?([sdifouxXeEgGcCaAbBhHS])").unwrap()
});

pub(super) fn arguments(text: &str) -> Vec<(usize, &str)> {
    let mut next = 0;
    let mut arguments = ARG
        .captures_iter(text)
        .filter_map(|cap| {
            let ty = cap.get(2)?.as_str();
            let slot = cap
                .get(1)
                .and_then(|m| m.as_str().parse().ok())
                .unwrap_or_else(|| {
                    next += 1;
                    next
                });
            Some((slot, ty))
        })
        .collect::<Vec<_>>();
    arguments.sort_unstable();
    arguments
}
