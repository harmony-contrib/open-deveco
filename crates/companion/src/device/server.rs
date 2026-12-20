//! Deliberately limited to run/debug operations. Companion pairing grants
//! no generic command transport through the device API.
use super::*;
use open_deveco_core::{CoreError, DeviceState};
use serde_json::Value;
use std::{
    collections::{BTreeMap, VecDeque},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

#[derive(Default)]
struct Log {
    generation: u64,
    owner: Option<Arc<dyn DeviceService>>,
    pending: VecDeque<HiLogEntry>,
}

impl Log {
    fn start(
        &mut self,
        service: &Arc<dyn DeviceService>,
        device: &str,
        filter: Option<&str>,
    ) -> CoreResult<u64> {
        if let Some(tag) = filter
            && (tag.len() > 128
                || tag.starts_with('-')
                || !tag
                    .chars()
                    .all(|c| c.is_alphanumeric() || "._-@".contains(c)))
        {
            return Err(invalid("Invalid HiLog tag"));
        }
        service.start_hilog(device, filter)?;
        self.generation += 1;
        self.owner = Some(service.clone());
        self.pending.clear();
        Ok(self.generation)
    }

    fn stop(&mut self, generation: u64) -> CoreResult<()> {
        if generation == self.generation
            && let Some(service) = &self.owner
        {
            service.stop_hilog()?;
            self.owner = None;
            self.pending.clear();
        }
        Ok(())
    }

    fn drain(&mut self, stream: Option<u64>) -> CoreResult<Vec<HiLogEntry>> {
        let Some(service) = &self.owner else {
            return Ok(vec![]);
        };
        if stream != Some(self.generation) {
            return Ok(vec![]);
        }
        if self.pending.is_empty() {
            self.pending = service.drain_hilog().into();
        }
        // Bound a single JSON response while keeping overflow for the
        // following poll. The source ring can contain up to 2000 entries.
        let mut batch = Vec::new();
        let mut bytes = 0;
        while let Some(entry) = self.pending.front() {
            let size = serde_json::to_vec(entry).map_err(failed)?.len();
            if !batch.is_empty() && bytes + size > 1024 * 1024 {
                break;
            }
            if size as u64 > crate::MAX_MESSAGE / 2 {
                return Err(invalid("HiLog line exceeds the companion message limit"));
            }
            bytes += size;
            batch.push(self.pending.pop_front().expect("front was present"));
        }
        Ok(batch)
    }
}

impl Drop for Log {
    fn drop(&mut self) {
        let _ = self.stop(self.generation);
    }
}

struct Launch {
    completed: Instant,
    pid: Option<u32>,
}

#[derive(Default)]
pub(crate) struct NodeDevices {
    log: Mutex<Log>,
    launched: Mutex<BTreeMap<(String, String), Launch>>,
}

fn online(service: &dyn DeviceService, device: &str) -> CoreResult<()> {
    target(device)?;
    if service
        .list_devices()?
        .iter()
        .any(|d| d.id == device && d.state == DeviceState::Online)
    {
        Ok(())
    } else {
        Err(invalid("Device is not online"))
    }
}

fn bundle_name(bundle: &str) -> CoreResult<()> {
    if bundle.is_empty()
        || bundle.len() > 255
        || bundle.starts_with('-')
        || !bundle
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
    {
        return Err(invalid("Invalid bundle name"));
    }
    Ok(())
}

fn checked_path(path: PathBuf, package: &Package, patch: bool) -> CoreResult<PathBuf> {
    if artifact(&path, patch)? != package.sha256 {
        return Err(invalid(
            "Deployment artifact changed, review and install it again",
        ));
    }
    Ok(path)
}

fn reply(value: impl Serialize) -> CoreResult<Value> {
    serde_json::to_value(value)
        .map_err(|_| CoreError::Internal("Cannot encode device result".into()))
}

impl NodeDevices {
    pub(super) fn dispatch(
        &self,
        service: &Arc<dyn DeviceService>,
        request: Request,
        resolve: impl Fn(&str) -> CoreResult<PathBuf>,
    ) -> CoreResult<Value> {
        let log = || self.log.lock().unwrap_or_else(|e| e.into_inner());
        let launched = || self.launched.lock().unwrap_or_else(|e| e.into_inner());
        match request {
            Request::List => return reply(service.list_devices()?),
            Request::Processes { device } => {
                return reply(service.list_processes(&target(&device)?)?);
            }
            Request::Bundles { device } => {
                return reply(service.list_installed_bundles(&target(&device)?)?);
            }
            Request::HasPackage { package, patch } => {
                let path = resolve(&package.path)?;
                return reply(
                    path.try_exists().map_err(failed)? && artifact(&path, patch)? == package.sha256,
                );
            }
            Request::Install {
                device,
                packages,
                replace,
                flags,
            } => {
                if packages.is_empty()
                    || packages.len() > 128
                    || flags.len() > 128
                    || flags
                        .iter()
                        .any(|f| f.len() > 128 || f.chars().any(char::is_control))
                {
                    return Err(invalid("Invalid deployment options"));
                }
                online(service.as_ref(), &device)?;
                let paths = packages
                    .iter()
                    .map(|pkg| checked_path(resolve(&pkg.path)?, pkg, false))
                    .collect::<CoreResult<Vec<_>>>()?;
                service.install_packages(&device, &paths, replace, &flags)?;
            }
            Request::Patch { device, package } => {
                online(service.as_ref(), &device)?;
                service.apply_patch(
                    &device,
                    &checked_path(resolve(&package.path)?, &package, true)?,
                )?;
            }
            Request::Launch(config) => {
                validate_launch(&config)?;
                bundle_name(&config.bundle_name)?;
                online(service.as_ref(), &config.device_id)?;
                let output = service.launch_ability(&config)?;
                launched().insert(
                    (config.device_id, config.bundle_name),
                    Launch {
                        completed: Instant::now(),
                        pid: None,
                    },
                );
                return reply(output);
            }
            Request::Pid { device, bundle } => {
                bundle_name(&bundle)?;
                let queried = Instant::now();
                let pid = service.resolve_pid(&target(&device)?, &bundle)?;
                // Only the first PID resolved during the UI's launch window
                // can authorize Stop. A concurrent lookup from a previous run
                // or a later replacement process cannot take ownership.
                let mut records = launched();
                let key = (device, bundle);
                if let Some(launch) = records.get_mut(&key)
                    && queried >= launch.completed
                {
                    if let Some(expected) = launch.pid {
                        if pid != Some(expected) {
                            records.remove(&key);
                        }
                    } else if queried.duration_since(launch.completed) <= Duration::from_secs(5) {
                        launch.pid = pid.filter(|p| *p > 1);
                    } else {
                        records.remove(&key);
                    }
                }
                return reply(pid);
            }
            Request::Stop { device, bundle } => {
                let mut records = launched();
                let key = (device, bundle);
                let Some(expected) = records.get(&key).and_then(|record| record.pid) else {
                    return Err(invalid("No matching companion application launch"));
                };
                if service.resolve_pid(&key.0, &key.1)? != Some(expected) {
                    records.remove(&key);
                    return Err(invalid("The launched application is no longer running"));
                }
                service.force_stop_bundle(&key.0, &key.1)?;
                records.remove(&key);
            }
            Request::StartLog { device, filter } => {
                online(service.as_ref(), &device)?;
                return reply(log().start(service, &device, filter.as_deref())?);
            }
            Request::Poll { stream } => {
                return reply(Batch {
                    logs: log().drain(stream)?,
                    messages: service.drain_launch_messages(),
                });
            }
            Request::StopLog { stream } => log().stop(stream)?,
        }
        Ok(Value::Null)
    }
}

pub(crate) fn handle(node: &crate::Node, args: Value) -> CoreResult<Value> {
    let request = serde_json::from_value(args).map_err(|_| invalid("Malformed device request"))?;
    node.devices
        .dispatch(&node.services.device, request, |path| node.resolve(path))
}
