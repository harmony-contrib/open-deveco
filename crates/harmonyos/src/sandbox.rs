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
