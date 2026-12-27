//! Multi-version Zed (`zed:extension`) Wasmtime Component runtime and WASI 0.2 sandbox.
//!
//! Supported WIT interface specifications under `src/zed_runtime/wit/` are
//! reproduced under the Apache-2.0 License from Zed (`zed_extension_api`),
//! while the host implementation and security boundaries belong to Open-DevEco
//! under GPL-3.0.

pub(crate) mod capabilities;
pub(crate) mod host;
pub(crate) mod http;
mod instance;
pub(crate) mod sandbox;
mod types;
mod wit_bindings;

pub use capabilities::{ZedApprovalCallback, ZedCapabilityKind, ZedCapabilityRequest};
pub use host::{ZedHostCallbacks, ZedLsStatusListener, ZedNodeHandler, ZedSettingsResolver};
pub use http::{
    ZedHttpHandler, ZedHttpMethod, ZedHttpRequest, ZedHttpResponseData, ZedHttpResponseStreamData,
    ZedRedirectPolicy,
};
pub use instance::{ZedExtensionInstance, parse_zed_api_version};
pub use sandbox::{remove_workdir, workdir_path};
pub use types::{
    ZedApiVersion, ZedArchitecture, ZedBuildTaskDefinition, ZedCallBudget, ZedCallKind,
    ZedCapturedOutput, ZedCodeLabel, ZedCodeLabelSpan, ZedCommand, ZedCompletion,
    ZedCompletionKind, ZedCompletionLabelDetails, ZedContextServerConfig, ZedDebugAdapterBinary,
    ZedDebugConfig, ZedDebugRequest, ZedDebugScenario, ZedDebugStartRequest,
    ZedDebugTaskDefinition, ZedDownloadedFileType, ZedExtensionStatus, ZedInsertTextFormat,
    ZedIpAddress, ZedLsInstallationStatus, ZedOs, ZedProcessOutput, ZedProjectSnapshot, ZedRange,
    ZedSettingsLocation, ZedSlashCommand, ZedSlashCommandCompletion, ZedSlashCommandOutput,
    ZedSlashCommandSection, ZedStartDebuggingArguments, ZedSymbol, ZedSymbolKind, ZedTaskTemplate,
    ZedTcpArguments, ZedTcpArgumentsTemplate, ZedWorktreeSnapshot,
};

use std::{path::Path, sync::Arc};

use crate::runtime::Runtime;

/// Standalone or shared Zed extension compiler producing lazily initialized
/// [`ZedExtensionInstance`] handles bound to per-extension sandboxes.
pub struct ZedRuntime {
    runtime: Runtime,
}

impl ZedRuntime {
    /// Create an isolated `ZedRuntime` with its own configured Wasmtime engine
    /// and shared epoch ticker thread.
    pub fn new() -> Result<Self, String> {
        Ok(Self {
            runtime: Runtime::new()?,
        })
    }

    /// Compile a Zed `.wasm` component anchored to `<plugin_dir>/zed-work/<ext-id>/`.
    pub fn compile(
        &self,
        plugin_dir: &Path,
        extension_id: &str,
        wasm_bytes: &[u8],
        callbacks: ZedHostCallbacks,
    ) -> Result<Arc<ZedExtensionInstance>, String> {
        self.runtime
            .compile_zed(plugin_dir, extension_id, wasm_bytes, callbacks)
    }
}
