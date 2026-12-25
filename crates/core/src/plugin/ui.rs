//! Declarative plugin UI v2 virtual widget tree, incremental patches, and event payloads.
//! Host-rendered using native widgets with no HTML, scripts, or direct host access.
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Top-level v2 declarative panel payload.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PanelV2 {
    #[serde(default = "default_version")]
    pub version: u8,
    #[serde(default)]
    pub title: String,
    pub root: WidgetNode,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub actions: Vec<String>,
}

fn default_version() -> u8 {
    2
}

impl PanelV2 {
    pub fn new(title: impl Into<String>, root: WidgetNode) -> Self {
        Self {
            version: 2,
            title: title.into(),
            root,
            actions: Vec::new(),
        }
    }

    pub fn action(mut self, command: impl Into<String>) -> Self {
        self.actions.push(command.into());
        self
    }

    /// Apply an incremental patch directly to this panel's widget tree.
    pub fn apply_patch(&mut self, patch: &UiPatch) -> usize {
        apply_patch(&mut self.root, patch)
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SplitOrientation {
    #[default]
    Horizontal,
    Vertical,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BadgeTone {
    #[default]
    Neutral,
    Info,
    Success,
    Warning,
    Error,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TabItem {
    pub id: String,
    pub title: String,
    pub content: WidgetNode,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TreeNode {
    pub id: String,
    pub label: String,
    #[serde(default)]
    pub detail: String,
    #[serde(default)]
    pub expanded: bool,
    #[serde(default)]
    pub lazy: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub actions: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub children: Vec<TreeNode>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TableColumn {
    pub id: String,
    pub title: String,
    #[serde(default = "default_true")]
    pub sortable: bool,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TableRow {
    pub id: String,
    pub cells: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum FieldKind {
    Text,
    Boolean,
    Enum {
        options: Vec<String>,
    },
    Number {
        #[serde(default)]
        min: Option<f64>,
        #[serde(default)]
        max: Option<f64>,
        #[serde(default)]
        step: Option<f64>,
    },
    Slider {
        min: f64,
        max: f64,
        #[serde(default)]
        step: Option<f64>,
    },
    Color,
    Path {
        #[serde(default)]
        directory: bool,
    },
    Multiline,
    Secret,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FormField {
    pub id: String,
    pub label: String,
    #[serde(default)]
    pub description: String,
    pub kind: FieldKind,
    #[serde(default)]
    pub value: Value,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum WidgetNode {
    Column {
        #[serde(default)]
        id: String,
        #[serde(default)]
        children: Vec<WidgetNode>,
    },
    Row {
        #[serde(default)]
        id: String,
        #[serde(default)]
        children: Vec<WidgetNode>,
    },
    Split {
        #[serde(default)]
        id: String,
        #[serde(default)]
        orientation: SplitOrientation,
        #[serde(default = "default_ratio")]
        ratio: f32,
        first: Box<WidgetNode>,
        second: Box<WidgetNode>,
    },
    Tabs {
        #[serde(default)]
        id: String,
        #[serde(default)]
        tabs: Vec<TabItem>,
        #[serde(default)]
        active: usize,
    },
    Toolbar {
        #[serde(default)]
        id: String,
        #[serde(default)]
        children: Vec<WidgetNode>,
    },
    Collapsible {
        #[serde(default)]
        id: String,
        title: String,
        #[serde(default = "default_true")]
        expanded: bool,
        #[serde(default)]
        children: Vec<WidgetNode>,
    },
    Text {
        #[serde(default)]
        id: String,
        text: String,
    },
    Heading {
        #[serde(default)]
        id: String,
        text: String,
    },
    KeyValue {
        #[serde(default)]
        id: String,
        label: String,
        value: String,
    },
    Badge {
        #[serde(default)]
        id: String,
        label: String,
        #[serde(default)]
        tone: BadgeTone,
    },
    ProgressBar {
        #[serde(default)]
        id: String,
        #[serde(default)]
        value: f32,
        #[serde(default)]
        label: String,
        #[serde(default)]
        indeterminate: bool,
    },
    CodeBlock {
        #[serde(default)]
        id: String,
        code: String,
        #[serde(default)]
        language: String,
    },
    DiffView {
        #[serde(default)]
        id: String,
        #[serde(default)]
        title: String,
        before: String,
        after: String,
    },
    Markdown {
        #[serde(default)]
        id: String,
        content: String,
    },
    Button {
        #[serde(default)]
        id: String,
        label: String,
        #[serde(default)]
        command: String,
        #[serde(default)]
        disabled: bool,
    },
    SearchInput {
        #[serde(default)]
        id: String,
        #[serde(default)]
        value: String,
        #[serde(default)]
        placeholder: String,
        #[serde(default)]
        command: String,
    },
    TreeView {
        #[serde(default)]
        id: String,
        #[serde(default)]
        nodes: Vec<TreeNode>,
        #[serde(default)]
        on_expand: Option<String>,
        #[serde(default)]
        on_select: Option<String>,
    },
    DataTable {
        #[serde(default)]
        id: String,
        #[serde(default)]
        columns: Vec<TableColumn>,
        #[serde(default)]
        rows: Vec<TableRow>,
        #[serde(default)]
        sort_column: Option<String>,
        #[serde(default)]
        sort_descending: bool,
        #[serde(default)]
        on_sort: Option<String>,
        #[serde(default)]
        on_select: Option<String>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        context_actions: Vec<String>,
    },
    Input {
        #[serde(default)]
        id: String,
        field: FormField,
    },
}

fn default_ratio() -> f32 {
    0.35
}

impl WidgetNode {
    pub fn id(&self) -> &str {
        match self {
            Self::Column { id, .. }
            | Self::Row { id, .. }
            | Self::Split { id, .. }
            | Self::Tabs { id, .. }
            | Self::Toolbar { id, .. }
            | Self::Collapsible { id, .. }
            | Self::Text { id, .. }
            | Self::Heading { id, .. }
            | Self::KeyValue { id, .. }
            | Self::Badge { id, .. }
            | Self::ProgressBar { id, .. }
            | Self::CodeBlock { id, .. }
            | Self::DiffView { id, .. }
            | Self::Markdown { id, .. }
            | Self::Button { id, .. }
            | Self::SearchInput { id, .. }
            | Self::TreeView { id, .. }
            | Self::DataTable { id, .. }
            | Self::Input { id, .. } => id,
        }
    }
}

/// Incremental UI state patch addressed by stable node IDs.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct UiPatch {
    pub ops: Vec<PatchOp>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum PatchOp {
    ReplaceNode {
        id: String,
        node: WidgetNode,
    },
    UpdateText {
        id: String,
        text: String,
    },
    SetProgress {
        id: String,
        value: f32,
        #[serde(default)]
        label: Option<String>,
    },
    SetExpanded {
        id: String,
        expanded: bool,
    },
    SetTreeChildren {
        id: String,
        node_id: String,
        children: Vec<TreeNode>,
    },
    SetTableRows {
        id: String,
        rows: Vec<TableRow>,
    },
    AppendChild {
        parent_id: String,
        node: WidgetNode,
    },
    RemoveNode {
        id: String,
    },
}

/// Structured event routed from a rendered v2 widget back to its plugin.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum UiEvent {
    Click {
        id: String,
    },
    DoubleClick {
        id: String,
    },
    Sort {
        id: String,
        column: String,
        descending: bool,
    },
    InputChange {
        id: String,
        value: Value,
    },
    TreeExpand {
        id: String,
        node_id: String,
    },
    TreeSelect {
        id: String,
        node_id: String,
    },
    TableSelect {
        id: String,
        row_id: String,
    },
}

/// Apply all operations in `patch` to `root`, returning the count of matched operations.
pub fn apply_patch(root: &mut WidgetNode, patch: &UiPatch) -> usize {
    let mut applied = 0;
    for op in &patch.ops {
        if apply_op(root, op) {
            applied += 1;
        }
    }
    applied
}

fn apply_op(node: &mut WidgetNode, op: &PatchOp) -> bool {
    match op {
        PatchOp::ReplaceNode { id, node: next } if node.id() == id => {
            *node = next.clone();
            return true;
        }
        PatchOp::UpdateText { id, text } if node.id() == id => match node {
            WidgetNode::Text { text: cur, .. } | WidgetNode::Heading { text: cur, .. } => {
                cur.clone_from(text);
                return true;
            }
            WidgetNode::Markdown { content, .. } => {
                content.clone_from(text);
                return true;
            }
            WidgetNode::CodeBlock { code, .. } => {
                code.clone_from(text);
                return true;
            }
            WidgetNode::Badge { label, .. } | WidgetNode::Button { label, .. } => {
                label.clone_from(text);
                return true;
            }
            WidgetNode::KeyValue { value, .. } => {
                value.clone_from(text);
                return true;
            }
            _ => {}
        },
        PatchOp::SetProgress { id, value, label } if node.id() == id => {
            if let WidgetNode::ProgressBar {
                value: cur,
                label: cur_label,
                indeterminate,
                ..
            } = node
            {
                *cur = value.clamp(0.0, 100.0);
                *indeterminate = false;
                if let Some(next_label) = label {
                    cur_label.clone_from(next_label);
                }
                return true;
            }
        }
        PatchOp::SetExpanded { id, expanded } if node.id() == id => {
            if let WidgetNode::Collapsible { expanded: cur, .. } = node {
                *cur = *expanded;
                return true;
            }
        }
        PatchOp::SetTreeChildren {
            id,
            node_id,
            children,
        } if node.id() == id => {
            if let WidgetNode::TreeView { nodes, .. } = node {
                return update_tree_children(nodes, node_id, children);
            }
        }
        PatchOp::SetTableRows { id, rows } if node.id() == id => {
            if let WidgetNode::DataTable { rows: cur, .. } = node {
                cur.clone_from(rows);
                return true;
            }
        }
        PatchOp::AppendChild {
            parent_id,
            node: child,
        } if node.id() == parent_id => match node {
            WidgetNode::Column { children, .. }
            | WidgetNode::Row { children, .. }
            | WidgetNode::Toolbar { children, .. }
            | WidgetNode::Collapsible { children, .. } => {
                children.push(child.clone());
                return true;
            }
            _ => {}
        },
        PatchOp::RemoveNode { id } => match node {
            WidgetNode::Column { children, .. }
            | WidgetNode::Row { children, .. }
            | WidgetNode::Toolbar { children, .. }
            | WidgetNode::Collapsible { children, .. } => {
                let before = children.len();
                children.retain(|c| c.id() != id);
                if children.len() != before {
                    return true;
                }
            }
            _ => {}
        },
        _ => {}
    }

    match node {
        WidgetNode::Column { children, .. }
        | WidgetNode::Row { children, .. }
        | WidgetNode::Toolbar { children, .. }
        | WidgetNode::Collapsible { children, .. } => children.iter_mut().any(|c| apply_op(c, op)),
        WidgetNode::Split { first, second, .. } => apply_op(first, op) || apply_op(second, op),
        WidgetNode::Tabs { tabs, .. } => tabs.iter_mut().any(|t| apply_op(&mut t.content, op)),
        _ => false,
    }
}

fn update_tree_children(nodes: &mut [TreeNode], target: &str, children: &[TreeNode]) -> bool {
    for node in nodes {
        if node.id == target {
            node.children = children.to_vec();
            node.expanded = true;
            node.lazy = false;
            return true;
        }
        if update_tree_children(&mut node.children, target, children) {
            return true;
        }
    }
    false
}

const MAX_TOOLTIP: usize = 512;

fn control(text: &str, allow_layout: bool) -> bool {
    text.chars()
        .any(|ch| ch.is_control() && !(allow_layout && matches!(ch, '\n' | '\r' | '\t')))
}

fn safe_relative_path(path: &str, allow_empty: bool) -> bool {
    (allow_empty || !path.is_empty())
        && path.len() <= 512
        && !path.starts_with('/')
        && !path.contains(['\\', ':'])
        && !control(path, false)
        && path
            .split('/')
            .all(|part| !part.is_empty() && part != "." && part != "..")
}

fn valid_icon(icon: &str) -> bool {
    icon.is_empty()
        || (icon.len() <= 64
            && icon.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
            && icon.bytes().next().is_some_and(|b| b.is_ascii_alphabetic()))
}

fn valid_color(color: &str) -> bool {
    color.is_empty()
        || (color.len() == 7
            && color.starts_with('#')
            && color[1..].bytes().all(|b| b.is_ascii_hexdigit()))
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ProjectViewDecoratorConfig {
    /// Workspace-relative path prefixes. Empty matches every node.
    pub paths: Vec<String>,
    /// Lowercase file extensions without a dot. Empty matches all extensions.
    pub extensions: Vec<String>,
    /// Exact file or directory names. Empty matches every name.
    pub filenames: Vec<String>,
}

impl ProjectViewDecoratorConfig {
    pub fn validate(&self) -> Result<(), String> {
        if self.paths.len() > 32
            || self.extensions.len() > 32
            || self.filenames.len() > 32
            || self
                .paths
                .iter()
                .any(|path| !safe_relative_path(path, false))
            || self.extensions.iter().any(|ext| {
                ext.is_empty()
                    || ext.len() > 64
                    || !ext
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
            })
            || self.filenames.iter().any(|name| {
                name.is_empty()
                    || name.len() > 128
                    || name.contains(['/', '\\'])
                    || control(name, false)
            })
        {
            return Err("Invalid ui.projectViewDecorator selectors".into());
        }
        Ok(())
    }

    /// Whether this decorator applies to a tree node. All declared selector
    /// families must match; an empty family is unrestricted.
    pub fn matches(&self, node: &ProjectViewNode) -> bool {
        let path = node.path.trim_start_matches('/');
        let filename = path.rsplit('/').next().unwrap_or(&node.name);
        let extension = node.extension.trim_start_matches('.').to_ascii_lowercase();
        (self.paths.is_empty()
            || self.paths.iter().any(|prefix| {
                let prefix = prefix.trim_end_matches('/');
                path == prefix || path.starts_with(&format!("{prefix}/"))
            }))
            && (self.extensions.is_empty()
                || (!node.is_dir
                    && self
                        .extensions
                        .iter()
                        .any(|ext| ext.eq_ignore_ascii_case(&extension))))
            && (self.filenames.is_empty()
                || self
                    .filenames
                    .iter()
                    .any(|name| name == filename || name == &node.name))
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ProjectViewNode {
    pub id: String,
    pub name: String,
    pub path: String,
    pub is_dir: bool,
    pub extension: String,
}

impl ProjectViewNode {
    pub fn from_path(id: impl Into<String>, path: &str, is_dir: bool) -> Self {
        let path = path.trim_start_matches('/').to_owned();
        let name = path
            .rsplit('/')
            .next()
            .filter(|name| !name.is_empty())
            .unwrap_or(path.as_str())
            .to_owned();
        let extension = if is_dir {
            String::new()
        } else {
            std::path::Path::new(&name)
                .extension()
                .and_then(|ext| ext.to_str())
                .unwrap_or_default()
                .to_ascii_lowercase()
        };
        Self {
            id: id.into(),
            name,
            path,
            is_dir,
            extension,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct NodeDecoration {
    /// Node ID from the request.
    pub node: String,
    /// Grey or colored trailing text, e.g. a module version.
    pub suffix: String,
    /// Short trailing badge rendered next to the suffix.
    pub badge: String,
    /// Optional `#RRGGBB` foreground color for the node name.
    pub color: String,
    /// Optional `#RRGGBB` tint for the badge.
    pub badge_color: String,
    /// Tooltip text; may span lines.
    pub tooltip: String,
}

impl NodeDecoration {
    pub fn validate(&self) -> Result<(), String> {
        if self.node.is_empty()
            || self.node.len() > 512
            || control(&self.node, false)
            || self.suffix.len() > 64
            || control(&self.suffix, false)
            || self.badge.len() > 16
            || control(&self.badge, false)
            || self.tooltip.len() > MAX_TOOLTIP
            || control(&self.tooltip, true)
            || !valid_color(&self.color)
            || !valid_color(&self.badge_color)
        {
            return Err("Invalid project view decoration".into());
        }
        Ok(())
    }

    pub fn is_empty(&self) -> bool {
        self.suffix.is_empty()
            && self.badge.is_empty()
            && self.color.is_empty()
            && self.badge_color.is_empty()
            && self.tooltip.is_empty()
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ProjectViewDecorationResponse {
    pub decorations: Vec<NodeDecoration>,
}

impl ProjectViewDecorationResponse {
    /// Keep only the first valid decoration for each requested node. Unknown
    /// nodes and malformed entries are dropped instead of failing the batch.
    pub fn accepted(self, requested: &[ProjectViewNode]) -> Vec<NodeDecoration> {
        let allowed: std::collections::HashSet<&str> =
            requested.iter().map(|node| node.id.as_str()).collect();
        let mut seen = std::collections::HashSet::new();
        self.decorations
            .into_iter()
            .take(256)
            .filter(|decoration| {
                !decoration.is_empty()
                    && allowed.contains(decoration.node.as_str())
                    && seen.insert(decoration.node.clone())
                    && decoration.validate().is_ok()
            })
            .collect()
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TreeProviderMode {
    /// Contribute virtual children under existing project tree nodes.
    #[default]
    Virtual,
    /// Register an independent tree view in the explorer header menu.
    View,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct TreeProviderConfig {
    pub title: String,
    pub icon: String,
    pub mode: TreeProviderMode,
}

impl TreeProviderConfig {
    pub fn validate(&self) -> Result<(), String> {
        if self.title.len() > 64
            || control(&self.title, false)
            || !valid_icon(&self.icon)
            || (self.mode == TreeProviderMode::View && self.title.trim().is_empty())
        {
            return Err("Invalid ui.treeProvider configuration".into());
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct TreeProviderParent {
    pub id: String,
    pub name: String,
    pub path: String,
    pub depth: usize,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ProviderTreeNode {
    pub id: String,
    pub name: String,
    /// Parent node ID from the request, or `None` for a custom view root.
    pub parent: Option<String>,
    pub is_dir: bool,
    /// Optional workspace-relative file path opened on activation.
    pub path: String,
    /// Optional plugin command dispatched on activation.
    pub command: String,
    pub icon: String,
    pub suffix: String,
    pub badge: String,
    pub color: String,
    pub tooltip: String,
}

impl ProviderTreeNode {
    pub fn validate(&self) -> Result<(), String> {
        if self.id.is_empty()
            || self.id.len() > 128
            || control(&self.id, false)
            || self.name.trim().is_empty()
            || self.name.len() > 128
            || control(&self.name, false)
            || self
                .parent
                .as_deref()
                .is_some_and(|parent| parent.len() > 256 || control(parent, false))
            || (!self.path.is_empty() && !safe_relative_path(&self.path, false))
            || self.command.len() > 256
            || control(&self.command, false)
            || !valid_icon(&self.icon)
            || self.suffix.len() > 64
            || control(&self.suffix, false)
            || self.badge.len() > 16
            || control(&self.badge, false)
            || self.tooltip.len() > MAX_TOOLTIP
            || control(&self.tooltip, true)
            || !valid_color(&self.color)
        {
            return Err("Invalid tree provider node".into());
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct TreeProviderResponse {
    pub nodes: Vec<ProviderTreeNode>,
}

impl TreeProviderResponse {
    /// Accept nodes whose parent was requested, root nodes for custom views,
    /// or children of another node in the same response (nested virtual rows).
    pub fn accepted(self, parents: &[TreeProviderParent], limit: usize) -> Vec<ProviderTreeNode> {
        let allowed: std::collections::HashSet<&str> =
            parents.iter().map(|parent| parent.id.as_str()).collect();
        let limit = limit.min(256);
        let local: std::collections::HashSet<String> = self
            .nodes
            .iter()
            .take(limit)
            .map(|node| node.id.clone())
            .collect();
        let mut seen = std::collections::HashSet::new();
        self.nodes
            .into_iter()
            .take(limit)
            .filter(|node| {
                let parent_ok = match &node.parent {
                    Some(parent) => allowed.contains(parent.as_str()) || local.contains(parent),
                    None => parents.iter().any(|p| p.id.is_empty()),
                };
                parent_ok
                    && seen.insert((node.parent.clone(), node.id.clone()))
                    && node.validate().is_ok()
            })
            .collect()
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SearchEverywhereMode {
    /// Register a dedicated result tab.
    #[default]
    Tab,
    /// Merge contributed hits into the All tab.
    All,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct SearchEverywhereConfig {
    pub title: String,
    pub mode: SearchEverywhereMode,
    pub icon: String,
}

impl SearchEverywhereConfig {
    pub fn validate(&self) -> Result<(), String> {
        if self.title.len() > 64
            || control(&self.title, false)
            || !valid_icon(&self.icon)
            || (self.mode == SearchEverywhereMode::Tab && self.title.trim().is_empty())
        {
            return Err("Invalid ui.searchEverywhere configuration".into());
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct SearchEverywhereItem {
    pub title: String,
    pub subtitle: String,
    /// Workspace-relative file path for preview/jump.
    pub path: String,
    /// One-based line and column in the target file.
    pub line: u32,
    pub column: u32,
    /// Optional command declared by the contributing plugin.
    pub command: String,
    pub icon: String,
}

impl SearchEverywhereItem {
    pub fn validate(&self) -> Result<(), String> {
        if self.title.trim().is_empty()
            || self.title.len() > 200
            || control(&self.title, false)
            || self.subtitle.len() > 300
            || control(&self.subtitle, false)
            || (!self.path.is_empty() && !safe_relative_path(&self.path, false))
            || self.line > 10_000_000
            || self.column > 1_000_000
            || (self.path.is_empty() && self.command.is_empty())
            || self.command.len() > 256
            || control(&self.command, false)
            || !valid_icon(&self.icon)
        {
            return Err("Invalid Search Everywhere item".into());
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct SearchEverywhereResponse {
    pub results: Vec<SearchEverywhereItem>,
}

impl SearchEverywhereResponse {
    pub fn accepted(self, limit: usize) -> Vec<SearchEverywhereItem> {
        self.results
            .into_iter()
            .take(limit.min(64))
            .filter(|item| item.validate().is_ok())
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn serializes_complex_v2_tree_and_applies_incremental_patches() {
        let mut panel = PanelV2::new(
            "Inspector",
            WidgetNode::Split {
                id: "split".into(),
                orientation: SplitOrientation::Horizontal,
                ratio: 0.35,
                first: Box::new(WidgetNode::TreeView {
                    id: "tree".into(),
                    nodes: vec![TreeNode {
                        id: "root".into(),
                        label: "src".into(),
                        detail: String::new(),
                        expanded: false,
                        lazy: true,
                        actions: vec!["open".into()],
                        children: Vec::new(),
                    }],
                    on_expand: Some("plugin.expand".into()),
                    on_select: Some("plugin.select".into()),
                }),
                second: Box::new(WidgetNode::Column {
                    id: "right".into(),
                    children: vec![
                        WidgetNode::ProgressBar {
                            id: "prog".into(),
                            value: 10.0,
                            label: "Loading".into(),
                            indeterminate: true,
                        },
                        WidgetNode::DataTable {
                            id: "tbl".into(),
                            columns: vec![TableColumn {
                                id: "name".into(),
                                title: "Name".into(),
                                sortable: true,
                            }],
                            rows: Vec::new(),
                            sort_column: None,
                            sort_descending: false,
                            on_sort: Some("plugin.sort".into()),
                            on_select: None,
                            context_actions: Vec::new(),
                        },
                        WidgetNode::DiffView {
                            id: "diff".into(),
                            title: "Changes".into(),
                            before: "a\nb".into(),
                            after: "a\nc".into(),
                        },
                    ],
                }),
            },
        );

        let json = serde_json::to_string(&panel).expect("serialize v2");
        let round_trip: PanelV2 = serde_json::from_str(&json).expect("deserialize v2");
        assert_eq!(round_trip, panel);

        let patch = UiPatch {
            ops: vec![
                PatchOp::SetProgress {
                    id: "prog".into(),
                    value: 75.0,
                    label: Some("Done".into()),
                },
                PatchOp::SetTreeChildren {
                    id: "tree".into(),
                    node_id: "root".into(),
                    children: vec![TreeNode {
                        id: "leaf".into(),
                        label: "Index.ets".into(),
                        detail: "2 KB".into(),
                        expanded: false,
                        lazy: false,
                        actions: Vec::new(),
                        children: Vec::new(),
                    }],
                },
                PatchOp::SetTableRows {
                    id: "tbl".into(),
                    rows: vec![TableRow {
                        id: "r1".into(),
                        cells: vec!["entry".into()],
                    }],
                },
                PatchOp::AppendChild {
                    parent_id: "right".into(),
                    node: WidgetNode::Badge {
                        id: "b1".into(),
                        label: "Ready".into(),
                        tone: BadgeTone::Success,
                    },
                },
                PatchOp::RemoveNode { id: "diff".into() },
            ],
        };
        assert_eq!(panel.apply_patch(&patch), 5);
    }

    #[test]
    fn decorator_selectors_match_paths_extensions_and_names() {
        let config = ProjectViewDecoratorConfig {
            paths: vec!["entry/src/main/ets".into()],
            ..Default::default()
        };
        assert!(config.validate().is_ok());
        let dir = ProjectViewNode::from_path("entry/src/main/ets", "entry/src/main/ets", true);
        assert!(config.matches(&dir));
        let nested = ProjectViewNode::from_path(
            "entry/src/main/ets/pages/Index.ets",
            "entry/src/main/ets/pages/Index.ets",
            false,
        );
        assert!(config.matches(&nested));
        let outside =
            ProjectViewNode::from_path("entry/src/main/ets2", "entry/src/main/ets2", true);
        assert!(!config.matches(&outside));
        let by_ext = ProjectViewDecoratorConfig {
            extensions: vec!["ets".into()],
            filenames: vec!["Index.ets".into()],
            ..Default::default()
        };
        assert!(by_ext.matches(&nested));
        let other = ProjectViewNode::from_path(
            "entry/src/main/ets/Other.ets",
            "entry/src/main/ets/Other.ets",
            false,
        );
        assert!(!by_ext.matches(&other));
        assert!(
            ProjectViewDecoratorConfig {
                extensions: vec!["../bad".into()],
                ..Default::default()
            }
            .validate()
            .is_err()
        );
    }

    #[test]
    fn decoration_and_search_responses_filter_unknown_or_malformed_entries() {
        let requested = vec![ProjectViewNode::from_path("entry", "entry", true)];
        let response = ProjectViewDecorationResponse {
            decorations: vec![
                NodeDecoration {
                    node: "entry".into(),
                    suffix: "1.2.0".into(),
                    badge: "EA".into(),
                    color: "#FFAA00".into(),
                    tooltip: "Entry module".into(),
                    ..Default::default()
                },
                NodeDecoration {
                    node: "entry".into(),
                    suffix: "duplicate".into(),
                    ..Default::default()
                },
                NodeDecoration {
                    node: "foreign".into(),
                    suffix: "x".into(),
                    ..Default::default()
                },
                NodeDecoration {
                    node: "entry".into(),
                    color: "red".into(),
                    suffix: "".into(),
                    ..Default::default()
                },
            ],
        };
        let accepted = response.accepted(&requested);
        assert_eq!(accepted.len(), 1);
        assert_eq!(accepted[0].suffix, "1.2.0");

        let item = SearchEverywhereItem {
            title: "Build docs".into(),
            path: "docs/build.md".into(),
            line: 2,
            column: 3,
            ..Default::default()
        };
        assert!(item.validate().is_ok());
        let response = SearchEverywhereResponse {
            results: vec![
                item,
                SearchEverywhereItem {
                    title: "Escape".into(),
                    path: "../secret".into(),
                    ..Default::default()
                },
                SearchEverywhereItem {
                    title: "Command".into(),
                    command: "example.tools.run".into(),
                    ..Default::default()
                },
            ],
        };
        let accepted = response.accepted(16);
        assert_eq!(accepted.len(), 2);
        assert_eq!(accepted[1].command, "example.tools.run");
    }
}
