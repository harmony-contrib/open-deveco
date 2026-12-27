//! Host-owned `lsp.read` semantic bridge. Executes ONLY against built-in
//! language servers and offline analyzers; never re-enters Wasm plugins.
use std::cell::Cell;
use std::fs;
use std::io::Read;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

use open_deveco_core::plugin::host::{
    LspHoverResult, LspPoint, LspReadBridge, LspSpan, LspSymbolEntry, LspTargetLocation,
};
use open_deveco_core::{
    CompletionKind, HoverInfo, LanguageId, LocationLink, OutlineSymbol, TextPosition, TextRange,
};

use crate::LspManager;
use crate::oxc_engine;
use crate::registry::Adapter;

const MAX_DISK_READ: usize = 2 * 1024 * 1024;

thread_local! {
    static IN_BRIDGE: Cell<bool> = const { Cell::new(false) };
}

struct BridgeGuard;

impl BridgeGuard {
    fn enter() -> Result<Self, String> {
        IN_BRIDGE.with(|flag| {
            if flag.get() {
                return Err("Reentrant lsp.read bridge query rejected".into());
            }
            flag.set(true);
            Ok(Self)
        })
    }
}

impl Drop for BridgeGuard {
    fn drop(&mut self) {
        IN_BRIDGE.with(|flag| flag.set(false));
    }
}

pub struct LspManagerReadBridge {
    manager: Arc<LspManager>,
}

impl LspManager {
    /// Expose a workspace-scoped, non-reentrant `lsp.read` semantic bridge for plugins.
    pub fn as_lsp_read_bridge(self: &Arc<Self>) -> Arc<dyn LspReadBridge> {
        Arc::new(LspManagerReadBridge {
            manager: Arc::clone(self),
        })
    }
}

fn to_point(pos: TextPosition) -> LspPoint {
    LspPoint {
        line: pos.line,
        character: pos.column,
    }
}

fn from_point(pt: LspPoint) -> TextPosition {
    TextPosition {
        line: pt.line,
        column: pt.character,
    }
}

fn to_span(range: TextRange) -> LspSpan {
    LspSpan {
        start: to_point(range.start),
        end: to_point(range.end),
    }
}

fn resolve_workspace_file(workspace: &Path, rel_path: &str) -> Result<PathBuf, String> {
    if rel_path.is_empty()
        || rel_path.len() > 1024
        || rel_path.starts_with('/')
        || rel_path.contains(['\\', ':', '\0'])
        || rel_path.chars().any(char::is_control)
    {
        return Err("Invalid workspace-relative path".into());
    }
    let rel = Path::new(rel_path);
    if !rel.is_relative() {
        return Err("Path must be workspace-relative".into());
    }
    let canonical_root = workspace
        .canonicalize()
        .map_err(|e| format!("Invalid workspace root: {e}"))?;
    let mut current = workspace.to_path_buf();
    for component in rel.components() {
        let Component::Normal(segment) = component else {
            return Err("Path traversal outside workspace is rejected".into());
        };
        current.push(segment);
        if let Ok(meta) = fs::symlink_metadata(&current)
            && meta.file_type().is_symlink()
        {
            return Err("Symlink traversal is rejected".into());
        }
    }
    if current.exists() {
        let canonical = current
            .canonicalize()
            .map_err(|e| format!("Cannot resolve path: {e}"))?;
        if !canonical.starts_with(&canonical_root) {
            return Err("Target file escapes active workspace".into());
        }
    }
    Ok(current)
}

fn relative_location(workspace: &Path, link: &LocationLink) -> Option<LspTargetLocation> {
    let canonical_root = workspace.canonicalize().ok()?;
    let rel = link
        .file
        .strip_prefix(workspace)
        .ok()
        .map(Path::to_path_buf)
        .or_else(|| {
            link.file
                .canonicalize()
                .ok()
                .and_then(|p| p.strip_prefix(&canonical_root).ok().map(Path::to_path_buf))
        })?;
    let mut parts = Vec::new();
    for comp in rel.components() {
        let Component::Normal(s) = comp else {
            return None;
        };
        parts.push(s.to_string_lossy().into_owned());
    }
    Some(LspTargetLocation {
        path: parts.join("/"),
        range: to_span(link.range),
    })
}

fn read_source(manager: &LspManager, full_path: &Path) -> Result<String, String> {
    if let Some(content) = manager
        .docs
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .get(full_path)
        .map(|doc| doc.content.clone())
    {
        return Ok(content);
    }
    let file = fs::File::open(full_path).map_err(|e| format!("{}: {e}", full_path.display()))?;
    let mut bytes = Vec::new();
    file.take((MAX_DISK_READ + 1) as u64)
        .read_to_end(&mut bytes)
        .map_err(|e| format!("{}: {e}", full_path.display()))?;
    if bytes.len() > MAX_DISK_READ {
        return Err("Target file exceeds 2 MiB bridge limit".into());
    }
    String::from_utf8(bytes).map_err(|_| "Target file is not valid UTF-8".into())
}

