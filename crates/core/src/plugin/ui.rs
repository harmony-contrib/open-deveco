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
}
