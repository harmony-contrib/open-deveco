//! Portable preferences and project-scoped editor state. No editor buffers or native key codes.
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, path::PathBuf};

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum KeymapPreset {
    #[default]
    DevEco,
    VsCode,
}

/// Stable command IDs map to portable strokes. An empty stroke unbinds an action.
/// Overrides belong to one preset so switching back keeps the user's changes.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct KeymapSettings {
    pub preset: KeymapPreset,
    pub overrides: BTreeMap<KeymapPreset, BTreeMap<String, String>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceTab {
    pub path: PathBuf,
    pub pinned: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum WorkspaceSplit {
    Right,
    Down,
}

#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct WorkspacePanel {
    pub visible: bool,
    pub tab: String,
    pub size: Option<f32>,
}

/// Paths are resolved against the newly scanned file inventory on restore.
/// Cursor positions are one-based. Sizes are logical points, split_ratio is the first pane's share.
#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct WorkspaceSession {
    pub tabs: Vec<WorkspaceTab>,
    pub active: Option<PathBuf>,
    pub cursor: Option<(u32, u32)>,
    pub split: Option<(WorkspaceSplit, PathBuf)>,
    pub split_ratio: Option<f32>,
    pub left: WorkspacePanel,
    pub right: WorkspacePanel,
    pub bottom: WorkspacePanel,
    /// Older sessions use the three single-panel fields above.
    pub dock: Option<WorkspaceDock>,
}

/// Each edge has two independent positions. Bottom panels share a horizontal splitter.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DockSlot {
    LeftTop,
    LeftBottom,
    BottomLeft,
    BottomRight,
    RightBottom,
    RightTop,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DockMode {
    #[default]
    Dock,
    Float,
    Window,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ToolPlacement {
    pub slot: Option<DockSlot>,
    pub mode: DockMode,
    pub width: Option<f32>,
    pub height: Option<f32>,
}

/// Keys are stable tool IDs, independent of the current display language.
#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct WorkspaceDock {
    pub tools: BTreeMap<String, ToolPlacement>,
    pub open: Vec<String>,
    pub pins: Option<std::collections::BTreeSet<String>>,
    pub left_split: Option<f32>,
    pub right_split: Option<f32>,
    pub bottom_split: Option<f32>,
}