fn builtin_adapter(kind: LanguageId) -> Option<Adapter> {
    match kind {
        LanguageId::ArkTs | LanguageId::TypeScript => Some(Adapter::Arkts),
        LanguageId::Cpp => Some(Adapter::Clangd),
        LanguageId::Rust => Some(Adapter::Rust),
        LanguageId::Cangjie => Some(Adapter::Cangjie),
        _ => None,
    }
}

fn decode_symbols_tree(
    outline: Vec<OutlineSymbol>,
    selection: Vec<open_deveco_core::StructureSymbol>,
) -> Vec<LspSymbolEntry> {
    let mut stack: Vec<(usize, LspSymbolEntry)> = Vec::new();
    let mut roots: Vec<LspSymbolEntry> = Vec::new();
    let flush = |top: (usize, LspSymbolEntry),
                 stack: &mut Vec<(usize, LspSymbolEntry)>,
                 roots: &mut Vec<LspSymbolEntry>| {
        if let Some((_, parent)) = stack.last_mut() {
            parent.children.push(top.1);
        } else {
            roots.push(top.1);
        }
    };
    for (idx, sym) in outline.into_iter().enumerate() {
        while stack.last().is_some_and(|(d, _)| *d >= sym.depth) {
            let popped = stack.pop().expect("nonempty");
            flush(popped, &mut stack, &mut roots);
        }
        let matching = selection.get(idx);
        let start_line = sym
            .start_line
            .map(|l| l.saturating_sub(1))
            .unwrap_or_else(|| sym.line.saturating_sub(1));
        let end_line = sym
            .end_line
            .map(|l| l.saturating_sub(1))
            .unwrap_or(start_line);
        let range = matching.map(|s| to_span(s.range)).unwrap_or(LspSpan {
            start: LspPoint {
                line: start_line,
                character: 0,
            },
            end: LspPoint {
                line: end_line,
                character: 0,
            },
        });
        let selection_range = matching
            .map(|s| LspSpan {
                start: to_point(s.selection),
                end: to_point(s.selection),
            })
            .unwrap_or(range);
        let detail = matching.map(|s| s.detail.clone()).filter(|d| !d.is_empty());
        stack.push((
            sym.depth,
            LspSymbolEntry {
                name: sym.name,
                detail,
                kind: sym.kind,
                range,
                selection_range,
                children: Vec::new(),
            },
        ));
    }
    while let Some(popped) = stack.pop() {
        flush(popped, &mut stack, &mut roots);
    }
    roots
}

fn outline_kind_label(kind: CompletionKind) -> &'static str {
    match kind {
        CompletionKind::Class => "class",
        CompletionKind::Struct => "struct",
        CompletionKind::Interface => "interface",
        CompletionKind::Method => "method",
        CompletionKind::Function => "function",
        CompletionKind::Property => "property",
        CompletionKind::Variable => "variable",
        CompletionKind::Keyword => "keyword",
        CompletionKind::Snippet => "snippet",
        CompletionKind::Text => "symbol",
    }
}

impl LspReadBridge for LspManagerReadBridge {
    fn definition(
        &self,
        _plugin_id: &str,
        workspace: &Path,
        rel_path: &str,
        position: LspPoint,
    ) -> Result<Vec<LspTargetLocation>, String> {
        let _guard = BridgeGuard::enter()?;
        let full_path = resolve_workspace_file(workspace, rel_path)?;
        let content = read_source(&self.manager, &full_path)?;
        let kind = LanguageId::builtin(&full_path)
            .ok_or_else(|| "Unsupported built-in language for lsp.read".to_owned())?;
        let pos = from_point(position);

        let mut results = Vec::new();
        for link in self.manager.native_links(&full_path, &content, pos, None) {
            if let Some(rel) = relative_location(workspace, &link) {
                results.push(rel);
            }
        }
        if results.is_empty()
            && let Some(adapter) = builtin_adapter(kind)
            && let Some(client) = self.manager.client(adapter, Some((&full_path, kind)))
            && let Ok(Some(link)) = client.goto_definition(&full_path, pos)
            && let Some(rel) = relative_location(workspace, &link)
        {
            results.push(rel);
        }
        if results.is_empty() && matches!(kind, LanguageId::ArkTs | LanguageId::TypeScript) {
            let docs = self.manager.open_docs_snapshot();
            let index = self.manager.offline(&docs, Some((&full_path, &content)));
            if let Some(link) = oxc_engine::goto_indexed(
                &full_path,
                &content,
                pos,
                &docs,
                &self.manager.resource_candidates(&full_path, &content, pos),
                &index,
            ) && let Some(rel) = relative_location(workspace, &link)
            {
                results.push(rel);
            }
        }
        Ok(results)
    }

