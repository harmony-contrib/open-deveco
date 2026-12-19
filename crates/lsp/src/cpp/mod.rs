//! Native navigation and edits. Only workspace files supplied by the host
//! may be opened, including paths returned by clangd or a compilation DB.
mod includes;
mod members;

use crate::{
    LspManager,
    jsonrpc::{path_to_uri, uri_to_path},
    registry::Adapter,
};
use open_deveco_core::{
    CoreError, CoreResult, LanguageId, TextPosition, WorkspaceEdit,
    cpp::{CppLanguage, Document, Generate, IncludeHierarchyNode, Record},
};
use serde_json::json;
use std::{
    path::{Path, PathBuf},
    time::Duration,
};

fn invalid(message: &str) -> CoreError {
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
}

#[cfg(test)]
mod tests;
