//! Repository-scoped Git execution. No shell, arbitrary argument lists or
//! scripts are accepted from an extension. Writes require a fresh review.
mod blame;
pub(crate) mod change_lists;
mod changes;
mod history;
mod merge;
mod remote;
pub(crate) use blame::annotate_revision;
pub(crate) use changes::{editor_info, editor_info_with, format_changes, lint_changes};
mod editor_hunk;
pub(crate) use editor_hunk::editor_hunk;
mod review;
mod stage;
pub(crate) mod sync;
mod workflows;
pub use workflows::edit_rebase_sequence;
#[cfg(test)]
mod tests;

use open_deveco_core::{
    CoreError, CoreResult,
    plugin::{
        ChangeKind, VcsChange,
        vcs::{Commit, HunkAction, Operation, Request, Response, valid_path},
    },
};
use std::path::Path;

use super::{
    GIT_CMD_TIMEOUT, GitOutput, GitOverride, run_git_configured, run_git_inner,
    validate_workspace_dir,
};

const MAX_BYTES: usize = 1024 * 1024;
// Stream Git output through the bounded reader. Keep the narrower limit for
// source buffers, conflict resolution, shelf files and external patch inputs.
const REVIEW_BYTES: usize = 32 * 1024 * 1024;
const MAX_CHANGES: usize = 100_000;

fn invalid(reason: &str) -> CoreError {
    CoreError::InvalidInput(reason.into())
}

struct Repository<'a>(&'a Path);

