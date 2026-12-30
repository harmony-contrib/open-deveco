//! Syntax is available before the project, SDK or any language server is ready.
use crate::{CoreResult, FoldingRange, OutlineSymbol, PluginHighlight, WorkspaceSymbol};
use std::{ops::Range, path::Path};

#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct SyntaxRegion {
    pub range: Range<usize>,
    pub kind: String,
    pub name: String,
}

/// UTF-8 byte ranges of comments and string literals in one exact document.
/// Ranges are sorted, non-overlapping and exclude template interpolations.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct LexicalRanges {
    pub comments: Vec<Range<usize>>,
    pub strings: Vec<Range<usize>>,
}

impl LexicalRanges {
    /// Whether `range` is fully contained in one comment/string literal range.
    pub fn classify(&self, range: Range<usize>) -> (bool, bool) {
        (
            contains_range(&self.comments, &range),
            contains_range(&self.strings, &range),
        )
    }
}

fn contains_range(ranges: &[Range<usize>], target: &Range<usize>) -> bool {
    let index = ranges.partition_point(|range| range.end <= target.start);
    ranges
        .get(index)
        .is_some_and(|range| range.start <= target.start && target.end <= range.end)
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
    pub overrides: Vec<SyntaxRegion>,
    pub redactions: Vec<Range<usize>>,
}

pub trait SyntaxService: Send + Sync {
    fn languages(&self) -> &'static [&'static str] {
        &[]
    }
    fn language_for_path(&self, _path: &Path) -> Option<&'static str> {
        None
    }
    /// Resolve a language using path hints and first-line shebang/header patterns.
    fn language_for_content(&self, path: &Path, _text: &str) -> Option<String> {
        self.language_for_path(path).map(str::to_owned)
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
    /// Execute a host-side Tree-sitter query over optional range without whole-tree flattening.
    fn syntax_query(
        &self,
        _language: &str,
        _text: &str,
        _options: &crate::plugin::host::SyntaxQueryOptions,
    ) -> CoreResult<crate::plugin::host::PsiQueryResult> {
        Err(crate::CoreError::InvalidInput(
            "No syntax query provider".into(),
        ))
    }
    /// Inspect the deepest CST node at `options.offset`, optionally including unnamed tokens or trivia.
    fn syntax_node_at(
        &self,
        _language: &str,
        _text: &str,
        _options: &crate::plugin::host::SyntaxNodeAtOptions,
    ) -> CoreResult<crate::plugin::host::PsiNodeInfo> {
        Err(crate::CoreError::InvalidInput(
            "No syntax node lookup provider".into(),
        ))
    }
    /// Inspect a bounded subtree anchored by node ID or byte range, preserving unnamed tokens and trivia.
    fn syntax_subtree(
        &self,
        _language: &str,
        _text: &str,
        _options: &crate::plugin::host::SyntaxSubtreeOptions,
    ) -> CoreResult<crate::plugin::host::PsiSubtree> {
        Err(crate::CoreError::InvalidInput(
            "No syntax subtree provider".into(),
        ))
    }
    /// Native grammar name or `plugin:<id>`. All ranges are UTF-8 byte offsets.
    fn highlight(&self, _language: &str, _text: &str) -> CoreResult<Vec<PluginHighlight>> {
        Ok(Vec::new())
    }
    /// Classify comments and string literals for workspace text search.
    ///
    /// `None` means the path/content has no language with a lexical scanner;
    /// callers must treat such files as plain code for scope filters.
    fn lexical_ranges(&self, _path: &Path, _text: &str) -> CoreResult<Option<LexicalRanges>> {
        Ok(None)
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lexical_ranges_match_only_fully_contained_byte_ranges() {
        let strings = std::iter::once(50..60).collect();
        let ranges = LexicalRanges {
            comments: vec![10..20, 30..40],
            strings,
        };
        assert_eq!(ranges.classify(10..20), (true, false));
        assert_eq!(ranges.classify(12..18), (true, false));
        assert_eq!(ranges.classify(15..25), (false, false));
        assert_eq!(
            ranges.classify(25..35),
            (false, false),
            "gap is not a comment"
        );
        assert_eq!(ranges.classify(30..40), (true, false));
        assert_eq!(ranges.classify(55..60), (false, true));
        assert_eq!(ranges.classify(45..55), (false, false));
        assert_eq!(LexicalRanges::default().classify(0..1), (false, false));
    }
}
