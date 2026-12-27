//! A request-scoped mapping from opaque guest URIs to open editor buffers.
//! Plugins cannot create a file binding by returning a filesystem path.
mod refactor;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use open_deveco_core::{
    CodeAction, CoreError, CoreResult, FileEdit, LanguageId, LocationLink, LspService, TextEdit,
    TextPosition, TextRange, WorkspaceEdit, WorkspaceEditSnapshot,
};
use serde_json::{Value, json};

use super::{DOCUMENT_URI, Document, DocumentBackend, LspManager, index, jsonrpc};

const MAX_DOCUMENTS: usize = 64;
const MAX_BYTES: usize = 1024 * 1024;

fn invalid() -> CoreError {
    CoreError::InvalidInput("invalid or stale plugin document set".into())
}

fn code_action_kind_allowed(kind: Option<&str>, allowed: &[String]) -> bool {
    let Some(kind) = kind else {
        return allowed.iter().any(|pattern| pattern.is_empty());
    };
    allowed.iter().any(|pattern| {
        !pattern.is_empty()
            && kind
                .strip_prefix(pattern.as_str())
                .is_some_and(|rest| rest.is_empty() || rest.starts_with('.'))
    })
}

impl LspManager {
    // A reopen of the same path and text must not resurrect an old edit.
    pub(crate) fn next_document_revision(&self) -> i64 {
        self.document_clock
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed)
            + 1
    }

    pub(crate) fn validate_plugin_snapshot(
        &self,
        snapshot: &WorkspaceEditSnapshot,
    ) -> CoreResult<()> {
        let generation = self
            .plugins
            .service
            .as_ref()
            .ok_or_else(invalid)?
            .catalog()
            .generation;
        let root = self
            .workspace_root
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        if generation != snapshot.generation || root != snapshot.root {
            return Err(invalid());
        }
        let (inventory_revision, files) = {
            let disk = self.plugins.disk.read().unwrap_or_else(|e| e.into_inner());
            (disk.revision, disk.files.clone())
        };
        if snapshot
            .inventory_revision
            .is_some_and(|revision| revision != inventory_revision)
        {
            return Err(invalid());
        }
        if let Some(root) = root {
            let canonical = root.canonicalize().map_err(|_| invalid())?;
            for (path, (version, text)) in &snapshot.documents {
                if *version < 0
                    && (snapshot.inventory_revision != version.checked_neg()
                        || !files.contains(path)
                        || index::read(&root, path)?.as_ref() != Some(text))
                {
                    return Err(invalid());
                }
                if !path.starts_with(&root)
                    || !path.canonicalize().is_ok_and(|p| p.starts_with(&canonical))
                {
                    return Err(invalid());
                }
            }
        }
        let docs = self.docs.read().unwrap_or_else(|e| e.into_inner());
        for (path, (version, text)) in &snapshot.documents {
            if *version < 0 {
                if snapshot.root.is_none() || docs.contains_key(path) {
                    return Err(invalid());
                }
                continue;
            }
            let doc = docs.get(path).ok_or_else(invalid)?;
            if doc.version != *version || doc.content != *text {
                return Err(invalid());
            }
        }
        Ok(())
    }

    pub fn resolve_code_action(
        &self,
        path: &Path,
        content: &str,
        action: &CodeAction,
    ) -> CoreResult<Option<CodeAction>> {
        if action.edit.is_some() {
            return Ok(Some(action.clone()));
        }
        let Some(service) = self.plugins.service.as_ref() else {
            return Ok(None);
        };
        let doc_version = self.document_revision(path, content).ok_or_else(invalid)?;
        let (generation, lang_index, raw, uris, snapshot) = {
            let cache = self
                .plugins
                .pending_actions
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            let Some(found) = cache.get(path, &action.title, action.kind.as_deref()) else {
                return Ok(None);
            };
            if found.version != doc_version {
                return Err(invalid());
            }
            (
                found.generation,
                found.lang_index,
                found.raw.clone(),
                found.uris.clone(),
                found.snapshot.clone(),
            )
        };
        let catalog = service.catalog();
        if catalog.generation != generation {
            return Err(invalid());
        }
        self.validate_plugin_snapshot(&snapshot)?;
        let Some(lang) = catalog.languages.get(lang_index) else {
            return Err(invalid());
        };
        let response = service
            .invoke(open_deveco_core::plugin::Request {
                generation,
                kind: "codeActionResolve".into(),
                language: lang.id.clone(),
                target: path
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or_default()
                    .to_owned(),
                text: content.to_owned(),
                data: raw,
                ..Default::default()
            })
            .map_err(CoreError::ProcessFailed)?;
        self.validate_plugin_snapshot(&snapshot)?;
        if service.catalog().generation != generation {
            return Err(invalid());
        }
        if response.data.is_null() {
            return Ok(Some(action.clone()));
        }
        let scope = Scope {
            snapshot,
            uris,
            workspace: true,
        };
        let mut edit = if response.data.get("edit").is_some_and(|e| !e.is_null()) {
            scope.guest_edit(&response.data["edit"])?
        } else {
            None
        };
        if let Some(edit) = &mut edit {
            scope.bind_edit(edit)?;
        }
        Ok(Some(CodeAction {
            title: response.data["title"]
                .as_str()
                .unwrap_or(&action.title)
                .to_owned(),
            kind: response.data["kind"]
                .as_str()
                .map(str::to_owned)
                .or_else(|| action.kind.clone()),
            is_preferred: response.data["isPreferred"]
                .as_bool()
                .unwrap_or(action.is_preferred),
            edit,
        }))
    }

    pub fn execute_code_action(
        &self,
        path: &Path,
        content: &str,
        action: &CodeAction,
    ) -> CoreResult<Option<WorkspaceEdit>> {
        if let Some(edit) = &action.edit {
            self.validate_workspace_edit(edit)?;
            return Ok(Some(edit.clone()));
        }
        let Some(service) = self.plugins.service.as_ref() else {
            return Ok(None);
        };
        let doc_version = self.document_revision(path, content).ok_or_else(invalid)?;
        let (generation, lang_index, raw, uris, snapshot) = {
            let cache = self
                .plugins
                .pending_actions
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            let Some(found) = cache.get(path, &action.title, action.kind.as_deref()) else {
                return Ok(None);
            };
            if found.version != doc_version {
                return Err(invalid());
            }
            (
                found.generation,
                found.lang_index,
                found.raw.clone(),
                found.uris.clone(),
                found.snapshot.clone(),
            )
        };
        let catalog = service.catalog();
        if catalog.generation != generation {
            return Err(invalid());
        }
        self.validate_plugin_snapshot(&snapshot)?;
        let Some(lang) = catalog.languages.get(lang_index) else {
            return Err(invalid());
        };
        let Some(cmd) = raw.get("command").filter(|v| v.is_object()) else {
            return Ok(self
                .resolve_code_action(path, content, action)?
                .and_then(|a| a.edit));
        };
        let command_id = cmd["command"]
            .as_str()
            .filter(|id| !id.is_empty())
            .ok_or_else(|| CoreError::InvalidInput("Missing intention command id".into()))?;
        let owns_command = catalog
            .commands
            .iter()
            .any(|c| c.id == command_id && c.plugin_id == lang.plugin_id)
            || command_id.starts_with(&format!("{}.", lang.plugin_id));
        if !owns_command {
            return Err(CoreError::InvalidInput(
                "Intention command must belong to the declaring plugin".into(),
            ));
        }
        let response = service
            .invoke(open_deveco_core::plugin::Request {
                generation,
                kind: "command".into(),
                command: command_id.to_owned(),
                language: lang.id.clone(),
                target: path
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or_default()
                    .to_owned(),
                text: content.to_owned(),
                data: cmd.get("arguments").cloned().unwrap_or(Value::Null),
                ..Default::default()
            })
            .map_err(CoreError::ProcessFailed)?;
        self.validate_plugin_snapshot(&snapshot)?;
        if service.catalog().generation != generation {
            return Err(invalid());
        }
        let scope = Scope {
            snapshot,
            uris,
            workspace: true,
        };
        if let Some(edit_val) = response.data.get("edit").filter(|v| !v.is_null())
            && let Some(mut edit) = scope.guest_edit(edit_val)?
        {
            scope.bind_edit(&mut edit)?;
            return Ok(Some(edit));
        }
        if (response.data.get("changes").is_some()
            || response.data.get("documentChanges").is_some())
            && let Some(mut edit) = scope.guest_edit(&response.data)?
        {
            scope.bind_edit(&mut edit)?;
            return Ok(Some(edit));
        }
        Ok(None)
    }
}

