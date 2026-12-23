//! Apply all Code Linter code-style fixes to a script buffer.
use super::*;
use crate::oxc_engine::{lint, policy::Policy};
use open_deveco_core::{LanguageId, TextEdit};

pub(crate) fn apply(path: &Path, text: &str) -> CoreResult<String> {
    let language = LanguageId::builtin(path).unwrap_or(LanguageId::TypeScript);
    let report = lint::inspect_with_rtl(path, language, text, &Policy::default(), false, false);
    if report.fixes.is_empty() {
        return Err(invalid("No Code Linter code style fixes available"));
    }
    let mut sorted = report.fixes;
    sorted.sort_by_key(|fix| (fix.edit.range.start.line, fix.edit.range.start.column));
    let mut edits: Vec<TextEdit> = Vec::new();
    let mut last_end = TextPosition::default();
    for fix in sorted {
        let start = fix.edit.range.start;
        let end = fix.edit.range.end;
        if (start.line, start.column) < (last_end.line, last_end.column) {
            continue;
        }
        if start == end && start == last_end && edits.last().is_some() {
            continue;
        }
        last_end = end;
        edits.push(fix.edit);
    }
    if edits.is_empty() {
        return Err(invalid("No Code Linter code style fixes available"));
    }
    TextEdit::apply_all(text, &edits).map_err(invalid)
}

/// Sort consecutive single-line class/interface property declarations by name.
/// Multi-line members, decorators and methods stay in place.
pub(crate) fn rearrange(_path: &Path, text: &str) -> CoreResult<String> {
    let lines: Vec<&str> = text.split_inclusive('\n').collect();
    let mut out = String::with_capacity(text.len());
    let mut index = 0;
    while index < lines.len() {
        let line = lines[index];
        let trimmed = line.trim();
        let is_header = trimmed.ends_with('{')
            && !trimmed.starts_with('@')
            && (trimmed.contains("class ")
                || trimmed.contains("struct ")
                || trimmed.contains("interface "));
        if !is_header {
            out.push_str(line);
            index += 1;
            continue;
        }
        out.push_str(line);
        index += 1;
        let member = |line: &str| -> Option<String> {
            let trimmed = line.trim();
            if trimmed.is_empty()
                || trimmed.starts_with('@')
                || trimmed.starts_with('}')
                || trimmed.starts_with("//")
                || trimmed.starts_with("/*")
                || trimmed.contains('(')
                || trimmed.contains('{')
                || !trimmed.ends_with(';')
            {
                return None;
            }
            let name = trimmed
                .split_whitespace()
                .last()?
                .split([':', '?', '='])
                .next()?
                .trim();
            Some(name.to_owned())
        };
        while index < lines.len() {
            if lines[index].trim() == "}" {
                break;
            }
            if member(lines[index]).is_some() {
                let start = index;
                while index < lines.len() && member(lines[index]).is_some() {
                    index += 1;
                }
                let mut block: Vec<&str> = lines[start..index].to_vec();
                block.sort_by_key(|a| member(a));
                for line in block {
                    out.push_str(line);
                }
            } else {
                out.push_str(lines[index]);
                index += 1;
            }
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn applies_available_linter_fixes_and_rejects_clean_code() {
        let text = "function f() {\n  let xs = new Array();\n  var obj = {};\n  return xs;\n}\n";
        let out = apply(Path::new("A.ets"), text).unwrap();
        assert_ne!(out, text);
        assert!(out.contains("[]"), "{out}");
        let clean = "function f(): number {\n  return 1;\n}\n";
        assert!(apply(Path::new("A.ets"), clean).is_err());
    }
}
