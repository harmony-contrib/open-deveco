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
