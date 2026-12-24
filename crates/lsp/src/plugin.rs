//! Language adapter. A plugin either handles a method in Wasm, or opts
//! into a language server whose executable is chosen by the host.
mod assets;
mod events;
mod index;
mod symbols;
#[cfg(test)]
mod tests;
mod workspace;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, RwLock};

use open_deveco_core::plugin::{Catalog, Language, PluginService, Request};
use open_deveco_core::{
    CompletionItem, CompletionKind, CoreError, CoreResult, Diagnostic, FoldingRange, HoverInfo,
    InlayHint, LanguageId, SignatureHelp, TextPosition, TextRange,
};
use serde_json::{Value, json};

use crate::jsonrpc::{self, LspClient};
use crate::manager::LspManager;

// Wasm providers see one opaque document URI. Never turn their URIs into host filenames.
const DOCUMENT_URI: &str = "open-deveco:current";

#[derive(Default)]
pub(super) struct PluginLanguages {
    pub(crate) service: Option<Arc<dyn PluginService>>,
    servers: RwLock<BTreeMap<String, Arc<Server>>>,
    syntax: Option<Arc<dyn open_deveco_core::SyntaxService>>,
    disk: RwLock<index::FileIndex>,
    assets: RwLock<BTreeMap<String, Arc<assets::Assets>>>,
}

struct Server {
    plugin_id: String,
    program: PathBuf,
    args: Vec<String>,
    connection: Mutex<Connection>,
}

#[derive(Default)]
struct Connection {
    // Initialize on the requesting worker, outside the document lock. A
    // concurrent close or plugin unload must never wait on a subprocess.
    client: Arc<OnceLock<Result<Arc<LspClient>, String>>>,
    // Latest full text sent to this sidecar, so consecutive requests for
    // the same revision do not cause redundant didChange notifications.
    open: BTreeMap<PathBuf, (i64, String)>,
}

pub(crate) fn decode_outline(
    path: &Path,
    text: &str,
    data: &Value,
) -> CoreResult<Vec<open_deveco_core::OutlineSymbol>> {
    Ok(symbols::Symbols::decode(path, text, data)?.outline)
}

fn build_server(
    plugin_id: &str,
    language_id: &str,
    executable: PathBuf,
    args: Vec<String>,
) -> CoreResult<Arc<Server>> {
    if plugin_id.is_empty()
        || language_id.is_empty()
        || !executable.is_absolute()
        || !executable.is_file()
    {
        return Err(CoreError::InvalidInput(
            "language server requires plugin and language ids and an absolute path to an executable".into(),
        ));
    }
    let program = executable
        .canonicalize()
        .map_err(|e| CoreError::InvalidInput(e.to_string()))?;
    Ok(Arc::new(Server {
        plugin_id: plugin_id.to_owned(),
        program,
        args,
        connection: Mutex::default(),
    }))
}

impl LspManager {
    /// Use the same immutable catalog snapshots as the editor.
    pub fn with_plugins(service: Arc<dyn PluginService>) -> Self {
        Self {
            plugins: PluginLanguages {
                service: Some(service),
                ..Default::default()
            },
            ..Default::default()
        }
    }

    /// Structural queries can provide folds and symbols without a server.
    pub fn with_syntax(mut self, syntax: Arc<dyn open_deveco_core::SyntaxService>) -> Self {
        self.plugins.syntax = Some(syntax);
        self
    }

    /// Host-only opt-in. Executable and arguments never come from a plugin,
    /// workspace file or Wasm message. The plugin must also hold the server grant.
    pub fn register_language_server(
        &self,
        plugin_id: &str,
        language_id: &str,
        executable: PathBuf,
        args: Vec<String>,
    ) -> CoreResult<()> {
        let server = build_server(plugin_id, language_id, executable, args)?;
        self.plugins
            .servers
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .insert(language_id.to_owned(), server);
        self.update_routes();
        Ok(())
    }

