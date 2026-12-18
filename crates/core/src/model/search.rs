use super::WorkspaceSearchMatch;
use std::path::PathBuf;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorkspaceSearchOptions {
    pub query: String,
    pub case_sensitive: bool,
    pub whole_word: bool,
    pub use_regex: bool,
    pub include_globs: Vec<String>,
    pub exclude_globs: Vec<String>,
    pub respect_gitignore: bool,
    /// Maximum search rows. A replace-all preview always counts every occurrence.
    pub limit: usize,
}
impl Default for WorkspaceSearchOptions {
    fn default() -> Self {
        Self {
            query: String::new(),
            case_sensitive: false,
            whole_word: false,
            use_regex: false,
            include_globs: vec![],
            exclude_globs: vec![],
            respect_gitignore: true,
            limit: 200,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorkspaceReplaceRequest {
    pub options: WorkspaceSearchOptions,
    pub replacement: String,
    /// Restrict to one previously displayed match, or None for the full query.
    pub selection: Option<WorkspaceSearchMatch>,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorkspaceFilePreview {
    pub relative_path: String,
    pub occurrences: usize,
    pub before: String,
    pub after: String,
    /// Digest of both the original file and the proposed content.
    pub fingerprint: [u8; 32],
}
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WorkspaceReplacePreview {
    pub files: Vec<WorkspaceFilePreview>,
    pub occurrences: usize,
}
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WorkspaceReplaceReport {
    pub changed_files: Vec<String>,
    pub replacements: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResourceEdit {
    /// Absolute path to an indexed resources directory.
    pub directory: PathBuf,
    pub qualifier: String,
    pub kind: String,
    pub name: String,
    /// None means insert only. Updates compare the original scalar value.
    pub expected: Option<String>,
    pub value: String,
}
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ResourceCatalog {
    pub directories: Vec<PathBuf>,
    pub qualifiers: Vec<String>,
    /// References seen in source and configuration files. Dynamic names may not appear.
    pub references: std::collections::BTreeSet<String>,
}
#[derive(Clone, Debug)]
pub struct ResourceThumbnail {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}
