use std::path::{Path, PathBuf};

use open_deveco_core::{CompletionItem, CompletionKind, ResourceEntry, TextPosition};

use super::constants::{ARKTS_DECORATORS, ARKTS_KEYWORDS, ARKUI_CHAIN_METHODS, ARKUI_COMPONENTS};
use super::imports::{
    ImportCompletionContext, complete_import_specifiers, complete_import_symbol_items,
    extract_import_specifier_prefix, import_completion_context,
};
use super::resources::complete_resources;
use super::snippets::ARKUI_SNIPPETS;
use super::symbols::collect_workspace_symbols;
use super::text::extract_completion_prefix;

fn push_snippet_items(items: &mut Vec<CompletionItem>) {
    for (label, insert_text, doc) in ARKUI_SNIPPETS {
        items.push(CompletionItem {
            additional_text_edits: Vec::new(),
            resolve_id: None,
            label: (*label).to_owned(),
            kind: CompletionKind::Snippet,
            detail: Some("ArkUI snippet".to_owned()),
            documentation: Some((*doc).to_owned()),
            insert_text: Some((*insert_text).to_owned()),
            range: None,
            filter_text: None,
            sort_text: None,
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
                additional_text_edits: Vec::new(),
                resolve_id: None,
                label: (*label).to_owned(),
                kind: CompletionKind::Keyword,
                detail: Some("ArkUI Decorator".to_owned()),
                documentation: Some((*doc).to_owned()),
                insert_text: Some(label.trim_start_matches('@').to_owned()),
                range: None,
                filter_text: None,
                sort_text: None,
            });
        }
        push_snippet_items(&mut items);
        // The editor replaces the word after @. Strip one leading sigil
        // from templates too, otherwise accepting them produces @@.
        let start = pos
            .column
            .saturating_sub(prefix.trim_start_matches('@').encode_utf16().count() as u32);
        for item in &mut items {
            item.range = Some(open_deveco_core::TextRange {
                start: TextPosition {
                    line: pos.line,
                    column: start,
                },
                end: pos,
            });
            if let Some(value) = &mut item.insert_text
                && value.starts_with('@')
            {
                value.remove(0);
            }
        }
    } else if trigger_char == Some('.') {
        for (label, snippet, doc) in ARKUI_CHAIN_METHODS {
            items.push(CompletionItem {
                additional_text_edits: Vec::new(),
                resolve_id: None,
                label: (*label).to_owned(),
                kind: CompletionKind::Method,
                detail: Some("ArkUI CommonAttr".to_owned()),
                documentation: Some((*doc).to_owned()),
                insert_text: Some((*snippet).to_owned()),
                range: None,
                filter_text: None,
                sort_text: None,
            });
        }
        items.extend(crate::postfix::completion_items(content, pos, &[]));
    } else if trigger_char == Some('$') {
        items.push(CompletionItem {
            additional_text_edits: Vec::new(),
            resolve_id: None,
            label: "$r('app.string.name')".to_owned(),
            kind: CompletionKind::Function,
            detail: Some("Resource Lookup".to_owned()),
            documentation: Some("Reference localized string/color/media resource.".to_owned()),
            insert_text: Some("r('app.string.${1:name}')".to_owned()),
            range: None,
            filter_text: None,
            sort_text: None,
        });
    } else {
        for (label, detail, doc) in ARKUI_COMPONENTS {
            items.push(CompletionItem {
                additional_text_edits: Vec::new(),
                resolve_id: None,
                label: (*label).to_owned(),
                kind: CompletionKind::Struct,
                detail: Some((*detail).to_owned()),
                documentation: Some((*doc).to_owned()),
                insert_text: None,
                range: None,
                filter_text: None,
                sort_text: None,
            });
        }
        push_snippet_items(&mut items);
        for (label, doc) in ARKTS_KEYWORDS {
            items.push(CompletionItem {
                additional_text_edits: Vec::new(),
                resolve_id: None,
                label: (*label).to_owned(),
                kind: CompletionKind::Keyword,
                detail: Some("ArkTS Keyword".to_owned()),
                documentation: Some((*doc).to_owned()),
                insert_text: None,
                range: None,
                filter_text: None,
                sort_text: None,
            });
        }
        for sym in collect_workspace_symbols(open_docs) {
            items.push(CompletionItem {
                additional_text_edits: Vec::new(),
                resolve_id: None,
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
                range: None,
                filter_text: None,
                sort_text: None,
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
    if trigger_char != Some('@') {
        items.truncate(64);
    }
    items
}

/// 针对 import 语境（`from '...'` 模块路径与 `{ ... }` 具名导入）细化补全：
/// 按已输入内容过滤候选、设置精确替换范围，并补齐包导出符号与整模块默认导入支持。
pub fn refine_import_completions(
    current_path: &Path,
    content: &str,
    pos: TextPosition,
    open_docs: &[(PathBuf, String)],
    sidecar_items: Option<&[CompletionItem]>,
    sdk_ets_dirs: &[PathBuf],
) -> Option<Vec<CompletionItem>> {
    let ctx = import_completion_context(content, pos)?;
    match ctx {
        ImportCompletionContext::Specifier { prefix, range } => {
            let q = prefix.to_ascii_lowercase();
            let mut items: Vec<CompletionItem> = match sidecar_items {
                Some(items) if !items.is_empty() => items.to_vec(),
                _ => complete_import_specifiers(current_path, &prefix),
            };
            if !q.is_empty() {
                items.retain(|item| {
                    let text = item
                        .filter_text
                        .as_deref()
                        .unwrap_or(item.label.as_str())
                        .to_ascii_lowercase();
                    text.starts_with(&q) || text.contains(&q)
                });
            }
            let mut seen = std::collections::HashSet::new();
            items.retain(|item| seen.insert(item.label.clone()));
            items.sort_by_key(|item| {
                let text = item
                    .filter_text
                    .as_deref()
                    .unwrap_or(item.label.as_str())
                    .to_ascii_lowercase();
                (
                    !text.starts_with(&q),
                    item.sort_text.clone().unwrap_or_default(),
                    item.label.to_ascii_lowercase(),
                )
            });
            for item in &mut items {
                item.range = Some(range);
                if item.insert_text.is_none() {
                    item.insert_text = Some(item.label.clone());
                }
            }
            items.truncate(120);
            Some(items)
        }
        ImportCompletionContext::NamedSymbol {
            prefix,
            range,
            specifier,
        } => {
            let q = prefix.to_ascii_lowercase();
            let mut items: Vec<CompletionItem> =
                sidecar_items.map(ToOwned::to_owned).unwrap_or_default();
            if !items.is_empty() {
                items.retain(|item| {
                    let text = item
                        .filter_text
                        .as_deref()
                        .unwrap_or(item.label.as_str())
                        .to_ascii_lowercase();
                    q.is_empty()
                        || text.starts_with(&q)
                        || item.label.to_ascii_lowercase().starts_with(&q)
                });
                for item in &mut items {
                    item.range = Some(range);
                }
                items.sort_by_key(|item| item.label.to_ascii_lowercase());
                items.truncate(80);
            }
            if items.is_empty() {
                items = complete_import_symbol_items(
                    current_path,
                    &specifier,
                    &prefix,
                    range,
                    open_docs,
                    sdk_ets_dirs,
                );
            }
            Some(items)
        }
    }
}

#[cfg(test)]
mod v2_tests {
    use super::*;
    #[test]
    fn v2_templates_replace_the_typed_suffix_and_keep_the_decorator() {
        let complete = |text: &str| {
            complete_arkts(
                Path::new("View.ets"),
                text,
                TextPosition {
                    line: 0,
                    column: text.encode_utf16().count() as u32,
                },
                &[],
                &[],
            )
        };
        for name in [
            "Once",
            "Event",
            "Provider",
            "Consumer",
            "Monitor",
            "Computed",
            "ObservedV2",
            "Trace",
            "ReusableV2",
            "AnimatableExtend",
            "Require",
            "BuilderParam",
            "StorageProp",
        ] {
            let prefix = format!("  @{name}");
            let entries = complete(&prefix);
            let hit = entries
                .iter()
                .find(|v| v.label == format!("@{name}"))
                .unwrap();
            assert_eq!(hit.range.unwrap().start.column, 3);
            assert_eq!(hit.insert_text.as_deref(), Some(name));
        }
        let template = complete("@ComponentV2")
            .into_iter()
            .find(|item| item.label == "@ComponentV2 template")
            .unwrap();
        let body = template.insert_text.unwrap();
        assert!(
            body.starts_with("ComponentV2") && body.contains("@Param") && !body.contains("@State")
        );
        for name in [
            "Repeat",
            "WaterFlow",
            "RelativeContainer",
            "GridRow",
            "GridCol",
            "Web",
            "XComponent",
            "SymbolGlyph",
        ] {
            assert!(complete(name).iter().any(|v| v.label == name));
        }
    }
}
