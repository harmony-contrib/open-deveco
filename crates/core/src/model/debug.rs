use std::path::PathBuf;

use super::project::ToolchainSettings;

/// 调试适配器后端类型。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DebugBackendKind {
    #[default]
    ArktsDap,
    LldbDap,
    ArkCdp,
    /// 使用用户配置的本机 DAP 适配器。
    Plugin,
}

/// 源码断点（1-based 行号）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceBreakpoint {
    pub file: PathBuf,
    pub line: u32,
    pub condition: Option<String>,
    pub verified: bool,
}

/// 调试调用栈帧。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DebugStackFrame {
    pub id: i64,
    pub name: String,
    pub file: Option<PathBuf>,
    pub line: u32,
    pub column: u32,
}

/// 调试作用域条目。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DebugScope {
    pub name: String,
    pub variables_reference: i64,
    pub expensive: bool,
}

/// 调试变量值条目。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DebugVariable {
    pub name: String,
    pub value: String,
    pub var_type: Option<String>,
    pub variables_reference: i64,
}

/// 调试会话运行状态。
#[derive(Debug, Clone, PartialEq, Eq, Default)]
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
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct DebugSessionSnapshot {
    pub session_id: String,
    pub backend: DebugBackendKind,
    pub status: DebugSessionStatus,
    pub active_thread_id: Option<i64>,
    pub selected_frame_id: Option<i64>,
    pub frames: Vec<DebugStackFrame>,
    pub scopes: Vec<DebugScope>,
    pub variables: Vec<DebugVariable>,
    pub breakpoints: Vec<SourceBreakpoint>,
    pub console_lines: Vec<String>,
}

/// 调试会话启动配置。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DebugSessionConfig {
    pub device_id: String,
    pub bundle_name: String,
    pub ability_name: Option<String>,
    pub enable_native_lldb: bool,
    pub symbol_directories: Vec<String>,
    pub show_globals: bool,
    pub lldb_log_packets: bool,
    pub workspace_root: Option<PathBuf>,
    pub pid: Option<u32>,
    pub local_debug_port: Option<u16>,
    pub toolchain: Option<ToolchainSettings>,
    pub initial_breakpoints: Vec<SourceBreakpoint>,
}

/// 调试会话句柄。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DebugSessionHandle {
    pub session_id: String,
}
