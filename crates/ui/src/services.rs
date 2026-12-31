use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};

use open_deveco_core::{
    AppServices, Bookmark, BuildArtifact, BuildService, BuildTarget, CoreError, CoreResult,
    DapService, DebugSessionConfig, DebugSessionHandle, DeviceInfo, DeviceService, Diagnostic,
    LanguageId, LanguageToolchainReport, LanguageToolchainService, LogRecordLevel, LogService,
    LspService, OutlineSymbol, PreviewService, PreviewState, ProfileSampleKind, ProfilerService,
    ProjectInfo, ProjectService, ProjectTreeItem, RecentProjectRecord, ResourceEntry,
    SdkDownloadProgress, SdkInstalledVersion, SdkManagerConfig, SdkPackageInfo, SdkService,
    TerminalService, ToolchainSettings,
};

static APP_SERVICES: RwLock<Option<AppServices>> = RwLock::new(None);

/// 后端服务状态快照（可用于无头检查与测试）。
#[derive(Debug, Clone)]
pub struct WorkspaceShellState {
    pub test_backend: &'static str,
    pub lsp_backend: &'static str,
    pub project_backend: &'static str,
    pub build_backend: &'static str,
    pub device_backend: &'static str,
    pub dap_backend: &'static str,
    pub preview_backend: &'static str,
    pub profiler_backend: &'static str,
    pub terminal_backend: &'static str,
    pub log_backend: &'static str,
    pub cj_backend: &'static str,
    pub rs_backend: &'static str,
    pub cpp_backend: &'static str,
}

impl WorkspaceShellState {
    pub fn from_services(services: &AppServices) -> Self {
        Self {
            test_backend: services.tests.name(),
            lsp_backend: services.lsp.name(),
            project_backend: services.project.name(),
            build_backend: services.build.name(),
            device_backend: services.device.name(),
            dap_backend: services.dap.name(),
            preview_backend: services.preview.name(),
            profiler_backend: services.profiler.name(),
            terminal_backend: services.terminal.name(),
            log_backend: services.log.name(),
            cj_backend: services.cj.name(),
            rs_backend: services.rs.name(),
            cpp_backend: services.cpp.name(),
        }
    }
}

/// 由宿主入口（如 `crates/desktop` 或未来鸿蒙宿主）在启动 UI 前注入后端服务。
pub fn set_app_services(services: AppServices) {
    *APP_SERVICES.write().unwrap_or_else(|e| e.into_inner()) = Some(services);
}

/// 获取当前注入的服务集合；独立运行 UI 测试且未显式注入时回退到内部默认桩。
pub fn app_services() -> AppServices {
    if let Some(services) = crate::projects::services() {
        return services;
    }
    default_services()
}

pub(crate) fn default_services() -> AppServices {
    APP_SERVICES
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .clone()
        .unwrap_or_else(fallback_services)
}

/// 无头检测服务装配快照（不创建桌面窗口）。
pub fn inspect_shell_state(services: &AppServices) -> CoreResult<WorkspaceShellState> {
    Ok(WorkspaceShellState::from_services(services))
}

struct FallbackStub;

impl LspService for FallbackStub {
    fn name(&self) -> &'static str {
        "fallback-lsp"
    }
    fn open_document(&self, _: &Path, _: LanguageId, _: &str) -> CoreResult<()> {
        Ok(())
    }
    fn format_document(&self, path: &Path, _: &str) -> CoreResult<String> {
        Err(CoreError::UnsupportedFormatting(
            LanguageId::builtin(path).unwrap_or(LanguageId::PlainText),
        ))
    }
    fn lint_document(&self, _: &Path, _: &str) -> CoreResult<Vec<Diagnostic>> {
        Ok(Vec::new())
    }
}

#[cfg(test)]
#[derive(Default, Clone)]
struct FallbackBookmarks(std::collections::HashMap<PathBuf, Vec<Bookmark>>);

#[cfg(test)]
#[derive(Default, Clone)]
struct FallbackBreakpoints(std::collections::HashMap<PathBuf, open_deveco_core::DebugBreakpoints>);

