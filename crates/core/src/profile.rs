//! Transport-neutral profiler data. All times are in milliseconds.
use crate::{CoreResult, ProfileSampleKind};

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ProfileTarget {
    pub device_id: String,
    pub bundle_name: String,
    pub pid: Option<u32>,
    pub kind: ProfileSampleKind,
}

/// Owned acquisition. Dropping a recorder must release any open resources.
pub trait ProfileRecorder: Send {
    fn finish(self: Box<Self>) -> CoreResult<String>;
    fn finish_bytes(self: Box<Self>) -> CoreResult<Vec<u8>> {
        self.finish().map(String::into_bytes)
    }
}

/// An arena keeps very deep call trees cheap to drop. Children are indices into
/// the same report's flame_nodes. Source coordinates are one-based.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct FlameNode {
    /// File-relative virtual address reported by the native sampler.
    pub virtual_address: Option<u64>,
    pub symbol: String,
    pub module_name: String,
    pub line: Option<u32>,
    pub column: Option<u32>,
    pub self_ms: f64,
    pub total_ms: f64,
    pub parent: Option<usize>,
    pub children: Vec<usize>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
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
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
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
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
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

#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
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

#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct FrameMetric {
    pub start_ms: f64,
    pub duration_ms: f64,
    pub name: String,
}

#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct LaunchStage {
    pub name: String,
    pub start_ms: f64,
    pub duration_ms: f64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ProfilePoint {
    pub time_ms: f64,
    /// MiB (PSS), KiB/s (combined device network traffic), or frame time in ms.
    pub value: f64,
}

/// Original recording bytes. Keep provenance across heap comparisons and exports.
#[derive(Clone, Debug, PartialEq)]
pub struct ProfileArtifact {
    pub extension: &'static str,
    pub data: std::sync::Arc<[u8]>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct MonitorSample {
    pub time_ms: f64,
    pub cpu_percent: Option<f64>,
    pub pss_mib: Option<f64>,
    pub ark_mib: Option<f64>,
    pub native_mib: Option<f64>,
    pub fps: Option<f64>,
    pub device_mw: Option<f64>,
    /// Received + sent bytes for this target only, averaged over the sample interval.
    pub network_kib_s: Option<f64>,
}

#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct TraceSpan {
    pub pid: Option<u32>,
    pub tid: u32,
    pub thread: String,
    pub depth: u32,
    pub name: String,
    pub start_ms: f64,
    pub duration_ms: f64,
    pub render_service: bool,
    /// Peer in the same explicit VSync cycle, never inferred from proximity.
    pub vsync: Option<u64>,
}

#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct AllocationSite {
    pub stack: Vec<String>,
    pub bytes: u64,
    pub count: u64,
}

/// Lanes previewed by a Profiler scenario template card.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ProfileScenarioLane {
    pub key: &'static str,
    pub unit: &'static str,
}

/// Preset parameter shown in the scenario template gallery.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ProfileScenarioParameter {
    pub key: &'static str,
    pub value: &'static str,
}

/// Full-canvas Profiler landing template. Titles and descriptions are
/// localization keys; technical sampling values remain stable tokens.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ProfileScenarioTemplate {
    pub kind: ProfileSampleKind,
    pub id: &'static str,
    pub title_key: &'static str,
    pub description_key: &'static str,
    pub lanes: &'static [ProfileScenarioLane],
    pub parameters: &'static [ProfileScenarioParameter],
    pub requires_process: bool,
}

