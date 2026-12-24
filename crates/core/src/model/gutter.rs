//! Editor gutter providers. Coordinates are zero-based lines and UTF-16 columns.
use super::TextRange;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// A runnable test entry discovered in the current (possibly unsaved) buffer.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum GutterTestKind {
    /// A `describe` block that owns cases.
    Suite,
    /// An `it` case belonging to a suite.
    Case,
    /// A standalone test function or macro (Rust `#[test]`, C++ `TEST(...)`).
    Function,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GutterTestMarker {
    pub line: u32,
    pub column: u32,
    pub name: String,
    /// Qualified suite name for `Case`; for `Suite` this is its own qualified
    /// name; for `Function` it optionally names an enclosing module.
    pub suite: String,
    pub kind: GutterTestKind,
    pub skipped: bool,
}

/// Quick-launch preview decorator found on an ArkUI component.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum GutterPreviewKind {
    Entry,
    Preview,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GutterPreviewMarker {
    pub line: u32,
    pub column: u32,
    pub kind: GutterPreviewKind,
    pub component: String,
    pub title: String,
    pub card: bool,
}

/// Semantic navigation marker on a declaration line.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum GutterNavigationKind {
    /// This method overrides a superclass method.
    Override,
    /// This interface/abstract method is implemented by the targets.
    Implemented,
    /// This type has subclass targets.
    Subclass,
    /// A child type resolves to its supertype(s).
    Supermethod,
    /// Current declaration switches to its definition.
    Declaration,
    /// Current definition switches to its declaration.
    Definition,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GutterTarget {
    pub label: String,
    pub file: PathBuf,
    pub range: TextRange,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GutterNavigationMarker {
    /// Zero-based line in the current document.
    pub line: u32,
    /// Zero-based UTF-16 column of the declaration name.
    pub column: u32,
    pub kind: GutterNavigationKind,
    pub label: String,
    pub targets: Vec<GutterTarget>,
}
