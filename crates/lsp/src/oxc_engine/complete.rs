use std::path::{Path, PathBuf};

use open_deveco_core::{CompletionItem, CompletionKind, ResourceEntry, TextPosition};

use super::constants::{ARKTS_DECORATORS, ARKTS_KEYWORDS, ARKUI_CHAIN_METHODS, ARKUI_COMPONENTS};
use super::imports::{complete_import_specifiers, extract_import_specifier_prefix};
use super::resources::complete_resources;
use super::snippets::ARKUI_SNIPPETS;
use super::symbols::collect_workspace_symbols;
use super::text::extract_completion_prefix;

fn push_snippet_items(items: &mut Vec<CompletionItem>) {
    for (label, insert_text, doc) in ARKUI_SNIPPETS {
        items.push(CompletionItem {
            label: (*label).to_owned(),
            kind: CompletionKind::Snippet,
            detail: Some("ArkUI snippet".to_owned()),
            documentation: Some((*doc).to_owned()),
            insert_text: Some((*insert_text).to_owned()),
        });
    }
}

/// 从源码与已打开文档中提取当前词前缀并生成 ArkTS / ArkUI 补全建议。
pub fn complete_arkts(
    current_path: &Path,
    content: &str,
    pos: TextPosition,
    open_docs: &[(PathBuf, String)],
    resources: &[ResourceEntry],
) -> Vec<CompletionItem> {
    if let Some(spec_prefix) = extract_import_specifier_prefix(content, pos) {
        return complete_import_specifiers(current_path, &spec_prefix);
    }
    if let Some(resource_items) = complete_resources(content, pos, resources) {
        return resource_items;
    }

    let (prefix, trigger_char) = extract_completion_prefix(content, pos);
    let mut items = Vec::new();

    if trigger_char == Some('@') || prefix.starts_with('@') {
        for (label, doc) in ARKTS_DECORATORS {
            items.push(CompletionItem {
                label: (*label).to_owned(),
                kind: CompletionKind::Keyword,
                detail: Some("ArkUI Decorator".to_owned()),
                documentation: Some((*doc).to_owned()),
                insert_text: Some(label.trim_start_matches('@').to_owned()),
            });
        }
        push_snippet_items(&mut items);
    } else if trigger_char == Some('.') {
        for (label, snippet, doc) in ARKUI_CHAIN_METHODS {
            items.push(CompletionItem {
                label: (*label).to_owned(),
                kind: CompletionKind::Method,
                detail: Some("ArkUI CommonAttr".to_owned()),
                documentation: Some((*doc).to_owned()),
                insert_text: Some((*snippet).to_owned()),
            });
        }
    } else if trigger_char == Some('$') {
        items.push(CompletionItem {
            label: "$r('app.string.name')".to_owned(),
            kind: CompletionKind::Function,
            detail: Some("Resource Lookup".to_owned()),
            documentation: Some("Reference localized string/color/media resource.".to_owned()),
            insert_text: Some("r('app.string.${1:name}')".to_owned()),
        });
    } else {
        for (label, detail, doc) in ARKUI_COMPONENTS {
            items.push(CompletionItem {
                label: (*label).to_owned(),
                kind: CompletionKind::Struct,
                detail: Some((*detail).to_owned()),
                documentation: Some((*doc).to_owned()),
                insert_text: None,
            });
        }
        push_snippet_items(&mut items);
        for (label, doc) in ARKTS_KEYWORDS {
            items.push(CompletionItem {
                label: (*label).to_owned(),
                kind: CompletionKind::Keyword,
                detail: Some("ArkTS Keyword".to_owned()),
                documentation: Some((*doc).to_owned()),
                insert_text: None,
            });
        }
        for sym in collect_workspace_symbols(open_docs) {
            items.push(CompletionItem {
                label: sym.name.clone(),
                kind: sym.kind,
                detail: Some(format!(
                    "{}:{}",
                    sym.file
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or("file"),
                    sym.range.start.line + 1
                )),
                documentation: Some(sym.signature),
                insert_text: None,
            });
        }
    }

    let query = prefix.trim_start_matches('@').to_ascii_lowercase();
    if !query.is_empty() {
        items.retain(|it| it.label.to_ascii_lowercase().contains(&query));
    }

    // Deduplicate by label while keeping priority order
    let mut seen = std::collections::HashSet::new();
    items.retain(|it| seen.insert(it.label.clone()));
    items.truncate(40);
    items
}
