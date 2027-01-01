//! Persistent IDE preferences and editable, revision-checked project metadata.
mod code_style_preview;
mod editor;
mod wrapping;
use super::ProductInfo;
pub use code_style_preview::*;
pub use editor::*;
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, path::PathBuf};
pub use wrapping::*;

/// CSS/OpenType weight used for the editor's main text by default.
pub const DEFAULT_FONT_WEIGHT: u16 = 400;
/// CSS/OpenType weight used for bold editor text and syntax tokens by default.
pub const DEFAULT_BOLD_FONT_WEIGHT: u16 = 700;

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

/// Notification center behavior shared across workspaces.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct NotificationPreferences {
    /// Record notifications without showing transient toasts.
    pub do_not_disturb: bool,
    /// Source group IDs muted with "Don't show again".
    pub muted_groups: std::collections::BTreeSet<String>,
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

/// How sibling rows in the project tree are ordered.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum TreeSortMode {
    #[default]
    Name,
    Type,
    ModifiedTime,
}

impl TreeSortMode {
    pub const ALL: [Self; 3] = [Self::Name, Self::Type, Self::ModifiedTime];

    pub const fn i18n_key(self) -> &'static str {
        match self {
            Self::Name => "explorer.sort_name",
            Self::Type => "explorer.sort_type",
            Self::ModifiedTime => "explorer.sort_modified",
        }
    }
}

/// Persistent project-tree display options shared across workspaces.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TreeViewPreferences {
    pub show_members: bool,
    pub file_nesting: bool,
    pub nest_lock_files: bool,
    pub nest_declaration_files: bool,
    pub nest_headers: bool,
    pub single_click_open: bool,
    pub always_select_opened: bool,
    pub folders_always_on_top: bool,
    pub sort_mode: TreeSortMode,
    pub compact: bool,
    pub show_excluded: bool,
}

impl Default for TreeViewPreferences {
    fn default() -> Self {
        Self {
            show_members: false,
            file_nesting: false,
            nest_lock_files: true,
            nest_declaration_files: true,
            nest_headers: true,
            single_click_open: false,
            always_select_opened: true,
            folders_always_on_top: true,
            sort_mode: TreeSortMode::Name,
            compact: false,
            show_excluded: false,
        }
    }
}

/// First-use Application Agent agreement. Kept apart from AI Assistant
/// settings so declining or cancelling never changes the configured provider.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ApplicationAgentPreferences {
    pub agreement_accepted: bool,
}

/// First-use Programming Agent agreement and its independent data-analysis
/// opt-in. Both default to false and stay separate from AI Assistant settings
/// and from the Application Agent agreement.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ProgrammingAgentPreferences {
    pub agreement_accepted: bool,
    pub data_analysis_enabled: bool,
}