impl ProjectService for FallbackStub {
    fn name(&self) -> &'static str {
        "fallback-project"
    }
    fn detect_project(&self, root: &Path) -> CoreResult<ProjectInfo> {
        Ok(ProjectInfo {
            arkui_x: None,
            name: "open-deveco".into(),
            root: root.to_path_buf(),
            bundle_name: Some("com.opendeveco.sample".into()),
            modules: Vec::new(),
            products: Vec::new(),
            build_modes: Vec::new(),
        })
    }
    fn list_recent_projects(&self) -> CoreResult<Vec<RecentProjectRecord>> {
        Ok(Vec::new())
    }
    fn save_recent_project(&self, _: &ProjectInfo) -> CoreResult<()> {
        Ok(())
    }
    fn load_watches(&self, _: &Path) -> CoreResult<Vec<String>> {
        Ok(Vec::new())
    }
    fn save_watches(&self, _: &Path, _: &[String]) -> CoreResult<()> {
        Ok(())
    }
    fn load_breakpoints(&self, root: &Path) -> CoreResult<open_deveco_core::DebugBreakpoints> {
        #[cfg(test)]
        if nsh_core::element::try_global::<()>().is_some() {
            let key = open_deveco_core::path::normalize_workspace_path(root);
            return Ok(nsh_core::element::global::<FallbackBreakpoints>()
                .with_untracked(|store| store.0.get(&key).cloned().unwrap_or_default()));
        }
        let _ = root;
        Ok(Default::default())
    }
    fn save_breakpoints(
        &self,
        root: &Path,
        state: &open_deveco_core::DebugBreakpoints,
    ) -> CoreResult<()> {
        #[cfg(test)]
        if nsh_core::element::try_global::<()>().is_some() {
            if root.as_os_str().is_empty() {
                return Err(CoreError::InvalidInput(
                    "Missing breakpoint workspace".into(),
                ));
            }
            let key = open_deveco_core::path::normalize_workspace_path(root);
            nsh_core::element::global::<FallbackBreakpoints>().update(|store| {
                store.0.insert(key, state.clone());
            });
            return Ok(());
        }
        let _ = (root, state);
        Ok(())
    }
    fn list_project_files(&self, _: &Path) -> CoreResult<Vec<ProjectTreeItem>> {
        Ok(Vec::new())
    }
    fn read_project_file(&self, _: &Path) -> CoreResult<String> {
        Ok(String::new())
    }
    fn write_project_file(&self, _: &Path, _: &str) -> CoreResult<()> {
        Ok(())
    }
    fn rename_project_file(&self, _: &Path, _: &Path) -> CoreResult<()> {
        Ok(())
    }
    fn create_project_entry(&self, _: &Path, _: &Path, _: bool) -> CoreResult<()> {
        Ok(())
    }
    fn delete_project_entry(&self, _: &Path, _: &Path) -> CoreResult<()> {
        Ok(())
    }
    fn index_resources(&self, _: &Path) -> CoreResult<Vec<ResourceEntry>> {
        Ok(Vec::new())
    }
    fn extract_outline(&self, _: &Path, _: &str) -> CoreResult<Vec<OutlineSymbol>> {
        Ok(Vec::new())
    }
    fn load_toolchain_settings(&self) -> CoreResult<ToolchainSettings> {
        Ok(ToolchainSettings::default())
    }
    #[cfg(test)]
    fn load_layouts(&self) -> CoreResult<Option<open_deveco_core::LayoutSettings>> {
        Ok(nsh_core::element::global::<Option<open_deveco_core::LayoutSettings>>().get_untracked())
    }
    #[cfg(test)]
    fn save_layouts(
        &self,
        settings: &open_deveco_core::LayoutSettings,
    ) -> CoreResult<Option<open_deveco_core::LayoutSettings>> {
        // Keep the headless configuration separate from the UI's cached
        // library so tests can emulate a second process writing first.
        settings.validate()?;
        let db = nsh_core::element::global::<Option<open_deveco_core::LayoutSettings>>();
        if db.with_untracked(|s| s.as_ref().map_or(0, |saved| saved.revision)) != settings.revision
        {
            return Ok(None);
        }
        let mut saved = settings.clone();
        saved.revision += 1;
        db.set(Some(saved.clone()));
        Ok(Some(saved))
    }
    #[cfg(test)]
    fn load_theme(&self) -> CoreResult<open_deveco_core::ThemeSettings> {
        if nsh_core::element::try_global::<()>().is_some()
            && let Some(saved) =
                nsh_core::element::global::<Option<open_deveco_core::ThemeSettings>>()
                    .get_untracked()
        {
            return Ok(saved);
        }
        Ok(open_deveco_core::ThemeSettings {
            mode: match self.load_welcome()?.dark {
                None => open_deveco_core::ThemeMode::System,
                Some(true) => open_deveco_core::ThemeMode::Dark,
                Some(false) => open_deveco_core::ThemeMode::Light,
            },
            ..Default::default()
        })
    }
    #[cfg(test)]
    fn save_theme(&self, settings: &open_deveco_core::ThemeSettings) -> CoreResult<()> {
        if nsh_core::element::try_global::<()>().is_some() {
            nsh_core::element::global::<Option<open_deveco_core::ThemeSettings>>()
                .set(Some(settings.clone()));
            return Ok(());
        }
        let _ = settings;
        Ok(())
    }
    fn load_preferences(&self) -> CoreResult<open_deveco_core::IdePreferences> {
        #[cfg(test)]
        if nsh_core::element::try_global::<()>().is_some() {
            return Ok(
                nsh_core::element::global::<Option<open_deveco_core::IdePreferences>>()
                    .get_untracked()
                    .unwrap_or_default(),
            );
        }
        Ok(open_deveco_core::IdePreferences::default())
    }
    fn save_preferences(&self, prefs: &open_deveco_core::IdePreferences) -> CoreResult<()> {
        #[cfg(test)]
        if nsh_core::element::try_global::<()>().is_some() {
            nsh_core::element::global::<Option<open_deveco_core::IdePreferences>>()
                .set(Some(prefs.clone()));
        }
        #[cfg(not(test))]
        let _ = prefs;
        Ok(())
    }
    fn read_inspection_profile(
        &self,
        path: &Path,
    ) -> CoreResult<open_deveco_core::InspectionProfileDocument> {
        #[cfg(test)]
        {
            let source = std::fs::read_to_string(path)
                .map_err(|error| CoreError::InvalidInput(error.to_string()))?;
            open_deveco_core::InspectionProfileDocument::parse_json(&source)
        }
        #[cfg(not(test))]
        {
            let _ = path;
            Err(CoreError::NotImplemented("inspection profile import"))
        }
    }
    fn write_inspection_profile(
        &self,
        path: &Path,
        document: &open_deveco_core::InspectionProfileDocument,
    ) -> CoreResult<()> {
        #[cfg(test)]
        {
            std::fs::write(path, document.to_json()?)
                .map_err(|error| CoreError::InvalidInput(error.to_string()))
        }
        #[cfg(not(test))]
        {
            let _ = (path, document);
            Err(CoreError::NotImplemented("inspection profile export"))
        }
    }
    fn load_bookmarks(&self, root: &Path) -> CoreResult<Vec<Bookmark>> {
        #[cfg(test)]
        let result = Ok(nsh_core::element::global::<FallbackBookmarks>()
            .with_untracked(|store| store.0.get(root).cloned().unwrap_or_default()));
        #[cfg(not(test))]
        let result = {
            let _ = root;
            Ok(Vec::new())
        };
        result
    }
    fn save_bookmarks(&self, root: &Path, bookmarks: &[Bookmark]) -> CoreResult<()> {
        #[cfg(test)]
        nsh_core::element::global::<FallbackBookmarks>().update(|store| {
            store.0.insert(root.to_path_buf(), bookmarks.to_vec());
        });
        #[cfg(not(test))]
        let _ = (root, bookmarks);
        Ok(())
    }
    fn save_toolchain_settings(&self, _: &ToolchainSettings) -> CoreResult<()> {
        Ok(())
    }
    fn load_ui_locale(&self) -> CoreResult<Option<String>> {
        Ok(None)
    }
    fn save_ui_locale(&self, _: Option<&str>) -> CoreResult<()> {
        Ok(())
    }
    fn load_log_level(&self) -> CoreResult<Option<String>> {
        Ok(None)
    }
    fn save_log_level(&self, _: LogRecordLevel) -> CoreResult<()> {
        Ok(())
    }
    fn detect_toolchain_settings(&self) -> CoreResult<ToolchainSettings> {
        Ok(ToolchainSettings::default())
    }
    fn watch_workspace(&self, _: &Path) -> CoreResult<()> {
        Ok(())
    }
    #[cfg(test)]
    fn watch_folders(&self, folders: &[PathBuf]) -> CoreResult<()> {
        folders
            .iter()
            .try_for_each(|path| self.watch_workspace(path))
    }
    fn take_workspace_changed(&self) -> bool {
        false
    }
    fn resolve_resource(&self, _: &Path, _: &str) -> CoreResult<Option<String>> {
        Ok(None)
    }
}

