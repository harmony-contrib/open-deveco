//! Versioned host-call messages shared by a guest SDK and its embedding host.
//! Authorization, plugin identity and the workspace root always come from the host.

use super::condition::ContextValue;
use super::ui::{EditorBannerItem, ToolWindowBadge};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::Value;
use std::collections::BTreeMap;

/// Additional scopes declared by an extension. Paths use forward slashes and
/// name directories relative to the current workspace. Hosts are exact DNS names.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct HostOptions {
    pub persistent: bool,
    pub read: Vec<String>,
    pub write: Vec<String>,
    pub hosts: Vec<String>,
}

/// Metadata for the current invocation. Contains no absolute paths.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Context {
    pub plugin_id: String,
    pub generation: u64,
    pub workspace: bool,
    pub kind: String,
    pub command: String,
}

/// One visible child of a directory. The name is relative to its parent.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DirEntry {
    pub name: String,
    pub is_dir: bool,
}

/// A notification for the embedding application. The host fills in the sender
/// and generation. Receivers should drop notifications from retired generations.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HostEvent {
    pub plugin_id: String,
    pub generation: u64,
    pub topic: String,
    pub data: Value,
}

/// Groups accepted by `host::notify`. The IDE maps them to notification filters.
pub const NOTIFICATION_GROUPS: [&str; 8] = [
    "general",
    "build",
    "toolchain",
    "git",
    "device",
    "debug",
    "learn",
    "plugins",
];

/// Notification severities accepted by `host::notify`.
pub const NOTIFICATION_SEVERITIES: [&str; 4] = ["info", "success", "warning", "error"];

/// A button shown on a plugin notification. The command must be declared by
/// the notifying plugin and is revalidated when the user presses it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct NotificationAction {
    pub title: String,
    pub command: String,
}

impl NotificationAction {
    pub fn new(title: impl Into<String>, command: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            command: command.into(),
        }
    }
}

impl<'de> Deserialize<'de> for NotificationAction {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Full {
            #[serde(default)]
            title: Option<String>,
            command: String,
        }
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Raw {
            Command(String),
            Full(Full),
        }
        match Raw::deserialize(deserializer)? {
            Raw::Command(command) => Ok(Self {
                title: command.clone(),
                command,
            }),
            Raw::Full(Full { title, command }) => Ok(Self {
                title: title
                    .filter(|title| !title.is_empty())
                    .unwrap_or_else(|| command.clone()),
                command,
            }),
        }
    }
}

/// Restricted HTTPS request method. No other verb or automatic redirect is allowed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum HttpMethod {
    Get,
    Post,
    Put,
    Delete,
}

impl HttpMethod {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Get => "GET",
            Self::Post => "POST",
            Self::Put => "PUT",
            Self::Delete => "DELETE",
        }
    }
}

impl std::fmt::Display for HttpMethod {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

impl std::str::FromStr for HttpMethod {
    type Err = String;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value.to_ascii_uppercase().as_str() {
            "GET" => Ok(Self::Get),
            "POST" => Ok(Self::Post),
            "PUT" => Ok(Self::Put),
            "DELETE" => Ok(Self::Delete),
            _ => Err("Expected one of GET, POST, PUT or DELETE".into()),
        }
    }
}

impl Serialize for HttpMethod {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for HttpMethod {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = String::deserialize(deserializer)?;
        value.parse().map_err(serde::de::Error::custom)
    }
}

/// Bounded response returned by `host::request`. Bodies are UTF-8 text; use
/// `host::download` for binary GET responses.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HttpResponse {
    pub status: u16,
    pub headers: BTreeMap<String, String>,
    pub body: String,
}

/// A background task progress snapshot delivered to the IDE status bar.
/// `active` becomes false when the invocation exits or is cancelled.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PluginTaskUpdate {
    pub plugin_id: String,
    pub generation: u64,
    pub task_id: String,
    pub fraction: f32,
    pub message: String,
    pub cancellable: bool,
    pub active: bool,
}

/// A notification accepted by the host for presentation in the IDE.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginNotification {
    pub plugin_id: String,
    pub generation: u64,
    pub group: String,
    pub severity: String,
    pub title: String,
    pub body: String,
    pub actions: Vec<NotificationAction>,
}

/// Live update to a contributed `ui.statusBarWidget` pushed via host API.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PluginStatusBarUpdate {
    pub plugin_id: String,
    pub generation: u64,
    pub widget_id: String,
    pub state: Value,
}

/// Live badge or content update for a contributed `ui.toolWindow`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PluginToolWindowUpdate {
    pub plugin_id: String,
    pub generation: u64,
    pub window_id: String,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub badge: Option<ToolWindowBadge>,
    #[serde(default)]
    pub clear_badge: bool,
    #[serde(default)]
    pub panel: Option<Value>,
}

