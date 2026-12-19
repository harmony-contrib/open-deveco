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
        [
            sdk.join("default").join("openharmony"),
            sdk.join("openharmony"),
        ]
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
    if let Some(ndk) = toolchain
        .ndk_path
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        directories.push(Path::new(ndk).join("llvm/bin"));
    }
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
    let clangd = if let Some(bin) = &toolchain.clangd {
        PathBuf::from(bin)
    } else {
        resolve("clangd", directories)?
    };
    Some((clangd, vec!["--background-index=false".into()]))
}

pub(crate) fn start_native(
    route: crate::registry::Adapter,
    root: &Path,
    settings: &ToolchainSettings,
    report: Option<open_deveco_core::LanguageToolchainReport>,
    cancelled: &std::sync::atomic::AtomicBool,
) -> Option<CoreResult<LspClient>> {
    use crate::registry::Adapter;
    let (program, files, home) = report
        .map(|r| (r.lsp_server_path, r.project_files, r.sdk_or_root))
        .unwrap_or_default();
    let mut options = Value::Null;
    let mut args = Vec::new();
    let mut cwd = root;
    let (name, bin) = match route {
        Adapter::Clangd => {
            args.push("--background-index=false".to_owned());
            if let Some(dir) = files
                .iter()
                .filter(|p| p.ends_with("compile_commands.json"))
                .max_by_key(|p| p.metadata().and_then(|m| m.modified()).ok())
                .and_then(|p| p.parent())
            {
                args.push(format!("--compile-commands-dir={}", dir.display()));
            }
            (
                "clangd",
                program.or_else(|| find_clangd_binary(settings).map(|p| p.0))?,
            )
        }
        Adapter::Rust => {
            options = json!({"cargo":{"target":"aarch64-unknown-linux-ohos"}});
            if !files.is_empty() {
                options["linkedProjects"] = json!(files);
            }
            (
                "rust-analyzer",
                program.or_else(|| {
                    resolve(
                        "rust-analyzer",
                        settings.cargo_home.iter().map(|h| Path::new(h).join("bin")),
                    )
                })?,
            )
        }
        Adapter::Cangjie => {
            if let Some(dir) = files.first().and_then(|p| p.parent()) {
                cwd = dir;
            }
            let dirs = settings
                .cangjie_home
                .as_ref()
                .map(std::ffi::OsString::from)
                .or_else(|| env::var_os("CANGJIE_HOME"))
                .into_iter()
                .flat_map(|home| {
                    let home = PathBuf::from(home);
                    [home.join("tools/bin"), home.join("bin")]
                });
            ("LSPServer", program.or_else(|| resolve("LSPServer", dirs))?)
        }
        _ => return None,
    };
    if !executable(&bin) || cancelled.load(std::sync::atomic::Ordering::Acquire) {
        return None;
    }
    let mut command = std::process::Command::new(bin);
    command.args(args);
    if route == Adapter::Rust
        && let Some(dir) = &settings.cargo_home
    {
        command.env("CARGO_HOME", dir);
    }
    if route == Adapter::Cangjie
        && let Some(home) = settings.cangjie_home.as_ref().map(PathBuf::from).or(home)
    {
        command.env("CANGJIE_HOME", home);
    }
    Some(LspClient::start_command(
        name.to_owned(),
        &mut command,
        cwd,
        options,
        Some(cancelled),
    ))
}
