//! `open-deveco-lsp` 独立多语言 LSP、Lint 与格式化模块。
//!
//! 分层架构：
//! - 第一层（Rust 原生毫秒级响应）：`oxc_parser` / `oxc_codegen` ArkTS/TS 解析、Lint 与格式化 + `json5` 配置校验；
//! - 第二层（完整语义 Sidecar）：标准 JSON-RPC 2.0 Stdio 客户端托管 `@arkts/language-server` 与 `clangd`。

pub mod json5_validator;
pub mod jsonrpc;
pub mod oxc_engine;

mod manager;
mod service;

pub use manager::LspManager;

#[cfg(test)]
mod tests {
    use std::io::Cursor;
    use std::path::Path;

    use open_deveco_core::{DiagnosticSeverity, LanguageId, LspService, TextPosition};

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
        assert!(diags.iter().any(|d| d.code.as_deref() == Some("arkts-no-var")));
        assert!(diags.iter().any(|d| d.code.as_deref() == Some("arkts-no-any-unknown")));
        assert!(diags.iter().any(|d| d.code.as_deref() == Some("arkts-no-loose-eq")));
        assert!(diags.iter().any(|d| d.code.as_deref() == Some("arkui-entry-build")));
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
            .complete(path, src, TextPosition { line: 9, column: 10 })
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
        let dir = std::env::temp_dir().join(format!("open_deveco_lsp_import_{}", std::process::id()));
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
        lsp.open_document(&index_path, LanguageId::ArkTs, src).unwrap();

        // Hover on `from` keyword
        let hover_from = lsp
            .hover(&index_path, src, TextPosition { line: 0, column: 19 })
            .unwrap()
            .expect("should hover `from` keyword");
        assert!(hover_from.contents.contains("from"));

        // Hover on `@kit.AbilityKit`
        let hover_kit = lsp
            .hover(&index_path, src, TextPosition { line: 0, column: 28 })
            .unwrap()
            .expect("should hover @kit.AbilityKit");
        assert!(hover_kit.contents.contains("AbilityKit"));

        // Hover on `@ohos.hilog`
        let hover_ohos = lsp
            .hover(&index_path, src, TextPosition { line: 3, column: 22 })
            .unwrap()
            .expect("should hover @ohos.hilog");
        assert!(hover_ohos.contents.contains("HiLog"));

        // Hover & Goto definition on OHPM installed package (`oh_modules/.ohpm/...`)
        let hover_axios = lsp
            .hover(&index_path, src, TextPosition { line: 4, column: 22 })
            .unwrap()
            .expect("should hover @ohos/axios");
        assert!(hover_axios.contents.contains("@ohos/axios@2.2.0"));

        let def_axios = lsp
            .goto_definition(&index_path, src, TextPosition { line: 4, column: 22 })
            .unwrap()
            .expect("should jump to @ohos/axios entry");
        assert!(def_axios.file.ends_with("index.d.ets"));

        // Hover & Goto definition on OHPM imported symbol + package specifier
        let hover_nsh = lsp
            .hover(&index_path, src, TextPosition { line: 1, column: 50 })
            .unwrap()
            .expect("should hover @nsh/harmonyos");
        assert!(hover_nsh.contents.contains("@nsh/harmonyos@0.9.0"));

        let def_sym = lsp
            .goto_definition(&index_path, src, TextPosition { line: 1, column: 30 })
            .unwrap()
            .expect("should jump to NshSurface declaration");
        assert!(def_sym.file.ends_with("index.d.ets"));
        assert_eq!(def_sym.range.start.line, 1);

        let def_rel = lsp
            .goto_definition(&index_path, src, TextPosition { line: 2, column: 28 })
            .unwrap()
            .expect("should jump to ./Helper.ets");
        assert!(def_rel.file.ends_with("Helper.ets"));

        // Completion inside `@kit.` and `@ohos` (must include both @ohos.* and OHPM @ohos/axios)
        let comps_kit = lsp
            .complete(&index_path, src, TextPosition { line: 5, column: 23 })
            .unwrap();
        assert!(comps_kit.iter().any(|c| c.label == "@kit.ArkUI"));

        let comps_ohos = lsp
            .complete(&index_path, src, TextPosition { line: 6, column: 23 })
            .unwrap();
        assert!(comps_ohos.iter().any(|c| c.label == "@ohos.hilog"));
        assert!(comps_ohos.iter().any(|c| c.label == "@ohos/axios"));

        let _ = std::fs::remove_dir_all(&dir);
    }
}
