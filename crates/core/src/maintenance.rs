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
    /// Optional HTTPS link to this distribution's satisfaction survey.
    /// Builds without a real survey channel leave this unset; the UI then
    /// explains that the entry is unavailable instead of linking elsewhere.
    /// The value is distribution configuration and is not persisted in the
    /// user's preference file.
    #[serde(default = "default_survey_url", skip_serializing)]
    pub satisfaction_survey_url: Option<String>,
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
            satisfaction_survey_url: default_survey_url(),
        }
    }
}

fn default_survey_url() -> Option<String> {
    option_env!("OPEN_DEVECO_SATISFACTION_SURVEY_URL")
        .and_then(controlled_survey_url)
        .map(str::to_owned)
}

/// Accept only a plain HTTPS endpoint without embedded credentials, spaces or
/// control characters. This keeps both survey entry points on one controlled
/// address and rejects malformed distribution settings.
fn controlled_survey_url(value: &str) -> Option<&str> {
    let value = value.trim();
    let rest = value.strip_prefix("https://")?;
    let host = rest.split(['/', '?', '#']).next()?;
    if host.is_empty()
        || host.contains('@')
        || value
            .chars()
            .any(|ch| ch.is_whitespace() || ch.is_control())
    {
        return None;
    }
    Some(value)
}

impl MaintenanceSettings {
    /// Return the validated satisfaction survey URL for this distribution.
    pub fn survey_url(&self) -> Option<&str> {
        controlled_survey_url(self.satisfaction_survey_url.as_deref()?)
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

/// Describes whether the host can sample its own process memory for the
/// status-bar monitor and warning threshold.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MemorySamplingCapability {
    /// The host samples resident memory through
    /// [`AppMaintenanceService::memory_bytes`].
    Supported,
    /// The host cannot sample process memory. The UI must explain this reason
    /// instead of offering monitor and threshold controls.
    Unsupported(MemorySamplingUnavailableReason),
}

impl MemorySamplingCapability {
    pub fn is_supported(self) -> bool {
        matches!(self, Self::Supported)
    }
}

/// Why the current host cannot sample its own memory.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MemorySamplingUnavailableReason {
    /// The host did not register an [`AppMaintenanceService`].
    NoMaintenanceService,
    /// The registered maintenance service does not implement memory sampling.
    ServiceUnsupported,
}