/// Fresh global indentation defaults used when no explicit setting applies.
pub const DEFAULT_TAB_WIDTH: u8 = 2;
pub const DEFAULT_INDENT_SPACES: bool = true;

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct IdePreferences {
    pub hilog: crate::hilog::HiLogPreferences,
    pub application_agent: ApplicationAgentPreferences,
    pub programming_agent: ProgrammingAgentPreferences,
    pub editor_options: EditorOptions,
    /// Local project bindings must never be serialized into portable IDE settings.
    #[serde(default)]
    pub local_scopes: BTreeMap<PathBuf, Vec<super::SearchScope>>,
    #[serde(default)]
    pub find_history: BTreeMap<PathBuf, Vec<String>>,
    #[serde(default)]
    pub inspection_profiles: BTreeMap<PathBuf, InspectionProfiles>,
    /// Named inspection profiles stored at IDE scope and shared across projects.
    #[serde(default)]
    pub ide_inspection_profiles: IdeInspectionProfiles,
    /// Project-level inspection profiles saved without an open project and
    /// applied to newly created projects.
    #[serde(default)]
    pub new_project_inspection_profiles: InspectionProfiles,
    /// Named file scopes used by new-project inspection profiles.
    #[serde(default)]
    pub new_project_inspection_scopes: Vec<InspectionScope>,
    /// Per-rule editor rendering overrides. Missing entries follow the
    /// diagnostic severity and never affect lint results or builds.
    #[serde(default)]
    pub inspection_highlighting: BTreeMap<String, EditorHighlightStyle>,
    /// Named file scopes shared by inspection scope overrides for each workspace.
    #[serde(default)]
    pub inspection_scopes: BTreeMap<PathBuf, Vec<InspectionScope>>,
    pub customization: super::CustomizationPreferences,
    pub developer_tools: super::DeveloperToolPreferences,
    pub interface: InterfacePreferences,
    /// Show the workspace status bar along the bottom edge.
    #[serde(default = "default_true")]
    pub status_bar: bool,
    /// Show the workspace main toolbar inside the window header.
    #[serde(default = "default_true")]
    pub toolbar: bool,
    /// Show the left and right tool window icon bars.
    #[serde(default = "default_true")]
    pub tool_window_bars: bool,
    /// Show the Presentation Assistant action/shortcut HUD overlay.
    #[serde(default)]
    pub presentation_assistant: bool,
    /// Use tighter spacing for toolbars, tabs, tool window rails, headers and status bar.
    #[serde(default)]
    pub compact_mode: bool,
    /// Defer automatic background analysis while Power Save Mode is active.
    #[serde(default)]
    pub power_save_mode: bool,
    pub breadcrumbs: BreadcrumbPosition,
    pub breadcrumb_members: bool,
    pub maintenance: crate::MaintenanceSettings,
    pub editor_font: String,
    /// Fallback font family for characters missing from the primary editor
    /// font. Empty uses the platform fallback.
    #[serde(default)]
    pub fallback_font: String,
    pub font_size: u16,
    pub line_height_percent: u16,
    /// Editor text weight selected in the Font page's typography settings.
    pub font_weight: u16,
    /// Weight for bold editor text and bold syntax tokens.
    pub bold_font_weight: u16,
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
    /// Notification center filtering and suppression settings.
    pub notifications: NotificationPreferences,
    /// Project tree options (Show Members, File Nesting, sorting and click behavior).
    pub tree_view: TreeViewPreferences,
    /// Module names unloaded per workspace root to skip indexing and builds.
    pub unloaded_modules: BTreeMap<PathBuf, std::collections::BTreeSet<String>>,
    /// Editor notification banners dismissed with "Don't Show Again".
    #[serde(default)]
    pub dismissed_editor_banners: std::collections::BTreeSet<String>,
    /// Show VCS actions alongside matching branches when filtering the Git branches popup.
    pub branch_search_actions: bool,
    /// Show recently visited branches above the local section in the Git branches popup.
    #[serde(default = "default_true")]
    pub branch_show_recent: bool,
    /// Show Git tags in a dedicated section in the Git branches popup.
    #[serde(default)]
    pub branch_show_tags: bool,
    /// Group branches with `/` prefixes into collapsible folders in the Git branches popup.
    pub branch_group_by_prefix: bool,
}

