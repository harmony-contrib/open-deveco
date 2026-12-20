//! Persistent IDE preferences and editable, revision-checked project metadata.
use super::{ModuleTargetInfo, ProductInfo};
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
    pub dark: Option<bool>,
    pub pinned: std::collections::BTreeSet<PathBuf>,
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

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct IdePreferences {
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
    pub inlay_hints: bool,
    pub inline_debug_values: bool,
    pub git: String,
    pub pull: PullStrategy,
    pub terminal_shell: String,
    pub terminal_env: BTreeMap<String, String>,
    pub http_proxy: String,
    /// Tool window i18n keys pinned to the left/bottom workspace stripe.
    /// `None` uses the concise default DevEco layout; `Some(keys)` stores user overrides.
    pub pinned_stripe_tools: Option<std::collections::BTreeSet<String>>,
}

impl Default for IdePreferences {
    fn default() -> Self {
        Self {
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
            inlay_hints: true,
            inline_debug_values: true,
            git: String::new(),
            pull: PullStrategy::Configured,
            terminal_shell: String::new(),
            terminal_env: BTreeMap::new(),
            http_proxy: String::new(),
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
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ProjectStructureSnapshot {
    /// Digest of the manifests underlying the draft. A stale save is rejected.
    pub revision: String,
    pub bundle_name: String,
    pub products: Vec<ProductInfo>,
    pub build_modes: Vec<String>,
    pub modules: Vec<StructureModule>,
    /// Editable string versions in the project manifest, grouped by OHPM scope.
    pub packages: BTreeMap<String, Vec<(String, String)>>,
    /// Names only. Signing materials remain in the signing service.
    pub signing_configs: Vec<String>,
}
