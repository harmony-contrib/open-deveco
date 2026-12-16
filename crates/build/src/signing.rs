//! HarmonyOS / OpenHarmony 应用包签名解析与 `hap-sign-tool.jar` 外部调用封装（`PLACEHOLDER-06`）。

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use open_deveco_core::{
    BuildArtifact, BuildTarget, CoreError, CoreResult, SigningConfig, ToolchainSettings,
};
use serde_json::Value;

use crate::runner::{CommandSpec, resolve_executable, run_streaming_command, toolchain_env_and_paths};

/// 解析工程根目录 `build-profile.json5` 中的 `app.signingConfigs` 配置列表。
pub fn parse_signing_configs(workspace_root: &Path) -> CoreResult<Vec<SigningConfig>> {
    let profile_path = workspace_root.join("build-profile.json5");
    let raw = fs::read_to_string(&profile_path).map_err(|err| {
        CoreError::InvalidInput(format!(
            "cannot read {}: {err}",
            profile_path.display()
        ))
    })?;
    let val: Value = json5::from_str(&raw).map_err(|err| {
        CoreError::InvalidInput(format!(
            "failed to parse {}: {err}",
            profile_path.display()
        ))
    })?;

    let mut out = Vec::new();
    let Some(arr) = val
        .get("app")
        .and_then(|app| app.get("signingConfigs"))
        .and_then(Value::as_array)
    else {
        return Ok(out);
    };

    for item in arr {
        let name = item
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or("default")
            .to_owned();
        let material_type = item
            .get("type")
            .and_then(Value::as_str)
            .map(ToOwned::to_owned);
        let material = item.get("material");

        let resolve_rel = |key: &str| -> Option<PathBuf> {
            let raw_path = material?.get(key)?.as_str()?.trim();
            if raw_path.is_empty() {
                return None;
            }
            let p = PathBuf::from(raw_path);
            Some(if p.is_absolute() {
                p
            } else {
                workspace_root.join(p)
            })
        };
        let get_str = |key: &str| -> Option<String> {
            material?
                .get(key)?
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToOwned::to_owned)
        };

        out.push(SigningConfig {
            name,
            material_type,
            store_file: resolve_rel("storeFile"),
            store_password: get_str("storePassword"),
            key_alias: get_str("keyAlias"),
            key_password: get_str("keyPassword"),
            sign_alg: get_str("signAlg"),
            profile: resolve_rel("profile"),
            certpath: resolve_rel("certpath"),
        });
    }

    Ok(out)
}

/// 在配置的 SDK 路径中查找 `hap-sign-tool.jar`。
pub fn locate_hap_sign_tool(toolchain: &ToolchainSettings) -> Option<PathBuf> {
    let sdk = toolchain.sdk_path.as_deref().map(str::trim).filter(|s| !s.is_empty())?;
    let sdk_root = Path::new(sdk);
    if !sdk_root.exists() {
        return None;
    }

    let direct_candidates = [
        sdk_root.join("toolchains/lib/hap-sign-tool.jar"),
        sdk_root.join("default/openharmony/toolchains/lib/hap-sign-tool.jar"),
        sdk_root.join("default/hms/toolchains/lib/hap-sign-tool.jar"),
    ];
    for c in direct_candidates {
        if c.is_file() {
            return Some(c);
        }
    }

    // Search up to 3 directory levels inside SDK root (e.g. `<sdk>/<api>/toolchains/lib/hap-sign-tool.jar`)
    if let Ok(level1) = fs::read_dir(sdk_root) {
        for e1 in level1.flatten() {
            let p1 = e1.path();
            if !p1.is_dir() {
                continue;
            }
            let nested = p1.join("toolchains/lib/hap-sign-tool.jar");
            if nested.is_file() {
                return Some(nested);
            }
            let nested_oh = p1.join("openharmony/toolchains/lib/hap-sign-tool.jar");
            if nested_oh.is_file() {
                return Some(nested_oh);
            }
        }
    }

    None
}

