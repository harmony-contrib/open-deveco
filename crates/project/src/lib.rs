//! `open-deveco-project` 独立工程与资源解析模块。
//!
//! 负责 Hvigor 工程识别、`build-profile.json5` / `module.json5` / `oh-package.json5` 解析
//! 以及 `$r()` 资源索引（后续集成 `ohosvscode/project-detector` 核心逻辑）。

use std::path::Path;

use open_deveco_core::{CoreResult, ProjectInfo, ProjectService};

/// 工程与资源索引管理器骨架。
#[derive(Debug, Default)]
pub struct ProjectManager;

impl ProjectManager {
    pub fn new() -> Self {
        Self
    }
}

impl ProjectService for ProjectManager {
    fn name(&self) -> &'static str {
        "project-manager(stub)"
    }

    fn detect_project(&self, workspace_root: &Path) -> CoreResult<ProjectInfo> {
        let name = workspace_root
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("unnamed-ohos-project")
            .to_string();

        Ok(ProjectInfo {
            name,
            root: workspace_root.to_path_buf(),
            bundle_name: None,
            modules: Vec::new(),
        })
    }

    fn resolve_resource(
        &self,
        _workspace_root: &Path,
        _resource_expr: &str,
    ) -> CoreResult<Option<String>> {
        Ok(None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detect_project_returns_workspace_summary() {
        let pm = ProjectManager::new();
        let info = pm
            .detect_project(Path::new("/tmp/MyHarmonyApp"))
            .expect("detect_project should return summary");
        assert_eq!(info.name, "MyHarmonyApp");
        assert!(info.modules.is_empty());
    }
}
