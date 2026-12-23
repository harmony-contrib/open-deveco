//! Native navigation and edits. Only workspace files supplied by the host
//! may be opened, including paths returned by clangd or a compilation DB.
pub(crate) mod gutter;
mod includes;
mod members;
mod napi;
mod refactor;
mod tidy;

use crate::{
    LspManager,
    jsonrpc::{path_to_uri, uri_to_path},
    registry::Adapter,
};
use open_deveco_core::{
    CoreError, CoreResult, LanguageId, TextPosition, TextRange, WorkspaceEdit,
    cpp::{CppLanguage, Document, Generate, IncludeHierarchyNode, Record, RefactorKind},
};
use serde_json::json;
use std::{
    path::{Path, PathBuf},
    time::Duration,
};

/// Prefer the owning HarmonyOS module over nested add_subdirectory lists.
/// Standalone CMake trees use the outermost project inside the workspace.
pub(crate) fn server_root(workspace: &Path, document: &Path) -> PathBuf {
    let mut cmake = None;
    for dir in document
        .ancestors()
        .skip(1)
        .take_while(|p| p.starts_with(workspace))
    {
        if dir != workspace && dir.join("build-profile.json5").is_file() {
            return dir.to_owned();
        }
        if dir.join("CMakeLists.txt").is_file() {
            cmake = Some(dir);
        }
    }
    cmake.unwrap_or(workspace).to_owned()
}

pub(crate) fn compilation_dir<'a>(root: &Path, files: &'a [PathBuf]) -> Option<&'a Path> {
    let files = files
        .iter()
        .filter(|p| p.ends_with("compile_commands.json") && p.starts_with(root));
    // A database in another module must never become the fallback. Prefer
    // native builds over host-only tests even if the tests ran more recently.
    files
        .filter(|p| {
            !p.ancestors()
                .skip(1)
                .take_while(|dir| *dir != root)
                .any(|dir| dir.join("build-profile.json5").is_file())
        })
        .max_by_key(|p| {
            (
                !p.ends_with("ohos-cpp/host/compile_commands.json"),
                p.metadata().and_then(|m| m.modified()).ok(),
                p.as_path(),
            )
        })
        .and_then(|p| p.parent())
}

fn invalid(message: impl Into<String>) -> CoreError {
    CoreError::InvalidInput(message.into())
}

fn parser() -> CoreResult<tree_sitter::Parser> {
    let mut parser = tree_sitter::Parser::new();
    parser
        .set_language(&tree_sitter_cpp::LANGUAGE.into())
        .map_err(|e| CoreError::Internal(e.to_string()))?;
    Ok(parser)
}

fn header(path: &Path) -> bool {
    path.extension().and_then(|e| e.to_str()).is_some_and(|e| {
        matches!(
            e.to_ascii_lowercase().as_str(),
            "h" | "hh" | "hpp" | "hxx" | "inl"
        )
    })
}

impl CppLanguage for LspManager {
    fn counterpart(
        &self,
        root: &Path,
        path: &Path,
        files: &[PathBuf],
        buffers: &[Document<'_>],
    ) -> CoreResult<Option<PathBuf>> {
        let inventory = includes::inventory(root, files, path)?;
        if let Some(client) = self.client(Adapter::Clangd, Some((path, LanguageId::Cpp)))
            && let Ok(response) = client.request(
                "textDocument/switchSourceHeader",
                json!({"uri":path_to_uri(path)}),
                Duration::from_secs(2),
            )
            && let Some(uri) = response.as_str().filter(|uri| uri.starts_with("file://"))
        {
            let result = uri_to_path(uri);
            if inventory.contains(&result) && header(&result) != header(path) {
                return Ok(Some(result));
            }
        }
        let nearby: Vec<_> = inventory
            .iter()
            .filter(|file| file.file_stem() == path.file_stem() && header(file) != header(path))
            .collect();
        if let Some(sibling) = nearby.iter().find(|file| file.parent() == path.parent()) {
            return Ok(Some((*sibling).clone()));
        }
        let graph = includes::index(self, root, &inventory, buffers, path, header(path))?;
        let edges = graph.get(path).map(Vec::as_slice).unwrap_or_default();
        let mut direct = edges
            .iter()
            .map(|(p, _)| p)
            .filter(|p| header(p) != header(path));
        if let Some(name) = direct.clone().find(|p| p.file_stem() == path.file_stem()) {
            return Ok(Some(name.clone()));
        }
        if nearby.len() == 1 {
            return Ok(Some(nearby[0].clone()));
        }
        let first = direct.next();
        Ok(first.filter(|_| direct.next().is_none()).cloned())
    }

    fn include_hierarchy(
        &self,
        root: &Path,
        path: &Path,
        files: &[PathBuf],
        buffers: &[Document<'_>],
        incoming: bool,
    ) -> CoreResult<IncludeHierarchyNode> {
        let inventory = includes::inventory(root, files, path)?;
        let edges = includes::index(self, root, &inventory, buffers, path, incoming)?;
        includes::tree(path, &edges)
    }

    fn record(&self, header: Document<'_>, at: TextPosition) -> CoreResult<Record> {
        members::record(header.text, at).map(|item| item.record)
    }

    fn generate(
        &self,
        header: Document<'_>,
        source: Option<Document<'_>>,
        at: TextPosition,
        kind: Generate,
        fields: &[String],
    ) -> CoreResult<WorkspaceEdit> {
        members::generate(header, source, at, kind, fields)
    }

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
    ) -> CoreResult<WorkspaceEdit> {
        refactor::apply(self, root, path, files, buffers, range, kind, name)
    }

    fn napi_binding(
        &self,
        root: &Path,
        path: &Path,
        files: &[PathBuf],
        buffers: &[Document<'_>],
        at: TextPosition,
    ) -> CoreResult<WorkspaceEdit> {
        napi::generate(self, root, path, files, buffers, at)
    }

    fn clang_tidy_config(
        &self,
        root: &Path,
        path: &Path,
    ) -> CoreResult<Option<open_deveco_core::cpp::ClangTidyConfig>> {
        let Some(tool) = self.toolchains.get(&LanguageId::Cpp) else {
            return Ok(None);
        };
        tool.clang_tidy_config(root, path)
    }
}

pub(crate) use tidy::{cached as cached_tidy, fixes as tidy_fixes, workspace as workspace_tidy};

#[cfg(test)]
mod tests;
