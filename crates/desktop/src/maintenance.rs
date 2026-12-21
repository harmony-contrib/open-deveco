//! Desktop-only release queries, memory sampling and crash notifications.
#[cfg(target_os = "macos")]
mod snapshot;
use open_deveco_core::{
    AppMaintenanceService, AppUpdateInfo, CoreError, CoreResult, DiagnosticBundle, UpdateChannel,
};
use open_deveco_log::diagnostics;
use semver::Version;
use serde::Deserialize;
use std::{
    fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::Duration,
};

const RELEASES: &str =
    "https://api.github.com/repos/harmony-contrib/open-deveco/releases?per_page=100";

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    draft: bool,
    prerelease: bool,
    body: Option<String>,
}

fn latest(
    data: &[u8],
    channel: UpdateChannel,
    current: &Version,
) -> CoreResult<Option<AppUpdateInfo>> {
    let releases: Vec<Release> = serde_json::from_slice(data)
        .map_err(|_| CoreError::Internal("Invalid release metadata".into()))?;
    Ok(releases
        .into_iter()
        .filter_map(|row| {
            let tag = row.tag_name.strip_prefix('v').unwrap_or(&row.tag_name);
            let version = Version::parse(tag).ok()?;
            if row.draft
                || (channel == UpdateChannel::Stable && (row.prerelease || !version.pre.is_empty()))
                || !version.cmp_precedence(current).is_gt()
            {
                return None;
            }
            Some((version, row))
        })
        .max_by(|(a, _), (b, _)| a.cmp_precedence(b))
        .map(|(version, row)| AppUpdateInfo {
            version: version.to_string(),
            notes: row.body.unwrap_or_default().chars().take(16000).collect(),
            // Neither redirects nor arbitrary URLs from release metadata become navigation targets.
            url: format!(
                "https://github.com/harmony-contrib/open-deveco/releases/tag/{}",
                row.tag_name
            ),
        }))
}

fn fetch(proxy: &str) -> CoreResult<Vec<u8>> {
    let mut config = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(12)))
        .user_agent(concat!("Open-DevEco/", env!("CARGO_PKG_VERSION")))
        .max_redirects(0);
    if !proxy.trim().is_empty() {
        config = config
            .proxy(Some(ureq::Proxy::new(proxy).map_err(|_| {
                CoreError::Internal("Invalid HTTP proxy".into())
            })?));
    }
    let agent: ureq::Agent = config.build().into();
    let mut response = agent
        .get(RELEASES)
        .header("Accept", "application/vnd.github+json")
        .call()
        .map_err(|_| CoreError::Internal("Cannot reach GitHub Releases".into()))?;
    if !response.status().is_success() {
        return Err(CoreError::Internal("Unexpected release response".into()));
    }
    response
        .body_mut()
        .with_config()
        .limit(2 * 1024 * 1024)
        .read_to_vec()
        .map_err(|_| CoreError::Internal("Cannot read release metadata".into()))
}

struct Maintenance {
    dir: PathBuf,
    previous: Mutex<Option<PathBuf>>,
}

fn previous_report(dir: &Path) -> Option<PathBuf> {
    let last = dir.join("last-panic.txt");
    if !fs::symlink_metadata(&last).ok()?.is_file() {
        return None;
    }
    let previous = dir.join("previous-panic.txt");
    if let Err(e) = fs::rename(last, &previous) {
        log::error!("Cannot archive the previous crash report: {e}");
        return None;
    }
    Some(previous)
}

/// Leave a marker only when the host cannot complete its normal shutdown.
pub(crate) fn install(dir: PathBuf) {
    let host = Maintenance {
        previous: Mutex::new(previous_report(&dir)),
        dir: dir.clone(),
    };
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let location = info.location().map(|x| (x.file(), x.line()));
        if let Err(error) =
            diagnostics::record_panic(&dir, location, info.payload_as_str().unwrap_or("panic"))
        {
            eprintln!("Could not save crash report: {error}");
        }
        previous(info);
    }));
    open_deveco_ui::set_maintenance(Arc::new(host));
}

pub(crate) fn normal_exit(dir: &Path) {
    // A panic caught inside a worker is not a process crash.
    if let Err(e) = fs::remove_file(dir.join("last-panic.txt"))
        && e.kind() != std::io::ErrorKind::NotFound
    {
        log::error!("Cannot remove the handled panic marker: {e}");
    }
}

