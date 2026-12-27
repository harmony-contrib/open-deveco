//! The sole guest-to-host import. Requests carry data, never authority.
mod files;
mod https;
mod lsp;
mod syntax;

use crate::{
    PluginHost, Registry,
    api::{
        Request,
        host::{
            Context, HostCall, HostEvent, HostOptions, LspReadBridge, NOTIFICATION_GROUPS,
            NOTIFICATION_SEVERITIES, PluginEditorBannerUpdate, PluginNotification,
            PluginStatusBarUpdate, PluginToolWindowUpdate, PluginUiEvent, SyntaxNodeAtOptions,
            SyntaxQueryOptions, SyntaxSubtreeOptions,
        },
        ui::{EditorBannerItem, StatusBarWidgetOutput, ToolWindowUpdate},
    },
    package::valid_id,
    secrets::{self, SecretVault},
    tasks::{TaskHub, valid_message, valid_task_id},
};
use serde::Serialize;
use std::{
    collections::{BTreeMap, HashMap},
    path::Path,
    sync::{
        Arc, Mutex, OnceLock, RwLock, Weak,
        atomic::{AtomicBool, Ordering},
        mpsc::SyncSender,
    },
    time::Instant,
};

const MAX_CALLS: usize = 128;
const MAX_BACKGROUND_CALLS: usize = 1024;
const MAX_REQUEST: usize = 512 << 10;
const MAX_SYNTAX_DOCUMENT: usize = 2 << 20;
const MAX_EVENT: usize = 16 << 10;
const MAX_TRAFFIC: usize = 4 << 20;
const MAX_BACKGROUND_TRAFFIC: usize = 16 << 20;
const MAX_HTTPS: usize = 8;
const MAX_NOTIFICATION_ACTIONS: usize = 4;

type RegistryOwner = Weak<RwLock<Arc<Registry>>>;

#[derive(Default)]
struct HostBridgeSlot {
    owner: RegistryOwner,
    syntax_service: Option<Arc<dyn open_deveco_core::SyntaxService>>,
    lsp_read: Option<Arc<dyn LspReadBridge>>,
}

static HOST_BRIDGES: OnceLock<Mutex<HashMap<usize, HostBridgeSlot>>> = OnceLock::new();

fn bridges() -> &'static Mutex<HashMap<usize, HostBridgeSlot>> {
    HOST_BRIDGES.get_or_init(|| Mutex::new(HashMap::new()))
}

fn with_bridge_slot_mut(
    current: &Arc<RwLock<Arc<Registry>>>,
    update: impl FnOnce(&mut HostBridgeSlot) -> Result<(), String>,
) -> Result<(), String> {
    let key = Arc::as_ptr(current) as usize;
    let owner = Arc::downgrade(current);
    let mut map = bridges().lock().unwrap_or_else(|e| e.into_inner());
    map.retain(|_, slot| slot.owner.strong_count() > 0);
    let slot = map.entry(key).or_insert_with(|| HostBridgeSlot {
        owner: owner.clone(),
        ..Default::default()
    });
    if !slot.owner.ptr_eq(&owner) {
        *slot = HostBridgeSlot {
            owner,
            ..Default::default()
        };
    }
    update(slot)
}

pub(super) fn syntax_service_bridge(
    current: &RegistryOwner,
) -> Option<Arc<dyn open_deveco_core::SyntaxService>> {
    let key = current.as_ptr() as usize;
    let map = bridges().lock().unwrap_or_else(|e| e.into_inner());
    let slot = map.get(&key)?;
    if slot.owner.ptr_eq(current) {
        slot.syntax_service.clone()
    } else {
        None
    }
}

pub(super) fn lsp_read_bridge(current: &RegistryOwner) -> Option<Arc<dyn LspReadBridge>> {
    let key = current.as_ptr() as usize;
    let map = bridges().lock().unwrap_or_else(|e| e.into_inner());
    let slot = map.get(&key)?;
    if slot.owner.ptr_eq(current) {
        slot.lsp_read.clone()
    } else {
        None
    }
}

