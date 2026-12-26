//! Explicit host-side permission gate for sensitive Zed extension imports.

use std::sync::Arc;

/// Sensitive capability categories gated at the host boundary.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ZedCapabilityKind {
    /// Outbound HTTP/HTTPS calls (`zed:extension/http-client`).
    HttpRequest,
    /// GitHub release queries (`zed:extension/github`).
    GithubApi,
    /// Archive or file download (`download-file`).
    DownloadFile,
    /// NPM package installation (`zed:extension/nodejs::npm-install-package`).
    NpmInstallPackage,
    /// External process spawn (`zed:extension/process::run-command`).
    RunCommand,
}

impl ZedCapabilityKind {
    /// Stable diagnostic identifier for audit logs and denial errors.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::HttpRequest => "http-client",
            Self::GithubApi => "github",
            Self::DownloadFile => "download-file",
            Self::NpmInstallPackage => "npm-install-package",
            Self::RunCommand => "process.run-command",
        }
    }
}

/// Structured prompt context passed to the host approval callback.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ZedCapabilityRequest {
    pub extension_id: String,
    pub kind: ZedCapabilityKind,
    pub target: String,
    pub detail: String,
}

/// Host consent callback deciding whether a Zed extension may perform a
/// sensitive operation. Returning `false` rejects the call cleanly.
pub type ZedApprovalCallback = Arc<dyn Fn(&ZedCapabilityRequest) -> bool + Send + Sync>;

/// Verify capability authorization before running a sensitive host operation.
/// Unconfigured callbacks fail closed (deny) so untrusted Wasm never downloads
/// binaries, queries remote APIs, installs packages, or runs host commands.
pub(crate) fn authorize(
    callback: Option<&ZedApprovalCallback>,
    request: ZedCapabilityRequest,
) -> Result<(), String> {
    let Some(cb) = callback else {
        return Err(format!(
            "Zed capability '{}' denied for '{}': no host approval policy configured (target: {})",
            request.kind.as_str(),
            request.extension_id,
            request.target
        ));
    };
    if cb(&request) {
        Ok(())
    } else {
        Err(format!(
            "Zed capability '{}' rejected by host for '{}' (target: {})",
            request.kind.as_str(),
            request.extension_id,
            request.target
        ))
    }
}
