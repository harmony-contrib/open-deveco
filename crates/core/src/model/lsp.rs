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
    /// 0-based 精确范围（LSP 诊断或本地规则可提供时用于完整波浪线与悬浮提示）。
    pub range: Option<TextRange>,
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
    pub range: Option<TextRange>,
    pub filter_text: Option<String>,
    pub sort_text: Option<String>,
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

/// 单处文本替换（LSP `TextEdit` 语义，0-based 行列）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextEdit {
    pub range: TextRange,
    pub new_text: String,
}

/// 单个文件的编辑集合。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileEdit {
    pub file: PathBuf,
    pub edits: Vec<TextEdit>,
}

/// 跨文件工作区编辑（符号重命名 / Code Action 的编辑结果）。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WorkspaceEdit {
    pub file_edits: Vec<FileEdit>,
}

impl WorkspaceEdit {
    pub fn is_empty(&self) -> bool {
        self.file_edits.iter().all(|f| f.edits.is_empty())
    }
}

/// 代码动作（Quick Fix / 重构 / 自动导入等）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CodeAction {
    pub title: String,
    pub kind: Option<String>,
    pub edit: Option<WorkspaceEdit>,
    pub is_preferred: bool,
}

/// 函数签名的单个参数说明。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParameterInfo {
    pub label: String,
    pub documentation: Option<String>,
}

/// 单个函数签名描述。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SignatureInfo {
    pub label: String,
    pub documentation: Option<String>,
    pub parameters: Vec<ParameterInfo>,
}

/// 函数参数签名帮助 DTO（`textDocument/signatureHelp`）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SignatureHelp {
    pub signatures: Vec<SignatureInfo>,
    pub active_signature: u32,
    pub active_parameter: u32,
}

/// 内联提示（推断类型 / 参数名，`textDocument/inlayHint`）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InlayHint {
    pub position: TextPosition,
    pub label: String,
    pub kind: Option<String>,
}

/// 代码折叠范围（0-based 行号，`textDocument/foldingRange`）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FoldingRange {
    pub start_line: u32,
    pub end_line: u32,
    pub kind: Option<String>,
}

/// 工作区符号（`workspace/symbol`）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkspaceSymbol {
    pub name: String,
    pub kind: CompletionKind,
    pub container: Option<String>,
    pub file: PathBuf,
    pub range: TextRange,
}
