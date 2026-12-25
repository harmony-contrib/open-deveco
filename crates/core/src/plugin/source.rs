//! Diagnostics for host-owned offline plugin source configuration.
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// One configuration entry that was ignored without disabling other entries.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct PluginSourceIssue {
    /// One-based position in the configured `[[sources]]` array.
    pub entry: usize,
    /// Declared source ID when it could be read.
    pub source: Option<String>,
    /// Actionable reason this entry was not loaded.
    pub message: String,
}

/// Host-owned offline plugin source state (`plugin-sources.toml`).
///
/// An empty or partially invalid configuration never hides installed plugins
/// or disables unrelated plugin management. Invalid entries are isolated per
/// source so valid entries keep working and the UI can point at the file.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct PluginSourceStatus {
    /// False for hosts without a live plugin service such as `NoPlugins`.
    pub available: bool,
    /// Configuration file path when the host was opened with one.
    pub config_path: Option<PathBuf>,
    /// True when a configuration file was present, including unreadable files.
    pub configured: bool,
    /// Number of valid source entries retained for signed updates and reloads.
    pub valid_sources: usize,
    /// File-level failure: unreadable file, syntax error or invalid document shape.
    pub file_error: Option<String>,
    /// Invalid entries ignored while valid sources remain available.
    pub issues: Vec<PluginSourceIssue>,
}

impl PluginSourceStatus {
    /// Whether the configuration file or any entry needs user action.
    pub fn has_errors(&self) -> bool {
        self.file_error.is_some() || !self.issues.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plugin::{NoPlugins, PluginService};

    #[test]
    fn no_plugins_is_unavailable_and_unconfigured() {
        let status = NoPlugins.source_status();
        assert!(!status.available);
        assert!(!status.configured);
        assert_eq!(status.valid_sources, 0);
        assert!(!status.has_errors());
    }

    #[test]
    fn source_status_round_trips_through_serde() {
        let status = PluginSourceStatus {
            available: true,
            config_path: Some(PathBuf::from("/tmp/config/plugin-sources.toml")),
            configured: true,
            valid_sources: 1,
            file_error: None,
            issues: vec![PluginSourceIssue {
                entry: 2,
                source: Some("example.tools".into()),
                message: "missing field `public_key`".into(),
            }],
        };
        assert!(status.has_errors());
        let encoded = serde_json::to_string(&status).unwrap();
        let decoded: PluginSourceStatus = serde_json::from_str(&encoded).unwrap();
        assert_eq!(decoded, status);
    }
}
