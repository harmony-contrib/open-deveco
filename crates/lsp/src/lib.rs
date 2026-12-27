//! `open-deveco-lsp` 独立多语言 LSP、Lint 与格式化模块。
//!
//! 分层架构：
//! - 第一层（Rust 原生毫秒级响应）：`oxc_parser` / `oxc_formatter` ArkTS/TS 解析、Lint 与格式化 + `json5` 配置校验；
//! - 第二层（完整语义 Sidecar）：标准 JSON-RPC 2.0 Stdio 客户端托管 `arkts-lsp (OXC + tsrs)`、`clangd`、`rust-analyzer` 与 `LSPServer`。

pub mod codescanner;
pub mod json5_validator;
pub mod jsonrpc;
pub mod oxc_engine;
pub mod whitescan;

mod cpp;
mod dispatch;
mod gutter;
pub mod handlers;
mod i18n;
mod inspection;
mod interfaces;
mod interop;
mod lite;
mod lsp_bridge;
mod manager;
mod migration;
mod oxk;
mod plugin;
pub mod postfix;
mod registry;
mod reports;
mod scan_support;
mod selection;
mod service;
mod source;
mod spell;
pub mod statement;
pub mod templates;
mod text;
mod usages;

pub use handlers::{EnterHandlerOutcome, TypedHandlerOutcome};
pub use manager::LspManager;
pub use plugin::stub_index::PluginStubRecord;

#[cfg(test)]
mod code_insight_tests;

#[cfg(test)]
mod tests {
    use std::io::Cursor;
    use std::path::{Path, PathBuf};

    use open_deveco_core::{
        CompletionKind, DiagnosticSeverity, LanguageId, LspService, ResourceEntry, TextPosition,
        TextRange,
    };

    use super::*;

    #[test]
    fn arkts_lint_allows_valid_arkui_component_and_catches_arkts_rules() {
        let lsp = LspManager::new();
        let valid_ets = "\
@Entry
@Component
struct Index {
  @State message: string = 'Hello';

  build() {
    Column({ space: 12 }) {
      Text(this.message)
        .fontSize(20)
    }
  }
}
";
        let valid_diags = lsp
            .lint_document(Path::new("Index.ets"), valid_ets)
            .expect("lint valid ets");
        assert!(
            valid_diags.is_empty(),
            "expected 0 diagnostics on valid ArkTS, got {valid_diags:?}"
        );

        let buggy_ets = "\
@Entry
@Component
struct Broken {
  foo(x: any) {
    var count = 1;
    if (count == 1) {}
  }
}
";
        let diags = lsp
            .lint_document(Path::new("Broken.ets"), buggy_ets)
            .expect("lint buggy ets");
        assert!(
            diags
                .iter()
                .any(|d| d.code.as_deref() == Some("arkts-no-var"))
        );
        assert!(
            diags
                .iter()
                .any(|d| d.code.as_deref() == Some("arkts-no-any-unknown"))
        );
        assert!(
            diags
                .iter()
                .any(|d| d.code.as_deref() == Some("arkts-no-loose-eq"))
        );
        assert!(
            diags
                .iter()
                .any(|d| d.code.as_deref() == Some("arkui-entry-build"))
        );
    }

    #[test]
    fn lint_rule_documentation_resolves_canonical_codes_and_aliases() {
        let lsp = LspManager::new();
        let docs = lsp.lint_rule_docs().expect("rule documentation");
        assert!(!docs.is_empty());
        let doc = lsp
            .lint_rule_doc("no-var")
            .expect("lookup by alias")
            .expect("documented rule");
        assert_eq!(doc.code, "arkts-no-var");
        assert_eq!(doc.default_severity, DiagnosticSeverity::Error);
        assert!(doc.configuration.contains("'arkts-no-var': 'error'"));
        assert!(doc.examples.iter().any(|e| !e.compliant));
        assert!(doc.examples.iter().any(|e| e.compliant));
        let performance = lsp
            .lint_rule_doc("@performance/prefer-array-literal")
            .unwrap()
            .unwrap();
        assert_eq!(performance.group, "Performance");
        assert!(lsp.lint_rule_doc("missing-rule").unwrap().is_none());
    }

