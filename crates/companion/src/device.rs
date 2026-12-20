//! Project-scoped application deployment and log access. No arbitrary HDC
//! command, executable, device filesystem path or SDK option goes on the wire.
mod events;
pub(crate) use events::Devices;
#[cfg(feature = "server")]
mod server;
#[cfg(feature = "server")]
pub(crate) use server::{NodeDevices, handle};

use crate::{Client, Connection, failed, invalid, sync::MAX_FILE};
use open_deveco_core::{
    CoreResult, DeviceInfo, DeviceProcessInfo, DeviceService, HiLogEntry, LaunchConfig,
};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use sha2::{Digest, Sha256};
use std::{
    fs::File,
    io::Read,
    path::{Path, PathBuf},
};

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Package {
    path: String,
    sha256: [u8; 32],
}

fn artifact(path: &Path, patch: bool) -> CoreResult<[u8; 32]> {
    let ext = path.extension().and_then(|s| s.to_str());
    let allowed = if patch {
        ext == Some("hqf")
    } else {
        matches!(ext, Some("hap" | "hsp"))
    };
    if !allowed || !path.is_file() || path.is_symlink() {
        return Err(invalid("Select a project HAP, HSP or HQF artifact"));
    }
    let file = File::open(path).map_err(|_| failed("Cannot read the deployment artifact"))?;
    let size = file.metadata().map_err(failed)?.len();
    if size > MAX_FILE {
        return Err(invalid(
            "Deployment artifact exceeds the synchronization limit",
        ));
    }
    let mut hash = Sha256::new();
    let read = std::io::copy(&mut file.take(size + 1), &mut hash)
        .map_err(|_| failed("Cannot read the deployment artifact"))?;
    if read != size {
        return Err(failed("Deployment artifact changed during verification"));
    }
    Ok(hash.finalize().into())
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "camelCase", deny_unknown_fields)]
enum Request {
    List,
    Processes {
        device: String,
    },
    Bundles {
        device: String,
    },
    HasPackage {
        package: Package,
        patch: bool,
    },
    Install {
        device: String,
        packages: Vec<Package>,
        replace: bool,
        flags: Vec<String>,
    },
    Patch {
        device: String,
        package: Package,
    },
    Launch(LaunchConfig),
    Pid {
        device: String,
        bundle: String,
    },
    Stop {
        device: String,
        bundle: String,
    },
    StartLog {
        device: String,
        filter: Option<String>,
    },
    Poll {
        stream: Option<u64>,
    },
    StopLog {
        stream: u64,
    },
}

#[derive(Serialize, Deserialize, Default)]
struct Batch {
    logs: Vec<HiLogEntry>,
    messages: Vec<String>,
}

fn target(id: &str) -> CoreResult<String> {
    if id.is_empty()
        || id.len() > 256
        || id.starts_with('-')
        || id.chars().any(|c| c.is_control() || c.is_whitespace())
    {
        return Err(invalid("Select a valid device"));
    }
    Ok(id.into())
}

fn validate_launch(config: &LaunchConfig) -> CoreResult<()> {
    target(&config.device_id)?;
    for name in [
        Some(&config.bundle_name),
        Some(&config.ability_name),
        config.module_name.as_ref(),
    ]
    .into_iter()
    .flatten()
    {
        if name.is_empty()
            || name.len() > 255
            || name.starts_with('-')
            || !name
                .chars()
                .all(|c| c.is_alphanumeric() || "-_.$".contains(c))
        {
            return Err(invalid("Invalid application, ability or module name"));
        }
    }
    if config.launch_args.len() > 128
        || config
            .launch_args
            .iter()
            .any(|s| s.len() > 4096 || s.chars().any(char::is_control))
    {
        return Err(invalid("Invalid ability arguments"));
    }
    Ok(())
}

impl Connection {
    fn device_request<T: DeserializeOwned>(&self, request: &Request) -> CoreResult<T> {
        self.call("device", request)
    }

