//! `open-deveco-build` 独立构建与签名流水线模块。
//!
//! 统一封装 `ohpm`、`hvigorw`、`restool` 与 `hap-sign-tool.jar` 外部进程调度。

use std::path::Path;

use open_deveco_core::{BuildArtifact, BuildService, BuildTarget, CoreError, CoreResult};

/// 构建与签名流水线运行器骨架。
#[derive(Debug, Default)]
pub struct BuildRunner;

impl BuildRunner {
    pub fn new() -> Self {
        Self
    }
}

impl BuildService for BuildRunner {
    fn name(&self) -> &'static str {
        "build-runner(stub)"
    }

    fn sync_project(&self, workspace_root: &Path) -> CoreResult<()> {
        log::warn!(
            "Build sync_project unavailable (stub): {}",
            workspace_root.display()
        );
        Err(CoreError::NotImplemented("hvigorw project sync"))
    }

    fn build(
        &self,
        workspace_root: &Path,
        target: BuildTarget,
        sign: bool,
    ) -> CoreResult<BuildArtifact> {
        log::warn!(
            "Build target {target:?} (sign={sign}) unavailable (stub) for {}",
            workspace_root.display()
        );
        Err(CoreError::NotImplemented("hvigorw build pipeline"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn build_stub_reports_not_implemented() {
        let runner = BuildRunner::new();
        let err = runner
            .build(Path::new("."), BuildTarget::Hap, false)
            .expect_err("stub build should return NotImplemented");
        assert!(matches!(err, CoreError::NotImplemented(_)));
    }
}
