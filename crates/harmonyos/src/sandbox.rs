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
