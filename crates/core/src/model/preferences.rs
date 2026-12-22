//! Persistent IDE preferences and editable, revision-checked project metadata.
mod editor;
use super::{ModuleTargetInfo, ProductInfo};
pub use editor::*;
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, path::PathBuf};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum PullStrategy {
    Configured,
    Merge,
    Rebase,
    #[default]
    FastForward,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ProjectOpening {
    #[default]
    Ask,
    Current,
    New,
}

/// Shared across desktop project windows. Group names are assigned to recent project paths.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct WelcomeSettings {
    pub opening: ProjectOpening,
    pub reopen_last_projects: bool,
    pub last_projects: Vec<Vec<PathBuf>>,
    pub dark: Option<bool>,
    pub pinned: std::collections::BTreeSet<PathBuf>,
    /// Named groups also exist before their first project is added.
    pub group_names: std::collections::BTreeSet<String>,
    pub groups: BTreeMap<PathBuf, String>,
    pub collapsed: std::collections::BTreeSet<String>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum BreadcrumbPosition {
    #[default]
    Top,
    Bottom,
    Hidden,
}

/// Application chrome settings, independent of the code editor's typeface.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct InterfacePreferences {
    pub zoom_percent: u16,
    pub font_size: u16,
    /// Empty uses the platform's default UI font.
    pub font_family: String,
    pub red_green: bool,
}

impl Default for InterfacePreferences {
    fn default() -> Self {
        Self {
            zoom_percent: 100,
            font_size: 14,
            font_family: String::new(),
            red_green: false,
        }
    }
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct IdePreferences {
    pub hilog: crate::hilog::HiLogPreferences,
    pub editor_options: EditorOptions,
    /// Local project bindings must never be serialized into portable IDE settings.
    #[serde(default)]
    pub local_scopes: BTreeMap<PathBuf, Vec<super::SearchScope>>,
    #[serde(default)]
    pub find_history: BTreeMap<PathBuf, Vec<String>>,
    #[serde(default)]
    pub inspection_profiles: BTreeMap<PathBuf, InspectionProfiles>,
    pub customization: super::CustomizationPreferences,
    pub developer_tools: super::DeveloperToolPreferences,
    pub interface: InterfacePreferences,
    pub breadcrumbs: BreadcrumbPosition,
    pub breadcrumb_members: bool,
    pub maintenance: crate::MaintenanceSettings,
    pub editor_font: String,
    pub font_size: u16,
    pub line_height_percent: u16,
    pub tab_width: u8,
    pub spaces: bool,
    pub wrap: bool,
    pub ligatures: bool,
    /// Default for projects without an explicit Tools / Actions on Save policy.
    pub format_on_save: bool,
    pub save_actions: BTreeMap<PathBuf, super::SaveActions>,
    /// Check spelling in comments and Markdown with the current project's dictionary.
    pub spell_enabled: bool,
    pub inlay_hints: bool,
    pub inline_debug_values: bool,
    pub git: String,
    pub pull: PullStrategy,
    pub terminal_shell: String,
    pub external_terminal: String,
    pub terminal_env: BTreeMap<String, String>,
    pub http_proxy: String,
    /// User-selected host executable. Empty restores the desktop environment fallback.
    pub agc_cli: String,
    /// Tool window i18n keys pinned to the left/bottom workspace stripe.
    /// `None` uses the concise default DevEco layout; `Some(keys)` stores user overrides.
    pub pinned_stripe_tools: Option<std::collections::BTreeSet<String>>,
}

impl Default for IdePreferences {
    fn default() -> Self {
        Self {
            hilog: Default::default(),
            editor_options: Default::default(),
            local_scopes: BTreeMap::new(),
            find_history: BTreeMap::new(),
            inspection_profiles: BTreeMap::new(),
            customization: Default::default(),
            developer_tools: Default::default(),
            interface: InterfacePreferences::default(),
            breadcrumbs: BreadcrumbPosition::Top,
            breadcrumb_members: true,
            maintenance: Default::default(),
            editor_font: String::new(),
            font_size: 14,
            line_height_percent: 150,
            tab_width: 2,
            spaces: true,
            wrap: false,
            ligatures: false,
            format_on_save: false,
            save_actions: BTreeMap::new(),
            spell_enabled: true,
            inlay_hints: true,
            inline_debug_values: true,
            git: String::new(),
            pull: PullStrategy::Configured,
            terminal_shell: String::new(),
            external_terminal: String::new(),
            terminal_env: BTreeMap::new(),
            http_proxy: String::new(),
            agc_cli: String::new(),
            pinned_stripe_tools: None,
        }
    }
}

impl IdePreferences {
    pub fn actions_for(&self, root: &std::path::Path) -> super::SaveActions {
        self.save_actions
            .get(root)
            .copied()
            .unwrap_or(super::SaveActions {
                reformat: self.format_on_save,
                ..Default::default()
            })
    }
}

// Environment variables and proxy URLs may contain credentials.
impl std::fmt::Debug for IdePreferences {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("IdePreferences")
            .field("font_size", &self.font_size)
            .field("tab_width", &self.tab_width)
            .field("pull", &self.pull)
            .finish_non_exhaustive()
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StructureModule {
    pub name: String,
    pub source: String,
    pub kind: String,
    pub api_type: String,
    pub language: String,
    pub targets: Vec<ModuleTargetInfo>,
    /// Names of other workspace modules referenced by the module's package manifest.
    pub dependencies: Vec<String>,
    /// Editable third-party dependencies only. Workspace links are modeled separately.
    pub packages: BTreeMap<String, Vec<(String, String)>>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ProjectStructureSnapshot {
    /// Digest of the manifests underlying the draft. A stale save is rejected.
    pub revision: String,
    pub bundle_name: String,
    pub vendor: Option<String>,
    pub version_name: Option<String>,
    pub version_code: Option<String>,
    pub products: Vec<ProductInfo>,
    pub build_modes: Vec<String>,
    pub modules: Vec<StructureModule>,
    /// Editable string versions in the project manifest, grouped by OHPM scope.
    pub packages: BTreeMap<String, Vec<(String, String)>>,
    /// Names only. Signing materials remain in the signing service.
    pub signing_configs: Vec<String>,
}

#[cfg(test)]
mod interface_tests {
    use super::*;

    #[test]
    fn previous_preferences_keep_editor_typography_and_default_interface() {
        let mut prefs: IdePreferences = serde_json::from_str(
            r#"{"editor_font":"Menlo","font_size":19,"interface":{"zoom_percent":125}}"#,
        )
        .unwrap();
        assert_eq!(prefs.interface.font_size, 14);
        assert_eq!(prefs.interface.zoom_percent, 125);
        assert_eq!(prefs.font_size, 19);
        assert!(prefs.spell_enabled);
        prefs.spell_enabled = false;
        prefs.interface.red_green = true;
        prefs.interface.font_family = "Arial".into();
        let json = serde_json::to_string(&prefs).unwrap();
        assert_eq!(
            serde_json::from_str::<IdePreferences>(&json).unwrap(),
            prefs
        );
        let old: IdePreferences = serde_json::from_str(r#"{"font_size":16}"#).unwrap();
        assert_eq!(old.interface, InterfacePreferences::default());
        assert_eq!(old.font_size, 16);
    }
}