/// Live top-of-editor banners pushed for an extension contribution and optional workspace path.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginEditorBannerUpdate {
    pub plugin_id: String,
    pub generation: u64,
    pub extension_id: String,
    #[serde(default)]
    pub path: Option<String>,
    pub banners: Vec<EditorBannerItem>,
}

/// Host UI requests drained by the embedding application. The host fills in
/// plugin identity and generation; callers never supply either field.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum PluginUiEvent {
    Task(PluginTaskUpdate),
    Notification(PluginNotification),
    StatusBarWidget(PluginStatusBarUpdate),
    ToolWindow(PluginToolWindowUpdate),
    EditorBanner(PluginEditorBannerUpdate),
}

/// Wire payload of the optional `host-call-v1` import. Successful replies
/// encode the method's return type as JSON. Errors use the WIT error arm.
#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "camelCase", deny_unknown_fields)]
pub enum HostCall {
    Context {},
    Project {},
    SyntaxTree {
        language: String,
    },
    DocumentSyntaxTree {
        language: String,
        uri: String,
    },
    SyntaxQuery {
        language: String,
        #[serde(default)]
        uri: Option<String>,
        query: String,
        #[serde(default)]
        start: Option<usize>,
        #[serde(default)]
        end: Option<usize>,
        #[serde(default)]
        include_unnamed: bool,
        #[serde(default)]
        include_trivia: bool,
        #[serde(default)]
        max_matches: Option<u32>,
    },
    SyntaxNodeAt {
        language: String,
        #[serde(default)]
        uri: Option<String>,
        offset: usize,
        #[serde(default)]
        include_unnamed: bool,
        #[serde(default)]
        include_trivia: bool,
    },
    SyntaxSubtree {
        language: String,
        #[serde(default)]
        uri: Option<String>,
        #[serde(default)]
        node_id: Option<u64>,
        #[serde(default)]
        start: Option<usize>,
        #[serde(default)]
        end: Option<usize>,
        #[serde(default)]
        depth: Option<u32>,
        #[serde(default)]
        include_unnamed: bool,
        #[serde(default)]
        include_trivia: bool,
        #[serde(default)]
        max_nodes: Option<u32>,
    },
    LspDefinition {
        path: String,
        line: u32,
        character: u32,
    },
    LspReferences {
        path: String,
        line: u32,
        character: u32,
        #[serde(default)]
        include_declaration: bool,
    },
    LspHover {
        path: String,
        line: u32,
        character: u32,
    },
    LspDocumentSymbols {
        path: String,
    },
    Log {
        message: String,
    },
    ListDir {
        path: String,
    },
    ReadFile {
        path: String,
    },
    WriteFile {
        path: String,
        text: String,
    },
    Download {
        url: String,
    },
    Emit {
        topic: String,
        data: Value,
    },
    /// Publish a context value visible to `when`/`enable_when` predicates.
    /// Requires `host.context`; built-in host key namespaces are rejected.
    SetContext {
        key: String,
        value: ContextValue,
    },
    ReportProgress {
        task_id: String,
        fraction: f32,
        message: String,
        cancellable: bool,
    },
    Notify {
        group: String,
        severity: String,
        title: String,
        body: String,
        #[serde(default)]
        actions: Vec<NotificationAction>,
    },
    Http {
        method: HttpMethod,
        url: String,
        #[serde(default)]
        headers: BTreeMap<String, String>,
        #[serde(default)]
        body: Option<String>,
    },
    SecretsGet {
        key: String,
    },
    SecretsSet {
        key: String,
        value: String,
    },
    SecretsDelete {
        key: String,
    },
    SetStatusBarWidget {
        widget_id: String,
        state: Value,
    },
    UpdateToolWindow {
        window_id: String,
        update: Value,
    },
    SetEditorBanner {
        extension_id: String,
        #[serde(default)]
        path: Option<String>,
        banners: Value,
    },
}

/// A named syntax node in the current document. The root has no parent.
/// Every other parent indexes an earlier element in the same snapshot.
/// Ranges are UTF-8 byte offsets with an exclusive end.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyntaxNode {
    pub parent: Option<u32>,
    pub kind: String,
    pub field: Option<String>,
    pub start: usize,
    pub end: usize,
}

