use std::path::PathBuf;

/// 支持的语言类型标识。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LanguageId {
    ArkTs,
    TypeScript,
    Json5,
    Cpp,
    Cangjie,
    Rust,
}

/// 诊断严重级别。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiagnosticSeverity {
    Error,
    Warning,
    Information,
    Hint,
}

/// 跨模块传递的代码诊断 DTO。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Diagnostic {
    pub file: PathBuf,
    pub line: u32,
    pub column: u32,
    pub severity: DiagnosticSeverity,
    pub code: Option<String>,
    pub message: String,
}

/// 编辑器文本位置（0-based 行/列）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct TextPosition {
    pub line: u32,
    pub column: u32,
}

/// 编辑器文本范围（0-based）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct TextRange {
    pub start: TextPosition,
    pub end: TextPosition,
}

/// 代码补全条目类型。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum CompletionKind {
    Keyword,
    Function,
    Method,
    Class,
    Struct,
    Interface,
    Property,
    Variable,
    Snippet,
    #[default]
    Text,
}

/// 跨模块传递的代码补全建议 DTO。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompletionItem {
    pub label: String,
    pub kind: CompletionKind,
    pub detail: Option<String>,
    pub documentation: Option<String>,
    pub insert_text: Option<String>,
}

/// 跳转到定义位置链接 DTO。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocationLink {
    pub file: PathBuf,
    pub range: TextRange,
}

/// 悬浮提示信息 DTO。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HoverInfo {
    pub contents: String,
    pub range: Option<TextRange>,
}
