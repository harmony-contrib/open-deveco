//! `open-deveco-lsp` 独立语言服务模块。
//!
//! 负责统一调度：
//! - `ohos-rs/oxc-ark`（ArkTS 解析、Formatting、Lint）
//! - `@arkts/language-server`（Node Sidecar 提供完整语义补全与跳转）
//! - `clangd`（NDK C/C++）与 JSON5 Schema 校验

use std::path::Path;

use open_deveco_core::{CoreError, CoreResult, Diagnostic, LanguageId, LspService};

/// 多语言 LSP 管理器骨架。
#[derive(Debug, Default)]
pub struct LspManager;

impl LspManager {
    pub fn new() -> Self {
        Self
    }
}

impl LspService for LspManager {
    fn name(&self) -> &'static str {
        "lsp-manager(stub)"
    }

    fn open_document(&self, path: &Path, language: LanguageId, _content: &str) -> CoreResult<()> {
        log::info!("LSP open_document ({language:?}): {}", path.display());
        Ok(())
    }

    fn format_document(&self, path: &Path, _content: &str) -> CoreResult<String> {
        log::warn!(
            "LSP format_document skipped (stub): {}",
            path.display()
        );
        Err(CoreError::NotImplemented("oxc-ark formatter integration"))
    }

    fn lint_document(&self, path: &Path, _content: &str) -> CoreResult<Vec<Diagnostic>> {
        log::info!("LSP lint_document (stub): {}", path.display());
        Ok(Vec::new())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lsp_manager_opens_and_lints_headlessly() {
        let lsp = LspManager::new();
        lsp.open_document(Path::new("Index.ets"), LanguageId::ArkTs, "struct Index {}")
            .expect("open_document stub should succeed");
        let diags = lsp
            .lint_document(Path::new("Index.ets"), "struct Index {}")
            .expect("lint_document stub should succeed");
        assert!(diags.is_empty());
    }
}
