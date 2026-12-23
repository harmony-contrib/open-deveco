//! A two-phase, host-owned review. Recompute the repository snapshot before
//! applying the exact selected action, including path, branch, and message.
use super::*;
use open_deveco_core::plugin::vcs::{CommitOptions, Preview, Workflow};
use std::io::Read;
use std::sync::Mutex;

pub(super) static WRITES: Mutex<()> = Mutex::new(());

pub(super) fn commit_args<'a>(
    message: &'a str,
    only: Option<&'a str>,
    options: &'a CommitOptions,
) -> CoreResult<Vec<&'a str>> {
    let mut args = vec!["commit"];
    if options.amend {
        if only.is_some() {
            return Err(invalid("Amend from the index or a changelist"));
        }
        args.push("--amend");
    }
    if options.sign_off {
        args.push("--signoff");
    }
    if options.no_verify {
        args.push("--no-verify");
    }
    let author = options.author.trim();
    if !author.is_empty() {
        let valid = author
            .strip_suffix('>')
            .and_then(|s| s.split_once('<'))
            .is_some_and(|(name, email)| {
                !name.trim().is_empty()
                    && !name.contains('>')
                    && email.contains('@')
                    && !email.contains(['<', '>'])
                    && !email.contains(char::is_whitespace)
            });
        if !valid || author.len() > 512 || author.contains(char::is_control) {
            return Err(invalid("Enter an author as Name <email@example.com>"));
        }
        args.extend(["--author", author]);
    }
    args.extend(["--message", message]);
    if let Some(path) = only {
        args.extend(["--only", "--", path]);
    }
    Ok(args)
}

