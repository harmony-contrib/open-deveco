//! Compute insertion points once per request. Insertions touch no existing
//! import comments, line endings, quote choices or trailing commas.
use crate::text::position_at;
use open_deveco_core::{LanguageId, TextEdit, TextRange};
use oxc_allocator::Allocator;
use oxc_ast::ast::{ImportDeclarationSpecifier as Item, ImportOrExportKind, Statement};
use oxc_parser::Parser;
use oxc_span::GetSpan;
use std::path::Path;

struct Slot {
    spec: String,
    named: Option<(usize, String, &'static str)>,
    default: Option<usize>,
}

pub(crate) struct Layout<'a> {
    text: &'a str,
    slots: Vec<Slot>,
    at: usize,
    ending: &'static str,
    quote: char,
    semi: &'static str,
}

fn header(text: &str) -> usize {
    let mut at = usize::from(text.starts_with('\u{feff}')) * 3;
    if text[at..].starts_with("#!") {
        at = text[at..].find('\n').map_or(text.len(), |i| at + i + 1);
    }
    loop {
        let raw = text[at..].trim_start();
        let start = text.len() - raw.len();
        let end = if raw.starts_with("//") {
            if raw.starts_with("// @ts-") || raw.starts_with("// eslint-disable-next-line") {
                return at;
            }
            raw.find('\n').unwrap_or(raw.len())
        } else if let Some(block) = raw.strip_prefix("/*") {
            let Some(close) = block.find("*/") else {
                return at;
            };
            let end = close + 4;
            // A JSDoc attached to the first declaration belongs after imports.
            let body = raw[..end].to_ascii_lowercase();
            if raw.starts_with("/**")
                && !body.contains("license")
                && !body.contains("copyright")
                && !raw[end..]
                    .trim_start_matches([' ', '\t', '\r'])
                    .starts_with("\n\n")
            {
                return at;
            }
            end
        } else {
            return at;
        };
        at = start + end;
        let remaining = text[at..].trim_start_matches([' ', '\t', '\r']);
        if remaining.starts_with('\n') {
            at = text.len() - remaining.len() + 1;
        }
    }
}

impl<'a> Layout<'a> {
    pub(crate) fn new(path: &Path, text: &'a str) -> Self {
        let arena = Allocator::default();
        let language = LanguageId::builtin(path).unwrap_or(LanguageId::TypeScript);
        let parsed = Parser::new(&arena, text, super::super::source_type(path, language)).parse();
        let ending = if text.contains("\r\n") { "\r\n" } else { "\n" };
        let mut slots = Vec::new();
        let mut at = header(text);
        let mut quote = '\'';
        let mut semi = ";";
        if let Some(last) = parsed.program.directives.last() {
            at = at.max(last.span().end as usize);
        }
        for statement in &parsed.program.body {
            let Statement::ImportDeclaration(decl) = statement else {
                break;
            };
            at = at.max(decl.span.end as usize);
            let Some(spec) = decl.source.value.as_str() else {
                continue;
            };
            quote = decl
                .source
                .span
                .source_text(text)
                .chars()
                .next()
                .unwrap_or('\'');
            semi = if decl.span.source_text(text).ends_with(';') {
                ";"
            } else {
                ""
            };
            let Some(items) = &decl.specifiers else {
                continue;
            };
            if decl.import_kind == ImportOrExportKind::Type || decl.phase.is_some() {
                continue;
            }
            let mut named = None;
            let mut default = None;
            let mut has_default = false;
            let mut namespace = false;
            let mut default_end = None;
            for entry in items {
                match entry {
                    Item::ImportDefaultSpecifier(value) => {
                        has_default = true;
                        default_end = Some(value.span.end as usize);
                    }
                    Item::ImportNamespaceSpecifier(value) => {
                        namespace = true;
                        default = Some(value.span.start as usize);
                    }
                    Item::ImportSpecifier(value) => {
                        let start = value.span.start as usize;
                        let end = value.span.end as usize;
                        let indent = text[..start].rsplit('\n').next().unwrap_or_default();
                        let separator = if indent.trim().is_empty() {
                            format!(",{ending}{indent}")
                        } else {
                            ", ".into()
                        };
                        named = Some((end, separator, ""));
                    }
                }
            }
            if !namespace {
                let start = decl.span.start as usize;
                if let Some(brace) = text[start..decl.source.span.start as usize].find('{') {
                    default = Some(start + brace);
                    if named.is_none() {
                        named = Some((start + brace + 1, " ".into(), " "));
                    }
                } else if let Some(end) = default_end {
                    named = Some((end, ", { ".into(), " }"));
                }
            }
            slots.push(Slot {
                spec: spec.into(),
                named,
                default: if has_default { None } else { default },
            });
        }
        if at != 0 && !text[..at].ends_with('\n') {
            let tail = &text[at..];
            let line = tail.split('\n').next().unwrap_or_default().trim();
            if (line.is_empty() || line.starts_with("//"))
                && let Some(nl) = tail.find('\n')
            {
                at += nl + 1;
            }
        }
        Self {
            text,
            at,
            ending,
            quote,
            semi,
            slots,
        }
    }

    fn insert(&self, at: usize, new_text: String) -> TextEdit {
        let start = position_at(self.text, at);
        TextEdit {
            range: TextRange { start, end: start },
            new_text,
        }
    }

    pub(crate) fn plan(&self, name: &str, spec: &str, default: bool) -> Option<TextEdit> {
        if name.is_empty()
            || !name
                .chars()
                .all(|c| c.is_alphanumeric() || matches!(c, '_' | '$'))
            || spec.is_empty()
            || spec.contains(['\'', '"', '\\', '\u{2028}', '\u{2029}'])
            || spec.chars().any(char::is_control)
        {
            return None;
        }
        for slot in self.slots.iter().filter(|s| s.spec == spec) {
            if default {
                if let Some(at) = slot.default {
                    return Some(self.insert(at, format!("{name}, ")));
                }
            } else if let Some((at, prefix, suffix)) = &slot.named {
                return Some(self.insert(*at, format!("{prefix}{name}{suffix}")));
            }
        }
        let binding = if default {
            name.to_owned()
        } else {
            format!("{{ {name} }}")
        };
        let before = &self.text[..self.at];
        let leading = if before.is_empty() || before == "\u{feff}" || before.ends_with('\n') {
            ""
        } else {
            self.ending
        };
        let quote = self.quote;
        Some(self.insert(
            self.at,
            format!(
                "{leading}import {binding} from {quote}{spec}{quote}{}{}",
                self.semi, self.ending
            ),
        ))
    }
}