pub(super) fn validate(options: &HostOptions, permissions: &[String]) -> Result<(), String> {
    for (permission, scopes) in [
        ("workspace.read", &options.read),
        ("workspace.write", &options.write),
        ("network.https", &options.hosts),
    ] {
        if permissions.iter().any(|p| p == permission) == scopes.is_empty() {
            return Err(format!(
                "{permission} requires both permission and explicit host scopes"
            ));
        }
        if scopes.len() > 32 {
            return Err(format!("Too many {permission} scopes"));
        }
        for scope in scopes {
            if permission == "network.https" {
                https::validate_host(scope)?;
            } else {
                files::validate_path(scope)?;
            }
        }
    }
    Ok(())
}

impl PluginHost {
    /// Register one bounded, nonblocking queue for guest notifications.
    /// The embedding application owns delivery and subscriber authorization.
    pub fn set_event_sender(&self, sender: SyncSender<HostEvent>) -> Result<(), String> {
        self.events
            .set(sender)
            .map_err(|_| "Plugin event sender already set".to_owned())
    }

    /// Register the host `SyntaxService` for incremental queries, node lookups,
    /// and subtree inspection across large documents.
    pub fn set_syntax_service(
        &self,
        service: Arc<dyn open_deveco_core::SyntaxService>,
    ) -> Result<(), String> {
        with_bridge_slot_mut(&self.current, |slot| {
            if slot.syntax_service.is_some() {
                return Err("Syntax service already set".to_owned());
            }
            slot.syntax_service = Some(service);
            Ok(())
        })
    }

    /// Register the host semantic LSP bridge (`lsp.read`).
    pub fn set_lsp_read_bridge(&self, bridge: Arc<dyn LspReadBridge>) -> Result<(), String> {
        with_bridge_slot_mut(&self.current, |slot| {
            if slot.lsp_read.is_some() {
                return Err("LSP semantic bridge already set".to_owned());
            }
            slot.lsp_read = Some(bridge);
            Ok(())
        })
    }

    pub(super) fn host_context(
        &self,
        snapshot: &Registry,
        id: &str,
        request: &Request,
        host_text: Option<&str>,
        background: bool,
    ) -> Result<HostContext, String> {
        let manifest = &snapshot.entries[id]
            .package
            .as_ref()
            .map_err(Clone::clone)?
            .manifest;
        let incoming = request.kind == "service"
            || (matches!(request.kind.as_str(), "extension" | "serviceResult")
                && manifest
                    .extensions
                    .iter()
                    .any(|ext| ext.id == request.command && ext.point == "plugin.events"));
        // Never infer a document from a target, path, event or guest data.
        let syntax_source = host_text.unwrap_or(&request.text);
        let text = (!incoming
            && !syntax_source.is_empty()
            && syntax_source.len() <= MAX_SYNTAX_DOCUMENT
            && snapshot.catalog.has_permission(id, "syntax.read")
            && snapshot.catalog.has_permission(id, "editor.read-document"))
        .then(|| Arc::<str>::from(syntax_source));
        Ok(HostContext {
            text,
            syntax: self.syntax.get().cloned(),
            documents: syntax::documents(request, &snapshot.catalog, id)?,
            current: Arc::downgrade(&self.current),
            options: manifest.host.clone(),
            events: self.events.get().cloned(),
            meta: Context {
                generation: snapshot.catalog.generation,
                workspace: snapshot.workspace.is_some(),
                plugin_id: id.to_owned(),
                kind: request.kind.clone(),
                command: request.command.clone(),
            },
            incoming,
            calls: 0,
            traffic: 0,
            https_requests: 0,
            tasks: self.tasks.clone(),
            contexts: self.contexts.clone(),
            secrets: self.secret_vault(),
            cancel: Arc::new(AtomicBool::new(false)),
            task_ids: Vec::new(),
            background,
            promoted: false,
        })
    }
}

