//! Resolve the target runtime separately from the host adapter.
use open_deveco_core::{CoreError, CoreResult, DebugSessionConfig, ToolchainSettings};
use serde_json::{Value, json};
use std::{
    fs,
    path::{Path, PathBuf},
};

fn invalid(message: impl ToString) -> CoreError {
    CoreError::InvalidInput(message.to_string())
}

pub(super) fn ndk(tc: &ToolchainSettings) -> Option<PathBuf> {
    let roots = [tc.ndk_path.as_deref(), tc.sdk_path.as_deref()];
    roots
        .into_iter()
        .flatten()
        .filter(|s| !s.trim().is_empty())
        .find_map(|root| {
            let root = Path::new(root);
            [
                "",
                "native",
                "openharmony/native",
                "default/openharmony/native",
            ]
            .into_iter()
            .map(|s| root.join(s))
            .find(|p| p.join("llvm").is_dir())
        })
}

pub(super) fn server(tc: &ToolchainSettings, arch: &str) -> CoreResult<PathBuf> {
    let target = match arch.trim() {
        "arm64-v8a" | "aarch64" | "arm64" => "aarch64-linux-ohos",
        "armv7l" | "armeabi-v7a" | "arm" => "arm-linux-ohos",
        "x86_64" | "x64" => "x86_64-linux-ohos",
        other => return Err(invalid(format!("Unsupported target architecture: {other}"))),
    };
    let root =
        ndk(tc).ok_or_else(|| invalid("Configure the OpenHarmony NDK for device debugging"))?;
    // HarmonyOS SDKs can include a device-signed build alongside OpenHarmony.
    if let Some(sdk) = root.parent().and_then(Path::parent) {
        let signed = sdk.join("hms/native/lldb").join(target).join("lldb-server");
        if signed.is_file() {
            return Ok(signed);
        }
    }
    let mut versions = fs::read_dir(root.join("llvm/lib/clang"))
        .map_err(invalid)?
        .map(|e| e.map(|d| d.path()))
        .collect::<Result<Vec<_>, _>>()
        .map_err(invalid)?;
    versions.sort_by_cached_key(|p| {
        p.file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .split('.')
            .filter_map(|n| n.parse::<u32>().ok())
            .collect::<Vec<_>>()
    });
    versions
        .into_iter()
        .rev()
        .flat_map(|v| ["bin", "lib"].map(|sub| v.join(sub).join(target).join("lldb-server")))
        .find(|p| p.is_file())
        .ok_or_else(|| invalid(format!("No lldb-server for {target} in {}", root.display())))
}

fn quote(p: &Path) -> CoreResult<String> {
    let text = p.to_str().ok_or_else(|| invalid("Non-UTF-8 LLDB path"))?;
    if text.is_empty() || text.contains(['\r', '\n', '\0', '\u{60}']) {
        return Err(invalid("Invalid LLDB path"));
    }
    Ok(format!(
        "\"{}\"",
        text.replace('\\', "/").replace('"', "\\\"")
    ))
}

// Target outputs can be nested under a module or a separate Cargo workspace.
// Skip symlinks, dependencies and caches. Prefer object/debug directories to packaged libraries.
fn discover(root: &Path, depth: u8, in_output: bool, dirs: &mut Vec<PathBuf>) {
    if depth == 0 {
        return;
    }
    let Ok(entries) = fs::read_dir(root) else {
        return;
    };
    let mut found = false;
    for entry in entries.flatten() {
        let Ok(ty) = entry.file_type() else { continue };
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if ty.is_dir()
            && !matches!(
                &*name,
                ".git"
                    | ".idea"
                    | ".hvigor"
                    | "node_modules"
                    | "oh_modules"
                    | "incremental"
                    | ".fingerprint"
                    | "sysroot"
            )
        {
            let output = in_output
                || matches!(
                    &*name,
                    ".cxx"
                        | "build"
                        | "target"
                        | "libs"
                        | "lib"
                        | "dist"
                        | "out"
                        | "obj"
                        | "output"
                        | "unstripped"
                        | "cmake-build-debug"
                );
            discover(&entry.path(), depth - 1, output, dirs)
        } else if ty.is_file()
            && in_output
            && (name.ends_with(".so") || name.ends_with(".so.debug"))
        {
            found = true;
        }
    }
    if found {
        dirs.push(root.to_owned())
    }
}

