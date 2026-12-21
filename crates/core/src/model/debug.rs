use serde::{Deserialize, Serialize};
use std::path::PathBuf;

use super::project::ToolchainSettings;

/// 调试适配器后端类型。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum DebugBackendKind {
    #[default]
    ArktsDap,
    LldbDap,
    ArkCdp,
    /// 使用用户配置的本机 DAP 适配器。
    Plugin,
}

/// 源码断点（1-based 行号）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourceBreakpoint {
    pub file: PathBuf,
    pub line: u32,
    pub condition: Option<String>,
    pub hit_condition: Option<String>,
    pub log_message: Option<String>,
    pub enabled: bool,
    pub verified: bool,
}

impl Default for SourceBreakpoint {
    fn default() -> Self {
        Self {
            file: PathBuf::new(),
            line: 1,
            condition: None,
            hit_condition: None,
            log_message: None,
            enabled: true,
            verified: false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum ExceptionBreakpoints {
    #[default]
    None,
    Uncaught,
    All,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DebugThread {
    pub id: i64,
    pub name: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum FrameOrigin {
    ArkTs,
    Async,
    Native,
    Adapter,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum WatchAccess {
    Read,
    Write,
    ReadWrite,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DataBreakpoint {
    pub name: String,
    pub data_id: String,
    pub access: WatchAccess,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StepTarget {
    pub id: i64,
    pub label: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum DebugCommand {
    StepTargets,
    StepInto(i64),
    Watch {
        parent: i64,
        name: String,
        access: WatchAccess,
    },
    RemoveWatch(String),
    ReadMemory {
        address: String,
        offset: i64,
        count: u32,
    },
    Disassemble {
        address: String,
        offset: i64,
        count: u32,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum DebugResponse {
    Done,
    StepTargets(Vec<StepTarget>),
    Memory {
        address: String,
        bytes: Vec<u8>,
        unreadable: u32,
    },
    Instructions(Vec<(String, String)>),
}

/// Frame identifiers and source lines belong to the current pause.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum DebugExecutionControl {
    RestartFrame(i64),
    SetExecutionPoint {
        file: PathBuf,
        line: u32,
    },
    RunToCursor {
        file: PathBuf,
        line: u32,
        force: bool,
    },
}

/// Capabilities of the active engine, scoped to this session. Older peers
/// that omit a new flag must not gain access to the corresponding request.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DebugCapabilities {
    pub restart_frame: bool,
    pub goto_targets: bool,
    pub supports_step_in_targets: bool,
    pub supports_data_breakpoints: bool,
    /// Filter identifiers, not translated labels. Unknown identifiers do not
    /// imply that the adapter implements the standard all/uncaught modes.
    pub supported_exception_filters: Vec<String>,
}

impl DebugCapabilities {
    /// None can always clear the local preference without contacting an
    /// adapter that does not expose exception breakpoints.
    pub fn supports_exceptions(&self, mode: ExceptionBreakpoints) -> bool {
        let has = |key: &str| self.supported_exception_filters.iter().any(|f| f == key);
        match mode {
            ExceptionBreakpoints::None => true,
            ExceptionBreakpoints::Uncaught => has("uncaught"),
            ExceptionBreakpoints::All => has("all") || (has("caught") && has("uncaught")),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct VariableDisplayOptions {
    pub hex: bool,
    pub types: bool,
    pub parameter_types: bool,
    pub module_name: bool,
    pub source_name: bool,
    pub mute: bool,
}

impl Default for VariableDisplayOptions {
    fn default() -> Self {
        Self {
            hex: false,
            types: true,
            parameter_types: true,
            module_name: false,
            source_name: true,
            mute: false,
        }
    }
}

/// Local native launch. Unsupported fields are listed for review and never passed through.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LaunchJsonImport {
    pub configuration: super::build::RunConfiguration,
    pub program: PathBuf,
    pub cwd: PathBuf,
    pub stop_on_entry: bool,
    pub ignored: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PreviewDebugTarget {
    pub port: u16,
    pub handle: DebugSessionHandle,
}

/// 调试调用栈帧。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DebugStackFrame {
    pub origin: FrameOrigin,
    pub instruction_pointer: Option<String>,
    pub module: Option<String>,
    pub can_restart: bool,
    pub id: i64,
    pub name: String,
    pub file: Option<PathBuf>,
    pub line: u32,
    pub column: u32,
}

/// 调试作用域条目。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DebugScope {
    pub name: String,
    pub variables_reference: i64,
    pub expensive: bool,
}

/// 调试变量值条目。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DebugVariable {
    pub memory_reference: Option<String>,
    pub name: String,
    pub value: String,
    pub var_type: Option<String>,
    pub variables_reference: i64,
}

/// 调试会话运行状态。
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum DebugSessionStatus {
    #[default]
    Starting,
    Running,
    Paused {
        thread_id: i64,
        reason: String,
    },
    Stopped,
    Error(String),
}

/// 调试会话实时快照（供 UI 调试控制台/栈/变量窗格读取）。
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct DebugSessionSnapshot {
    pub data_breakpoints: Vec<DataBreakpoint>,
    pub offline: bool,
    pub capabilities: DebugCapabilities,
    /// Mode applied by the active engine, independent of the saved preference.
    #[serde(default)]
    pub exception_mode: ExceptionBreakpoints,
    pub display: VariableDisplayOptions,
    pub session_id: String,
    pub backend: DebugBackendKind,
    /// In Dual mode this is the state of the other engine.
    pub peer_status: Option<DebugSessionStatus>,
    pub status: DebugSessionStatus,
    pub active_thread_id: Option<i64>,
    pub selected_frame_id: Option<i64>,
    pub frames: Vec<DebugStackFrame>,
    pub scopes: Vec<DebugScope>,
    pub variables: Vec<DebugVariable>,
    /// All roots and lazily loaded children, keyed by parent reference.
    pub children: std::collections::BTreeMap<i64, Vec<DebugVariable>>,
    pub threads: Vec<DebugThread>,
    pub watches: Vec<DebugVariable>,
    /// Changes on pause, resume, frame selection and variable assignment.
    pub revision: u64,
    pub breakpoints: Vec<SourceBreakpoint>,
    pub console_lines: Vec<String>,
}

/// 调试会话启动配置。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DebugSessionConfig {
    /// Open an offline LLDB core, without launching or attaching to a process.
    pub core_dump: Option<PathBuf>,
    /// Use the SDK Local Test previewer and its dedicated source maps.
    pub local_test: bool,
    pub device_id: String,
    pub bundle_name: String,
    pub ability_name: Option<String>,
    pub enable_native_lldb: bool,
    pub dual_mode: bool,
    pub native_symbol_dirs: Vec<PathBuf>,
    /// Device-side port for the managed server, distinct from the host port.
    pub lldb_remote_port: Option<u16>,
    pub skip_sdk_scripts: bool,
    pub symbol_directories: Vec<String>,
    pub show_globals: bool,
    pub lldb_log_packets: bool,
    pub workspace_root: Option<PathBuf>,
    pub pid: Option<u32>,
    pub local_debug_port: Option<u16>,
    pub toolchain: Option<ToolchainSettings>,
    pub product: Option<String>,
    pub exceptions: ExceptionBreakpoints,
    pub watches: Vec<String>,
    pub initial_breakpoints: Vec<SourceBreakpoint>,
}

/// 调试会话句柄。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DebugSessionHandle {
    pub session_id: String,
}
