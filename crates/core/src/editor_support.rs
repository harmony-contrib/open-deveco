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
            .indent_size
            .or(self.tab_width)
            .unwrap_or(default_width)
            .clamp(1, 16);
        (width, spaces)
    }

    /// Columns occupied by a tab character, falling back to `indent_size`.
    pub fn tab_width(&self, default_width: u32) -> u32 {
        self.tab_width
            .or(self.indent_size)
            .unwrap_or(default_width)
            .clamp(1, 16)
    }
}

/// Infer indentation width and spaces/tabs from the leading whitespace of
/// non-empty lines. Returns `None` when the content lacks consistent evidence;
/// tab-indented files keep `fallback_width` because tabs do not encode a width.
pub fn detect_indent(text: &str, fallback_width: u32) -> Option<(u32, bool)> {
    let fallback = fallback_width.clamp(1, 16);
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut tab_lines = 0u32;
    let mut space_lines = 0u32;
    let mut widths = Vec::new();
    for line in text.lines() {
        if line.trim().is_empty() {
            continue;
        }
        let bytes = line.as_bytes();
        let leading = bytes
            .iter()
            .take_while(|byte| matches!(byte, b' ' | b'\t'))
            .count();
        if leading == 0 {
            continue;
        }
        if bytes[0] == b'\t' {
            // Tabs followed by alignment spaces still identify tab indentation.
            tab_lines += 1;
        } else if bytes[..leading].iter().all(|byte| *byte == b' ') {
            space_lines += 1;
            widths.push(leading as u32);
        }
    }
    if tab_lines + space_lines < 2 {
        return None;
    }
    if tab_lines > space_lines {
        return Some((fallback, false));
    }
    if space_lines < 2 || tab_lines >= space_lines {
        return None;
    }
    let mut unit = 0u32;
    for width in &widths {
        unit = gcd(unit, *width);
    }
    if unit == 0 {
        return None;
    }
    let width = if unit == 1 {
        widths.iter().copied().min().unwrap_or(1)
    } else {
        unit
    };
    (1..=16).contains(&width).then_some((width, true))
}

fn gcd(mut a: u32, mut b: u32) -> u32 {
    while b != 0 {
        (a, b) = (b, a % b);
    }
    a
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
        ["TODO", "FIXME"]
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

#[cfg(test)]
mod indent_detection_tests {
    use super::detect_indent;

    #[test]
    fn detect_indent_handles_spaces_tabs_and_insufficient_content() {
        let spaced = "class A {\n    fun f() {\n        return;\n    }\n}\n";
        assert_eq!(detect_indent(spaced, 2), Some((4, true)));
        let spaced2 = "class A {\n  fun f() {\n    return;\n  }\n}\n";
        assert_eq!(detect_indent(spaced2, 4), Some((2, true)));
        let tabs = "class A {\n\tfun f() {\n\t\treturn;\n\t}\n}\n";
        assert_eq!(detect_indent(tabs, 4), Some((4, false)));
        let aligned_tabs = "call(\n\tfirst,\n\t    second\n);\n";
        assert_eq!(detect_indent(aligned_tabs, 2), Some((2, false)));
        assert_eq!(
            detect_indent("\u{feff}a\r\n    b\r\n        c\r\n", 2),
            Some((4, true))
        );
        assert_eq!(detect_indent("a\n    b\n     c\n", 2), Some((4, true)));
        assert_eq!(detect_indent("a\n    b\n      c\n", 2), Some((2, true)));
        assert_eq!(detect_indent("", 2), None);
        assert_eq!(detect_indent("single line\n", 2), None);
        assert_eq!(detect_indent("first\n  only one indented line\n", 2), None);
        assert_eq!(detect_indent("a\n\tb\n  c\n", 2), None);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn editorconfig_distinguishes_indent_size_from_tab_width() {
        let options = EditorConfigOptions {
            indent_style: Some(IndentStyle::Space),
            indent_size: Some(2),
            tab_width: Some(4),
            ..Default::default()
        };
        assert_eq!(options.indentation(8, false), (2, true));
        assert_eq!(options.tab_width(8), 4);

        let only_indent = EditorConfigOptions {
            indent_size: Some(3),
            ..Default::default()
        };
        assert_eq!(only_indent.indentation(8, true), (3, true));
        assert_eq!(only_indent.tab_width(8), 3);

        let defaults = EditorConfigOptions::default();
        assert_eq!(defaults.indentation(2, false), (2, false));
        assert_eq!(defaults.tab_width(2), 2);
    }
}
