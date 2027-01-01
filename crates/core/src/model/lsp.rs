use std::path::{Path, PathBuf};

use crate::plugin::Catalog;

/// 支持的语言类型标识。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub enum LanguageId {
    ArkTs,
    TypeScript,
    Hml,
    Css,
    Json5,
    Cpp,
    Cangjie,
    Rust,
    Idl,
    Taihe,
    CMake,
    /// The exact id belongs to the current plugin catalog, not a stale document snapshot.
    Plugin,
    PlainText,
}

impl LanguageId {
    /// Shared by project scanning, editor and LSP. An extension cannot shadow a built-in.
    pub fn builtin(path: &Path) -> Option<Self> {
        if path.file_name()?.eq_ignore_ascii_case("CMakeLists.txt") {
            return Some(Self::CMake);
        }
        match path.extension()?.to_str()?.to_ascii_lowercase().as_str() {
            "hml" => Some(Self::Hml),
            "css" => Some(Self::Css),
            "ets" => Some(Self::ArkTs),
            "ts" | "mts" | "cts" | "tsx" | "js" | "jsx" | "mjs" | "cjs" => Some(Self::TypeScript),
            "json5" | "json" | "jsonc" => Some(Self::Json5),
            "c" | "cc" | "cpp" | "cxx" | "h" | "hh" | "hpp" | "hxx" | "inl" => Some(Self::Cpp),
            "cj" => Some(Self::Cangjie),
            "rs" => Some(Self::Rust),
            "idl" => Some(Self::Idl),
            "taihe" => Some(Self::Taihe),
            "cmake" => Some(Self::CMake),
            _ => None,
        }
    }

    pub fn from_path(path: &Path, catalog: &Catalog) -> Self {
        Self::builtin(path).unwrap_or_else(|| {
            if catalog.language_for_path(path).is_some() {
                Self::Plugin
            } else {
                Self::PlainText
            }
        })
    }

    /// Parse a portable file-type association language name or legacy alias.
    pub fn from_setting_name(name: &str) -> Option<Self> {
        match name.trim().to_ascii_lowercase().as_str() {
            "arkts" => Some(Self::ArkTs),
            "typescript" | "ts" | "javascript" | "js" => Some(Self::TypeScript),
            "json5" | "json" => Some(Self::Json5),
            "cpp" | "c++" | "c_cpp" => Some(Self::Cpp),
            "rust" => Some(Self::Rust),
            "cangjie" | "cj" => Some(Self::Cangjie),
            "css" => Some(Self::Css),
            "xml" | "hml" => Some(Self::Hml),
            "cmake" => Some(Self::CMake),
            "idl" => Some(Self::Idl),
            "taihe" => Some(Self::Taihe),
            "plaintext" | "plain" | "text" => Some(Self::PlainText),
            _ => None,
        }
    }

    /// Canonical portable name used to compare and persist association targets.
    pub fn setting_name(self) -> &'static str {
        match self {
            Self::ArkTs => "arkts",
            Self::TypeScript => "typescript",
            Self::Hml => "hml",
            Self::Css => "css",
            Self::Json5 => "json5",
            Self::Cpp => "cpp",
            Self::Cangjie => "cangjie",
            Self::Rust => "rust",
            Self::Idl => "idl",
            Self::Taihe => "taihe",
            Self::CMake => "cmake",
            Self::Plugin => "",
            Self::PlainText => "plaintext",
        }
    }
}

/// UTF-8 byte span emitted by a host grammar or a guest parser.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PluginHighlight {
    pub range: std::ops::Range<usize>,
    pub scope: String,
}

/// A saved Git worktree snapshot, with zero-based, half-open changed line ranges.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LintChange {
    pub relative_path: PathBuf,
    pub source: String,
    pub lines: Vec<std::ops::Range<u32>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LintFormat {
    Sarif,
    Checkstyle,
    Html,
    Junit,
}

/// A rule severity override that only applies to project-relative file globs.
/// Entries come from the `overrides` array in `code-linter.json5` and keep
/// declaration order: the first matching scope that overrides a rule wins.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct LintRuleScope {
    pub files: Vec<String>,
    pub enabled: bool,
    pub severity: DiagnosticSeverity,
}

