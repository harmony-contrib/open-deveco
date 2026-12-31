//! Host preferences. Execution grants are local to one workspace and are
//! deliberately absent from both portable settings and project metadata.
use serde::{Deserialize, Serialize};
use std::{
    hash::{DefaultHasher, Hash, Hasher},
    path::{Component, Path, PathBuf},
};

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DeveloperToolPreferences {
    pub debugger: DebuggerPreferences,
    pub ohpm: OhpmPreferences,
    pub external_tools: Vec<ExternalTool>,
    pub hvigor: HvigorPreferences,
    pub clangd_index: ClangdIndexMode,
    pub memory: MemorySettings,
    pub graphics_profiler: GraphicsProfilerPreferences,
    /// Local permission to configure native modules on open and CMake changes.
    pub cmake_sync: std::collections::BTreeSet<PathBuf>,
    pub auto_sync: std::collections::BTreeSet<PathBuf>,
    /// Workspaces explicitly trusted to run project scripts, builds and tasks.
    /// Identity is the exact normalized workspace root; trusted parents and
    /// subdirectories keep their own decisions.
    pub trusted_workspaces: std::collections::BTreeSet<PathBuf>,
}

impl DeveloperToolPreferences {
    /// Whether exactly this workspace root was explicitly trusted.
    pub fn is_workspace_trusted(&self, root: &Path) -> bool {
        let key = crate::path::normalize_workspace_path(root);
        self.trusted_workspaces.contains(&key)
    }

    /// Record an explicit trust grant for one workspace root.
    pub fn trust_workspace(&mut self, root: &Path) -> bool {
        let key = crate::path::normalize_workspace_path(root);
        self.trusted_workspaces.insert(key)
    }