struct Scope {
    snapshot: Arc<WorkspaceEditSnapshot>,
    uris: BTreeMap<String, PathBuf>,
    workspace: bool,
}

impl Document<'_> {
    fn matches_target(&self, path: &Path) -> bool {
        let kind = LanguageId::from_path(path, &self.catalog);
        // A plugin language ID may collide with a built-in wire alias.
        // Keep each workspace snapshot in the initiating language family.
        if kind != LanguageId::from_path(self.path, &self.catalog) {
            return false;
        }
        if kind == LanguageId::Plugin {
            return self
                .catalog
                .language_for_path(path)
                .zip(self.catalog.language_for_path(self.path))
                .is_some_and(|(a, b)| std::ptr::eq(a, b));
        }
        let Some(target) = self.target_name() else {
            return false;
        };
        self.catalog
            .language_targets(path, kind)
            .is_some_and(|(base, alias)| target == base || target == alias)
    }

    fn scope(&self, kind: &str) -> CoreResult<Scope> {
        let language = self.language()?;
        let workspace = language.workspace
            && language.providers.iter().any(|p| p == kind)
            && (kind != "codeAction"
                || (self
                    .catalog
                    .has_permission(&language.plugin_id, "editor.read-workspace")
                    && self
                        .catalog
                        .has_permission(&language.plugin_id, "editor.edit-workspace")));
        let root = self
            .manager
            .workspace_root
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        let docs = self.manager.docs.read().unwrap_or_else(|e| e.into_inner());
        let current = docs.get(self.path);
        if current.is_some_and(|doc| doc.content != self.text) {
            return Err(invalid());
        }
        // Detached headless readers may inspect one snapshot. Writes require
        // an open document, even when the plugin only changes one file.
        if current.is_none() && (workspace || matches!(kind, "rename" | "codeAction" | "refactor"))
        {
            return Err(invalid());
        }
        let mut documents = BTreeMap::from([(
            self.path.to_owned(),
            (current.map_or(0, |d| d.version), self.text.to_owned()),
        )]);
        let mut inventory_revision = None;
        let mut uris = BTreeMap::from([(DOCUMENT_URI.to_owned(), self.path.to_owned())]);
        if workspace {
            let root = root.as_deref().ok_or_else(invalid)?;
            let canonical = root.canonicalize().map_err(|_| invalid())?;
            if !self.path.starts_with(root)
                || !self
                    .path
                    .canonicalize()
                    .is_ok_and(|p| p.starts_with(&canonical))
            {
                return Err(invalid());
            }
            let mut total = self.text.len();
            if total > MAX_BYTES {
                return Err(CoreError::InvalidInput(
                    "plugin workspace request exceeds the document limit".into(),
                ));
            }
            for (path, doc) in docs.iter() {
                if path == self.path
                    || !path.starts_with(root)
                    || !self.matches_target(path)
                    || !path.canonicalize().is_ok_and(|p| p.starts_with(&canonical))
                {
                    continue;
                }
                total = total.saturating_add(doc.content.len());
                if documents.len() >= MAX_DOCUMENTS || total > MAX_BYTES {
                    return Err(CoreError::InvalidInput(
                        "plugin workspace request exceeds the document limit".into(),
                    ));
                }
                documents.insert(path.clone(), (doc.version, doc.content.clone()));
            }
            drop(docs);
            if language.index_workspace {
                let (revision, files) = {
                    let disk = self
                        .manager
                        .plugins
                        .disk
                        .read()
                        .unwrap_or_else(|e| e.into_inner());
                    (disk.revision, disk.files.clone())
                };
                inventory_revision = Some(revision);
                for path in files.iter() {
                    if documents.contains_key(path)
                        || !index::eligible(root, path, &self.catalog)
                        || !self.matches_target(path)
                    {
                        continue;
                    }
                    self.check_generation()?;
                    let Some(text) = index::read(root, path)? else {
                        continue;
                    };
                    total = total.saturating_add(text.len());
                    if documents.len() >= MAX_DOCUMENTS || total > MAX_BYTES {
                        return Err(CoreError::InvalidInput(
                            "plugin workspace request exceeds the document limit".into(),
                        ));
                    }
                    documents.insert(path.clone(), (-revision, text));
                }
            }
            for (i, path) in documents
                .keys()
                .filter(|p| p.as_path() != self.path)
                .enumerate()
            {
                uris.insert(format!("open-deveco:document-{i}"), path.clone());
            }
        }
        Ok(Scope {
            snapshot: Arc::new(WorkspaceEditSnapshot {
                root,
                generation: self.catalog.generation,
                inventory_revision,
                documents,
            }),
            uris,
            workspace,
        })
    }

    pub(crate) fn goto_definition(&self, pos: TextPosition) -> CoreResult<Option<LocationLink>> {
        if let DocumentBackend::PluginServer {
            server,
            wire_language_id,
            ..
        } = &self.backend
        {
            let client = self.dynamic_client(server, wire_language_id)?;
            return client.goto_definition(self.path, pos);
        }
        let scope = self.scope("definition")?;
        let result = self.query(
            "definition",
            pos,
            scope.params(json!({})),
            |data| Ok(scope.locations(data)?.into_iter().next()),
            |client| client.goto_definition(self.path, pos),
        )?;
        scope.check_links(self.manager, result.iter())?;
        Ok(result)
    }

    pub(crate) fn references(
        &self,
        pos: TextPosition,
        include: bool,
    ) -> CoreResult<Vec<LocationLink>> {
        if let DocumentBackend::PluginServer {
            server,
            wire_language_id,
            ..
        } = &self.backend
        {
            let client = self.dynamic_client(server, wire_language_id)?;
            return client.references(self.path, pos, include);
        }
        let scope = self.scope("references")?;
        let result = self.query(
            "references",
            pos,
            scope.params(json!({"context":{"includeDeclaration":include}})),
            |data| scope.locations(data),
            |client| client.references(self.path, pos, include),
        )?;
        scope.check_links(self.manager, result.iter())?;
        Ok(result)
    }

    pub(crate) fn rename(
        &self,
        pos: TextPosition,
        name: &str,
    ) -> CoreResult<Option<WorkspaceEdit>> {
        if let DocumentBackend::PluginServer {
            server,
            wire_language_id,
            ..
        } = &self.backend
        {
            self.require_open_buffer()?;
            let client = self.dynamic_client(server, wire_language_id)?;
            return client.rename(self.path, pos, name);
        }
        let scope = self.scope("rename")?;
        let mut result = self.query(
            "rename",
            pos,
            scope.params(json!({"newName":name})),
            |data| scope.guest_edit(data),
            |client| client.rename(self.path, pos, name),
        )?;
        self.manager.validate_plugin_snapshot(&scope.snapshot)?;
        if let Some(edit) = &mut result {
            scope.bind_edit(edit)?;
        }
        Ok(result)
    }

    pub(crate) fn code_actions(&self, range: TextRange) -> CoreResult<Vec<CodeAction>> {
        if let DocumentBackend::PluginServer {
            server,
            wire_language_id,
        } = &self.backend
        {
            self.require_open_buffer()?;
            let client = self.dynamic_client(server, wire_language_id)?;
            let mut actions = client.code_actions(self.path, range)?;
            if let Some(allowed) = &server.spec.code_action_kinds {
                actions.retain(|action| code_action_kind_allowed(action.kind.as_deref(), allowed));
            }
            return Ok(actions);
        }
        let scope = self.scope("codeAction")?;
        let doc_version = self
            .manager
            .document_revision(self.path, self.text)
            .unwrap_or(0);
        let lang_index = match self.backend {
            DocumentBackend::LanguageExtension { index, .. } => index,
            DocumentBackend::PluginServer { .. } => 0,
        };
        let mut pending = Vec::new();
        let mut actions = self.query(
            "codeAction",
            range.start,
            scope.params(json!({"range":jsonrpc::range_to_json(range)})),
            |data| {
                let mut actions = Vec::new();
                for item in data.as_array().into_iter().flatten() {
                    let Some(title) = item["title"].as_str() else {
                        continue;
                    };
                    let kind = item["kind"].as_str().map(str::to_owned);
                    let edit = if item.get("edit").is_some_and(|e| !e.is_null()) {
                        scope.guest_edit(&item["edit"])?
                    } else {
                        None
                    };
                    let has_command = item.get("command").is_some_and(|c| !c.is_null());
                    let has_data = item.get("data").is_some_and(|d| !d.is_null());
                    if (edit.is_none() && (has_command || has_data)) || has_command {
                        pending.push((title.to_owned(), kind.clone(), item.clone()));
                    }
                    actions.push(CodeAction {
                        title: title.into(),
                        kind,
                        is_preferred: item["isPreferred"].as_bool().unwrap_or(false),
                        edit,
                    });
                }
                Ok(actions)
            },
            |client| client.code_actions(self.path, range),
        )?;
        self.manager.validate_plugin_snapshot(&scope.snapshot)?;
        for action in &mut actions {
            if let Some(edit) = &mut action.edit {
                scope.bind_edit(edit)?;
            }
        }
        if !pending.is_empty() {
            let mut cache = self
                .manager
                .plugins
                .pending_actions
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            for (title, kind, raw) in pending {
                cache.insert(
                    self.path,
                    &title,
                    kind.as_deref(),
                    super::PendingPluginAction {
                        generation: self.catalog.generation,
                        version: doc_version,
                        lang_index,
                        raw,
                        uris: scope.uris.clone(),
                        snapshot: scope.snapshot.clone(),
                    },
                );
            }
        }
        Ok(actions)
    }

    fn require_open_buffer(&self) -> CoreResult<()> {
        let docs = self.manager.docs.read().unwrap_or_else(|e| e.into_inner());
        let Some(doc) = docs.get(self.path) else {
            return Err(invalid());
        };
        if doc.content != self.text {
            return Err(invalid());
        }
        Ok(())
    }
}

