//! Source snippets for Quick Definition and implementation switching.
use std::path::Path;

use open_deveco_core::{LanguageId, QuickDefinition, TextRange};

use super::index::symbols::Definition;

const MAX_SNIPPET_LINES: usize = 80;
const MAX_SNIPPET_CHARS: usize = 12_000;

pub(crate) fn language_hint(file: &Path) -> String {
    match LanguageId::builtin(file) {
        Some(LanguageId::ArkTs) => "arkts".into(),
        Some(LanguageId::TypeScript) => "typescript".into(),
        Some(LanguageId::Json5) => "json5".into(),
        Some(LanguageId::Css) => "css".into(),
        Some(LanguageId::Hml) => "html".into(),
        Some(LanguageId::Cpp) => "cpp".into(),
        Some(LanguageId::Cangjie) => "cangjie".into(),
        Some(LanguageId::Rust) => "rust".into(),
        Some(LanguageId::CMake) => "cmake".into(),
        _ => "arkts".into(),
    }
}

pub(crate) fn qualified_label(name: &str, parent: Option<&str>) -> String {
    parent
        .filter(|parent| !parent.is_empty())
        .map_or_else(|| name.to_owned(), |parent| format!("{parent}.{name}"))
}

fn bounded_snippet(raw: &str, first_line: u32) -> (String, u32) {
    let mut out = String::new();
    let mut skipped = 0u32;
    let mut line = first_line;
    for (index, raw_line) in raw.lines().enumerate() {
        if index == 0 {
            let trimmed = raw_line.trim_end();
            if trimmed.trim().is_empty() {
                skipped += 1;
                continue;
            }
            out.push_str(trimmed.trim_start());
        } else {
            if index >= MAX_SNIPPET_LINES || out.len() >= MAX_SNIPPET_CHARS {
                if out.len() < MAX_SNIPPET_CHARS {
                    out.push_str("\n…");
                }
                break;
            }
            out.push('\n');
            out.push_str(raw_line.trim_end());
        }
    }
    line += skipped;
    while out.len() > MAX_SNIPPET_CHARS {
        out.pop();
    }
    (out, line)
}

pub(crate) fn snippet_from_declaration(
    file: &Path,
    text: &str,
    decl: &Definition,
) -> QuickDefinition {
    let span = TextRange::byte_ranges(text, [decl.full])
        .ok()
        .map(|ranges| ranges[0].clone())
        .or_else(|| {
            TextRange::byte_ranges(text, [decl.range])
                .ok()
                .map(|ranges| ranges[0].clone())
        });
    let source = span
        .and_then(|span| {
            text.get(span.clone())
                .map(|raw| bounded_snippet(raw, decl.full.start.line + 1).0)
        })
        .filter(|source| !source.trim().is_empty())
        .unwrap_or_else(|| decl.signature.trim().to_owned());
    QuickDefinition {
        file: file.to_path_buf(),
        range: decl.range,
        label: qualified_label(&decl.name, decl.parent.as_deref()),
        language: language_hint(file),
        source,
        line: decl.range.start.line + 1,
        kind: Some(decl.kind),
    }
}

pub(crate) fn snippet_from_location(
    file: &Path,
    text: &str,
    range: TextRange,
    label: String,
) -> QuickDefinition {
    let lines: Vec<&str> = text.lines().collect();
    let start = (range.start.line as usize).min(lines.len().saturating_sub(1));
    let end = (start + 24).min(lines.len());
    let source = if start < end {
        lines[start..end].join("\n").trim_end().to_owned()
    } else {
        String::new()
    };
    QuickDefinition {
        file: file.to_path_buf(),
        range,
        label,
        language: language_hint(file),
        source,
        line: start as u32 + 1,
        kind: None,
    }
}
