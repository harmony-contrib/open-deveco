//! Portable postfix and live-template DTOs shared by `lsp` and `ui`.
//!
//! Templates are plain text. Expansion never runs scripts or reads files.
use serde::{Deserialize, Serialize};

use super::lsp::{TextPosition, TextRange};

/// A live-template context group. Templates declare the contexts in which
/// they are offered by `Insert Live Template` and `Surround with Live Template`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum TemplateContext {
    ArkUiPage,
    ArkUiComponent,
    ArkTsClass,
    ArkTsInterface,
    ArkTsFunction,
    ArkTsStatement,
    ArkTsExpression,
    TypeScript,
}

impl TemplateContext {
    pub const ALL: [Self; 8] = [
        Self::ArkUiPage,
        Self::ArkUiComponent,
        Self::ArkTsClass,
        Self::ArkTsInterface,
        Self::ArkTsFunction,
        Self::ArkTsStatement,
        Self::ArkTsExpression,
        Self::TypeScript,
    ];

    pub fn id(self) -> &'static str {
        match self {
            Self::ArkUiPage => "arkui_page",
            Self::ArkUiComponent => "arkui_component",
            Self::ArkTsClass => "arkts_class",
            Self::ArkTsInterface => "arkts_interface",
            Self::ArkTsFunction => "arkts_function",
            Self::ArkTsStatement => "arkts_statement",
            Self::ArkTsExpression => "arkts_expression",
            Self::TypeScript => "typescript",
        }
    }

    pub fn locale_key(self) -> &'static str {
        match self {
            Self::ArkUiPage => "templates.context.arkui_page",
            Self::ArkUiComponent => "templates.context.arkui_component",
            Self::ArkTsClass => "templates.context.arkts_class",
            Self::ArkTsInterface => "templates.context.arkts_interface",
            Self::ArkTsFunction => "templates.context.arkts_function",
            Self::ArkTsStatement => "templates.context.arkts_statement",
            Self::ArkTsExpression => "templates.context.arkts_expression",
            Self::TypeScript => "templates.context.typescript",
        }
    }
}

/// One live template offered by the Cmd+J / Cmd+Alt+J dialog.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LiveTemplateItem {
    pub abbreviation: String,
    pub description: String,
    /// Template body in live-template syntax (`$END$`, `${1:default}`, ...).
    pub body: String,
    pub contexts: Vec<TemplateContext>,
    /// User-defined `$NAME$` defaults and dock order for custom templates.
    #[serde(default)]
    pub variables: Vec<super::customization::LiveTemplateVariable>,
    /// Reformat the expanded text with the document's code style.
    #[serde(default)]
    pub reformat: bool,
}

/// Runtime values substituted into `$NAME$` variables.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LiveTemplateVariables {
    pub selection: String,
    pub file_name: String,
    pub class_name: String,
    pub project_name: String,
}

/// A replaceable region produced by template expansion. Offsets are UTF-16
/// code units relative to the start of the expanded text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct TemplateTabstop {
    pub index: u32,
    pub start: usize,
    pub end: usize,
}

/// Rendered template text with ordered tabstops and the final caret offset.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExpandedTemplate {
    pub text: String,
    pub tabstops: Vec<TemplateTabstop>,
    /// Caret offset in UTF-16 code units when no tabstop is active.
    pub end: usize,
}

/// A postfix expansion replacing the receiver expression and `.abbr`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PostfixExpansion {
    pub range: TextRange,
    pub expanded: ExpandedTemplate,
}

/// A user-defined postfix template. `$EXPR$` is replaced by the receiver text.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PostfixTemplate {
    pub abbreviation: String,
    pub description: String,
    pub template: String,
    pub enabled: bool,
}

impl Default for PostfixTemplate {
    fn default() -> Self {
        Self {
            abbreviation: String::new(),
            description: String::new(),
            template: String::new(),
            enabled: true,
        }
    }
}

/// Positioned caret produced by a single-file editor transformation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EditorTransform {
    pub range: TextRange,
    pub new_text: String,
    pub caret: Option<TextPosition>,
}