impl SyntaxNode {
    /// Slice the original request's text, without copying it into every node.
    pub fn text<'a>(&self, source: &'a str) -> Option<&'a str> {
        source.get(self.start..self.end)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SyntaxQueryOptions {
    pub query: String,
    #[serde(default)]
    pub start: Option<usize>,
    #[serde(default)]
    pub end: Option<usize>,
    #[serde(default)]
    pub include_unnamed: bool,
    #[serde(default)]
    pub include_trivia: bool,
    #[serde(default)]
    pub max_matches: Option<u32>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SyntaxNodeAtOptions {
    pub offset: usize,
    #[serde(default)]
    pub include_unnamed: bool,
    #[serde(default)]
    pub include_trivia: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SyntaxSubtreeOptions {
    #[serde(default)]
    pub node_id: Option<u64>,
    #[serde(default)]
    pub start: Option<usize>,
    #[serde(default)]
    pub end: Option<usize>,
    #[serde(default)]
    pub depth: Option<u32>,
    #[serde(default)]
    pub include_unnamed: bool,
    #[serde(default)]
    pub include_trivia: bool,
    #[serde(default)]
    pub max_nodes: Option<u32>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PsiNodeInfo {
    pub id: u64,
    pub parent: Option<u32>,
    pub kind: String,
    pub field: Option<String>,
    pub named: bool,
    pub is_error: bool,
    pub is_missing: bool,
    pub start: usize,
    pub end: usize,
    pub child_count: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
}

impl PsiNodeInfo {
    pub fn slice<'a>(&self, source: &'a str) -> Option<&'a str> {
        source.get(self.start..self.end)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PsiQueryCapture {
    pub name: String,
    pub node: PsiNodeInfo,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PsiQueryMatch {
    pub pattern_index: u32,
    pub captures: Vec<PsiQueryCapture>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PsiQueryResult {
    pub matches: Vec<PsiQueryMatch>,
    pub truncated: bool,
    pub match_limit_hit: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PsiSubtree {
    pub nodes: Vec<PsiNodeInfo>,
    pub truncated: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LspPoint {
    pub line: u32,
    pub character: u32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LspSpan {
    pub start: LspPoint,
    pub end: LspPoint,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LspTargetLocation {
    pub path: String,
    pub range: LspSpan,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LspHoverResult {
    pub contents: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub range: Option<LspSpan>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LspSymbolEntry {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    pub kind: String,
    pub range: LspSpan,
    pub selection_range: LspSpan,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub children: Vec<LspSymbolEntry>,
}

/// Host semantic bridge for `lsp.read`. Implementations must query only
/// built-in language servers / local indexes and reject reentrant plugin calls.
pub trait LspReadBridge: Send + Sync {
    fn definition(
        &self,
        plugin_id: &str,
        workspace: &std::path::Path,
        rel_path: &str,
        position: LspPoint,
    ) -> Result<Vec<LspTargetLocation>, String>;

    fn references(
        &self,
        plugin_id: &str,
        workspace: &std::path::Path,
        rel_path: &str,
        position: LspPoint,
        include_declaration: bool,
    ) -> Result<Vec<LspTargetLocation>, String>;

    fn hover(
        &self,
        plugin_id: &str,
        workspace: &std::path::Path,
        rel_path: &str,
        position: LspPoint,
    ) -> Result<Option<LspHoverResult>, String>;

    fn document_symbols(
        &self,
        plugin_id: &str,
        workspace: &std::path::Path,
        rel_path: &str,
    ) -> Result<Vec<LspSymbolEntry>, String>;
}

/// An in-memory project summary. Roots, paths, toolchain settings and signing
/// configuration are deliberately absent from the cross-boundary type.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Project {
    pub name: String,
    pub bundle_name: Option<String>,
    pub modules: Vec<ProjectModule>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectModule {
    pub name: String,
    pub kind: String,
    pub targets: Vec<String>,
    pub abilities: Vec<String>,
    pub device_types: Vec<String>,
    pub compile_sdk_version: Option<String>,
    pub compatible_sdk_version: Option<String>,
}

#[cfg(feature = "ide")]
impl From<&crate::ProjectInfo> for Project {
    fn from(project: &crate::ProjectInfo) -> Self {
        use crate::ModuleKind;
        Self {
            name: project.name.clone(),
            bundle_name: project.bundle_name.clone(),
            modules: project
                .modules
                .iter()
                .map(|m| {
                    // The plugin ABI exposes one SDK pair per module.
                    let product = project
                        .products
                        .iter()
                        .find(|p| m.targets.iter().any(|t| t.applies_to(&p.name)));
                    ProjectModule {
                        name: m.name.clone(),
                        kind: match m.kind {
                            ModuleKind::Entry => "entry",
                            ModuleKind::Feature => "feature",
                            ModuleKind::Har => "har",
                            ModuleKind::Hsp => "hsp",
                        }
                        .into(),
                        targets: m.targets.iter().map(|t| t.name.clone()).collect(),
                        abilities: m.abilities.clone(),
                        device_types: m.device_types.clone(),
                        compile_sdk_version: product.and_then(|p| p.compile_sdk_version.clone()),
                        compatible_sdk_version: product
                            .and_then(|p| p.compatible_sdk_version.clone()),
                    }
                })
                .collect(),
        }
    }
}
