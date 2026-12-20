//! Editor ecosystem contracts: EditorConfig options, copyright headers,
//! TODO patterns and spell-check diagnostics shared by project, lsp and ui.
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum IndentStyle {
    Tab,
    Space,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum EndOfLine {
    Lf,
    Crlf,
    Cr,
}

impl EndOfLine {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Lf => "\n",
            Self::Crlf => "\r\n",
            Self::Cr => "\r",
        }
    }
}

/// Effective `.editorconfig` properties for one file. Unset keys fall back to
/// IDE defaults; values follow the EditorConfig specification.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct EditorConfigOptions {
    pub indent_style: Option<IndentStyle>,
    pub indent_size: Option<u32>,
    pub tab_width: Option<u32>,
    pub end_of_line: Option<EndOfLine>,
    pub charset: Option<String>,
    pub trim_trailing_whitespace: Option<bool>,
    pub insert_final_newline: Option<bool>,
    pub max_line_length: Option<u32>,
}

impl EditorConfigOptions {
    /// Indentation width and spaces/tabs, applying `indent_size = tab`.
    pub fn indentation(&self, default_width: u32, default_spaces: bool) -> (u32, bool) {
        let spaces = match self.indent_style {
            Some(IndentStyle::Tab) => false,
            Some(IndentStyle::Space) => true,
            None => default_spaces,
        };
        let width = self
            .tab_width
            .or(self.indent_size)
            .unwrap_or(default_width)
            .clamp(1, 16);
        (width, spaces)
    }
}

/// Per-project copyright header template. `{year}`, `{author}` and
/// `{project}` expand when the header is inserted.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct CopyrightSettings {
    pub enabled: bool,
    pub template: String,
    pub author: String,
    /// Workspace-relative globs (e.g. `**/*.ets`). Empty means all text files.
    pub scope: Vec<String>,
}

impl Default for CopyrightSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            template: "Copyright (c) {year} {author}".into(),
            author: String::new(),
            scope: Vec::new(),
        }
    }
}

/// A user-configurable TODO marker.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TodoPattern {
    pub name: String,
    pub pattern: String,
    pub regex: bool,
}

impl TodoPattern {
    pub fn defaults() -> Vec<Self> {
        ["TODO", "FIXME", "HACK", "XXX"]
            .into_iter()
            .map(|tag| Self {
                name: tag.into(),
                pattern: tag.into(),
                regex: false,
            })
            .collect()
    }
}

/// One matched TODO marker in a file. Lines and columns are 1-based.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TodoMatch {
    pub path: PathBuf,
    pub line: u32,
    pub column: u32,
    pub name: String,
    pub text: String,
}

/// Result of a workspace copyright-year refresh.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CopyrightUpdate {
    pub updated: Vec<PathBuf>,
}
