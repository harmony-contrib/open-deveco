//! `open-deveco-preview` 独立预览器占位模块（`PLACEHOLDER-02`）。
//!
//! 预留 ArkUI Previewer / 热重载渲染适配接口，不耦合 UI 视图层。

use std::path::Path;

use open_deveco_core::{CoreError, CoreResult, PreviewService, PreviewState};

/// 预览器占位实现。
#[derive(Debug, Default)]
pub struct PlaceholderPreviewService;

impl PlaceholderPreviewService {
    pub fn new() -> Self {
        Self
    }
}

impl PreviewService for PlaceholderPreviewService {
    fn name(&self) -> &'static str {
        "preview-service(placeholder)"
    }

    fn state(&self) -> PreviewState {
        PreviewState::Stopped
    }

    fn start_preview(&self, _entry_file: &Path) -> CoreResult<()> {
        Err(CoreError::NotImplemented("ArkUI Previewer backend"))
    }

    fn stop_preview(&self) -> CoreResult<()> {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preview_placeholder_defaults_to_stopped() {
        let preview = PlaceholderPreviewService::new();
        assert_eq!(preview.state(), PreviewState::Stopped);
    }
}