type ContextMap = BTreeMap<String, (u64, BTreeMap<String, crate::api::ContextValue>)>;

/// Installed for one guest invocation, never retained by a cached instance.
pub(super) struct HostContext {
    current: Weak<RwLock<Arc<Registry>>>,
    text: Option<Arc<str>>,
    syntax: Option<crate::SyntaxReader>,
    documents: Vec<syntax::Document>,
    options: HostOptions,
    events: Option<SyncSender<HostEvent>>,
    meta: Context,
    incoming: bool,
    calls: usize,
    traffic: usize,
    https_requests: usize,
    tasks: Arc<TaskHub>,
    contexts: Arc<RwLock<ContextMap>>,
    secrets: Arc<dyn SecretVault>,
    cancel: Arc<AtomicBool>,
    task_ids: Vec<String>,
    background: bool,
    promoted: bool,
}

impl Drop for HostContext {
    fn drop(&mut self) {
        if !self.task_ids.is_empty() {
            self.tasks
                .finish(&self.meta.plugin_id, &self.task_ids, &self.cancel);
        }
    }
}

fn encode(value: impl Serialize) -> Result<String, String> {
    serde_json::to_string(&value).map_err(|e| e.to_string())
}

impl HostContext {
    pub(super) fn persistent_generation(&self) -> Option<u64> {
        (self.options.persistent && !self.incoming).then_some(self.meta.generation)
    }

    pub(super) fn set_cancel_token(&mut self, cancel: Arc<AtomicBool>) {
        self.cancel = cancel;
    }

    pub(super) fn take_promoted(&mut self) -> bool {
        std::mem::take(&mut self.promoted)
    }

    fn call_limit(&self) -> usize {
        if self.background {
            MAX_BACKGROUND_CALLS
        } else {
            MAX_CALLS
        }
    }

    fn traffic_limit(&self) -> usize {
        if self.background {
            MAX_BACKGROUND_TRAFFIC
        } else {
            MAX_TRAFFIC
        }
    }

    fn cancelled(&self) -> bool {
        self.cancel.load(Ordering::Acquire)
    }

    /// Parse before mutably borrowing the store so guest strings need no
    /// unbounded copy. An invalid operation cannot fall through to a default.
    pub(super) fn parse(input: &str) -> Result<HostCall, String> {
        if input.len() > MAX_REQUEST {
            return Err("Host request too large".into());
        }
        serde_json::from_str(input).map_err(|_| "Invalid host call".into())
    }

    fn authorized<T>(
        &self,
        permission: Option<&str>,
        deadline: Instant,
        action: impl FnOnce(&Registry) -> Result<T, String>,
    ) -> Result<T, String> {
        if self.cancelled() {
            return Err("Task cancelled".into());
        }
        let shared = self.current.upgrade().ok_or("Plugin host stopped")?;
        let registry = shared.read().map_err(|_| "Plugin host interrupted")?;
        let catalog = &registry.catalog;
        if Instant::now() >= deadline
            || self.meta.generation != catalog.generation
            || !catalog
                .plugins
                .iter()
                .any(|p| p.id == self.meta.plugin_id && p.enabled)
        {
            return Err("Plugin invocation expired".into());
        }
        if let Some(permission) = permission
            && (self.incoming || !catalog.has_permission(&self.meta.plugin_id, permission))
        {
            return Err(format!("Missing or unavailable permission: {permission}"));
        }
        action(&registry)
    }

