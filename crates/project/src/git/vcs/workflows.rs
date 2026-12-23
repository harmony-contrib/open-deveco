//! Host-only Git workflows share the existing serialized review/confirm protocol.
mod branches;
mod changes;
pub(super) use changes::format_patch;
mod commits;
mod management;
mod replay;
pub use replay::edit_rebase_sequence;

use super::*;
use open_deveco_core::plugin::vcs::{
    CommitSource, GitRef, PatchSource, Preview, Progress, Query, RefKind, Remote, ReplayAction,
    ReplayStep, ResetMode, Restore, Resume, SavedChange, Snapshot, Workflow, Worktree,
};

fn io(error: std::io::Error) -> CoreError {
    CoreError::ProcessFailed(error.to_string())
}

impl Repository<'_> {
    pub(super) fn resolve(&self, name: &str) -> CoreResult<String> {
        if name.is_empty()
            || name.len() > 512
            || name.starts_with('-')
            || name.contains([':', '@', '\\'])
            || name.chars().any(|c| c.is_control() || c.is_whitespace())
        {
            return Err(invalid("Enter a branch, tag or commit ID"));
        }
        let hash = self.git(&[
            "rev-parse",
            "--verify",
            "--end-of-options",
            &format!("{name}^{{commit}}"),
        ])?;
        Ok(hash.trim().into())
    }

    pub(super) fn allow_amend(&self, head: &str) -> CoreResult<bool> {
        // Git creates this marker for an interactive "edit" stop. Never
        // amend the previous commit while replaying a conflicting patch.
        let marker = self.git(&["rev-parse", "--git-path", "rebase-merge/amend"])?;
        let path = self.0.join(marker.trim_end());
        if !path.try_exists().map_err(io)? {
            return Ok(false);
        }
        let metadata = path.symlink_metadata().map_err(io)?;
        if !metadata.is_file() || metadata.len() > 66 {
            return Err(invalid("Invalid amend marker"));
        }
        Ok(std::fs::read_to_string(path).map_err(io)?.trim() == head)
    }

    pub(super) fn current_branch(&self) -> CoreResult<String> {
        let branch = self.git(&["branch", "--show-current"])?.trim().to_owned();
        if branch.is_empty() {
            return Err(invalid("Select a local branch first"));
        }
        self.verify_branch(&branch)?;
        Ok(branch)
    }

    pub(super) fn resolve_reference(&self, reference: &GitRef) -> CoreResult<String> {
        let namespace = match reference.kind {
            RefKind::Local => "heads",
            RefKind::Remote => "remotes",
            RefKind::Tag => "tags",
        };
        let full = format!("refs/{namespace}/{}", reference.name);
        self.git(&["check-ref-format", &full])?;
        self.resolve(&full)
    }

    pub(super) fn commit_parents(&self, id: &str) -> CoreResult<Vec<String>> {
        Ok(self
            .git(&["show", "-s", "--no-show-signature", "--format=%P", id, "--"])?
            .split_ascii_whitespace()
            .map(str::to_owned)
            .collect())
    }

    pub(super) fn progress(&self) -> CoreResult<Option<Progress>> {
        let markers = self.git(&[
            "rev-parse",
            "--git-path",
            "rebase-merge",
            "--git-path",
            "rebase-apply/rebasing",
            "--git-path",
            "CHERRY_PICK_HEAD",
            "--git-path",
            "REVERT_HEAD",
            "--git-path",
            "MERGE_HEAD",
        ])?;
        for (marker, state) in markers.lines().zip([
            Progress::Rebasing,
            Progress::Rebasing,
            Progress::CherryPicking,
            Progress::Reverting,
            Progress::Merging,
        ]) {
            if self.0.join(marker).try_exists().map_err(io)? {
                return Ok(Some(state));
            }
        }
        Ok(None)
    }

    pub(super) fn query(&self, query: &Query) -> CoreResult<Response> {
        Ok(Response::Snapshot(match query {
            Query::Console => Snapshot::Console(super::super::console::read(self.0)),
            Query::PushTarget { source } => self.push_target(source.as_deref())?,
            Query::Submodules => {
                Snapshot::Submodules(self.git(&["submodule", "status", "--recursive"])?)
            }
            Query::Details { id } => {
                let hash = self.resolve(id)?;
                let info = self.git(&[
                    "show",
                    "-s",
                    "--no-show-signature",
                    "--format=%P%x00%B",
                    &hash,
                    "--",
                ])?;
                let (parents, message) = info
                    .split_once('\0')
                    .ok_or_else(|| invalid("Malformed Git commit"))?;
                Snapshot::Details {
                    message: message.trim_end_matches('\n').to_owned(),
                    parents: parents
                        .split_ascii_whitespace()
                        .map(str::to_owned)
                        .collect(),
                    references: self.containing_refs(Some(&hash))?,
                }
            }
            Query::Progress => Snapshot::Progress(self.progress()?),
            Query::Remotes => Snapshot::Remotes(self.remotes()?),
            Query::Worktrees => Snapshot::Worktrees(self.worktrees()?),
            Query::Stashes => Snapshot::Changes(self.stashes()?),
            Query::Shelves => Snapshot::Changes(self.shelves()?),
            Query::SavedDiff { shelf, id } => {
                return Ok(Response::Diff {
                    patch: self.saved_diff(*shelf, id)?.1,
                });
            }
            Query::SavedFiles { shelf, id } => {
                return Ok(Response::CommitFiles {
                    files: self.saved_files(*shelf, id)?,
                });
            }
            Query::SavedFileDiff { shelf, id, path } => {
                return Ok(Response::Diff {
                    patch: self.saved_file_diff(*shelf, id, path)?,
                });
            }
            Query::Sources { only } => Snapshot::Sources(self.sources(only.as_deref())?),
            Query::Messages => Snapshot::Messages(if self.head()?.is_empty() {
                Vec::new()
            } else {
                self.git(&[
                    "log",
                    "-30",
                    "--no-show-signature",
                    "--format=%B",
                    "-z",
                    "--",
                ])?
                .split_terminator('\0')
                .map(|s| s.trim_end().into())
                .collect()
            }),
            Query::Replay { base } => Snapshot::Replay(self.replay(&self.resolve(base)?)?),
            Query::CompareBranches { from, to } => self.compare_branches_snapshot(from, to)?,
            Query::BrowseRevision { id } => {
                let hash = self.resolve(id)?;
                let raw = self.git(&["ls-tree", "-r", "--name-only", "-z", &hash, "--"])?;
                Snapshot::BrowseRevision {
                    id: hash,
                    files: raw
                        .split_terminator('\0')
                        .filter(|path| !path.is_empty())
                        .map(str::to_owned)
                        .collect(),
                }
            }
            Query::PushUpTo { id } => self.push_up_to_target(id)?,
            Query::Compare {
                path,
                reference: GitRef { kind, name },
            } => {
                let prefix = match kind {
                    RefKind::Tag => "tags",
                    RefKind::Local => "heads",
                    RefKind::Remote => "remotes",
                };
                let full = format!("refs/{prefix}/{name}");
                self.git(&["check-ref-format", &full])?;
                let id = self.resolve(&full)?;
                return Ok(Response::Diff {
                    patch: self.git(&[
                        "diff",
                        "--no-color",
                        "--no-textconv",
                        "--no-ext-diff",
                        &id,
                        "--",
                        path,
                    ])?,
                });
            }
        }))
    }

    pub(super) fn worktree_snapshot(&self) -> CoreResult<String> {
        // Fingerprint only changed entries. A clean, large repository can
        // have a multi-megabyte index even when the review is tiny.
        let index = self.git(&[
            "diff",
            "--cached",
            "--raw",
            "--no-abbrev",
            "--no-ext-diff",
            "--no-textconv",
            "-z",
            "--",
        ])?;
        let unmerged = self.git(&["ls-files", "--unmerged", "-z"])?;
        let edits = self.git(&[
            "diff",
            "--no-textconv",
            "--no-ext-diff",
            "--binary",
            "--full-index",
            "--",
        ])?;
        let files = self.git(&["status", "--porcelain=v1", "--untracked-files=all", "-z"])?;
        let hash = self.with_input(
            &["hash-object", "--stdin"],
            &format!("{index}\0{unmerged}\0{edits}\0{files}"),
        )?;
        Ok(hash.trim().into())
    }

    pub(super) fn run_history(&self, args: &[&str]) -> CoreResult<String> {
        let result = self.run(args)?;
        // Git returns a nonzero exit status when a sequencer pauses for conflicts.
        if result.success()
            || (result.exit_code == Some(1)
                && self
                    .status()?
                    .iter()
                    .any(|c| c.status == ChangeKind::Conflicted))
        {
            Ok(result.stdout)
        } else {
            Err(CoreError::ProcessFailed(result.err_summary()))
        }
    }

    pub(super) fn plan(
        &self,
        request: &Request,
        flow: &Workflow,
        head: &str,
        branch: String,
        revision: String,
        changes: Vec<VcsChange>,
    ) -> CoreResult<Preview> {
        let mut plan = Preview {
            provider: request.provider.clone(),
            generation: request.generation,
            operation: request.operation.clone(),
            detail: format!("{branch} · {head}"),
            revision,
            target_revision: None,
            patch: None,
        };
        let p = &mut plan;
        match flow {
            Workflow::Push(_)
            | Workflow::FetchAll
            | Workflow::DeleteRemoteBranch { .. }
            | Workflow::CreateBranchFrom { .. }
            | Workflow::RenameBranch { .. }
            | Workflow::ForceDeleteBranch { .. }
            | Workflow::CheckoutRebase { .. }
            | Workflow::MergeRef { .. }
            | Workflow::UpdateBranch { .. }
            | Workflow::FetchRemote { .. }
            | Workflow::UpdateSubmodules => self.review_branch(flow, p)?,
            Workflow::RewordCommit { .. }
            | Workflow::UndoCommit { .. }
            | Workflow::FixupCommit { .. }
            | Workflow::DropCommit { .. }
            | Workflow::PushUpTo { .. }
            | Workflow::ExportCommit { .. } => self.review_commit(flow, p, &changes)?,
            Workflow::Update { .. } => {
                let snapshot = self.worktree_snapshot()?;
                p.revision.push_str(&format!("\nautostash={snapshot}\n"));
                let target = self.review_remote(
                    &request.operation,
                    head,
                    !changes.is_empty(),
                    &mut p.revision,
                    &mut p.target_revision,
                )?;
                p.detail = format!("{target}\n--autostash");
                if !changes.is_empty() {
                    p.patch = Some(self.git(&[
                        "diff",
                        "--no-textconv",
                        "--no-ext-diff",
                        "HEAD",
                        "--",
                    ])?);
                }
            }
            Workflow::Revert { id }
            | Workflow::CherryPick { id }
            | Workflow::Rebase { base: id, .. }
            | Workflow::Reset { id, .. }
            | Workflow::Checkout { id } => {
                self.idle_checkout()?;
                let target = self.resolve(id)?;
                let allow_dirty = matches!(
                    flow,
                    Workflow::Reset {
                        mode: ResetMode::Soft | ResetMode::Mixed,
                        ..
                    }
                );
                if head.is_empty() || (!allow_dirty && !changes.is_empty()) {
                    return Err(invalid("Commit or stash local changes first"));
                }
                if !changes.is_empty() {
                    p.revision.push_str(&self.worktree_snapshot()?);
                }
                let mode = match flow {
                    Workflow::Reset { mode, .. } => format!("reset {mode:?}"),
                    Workflow::Revert { .. } => "revert".into(),
                    Workflow::CherryPick { .. } => "cherry-pick".into(),
                    Workflow::Checkout { .. } => "checkout --detach".into(),
                    Workflow::Rebase { steps, .. } => {
                        if self.git(&["branch", "--show-current"])?.trim().is_empty() {
                            return Err(invalid("Select a branch to rebase"));
                        }
                        if let Some(steps) = steps {
                            format!("rebase -i\n{}", self.replay_plan(&target, steps)?)
                        } else {
                            "rebase".into()
                        }
                    }
                    _ => unreachable!(),
                };
                let mut args = vec![
                    "diff",
                    "--no-ext-diff",
                    "--no-textconv",
                    "--stat",
                    head,
                    &target,
                    "--",
                ];
                if matches!(flow, Workflow::CherryPick { .. } | Workflow::Revert { .. }) {
                    args = vec![
                        "show",
                        "--no-show-signature",
                        "--no-ext-diff",
                        "--no-textconv",
                        "--format=%s",
                        "--stat",
                        &target,
                        "--",
                    ];
                }
                let mut stat = self.git(&args)?;
                if matches!(
                    flow,
                    Workflow::Reset {
                        mode: ResetMode::Mixed,
                        ..
                    }
                ) {
                    stat = self.git(&[
                        "diff",
                        "--cached",
                        "--no-ext-diff",
                        "--no-textconv",
                        "--stat",
                        &target,
                        "--",
                    ])?;
                }
                p.detail.push_str(&format!("\ngit {mode} · {id}\n{target}"));
                p.detail.push_str(&format!("\n{stat}"));
                p.patch = Some(stat);
                p.target_revision = Some(target);
            }
            Workflow::Resume { progress, action } => {
                if self.progress()? != Some(*progress)
                    || (*progress == Progress::Merging && *action == Resume::Skip)
                {
                    return Err(invalid("Git operation changed"));
                }
                if *action == Resume::Continue
                    && changes.iter().any(|c| c.status == ChangeKind::Conflicted)
                {
                    return Err(invalid("Resolve conflicts before continuing"));
                }
                p.revision.push_str(&self.worktree_snapshot()?);
                let marker = match progress {
                    Progress::Merging => "MERGE_HEAD",
                    Progress::Rebasing => "REBASE_HEAD",
                    Progress::CherryPicking => "CHERRY_PICK_HEAD",
                    Progress::Reverting => "REVERT_HEAD",
                };
                let paused = self.run(&["rev-parse", "--verify", "--quiet", marker])?;
                if !matches!(paused.exit_code, Some(0 | 1)) {
                    return Err(invalid("Cannot identify paused commit"));
                }
                p.detail
                    .push_str(&format!("\n{progress:?} · {action:?}\n{}", paused.stdout));
                p.patch = Some(self.git(&[
                    "diff",
                    "--no-textconv",
                    "--no-ext-diff",
                    "--full-index",
                    "HEAD",
                    "--",
                ])?);
            }
            Workflow::SetRemote { .. }
            | Workflow::RemoveRemote { .. }
            | Workflow::AddWorktree { .. }
            | Workflow::RemoveWorktree { .. }
            | Workflow::Tag { .. }
            | Workflow::DeleteTag { .. }
            | Workflow::PushTag { .. } => self.review_management(flow, p)?,
            Workflow::ResolveNonConflicting => self.review_non_conflicting(p)?,
            _ => self.review_changes(flow, p, &changes)?,
        }
        Ok(plan)
    }

    pub(super) fn execute_flow(
        &self,
        plan: &Preview,
        flow: &Workflow,
        head: &str,
    ) -> CoreResult<String> {
        let target = plan.target_revision.as_deref().unwrap_or_default();
        match flow {
            Workflow::Push(_)
            | Workflow::FetchAll
            | Workflow::DeleteRemoteBranch { .. }
            | Workflow::CreateBranchFrom { .. }
            | Workflow::RenameBranch { .. }
            | Workflow::ForceDeleteBranch { .. }
            | Workflow::CheckoutRebase { .. }
            | Workflow::MergeRef { .. }
            | Workflow::UpdateBranch { .. }
            | Workflow::FetchRemote { .. }
            | Workflow::UpdateSubmodules => self.apply_branch(flow, plan),
            Workflow::RewordCommit { .. }
            | Workflow::UndoCommit { .. }
            | Workflow::FixupCommit { .. }
            | Workflow::DropCommit { .. }
            | Workflow::PushUpTo { .. }
            | Workflow::ExportCommit { .. } => self.apply_commit(flow, plan),
            Workflow::Revert { .. } => self.run_history(&["revert", "--no-edit", target]),
            Workflow::Commit {
                message,
                only,
                options,
            } => self.git(&super::review::commit_args(
                message,
                only.as_deref(),
                options,
            )?),
            Workflow::Update { .. } => self.synchronize(plan, head),
            Workflow::CherryPick { .. } => self.run_history(&["cherry-pick", "--no-edit", target]),
            Workflow::Rebase { steps: None, .. } => {
                self.run_history(&["rebase", "--no-autostash", "--no-update-refs", target])
            }
            Workflow::Rebase {
                steps: Some(steps), ..
            } => self.interactive_rebase(target, steps),
            Workflow::Resume { progress, action } => {
                let command = match progress {
                    Progress::Merging => "merge",
                    Progress::Rebasing => "rebase",
                    Progress::CherryPicking => "cherry-pick",
                    Progress::Reverting => "revert",
                };
                let flag = match action {
                    Resume::Continue => "--continue",
                    Resume::Abort => "--abort",
                    Resume::Skip => "--skip",
                };
                let result = self.run(&["-c", "core.editor=true", command, flag])?;
                if result.success()
                    || (*action != Resume::Abort
                        && self
                            .status()?
                            .iter()
                            .any(|c| c.status == ChangeKind::Conflicted))
                {
                    Ok(result.stdout)
                } else {
                    Err(CoreError::ProcessFailed(result.err_summary()))
                }
            }
            Workflow::Reset { mode, .. } => self.git(&[
                "reset",
                match mode {
                    ResetMode::Hard => "--hard",
                    ResetMode::Mixed => "--mixed",
                    ResetMode::Soft => "--soft",
                },
                target,
                "--",
            ]),
            Workflow::Checkout { .. } => self.git(&[
                "checkout",
                "--detach",
                "--no-overwrite-ignore",
                "--no-recurse-submodules",
                target,
                "--",
            ]),
            Workflow::SetRemote { .. }
            | Workflow::RemoveRemote { .. }
            | Workflow::AddWorktree { .. }
            | Workflow::RemoveWorktree { .. }
            | Workflow::Tag { .. }
            | Workflow::DeleteTag { .. }
            | Workflow::PushTag { .. } => self.apply_management(flow, target),
            Workflow::ResolveNonConflicting => self.apply_non_conflicting(),
            _ => self.apply_changes(flow, plan),
        }
    }
}