impl Default for LintRuleScope {
    fn default() -> Self {
        Self {
            files: Vec::new(),
            enabled: true,
            severity: DiagnosticSeverity::Warning,
        }
    }
}

/// Configurable rule entry exposed from `code-linter.json5` for graphical Inspections settings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LintRuleInfo {
    pub code: String,
    pub group: String,
    pub enabled: bool,
    pub severity: DiagnosticSeverity,
    pub default_enabled: bool,
    pub default_severity: DiagnosticSeverity,
    /// File-scope overrides declared in `overrides`, in declaration order.
    pub scopes: Vec<LintRuleScope>,
}

/// A noncompliant or compliant code sample from the rule reference.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LintRuleExample {
    pub compliant: bool,
    pub code: String,
}

/// Documentation shown beside a Code Linter finding. Text comes from the
/// rule catalog so the UI does not embed rule-specific protocol details.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LintRuleDocumentation {
    pub code: String,
    pub title: String,
    pub group: String,
    pub default_severity: DiagnosticSeverity,
    pub description: String,
    /// Concrete remediation guidance or a short rationale.
    pub guidance: String,
    /// Snippet for `code-linter.json5` that overrides this rule.
    pub configuration: String,
    /// Alternate spellings accepted in diagnostics and configuration.
    pub aliases: Vec<String>,
    pub documentation_url: Option<String>,
    pub examples: Vec<LintRuleExample>,
    /// True when the analyzer can offer an automatic or quick fix.
    pub fixable: bool,
}

impl LintRuleDocumentation {
    pub fn matches_code(&self, code: &str) -> bool {
        let canonical = code
            .strip_prefix("eslint(")
            .and_then(|id| id.strip_suffix(')'))
            .unwrap_or(code);
        self.code == canonical || self.aliases.iter().any(|alias| alias == canonical)
    }
}

/// 诊断严重级别。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum DiagnosticSeverity {
    Error,
    #[default]
    Warning,
    Information,
    Hint,
}

/// 跨模块传递的代码诊断 DTO。
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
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
#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize,
)]
pub struct TextPosition {
    pub line: u32,
    pub column: u32,
}

/// 编辑器文本范围（0-based）。
#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize,
)]
pub struct TextRange {
    pub start: TextPosition,
    pub end: TextPosition,
}

/// A named syntax node in one document snapshot, with a zero-based,
/// half-open UTF-16 extent. Its start is the navigation target.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BreadcrumbSymbol {
    pub name: String,
    pub range: TextRange,
}

/// A declaration in source order. The half-open range spans the entire
/// declaration, including decorators. Selection points at its identifier.
/// Both use zero-based UTF-16 coordinates, unlike the one-based outline line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StructureSymbol {
    pub symbol: super::OutlineSymbol,
    /// Parameter list or type annotation, separate from the copyable identifier.
    pub detail: String,
    pub range: TextRange,
    pub selection: TextPosition,
}

/// Uses LSP UTF-16 document positions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub struct DocumentHighlight {
    pub range: TextRange,
    pub kind: HighlightKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub enum HighlightKind {
    Text,
    Read,
    Write,
}

/// The host navigates known lens actions and never executes a server-supplied command.
#[derive(Debug, Clone, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub enum LensAction {
    References(usize),
    Implementations(usize),
    Information(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub struct CodeLens {
    /// The original symbol location for lookups and navigation.
    pub range: TextRange,
    /// Zero-based line for rendering above decorators. Defaults to the symbol line.
    pub display_line: Option<u32>,
    pub action: LensAction,
    /// Exact same-document locations for local counts. A remote lens can
    /// defer navigation to the corresponding language server request.
    pub targets: Option<Vec<TextRange>>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct LinkedEditingRanges {
    pub ranges: Vec<TextRange>,
    pub word_pattern: Option<String>,
}

/// Project overrides, independent of global editor preferences.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct SaveActions {
    pub reformat: bool,
    pub changed_lines_only: bool,
    pub optimize_imports: bool,
    pub cleanup: bool,
}

/// 代码补全条目类型。
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, Default, serde::Serialize, serde::Deserialize,
)]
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
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct CompletionItem {
    pub label: String,
    pub kind: CompletionKind,
    pub detail: Option<String>,
    pub documentation: Option<String>,
    pub insert_text: Option<String>,
    pub range: Option<TextRange>,
    pub filter_text: Option<String>,
    pub sort_text: Option<String>,
    /// UTF-16 edits against the same snapshot as the main replacement.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub additional_text_edits: Vec<TextEdit>,
    /// Opaque, session-local lookup key. Server data never crosses a plugin
    /// boundary or survives serialization and cannot be supplied by a guest.
    #[serde(skip)]
    pub resolve_id: Option<u64>,
}

