use super::WorkspaceSearchMatch;
use std::path::PathBuf;

/// Entries are always relative to the project, never absolute host paths.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
pub struct SearchScope {
    pub name: String,
    pub paths: std::collections::BTreeSet<PathBuf>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorkspaceSearchOptions {
    pub query: String,
    pub case_sensitive: bool,
    pub whole_word: bool,
    pub use_regex: bool,
    pub include_globs: Vec<String>,
    pub exclude_globs: Vec<String>,
    pub respect_gitignore: bool,
    /// Optional project-relative files or directory prefixes. Some(empty) matches nothing.
    pub scope: Option<std::collections::BTreeSet<PathBuf>>,
    /// Restrict directory scopes to immediate children.
    pub direct_children: bool,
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
            scope: None,
            direct_children: false,
            limit: 1001,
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
    /// None means insert only. Updates compare the original displayed value.
    pub expected: Option<String>,
    pub value: String,
}

impl ResourceEdit {
    /// Supported element arrays. Structured values use JSON text in the editor.
    pub const KINDS: [&'static str; 10] = [
        "string", "color", "float", "boolean", "integer", "intarray", "strarray", "plural",
        "pattern", "symbol",
    ];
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

/// Kind of visual media the editor can render directly.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MediaKind {
    Raster,
    Svg,
}

impl MediaKind {
    /// Recognise supported image and SVG extensions (case-insensitive).
    pub fn from_path(path: &std::path::Path) -> Option<Self> {
        let ext = path.extension()?.to_str()?.to_ascii_lowercase();
        match ext.as_str() {
            "png" | "jpg" | "jpeg" | "webp" | "gif" => Some(Self::Raster),
            "svg" => Some(Self::Svg),
            _ => None,
        }
    }
}

/// Decoded preview for an image or SVG document inside the project.
#[derive(Clone, Debug, PartialEq)]
pub struct MediaPreview {
    pub kind: MediaKind,
    pub width: u32,
    pub height: u32,
    pub byte_len: u64,
    /// Straight RGBA pixels for raster images.
    pub rgba: Option<Vec<u8>>,
    /// SVG markup for vector documents.
    pub svg: Option<String>,
}

/// One cell in the multi-qualifier resource matrix.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResourceTableCell {
    pub qualifier: String,
    pub value: Option<String>,
    pub file_path: Option<std::path::PathBuf>,
    pub line: u32,
}

/// One resource key row across every qualifier column.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResourceTableRow {
    pub name: String,
    pub cells: Vec<ResourceTableCell>,
}

/// Multi-qualifier string/color resource table for one resources directory.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ResourceTable {
    pub directory: std::path::PathBuf,
    pub kind: String,
    pub qualifiers: Vec<String>,
    pub rows: Vec<ResourceTableRow>,
}

/// Remove one scalar resource value from a qualifier's element file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResourceDelete {
    pub directory: std::path::PathBuf,
    pub qualifier: String,
    pub kind: String,
    pub name: String,
    pub expected: Option<String>,
}

/// Inputs for generating a HarmonyOS layered icon asset.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LayeredIconRequest {
    /// Absolute path to a `resources/<qualifier>/media` directory.
    pub media_dir: std::path::PathBuf,
    /// Resource name; `layered_image` produces `layered_image.json`.
    pub name: String,
    /// Foreground SVG or raster image selected by the user.
    pub foreground: std::path::PathBuf,
    /// Optional background SVG/raster image.
    pub background: Option<std::path::PathBuf>,
    /// Solid background color (`#RRGGBB`) used when no background image is given.
    pub background_color: Option<String>,
}

/// Files written by the layered icon generator.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LayeredIconResult {
    pub config_path: std::path::PathBuf,
    pub files: Vec<std::path::PathBuf>,
}
