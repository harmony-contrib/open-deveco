//! `open-deveco-rs` 独立 Rust 鸿蒙原生开发工具链适配模块。
//!
//! 对接 `ohos-rs/ohrs`、`cargo-ohos`、`napi-ohos`、`harmony-contrib/openharmony-ability`
//! 以及 `rust-analyzer`（支持鸿蒙 `.so` 原生库与 ArkTS NAPI/UniFFI 互操作工程）。

use std::env;
use std::fs;
use std::path::{Path, PathBuf};

use open_deveco_core::{
    CoreError, CoreResult, LanguageId, LanguageToolchainReport, LanguageToolchainService,
    ToolchainSettings,
};

/// Rust-on-OpenHarmony 工具链与工程探测管理器。
#[derive(Debug, Default)]
pub struct RustOhosManager;

impl RustOhosManager {
    pub fn new() -> Self {
        Self
    }

    fn resolve_bin(names: &[&str]) -> Option<PathBuf> {
        if let Some(cargo_home) = env::var_os("CARGO_HOME")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
        {
            let bin = cargo_home.join("bin");
            for name in names {
                let p = bin.join(name);
                if p.is_file() {
                    return Some(p);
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

    /// 扫描工作区中的 `Cargo.toml`、`ohrs` 或 NAPI Rust 原生子工程。
    pub fn discover_rust_manifests(workspace_root: &Path) -> Vec<PathBuf> {
        let mut found = Vec::new();
        for rel in [
            "Cargo.toml",
            "rust/Cargo.toml",
            "native/Cargo.toml",
            "ohos/Cargo.toml",
        ] {
            let p = workspace_root.join(rel);
            if p.is_file() {
                found.push(p);
            }
        }
        if found.is_empty() {
            if let Ok(entries) = fs::read_dir(workspace_root) {
                for entry in entries.flatten() {
                    let p = entry.path().join("Cargo.toml");
                    if p.is_file() {
                        found.push(p);
                    }
                }
            }
        }
        found
    }
}

impl LanguageToolchainService for RustOhosManager {
    fn name(&self) -> &'static str {
        "rs-manager(ohrs+cargo+rust-analyzer)"
    }

    fn language(&self) -> LanguageId {
        LanguageId::Rust
    }

    fn detect_toolchain(
        &self,
        workspace_root: Option<&Path>,
        toolchain: &ToolchainSettings,
    ) -> LanguageToolchainReport {
        let cargo = Self::resolve_bin(if cfg!(target_os = "windows") {
            &["cargo.exe", "cargo"]
        } else {
            &["cargo"]
        });
        let ohrs = Self::resolve_bin(if cfg!(target_os = "windows") {
            &["ohrs.exe", "ohrs", "cargo-ohos.exe", "cargo-ohos"]
        } else {
            &["ohrs", "cargo-ohos"]
        });
        let ra = Self::resolve_bin(if cfg!(target_os = "windows") {
            &["rust-analyzer.exe", "rust-analyzer"]
        } else {
            &["rust-analyzer"]
        });
        let sdk_root = toolchain
            .sdk_path
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(PathBuf::from);
        let project_files = workspace_root
            .map(Self::discover_rust_manifests)
            .unwrap_or_default();
        let available = cargo.is_some() || ohrs.is_some();
        log::info!(
            "Detected Rust OHOS toolchain (available={}, manifests={})",
            available,
            project_files.len()
        );

        LanguageToolchainReport {
            language: LanguageId::Rust,
            backend_name: self.name().to_owned(),
            available,
            sdk_or_root: sdk_root,
            compiler_path: Self::resolve_bin(if cfg!(target_os = "windows") {
                &["rustc.exe", "rustc"]
            } else {
                &["rustc"]
            }),
            package_manager_path: ohrs.or(cargo),
            lsp_server_path: ra,
            project_files,
            notes: "Supports ohos-rs (ohrs/napi-ohos), harmony-contrib/openharmony-ability & rust-analyzer"
                .to_owned(),
        }
    }

    fn build_command_preview(
        &self,
        workspace_root: &Path,
        toolchain: &ToolchainSettings,
    ) -> CoreResult<Vec<String>> {
        let ohrs = Self::resolve_bin(if cfg!(target_os = "windows") {
            &["ohrs.exe", "ohrs"]
        } else {
            &["ohrs"]
        });
        if let Some(ohrs_bin) = ohrs {
            return Ok(vec![ohrs_bin.display().to_string(), "build".to_owned()]);
        }
        let report = self.detect_toolchain(Some(workspace_root), toolchain);
        if let Some(cargo_bin) = report.package_manager_path {
            return Ok(vec![
                cargo_bin.display().to_string(),
                "build".to_owned(),
                "--target".to_owned(),
                "aarch64-unknown-linux-ohos".to_owned(),
            ]);
        }
        Err(CoreError::ProcessFailed(
            "ohrs / cargo executable not found in CARGO_HOME or PATH".to_owned(),
        ))
    }
}

#[cfg(test)]
mod tests {
    use std::time::{SystemTime, UNIX_EPOCH};

    use super::*;

    #[test]
    fn discovers_rust_manifests_and_reports_language() {
        let uniq = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("open_deveco_rs_{uniq}"));
        let native_dir = dir.join("native");
        fs::create_dir_all(&native_dir).unwrap();
        fs::write(
            native_dir.join("Cargo.toml"),
            "[package]\nname = \"ohos_native\"\n",
        )
        .unwrap();

        let mgr = RustOhosManager::new();
        assert_eq!(mgr.language(), LanguageId::Rust);
        let report = mgr.detect_toolchain(Some(&dir), &ToolchainSettings::default());
        assert_eq!(report.project_files, vec![native_dir.join("Cargo.toml")]);

        let _ = fs::remove_dir_all(&dir);
    }
}
