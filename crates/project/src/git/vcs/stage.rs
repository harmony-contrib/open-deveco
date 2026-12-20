//! Native checkbox changes are one reviewed index transaction. Never pass a
//! directory, glob or implicit "all" pathspec, even for the group checkbox.
use super::*;
use std::collections::{BTreeMap, BTreeSet};

fn paths(changes: &[VcsChange]) -> impl Iterator<Item = &str> {
    changes.iter().flat_map(|change| {
        // Restoring a rename also restores its source. A copy's source is
        // independent and may have a separate staged edit.
        std::iter::once(change.path.as_str()).chain(
            change
                .previous
                .as_deref()
                .filter(|_| change.status == ChangeKind::Renamed),
        )
    })
}

impl Repository<'_> {
    pub(super) fn review_group(
        &self,
        selected: &[VcsChange],
        current: &[VcsChange],
        revision: &mut String,
    ) -> CoreResult<()> {
        let staged = selected
            .first()
            .ok_or_else(|| invalid("No changes selected"))?
            .staged;
        let mut live = current
            .iter()
            .filter(|c| c.staged == staged && c.status != ChangeKind::Conflicted)
            .map(|c| (c.path.as_str(), c))
            .collect::<BTreeMap<_, _>>();
        if selected
            .iter()
            .any(|c| live.remove(c.path.as_str()) != Some(c))
        {
            return Err(invalid("Selected change is no longer available"));
        }
        let mut unique = BTreeSet::new();
        let mut worktree = Vec::new();
        for path in paths(selected) {
            self.check_path(path)?;
            if !unique.insert(path) {
                return Err(invalid("Overlapping paths in Git selection"));
            }
            // A tracked path may have acquired a nested checkout since
            // discovery. Never stage its contents from the outer repository.
            if Path::new(path).ancestors().skip(1).any(|parent| {
                !parent.as_os_str().is_empty() && self.0.join(parent).join(".git").exists()
            }) {
                return Err(invalid("Select files from one Git repository"));
            }
            if !staged {
                match self.0.join(path).metadata() {
                    Ok(meta) if meta.is_file() => {
                        // Git records the owner executable bit separately from
                        // the blob id. A chmod must invalidate a pending plan.
                        #[cfg(unix)]
                        {
                            use std::os::unix::fs::PermissionsExt;
                            revision.push(if meta.permissions().mode() & 0o100 == 0 {
                                '-'
                            } else {
                                'x'
                            });
                        }
                        worktree.push(path);
                    }
                    Ok(_) => return Err(invalid("Only regular files can be staged")),
                    Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
                    Err(err) => return Err(invalid(&err.to_string())),
                }
            }
        }
        self.snapshot_files(&["ls-files", "--stage", "-z", "--"], unique, revision)?;
        self.snapshot_files(&["hash-object", "--no-filters", "--"], worktree, revision)
    }

    // Bound argument length on Windows without spawning two commands per row.
    // Only reads are chunked. The actual index update always uses one process.
    fn snapshot_files<'a>(
        &self,
        command: &[&'a str],
        files: impl IntoIterator<Item = &'a str>,
        revision: &mut String,
    ) -> CoreResult<()> {
        let mut args = command.to_vec();
        let mut bytes = 0;
        for path in files {
            args.push(path);
            bytes += path.len() + 3;
            if bytes >= 8192 {
                revision.push_str(&self.git(&args)?);
                args.truncate(command.len());
                bytes = 0;
            }
        }
        if args.len() > command.len() {
            revision.push_str(&self.git(&args)?);
        }
        Ok(())
    }

    pub(super) fn apply_group(&self, changes: &[VcsChange], head: &str) -> CoreResult<String> {
        // The same selection was just checked under the write lock.
        let mut args = if !changes[0].staged {
            vec!["add"]
        } else if head.is_empty() {
            vec!["rm", "--cached", "-q"]
        } else {
            vec!["restore", "--staged"]
        };
        args.extend(["--pathspec-from-file=-", "--pathspec-file-nul"]);
        let mut input = String::new();
        for path in paths(changes) {
            input.push_str(path);
            input.push('\0');
        }
        self.with_input(&args, &input)
    }
}
