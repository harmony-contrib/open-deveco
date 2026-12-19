//! Host-side IDE maintenance: update checks over GitHub Releases, diagnostic
//! bundles, crash markers and memory usage reporting.
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use open_deveco_core::{
    AppMaintenanceService, AppUpdateInfo, BundlePlugin, CoreError, CoreResult, CrashReport,
    DiagnosticBundle, DiagnosticBundleRequest, MaintenanceSettings, MemoryUsage,
    PluginDiagnosticEntry, ProjectService, UpdateChannel,
};
use serde::Deserialize;

const DEFAULT_RELEASES_URL: &str =
    "https://api.github.com/repos/harmony-contrib/open-deveco/releases?per_page=20";

pub struct MaintenanceService {
    config_path: PathBuf,
    log_dir: PathBuf,
    app_version: String,
    plugins: Arc<dyn open_deveco_core::plugin::PluginService>,
    project: Arc<dyn ProjectService>,
}

impl MaintenanceService {
    pub fn new(
        config_dir: &Path,
        log_dir: PathBuf,
        plugins: Arc<dyn open_deveco_core::plugin::PluginService>,
        project: Arc<dyn ProjectService>,
    ) -> Self {
        Self {
            config_path: config_dir.join("maintenance.json"),
            log_dir,
            app_version: env!("CARGO_PKG_VERSION").to_owned(),
            plugins,
            project,
        }
    }

    fn load(&self) -> MaintenanceSettings {
        fs::read_to_string(&self.config_path)
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default()
    }

    fn crash_path(&self) -> PathBuf {
        open_deveco_log::crash_report_path(&self.log_dir)
    }

    fn proxy_url(&self) -> Option<String> {
        self.project
            .load_preferences()
            .ok()
            .map(|p| p.http_proxy)
            .filter(|p| !p.trim().is_empty())
    }

    fn release_url() -> String {
        std::env::var("OPEN_DEVECO_UPDATE_URL")
            .ok()
            .filter(|v| !v.trim().is_empty())
            .unwrap_or_else(|| DEFAULT_RELEASES_URL.to_owned())
    }
}

#[derive(Deserialize)]
struct ReleaseItem {
    #[serde(default)]
    tag_name: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    body: String,
    #[serde(default)]
    html_url: String,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
}

fn parse_version(tag: &str) -> Option<semver::Version> {
    let clean = tag.trim().trim_start_matches(['v', 'V']);
    semver::Version::parse(clean).ok()
}

fn select_release(
    releases: &[ReleaseItem],
    current: &semver::Version,
    channel: UpdateChannel,
) -> Option<AppUpdateInfo> {
    let mut best: Option<(semver::Version, &ReleaseItem)> = None;
    for item in releases {
        if item.draft {
            continue;
        }
        if channel == UpdateChannel::Stable && item.prerelease {
            continue;
        }
        let Some(version) = parse_version(&item.tag_name) else {
            continue;
        };
        if version <= *current {
            continue;
        }
        match &best {
            Some((existing, _)) if *existing >= version => {}
            _ => best = Some((version, item)),
        }
    }
    let (version, item) = best?;
    Some(AppUpdateInfo {
        current_version: current.to_string(),
        latest_version: version.to_string(),
        available: true,
        notes: if item.body.trim().is_empty() {
            item.name.clone()
        } else {
            item.body.clone()
        },
        download_url: item.html_url.clone(),
        prerelease: item.prerelease,
    })
}

