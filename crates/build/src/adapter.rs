//! One host-owned selection for AGC cloud and signing operations. The adapter
//! is never discovered from PATH, project settings, or the current directory.
use crate::BuildRunner;
use open_deveco_core::{
    CoreError, CoreResult, RemoteSigner, SigningApp, SigningConfig, SigningTeam,
    cloud::{AgcAdapter, AgcUpdate},
};
use std::{
    path::{Path, PathBuf},
    sync::{Arc, RwLock, atomic::AtomicBool},
};

#[derive(Clone, Default)]
pub(super) struct Selection {
    pub(super) cloud: Option<PathBuf>,
    pub(super) signer: Option<Arc<dyn RemoteSigner>>,
}

#[derive(Default)]
pub(super) struct Adapters {
    active: RwLock<Selection>,
    fallback: Option<PathBuf>,
}

impl Adapters {
    // Never hold a lock while launching a subprocess or waiting for a user.
    pub(super) fn snapshot(&self) -> Selection {
        self.active.read().unwrap().clone()
    }

    pub(super) fn has_cloud(&self) -> bool {
        self.active.read().unwrap().cloud.is_some()
    }

    pub(super) fn remote(&self) -> Option<&dyn RemoteSigner> {
        self.active.read().unwrap().signer.is_some().then_some(self)
    }

    fn signer(&self) -> CoreResult<Arc<dyn RemoteSigner>> {
        self.snapshot()
            .signer
            .ok_or_else(|| invalid("No AGC signer configured"))
    }
}

// SigningProvider::remote returns a borrowed provider. Forward each request
// to an owned snapshot so a multi-step issuance never changes signer midway.
impl RemoteSigner for Adapters {
    fn provision(&self, team: &str, bundle: &str, name: &str) -> CoreResult<SigningConfig> {
        self.signer()?.provision(team, bundle, name)
    }

    fn provision_debug(
        &self,
        team: &str,
        bundle: &str,
        name: &str,
        udid: &str,
        cancel: &AtomicBool,
    ) -> CoreResult<SigningConfig> {
        self.signer()?
            .provision_debug(team, bundle, name, udid, cancel)
    }

    fn certificates(&self, alias: &str) -> CoreResult<Vec<Vec<u8>>> {
        self.signer()?.certificates(alias)
    }

    fn sign(&self, alias: &str, data: &[u8], algorithm: &str) -> CoreResult<Vec<u8>> {
        self.signer()?.sign(alias, data, algorithm)
    }

    fn distribute(&self, team: &str, app: &Path) -> CoreResult<()> {
        self.signer()?.distribute(team, app)
    }

    fn list_teams(&self) -> CoreResult<Vec<SigningTeam>> {
        self.signer()?.list_teams()
    }

    fn list_apps(&self, team: &str, bundles: &[String]) -> CoreResult<Vec<SigningApp>> {
        self.signer()?.list_apps(team, bundles)
    }
}

fn invalid(msg: &str) -> CoreError {
    CoreError::InvalidInput(msg.into())
}

fn executable(path: &Path, root: &Path) -> CoreResult<PathBuf> {
    if !path.is_absolute() || path.to_string_lossy().chars().any(char::is_control) {
        return Err(invalid("Select an absolute AGC adapter path"));
    }
    let missing = || invalid("AGC adapter not found or inaccessible");
    let target = path.canonicalize().map_err(|_| missing())?;
    if !root.as_os_str().is_empty() {
        let workspace = root
            .canonicalize()
            .map_err(|_| invalid("Cannot verify workspace path"))?;
        if path.starts_with(root) || target.starts_with(workspace) {
            return Err(invalid("Choose an AGC adapter outside the workspace"));
        }
    }
    // At desktop startup there is no active workspace yet. A saved path or
    // environment fallback must not turn an app checkout into a host tool.
    let in_project = |file: &Path| {
        file.ancestors().skip(1).any(|dir| {
            dir.join("build-profile.json5").is_file() || dir.join("AppScope/app.json5").is_file()
        })
    };
    if in_project(&target) || (path != target && in_project(path)) {
        return Err(invalid("Choose an AGC adapter outside the project"));
    }
    let metadata = target.metadata().map_err(|_| missing())?;
    if !metadata.is_file() {
        return Err(invalid("Select an AGC adapter executable file"));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if metadata.permissions().mode() & 0o111 == 0 {
            return Err(invalid("The AGC adapter is not executable"));
        }
    }
    #[cfg(windows)]
    if !target
        .extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("exe"))
    {
        return Err(invalid("Select an AGC adapter executable (.exe)"));
    }
    Ok(target)
}

// Pin the canonical location. Refuse a replacement link into a project even
// when the original selection was made before this workspace was opened.
pub(super) fn check_selected(path: &Path) -> CoreResult<()> {
    if executable(path, Path::new(""))? != path {
        return Err(invalid("AGC adapter changed. Select it again"));
    }
    Ok(())
}

impl BuildRunner {
    /// Restore the user's override and remember the launch environment as a
    /// fallback for an explicit reset. Neither operation runs the executable.
    pub fn with_agc_settings(mut self, path: &str, fallback: Option<PathBuf>) -> Self {
        self.adapters.fallback = fallback;
        if let Err(error) = self.configure(path, Path::new("")) {
            log::warn!("Cannot restore AGC adapter: {error}");
        }
        self
    }

    /// Set a cloud-only adapter for hosts with separate providers.
    pub fn with_cloud_cli(mut self, path: PathBuf) -> Self {
        match executable(&path, Path::new("")) {
            Ok(path) => self.adapters.active.get_mut().unwrap().cloud = Some(path),
            Err(error) => log::warn!("Cannot configure AGC cloud: {error}"),
        }
        self
    }

    /// Set a signing-only adapter for hosts with separate providers.
    pub fn with_agc_cli(self, path: PathBuf) -> Self {
        match executable(&path, Path::new("")).and_then(|path| self.agc_signer(path)) {
            Ok(signer) => self.with_remote_signer(signer),
            Err(error) => {
                log::warn!("Cannot configure AGC signing: {error}");
                self
            }
        }
    }

    pub fn with_remote_signer(mut self, signer: Arc<dyn RemoteSigner>) -> Self {
        self.adapters.active.get_mut().unwrap().signer = Some(signer);
        self
    }
}

impl AgcAdapter for BuildRunner {
    fn validate(&self, path: &str, root: &Path) -> CoreResult<()> {
        if !path.is_empty() {
            executable(Path::new(path), root)?;
        }
        Ok(())
    }

    fn prepare(&self, path: &str, root: &Path) -> CoreResult<AgcUpdate<'_>> {
        let selected = if path.is_empty() {
            self.adapters.fallback.as_deref().and_then(|path| {
                executable(path, root)
                    .inspect_err(|error| log::warn!("Ignoring OPEN_DEVECO_AGC_CLI: {error}"))
                    .ok()
            })
        } else {
            // Reject a bad override before changing either live capability.
            Some(executable(Path::new(path), root)?)
        };
        let signer = selected
            .clone()
            .map(|path| self.agc_signer(path))
            .transpose()?;
        Ok(AgcUpdate {
            path: selected.clone(),
            apply: Box::new(move || {
                *self.adapters.active.write().unwrap() = Selection {
                    cloud: selected,
                    signer,
                };
            }),
        })
    }

    fn active_path(&self) -> Option<PathBuf> {
        self.adapters.snapshot().cloud
    }
}

#[cfg(test)]
mod tests;
