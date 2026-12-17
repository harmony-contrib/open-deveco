//! Optional formatter and linter processes used alongside the native tsrs server.
//! Use an explicit path, the IDE's directory or absolute PATH entries. Never probe project dependencies.
use crate::jsonrpc::LspClient;
use open_deveco_core::{CoreError, CoreResult, ToolchainSettings};
use std::path::{Path, PathBuf};

fn executable() -> Option<PathBuf> {
    use std::env;
    if let Some(path) = env::var_os("OXK_PATH").filter(|s| !s.is_empty()) {
        return Some(path.into());
    }
    let path = env::var_os("PATH").unwrap_or_default();
    let file = format!("oxk{}", env::consts::EXE_SUFFIX);
    env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_owned))
        .into_iter()
        .chain(env::split_paths(&path))
        .filter(|p| p.is_absolute())
        .map(|p| p.join(&file))
        .find(|p| p.is_file())
}

pub(crate) fn start(
    root: &Path,
    toolchain: &ToolchainSettings,
    mode: &str,
) -> Option<CoreResult<LspClient>> {
    let program = executable()?;
    if !program.is_absolute() || !program.is_file() || !matches!(mode, "format" | "lint") {
        return Some(Err(CoreError::InvalidInput(
            "Oxk requires an absolute OXK_PATH and a format or lint command".into(),
        )));
    }
    let mut args = Vec::new();
    let executable = if program
        .extension()
        .is_some_and(|extension| extension == "js")
    {
        let Some(node) = toolchain
            .node_path
            .as_deref()
            .map(Path::new)
            .filter(|path| path.is_absolute() && path.is_file())
        else {
            return Some(Err(CoreError::InvalidInput(
                "Set the Node executable path to launch oxk.js".into(),
            )));
        };
        let Some(script) = program.to_str() else {
            return Some(Err(CoreError::InvalidInput("Invalid oxk.js path".into())));
        };
        args.push(script.to_owned());
        node
    } else {
        &program
    };
    args.extend([mode.to_owned(), "--lsp".into()]);
    Some(LspClient::start_with_options(
        format!("oxk-{mode}"),
        executable,
        &args,
        root,
        serde_json::json!({"settings":{"run":"onType"}}),
        None,
    ))
}
