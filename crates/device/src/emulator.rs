//! Local emulator inventory and lifecycle. Only instances we launch have an owned child.
mod controls;
pub(crate) use controls::{hardware, rotate_display};
mod images;
mod providers;
pub(crate) use providers::executable;
mod qmp;
mod runtime;
mod snapshots;

use std::collections::HashMap;
use std::fs;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::{
    Arc, Mutex, MutexGuard,
    atomic::{AtomicBool, Ordering},
};

use open_deveco_core::{
    CoreError, CoreResult, EmulatorBackend, EmulatorCommand, EmulatorDownload, EmulatorImageInfo,
    EmulatorInstance, EmulatorInventory, EmulatorService, EmulatorSpec, EmulatorStatus,
    ToolchainSettings,
};

fn failed(e: impl std::fmt::Display) -> CoreError {
    CoreError::ProcessFailed(e.to_string())
}
fn invalid(e: impl Into<String>) -> CoreError {
    CoreError::InvalidInput(e.into())
}
fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

#[derive(Debug)]
pub(super) struct Manager {
    root: PathBuf,
    tools: Mutex<ToolchainSettings>,
    state: Arc<Mutex<EmulatorInventory>>,
    jobs: Mutex<HashMap<String, runtime::Job>>,
    cancelled: AtomicBool,
    closing: AtomicBool,
}
impl Default for Manager {
    fn default() -> Self {
        let root = std::env::var_os("OPEN_DEVECO_EMULATOR_HOME")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute() && std::env::var_os("OPEN_DEVECO_HOME").is_none())
            .unwrap_or_else(|| {
                open_deveco_core::AppPaths::discover()
                    .data_dir
                    .join("emulator")
            });
        Self::new(root)
    }
}
impl Manager {
    fn new(root: PathBuf) -> Self {
        let path = root.join("location.json");
        let directory = if root.is_absolute() && path.is_file() {
            match fs::read(&path)
                .map_err(failed)
                .and_then(|data| serde_json::from_slice::<PathBuf>(&data).map_err(failed))
            {
                Ok(dir) if dir.is_absolute() => dir,
                _ => {
                    log::warn!("Invalid emulator storage configuration: {}", path.display());
                    root.clone()
                }
            }
        } else {
            root.clone()
        };
        Self {
            state: Arc::new(Mutex::new(EmulatorInventory {
                directory,
                ..Default::default()
            })),
            root,
            tools: Default::default(),
            jobs: Default::default(),
            cancelled: AtomicBool::new(false),
            closing: AtomicBool::new(false),
        }
    }
    fn directory(&self) -> PathBuf {
        lock(&self.state).directory.clone()
    }

    fn set_directory(&self, path: &Path) -> CoreResult<()> {
        if !path.is_absolute() || !path.is_dir() {
            return Err(invalid("Choose an existing folder"));
        }
        let path = path.canonicalize().map_err(failed)?;
        if path.join("devices").is_symlink() || path.join("images").is_symlink() {
            return Err(invalid("Invalid emulator directory"));
        }
        fs::create_dir_all(path.join("devices")).map_err(failed)?;
        fs::create_dir_all(&self.root).map_err(failed)?;
        let mut tmp = tempfile::NamedTempFile::new_in(&self.root).map_err(failed)?;
        serde_json::to_writer(&mut tmp, &path).map_err(failed)?;
        tmp.persist(self.root.join("location.json"))
            .map_err(failed)?;
        lock(&self.state).directory = path;
        self.refresh(false)
    }