    pub(super) fn call(
        &mut self,
        call: HostCall,
        bytes: usize,
        deadline: Instant,
    ) -> Result<String, String> {
        if self.cancelled() {
            return Err("Task cancelled".into());
        }
        // A 64-document refactoring must be able to inspect each document,
        // without increasing the budget for unrelated host operations.
        if !matches!(&call, HostCall::DocumentSyntaxTree { language,uri }
            if self.take_syntax_allowance(language,uri))
        {
            self.calls += 1;
        }
        self.traffic += bytes;
        if self.calls > self.call_limit() || self.traffic > self.traffic_limit() {
            return Err("Host request quota exceeded".into());
        }
        if lsp::is_active()
            && matches!(
                call,
                HostCall::LspDefinition { .. }
                    | HostCall::LspReferences { .. }
                    | HostCall::LspHover { .. }
                    | HostCall::LspDocumentSymbols { .. }
            )
        {
            return Err("Reentrant lsp.read host call rejected".into());
        }
        let result = match call {
            HostCall::Project {} => {
                self.authorized(Some("project.read"), deadline, |registry| {
                    let model = registry
                        .project
                        .as_ref()
                        .filter(|_| registry.workspace.is_some())
                        .ok_or("No active project")?;
                    project_summary(model)
                })?
            }
            HostCall::SyntaxTree { language } => self.syntax_tree(language, None, deadline)?,
            HostCall::DocumentSyntaxTree { language, uri } => {
                self.syntax_tree(language, Some(&uri), deadline)?
            }
            HostCall::SyntaxQuery {
                language,
                uri,
                query,
                start,
                end,
                include_unnamed,
                include_trivia,
                max_matches,
            } => self.syntax_query(
                language,
                uri.as_deref(),
                SyntaxQueryOptions {
                    query,
                    start,
                    end,
                    include_unnamed,
                    include_trivia,
                    max_matches,
                },
                deadline,
            )?,
            HostCall::SyntaxNodeAt {
                language,
                uri,
                offset,
                include_unnamed,
                include_trivia,
            } => self.syntax_node_at(
                language,
                uri.as_deref(),
                SyntaxNodeAtOptions {
                    offset,
                    include_unnamed,
                    include_trivia,
                },
                deadline,
            )?,
            HostCall::SyntaxSubtree {
                language,
                uri,
                node_id,
                start,
                end,
                depth,
                include_unnamed,
                include_trivia,
                max_nodes,
            } => self.syntax_subtree(
                language,
                uri.as_deref(),
                SyntaxSubtreeOptions {
                    node_id,
                    start,
                    end,
                    depth,
                    include_unnamed,
                    include_trivia,
                    max_nodes,
                },
                deadline,
            )?,
            HostCall::LspDefinition {
                path,
                line,
                character,
            } => self.lsp_definition(path, line, character, deadline)?,
            HostCall::LspReferences {
                path,
                line,
                character,
                include_declaration,
            } => self.lsp_references(path, line, character, include_declaration, deadline)?,
            HostCall::LspHover {
                path,
                line,
                character,
            } => self.lsp_hover(path, line, character, deadline)?,
            HostCall::LspDocumentSymbols { path } => self.lsp_document_symbols(path, deadline)?,
            HostCall::Context {} => self.authorized(None, deadline, |_| encode(&self.meta))?,
            HostCall::Log { message } => self.authorized(None, deadline, |_| {
                if message.len() > 1024 || message.chars().any(char::is_control) {
                    return Err("Expected a single log line up to 1024 bytes".into());
                }
                log::info!(target: "plugin", "[{}] {}", self.meta.plugin_id, message);
                encode(())
            })?,
            HostCall::SetContext { key, value } => {
                let plugin_id = self.meta.plugin_id.clone();
                let generation = self.meta.generation;
                let contexts = self.contexts.clone();
                self.authorized(Some("host.context"), deadline, |_| {
                    if !crate::api::valid_context_key(&key)
                        || crate::api::is_reserved_context_key(&key)
                    {
                        return Err("Invalid or reserved context key".into());
                    }
                    crate::api::validate_context_value(&value)?;
                    let mut map = contexts
                        .write()
                        .map_err(|_| "Plugin context store interrupted")?;
                    let entry = map
                        .entry(plugin_id)
                        .or_insert_with(|| (generation, BTreeMap::new()));
                    if entry.0 != generation {
                        *entry = (generation, BTreeMap::new());
                    }
                    entry.1.insert(key, value);
                    Ok(())
                })?;
                encode(())?
            }
            HostCall::Emit { topic, data } => {
                self.authorized(Some("host.events"), deadline, |_| {
                    if !valid_id(&topic) || bytes > MAX_EVENT {
                        return Err("Invalid event topic or event exceeds 16 KiB".into());
                    }
                    self.events
                        .as_ref()
                        .ok_or("Plugin event queue unavailable")?
                        .try_send(HostEvent {
                            plugin_id: self.meta.plugin_id.clone(),
                            generation: self.meta.generation,
                            topic,
                            data,
                        })
                        .map_err(|_| "Plugin event queue full or disconnected")?;
                    encode(())
                })?
            }
            HostCall::Download { url } => {
                self.https_requests += 1;
                if self.https_requests > MAX_HTTPS {
                    return Err("Too many HTTPS requests per invocation".into());
                }
                self.authorized(Some("network.https"), deadline, |_| Ok(()))?;
                // Never hold the registry guard while waiting for DNS or TLS.
                let data = https::download(&self.options.hosts, &url, deadline, &self.cancel)?;
                self.authorized(Some("network.https"), deadline, |_| Ok(()))?;
                encode(data)?
            }
            HostCall::Http {
                method,
                url,
                headers,
                body,
            } => {
                self.https_requests += 1;
                if self.https_requests > MAX_HTTPS {
                    return Err("Too many HTTPS requests per invocation".into());
                }
                self.authorized(Some("network.https"), deadline, |_| Ok(()))?;
                let response = https::request(
                    &self.options.hosts,
                    method,
                    &url,
                    &headers,
                    body.as_deref(),
                    deadline,
                    &self.cancel,
                )?;
                self.authorized(Some("network.https"), deadline, |_| Ok(()))?;
                encode(response)?
            }
            HostCall::ReportProgress {
                task_id,
                fraction,
                message,
                cancellable,
            } => {
                self.authorized(Some("host.progress"), deadline, |_| Ok(()))?;
                if !valid_task_id(&task_id) || !valid_message(&message) {
                    return Err("Invalid task progress payload".into());
                }
                self.tasks.report(
                    &self.meta.plugin_id,
                    self.meta.generation,
                    &task_id,
                    fraction,
                    &message,
                    cancellable,
                    self.cancel.clone(),
                )?;
                if !self.task_ids.iter().any(|id| id == &task_id) {
                    self.task_ids.push(task_id);
                }
                self.background = true;
                self.promoted = true;
                encode(())?
            }
            HostCall::Notify {
                group,
                severity,
                title,
                body,
                actions,
            } => {
                if !NOTIFICATION_GROUPS.contains(&group.as_str()) {
                    return Err("Unknown notification group".into());
                }
                if !NOTIFICATION_SEVERITIES.contains(&severity.as_str()) {
                    return Err("Unknown notification severity".into());
                }
                if title.trim().is_empty()
                    || title.len() > 256
                    || title.chars().any(char::is_control)
                {
                    return Err("Notification title must be one line up to 256 bytes".into());
                }
                if body.len() > 4096
                    || body
                        .chars()
                        .any(|c| c.is_control() && !matches!(c, '\n' | '\r' | '\t'))
                {
                    return Err("Notification body exceeds 4096 bytes or has controls".into());
                }
                if actions.len() > MAX_NOTIFICATION_ACTIONS {
                    return Err("Too many notification actions".into());
                }
                for action in &actions {
                    if action.title.trim().is_empty()
                        || action.title.len() > 64
                        || action.title.chars().any(char::is_control)
                    {
                        return Err("Invalid notification action title".into());
                    }
                }
                let plugin_id = self.meta.plugin_id.clone();
                let generation = self.meta.generation;
                let notification = self.authorized(
                    Some("host.notifications"),
                    deadline,
                    |registry| {
                        for action in &actions {
                            if !registry.catalog.commands.iter().any(|command| {
                                command.id == action.command && command.plugin_id == plugin_id
                            }) {
                                return Err(format!(
                                    "Notification action command is not registered by this plugin: {}",
                                    action.command
                                ));
                            }
                        }
                        Ok(PluginNotification {
                            plugin_id: plugin_id.clone(),
                            generation,
                            group: group.clone(),
                            severity: severity.clone(),
                            title: title.clone(),
                            body: body.clone(),
                            actions: actions.clone(),
                        })
                    },
                )?;
                self.tasks.notify(notification)?;
                encode(())?
            }
            HostCall::SecretsGet { key } => {
                let (vault, account) = self.secret_target(&key, deadline)?;
                let value = vault.get(&account)?;
                self.authorized(Some("storage.secrets"), deadline, |_| Ok(()))?;
                encode(value)?
            }
            HostCall::SecretsSet { key, value } => {
                secrets::validate_value(&value)?;
                let (vault, account) = self.secret_target(&key, deadline)?;
                vault.set(&account, &value)?;
                self.authorized(Some("storage.secrets"), deadline, |_| Ok(()))?;
                encode(())?
            }
            HostCall::SecretsDelete { key } => {
                let (vault, account) = self.secret_target(&key, deadline)?;
                let removed = vault.delete(&account)?;
                self.authorized(Some("storage.secrets"), deadline, |_| Ok(()))?;
                encode(removed)?
            }
            HostCall::ListDir { path } => {
                let dir = self.workspace("workspace.read", deadline)?;
                encode(files::list(dir, &self.options.read, &path)?)?
            }
            HostCall::ReadFile { path } => {
                let dir = self.workspace("workspace.read", deadline)?;
                encode(files::read(dir, &self.options.read, &path)?)?
            }
            HostCall::WriteFile { path, text } => {
                if self.meta.kind != "command" {
                    return Err("Only an explicit command can create files".into());
                }
                let dir = self.workspace("workspace.write", deadline)?;
                let target = files::target(dir, &self.options.write, &path, &text)?;
                // Serialize the final create_new with revocation. Once opened,
                // this handle exclusively identifies the newly created file.
                let file =
                    self.authorized(Some("workspace.write"), deadline, |_| target.create())?;
                files::write(file, &text)?;
                encode(())?
            }
            HostCall::SetStatusBarWidget { widget_id, state } => {
                let parsed: StatusBarWidgetOutput =
                    serde_json::from_value(state.clone()).map_err(|e| e.to_string())?;
                parsed.validate()?;
                let plugin_id = self.meta.plugin_id.clone();
                let generation = self.meta.generation;
                self.authorized(None, deadline, |registry| {
                    let declared = registry.catalog.extensions.iter().any(|ext| {
                        ext.plugin_id == plugin_id
                            && ext.point == "ui.statusBarWidget"
                            && ext.id == widget_id
                    });
                    if !declared {
                        return Err(format!("Unknown status bar widget: {widget_id}"));
                    }
                    if let Some(command) = parsed.command.as_deref().filter(|c| !c.is_empty())
                        && !registry
                            .catalog
                            .commands
                            .iter()
                            .any(|cmd| cmd.id == command && cmd.plugin_id == plugin_id)
                    {
                        return Err(format!(
                            "Status bar widget command is not registered by this plugin: {command}"
                        ));
                    }
                    Ok(())
                })?;
                self.tasks.push_ui_event(PluginUiEvent::StatusBarWidget(
                    PluginStatusBarUpdate {
                        plugin_id,
                        generation,
                        widget_id,
                        state,
                    },
                ))?;
                encode(())?
            }
            HostCall::UpdateToolWindow { window_id, update } => {
                let parsed: ToolWindowUpdate =
                    serde_json::from_value(update).map_err(|e| e.to_string())?;
                parsed.validate()?;
                let plugin_id = self.meta.plugin_id.clone();
                let generation = self.meta.generation;
                self.authorized(None, deadline, |registry| {
                    let declared = registry.catalog.extensions.iter().any(|ext| {
                        ext.plugin_id == plugin_id
                            && ext.point == "ui.toolWindow"
                            && ext.id == window_id
                    });
                    if !declared {
                        return Err(format!("Unknown tool window: {window_id}"));
                    }
                    Ok(())
                })?;
                self.tasks
                    .push_ui_event(PluginUiEvent::ToolWindow(PluginToolWindowUpdate {
                        plugin_id,
                        generation,
                        window_id,
                        title: parsed.title,
                        badge: parsed.badge,
                        clear_badge: parsed.clear_badge,
                        panel: parsed.panel,
                    }))?;
                encode(())?
            }
            HostCall::SetEditorBanner {
                extension_id,
                path,
                banners,
            } => {
                let items: Vec<EditorBannerItem> =
                    serde_json::from_value(banners).map_err(|e| e.to_string())?;
                if items.len() > 8 {
                    return Err("Too many editor banners (max 8)".into());
                }
                for item in &items {
                    item.validate()?;
                }
                if let Some(rel) = path.as_deref()
                    && (rel.is_empty()
                        || rel.len() > 512
                        || rel.starts_with('/')
                        || rel.contains(['\\', ':', '\0'])
                        || rel.chars().any(char::is_control)
                        || rel
                            .split('/')
                            .any(|seg| seg.is_empty() || seg == "." || seg == ".."))
                {
                    return Err("Invalid editor banner path".into());
                }
                let plugin_id = self.meta.plugin_id.clone();
                let generation = self.meta.generation;
                self.authorized(None, deadline, |registry| {
                    let declared = registry.catalog.extensions.iter().any(|ext| {
                        ext.plugin_id == plugin_id
                            && ext.point == "ui.editorBanner"
                            && ext.id == extension_id
                    });
                    if !declared {
                        return Err(format!("Unknown editor banner extension: {extension_id}"));
                    }
                    for item in &items {
                        for action in &item.actions {
                            if !registry
                                .catalog
                                .commands
                                .iter()
                                .any(|cmd| cmd.id == action.command && cmd.plugin_id == plugin_id)
                            {
                                return Err(format!(
                                    "Banner action command is not registered by this plugin: {}",
                                    action.command
                                ));
                            }
                        }
                    }
                    Ok(())
                })?;
                self.tasks.push_ui_event(PluginUiEvent::EditorBanner(
                    PluginEditorBannerUpdate {
                        plugin_id,
                        generation,
                        extension_id,
                        path,
                        banners: items,
                    },
                ))?;
                encode(())?
            }
        };
        self.traffic += result.len();
        if self.traffic > self.traffic_limit() {
            return Err("Host response quota exceeded".into());
        }
        self.authorized(None, deadline, |_| Ok(result))
    }

