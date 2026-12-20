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
    pub native_bytes: u64,
    pub retained_native_bytes: u64,
    /// Strong edge count to a nearest GC root, or None if unreachable.
    pub distance: Option<u32>,
    pub count_delta: i64,
    pub shallow_delta: i64,
    pub retained_delta: i64,
}

/// Immediate dominator tree, indexed by snapshot object ordinal.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HeapDominator {
    /// Snapshot identity, independent of the in-memory arena index.
    pub object_id: u64,
    pub dominator: Option<usize>,
    pub class_name: std::sync::Arc<str>,
    pub shallow_bytes: u64,
    pub retained_bytes: u64,
    pub native_bytes: u64,
    pub retained_native_bytes: u64,
    /// Strong edge count to a nearest GC root, or None if unreachable.
    pub distance: Option<u32>,
    /// Predecessor on a shortest strong-reference path from the GC root.
    /// Absent for the synthetic root and objects unreachable from it.
    pub retainer: Option<usize>,
    pub children: Vec<usize>,
}

/// Compact adjacency index for strong references. Each object's slice begins
/// at its offset, and the last offset is the total number of edges.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HeapEdges {
    pub offsets: Vec<u32>,
    pub objects: Vec<u32>,
}

impl HeapEdges {
    pub fn get(&self, index: usize) -> &[u32] {
        let Some([start, end, ..]) = self.offsets.get(index..) else {
            return &[];
        };
        self.objects
            .get(*start as usize..*end as usize)
            .unwrap_or_default()
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HeapSnapshotReport {
    /// Original outgoing and incoming edges, independent of dominance.
    pub fields: std::sync::Arc<HeapEdges>,
    pub references: std::sync::Arc<HeapEdges>,
    pub native_bytes: u64,
    pub dominators: std::sync::Arc<[HeapDominator]>,
    pub classes: Vec<HeapClass>,
    pub objects: u64,
    pub shallow_bytes: u64,
    pub compared: bool,
}

impl HeapSnapshotReport {
    /// Object ordinals from the selected object back to the GC root (inclusive).
    /// An invalid ordinal or a disconnected object has no retaining path.
    pub fn retainers(&self, mut index: usize) -> Vec<usize> {
        let mut path = Vec::new();
        while let Some(node) = self.dominators.get(index) {
            if path.len() >= self.dominators.len() {
                break;
            }
            path.push(index);
            if index == 0 {
                return path;
            }
            let Some(parent) = node.retainer else { break };
            index = parent;
        }
        Vec::new()
    }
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