fn fetch_releases(url: &str, proxy: Option<&str>) -> CoreResult<Vec<ReleaseItem>> {
    let mut config = ureq::Agent::config_builder()
        .max_redirects(2)
        .timeout_connect(Some(Duration::from_secs(6)));
    if let Some(proxy) = proxy.filter(|p| !p.trim().is_empty()) {
        let parsed = ureq::Proxy::new(proxy)
            .map_err(|_| CoreError::InvalidInput("Invalid proxy URL".into()))?;
        config = config.proxy(Some(parsed));
    }
    let agent: ureq::Agent = config.build().into();
    let mut response = agent
        .get(url)
        .header("Accept", "application/vnd.github+json")
        .header("User-Agent", "open-deveco")
        .config()
        .timeout_global(Some(Duration::from_secs(12)))
        .build()
        .call()
        .map_err(|e| CoreError::ProcessFailed(format!("update request failed: {e}")))?;
    if response.status().as_u16() != 200 {
        return Err(CoreError::ProcessFailed(format!(
            "update server returned {}",
            response.status().as_u16()
        )));
    }
    let mut bytes = Vec::new();
    std::io::Read::read_to_end(&mut response.body_mut().as_reader(), &mut bytes)
        .map_err(|e| CoreError::ProcessFailed(format!("update response truncated: {e}")))?;
    if bytes.len() > 2 << 20 {
        return Err(CoreError::InvalidInput("update response too large".into()));
    }
    serde_json::from_slice(&bytes)
        .map_err(|e| CoreError::InvalidInput(format!("invalid release metadata: {e}")))
}

fn log_files(log_dir: &Path) -> Vec<PathBuf> {
    let mut files: Vec<PathBuf> = fs::read_dir(log_dir)
        .map(|entries| {
            entries
                .filter_map(|entry| entry.ok().map(|e| e.path()))
                .filter(|p| p.is_file() && p.extension().and_then(|e| e.to_str()) == Some("log"))
                .collect()
        })
        .unwrap_or_default();
    files.sort();
    files.reverse();
    files.truncate(16);
    files
}

fn os_label() -> String {
    format!("{} {}", std::env::consts::OS, std::env::consts::ARCH)
}

pub fn install_panic_hook(log_dir: PathBuf) {
    let path = open_deveco_log::crash_report_path(&log_dir);
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        // Writing the report must never panic recursively.
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let message = info
                .payload()
                .downcast_ref::<&str>()
                .map(|s| (*s).to_owned())
                .or_else(|| info.payload().downcast_ref::<String>().cloned())
                .unwrap_or_else(|| "unknown panic".to_owned());
            let location = info
                .location()
                .map(|l| format!("{}:{}", l.file(), l.line()));
            let home = dirs_home();
            let report = CrashReport {
                timestamp: SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_secs(),
                app_version: env!("CARGO_PKG_VERSION").to_owned(),
                os: os_label(),
                message: open_deveco_log::sanitize_line(&message, home.as_deref()),
                location: location.map(|l| open_deveco_log::sanitize_line(&l, home.as_deref())),
            };
            let _ = open_deveco_log::write_crash_report(&path, &report);
        }));
        if result.is_err() {
            // Ignore secondary failures and let the default hook print the panic.
        }
        default_hook(info);
    }));
}

fn dirs_home() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
}

