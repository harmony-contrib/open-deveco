//! Only the name token is editable. Keep string delimiters, formatting,
//! comments, the module qualifier and all other call arguments intact.

use crate::json5_validator::locate::{Segment, scan_objects};
use open_deveco_core::{CoreResult, LanguageId};
use std::{ops::Range, path::Path};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Scope {
    Definition,
    App,
    Module(String),
    System,
}

#[derive(Debug)]
pub(super) struct Key<'a> {
    pub scope: Scope,
    pub kind: String,
    pub name: &'a str,
    pub span: Range<usize>,
}

pub(super) fn valid(name: &str) -> bool {
    !name.is_empty()
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
}

fn key<'a>(scope: Scope, kind: &str, name: &'a str, end: usize) -> Option<Key<'a>> {
    if matches!(kind, "media" | "profile" | "rawfile" | "resfile") || !valid(kind) || !valid(name) {
        return None;
    }
    Some(Key {
        scope,
        kind: kind.to_owned(),
        name,
        span: end - name.len()..end,
    })
}

fn call<'a>(node: tree_sitter::Node<'_>, text: &'a str) -> Option<Key<'a>> {
    let callee = node.child_by_field_name("function")?;
    if &text[callee.byte_range()] != "$r" {
        return None;
    }
    let args = node.child_by_field_name("arguments")?;
    let mut cursor = args.walk();
    let literal = args.named_children(&mut cursor).find(|n| !n.is_extra())?;
    if !matches!(literal.kind(), "string" | "template_string") || literal.has_error() {
        return None;
    }
    let end = literal.end_byte() - 1;
    let raw = text.get(literal.start_byte() + 1..end)?;
    let (prefix, rest) = raw.rsplit_once('.')?;
    let (owner, kind) = prefix.rsplit_once('.')?;
    let scope = match owner {
        "app" => Scope::App,
        "sys" => Scope::System,
        other => Scope::Module(other.strip_prefix('[')?.strip_suffix(']')?.to_owned()),
    };
    key(scope, kind, rest, end)
}

fn script(text: &str) -> CoreResult<Vec<Key<'_>>> {
    if !text.contains("$r") {
        return Ok(Vec::new());
    }
    let Some(tree) = crate::selection::parse(LanguageId::ArkTs, text)? else {
        return Ok(Vec::new());
    };
    let mut cursor = tree.walk();
    let mut found = Vec::new();
    loop {
        let node = cursor.node();
        if node.kind() == "call_expression"
            && let Some(item) = call(node, text)
        {
            found.push(item);
        }
        if cursor.goto_first_child() {
            continue;
        }
        while !cursor.goto_next_sibling() {
            if !cursor.goto_parent() {
                return Ok(found);
            }
        }
    }
}

pub(super) fn element(path: &Path) -> bool {
    path.parent().is_some_and(|p| {
        p.ends_with("element")
            && p.parent()
                .and_then(Path::parent)
                .is_some_and(|r| r.ends_with("resources"))
    })
}

pub(super) fn supported(file: &Path) -> bool {
    match LanguageId::builtin(file) {
        Some(LanguageId::ArkTs | LanguageId::TypeScript) => {
            !file.to_string_lossy().ends_with(".d.ets")
                && !file.to_string_lossy().ends_with(".d.ts")
        }
        Some(LanguageId::Json5) => element(file) || crate::json5_validator::workspace_config(file),
        _ => false,
    }
}

pub(super) fn keys<'a>(file: &Path, text: &'a str) -> CoreResult<Vec<Key<'a>>> {
    if LanguageId::builtin(file) != Some(LanguageId::Json5) {
        return script(text);
    }
    let element = element(file);
    let raw = text.trim_start_matches('\u{feff}');
    let bom = text.len() - raw.len();
    let mut found = Vec::new();
    for item in scan_objects(raw) {
        let range = item.value;
        let token = &raw[range.clone()];
        if token.len() < 2
            || !token.starts_with(['\'', '"'])
            || token.as_bytes().first() != token.as_bytes().last()
        {
            continue;
        }
        let end = range.end - 1 + bom;
        let value = &token[1..token.len() - 1];
        if element
            && let [Segment::Key(kind), Segment::Index(_), Segment::Key(field)] =
                item.path.as_slice()
            && field == "name"
        {
            if let Some(def) = key(Scope::Definition, kind, value, end) {
                found.push(def);
            }
        } else if let Some((kind, name)) = value.strip_prefix('$').and_then(|v| v.split_once(':'))
            && let Some(reference) = key(Scope::App, kind, name, end)
        {
            found.push(reference);
        }
    }
    Ok(found)
}
