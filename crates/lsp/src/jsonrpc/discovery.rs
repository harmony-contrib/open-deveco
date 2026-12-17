//! Native server discovery. Never search in the current project's dependencies.
use std::env;
use std::path::{Path, PathBuf};

use open_deveco_core::{CoreError, CoreResult, ToolchainSettings};
use serde_json::{Value, json};

use super::LspClient;

fn executable(path: &Path) -> bool {
    if !path.is_absolute() {
        return false;
    }
    let Ok(metadata) = path.metadata() else {
        return false;
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if metadata.permissions().mode() & 0o111 == 0 {
            return false;
        }
    }
    metadata.is_file()
}

fn resolve(name: &str, directories: impl IntoIterator<Item = PathBuf>) -> Option<PathBuf> {
    let name = format!("{name}{}", env::consts::EXE_SUFFIX);
    let path = env::var_os("PATH").unwrap_or_default();
    directories
        .into_iter()
        .chain(env::split_paths(&path))
        .map(|dir| dir.join(&name))
        .find(|candidate| executable(candidate))
}

fn arkts_command(toolchain: &ToolchainSettings) -> Option<(PathBuf, Vec<String>)> {
    let native = env::var_os("ARKTS_LSP_PATH")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .filter(|path| executable(path))
        .or_else(|| {
            resolve(
                "arkts-lsp",
                env::current_exe()
                    .ok()
                    .and_then(|p| p.parent().map(Path::to_owned)),
            )
        });
    if let Some(path) = native {
        return Some((path, vec!["--stdio".into()]));
    }
    // Legacy Node server is opt-in only. Opening a checkout is not permission
    // to run its node_modules scripts.
    let script = PathBuf::from(env::var_os("OPEN_DEVECO_ARKTS_LS")?);
    if !script.is_absolute() || !script.is_file() {
        return None;
    }
    let node = toolchain
        .node_path
        .as_deref()
        .map(PathBuf::from)
        .filter(|p| executable(p))
        .or_else(|| resolve("node", []))?;
    Some((node, vec![script.to_str()?.into(), "--stdio".into()]))
}

pub fn find_arkts_sidecar_binary(
    _workspace_root: &Path,
    toolchain: &ToolchainSettings,
) -> Option<(PathBuf, Vec<String>)> {
    arkts_command(toolchain)
}

fn sdk_directories(toolchain: &ToolchainSettings) -> Option<PathBuf> {
    toolchain
        .sdk_path
        .as_deref()
        .map(str::trim)
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
}

fn arkts_options(toolchain: &ToolchainSettings, hms_path: Option<PathBuf>) -> Value {
    let mut options = json!({"ets":{}});
    let sdk = sdk_directories(toolchain).map(|sdk| {
        [sdk.join("default/openharmony"), sdk.join("openharmony")]
            .into_iter()
            .find(|dir| dir.join("ets").is_dir())
            .unwrap_or(sdk)
    });
    if let Some(path) = &sdk {
        options["ets"]["sdkPath"] = json!(path);
    }
    let hms = hms_path.or_else(|| {
        let parent = sdk.as_ref()?.parent()?;
        let dir = parent.join("hms");
        dir.join("ets").is_dir().then_some(dir)
    });
    if let Some(path) = hms {
        options["ets"]["hmsPath"] = json!(path);
    }
    options
}

pub(crate) fn start_arkts(
    root: &Path,
    toolchain: &ToolchainSettings,
    explicit: Option<(PathBuf, Option<PathBuf>)>,
    cancelled: &std::sync::atomic::AtomicBool,
) -> Option<CoreResult<LspClient>> {
    let (program, args, hms) = if let Some((program, hms)) = explicit {
        if !executable(&program) || hms.as_ref().is_some_and(|path| !path.is_absolute()) {
            return Some(Err(CoreError::InvalidInput(
                "arkts-lsp requires an absolute executable path and absolute HMS path".into(),
            )));
        }
        (program, vec!["--stdio".into()], hms)
    } else {
        let (program, args) = arkts_command(toolchain)?;
        (program, args, None)
    };
    Some(LspClient::start_with_options(
        "arkts-language-server".into(),
        &program,
        &args,
        root,
        arkts_options(toolchain, hms),
        Some(cancelled),
    ))
}

pub fn find_clangd_binary(toolchain: &ToolchainSettings) -> Option<(PathBuf, Vec<String>)> {
    let mut directories = Vec::new();
    if let Some(sdk) = sdk_directories(toolchain) {
        for dir in [
            "native",
            "default/openharmony/native",
            "openharmony/native",
            "default/hms/native",
        ] {
            directories.push(sdk.join(dir).join("llvm/bin"));
        }
    }
    if let Some(ndk) = env::var_os("OHOS_NDK_HOME") {
        directories.push(PathBuf::from(ndk).join("llvm/bin"));
    }
    let clangd = resolve("clangd", directories)?;
    Some((clangd, vec!["--background-index=false".into()]))
}
