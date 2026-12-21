//! Standard LSP language IDs and single-range incremental document changes.
use std::path::Path;

use open_deveco_core::{CoreError, CoreResult, LanguageId};
use serde_json::{Value, json};

pub(crate) fn language_id(path: &Path, language: LanguageId) -> CoreResult<&'static str> {
    let extension = path
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    Ok(match (language, extension.as_str()) {
        (LanguageId::ArkTs, _) => "ets",
        (LanguageId::TypeScript, "js" | "cjs" | "mjs") => "javascript",
        (LanguageId::TypeScript, "jsx") => "javascriptreact",
        (LanguageId::TypeScript, "tsx") => "typescriptreact",
        (LanguageId::TypeScript, _) => "typescript",
        (LanguageId::Json5, "json") => "json",
        (LanguageId::Json5, _) => "json5",
        (LanguageId::Cpp, "c") => "c",
        (LanguageId::Cpp, _) => "cpp",
        (LanguageId::Cangjie, _) => "cangjie",
        (LanguageId::Rust, _) => "rust",
        (LanguageId::Hml, _) => "hml",
        (LanguageId::Css, _) => "css",
        (LanguageId::Idl, _) => "idl",
        (LanguageId::CMake, _) => "cmake",
        (LanguageId::Taihe, _) => "taihe",
        (LanguageId::PlainText, _) => "plaintext",
        (LanguageId::Plugin, _) => {
            return Err(CoreError::InvalidInput(
                "plugin language id required".into(),
            ));
        }
    })
}

fn position(before: &str) -> Value {
    let mut line = 0usize;
    let mut start = 0;
    let bytes = before.as_bytes();
    for (index, &byte) in bytes.iter().enumerate() {
        if byte == b'\n' || (byte == b'\r' && bytes.get(index + 1) != Some(&b'\n')) {
            line += 1;
            start = index + 1;
        }
    }
    json!({"line":line, "character":before[start..].encode_utf16().count()})
}

fn valid_boundary(text: &str, offset: usize) -> bool {
    text.is_char_boundary(offset)
        && !(offset > 0 && text.as_bytes().get(offset - 1..=offset) == Some(b"\r\n"))
}

/// TextDocumentSyncKind.Incremental accepts a sequence of replacements. The
/// shortest single changed span avoids transmitting an unchanged large file
/// while supporting arbitrary paste, undo and multi-line editor transactions.
pub(super) fn replacement(old: &str, new: &str) -> Value {
    let mut start = old
        .bytes()
        .zip(new.bytes())
        .take_while(|(a, b)| a == b)
        .count();
    while !valid_boundary(old, start) || !valid_boundary(new, start) {
        start -= 1;
    }
    let mut suffix = old[start..]
        .bytes()
        .rev()
        .zip(new[start..].bytes().rev())
        .take_while(|(a, b)| a == b)
        .count();
    while !valid_boundary(old, old.len() - suffix) || !valid_boundary(new, new.len() - suffix) {
        suffix -= 1;
    }
    let end = old.len() - suffix;
    let from = position(&old[..start]);
    let to = if start == end {
        from.clone()
    } else {
        position(&old[..end])
    };
    json!({
        "range": {"start": from, "end": to},
        "text": &new[start..new.len()-suffix],
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::jsonrpc::parse_range_value;
    use open_deveco_core::TextEdit;

    #[test]
    fn replacements_cover_utf16_crlf_and_multiline_changes() {
        for (old, new) in [
            ("", "abc"),
            ("one\ntwo", ""),
            ("😃🐈", "😄🐈"),
            ("x\r\nabc", "x\rnabc"),
            ("x\r\nabc", "x\nabc"),
            ("a\r\n长🌷xxx\r\nb", "a\r\n长🌷中\r\nb"),
            ("tail", "tail\n"),
            ("aa\nbb\ncc", "aa\nxx\nyy\ncc"),
        ] {
            let change = replacement(old, new);
            let edit = TextEdit {
                range: parse_range_value(&change["range"]).unwrap(),
                new_text: change["text"].as_str().unwrap().to_owned(),
            };
            assert_eq!(TextEdit::apply_all(old, &[edit]).unwrap(), new, "{change}");
        }
        let change = replacement("a\r\n长🌷xxx\r\nb", "a\r\n长🌷中\r\nb");
        assert_eq!(change["range"]["start"], json!({"line":1,"character":3}));
        assert_eq!(change["text"], "中");
    }

    #[test]
    fn shared_routes_still_use_the_correct_language_ids() {
        for (name, id) in [
            ("main.ets", "ets"),
            ("index.TS", "typescript"),
            ("app.mjs", "javascript"),
            ("app.cjs", "javascript"),
            ("View.tsx", "typescriptreact"),
            ("View.jsx", "javascriptreact"),
            ("module.json5", "json5"),
            ("app.json", "json"),
            ("main.c", "c"),
            ("main.cc", "cpp"),
        ] {
            let path = Path::new(name);
            assert_eq!(
                language_id(path, LanguageId::builtin(path).unwrap()).unwrap(),
                id
            );
        }
    }
}