impl Repository<'_> {
    fn run(&self, args: &[&str]) -> CoreResult<GitOutput> {
        run_git_inner(Some(self.0), args, GIT_CMD_TIMEOUT, Some(REVIEW_BYTES))
    }

    fn git(&self, args: &[&str]) -> CoreResult<String> {
        let out = self.run(args)?;
        if !out.success() {
            return Err(CoreError::ProcessFailed(out.err_summary()));
        }
        Ok(out.stdout)
    }

    fn git_with_env(&self, args: &[&str], env: &[(String, String)]) -> CoreResult<String> {
        let out = run_git_configured(
            Some(self.0),
            args,
            GIT_CMD_TIMEOUT,
            Some(REVIEW_BYTES),
            None,
            None,
            Some(GitOverride::Environment(env)),
        )?;
        if !out.success() {
            return Err(CoreError::ProcessFailed(out.err_summary()));
        }
        Ok(out.stdout)
    }

    fn with_input(&self, args: &[&str], text: &str) -> CoreResult<String> {
        if text.len() > REVIEW_BYTES {
            return Err(invalid("Git input exceeds the review limit"));
        }
        let out = super::run_git_input(
            Some(self.0),
            args,
            GIT_CMD_TIMEOUT,
            Some(REVIEW_BYTES),
            Some(text),
        )?;
        if !out.success() {
            return Err(CoreError::ProcessFailed(out.err_summary()));
        }
        Ok(out.stdout)
    }

    fn head(&self) -> CoreResult<String> {
        let output = self.run(&["rev-parse", "--verify", "--quiet", "HEAD"])?;
        match output.exit_code {
            Some(0) => Ok(output.stdout.trim().into()),
            Some(1) => Ok(String::new()),
            _ => Err(CoreError::ProcessFailed(output.err_summary())),
        }
    }

    fn branch(&self) -> CoreResult<String> {
        let current = self.git(&["branch", "--show-current"])?;
        if current.trim().is_empty() {
            Ok(format!(
                "HEAD ({})",
                self.git(&["rev-parse", "--short", "HEAD"])?.trim()
            ))
        } else {
            Ok(current.trim_end().into())
        }
    }

    fn branches(&self) -> CoreResult<Vec<String>> {
        let names = self.git(&["for-each-ref", "--format=%(refname:strip=2)", "refs/heads/"])?;
        Ok(names.lines().map(str::to_owned).collect())
    }

    fn check_path(&self, path: &str) -> CoreResult<()> {
        if !valid_path(path) {
            return Err(invalid("Invalid VCS file path"));
        }
        let mut full = self.0.to_owned();
        for segment in path.split('/') {
            full.push(segment);
            match full.symlink_metadata() {
                Ok(meta) if meta.is_symlink() => {
                    return Err(invalid("Cannot operate on symbolic links"));
                }
                Ok(_) => {}
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => break,
                Err(err) => return Err(invalid(&err.to_string())),
            }
        }
        if full.is_dir() {
            return Err(invalid("Select one file, not a directory"));
        }
        Ok(())
    }

    fn status(&self) -> CoreResult<Vec<VcsChange>> {
        let raw = self.git(&[
            "status",
            "--porcelain=v1",
            "--untracked-files=all",
            "--ignore-submodules=none",
            "--find-renames",
            "-z",
        ])?;
        let mut changes = Vec::new();
        let mut rows = raw.split_terminator('\0');
        while let Some(row) = rows.next() {
            let path = row
                .get(3..)
                .map(|p| p.strip_suffix('/').unwrap_or(p))
                .filter(|path| valid_path(path))
                .ok_or_else(|| invalid("Unsupported Git status path"))?;
            let pair = row.get(..2).ok_or_else(|| invalid("Invalid Git status"))?;
            // Untracked embedded repositories belong to their own worktree.
            if pair == "??" && row.ends_with('/') {
                continue;
            }
            // In porcelain -z the destination comes first, then the original path.
            let previous = if pair.contains(['R', 'C']) {
                Some(
                    rows.next()
                        .filter(|s| valid_path(s))
                        .ok_or_else(|| invalid("Invalid rename source"))?,
                )
            } else {
                None
            };
            let mut add = |status, staged| {
                changes.push(VcsChange {
                    path: path.into(),
                    status,
                    staged,
                    previous: previous
                        .filter(|_| matches!(status, ChangeKind::Renamed | ChangeKind::Copied))
                        .map(str::to_owned),
                    message: if status == ChangeKind::Conflicted {
                        pair.to_owned()
                    } else {
                        String::new()
                    },
                })
            };
            match pair {
                "??" => add(ChangeKind::Untracked, false),
                "DD" | "AU" | "UD" | "UA" | "DU" | "AA" | "UU" => {
                    add(ChangeKind::Conflicted, false)
                }
                _ => {
                    for (staged, code) in [true, false].into_iter().zip(pair.bytes()) {
                        let status = match code {
                            b'A' => ChangeKind::Added,
                            b'R' => ChangeKind::Renamed,
                            b'C' => ChangeKind::Copied,
                            b'D' => ChangeKind::Deleted,
                            b'M' | b'T' => ChangeKind::Modified,
                            b' ' => continue,
                            _ => return Err(invalid("Unsupported Git change type")),
                        };
                        add(status, staged);
                    }
                }
            }
            if changes.len() > MAX_CHANGES {
                return Err(invalid("Too many changes to review"));
            }
        }
        Ok(changes)
    }

    fn history(&self, path: Option<&str>) -> CoreResult<Vec<Commit>> {
        if self.head()?.is_empty() {
            return Ok(vec![]);
        }
        let mut args = vec![
            "log",
            "--no-show-signature",
            "--format=%H%x00%an%x00%aI%x00%s",
            "-z",
            "-n",
            "100",
            "--",
        ];
        args.extend(path);
        let raw = self.git(&args)?;
        let fields = raw.split_terminator('\0').collect::<Vec<_>>();
        let (commits, tail) = fields.as_chunks::<4>();
        if !tail.is_empty() {
            return Err(invalid("Malformed Git history"));
        }
        Ok(commits
            .iter()
            .map(|c| Commit {
                id: c[0].into(),
                author: c[1].into(),
                date: c[2].into(),
                message: c[3].into(),
            })
            .collect())
    }

    fn patch(&self, path: Option<&str>, staged: bool) -> CoreResult<String> {
        let mut args = vec![
            "diff",
            "--no-ext-diff",
            "--no-textconv",
            "--no-color",
            "--no-renames",
            "--src-prefix=a/",
            "--dst-prefix=b/",
            "--unified=3",
            "--full-index",
            "--ignore-submodules=none",
        ];
        if staged {
            args.push("--cached");
        }
        args.push("--");
        args.extend(path);
        self.git(&args)
    }

    fn diff(&self, path: &str, staged: bool) -> CoreResult<String> {
        if !staged
            && self
                .status()?
                .iter()
                .any(|c| c.path == path && c.status == ChangeKind::Untracked)
        {
            let output = self.run(&[
                "diff",
                "--no-index",
                "--no-ext-diff",
                "--no-textconv",
                "--no-color",
                "--full-index",
                "--",
                "/dev/null",
                path,
            ])?;
            if !matches!(output.exit_code, Some(0 | 1)) {
                return Err(CoreError::ProcessFailed(output.err_summary()));
            }
            return Ok(output.stdout);
        }
        self.patch(Some(path), staged)
    }

    fn conflict(&self, path: &str) -> CoreResult<Response> {
        let mut content = [None, None, None];
        for (i, stage) in self.conflict_stages(path)?.into_iter().enumerate() {
            if let Some((_, hash)) = stage {
                let text = self.git(&["cat-file", "blob", &hash])?;
                if text.contains('\0') {
                    return Err(invalid("Use Resolve Conflicts for binary files"));
                }
                content[i] = Some(text);
            }
        }
        let [base, ours, theirs] = content;
        Ok(Response::Conflict { base, ours, theirs })
    }
}