impl SdkService for FallbackStub {
    fn name(&self) -> &'static str {
        "fallback-sdk"
    }
    fn scan_installed_versions(&self, _sdk_root: &Path) -> CoreResult<Vec<SdkInstalledVersion>> {
        Ok(Vec::new())
    }
    fn list_sdk_packages(
        &self,
        _sdk_root: &Path,
        _mirror_url: Option<&str>,
        _proxy_url: Option<&str>,
    ) -> CoreResult<Vec<SdkPackageInfo>> {
        Ok(Vec::new())
    }
    fn install_sdk_packages(
        &self,
        sdk_root: &Path,
        _packages: &[SdkPackageInfo],
        _mirror_url: Option<&str>,
        _proxy_url: Option<&str>,
        _progress: &(dyn Fn(SdkDownloadProgress) + Send + Sync),
        _cancelled: &(dyn Fn() -> bool + Send + Sync),
    ) -> CoreResult<Vec<SdkInstalledVersion>> {
        self.scan_installed_versions(sdk_root)
    }
    fn uninstall_sdk_package(
        &self,
        _sdk_root: &Path,
        _api_version: &str,
        _component: Option<&str>,
    ) -> CoreResult<()> {
        Ok(())
    }
    fn load_sdk_manager_config(&self) -> CoreResult<SdkManagerConfig> {
        Ok(SdkManagerConfig::default())
    }
    fn save_sdk_manager_config(&self, _config: &SdkManagerConfig) -> CoreResult<()> {
        Ok(())
    }
    fn cancel_sdk_task(&self) -> CoreResult<()> {
        Ok(())
    }
}