/// One non-overlapping semantic span decoded with the server's legend.
/// The half-open range is measured in UTF-16, as for TextEdit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SemanticToken {
    pub range: TextRange,
    pub token_type: String,
    pub modifiers: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WatchedFileKind {
    Created,
    Changed,
    Deleted,
}

/// A filesystem event, distinct from a revision of an unsaved document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WatchedFileChange {
    pub path: PathBuf,
    pub kind: WatchedFileKind,
}

/// 跳转到定义位置链接 DTO。
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct LocationLink {
    pub file: PathBuf,
    pub range: TextRange,
}

/// 悬浮提示信息 DTO。
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct HoverInfo {
    pub contents: String,
    pub range: Option<TextRange>,
}

/// 结构化 ArkTSDoc 元数据标签，用于悬浮提示与 Quick Documentation 徽章排版。
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct DocMetadata {
    pub since: String,
    pub syscap: String,
    pub permission: String,
    pub atomicservice: bool,
    pub form: bool,
    pub crossplatform: bool,
    /// 为空表示未标记 `@deprecated`；否则保存标签后的原因或版本说明。
    pub deprecated: String,
}

impl DocMetadata {
    pub fn is_empty(&self) -> bool {
        self.since.is_empty()
            && self.syscap.is_empty()
            && self.permission.is_empty()
            && !self.atomicservice
            && !self.form
            && !self.crossplatform
            && self.deprecated.is_empty()
    }
}

/// 文档内部可点击跳转的符号引用。
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct DocLink {
    pub label: String,
    /// 目标符号名或以 `symbol:` 开头的内部文档目标。
    pub target: String,
}

/// 结构化文档视图 DTO（Quick Documentation 与 Documentation 工具窗共用）。
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct DocumentationInfo {
    /// 供纯文本或回退视图使用的 Markdown 内容。
    pub contents: String,
    /// 符号名称。
    pub title: String,
    /// 声明签名。
    pub signature: String,
    /// 文档摘要（Markdown）。
    pub summary: String,
    pub metadata: DocMetadata,
    pub parameters: Vec<ParameterInfo>,
    pub example: String,
    /// 当前文件中的触发范围。
    pub range: Option<TextRange>,
    /// 声明位置，供 Open Definition / Edit Source 跳转。
    pub location: Option<LocationLink>,
    pub links: Vec<DocLink>,
}

impl DocumentationInfo {
    /// 将普通 Hover 内容包装为文档视图，保留未提供结构化元数据的后端兼容性。
    pub fn from_hover(info: HoverInfo) -> Self {
        let title = info
            .contents
            .lines()
            .map(str::trim)
            .find(|line| !line.is_empty() && !line.starts_with("```") && !line.starts_with('@'))
            .unwrap_or_default()
            .trim_matches('`')
            .to_string();
        let mut metadata = DocMetadata::default();
        for raw in info.contents.lines() {
            let line = raw.trim().trim_start_matches(['*', '-']).trim();
            if let Some(value) = line.strip_prefix("@since")
                && metadata.since.is_empty()
            {
                metadata.since = value.trim().to_owned();
            } else if let Some(value) = line.strip_prefix("@syscap") {
                metadata.syscap = value.trim().to_owned();
            } else if let Some(value) = line.strip_prefix("@permission") {
                metadata.permission = value.trim().to_owned();
            } else if line.starts_with("@atomicservice") {
                metadata.atomicservice = true;
            } else if line.starts_with("@form") {
                metadata.form = true;
            } else if line.starts_with("@crossplatform") {
                metadata.crossplatform = true;
            } else if let Some(value) = line.strip_prefix("@deprecated") {
                let value = value.trim();
                metadata.deprecated = if value.is_empty() {
                    "deprecated".into()
                } else {
                    value.to_owned()
                };
            }
        }
        let mut links = Vec::new();
        let mut rest = info.contents.as_str();
        while let Some(at) = rest.find("](symbol:") {
            let target_start = at + "](symbol:".len();
            let Some(end) = rest[target_start..].find(')') else {
                break;
            };
            let target = rest[target_start..target_start + end].to_owned();
            let label = rest[..at]
                .rfind('[')
                .map(|start| rest[start + 1..at].to_owned())
                .filter(|label| !label.is_empty())
                .unwrap_or_else(|| target.clone());
            if !target.is_empty() && !links.iter().any(|link: &DocLink| link.target == target) {
                links.push(DocLink { label, target });
            }
            rest = &rest[target_start + end + 1..];
        }
        Self {
            contents: info.contents,
            title,
            metadata,
            links,
            range: info.range,
            ..Default::default()
        }
    }