impl Scope {
    fn params(&self, mut params: Value) -> Value {
        let path = &self.uris[DOCUMENT_URI];
        params["textDocument"] = json!({"version":self.snapshot.documents[path].0});
        if self.workspace {
            params["workspaceDocuments"] = Value::Array(
                self.uris
                    .iter()
                    .filter(|(uri, _)| uri.as_str() != DOCUMENT_URI)
                    .map(|(uri, path)| {
                        let (version, text) = &self.snapshot.documents[path];
                        json!({"uri":uri, "version":version, "text":text})
                    })
                    .collect(),
            );
        }
        params
    }

    fn path(&self, uri: &Value) -> CoreResult<&PathBuf> {
        self.uris
            .get(uri.as_str().ok_or_else(invalid)?)
            .ok_or_else(invalid)
    }

    fn locations(&self, data: &Value) -> CoreResult<Vec<LocationLink>> {
        if data.is_null() {
            return Ok(Vec::new());
        }
        let entries = data
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_else(|| std::slice::from_ref(data));
        entries
            .iter()
            .map(|item| {
                let uri = item.get("uri").unwrap_or(&item["targetUri"]);
                let value = item
                    .get("range")
                    .or_else(|| item.get("targetSelectionRange"))
                    .unwrap_or(&item["targetRange"]);
                Ok(LocationLink {
                    file: self.path(uri)?.clone(),
                    range: jsonrpc::parse_range_value(value).ok_or_else(invalid)?,
                })
            })
            .collect()
    }

