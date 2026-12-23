//! C/C++ editor contracts. Workspace offsets use the LSP UTF-16 convention.
use crate::{
    CoreResult, LanguageBuildReport, LanguageBuildRequest, TextPosition, TextRange, WorkspaceEdit,
};
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileKind {
    Class,
    Source,
    Header,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CMakeTarget {
    pub manifest: PathBuf,
    pub name: String,
    /// One-based line of the add_library or target_sources declaration.
    pub line: usize,
}

#[derive(Clone, Debug)]
pub struct CppClassTemplate {
    pub directory: PathBuf,
    pub name: String,
    pub namespace: String,
    pub kind: FileKind,
    /// Extensions without a leading dot.
    pub source: String,
    pub header: String,
    pub header_only: bool,
    pub pragma_once: bool,
    pub targets: Vec<CMakeTarget>,
}

/// Filesystem changes stay in the NDK adapter. Manifest edits only affect
/// explicit targets selected by the user.
pub trait CppAssistant: Send + Sync {
    fn targets(&self, root: &Path, directory: &Path) -> CoreResult<Vec<CMakeTarget>>;
    /// Commit new files and return the applied edits, including CMake changes.
    fn create(&self, root: &Path, template: &CppClassTemplate) -> CoreResult<WorkspaceEdit>;
    fn insert_path(
        &self,
        manifest: &Path,
        source: &Path,
        at: TextPosition,
    ) -> CoreResult<WorkspaceEdit>;
    fn refresh(&self, job: &mut LanguageBuildRequest<'_>) -> CoreResult<LanguageBuildReport>;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Generate {
    Constructor,
    Getter,
    Setter,
    GetterSetter,
    /// Copy and move constructors and assignment operators.
    CopyMove,
    /// Generated through `CppLanguage::napi_binding` at the cursor.
    NapiBinding,
}

/// Editor-level C/C++ refactorings backed by tree-sitter and clangd.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RefactorKind {
    /// Move an out-of-line definition into the class in its header.
    DefineInline,
    /// Move an inline member function definition into the paired source file.
    DefineOutline,
    ExpandAuto,
    ExtractVariable,
    /// Inline a local variable or a single-return function at the cursor.
    Inline,
    ExtractDefine,
    SwapIfBranches,
    ConvertRawString,
    AddUsing,
    RemoveUsing,
}

/// Parsed `.clang-tidy` file discovered from the selected source upward.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct ClangTidyConfig {
    pub file: PathBuf,
    pub checks: Vec<String>,
    pub header_filter: Option<String>,
    pub warnings_as_errors: Option<String>,
    pub inherit_parent: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Field {
    pub name: String,
    pub ty: String,
    pub writable: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Record {
    pub name: String,
    pub fields: Vec<Field>,
}

#[derive(Clone, Copy, Debug)]
pub struct Document<'a> {
    pub path: &'a Path,
    pub text: &'a str,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IncludeHierarchyNode {
    pub path: PathBuf,
    /// Location of the directive in the including file (zero-based).
    pub line: u32,
    pub cycle: bool,
    pub children: Vec<Self>,
}

/// All expensive lookups run on a worker against the supplied workspace
/// inventory. String slices represent the current in-memory buffers.
pub trait CppLanguage: Send + Sync {
    fn counterpart(
        &self,
        root: &Path,
        path: &Path,
        files: &[PathBuf],
        buffers: &[Document<'_>],
    ) -> CoreResult<Option<PathBuf>>;
    fn include_hierarchy(
        &self,
        root: &Path,
        path: &Path,
        files: &[PathBuf],
        buffers: &[Document<'_>],
        incoming: bool,
    ) -> CoreResult<IncludeHierarchyNode>;
    fn record(&self, header: Document<'_>, at: TextPosition) -> CoreResult<Record>;
    fn generate(
        &self,
        header: Document<'_>,
        source: Option<Document<'_>>,
        at: TextPosition,
        kind: Generate,
        fields: &[String],
    ) -> CoreResult<WorkspaceEdit>;
    /// Apply one refactoring at `range` to the supplied in-memory snapshots.
    #[allow(clippy::too_many_arguments)]
    fn refactor(
        &self,
        root: &Path,
        path: &Path,
        files: &[PathBuf],
        buffers: &[Document<'_>],
        range: TextRange,
        kind: RefactorKind,
        name: &str,
    ) -> CoreResult<WorkspaceEdit>;
    /// Generate Node-API glue and a matching TypeScript declaration for the
    /// function under `at`. The workspace inventory supplies the module root.
    fn napi_binding(
        &self,
        root: &Path,
        path: &Path,
        files: &[PathBuf],
        buffers: &[Document<'_>],
        at: TextPosition,
    ) -> CoreResult<WorkspaceEdit>;
    /// Clang-Tidy availability for the editor and inspection panels.
    fn clang_tidy_config(&self, _root: &Path, _path: &Path) -> CoreResult<Option<ClangTidyConfig>> {
        Ok(None)
    }
}