    pub fn is_empty(&self) -> bool {
        self.contents.trim().is_empty()
            && self.signature.trim().is_empty()
            && self.summary.trim().is_empty()
            && self.metadata.is_empty()
    }

    /// Convert an SDK API reference entry into the shared documentation view.
    pub fn from_api(entry: &crate::source::ApiEntry) -> Self {
        let parameters = entry
            .parameters
            .iter()
            .map(|(name, detail)| ParameterInfo {
                label: name.clone(),
                documentation: (!detail.is_empty()).then(|| detail.clone()),
            })
            .collect();
        let mut contents = String::new();
        if !entry.signature.is_empty() {
            contents.push_str(&format!("```arkts\n{}\n```\n", entry.signature));
        }
        if !entry.summary.is_empty() {
            contents.push('\n');
            contents.push_str(&entry.summary);
            contents.push('\n');
        }
        if !entry.example.is_empty() {
            contents.push_str(&format!("\n```arkts\n{}\n```\n", entry.example));
        }
        Self {
            contents,
            title: entry.site.label.clone(),
            signature: entry.signature.clone(),
            summary: entry.summary.clone(),
            metadata: DocMetadata {
                since: entry.since.clone(),
                syscap: entry.syscap.clone(),
                permission: entry.permission.clone(),
                atomicservice: entry.atomicservice,
                form: entry.form,
                crossplatform: entry.crossplatform,
                deprecated: entry.deprecated.clone(),
            },
            parameters,
            example: entry.example.clone(),
            range: None,
            location: Some(entry.site.location.clone()),
            links: Vec::new(),
        }
    }
}

/// Quick Definition 展示的只读源码预览。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuickDefinition {
    pub file: PathBuf,
    /// 声明标识符位置（0-based，供 Open in Editor / Edit Source 跳转）。
    pub range: TextRange,
    pub label: String,
    pub language: String,
    /// 只读源码片段。
    pub source: String,
    /// `source` 在原文件中的起始行（1-based）。
    pub line: u32,
    pub kind: Option<CompletionKind>,
}

/// 表达式 Type Info DTO。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TypeInfo {
    pub expression: String,
    pub type_name: String,
    pub signature: Option<String>,
    pub documentation: Option<String>,
    pub range: Option<TextRange>,
}

/// 单处文本替换（LSP `TextEdit` 语义，0-based 行列）。
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct TextEdit {
    pub range: TextRange,
    pub new_text: String,
}

impl TextRange {
    /// Convert sorted, disjoint LSP ranges to UTF-8 byte spans in a single
    /// pass, rejecting out-of-document positions and split surrogate pairs.
    pub fn byte_ranges(
        content: &str,
        ranges: impl IntoIterator<Item = Self>,
    ) -> crate::CoreResult<Vec<std::ops::Range<usize>>> {
        let mut offset = 0;
        let mut pos = TextPosition::default();
        let mut advance = |target: TextPosition| -> crate::CoreResult<usize> {
            while pos != target {
                if (pos.line, pos.column) > (target.line, target.column) {
                    return Err(crate::CoreError::InvalidInput(
                        "overlapping or invalid UTF-16 ranges".into(),
                    ));
                }
                let remaining = &content[offset..];
                let Some(ch) = remaining.chars().next() else {
                    return Err(crate::CoreError::InvalidInput(
                        "range endpoint is outside the document".into(),
                    ));
                };
                offset += ch.len_utf8();
                if ch == '\n' || ch == '\r' && remaining.as_bytes().get(1) == Some(&b'\n') {
                    if ch == '\r' {
                        offset += 1;
                    }
                    pos.line += 1;
                    pos.column = 0;
                } else {
                    pos.column += ch.len_utf16() as u32;
                }
            }
            Ok(offset)
        };
        ranges
            .into_iter()
            .map(|range| Ok(advance(range.start)?..advance(range.end)?))
            .collect()
    }
}