    fn package(&self, path: &Path, patch: bool) -> CoreResult<Package> {
        // Check the local boundary before opening a file. Reuse a build
        // artifact already on the node only if the exact bytes still match.
        let mut package = Package {
            path: self.relative(path)?,
            sha256: artifact(path, patch)?,
        };
        let present: bool = self.device_request(&Request::HasPackage {
            package: package.clone(),
            patch,
        })?;
        if !present {
            package.path = self.upload(path)?;
        }
        Ok(package)
    }
}

impl DeviceService for Client {
    fn name(&self) -> &'static str {
        "companion-hdc"
    }

    fn list_devices(&self) -> CoreResult<Vec<DeviceInfo>> {
        let Ok(connection) = self.connection() else {
            return Ok(Vec::new());
        };
        connection.device_request(&Request::List)
    }

    fn list_processes(&self, id: &str) -> CoreResult<Vec<DeviceProcessInfo>> {
        self.connection()?.device_request(&Request::Processes {
            device: target(id)?,
        })
    }

    fn list_installed_bundles(&self, id: &str) -> CoreResult<Vec<String>> {
        self.connection()?.device_request(&Request::Bundles {
            device: target(id)?,
        })
    }

    fn install_package(&self, id: &str, path: &Path) -> CoreResult<()> {
        self.install_packages(id, &[path.to_owned()], true, &[])
    }

    fn install_packages(
        &self,
        id: &str,
        paths: &[PathBuf],
        replace: bool,
        flags: &[String],
    ) -> CoreResult<()> {
        let connection = self.connection()?;
        let device = target(id)?;
        if paths.is_empty() || paths.len() > 128 {
            return Err(invalid("Expected 1 to 128 application packages"));
        }
        let packages = paths
            .iter()
            .map(|p| connection.package(p, false))
            .collect::<CoreResult<_>>()?;
        connection.device_request(&Request::Install {
            device,
            packages,
            replace,
            flags: flags.to_owned(),
        })
    }

    fn apply_patch(&self, id: &str, path: &Path) -> CoreResult<()> {
        let connection = self.connection()?;
        connection.device_request(&Request::Patch {
            device: target(id)?,
            package: connection.package(path, true)?,
        })
    }

    fn launch_ability(&self, config: &LaunchConfig) -> CoreResult<String> {
        validate_launch(config)?;
        let epoch = self.devices.epoch();
        let connection = self.connection()?;
        let mut result: String = connection.device_request(&Request::Launch(config.clone()))?;
        // An optional WebView reader failure cannot undo a successful launch.
        if config.auto_webview
            && let Err(error) = self.devices.read(&connection, epoch, None)
        {
            result.push_str(&format!("\n[WebView] {error}"));
        }
        Ok(result)
    }

    fn resolve_pid(&self, id: &str, bundle: &str) -> CoreResult<Option<u32>> {
        self.connection()?.device_request(&Request::Pid {
            device: target(id)?,
            bundle: bundle.into(),
        })
    }

    fn force_stop_bundle(&self, id: &str, bundle: &str) -> CoreResult<()> {
        self.connection()?.device_request(&Request::Stop {
            device: target(id)?,
            bundle: bundle.into(),
        })
    }

    fn start_hilog(&self, id: &str, filter: Option<&str>) -> CoreResult<()> {
        let _guard = self.devices.control();
        let epoch = self.devices.epoch();
        let connection = self.connection()?;
        let stream = connection.device_request(&Request::StartLog {
            device: target(id)?,
            filter: filter.map(str::to_owned),
        })?;
        if let Err(error) = self.devices.read(&connection, epoch, Some(stream)) {
            connection.device_request::<()>(&Request::StopLog { stream })?;
            return Err(error);
        }
        Ok(())
    }

    fn stop_hilog(&self) -> CoreResult<()> {
        let _guard = self.devices.control();
        let Some((epoch, stream)) = self.devices.active() else {
            return Ok(());
        };
        self.connection()?
            .device_request::<()>(&Request::StopLog { stream })?;
        self.devices.stopped(epoch);
        Ok(())
    }

    fn drain_hilog(&self) -> Vec<HiLogEntry> {
        self.devices.logs()
    }
    fn drain_launch_messages(&self) -> Vec<String> {
        self.devices.messages()
    }
}

#[cfg(test)]
mod tests;