    #[test]
    fn json5_validator_catches_syntax_and_module_schema_errors() {
        let lsp = LspManager::new();
        let bad_module = r#"{ "module": { "name": "entry", "type": "unknown_type" } }"#;
        let diags = lsp
            .lint_document(Path::new("entry/src/main/module.json5"), bad_module)
            .unwrap();
        assert_eq!(diags.len(), 1);
        assert_eq!(diags[0].severity, DiagnosticSeverity::Error);
        assert_eq!(diags[0].code.as_deref(), Some("ohos-module-type"));

        let syntax_err = r#"{ "app": { "bundleName": } }"#;
        let syntax_diags = lsp
            .lint_document(Path::new("AppScope/app.json5"), syntax_err)
            .unwrap();
        assert!(!syntax_diags.is_empty());
        assert_eq!(syntax_diags[0].code.as_deref(), Some("json5-syntax"));
    }

    #[test]
    fn formats_arkts_and_json5_cleanly() {
        let lsp = LspManager::new();
        let messy_ets = "@Entry\n@Component\nstruct Index {\nbuild() {\nText('hi')\n}\n}\n";
        let formatted = lsp
            .format_document(Path::new("Index.ets"), messy_ets)
            .unwrap();
        assert!(formatted.contains("  build() {\n    Text('hi')\n  }"));

        let messy_json5 = "{ name: 'demo', version: '1.0.0' }";
        let formatted_json = lsp
            .format_document(Path::new("oh-package.json5"), messy_json5)
            .unwrap();
        assert!(formatted_json.contains("  \"name\": \"demo\""));
    }

    #[test]
    fn completes_hovers_and_jumps_to_definition_in_arkts() {
        let lsp = LspManager::new();
        let src = "\
struct Helper {
  greet() {}
}

@Entry
@Component
struct Index {
  @State title: string = 'Hi';
  build() {
    Helper
  }
}
";
        let path = Path::new("Index.ets");
        lsp.open_document(path, LanguageId::ArkTs, src).unwrap();

        let comps = lsp
            .complete(
                path,
                src,
                TextPosition {
                    line: 9,
                    column: 10,
                },
            )
            .unwrap();
        assert!(comps.iter().any(|c| c.label == "Helper"));

        let hover = lsp
            .hover(path, src, TextPosition { line: 9, column: 6 })
            .unwrap()
            .expect("should hover Helper");
        assert!(hover.contents.contains("struct Helper"));