impl AppMaintenanceService for Maintenance {
    fn check_update(
        &self,
        channel: UpdateChannel,
        http_proxy: &str,
    ) -> CoreResult<Option<AppUpdateInfo>> {
        let current = Version::parse(env!("CARGO_PKG_VERSION")).expect("Cargo package semver");
        fetch(http_proxy)
            .and_then(|data| latest(&data, channel, &current))
            .inspect_err(|error| {
                log::error!("IDE update check failed: {error}");
            })
    }
    fn recent_errors(&self, limit: usize) -> CoreResult<Vec<String>> {
        log::logger().flush();
        diagnostics::recent_errors(&self.dir, limit)
    }
    fn export_bundle(&self, enabled_plugins: &[(String, String)]) -> CoreResult<DiagnosticBundle> {
        log::logger().flush();
        diagnostics::diagnostic_bundle(&self.dir, enabled_plugins)
    }
    fn take_crash_report(&self) -> Option<PathBuf> {
        self.previous
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take()
    }
    fn memory_bytes(&self) -> Option<u64> {
        resident_bytes()
    }
    #[cfg(target_os = "macos")]
    fn memory_snapshot(&self) -> Option<&dyn open_deveco_core::MemorySnapshot> {
        Path::new(snapshot::LEAKS).is_file().then_some(self)
    }
}

#[cfg(target_os = "linux")]
fn resident_bytes() -> Option<u64> {
    let status = fs::read_to_string("/proc/self/status").ok()?;
    status
        .lines()
        .find_map(|s| s.strip_prefix("VmRSS:"))?
        .split_whitespace()
        .next()?
        .parse::<u64>()
        .ok()?
        .checked_mul(1024)
}

#[cfg(target_os = "macos")]
fn resident_bytes() -> Option<u64> {
    let mut info = std::mem::MaybeUninit::<libc::proc_taskinfo>::uninit();
    let len = size_of::<libc::proc_taskinfo>() as i32;
    // SAFETY: proc_pidinfo fills exactly this task-info buffer, which is
    // used only when the kernel reports the size of the complete record.
    unsafe {
        let read = libc::proc_pidinfo(
            std::process::id() as i32,
            libc::PROC_PIDTASKINFO,
            0,
            info.as_mut_ptr().cast(),
            len,
        );
        (read == len).then(|| info.assume_init().pti_resident_size)
    }
}

#[cfg(target_os = "windows")]
fn resident_bytes() -> Option<u64> {
    use windows_sys::Win32::System::{
        ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS},
        Threading::GetCurrentProcess,
    };
    let mut info = PROCESS_MEMORY_COUNTERS::default();
    let len = size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
    // SAFETY: the current process pseudo-handle needs no CloseHandle. The
    // output pointer and byte count refer to the same live stack record.
    unsafe {
        (GetProcessMemoryInfo(GetCurrentProcess(), &mut info, len) != 0)
            .then_some(info.WorkingSetSize as u64)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const RELEASE_FIXTURE:&[u8]=br#"[
        {"tag_name":"v1.2.0","prerelease":false,"draft":false,"body":"Editor improvements","html_url":"https://example.invalid"},
        {"tag_name":"1.10.0-beta.2","prerelease":false,"draft":false},
        {"tag_name":"v2.0.0","prerelease":true,"draft":false},
        {"tag_name":"v4.0.0","prerelease":false,"draft":true},
        {"tag_name":"v5.0.0/../../other","prerelease":false,"draft":false},
        {"tag_name":"1.1.8","prerelease":false,"draft":false}
    ]"#;
    #[test]
    fn release_selection_obeys_channel_and_version_precedence() {
        let current = Version::new(1, 0, 0);
        let stable = latest(RELEASE_FIXTURE, UpdateChannel::Stable, &current)
            .unwrap()
            .unwrap();
        assert_eq!(stable.version, "1.2.0");
        assert_eq!(stable.notes, "Editor improvements");
        assert!(stable.url.ends_with("open-deveco/releases/tag/v1.2.0"));
        let preview = latest(RELEASE_FIXTURE, UpdateChannel::Preview, &current)
            .unwrap()
            .unwrap();
        assert_eq!(preview.version, "2.0.0");
        assert!(
            latest(
                RELEASE_FIXTURE,
                UpdateChannel::Stable,
                &Version::parse("1.2.0+build").unwrap()
            )
            .unwrap()
            .is_none()
        );
        assert!(latest(b"{}", UpdateChannel::Stable, &current).is_err());
    }

    #[test]
    fn panic_notice_is_consumed_once_and_reports_are_retained() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("last-panic.txt"), "panic").unwrap();
        let host = Maintenance {
            previous: Mutex::new(previous_report(dir.path())),
            dir: dir.path().to_owned(),
        };
        let path = host.take_crash_report().unwrap();
        assert_eq!(fs::read_to_string(path).unwrap(), "panic");
        assert!(host.take_crash_report().is_none());
        assert!(previous_report(dir.path()).is_none());
        fs::write(dir.path().join("last-panic.txt"), "handled").unwrap();
        normal_exit(dir.path());
        assert!(previous_report(dir.path()).is_none());
    }
}