    fn references(
        &self,
        _plugin_id: &str,
        workspace: &Path,
        rel_path: &str,
        position: LspPoint,
        include_declaration: bool,
    ) -> Result<Vec<LspTargetLocation>, String> {
        let _guard = BridgeGuard::enter()?;
        let full_path = resolve_workspace_file(workspace, rel_path)?;
        let content = read_source(&self.manager, &full_path)?;
        let kind = LanguageId::builtin(&full_path)
            .ok_or_else(|| "Unsupported built-in language for lsp.read".to_owned())?;
        let pos = from_point(position);

        let mut links =
            self.manager
                .native_links(&full_path, &content, pos, Some(include_declaration));
        if let Some(adapter) = builtin_adapter(kind)
            && let Some(client) = self.manager.client(adapter, Some((&full_path, kind)))
            && let Ok(found) = client.references(&full_path, pos, include_declaration)
        {
            links.extend(found);
        }
        if links.is_empty() && matches!(kind, LanguageId::ArkTs | LanguageId::TypeScript) {
            let docs = self.manager.open_docs_snapshot();
            let index = self.manager.offline(&docs, Some((&full_path, &content)));
            links.extend(oxc_engine::references_in_workspace(
                &full_path,
                &content,
                pos,
                include_declaration,
                &docs,
                &index,
            ));
        }
        let mut out = Vec::new();
        for link in links {
            if let Some(rel) = relative_location(workspace, &link)
                && !out
                    .iter()
                    .any(|e: &LspTargetLocation| e.path == rel.path && e.range == rel.range)
            {
                out.push(rel);
            }
        }
        Ok(out)
    }

    fn hover(
        &self,
        _plugin_id: &str,
        workspace: &Path,
        rel_path: &str,
        position: LspPoint,
    ) -> Result<Option<LspHoverResult>, String> {
        let _guard = BridgeGuard::enter()?;
        let full_path = resolve_workspace_file(workspace, rel_path)?;
        let content = read_source(&self.manager, &full_path)?;
        let kind = LanguageId::builtin(&full_path)
            .ok_or_else(|| "Unsupported built-in language for lsp.read".to_owned())?;
        let pos = from_point(position);

        let mut info: Option<HoverInfo> = None;
        if let Some(adapter) = builtin_adapter(kind)
            && let Some(client) = self.manager.client(adapter, Some((&full_path, kind)))
            && let Ok(found) = client.hover(&full_path, pos)
        {
            info = found;
        }
        if info.is_none() && matches!(kind, LanguageId::ArkTs | LanguageId::TypeScript) {
            let docs = self.manager.open_docs_snapshot();
            let index = self.manager.offline(&docs, Some((&full_path, &content)));
            info = oxc_engine::hover_indexed(
                &full_path,
                &content,
                pos,
                &docs,
                &self.manager.resource_candidates(&full_path, &content, pos),
                &index,
            );
        }
        Ok(info.map(|h| LspHoverResult {
            contents: h.contents,
            range: h.range.map(to_span),
        }))
    }

    fn document_symbols(
        &self,
        _plugin_id: &str,
        workspace: &Path,
        rel_path: &str,
    ) -> Result<Vec<LspSymbolEntry>, String> {
        let _guard = BridgeGuard::enter()?;
        let full_path = resolve_workspace_file(workspace, rel_path)?;
        let content = read_source(&self.manager, &full_path)?;
        let kind = LanguageId::builtin(&full_path)
            .ok_or_else(|| "Unsupported built-in language for lsp.read".to_owned())?;

        if let Some(adapter) = builtin_adapter(kind)
            && let Some(client) = self.manager.client(adapter, Some((&full_path, kind)))
            && let Ok(raw) = client.document_symbols(&full_path)
            && let Ok(symbols) = crate::plugin::symbols::Symbols::decode(&full_path, &content, &raw)
        {
            let structure = if crate::selection::native::supports(&full_path) {
                crate::selection::structure::symbols(&full_path, &content).unwrap_or_default()
            } else {
                Vec::new()
            };
            return Ok(decode_symbols_tree(symbols.outline, structure));
        }

        if crate::selection::native::supports(&full_path) {
            let structure = crate::selection::structure::symbols(&full_path, &content)
                .map_err(|e| e.to_string())?;
            let outline = structure.iter().map(|s| s.symbol.clone()).collect();
            return Ok(decode_symbols_tree(outline, structure));
        }

        if matches!(kind, LanguageId::ArkTs | LanguageId::TypeScript) {
            let docs = self.manager.open_docs_snapshot();
            let index = self.manager.offline(&docs, Some((&full_path, &content)));
            let items = oxc_engine::workspace_symbols_local("", &[(full_path.clone(), content)])
                .into_iter()
                .chain(
                    index
                        .symbols("")
                        .into_iter()
                        .filter(|s| s.file == full_path),
                )
                .collect::<Vec<_>>();
            return Ok(items
                .into_iter()
                .map(|item| LspSymbolEntry {
                    name: item.name,
                    detail: item.container,
                    kind: outline_kind_label(item.kind).into(),
                    range: to_span(item.range),
                    selection_range: to_span(item.range),
                    children: Vec::new(),
                })
                .collect());
        }

        Ok(Vec::new())
    }
}