        let def = lsp
            .goto_definition(path, src, TextPosition { line: 9, column: 6 })
            .unwrap()
            .expect("should jump to Helper");
        assert_eq!(def.range.start.line, 0);
    }

    #[test]
    fn lsp_jsonrpc_framing_roundtrips_cleanly() {
        let msg = serde_json::json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize"
        });
        let mut wire = Vec::new();
        jsonrpc::write_lsp_frame(&mut wire, &msg).unwrap();
        let mut cursor = Cursor::new(wire);
        let decoded = jsonrpc::read_lsp_frame(&mut cursor).unwrap().unwrap();
        assert_eq!(decoded, msg);
    }

    #[test]
    fn completes_hovers_and_jumps_on_arkts_imports() {
        let dir =
            std::env::temp_dir().join(format!("open_deveco_lsp_import_{}", std::process::id()));
        let pkg_dir = dir.join("oh_modules/@nsh/harmonyos");
        let _ = std::fs::create_dir_all(&pkg_dir);
        std::fs::write(
            pkg_dir.join("oh-package.json5"),
            r#"{ "name": "@nsh/harmonyos", "version": "0.9.0", "main": "./index.d.ets", "description": "NSH HarmonyOS bridge" }"#,
        )
        .unwrap();
        std::fs::write(
            pkg_dir.join("index.d.ets"),
            "export declare function bindLaunchSurface(): void;\nexport declare class NshSurface {}\n",
        )
        .unwrap();
        std::fs::write(
            dir.join("Helper.ets"),
            "export struct LocalCard {\n  build() {}\n}\n",
        )
        .unwrap();

        let index_path = dir.join("Index.ets");
        let src = "\
import { common } from \"@kit.AbilityKit\";
import { bindLaunchSurface, NshSurface } from \"@nsh/harmonyos\";
import { LocalCard } from \"./Helper\";
import hilog from \"@ohos.hilog\";
import axios from \"@ohos/axios\";
import { x } from \"@kit.\";
import { y } from \"@ohos\";
";
        let ohpm_nested = dir.join("oh_modules/.ohpm/@ohos+axios@2.2.0/oh_modules/@ohos/axios");
        let _ = std::fs::create_dir_all(&ohpm_nested);
        std::fs::write(
            ohpm_nested.join("oh-package.json5"),
            r#"{ "name": "@ohos/axios", "version": "2.2.0", "main": "./index.d.ets", "description": "OHPM HTTP client" }"#,
        )
        .unwrap();
        std::fs::write(
            ohpm_nested.join("index.d.ets"),
            "export declare const axios: any;\n",
        )
        .unwrap();

        let lsp = LspManager::new();
        lsp.open_document(&index_path, LanguageId::ArkTs, src)
            .unwrap();

        // Hover on `from` keyword
        let hover_from = lsp
            .hover(
                &index_path,
                src,
                TextPosition {
                    line: 0,
                    column: 19,
                },
            )
            .unwrap()
            .expect("should hover `from` keyword");
        assert!(hover_from.contents.contains("from"));

        // Hover on `@kit.AbilityKit`
        let hover_kit = lsp
            .hover(
                &index_path,
                src,
                TextPosition {
                    line: 0,
                    column: 28,
                },
            )
            .unwrap()
            .expect("should hover @kit.AbilityKit");
        assert!(hover_kit.contents.contains("AbilityKit"));

        // Hover on `@ohos.hilog`
        let hover_ohos = lsp
            .hover(
                &index_path,
                src,
                TextPosition {
                    line: 3,
                    column: 22,
                },
            )
            .unwrap()
            .expect("should hover @ohos.hilog");
        assert!(hover_ohos.contents.contains("HiLog"));

        // Hover & Goto definition on OHPM installed package (`oh_modules/.ohpm/...`)
        let hover_axios = lsp
            .hover(
                &index_path,
                src,
                TextPosition {
                    line: 4,
                    column: 22,
                },
            )
            .unwrap()
            .expect("should hover @ohos/axios");
        assert!(hover_axios.contents.contains("@ohos/axios@2.2.0"));

        let def_axios = lsp
            .goto_definition(
                &index_path,
                src,
                TextPosition {
                    line: 4,
                    column: 22,
                },
            )
            .unwrap()
            .expect("should jump to @ohos/axios entry");
        assert!(def_axios.file.ends_with("index.d.ets"));

        // Hover & Goto definition on OHPM imported symbol + package specifier
        let hover_nsh = lsp
            .hover(
                &index_path,
                src,
                TextPosition {
                    line: 1,
                    column: 50,
                },
            )
            .unwrap()
            .expect("should hover @nsh/harmonyos");
        assert!(hover_nsh.contents.contains("@nsh/harmonyos@0.9.0"));

        let def_sym = lsp
            .goto_definition(
                &index_path,
                src,
                TextPosition {
                    line: 1,
                    column: 30,
                },
            )
            .unwrap()
            .expect("should jump to NshSurface declaration");
        assert!(def_sym.file.ends_with("index.d.ets"));
        assert_eq!(def_sym.range.start.line, 1);

        let def_rel = lsp
            .goto_definition(
                &index_path,
                src,
                TextPosition {
                    line: 2,
                    column: 28,
                },
            )
            .unwrap()
            .expect("should jump to ./Helper.ets");
        assert!(def_rel.file.ends_with("Helper.ets"));

        // Completion inside `@kit.` and `@ohos` (must include both @ohos.* and OHPM @ohos/axios)
        let comps_kit = lsp
            .complete(
                &index_path,
                src,
                TextPosition {
                    line: 5,
                    column: 23,
                },
            )
            .unwrap();
        assert!(comps_kit.iter().any(|c| c.label == "@kit.ArkUI"));

        let comps_ohos = lsp
            .complete(
                &index_path,
                src,
                TextPosition {
                    line: 6,
                    column: 23,
                },
            )
            .unwrap();
        assert!(comps_ohos.iter().any(|c| c.label == "@ohos.hilog"));
        assert!(comps_ohos.iter().any(|c| c.label == "@ohos/axios"));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn resource_index_drives_completion_hover_and_definition() {
        let lsp = LspManager::new();
        let string_path = PathBuf::from("/proj/entry/src/main/resources/base/element/string.json");
        let zh_path = PathBuf::from("/proj/entry/src/main/resources/zh_CN/element/string.json");
        let raw_path = PathBuf::from("/proj/entry/src/main/resources/rawfile/images/logo.png");
        lsp.update_resource_index(vec![
            ResourceEntry {
                module_name: "entry".to_owned(),
                kind: "string".to_owned(),
                name: "greeting".to_owned(),
                resource_expr: "$r('app.string.greeting')".to_owned(),
                value: "Hello".to_owned(),
                qualifier: "base".to_owned(),
                file_path: string_path.clone(),
                line: 4,
            },
            ResourceEntry {
                module_name: "entry".to_owned(),
                kind: "string".to_owned(),
                name: "greeting".to_owned(),
                resource_expr: "$r('app.string.greeting')".to_owned(),
                value: "你好".to_owned(),
                qualifier: "zh_CN".to_owned(),
                file_path: zh_path,
                line: 4,
            },
            ResourceEntry {
                module_name: "entry".to_owned(),
                kind: "rawfile".to_owned(),
                name: "images/logo.png".to_owned(),
                resource_expr: "$rawfile('images/logo.png')".to_owned(),
                value: "images/logo.png".to_owned(),
                qualifier: "rawfile".to_owned(),
                file_path: raw_path,
                line: 1,
            },
        ]);

        let path = Path::new("entry/src/main/ets/pages/Index.ets");
        let src = "\
@Entry
@Component
struct Index {
  build() {
    Text($r('app.string.greeting'))
    Text($r('app.string.'))
    Text($rawfile('images/'))
  }
}
";
        let r_line = src.lines().nth(4).unwrap();
        let hover_col = r_line[..r_line.find("app.string.greeting").unwrap() + 4]
            .chars()
            .count() as u32;
        let hover = lsp
            .hover(
                path,
                src,
                TextPosition {
                    line: 4,
                    column: hover_col,
                },
            )
            .unwrap()
            .expect("should hover $r resource");
        assert!(hover.contents.contains("Hello"));
        assert!(hover.contents.contains("你好"));
        assert!(hover.contents.contains("zh_CN"));

        let def = lsp
            .goto_definition(
                path,
                src,
                TextPosition {
                    line: 4,
                    column: hover_col,
                },
            )
            .unwrap()
            .expect("should jump to string.json");
        assert_eq!(def.file, string_path);
        assert_eq!(def.range.start.line, 3);

        let line5 = src.lines().nth(5).unwrap();
        let col5 = line5[..line5.find("app.string.").unwrap() + "app.string.".len()]
            .chars()
            .count() as u32;
        let comps = lsp
            .complete(
                path,
                src,
                TextPosition {
                    line: 5,
                    column: col5,
                },
            )
            .unwrap();
        let item = comps
            .iter()
            .find(|c| c.label == "app.string.greeting")
            .expect("resource completion item");
        assert!(
            item.insert_text
                .as_deref()
                .unwrap_or("")
                .contains("greeting")
        );

        let line6 = src.lines().nth(6).unwrap();
        let col6 = line6[..line6.find("images/").unwrap() + "images/".len()]
            .chars()
            .count() as u32;
        let raw_comps = lsp
            .complete(
                path,
                src,
                TextPosition {
                    line: 6,
                    column: col6,
                },
            )
            .unwrap();
        assert!(raw_comps.iter().any(|c| c.label == "images/logo.png"));
    }

    #[test]
    fn completion_includes_arkui_live_snippets() {
        let lsp = LspManager::new();
        let comps = lsp
            .complete(
                Path::new("Index.ets"),
                "    ",
                TextPosition { line: 0, column: 4 },
            )
            .unwrap();
        assert!(comps.iter().any(|c| {
            c.kind == CompletionKind::Snippet
                && c.label == "@Entry @Component"
                && c.insert_text
                    .as_deref()
                    .is_some_and(|text| text.contains("@Component"))
        }));
        assert!(comps.iter().any(|c| c.label == "ForEach"));
    }

    #[test]
    fn folding_ranges_cover_arkts_blocks_and_components() {
        let lsp = LspManager::new();
        let src = "\
@Entry
@Component
struct Index {
  build() {
    Column() {
      Text('hi')
    }
  }
}
";
        let ranges = lsp.folding_ranges(Path::new("Index.ets"), src).unwrap();
        assert!(
            ranges.iter().any(|r| r.start_line == 2 && r.end_line == 8),
            "expected struct fold, got {ranges:?}"
        );
        assert!(
            ranges.iter().any(|r| r.start_line == 4 && r.end_line == 6),
            "expected Column block fold, got {ranges:?}"
        );
    }

    #[test]
    fn rename_follows_the_local_binding_and_utf16_ranges() {
        let lsp = LspManager::new();
        lsp.open_document(Path::new("Other.ets"), LanguageId::ArkTs, "let count = 3;")
            .unwrap();
        let source = "const count=0;\nfunction demo(){'📚'; var count=1; return count; }\nconsole.log(count)";
        let prefix = "function demo(){'📚'; var c";
        let edit = lsp
            .rename(
                Path::new("Review.ets"),
                source,
                TextPosition {
                    line: 1,
                    column: prefix.encode_utf16().count() as u32,
                },
                "amount",
            )
            .unwrap()
            .unwrap();
        assert_eq!(edit.file_edits.len(), 1);
        let ranges =
            TextRange::byte_ranges(source, edit.file_edits[0].edits.iter().map(|e| e.range))
                .unwrap();
        assert_eq!(ranges.len(), 2);
        assert!(ranges.iter().all(|span| &source[span.clone()] == "count"));
        assert!(
            edit.file_edits[0]
                .edits
                .iter()
                .all(|e| e.range.start.line == 1)
        );
    }

    #[test]
    fn references_rename_and_workspace_symbols_work_locally() {
        let lsp = LspManager::new();
        let helper = Path::new("Helper.ets");
        let index = Path::new("Index.ets");
        let helper_src = "export function greet(name: string) {\n  return name;\n}\n";
        let index_src = "\
import { greet } from './Helper';

@Entry
@Component
struct Index {
  build() {
    greet('hi');
  }
}
";
        lsp.open_document(helper, LanguageId::ArkTs, helper_src)
            .unwrap();
        lsp.open_document(index, LanguageId::ArkTs, index_src)
            .unwrap();

        let refs = lsp
            .references(index, index_src, TextPosition { line: 6, column: 6 }, true)
            .unwrap();
        assert!(
            refs.iter()
                .any(|l| l.file.ends_with("Helper.ets") && l.range.start.line == 0),
            "declaration should be included: {refs:?}"
        );
        assert!(
            refs.iter()
                .any(|l| l.file.ends_with("Index.ets") && l.range.start.line == 6)
        );
        assert!(refs.len() >= 3);

        let edit = lsp
            .rename(
                index,
                index_src,
                TextPosition { line: 6, column: 6 },
                "hello",
            )
            .unwrap()
            .expect("rename edit");
        assert_eq!(edit.file_edits.len(), 2);
        assert!(
            edit.file_edits
                .iter()
                .flat_map(|f| f.edits.iter())
                .all(|e| e.new_text == "hello")
        );
        assert!(
            lsp.rename(
                index,
                index_src,
                TextPosition { line: 6, column: 6 },
                "1bad"
            )
            .is_err()
        );

        let syms = lsp.workspace_symbols("greet").unwrap();
        assert!(syms.iter().any(|s| s.name == "greet"));
        assert!(syms.iter().any(|s| s.file.ends_with("Helper.ets")));
    }

    #[test]
    fn reference_usages_include_kinds_and_code_context() {
        let lsp = LspManager::new();
        let helper = Path::new("Helper.ets");
        let index = Path::new("Index.ets");
        let helper_src = "export function greet(name: string) {\n  return name;\n}\n";
        let index_src = "\nimport { greet } from './Helper';\n\n@Entry\n@Component\nstruct Index {\n  build() {\n    greet('hi');\n  }\n}\n";
        lsp.open_document(helper, LanguageId::ArkTs, helper_src)
            .unwrap();
        lsp.open_document(index, LanguageId::ArkTs, index_src)
            .unwrap();
        let usages = lsp
            .reference_usages(index, index_src, TextPosition { line: 7, column: 6 }, true)
            .unwrap();
        assert!(
            usages
                .iter()
                .any(|u| u.kind == open_deveco_core::UsageKind::Import
                    && u.file.ends_with("Index.ets")
                    && u.line_text.contains("import"))
        );
        assert!(
            usages
                .iter()
                .any(|u| u.kind == open_deveco_core::UsageKind::Declaration
                    && u.file.ends_with("Helper.ets")
                    && u.line_text.contains("function greet"))
        );
        assert!(
            usages
                .iter()
                .any(|u| u.kind == open_deveco_core::UsageKind::Read
                    && u.file.ends_with("Index.ets")
                    && u.line_text.contains("greet('hi')")
                    && u.context_before.iter().any(|line| line.contains("build()")))
        );
    }

    #[test]
    fn rename_scopes_add_comments_strings_and_text_occurrences() {
        let lsp = LspManager::new();
        let path = Path::new("Scopes.ets");
        let source = "const foo = 1; // foo\nconst text = 'foo';\nfoo = 2;\n";
        let pos = TextPosition { line: 0, column: 7 };
        let plain = lsp
            .rename(path, source, pos, "bar")
            .unwrap()
            .expect("plain rename");
        let plain_count: usize = plain.file_edits.iter().map(|f| f.edits.len()).sum();
        assert!(plain_count >= 2);
        let scoped = lsp
            .rename_with_options(
                path,
                source,
                pos,
                "bar",
                open_deveco_core::RenameOptions {
                    search_comments_and_strings: true,
                    search_text_occurrences: false,
                },
            )
            .unwrap()
            .expect("scoped rename");
        let scoped_count: usize = scoped.file_edits.iter().map(|f| f.edits.len()).sum();
        assert_eq!(scoped_count, plain_count + 2);
        assert!(
            scoped
                .file_edits
                .iter()
                .flat_map(|f| &f.edits)
                .all(|edit| edit.new_text == "bar")
        );
        let text = lsp
            .rename_with_options(
                path,
                source,
                pos,
                "bar",
                open_deveco_core::RenameOptions {
                    search_comments_and_strings: false,
                    search_text_occurrences: true,
                },
            )
            .unwrap()
            .expect("text rename");
        let text_count: usize = text.file_edits.iter().map(|f| f.edits.len()).sum();
        assert!(text_count >= scoped_count);
    }

    #[test]
    fn signature_overloads_stay_with_the_defining_document() {
        let lsp = LspManager::new();
        let src = "function pick(a: string): string;\nfunction pick(a: number, b: string): string;\n'📚'; pick(1,)";
        let prefix = "'📚'; pick(1,";
        let help = lsp
            .signature_help(
                Path::new("Test.ets"),
                src,
                TextPosition {
                    line: 2,
                    column: prefix.encode_utf16().count() as u32,
                },
            )
            .unwrap()
            .unwrap();
        assert_eq!(help.active_parameter, 1);
        assert_eq!(help.signatures.len(), 2);
        assert_eq!(help.signatures[1].parameters.len(), 2);
    }

    #[test]
    fn code_actions_signature_help_and_inlay_hints_work_locally() {
        let lsp = LspManager::new();
        let helper = Path::new("Helper.ets");
        let helper_src =
            "export function add(a: number, b: number): number {\n  return a + b;\n}\n";
        lsp.open_document(helper, LanguageId::ArkTs, helper_src)
            .unwrap();

        let broken = "\
function test() {
  var count = 1;
  if (count == 1) {}
}
";
        let actions = lsp
            .code_actions(
                Path::new("Test.ets"),
                broken,
                TextRange {
                    start: TextPosition { line: 1, column: 2 },
                    end: TextPosition {
                        line: 2,
                        column: 12,
                    },
                },
            )
            .unwrap();
        assert!(
            actions.iter().any(
                |a| a.title.contains("'var'") && a.edit.as_ref().is_some_and(|e| !e.is_empty())
            )
        );
        assert!(actions.iter().any(|a| a.title.contains("strict equality")));

        let call = "const total = add(1, );\n";
        let line = call.lines().next().unwrap();
        let col = (line.find("1,").unwrap() + 2) as u32;
        let help = lsp
            .signature_help(
                Path::new("Index.ets"),
                call,
                TextPosition {
                    line: 0,
                    column: col,
                },
            )
            .unwrap()
            .expect("signature help");
        assert_eq!(help.active_parameter, 1);
        assert!(
            help.signatures[0]
                .label
                .contains("add(a: number, b: number)")
        );

        let hints_src = "\
const count = 42;
let title = 'Hi';
let flag = true;
let typed: string = 'x';
";
        let hints = lsp
            .inlay_hints(
                Path::new("Index.ets"),
                hints_src,
                TextRange {
                    start: TextPosition { line: 0, column: 0 },
                    end: TextPosition { line: 3, column: 0 },
                },
            )
            .unwrap();
        assert!(
            hints
                .iter()
                .any(|h| h.position.line == 0 && h.label == ": number")
        );
        assert!(
            hints
                .iter()
                .any(|h| h.position.line == 1 && h.label == ": string")
        );
        assert!(
            hints
                .iter()
                .any(|h| h.position.line == 2 && h.label == ": boolean")
        );
        assert!(!hints.iter().any(|h| h.position.line == 3));
    }

    #[test]
    fn import_named_symbols_filter_by_module_exports() {
        let dir = std::env::temp_dir().join(format!(
            "open_deveco_lsp_import_symbols_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let helper = dir.join("Helper.ets");
        let helper_src = "export function greet(name: string): string {\n  return name;\n}\nexport class Helper {}\nexport const VALUE = 1;\n";
        std::fs::write(&helper, helper_src).unwrap();
        let index = dir.join("Index.ets");
        let src = "import { gr } from './Helper';\n";
        std::fs::write(&index, src).unwrap();
        let lsp = LspManager::new();
        lsp.open_document(&helper, LanguageId::ArkTs, helper_src)
            .unwrap();
        lsp.open_document(&index, LanguageId::ArkTs, src).unwrap();
        let col = "import { gr".len() as u32;
        let items = lsp
            .complete(
                &index,
                src,
                TextPosition {
                    line: 0,
                    column: col,
                },
            )
            .unwrap();
        assert!(
            items.iter().any(|i| i.label == "greet"),
            "items: {items:#?}"
        );
        assert!(
            !items
                .iter()
                .any(|i| i.label == "Column" || i.label == "Grid")
        );
        let greet = items.iter().find(|i| i.label == "greet").unwrap();
        assert_eq!(
            greet.range,
            Some(TextRange {
                start: TextPosition { line: 0, column: 9 },
                end: TextPosition {
                    line: 0,
                    column: 11
                },
            })
        );
        let all = lsp
            .complete(
                &index,
                "import {  } from './Helper';\n",
                TextPosition { line: 0, column: 9 },
            )
            .unwrap();
        assert!(all.iter().any(|i| i.label == "Helper"));
        assert!(all.iter().any(|i| i.label == "VALUE"));
        assert!(all.iter().any(|i| i.label == "greet"));

        // Default whole-module import
        let default_src = "import helper from './Helper';\n";
        let hover = lsp
            .hover(&index, default_src, TextPosition { line: 0, column: 9 })
            .unwrap();
        assert!(hover.is_some());
        let def = lsp
            .goto_definition(&index, default_src, TextPosition { line: 0, column: 9 })
            .unwrap()
            .expect("default import definition");
        assert!(def.file.ends_with("Helper.ets"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn import_specifier_completion_filters_by_prefix_and_replaces_full_range() {
        let lsp = LspManager::new();
        let path = Path::new("Index.ets");
        let src = "import fileIo from '@kit.';\n";
        let col = "import fileIo from '@kit.".len() as u32;
        let items = lsp
            .complete(
                path,
                src,
                TextPosition {
                    line: 0,
                    column: col,
                },
            )
            .unwrap();
        assert!(!items.is_empty());
        for item in &items {
            assert!(item.label.starts_with("@kit."), "unexpected {item:?}");
            assert_eq!(
                item.range,
                Some(TextRange {
                    start: TextPosition {
                        line: 0,
                        column: 20
                    },
                    end: TextPosition {
                        line: 0,
                        column: 25
                    },
                }),
                "{item:?}"
            );
        }
        assert!(items.iter().any(|i| i.label == "@kit.ArkUI"));

        let ohos_src = "import fileIo from '@ohos.file.';\n";
        let col2 = "import fileIo from '@ohos.file.".len() as u32;
        let ohos_items = lsp
            .complete(
                path,
                ohos_src,
                TextPosition {
                    line: 0,
                    column: col2,
                },
            )
            .unwrap();
        assert!(ohos_items.iter().any(|i| i.label == "@ohos.file.fs"));
        assert!(
            ohos_items
                .iter()
                .all(|i| i.label.starts_with("@ohos.file."))
        );
    }
}
