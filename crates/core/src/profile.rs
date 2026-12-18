//! Transport-neutral profiler data. All times are in milliseconds.
use crate::{CoreResult, ProfileSampleKind};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProfileTarget {
    pub device_id: String,
    pub bundle_name: String,
    pub pid: Option<u32>,
    pub kind: ProfileSampleKind,
}

/// Owned acquisition. Dropping a recorder must release any open resources.
pub trait ProfileRecorder: Send {
    fn finish(self: Box<Self>) -> CoreResult<String>;
}

/// An arena keeps very deep call trees cheap to drop. Children are indices into
/// the same report's flame_nodes. Source coordinates are one-based.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FlameNode {
    pub symbol: String,
    pub module_name: String,
    pub line: Option<u32>,
    pub column: Option<u32>,
    pub self_ms: f64,
    pub total_ms: f64,
    pub parent: Option<usize>,
    pub children: Vec<usize>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HeapClass {
    pub name: String,
    pub count: u64,
    pub shallow_bytes: u64,
    pub retained_bytes: u64,
    pub count_delta: i64,
    pub shallow_delta: i64,
    pub retained_delta: i64,
}

/// Immediate dominator tree, indexed by snapshot object ordinal.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HeapDominator {
    pub class_name: std::sync::Arc<str>,
    pub shallow_bytes: u64,
    pub retained_bytes: u64,
    pub children: Vec<usize>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HeapSnapshotReport {
    pub dominators: std::sync::Arc<[HeapDominator]>,
    pub classes: Vec<HeapClass>,
    pub objects: u64,
    pub shallow_bytes: u64,
    pub compared: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct FrameMetric {
    pub start_ms: f64,
    pub duration_ms: f64,
    pub name: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct LaunchStage {
    pub name: String,
    pub start_ms: f64,
    pub duration_ms: f64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ProfilePoint {
    pub time_ms: f64,
    /// MiB (PSS), KiB/s (combined device network traffic), or frame time in ms.
    pub value: f64,
}