    pub(super) fn configure(&self, settings: &ToolchainSettings) {
        lock(&self.tools).clone_from(settings);
    }
    fn instance(&self, id: &str) -> CoreResult<EmulatorInstance> {
        lock(&self.state)
            .instances
            .iter()
            .find(|i| i.id == id)
            .cloned()
            .ok_or_else(|| invalid("Unknown emulator"))
    }
    fn refresh(&self, online: bool) -> CoreResult<()> {
        let mut scan = EmulatorInventory {
            directory: self.directory(),
            ..Default::default()
        };
        for entry in fs::read_dir(self.directory().join("devices")).map_err(failed)? {
            let dir = entry.map_err(failed)?.path();
            let Some(id) = dir.file_name().and_then(|name| name.to_str()) else {
                continue;
            };
            if uuid::Uuid::parse_str(id).is_err() || dir.is_symlink() {
                continue;
            }
            let spec = fs::read(dir.join("device.json"))
                .map_err(failed)
                .and_then(|v| serde_json::from_slice::<EmulatorSpec>(&v).map_err(failed));
            match spec {
                Ok(spec) if spec.provider == EmulatorBackend::OhosQemu => {
                    scan.instances.push(instance(id.to_owned(), spec))
                }
                Ok(_) => scan
                    .warnings
                    .push(format!("Invalid provider in {}", dir.display())),
                Err(e) => scan.warnings.push(format!("{} · {e}", dir.display())),
            }
        }
        providers::discover_deveco(&mut scan);
        images::discover(&mut scan);
        let remote = online.then(images::catalog).transpose();
        let bundled = images::bundled()?;
        let (remote, error) = match remote {
            Ok(images) => (images, None),
            Err(e) => (None, Some(e)),
        };
        let mut state = lock(&self.state);
        let mut available = remote.unwrap_or_else(|| {
            state
                .images
                .iter()
                .filter(|i| !i.url.is_empty())
                .cloned()
                .collect()
        });
        for image in bundled {
            if !available.iter().any(|i| i.id == image.id) {
                available.push(image);
            }
        }
        for mut image in available {
            image.installed = None;
            image.removable = false;
            if let Some(local) = scan.images.iter_mut().find(|i| i.id == image.id) {
                image.installed.clone_from(&local.installed);
                image.removable = local.removable;
                image.api_version = local.api_version.or(image.api_version);
                *local = image;
            } else {
                scan.images.push(image);
            }
        }
        for item in &mut scan.instances {
            if let Some(old) = state.instances.iter().find(|p| p.id == item.id) {
                item.spec.api_version = item.spec.api_version.or(old.spec.api_version);
                item.status = old.status;
                item.detail.clone_from(&old.detail);
                item.pid = old.pid;
                item.hdc_port = old.hdc_port;
            }
        }
        for image in &mut scan.images {
            if let Some(d) = scan.instances.iter().find(|i| {
                i.spec.api_version.is_some() && Some(&i.spec.image) == image.installed.as_ref()
            }) {
                image.api_version = d.spec.api_version;
            }
        }
        scan.instances.sort_by_key(|i| i.spec.name.to_lowercase());
        scan.images.sort_by_key(|i| {
            (
                i.installed.is_none(),
                std::cmp::Reverse(i.version.clone()),
                i.kind.clone(),
                i.arch.clone(),
            )
        });
        scan.download = state.download.take();
        *state = scan;
        if let Some(e) = error {
            return Err(e);
        }
        Ok(())
    }
    fn validate(&self, spec: &EmulatorSpec, except: Option<&str>) -> CoreResult<()> {
        if spec.name.trim().is_empty()
            || spec.name.len() > 96
            || spec.name.chars().any(char::is_control)
            || !(1..=32).contains(&spec.cpu)
            || !(1024..=65536).contains(&spec.memory_mb)
            || !(2..=1024).contains(&spec.storage_gb)
            || !(240..=8192).contains(&spec.width)
            || !(240..=8192).contains(&spec.height)
        {
            return Err(invalid(
                "Invalid device name, CPU, memory, storage or resolution",
            ));
        }
        let state = lock(&self.state);
        if state.instances.iter().any(|d| {
            Some(d.id.as_str()) != except
                && d.spec.name.trim().eq_ignore_ascii_case(spec.name.trim())
        }) {
            return Err(invalid("Duplicate device name"));
        }
        if spec.provider != EmulatorBackend::OhosQemu
            || !state.images.iter().any(|i| {
                i.installed.as_ref() == Some(&spec.image)
                    && i.arch == spec.arch
                    && i.version == spec.version
                    && i.kind == spec.kind
            })
        {
            return Err(invalid("Select an installed system image"));
        }
        Ok(())
    }
    fn save(&self, spec: EmulatorSpec, old: Option<&EmulatorInstance>) -> CoreResult<()> {
        self.validate(&spec, old.map(|d| d.id.as_str()))?;
        if let Some(d) = old
            && (spec.storage_gb < d.spec.storage_gb || spec.image != d.spec.image)
        {
            return Err(invalid("Cannot shrink a disk or replace its backing image"));
        }
        let devices = self.directory().join("devices");
        let id = old
            .map(|d| d.id.clone())
            .unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
        let dir = devices.join(&id);
        if old.is_none() {
            fs::create_dir(&dir).map_err(failed)?;
        }
        let mut tmp = tempfile::NamedTempFile::new_in(&dir).map_err(failed)?;
        serde_json::to_writer_pretty(tmp.as_file_mut(), &spec).map_err(failed)?;
        tmp.persist(dir.join("device.json")).map_err(failed)?;
        let mut state = lock(&self.state);
        state.instances.retain(|d| d.id != id);
        state.instances.push(instance(id, spec));
        Ok(())
    }
    fn managed(&self, id: &str) -> CoreResult<EmulatorInstance> {
        let d = self.instance(id)?;
        if d.spec.provider != EmulatorBackend::OhosQemu
            || uuid::Uuid::parse_str(id).is_err()
            || self.directory().join("devices").join(id).is_symlink()
        {
            return Err(invalid("Manage external devices in DevEco Studio"));
        }
        Ok(d)
    }
    fn launch(
        &self,
        jobs: &mut HashMap<String, runtime::Job>,
        id: String,
        cold: bool,
    ) -> CoreResult<()> {
        let device = self.instance(&id)?;
        if device.spec.provider == EmulatorBackend::OhosQemu {
            self.managed(&id)?;
            self.validate(&device.spec, Some(&id))?;
        }
        let setup = runtime::launch(
            &self.directory(),
            device,
            lock(&self.tools).clone(),
            cold,
            self.state.clone(),
        );
        match setup {
            Ok(job) => {
                jobs.insert(id, job);
                Ok(())
            }
            Err(e) => {
                if let Some(d) = lock(&self.state).instances.iter_mut().find(|p| p.id == id) {
                    d.status = EmulatorStatus::Error;
                    d.detail = e.to_string();
                }
                Err(e)
            }
        }
    }
}