pub(crate) fn signed_output_path(unsigned_path: &Path) -> PathBuf {
    let file_name = unsigned_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("output.hap");
    let signed_name = if file_name.contains("-unsigned.") {
        file_name.replace("-unsigned.", "-signed.")
    } else if let Some(stem) = unsigned_path.file_stem().and_then(|s| s.to_str()) {
        let ext = unsigned_path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("hap");
        format!("{stem}-signed.{ext}")
    } else {
        format!("{file_name}-signed")
    };
    unsigned_path
        .parent()
        .unwrap_or_else(|| Path::new("."))
        .join(signed_name)
}

/// 调用 `hap-sign-tool.jar` 对未签名产物进行本地签名。
pub(crate) fn sign_artifact(
    workspace_root: &Path,
    unsigned_path: &Path,
    target: BuildTarget,
    toolchain: &ToolchainSettings,
    stream_buf: &Arc<Mutex<Vec<String>>>,
    cancel_flag: &Arc<AtomicBool>,
) -> CoreResult<BuildArtifact> {
    let configs = parse_signing_configs(workspace_root)?;
    let cfg = configs.into_iter().next().ok_or_else(|| {
        CoreError::InvalidInput(
            "build-profile.json5 has no app.signingConfigs; configure signing or build unsigned"
                .to_owned(),
        )
    })?;

    let sign_jar = locate_hap_sign_tool(toolchain).ok_or_else(|| {
        CoreError::ProcessFailed(
            "hap-sign-tool.jar not found under configured SDK path".to_owned(),
        )
    })?;

    let (extra_env, extra_path_dirs) = toolchain_env_and_paths(toolchain);
    let java_bin = resolve_executable(None, &["java", "java.exe"], &extra_path_dirs)
        .ok_or_else(|| CoreError::ProcessFailed("java executable not found (set JAVA_HOME)".to_owned()))?;

    let out_file = signed_output_path(unsigned_path);
    let mut args = vec![
        "-jar".to_owned(),
        sign_jar.display().to_string(),
        "sign-app".to_owned(),
        "-mode".to_owned(),
        "localSign".to_owned(),
        "-inFile".to_owned(),
        unsigned_path.display().to_string(),
        "-outFile".to_owned(),
        out_file.display().to_string(),
        "-signAlg".to_owned(),
        cfg.sign_alg.unwrap_or_else(|| "SHA256withECDSA".to_owned()),
    ];

    if let Some(alias) = cfg.key_alias {
        args.push("-keyAlias".to_owned());
        args.push(alias);
    }
    if let Some(kpwd) = cfg.key_password {
        args.push("-keyPwd".to_owned());
        args.push(kpwd);
    }
    if let Some(store) = cfg.store_file {
        args.push("-keystoreFile".to_owned());
        args.push(store.display().to_string());
    }
    if let Some(spwd) = cfg.store_password {
        args.push("-keystorePwd".to_owned());
        args.push(spwd);
    }
    if let Some(cert) = cfg.certpath {
        args.push("-appCertFile".to_owned());
        args.push(cert.display().to_string());
    }
    if let Some(profile) = cfg.profile {
        args.push("-profileFile".to_owned());
        args.push(profile.display().to_string());
    }

    let output = run_streaming_command(
        &CommandSpec {
            program: java_bin,
            args,
            cwd: workspace_root.to_path_buf(),
            extra_env,
            extra_path_dirs,
            timeout: Duration::from_secs(120),
        },
        stream_buf,
        cancel_flag,
    )?;

    if !output.success() {
        return Err(CoreError::ProcessFailed(format!(
            "hap-sign-tool failed (exit {:?})",
            output.exit_code
        )));
    }

    Ok(BuildArtifact {
        target,
        output_path: out_file,
        signed: true,
    })
}
