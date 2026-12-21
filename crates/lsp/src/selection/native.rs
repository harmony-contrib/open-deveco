//! Offline source structure for native projects, based on the current buffer.
use super::*;
use open_deveco_core::FoldingRange;
use std::{ops::Range, sync::LazyLock};

pub(super) fn language(path: &Path) -> Option<LanguageId> {
    LanguageId::builtin(path)
}

pub(crate) fn supports(path: &Path) -> bool {
    matches!(
        language(path),
        Some(LanguageId::Rust | LanguageId::Cangjie | LanguageId::CMake)
    )
}

pub(super) fn parse_file(path: &Path, lang: LanguageId, text: &str) -> CoreResult<Option<Tree>> {
    if lang == LanguageId::CMake && supports(path) {
        return tree(&tree_sitter_cmake::LANGUAGE.into(), text).map(Some);
    }
    parse(lang, text)
}

pub(super) struct Member {
    pub span: Range<usize>,
    pub ident: Range<usize>,
    pub kind: &'static str,
}

// Parse declaration headers and nested blocks separately: lambdas and
// control flow introduce foldable blocks but never introduce declarations.
pub(super) fn cangjie(text: &str) -> (Vec<Member>, Vec<FoldingRange>) {
    static TOKENS: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(
        r"\b(?P<kind>class|struct|enum|interface|extend|func|prop|type|macro)\s+(?P<name>[\p{L}_][\p{L}\p{N}_]*|`[^`\n]+`)|\b(?P<init>init|main)\s*\(|[{};]|\n"
    ).unwrap()
    });
    let masked = open_deveco_interop::mask(text, true);
    let mut members = Vec::new();
    let mut blocks = Vec::new();
    let mut ranges = Vec::new();
    let mut pending: Option<usize> = None;
    let mut line = 0;
    for tokens in TOKENS.captures_iter(&masked) {
        let token = tokens.get(0).unwrap();
        match token.as_str() {
            "\n" => line += 1,
            ";" => pending = None,
            "{" => blocks.push((line, pending.take())),
            "}" => {
                pending = None;
                if let Some((start, decl)) = blocks.pop() {
                    if let Some(i) = decl {
                        let member: &mut Member = &mut members[i];
                        member.span.end = token.end();
                    }
                    if line > start {
                        ranges.push(FoldingRange {
                            start_line: start,
                            end_line: line,
                            kind: None,
                        });
                    }
                }
            }
            _ => {
                line += token.as_str().bytes().filter(|b| *b == b'\n').count() as u32;
                let name = tokens.name("name").or_else(|| tokens.name("init")).unwrap();
                let kind = match tokens.name("kind").map(|k| k.as_str()) {
                    Some("func") | None if !blocks.is_empty() => "method",
                    Some("func") | None => "function",
                    Some("prop") => "property",
                    Some("class") => "class",
                    Some("struct") => "struct",
                    Some("enum") => "enum",
                    Some("interface") => "interface",
                    Some("macro") => "macro",
                    _ => "type",
                };
                let end = masked[name.end()..]
                    .find(['\n', ';', '}'])
                    .map_or(text.len(), |i| name.end() + i);
                pending = (!masked[name.end()..end].contains('=')).then_some(members.len());
                members.push(Member {
                    span: token.start()..end,
                    ident: name.range(),
                    kind,
                });
            }
        }
    }
    ranges.sort_unstable_by_key(|r| r.start_line);
    (members, ranges)
}

pub(crate) fn folds(path: &Path, text: &str) -> CoreResult<Vec<FoldingRange>> {
    let Some(lang) = language(path) else {
        return Ok(vec![]);
    };
    if lang == LanguageId::Cangjie {
        return Ok(cangjie(text).1);
    }
    let Some(ast) = parse_file(path, lang, text)? else {
        return Ok(vec![]);
    };
    let mut cursor = ast.walk();
    let mut out = Vec::new();
    'walk: loop {
        let n = cursor.node();
        let first = n.start_position().row;
        let last = n.end_position().row;
        if first < last
            && matches!(
                n.kind(),
                "block"
                    | "declaration_list"
                    | "field_declaration_list"
                    | "enum_variant_list"
                    | "match_block"
                    | "block_comment"
                    | "token_tree"
                    | "use_list"
                    | "function_def"
                    | "macro_def"
                    | "foreach_loop"
                    | "while_loop"
                    | "if_condition"
                    | "block_def"
                    | "bracket_comment"
                    | "normal_command"
            )
        {
            out.push(FoldingRange {
                start_line: first as u32,
                end_line: last as u32,
                kind: n.kind().ends_with("comment").then(|| "comment".to_owned()),
            });
        }
        if first < last && cursor.goto_first_child() {
            continue;
        }
        while !cursor.goto_next_sibling() {
            if !cursor.goto_parent() {
                break 'walk;
            }
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::LspManager;
    use open_deveco_core::LspService;
    #[test]
    fn offline_native_structures_skip_literals_and_keep_scopes() {
        let lsp = LspManager::in_process();
        for (file, text, expected) in [
            (
                "lib.rs",
                "impl App {\n fn run(&self) {\n println!(\"fn fake()\");\n }\n}",
                vec!["App", "run"],
            ),
            (
                "main.cj",
                "class App {\n func run() {\n println(\"func fake()\")\n }\n}",
                vec!["App", "run"],
            ),
            (
                "CMakeLists.txt",
                "function(build lib)\n if(ENABLE)\n message(STATUS \"hello\")\n endif()\nendfunction()",
                vec!["build"],
            ),
        ] {
            let file = Path::new(file);
            let symbols = lsp.document_symbols(file, text).unwrap();
            assert_eq!(
                symbols.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(),
                expected
            );
            let crumbs = lsp.breadcrumbs(file, text).unwrap();
            assert_eq!(crumbs.len(), expected.len());
            assert_eq!(crumbs[0].range.end.line, 4);
            let folds = lsp.folding_ranges(file, text).unwrap();
            assert!(folds.iter().any(|f| f.start_line == 0 && f.end_line == 4));
        }
    }
}
