//! Parse the active ArkTS buffer and build UTF-16 edits without mutating it.
use super::index::layout::Layout;
use crate::migration::catalog::Catalog;
use KitApplicability::*;
use open_deveco_core::{
    CoreError, CoreResult, FileEdit, TextEdit, TextPosition, TextRange, kit::*,
};
use tree_sitter::{Node, Parser};

pub(crate) fn enrich(items: &mut KitCatalog, catalog: &Catalog) {
    for group in &mut items.groups {
        let module = format!("@kit.{}", group.name);
        for snippet in &mut group.snippets {
            if snippet.symbol.is_empty() {
                continue;
            }
            if let Some(api) = catalog.resolve(
                &items.declaration_roots,
                &module,
                &snippet.symbol,
                &snippet.member,
            ) {
                snippet.since = snippet.since.max(api.since);
                if let Some(cap) = api.cap {
                    snippet.syscap = cap;
                }
                snippet.documented_permissions = api.permissions;
            }
        }
    }
}

pub(crate) fn append(
    target: &KitTarget,
    snippet: &KitSnippet,
    plan: &mut KitPlan,
) -> CoreResult<()> {
    if !plan.issues.is_empty() {
        return Ok(());
    }
    let text = plan
        .originals
        .get(&target.file)
        .ok_or_else(|| CoreError::InvalidInput("Missing editor snapshot".into()))?;
    match edits(text, target.cursor, snippet) {
        Ok(edits) => plan.edit.file_edits.insert(
            0,
            FileEdit {
                file: target.file.clone(),
                edits,
            },
        ),
        Err(issue) => {
            plan.issues.push(issue);
            plan.edit.file_edits.clear();
        }
    }
    Ok(())
}

