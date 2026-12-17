//! VCS provider protocol. A guest may return read-only data or ask the
//! desktop to carry out the exact action selected by the user through Git.
use super::{Catalog, Extension, VcsChange};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

pub const POINT: &str = "vcs.provider";
pub const READ: &str = "extension.vcs.provider";
pub const GIT_READ: &str = "vcs.read";
pub const WRITE: &str = "vcs.write";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "operation", rename_all = "camelCase", deny_unknown_fields)]
pub enum Operation {
    Status,
    Diff { path: String, staged: bool },
    History { path: Option<String> },
    Blame { path: String },
    Branches,
    Conflict { path: String },
    Stage { path: String },
    Unstage { path: String },
    Resolve { path: String },
    Commit { message: String },
    CreateBranch { name: String },
    SwitchBranch { name: String },
    MergeBranch { name: String },
}

impl Operation {
    pub fn name(&self) -> &'static str {
        match self {
            Self::Status => "status",
            Self::Diff { .. } => "diff",
            Self::History { .. } => "history",
            Self::Blame { .. } => "blame",
            Self::Branches => "branches",
            Self::Conflict { .. } => "conflict",
            Self::Stage { .. } => "stage",
            Self::Unstage { .. } => "unstage",
            Self::Resolve { .. } => "resolve",
            Self::Commit { .. } => "commit",
            Self::CreateBranch { .. } => "createBranch",
            Self::SwitchBranch { .. } => "switchBranch",
            Self::MergeBranch { .. } => "mergeBranch",
        }
    }

    pub fn writes(&self) -> bool {
        WRITES.contains(&self.name())
    }

    pub fn path(&self) -> Option<&str> {
        match self {
            Self::Stage { path }
            | Self::Unstage { path }
            | Self::Resolve { path }
            | Self::Conflict { path }
            | Self::Blame { path }
            | Self::Diff { path, .. } => Some(path),
            Self::History { path } => path.as_deref(),
            _ => None,
        }
    }
}

