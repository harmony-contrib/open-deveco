//! `open-deveco-device` 独立设备通信、模拟器与本地伪终端（PTY）模块。
//!
//! 负责整合 `hdc_rs` / `hdc` CLI、`hilog` 日志流采集、QEMU 模拟器镜像管理与跨平台 `portable-pty` 终端会话。

pub mod terminal;

use std::path::Path;

use open_deveco_core::{CoreError, CoreResult, DeviceInfo, DeviceService};
pub use terminal::PtyTerminalManager;

/// 设备与模拟器管理器骨架。
#[derive(Debug, Default)]
pub struct DeviceManager;

impl DeviceManager {
    pub fn new() -> Self {
        Self
    }
}

impl DeviceService for DeviceManager {
    fn name(&self) -> &'static str {
        "device-manager(stub)"
    }

    fn list_devices(&self) -> CoreResult<Vec<DeviceInfo>> {
        log::info!("Listing devices via HDC (stub)");
        Ok(Vec::new())
    }

    fn install_package(&self, device_id: &str, package_path: &Path) -> CoreResult<()> {
        log::warn!(
            "Device install_package unavailable (stub): device={device_id}, pkg={}",
            package_path.display()
        );
        Err(CoreError::NotImplemented("hdc install"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn list_devices_stub_returns_empty() {
        let dm = DeviceManager::new();
        assert!(dm.list_devices().expect("stub list_devices").is_empty());
    }
}