    /// Atomically replace host-configured language servers when
    /// `language-servers.toml` changes. Removed or changed servers retire their
    /// existing sidecar processes without restarting the IDE.
    pub fn replace_language_servers(
        &self,
        servers: Vec<(String, String, PathBuf, Vec<String>)>,
    ) -> CoreResult<()> {
        let mut next = BTreeMap::new();
        for (plugin_id, language_id, executable, args) in servers {
            if next.contains_key(&language_id) {
                return Err(CoreError::InvalidInput(format!(
                    "Duplicate language server mapping for {language_id}"
                )));
            }
            let server = build_server(&plugin_id, &language_id, executable, args)?;
            next.insert(language_id, server);
        }
        let previous = {
            let mut current = self
                .plugins
                .servers
                .write()
                .unwrap_or_else(|e| e.into_inner());
            std::mem::replace(&mut *current, next)
        };
        for server in previous.values() {
            let connection =
                std::mem::take(&mut *server.connection.lock().unwrap_or_else(|e| e.into_inner()));
            if let Some(Ok(client)) = connection.client.get() {
                client.clone().retire();
            }
        }
        self.update_routes();
        Ok(())
    }

    /// Release processes after plugin lifecycle or workspace changes. Preserve
    /// the host's explicit mappings for later reactivation.
    pub fn refresh_plugins(&self) {
        self.release_plugin_connections();
        *self.registry.write().unwrap_or_else(|e| e.into_inner()) = None;
        self.update_routes();
    }

    pub(crate) fn release_plugin_connections(&self) {
        self.clear_disk_index();
        self.plugins
            .assets
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .clear();
        for doc in self
            .docs
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .values_mut()
        {
            doc.plugin_symbols = None;
        }
        for server in self
            .plugins
            .servers
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .values()
        {
            let old =
                std::mem::take(&mut *server.connection.lock().unwrap_or_else(|e| e.into_inner()));
            if let Some(Ok(client)) = old.client.get() {
                client.clone().retire();
            }
        }
    }

    #[cfg(test)]
    pub(super) fn plugin_document<'a>(
        &'a self,
        path: &'a Path,
        text: &'a str,
    ) -> CoreResult<Document<'a>> {
        let catalog = self
            .plugins
            .service
            .as_deref()
            .ok_or_else(inactive)?
            .catalog();
        let language = catalog.language_for_path(path).ok_or_else(inactive)?;
        let index = catalog
            .languages
            .iter()
            .position(|l| std::ptr::eq(l, language))
            .ok_or_else(inactive)?;
        self.provider_document(path, text, catalog, index)
    }

    pub(crate) fn provider_document<'a>(
        &'a self,
        path: &'a Path,
        text: &'a str,
        catalog: Arc<Catalog>,
        index: usize,
    ) -> CoreResult<Document<'a>> {
        let service = self.plugins.service.as_deref().ok_or_else(inactive)?;
        let language = catalog.languages.get(index).ok_or_else(inactive)?;
        let kind = LanguageId::from_path(path, &catalog);
        let (base, alias) = crate::registry::targets(path, kind, &catalog).ok_or_else(inactive)?;
        let target = if language.targets.is_empty() {
            if language.id != base {
                return Err(inactive());
            }
            base
        } else if language.targets.iter().any(|s| s == base) {
            base
        } else {
            alias
                .filter(|id| language.targets.iter().any(|s| s == id))
                .ok_or_else(inactive)?
        }
        .to_owned();
        let server = if language.server {
            self.plugins
                .servers
                .read()
                .unwrap_or_else(|e| e.into_inner())
                .get(&language.id)
                .filter(|server| server.plugin_id == language.plugin_id)
                .cloned()
        } else {
            None
        };
        Ok(Document {
            manager: self,
            service,
            catalog,
            index,
            target,
            server,
            path,
            text,
        })
    }
}

fn inactive() -> CoreError {
    CoreError::InvalidInput("plugin language is no longer active".into())
}

impl PluginLanguages {
    pub(super) fn resolve(&self, path: &Path) -> LanguageId {
        match &self.service {
            Some(service) => LanguageId::from_path(path, &service.catalog()),
            None => LanguageId::builtin(path).unwrap_or(LanguageId::PlainText),
        }
    }

    pub(super) fn close_document(&self, path: &Path) {
        for server in self
            .servers
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .values()
        {
            let mut connection = server.connection.lock().unwrap_or_else(|e| e.into_inner());
            if connection.open.remove(path).is_some()
                && let Some(Ok(client)) = connection.client.get()
                && let Err(err) = client.did_close(path)
            {
                log::warn!("Plugin LSP didClose failed: {err}");
            }
        }
    }
}

pub(super) struct Document<'a> {
    manager: &'a LspManager,
    service: &'a dyn PluginService,
    catalog: Arc<Catalog>,
    index: usize,
    target: String,
    server: Option<Arc<Server>>,
    path: &'a Path,
    text: &'a str,
}

