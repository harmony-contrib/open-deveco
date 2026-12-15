//! 无头可测试的 IDE UI 状态机与服务调用编排。
//!
//! 将界面交互状态与 `gpui` 渲染细节解耦，保证所有交互动作可在无显示环境单元测试中验证。

use std::path::PathBuf;

use open_deveco_core::{
    AppServices, BuildTarget, DebugSessionConfig, Diagnostic, LanguageId, PreviewState,
    ProfileSampleKind, ProjectInfo,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BottomTab {
    BuildOutput,
    Problems,
    HiLog,
    Terminal,
}

impl BottomTab {
    pub const ALL: [Self; 4] = [
        Self::BuildOutput,
        Self::Problems,
        Self::HiLog,
        Self::Terminal,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::BuildOutput => "Build Output",
            Self::Problems => "Problems",
            Self::HiLog => "HiLog",
            Self::Terminal => "Terminal",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RightPanelTab {
    Previewer,
    Inspector,
    Profiler,
}

impl RightPanelTab {
    pub const ALL: [Self; 3] = [Self::Previewer, Self::Inspector, Self::Profiler];

    pub fn label(self) -> &'static str {
        match self {
            Self::Previewer => "Previewer",
            Self::Inspector => "Inspector",
            Self::Profiler => "Profiler",
        }
    }
}

#[derive(Debug, Clone)]
pub struct FileEntry {
    pub path: String,
    pub display_name: String,
    pub language: LanguageId,
    pub depth: usize,
    pub content: String,
}

#[derive(Clone)]
pub struct WorkspaceViewState {
    pub services: AppServices,
    pub project: ProjectInfo,
    pub files: Vec<FileEntry>,
    pub active_file_index: usize,
    pub active_bottom_tab: BottomTab,
    pub active_right_tab: RightPanelTab,
    pub show_left_sidebar: bool,
    pub show_right_panel: bool,
    pub show_bottom_panel: bool,
    pub selected_target: BuildTarget,
    pub device_summary: String,
    pub status_message: String,
    pub output_logs: Vec<String>,
    pub diagnostics: Vec<Diagnostic>,
}

impl WorkspaceViewState {
    pub fn new(services: AppServices) -> Self {
        let workspace_root = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
        let project = services
            .project
            .detect_project(&workspace_root)
            .unwrap_or_else(|_| ProjectInfo {
                name: "open-deveco".into(),
                root: workspace_root,
                bundle_name: Some("com.example.opendeveco".into()),
                modules: Vec::new(),
            });

        let files = sample_workspace_files();
        let device_summary = match services.device.list_devices() {
            Ok(devices) if !devices.is_empty() => format!("{} device(s)", devices.len()),
            Ok(_) => "No Device (HDC)".into(),
            Err(err) => format!("Device Err: {err}"),
        };

        let mut output_logs = vec![
            format!("[init] Workspace loaded: {}", project.name),
            format!("[lsp] Backend: {}", services.lsp.name()),
            format!("[build] Backend: {}", services.build.name()),
            format!("[device] Backend: {}", services.device.name()),
            format!("[dap] Backend: {}", services.dap.name()),
            format!("[preview] Backend: {}", services.preview.name()),
            format!("[profiler] Backend: {}", services.profiler.name()),
        ];

        if let Some(first) = files.first() {
            let _ = services.lsp.open_document(
                PathBuf::from(&first.path).as_path(),
                first.language,
                &first.content,
            );
            output_logs.push(format!("[lsp] Opened {}", first.path));
        }

        Self {
            services,
            project,
            files,
            active_file_index: 0,
            active_bottom_tab: BottomTab::BuildOutput,
            active_right_tab: RightPanelTab::Previewer,
            show_left_sidebar: true,
            show_right_panel: true,
            show_bottom_panel: true,
            selected_target: BuildTarget::Hap,
            device_summary,
            status_message: "Ready (GPUI Shell)".into(),
            output_logs,
            diagnostics: Vec::new(),
        }
    }

    pub fn active_file(&self) -> Option<&FileEntry> {
        self.files.get(self.active_file_index)
    }

    pub fn select_file(&mut self, index: usize) {
        if let Some(file) = self.files.get(index) {
            self.active_file_index = index;
            let _ = self.services.lsp.open_document(
                PathBuf::from(&file.path).as_path(),
                file.language,
                &file.content,
            );
            self.status_message = format!("Opened {}", file.path);
        }
    }

    pub fn trigger_sync(&mut self) {
        self.active_bottom_tab = BottomTab::BuildOutput;
        match self.services.build.sync_project(&self.project.root) {
            Ok(()) => {
                self.status_message = "Project synced".into();
                self.push_log("[build] Project sync completed.");
            }
            Err(err) => {
                self.status_message = format!("Sync: {err}");
                self.push_log(format!("[build] Sync pending: {err}"));
            }
        }
    }

    pub fn trigger_build(&mut self) {
        self.active_bottom_tab = BottomTab::BuildOutput;
        match self
            .services
            .build
            .build(&self.project.root, self.selected_target, false)
        {
            Ok(artifact) => {
                self.status_message = format!("Built {}", artifact.output_path.display());
                self.push_log(format!(
                    "[build] Artifact ready: {}",
                    artifact.output_path.display()
                ));
            }
            Err(err) => {
                self.status_message = format!("Build: {err}");
                self.push_log(format!("[build] Build pending: {err}"));
            }
        }
    }

    pub fn trigger_debug(&mut self) {
        self.active_bottom_tab = BottomTab::BuildOutput;
        let bundle_name = self
            .project
            .bundle_name
            .clone()
            .unwrap_or_else(|| "com.example.harmonyapp".into());
        let cfg = DebugSessionConfig {
            device_id: self.device_summary.clone(),
            bundle_name,
            ability_name: Some("EntryAbility".into()),
            enable_native_lldb: false,
        };
        match self.services.dap.start_session(cfg) {
            Ok(handle) => {
                self.status_message = format!("Debugging ({})", handle.session_id);
                self.push_log(format!("[dap] Session started: {}", handle.session_id));
            }
            Err(err) => {
                self.status_message = format!("Debug: {err}");
                self.push_log(format!("[dap] Debug pending: {err}"));
            }
        }
    }

    pub fn trigger_lint(&mut self) {
        self.active_bottom_tab = BottomTab::Problems;
        let Some(file) = self.active_file().cloned() else {
            return;
        };
        match self
            .services
            .lsp
            .lint_document(PathBuf::from(&file.path).as_path(), &file.content)
        {
            Ok(diags) => {
                self.status_message = format!("Lint {}: {} issue(s)", file.display_name, diags.len());
                self.push_log(format!(
                    "[lsp] Linted {} -> {} diagnostic(s)",
                    file.path,
                    diags.len()
                ));
                self.diagnostics = diags;
            }
            Err(err) => {
                self.status_message = format!("Lint: {err}");
                self.push_log(format!("[lsp] Lint error: {err}"));
            }
        }
    }

    pub fn trigger_preview(&mut self) {
        self.active_right_tab = RightPanelTab::Previewer;
        let path = self
            .active_file()
            .map(|f| PathBuf::from(&f.path))
            .unwrap_or_else(|| PathBuf::from("entry/src/main/ets/pages/Index.ets"));
        match self.services.preview.start_preview(&path) {
            Ok(()) => {
                self.status_message = "Previewer running".into();
                self.push_log("[preview] Previewer started");
            }
            Err(err) => {
                self.status_message = format!("Preview: {err}");
                self.push_log(format!("[preview] Placeholder: {err}"));
            }
        }
    }

    pub fn trigger_profiler(&mut self) {
        self.active_right_tab = RightPanelTab::Profiler;
        match self
            .services
            .profiler
            .start_capture(&self.device_summary, ProfileSampleKind::Cpu)
        {
            Ok(()) => {
                self.status_message = "Profiler capturing CPU".into();
                self.push_log("[profiler] CPU capture started");
            }
            Err(err) => {
                self.status_message = format!("Profiler: {err}");
                self.push_log(format!("[profiler] Placeholder: {err}"));
            }
        }
    }

    pub fn preview_state(&self) -> PreviewState {
        self.services.preview.state()
    }

    fn push_log(&mut self, line: impl Into<String>) {
        self.output_logs.push(line.into());
        if self.output_logs.len() > 200 {
            let overflow = self.output_logs.len() - 200;
            self.output_logs.drain(0..overflow);
        }
    }
}

fn sample_workspace_files() -> Vec<FileEntry> {
    vec![
        FileEntry {
            path: "entry/src/main/ets/pages/Index.ets".into(),
            display_name: "Index.ets".into(),
            language: LanguageId::ArkTs,
            depth: 2,
            content: [
                "@Entry",
                "@Component",
                "struct Index {",
                "  @State message: string = 'Hello Open-DevEco';",
                "",
                "  build() {",
                "    Column({ space: 12 }) {",
                "      Text(this.message)",
                "        .fontSize(24)",
                "        .fontWeight(FontWeight.Bold)",
                "      Button('Build & Run')",
                "        .onClick(() => {",
                "          this.message = 'Powered by GPUI + Rust';",
                "        })",
                "    }",
                "    .width('100%')",
                "    .height('100%')",
                "    .justifyContent(FlexAlign.Center)",
                "  }",
                "}",
            ]
            .join("\n"),
        },
        FileEntry {
            path: "entry/src/main/module.json5".into(),
            display_name: "module.json5".into(),
            language: LanguageId::Json5,
            depth: 2,
            content: [
                "{",
                "  \"module\": {",
                "    \"name\": \"entry\",",
                "    \"type\": \"entry\",",
                "    \"mainElement\": \"EntryAbility\",",
                "    \"deviceTypes\": [\"phone\", \"tablet\"]",
                "  }",
                "}",
            ]
            .join("\n"),
        },
        FileEntry {
            path: "build-profile.json5".into(),
            display_name: "build-profile.json5".into(),
            language: LanguageId::Json5,
            depth: 0,
            content: [
                "{",
                "  \"app\": {",
                "    \"signingConfigs\": [],",
                "    \"products\": [{ \"name\": \"default\", \"compatibleSdkVersion\": \"5.0.0(12)\" }]",
                "  },",
                "  \"modules\": [{ \"name\": \"entry\", \"srcPath\": \"./entry\" }]",
                "}",
            ]
            .join("\n"),
        },
        FileEntry {
            path: "oh-package.json5".into(),
            display_name: "oh-package.json5".into(),
            language: LanguageId::Json5,
            depth: 0,
            content: [
                "{",
                "  \"modelVersion\": \"5.0.0\",",
                "  \"name\": \"open-deveco-sample\",",
                "  \"version\": \"1.0.0\",",
                "  \"dependencies\": {}",
                "}",
            ]
            .join("\n"),
        },
    ]
}

#[cfg(test)]
mod tests {
    use std::path::Path;
    use std::sync::Arc;

    use open_deveco_core::{
        BuildArtifact, BuildService, CoreError, CoreResult, DapService, DebugSessionHandle,
        DeviceInfo, DeviceService, LspService, PreviewService, ProfilerService, ProjectService,
    };

    use super::*;

    struct StubServices;

    impl LspService for StubServices {
        fn name(&self) -> &'static str { "stub-lsp" }
        fn open_document(&self, _: &Path, _: LanguageId, _: &str) -> CoreResult<()> { Ok(()) }
        fn format_document(&self, _: &Path, s: &str) -> CoreResult<String> { Ok(s.to_string()) }
        fn lint_document(&self, _: &Path, _: &str) -> CoreResult<Vec<Diagnostic>> { Ok(vec![]) }
    }

    impl ProjectService for StubServices {
        fn name(&self) -> &'static str { "stub-project" }
        fn detect_project(&self, root: &Path) -> CoreResult<ProjectInfo> {
            Ok(ProjectInfo {
                name: "demo".into(),
                root: root.to_path_buf(),
                bundle_name: Some("com.demo.app".into()),
                modules: vec![],
            })
        }
        fn resolve_resource(&self, _: &Path, _: &str) -> CoreResult<Option<String>> { Ok(None) }
    }

    impl BuildService for StubServices {
        fn name(&self) -> &'static str { "stub-build" }
        fn sync_project(&self, _: &Path) -> CoreResult<()> { Ok(()) }
        fn build(&self, _: &Path, target: BuildTarget, sign: bool) -> CoreResult<BuildArtifact> {
            Ok(BuildArtifact {
                target,
                output_path: PathBuf::from("entry-default-unsigned.hap"),
                signed: sign,
            })
        }
    }

    impl DeviceService for StubServices {
        fn name(&self) -> &'static str { "stub-device" }
        fn list_devices(&self) -> CoreResult<Vec<DeviceInfo>> { Ok(vec![]) }
        fn install_package(&self, _: &str, _: &Path) -> CoreResult<()> { Ok(()) }
    }

    impl DapService for StubServices {
        fn name(&self) -> &'static str { "stub-dap" }
        fn start_session(&self, _: DebugSessionConfig) -> CoreResult<DebugSessionHandle> {
            Err(CoreError::NotImplemented("dap"))
        }
        fn stop_session(&self, _: &DebugSessionHandle) -> CoreResult<()> { Ok(()) }
    }

    impl PreviewService for StubServices {
        fn name(&self) -> &'static str { "stub-preview" }
        fn state(&self) -> PreviewState { PreviewState::Stopped }
        fn start_preview(&self, _: &Path) -> CoreResult<()> {
            Err(CoreError::NotImplemented("preview"))
        }
        fn stop_preview(&self) -> CoreResult<()> { Ok(()) }
    }

    impl ProfilerService for StubServices {
        fn name(&self) -> &'static str { "stub-profiler" }
        fn start_capture(&self, _: &str, _: ProfileSampleKind) -> CoreResult<()> {
            Err(CoreError::NotImplemented("profiler"))
        }
        fn stop_capture(&self, _: &str) -> CoreResult<()> { Ok(()) }
    }

    fn make_services() -> AppServices {
        let s = Arc::new(StubServices);
        AppServices {
            lsp: s.clone(),
            project: s.clone(),
            build: s.clone(),
            device: s.clone(),
            dap: s.clone(),
            preview: s.clone(),
            profiler: s,
        }
    }

    #[test]
    fn workspace_state_handles_file_selection_and_actions() {
        let mut state = WorkspaceViewState::new(make_services());
        assert_eq!(state.active_file().unwrap().display_name, "Index.ets");

        state.select_file(1);
        assert_eq!(state.active_file().unwrap().display_name, "module.json5");

        state.trigger_build();
        assert!(state.status_message.contains("entry-default-unsigned.hap"));

        state.trigger_lint();
        assert_eq!(state.active_bottom_tab, BottomTab::Problems);
    }
}
