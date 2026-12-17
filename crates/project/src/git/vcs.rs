//! Repository-scoped Git execution. No shell, arbitrary argument lists or
//! scripts are accepted from an extension. Writes require a fresh review.
mod blame;
mod review;
#[cfg(test)]
mod tests;

use open_deveco_core::{
    CoreError, CoreResult,
    plugin::{
        ChangeKind, VcsChange,
        vcs::{Commit, Operation, Request, Response, valid_path},
    },
};
use std::path::Path;

use super::{GIT_CMD_TIMEOUT, GitOutput, run_git_inner, validate_workspace_dir};

const MAX_BYTES: usize = 1024 * 1024;
const MAX_CHANGES: usize = 4096;

fn invalid(reason: &str) -> CoreError {
    CoreError::InvalidInput(reason.into())
}

struct Repository<'a>(&'a Path);

impl Repository<'_> {
    fn run(&self, args: &[&str]) -> CoreResult<GitOutput> {
        run_git_inner(Some(self.0), args, GIT_CMD_TIMEOUT, Some(MAX_BYTES))
    }

    fn git(&self, args: &[&str]) -> CoreResult<String> {
        let out = self.run(args)?;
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
        // No rename coalescing: the user can stage or unstage each path
        // independently and every path shown in a preview is literal.
        let raw = self.git(&[
            "status",
            "--porcelain=v1",
            "--untracked-files=all",
            "--ignore-submodules=none",
            "--no-renames",
            "-z",
        ])?;
        let mut changes = Vec::new();
        for row in raw.split_terminator('\0') {
            let path = row
                .get(3..)
                .filter(|path| valid_path(path))
                .ok_or_else(|| invalid("Unsupported Git status path"))?;
            let pair = row.get(..2).ok_or_else(|| invalid("Invalid Git status"))?;
            let mut add = |status, staged| {
                changes.push(VcsChange {
                    path: path.into(),
                    status,
                    staged,
                    previous: None,
                    message: String::new(),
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
        let stages = self.git(&["ls-files", "--unmerged", "-z", "--", path])?;
        if stages.is_empty() {
            return Err(invalid("File is not conflicted"));
        }
        let mut content = [None, None, None];
        for row in stages.split_terminator('\0') {
            let metadata = row
                .split_once('\t')
                .ok_or_else(|| invalid("Malformed conflict"))?
                .0;
            let mut fields = metadata.split_whitespace();
            let hash = fields
                .nth(1)
                .filter(|s| s.bytes().all(|b| b.is_ascii_hexdigit()))
                .ok_or_else(|| invalid("Invalid Git object ID"))?;
            let stage = match fields.next() {
                Some("1") => 0,
                Some("2") => 1,
                Some("3") => 2,
                _ => return Err(invalid("Invalid Git stage")),
            };
            content[stage] = Some(self.git(&["cat-file", "blob", hash])?);
        }
        let [base, ours, theirs] = content;
        Ok(Response::Conflict { base, ours, theirs })
    }
}

pub(crate) fn execute(workspace: &Path, request: &Request) -> CoreResult<Response> {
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
    if let Some(path) = request.operation.path() {
        repo.check_path(path)?;
    }
    if !request.operation.writes() && request.confirmation.is_some() {
        return Err(invalid("Unexpected VCS confirmation"));
    }
    Ok(match &request.operation {
        Operation::Status => Response::Status {
            branch: repo.branch()?,
            changes: repo.status()?,
        },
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
