//! Remote configuration, tags and linked worktrees.
use super::super::super::validate_clone_url;
use super::*;
use open_deveco_core::path::canonicalize_clean;

fn public_url(url: &str) -> bool {
    let authority = url
        .split_once("://")
        .map(|(_, s)| s.split('/').next().unwrap_or(""));
    !url.contains(['?', '#'])
        && !url.chars().any(char::is_control)
        && !authority.is_some_and(|s| {
            s.contains('@')
                && !(url.starts_with("ssh://")
                    && s.starts_with("git@")
                    && s.matches('@').count() == 1)
        })
}

impl Repository<'_> {
    fn remote_name(&self, name: &str) -> CoreResult<()> {
        if name == "."
            || name
                .chars()
                .any(|c| !c.is_ascii_alphanumeric() && !"-_.".contains(c))
        {
            return Err(invalid("Invalid remote name"));
        }
        self.verify_branch(name)
    }

    pub(super) fn endpoint(&self, name: &str, push: bool) -> CoreResult<String> {
        self.remote_name(name)?;
        let mut args = vec!["remote", "get-url", "--all"];
        if push {
            args.push("--push");
        }
        args.push(name);
        let urls = self.git(&args).map_err(|_| invalid("Unknown Git remote"))?;
        if urls.lines().count() != 1 {
            return Err(invalid("Select a remote with one endpoint"));
        }
        Ok(urls.trim_end().into())
    }

    pub(super) fn remotes(&self) -> CoreResult<Vec<Remote>> {
        self.git(&["remote"])?
            .lines()
            .map(|name| {
                let endpoint = self.endpoint(name, false)?;
                Ok(Remote {
                    name: name.to_owned(),
                    url: public_url(&endpoint).then_some(endpoint),
                })
            })
            .collect()
    }

    pub(super) fn worktrees(&self) -> CoreResult<Vec<Worktree>> {
        let current = canonicalize_clean(self.0).map_err(io)?;
        let list = self.git(&["worktree", "list", "--porcelain", "-z"])?;
        list.split("\0\0")
            .filter(|r| !r.is_empty())
            .enumerate()
            .map(|(i, item)| {
                let get = |prefix: &str| item.split('\0').find_map(|s| s.strip_prefix(prefix));
                let path = get("worktree ").ok_or_else(|| invalid("Invalid Git worktree"))?;
                let revision = get("HEAD ").ok_or_else(|| invalid("Missing worktree HEAD"))?;
                let removable = i > 0
                    && get("locked").is_none()
                    && get("prunable").is_none()
                    && Path::new(path) != current;
                Ok(Worktree {
                    path: path.to_owned(),
                    revision: revision.to_owned(),
                    branch: get("branch refs/heads/").map(str::to_owned),
                    removable,
                })
            })
            .collect()
    }

    pub(super) fn review_management(&self, flow: &Workflow, p: &mut Preview) -> CoreResult<()> {
        match flow {
            Workflow::SetRemote {
                previous,
                name,
                url,
                fetch,
            } => {
                self.remote_name(name)?;
                if !public_url(url)
                    || url != url.trim()
                    || url.starts_with("git://")
                    || validate_clone_url(url).is_err()
                {
                    return Err(invalid(
                        "Use HTTPS, SSH or a local Git repository without embedded credentials",
                    ));
                }
                if previous.as_deref() != Some(name)
                    && self.git(&["remote"])?.lines().any(|n| n == name)
                {
                    return Err(invalid("Remote already exists"));
                }
                if let Some(old) = previous {
                    let before = self.endpoint(old, false)?;
                    p.revision
                        .push_str(&self.with_input(&["hash-object", "--stdin"], &before)?);
                    p.detail.push_str(&format!("\n{old} → "));
                }
                p.detail.push_str(&format!("\n{name} · {url}"));
                if *fetch {
                    p.detail.push_str(&format!("\ngit fetch {name}"));
                }
            }
            Workflow::RemoveRemote { name } => {
                let before = self.endpoint(name, false)?;
                p.revision
                    .push_str(&self.with_input(&["hash-object", "--stdin"], &before)?);
                p.detail.push_str(&format!("\ngit remote remove {name}"));
            }
            Workflow::Tag { name, id } => {
                self.verify_branch(name)?;
                let target = self.resolve(id)?;
                p.detail.push_str(&format!("\ngit tag {name} · {target}"));
                p.target_revision = Some(target);
            }
            Workflow::DeleteTag { name } | Workflow::PushTag { name, .. } => {
                self.verify_branch(name)?;
                let target = self.git(&["rev-parse", "--verify", &format!("refs/tags/{name}")])?;
                if let Workflow::PushTag { remote, .. } = flow {
                    let endpoint = self.endpoint(remote, true)?;
                    p.revision
                        .push_str(&self.with_input(&["hash-object", "--stdin"], &endpoint)?);
                    p.detail
                        .push_str(&format!("\ngit push {remote} refs/tags/{name}"));
                } else {
                    p.detail.push_str(&format!("\ngit tag -d {name}"));
                }
                p.target_revision = Some(target.trim().into());
                p.detail.push_str(&format!("\n{target}"));
            }
            Workflow::AddWorktree { path, from, branch } => {
                let dir = Path::new(path);
                let parent = dir
                    .parent()
                    .ok_or_else(|| invalid("Select a parent directory"))?;
                let parent = canonicalize_clean(parent).map_err(io)?;
                let name = dir
                    .file_name()
                    .and_then(|s| s.to_str())
                    .filter(|s| valid_path(s))
                    .ok_or_else(|| invalid("Invalid worktree name"))?;
                if !dir.is_absolute()
                    || parent.join(name) != dir
                    || dir.starts_with(canonicalize_clean(self.0).map_err(io)?)
                    || dir.try_exists().map_err(io)?
                    || parent.join(".git").exists()
                {
                    return Err(invalid(
                        "Choose a new worktree directory outside the current repository",
                    ));
                }
                let target = self.resolve(from)?;
                let branch_name = if let Some(name) = branch {
                    self.verify_branch(name)?;
                    name.as_str()
                } else {
                    self.verify_branch(from)?;
                    if !self.branches()?.contains(from) {
                        return Err(invalid("Create a new branch for this revision"));
                    }
                    from.as_str()
                };
                p.detail
                    .push_str(&format!("\n{path} · {branch_name}\n{from} · {target}"));
                p.target_revision = Some(target);
            }
            Workflow::RemoveWorktree { path } => {
                let item = self
                    .worktrees()?
                    .into_iter()
                    .find(|t| t.path == *path && t.removable)
                    .ok_or_else(|| invalid("Select a linked worktree"))?;
                let root = repository_root(Path::new(path))?;
                if canonicalize_clean(&root).map_err(io)? != Path::new(path)
                    || self.0.starts_with(&root)
                    || !Repository(&root)
                        .git(&[
                            "status",
                            "--porcelain",
                            "--ignored",
                            "--untracked-files=all",
                        ])?
                        .is_empty()
                {
                    return Err(invalid(
                        "Cannot remove a worktree containing edits, untracked or ignored files",
                    ));
                }
                // Git deletes the linked worktree's private gitdir, including its IDE shelves.
                if !Repository(&root).shelves()?.is_empty() {
                    return Err(invalid(
                        "Restore or drop shelved changes before removing this worktree",
                    ));
                }
                p.detail
                    .push_str(&format!("\ngit worktree remove {path}\n{}", item.revision));
                p.target_revision = Some(item.revision);
            }
            _ => return Err(invalid("Unknown management action")),
        }
        Ok(())
    }

    pub(super) fn apply_management(&self, flow: &Workflow, target: &str) -> CoreResult<String> {
        match flow {
            Workflow::SetRemote {
                previous,
                name,
                url,
                fetch,
            } => {
                if let Some(old) = previous {
                    if old != name {
                        self.git(&["remote", "rename", old, name])?;
                    }
                    self.git(&["remote", "set-url", name, url])?;
                } else {
                    self.git(&["remote", "add", name, url])?;
                }
                if *fetch {
                    self.transfer(&["fetch", "--no-recurse-submodules", "--no-prune", "--", name])?;
                }
                Ok(String::new())
            }
            Workflow::RemoveRemote { name } => self.git(&["remote", "remove", name]),
            Workflow::Tag { name, .. } => self.git(&["tag", "--", name, target]),
            Workflow::DeleteTag { name } => {
                self.git(&["update-ref", "-d", &format!("refs/tags/{name}"), target])
            }
            Workflow::PushTag { name, remote } => self.transfer(&[
                "push",
                "--porcelain",
                "--no-follow-tags",
                "--recurse-submodules=no",
                "--",
                remote,
                &format!("{target}:refs/tags/{name}"),
            ]),
            Workflow::AddWorktree { path, from, branch } => {
                if let Some(branch) = branch {
                    self.git(&["worktree", "add", "-b", branch, "--", path, target])
                } else {
                    self.git(&["worktree", "add", "--", path, from])
                }
            }
            Workflow::RemoveWorktree { path } => self.git(&["worktree", "remove", "--", path]),
            _ => Err(invalid("Unknown management operation")),
        }
    }
}