impl Default for IdePreferences {
    fn default() -> Self {
        Self {
            hilog: Default::default(),
            application_agent: ApplicationAgentPreferences::default(),
            programming_agent: ProgrammingAgentPreferences::default(),
            editor_options: Default::default(),
            local_scopes: BTreeMap::new(),
            find_history: BTreeMap::new(),
            inspection_profiles: BTreeMap::new(),
            ide_inspection_profiles: Default::default(),
            new_project_inspection_profiles: Default::default(),
            new_project_inspection_scopes: Vec::new(),
            inspection_highlighting: BTreeMap::new(),
            inspection_scopes: BTreeMap::new(),
            customization: Default::default(),
            developer_tools: Default::default(),
            interface: InterfacePreferences::default(),
            status_bar: true,
            toolbar: true,
            tool_window_bars: true,
            presentation_assistant: false,
            compact_mode: false,
            power_save_mode: false,
            breadcrumbs: BreadcrumbPosition::Top,
            breadcrumb_members: true,
            maintenance: Default::default(),
            editor_font: String::new(),
            fallback_font: String::new(),
            font_size: 14,
            line_height_percent: 150,
            font_weight: DEFAULT_FONT_WEIGHT,
            bold_font_weight: DEFAULT_BOLD_FONT_WEIGHT,
            tab_width: DEFAULT_TAB_WIDTH,
            spaces: DEFAULT_INDENT_SPACES,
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
            notifications: NotificationPreferences::default(),
            tree_view: TreeViewPreferences::default(),
            unloaded_modules: BTreeMap::new(),
            dismissed_editor_banners: Default::default(),
            branch_search_actions: true,
            branch_show_recent: true,
            branch_show_tags: false,
            branch_group_by_prefix: true,
        }
    }
}

fn default_true() -> bool {
    true
}

impl IdePreferences {
    /// Migrate legacy file-type associations loaded outside serde as well.
    pub fn normalize_file_types(&mut self) {
        self.editor_options.normalize_file_types();
    }

    /// Visual style used to draw a rule's diagnostics in the editor.
    pub fn editor_highlight(&self, code: &str) -> EditorHighlightStyle {
        self.inspection_highlighting
            .get(code)
            .copied()
            .unwrap_or_default()
    }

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

/// Structured `externalNativeOptions` from a module build profile.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ExternalNativeOptions {
    pub path: String,
    pub abi_filters: Vec<String>,
    pub cpp_flags: String,
    /// The schema accepts a string or an array. The draft keeps one line.
    pub arguments: String,
}

/// Structured `arkOptions` from a module build profile.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ArkOptions {
    pub types: Vec<String>,
    pub runtime_only_sources: Vec<String>,
    pub runtime_only_packages: Vec<String>,
    pub runtime_only_exclude_packages: Vec<String>,
    pub branch_elimination: Option<bool>,
    /// `arkOptions.obfuscation.ruleOptions.files`.
    pub rule_files: Vec<String>,
    /// `arkOptions.obfuscation.consumerFiles`.
    pub consumer_files: Vec<String>,
}

/// Structured `nativeLib` options from a module build profile.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NativeLibOptions {
    pub abi_filters: Vec<String>,
    pub excludes: Vec<String>,
    pub debug_symbol_strip: Option<bool>,
    pub header_paths: Vec<String>,
}

/// Editable build options shared by a module's `buildOption` and the project
/// `buildModeSet[].buildOption` entries. Unset optionals are omitted on write.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ModuleBuildOptions {
    pub debuggable: Option<bool>,
    pub external_native: ExternalNativeOptions,
    /// `resOptions.compression.media.enable`.
    pub res_compression: Option<bool>,
    pub ark: ArkOptions,
    /// `sourceOption.workers`.
    pub workers: Vec<String>,
    pub native_lib: NativeLibOptions,
}

/// A module target with its project mapping and module-level configuration.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StructureTarget {
    pub name: String,
    /// An empty mapping makes a production target available to every product.
    pub apply_to_products: Vec<String>,
    /// `source.pages`.
    pub source_pages: Vec<String>,
    /// `source.abilities[].name`.
    pub source_abilities: Vec<String>,
    /// `resource.directories`.
    pub resource_directories: Vec<String>,
    /// `runtimeOS`.
    pub runtime_os: Option<String>,
    /// `config.deviceType`.
    pub device_types: Vec<String>,
}