impl AppMaintenanceService for MaintenanceService {
    fn name(&self) -> &'static str {
        "maintenance(update+diagnostics+crash)"
    }

    fn current_version(&self) -> String {
        self.app_version.clone()
    }

    fn settings(&self) -> MaintenanceSettings {
        self.load()
    }

    fn save_settings(&self, settings: &MaintenanceSettings) -> CoreResult<()> {
        if let Some(dir) = self.config_path.parent() {
            fs::create_dir_all(dir).map_err(|e| CoreError::Internal(e.to_string()))?;
        }
        let data =
            serde_json::to_vec_pretty(settings).map_err(|e| CoreError::Internal(e.to_string()))?;
        let mut temp = tempfile::NamedTempFile::new_in(
            self.config_path.parent().unwrap_or_else(|| Path::new(".")),
        )
        .map_err(|e| CoreError::Internal(e.to_string()))?;
        temp.write_all(&data)
            .map_err(|e| CoreError::Internal(e.to_string()))?;
        temp.persist(&self.config_path)
            .map_err(|e| CoreError::Internal(e.to_string()))?;
        Ok(())
    }

    fn check_update(&self, settings: &MaintenanceSettings) -> CoreResult<AppUpdateInfo> {
        let current = parse_version(&self.app_version)
            .ok_or_else(|| CoreError::Internal("invalid application version".into()))?;
        let proxy = self.proxy_url();
        let releases = fetch_releases(&Self::release_url(), proxy.as_deref())?;
        Ok(
            select_release(&releases, &current, settings.channel).unwrap_or_else(|| {
                AppUpdateInfo {
                    current_version: current.to_string(),
                    latest_version: current.to_string(),
                    available: false,
                    notes: String::new(),
                    download_url: String::new(),
                    prerelease: false,
                }
            }),
        )
    }

    fn export_diagnostic_bundle(
        &self,
        request: &DiagnosticBundleRequest,
    ) -> CoreResult<DiagnosticBundle> {
        let mut request = request.clone();
        if request.log_files.is_empty() {
            request.log_files = log_files(&self.log_dir);
        }
        if request.app_version.is_empty() {
            request.app_version = self.app_version.clone();
        }
        if request.home_dir.is_none() {
            request.home_dir = std::env::var_os("HOME")
                .or_else(|| std::env::var_os("USERPROFILE"))
                .map(PathBuf::from);
        }
        let catalog = self.plugins.catalog();
        if request.plugins.is_empty() {
            request.plugins = catalog
                .plugins
                .iter()
                .map(|p| BundlePlugin {
                    id: p.id.clone(),
                    name: p.name.clone(),
                    version: p.version.clone(),
                    enabled: p.enabled,
                })
                .collect();
        }
        open_deveco_log::export_bundle(&request)
    }

    fn last_crash(&self) -> CoreResult<Option<CrashReport>> {
        open_deveco_log::read_crash_report(&self.crash_path())
    }

    fn dismiss_crash(&self) -> CoreResult<()> {
        match fs::remove_file(self.crash_path()) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(CoreError::Internal(e.to_string())),
        }
    }

    fn plugin_diagnostics(&self) -> Vec<PluginDiagnosticEntry> {
        let catalog = self.plugins.catalog();
        let stats = self.plugins.diagnostics();
        catalog
            .plugins
            .iter()
            .map(|plugin| {
                let stat = stats.iter().find(|s| s.id == plugin.id);
                PluginDiagnosticEntry {
                    id: plugin.id.clone(),
                    name: plugin.name.clone(),
                    version: plugin.version.clone(),
                    enabled: plugin.enabled,
                    load_ms: stat.and_then(|s| s.load_ms),
                    last_error: stat
                        .and_then(|s| s.last_error.clone())
                        .or_else(|| plugin.error.clone()),
                    timeouts: stat.map(|s| s.timeouts).unwrap_or(0),
                    traps: stat.map(|s| s.traps).unwrap_or(0),
                }
            })
            .collect()
    }

    fn memory_usage(&self) -> Option<MemoryUsage> {
        read_memory_usage()
    }
}