fn instance(id: String, spec: EmulatorSpec) -> EmulatorInstance {
    EmulatorInstance {
        id,
        spec,
        status: EmulatorStatus::Stopped,
        hdc_port: None,
        pid: None,
        detail: String::new(),
    }
}

impl EmulatorService for Manager {
    fn capabilities(&self, id: &str) -> CoreResult<open_deveco_core::EmulatorCapabilities> {
        self.controls(id, controls::Session::probe)
    }
    fn control(&self, id: &str, command: open_deveco_core::EmulatorControl) -> CoreResult<()> {
        self.controls(id, |session, spec| session.execute(spec, command))
    }
    fn display_size(&self, id: &str) -> CoreResult<Option<(u32, u32)>> {
        self.controls(id, |session, _| session.display_size())
    }
    fn playback(&self, id: &str) -> open_deveco_core::GpxPlayback {
        self.playback_progress(id)
    }
    fn inventory(&self) -> EmulatorInventory {
        lock(&self.state).clone()
    }
    fn execute(&self, command: EmulatorCommand) -> CoreResult<()> {
        use EmulatorCommand::*;
        let mut jobs = lock(&self.jobs);
        if !self.root.is_absolute() || self.closing.load(Ordering::Acquire) {
            return Err(failed("Emulator manager unavailable"));
        }
        if !matches!(command, Stop(_) | SetDirectory(_)) {
            let devices = self.directory().join("devices");
            if devices.is_symlink() {
                return Err(invalid("Invalid device directory"));
            }
            fs::create_dir_all(devices).map_err(failed)?;
        }
        jobs.retain(|_, job| !job.finished());
        let restart = matches!(command, Restart(_));
        match command {
            Refresh { online } => self.refresh(online),
            SetDirectory(path) => {
                if !jobs.is_empty() {
                    return Err(invalid("Stop all emulators first"));
                }
                self.set_directory(&path)
            }
            RemoveImage(id) => {
                let image = lock(&self.state)
                    .images
                    .iter()
                    .find(|i| i.id == id && i.removable)
                    .cloned()
                    .ok_or_else(|| invalid("Unknown managed image"))?;
                let dir = image
                    .installed
                    .ok_or_else(|| invalid("Image not installed"))?;
                let root = self.directory().join("images");
                if root.is_symlink()
                    || dir.is_symlink()
                    || dir.parent().is_none_or(Path::is_symlink)
                    || root.join(&id) != dir
                    || !dir.join(".open-deveco-image").is_file()
                {
                    return Err(invalid("External image"));
                }
                if lock(&self.state)
                    .instances
                    .iter()
                    .any(|d| d.spec.image == dir)
                {
                    return Err(invalid("Image in use"));
                }
                fs::remove_dir_all(dir).map_err(failed)?;
                self.refresh(false)
            }
            Download(id) => {
                self.cancelled.store(false, Ordering::Release);
                let image = lock(&self.state)
                    .images
                    .iter()
                    .find(|i| i.id == id && i.installed.is_none() && !i.url.is_empty())
                    .cloned()
                    .ok_or_else(|| invalid("Unknown image"))?;
                let result =
                    images::download(&self.directory(), &image, &self.cancelled, |received| {
                        lock(&self.state).download = Some(EmulatorDownload {
                            image_id: id.clone(),
                            received,
                            total: image.bytes,
                        });
                    });
                lock(&self.state).download = None;
                result?;
                self.refresh(false)
            }
            Create(spec) => self.save(spec, None),
            Stop(id) | Restart(id) => {
                let mut job = jobs
                    .remove(&id)
                    .ok_or_else(|| invalid("No managed process"))?;
                job.stop()?;
                if matches!(self.instance(&id)?.status, EmulatorStatus::Error) {
                    return Err(failed(self.instance(&id)?.detail));
                }
                if restart {
                    self.launch(&mut jobs, id, false)?;
                }
                Ok(())
            }
            Start(ref id, _) | Edit(ref id, _) | Delete(ref id) | Wipe(ref id)
                if jobs.contains_key(id) =>
            {
                Err(invalid("Stop the emulator first"))
            }
            Start(id, cold) => self.launch(&mut jobs, id, cold),
            Edit(id, spec) => self.save(spec, Some(&self.managed(&id)?)),
            Clone(id, name) => {
                let mut spec = self.managed(&id)?.spec;
                spec.name = name;
                self.save(spec, None)
            }
            Delete(ref id) | Wipe(ref id) => {
                self.managed(id)?;
                let dir = self.directory().join("devices").join(id);
                if matches!(command, Delete(_)) {
                    fs::remove_dir_all(dir).map_err(failed)?;
                    lock(&self.state).instances.retain(|d| d.id != *id);
                } else {
                    let data = dir.join("data");
                    if data.exists() {
                        fs::remove_dir_all(data).map_err(failed)?;
                    }
                }
                Ok(())
            }
        }
    }
    fn cancel_download(&self) {
        self.cancelled.store(true, Ordering::Release);
    }
    fn startup_log(&self, id: &str) -> CoreResult<String> {
        self.instance(id)?;
        let path = self.directory().join("logs").join(format!("{id}.log"));
        if !path.exists() {
            return Ok(String::new());
        }
        let mut file = fs::File::open(path).map_err(failed)?;
        let len = file.metadata().map_err(failed)?.len();
        file.seek(SeekFrom::Start(len.saturating_sub(64 * 1024)))
            .map_err(failed)?;
        let mut bytes = Vec::new();
        file.take(64 * 1024)
            .read_to_end(&mut bytes)
            .map_err(failed)?;
        Ok(String::from_utf8_lossy(&bytes).into_owned())
    }
    fn shutdown(&self) {
        self.closing.store(true, Ordering::Release);
        self.cancel_download();
        let mut jobs = lock(&self.jobs);
        for job in jobs.values() {
            job.request_stop();
        }
        jobs.clear();
    }
}
impl Drop for Manager {
    fn drop(&mut self) {
        self.shutdown();
    }
}
#[cfg(test)]
mod tests;
