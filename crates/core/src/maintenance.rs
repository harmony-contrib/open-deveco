//! IDE self-maintenance: update checks, diagnostic bundles, crash reports,
//! plugin diagnostics and optional memory reporting.
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum UpdateChannel {
    #[default]
    Stable,
    Preview,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct MaintenanceSettings {
    /// Check for updates on application start.
    pub auto_check: bool,
    pub channel: UpdateChannel,
    /// A version the user asked to skip; it does not notify again.
    pub ignored_version: Option<String>,
    /// Show process memory usage in the status bar.
    pub show_memory: bool,
}

impl Default for MaintenanceSettings {
    fn default() -> Self {
        Self {
            auto_check: true,
            channel: UpdateChannel::Stable,
            ignored_version: None,
            show_memory: false,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppUpdateInfo {
    pub current_version: String,
    pub latest_version: String,
    pub available: bool,
    /// Release notes in plain text.
    pub notes: String,
    /// HTTPS page or asset URL for manual download.
    pub download_url: String,
    pub prerelease: bool,
}

/// Plugin identifiers and versions only. Source paths stay on the host.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BundlePlugin {
    pub id: String,
    pub name: String,
    pub version: String,
    pub enabled: bool,
}

/// Everything a diagnostic archive needs. Never includes project sources:
/// only log files and system metadata are collected.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiagnosticBundleRequest {
    pub archive: PathBuf,
    pub app_version: String,
    pub log_files: Vec<PathBuf>,
    pub plugins: Vec<BundlePlugin>,
    pub home_dir: Option<PathBuf>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiagnosticBundle {
    pub archive: PathBuf,
    pub entries: Vec<String>,
    pub bytes: u64,
}

/// A report written by the panic hook and read on the next start.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CrashReport {
    pub timestamp: u64,
    pub app_version: String,
    pub os: String,
    pub message: String,
    pub location: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginDiagnosticEntry {
    pub id: String,
    pub name: String,
    pub version: String,
    pub enabled: bool,
    /// Time spent loading or compiling the component, if ever loaded.
    pub load_ms: Option<u64>,
    pub last_error: Option<String>,
    pub timeouts: u64,
    pub traps: u64,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MemoryUsage {
    pub rss_bytes: u64,
    pub total_bytes: Option<u64>,
}

/// Host-owned maintenance capabilities. The UI only calls this trait and
/// never performs network requests, log scanning, or panic handling itself.
pub trait AppMaintenanceService: Send + Sync {
    fn name(&self) -> &'static str;

    fn current_version(&self) -> String {
        env!("CARGO_PKG_VERSION").to_owned()
    }

    fn settings(&self) -> MaintenanceSettings {
        MaintenanceSettings::default()
    }

    fn save_settings(&self, _settings: &MaintenanceSettings) -> crate::CoreResult<()> {
        Ok(())
    }

    /// Blocking network check. Hosts must honor the channel, ignored version
    /// and configured proxy; offline failures must be reported as errors so
    /// callers can log them silently.
    fn check_update(&self, _settings: &MaintenanceSettings) -> crate::CoreResult<AppUpdateInfo> {
        Err(crate::CoreError::NotImplemented("app update check"))
    }

    fn export_diagnostic_bundle(
        &self,
        _request: &DiagnosticBundleRequest,
    ) -> crate::CoreResult<DiagnosticBundle> {
        Err(crate::CoreError::NotImplemented("diagnostic bundle"))
    }

    fn last_crash(&self) -> crate::CoreResult<Option<CrashReport>> {
        Ok(None)
    }

    fn dismiss_crash(&self) -> crate::CoreResult<()> {
        Ok(())
    }

    fn plugin_diagnostics(&self) -> Vec<PluginDiagnosticEntry> {
        Vec::new()
    }

    fn memory_usage(&self) -> Option<MemoryUsage> {
        None
    }
}

/// A maintenance service with no side effects for headless tests.
pub struct NoMaintenance;

impl AppMaintenanceService for NoMaintenance {
    fn name(&self) -> &'static str {
        "no-maintenance"
    }
}