impl BuildService for FallbackStub {
    fn name(&self) -> &'static str {
        "fallback-build"
    }
    fn sync_project(&self, _: &Path) -> CoreResult<()> {
        Err(CoreError::NotImplemented("arkdown sync"))
    }
    fn build(&self, _: &Path, _: BuildTarget, _: bool) -> CoreResult<BuildArtifact> {
        Err(CoreError::NotImplemented("arkdown build"))
    }
}

impl DeviceService for FallbackStub {
    fn name(&self) -> &'static str {
        "fallback-device"
    }
    fn list_devices(&self) -> CoreResult<Vec<DeviceInfo>> {
        Ok(Vec::new())
    }
    fn install_package(&self, _: &str, _: &Path) -> CoreResult<()> {
        Err(CoreError::NotImplemented("hdc install"))
    }
}

impl DapService for FallbackStub {
    fn name(&self) -> &'static str {
        "fallback-dap"
    }
    fn start_session(&self, _: DebugSessionConfig) -> CoreResult<DebugSessionHandle> {
        Err(CoreError::NotImplemented("arkts-dap"))
    }
    fn stop_session(&self, _: &DebugSessionHandle) -> CoreResult<()> {
        Ok(())
    }
    fn set_watches(&self, _: &str, _: &[String]) -> CoreResult<()> {
        Ok(())
    }
}

impl PreviewService for FallbackStub {
    fn name(&self) -> &'static str {
        "fallback-preview"
    }
    fn state(&self) -> PreviewState {
        PreviewState::Stopped
    }
    fn start_preview(&self, _: &Path) -> CoreResult<()> {
        Err(CoreError::NotImplemented("previewer"))
    }
    fn stop_preview(&self) -> CoreResult<()> {
        Ok(())
    }
}

impl ProfilerService for FallbackStub {
    fn name(&self) -> &'static str {
        "fallback-profiler"
    }
    fn start_capture(&self, _: &str, _: ProfileSampleKind) -> CoreResult<()> {
        Err(CoreError::NotImplemented("profiler"))
    }
    fn stop_capture(&self, _: &str) -> CoreResult<()> {
        Ok(())
    }
}

impl TerminalService for FallbackStub {
    fn name(&self) -> &'static str {
        "fallback-terminal"
    }
    fn open_session(&self, _: &Path, _: Option<&Path>, _: u16, _: u16) -> CoreResult<u64> {
        Err(CoreError::NotImplemented("terminal"))
    }
    fn write_input(&self, _: u64, _: &[u8]) -> CoreResult<()> {
        Ok(())
    }
    fn resize_session(&self, _: u64, _: u16, _: u16) -> CoreResult<()> {
        Ok(())
    }
    fn drain_output(&self, _: u64) -> CoreResult<Option<Vec<u8>>> {
        Ok(None)
    }
    fn close_session(&self, _: u64) -> CoreResult<()> {
        Ok(())
    }
}