const LANE_TIME_MS: ProfileScenarioLane = ProfileScenarioLane {
    key: "panels.profiler_lane_time",
    unit: "ms",
};
const LANE_THREAD: ProfileScenarioLane = ProfileScenarioLane {
    key: "panels.profiler_lane_thread",
    unit: "",
};
const LANE_FRAME: ProfileScenarioLane = ProfileScenarioLane {
    key: "panels.profiler_lane_frame",
    unit: "ms",
};
const LANE_STAGE: ProfileScenarioLane = ProfileScenarioLane {
    key: "panels.profiler_lane_stage",
    unit: "ms",
};
const LANE_CPU: ProfileScenarioLane = ProfileScenarioLane {
    key: "profile_view.cpu",
    unit: "%",
};
const LANE_MEMORY: ProfileScenarioLane = ProfileScenarioLane {
    key: "panels.profiler_memory",
    unit: "MiB",
};
const LANE_ARK: ProfileScenarioLane = ProfileScenarioLane {
    key: "profile_view.ark",
    unit: "MiB",
};
const LANE_NATIVE: ProfileScenarioLane = ProfileScenarioLane {
    key: "profile_view.native",
    unit: "MiB",
};
const LANE_FPS: ProfileScenarioLane = ProfileScenarioLane {
    key: "profile_view.fps",
    unit: "FPS",
};
const LANE_POWER: ProfileScenarioLane = ProfileScenarioLane {
    key: "profile_view.discharge",
    unit: "mW",
};
const LANE_NETWORK: ProfileScenarioLane = ProfileScenarioLane {
    key: "panels.profiler_network",
    unit: "KiB/s",
};
const LANE_GPU: ProfileScenarioLane = ProfileScenarioLane {
    key: "profile_view.gpu",
    unit: "mW",
};
const LANE_ALLOC: ProfileScenarioLane = ProfileScenarioLane {
    key: "profile_view.lane_allocation",
    unit: "B",
};
const LANE_HEAP_CLASS: ProfileScenarioLane = ProfileScenarioLane {
    key: "profile_view.lane_heap_class",
    unit: "B",
};
const LANE_REQUEST: ProfileScenarioLane = ProfileScenarioLane {
    key: "profile_view.lane_request",
    unit: "ms",
};

const PARAM_PROCESS: ProfileScenarioParameter = ProfileScenarioParameter {
    key: "profile_template.process",
    value: "pid",
};
const PARAM_SAMPLING: ProfileScenarioParameter = ProfileScenarioParameter {
    key: "profile_template.sampling",
    value: "100 Hz",
};
const PARAM_DURATION: ProfileScenarioParameter = ProfileScenarioParameter {
    key: "profile_template.duration",
    value: "10 s",
};
const PARAM_INTERVAL: ProfileScenarioParameter = ProfileScenarioParameter {
    key: "profile_template.interval",
    value: "1 s",
};
const PARAM_BUDGET: ProfileScenarioParameter = ProfileScenarioParameter {
    key: "profile_template.budget",
    value: "60 / 120 Hz",
};
const PARAM_SECONDARY: ProfileScenarioParameter = ProfileScenarioParameter {
    key: "profile_template.secondary",
    value: "Trace + CPU",
};
const PARAM_SNAPSHOT: ProfileScenarioParameter = ProfileScenarioParameter {
    key: "profile_template.snapshot",
    value: "1–10",
};

