//! Native branch workflows. Pin the endpoint, local object and lease to
//! the review so background fetches cannot silently relax a force push.
use super::*;
use open_deveco_core::plugin::vcs::PushTarget;
use sha2::{Digest, Sha256};

impl Repository<'_> {
    pub(super) fn push_target(&self, source: Option<&str>) -> CoreResult<Snapshot> {
        let branches = self.branches()?;
        let source = match source {
            Some(name) => name.to_owned(),
            None => self.branch()?,
        };
        if !branches.contains(&source) {
            return Err(invalid("Select a local branch to push"));
        }
        let remotes = self.remotes()?;
        let local = format!("refs/heads/{source}");
        let upstream = self.git(&[
            "for-each-ref",
            "--format=%(refname)%00%(upstream:remotename)%00%(upstream:remoteref)",
            &local,
        ])?;
        let tracking = upstream
            .lines()
            .filter_map(|line| line.split_once('\0'))
            .find_map(|(name, value)| (name == local).then_some(value))
            .and_then(|value| value.split_once('\0'))
            .and_then(|(remote, reference)| Some((remote, reference.strip_prefix("refs/heads/")?)));
        let (remote, branch) = tracking.unwrap_or_else(|| {
            let remote = remotes
                .iter()
                .find(|item| item.name == "origin")
                .or_else(|| remotes.first())
                .map_or("", |item| item.name.as_str());
            (remote, &source)
        });
        Ok(Snapshot::PushTarget {
            target: PushTarget {
                source: source.clone(),
                remote: remote.into(),
                branch: branch.into(),
                set_upstream: tracking.is_none(),
                force_with_lease: false,
            },
            branches,
            remotes,
        })
    }

    pub(super) fn push_up_to_target(&self, id: &str) -> CoreResult<Snapshot> {
        let commit = self.resolve(id)?;
        let branches = self.branches()?;
        let remotes = self.remotes()?;
        let current = self.branch()?;
        let local_tracking = if branches.contains(&current) {
            let local = format!("refs/heads/{current}");
            let upstream = self.git(&[
                "for-each-ref",
                "--format=%(refname)%00%(upstream:remotename)%00%(upstream:remoteref)",
                &local,
            ])?;
            upstream
                .lines()
                .filter_map(|line| line.split_once('\0'))
                .find_map(|(name, value)| (name == local).then_some(value))
                .and_then(|value| value.split_once('\0'))
                .and_then(|(remote, reference)| {
                    Some((
                        remote.to_owned(),
                        reference.strip_prefix("refs/heads/")?.to_owned(),
                    ))
                })
        } else {
            None
        };
        let (remote, branch) = local_tracking.unwrap_or_else(|| {
            let remote = remotes
                .iter()
                .find(|item| item.name == "origin")
                .or_else(|| remotes.first())
                .map_or("", |item| item.name.as_str())
                .to_owned();
            let branch = if current.starts_with("HEAD (") {
                "HEAD".to_owned()
            } else {
                current.clone()
            };
            (remote, branch)
        });
        if remote.is_empty() {
            return Err(invalid("Configure a Git remote first"));
        }
        Ok(Snapshot::PushTarget {
            target: PushTarget {
                source: commit,
                remote,
                branch,
                set_upstream: false,
                force_with_lease: false,
            },
            branches,
            remotes,
        })
    }

    fn pin_destination(
        &self,
        plan: &mut Preview,
        remote: &str,
        branch: &str,
        lease: bool,
    ) -> CoreResult<()> {
        self.verify_branch(branch)?;
        let endpoint = self.endpoint(remote, true)?;
        let mirror = self.run(&[
            "config",
            "--bool",
            "--get",
            &format!("remote.{remote}.mirror"),
        ])?;
        if mirror.exit_code != Some(1) && (!mirror.success() || mirror.stdout.trim() != "false") {
            return Err(invalid("Select a non-mirror remote"));
        }
        plan.revision
            .push_str(&format!("\n{:x}", Sha256::digest(endpoint)));
        if lease {
            let hash = self
                .resolve(&format!("refs/remotes/{remote}/{branch}"))
                .map_err(|_| invalid("Fetch the remote branch before replacing or deleting it"))?;
            plan.detail
                .push_str(&format!("\n--force-with-lease=refs/heads/{branch}:{hash}"));
            plan.target_revision = Some(hash);
        }
        Ok(())
    }

    pub(super) fn review_branch(&self, flow: &Workflow, plan: &mut Preview) -> CoreResult<()> {
        match flow {
            Workflow::Push(target) => {
                self.verify_branch(&target.source)?;
                let id = self.resolve(&format!("refs/heads/{}", target.source))?;
                plan.detail = format!(
                    "{} · {id} → {}/{}",
                    target.source, target.remote, target.branch
                );
                if target.set_upstream {
                    plan.detail.push_str("\n--set-upstream");
                }
                self.pin_destination(
                    plan,
                    &target.remote,
                    &target.branch,
                    target.force_with_lease,
                )?;
            }
            Workflow::DeleteRemoteBranch { remote, branch } => {
                plan.detail = format!("git push --delete {remote} {branch}");
                self.pin_destination(plan, remote, branch, true)?;
            }
            Workflow::FetchAll => {
                let remotes = self.remotes()?;
                if remotes.is_empty() {
                    return Err(invalid("Configure a Git remote first"));
                }
                plan.detail = "git fetch --all --prune".into();
                for remote in remotes {
                    let endpoint = self.endpoint(&remote.name, false)?;
                    plan.revision
                        .push_str(&format!("\n{:x}", Sha256::digest(endpoint)));
                    plan.detail.push_str(&format!("\n{}", remote.name));
                }
            }
            Workflow::CreateBranchFrom { id, name, checkout } => {
                self.verify_branch(name)?;
                if self.branches()?.contains(name) {
                    return Err(invalid("Branch already exists"));
                }
                let target = self.resolve(id)?;
                if *checkout {
                    self.idle_checkout()?;
                    if !self.status()?.is_empty() {
                        return Err(invalid("Commit or stash local changes first"));
                    }
                    plan.detail = format!("git checkout -b {name} {target}");
                    plan.revision.push_str(&self.worktree_snapshot()?);
                } else {
                    plan.detail = format!("git branch {name} {target}");
                }
                plan.revision.push_str(&format!("\n{name}\n{target}"));
                plan.target_revision = Some(target);
            }
            Workflow::CheckoutRebase { branch, onto } => {
                self.idle_checkout()?;
                if !self.status()?.is_empty() {
                    return Err(invalid("Commit or stash local changes first"));
                }
                let current = self.current_branch()?;
                if onto != &current {
                    return Err(invalid("Current branch changed. Open the action again."));
                }
                let onto_id = self.resolve(onto)?;
                let branches = self.branches()?;
                let (local, target_id, track) = if branches.contains(branch) {
                    self.verify_branch(branch)?;
                    if branch == &current {
                        return Err(invalid("Select a different local branch"));
                    }
                    let target = self.resolve(&format!("refs/heads/{branch}"))?;
                    (branch.clone(), target, None)
                } else {
                    self.verify_branch(branch)?;
                    let target = self
                        .resolve(&format!("refs/remotes/{branch}"))
                        .map_err(|_| invalid("Select a local or remote branch"))?;
                    let local = branch
                        .split_once('/')
                        .map(|(_, name)| name.to_owned())
                        .ok_or_else(|| invalid("Select a local or remote branch"))?;
                    self.verify_branch(&local)?;
                    if branches.contains(&local) {
                        return Err(invalid("Branch already exists"));
                    }
                    (local, target, Some(branch.clone()))
                };
                let range = format!("{onto_id}..{target_id}");
                let commits = self.git(&[
                    "log",
                    "--no-show-signature",
                    "--format=%H  %s",
                    &range,
                    "--",
                ])?;
                let stat = self.git(&[
                    "diff",
                    "--no-ext-diff",
                    "--no-textconv",
                    "--stat",
                    &onto_id,
                    &target_id,
                    "--",
                ])?;
                if let Some(remote) = &track {
                    plan.detail.push_str(&format!(
                        "\ngit checkout --track -b {local} refs/remotes/{remote}"
                    ));
                }
                plan.detail.push_str(&format!(
                    "\ngit rebase {onto_id} {local}\n{onto} · {onto_id}\n{range}\n\n{commits}{stat}"
                ));
                plan.revision
                    .push_str(&format!("\n{current}\n{onto_id}\n{target_id}\n{local}"));
                plan.revision.push_str(&self.worktree_snapshot()?);
                plan.target_revision = Some(onto_id);
                plan.patch = Some(stat);
            }
            Workflow::MergeRef { source, target } => {
                self.idle_checkout()?;
                if !self.status()?.is_empty() {
                    return Err(invalid("Commit or stash local changes first"));
                }
                let current = self.current_branch()?;
                if target != &current {
                    return Err(invalid("Current branch changed. Open the action again."));
                }
                self.verify_branch(target)?;
                let source_id = self.resolve(source)?;
                let head = self.resolve(&format!("refs/heads/{current}"))?;
                let (summary, patch) =
                    self.merge_review(&head, &current, source, &source_id, true)?;
                plan.detail.push_str(&format!("\n{summary}"));
                plan.revision
                    .push_str(&format!("\n{current}\n{head}\n{source_id}\n"));
                plan.revision.push_str(&self.worktree_snapshot()?);
                plan.target_revision = Some(source_id);
                plan.patch = Some(patch);
            }
            Workflow::UpdateBranch { branch } => {
                self.idle_checkout()?;
                self.verify_branch(branch)?;
                let current = self.branch()?;
                if branch == &current {
                    return Err(invalid("Use Update for the current branch"));
                }
                if !self.branches()?.contains(branch) {
                    return Err(invalid("Select a local branch to update"));
                }
                let local = format!("refs/heads/{branch}");
                let configured = self.git(&[
                    "for-each-ref",
                    "--format=%(refname)%00%(upstream:remotename)%00%(upstream:remoteref)",
                    &local,
                ])?;
                let (remote, reference) = configured
                    .lines()
                    .filter_map(|line| line.split_once('\0'))
                    .find_map(|(name, value)| (name == local).then_some(value))
                    .and_then(|value| value.split_once('\0'))
                    .ok_or_else(|| invalid("Tracked branch is not configured"))?;
                if remote.is_empty() || reference.is_empty() {
                    return Err(invalid("Tracked branch is not configured"));
                }
                let branch_ref = reference
                    .strip_prefix("refs/heads/")
                    .ok_or_else(|| invalid("Invalid upstream branch"))?;
                self.verify_branch(branch_ref)?;
                let endpoint = self.endpoint(remote, false)?;
                let refs = self.transfer(&["ls-remote", "--refs", "--", remote, reference])?;
                let remote_id = refs
                    .lines()
                    .filter_map(|s| s.split_once('\t'))
                    .find_map(|(id, r)| (r == reference).then_some(id))
                    .filter(|id| {
                        matches!(id.len(), 40 | 64) && id.bytes().all(|b| b.is_ascii_hexdigit())
                    })
                    .ok_or_else(|| invalid("Upstream branch not found"))?;
                let local_id = self.resolve(&local)?;
                let check = self.run(&["merge-base", "--is-ancestor", &local_id, remote_id])?;
                if check.exit_code != Some(0) {
                    return Err(invalid(
                        "Only fast-forward updates are supported for another branch",
                    ));
                }
                plan.revision.push_str(&format!(
                    "\n{branch}\n{local_id}\n{remote_id}\n{:x}",
                    Sha256::digest(endpoint)
                ));
                plan.detail = format!("{remote} · {reference}\n{branch}: {local_id} → {remote_id}");
                plan.target_revision = Some(remote_id.to_owned());
            }
            Workflow::FetchRemote { remote } => {
                let endpoint = self.endpoint(remote, false)?;
                plan.revision
                    .push_str(&format!("\n{:x}", Sha256::digest(endpoint)));
                plan.detail = format!("git fetch --prune -- {remote}");
            }
            Workflow::RenameBranch { name, .. } | Workflow::ForceDeleteBranch { name } => {
                self.idle_checkout()?;
                self.verify_branch(name)?;
                let id = self.resolve(&format!("refs/heads/{name}"))?;
                if let Workflow::RenameBranch { new_name, .. } = flow {
                    self.verify_branch(new_name)?;
                    if self.branches()?.contains(new_name) {
                        return Err(invalid("Branch already exists"));
                    }
                    plan.detail = format!("git branch -m {name} {new_name}\n{id}");
                } else {
                    if name == &self.branch()? {
                        return Err(invalid("Select a different local branch"));
                    }
                    let unmerged = self.git(&[
                        "log",
                        "--no-show-signature",
                        "--oneline",
                        &format!("HEAD..{id}"),
                        "--",
                    ])?;
                    plan.detail = format!("git branch -D {name}\n{id}\n{unmerged}");
                }
                plan.target_revision = Some(id);
            }
            Workflow::UpdateSubmodules => {
                self.idle_checkout()?;
                let status = self.git(&["submodule", "status", "--recursive"])?;
                if status.trim().is_empty() {
                    return Err(invalid("No Git submodules"));
                }
                plan.detail =
                    format!("git submodule update --init --recursive --checkout\n{status}");
                plan.revision.push_str(&self.git(&[
                    "ls-files",
                    "--stage",
                    "-z",
                    "--",
                    ".gitmodules",
                ])?);
                plan.revision.push_str(&self.git(&[
                    "hash-object",
                    "--no-filters",
                    "--",
                    ".gitmodules",
                ])?);
                plan.revision
                    .push_str(&self.git(&["submodule", "status", "--cached"])?);
            }
            _ => return Err(invalid("Invalid branch operation")),
        }
        Ok(())
    }

    pub(super) fn apply_branch(&self, flow: &Workflow, plan: &Preview) -> CoreResult<String> {
        match flow {
            Workflow::Push(_) | Workflow::DeleteRemoteBranch { .. } => {
                let mut args = vec![
                    "push",
                    "--porcelain",
                    "--no-follow-tags",
                    "--recurse-submodules=no",
                ];
                let (remote, branch, source) = match flow {
                    Workflow::Push(target) => {
                        if target.set_upstream {
                            args.push("--set-upstream");
                        }
                        (
                            &target.remote,
                            &target.branch,
                            format!("refs/heads/{}", target.source),
                        )
                    }
                    Workflow::DeleteRemoteBranch { remote, branch } => {
                        (remote, branch, String::new())
                    }
                    _ => unreachable!(),
                };
                let lease;
                if let Some(expected) = &plan.target_revision {
                    lease = format!("--force-with-lease=refs/heads/{branch}:{expected}");
                    args.push(&lease);
                }
                let spec = format!("{source}:refs/heads/{branch}");
                args.extend(["--", remote.as_str(), &spec]);
                self.transfer(&args)
            }
            Workflow::FetchAll => {
                self.transfer(&["fetch", "--all", "--prune", "--no-recurse-submodules"])
            }
            Workflow::CreateBranchFrom { name, checkout, .. } => {
                let target = plan
                    .target_revision
                    .as_deref()
                    .ok_or_else(|| invalid("Missing branch revision"))?;
                if *checkout {
                    self.git(&[
                        "checkout",
                        "--no-overwrite-ignore",
                        "--no-recurse-submodules",
                        "-b",
                        name,
                        target,
                        "--",
                    ])
                } else {
                    self.git(&["branch", name, target])
                }
            }
            Workflow::CheckoutRebase { branch, .. } => {
                let onto = plan
                    .target_revision
                    .as_deref()
                    .ok_or_else(|| invalid("Missing rebase target"))?;
                let branches = self.branches()?;
                let local = if branches.contains(branch) {
                    branch.clone()
                } else {
                    let local = branch
                        .split_once('/')
                        .map(|(_, name)| name.to_owned())
                        .ok_or_else(|| invalid("Select a local or remote branch"))?;
                    self.git(&[
                        "checkout",
                        "--no-overwrite-ignore",
                        "--no-recurse-submodules",
                        "--track",
                        "-b",
                        &local,
                        &format!("refs/remotes/{branch}"),
                        "--",
                    ])?;
                    local
                };
                self.run_history(&["rebase", "--no-autostash", "--no-update-refs", onto, &local])
            }
            Workflow::MergeRef { .. } => {
                let target = plan
                    .target_revision
                    .as_deref()
                    .ok_or_else(|| invalid("Missing merge target"))?;
                let head = self.head()?;
                if self
                    .run(&["merge-base", "--is-ancestor", &head, target])?
                    .success()
                {
                    self.fast_forward(target)
                } else {
                    self.start_merge(target)
                }
            }
            Workflow::UpdateBranch { branch } => {
                let new = plan
                    .target_revision
                    .as_deref()
                    .ok_or_else(|| invalid("Missing update target"))?;
                let local = format!("refs/heads/{branch}");
                let configured = self.git(&[
                    "for-each-ref",
                    "--format=%(refname)%00%(upstream:remotename)%00%(upstream:remoteref)",
                    &local,
                ])?;
                let (remote, reference) = configured
                    .lines()
                    .filter_map(|line| line.split_once('\0'))
                    .find_map(|(name, value)| (name == local).then_some(value))
                    .and_then(|value| value.split_once('\0'))
                    .ok_or_else(|| invalid("Tracked branch is not configured"))?;
                let refs = self.transfer(&["ls-remote", "--refs", "--", remote, reference])?;
                let current = refs
                    .lines()
                    .filter_map(|s| s.split_once('\t'))
                    .find_map(|(id, r)| (r == reference).then_some(id));
                if current != Some(new) {
                    return Err(invalid("Upstream branch changed. Review again."));
                }
                let old = self.resolve(&local)?;
                if !self
                    .run(&["merge-base", "--is-ancestor", &old, new])?
                    .success()
                {
                    return Err(invalid("Local branch moved. Review again."));
                }
                self.transfer(&[
                    "fetch",
                    "--no-recurse-submodules",
                    "--no-tags",
                    "--no-prune",
                    "--",
                    remote,
                    &format!("{reference}:{local}"),
                ])?;
                Ok(String::new())
            }
            Workflow::FetchRemote { remote } => {
                self.transfer(&["fetch", "--no-recurse-submodules", "--prune", "--", remote])
            }
            Workflow::RenameBranch { name, new_name } => {
                self.git(&["branch", "-m", "--", name, new_name])
            }
            Workflow::ForceDeleteBranch { name } => self.git(&["branch", "-D", "--", name]),
            // Do not opt into file:// or command transports for URLs from .gitmodules.
            Workflow::UpdateSubmodules => self.transfer(&[
                "-c",
                "protocol.file.allow=never",
                "submodule",
                "update",
                "--init",
                "--recursive",
                "--checkout",
            ]),
            _ => Err(invalid("Invalid branch operation")),
        }
    }
}
