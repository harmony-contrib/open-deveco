//! DocumentSymbol → structure view and a searchable index of open documents.
use std::path::Path;

use open_deveco_core::{
    CodeLabel, CoreError, CoreResult, OutlineSymbol, PluginLspSymbol, TextPosition, TextRange,
    WorkspaceSymbol,
};
use serde_json::{Value, json};

use super::{
    Document, DocumentBackend, LspManager, apply_outline_code_labels,
    completion_kind_to_plugin_symbol, jsonrpc,
};

const MAX_SYMBOLS: usize = 4096;
const MAX_DEPTH: usize = 32;

pub(crate) type LabeledOutlineSymbols = Vec<(OutlineSymbol, Option<CodeLabel>)>;

pub(crate) struct LabeledDocumentSymbols {
    pub(crate) outline: LabeledOutlineSymbols,
    pub(crate) index: Vec<WorkspaceSymbol>,
}

impl Document<'_> {
    pub(crate) fn read_symbols(&self) -> CoreResult<Symbols> {
        if let DocumentBackend::LanguageExtension { .. } = &self.backend {
            let lang = self.language()?;
            if !lang.queries.outline.is_empty()
                && !lang.providers.iter().any(|kind| kind == "documentSymbol")
                && let Some(syntax) = &self.manager.plugins.syntax
            {
                self.check_generation()?;
                let tree =
                    syntax.structure(&format!("plugin:{}", lang.id), self.path, self.text)?;
                self.check_generation()?;
                return Ok(Symbols {
                    outline: tree.outline,
                    index: tree.symbols,
                });
            }
        }
        self.query(
            "documentSymbol",
            TextPosition::default(),
            json!({}),
            |data| Symbols::decode(self.path, self.text, data),
            |client| Symbols::decode(self.path, self.text, &client.document_symbols(self.path)?),
        )
    }

    pub(crate) fn read_symbols_with_labels(&self) -> CoreResult<LabeledDocumentSymbols> {
        let symbols = self.read_symbols()?;
        let outline = match &self.backend {
            DocumentBackend::PluginServer { server, .. } => {
                apply_outline_code_labels(&server.spec, server.provider.as_ref(), symbols.outline)
            }
            DocumentBackend::LanguageExtension { .. } => {
                symbols.outline.into_iter().map(|s| (s, None)).collect()
            }
        };
        Ok(LabeledDocumentSymbols {
            outline,
            index: symbols.index,
        })
    }
}

impl LspManager {
    /// Keep externally supplied URIs inside this server's document grant.
    /// Only an explicit workspaceSymbol subscription may launch a new process
    /// for search alone. Implicit support is probed on live connections.
    pub(crate) fn server_symbols(
        &self,
        registry: &crate::registry::Registry,
        index: usize,
        query: &str,
    ) -> CoreResult<Vec<WorkspaceSymbol>> {
        use crate::registry::{Method, Source};
        let catalog = &registry.catalog;
        let language = &catalog.languages[index];
        let matches = |path: &Path| {
            let kind = open_deveco_core::LanguageId::from_path(path, catalog);
            registry
                .chain(path, kind, Method::WorkspaceSymbol)
                .iter()
                .any(|b| b.source == Source::Extension(index))
        };
        let document = {
            let docs = self.docs.read().unwrap_or_else(|e| e.into_inner());
            docs.iter()
                .find(|(path, _)| matches(path))
                .map(|(path, doc)| (path.clone(), doc.content.clone()))
        };
        let Some((path, content)) = document else {
            return Ok(vec![]);
        };
        let doc = self.provider_document(&path, &content, catalog.clone(), index)?;
        let Some(server) = doc.extension_server() else {
            return Ok(vec![]);
        };
        let client = if language.methods.is_empty() {
            let conn = server.connection.lock().unwrap_or_else(|e| e.into_inner());
            let Some(Ok(client)) = conn.client.get() else {
                return Ok(vec![]);
            };
            if !client.supports_workspace_symbols {
                return Ok(vec![]);
            }
            client.clone()
        } else {
            doc.client(server)?
        };
        doc.check_generation()?;
        let mut items = client.workspace_symbols(query)?;
        doc.check_generation()?;
        let docs = self.docs.read().unwrap_or_else(|e| e.into_inner());
        let disk = self.plugins.disk.read().unwrap_or_else(|e| e.into_inner());
        items.truncate(MAX_SYMBOLS);
        items.retain(|item| {
            (docs.contains_key(&item.file)
                || language.index_workspace
                    && disk.generation == catalog.generation
                    && disk.files.contains(&item.file))
                && matches(&item.file)
        });
        Ok(items)
    }