pub(super) fn attach(config: &DebugSessionConfig) -> CoreResult<Value> {
    let mut commands = Vec::new();
    let mut args = json!({"request":"attach","displayGlobals":config.show_globals,"bundleName":config.bundle_name});
    if let Some(dump) = &config.core_dump {
        let path = dump.canonicalize().map_err(|e| invalid(e.to_string()))?;
        if !path.is_file() || config.native_symbol_dirs.iter().any(|p| !p.is_dir()) {
            return Err(invalid("Select a core file and existing symbol folders"));
        }
        args["attachCommands"] = json!([format!("target create --core {}", quote(&path)?)]);
        args["stopOnEntry"] = json!(true);
    } else if let Some(port) = config.local_debug_port {
        if port == 0 {
            return Err(invalid("Invalid LLDB host port"));
        }
        if let Some(root) = config.toolchain.as_ref().and_then(ndk) {
            let sysroot = root.join("sysroot");
            if sysroot.is_dir() {
                commands.push(format!(
                    "platform select remote-ohos --sysroot {}",
                    quote(&sysroot)?
                ));
            }
        }
        args["attachCommands"] = json!([format!("gdb-remote 127.0.0.1:{port}")]);
    } else if config.device_id.is_empty() {
        args["pid"] = json!(config.pid);
    } else {
        return Err(invalid("Missing LLDB remote port"));
    }
    let mut symbols = Vec::new();
    if let Some(root) = config.workspace_root.as_deref() {
        discover(root, 18, false, &mut symbols);
        // Cargo can emit DW_AT_comp_dir="." with paths like src/lib.rs.
        // LLDB needs the Cargo root to reverse-map absolute editor breakpoints.
        // A global "." mapping would be ambiguous for independent Cargo builds.
        let mut rust_roots = symbols.iter().filter_map(|dir| {
            dir.ancestors()
                .take_while(|p| p.starts_with(root))
                .filter(|p| {
                    matches!(
                        p.file_name().and_then(|s| s.to_str()),
                        Some("target" | "dist")
                    )
                })
                .filter_map(Path::parent)
                .find(|p| p.starts_with(root) && p.join("Cargo.toml").is_file())
        });
        if let Some(cargo_root) = rust_roots.next()
            && rust_roots.all(|p| p == cargo_root)
        {
            commands.push(format!(
                "settings append target.source-map . {}",
                quote(cargo_root)?
            ));
        }
        symbols.sort_by_key(|p| {
            let preferred = p
                .iter()
                .any(|s| matches!(s.to_str(), Some("obj" | "debug" | "unstripped" | ".cxx")));
            (!preferred, p.clone())
        });
    }
    let mut seen = std::collections::HashSet::new();
    for path in config
        .native_symbol_dirs
        .iter()
        .map(PathBuf::as_path)
        .chain(config.symbol_directories.iter().map(Path::new))
        .chain(symbols.iter().map(PathBuf::as_path))
    {
        let path = config
            .workspace_root
            .as_ref()
            .map_or_else(|| path.to_owned(), |r| r.join(path));
        if seen.insert(path.clone()) {
            let name = quote(&path)?;
            commands.push(format!("settings append target.exec-search-paths {name}"));
            commands.push(format!(
                "settings append target.debug-file-search-paths {name}"
            ));
        }
    }
    if config.lldb_log_packets {
        commands.push("log enable gdb-remote packets".into())
    }
    args["initCommands"] = json!(commands);
    Ok(args)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn offline_core_has_no_target_pid_or_remote_attach() {
        let executable = std::env::current_exe().unwrap();
        let config = DebugSessionConfig {
            enable_native_lldb: true,
            core_dump: Some(executable.clone()),
            native_symbol_dirs: vec![executable.parent().unwrap().to_path_buf()],
            ..Default::default()
        };
        let args = attach(&config).unwrap();
        assert_eq!(
            args["attachCommands"],
            json!([format!(
                "target create --core {}",
                quote(&executable.canonicalize().unwrap()).unwrap()
            )])
        );
        assert!(args.get("pid").is_none());
        assert_eq!(args["stopOnEntry"], true);
    }

    #[test]
    fn commands_are_remote_only_and_quote_all_symbol_directories() {
        let mut c = DebugSessionConfig {
            device_id: "device".into(),
            pid: Some(88),
            local_debug_port: Some(3428),
            native_symbol_dirs: vec!["my symbols".into()],
            symbol_directories: vec!["my symbols".into(), "libs".into()],
            ..Default::default()
        };
        let args = attach(&c).unwrap();
        assert_eq!(args["attachCommands"], json!(["gdb-remote 127.0.0.1:3428"]));
        assert!(args.get("pid").is_none());
        assert_eq!(args["initCommands"].as_array().unwrap().len(), 4);
        assert_eq!(
            args["initCommands"][0],
            "settings append target.exec-search-paths \"my symbols\""
        );
        c.symbol_directories.push("bad\nquit".into());
        assert!(attach(&c).is_err());
    }
}