impl TextEdit {
    /// Apply non-overlapping editor/LSP edits measured in UTF-16 code units.
    /// Offsets are against the same immutable snapshot, including for adjacent
    /// edits. Validate both endpoints instead of splitting a surrogate pair.
    pub fn apply_all(content: &str, edits: &[Self]) -> crate::CoreResult<String> {
        let mut sorted: Vec<_> = edits.iter().collect();
        sorted.sort_by_key(|edit| (edit.range.start.line, edit.range.start.column));
        let ranges = TextRange::byte_ranges(content, sorted.iter().map(|edit| edit.range))?;
        let mut result = String::with_capacity(content.len());
        let mut previous = 0;
        for (edit, range) in sorted.into_iter().zip(ranges) {
            result.push_str(&content[previous..range.start]);
            result.push_str(&edit.new_text);
            previous = range.end;
        }
        result.push_str(&content[previous..]);
        Ok(result)
    }
}

/// 单个文件的编辑集合。
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct FileEdit {
    pub file: PathBuf,
    pub edits: Vec<TextEdit>,
}

/// Host-owned preconditions for edits from a plugin. Document keys are
/// never sent to Wasm. Each entry stores the exact revision and text read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkspaceEditSnapshot {
    pub root: Option<PathBuf>,
    pub generation: u64,
    /// Inventory revision for requests that include unopened files.
    pub inventory_revision: Option<i64>,
    /// Positive revisions identify open buffers. Negative revisions identify disk snapshots.
    pub documents: std::collections::BTreeMap<PathBuf, (i64, String)>,
}

/// 跨文件工作区编辑（符号重命名 / Code Action 的编辑结果）。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WorkspaceEdit {
    pub file_edits: Vec<FileEdit>,
    pub snapshot: Option<std::sync::Arc<WorkspaceEditSnapshot>>,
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
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ParameterInfo {
    pub label: String,
    pub documentation: Option<String>,
}

/// 单个函数签名描述。
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct SignatureInfo {
    pub label: String,
    pub documentation: Option<String>,
    pub parameters: Vec<ParameterInfo>,
}

/// 函数参数签名帮助 DTO（`textDocument/signatureHelp`）。
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct SignatureHelp {
    pub signatures: Vec<SignatureInfo>,
    pub active_signature: u32,
    pub active_parameter: u32,
}

/// 内联提示（推断类型 / 参数名，`textDocument/inlayHint`）。
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct InlayHint {
    pub position: TextPosition,
    pub label: String,
    pub kind: Option<String>,
}

/// 代码折叠范围（0-based 行号，`textDocument/foldingRange`）。
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct FoldingRange {
    pub start_line: u32,
    pub end_line: u32,
    pub kind: Option<String>,
}

/// 工作区符号（`workspace/symbol`）。
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct WorkspaceSymbol {
    pub name: String,
    pub kind: CompletionKind,
    pub container: Option<String>,
    pub file: PathBuf,
    pub range: TextRange,
}

/// Compare an installed SDK's API metadata across two platform levels.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApiMigrationRequest {
    pub product_name: String,
    pub root: PathBuf,
    pub modules: Vec<super::ModuleInfo>,
    pub from_api: u32,
    pub to_api: u32,
    pub memory_mb: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SysCapDiagnostic {
    pub module: String,
    pub symbol: String,
    pub diagnostic: Diagnostic,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ApiMigrationReport {
    pub files: usize,
    pub findings: Vec<SysCapDiagnostic>,
    /// Reviewable code changes with before/after file previews.
    pub changes: Vec<crate::migration::MigrationChange>,
}

/// A reversible, single-buffer native binding suggestion. Positions use UTF-16.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BindingEdit {
    pub file: PathBuf,
    pub before: String,
    pub after: String,
    pub cursor: TextPosition,
}
