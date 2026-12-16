//! `open-deveco-core` 公共抽象层。
//!
//! 仅定义跨模块共享的领域 DTO、错误类型与服务 Trait，不包含任何具体业务实现。

pub mod error;
pub mod model;
pub mod services;

pub use error::{CoreError, CoreResult};
pub use model::{
    BuildArtifact, BuildReport, BuildRequest, BuildTarget, CodeAction, CompletionItem,
    CompletionKind, DebugBackendKind, DebugScope, DebugSessionConfig, DebugSessionHandle,
    DebugSessionSnapshot, DebugSessionStatus, DebugStackFrame, DebugVariable, DeviceInfo,
    DeviceState, Diagnostic, DiagnosticSeverity, FaultLogSummary, FileEdit, FoldingRange,
    GitCommitEntry, HiLogEntry, HiLogLevel, HoverInfo, IdeEvent, InlayHint, LanguageId,
    LanguageToolchainReport, LaunchConfig, LocalHistoryEntry, LocationLink, LogRecordLevel,
    ModuleInfo, ModuleKind, NewProjectConfig, OhpmDepScope, OhpmModuleDeps, OhpmRegistryPackage,
    OhpmSearchResult, OutlineSymbol, ParameterInfo, PreviewNode, PreviewSnapshot, PreviewState,
    ProfileHotspot, ProfileReport, ProfileSampleKind, ProjectInfo, ProjectTemplateKind,
    ProjectTreeItem, RecentProjectRecord, ResourceEntry, SignatureHelp, SignatureInfo,
    SigningConfig, SourceBreakpoint, TextEdit, TextPosition, TextRange, ToolchainSettings,
    UiInspectorNode, WorkspaceEdit, WorkspaceSearchMatch, WorkspaceSymbol,
};
pub use services::{
    AppServices, BuildService, DapService, DeviceService, LanguageToolchainService, LogService,
    LspService, PreviewService, ProfilerService, ProjectService, TerminalService,
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn core_error_display_is_clear() {
        let err = CoreError::NotImplemented("previewer");
        assert_eq!(err.to_string(), "feature not implemented: previewer");
    }
}