/// Scenario templates exposed by the Profiler home gallery. Order matches the
/// tool window's scene list and keeps every sample kind reachable.
pub const PROFILE_SCENARIO_TEMPLATES: &[ProfileScenarioTemplate] = &[
    ProfileScenarioTemplate {
        kind: ProfileSampleKind::Frame,
        id: "one-shot-frame",
        title_key: "panels.profiler_frame",
        description_key: "panels.profiler_frame_help",
        lanes: &[LANE_FRAME, LANE_CPU, LANE_FPS],
        parameters: &[PARAM_PROCESS, PARAM_BUDGET, PARAM_DURATION],
        requires_process: true,
    },
    ProfileScenarioTemplate {
        kind: ProfileSampleKind::Launch,
        id: "cold-start",
        title_key: "panels.profiler_launch",
        description_key: "panels.profiler_launch_help",
        lanes: &[LANE_STAGE, LANE_FRAME],
        parameters: &[PARAM_PROCESS, PARAM_BUDGET],
        requires_process: false,
    },
    ProfileScenarioTemplate {
        kind: ProfileSampleKind::Heap,
        id: "snapshot-diff",
        title_key: "profile_view.snapshot",
        description_key: "panels.profiler_heap_help",
        lanes: &[LANE_HEAP_CLASS, LANE_ARK],
        parameters: &[PARAM_PROCESS, PARAM_SNAPSHOT],
        requires_process: true,
    },
    ProfileScenarioTemplate {
        kind: ProfileSampleKind::Memory,
        id: "memory-trend",
        title_key: "panels.profiler_memory",
        description_key: "panels.profiler_memory_help",
        lanes: &[LANE_MEMORY],
        parameters: &[PARAM_PROCESS, PARAM_INTERVAL],
        requires_process: true,
    },
    ProfileScenarioTemplate {
        kind: ProfileSampleKind::Allocation,
        id: "arkts-allocation",
        title_key: "profile_view.allocation",
        description_key: "profile_view.allocation_help",
        lanes: &[LANE_ALLOC, LANE_ARK],
        parameters: &[PARAM_PROCESS, PARAM_SAMPLING],
        requires_process: true,
    },
    ProfileScenarioTemplate {
        kind: ProfileSampleKind::NativeAllocation,
        id: "native-allocation",
        title_key: "profile_view.native_allocation",
        description_key: "profile_view.native_hint",
        lanes: &[LANE_ALLOC, LANE_NATIVE],
        parameters: &[PARAM_PROCESS, PARAM_DURATION],
        requires_process: true,
    },
    ProfileScenarioTemplate {
        kind: ProfileSampleKind::Energy,
        id: "energy-timeline",
        title_key: "energy_view.title",
        description_key: "energy_view.help",
        lanes: &[LANE_POWER, LANE_GPU, LANE_CPU],
        parameters: &[PARAM_PROCESS, PARAM_INTERVAL],
        requires_process: true,
    },
    ProfileScenarioTemplate {
        kind: ProfileSampleKind::Network,
        id: "network-request",
        title_key: "panels.profiler_network",
        description_key: "profile_view.network_help",
        lanes: &[LANE_NETWORK, LANE_REQUEST],
        parameters: &[PARAM_PROCESS, PARAM_INTERVAL],
        requires_process: true,
    },
    ProfileScenarioTemplate {
        kind: ProfileSampleKind::Trace,
        id: "hitrace",
        title_key: "panels.profiler_trace",
        description_key: "panels.profiler_trace_help",
        lanes: &[LANE_THREAD, LANE_TIME_MS],
        parameters: &[PARAM_PROCESS, PARAM_DURATION],
        requires_process: true,
    },
    ProfileScenarioTemplate {
        kind: ProfileSampleKind::TraceCpu,
        id: "trace-cpu",
        title_key: "profile_view.joint",
        description_key: "profile_view.joint_help",
        lanes: &[LANE_THREAD, LANE_CPU, LANE_FRAME],
        parameters: &[PARAM_PROCESS, PARAM_SECONDARY],
        requires_process: true,
    },
    ProfileScenarioTemplate {
        kind: ProfileSampleKind::Cpu,
        id: "arkts-cpu",
        title_key: "panels.profiler_cpu",
        description_key: "panels.profiler_cpu_help",
        lanes: &[LANE_CPU, LANE_FRAME],
        parameters: &[PARAM_PROCESS, PARAM_SAMPLING],
        requires_process: true,
    },
    ProfileScenarioTemplate {
        kind: ProfileSampleKind::NativeCpu,
        id: "native-cpu",
        title_key: "panels.profiler_native",
        description_key: "panels.profiler_native_help",
        lanes: &[LANE_THREAD, LANE_CPU],
        parameters: &[PARAM_PROCESS, PARAM_SAMPLING],
        requires_process: true,
    },
    ProfileScenarioTemplate {
        kind: ProfileSampleKind::NativeDwarf,
        id: "native-dwarf",
        title_key: "profile_view.dwarf",
        description_key: "profile_view.dwarf_help",
        lanes: &[LANE_THREAD, LANE_CPU],
        parameters: &[PARAM_PROCESS, PARAM_SAMPLING],
        requires_process: true,
    },
];

pub fn profile_scenario(kind: ProfileSampleKind) -> Option<&'static ProfileScenarioTemplate> {
    PROFILE_SCENARIO_TEMPLATES
        .iter()
        .find(|template| template.kind == kind)
}

#[cfg(test)]
mod scenario_tests {
    use super::*;

    #[test]
    fn every_scenario_template_has_lanes_and_parameters_and_unique_ids() {
        let mut ids = std::collections::HashSet::new();
        for template in PROFILE_SCENARIO_TEMPLATES {
            assert!(ids.insert(template.id), "duplicate {}", template.id);
            assert!(!template.lanes.is_empty(), "{}", template.id);
            assert!(!template.parameters.is_empty(), "{}", template.id);
            assert!(profile_scenario(template.kind).is_some());
        }
        assert_eq!(
            profile_scenario(ProfileSampleKind::Realtime),
            None,
            "Realtime Monitor is a shared session, not a template card"
        );
    }
}
