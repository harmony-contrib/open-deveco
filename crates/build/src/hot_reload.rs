//! Start the selected toolchain’s hot-reload worker. The temporary
//! configuration lives for exactly as long as the watch command.
use crate::{BuildRunner, hvigor, runner::toolchain_env_and_paths};
use open_deveco_core::{BuildBackend, BuildMode, BuildRequest, BuildTarget, CoreError, CoreResult};
use std::{fs, io::Write, path::PathBuf};

pub(super) fn supported(req: &BuildRequest) -> bool {
    matches!(
        req.target.unwrap_or_default(),
        BuildTarget::Hap | BuildTarget::Hsp
    ) && req.build_mode == BuildMode::Debug
}

pub(super) fn hvigor_args(
    req: &BuildRequest,
    task: &str,
    option: Option<&str>,
) -> CoreResult<Vec<String>> {
    let mut args = hvigor::args(
        req,
        Some(&(req.module_name.clone(), req.target_name.clone())),
        task,
    )?;
    if let Some(flag) = option {
        args.insert(args.len() - 1, flag.into());
    }
    Ok(args)
}

pub(super) fn command(
    req: &BuildRequest,
) -> CoreResult<(Option<PatchConfig>, PathBuf, Vec<String>)> {
    if !supported(req) {
        return Err(CoreError::InvalidInput(
            "Hot Reload requires a debug HAP or HSP".into(),
        ));
    }
    let (program, args) = match req.toolchain.build_backend {
        BuildBackend::Hvigor => (
            hvigor::wrapper(req)?,
            hvigor_args(req, "HotReloadBuild", Some("--hot-reload-build"))?,
        ),
        BuildBackend::Arkdown => {
            let mut args = crate::arkdown::build_args(req)?;
            args.extend(["--action".into(), "hot-reload-build".into()]);
            let program = BuildRunner::resolve_arkdown(
                &req.toolchain,
                &toolchain_env_and_paths(&req.toolchain).1,
            )?;
            (program, args)
        }
    };
    Ok((PatchConfig::prepare(req)?, program, args))
}

pub(super) struct PatchConfig {
    path: PathBuf,
    data: Vec<u8>,
}

fn io_error(e: std::io::Error) -> CoreError {
    CoreError::ProcessFailed(format!("Hot Reload: {e}"))
}

impl PatchConfig {
    pub(super) fn prepare(req: &BuildRequest) -> CoreResult<Option<Self>> {
        let layout = crate::reload::Layout::new(req)?;
        let path = layout.config.clone();
        if path.is_symlink() {
            return Err(CoreError::InvalidInput(
                "Linked reload configuration".into(),
            ));
        }
        if path.exists() {
            let value: serde_json::Value =
                json5::from_str(&fs::read_to_string(&path).map_err(io_error)?)
                    .map_err(|e| CoreError::InvalidInput(e.to_string()))?;
            if value["patchConfig"]["mode"] != "hotReload" {
                return Err(CoreError::InvalidInput(format!(
                    "Existing {} does not configure hotReload",
                    path.display()
                )));
            }
            return Ok(None);
        }
        let data = serde_json::json!({"patchConfig":layout.patch_config("hotReload")})
            .to_string()
            .into_bytes();
        let mut file = fs::File::create_new(&path).map_err(io_error)?;
        file.write_all(&data).map_err(io_error)?;
        Ok(Some(Self { path, data }))
    }
}

impl Drop for PatchConfig {
    fn drop(&mut self) {
        if fs::read(&self.path).is_ok_and(|data| data == self.data)
            && let Err(e) = fs::remove_file(&self.path)
        {
            log::warn!("Failed to clear temporary Hot Reload configuration: {e}");
        }
    }
}

#[test]
fn preserves_project_config_and_external_changes() {
    let root = crate::tests::temp_workspace("reload");
    let req = BuildRequest {
        workspace_root: root.clone(),
        module_root: Some(root.clone()),
        target: Some(BuildTarget::Hap),
        module_name: "entry".into(),
        product_name: "pro".into(),
        target_name: "lite".into(),
        ..Default::default()
    };
    let file = root.join("build/config/buildConfig.json");
    let guard = PatchConfig::prepare(&req).unwrap();
    assert!(root.join("build/pro/intermediates/patch/lite/ets").is_dir());
    assert!(PatchConfig::prepare(&req).unwrap().is_none());
    drop(guard);
    assert!(!file.exists());
    let guard = PatchConfig::prepare(&req).unwrap();
    fs::write(&file, b"{}").unwrap();
    drop(guard);
    assert!(PatchConfig::prepare(&req).is_err());
    assert_eq!(fs::read(&file).unwrap(), b"{}");
    fs::remove_dir_all(root).unwrap();
}
