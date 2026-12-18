//! Arkdown reads patchConfig from the module build tree before it starts watching.
use open_deveco_core::{BuildMode, BuildRequest, BuildTarget, CoreError, CoreResult};
use std::{fs, io::Write, path::PathBuf};

pub(super) struct PatchConfig {
    path: PathBuf,
    data: Vec<u8>,
}

fn io_error(e: std::io::Error) -> CoreError {
    CoreError::ProcessFailed(format!("Hot Reload: {e}"))
}

impl PatchConfig {
    pub(super) fn prepare(req: &BuildRequest) -> CoreResult<Option<Self>> {
        if req.target != Some(BuildTarget::Hap) || req.build_mode != BuildMode::Debug {
            return Err(CoreError::InvalidInput(
                "Hot Reload requires a debug HAP".into(),
            ));
        }
        let root = req
            .module_root
            .as_ref()
            .ok_or_else(|| CoreError::InvalidInput("Missing module root".into()))?;
        let dir = root.join("build/config");
        let path = dir.join("buildConfig.json");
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
        for folder in [root.join("build"), dir.clone()] {
            if folder.is_symlink() {
                return Err(CoreError::InvalidInput(format!(
                    "Symbolic link in {}",
                    folder.display()
                )));
            }
        }
        let artifacts = root
            .join("build")
            .join(&req.product_name)
            .join("open-deveco")
            .join(&req.target_name);
        let maps = artifacts.join("maps");
        let patch = artifacts.join("patch");
        for folder in [&dir, &maps, &patch] {
            fs::create_dir_all(folder).map_err(io_error)?;
        }
        let data = serde_json::json!({"patchConfig":{"mode":"hotReload","oldMapFilePath":maps,
            "changedFileList":artifacts.join("changed.json"),"patchAbcPath":patch}})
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
        product_name: "pro".into(),
        target_name: "lite".into(),
        ..Default::default()
    };
    let file = root.join("build/config/buildConfig.json");
    let guard = PatchConfig::prepare(&req).unwrap();
    assert!(root.join("build/pro/open-deveco/lite/patch").is_dir());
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