impl LogService for FallbackStub {
    fn name(&self) -> &'static str {
        "fallback-log"
    }
    fn level(&self) -> LogRecordLevel {
        LogRecordLevel::Error
    }
    fn set_level(&self, _: LogRecordLevel) {}
    fn log_dir(&self) -> PathBuf {
        open_deveco_core::AppPaths::discover().log_dir
    }
    fn current_log_file(&self) -> PathBuf {
        self.log_dir().join("open-deveco.log")
    }
    fn write(&self, _: LogRecordLevel, _: &str, _: &str) -> CoreResult<bool> {
        Ok(false)
    }
    fn recent_lines(&self, _: usize) -> CoreResult<Vec<String>> {
        Ok(Vec::new())
    }
}

struct FallbackLangStub(LanguageId, &'static str);

impl LanguageToolchainService for FallbackLangStub {
    fn name(&self) -> &'static str {
        self.1
    }

    fn language(&self) -> LanguageId {
        self.0
    }

    fn detect_toolchain(&self, _: Option<&Path>, _: &ToolchainSettings) -> LanguageToolchainReport {
        LanguageToolchainReport {
            language: self.0,
            backend_name: self.1.to_owned(),
            available: false,
            sdk_or_root: None,
            compiler_path: None,
            package_manager_path: None,
            lsp_server_path: None,
            project_files: Vec::new(),
            notes: "fallback toolchain stub".to_owned(),
        }
    }

    fn build_command_preview(&self, _: &Path, _: &ToolchainSettings) -> CoreResult<Vec<String>> {
        Err(CoreError::NotImplemented(self.1))
    }
}

impl open_deveco_core::TestService for FallbackStub {
    fn name(&self) -> &'static str {
        "unavailable"
    }
    fn discover(&self, _: &ProjectInfo) -> CoreResult<Vec<open_deveco_core::TestSuite>> {
        Ok(Vec::new())
    }
    fn run(
        &self,
        _: &open_deveco_core::TestRunRequest,
        _: &std::sync::atomic::AtomicBool,
        _: &mut dyn FnMut(open_deveco_core::TestEvent),
    ) -> CoreResult<open_deveco_core::TestRunReport> {
        Err(CoreError::NotImplemented("Hypium"))
    }
}

#[cfg(test)]
pub(crate) fn test_services() -> AppServices {
    fallback_services()
}

fn fallback_services() -> AppServices {
    let stub = Arc::new(FallbackStub);
    AppServices {
        ai: None,
        plugins: Arc::new(open_deveco_core::plugin::NoPlugins),
        plugin_tools: Arc::new(open_deveco_core::plugin::NoTools),
        syntax: Arc::new(open_deveco_core::NoSyntax),
        lsp: stub.clone(),
        project: stub.clone(),
        tests: stub.clone(),
        sdk: stub.clone(),
        build: stub.clone(),
        device: stub.clone(),
        dap: stub.clone(),
        preview: stub.clone(),
        profiler: stub.clone(),
        terminal: stub.clone(),
        log: stub,
        cj: Arc::new(FallbackLangStub(LanguageId::Cangjie, "fallback-cj")),
        rs: Arc::new(FallbackLangStub(LanguageId::Rust, "fallback-rs")),
        cpp: Arc::new(FallbackLangStub(LanguageId::Cpp, "fallback-cpp")),
    }
}

#[cfg(test)]
pub(crate) mod test_support {
    use super::*;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

    /// Wraps the fallback project service with in-memory keymap persistence and
    /// an injectable save failure for settings draft tests.
    pub(crate) struct KeymapProject {
        inner: Arc<dyn ProjectService>,
        keymap: std::sync::Mutex<open_deveco_core::KeymapSettings>,
        fail_keymap_save: AtomicBool,
        keymap_saves: AtomicUsize,
    }

    impl KeymapProject {
        pub(crate) fn new(
            inner: Arc<dyn ProjectService>,
            initial: open_deveco_core::KeymapSettings,
        ) -> Self {
            Self {
                inner,
                keymap: std::sync::Mutex::new(initial),
                fail_keymap_save: AtomicBool::new(false),
                keymap_saves: AtomicUsize::new(0),
            }
        }

        pub(crate) fn saved_keymap(&self) -> open_deveco_core::KeymapSettings {
            self.keymap.lock().unwrap().clone()
        }

        pub(crate) fn keymap_saves(&self) -> usize {
            self.keymap_saves.load(Ordering::SeqCst)
        }

