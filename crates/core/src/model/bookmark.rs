//! Persistent editor bookmarks. Locations are one-based and scoped to a
//! workspace by the project service; mnemonics are unique keys in `0-9`/`A-Z`.
use std::path::{Path, PathBuf};

/// Ordered mnemonic keys offered for bookmark assignment and instant jump.
pub const BOOKMARK_MNEMONICS: &str = "0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ";

fn default_bookmark_column() -> u32 {
    1
}

/// A bookmark with an optional description, mnemonic and named list.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Bookmark {
    pub path: PathBuf,
    pub line: u32,
    #[serde(default = "default_bookmark_column")]
    pub column: u32,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub mnemonic: Option<char>,
    #[serde(default)]
    pub list: String,
}

impl Default for Bookmark {
    fn default() -> Self {
        Self {
            path: PathBuf::new(),
            line: 1,
            column: 1,
            description: String::new(),
            mnemonic: None,
            list: String::new(),
        }
    }
}

impl Bookmark {
    pub fn new(path: impl Into<PathBuf>, line: u32, column: u32) -> Self {
        Self {
            path: path.into(),
            line: line.max(1),
            column: column.max(1),
            ..Default::default()
        }
    }

    pub fn same_location(&self, path: &Path, line: u32) -> bool {
        self.path == path && self.line == line
    }
}

/// Validate and canonicalize a bookmark mnemonic (`0-9` or `A-Z`).
pub fn bookmark_mnemonic(ch: char) -> Option<char> {
    let upper = ch.to_ascii_uppercase();
    (upper.is_ascii_digit() || upper.is_ascii_uppercase()).then_some(upper)
}

/// Metadata for a user-created named bookmark list in a workspace.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct BookmarkList {
    pub name: String,
    pub collapsed: bool,
}

/// Persistent named bookmark lists, target list, and group collapse state per workspace.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct BookmarkWorkspaceLists {
    pub lists: Vec<BookmarkList>,
    pub active_list: String,
    pub default_collapsed: bool,
    pub breakpoints_collapsed: bool,
}

/// Validation failures when creating or renaming a named bookmark list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BookmarkListNameError {
    Empty,
    Duplicate,
    Protected,
}