/// Calling code schedules blocking file and network operations off the UI thread.
pub trait AppMaintenanceService: Send + Sync {
    fn check_update(
        &self,
        channel: UpdateChannel,
        http_proxy: &str,
    ) -> CoreResult<Option<AppUpdateInfo>>;
    fn export_bundle(&self, enabled_plugins: &[(String, String)]) -> CoreResult<DiagnosticBundle>;
    /// Consume the previous session's notice once, keeping the report on disk.
    fn take_crash_report(&self) -> Option<PathBuf>;
    /// Report whether the host can sample process memory. Only a supported
    /// host is sampled and offered status-bar monitoring and warning controls.
    fn memory_sampling(&self) -> MemorySamplingCapability {
        MemorySamplingCapability::Unsupported(MemorySamplingUnavailableReason::ServiceUnsupported)
    }
    /// Read current resident memory in bytes. Hosts report
    /// [`MemorySamplingCapability::Supported`] when this data is available.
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
    /// Fallback font family for glyphs missing from the primary font.
    /// Missing in older exports.
    #[serde(default)]
    pub fallback_font: String,
    pub font_size: u16,
    pub line_height_percent: u16,
    /// Weight of the editor's main text. Missing in older exports.
    #[serde(default = "default_editor_font_weight")]
    pub font_weight: u16,
    /// Weight of bold editor text. Missing in older exports.
    #[serde(default = "default_bold_font_weight")]
    pub bold_font_weight: u16,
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

fn default_editor_font_weight() -> u16 {
    crate::model::DEFAULT_FONT_WEIGHT
}

fn default_bold_font_weight() -> u16 {
    crate::model::DEFAULT_BOLD_FONT_WEIGHT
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
                fallback_font: p.fallback_font.clone(),
                font_size: p.font_size,
                line_height_percent: p.line_height_percent,
                font_weight: p.font_weight,
                bold_font_weight: p.bold_font_weight,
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
            prefs.fallback_font.clone_from(&editor.fallback_font);
            prefs.font_size = editor.font_size;
            prefs.line_height_percent = editor.line_height_percent;
            prefs.font_weight = editor.font_weight;
            prefs.bold_font_weight = editor.bold_font_weight;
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn portable_editor_weights_preserve_legacy_defaults() {
        let legacy: PortableIdeSettings = serde_json::from_str(
            r#"{"version":1,"editor":{"font":"Menlo","font_size":14,"line_height_percent":150,"tab_width":2,"spaces":true,"wrap":false,"ligatures":false,"spell_enabled":true,"inlay_hints":true,"inline_debug_values":true}}"#,
        )
        .unwrap();
        let editor = legacy.editor.unwrap();
        assert!(editor.fallback_font.is_empty());
        assert_eq!(editor.font_weight, crate::model::DEFAULT_FONT_WEIGHT);
        assert_eq!(
            editor.bold_font_weight,
            crate::model::DEFAULT_BOLD_FONT_WEIGHT
        );
        let prefs = crate::IdePreferences {
            font_weight: 300,
            bold_font_weight: 600,
            fallback_font: "Noto Sans CJK SC".into(),
            ..Default::default()
        };
        let mut restored = crate::IdePreferences::default();
        PortableIdeSettings::from(&prefs).apply_to(&mut restored);
        assert_eq!(restored.font_weight, 300);
        assert_eq!(restored.bold_font_weight, 600);
        assert_eq!(restored.fallback_font, "Noto Sans CJK SC");
    }

    #[test]
    fn survey_url_requires_a_controlled_https_endpoint() {
        for invalid in [
            "",
            "http://example.test/survey",
            "https://",
            "https:///survey",
            "https://user:pass@example.test/survey",
            "https://example.test/survey with space",
            " javascript:alert(1)",
        ] {
            let settings = MaintenanceSettings {
                satisfaction_survey_url: Some(invalid.into()),
                ..Default::default()
            };
            assert_eq!(settings.survey_url(), None, "{invalid}");
        }
        let url = "https://example.test/survey?source=ide";
        let settings = MaintenanceSettings {
            satisfaction_survey_url: Some(format!("  {url}  ")),
            ..Default::default()
        };
        assert_eq!(settings.survey_url(), Some(url));
    }

    struct DefaultMaintenance;

    impl AppMaintenanceService for DefaultMaintenance {
        fn check_update(&self, _: UpdateChannel, _: &str) -> CoreResult<Option<AppUpdateInfo>> {
            Ok(None)
        }
        fn export_bundle(&self, _: &[(String, String)]) -> CoreResult<DiagnosticBundle> {
            Err(crate::CoreError::NotImplemented("diagnostic bundle"))
        }
        fn take_crash_report(&self) -> Option<PathBuf> {
            None
        }
        fn memory_bytes(&self) -> Option<u64> {
            None
        }
    }

    #[test]
    fn maintenance_service_reports_unsupported_memory_sampling_by_default() {
        let service = DefaultMaintenance;
        assert_eq!(
            service.memory_sampling(),
            MemorySamplingCapability::Unsupported(
                MemorySamplingUnavailableReason::ServiceUnsupported
            )
        );
        assert!(!service.memory_sampling().is_supported());
        assert!(MemorySamplingCapability::Supported.is_supported());
    }

    #[test]
    fn survey_url_is_not_written_into_saved_preferences() {
        let settings = MaintenanceSettings {
            satisfaction_survey_url: Some("https://example.test/survey".into()),
            ..Default::default()
        };
        let json = serde_json::to_string(&settings).expect("serialize");
        assert!(!json.contains("example.test"));
        let restored: MaintenanceSettings = serde_json::from_str(&json).expect("deserialize");
        assert_eq!(restored.survey_url(), default_survey_url().as_deref());
    }
}
