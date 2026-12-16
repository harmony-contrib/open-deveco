use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};

use open_deveco_core::{CoreError, CoreResult, ToolchainSettings};

use crate::runner::resolve_executable;

/// 构建与签名流水线运行器。
#[derive(Debug, Default)]
pub struct BuildRunner {
    pub(super) stream_output: Arc<Mutex<Vec<String>>>,
    pub(super) cancel_flag: Arc<AtomicBool>,
}

impl BuildRunner {
    pub fn new() -> Self {
        Self {
            stream_output: Arc::new(Mutex::new(Vec::new())),
            cancel_flag: Arc::new(AtomicBool::new(false)),
        }
    }

    pub(super) fn resolve_hvigorw(
        workspace_root: &Path,
        toolchain: &ToolchainSettings,
        extra_path_dirs: &[PathBuf],
    ) -> CoreResult<PathBuf> {
        let local_candidates = if cfg!(target_os = "windows") {
            vec![
                workspace_root.join("hvigorw.bat"),
                workspace_root.join("hvigorw.cmd"),
                workspace_root.join("hvigorw"),
            ]
        } else {
            vec![workspace_root.join("hvigorw")]
        };
        for candidate in local_candidates {
            if candidate.is_file() {
                return Ok(candidate);
            }
        }

        let names = if cfg!(target_os = "windows") {
            &["hvigorw.bat", "hvigorw.cmd", "hvigorw"][..]
        } else {
            &["hvigorw"][..]
        };
        resolve_executable(toolchain.hvigorw_path.as_deref(), names, extra_path_dirs).ok_or_else(
            || {
                CoreError::ProcessFailed(
                    "hvigorw not found in workspace root, configured Toolchain Settings, or PATH"
                        .to_owned(),
                )
            },
        )
    }

    pub(super) fn resolve_ohpm(
        toolchain: &ToolchainSettings,
        extra_path_dirs: &[PathBuf],
    ) -> Option<PathBuf> {
        let names = if cfg!(target_os = "windows") {
            &["ohpm.bat", "ohpm.cmd", "ohpm", "ohpm-rs.exe", "ohpm-rs"][..]
        } else {
            &["ohpm", "ohpm-rs"][..]
        };
        resolve_executable(toolchain.ohpm_path.as_deref(), names, extra_path_dirs)
    }
}
