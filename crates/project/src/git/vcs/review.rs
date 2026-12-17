//! A two-phase, host-owned review. Recompute the repository snapshot before
//! applying the exact selected action, including path, branch, and message.
use super::*;
use open_deveco_core::plugin::vcs::Preview;
use std::io::Read;
use std::sync::Mutex;

static WRITES: Mutex<()> = Mutex::new(());

impl Repository<'_> {
    fn verify_branch(&self, name: &str) -> CoreResult<()> {
        if name.is_empty()
            || name.len() > 240
            || name.starts_with('-')
            || name == "HEAD"
            || name.chars().any(char::is_control)
            || name.contains("@{")
        {
            return Err(invalid("Invalid branch name"));
        }
        self.git(&["check-ref-format", &format!("refs/heads/{name}")])?;
        Ok(())
    }

    fn check_resolution(&self, path: &str) -> CoreResult<()> {
        let mut bytes = Vec::new();
        std::fs::File::open(self.0.join(path))
            .and_then(|f| f.take(MAX_BYTES as u64 + 1).read_to_end(&mut bytes))
            .map_err(|err| invalid(&err.to_string()))?;
        let text = std::str::from_utf8(&bytes)
            .map_err(|_| invalid("Resolve binary files with an external merge tool"))?;
        if bytes.len() > MAX_BYTES
            || text.contains('\0')
            || text.lines().any(|line| {
                ["<<<<<<<", ">>>>>>>", "=======", "|||||||"]
                    .iter()
                    .any(|prefix| line.trim_start().starts_with(prefix))
            })
        {
            return Err(invalid(
                "Save a resolved text file without conflict markers before staging it",
            ));
        }
        Ok(())
    }

    fn idle_checkout(&self) -> CoreResult<()> {
        let paths = self.git(&[
            "rev-parse",
            "--git-path",
            "MERGE_HEAD",
            "--git-path",
            "CHERRY_PICK_HEAD",
            "--git-path",
            "REVERT_HEAD",
            "--git-path",
            "sequencer",
            "--git-path",
            "rebase-merge",
            "--git-path",
            "rebase-apply",
        ])?;
        for path in paths.lines() {
            if self
                .0
                .join(path)
                .try_exists()
                .map_err(|e| invalid(&e.to_string()))?
            {
                return Err(invalid("Finish the current Git operation first"));
            }
        }
        Ok(())
    }

    fn merge_review(
        &self,
        head: &str,
        branch: &str,
        name: &str,
        target: &str,
    ) -> CoreResult<String> {
        if self.git(&["branch", "--show-current"])?.trim().is_empty() || head == target {
            return Err(invalid("Select a different branch with new commits"));
        }
        let check = self.run(&["merge-base", "--is-ancestor", head, target])?;
        if check.exit_code == Some(1) {
            return Err(invalid("Only a fast-forward merge is supported"));
        }
        if !check.success() {
            return Err(CoreError::ProcessFailed(check.err_summary()));
        }
        let range = format!("{head}..{target}");
        let commits = self.git(&[
            "log",
            "--format=%H  %s",
            "--no-show-signature",
            &range,
            "--",
        ])?;
        let patch = self.git(&[
            "diff",
            "--no-textconv",
            "--no-ext-diff",
            "--full-index",
            "--no-renames",
            "--ignore-submodules=none",
            head,
            target,
            "--",
        ])?;
        Ok(format!("{name} → {branch}\n{range}\n\n{commits}\n{patch}"))
    }

    fn preview(&self, request: &Request, head: &str) -> CoreResult<Preview> {
        let branch = self.branch()?;
        let mut revision = format!("{:?}\n{head}\n{branch}\n", self.0);
        let mut target_revision = None;
        let changes = self.status()?;
        let detail = match &request.operation {
            Operation::Stage { path }
            | Operation::Unstage { path }
            | Operation::Resolve { path } => {
                let staged = matches!(request.operation, Operation::Unstage { .. });
                let resolve = matches!(request.operation, Operation::Resolve { .. });
                if !changes.iter().any(|change| {
                    change.path == *path
                        && change.staged == staged
                        && (change.status == ChangeKind::Conflicted) == resolve
                }) {
                    return Err(invalid("Selected change is no longer available"));
                }
                if resolve {
                    self.check_resolution(path)?;
                }
                revision.push_str(&self.git(&["ls-files", "--stage", "-z", "--", path])?);
                if !staged && self.0.join(path).exists() {
                    revision.push_str(&self.git(&["hash-object", "--no-filters", "--", path])?);
                }
                format!("{branch} · {path}\n\n{}", self.diff(path, staged)?)
            }
            Operation::Commit { message } => {
                if message.trim().is_empty()
                    || message.len() > 8192
                    || message
                        .chars()
                        .any(|c| c.is_control() && !matches!(c, '\n' | '\t'))
                {
                    return Err(invalid("Invalid commit message"));
                }
                if !changes.iter().any(|c| c.staged)
                    || changes.iter().any(|c| c.status == ChangeKind::Conflicted)
                {
                    return Err(invalid(
                        "Stage changes and resolve conflicts before committing",
                    ));
                }
                // Review the entire index, including any staged gitlink.
                let diff = self.patch(None, true)?;
                if diff.is_empty() {
                    return Err(invalid("There are no staged changes"));
                }
                format!("{branch}\n{message}\n\n{diff}")
            }
            Operation::CreateBranch { name } => {
                self.verify_branch(name)?;
                if head.is_empty() || self.branches()?.contains(name) {
                    return Err(invalid("Branch already exists or HEAD is unborn"));
                }
                format!("{branch} · {head}\n{name}")
            }
            Operation::SwitchBranch { name } | Operation::MergeBranch { name } => {
                self.verify_branch(name)?;
                self.idle_checkout()?;
                if head.is_empty()
                    || !changes.is_empty()
                    || &branch == name
                    || !self.branches()?.contains(name)
                {
                    return Err(invalid(
                        "Select another local branch with a clean working tree",
                    ));
                }
                let target = self.git(&["rev-parse", "--verify", &format!("refs/heads/{name}")])?;
                let target = target.trim();
                target_revision = Some(target.to_owned());
                if matches!(request.operation, Operation::MergeBranch { .. }) {
                    self.merge_review(head, &branch, name, target)?
                } else {
                    let summary = self.git(&[
                        "diff",
                        "--stat",
                        "--no-textconv",
                        "--no-ext-diff",
                        head,
                        target,
                        "--",
                    ])?;
                    format!("{branch} → {name}\n{target}\n{summary}")
                }
            }
            _ => return Err(invalid("Not a writable operation")),
        };
        Ok(Preview {
            provider: request.provider.clone(),
            generation: request.generation,
            operation: request.operation.clone(),
            revision,
            target_revision,
            detail,
        })
    }

    pub(super) fn write(&self, request: &Request) -> CoreResult<Response> {
        let _guard = WRITES
            .lock()
            .map_err(|_| invalid("Git transaction unavailable"))?;
        let head = self.head()?;
        let current = self.preview(request, &head)?;
        let Some(expected) = &request.confirmation else {
            return Ok(Response::Preview(current));
        };
        if expected != &current {
            return Err(invalid("Review expired. Refresh and review changes again."));
        }
        let summary = match &request.operation {
            Operation::Stage { path } | Operation::Resolve { path } => {
                self.git(&["add", "--", path])?
            }
            Operation::Unstage { path } if head.is_empty() => {
                self.git(&["rm", "--cached", "--", path])?
            }
            Operation::Unstage { path } => self.git(&["reset", "-q", "HEAD", "--", path])?,
            Operation::Commit { message } => self.git(&["commit", "--message", message])?,
            Operation::CreateBranch { name } => self.git(&["branch", "--", name])?,
            Operation::MergeBranch { .. } => {
                let target = current
                    .target_revision
                    .as_deref()
                    .ok_or_else(|| invalid("Missing merge target"))?;
                // Pin the reviewed object even if another Git client moves the
                // selected branch after our final comparison. Never auto-stash.
                self.git(&[
                    "merge",
                    "--ff-only",
                    "--no-squash",
                    "--no-edit",
                    "--no-autostash",
                    "--no-overwrite-ignore",
                    target,
                ])?
            }
            Operation::SwitchBranch { name } => self.git(&[
                "checkout",
                "--no-guess",
                "--no-overwrite-ignore",
                "--no-recurse-submodules",
                name,
                "--",
            ])?,
            _ => return Err(invalid("Unsupported Git operation")),
        };
        Ok(Response::Applied { summary })
    }
}
