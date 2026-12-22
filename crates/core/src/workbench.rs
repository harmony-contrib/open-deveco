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

/// A reusable snapshot contains tool windows only. Editor state belongs to
/// the individual project's WorkspaceSession.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NamedLayout {
    pub id: u64,
    pub name: String,
    pub dock: WorkspaceDock,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LayoutNameError {
    Empty,
    Duplicate,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LayoutDeleteError {
    Active,
    NotFound,
}

/// All windows in a local profile share the same ordered layouts and selection.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LayoutSettings {
    /// Version returned by the last successful read or write. New libraries start at zero.
    #[serde(default)]
    pub revision: u64,
    /// Zero selects the built-in Default. Named layouts always have positive IDs.
    pub active: u64,
    pub layouts: Vec<NamedLayout>,
    next_id: u64,
}

impl LayoutSettings {
    pub fn new(name: String, dock: WorkspaceDock) -> Self {
        Self {
            revision: 0,
            active: 1,
            layouts: vec![NamedLayout { id: 1, name, dock }],
            next_id: 2,
        }
    }

    pub fn active_layout(&self) -> Option<&NamedLayout> {
        self.layouts.iter().find(|layout| layout.id == self.active)
    }

    pub fn validate_name(&self, name: &str) -> Result<(), LayoutNameError> {
        let name = name.trim();
        if name.is_empty() {
            return Err(LayoutNameError::Empty);
        }
        if self.layouts.iter().any(|layout| layout.name.trim() == name) {
            return Err(LayoutNameError::Duplicate);
        }
        Ok(())
    }

    /// Add and select a snapshot in a draft. Publish the draft after it is saved.
    pub fn add(&mut self, name: &str, dock: WorkspaceDock) -> Result<(), LayoutNameError> {
        self.validate_name(name)?;
        let id = self.next_id;
        self.layouts.push(NamedLayout {
            id,
            name: name.trim().to_owned(),
            dock,
        });
        self.active = id;
        self.next_id = id.saturating_add(1);
        Ok(())
    }

    /// Only inactive, named layouts can be removed. ID zero is the built-in Default.
    pub fn deletion_target(&self, id: u64) -> Result<&NamedLayout, LayoutDeleteError> {
        if id == 0 {
            return Err(LayoutDeleteError::NotFound);
        }
        if self.active == id {
            return Err(LayoutDeleteError::Active);
        }
        self.layouts
            .iter()
            .find(|layout| layout.id == id)
            .ok_or(LayoutDeleteError::NotFound)
    }

    /// Remove an inactive named layout in a draft. Publish the draft after it is saved.
    pub fn delete(&mut self, id: u64) -> Result<(), LayoutDeleteError> {
        self.deletion_target(id)?;
        self.layouts.retain(|layout| layout.id != id);
        Ok(())
    }

    pub fn validate(&self) -> crate::CoreResult<()> {
        let mut ids = std::collections::HashSet::new();
        let mut names = std::collections::HashSet::new();
        for layout in &self.layouts {
            let name = layout.name.trim();
            if layout.id == 0
                || layout.id >= self.next_id
                || !ids.insert(layout.id)
                || name.is_empty()
                || !names.insert(name)
            {
                return Err(crate::CoreError::InvalidInput(
                    "invalid layout ID or name".into(),
                ));
            }
        }
        if self.next_id == 0 || (self.active != 0 && !ids.contains(&self.active)) {
            return Err(crate::CoreError::InvalidInput(
                "invalid next or active layout ID".into(),
            ));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_is_selectable_but_its_id_is_reserved() {
        let mut settings = LayoutSettings::new("Custom".into(), WorkspaceDock::default());
        settings.active = 0;
        settings.validate().unwrap();
        assert!(settings.active_layout().is_none());
        settings.layouts[0].id = 0;
        assert!(settings.validate().is_err());
    }

    #[test]
    fn rejected_layout_names_leave_the_selection_and_next_id_unchanged() {
        let mut settings = LayoutSettings::new("Custom".into(), WorkspaceDock::default());
        let original = settings.clone();
        for (name, error) in [
            ("　 ", LayoutNameError::Empty),
            (" Custom ", LayoutNameError::Duplicate),
        ] {
            assert_eq!(settings.add(name, WorkspaceDock::default()), Err(error));
            assert_eq!(settings, original);
        }
        settings.add("  调试  ", WorkspaceDock::default()).unwrap();
        assert_eq!(settings.active, 2);
        settings.layouts.reverse();
        assert_eq!(settings.active_layout().unwrap().name, "调试");
        assert_eq!(
            settings.validate_name("调试"),
            Err(LayoutNameError::Duplicate)
        );
        settings.validate().unwrap();
    }

    #[test]
    fn inactive_layouts_delete_without_disturbing_active_or_other_snapshots() {
        let mut settings = LayoutSettings::new("Custom".into(), WorkspaceDock::default());
        settings.add("Debug", WorkspaceDock::default()).unwrap();
        settings.add("Review", WorkspaceDock::default()).unwrap();
        settings.active = 2;
        assert!(settings.deletion_target(0).is_err());
        assert!(settings.deletion_target(2).is_err());
        assert!(settings.deletion_target(1).is_ok());
        assert!(settings.deletion_target(3).is_ok());
        assert_eq!(settings.delete(0), Err(LayoutDeleteError::NotFound));
        assert_eq!(settings.delete(2), Err(LayoutDeleteError::Active));
        assert_eq!(settings.delete(99), Err(LayoutDeleteError::NotFound));

        settings.delete(1).unwrap();
        assert_eq!(settings.active, 2);
        assert_eq!(
            settings
                .layouts
                .iter()
                .map(|l| (l.id, l.name.as_str()))
                .collect::<Vec<_>>(),
            [(2, "Debug"), (3, "Review")]
        );
        settings.validate().unwrap();

        settings.active = 0;
        assert!(settings.deletion_target(2).is_ok());
        assert!(settings.deletion_target(3).is_ok());
        settings.delete(2).unwrap();
        settings.delete(3).unwrap();
        assert!(settings.layouts.is_empty());
        assert_eq!(settings.active, 0);
        settings.add("Fresh", WorkspaceDock::default()).unwrap();
        assert_eq!(settings.active, 4);
        settings.validate().unwrap();
    }
}
