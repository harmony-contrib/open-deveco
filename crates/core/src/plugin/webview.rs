//! Capability-gated sandboxed WebView contract for plugin visualizers.
//! Hosts that do not support embedded WebViews (headless, minimal targets) degrade gracefully.
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Strict default Content-Security-Policy blocking scripts, network, frames, and external loads.
pub const STRICT_CSP: &str = "default-src 'none'; script-src 'none'; style-src 'unsafe-inline'; img-src data:; connect-src 'none'; frame-src 'none'";

/// Security policy governing a plugin WebView session.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WebViewPolicy {
    pub csp: String,
    #[serde(default)]
    pub allow_scripts: bool,
    #[serde(default)]
    pub allow_forms: bool,
    #[serde(default)]
    pub allow_external_navigation: bool,
    #[serde(default)]
    pub allow_fs: bool,
    #[serde(default)]
    pub allow_network: bool,
}

impl WebViewPolicy {
    pub fn strict_sandbox() -> Self {
        Self {
            csp: STRICT_CSP.to_owned(),
            allow_scripts: false,
            allow_forms: false,
            allow_external_navigation: false,
            allow_fs: false,
            allow_network: false,
        }
    }

    pub fn validate(&self) -> Result<(), String> {
        if self.allow_fs || self.allow_network || self.allow_external_navigation {
            return Err(
                "plugin webview cannot enable direct filesystem, network, or external navigation"
                    .into(),
            );
        }
        if !self.csp.contains("default-src") {
            return Err("plugin webview policy must declare a default-src CSP directive".into());
        }
        Ok(())
    }
}

impl Default for WebViewPolicy {
    fn default() -> Self {
        Self::strict_sandbox()
    }
}

/// JSON message exchanged across the isolated `postMessage` bridge.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WebViewMessage {
    pub channel: String,
    pub payload: Value,
}

/// Metadata identifying a capability-gated plugin WebView instance.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WebViewSession {
    pub id: String,
    pub plugin_id: String,
    pub title: String,
    #[serde(default)]
    pub policy: WebViewPolicy,
}

/// Optional host trait for sandboxed plugin WebViews.
pub trait WebViewHost: Send + Sync {
    /// Whether this host supports embedded sandboxed WebViews.
    fn supported(&self) -> bool {
        false
    }

    /// Create an isolated WebView session after validating its CSP and sandbox policy.
    fn create_session(&self, session: WebViewSession, _html: &str) -> Result<(), String> {
        session.policy.validate()?;
        Err("feature not implemented: ui.webview".into())
    }

    /// Send a structured JSON message across the `postMessage` bridge.
    fn post_message(&self, _session_id: &str, _message: WebViewMessage) -> Result<(), String> {
        Err("feature not implemented: ui.webview".into())
    }

    /// Close and release an active WebView session.
    fn close_session(&self, _session_id: &str) -> Result<(), String> {
        Ok(())
    }

    /// Human-readable fallback notice shown in headless or unsupported hosts.
    fn fallback_notice(&self, session: &WebViewSession) -> String {
        format!(
            "Sandboxed WebView '{}' ({}) is unavailable on this host.",
            session.title, session.plugin_id
        )
    }
}

/// Default no-op WebView host used by headless tests and hosts without WebView support.
#[derive(Debug, Default, Clone, Copy)]
pub struct NoWebViewHost;

impl WebViewHost for NoWebViewHost {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enforces_strict_sandbox_policy_and_graceful_fallback() {
        let strict = WebViewPolicy::strict_sandbox();
        assert!(strict.validate().is_ok());

        let mut bad_fs = strict.clone();
        bad_fs.allow_fs = true;
        assert!(bad_fs.validate().is_err());

        let mut bad_csp = strict;
        bad_csp.csp = "img-src data:".into();
        assert!(bad_csp.validate().is_err());

        let host = NoWebViewHost;
        assert!(!host.supported());
        let session = WebViewSession {
            id: "s1".into(),
            plugin_id: "demo.chart".into(),
            title: "Chart".into(),
            policy: WebViewPolicy::default(),
        };
        assert_eq!(
            host.create_session(session.clone(), "<div/>"),
            Err("feature not implemented: ui.webview".into())
        );
        assert!(host.fallback_notice(&session).contains("Chart"));
    }
}