impl StructureTarget {
    pub fn applies_to(&self, product: &str) -> bool {
        self.name != "ohosTest"
            && (self.apply_to_products.is_empty()
                || self.apply_to_products.iter().any(|p| p == product))
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StructureModule {
    pub name: String,
    pub source: String,
    pub kind: String,
    pub api_type: String,
    pub language: String,
    pub targets: Vec<StructureTarget>,
    /// `buildOption` in the module's own `build-profile.json5`.
    pub build_option: ModuleBuildOptions,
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
    /// Structured `buildOption` for each project build mode that configures one.
    pub build_mode_options: BTreeMap<String, ModuleBuildOptions>,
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
        assert!(!prefs.presentation_assistant);
        assert!(!prefs.compact_mode);
        prefs.spell_enabled = false;
        prefs.interface.red_green = true;
        prefs.presentation_assistant = true;
        prefs.compact_mode = true;
        prefs.interface.font_family = "Arial".into();
        let json = serde_json::to_string(&prefs).unwrap();
        assert_eq!(
            serde_json::from_str::<IdePreferences>(&json).unwrap(),
            prefs
        );
        let old: IdePreferences = serde_json::from_str(r#"{"font_size":16}"#).unwrap();
        assert_eq!(old.interface, InterfacePreferences::default());
        assert_eq!(old.font_size, 16);
        assert!(!old.notifications.do_not_disturb);
        assert!(old.notifications.muted_groups.is_empty());
    }

    #[test]
    fn fallback_font_defaults_and_round_trips_backward_compatibly() {
        let old: IdePreferences = serde_json::from_str(r#"{"font_size":16}"#).unwrap();
        assert!(old.fallback_font.is_empty());
        let prefs = IdePreferences {
            editor_font: "JetBrains Mono".into(),
            fallback_font: "PingFang SC".into(),
            ..Default::default()
        };
        let json = serde_json::to_string(&prefs).unwrap();
        let restored: IdePreferences = serde_json::from_str(&json).unwrap();
        assert_eq!(restored.editor_font, "JetBrains Mono");
        assert_eq!(restored.fallback_font, "PingFang SC");
    }

    #[test]
    fn font_weights_default_and_round_trip_backward_compatibly() {
        let old: IdePreferences = serde_json::from_str(r#"{"font_size":16}"#).unwrap();
        assert_eq!(old.font_weight, DEFAULT_FONT_WEIGHT);
        assert_eq!(old.bold_font_weight, DEFAULT_BOLD_FONT_WEIGHT);
        let prefs = IdePreferences {
            font_weight: 300,
            bold_font_weight: 600,
            ..Default::default()
        };
        let json = serde_json::to_string(&prefs).unwrap();
        let restored: IdePreferences = serde_json::from_str(&json).unwrap();
        assert_eq!(restored.font_weight, 300);
        assert_eq!(restored.bold_font_weight, 600);
    }

    #[test]
    fn application_agent_agreement_defaults_to_unaccepted_and_round_trips() {
        let old: IdePreferences = serde_json::from_str(r#"{"font_size":16}"#).unwrap();
        assert!(!old.application_agent.agreement_accepted);
        let mut prefs = IdePreferences::default();
        prefs.application_agent.agreement_accepted = true;
        let json = serde_json::to_string(&prefs).unwrap();
        let restored: IdePreferences = serde_json::from_str(&json).unwrap();
        assert!(restored.application_agent.agreement_accepted);
    }

    #[test]
    fn programming_agent_agreement_and_data_analysis_default_off_and_round_trip() {
        let old: IdePreferences = serde_json::from_str(r#"{"font_size":16}"#).unwrap();
        assert!(!old.programming_agent.agreement_accepted);
        assert!(!old.programming_agent.data_analysis_enabled);
        let mut prefs = IdePreferences::default();
        prefs.programming_agent.agreement_accepted = true;
        prefs.programming_agent.data_analysis_enabled = true;
        let json = serde_json::to_string(&prefs).unwrap();
        let restored: IdePreferences = serde_json::from_str(&json).unwrap();
        assert!(restored.programming_agent.agreement_accepted);
        assert!(restored.programming_agent.data_analysis_enabled);
        assert!(!restored.application_agent.agreement_accepted);
    }

    #[test]
    fn notification_preferences_round_trip_muted_groups() {
        let mut prefs = IdePreferences::default();
        prefs.notifications.do_not_disturb = true;
        prefs.notifications.muted_groups.insert("build".into());
        let json = serde_json::to_string(&prefs).unwrap();
        let restored: IdePreferences = serde_json::from_str(&json).unwrap();
        assert_eq!(restored.notifications, prefs.notifications);
    }

    #[test]
    fn branch_group_by_prefix_defaults_enabled_and_round_trips() {
        let old: IdePreferences = serde_json::from_str(r#"{"font_size":16}"#).unwrap();
        assert!(old.branch_group_by_prefix);
        let mut prefs = IdePreferences::default();
        assert!(prefs.branch_group_by_prefix);
        prefs.branch_group_by_prefix = false;
        let json = serde_json::to_string(&prefs).unwrap();
        let restored: IdePreferences = serde_json::from_str(&json).unwrap();
        assert!(!restored.branch_group_by_prefix);
    }

    #[test]
    fn branch_show_recent_defaults_enabled_and_round_trips() {
        let old: IdePreferences = serde_json::from_str("{}").unwrap();
        assert!(old.branch_show_recent);
        let mut prefs = IdePreferences::default();
        assert!(prefs.branch_show_recent);
        prefs.branch_show_recent = false;
        let json = serde_json::to_string(&prefs).unwrap();
        let restored: IdePreferences = serde_json::from_str(&json).unwrap();
        assert!(!restored.branch_show_recent);
    }

    #[test]
    fn branch_show_tags_defaults_disabled_and_round_trips() {
        let old: IdePreferences = serde_json::from_str("{}").unwrap();
        assert!(!old.branch_show_tags);
        let mut prefs = IdePreferences::default();
        assert!(!prefs.branch_show_tags);
        prefs.branch_show_tags = true;
        let json = serde_json::to_string(&prefs).unwrap();
        let restored: IdePreferences = serde_json::from_str(&json).unwrap();
        assert!(restored.branch_show_tags);
    }

    #[test]
    fn status_bar_defaults_visible_and_round_trips() {
        let old: IdePreferences = serde_json::from_str("{}").unwrap();
        assert!(old.status_bar);
        let mut prefs = IdePreferences::default();
        assert!(prefs.status_bar);
        prefs.status_bar = false;
        let json = serde_json::to_string(&prefs).unwrap();
        let restored: IdePreferences = serde_json::from_str(&json).unwrap();
        assert!(!restored.status_bar);
    }

    #[test]
    fn toolbar_defaults_visible_and_round_trips() {
        let old: IdePreferences = serde_json::from_str("{}").unwrap();
        assert!(old.toolbar);
        let mut prefs = IdePreferences::default();
        assert!(prefs.toolbar);
        prefs.toolbar = false;
        let json = serde_json::to_string(&prefs).unwrap();
        let restored: IdePreferences = serde_json::from_str(&json).unwrap();
        assert!(!restored.toolbar);
    }

    #[test]
    fn compact_mode_defaults_false_and_round_trips() {
        let old: IdePreferences = serde_json::from_str("{}").unwrap();
        assert!(!old.compact_mode);
        let mut prefs = IdePreferences::default();
        assert!(!prefs.compact_mode);
        prefs.compact_mode = true;
        let json = serde_json::to_string(&prefs).unwrap();
        let restored: IdePreferences = serde_json::from_str(&json).unwrap();
        assert!(restored.compact_mode);
    }

    #[test]
    fn power_save_mode_defaults_false_and_round_trips() {
        let old: IdePreferences = serde_json::from_str("{}").unwrap();
        assert!(!old.power_save_mode);
        let mut prefs = IdePreferences::default();
        assert!(!prefs.power_save_mode);
        prefs.power_save_mode = true;
        let json = serde_json::to_string(&prefs).unwrap();
        let restored: IdePreferences = serde_json::from_str(&json).unwrap();
        assert!(restored.power_save_mode);
    }
}
