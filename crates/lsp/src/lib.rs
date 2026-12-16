//! `open-deveco-lsp` 独立多语言 LSP、Lint 与格式化模块。
//!
//! 分层架构：
//! - 第一层（Rust 原生毫秒级响应）：`oxc_parser` / `oxc_codegen` ArkTS/TS 解析、Lint 与格式化 + `json5` 配置校验；
//! - 第二层（完整语义 Sidecar）：标准 JSON-RPC 2.0 Stdio 客户端托管 `@arkts/language-server` 与 `clangd`。

pub mod json5_validator;
pub mod jsonrpc;
pub mod oxc_engine;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, RwLock};

use open_deveco_core::{
    CompletionItem, CoreError, CoreResult, Diagnostic, HoverInfo, LanguageId, LocationLink,
    LspService, TextPosition, ToolchainSettings,
};

use jsonrpc::LspClient;

struct OpenDoc {
    language: LanguageId,
    content: String,
    version: i64,
}

#[derive(Default)]
struct Sidecars {
    arkts: Option<LspClient>,
    clangd: Option<LspClient>,
    arkts_probed: bool,
    clangd_probed: bool,
}

/// 多语言 LSP 管理器。
#[derive(Default)]
pub struct LspManager {
    workspace_root: RwLock<Option<PathBuf>>,
    toolchain: RwLock<ToolchainSettings>,
    docs: RwLock<HashMap<PathBuf, OpenDoc>>,
    sidecars: Mutex<Sidecars>,
}

impl std::fmt::Debug for LspManager {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LspManager").finish()
    }
}

impl LspManager {
    pub fn new() -> Self {
        Self::default()
    }

    fn infer_language(&self, path: &Path) -> LanguageId {
        if let Some(doc) = self.docs.read().unwrap_or_else(|e| e.into_inner()).get(path) {
            return doc.language;
        }
        match path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_ascii_lowercase()
            .as_str()
        {
            "ets" => LanguageId::ArkTs,
            "ts" | "tsx" | "js" | "jsx" => LanguageId::TypeScript,
            "json5" | "json" => LanguageId::Json5,
            "c" | "cc" | "cpp" | "cxx" | "h" | "hh" | "hpp" => LanguageId::Cpp,
            "cj" => LanguageId::Cangjie,
            "rs" => LanguageId::Rust,
            _ => LanguageId::ArkTs,
        }
    }

    fn open_docs_snapshot(&self) -> Vec<(PathBuf, String)> {
        self.docs
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .map(|(p, doc)| (p.clone(), doc.content.clone()))
            .collect()
    }

    fn ensure_arkts_sidecar(&self) {
        let mut guard = self.sidecars.lock().unwrap_or_else(|e| e.into_inner());
        if guard.arkts.is_some() || guard.arkts_probed {
            return;
        }
        guard.arkts_probed = true;
        let root = self
            .workspace_root
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
            .unwrap_or_else(|| PathBuf::from("."));
        let tc = self
            .toolchain
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        if let Some((bin, args)) = jsonrpc::find_arkts_sidecar_binary(&root, &tc) {
            match LspClient::start("arkts-language-server", &bin, &args, &root) {
                Ok(client) => guard.arkts = Some(client),
                Err(err) => log::warn!("Failed to start @arkts/language-server: {err}"),
            }
        }
    }

    fn ensure_clangd_sidecar(&self) {
        let mut guard = self.sidecars.lock().unwrap_or_else(|e| e.into_inner());
        if guard.clangd.is_some() || guard.clangd_probed {
            return;
        }
        guard.clangd_probed = true;
        let root = self
            .workspace_root
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
            .unwrap_or_else(|| PathBuf::from("."));
        let tc = self
            .toolchain
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        if let Some((bin, args)) = jsonrpc::find_clangd_binary(&tc) {
            match LspClient::start("clangd", &bin, &args, &root) {
                Ok(client) => guard.clangd = Some(client),
                Err(err) => log::warn!("Failed to start clangd: {err}"),
            }
        }
    }
}

