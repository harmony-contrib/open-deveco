//! Syntax is available before the project, SDK or any language server is ready.
use crate::{CoreResult, FoldingRange, OutlineSymbol, PluginHighlight, WorkspaceSymbol};
use std::{ops::Range, path::Path};

#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct SyntaxRegion {
    pub range: Range<usize>,
    pub kind: String,
    pub name: String,
}

#[derive(Default)]
pub struct SyntaxStructure {
    pub has_syntax_errors: bool,
    pub folds: Vec<FoldingRange>,
    pub outline: Vec<OutlineSymbol>,
    pub symbols: Vec<WorkspaceSymbol>,
    pub brackets: Vec<(Range<usize>, Range<usize>)>,
    pub indents: Vec<Range<usize>>,
    pub textobjects: Vec<SyntaxRegion>,
    pub runnables: Vec<SyntaxRegion>,
}

pub trait SyntaxService: Send + Sync {
    fn languages(&self) -> &'static [&'static str] {
        &[]
    }
    fn language_for_path(&self, _path: &Path) -> Option<&'static str> {
        None
    }
    /// Named Tree-sitter nodes for one exact UTF-8 document.
    fn syntax_tree(
        &self,
        _language: &str,
        _text: &str,
    ) -> CoreResult<Vec<crate::plugin::host::SyntaxNode>> {
        Err(crate::CoreError::InvalidInput(
            "No syntax tree provider".into(),
        ))
    }
    /// Native grammar name or `plugin:<id>`. All ranges are UTF-8 byte offsets.
    fn highlight(&self, _language: &str, _text: &str) -> CoreResult<Vec<PluginHighlight>> {
        Ok(Vec::new())
    }
    fn structure(&self, _language: &str, _path: &Path, _text: &str) -> CoreResult<SyntaxStructure> {
        Ok(SyntaxStructure::default())
    }
    /// Runnable tests in the exact in-memory buffer, independent of disk state.
    fn gutter_tests(
        &self,
        _path: &Path,
        _content: &str,
    ) -> CoreResult<Vec<crate::GutterTestMarker>> {
        Ok(Vec::new())
    }
    /// ArkUI `@Entry` / `@Preview` quick-launch markers for the current buffer.
    fn gutter_previews(
        &self,
        _path: &Path,
        _content: &str,
    ) -> CoreResult<Vec<crate::GutterPreviewMarker>> {
        Ok(Vec::new())
    }
}

pub struct NoSyntax;
impl SyntaxService for NoSyntax {}