fn read_memory_usage() -> Option<MemoryUsage> {
    #[cfg(target_os = "linux")]
    {
        let status = fs::read_to_string("/proc/self/status").ok()?;
        let rss_kb: u64 = status.lines().find_map(|line| {
            line.strip_prefix("VmRSS:")?
                .split_whitespace()
                .next()?
                .parse()
                .ok()
        })?;
        let total_kb: Option<u64> = fs::read_to_string("/proc/meminfo").ok().and_then(|text| {
            text.lines().find_map(|line| {
                line.strip_prefix("MemTotal:")?
                    .split_whitespace()
                    .next()?
                    .parse()
                    .ok()
            })
        });
        Some(MemoryUsage {
            rss_bytes: rss_kb * 1024,
            total_bytes: total_kb.map(|kb| kb * 1024),
        })
    }
    #[cfg(not(target_os = "linux"))]
    {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn release(tag: &str, prerelease: bool) -> ReleaseItem {
        ReleaseItem {
            tag_name: tag.to_owned(),
            name: tag.to_owned(),
            body: format!("notes for {tag}"),
            html_url: format!("https://example.invalid/{tag}"),
            draft: false,
            prerelease,
        }
    }

    #[test]
    fn stable_channel_ignores_prereleases_and_older_tags() {
        let current = semver::Version::parse("0.1.0").unwrap();
        let releases = vec![
            release("v0.1.0", false),
            release("v0.2.0", true),
            release("v0.1.5", false),
        ];
        let stable = select_release(&releases, &current, UpdateChannel::Stable).unwrap();
        assert_eq!(stable.latest_version, "0.1.5");
        assert!(!stable.prerelease);
        let preview = select_release(&releases, &current, UpdateChannel::Preview).unwrap();
        assert_eq!(preview.latest_version, "0.2.0");
        assert!(preview.prerelease);
        assert!(
            select_release(&[release("v0.1.0", false)], &current, UpdateChannel::Stable).is_none()
        );
    }

    #[test]
    fn settings_round_trip_and_crash_marker_cleanup() {
        let dir = tempfile::tempdir().unwrap();
        let service = MaintenanceService {
            config_path: dir.path().join("maintenance.json"),
            log_dir: dir.path().join("logs"),
            app_version: "0.1.0".into(),
            plugins: Arc::new(open_deveco_core::plugin::NoPlugins),
            project: Arc::new(NoProject),
        };
        let settings = MaintenanceSettings {
            channel: UpdateChannel::Preview,
            ignored_version: Some("0.2.0".into()),
            ..MaintenanceSettings::default()
        };
        service.save_settings(&settings).unwrap();
        assert_eq!(service.settings(), settings);
        assert!(service.last_crash().unwrap().is_none());
        fs::create_dir_all(&service.log_dir).unwrap();
        let report = CrashReport {
            timestamp: 1,
            app_version: "0.1.0".into(),
            os: "linux".into(),
            message: "boom".into(),
            location: None,
        };
        open_deveco_log::write_crash_report(&service.crash_path(), &report).unwrap();
        assert_eq!(service.last_crash().unwrap(), Some(report));
        service.dismiss_crash().unwrap();
        assert!(service.last_crash().unwrap().is_none());
    }

    struct NoProject;
    impl ProjectService for NoProject {
        fn name(&self) -> &'static str {
            "no-project"
        }
        fn detect_project(&self, _: &Path) -> CoreResult<open_deveco_core::ProjectInfo> {
            Err(CoreError::NotImplemented("detect"))
        }
        fn take_workspace_changed(&self) -> bool {
            false
        }
        fn resolve_resource(&self, _: &Path, _: &str) -> CoreResult<Option<String>> {
            Ok(None)
        }
        fn list_recent_projects(&self) -> CoreResult<Vec<open_deveco_core::RecentProjectRecord>> {
            Ok(Vec::new())
        }
        fn save_recent_project(&self, _: &open_deveco_core::ProjectInfo) -> CoreResult<()> {
            Ok(())
        }
        fn list_project_files(
            &self,
            _: &Path,
        ) -> CoreResult<Vec<open_deveco_core::ProjectTreeItem>> {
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
        fn index_resources(&self, _: &Path) -> CoreResult<Vec<open_deveco_core::ResourceEntry>> {
            Ok(Vec::new())
        }
        fn extract_outline(
            &self,
            _: &Path,
            _: &str,
        ) -> CoreResult<Vec<open_deveco_core::OutlineSymbol>> {
            Ok(Vec::new())
        }
        fn load_toolchain_settings(&self) -> CoreResult<open_deveco_core::ToolchainSettings> {
            Ok(Default::default())
        }
        fn save_preferences(&self, _: &open_deveco_core::IdePreferences) -> CoreResult<()> {
            Ok(())
        }
        fn save_toolchain_settings(
            &self,
            _: &open_deveco_core::ToolchainSettings,
        ) -> CoreResult<()> {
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
        fn save_log_level(&self, _: open_deveco_core::LogRecordLevel) -> CoreResult<()> {
            Ok(())
        }
        fn detect_toolchain_settings(&self) -> CoreResult<open_deveco_core::ToolchainSettings> {
            Ok(Default::default())
        }
        fn watch_workspace(&self, _: &Path) -> CoreResult<()> {
            Ok(())
        }
    }
}
