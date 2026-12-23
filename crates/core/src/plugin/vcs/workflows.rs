//! Native operations and snapshots. None are deserializable by VCS guests.
use super::{Commit, GitRef};
use crate::PullStrategy;
use crate::plugin::VcsChange;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LogSearch {
    pub text: String,
    pub regex: bool,
    pub match_case: bool,
    /// Search additions/removals with Git's pickaxe instead of commit messages.
    pub changes: bool,
    pub jump: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Progress {
    Merging,
    Rebasing,
    CherryPicking,
    Reverting,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Resume {
    Continue,
    Skip,
    Abort,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ResetMode {
    Soft,
    #[default]
    Mixed,
    Hard,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Remote {
    pub name: String,
    /// Redacted endpoints must be re-entered to edit them.
    pub url: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Worktree {
    pub path: String,
    pub branch: Option<String>,
    pub revision: String,
    pub removable: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SavedChange {
    pub id: String,
    pub title: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Restore {
    Apply,
    Pop,
    Drop,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PatchSource {
    File(String),
    Clipboard(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommitSource {
    pub path: String,
    pub text: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConsoleEntry {
    pub command: String,
    pub stdout: String,
    pub stderr: String,
    pub exit_code: Option<i32>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CommitOptions {
    pub amend: bool,
    pub author: String,
    pub sign_off: bool,
    pub no_verify: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PushTarget {
    pub source: String,
    pub remote: String,
    pub branch: String,
    pub set_upstream: bool,
    pub force_with_lease: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Query {
    Console,
    Details {
        id: String,
    },
    PushTarget {
        source: Option<String>,
    },
    Submodules,
    Progress,
    Remotes,
    Worktrees,
    Stashes,
    Shelves,
    SavedDiff {
        shelf: bool,
        id: String,
    },
    SavedFiles {
        shelf: bool,
        id: String,
    },
    SavedFileDiff {
        shelf: bool,
        id: String,
        path: String,
    },
    Compare {
        path: String,
        reference: GitRef,
    },
    CompareBranches {
        from: GitRef,
        to: GitRef,
    },
    BrowseRevision {
        id: String,
    },
    Messages,
    Sources {
        only: Option<String>,
    },
    Replay {
        base: String,
    },
    PushUpTo {
        id: String,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Snapshot {
    Console(Vec<ConsoleEntry>),
    Details {
        message: String,
        parents: Vec<String>,
        references: Vec<GitRef>,
    },
    PushTarget {
        target: PushTarget,
        remotes: Vec<Remote>,
        branches: Vec<String>,
    },
    Submodules(String),
    Progress(Option<Progress>),
    Remotes(Vec<Remote>),
    Worktrees(Vec<Worktree>),
    Changes(Vec<SavedChange>),
    Messages(Vec<String>),
    Sources(Vec<CommitSource>),
    Replay(Vec<Commit>),
    CompareBranches {
        from: GitRef,
        to: GitRef,
        commits: Vec<Commit>,
        files: Vec<VcsChange>,
    },
    BrowseRevision {
        id: String,
        files: Vec<String>,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReplayAction {
    Pick,
    Drop,
    Edit,
    Fixup,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReplayStep {
    pub id: String,
    pub action: ReplayAction,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Workflow {
    Commit {
        message: String,
        only: Option<String>,
        options: CommitOptions,
    },
    Push(PushTarget),
    FetchAll,
    CreateBranchFrom {
        id: String,
        name: String,
        checkout: bool,
    },
    RenameBranch {
        name: String,
        new_name: String,
    },
    ForceDeleteBranch {
        name: String,
    },
    CheckoutRebase {
        branch: String,
        onto: String,
    },
    MergeRef {
        source: String,
        target: String,
    },
    UpdateBranch {
        branch: String,
    },
    FetchRemote {
        remote: String,
    },
    DeleteRemoteBranch {
        remote: String,
        branch: String,
    },
    Revert {
        id: String,
    },
    RewordCommit {
        id: String,
        message: String,
    },
    UndoCommit {
        id: String,
    },
    FixupCommit {
        id: String,
        squash: bool,
    },
    DropCommit {
        id: String,
    },
    PushUpTo {
        id: String,
        remote: String,
        branch: String,
    },
    ExportCommit {
        id: String,
        file: String,
    },
    UpdateSubmodules,
    Update {
        strategy: PullStrategy,
    },
    SetRemote {
        previous: Option<String>,
        name: String,
        url: String,
        fetch: bool,
    },
    RemoveRemote {
        name: String,
    },
    CherryPick {
        id: String,
    },
    Rebase {
        base: String,
        steps: Option<Vec<ReplayStep>>,
    },
    Resume {
        progress: Progress,
        action: Resume,
    },
    Reset {
        id: String,
        mode: ResetMode,
    },
    Checkout {
        id: String,
    },
    Tag {
        name: String,
        id: String,
    },
    DeleteTag {
        name: String,
    },
    PushTag {
        name: String,
        remote: String,
    },
    AddWorktree {
        path: String,
        from: String,
        branch: Option<String>,
    },
    RemoveWorktree {
        path: String,
    },
    Stash {
        message: String,
        keep_index: bool,
    },
    /// Stash only the selected paths, leaving other worktree edits intact.
    StashFiles {
        paths: Vec<String>,
        message: String,
        keep_index: bool,
    },
    Restore {
        shelf: bool,
        id: String,
        action: Restore,
    },
    /// Apply, unshelve or drop only the selected files of a stash or shelf.
    RestoreSelected {
        shelf: bool,
        id: String,
        paths: Vec<String>,
        action: Restore,
    },
    /// Check out a stash (or apply a shelf) on top of a new branch.
    UnstashBranch {
        shelf: bool,
        id: String,
        branch: String,
    },
    ClearStashes,
    Shelve {
        paths: Vec<String>,
        message: String,
    },
    Export {
        paths: Vec<String>,
        file: String,
    },
    /// Add the selected relative paths or directories to the root .gitignore.
    Ignore {
        paths: Vec<String>,
    },
    /// Delete untracked worktree files after review.
    DeleteUntracked {
        paths: Vec<String>,
    },
    /// Roll back tracked unstaged edits or deletions for the selected paths.
    Discard {
        paths: Vec<String>,
    },
    /// Stage every conflicted file whose regions can all be merged simply.
    ResolveNonConflicting,
    Apply(PatchSource),
    /// Format exactly the checked sources, then request a fresh commit preview.
    Reformat {
        only: Option<String>,
        before: Vec<CommitSource>,
        after: Vec<CommitSource>,
    },
}
