//! Device log capture contracts. Run/Inspector and companion hosts that
//! consume the original HiLogEntry can retain their existing wire format.
use crate::{HiLogEntry, HiLogLevel};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const DEFAULT_CAPACITY: usize = 50_000;
pub const MIN_CAPACITY: usize = 1_000;
pub const MAX_CAPACITY: usize = 100_000;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HiLogRecord {
    pub entry: HiLogEntry,
    pub process: Option<String>,
    pub bundle: Option<String>,
}

impl From<HiLogEntry> for HiLogRecord {
    fn from(entry: HiLogEntry) -> Self {
        Self {
            entry,
            process: None,
            bundle: None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HiLogType {
    App,
    Core,
}

/// Device-side acquisition is independent of the non-destructive filter
/// over lines already captured by a tab.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HiLogOptions {
    pub capacity: usize,
    pub domain: Option<u32>,
    pub level: Option<HiLogLevel>,
    pub kind: Option<HiLogType>,
}

impl Default for HiLogOptions {
    fn default() -> Self {
        Self {
            capacity: DEFAULT_CAPACITY,
            domain: None,
            level: None,
            kind: None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HiLogPreset {
    pub query: String,
    pub regex: bool,
    pub tag: String,
    pub domain: String,
    pub min_level: HiLogLevel,
    pub highlight: String,
}

/// Only user-saved filters and capacities are persisted. Logs, process lists,
/// device IDs, bookmarks and capture state never belong to IDE preferences.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct HiLogPreferences {
    pub capacity: usize,
    pub presets: BTreeMap<String, HiLogPreset>,
}

impl Default for HiLogPreferences {
    fn default() -> Self {
        Self {
            capacity: DEFAULT_CAPACITY,
            presets: BTreeMap::new(),
        }
    }
}

#[test]
fn saved_filters_round_trip_and_old_settings_get_a_large_default_buffer() {
    let mut preferences: crate::IdePreferences = serde_json::from_str("{}").unwrap();
    assert_eq!(preferences.hilog.capacity, DEFAULT_CAPACITY);
    preferences.hilog.presets.insert(
        "app".into(),
        HiLogPreset {
            query: "-tag:Verbose".into(),
            regex: false,
            tag: "JSApp".into(),
            domain: "A00001".into(),
            min_level: HiLogLevel::Warn,
            highlight: "timeout".into(),
        },
    );
    let serialized = serde_json::to_string(&preferences).unwrap();
    let restored: crate::IdePreferences = serde_json::from_str(&serialized).unwrap();
    assert_eq!(preferences.hilog, restored.hilog);
}
