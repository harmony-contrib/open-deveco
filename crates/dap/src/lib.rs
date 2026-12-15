//! `open-deveco-dap` 独立调试会话管理模块。
//!
//! 负责桥接 `ohosvscode/arkts-dap`（DAP <-> Ark CDP）与 `lldb-dap`（C++/Rust Native 调试）。

use open_deveco_core::{
    CoreError, CoreResult, DapService, DebugSessionConfig, DebugSessionHandle,
};

/// 调试适配器会话管理器骨架。
#[derive(Debug, Default)]
pub struct DapManager;

impl DapManager {
    pub fn new() -> Self {
        Self
    }
}

impl DapService for DapManager {
    fn name(&self) -> &'static str {
        "dap-manager(stub)"
    }

    fn start_session(&self, _config: DebugSessionConfig) -> CoreResult<DebugSessionHandle> {
        Err(CoreError::NotImplemented("arkts-dap session start"))
    }

    fn stop_session(&self, _handle: &DebugSessionHandle) -> CoreResult<()> {
        Err(CoreError::NotImplemented("arkts-dap session stop"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dap_stub_reports_not_implemented() {
        let dap = DapManager::new();
        let err = dap
            .start_session(DebugSessionConfig {
                device_id: "emulator-1".into(),
                bundle_name: "com.example.app".into(),
                ability_name: None,
                enable_native_lldb: false,
            })
            .expect_err("stub start_session should return NotImplemented");
        assert!(matches!(err, CoreError::NotImplemented(_)));
    }
}