    pub(crate) fn plugin_server_workspace_symbols(
        &self,
        registry: &crate::registry::Registry,
        spec_idx: usize,
        query: &str,
    ) -> CoreResult<Vec<(WorkspaceSymbol, Option<CodeLabel>)>> {
        let Some(spec) = registry.servers.get(spec_idx) else {
            return Ok(Vec::new());
        };
        let Some(root) = self.workspace_root_snapshot() else {
            return Ok(Vec::new());
        };
        let key = super::DynamicServerKey {
            plugin_id: spec.plugin_id.clone(),
            server_name: spec.server_name.clone(),
            workspace_root: root.clone(),
        };
        let server = self
            .plugins
            .dynamic_servers
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .get(&key)
            .filter(|srv| srv.generation == registry.catalog.generation)
            .cloned();
        let Some(server) = server else {
            return Ok(Vec::new());
        };
        let client = server.ensure_client()?;
        if !client.supports_workspace_symbols {
            return Ok(Vec::new());
        }
        let mut items = client.workspace_symbols(query)?;
        items.truncate(MAX_SYMBOLS);
        let docs = self.docs.read().unwrap_or_else(|e| e.into_inner());
        let canonical_root = root.canonicalize().ok();
        items.retain(|item| {
            docs.contains_key(&item.file)
                || item.file.starts_with(&root)
                || canonical_root
                    .as_ref()
                    .is_some_and(|c| item.file.canonicalize().is_ok_and(|p| p.starts_with(c)))
        });
        if items.is_empty() {
            return Ok(Vec::new());
        }
        let descriptors: Vec<PluginLspSymbol> = items
            .iter()
            .map(|sym| PluginLspSymbol {
                kind: completion_kind_to_plugin_symbol(sym.kind),
                name: sym.name.clone(),
                container_name: sym.container.clone(),
            })
            .collect();
        let mut labels = match server.provider.labels_for_symbols(
            &spec.plugin_id,
            &spec.server_name,
            &descriptors,
        ) {
            Ok(labels) => labels,
            Err(err) => {
                log::debug!(
                    "labels_for_symbols (workspace) failed for {}/{}: {err}",
                    spec.plugin_id,
                    spec.server_name
                );
                return Ok(items.into_iter().map(|s| (s, None)).collect());
            }
        };
        if labels.len() < items.len() {
            labels.resize(items.len(), None);
        }
        Ok(items
            .into_iter()
            .zip(labels)
            .map(|(sym, opt)| (sym, opt.filter(|l| !l.text().is_empty())))
            .collect())
    }

    /// Symbol search never has to invoke or wait for Wasm providers.
    pub(crate) fn indexed_plugin_symbols(&self, query: &str) -> Vec<WorkspaceSymbol> {
        let Some(service) = &self.plugins.service else {
            return Vec::new();
        };
        let generation = service.catalog().generation;
        let query = query.trim().to_lowercase();
        let docs = self.docs.read().unwrap_or_else(|e| e.into_inner());
        let mut indexed: Vec<_> = docs
            .iter()
            .filter_map(|(path, doc)| {
                let (revision, symbols) = doc.plugin_symbols.as_ref()?;
                (*revision == generation).then_some((path, symbols))
            })
            .collect();
        let disk = self.plugins.disk.read().unwrap_or_else(|e| e.into_inner());
        if disk.generation == generation && disk.ready {
            indexed.extend(
                disk.entries
                    .iter()
                    .filter(|(path, _)| !docs.contains_key(*path))
                    .map(|(path, entry)| (path, &entry.symbols)),
            );
        }
        indexed.sort_unstable_by_key(|(path, _)| *path);
        indexed
            .into_iter()
            .flat_map(|(_, symbols)| symbols)
            .filter(|item| query.is_empty() || item.name.to_lowercase().contains(&query))
            .take(MAX_SYMBOLS)
            .cloned()
            .collect()
    }
}

#[derive(Default)]
pub(crate) struct Symbols {
    pub(crate) outline: Vec<OutlineSymbol>,
    pub(crate) index: Vec<WorkspaceSymbol>,
}

fn invalid() -> CoreError {
    CoreError::InvalidInput("invalid document symbol".into())
}

fn label(value: &str) -> CoreResult<&str> {
    if value.trim().is_empty() || value.len() > 512 || value.chars().any(char::is_control) {
        return Err(invalid());
    }
    Ok(value)
}

impl Symbols {
    pub(super) fn decode(path: &Path, text: &str, data: &Value) -> CoreResult<Self> {
        let mut symbols = Self::default();
        if data.is_null() {
            return Ok(symbols);
        }
        symbols.append(path, data, 0, None)?;
        // Validate UTF-16 in one pass. Parent and child ranges may overlap,
        // so validate sorted endpoints, not the ranges as disjoint spans.
        let mut points: Vec<_> = symbols
            .index
            .iter()
            .flat_map(|s| [s.range.start, s.range.end])
            .collect();
        points.sort_unstable_by_key(|p| (p.line, p.column));
        TextRange::byte_ranges(
            text,
            points.into_iter().map(|p| TextRange { start: p, end: p }),
        )?;
        Ok(symbols)
    }

