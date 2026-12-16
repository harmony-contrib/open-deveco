//! `open-deveco-device` 独立设备通信、模拟器与本地伪终端（PTY）模块。
//!
//! 负责整合 `hdc` CLI / `hdc_rs` 协议适配器、`hilog` 日志流采集、
//! 设备安装与 Ability 拉起及跨平台 `portable-pty` 终端会话。

pub mod hdc;
pub mod hilog;
pub mod terminal;

use std::path::Path;
use std::sync::RwLock;

use open_deveco_core::{
    CoreResult, DeviceInfo, DeviceService, HiLogEntry, LaunchConfig, ToolchainSettings,
};
pub use terminal::PtyTerminalManager;

use hilog::HiLogStream;

/// 设备与 HiLog 管理器。
#[derive(Debug, Default)]
pub struct DeviceManager {
    toolchain: RwLock<ToolchainSettings>,
    hilog: HiLogStream,
}

impl DeviceManager {
    pub fn new() -> Self {
        Self {
            toolchain: RwLock::new(ToolchainSettings::default()),
            hilog: HiLogStream::new(),
        }
    }

    fn current_toolchain(&self) -> ToolchainSettings {
        self.toolchain
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }
}

impl DeviceService for DeviceManager {
    fn name(&self) -> &'static str {
        "device-manager(hdc+hilog)"
    }

    fn configure_toolchain(&self, toolchain: &ToolchainSettings) {
        *self.toolchain.write().unwrap_or_else(|e| e.into_inner()) = toolchain.clone();
    }

    fn list_devices(&self) -> CoreResult<Vec<DeviceInfo>> {
        hdc::list_devices(&self.current_toolchain())
    }

    fn install_package(&self, device_id: &str, package_path: &Path) -> CoreResult<()> {
        hdc::install_package(&self.current_toolchain(), device_id, package_path)
    }

    fn launch_ability(&self, config: &LaunchConfig) -> CoreResult<String> {
        hdc::launch_ability(&self.current_toolchain(), config)
    }

    fn port_forward(&self, device_id: &str, local: &str, remote: &str) -> CoreResult<()> {
        hdc::port_forward(&self.current_toolchain(), device_id, local, remote)
    }

    fn resolve_pid(&self, device_id: &str, bundle_name: &str) -> CoreResult<Option<u32>> {
        hdc::resolve_pid(&self.current_toolchain(), device_id, bundle_name)
    }

    fn start_hilog(&self, device_id: &str, pid_or_tag: Option<&str>) -> CoreResult<()> {
        self.hilog
            .start(&self.current_toolchain(), device_id, pid_or_tag)
    }

    fn drain_hilog(&self) -> Vec<HiLogEntry> {
        self.hilog.drain()
    }

    fn stop_hilog(&self) -> CoreResult<()> {
        self.hilog.stop()
    }
}

#[cfg(test)]
mod tests {
    use open_deveco_core::{DeviceState, HiLogLevel};

    use super::*;

    #[test]
    fn parses_hdc_list_targets_variants() {
        assert!(hdc::parse_list_targets("[Empty]\n").is_empty());

        let sample = "\
            127.0.0.1:5555\tTCP\tConnected\tlocalhost\n\
            FMR0224810001234\tUSB\tUnauthorized\tlocal\n\
            ABC99887766\tUSB\tOffline\tlocal\n";
        let devices = hdc::parse_list_targets(sample);
        assert_eq!(devices.len(), 3);
        assert!(devices[0].is_emulator);
        assert_eq!(devices[0].state, DeviceState::Online);
        assert!(!devices[1].is_emulator);
        assert_eq!(devices[1].state, DeviceState::Unauthorized);
        assert_eq!(devices[2].state, DeviceState::Offline);
    }

    #[test]
    fn detects_hdc_failure_messages() {
        assert!(hdc::check_hdc_output_error("[Fail]ExecuteCommand need connect-key", "").is_some());
        assert!(hdc::check_hdc_output_error("msg:error: failed to install bundle", "").is_some());
        assert!(hdc::check_hdc_output_error("App install path:/data/local/tmp/entry.hap, queuesize:0, msg:install bundle successfully.", "").is_none());
    }

    #[test]
    fn parses_structured_hilog_lines() {
        let entry = hilog::parse_hilog_line(
            "12-16 09:42:10.123  1234  5678 E A03d00/JSApp: Uncaught TypeError: x is undefined",
        )
        .expect("should parse hilog line");
        assert_eq!(entry.timestamp, "12-16 09:42:10.123");
        assert_eq!(entry.pid, 1234);
        assert_eq!(entry.tid, 5678);
        assert_eq!(entry.level, HiLogLevel::Error);
        assert_eq!(entry.domain, "A03d00");
        assert_eq!(entry.tag, "JSApp");
        assert_eq!(entry.message, "Uncaught TypeError: x is undefined");
    }

    #[test]
    fn list_devices_gracefully_returns_empty_without_hdc() {
        let dm = DeviceManager::new();
        dm.configure_toolchain(&ToolchainSettings {
            hdc_path: Some("/nonexistent/bin/hdc".to_owned()),
            ..ToolchainSettings::default()
        });
        assert!(dm.list_devices().expect("missing hdc should not panic").is_empty());
    }

    #[test]
    fn builds_debug_launch_args_and_parses_pidof() {
        let args = hdc::build_launch_args(&LaunchConfig {
            device_id: "emulator-5554".into(),
            bundle_name: "com.example.app".into(),
            ability_name: "EntryAbility".into(),
            module_name: Some("entry".into()),
            debug_mode: true,
        });
        assert!(args.contains(&"-D".to_owned()));
        assert_eq!(hdc::parse_pidof_output("  4321  4322\n"), Some(4321));
        assert_eq!(hdc::parse_pidof_output(""), None);
    }
}
