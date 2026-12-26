//! VCS provider protocol. A guest may return read-only data or ask the
//! desktop to carry out the exact action selected by the user through Git.
mod workflows;
pub use workflows::*;

use super::{Catalog, Extension, VcsChange};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

/// Local editor overlays are never sent to a provider.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GitEditorInfo {
    pub changes: Vec<GitLineChange>,
    pub annotations: Vec<BlameLine>,
}

/// Detects lines moved or copied while blaming a file.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AnnotateMovement {
    #[default]
    None,
    WithinFile,
    AcrossFiles,
}

/// Host-only choices for an editor or revision annotation request.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AnnotateOptions {
    pub ignore_whitespace: bool,
    pub movement: AnnotateMovement,
}

/// File content and annotations for one historical commit.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AnnotatedRevision {
    pub path: String,
    pub revision: String,
    pub content: String,
    pub lines: Vec<BlameLine>,
}

/// Zero-based lines in the current buffer. Deletions mark the gap at `start`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GitLineChange {
    pub start: u32,
    pub removed: u32,
    pub added: u32,
    /// Replaced or deleted HEAD lines, including their original line endings.
    pub original: std::sync::Arc<str>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HunkAction {
    Stage,
    Unstage,
    Discard,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GitHunk {
    pub header: String,
    /// Byte range within the exact rendered patch, including the @@ header.
    pub range: std::ops::Range<usize>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum RefKind {
    Local,
    Remote,
    Tag,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct GitRef {
    pub kind: RefKind,
    pub name: String,
}

fn valid_branch_ref_suffix(name: &str) -> bool {
    !name.is_empty()
        && name != "HEAD"
        && !name.starts_with('/')
        && !name.ends_with('/')
        && !name.contains("//")
        && !name.contains("..")
        && !name.chars().any(|c| c.is_control() || c.is_whitespace())
}

impl GitRef {
    /// Returns the full Git reference name (`refs/heads/...`, `refs/remotes/...`, `refs/tags/...`).
    pub fn canonical_name(&self) -> String {
        match self.kind {
            RefKind::Local => format!("refs/heads/{}", self.name),
            RefKind::Remote => format!("refs/remotes/{}", self.name),
            RefKind::Tag => format!("refs/tags/{}", self.name),
        }
    }

    /// Parses a full Git reference name into a typed `GitRef`.
    pub fn from_canonical_name(raw: &str) -> Option<Self> {
        if let Some(name) = raw.strip_prefix("refs/heads/").filter(|s| !s.is_empty()) {
            Some(Self {
                kind: RefKind::Local,
                name: name.to_owned(),
            })
        } else if let Some(name) = raw.strip_prefix("refs/remotes/").filter(|s| !s.is_empty()) {
            Some(Self {
                kind: RefKind::Remote,
                name: name.to_owned(),
            })
        } else if let Some(name) = raw.strip_prefix("refs/tags/").filter(|s| !s.is_empty()) {
            Some(Self {
                kind: RefKind::Tag,
                name: name.to_owned(),
            })
        } else {
            None
        }
    }

    /// Returns the canonical reference name when this ref is a local or remote branch.
    pub fn branch_canonical_name(&self) -> Option<String> {
        match self.kind {
            RefKind::Local | RefKind::Remote => Some(self.canonical_name()),
            RefKind::Tag => None,
        }
    }

    /// Parses and validates a canonical local or remote branch reference.
    pub fn branch_from_canonical_name(raw: &str) -> Option<Self> {
        let parsed = Self::from_canonical_name(raw)?;
        matches!(parsed.kind, RefKind::Local | RefKind::Remote)
            .then_some(parsed)
            .filter(|r| valid_branch_ref_suffix(&r.name))
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum AuthorFilter {
    #[default]
    All,
    /// Resolve the configured identity separately in every worktree.
    Me,
    Text(String),
}

/// Applied by Git before paging the native log.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LogFilter {
    pub author: AuthorFilter,
    pub days: Option<u16>,
    pub merges: Option<bool>,
    pub search: LogSearch,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GraphRow {
    pub timestamp: i64,
    pub parents: Vec<String>,
    pub refs: String,
    pub commit: Commit,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MergeDocument {
    pub current: String,
    pub incoming: String,
    pub base: Option<String>,
    pub ours: Option<String>,
    pub theirs: Option<String>,
    pub working: Option<String>,
    pub regions: Vec<ConflictRegion>,
    pub binary: Option<BinaryConflict>,
}

/// Host-only selection. A binary resolution must name an existing Git
/// stage or the deletion side, never guest-supplied bytes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MergeResult {
    Text(String),
    Yours,
    Theirs,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BinaryConflict {
    pub base: Option<BinaryVersion>,
    pub ours: Option<BinaryVersion>,
    pub theirs: Option<BinaryVersion>,
    pub working_id: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BinaryVersion {
    pub oid: String,
    pub mode: String,
    pub bytes: u64,
    /// Unix timestamp of the last commit touching this path, if available.
    pub timestamp: Option<i64>,
    pub image: Option<MergeImage>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MergeImage {
    pub width: u32,
    pub height: u32,
    pub format: String,
    pub bits: u16,
    pub preview_width: u32,
    pub preview_height: u32,
    pub rgba: Vec<u8>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ConflictEdits {
    /// Byte ranges in ours, ancestor and theirs respectively.
    pub words: [Vec<std::ops::Range<usize>>; 3],
    /// A proposed result only when both edit sets are compatible.
    pub simple: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConflictRegion {
    pub edits: ConflictEdits,
    pub range: std::ops::Range<usize>,
    pub ours: String,
    pub theirs: String,
    pub base: Option<String>,
}

pub const POINT: &str = "vcs.provider";
pub const READ: &str = "extension.vcs.provider";
pub const GIT_READ: &str = "vcs.read";
pub const WRITE: &str = "vcs.write";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "operation", rename_all = "camelCase", deny_unknown_fields)]
pub enum Operation {
    Status,
    Diff {
        path: String,
        staged: bool,
    },
    History {
        path: Option<String>,
    },
    Blame {
        path: String,
    },
    Branches,
    Conflict {
        path: String,
    },
    Stage {
        path: String,
    },
    Unstage {
        path: String,
    },
    /// Host checkbox selection, all from the same side of the index.
    /// The full status rows pin the original path of any rename as well.
    #[serde(skip)]
    StageGroup {
        changes: Vec<VcsChange>,
    },
    Resolve {
        path: String,
    },
    Commit {
        message: String,
    },
    CreateBranch {
        name: String,
    },
    SwitchBranch {
        name: String,
    },
    MergeBranch {
        name: String,
    },
    /// Explicit opt-in. Fast-forward when possible, otherwise prepare a
    /// reviewed merge without committing. The existing mergeBranch operation
    /// retains its fast-forward-only semantics.
    Merge {
        name: String,
    },
    // The following operations are host-only.
    #[serde(skip)]
    Inspect {
        path: String,
        staged: bool,
    },
    #[serde(skip)]
    Hunk {
        path: String,
        action: HunkAction,
        index: usize,
        snapshot: std::sync::Arc<str>,
    },
    #[serde(skip)]
    Discard {
        path: String,
    },
    #[serde(skip)]
    Amend {
        message: String,
    },
    #[serde(skip)]
    CommitFile {
        path: String,
        message: String,
    },
    #[serde(skip)]
    DeleteBranch {
        name: String,
    },
    #[serde(skip)]
    Graph,
    #[serde(skip)]
    References,
    #[serde(skip)]
    Track {
        name: String,
    },
    #[serde(skip)]
    GraphPage {
        skip: usize,
        path: Option<String>,
        branch: Option<GitRef>,
        filter: LogFilter,
    },
    #[serde(skip)]
    CommitFiles {
        id: String,
        from: Option<String>,
    },
    #[serde(skip)]
    CompareCommits {
        from: String,
        to: String,
        path: Option<String>,
    },
    #[serde(skip)]
    MergeEditor {
        path: String,
    },
    #[serde(skip)]
    SaveResolution {
        path: String,
        original: std::sync::Arc<MergeDocument>,
        result: MergeResult,
    },
    #[serde(skip)]
    MergeState,
    #[serde(skip)]
    AbortMerge,
    #[serde(skip)]
    CommitDiff {
        id: String,
        path: Option<String>,
    },
    #[serde(skip)]
    Compare {
        path: String,
        id: Option<String>,
    },
    /// Compare a revision with the current working tree. Host-only: the
    /// revision is resolved inside the selected repository.
    #[serde(skip)]
    CompareWorkingTree {
        reference: String,
    },
    /// Compare two branches/tags as revisions. A path narrows the diff to one
    /// file; without a path the whole branch comparison is returned.
    #[serde(skip)]
    CompareBranches {
        from: GitRef,
        to: GitRef,
        path: Option<String>,
    },
    #[serde(skip)]
    Fetch,
    #[serde(skip)]
    Pull,
    #[serde(skip)]
    Push,
    #[serde(skip)]
    Query(Query),
    #[serde(skip)]
    Workflow(Workflow),
}

impl Operation {
    pub fn name(&self) -> &'static str {
        match self {
            Self::Status => "status",
            Self::Inspect { .. } => "inspect",
            Self::Hunk { .. } => "hunk",
            Self::Discard { .. } => "discard",
            Self::Amend { .. } => "amend",
            Self::CommitFile { .. } => "commitFile",
            Self::DeleteBranch { .. } => "deleteBranch",
            Self::References => "references",
            Self::Track { .. } => "track",
            Self::Graph | Self::GraphPage { .. } => "graph",
            Self::CommitFiles { .. } => "commitFiles",
            Self::CompareCommits { .. } => "compareCommits",
            Self::Merge { .. } => "merge",
            Self::MergeEditor { .. } => "mergeEditor",
            Self::SaveResolution { .. } => "saveResolution",
            Self::MergeState => "mergeState",
            Self::AbortMerge => "abortMerge",
            Self::CommitDiff { .. } => "commitDiff",
            Self::Compare { .. } => "compare",
            Self::CompareWorkingTree { .. } => "compareWorkingTree",
            Self::CompareBranches { .. } => "compareBranches",
            Self::Fetch => "fetch",
            Self::Pull => "pull",
            Self::Push => "push",
            Self::Query(_) => "query",
            Self::Workflow(_) => "workflow",
            Self::Diff { .. } => "diff",
            Self::History { .. } => "history",
            Self::Blame { .. } => "blame",
            Self::Branches => "branches",
            Self::Conflict { .. } => "conflict",
            Self::Stage { .. } => "stage",
            Self::Unstage { .. } => "unstage",
            Self::StageGroup { .. } => "stageGroup",
            Self::Resolve { .. } => "resolve",
            Self::Commit { .. } => "commit",
            Self::CreateBranch { .. } => "createBranch",
            Self::SwitchBranch { .. } => "switchBranch",
            Self::MergeBranch { .. } => "mergeBranch",
        }
    }

    /// Operations eligible for a provider declaration. The selected provider
    /// must also have the operation enabled for the current grant generation.
    pub fn available_to_providers(&self) -> bool {
        READS.contains(&self.name()) || WRITES.contains(&self.name())
    }

    pub fn writes(&self) -> bool {
        WRITES.contains(&self.name()) || LOCAL_WRITES.contains(&self.name())
    }

    pub fn path(&self) -> Option<&str> {
        match self {
            Self::Query(Query::Compare { path, .. })
            | Self::Query(Query::SavedFileDiff { path, .. })
            | Self::Stage { path }
            | Self::Unstage { path }
            | Self::Hunk { path, .. }
            | Self::MergeEditor { path }
            | Self::SaveResolution { path, .. }
            | Self::Discard { path }
            | Self::Inspect { path, .. }
            | Self::Compare { path, .. }
            | Self::CompareBranches {
                path: Some(path), ..
            }
            | Self::CommitFile { path, .. }
            | Self::Resolve { path }
            | Self::Conflict { path }
            | Self::Blame { path }
            | Self::Diff { path, .. } => Some(path),
            Self::Workflow(Workflow::Commit { only: path, .. })
            | Self::History { path }
            | Self::GraphPage { path, .. }
            | Self::CompareCommits { path, .. }
            | Self::CommitDiff { path, .. } => path.as_deref(),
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
    pub patch: Option<String>,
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
    /// Author time in Unix seconds. Zero when unknown.
    #[serde(default)]
    pub timestamp: i64,
    /// Committer time in Unix seconds. Zero when unknown.
    #[serde(default)]
    pub commit_timestamp: i64,
    /// The revision in which this line existed before its last change.
    #[serde(default)]
    pub previous: Option<String>,
    /// Path of the file in `previous`, for renamed files.
    #[serde(default)]
    pub previous_path: Option<String>,
    /// Path of the file in the commit that last changed the line.
    #[serde(default)]
    pub filename: String,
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
    Patch {
        patch: std::sync::Arc<str>,
        hunks: Vec<GitHunk>,
    },
    #[serde(skip)]
    References {
        items: Vec<GitRef>,
    },
    #[serde(skip)]
    Graph {
        rows: Vec<GraphRow>,
        more: bool,
    },
    #[serde(skip)]
    CommitFiles {
        files: Vec<VcsChange>,
    },
    #[serde(skip)]
    MergeEditor(std::sync::Arc<MergeDocument>),
    #[serde(skip)]
    MergeState {
        active: bool,
    },
    #[serde(skip)]
    Snapshot(Snapshot),
    #[serde(skip)]
    Preview(Preview),
    #[serde(skip)]
    Applied {
        summary: String,
    },
}

const LOCAL_READS: &[&str] = &[
    "query",
    "references",
    "mergeEditor",
    "mergeState",
    "commitFiles",
    "compareCommits",
    "inspect",
    "graph",
    "commitDiff",
    "compare",
    "compareWorkingTree",
    "compareBranches",
];
const LOCAL_WRITES: &[&str] = &[
    "stageGroup",
    "workflow",
    "track",
    "abortMerge",
    "saveResolution",
    "hunk",
    "discard",
    "amend",
    "commitFile",
    "deleteBranch",
    "fetch",
    "pull",
    "push",
];
const READS: &[&str] = &["status", "diff", "history", "branches", "conflict", "blame"];
const WRITES: &[&str] = &[
    "stage",
    "unstage",
    "resolve",
    "commit",
    "createBranch",
    "switchBranch",
    "mergeBranch",
    "merge",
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
            operations: READS
                .iter()
                .chain(WRITES)
                .chain(LOCAL_READS)
                .chain(LOCAL_WRITES)
                .map(|s| s.to_string())
                .collect(),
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
                config: serde_json::json!({"title":"Review","operations":["status","commit","merge"],"git":true}),
            }],
            ..Default::default()
        };
        assert!(validate_provider(&catalog.extensions[0]).unwrap());
        assert!(providers(&catalog).is_empty());
        catalog.plugins[0].permissions.push(GIT_READ.into());
        let reader = providers(&catalog).pop().unwrap();
        assert!(reader.supports("status") && !reader.supports("commit"));
        assert!(!reader.supports("merge"));
        catalog.plugins[0].permissions.push(WRITE.into());
        assert!(providers(&catalog)[0].supports("commit"));
        assert!(providers(&catalog)[0].supports("merge"));
        catalog.extensions[0].config["operations"] = serde_json::json!(["status", "mergeBranch"]);
        let ff = &providers(&catalog)[0];
        assert!(ff.supports("mergeBranch") && !ff.supports("merge"));
        catalog.plugins[0].enabled = false;
        assert!(providers(&catalog).is_empty());
        catalog.extensions[0].config["operations"] = serde_json::json!(["status", "push"]);
        assert!(validate_provider(&catalog.extensions[0]).is_err());
    }

    #[test]
    fn native_git_commands_cannot_cross_provider_boundary() {
        for operation in [
            Operation::Push,
            Operation::AbortMerge,
            Operation::References,
        ] {
            assert!(Provider::git().supports(operation.name()));
            assert!(!operation.available_to_providers());
            assert!(serde_json::to_string(&operation).is_err());
            let data = serde_json::json!({"operation":operation.name()});
            assert!(serde_json::from_value::<Operation>(data).is_err());
        }
    }

    #[test]
    fn provider_merge_is_typed_and_does_not_accept_command_overrides() {
        let merge = Operation::Merge {
            name: "topic".into(),
        };
        assert!(merge.writes() && merge.available_to_providers());
        let mut wire = serde_json::to_value(&merge).unwrap();
        assert_eq!(
            wire,
            serde_json::json!({"operation":"merge","name":"topic"})
        );
        assert_eq!(
            serde_json::from_value::<Operation>(wire.clone()).unwrap(),
            merge
        );
        wire["args"] = serde_json::json!(["--commit"]);
        assert!(serde_json::from_value::<Operation>(wire).is_err());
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
                patch: None,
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

    #[test]
    fn canonical_branch_refs_distinguish_local_remote_and_tags() {
        let local_origin_main = GitRef {
            kind: RefKind::Local,
            name: "origin/main".into(),
        };
        let remote_origin_main = GitRef {
            kind: RefKind::Remote,
            name: "origin/main".into(),
        };
        let tag_v1 = GitRef {
            kind: RefKind::Tag,
            name: "v1.0".into(),
        };

        assert_eq!(local_origin_main.canonical_name(), "refs/heads/origin/main");
        assert_eq!(
            remote_origin_main.canonical_name(),
            "refs/remotes/origin/main"
        );
        assert_ne!(
            local_origin_main.branch_canonical_name(),
            remote_origin_main.branch_canonical_name()
        );
        assert_eq!(tag_v1.branch_canonical_name(), None);

        assert_eq!(
            GitRef::branch_from_canonical_name("refs/heads/origin/main"),
            Some(local_origin_main)
        );
        assert_eq!(
            GitRef::branch_from_canonical_name("refs/remotes/origin/main"),
            Some(remote_origin_main)
        );
        assert_eq!(GitRef::branch_from_canonical_name("refs/tags/v1.0"), None);
        assert_eq!(GitRef::from_canonical_name("refs/tags/v1.0"), Some(tag_v1));
        for invalid in [
            "",
            "main",
            "refs/heads/",
            "refs/remotes/",
            "refs/heads/HEAD",
            "refs/heads//bad",
            "refs/heads/a..b",
            "refs/heads/with space",
        ] {
            assert_eq!(GitRef::branch_from_canonical_name(invalid), None);
        }
    }
}