fn children(node: Node<'_>) -> impl Iterator<Item = Node<'_>> {
    (0..node.named_child_count()).filter_map(move |i| node.named_child(i as u32))
}

fn position(text: &str, at: usize) -> TextPosition {
    let before = &text[..at];
    TextPosition {
        line: before.bytes().filter(|b| *b == b'\n').count() as u32,
        column: before.rsplit('\n').next().unwrap().encode_utf16().count() as u32,
    }
}

fn insert(text: &str, at: usize, new_text: String) -> TextEdit {
    let start = position(text, at);
    TextEdit {
        range: TextRange { start, end: start },
        new_text,
    }
}

fn import(
    text: &str,
    root: Node<'_>,
    snippet: &KitSnippet,
) -> Result<Option<TextEdit>, KitApplicability> {
    if snippet.symbol.is_empty() {
        return Ok(None);
    }
    let module = format!("@kit.{}", snippet.kit);
    let symbol = snippet.symbol.as_str();
    let mut append = None;
    let raw = |node: Node<'_>| &text[node.byte_range()];
    for node in children(root).filter(|n| n.kind() == "import_statement") {
        let same = node
            .child_by_field_name("source")
            .is_some_and(|s| raw(s).trim_matches(['\'', '"']) == module);
        let Some(clause) = children(node).find(|n| n.kind() == "import_clause") else {
            continue;
        };
        for group in children(clause) {
            if group.kind() != "named_imports" {
                if raw(group).split_whitespace().next_back() == Some(symbol) {
                    return Err(ImportConflict(symbol.into()));
                }
                continue;
            }
            for spec in children(group).filter(|n| n.kind() == "import_specifier") {
                let name = spec.child_by_field_name("name").map(raw);
                let local = spec.child_by_field_name("alias").map(raw).or(name);
                if local == Some(symbol) {
                    if same && name == Some(symbol) && !raw(node).starts_with("import type") {
                        return Ok(None);
                    }
                    return Err(ImportConflict(symbol.into()));
                }
                if same && name == Some(symbol) {
                    return Err(ImportConflict(symbol.into()));
                }
            }
            if same && !raw(node).starts_with("import type") {
                let body = text[group.start_byte() + 1..group.end_byte() - 1].trim_end();
                let at = group.start_byte() + 1 + body.len();
                let separator = if body.is_empty() || body.ends_with(',') {
                    " "
                } else {
                    ", "
                };
                append = Some(insert(text, at, format!("{separator}{symbol}")));
            }
        }
    }
    append
        .or_else(|| {
            Layout::new(std::path::Path::new("Index.ets"), text).plan(symbol, &module, false)
        })
        .map(Some)
        .ok_or(ArkUi)
}

fn edits(
    text: &str,
    cursor: TextPosition,
    snippet: &KitSnippet,
) -> Result<Vec<TextEdit>, KitApplicability> {
    let mut parser = Parser::new();
    parser
        .set_language(&tree_sitter_arkts::LANGUAGE.into())
        .map_err(|_| ArkUi)?;
    let tree = parser.parse(text, None).ok_or(ArkUi)?;
    let root = tree.root_node();
    let mut stack = vec![root];
    let mut builds = Vec::new();
    while let Some(node) = stack.pop() {
        if node.kind() == "struct_declaration" {
            let Some(body) = node.child_by_field_name("body") else {
                continue;
            };
            if let Some(build) = children(body).find(|child| {
                child.kind() == "method_definition"
                    && child
                        .child_by_field_name("name")
                        .is_some_and(|name| &text[name.byte_range()] == "build")
            }) {
                builds.push((node, build));
            }
        } else {
            stack.extend(children(node));
        }
    }
    let offset = TextRange::byte_ranges(
        text,
        [TextRange {
            start: cursor,
            end: cursor,
        }],
    )
    .ok()
    .map(|ranges| ranges[0].start);
    let (owner, build) = builds
        .iter()
        .find(|(n, _)| offset.is_some_and(|p| n.byte_range().contains(&p)))
        .or_else(|| builds.last())
        .copied()
        .ok_or(ArkUi)?;
    if !text[..build.start_byte()].contains("@Component") {
        return Err(ArkUi);
    }
    let code = snippet.code.trim();
    if code.is_empty() {
        return Err(ArkUi);
    }
    let normalize = |s: &str| s.split_whitespace().collect::<String>();
    if normalize(&text[owner.byte_range()]).contains(&normalize(code)) {
        return Err(AlreadyPresent);
    }
    let mut edits = Vec::new();
    if let Some(edit) = import(text, root, snippet)? {
        edits.push(edit);
    }
    let indent = |at: usize| {
        text[..at]
            .rsplit('\n')
            .next()
            .unwrap_or("")
            .chars()
            .take_while(|c| c.is_whitespace())
            .collect::<String>()
    };
    let newline = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let (at, prefix, head, tail) = if snippet.component {
        let body = build.child_by_field_name("body").ok_or(ArkUi)?;
        // ArkUI requires a single root. A second expression next to an
        // existing root (including a leaf Text) is not a valid insertion.
        let block = if let Some(first) = children(body).find(|node| node.kind() != "comment") {
            let root = children(first)
                .find(|c| c.kind() == "arkui_component_expression")
                .ok_or(ArkUi)?;
            let element = root.child_by_field_name("function").ok_or(ArkUi)?;
            if !matches!(
                &text[element.byte_range()],
                "Column"
                    | "Row"
                    | "Stack"
                    | "Flex"
                    | "RelativeContainer"
                    | "ColumnSplit"
                    | "RowSplit"
            ) {
                return Err(ArkUi);
            }
            root.child_by_field_name("children").ok_or(ArkUi)?
        } else {
            body
        };
        let at = block.start_byte() + 1;
        let margin = indent(block.start_byte());
        let tail = if text[at..].starts_with(['\n', '\r']) {
            String::new()
        } else {
            format!("{newline}{margin}")
        };
        (at, format!("{margin}  "), newline, tail)
    } else {
        let margin = indent(build.start_byte());
        (
            build.start_byte(),
            margin.clone(),
            "",
            format!("{newline}{newline}{margin}"),
        )
    };
    let mut lines = code.lines();
    let first = lines.next().unwrap();
    let mut snippet_text = if head.is_empty() {
        first.to_owned()
    } else {
        format!("{head}{prefix}{first}")
    };
    for line in lines {
        snippet_text.push_str(&format!("{newline}{prefix}{line}"));
    }
    snippet_text.push_str(&tail);
    edits.push(insert(text, at, snippet_text));
    Ok(edits)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn location() -> KitSnippet {
        KitSnippet {
            kit: "LocationKit".into(),
            symbol: "geoLocationManager".into(),
            code:
                "private async readLocation() {\n  await geoLocationManager.getCurrentLocation()\n}"
                    .into(),
            ..Default::default()
        }
    }
    const PAGE: &str = "@Entry\n@Component\nstruct Index {\n  build() {\n    Column() {\n      Text('Hello')\n    }\n  }\n}\n";
    #[test]
    fn retains_arkui_content_and_merges_imports_without_duplicates() {
        for before in [
            PAGE.to_owned(),
            format!("import {{ FenceExtensionAbility }} from '@kit.LocationKit';\n{PAGE}"),
            format!("import {{ geoLocationManager }} from '@kit.LocationKit';\n{PAGE}"),
        ] {
            let changes = edits(&before, TextPosition::default(), &location()).unwrap();
            let next = TextEdit::apply_all(&before, &changes).unwrap();
            assert_eq!(next.matches("@kit.LocationKit").count(), 1);
            assert!(
                next.contains("  private async readLocation() {\n    await geoLocationManager")
            );
            assert!(next.contains("  build() {\n    Column()"));
            assert_eq!(
                edits(&next, Default::default(), &location()),
                Err(AlreadyPresent)
            );
        }
    }
    #[test]
    fn components_are_children_of_the_arkui_root() {
        let snippet = KitSnippet {
            component: true,
            code: "Text('Item')".into(),
            ..Default::default()
        };
        let edits_ = edits(PAGE, Default::default(), &snippet).unwrap();
        let next = TextEdit::apply_all(PAGE, &edits_).unwrap();
        assert!(next.contains("    Column() {\n      Text('Item')\n      Text('Hello')"));
        let leaf = PAGE.replace("Column() {\n      Text('Hello')\n    }", "Text('Hello')");
        assert_eq!(edits(&leaf, Default::default(), &snippet), Err(ArkUi));
    }

    #[test]
    fn selected_sdk_tightens_requirements_without_granting_more_permissions() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let kit = root.join("ets/kits");
        let api = root.join("ets/api");
        std::fs::create_dir_all(&kit).unwrap();
        std::fs::create_dir_all(&api).unwrap();
        std::fs::write(kit.join("@kit.LocationKit.d.ts"),"import geoLocationManager from '@ohos.geoLocationManager'; export { geoLocationManager };").unwrap();
        std::fs::write(api.join("@ohos.geoLocationManager.d.ts"),"/** @since 14\n * @syscap SystemCapability.Custom\n * @permission ohos.permission.ABC */\nfunction getCurrentLocation(): Location;").unwrap();
        let mut snippet = location();
        snippet.member = "getCurrentLocation".into();
        let mut data = KitCatalog {
            declaration_roots: vec![root.into()],
            groups: vec![KitGroup {
                name: snippet.kit.clone(),
                snippets: vec![snippet],
                ..Default::default()
            }],
            ..Default::default()
        };
        enrich(&mut data, &Catalog::default());
        let item = &data.groups[0].snippets[0];
        assert_eq!(item.since, 14);
        assert_eq!(item.syscap, "SystemCapability.Custom");
        assert_eq!(item.documented_permissions, ["ohos.permission.ABC"]);
        assert!(item.permissions.is_empty());
    }

    #[test]
    fn rejects_an_ordinary_module_and_incompatible_binding() {
        assert_eq!(
            edits("export function f() {}", Default::default(), &location()),
            Err(ArkUi)
        );
        let page = format!("import {{ geoLocationManager }} from './other';\n{PAGE}");
        assert!(matches!(
            edits(&page, Default::default(), &location()),
            Err(ImportConflict(_))
        ));
    }
}