    /// Revoke the trust grant for one workspace root.
    pub fn revoke_workspace_trust(&mut self, root: &Path) -> bool {
        let key = crate::path::normalize_workspace_path(root);
        self.trusted_workspaces.remove(&key)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ClangdIndexMode {
    /// Index the whole project in the background.
    #[default]
    Project,
    /// Index only files opened in the editor.
    OpenFiles,
    /// Do not start a background index.
    Disabled,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct MemorySettings {
    /// Legacy IDE heap values retained for configuration compatibility. The
    /// native desktop host has no runtime heap-limit control, so Settings does
    /// not edit or apply these values.
    pub ide_xms_mb: u32,
    /// See [`Self::ide_xms_mb`].
    pub ide_xmx_mb: u32,
    pub hvigor_xms_mb: u32,
    pub hvigor_xmx_mb: u32,
    pub daemon_xms_mb: u32,
    pub daemon_xmx_mb: u32,
}

impl Default for MemorySettings {
    fn default() -> Self {
        Self {
            ide_xms_mb: 128,
            ide_xmx_mb: 2048,
            hvigor_xms_mb: 128,
            hvigor_xmx_mb: 1536,
            daemon_xms_mb: 128,
            daemon_xmx_mb: 1536,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum GraphicsCaptureScope {
    /// Capture the next presented frame.
    #[default]
    NextPresent,
    /// Capture the requested number of consecutive presented frames.
    RelatedPresents,
}

/// Graphics Profiler settings. The built-in collector reads RenderService
/// frames; the executable path is optional for future external backends.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct GraphicsProfilerPreferences {
    pub executable: String,
    pub capture_count: u8,
    pub scope: GraphicsCaptureScope,
    pub ref_all_resources: bool,
    pub verify_buffer_access: bool,
}

impl Default for GraphicsProfilerPreferences {
    fn default() -> Self {
        Self {
            executable: String::new(),
            capture_count: 1,
            scope: GraphicsCaptureScope::NextPresent,
            ref_all_resources: false,
            verify_buffer_access: false,
        }
    }
}

fn valid_heap_max(max: u32) -> bool {
    (16..=65536).contains(&max)
}

fn valid_heap_pair(min: u32, max: u32) -> bool {
    valid_heap_max(min) && valid_heap_max(max) && min <= max
}

impl MemorySettings {
    /// Every stored heap size stays within a sane range and starts no higher
    /// than its maximum, including legacy IDE values.
    pub fn valid(&self) -> bool {
        valid_heap_pair(self.ide_xms_mb, self.ide_xmx_mb)
            && valid_heap_pair(self.hvigor_xms_mb, self.hvigor_xmx_mb)
            && valid_heap_pair(self.daemon_xms_mb, self.daemon_xmx_mb)
    }

    /// Limits that Settings can apply: maximum heaps for Hvigor and its daemon.
    /// Legacy IDE heap and initial-heap values are retained for configuration
    /// compatibility but do not block saving.
    pub fn valid_applied(&self) -> bool {
        valid_heap_max(self.hvigor_xmx_mb) && valid_heap_max(self.daemon_xmx_mb)
    }

    /// Heap limits exposed in Settings stay within range with `-Xms <= -Xmx`.
    /// Legacy IDE heap fields are not editable on the native host and must not
    /// block saving unrelated build-tool limits.
    pub fn valid_editable(&self) -> bool {
        valid_heap_pair(self.hvigor_xms_mb, self.hvigor_xmx_mb)
            && valid_heap_pair(self.daemon_xms_mb, self.daemon_xmx_mb)
    }
}

impl GraphicsProfilerPreferences {
    /// Capture count is bounded to the 1..=10 range shown in the tool window.
    pub fn effective_count(&self) -> usize {
        usize::from(self.capture_count.clamp(1, 10))
    }

    pub fn validate(&self) -> Result<(), &'static str> {
        if !(1..=10).contains(&self.capture_count) {
            return Err("graphics_profiler.bad_count");
        }
        if self.executable.chars().any(|c| c.is_control() || c == '\0') {
            return Err("graphics_profiler.bad_executable");
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DebuggerPreferences {
    pub skip_sdk: bool,
    pub smart_step: bool,
    pub lldb_port: Option<u16>,
    pub log_packets: bool,
    pub hot_swap: HotSwap,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum HotSwap {
    #[default]
    Configuration,
    OnSave,
    Manual,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct OhpmPreferences {
    pub proxy: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct HvigorPreferences {
    pub offline: bool,
    pub log_level: Option<HvigorLogLevel>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum HvigorLogLevel {
    Debug,
    Info,
    Warn,
    Error,
}

impl HvigorLogLevel {
    pub fn flag(self) -> &'static str {
        match self {
            Self::Debug => "--debug",
            Self::Info => "--info",
            Self::Warn => "--warn",
            Self::Error => "--error",
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(default)]
pub struct ExternalTool {
    pub workspace: PathBuf,
    pub name: String,
    pub group: String,
    pub description: String,
    pub program: String,
    /// For a workspace macro this pins the absolute path the user confirmed.
    /// A project-supplied relative path alone never grants permission to run.
    pub approved_project_program: Option<PathBuf>,
    pub arguments: Vec<String>,
    pub directory: String,
    pub synchronize: bool,
    pub console: ToolConsole,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(default)]
pub struct ToolConsole {
    pub show_output: bool,
    pub activate_stdout: bool,
    pub activate_stderr: bool,
}

impl Default for ToolConsole {
    fn default() -> Self {
        Self {
            show_output: true,
            activate_stdout: true,
            activate_stderr: true,
        }
    }
}

impl ExternalTool {
    pub const PREFIX: &'static str = "ide.external:";
    /// Expand a workspace program for review without consulting the filesystem.
    /// The desktop checks its physical target immediately before execution.
    pub fn project_program_path(&self) -> Option<PathBuf> {
        let tail = self.program.strip_prefix("$ProjectFileDir$/")?;
        let path = Path::new(tail);
        if !self.workspace.is_absolute()
            || self.workspace.to_str()?.chars().any(char::is_control)
            || self
                .workspace
                .components()
                .any(|part| part == Component::ParentDir)
            || tail.is_empty()
            || tail.contains(['\\', ':'])
            || tail.chars().any(char::is_control)
            || tail.split('/').any(|part| matches!(part, "" | "." | ".."))
            || !path
                .components()
                .all(|part| matches!(part, Component::Normal(_)))
        {
            return None;
        }
        Some(self.workspace.join(path))
    }

    /// Resolve only absolute programs or a confirmed macro for this workspace.
    pub fn approved_program(&self) -> Option<&Path> {
        let program = Path::new(&self.program);
        if !self.workspace.is_absolute() || self.program.chars().any(char::is_control) {
            return None;
        }
        if program.is_absolute() && self.approved_project_program.is_none() {
            return Some(program);
        }
        let approved = self.approved_project_program.as_deref()?;
        (approved == self.project_program_path()?).then_some(approved)
    }

    /// The ID remains stable across edits, the revision invalidates open menus.
    pub fn action(&self) -> crate::plugin::ToolAction {
        let mut revision = DefaultHasher::new();
        self.hash(&mut revision);
        crate::plugin::ToolAction {
            id: format!("{}{}", Self::PREFIX, self.name),
            title: self.name.clone(),
            point: "run.task".into(),
            generation: revision.finish(),
            debugger: false,
            test_cases: false,
            test_coverage: false,
            coverage_only: false,
            test_debug: None,
            discovery_events: Vec::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn old_direct_tools_keep_console_output_and_changes_revoke_actions() {
        let mut tool: ExternalTool = serde_json::from_str(r#"{"name":"inspect"}"#).unwrap();
        tool.workspace = std::env::temp_dir();
        tool.program = std::env::current_exe()
            .unwrap()
            .to_string_lossy()
            .into_owned();
        assert_eq!(tool.approved_program(), Some(Path::new(&tool.program)));
        assert!(
            tool.console.show_output
                && tool.console.activate_stdout
                && tool.console.activate_stderr
        );
        let revision = tool.action().generation;
        tool.console.activate_stdout = false;
        assert_ne!(revision, tool.action().generation);
        let json = serde_json::to_string(&tool).unwrap();
        assert_eq!(serde_json::from_str::<ExternalTool>(&json).unwrap(), tool);
    }

    #[test]
    fn a_macro_requires_consent_for_the_exact_program_and_project() {
        let mut tool = ExternalTool {
            workspace: std::env::temp_dir().join("test project"),
            program: "$ProjectFileDir$/bin/my tool".into(),
            ..Default::default()
        };
        assert!(tool.approved_program().is_none());
        tool.approved_project_program = tool.project_program_path();
        assert_eq!(
            tool.approved_program().unwrap(),
            tool.workspace.join("bin/my tool")
        );
        tool.program.push('2');
        assert!(tool.approved_program().is_none());
        tool.program.pop();
        tool.workspace.push("other");
        assert!(tool.approved_program().is_none());
        for invalid in [
            "",
            "../escape",
            "bin/../escape",
            "/abs",
            r"..\escape",
            "c:/escape",
            "bin/.",
            "a\nb",
        ] {
            tool.program = format!("$ProjectFileDir$/{invalid}");
            assert!(tool.project_program_path().is_none(), "{invalid}");
        }
    }
}

#[cfg(test)]
mod trust_tests {
    use super::*;

    #[test]
    fn trusted_workspaces_are_exact_normalized_roots() {
        let parent = std::env::temp_dir().join("open_deveco_trust_parent");
        let child = parent.join("child");
        let mut prefs = DeveloperToolPreferences::default();
        assert!(!prefs.is_workspace_trusted(&parent));
        assert!(prefs.trust_workspace(&child));
        assert!(prefs.is_workspace_trusted(&child));
        assert!(!prefs.is_workspace_trusted(&child.join("..")));
        assert!(!prefs.is_workspace_trusted(&parent));
        assert!(prefs.trust_workspace(&parent));
        assert!(prefs.is_workspace_trusted(&parent));
        assert!(prefs.revoke_workspace_trust(&parent));
        assert!(!prefs.is_workspace_trusted(&parent));
        assert!(prefs.is_workspace_trusted(&child));

        let old: DeveloperToolPreferences = serde_json::from_str("{}").unwrap();
        assert!(old.trusted_workspaces.is_empty());
        let json = serde_json::to_string(&prefs).unwrap();
        let restored: DeveloperToolPreferences = serde_json::from_str(&json).unwrap();
        assert_eq!(restored, prefs);
    }
}

#[cfg(test)]
mod memory_tests {
    use super::*;

    #[test]
    fn legacy_ide_heap_values_round_trip_without_blocking_editable_limits() {
        let mut legacy: MemorySettings = serde_json::from_str(
            r#"{"ide_xms_mb":512,"ide_xmx_mb":4096,"hvigor_xms_mb":256,"hvigor_xmx_mb":2048}"#,
        )
        .unwrap();
        assert_eq!(legacy.ide_xms_mb, 512);
        assert_eq!(legacy.ide_xmx_mb, 4096);
        assert_eq!(legacy.hvigor_xmx_mb, 2048);
        assert_eq!(legacy.daemon_xmx_mb, 1536);
        let restored: MemorySettings =
            serde_json::from_str(&serde_json::to_string(&legacy).unwrap()).unwrap();
        assert_eq!(restored, legacy);

        legacy.ide_xms_mb = 0;
        legacy.ide_xmx_mb = 0;
        assert!(!legacy.valid());
        assert!(legacy.valid_editable());

        legacy.hvigor_xms_mb = 2048;
        legacy.hvigor_xmx_mb = 1024;
        assert!(!legacy.valid_editable());

        let missing: MemorySettings = serde_json::from_str("{}").unwrap();
        assert_eq!(missing, MemorySettings::default());
    }

    #[test]
    fn applied_limits_ignore_stored_initial_heaps() {
        let mut memory = MemorySettings {
            hvigor_xmx_mb: 512,
            daemon_xmx_mb: 768,
            ..Default::default()
        };
        assert!(memory.valid() && memory.valid_applied());
        memory.hvigor_xms_mb = 1024;
        assert!(!memory.valid());
        assert!(memory.valid_applied());
        memory.daemon_xmx_mb = 0;
        assert!(!memory.valid_applied());
        let old: MemorySettings = serde_json::from_str("{}").unwrap();
        assert_eq!(old, MemorySettings::default());
    }
}

#[cfg(test)]
mod graphics_profiler_tests {
    use super::*;

    #[test]
    fn graphics_profiler_settings_default_count_and_validate_range() {
        let defaults = GraphicsProfilerPreferences::default();
        assert_eq!(defaults.effective_count(), 1);
        assert_eq!(defaults.scope, GraphicsCaptureScope::NextPresent);
        assert!(defaults.validate().is_ok());

        let mut prefs: GraphicsProfilerPreferences =
            serde_json::from_str(r#"{"capture_count":3,"scope":"RelatedPresents"}"#).unwrap();
        assert_eq!(prefs.effective_count(), 3);
        assert_eq!(prefs.scope, GraphicsCaptureScope::RelatedPresents);
        assert!(!prefs.ref_all_resources);
        prefs.capture_count = 12;
        assert_eq!(prefs.effective_count(), 10);
        assert_eq!(prefs.validate(), Err("graphics_profiler.bad_count"));
        prefs.capture_count = 2;
        prefs.executable = "bad\npath".into();
        assert_eq!(prefs.validate(), Err("graphics_profiler.bad_executable"));
        let old: DeveloperToolPreferences = serde_json::from_str("{}").unwrap();
        assert_eq!(
            old.graphics_profiler,
            GraphicsProfilerPreferences::default()
        );
    }
}
