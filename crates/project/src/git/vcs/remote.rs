//! Only synchronize the configured upstream (or the same branch on origin).
//! Never display URLs or send them across the extension boundary.
use super::super::{GIT_CLONE_TIMEOUT, OPTIONS, run_cancellable};
use super::*;
use open_deveco_core::PullStrategy;
use open_deveco_core::plugin::vcs::Preview;

struct Upstream {
    remote: String,
    reference: String,
    endpoint: String,
}

impl Repository<'_> {
    fn upstream(&self, push: bool) -> CoreResult<Upstream> {
        let branch = self.git(&["branch", "--show-current"])?;
        let branch = branch.trim();
        self.verify_branch(branch)?;
        let local = format!("refs/heads/{branch}");
        let configured = self.git(&[
            "for-each-ref",
            "--format=%(upstream:remotename)%00%(upstream:remoteref)",
            &local,
        ])?;
        let (remote, reference) = configured
            .trim_end()
            .split_once('\0')
            .filter(|(r, _)| !r.is_empty())
            .unwrap_or(("origin", &local));
        if remote.starts_with('-')
            || remote == "."
            || remote
                .chars()
                .any(|c| !c.is_ascii_alphanumeric() && !"-_./".contains(c))
        {
            return Err(invalid("Select a named Git remote"));
        }
        self.verify_branch(
            reference
                .strip_prefix("refs/heads/")
                .ok_or_else(|| invalid("Invalid upstream branch"))?,
        )?;
        let mut args = vec!["remote", "get-url", "--all"];
        if push {
            args.push("--push");
        }
        args.push(remote);
        let urls = self
            .git(&args)
            .map_err(|_| invalid("Configure the branch upstream or an origin remote first"))?;
        if urls.lines().count() != 1 || urls.trim().is_empty() {
            return Err(invalid("Select a remote with one endpoint"));
        }
        let endpoint = self.with_input(&["hash-object", "--stdin"], &urls)?;
        Ok(Upstream {
            remote: remote.into(),
            reference: reference.into(),
            endpoint,
        })
    }

    pub(super) fn transfer(&self, args: &[&str]) -> CoreResult<String> {
        let options = [
            "-c",
            "protocol.allow=never",
            "-c",
            "protocol.https.allow=always",
            "-c",
            "protocol.http.allow=always",
            "-c",
            "protocol.ssh.allow=always",
            "-c",
            "protocol.file.allow=always",
        ];
        let task = OPTIONS.with_borrow(|o| o.task.clone());
        if let Some(task) = &task {
            task.check()?;
        }
        let output = run_cancellable(
            Some(self.0),
            options.iter().chain(args),
            GIT_CLONE_TIMEOUT,
            Some(MAX_BYTES),
            None,
            task.as_ref().map(|t| t.flag()),
        )?;
        if output.success() {
            return Ok(output.stdout);
        }
        // stderr can include embedded credentials, query parameters or server output.
        let message = output.stderr.to_ascii_lowercase();
        let reason = if [
            "authenticat",
            "permission denied",
            "could not read username",
            "403",
            "401",
            "publickey",
        ]
        .iter()
        .any(|s| message.contains(s))
        {
            "Git authentication failed. Check your credential helper or SSH agent."
        } else if message.contains("rejected") || message.contains("non-fast-forward") {
            "Git rejected the update. Fetch and review the upstream history."
        } else {
            "Git transfer failed. Check the remote, branch, network and access permissions."
        };
        Err(CoreError::ProcessFailed(reason.into()))
    }

    fn pull_strategy(&self) -> CoreResult<PullStrategy> {
        let selected = OPTIONS.with_borrow(|o| o.pull);
        if selected != PullStrategy::Configured {
            return Ok(selected);
        }
        let config = |key: &str| -> CoreResult<String> {
            let out = self.run(&["config", "--get", key])?;
            match out.exit_code {
                Some(0) => Ok(out.stdout.trim().to_lowercase()),
                Some(1) => Ok(String::new()),
                _ => Err(invalid("Invalid Git pull configuration")),
            }
        };
        if config("pull.ff")? == "only" {
            return Ok(PullStrategy::FastForward);
        }
        let branch = self.git(&["branch", "--show-current"])?;
        let mut rebase = config(&format!("branch.{}.rebase", branch.trim()))?;
        if rebase.is_empty() {
            rebase = config("pull.rebase")?;
        }
        match rebase.as_str() {
            "true" | "yes" | "1" | "on" => Ok(PullStrategy::Rebase),
            "false" | "no" | "0" | "off" => Ok(PullStrategy::Merge),
            "" => Ok(PullStrategy::FastForward),
            _ => Err(invalid("Select a supported pull strategy in Settings")),
        }
    }

    pub(super) fn review_remote(
        &self,
        op: &Operation,
        head: &str,
        dirty: bool,
        revision: &mut String,
        target: &mut Option<String>,
    ) -> CoreResult<String> {
        let Upstream {
            remote,
            reference,
            endpoint,
        } = self.upstream(matches!(op, Operation::Push))?;
        let strategy =
            if let Operation::Workflow(open_deveco_core::plugin::vcs::Workflow::Update {
                strategy,
            }) = op
            {
                if !matches!(strategy, PullStrategy::Merge | PullStrategy::Rebase) {
                    return Err(invalid("Choose merge or rebase"));
                }
                Some(*strategy)
            } else if matches!(op, Operation::Pull) {
                Some(self.pull_strategy()?)
            } else {
                None
            };
        if let Some(mode) = strategy {
            revision.push_str(&format!("{mode:?}\n"));
        }
        revision.push_str(&endpoint);
        if matches!(op, Operation::Fetch) {
            return Ok(remote);
        }
        if head.is_empty() {
            return Err(invalid("Commit the initial revision first"));
        }
        if matches!(op, Operation::Push) {
            return Ok(format!("{head} → {remote} · {reference}"));
        }
        self.idle_checkout()?;
        if dirty && !matches!(op, Operation::Workflow(_)) {
            return Err(invalid("Pull requires a clean working tree"));
        }
        let refs = self.transfer(&["ls-remote", "--refs", "--", &remote, &reference])?;
        let id = refs
            .lines()
            .filter_map(|s| s.split_once('\t'))
            .find_map(|(id, r)| (r == reference).then_some(id))
            .filter(|id| matches!(id.len(), 40 | 64) && id.bytes().all(|b| b.is_ascii_hexdigit()))
            .ok_or_else(|| invalid("Upstream branch not found"))?;
        *target = Some(id.to_owned());
        let mode = strategy.ok_or_else(|| invalid("Expected pull operation"))?;
        Ok(format!("{remote} · {reference} · {mode:?}\n{head} → {id}"))
    }

    pub(super) fn synchronize(&self, plan: &Preview, head: &str) -> CoreResult<String> {
        let push = matches!(plan.operation, Operation::Push);
        let Upstream {
            remote,
            reference,
            endpoint,
        } = self.upstream(push)?;
        if !plan.revision.ends_with(&endpoint) {
            return Err(invalid("Git remote changed"));
        }
        match plan.operation {
            Operation::Fetch => {
                self.transfer(&[
                    "fetch",
                    "--no-recurse-submodules",
                    "--no-prune",
                    "--",
                    &remote,
                ])?;
            }
            Operation::Push => {
                self.transfer(&[
                    "push",
                    "--porcelain",
                    "--no-follow-tags",
                    "--recurse-submodules=no",
                    "--",
                    &remote,
                    &format!("{head}:{reference}"),
                ])?;
            }
            Operation::Pull | Operation::Workflow(_) => {
                self.transfer(&[
                    "fetch",
                    "--no-recurse-submodules",
                    "--no-tags",
                    "--no-prune",
                    "--",
                    &remote,
                    &reference,
                ])?;
                let oid = self.git(&["rev-parse", "--verify", "FETCH_HEAD"])?;
                // Check again after the network request, before Git creates an autostash.
                let strategy =
                    if let Operation::Workflow(open_deveco_core::plugin::vcs::Workflow::Update {
                        strategy,
                    }) = &plan.operation
                    {
                        Some(*strategy)
                    } else {
                        None
                    };
                if strategy.is_some()
                    && !plan
                        .revision
                        .contains(&format!("\nautostash={}\n", self.worktree_snapshot()?))
                {
                    return Err(invalid("Local edits changed while fetching. Review again."));
                }
                if Some(oid.trim()) != plan.target_revision.as_deref()
                    || self.head()? != head
                    || (strategy.is_none() && !self.status()?.is_empty())
                {
                    return Err(invalid("Pull target or checkout changed. Review again."));
                }
                let mode = match strategy {
                    Some(s) => s,
                    None => self.pull_strategy()?,
                };
                // A network transfer can stop. Once local integration starts,
                // never kill Git between an autostash and its restoration.
                if let Some(task) = OPTIONS.with_borrow(|o| o.task.clone()) {
                    task.begin_finalization()?;
                }
                let stash = if strategy.is_some() {
                    "--autostash"
                } else {
                    "--no-autostash"
                };
                if !plan.revision.ends_with(&format!("{mode:?}\n{endpoint}")) {
                    return Err(invalid("Pull strategy changed. Review again."));
                }
                let target = oid.trim();
                return match mode {
                    PullStrategy::Merge => self.run_history(&[
                        "merge",
                        "--ff",
                        "--no-squash",
                        "--no-edit",
                        stash,
                        "--no-overwrite-ignore",
                        target,
                    ]),
                    PullStrategy::Rebase => {
                        self.run_history(&["rebase", stash, "--no-update-refs", target])
                    }
                    PullStrategy::FastForward => self.fast_forward(target),
                    PullStrategy::Configured => Err(invalid("Unresolved Git configuration")),
                };
            }
            _ => return Err(invalid("Unknown sync operation")),
        }
        Ok(String::new())
    }
}