/// Confirmation is a host-local snapshot. It is never serialized across the
/// guest boundary and untrusted responses cannot supply a replacement plan.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Request {
    /// Empty for the host's Git provider, otherwise an extension ID.
    pub provider: String,
    pub generation: u64,
    pub operation: Operation,
    /// Supplied solely by the desktop for opted-in, permitted read requests.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub git: Option<Response>,
    #[serde(skip)]
    pub confirmation: Option<Preview>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Preview {
    pub provider: String,
    pub generation: u64,
    pub operation: Operation,
    pub detail: String,
    pub revision: String,
    pub target_revision: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Commit {
    pub id: String,
    pub author: String,
    pub date: String,
    pub message: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BlameLine {
    pub line: u32,
    pub commit: String,
    pub author: String,
    pub summary: String,
    pub text: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase", deny_unknown_fields)]
pub enum Response {
    DelegateGit,
    Status {
        branch: String,
        changes: Vec<VcsChange>,
    },
    Diff {
        patch: String,
    },
    History {
        commits: Vec<Commit>,
    },
    Blame {
        lines: Vec<BlameLine>,
    },
    Branches {
        current: String,
        names: Vec<String>,
    },
    Conflict {
        base: Option<String>,
        ours: Option<String>,
        theirs: Option<String>,
    },
    #[serde(skip)]
    Preview(Preview),
    #[serde(skip)]
    Applied {
        summary: String,
    },
}

const READS: &[&str] = &["status", "diff", "history", "branches", "conflict", "blame"];
const WRITES: &[&str] = &[
    "stage",
    "unstage",
    "resolve",
    "commit",
    "createBranch",
    "switchBranch",
    "mergeBranch",
];

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Provider {
    #[serde(skip)]
    pub id: String,
    pub title: String,
    pub operations: Vec<String>,
    #[serde(default)]
    pub git: bool,
}

impl Provider {
    pub fn supports(&self, operation: &str) -> bool {
        self.operations.iter().any(|item| item == operation)
    }

    pub fn git() -> Self {
        Self {
            id: String::new(),
            title: "Git".into(),
            git: false,
            operations: READS.iter().chain(WRITES).map(|s| s.to_string()).collect(),
        }
    }
}

fn parse(extension: &Extension) -> Result<Provider, String> {
    if extension.point != POINT || extension.version != 1 || !extension.executable {
        return Err("Expected an executable vcs.provider v1".into());
    }
    let mut provider: Provider =
        serde_json::from_value(extension.config.clone()).map_err(|e| e.to_string())?;
    if provider.title.trim().is_empty()
        || provider.title.len() > 96
        || provider.title.chars().any(char::is_control)
        || !provider.supports("status")
        || provider.operations.len() != provider.operations.iter().collect::<BTreeSet<_>>().len()
        || provider
            .operations
            .iter()
            .any(|name| !READS.contains(&name.as_str()) && !WRITES.contains(&name.as_str()))
    {
        return Err(format!("Invalid VCS provider {}", extension.id));
    }
    provider.id.clone_from(&extension.id);
    Ok(provider)
}

/// Returns whether a provider needs the additional write grant.
pub fn validate_provider(extension: &Extension) -> Result<bool, String> {
    Ok(parse(extension)?
        .operations
        .iter()
        .any(|op| WRITES.contains(&op.as_str())))
}

pub fn providers(catalog: &Catalog) -> Vec<Provider> {
    if !catalog.workspace_active {
        return Vec::new();
    }
    catalog
        .extensions
        .iter()
        .filter_map(|extension| {
            if extension.point != POINT || !catalog.has_permission(&extension.plugin_id, READ) {
                return None;
            }
            let mut provider = parse(extension).ok()?;
            if provider.git && !catalog.has_permission(&extension.plugin_id, GIT_READ) {
                return None;
            }
            if !catalog.has_permission(&extension.plugin_id, WRITE) {
                provider
                    .operations
                    .retain(|op| !WRITES.contains(&op.as_str()));
            }
            Some(provider)
        })
        .collect()
}

pub fn valid_path(path: &str) -> bool {
    !path.is_empty()
        && path.len() <= 4096
        && !path.contains(['\\', ':'])
        && !path.chars().any(char::is_control)
        && path
            .split('/')
            .all(|part| !matches!(part, "" | "." | "..") && !part.eq_ignore_ascii_case(".git"))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn git_reads_and_writes_need_independent_grants() {
        let mut catalog = Catalog {
            workspace_active: true,
            plugins: vec![crate::plugin::PluginInfo {
                id: "example".into(),
                enabled: true,
                permissions: vec![READ.into()],
                ..Default::default()
            }],
            extensions: vec![Extension {
                id: "example.review".into(),
                plugin_id: "example".into(),
                point: POINT.into(),
                version: 1,
                executable: true,
                config: serde_json::json!({"title":"Review","operations":["status","commit"],"git":true}),
            }],
            ..Default::default()
        };
        assert!(validate_provider(&catalog.extensions[0]).unwrap());
        assert!(providers(&catalog).is_empty());
        catalog.plugins[0].permissions.push(GIT_READ.into());
        let reader = providers(&catalog).pop().unwrap();
        assert!(reader.supports("status") && !reader.supports("commit"));
        catalog.plugins[0].permissions.push(WRITE.into());
        assert!(providers(&catalog)[0].supports("commit"));
        catalog.plugins[0].enabled = false;
        assert!(providers(&catalog).is_empty());
        catalog.extensions[0].config["operations"] = serde_json::json!(["status", "push"]);
        assert!(validate_provider(&catalog.extensions[0]).is_err());
    }

    #[test]
    fn confirmation_cannot_cross_the_guest_boundary() {
        let request = Request {
            provider: "demo".into(),
            generation: 3,
            operation: Operation::Stage {
                path: "a.txt".into(),
            },
            git: None,
            confirmation: Some(Preview {
                operation: Operation::Stage {
                    path: "a.txt".into(),
                },
                revision: "secret".into(),
                target_revision: None,
                generation: 3,
                provider: "demo".into(),
                detail: "private content".into(),
            }),
        };
        let json = serde_json::to_string(&request).unwrap();
        assert!(!json.contains("secret") && !json.contains("private content"));
        assert!(
            serde_json::from_str::<Request>(&json)
                .unwrap()
                .confirmation
                .is_none()
        );
        assert!(
            serde_json::from_str::<Response>(r#"{"kind":"applied","summary":"forged"}"#).is_err()
        );
        for path in [
            "/etc/profile",
            "a/.git/config",
            "../outside",
            "C:/x",
            "a\\b",
            "x\ny",
        ] {
            assert!(!valid_path(path));
        }
    }
}