impl Document<'_> {
    fn language(&self) -> CoreResult<&Language> {
        self.catalog.languages.get(self.index).ok_or_else(inactive)
    }

    fn check_generation(&self) -> CoreResult<()> {
        if self.service.catalog().generation != self.catalog.generation {
            return Err(inactive());
        }
        Ok(())
    }

    fn client(&self, server: &Server) -> CoreResult<Arc<LspClient>> {
        self.check_generation()?;
        let id = &self.language()?.id;
        let root = self
            .manager
            .workspace_root
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
            .ok_or_else(|| {
                CoreError::InvalidInput("language server requires a workspace".into())
            })?;
        let revision = self
            .manager
            .docs
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .get(self.path)
            .map(|doc| doc.version);
        let slot = server
            .connection
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .client
            .clone();
        let client = slot
            .get_or_init(|| {
                LspClient::start(id, &server.program, &server.args, &root)
                    .map(Arc::new)
                    .map_err(|err| err.to_string())
            })
            .as_ref()
            .map_err(|err| CoreError::ProcessFailed(err.clone()))?;
        self.check_generation()?;
        let docs = self.manager.docs.read().unwrap_or_else(|e| e.into_inner());
        if docs.get(self.path).map(|doc| doc.version) != revision
            || docs
                .get(self.path)
                .is_some_and(|doc| doc.content != self.text)
        {
            return Err(inactive());
        }
        let mut conn = server.connection.lock().unwrap_or_else(|e| e.into_inner());
        if !Arc::ptr_eq(&slot, &conn.client) {
            return Err(inactive());
        }
        if let Some((version, sent)) = conn.open.get_mut(self.path) {
            if sent.as_str() != self.text {
                client.change_from(self.path, *version + 1, sent, self.text)?;
                *version += 1;
                self.text.clone_into(sent);
            }
        } else {
            let kind = LanguageId::from_path(self.path, &self.catalog);
            let (_, wire_id) = self
                .catalog
                .language_targets(self.path, kind)
                .ok_or_else(inactive)?;
            client.did_open_as(self.path, wire_id, self.text)?;
            conn.open
                .insert(self.path.to_owned(), (1, self.text.to_owned()));
        }
        Ok(client.clone())
    }

    fn query<T: Default>(
        &self,
        kind: &str,
        pos: TextPosition,
        mut params: Value,
        decode: impl FnOnce(&Value) -> CoreResult<T>,
        native: impl FnOnce(&LspClient) -> CoreResult<T>,
    ) -> CoreResult<T> {
        self.check_generation()?;
        let language = self.language()?;
        let result = if language.providers.iter().any(|provider| provider == kind) {
            params["textDocument"]["uri"] = json!(DOCUMENT_URI);
            if !language.targets.is_empty() {
                params["languageId"] = json!(self.target);
            }
            params["position"] = json!({ "line": pos.line, "character": pos.column });
            let request = Request {
                generation: self.catalog.generation,
                kind: kind.into(),
                language: language.id.clone(),
                target: if params.get("workspaceDocuments").is_some()
                    || (kind == "documentSymbol" && language.index_workspace)
                {
                    String::new()
                } else {
                    self.path
                        .file_name()
                        .and_then(|name| name.to_str())
                        .unwrap_or_default()
                        .to_owned()
                },
                text: self.text.to_owned(),
                line: pos.line,
                column: pos.column,
                data: params,
                ..Default::default()
            };
            let response = self
                .service
                .invoke(request)
                .map_err(CoreError::ProcessFailed)?;
            if response.data.is_null() {
                T::default()
            } else {
                decode(&response.data)?
            }
        } else if let Some(server) = &self.server
            && (language.methods.is_empty() || language.methods.iter().any(|name| name == kind))
        {
            let client = self.client(server)?;
            native(&client)?
        } else {
            T::default()
        };
        self.check_generation()?;
        Ok(result)
    }

    /// These requests are native LSP extensions. Do not forward them as
    /// generic guest code actions or let a guest select a host command.
    pub(super) fn sidecar<T>(
        &self,
        method: &str,
        request: impl FnOnce(&LspClient) -> CoreResult<Option<T>>,
    ) -> CoreResult<Option<T>> {
        self.check_generation()?;
        let language = self.language()?;
        let Some(server) = &self.server else {
            return Ok(None);
        };
        if !language.methods.is_empty() && !language.methods.iter().any(|m| m == method) {
            return Ok(None);
        }
        let client = self.client(server)?;
        let result = request(&client)?;
        self.check_generation()?;
        Ok(result)
    }

    pub(super) fn format(&self) -> CoreResult<Option<String>> {
        let result: Option<String> = self.query(
            "format",
            TextPosition::default(),
            json!({}),
            |data| {
                data.as_str()
                    .map(|s| Some(s.to_owned()))
                    .ok_or_else(|| CoreError::InvalidInput("format must return a string".into()))
            },
            |client| client.format(self.path, self.text, self.language()?.tab_size),
        )?;
        Ok(result)
    }

    pub(super) fn diagnostics(&self) -> CoreResult<Vec<Diagnostic>> {
        self.query(
            "diagnostics",
            TextPosition::default(),
            json!({}),
            |data| {
                let mut entries = jsonrpc::parse_publish_diagnostics(&json!({
                    "uri": DOCUMENT_URI, "diagnostics": data,
                }))
                .ok_or_else(|| CoreError::InvalidInput("diagnostics must return an array".into()))?
                .1;
                for entry in &mut entries {
                    entry.file = self.path.to_owned();
                }
                Ok(entries)
            },
            |client| Ok(client.document_diagnostics(self.path).unwrap_or_default()),
        )
    }

    pub(super) fn complete(&self, pos: TextPosition) -> CoreResult<Vec<CompletionItem>> {
        let mut items = self.query(
            "completion",
            pos,
            json!({}),
            |data| Ok(jsonrpc::parse_completion_response(data)),
            |client| client.complete(self.path, pos),
        )?;
        let language = self.language()?;
        for (label, insert_text) in &language.snippets {
            items.push(CompletionItem {
                additional_text_edits: Vec::new(),
                resolve_id: None,
                label: label.clone(),
                kind: CompletionKind::Snippet,
                insert_text: Some(insert_text.clone()),
                detail: None,
                documentation: None,
                range: None,
                filter_text: None,
                sort_text: None,
            });
        }
        if !language.snippet_source.is_empty() {
            let assets = self
                .manager
                .plugins
                .assets(&language.id, self.catalog.generation);
            items.extend_from_slice(assets.snippets(language));
        }
        items.extend(language.keywords.iter().map(|word| CompletionItem {
            additional_text_edits: Vec::new(),
            resolve_id: None,
            label: word.clone(),
            kind: CompletionKind::Keyword,
            insert_text: None,
            detail: None,
            documentation: None,
            range: None,
            filter_text: None,
            sort_text: None,
        }));
        Ok(items)
    }

    pub(super) fn hover(&self, pos: TextPosition) -> CoreResult<Option<HoverInfo>> {
        self.query(
            "hover",
            pos,
            json!({}),
            |data| Ok(jsonrpc::parse_hover_response(data)),
            |client| client.hover(self.path, pos),
        )
    }

    pub(super) fn signature_help(&self, pos: TextPosition) -> CoreResult<Option<SignatureHelp>> {
        self.query(
            "signatureHelp",
            pos,
            json!({}),
            |data| Ok(jsonrpc::parse_signature_help_response(data)),
            |client| client.signature_help(self.path, pos),
        )
    }

    pub(super) fn inlay_hints(&self, range: TextRange) -> CoreResult<Vec<InlayHint>> {
        self.query(
            "inlayHint",
            range.start,
            json!({"range": jsonrpc::range_to_json(range)}),
            |data| Ok(jsonrpc::parse_inlay_hints_response(data)),
            |client| client.inlay_hints(self.path, range),
        )
    }

    pub(super) fn folding_ranges(&self) -> CoreResult<Vec<FoldingRange>> {
        let lang = self.language()?;
        if !lang.queries.folds.is_empty()
            && !lang.providers.iter().any(|kind| kind == "foldingRange")
            && let Some(syntax) = &self.manager.plugins.syntax
        {
            self.check_generation()?;
            let tree = syntax.structure(&format!("plugin:{}", lang.id), self.path, self.text)?;
            self.check_generation()?;
            return Ok(tree.folds);
        }
        self.query(
            "foldingRange",
            TextPosition::default(),
            json!({}),
            |data| Ok(jsonrpc::parse_folding_ranges_response(data)),
            |client| client.folding_ranges(self.path),
        )
    }
}