fn repository_root(workspace: &Path) -> CoreResult<std::path::PathBuf> {
    let root = validate_workspace_dir(workspace)?;
    let repo = Repository(&root);
    let top = repo.git(&["rev-parse", "--show-toplevel"])?;
    if Path::new(top.trim_end_matches(['\n', '\r']))
        .canonicalize()
        .ok()
        .as_deref()
        != Some(root.as_path())
    {
        return Err(invalid("Open the repository root to use version control"));
    }
    Ok(root)
}

pub(crate) fn execute(workspace: &Path, request: &Request) -> CoreResult<Response> {
    if matches!(
        request.operation,
        Operation::Query(open_deveco_core::plugin::vcs::Query::Console)
    ) && request.provider.is_empty()
        && request.confirmation.is_none()
    {
        let root = validate_workspace_dir(workspace)?;
        return Ok(Response::Snapshot(
            open_deveco_core::plugin::vcs::Snapshot::Console(super::console::read(&root)),
        ));
    }
    let root = repository_root(workspace)?;
    let repo = Repository(&root);
    if let Some(path) = request.operation.path()
        && matches!(request.operation, Operation::GraphPage { .. })
    {
        if !valid_path(path) {
            return Err(invalid("Invalid history filter"));
        }
    } else if let Some(path) = request.operation.path() {
        repo.check_path(path)?;
    }
    if !request.operation.writes() && request.confirmation.is_some() {
        return Err(invalid("Unexpected VCS confirmation"));
    }
    if !request.provider.is_empty() && !request.operation.available_to_providers() {
        return Err(invalid("Native Git operation required"));
    }
    Ok(match &request.operation {
        Operation::Query(query) => repo.query(query)?,
        Operation::Status => Response::Status {
            branch: repo.branch()?,
            changes: repo.status()?,
        },
        Operation::Inspect { path, staged } => repo.inspect(path, *staged)?,
        Operation::Compare { path, id } => {
            let hash = match id {
                Some(id)
                    if matches!(id.len(), 40 | 64) && id.bytes().all(|b| b.is_ascii_hexdigit()) =>
                {
                    id.clone()
                }
                Some(_) => return Err(invalid("Invalid Git commit ID")),
                None => repo.head()?,
            };
            let patch = if hash.is_empty()
                || repo
                    .status()?
                    .iter()
                    .any(|c| c.path == *path && c.status == ChangeKind::Untracked)
            {
                repo.diff(
                    path,
                    hash.is_empty() && !repo.git(&["ls-files", "--", path])?.is_empty(),
                )?
            } else {
                repo.git(&[
                    "diff",
                    "--no-color",
                    "--no-textconv",
                    "--no-ext-diff",
                    &hash,
                    "--",
                    path,
                ])?
            };
            Response::Diff { patch }
        }
        Operation::References => Response::References {
            items: repo.references()?,
        },
        Operation::Graph => repo.graph(0, None, None, &Default::default())?,
        Operation::GraphPage {
            skip,
            path,
            branch,
            filter,
        } => repo.graph(*skip, path.as_deref(), branch.as_ref(), filter)?,
        Operation::CommitFiles { id, from } => repo.revisions(id, from.as_deref(), None, true)?,
        Operation::CompareCommits { from, to, path } => {
            repo.revisions(to, Some(from), path.as_deref(), false)?
        }
        Operation::CompareWorkingTree { reference } => repo.compare_working_tree(reference)?,
        Operation::CompareBranches { from, to, path } => {
            repo.compare_branches_diff(from, to, path.as_deref())?
        }
        Operation::MergeEditor { path } => Response::MergeEditor(repo.merge_document(path)?.into()),
        Operation::MergeState => Response::MergeState {
            active: repo.merge_head()?.is_some(),
        },
        Operation::CommitDiff { id, path } => repo.revisions(id, None, path.as_deref(), false)?,
        Operation::Diff { path, staged } => Response::Diff {
            patch: repo.diff(path, *staged)?,
        },
        Operation::History { path } => Response::History {
            commits: repo.history(path.as_deref())?,
        },
        Operation::Blame { path } => Response::Blame {
            lines: repo.blame(path)?,
        },
        Operation::Branches => Response::Branches {
            current: repo.branch()?,
            names: repo.branches()?,
        },
        Operation::Conflict { path } => repo.conflict(path)?,
        _ => repo.write(request)?,
    })
}