    fn secret_target(
        &self,
        key: &str,
        deadline: Instant,
    ) -> Result<(Arc<dyn SecretVault>, String), String> {
        secrets::validate(key)?;
        let account = self.authorized(Some("storage.secrets"), deadline, |registry| {
            let workspace = registry
                .workspace
                .as_ref()
                .ok_or("No active workspace for plugin secrets")?;
            Ok(secrets::account(
                &self.meta.plugin_id,
                Path::new(workspace),
                key,
            ))
        })?;
        Ok((self.secrets.clone(), account))
    }

    fn workspace(&self, permission: &str, deadline: Instant) -> Result<cap_std::fs::Dir, String> {
        let path = self.authorized(Some(permission), deadline, |registry| {
            registry
                .workspace
                .clone()
                .ok_or_else(|| "No active workspace".to_string())
        })?;
        files::open_workspace(path.as_ref())
    }
}

fn project_summary(project: &crate::api::host::Project) -> Result<String, String> {
    // Metadata originates in workspace files. Validate all fields including
    // targets and version strings, even for custom embedding applications.
    let safe = |value: &String| {
        value.len() <= 256
            && !value.contains(['/', '\\', ':'])
            && !value.chars().any(char::is_control)
    };
    if !safe(&project.name)
        || !project.bundle_name.iter().all(safe)
        || project.modules.len() > 256
        || project.modules.iter().any(|module| {
            !safe(&module.name)
                || !safe(&module.kind)
                || module.targets.len() + module.abilities.len() + module.device_types.len() > 256
                || !module
                    .targets
                    .iter()
                    .chain(&module.abilities)
                    .chain(&module.device_types)
                    .chain(&module.compile_sdk_version)
                    .chain(&module.compatible_sdk_version)
                    .all(safe)
        })
    {
        return Err("Invalid or oversized project metadata".into());
    }
    let result = encode(project)?;
    if result.len() > 256 << 10 {
        return Err("Project metadata exceeds 256 KiB".into());
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::host::{Project, ProjectModule};

    #[test]
    fn project_metadata_only_allows_names_and_targets() {
        let mut model = Project {
            name: "示例".into(),
            bundle_name: None,
            modules: vec![ProjectModule {
                name: "entry".into(),
                kind: "entry".into(),
                targets: vec!["default".into()],
                ..Default::default()
            }],
        };
        assert!(project_summary(&model).unwrap().contains("default"));
        for path in ["/home/user/project", "C:\\project", "../other"] {
            model.modules[0].targets[0] = path.to_owned();
            assert!(project_summary(&model).is_err());
        }
    }
    #[test]
    fn a_retired_generation_cannot_emit_or_read_project_metadata() {
        use crate::api::{Catalog, PluginInfo};
        use std::sync::mpsc::sync_channel;
        use std::time::Duration;

        let shared = Arc::new(RwLock::new(Arc::new(Registry {
            catalog: Arc::new(Catalog {
                generation: 7,
                plugins: vec![PluginInfo {
                    id: "sample".into(),
                    enabled: true,
                    permissions: vec!["host.events".into(), "project.read".into()],
                    ..Default::default()
                }],
                ..Default::default()
            }),
            ..Default::default()
        })));
        let (sender, rx) = sync_channel(1);
        let mut host = HostContext {
            current: Arc::downgrade(&shared),
            text: None,
            syntax: None,
            documents: vec![],
            options: Default::default(),
            events: Some(sender),
            meta: Context {
                generation: 7,
                workspace: true,
                plugin_id: "sample".into(),
                kind: "command".into(),
                command: "sample.run".into(),
            },
            incoming: false,
            calls: 0,
            traffic: 0,
            https_requests: 0,
            tasks: Arc::default(),
            contexts: Arc::default(),
            secrets: Arc::new(crate::secrets::MemorySecretVault::new()),
            cancel: Arc::new(AtomicBool::new(false)),
            task_ids: vec![],
            background: false,
            promoted: false,
        };
        let deadline = Instant::now() + Duration::from_secs(1);
        let event = || HostCall::Emit {
            topic: "demo.changed".into(),
            data: serde_json::Value::Null,
        };
        assert!(host.call(event(), 32, deadline).is_ok());
        rx.try_recv().unwrap();
        host.incoming = true;
        assert!(host.call(event(), 32, deadline).is_err());
        host.incoming = false;
        assert!(host.call(event(), 32, Instant::now()).is_err());
        Arc::make_mut(&mut Arc::make_mut(&mut *shared.write().unwrap()).catalog).generation = 8;
        assert!(host.call(event(), 32, deadline).is_err());
        assert!(
            host.call(HostCall::Project {}, 32, deadline)
                .unwrap_err()
                .contains("expired")
        );
        assert!(rx.try_recv().is_err());
    }
}
