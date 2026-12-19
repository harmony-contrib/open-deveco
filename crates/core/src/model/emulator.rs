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

/// Public, injectable sensor dimensions. An installed sensor may be read-only.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EmulatorSensor {
    Light,
    Steps,
    HeartRate,
    Shake,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EmulatorFoldState {
    Open,
    HalfOpen,
    Closed,
    Portrait,
    Single,
    Double,
    Triple,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EmulatorKey {
    Power,
    VolumeUp,
    VolumeDown,
    Home,
    Back,
    Recent,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum EmulatorSnapshot {
    #[default]
    Unsupported,
    Empty,
    Saved,
    QuickBoot,
    Incompatible,
}

/// Capability discovery is scoped to a running, manager-owned process.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct EmulatorCapabilities {
    pub location: bool,
    pub battery: bool,
    pub charging: bool,
    pub power_saver: bool,
    pub network: bool,
    pub sensors: Vec<EmulatorSensor>,
    pub rotation: bool,
    pub folds: Vec<EmulatorFoldState>,
    pub keys: Vec<EmulatorKey>,
    pub snapshot: EmulatorSnapshot,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GpxPlayback {
    pub current: usize,
    pub total: usize,
    pub paused: bool,
    pub running: bool,
    pub error: Option<String>,
}

/// All numeric limits are checked by the provider before dispatch.
#[derive(Clone, Debug, PartialEq)]
pub enum EmulatorControl {
    SetLocation {
        latitude: f64,
        longitude: f64,
        altitude: Option<f64>,
    },
    PlayGpxTrack {
        path: PathBuf,
        speed: u8,
        repeat: bool,
    },
    PauseGpx(bool),
    StopGpx,
    SetBattery(u8),
    SetCharging(bool),
    SetPowerSaver(bool),
    SetNetwork(bool),
    SetSensor(EmulatorSensor, f64),
    Rotate {
        clockwise: bool,
    },
    SetFoldState(EmulatorFoldState),
    PressKey(EmulatorKey),
    SaveSnapshot,
    LoadSnapshot,
    SetQuickBoot(bool),
}
