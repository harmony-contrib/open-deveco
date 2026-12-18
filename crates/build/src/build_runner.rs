use std::path::PathBuf;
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

    pub(super) fn resolve_arkdown(
        tools: &ToolchainSettings,
        dirs: &[PathBuf],
    ) -> CoreResult<PathBuf> {
        let names = if cfg!(windows) {
            &["arkdown.exe", "arkdown.cmd", "arkdown.bat"][..]
        } else {
            &["arkdown"][..]
        };
        resolve_tool(tools.arkdown_path.as_deref(), "arkdown", names, dirs)
    }
}

fn resolve_tool(
    explicit: Option<&str>,
    tool: &str,
    names: &[&str],
    dirs: &[PathBuf],
) -> CoreResult<PathBuf> {
    if let Some(path) = explicit
        .map(str::trim)
        .filter(|v| !v.is_empty() && *v != tool && !names.contains(v))
    {
        return std::fs::canonicalize(path).map_err(|e| {
            CoreError::ProcessFailed(format!("configured {tool} executable {path}: {e}"))
        });
    }
    resolve_executable(None, names, dirs).ok_or_else(|| {
        CoreError::ProcessFailed(format!(
            "{tool} not found. Install {tool} or configure its path in Toolchains"
        ))
    })
}
