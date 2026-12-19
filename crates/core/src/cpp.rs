//! C/C++ editor contracts. Workspace offsets use the LSP UTF-16 convention.
use crate::{CoreResult, LanguageBuildReport, LanguageBuildRequest, TextPosition, WorkspaceEdit};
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
}