    fn check_links<'a>(
        &self,
        manager: &LspManager,
        links: impl Iterator<Item = &'a LocationLink>,
    ) -> CoreResult<()> {
        if self
            .snapshot
            .documents
            .values()
            .all(|(version, _)| *version != 0)
        {
            manager.validate_plugin_snapshot(&self.snapshot)?;
        }
        let mut points = BTreeMap::<&Path, Vec<TextPosition>>::new();
        for link in links {
            let TextRange { start, end } = link.range;
            if (start.line, start.column) > (end.line, end.column) {
                return Err(invalid());
            }
            points.entry(&link.file).or_default().extend([start, end]);
        }
        for (path, mut positions) in points {
            let (_, text) = self.snapshot.documents.get(path).ok_or_else(invalid)?;
            positions.sort_unstable_by_key(|pos| (pos.line, pos.column));
            TextRange::byte_ranges(
                text,
                positions
                    .into_iter()
                    .map(|p| TextRange { start: p, end: p }),
            )?;
        }
        Ok(())
    }

    // Reject a whole rename if even one edit is malformed. Resource operations
    // and foreign URIs must never disappear into a partially applied change.
    fn guest_edit(&self, data: &Value) -> CoreResult<Option<WorkspaceEdit>> {
        if data.is_null() {
            return Ok(None);
        }
        let mut file_edits = Vec::new();
        let mut add = |file: &PathBuf, raw: &Value| -> CoreResult<()> {
            let edits = raw
                .as_array()
                .ok_or_else(invalid)?
                .iter()
                .map(|e| jsonrpc::parse_text_edit_value(e).ok_or_else(invalid))
                .collect::<CoreResult<_>>()?;
            file_edits.push(FileEdit {
                file: file.clone(),
                edits,
            });
            Ok(())
        };
        match (data.get("changes"), data.get("documentChanges")) {
            (Some(Value::Object(changes)), None) => {
                for (uri, edits) in changes {
                    add(self.uris.get(uri).ok_or_else(invalid)?, edits)?;
                }
            }
            (None, Some(Value::Array(changes))) => {
                for change in changes {
                    if change.get("kind").is_some() {
                        return Err(invalid());
                    }
                    let doc = &change["textDocument"];
                    let path = self.path(&doc["uri"])?;
                    if !doc["version"].is_null()
                        && doc["version"].as_i64() != Some(self.snapshot.documents[path].0)
                    {
                        return Err(invalid());
                    }
                    add(path, &change["edits"])?;
                }
            }
            _ => return Err(invalid()),
        }
        Ok(Some(WorkspaceEdit {
            file_edits,
            snapshot: None,
        }))
    }

    fn bind_edit(&self, edit: &mut WorkspaceEdit) -> CoreResult<()> {
        let mut seen = std::collections::BTreeSet::new();
        for item in &edit.file_edits {
            if !seen.insert(&item.file) {
                return Err(invalid());
            }
            let (_, text) = self
                .snapshot
                .documents
                .get(&item.file)
                .ok_or_else(invalid)?;
            TextEdit::apply_all(text, &item.edits)?;
        }
        edit.snapshot = Some(self.snapshot.clone());
        Ok(())
    }
}