    fn append(
        &mut self,
        path: &Path,
        data: &Value,
        depth: usize,
        parent: Option<&str>,
    ) -> CoreResult<()> {
        const KINDS: &[&str] = &[
            "file",
            "module",
            "namespace",
            "package",
            "class",
            "method",
            "property",
            "field",
            "constructor",
            "enum",
            "interface",
            "function",
            "variable",
            "constant",
            "string",
            "number",
            "boolean",
            "array",
            "object",
            "key",
            "null",
            "enumMember",
            "struct",
            "event",
            "operator",
            "typeParameter",
        ];
        for item in data.as_array().ok_or_else(invalid)? {
            if depth >= MAX_DEPTH || self.index.len() >= MAX_SYMBOLS {
                return Err(invalid());
            }
            let name = label(item["name"].as_str().ok_or_else(invalid)?)?;
            let kind = item["kind"]
                .as_u64()
                .filter(|n| (1..=26).contains(n))
                .ok_or_else(invalid)?;
            // Accept both hierarchical DocumentSymbol and flat SymbolInformation,
            // always binding the result to the local document, never a guest URI.
            let value = item
                .get("selectionRange")
                .or_else(|| item.get("range"))
                .unwrap_or(&item["location"]["range"]);
            let range = jsonrpc::parse_range_value(value).ok_or_else(invalid)?;
            if (range.start.line, range.start.column) > (range.end.line, range.end.column) {
                return Err(invalid());
            }
            let (full_range, range_exact) = if let Some(raw_full) = item.get("range") {
                let full = jsonrpc::parse_range_value(raw_full).ok_or_else(invalid)?;
                if (full.start.line, full.start.column) > (full.end.line, full.end.column) {
                    return Err(invalid());
                }
                (full, true)
            } else {
                // Flat SymbolInformation location ranges often span only the identifier.
                // Treat single-line flat ranges as heuristic rather than full body bounds.
                (range, range.end.line > range.start.line)
            };
            let (start_line, end_line) = if range_exact {
                let start = full_range.start.line.checked_add(1).ok_or_else(invalid)?;
                let end =
                    if full_range.end.column == 0 && full_range.end.line > full_range.start.line {
                        full_range.end.line
                    } else {
                        full_range.end.line.checked_add(1).ok_or_else(invalid)?
                    };
                (Some(start), Some(end))
            } else {
                (None, None)
            };
            self.outline.push(OutlineSymbol {
                name: name.into(),
                kind: KINDS[kind as usize - 1].into(),
                line: range.start.line.checked_add(1).ok_or_else(invalid)?,
                depth,
                start_line,
                end_line,
                range_exact,
            });
            let container = parent
                .or_else(|| item["containerName"].as_str())
                .filter(|s| !s.is_empty())
                .map(label)
                .transpose()?;
            self.index.push(WorkspaceSymbol {
                name: name.into(),
                kind: jsonrpc::completion_kind_from_symbol_kind(kind),
                container: container.map(str::to_owned),
                file: path.to_owned(),
                range,
            });
            if !item["children"].is_null() {
                self.append(path, &item["children"], depth + 1, Some(name))?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flat_symbols_are_document_local_and_out_of_bounds_are_rejected() {
        let path = Path::new("file.demo");
        let mut data = json!([{
            "name": "name", "kind": 12,
            "location": { "uri":"file:///other", "range": {
                "start": { "line": 0, "character": 2 }, "end": { "line": 0, "character": 6 }
            }}
        }]);
        let symbols = Symbols::decode(path, "🌍name", &data).unwrap();
        assert_eq!(symbols.index[0].file, path);
        assert!(Symbols::decode(path, "🌍", &data).is_err());
        data[0]["location"]["range"]["start"]["character"] = json!(1);
        assert!(Symbols::decode(path, "🌍name", &data).is_err());
    }

    #[test]
    fn document_symbols_record_full_range_while_single_line_flat_symbols_fall_back() {
        let path = Path::new("Sample.ets");
        let doc_data = json!([{
            "name": "Widget",
            "kind": 5,
            "range": {
                "start": { "line": 0, "character": 0 },
                "end": { "line": 8, "character": 1 }
            },
            "selectionRange": {
                "start": { "line": 2, "character": 7 },
                "end": { "line": 2, "character": 13 }
            }
        }]);
        let doc_syms =
            Symbols::decode(path, "a\nb\nstruct Widget {\n\n\n\n\n\n}", &doc_data).unwrap();
        assert_eq!(doc_syms.outline[0].line, 3);
        assert_eq!(doc_syms.outline[0].start_line, Some(1));
        assert_eq!(doc_syms.outline[0].end_line, Some(9));
        assert!(doc_syms.outline[0].range_exact);

        let flat_data = json!([{
            "name": "shortFn",
            "kind": 12,
            "location": {
                "uri": "file:///other",
                "range": {
                    "start": { "line": 0, "character": 9 },
                    "end": { "line": 0, "character": 16 }
                }
            }
        }]);
        let flat_syms =
            Symbols::decode(path, "function shortFn() {\n  return 1;\n}", &flat_data).unwrap();
        assert_eq!(flat_syms.outline[0].line, 1);
        assert_eq!(flat_syms.outline[0].start_line, None);
        assert_eq!(flat_syms.outline[0].end_line, None);
        assert!(!flat_syms.outline[0].range_exact);
    }
}
