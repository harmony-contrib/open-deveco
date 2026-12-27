//! Native in-memory host for `cargo test` without Wasmtime.
//!
//! Install a [`MockHost`] with [`MockHost::activate`] or [`MockHost::run`]
//! so SDK `host::*` calls are served from memory, or invoke an
//! [`Extension`] directly with [`MockHost::invoke`] and inspect the recorded
//! files, HTTP stubs, syntax/PSI queries, notifications, events and command
//! responses.
use crate::api::ContextValue;
use crate::api::host::{
    Context, DirEntry, HostCall, HostEvent, HttpMethod, HttpResponse, LspHoverResult,
    LspSymbolEntry, LspTargetLocation, PluginEditorBannerUpdate, PluginNotification,
    PluginStatusBarUpdate, PluginTaskUpdate, PluginToolWindowUpdate, Project, PsiNodeInfo,
    PsiQueryResult, PsiSubtree, SyntaxNode,
};
use crate::api::ui::{EditorBannerItem, StatusBarWidgetOutput, ToolWindowUpdate};
use crate::{Extension, Request, Response, Storage};
use serde_json::Value;
use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet},
    sync::{Arc, Mutex},
};

thread_local! {
    static ACTIVE: RefCell<Option<Arc<Mutex<MockState>>>> = const { RefCell::new(None) };
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MockHttpRequest {
    pub method: HttpMethod,
    pub url: String,
    pub headers: BTreeMap<String, String>,
    pub body: Option<String>,
}

#[derive(Clone, Debug)]
pub struct MockInvocation {
    pub request: Request,
    pub result: Result<Response, String>,
}

impl MockInvocation {
    /// The command ID or extension request kind that was invoked.
    pub fn command(&self) -> &str {
        if !self.request.command.is_empty() {
            &self.request.command
        } else {
            &self.request.kind
        }
    }

    /// The captured response or error message.
    pub fn response(&self) -> Result<Response, String> {
        self.result.clone()
    }
}

struct MockState {
    context: Context,
    project: Option<Project>,
    workspace: bool,
    files: BTreeMap<String, String>,
    dirs: BTreeSet<String>,
    settings: BTreeMap<String, Value>,
    http: BTreeMap<String, HttpResponse>,
    downloads: BTreeMap<String, Vec<u8>>,
    syntax: BTreeMap<String, Vec<SyntaxNode>>,
    document_syntax: BTreeMap<(String, String), Vec<SyntaxNode>>,
    psi_query_results: BTreeMap<String, PsiQueryResult>,
    psi_nodes: BTreeMap<String, PsiNodeInfo>,
    psi_subtrees: BTreeMap<String, PsiSubtree>,
    lsp_definitions: BTreeMap<String, Vec<LspTargetLocation>>,
    lsp_references: BTreeMap<String, Vec<LspTargetLocation>>,
    lsp_hovers: BTreeMap<String, LspHoverResult>,
    lsp_symbols: BTreeMap<String, Vec<LspSymbolEntry>>,
    syntax_queries: Vec<(String, Option<String>)>,
    psi_records: Vec<(String, Option<String>, Vec<SyntaxNode>)>,
    logs: Vec<String>,
    notifications: Vec<PluginNotification>,
    progress: Vec<PluginTaskUpdate>,
    status_bar_widgets: Vec<PluginStatusBarUpdate>,
    tool_window_updates: Vec<PluginToolWindowUpdate>,
    editor_banners: Vec<PluginEditorBannerUpdate>,
    events: Vec<HostEvent>,
    secrets: BTreeMap<String, String>,
    http_requests: Vec<MockHttpRequest>,
    storage: BTreeMap<String, Value>,
    context_values: BTreeMap<String, ContextValue>,
    invocations: Vec<MockInvocation>,
}

impl Default for MockState {
    fn default() -> Self {
        Self {
            context: Context {
                plugin_id: "mock.plugin".into(),
                generation: 1,
                workspace: true,
                kind: "command".into(),
                command: String::new(),
            },
            project: None,
            workspace: true,
            files: BTreeMap::new(),
            dirs: BTreeSet::new(),
            settings: BTreeMap::new(),
            http: BTreeMap::new(),
            downloads: BTreeMap::new(),
            syntax: BTreeMap::new(),
            document_syntax: BTreeMap::new(),
            psi_query_results: BTreeMap::new(),
            psi_nodes: BTreeMap::new(),
            psi_subtrees: BTreeMap::new(),
            lsp_definitions: BTreeMap::new(),
            lsp_references: BTreeMap::new(),
            lsp_hovers: BTreeMap::new(),
            lsp_symbols: BTreeMap::new(),
            syntax_queries: Vec::new(),
            psi_records: Vec::new(),
            logs: Vec::new(),
            notifications: Vec::new(),
            progress: Vec::new(),
            status_bar_widgets: Vec::new(),
            tool_window_updates: Vec::new(),
            editor_banners: Vec::new(),
            events: Vec::new(),
            secrets: BTreeMap::new(),
            http_requests: Vec::new(),
            storage: BTreeMap::new(),
            context_values: BTreeMap::new(),
            invocations: Vec::new(),
        }
    }
}

#[must_use = "dropping the guard immediately deactivates the MockHost"]
pub struct MockGuard {
    previous: Option<Arc<Mutex<MockState>>>,
}

impl Drop for MockGuard {
    fn drop(&mut self) {
        ACTIVE.with(|slot| {
            *slot.borrow_mut() = self.previous.take();
        });
    }
}

fn http_key(method: HttpMethod, url: &str) -> String {
    format!("{method:?} {url}")
}

#[derive(Clone, Default)]
pub struct MockHost {
    inner: Arc<Mutex<MockState>>,
}

fn valid_path(path: &str) -> Result<(), String> {
    if path.is_empty()
        || path.len() > 1024
        || path.starts_with('/')
        || path.contains(['\\', ':', '\0'])
        || path
            .split('/')
            .any(|part| part.is_empty() || part == "." || part == "..")
    {
        return Err("Invalid mock workspace path".into());
    }
    Ok(())
}

fn parent(path: &str) -> &str {
    path.rsplit_once('/')
        .map(|(parent, _)| parent)
        .unwrap_or("")
}

fn remember_dirs(dirs: &mut BTreeSet<String>, path: &str) {
    let mut current = path;
    while let Some((next, _)) = current.rsplit_once('/') {
        if !next.is_empty() {
            dirs.insert(next.to_owned());
        }
        current = next;
    }
    if !path.is_empty() {
        dirs.insert(path.to_owned());
    }
}

fn valid_topic(topic: &str) -> bool {
    !topic.is_empty()
        && topic.len() <= 128
        && topic.split('.').all(|segment| {
            !segment.is_empty()
                && segment
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        })
}

fn valid_task_id(task_id: &str) -> bool {
    !task_id.is_empty()
        && task_id.len() <= 64
        && task_id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

impl MockHost {
    pub fn new() -> Self {
        Self::default()
    }

    /// Configure the context returned by `host::context`.
    pub fn set_context(&self, context: Context) {
        let mut state = self.state();
        state.context = context;
    }

    pub fn with_context(self, context: Context) -> Self {
        self.set_context(context);
        self
    }

    /// Set the in-memory project returned by `host::project`.
    pub fn set_project(&self, project: Project) {
        let mut state = self.state();
        state.project = Some(project);
    }

    pub fn with_project(self, project: Project) -> Self {
        self.set_project(project);
        self
    }

    pub fn set_workspace(&self, active: bool) {
        let mut state = self.state();
        state.workspace = active;
        state.context.workspace = active;
    }

    pub fn with_workspace(self, active: bool) -> Self {
        self.set_workspace(active);
        self
    }

    /// Add a UTF-8 file (and its implicit parent directories). Existing text
    /// is replaced; use `write_file` from guest code to test create-new rules.
    pub fn add_file(&self, path: impl Into<String>, text: impl Into<String>) {
        let path = path.into();
        if valid_path(&path).is_err() {
            return;
        }
        let mut state = self.state();
        if let Some(parent) = Some(parent(&path)).filter(|parent| !parent.is_empty()) {
            remember_dirs(&mut state.dirs, parent);
        }
        state.files.insert(path, text.into());
    }

    pub fn with_file(self, path: impl Into<String>, text: impl Into<String>) -> Self {
        self.add_file(path, text);
        self
    }

    pub fn add_dir(&self, path: impl Into<String>) {
        let path = path.into();
        if valid_path(&path).is_err() {
            return;
        }
        let mut state = self.state();
        remember_dirs(&mut state.dirs, &path);
    }

    pub fn with_dir(self, path: impl Into<String>) -> Self {
        self.add_dir(path);
        self
    }

    pub fn remove_file(&self, path: &str) {
        self.state().files.remove(path);
    }

    pub fn set_settings(&self, settings: BTreeMap<String, Value>) {
        let mut state = self.state();
        state.settings = settings;
    }

    pub fn with_settings(self, settings: BTreeMap<String, Value>) -> Self {
        self.set_settings(settings);
        self
    }

    pub fn settings(&self) -> BTreeMap<String, Value> {
        self.state().settings.clone()
    }

    /// Stub an exact HTTP method and URL for `host::request`, `host::get` and
    /// `host::download`.
    pub fn stub_http(&self, method: HttpMethod, url: impl Into<String>, response: HttpResponse) {
        self.state()
            .http
            .insert(http_key(method, &url.into()), response);
    }

    pub fn with_http(
        self,
        method: HttpMethod,
        url: impl Into<String>,
        response: HttpResponse,
    ) -> Self {
        self.stub_http(method, url, response);
        self
    }

    /// Stub raw bytes returned by `host::download(url)`.
    pub fn stub_download(&self, url: impl Into<String>, bytes: impl Into<Vec<u8>>) {
        self.state().downloads.insert(url.into(), bytes.into());
    }

    /// Configure the syntax tree returned for `host::syntax_tree(language)`.
    pub fn set_syntax_tree(&self, language: impl Into<String>, nodes: Vec<SyntaxNode>) {
        self.state().syntax.insert(language.into(), nodes);
    }

    pub fn with_syntax_tree(self, language: impl Into<String>, nodes: Vec<SyntaxNode>) -> Self {
        self.set_syntax_tree(language, nodes);
        self
    }

    /// Configure a secondary document tree returned by
    /// `host::document_syntax_tree(language, uri)`.
    pub fn set_document_syntax(
        &self,
        language: impl Into<String>,
        uri: impl Into<String>,
        nodes: Vec<SyntaxNode>,
    ) {
        self.state()
            .document_syntax
            .insert((language.into(), uri.into()), nodes);
    }

    pub fn with_document_syntax(
        self,
        language: impl Into<String>,
        uri: impl Into<String>,
        nodes: Vec<SyntaxNode>,
    ) -> Self {
        self.set_document_syntax(language, uri, nodes);
        self
    }

    pub fn set_psi_query_result(&self, language: impl Into<String>, result: PsiQueryResult) {
        self.state()
            .psi_query_results
            .insert(language.into(), result);
    }

    pub fn set_psi_node_at(&self, language: impl Into<String>, node: PsiNodeInfo) {
        self.state().psi_nodes.insert(language.into(), node);
    }

    pub fn set_psi_subtree(&self, language: impl Into<String>, subtree: PsiSubtree) {
        self.state().psi_subtrees.insert(language.into(), subtree);
    }

    pub fn set_lsp_definition(&self, path: impl Into<String>, links: Vec<LspTargetLocation>) {
        self.state().lsp_definitions.insert(path.into(), links);
    }

    pub fn set_lsp_references(&self, path: impl Into<String>, links: Vec<LspTargetLocation>) {
        self.state().lsp_references.insert(path.into(), links);
    }

    pub fn set_lsp_hover(&self, path: impl Into<String>, hover: LspHoverResult) {
        self.state().lsp_hovers.insert(path.into(), hover);
    }

    pub fn set_lsp_document_symbols(&self, path: impl Into<String>, symbols: Vec<LspSymbolEntry>) {
        self.state().lsp_symbols.insert(path.into(), symbols);
    }

    pub fn set_storage(&self, storage: BTreeMap<String, Value>) {
        let mut state = self.state();
        state.storage = storage;
    }

    pub fn with_storage(self, storage: BTreeMap<String, Value>) -> Self {
        self.set_storage(storage);
        self
    }

    pub fn storage(&self) -> BTreeMap<String, Value> {
        self.state().storage.clone()
    }

    /// Set a dynamic context value observable through `context_values`.
    pub fn set_context_value(&self, key: impl Into<String>, value: impl Into<ContextValue>) {
        self.state().context_values.insert(key.into(), value.into());
    }

    pub fn with_context_value(
        self,
        key: impl Into<String>,
        value: impl Into<ContextValue>,
    ) -> Self {
        self.set_context_value(key, value);
        self
    }

    /// Dynamic values published through `host::set_context`.
    pub fn context_values(&self) -> BTreeMap<String, ContextValue> {
        self.state().context_values.clone()
    }

    pub fn files(&self) -> BTreeMap<String, String> {
        self.state().files.clone()
    }

    pub fn file(&self, path: &str) -> Option<String> {
        self.state().files.get(path).cloned()
    }

    pub fn dirs(&self) -> Vec<String> {
        self.state().dirs.iter().cloned().collect()
    }

    pub fn logs(&self) -> Vec<String> {
        self.state().logs.clone()
    }

    pub fn notifications(&self) -> Vec<PluginNotification> {
        self.state().notifications.clone()
    }

    pub fn progress(&self) -> Vec<PluginTaskUpdate> {
        self.state().progress.clone()
    }

    pub fn status_bar_widgets(&self) -> Vec<PluginStatusBarUpdate> {
        self.state().status_bar_widgets.clone()
    }

    pub fn tool_window_updates(&self) -> Vec<PluginToolWindowUpdate> {
        self.state().tool_window_updates.clone()
    }

    pub fn editor_banners(&self) -> Vec<PluginEditorBannerUpdate> {
        self.state().editor_banners.clone()
    }

    pub fn events(&self) -> Vec<HostEvent> {
        self.state().events.clone()
    }

    pub fn http_requests(&self) -> Vec<MockHttpRequest> {
        self.state().http_requests.clone()
    }

    pub fn secrets(&self) -> BTreeMap<String, String> {
        self.state().secrets.clone()
    }

    /// Recorded syntax and PSI requests as `(language, optional document URI)`.
    pub fn syntax_queries(&self) -> Vec<(String, Option<String>)> {
        self.state().syntax_queries.clone()
    }

    /// Alias for [`Self::syntax_queries`] used by PSI tests.
    pub fn psi_queries(&self) -> Vec<(String, Option<String>)> {
        self.syntax_queries()
    }

    /// Recorded PSI-capable syntax trees as `(language, optional URI, nodes)`.
    pub fn psi_trees(&self) -> Vec<(String, Option<String>, Vec<SyntaxNode>)> {
        self.state().psi_records.clone()
    }

    /// Configured tree returned for `host::syntax_tree(language)`.
    pub fn syntax_nodes(&self, language: &str) -> Option<Vec<SyntaxNode>> {
        self.state().syntax.get(language).cloned()
    }

    pub fn invocations(&self) -> Vec<MockInvocation> {
        self.state().invocations.clone()
    }

    /// Recorded command responses in invocation order.
    pub fn command_responses(&self) -> Vec<Result<Response, String>> {
        self.state()
            .invocations
            .iter()
            .map(|invocation| invocation.result.clone())
            .collect()
    }

    fn state(&self) -> std::sync::MutexGuard<'_, MockState> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Activate this host for SDK `host::*` calls on the current thread until
    /// the returned guard is dropped.
    pub fn activate(&self) -> MockGuard {
        let previous = ACTIVE.with(|slot| slot.borrow_mut().replace(self.inner.clone()));
        MockGuard { previous }
    }

    /// Activate this host for the duration of `f`.
    pub fn run<T>(&self, f: impl FnOnce() -> T) -> T {
        let _guard = self.activate();
        f()
    }

    /// Invoke an extension with this host active, persisting dirty private
    /// storage after a successful reply and recording the command response.
    pub fn invoke<E: Extension>(&self, mut request: Request) -> Result<Response, String> {
        let _guard = self.activate();
        {
            let state = self.state();
            if request.settings.is_empty() && !state.settings.is_empty() {
                request.settings = state.settings.clone();
            }
        }
        let snapshot = {
            let state = self.state();
            if state.context.plugin_id != "mock.plugin" && request.generation == 0 {
                request.generation = state.context.generation;
            }
            state.storage.clone()
        };
        let mut storage = Storage::new(Some(snapshot));
        let result = E::invoke_with_storage(request.clone(), &mut storage);
        let finished = storage.finish();
        if result.is_ok()
            && let Ok(Some(values)) = finished
        {
            let mut state = self.state();
            state.storage = values;
        }
        self.state().invocations.push(MockInvocation {
            request,
            result: result.clone(),
        });
        result
    }

    /// Run a command request through an extension. The request kind defaults
    /// to `"command"` when omitted.
    pub fn run_command<E: Extension>(
        &self,
        command: impl Into<String>,
        mut request: Request,
    ) -> Result<Response, String> {
        if request.kind.is_empty() {
            request.kind = "command".into();
        }
        if request.command.is_empty() {
            request.command = command.into();
        }
        self.invoke::<E>(request)
    }

    /// Alias for [`Self::invoke`].
    pub fn dispatch<E: Extension>(&self, request: Request) -> Result<Response, String> {
        self.invoke::<E>(request)
    }

    /// Process a raw JSON host call against this mock directly.
    pub fn handle_call(&self, json: &str) -> Result<String, String> {
        let call: HostCall =
            serde_json::from_str(json).map_err(|_| "Invalid host call".to_owned())?;
        self.call(call)
    }

    fn call(&self, call: HostCall) -> Result<String, String> {
        let encoded = self.process(call)?;
        serde_json::to_string(&encoded).map_err(|e| e.to_string())
    }

    fn process(&self, call: HostCall) -> Result<Value, String> {
        let mut state = self.state();
        let plugin_id = state.context.plugin_id.clone();
        let generation = state.context.generation;
        match call {
            HostCall::Context {} => serde_json::to_value(&state.context).map_err(|e| e.to_string()),
            HostCall::Project {} => {
                if !state.workspace {
                    return Err("No active project".into());
                }
                let project = state.project.clone().ok_or("No active project")?;
                serde_json::to_value(project).map_err(|e| e.to_string())
            }
            HostCall::SyntaxTree { language } => {
                state.syntax_queries.push((language.clone(), None));
                let tree = state
                    .syntax
                    .get(&language)
                    .cloned()
                    .ok_or_else(|| format!("No mock syntax tree for {language}"))?;
                state
                    .psi_records
                    .push((language.clone(), None, tree.clone()));
                serde_json::to_value(tree).map_err(|e| e.to_string())
            }
            HostCall::DocumentSyntaxTree { language, uri } => {
                state
                    .syntax_queries
                    .push((language.clone(), Some(uri.clone())));
                let tree = state
                    .document_syntax
                    .get(&(language.clone(), uri.clone()))
                    .cloned()
                    .ok_or_else(|| format!("No mock document syntax for {uri}"))?;
                state
                    .psi_records
                    .push((language.clone(), Some(uri.clone()), tree.clone()));
                serde_json::to_value(tree).map_err(|e| e.to_string())
            }
            HostCall::Log { message } => {
                if message.len() > 1024 || message.chars().any(char::is_control) {
                    return Err("Expected a single log line up to 1024 bytes".into());
                }
                state.logs.push(message);
                Ok(Value::Null)
            }
            HostCall::ListDir { path } => {
                valid_path(&path)?;
                if !state.dirs.contains(&path) {
                    return Err("Mock directory not found".into());
                }
                let prefix = format!("{path}/");
                let mut entries = BTreeMap::<String, bool>::new();
                for file in state
                    .files
                    .keys()
                    .filter_map(|file| file.strip_prefix(&prefix))
                {
                    if !file.contains('/') {
                        entries.insert(file.to_owned(), false);
                    }
                }
                for dir in state
                    .dirs
                    .iter()
                    .filter_map(|dir| dir.strip_prefix(&prefix))
                {
                    if !dir.contains('/') && !dir.is_empty() {
                        entries.insert(dir.to_owned(), true);
                    }
                }
                let list = entries
                    .into_iter()
                    .map(|(name, is_dir)| DirEntry { name, is_dir })
                    .collect::<Vec<_>>();
                serde_json::to_value(list).map_err(|e| e.to_string())
            }
            HostCall::ReadFile { path } => {
                valid_path(&path)?;
                let text = state
                    .files
                    .get(&path)
                    .cloned()
                    .ok_or("Mock file not found")?;
                Ok(Value::String(text))
            }
            HostCall::WriteFile { path, text } => {
                valid_path(&path)?;
                if state.files.contains_key(&path) {
                    return Err("Mock file already exists".into());
                }
                if text.len() > 256 << 10 || text.contains('\0') {
                    return Err("Expected a text file up to 256 KiB".into());
                }
                let directory = parent(&path);
                if !directory.is_empty() && !state.dirs.contains(directory) {
                    return Err("Mock parent directory does not exist".into());
                }
                state.files.insert(path, text);
                Ok(Value::Null)
            }
            HostCall::Download { url } => {
                state.http_requests.push(MockHttpRequest {
                    method: HttpMethod::Get,
                    url: url.clone(),
                    headers: BTreeMap::new(),
                    body: None,
                });
                if let Some(bytes) = state.downloads.get(&url) {
                    return serde_json::to_value(bytes).map_err(|e| e.to_string());
                }
                let response = state
                    .http
                    .get(&http_key(HttpMethod::Get, &url))
                    .cloned()
                    .ok_or_else(|| format!("No mock HTTPS stub for GET {url}"))?;
                serde_json::to_value(response.body.into_bytes()).map_err(|e| e.to_string())
            }
            HostCall::Http {
                method,
                url,
                headers,
                body,
            } => {
                state.http_requests.push(MockHttpRequest {
                    method,
                    url: url.clone(),
                    headers: headers.clone(),
                    body: body.clone(),
                });
                let response = state
                    .http
                    .get(&http_key(method, &url))
                    .cloned()
                    .ok_or_else(|| format!("No mock HTTPS stub for {method} {url}"))?;
                serde_json::to_value(response).map_err(|e| e.to_string())
            }
            HostCall::SetContext { key, value } => {
                if !crate::api::valid_context_key(&key) || crate::api::is_reserved_context_key(&key)
                {
                    return Err("Invalid or reserved context key".into());
                }
                crate::api::validate_context_value(&value)?;
                state.context_values.insert(key, value);
                Ok(Value::Null)
            }
            HostCall::Emit { topic, data } => {
                if !valid_topic(&topic)
                    || serde_json::to_string(&data).is_ok_and(|data| data.len() > 16 << 10)
                {
                    return Err("Invalid event topic or event exceeds 16 KiB".into());
                }
                state.events.push(HostEvent {
                    plugin_id,
                    generation,
                    topic,
                    data,
                });
                Ok(Value::Null)
            }
            HostCall::ReportProgress {
                task_id,
                fraction,
                message,
                cancellable,
            } => {
                if !valid_task_id(&task_id)
                    || !fraction.is_finite()
                    || !(0.0..=1.0).contains(&fraction)
                    || message.len() > 256
                    || message.chars().any(char::is_control)
                {
                    return Err("Invalid task progress payload".into());
                }
                state.progress.push(PluginTaskUpdate {
                    plugin_id,
                    generation,
                    task_id,
                    fraction,
                    message,
                    cancellable,
                    active: true,
                });
                Ok(Value::Null)
            }
            HostCall::Notify {
                group,
                severity,
                title,
                body,
                actions,
            } => {
                if !crate::api::host::NOTIFICATION_GROUPS.contains(&group.as_str())
                    || !crate::api::host::NOTIFICATION_SEVERITIES.contains(&severity.as_str())
                {
                    return Err("Unknown notification group or severity".into());
                }
                if title.trim().is_empty()
                    || title.len() > 256
                    || title.chars().any(char::is_control)
                    || actions.len() > 4
                    || actions.iter().any(|action| {
                        action.title.trim().is_empty()
                            || action.title.len() > 64
                            || action.title.chars().any(char::is_control)
                    })
                {
                    return Err("Invalid notification title or actions".into());
                }
                if body.len() > 4096
                    || body
                        .chars()
                        .any(|c| c.is_control() && !matches!(c, '\n' | '\r' | '\t'))
                {
                    return Err("Notification body exceeds 4096 bytes or has controls".into());
                }
                state.notifications.push(PluginNotification {
                    plugin_id,
                    generation,
                    group,
                    severity,
                    title,
                    body,
                    actions,
                });
                Ok(Value::Null)
            }
            HostCall::SecretsGet { key } => {
                crate::api::storage::validate_key(&key)?;
                let value = state.secrets.get(&key).cloned();
                serde_json::to_value(value).map_err(|e| e.to_string())
            }
            HostCall::SecretsSet { key, value } => {
                crate::api::storage::validate_key(&key)?;
                if value.len() > 4096 {
                    return Err("Secret value exceeds 4096 bytes".into());
                }
                state.secrets.insert(key, value);
                Ok(Value::Null)
            }
            HostCall::SecretsDelete { key } => {
                crate::api::storage::validate_key(&key)?;
                Ok(Value::Bool(state.secrets.remove(&key).is_some()))
            }
            HostCall::SyntaxQuery { language, uri, .. } => {
                state.syntax_queries.push((language.clone(), uri));
                let out = state
                    .psi_query_results
                    .get(&language)
                    .cloned()
                    .unwrap_or_default();
                serde_json::to_value(out).map_err(|e| e.to_string())
            }
            HostCall::SyntaxNodeAt { language, uri, .. } => {
                state.syntax_queries.push((language.clone(), uri));
                let node = state
                    .psi_nodes
                    .get(&language)
                    .cloned()
                    .ok_or_else(|| format!("No mock PSI node for {language}"))?;
                serde_json::to_value(node).map_err(|e| e.to_string())
            }
            HostCall::SyntaxSubtree { language, uri, .. } => {
                state.syntax_queries.push((language.clone(), uri));
                let subtree = state
                    .psi_subtrees
                    .get(&language)
                    .cloned()
                    .unwrap_or_default();
                serde_json::to_value(subtree).map_err(|e| e.to_string())
            }
            HostCall::LspDefinition { path, .. } => {
                valid_path(&path)?;
                let links = state
                    .lsp_definitions
                    .get(&path)
                    .cloned()
                    .unwrap_or_default();
                serde_json::to_value(links).map_err(|e| e.to_string())
            }
            HostCall::LspReferences { path, .. } => {
                valid_path(&path)?;
                let links = state.lsp_references.get(&path).cloned().unwrap_or_default();
                serde_json::to_value(links).map_err(|e| e.to_string())
            }
            HostCall::LspHover { path, .. } => {
                valid_path(&path)?;
                let hover = state.lsp_hovers.get(&path).cloned();
                serde_json::to_value(hover).map_err(|e| e.to_string())
            }
            HostCall::LspDocumentSymbols { path } => {
                valid_path(&path)?;
                let symbols = state.lsp_symbols.get(&path).cloned().unwrap_or_default();
                serde_json::to_value(symbols).map_err(|e| e.to_string())
            }
            HostCall::SetStatusBarWidget {
                widget_id,
                state: payload,
            } => {
                let parsed: StatusBarWidgetOutput =
                    serde_json::from_value(payload.clone()).map_err(|e| e.to_string())?;
                parsed.validate()?;
                state.status_bar_widgets.push(PluginStatusBarUpdate {
                    plugin_id,
                    generation,
                    widget_id,
                    state: payload,
                });
                Ok(Value::Null)
            }
            HostCall::UpdateToolWindow { window_id, update } => {
                let parsed: ToolWindowUpdate =
                    serde_json::from_value(update).map_err(|e| e.to_string())?;
                parsed.validate()?;
                state.tool_window_updates.push(PluginToolWindowUpdate {
                    plugin_id,
                    generation,
                    window_id,
                    title: parsed.title,
                    badge: parsed.badge,
                    clear_badge: parsed.clear_badge,
                    panel: parsed.panel,
                });
                Ok(Value::Null)
            }
            HostCall::SetEditorBanner {
                extension_id,
                path,
                banners,
            } => {
                let items: Vec<EditorBannerItem> =
                    serde_json::from_value(banners).map_err(|e| e.to_string())?;
                if items.len() > 8 || items.iter().any(|item| item.validate().is_err()) {
                    return Err("Invalid editor banner items".into());
                }
                state.editor_banners.push(PluginEditorBannerUpdate {
                    plugin_id,
                    generation,
                    extension_id,
                    path,
                    banners: items,
                });
                Ok(Value::Null)
            }
        }
    }
}

impl std::fmt::Debug for MockHost {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MockHost").finish_non_exhaustive()
    }
}

/// Called by the native `host::invoke` bridge.
pub(crate) fn dispatch_json(json: &str) -> Result<String, String> {
    let inner = ACTIVE.with(|slot| slot.borrow().clone()).ok_or_else(|| {
        "Host calls require an active wasm32-wasip2 invocation or an activated MockHost".to_owned()
    })?;
    let call: HostCall = serde_json::from_str(json).map_err(|_| "Invalid host call".to_owned())?;
    MockHost { inner }.call(call)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{NotificationAction, host};
    use serde_json::json;

    struct HostCalls;

    impl Extension for HostCalls {
        fn command(_request: Request) -> Result<Response, String> {
            assert_eq!(host::read_file("src/a.txt")?, "hello");
            host::report_progress("sync", 0.5, "Halfway", true)?;
            host::write_file("generated/out.txt", "done")?;
            let response = host::post(
                "https://example.org/api",
                &[("Content-Type", "application/json")],
                "{}",
            )?;
            assert_eq!(response.status, 201);
            assert_eq!(response.body, "ok");
            let text = host::get("https://example.org/feed")?;
            assert_eq!(text, "feed");
            host::notify(
                "plugins",
                "info",
                "Synced",
                "All good",
                &[NotificationAction::new("Open", "mock.open")],
            )?;
            host::emit("mock.synced", &json!({"ok": true}))?;
            host::secret_set("token", "secret")?;
            assert_eq!(host::secret_get("token")?.as_deref(), Some("secret"));
            assert!(host::secret_delete("token")?);
            let tree = host::syntax_tree("arkts")?;
            assert_eq!(tree.len(), 1);
            host::log("finished")?;
            Ok(Response {
                message: Some("ok".into()),
                ..Response::default()
            })
        }
    }

    fn tree() -> Vec<SyntaxNode> {
        vec![SyntaxNode {
            parent: None,
            kind: "program".into(),
            field: None,
            start: 0,
            end: 3,
        }]
    }

    #[test]
    fn mock_host_serves_files_https_psi_notifications_and_settings_natively() {
        let host = MockHost::new()
            .with_dir("src")
            .with_dir("generated")
            .with_file("src/a.txt", "hello")
            .with_project(crate::api::host::Project {
                name: "Mock".into(),
                ..Default::default()
            })
            .with_settings(std::collections::BTreeMap::from([(
                "mode".to_owned(),
                json!("dev"),
            )]))
            .with_syntax_tree("arkts", tree());
        host.stub_http(
            HttpMethod::Post,
            "https://example.org/api",
            HttpResponse {
                status: 201,
                headers: BTreeMap::from([("Content-Type".into(), "text/plain".into())]),
                body: "ok".into(),
            },
        );
        host.stub_http(
            HttpMethod::Get,
            "https://example.org/feed",
            HttpResponse {
                status: 200,
                headers: BTreeMap::new(),
                body: "feed".into(),
            },
        );
        let response = host
            .run(|| {
                assert_eq!(
                    host::context().unwrap(),
                    Context {
                        plugin_id: "mock.plugin".into(),
                        generation: 1,
                        workspace: true,
                        kind: "command".into(),
                        command: String::new(),
                    }
                );
                assert_eq!(host::project().unwrap().name, "Mock");
                HostCalls::command(Request::default())
            })
            .unwrap();
        assert_eq!(response.message.as_deref(), Some("ok"));
        assert_eq!(host.file("generated/out.txt").as_deref(), Some("done"));
        assert_eq!(host.logs(), vec!["finished".to_owned()]);
        assert_eq!(host.progress().len(), 1);
        assert_eq!(host.progress()[0].task_id, "sync");
        assert_eq!(host.notifications().len(), 1);
        assert_eq!(host.notifications()[0].actions[0].command, "mock.open");
        assert_eq!(host.events()[0].topic, "mock.synced");
        assert!(host.secrets().is_empty());
        assert_eq!(
            host.syntax_queries(),
            vec![("arkts".to_owned(), None::<String>)]
        );
        assert_eq!(host.http_requests().len(), 2);
        assert!(
            host.http_requests()
                .iter()
                .any(|request| request.method == HttpMethod::Post)
        );
    }

    struct Counter;

    impl Extension for Counter {
        fn invoke_with_storage(
            request: Request,
            storage: &mut Storage,
        ) -> Result<Response, String> {
            assert_eq!(request.settings["mode"], json!("dev"));
            let count = storage.get::<u64>("count")?.unwrap_or_default() + 1;
            storage.set("count", count)?;
            Ok(Response {
                message: Some(count.to_string()),
                ..Response::default()
            })
        }
    }

    #[test]
    fn mock_host_invokes_commands_with_storage_settings_and_response_records() {
        let host = MockHost::new().with_settings(std::collections::BTreeMap::from([(
            "mode".to_owned(),
            json!("dev"),
        )]));
        let first = host
            .run_command::<Counter>("demo.count", Request::default())
            .unwrap();
        let second = host
            .run_command::<Counter>("demo.count", Request::default())
            .unwrap();
        assert_eq!(first.message.as_deref(), Some("1"));
        assert_eq!(second.message.as_deref(), Some("2"));
        assert_eq!(host.storage()["count"], json!(2));
        let invocations = host.invocations();
        assert_eq!(invocations.len(), 2);
        assert_eq!(invocations[0].command(), "demo.count");
        assert_eq!(
            invocations[1].response().unwrap().message.as_deref(),
            Some("2")
        );
        assert_eq!(host.command_responses().len(), 2);
    }

    #[test]
    fn mock_host_records_dynamic_context_and_rejects_reserved_keys() {
        let mock = MockHost::new();
        mock.run(|| host::set_context("demo.ready", true)).unwrap();
        mock.run(|| host::set_context("demo.phase", "beta"))
            .unwrap();
        assert_eq!(
            mock.context_values().get("demo.ready"),
            Some(&ContextValue::Bool(true))
        );
        assert_eq!(
            mock.context_values().get("demo.phase"),
            Some(&ContextValue::String("beta".into()))
        );
        assert!(
            mock.run(|| host::set_context("workspace.open", true))
                .is_err()
        );
        assert!(mock.run(|| host::set_context("os", "linux")).is_err());
        let configured = MockHost::new().with_context_value("demo.ready", true);
        assert_eq!(
            configured.context_values().get("demo.ready"),
            Some(&ContextValue::Bool(true))
        );
    }

    #[test]
    fn mock_host_dispatch_requires_activation_and_restores_previous_host() {
        assert!(host::context().is_err());
        let first = MockHost::new();
        let second = MockHost::new();
        first.run(|| {
            let _guard = second.activate();
            assert!(host::context().is_ok());
            drop(_guard);
            assert_eq!(host::context().unwrap().plugin_id, "mock.plugin");
        });
    }
}
