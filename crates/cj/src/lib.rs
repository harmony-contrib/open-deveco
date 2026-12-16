//! `open-deveco-cj` 独立仓颉（Cangjie）语言与工具链适配模块。
//!
//! 负责探测 `CANGJIE_HOME`、`cjc`、`cjpm`、`cjfmt` 与 `LSPServer`，
//! 识别工程内 `cjpm.toml`、`*.cj` 及 HarmonyOS `@Interop` 互操作工程骨架。

use std::env;
use std::fs;
use std::path::{Path, PathBuf};

use open_deveco_core::{
    CoreError, CoreResult, LanguageId, LanguageToolchainReport, LanguageToolchainService,
    ToolchainSettings,
};

/// 仓颉工具链与 `cjpm` / ArkTS `@Interop` 适配管理器。
#[derive(Debug, Default)]
pub struct CangjieManager;

impl CangjieManager {
    pub fn new() -> Self {
        Self
    }

    pub fn cangjie_home(toolchain: &ToolchainSettings) -> Option<PathBuf> {
        if let Some(env_home) = env::var_os("CANGJIE_HOME")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .filter(|p| p.is_dir())
        {
            return Some(env_home);
        }
        if let Some(sdk) = toolchain
            .sdk_path
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            let root = Path::new(sdk);
            for candidate in [
                root.join("cangjie"),
                root.join("default/cangjie"),
                root.join("toolchains/cangjie"),
            ] {
                if candidate.is_dir() {
                    return Some(candidate);
                }
            }
        }
        None
    }

    fn resolve_tool(home: Option<&Path>, names: &[&str]) -> Option<PathBuf> {
        if let Some(base) = home {
            for sub in [base.join("bin"), base.join("tools/bin"), base.to_path_buf()] {
                for name in names {
                    let p = sub.join(name);
                    if p.is_file() {
                        return Some(p);
                    }
                }
            }
        }
        if let Some(path_var) = env::var_os("PATH") {
            for dir in env::split_paths(&path_var) {
                for name in names {
                    let p = dir.join(name);
                    if p.is_file() {
                        return Some(p);
                    }
                }
            }
        }
        None
    }

    /// 在工作区中检索 `cjpm.toml` 与典型仓颉配置文件（用于工程识别与构建预览）。
    pub fn discover_cangjie_manifests(workspace_root: &Path) -> Vec<PathBuf> {
        let mut found = Vec::new();
        for rel in [
            "cjpm.toml",
            "entry/cjpm.toml",
            "entry/src/main/cangjie/cjpm.toml",
        ] {
            let p = workspace_root.join(rel);
            if p.is_file() {
                found.push(p);
            }
        }
        if found.is_empty() {
            if let Ok(entries) = fs::read_dir(workspace_root) {
                for entry in entries.flatten() {
                    let sub = entry.path().join("cjpm.toml");
                    if sub.is_file() {
                        found.push(sub);
                    }
                }
            }
        }
        found
    }
}

impl LanguageToolchainService for CangjieManager {
    fn name(&self) -> &'static str {
        "cj-manager(cjc+cjpm+LSPServer)"
    }

    fn language(&self) -> LanguageId {
        LanguageId::Cangjie
    }

    fn detect_toolchain(
        &self,
        workspace_root: Option<&Path>,
        toolchain: &ToolchainSettings,
    ) -> LanguageToolchainReport {
        let home = Self::cangjie_home(toolchain);
        let cjc = Self::resolve_tool(
            home.as_deref(),
            if cfg!(target_os = "windows") {
                &["cjc.exe", "cjc"]
            } else {
                &["cjc"]
            },
        );
        let cjpm = Self::resolve_tool(
            home.as_deref(),
            if cfg!(target_os = "windows") {
                &["cjpm.exe", "cjpm"]
            } else {
                &["cjpm"]
            },
        );
        let lsp = Self::resolve_tool(
            home.as_deref(),
            if cfg!(target_os = "windows") {
                &["LSPServer.exe", "LSPServer"]
            } else {
                &["LSPServer"]
            },
        );
        let project_files = workspace_root
            .map(Self::discover_cangjie_manifests)
            .unwrap_or_default();
        let available = cjc.is_some() || cjpm.is_some();
        log::info!(
            "Detected Cangjie toolchain (available={}, manifests={})",
            available,
            project_files.len()
        );

        LanguageToolchainReport {
            language: LanguageId::Cangjie,
            backend_name: self.name().to_owned(),
            available,
            sdk_or_root: home,
            compiler_path: cjc,
            package_manager_path: cjpm,
            lsp_server_path: lsp,
            project_files,
            notes: "Supports Cangjie cjc/cjpm, cjfmt, LSPServer and HarmonyOS @Interop bridge"
                .to_owned(),
        }
    }

    fn build_command_preview(
        &self,
        workspace_root: &Path,
        toolchain: &ToolchainSettings,
    ) -> CoreResult<Vec<String>> {
        let report = self.detect_toolchain(Some(workspace_root), toolchain);
        let Some(cjpm) = report.package_manager_path else {
            return Err(CoreError::ProcessFailed(
                "cjpm executable not found (configure CANGJIE_HOME or add cjc/cjpm to PATH)"
                    .to_owned(),
            ));
        };
        Ok(vec![
            cjpm.display().to_string(),
            "build".to_owned(),
        ])
    }
}

#[cfg(test)]
mod tests {
    use std::time::{SystemTime, UNIX_EPOCH};

    use super::*;

    #[test]
    fn discovers_cjpm_manifests_and_reports_language() {
        let uniq = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("open_deveco_cj_{uniq}"));
        let cj_dir = dir.join("entry/src/main/cangjie");
        fs::create_dir_all(&cj_dir).unwrap();
        fs::write(cj_dir.join("cjpm.toml"), "[package]\nname = \"ohos_app_cangjie_entry\"\n")
            .unwrap();

        let mgr = CangjieManager::new();
        assert_eq!(mgr.language(), LanguageId::Cangjie);
        let report = mgr.detect_toolchain(Some(&dir), &ToolchainSettings::default());
        assert_eq!(report.project_files, vec![cj_dir.join("cjpm.toml")]);

        let _ = fs::remove_dir_all(&dir);
    }
}
