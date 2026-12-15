//! `open-deveco-device` 独立设备通信与模拟器管理模块。
//!
//! 负责整合 `hdc_rs` / `hdc` CLI、`hilog` 日志流采集以及 QEMU 模拟器镜像管理。

use std::path::Path;

use open_deveco_core::{CoreError, CoreResult, DeviceInfo, DeviceService};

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
        Ok(Vec::new())
    }

    fn install_package(&self, _device_id: &str, _package_path: &Path) -> CoreResult<()> {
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