impl LspService for LspManager {
    fn name(&self) -> &'static str {
        "lsp-manager(oxc+json5+sidecar)"
    }

    fn configure_workspace(&self, workspace_root: &Path, toolchain: &ToolchainSettings) {
        *self.workspace_root.write().unwrap_or_else(|e| e.into_inner()) =
            Some(workspace_root.to_path_buf());
        *self.toolchain.write().unwrap_or_else(|e| e.into_inner()) = toolchain.clone();
        let mut guard = self.sidecars.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(old) = guard.arkts.take() {
            old.shutdown();
        }
        if let Some(old) = guard.clangd.take() {
            old.shutdown();
        }
        guard.arkts_probed = false;
        guard.clangd_probed = false;
        log::info!(
            "Configured LSP workspace at {}",
            workspace_root.display()
        );
    }

    fn open_document(&self, path: &Path, language: LanguageId, content: &str) -> CoreResult<()> {
        log::info!("LSP open_document ({language:?}): {}", path.display());
        self.docs.write().unwrap_or_else(|e| e.into_inner()).insert(
            path.to_path_buf(),
            OpenDoc {
                language,
                content: content.to_owned(),
                version: 1,
            },
        );

        match language {
            LanguageId::ArkTs | LanguageId::TypeScript => {
                self.ensure_arkts_sidecar();
                if let Some(client) = self
                    .sidecars
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .arkts
                    .as_ref()
                {
                    let _ = client.did_open(path, language, content);
                }
            }
            LanguageId::Cpp => {
                self.ensure_clangd_sidecar();
                if let Some(client) = self
                    .sidecars
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .clangd
                    .as_ref()
                {
                    let _ = client.did_open(path, language, content);
                }
            }
            LanguageId::Json5 | LanguageId::Cangjie | LanguageId::Rust => {}
        }
        Ok(())
    }

    fn change_document(&self, path: &Path, language: LanguageId, content: &str) -> CoreResult<()> {
        let next_ver = {
            let mut docs = self.docs.write().unwrap_or_else(|e| e.into_inner());
            let entry = docs.entry(path.to_path_buf()).or_insert_with(|| OpenDoc {
                language,
                content: String::new(),
                version: 0,
            });
            entry.language = language;
            entry.content = content.to_owned();
            entry.version += 1;
            entry.version
        };

        let guard = self.sidecars.lock().unwrap_or_else(|e| e.into_inner());
        match language {
            LanguageId::ArkTs | LanguageId::TypeScript => {
                if let Some(c) = guard.arkts.as_ref() {
                    let _ = c.did_change(path, next_ver, content);
                }
            }
            LanguageId::Cpp => {
                if let Some(c) = guard.clangd.as_ref() {
                    let _ = c.did_change(path, next_ver, content);
                }
            }
            _ => {}
        }
        Ok(())
    }

    fn close_document(&self, path: &Path) -> CoreResult<()> {
        let removed = self
            .docs
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .remove(path);
        if let Some(doc) = removed {
            let guard = self.sidecars.lock().unwrap_or_else(|e| e.into_inner());
            match doc.language {
                LanguageId::ArkTs | LanguageId::TypeScript => {
                    if let Some(c) = guard.arkts.as_ref() {
                        let _ = c.did_close(path);
                    }
                }
                LanguageId::Cpp => {
                    if let Some(c) = guard.clangd.as_ref() {
                        let _ = c.did_close(path);
                    }
                }
                _ => {}
            }
        }
        Ok(())
    }

    fn format_document(&self, path: &Path, content: &str) -> CoreResult<String> {
        let lang = self.infer_language(path);
        log::info!("LSP format_document ({lang:?}): {}", path.display());
        match lang {
            LanguageId::Json5 => json5_validator::format_json5(content),
            LanguageId::ArkTs
            | LanguageId::TypeScript
            | LanguageId::Cpp
            | LanguageId::Cangjie
            | LanguageId::Rust => {
                oxc_engine::format_source_code(lang, content)
            }
        }
    }

    fn lint_document(&self, path: &Path, content: &str) -> CoreResult<Vec<Diagnostic>> {
        let lang = self.infer_language(path);
        let mut diags = match lang {
            LanguageId::ArkTs | LanguageId::TypeScript => {
                oxc_engine::lint_arkts_or_ts(path, lang, content)
            }
            LanguageId::Json5 => json5_validator::lint_json5(path, content),
            LanguageId::Cpp => {
                let guard = self.sidecars.lock().unwrap_or_else(|e| e.into_inner());
                guard
                    .clangd
                    .as_ref()
                    .map(|c| c.diagnostics_for(path))
                    .unwrap_or_default()
            }
            LanguageId::Cangjie | LanguageId::Rust => Vec::new(),
        };

        if matches!(lang, LanguageId::ArkTs | LanguageId::TypeScript) {
            let guard = self.sidecars.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(c) = guard.arkts.as_ref() {
                for sd in c.diagnostics_for(path) {
                    if !diags.iter().any(|d| d.line == sd.line && d.message == sd.message) {
                        diags.push(sd);
                    }
                }
            }
        }

        Ok(diags)
    }

    fn complete(
        &self,
        path: &Path,
        content: &str,
        pos: TextPosition,
    ) -> CoreResult<Vec<CompletionItem>> {
        let lang = self.infer_language(path);
        match lang {
            LanguageId::Json5 => Ok(json5_validator::complete_json5(path, content, pos)),
            LanguageId::ArkTs | LanguageId::TypeScript => {
                let sidecar_items = {
                    let guard = self.sidecars.lock().unwrap_or_else(|e| e.into_inner());
                    guard
                        .arkts
                        .as_ref()
                        .and_then(|c| c.complete(path, pos).ok())
                        .unwrap_or_default()
                };
                if !sidecar_items.is_empty() {
                    return Ok(sidecar_items);
                }
                let docs = self.open_docs_snapshot();
                Ok(oxc_engine::complete_arkts(path, content, pos, &docs))
            }
            LanguageId::Cpp => {
                let guard = self.sidecars.lock().unwrap_or_else(|e| e.into_inner());
                Ok(guard
                    .clangd
                    .as_ref()
                    .and_then(|c| c.complete(path, pos).ok())
                    .unwrap_or_default())
            }
            LanguageId::Cangjie | LanguageId::Rust => Ok(Vec::new()),
        }
    }

    fn hover(
        &self,
        path: &Path,
        content: &str,
        pos: TextPosition,
    ) -> CoreResult<Option<HoverInfo>> {
        let lang = self.infer_language(path);
        if matches!(lang, LanguageId::ArkTs | LanguageId::TypeScript) {
            let sidecar_hover = {
                let guard = self.sidecars.lock().unwrap_or_else(|e| e.into_inner());
                guard
                    .arkts
                    .as_ref()
                    .and_then(|c| c.hover(path, pos).ok())
                    .flatten()
            };
            if sidecar_hover.is_some() {
                return Ok(sidecar_hover);
            }
            let docs = self.open_docs_snapshot();
            return Ok(oxc_engine::hover_arkts(path, content, pos, &docs));
        }
        if lang == LanguageId::Cpp {
            let guard = self.sidecars.lock().unwrap_or_else(|e| e.into_inner());
            return Ok(guard
                .clangd
                .as_ref()
                .and_then(|c| c.hover(path, pos).ok())
                .flatten());
        }
        Ok(None)
    }

    fn goto_definition(
        &self,
        path: &Path,
        content: &str,
        pos: TextPosition,
    ) -> CoreResult<Option<LocationLink>> {
        let lang = self.infer_language(path);
        if matches!(lang, LanguageId::ArkTs | LanguageId::TypeScript) {
            let sidecar_def = {
                let guard = self.sidecars.lock().unwrap_or_else(|e| e.into_inner());
                guard
                    .arkts
                    .as_ref()
                    .and_then(|c| c.goto_definition(path, pos).ok())
                    .flatten()
            };
            if sidecar_def.is_some() {
                return Ok(sidecar_def);
            }
            let docs = self.open_docs_snapshot();
            return Ok(oxc_engine::goto_definition_local(path, content, pos, &docs));
        }
        if lang == LanguageId::Cpp {
            let guard = self.sidecars.lock().unwrap_or_else(|e| e.into_inner());
            return Ok(guard
                .clangd
                .as_ref()
                .and_then(|c| c.goto_definition(path, pos).ok())
                .flatten());
        }
        Err(CoreError::NotImplemented("goto_definition for language"))
    }

    fn shutdown(&self) -> CoreResult<()> {
        let mut guard = self.sidecars.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(c) = guard.arkts.take() {
            c.shutdown();
        }
        if let Some(c) = guard.clangd.take() {
            c.shutdown();
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use open_deveco_core::DiagnosticSeverity;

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