impl Repository<'_> {
    pub(super) fn verify_branch(&self, name: &str) -> CoreResult<()> {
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
            .map_err(|_| invalid("Open Resolve Conflicts to select a binary version"))?;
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

    pub(super) fn idle_checkout(&self) -> CoreResult<()> {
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

    pub(super) fn merge_review(
        &self,
        head: &str,
        branch: &str,
        name: &str,
        target: &str,
        divergent: bool,
    ) -> CoreResult<(String, String)> {
        if self.git(&["branch", "--show-current"])?.trim().is_empty() || head == target {
            return Err(invalid("Select a different branch with new commits"));
        }
        let check = self.run(&["merge-base", "--is-ancestor", head, target])?;
        let base = if check.exit_code == Some(1) && divergent {
            let base = self.git(&["merge-base", head, target])?;
            if base.trim() == target {
                return Err(invalid("Already up to date"));
            }
            base.trim().to_owned()
        } else if check.exit_code == Some(1) {
            return Err(invalid("Only a fast-forward merge is supported"));
        } else if !check.success() {
            return Err(CoreError::ProcessFailed(check.err_summary()));
        } else {
            head.to_owned()
        };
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
            &base,
            target,
            "--",
        ])?;
        Ok((format!("{name} → {branch}\n{range}\n\n{commits}"), patch))
    }

    pub(super) fn fast_forward(&self, target: &str) -> CoreResult<String> {
        self.git(&[
            "merge",
            "--ff-only",
            "--no-squash",
            "--no-edit",
            "--no-autostash",
            "--no-overwrite-ignore",
            target,
        ])
    }

    pub(super) fn preview(&self, request: &Request, head: &str) -> CoreResult<Preview> {
        if let Operation::Workflow(Workflow::Commit {
            message,
            only,
            options,
        }) = &request.operation
        {
            let args = commit_args(message, only.as_deref(), options)?;
            let message = message.clone();
            let operation = if let Some(path) = only {
                Operation::CommitFile {
                    path: path.clone(),
                    message,
                }
            } else if options.amend {
                Operation::Amend { message }
            } else {
                Operation::Commit { message }
            };
            let mut plan = self.preview(
                &Request {
                    operation,
                    confirmation: None,
                    ..request.clone()
                },
                head,
            )?;
            plan.operation = request.operation.clone();
            let flags = args
                .split(|arg| *arg == "--message")
                .next()
                .unwrap_or_default()
                .join(" ");
            plan.detail = format!("git {flags}\n{}", plan.detail);
            return Ok(plan);
        }
        let branch = self.branch()?;
        let mut revision = format!("{:?}\n{head}\n{branch}\n", self.0);
        let mut target_revision = None;
        let mut patch = None;
        let changes = self.status()?;
        let detail = match &request.operation {
            Operation::Workflow(flow) => {
                return self.plan(request, flow, head, branch, revision, changes);
            }
            Operation::StageGroup { changes: selection } => {
                self.review_group(selection, &changes, &mut revision)?;
                format!("{branch} · {}", selection.len())
            }
            Operation::SaveResolution {
                path,
                original,
                result,
            } => self.review_resolution(path, original, result)?,
            Operation::AbortMerge => {
                let other = self
                    .merge_head()?
                    .ok_or_else(|| invalid("No merge in progress"))?;
                revision.push_str(&self.git(&["ls-files", "--stage", "-z"])?);
                let diff = self.git(&[
                    "diff",
                    "--no-color",
                    "--no-ext-diff",
                    "--no-textconv",
                    "--full-index",
                    "HEAD",
                    "--",
                ])?;
                patch = Some(diff);
                format!("{branch} · {head}\nMERGE_HEAD · {other}")
            }
            Operation::Fetch | Operation::Pull | Operation::Push => self.review_remote(
                &request.operation,
                head,
                !changes.is_empty(),
                &mut revision,
                &mut target_revision,
            )?,
            Operation::Hunk {
                path,
                action,
                index,
                snapshot,
            } => {
                patch = Some(self.selected_hunk(&changes, path, *action, *index, snapshot)?);
                format!("{branch} · {path}")
            }
            Operation::Discard { path }
            | Operation::Stage { path }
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
                if matches!(request.operation, Operation::Discard { .. })
                    && !changes.iter().any(|c| {
                        c.path == *path
                            && !c.staged
                            && matches!(c.status, ChangeKind::Modified | ChangeKind::Deleted)
                    })
                {
                    return Err(invalid("Only tracked worktree edits can be discarded"));
                }
                if let Some(old) = self.rename_source(&changes, path, staged)? {
                    revision.push_str(&self.git(&["ls-files", "--stage", "-z", "--", old])?);
                    target_revision = Some(old.into());
                }
                if resolve {
                    self.check_resolution(path)?;
                }
                revision.push_str(&self.git(&["ls-files", "--stage", "-z", "--", path])?);
                if !staged && self.0.join(path).exists() {
                    revision.push_str(&self.git(&["hash-object", "--no-filters", "--", path])?);
                }
                patch = Some(self.file_patch(&changes, path, staged)?);
                format!("{branch} · {path}")
            }
            Operation::Commit { message }
            | Operation::Amend { message }
            | Operation::CommitFile { message, .. } => {
                let amend = matches!(request.operation, Operation::Amend { .. });
                if amend {
                    if self.allow_amend(head)? {
                        revision.push_str("rebase-edit\n");
                    } else {
                        self.idle_checkout()?;
                    }
                    if head.is_empty() {
                        return Err(invalid("No commit to amend"));
                    }
                }
                if message.trim().is_empty()
                    || message.len() > 8192
                    || message
                        .chars()
                        .any(|c| c.is_control() && !matches!(c, '\n' | '\t'))
                {
                    return Err(invalid("Invalid commit message"));
                }
                let merging = self.merge_head()?;
                if let Some(other) = &merging {
                    revision.push_str(other);
                }
                if (matches!(request.operation, Operation::Commit { .. })
                    && merging.is_none()
                    && !changes.iter().any(|c| c.staged))
                    || changes.iter().any(|c| c.status == ChangeKind::Conflicted)
                {
                    return Err(invalid(
                        "Stage changes and resolve conflicts before committing",
                    ));
                }
                let diff = if let Operation::CommitFile { path, .. } = &request.operation {
                    self.idle_checkout()?;
                    if !changes.iter().any(|c| c.path == *path)
                        || changes.iter().any(|c| {
                            c.path == *path
                                && matches!(c.status, ChangeKind::Renamed | ChangeKind::Untracked)
                        })
                    {
                        return Err(invalid(
                            "Select a changed, tracked file. Stage new files first and commit renames from the index.",
                        ));
                    }
                    revision.push_str(&self.git(&["ls-files", "--stage", "-z", "--", path])?);
                    let mut args = vec![
                        "diff",
                        "--no-textconv",
                        "--no-ext-diff",
                        "--full-index",
                        "--no-color",
                    ];
                    if head.is_empty() {
                        args.push("--cached");
                    } else {
                        args.push(head);
                    }
                    args.extend(["--", path]);
                    if head.is_empty() && changes.iter().any(|c| c.path == *path && !c.staged) {
                        return Err(invalid(
                            "Stage the latest version before the initial commit",
                        ));
                    }
                    self.git(&args)?
                } else {
                    self.patch(None, true)?
                };
                if diff.is_empty() && !amend && merging.is_none() {
                    return Err(invalid("There are no staged changes"));
                }
                patch = Some(diff);
                format!("{branch} · {head}\n{message}")
            }
            Operation::Track { name } => {
                self.idle_checkout()?;
                self.verify_branch(name)?;
                let (_, local) = name
                    .split_once('/')
                    .ok_or_else(|| invalid("Invalid remote branch"))?;
                self.verify_branch(local)?;
                if !changes.is_empty() || self.branches()?.iter().any(|b| b == local) {
                    return Err(invalid(
                        "Tracking requires a clean worktree and a new local branch",
                    ));
                }
                let target =
                    self.git(&["rev-parse", "--verify", &format!("refs/remotes/{name}")])?;
                target_revision = Some(target.trim().to_owned());
                format!("{name} → {local}\n{target}")
            }
            Operation::DeleteBranch { name } => {
                self.verify_branch(name)?;
                if name == &branch || !self.branches()?.contains(name) {
                    return Err(invalid("Select a different local branch"));
                }
                let target = self.git(&["rev-parse", "--verify", &format!("refs/heads/{name}")])?;
                self.git(&["merge-base", "--is-ancestor", target.trim(), head])
                    .map_err(|_| invalid("Branch is not merged into HEAD"))?;
                target_revision = Some(target.trim().into());
                format!("{name} · {target}")
            }
            Operation::CreateBranch { name } => {
                self.verify_branch(name)?;
                if head.is_empty() || self.branches()?.contains(name) {
                    return Err(invalid("Branch already exists or HEAD is unborn"));
                }
                format!("{branch} · {head}\n{name}")
            }
            Operation::SwitchBranch { name }
            | Operation::MergeBranch { name }
            | Operation::Merge { name } => {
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
                if matches!(
                    request.operation,
                    Operation::MergeBranch { .. } | Operation::Merge { .. }
                ) {
                    let (summary, diff) = self.merge_review(
                        head,
                        &branch,
                        name,
                        target,
                        matches!(request.operation, Operation::Merge { .. }),
                    )?;
                    patch = Some(diff);
                    summary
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
            patch,
            detail,
        })
    }

    pub(super) fn write(&self, request: &Request) -> CoreResult<Response> {
        let _guard = WRITES
            .lock()
            .map_err(|_| invalid("Git transaction unavailable"))?;
        self.write_checked(request)
    }

    /// Caller holds WRITES for a single action or the entire multi-root plan.
    pub(super) fn write_checked(&self, request: &Request) -> CoreResult<Response> {
        let head = self.head()?;
        let current = self.preview(request, &head)?;
        let Some(expected) = &request.confirmation else {
            return Ok(Response::Preview(current));
        };
        if expected != &current {
            return Err(invalid("Review expired. Refresh and review changes again."));
        }
        let summary = match &request.operation {
            Operation::Workflow(flow) => self.execute_flow(&current, flow, &head)?,
            Operation::StageGroup { changes } => self.apply_group(changes, &head)?,
            Operation::Stage { path } | Operation::Resolve { path } => {
                self.git(&["add", "--", path])?
            }
            Operation::Unstage { path } if head.is_empty() => {
                self.git(&["rm", "--cached", "--", path])?
            }
            Operation::Unstage { path } => {
                let mut args = vec!["reset", "-q", "HEAD", "--", path];
                args.extend(current.target_revision.as_deref());
                self.git(&args)?
            }
            Operation::Discard { path } => self.git(&["restore", "--worktree", "--", path])?,
            Operation::Hunk { action, .. } => self.apply_hunk(
                *action,
                current
                    .patch
                    .as_deref()
                    .ok_or_else(|| invalid("Missing hunk"))?,
            )?,
            Operation::Amend { message } => {
                self.git(&["commit", "--amend", "--message", message])?
            }
            Operation::DeleteBranch { name } => self.git(&["branch", "-d", "--", name])?,
            Operation::Fetch | Operation::Pull | Operation::Push => {
                self.synchronize(&current, &head)?
            }
            Operation::SaveResolution {
                path,
                original,
                result,
            } => self.save_resolution(path, original, result)?,
            Operation::AbortMerge => self.git(&["merge", "--abort"])?,
            Operation::Merge { .. } => {
                let target = current
                    .target_revision
                    .as_deref()
                    .ok_or_else(|| invalid("Missing merge target"))?;
                if self
                    .run(&["merge-base", "--is-ancestor", &head, target])?
                    .success()
                {
                    self.fast_forward(target)?
                } else {
                    self.start_merge(target)?
                }
            }
            Operation::CommitFile { path, message } => {
                self.git(&["commit", "--only", "--message", message, "--", path])?
            }
            Operation::Commit { message } => self.git(&["commit", "--message", message])?,
            Operation::CreateBranch { name } => self.git(&["branch", "--", name])?,
            Operation::MergeBranch { .. } => {
                let target = current
                    .target_revision
                    .as_deref()
                    .ok_or_else(|| invalid("Missing merge target"))?;
                // Pin the reviewed object even if another Git client moves the
                // selected branch after our final comparison. Never auto-stash.
                self.fast_forward(target)?
            }
            Operation::Track { name } => {
                let (_, local) = name
                    .split_once('/')
                    .ok_or_else(|| invalid("Invalid remote branch"))?;
                self.git(&[
                    "checkout",
                    "--no-overwrite-ignore",
                    "--no-recurse-submodules",
                    "--track",
                    "-b",
                    local,
                    &format!("refs/remotes/{name}"),
                    "--",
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