        pub(crate) fn set_fail_keymap_save(&self, fail: bool) {
            self.fail_keymap_save.store(fail, Ordering::SeqCst);
        }
    }

    impl ProjectService for KeymapProject {
        fn name(&self) -> &'static str {
            "keymap-test-project"
        }
        fn detect_project(&self, root: &Path) -> CoreResult<ProjectInfo> {
            self.inner.detect_project(root)
        }
        fn list_recent_projects(&self) -> CoreResult<Vec<RecentProjectRecord>> {
            self.inner.list_recent_projects()
        }
        fn save_recent_project(&self, project: &ProjectInfo) -> CoreResult<()> {
            self.inner.save_recent_project(project)
        }
        fn list_project_files(&self, root: &Path) -> CoreResult<Vec<ProjectTreeItem>> {
            self.inner.list_project_files(root)
        }
        fn read_project_file(&self, file_path: &Path) -> CoreResult<String> {
            self.inner.read_project_file(file_path)
        }
        fn write_project_file(&self, file_path: &Path, content: &str) -> CoreResult<()> {
            self.inner.write_project_file(file_path, content)
        }
        fn rename_project_file(&self, old_path: &Path, new_path: &Path) -> CoreResult<()> {
            self.inner.rename_project_file(old_path, new_path)
        }
        fn create_project_entry(
            &self,
            workspace_root: &Path,
            relative_path: &Path,
            is_dir: bool,
        ) -> CoreResult<()> {
            self.inner
                .create_project_entry(workspace_root, relative_path, is_dir)
        }
        fn delete_project_entry(
            &self,
            workspace_root: &Path,
            relative_path: &Path,
        ) -> CoreResult<()> {
            self.inner
                .delete_project_entry(workspace_root, relative_path)
        }
        fn index_resources(&self, workspace_root: &Path) -> CoreResult<Vec<ResourceEntry>> {
            self.inner.index_resources(workspace_root)
        }
        fn extract_outline(
            &self,
            file_path: &Path,
            content: &str,
        ) -> CoreResult<Vec<OutlineSymbol>> {
            self.inner.extract_outline(file_path, content)
        }
        fn load_toolchain_settings(&self) -> CoreResult<ToolchainSettings> {
            self.inner.load_toolchain_settings()
        }
        fn save_toolchain_settings(&self, settings: &ToolchainSettings) -> CoreResult<()> {
            self.inner.save_toolchain_settings(settings)
        }
        fn load_ui_locale(&self) -> CoreResult<Option<String>> {
            self.inner.load_ui_locale()
        }
        fn save_ui_locale(&self, locale: Option<&str>) -> CoreResult<()> {
            self.inner.save_ui_locale(locale)
        }
        fn load_log_level(&self) -> CoreResult<Option<String>> {
            self.inner.load_log_level()
        }
        fn save_log_level(&self, level: LogRecordLevel) -> CoreResult<()> {
            self.inner.save_log_level(level)
        }
        fn detect_toolchain_settings(&self) -> CoreResult<ToolchainSettings> {
            self.inner.detect_toolchain_settings()
        }
        fn watch_workspace(&self, workspace_root: &Path) -> CoreResult<()> {
            self.inner.watch_workspace(workspace_root)
        }
        fn take_workspace_changed(&self) -> bool {
            self.inner.take_workspace_changed()
        }
        fn resolve_resource(
            &self,
            workspace_root: &Path,
            resource_expr: &str,
        ) -> CoreResult<Option<String>> {
            self.inner.resolve_resource(workspace_root, resource_expr)
        }
        fn load_preferences(&self) -> CoreResult<open_deveco_core::IdePreferences> {
            self.inner.load_preferences()
        }
        fn save_preferences(&self, prefs: &open_deveco_core::IdePreferences) -> CoreResult<()> {
            self.inner.save_preferences(prefs)
        }
        fn load_keymap(&self) -> CoreResult<open_deveco_core::KeymapSettings> {
            Ok(self.saved_keymap())
        }
        fn save_keymap(&self, settings: &open_deveco_core::KeymapSettings) -> CoreResult<()> {
            if self.fail_keymap_save.load(Ordering::SeqCst) {
                return Err(CoreError::InvalidInput(
                    "simulated keymap persistence failure".into(),
                ));
            }
            *self.keymap.lock().unwrap() = settings.clone();
            self.keymap_saves.fetch_add(1, Ordering::SeqCst);
            Ok(())
        }
    }
}
