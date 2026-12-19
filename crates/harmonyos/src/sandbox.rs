//! No desktop CLI, PTY, device or debugger can be spawned by these services.
//! Enumeration returns an empty list. Explicit operations report the missing backend.
use open_deveco_core::*;
use std::path::Path;

pub(super) struct Sandbox;

impl SdkService for Sandbox {
    fn name(&self) -> &'static str {
        "harmonyos-unavailable-sdk"
    }
    fn scan_installed_versions(&self, _: &Path) -> CoreResult<Vec<SdkInstalledVersion>> {
        Err(CoreError::NotImplemented("desktop SDK"))
    }
    fn list_sdk_packages(
        &self,
        _: &Path,
        _: Option<&str>,
        _: Option<&str>,
    ) -> CoreResult<Vec<SdkPackageInfo>> {
        Err(CoreError::NotImplemented("desktop SDK"))
    }
    fn install_sdk_packages(
        &self,
        _: &Path,
        _: &[SdkPackageInfo],
        _: Option<&str>,
        _: Option<&str>,
        _: &(dyn Fn(SdkDownloadProgress) + Send + Sync),
        _: &(dyn Fn() -> bool + Send + Sync),
    ) -> CoreResult<Vec<SdkInstalledVersion>> {
        Err(CoreError::NotImplemented("desktop SDK"))
    }
    fn uninstall_sdk_package(&self, _: &Path, _: &str, _: Option<&str>) -> CoreResult<()> {
        Err(CoreError::NotImplemented("desktop SDK"))
    }
    fn save_sdk_manager_config(&self, _: &SdkManagerConfig) -> CoreResult<()> {
        Err(CoreError::NotImplemented("desktop SDK"))
    }
}

impl BuildService for Sandbox {
    fn name(&self) -> &'static str {
        "harmonyos-unavailable-build"
    }
    fn sync_project(&self, _: &Path) -> CoreResult<()> {
        Err(CoreError::NotImplemented("arkdown sync"))
    }
    fn build(&self, _: &Path, _: BuildTarget, _: bool) -> CoreResult<BuildArtifact> {
        Err(CoreError::NotImplemented("arkdown build"))
    }
}

impl DeviceService for Sandbox {
    fn name(&self) -> &'static str {
        "harmonyos-unavailable-device"
    }
    fn list_devices(&self) -> CoreResult<Vec<DeviceInfo>> {
        Ok(Vec::new())
    }
    fn install_package(&self, _: &str, _: &Path) -> CoreResult<()> {
        Err(CoreError::NotImplemented("hdc install"))
    }
}

impl DapService for Sandbox {
    fn name(&self) -> &'static str {
        "harmonyos-unavailable-dap"
    }
    fn start_session(&self, _: DebugSessionConfig) -> CoreResult<DebugSessionHandle> {
        Err(CoreError::NotImplemented("arkts-dap"))
    }
    fn stop_session(&self, _: &DebugSessionHandle) -> CoreResult<()> {
        Ok(())
    }
}

impl ProfilerService for Sandbox {
    fn name(&self) -> &'static str {
        "harmonyos-unavailable-profiler"
    }
    fn start_capture(&self, _: &str, _: ProfileSampleKind) -> CoreResult<()> {
        Err(CoreError::NotImplemented("profiler"))
    }
    fn stop_capture(&self, _: &str) -> CoreResult<()> {
        Ok(())
    }
}

impl TerminalService for Sandbox {
    fn name(&self) -> &'static str {
        "harmonyos-unavailable-terminal"
    }
    fn open_session(&self, _: &Path, _: Option<&Path>, _: u16, _: u16) -> CoreResult<u64> {
        Err(CoreError::NotImplemented("terminal"))
    }
    fn write_input(&self, _: u64, _: &[u8]) -> CoreResult<()> {
        Err(CoreError::NotImplemented("terminal"))
    }
    fn resize_session(&self, _: u64, _: u16, _: u16) -> CoreResult<()> {
        Err(CoreError::NotImplemented("terminal"))
    }
    fn drain_output(&self, _: u64) -> CoreResult<Option<Vec<u8>>> {
        Err(CoreError::NotImplemented("terminal"))
    }
    fn close_session(&self, _: u64) -> CoreResult<()> {
        Err(CoreError::NotImplemented("terminal"))
    }
}

pub(super) struct Toolchain(pub LanguageId, pub &'static str);

impl LanguageToolchainService for Toolchain {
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
            notes: "Desktop toolchains are unavailable in the application sandbox".to_owned(),
        }
    }

    fn build_command_preview(&self, _: &Path, _: &ToolchainSettings) -> CoreResult<Vec<String>> {
        Err(CoreError::NotImplemented(self.1))
    }
}

impl TestService for Sandbox {
    fn name(&self) -> &'static str {
        "harmonyos-unavailable-hypium"
    }
    fn discover(&self, _: &ProjectInfo) -> CoreResult<Vec<TestSuite>> {
        Ok(Vec::new())
    }
    fn run(
        &self,
        _: &TestRunRequest,
        _: &std::sync::atomic::AtomicBool,
        _: &mut dyn FnMut(TestEvent),
    ) -> CoreResult<TestRunReport> {
        Err(CoreError::NotImplemented("Hypium"))
    }
}
