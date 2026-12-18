//! Device manager contracts. A provider's native instance ID is never a user-entered path.
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum EmulatorBackend {
    OhosQemu,
    LocalDevEco,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EmulatorSpec {
    pub name: String,
    pub provider: EmulatorBackend,
    pub version: String,
    pub api_version: Option<u32>,
    pub arch: String,
    pub kind: String,
    pub cpu: u16,
    pub memory_mb: u32,
    pub storage_gb: u32,
    pub width: u32,
    pub height: u32,
    pub image: PathBuf,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EmulatorStatus {
    Stopped,
    Starting,
    Running,
    Stopping,
    Error,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EmulatorInstance {
    pub id: String,
    pub spec: EmulatorSpec,
    pub status: EmulatorStatus,
    pub hdc_port: Option<u16>,
    pub pid: Option<u32>,
    pub detail: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EmulatorImageInfo {
    pub id: String,
    pub version: String,
    pub api_version: Option<u32>,
    pub arch: String,
    pub kind: String,
    pub bytes: u64,
    pub url: String,
    pub sha256: String,
    pub installed: Option<PathBuf>,
    pub removable: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EmulatorDownload {
    pub image_id: String,
    pub received: u64,
    pub total: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct EmulatorInventory {
    pub directory: PathBuf,
    pub instances: Vec<EmulatorInstance>,
    pub images: Vec<EmulatorImageInfo>,
    pub download: Option<EmulatorDownload>,
    pub warnings: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EmulatorCommand {
    Refresh { online: bool },
    SetDirectory(PathBuf),
    Download(String),
    RemoveImage(String),
    Create(EmulatorSpec),
    Edit(String, EmulatorSpec),
    Clone(String, String),
    Wipe(String),
    Delete(String),
    Start(String, bool),
    Stop(String),
    Restart(String),
}
