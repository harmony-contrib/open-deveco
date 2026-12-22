//! Requests shared by the ArkUI-X project, build and device adapters.

use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ArkUiXToolchainSettings {
    pub sdk_path: Option<String>,
    pub ace_path: Option<String>,
    pub android_sdk_path: Option<String>,
    pub adb_path: Option<String>,
    pub xcode_path: Option<String>,
    pub xcrun_path: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ArkUiXVersion {
    pub name: String,
    pub version: String,
    pub stage: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ArkUiXHealth {
    pub versions: Vec<ArkUiXVersion>,
    pub tools: ArkUiXToolchainSettings,
    pub sdk: bool,
    pub ace: bool,
    pub android_sdk: bool,
    pub adb: bool,
    pub xcode: bool,
    pub simctl: bool,
    pub details: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ArkUiXTarget {
    AndroidApk,
    AndroidAab,
    IosSimulator,
    IosDevice,
    IosFramework,
}

impl ArkUiXTarget {
    pub const ALL: [Self; 5] = [
        Self::AndroidApk,
        Self::AndroidAab,
        Self::IosSimulator,
        Self::IosDevice,
        Self::IosFramework,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::AndroidApk => "apk",
            Self::AndroidAab => "aab",
            Self::IosSimulator => "ios-simulator",
            Self::IosDevice => "ios-device",
            Self::IosFramework => "ios-framework",
        }
    }

    pub const fn is_android(self) -> bool {
        matches!(self, Self::AndroidApk | Self::AndroidAab)
    }

    pub const fn can_run(self) -> bool {
        matches!(
            self,
            Self::AndroidApk | Self::IosSimulator | Self::IosDevice
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArkUiXRun {
    pub target: ArkUiXTarget,
    pub device_id: String,
    pub artifact: PathBuf,
    pub tools: ArkUiXToolchainSettings,
}

/// A Stage project must keep at least one bridge selected.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ArkUiXPlatforms {
    pub android: bool,
    pub ios: bool,
    pub library: bool,
}

impl Default for ArkUiXPlatforms {
    fn default() -> Self {
        Self {
            android: true,
            ios: true,
            library: false,
        }
    }
}
