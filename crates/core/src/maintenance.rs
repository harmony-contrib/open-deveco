//! Desktop-wide operations are implemented by the host, independent of projects.
use crate::CoreResult;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum UpdateChannel {
    #[default]
    Stable,
    Preview,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct MaintenanceSettings {
    pub automatic: bool,
    pub channel: UpdateChannel,
    pub ignored_version: Option<String>,
    pub show_memory: bool,
    pub memory_warning_mb: u32,
    pub show_tips_on_startup: bool,
    /// Local feedback keyed by the command demonstrated in each tip.
    pub tip_feedback: std::collections::BTreeMap<String, bool>,
}
impl Default for MaintenanceSettings {
    fn default() -> Self {
        Self {
            automatic: false,
            channel: UpdateChannel::Stable,
            ignored_version: None,
            show_memory: false,
            memory_warning_mb: 2048,
            show_tips_on_startup: false,
            tip_feedback: Default::default(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppUpdateInfo {
    pub version: String,
    pub notes: String,
    pub url: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiagnosticBundle {
    pub path: PathBuf,
    pub files: usize,
    pub bytes: u64,
}

/// A host can only profile its own IDE process. The caller must ask first.
pub trait MemorySnapshot: Send + Sync {
    /// Run off the UI thread. Return the saved local file or None on cancellation.
    fn capture(&self, cancel: &std::sync::atomic::AtomicBool) -> CoreResult<Option<PathBuf>>;
}

/// Calling code schedules blocking file and network operations off the UI thread.
pub trait AppMaintenanceService: Send + Sync {
    fn check_update(
        &self,
        channel: UpdateChannel,
        http_proxy: &str,
    ) -> CoreResult<Option<AppUpdateInfo>>;
    fn recent_errors(&self, limit: usize) -> CoreResult<Vec<String>>;
    fn export_bundle(&self, enabled_plugins: &[(String, String)]) -> CoreResult<DiagnosticBundle>;
    /// Consume the previous session's notice once, keeping the report on disk.
    fn take_crash_report(&self) -> Option<PathBuf>;
    fn memory_bytes(&self) -> Option<u64>;
    fn memory_snapshot(&self) -> Option<&dyn MemorySnapshot> {
        None
    }
}

/// Versioned, opt-in sections. Never serialize IdePreferences to a shareable file:
/// it also contains shell commands, credentials and project-specific paths.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PortableIdeSettings {
    pub version: u8,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub appearance: Option<PortableAppearanceSettings>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub editor: Option<PortableEditorSettings>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub workspace: Option<PortableWorkspaceSettings>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PortableAppearanceSettings {
    pub zoom_percent: u16,
    pub font_size: u16,
    pub font_family: String,
    pub red_green: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PortableEditorSettings {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub editor_options: Option<crate::model::EditorOptions>,
    pub font: String,
    pub font_size: u16,
    pub line_height_percent: u16,
    pub tab_width: u8,
    pub spaces: bool,
    pub wrap: bool,
    pub ligatures: bool,
    pub spell_enabled: bool,
    pub inlay_hints: bool,
    pub inline_debug_values: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PortableWorkspaceSettings {
    pub breadcrumbs: crate::BreadcrumbPosition,
    pub breadcrumb_members: bool,
}

impl From<&crate::IdePreferences> for PortableIdeSettings {
    fn from(p: &crate::IdePreferences) -> Self {
        Self {
            version: 1,
            appearance: Some(PortableAppearanceSettings {
                zoom_percent: p.interface.zoom_percent,
                font_size: p.interface.font_size,
                font_family: p.interface.font_family.clone(),
                red_green: p.interface.red_green,
            }),
            editor: Some(PortableEditorSettings {
                editor_options: Some(p.editor_options.clone()),
                font: p.editor_font.clone(),
                font_size: p.font_size,
                line_height_percent: p.line_height_percent,
                tab_width: p.tab_width,
                spaces: p.spaces,
                wrap: p.wrap,
                ligatures: p.ligatures,
                spell_enabled: p.spell_enabled,
                inlay_hints: p.inlay_hints,
                inline_debug_values: p.inline_debug_values,
            }),
            workspace: Some(PortableWorkspaceSettings {
                breadcrumbs: p.breadcrumbs,
                breadcrumb_members: p.breadcrumb_members,
            }),
        }
    }
}

impl PortableIdeSettings {
    /// Apply only included sections, preserving host-local and private properties.
    pub fn apply_to(&self, prefs: &mut crate::IdePreferences) {
        if let Some(interface) = &self.appearance {
            prefs.interface.zoom_percent = interface.zoom_percent;
            prefs.interface.font_size = interface.font_size;
            prefs
                .interface
                .font_family
                .clone_from(&interface.font_family);
            prefs.interface.red_green = interface.red_green;
        }
        if let Some(editor) = &self.editor {
            if let Some(options) = &editor.editor_options {
                prefs.editor_options.clone_from(options);
            }
            prefs.editor_font.clone_from(&editor.font);
            prefs.font_size = editor.font_size;
            prefs.line_height_percent = editor.line_height_percent;
            prefs.tab_width = editor.tab_width;
            prefs.spaces = editor.spaces;
            prefs.wrap = editor.wrap;
            prefs.ligatures = editor.ligatures;
            prefs.spell_enabled = editor.spell_enabled;
            prefs.inlay_hints = editor.inlay_hints;
            prefs.inline_debug_values = editor.inline_debug_values;
        }
        if let Some(workspace) = &self.workspace {
            prefs.breadcrumbs = workspace.breadcrumbs;
            prefs.breadcrumb_members = workspace.breadcrumb_members;
        }
    }
}
