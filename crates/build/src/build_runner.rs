use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};

use open_deveco_core::{CoreError, CoreResult, ToolchainSettings};

use crate::runner::resolve_executable;

/// 构建与签名流水线运行器。
#[derive(Default)]
pub struct BuildRunner {
    pub(super) adapters: crate::adapter::Adapters,
    #[cfg(test)]
    pub(super) signing_dir: Option<PathBuf>,
    pub(super) stream_output: Arc<Mutex<Vec<String>>>,
    pub(super) cancel_flag: Arc<AtomicBool>,
    pub(super) plugins: Option<Arc<dyn open_deveco_core::plugin::PluginService>>,
}

impl std::fmt::Debug for BuildRunner {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BuildRunner").finish_non_exhaustive()
    }
}

impl BuildRunner {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_plugins(
        mut self,
        plugins: Arc<dyn open_deveco_core::plugin::PluginService>,
    ) -> Self {
        self.plugins = Some(plugins);
        self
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
        let input = open_deveco_core::path::expand_user_input_path(path);
        return open_deveco_core::path::resolve_executable(&input, dirs).ok_or_else(|| {
            CoreError::ProcessFailed(format!("configured {tool} executable {path} was not found"))
        });
    }
    resolve_executable(None, names, dirs).ok_or_else(|| {
        CoreError::ProcessFailed(format!(
            "{tool} not found. Install {tool} or configure its path in Toolchains"
        ))
    })
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    #[test]
    fn preserve_the_selected_dispatcher_name() {
        let tmp = tempfile::tempdir().unwrap();
        let target = tmp.path().join("dispatcher");
        std::fs::write(&target, b"").unwrap();
        for name in ["arkdown", "other"] {
            let alias = tmp.path().join(name);
            std::os::unix::fs::symlink(&target, &alias).unwrap();
            let tools = ToolchainSettings {
                arkdown_path: Some(format!("\"{}\"", alias.display())),
                ..Default::default()
            };
            assert_eq!(BuildRunner::resolve_arkdown(&tools, &[]).unwrap(), alias);
        }
    }
}
