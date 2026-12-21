//! Project builds can fail while signing an inner module, before SignApp.
//! Remove the vault references in a staging copy before starting Hvigor.
use super::*;
use std::{
    fs,
    path::{Component, Path},
};

pub(crate) struct StagedBuild {
    _temp: tempfile::TempDir,
    original: PathBuf,
}

fn io(error: std::io::Error) -> CoreError {
    CoreError::ProcessFailed(error.to_string())
}

impl StagedBuild {
    pub(crate) fn prepare(runner: &BuildRunner, req: &mut BuildRequest) -> CoreResult<Self> {
        let temp = tempfile::tempdir().map_err(io)?;
        let dest = temp.path().join("project");
        let original = req.workspace_root.canonicalize().map_err(io)?;
        if let Some(module) = req.module_root.take() {
            let relative = module
                .canonicalize()
                .map_err(io)?
                .strip_prefix(&original)
                .map_err(|_| invalid("Module outside project"))?
                .to_owned();
            req.module_root = Some(dest.join(relative));
        }
        crate::release::unsigned_project(runner, &original, &dest)?;
        req.workspace_root = dest;
        req.sign = false;
        Ok(Self {
            _temp: temp,
            original,
        })
    }

    /// Publish only the verified signed artifact. Do not copy staged profiles,
    /// source changes or intermediates into the developer's workspace.
    pub(crate) fn publish(&self, req: &BuildRequest, artifact: &Path) -> CoreResult<PathBuf> {
        let directory = crate::parser::output_dir(req);
        let relative = directory
            .strip_prefix(&req.workspace_root)
            .map_err(|_| invalid("Unexpected output location"))?;
        let mut output = self.original.clone();
        for component in relative.components() {
            let Component::Normal(name) = component else {
                return Err(invalid("Invalid output component"));
            };
            output.push(name);
            match fs::create_dir(&output) {
                Ok(()) => {}
                Err(err)
                    if err.kind() == std::io::ErrorKind::AlreadyExists
                        && fs::symlink_metadata(&output).map_err(io)?.is_dir() => {}
                Err(err) => return Err(io(err)),
            }
        }
        let path = output.join(
            artifact
                .file_name()
                .ok_or_else(|| invalid("Missing artifact name"))?,
        );
        let mut temp = tempfile::NamedTempFile::new_in(&output).map_err(io)?;
        std::io::copy(
            &mut fs::File::open(artifact).map_err(io)?,
            temp.as_file_mut(),
        )
        .map_err(io)?;
        temp.persist(&path).map_err(|e| io(e.error))?;
        Ok(path)
    }
}
