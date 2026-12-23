//! Commit-level history actions. Every rewrite pins the selected commit and
//! the current branch in the review before touching Git history.
use super::*;
use sha2::{Digest, Sha256};

fn validate_message(message: &str) -> CoreResult<()> {
    if message.trim().is_empty()
        || message.len() > 8192
        || message
            .chars()
            .any(|c| c.is_control() && !matches!(c, '\n' | '\t'))
    {
        return Err(invalid("Invalid commit message"));
    }
    Ok(())
}

impl Repository<'_> {
    fn history_stat(&self, id: &str) -> CoreResult<String> {
        self.git(&[
            "show",
            "--no-show-signature",
            "--format=",
            "--stat",
            id,
            "--",
        ])
    }

    fn ancestor(&self, ancestor: &str, descendant: &str) -> CoreResult<bool> {
        let check = self.run(&["merge-base", "--is-ancestor", ancestor, descendant])?;
        match check.exit_code {
            Some(0) => Ok(true),
            Some(1) => Ok(false),
            _ => Err(CoreError::ProcessFailed(check.err_summary())),
        }
    }

    pub(super) fn review_commit(
        &self,
        flow: &Workflow,
        p: &mut Preview,
        changes: &[VcsChange],
    ) -> CoreResult<()> {
        match flow {
            Workflow::RewordCommit { id, message } => {
                self.idle_checkout()?;
                validate_message(message)?;
                let branch = self.current_branch()?;
                let head = self.head()?;
                if head.is_empty() {
                    return Err(invalid("Select a commit in the current branch"));
                }
                let target = self.resolve(id)?;
                if !self.ancestor(&target, &head)? {
                    return Err(invalid("Select a commit in the current branch"));
                }
                let parents = self.commit_parents(&target)?;
                if parents.len() > 1 {
                    return Err(invalid("Cannot reword merge commits"));
                }
                if !changes.is_empty() {
                    return Err(invalid("Commit or stash local changes first"));
                }
                let tree = self.git(&["rev-parse", &format!("{target}^{{tree}}")])?;
                p.detail.push_str(&format!(
                    "{branch} · {head}\ngit reword {target}\n{message}"
                ));
                p.revision.push_str(&format!(
                    "\n{head}\n{branch}\n{target}\n{}\n{tree}",
                    parents.join(" ")
                ));
                p.target_revision = Some(target.clone());
                p.patch = Some(self.history_stat(&target)?);
            }
            Workflow::UndoCommit { id } => {
                self.idle_checkout()?;
                let branch = self.current_branch()?;
                let head = self.head()?;
                let target = self.resolve(id)?;
                if target != head {
                    return Err(invalid(
                        "The selected commit is not the last in the current branch",
                    ));
                }
                let parents = self.commit_parents(&target)?;
                let parent = parents
                    .first()
                    .ok_or_else(|| invalid("Cannot undo the initial commit"))?;
                p.detail.push_str(&format!(
                    "{branch} · {head}\ngit reset --soft HEAD~1\n{target} → {parent}"
                ));
                p.revision
                    .push_str(&format!("\n{head}\n{branch}\n{target}\n{parent}"));
                p.revision.push_str(&self.worktree_snapshot()?);
                p.target_revision = Some(parent.clone());
                p.patch = Some(self.history_stat(&target)?);
            }
            Workflow::FixupCommit { id, squash } => {
                self.idle_checkout()?;
                if changes.iter().any(|c| c.status == ChangeKind::Conflicted) {
                    return Err(invalid("Resolve conflicts first"));
                }
                let branch = self.current_branch()?;
                let head = self.head()?;
                let target = self.resolve(id)?;
                if head.is_empty() || !self.ancestor(&target, &head)? {
                    return Err(invalid("Select a commit in the current branch"));
                }
                if self.commit_parents(&target)?.len() > 1 {
                    return Err(invalid("Cannot fix up a merge commit"));
                }
                if !changes.iter().any(|c| c.staged) {
                    return Err(invalid("Stage changes before creating a fixup commit"));
                }
                let subject = self
                    .git(&[
                        "show",
                        "-s",
                        "--no-show-signature",
                        "--format=%s",
                        &target,
                        "--",
                    ])?
                    .trim_end_matches(['\r', '\n'])
                    .to_owned();
                if subject.is_empty() || subject.chars().any(char::is_control) {
                    return Err(invalid("Invalid commit subject"));
                }
                let verb = if *squash { "squash" } else { "fixup" };
                let message = format!("{verb}! {subject}");
                p.detail.push_str(&format!(
                    "{branch} · {head}\ngit commit --{verb}={target}\n{message}\ngit rebase -i --autosquash"
                ));
                p.revision
                    .push_str(&format!("\n{head}\n{branch}\n{target}\n{verb}"));
                p.revision.push_str(&self.worktree_snapshot()?);
                p.target_revision = Some(target);
                p.patch = Some(self.patch(None, true)?);
            }
            Workflow::DropCommit { id } => {
                self.idle_checkout()?;
                if changes.iter().any(|c| c.status != ChangeKind::Untracked) {
                    return Err(invalid("Commit or stash local changes first"));
                }
                let branch = self.current_branch()?;
                let head = self.head()?;
                let target = self.resolve(id)?;
                if head.is_empty() || !self.ancestor(&target, &head)? {
                    return Err(invalid("Select a commit in the current branch"));
                }
                let parents = self.commit_parents(&target)?;
                if parents.len() != 1 {
                    return Err(invalid("Cannot drop merge or initial commits"));
                }
                let parent = &parents[0];
                p.detail.push_str(&format!(
                    "{branch} · {head}\ngit rebase --onto {parent} {target} {branch}\ndrop {target}"
                ));
                p.revision
                    .push_str(&format!("\n{head}\n{branch}\n{target}\n{parent}"));
                p.revision.push_str(&self.worktree_snapshot()?);
                p.target_revision = Some(target.clone());
                p.patch = Some(self.history_stat(&target)?);
            }
            Workflow::PushUpTo { id, remote, branch } => {
                self.verify_branch(branch)?;
                let commit = self.resolve(id)?;
                let endpoint = self.endpoint(remote, true)?;
                p.detail = format!("git push {remote} {commit}:refs/heads/{branch}");
                p.revision.push_str(&format!(
                    "\n{commit}\n{branch}\n{:x}",
                    Sha256::digest(endpoint)
                ));
                p.target_revision = Some(commit);
            }
            Workflow::ExportCommit { id, file } => {
                let target = self.resolve(id)?;
                if self.patch_path(file)?.try_exists().map_err(io)? {
                    return Err(invalid("Choose a new patch file"));
                }
                let patch = self.git(&[
                    "format-patch",
                    "-1",
                    "--stdout",
                    "--no-signature",
                    "--no-stat",
                    &target,
                    "--",
                ])?;
                if patch.trim().is_empty() {
                    return Err(invalid("No changes to export"));
                }
                p.detail = format!("git format-patch -1 {target}\n{file}");
                p.revision.push_str(&format!("\n{target}\n{file}"));
                p.target_revision = Some(target);
                p.patch = Some(patch);
            }
            _ => return Err(invalid("Unknown history operation")),
        }
        Ok(())
    }

    pub(super) fn apply_commit(&self, flow: &Workflow, plan: &Preview) -> CoreResult<String> {
        match flow {
            Workflow::RewordCommit { id, message } => {
                let target = self.resolve(id)?;
                let branch = self.current_branch()?;
                let head = self.head()?;
                let parents = self.commit_parents(&target)?;
                let tree = self
                    .git(&["rev-parse", &format!("{target}^{{tree}}")])?
                    .trim()
                    .to_owned();
                let metadata = self.git(&[
                    "show",
                    "-s",
                    "--no-show-signature",
                    "--format=%an%x00%ae%x00%aI",
                    &target,
                    "--",
                ])?;
                let fields = metadata
                    .trim_end_matches(['\r', '\n'])
                    .split('\0')
                    .collect::<Vec<_>>();
                if fields.len() != 3 || fields[0].is_empty() || fields[1].is_empty() {
                    return Err(invalid("Missing commit author"));
                }
                let env = vec![
                    ("GIT_AUTHOR_NAME".to_owned(), fields[0].to_owned()),
                    ("GIT_AUTHOR_EMAIL".to_owned(), fields[1].to_owned()),
                    ("GIT_AUTHOR_DATE".to_owned(), fields[2].to_owned()),
                ];
                let mut args = vec![
                    "commit-tree".to_owned(),
                    tree,
                    "-m".to_owned(),
                    message.clone(),
                ];
                for parent in &parents {
                    args.push("-p".to_owned());
                    args.push(parent.clone());
                }
                let refs = args.iter().map(String::as_str).collect::<Vec<_>>();
                let new = self.git_with_env(&refs, &env)?.trim().to_owned();
                if target == head {
                    self.git(&["update-ref", "-m", "reword commit", "HEAD", &new, &target])?;
                } else {
                    self.run_history(&[
                        "rebase",
                        "--no-autostash",
                        "--no-update-refs",
                        "--onto",
                        &new,
                        &target,
                        &branch,
                    ])?;
                }
                Ok(String::new())
            }
            Workflow::UndoCommit { .. } => {
                let parent = plan
                    .target_revision
                    .as_deref()
                    .ok_or_else(|| invalid("Missing undo target"))?;
                self.git(&["reset", "--soft", parent, "--"])
            }
            Workflow::FixupCommit { id, squash } => {
                let target = self.resolve(id)?;
                let verb = if *squash { "squash" } else { "fixup" };
                let arg = format!("--{verb}={target}");
                self.git(&["commit", &arg])?;
                let parents = self.commit_parents(&target)?;
                let mut args = vec![
                    "-c",
                    "core.editor=true",
                    "-c",
                    "sequence.editor=true",
                    "rebase",
                    "--interactive",
                    "--autosquash",
                    "--no-autostash",
                    "--no-update-refs",
                ];
                if let Some(parent) = parents.first() {
                    args.push(parent);
                } else {
                    args.push("--root");
                }
                self.run_history(&args)
            }
            Workflow::DropCommit { id } => {
                let target = self.resolve(id)?;
                let branch = self.current_branch()?;
                let head = self.head()?;
                let parents = self.commit_parents(&target)?;
                let parent = parents
                    .first()
                    .ok_or_else(|| invalid("Cannot drop the initial commit"))?;
                if target == head {
                    self.git(&["reset", "--hard", parent, "--"])
                } else {
                    self.run_history(&[
                        "rebase",
                        "--no-autostash",
                        "--no-update-refs",
                        "--onto",
                        parent,
                        &target,
                        &branch,
                    ])
                }
            }
            Workflow::PushUpTo { remote, branch, .. } => {
                let commit = plan
                    .target_revision
                    .as_deref()
                    .ok_or_else(|| invalid("Missing push commit"))?;
                self.transfer(&[
                    "push",
                    "--porcelain",
                    "--no-follow-tags",
                    "--recurse-submodules=no",
                    "--",
                    remote,
                    &format!("{commit}:refs/heads/{branch}"),
                ])
            }
            Workflow::ExportCommit { file, .. } => {
                let patch = plan
                    .patch
                    .as_deref()
                    .ok_or_else(|| invalid("Missing patch preview"))?;
                super::changes::create_file(&self.patch_path(file)?, patch)?;
                Ok(String::new())
            }
            _ => Err(invalid("Unknown history operation")),
        }
    }
}
