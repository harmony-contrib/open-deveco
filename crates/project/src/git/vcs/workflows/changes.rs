//! Shelf entries live under the worktree's own Git metadata. They never
//! participate in the shared stash reflog and do not change the index.
use super::*;
use open_deveco_core::path::canonicalize_clean;
use std::{
    fs,
    io::{Read, Write},
    path::PathBuf,
};

const MAX_MESSAGE_BYTES: usize = 1024;

fn read_file(file: &Path, limit: usize) -> CoreResult<String> {
    if !file.symlink_metadata().map_err(io)?.is_file() {
        return Err(invalid("Select a regular file"));
    }
    let mut text = String::new();
    fs::File::open(file)
        .map_err(io)?
        .take(limit as u64 + 1)
        .read_to_string(&mut text)
        .map_err(io)?;
    if text.len() > limit || text.contains('\0') {
        return Err(invalid("Select UTF-8 text within the review limit"));
    }
    Ok(text)
}

fn create_file(file: &Path, data: &str) -> CoreResult<()> {
    let mut handle = fs::File::create_new(file).map_err(io)?;
    handle
        .write_all(data.as_bytes())
        .and_then(|()| handle.sync_all())
        .map_err(io)
}

fn check_message(message: &str) -> CoreResult<()> {
    if message.len() > MAX_MESSAGE_BYTES || message.chars().any(char::is_control) {
        return Err(invalid("Enter a short, single-line description"));
    }
    Ok(())
}

impl Repository<'_> {
    pub(super) fn stashes(&self) -> CoreResult<Vec<SavedChange>> {
        self.git(&["stash", "list", "--format=%H%x00%gs", "--no-show-signature"])?
            .lines()
            .map(|line| {
                let (id, title) = line
                    .split_once('\0')
                    .ok_or_else(|| invalid("Invalid Git stash"))?;
                Ok(SavedChange {
                    id: id.into(),
                    title: title.into(),
                })
            })
            .collect()
    }

    fn shelf_dir(&self) -> CoreResult<PathBuf> {
        let dir = PathBuf::from(self.git(&["rev-parse", "--absolute-git-dir"])?.trim_end())
            .join("open-deveco-shelf");
        if dir.try_exists().map_err(io)? && !dir.symlink_metadata().map_err(io)?.is_dir() {
            return Err(invalid("Invalid shelf directory"));
        }
        Ok(dir)
    }

    fn shelf_path(&self, id: &str) -> CoreResult<PathBuf> {
        if id.is_empty() || !id.bytes().all(|b| b.is_ascii_digit()) {
            return Err(invalid("Invalid shelf ID"));
        }
        Ok(self.shelf_dir()?.join(format!("{id}.patch")))
    }

    pub(super) fn shelves(&self) -> CoreResult<Vec<SavedChange>> {
        let dir = self.shelf_dir()?;
        if !dir.try_exists().map_err(io)? {
            return Ok(vec![]);
        }
        let mut items = Vec::new();
        for entry in fs::read_dir(dir).map_err(io)? {
            let path = entry.map_err(io)?.path();
            if path.extension().and_then(|p| p.to_str()) != Some("patch") {
                continue;
            }
            let id = path
                .file_stem()
                .and_then(|s| s.to_str())
                .ok_or_else(|| invalid("Invalid shelf name"))?;
            let mut title = String::new();
            let file = self.shelf_path(id)?;
            if !file.symlink_metadata().map_err(io)?.is_file() {
                return Err(invalid("Invalid shelf file"));
            }
            use std::io::BufRead;
            std::io::BufReader::new(
                fs::File::open(file)
                    .map_err(io)?
                    .take(MAX_MESSAGE_BYTES as u64 + 2),
            )
            .read_line(&mut title)
            .map_err(io)?;
            items.push(SavedChange {
                id: id.into(),
                title: title.trim_end().into(),
            });
        }
        items.sort_by(|a, b| b.id.cmp(&a.id));
        Ok(items)
    }

    pub(super) fn saved_diff(&self, shelf: bool, id: &str) -> CoreResult<(String, String)> {
        if shelf {
            // The one-line title is shelf metadata, outside Git's patch budget.
            let text = read_file(&self.shelf_path(id)?, MAX_BYTES + MAX_MESSAGE_BYTES + 1)?;
            let (title, patch) = text
                .split_once('\n')
                .ok_or_else(|| invalid("Invalid shelf entry"))?;
            check_message(title)?;
            if patch.len() > MAX_BYTES {
                return Err(invalid("Patch exceeds review limit"));
            }
            return Ok((title.into(), patch.into()));
        }
        let index = self
            .stashes()?
            .iter()
            .position(|item| item.id == id)
            .ok_or_else(|| invalid("Stash no longer exists"))?;
        let name = format!("stash@{{{index}}}");
        Ok((
            name.clone(),
            self.git(&[
                "stash",
                "show",
                "--no-color",
                "--no-ext-diff",
                "--no-textconv",
                "--patch",
                "--binary",
                "--include-untracked",
                &name,
            ])?,
        ))
    }

    fn selected_patch(
        &self,
        changes: &[VcsChange],
        paths: &[String],
        shelf: bool,
    ) -> CoreResult<String> {
        if paths.is_empty() || paths.len() > MAX_CHANGES {
            return Err(invalid("Select files to review"));
        }
        let mut untracked = Vec::new();
        let mut args = vec![
            "diff",
            "--no-color",
            "--no-ext-diff",
            "--no-textconv",
            "--no-renames",
            "--binary",
            "--src-prefix=a/",
            "--dst-prefix=b/",
        ];
        if !shelf && !self.head()?.is_empty() {
            args.push("HEAD");
        }
        args.push("--");
        for path in paths {
            self.check_path(path)?;
            let change = changes
                .iter()
                .find(|c| c.path == *path && (!shelf || !c.staged))
                .ok_or_else(|| invalid("Select unstaged edits to shelve"))?;
            match change.status {
                ChangeKind::Conflicted => return Err(invalid("Resolve conflicts first")),
                ChangeKind::Untracked => untracked.push(path),
                _ => args.push(path),
            }
            if let Some(old) = &change.previous {
                self.check_path(old)?;
                args.push(old);
            }
        }
        let mut patch = if untracked.len() == paths.len() {
            String::new()
        } else {
            self.git(&args)?
        };
        for path in untracked {
            let out = self.run(&[
                "diff",
                "--no-index",
                "--no-color",
                "--no-ext-diff",
                "--no-textconv",
                "--binary",
                "--src-prefix=a/",
                "--dst-prefix=b/",
                "--",
                "/dev/null",
                path,
            ])?;
            if !matches!(out.exit_code, Some(0 | 1)) {
                return Err(CoreError::ProcessFailed(out.err_summary()));
            }
            patch.push_str(&out.stdout);
            if patch.len() > MAX_BYTES {
                return Err(invalid("Patch exceeds review limit"));
            }
        }
        if patch.trim().is_empty() {
            return Err(invalid("No local changes to export"));
        }
        Ok(patch)
    }

    fn patch_path(&self, file: &str) -> CoreResult<PathBuf> {
        if !file.ends_with(".patch") && !file.ends_with(".diff") {
            return Err(invalid("Select a .patch or .diff file"));
        }
        let path = Path::new(file);
        let relative = if path.is_absolute() {
            let root = canonicalize_clean(self.0).map_err(io)?;
            path.strip_prefix(self.0)
                .or_else(|_| path.strip_prefix(root))
                .map_err(|_| invalid("Select a patch file in the repository"))?
        } else {
            path
        };
        let relative = relative
            .to_str()
            .ok_or_else(|| invalid("Invalid patch file"))?
            .replace('\\', "/");
        self.check_path(&relative)?;
        Ok(self.0.join(relative))
    }

    pub(in crate::git::vcs) fn shelve_patch(
        &self,
        message: &str,
        patch: &str,
    ) -> CoreResult<String> {
        check_message(message)?;
        let id = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|e| invalid(&e.to_string()))?
            .as_nanos()
            .to_string();
        let path = self.shelf_path(&id)?;
        if !self.shelf_dir()?.try_exists().map_err(io)? {
            fs::create_dir(self.shelf_dir()?).map_err(io)?;
        }
        let title = if message.is_empty() { &id } else { message };
        // Persist first. Even if the reverse application fails the edits are recoverable.
        create_file(&path, &format!("{title}\n{patch}"))?;
        self.with_input(&["apply", "--reverse", "--whitespace=nowarn", "-"], patch)
    }

    pub(in crate::git::vcs) fn check_patch(
        &self,
        patch: &str,
        reverse: bool,
    ) -> CoreResult<String> {
        if patch.contains('\0') {
            return Err(invalid("Invalid patch"));
        }
        let files = self.with_input(&["apply", "--numstat", "-z", "-"], patch)?;
        let mut paths = Vec::new();
        for line in files.split_terminator('\0') {
            let path = line
                .splitn(3, '\t')
                .nth(2)
                .ok_or_else(|| invalid("Invalid patch path"))?;
            self.check_path(path)?;
            paths.push(path);
        }
        if paths.is_empty() {
            return Err(invalid("No patch files to apply"));
        }
        let mut args = vec!["apply", "--check", "--whitespace=nowarn"];
        if reverse {
            args.push("--reverse");
        }
        args.push("-");
        self.with_input(&args, patch)?;
        Ok(paths.join("\n"))
    }

    pub(super) fn review_changes(
        &self,
        flow: &Workflow,
        p: &mut Preview,
        changes: &[VcsChange],
    ) -> CoreResult<()> {
        self.idle_checkout()?;
        if changes.iter().any(|c| c.status == ChangeKind::Conflicted) {
            return Err(invalid("Resolve conflicts first"));
        }
        let patch = match flow {
            Workflow::Stash {
                message,
                keep_index,
            } => {
                check_message(message)?;
                let paths = changes
                    .iter()
                    .filter(|c| !c.staged || !keep_index)
                    .map(|c| c.path.clone())
                    .collect::<std::collections::BTreeSet<_>>();
                p.detail.push_str(&format!(
                    "\ngit stash push {} · {message}",
                    if *keep_index { "--keep-index" } else { "" }
                ));
                let mut patch = self.patch(None, true)?;
                patch.push_str(&self.patch(None, false)?);
                for path in paths.iter().filter(|path| {
                    changes
                        .iter()
                        .any(|c| c.path == **path && c.status == ChangeKind::Untracked)
                }) {
                    patch.push_str(&self.selected_patch(
                        changes,
                        std::slice::from_ref(path),
                        false,
                    )?);
                    if patch.len() > MAX_BYTES {
                        return Err(invalid("Stash exceeds review limit"));
                    }
                }
                if paths.is_empty() || patch.is_empty() || patch.len() > MAX_BYTES {
                    return Err(invalid("Select local changes within the review limit"));
                }
                patch
            }
            Workflow::Restore { shelf, id, action } => {
                let (name, patch) = self.saved_diff(*shelf, id)?;
                p.detail.push_str(&format!("\n{action:?} · {name}"));
                if *shelf && *action != Restore::Drop {
                    self.check_patch(&patch, false)?;
                }
                p.target_revision = Some(name);
                patch
            }
            Workflow::Shelve { paths, message } => {
                check_message(message)?;
                let patch = self.selected_patch(changes, paths, true)?;
                p.detail
                    .push_str(&format!("\n{message}\n{}", self.check_patch(&patch, true)?));
                patch
            }
            Workflow::Export { paths, file } => {
                if self.patch_path(file)?.try_exists().map_err(io)? {
                    return Err(invalid("Choose a new patch file"));
                }
                p.detail.push_str(&format!("\n{file}"));
                self.selected_patch(changes, paths, false)?
            }
            Workflow::Apply(source) => {
                let patch = match source {
                    PatchSource::File(file) => read_file(&self.patch_path(file)?, MAX_BYTES)?,
                    PatchSource::Clipboard(text) => text.clone(),
                };
                p.detail
                    .push_str(&format!("\n{}", self.check_patch(&patch, false)?));
                patch
            }
            Workflow::Reformat {
                only,
                before,
                after,
            } => {
                if before != &self.sources(only.as_deref())? {
                    return Err(invalid("Commit files changed. Review again."));
                }
                let patch = format_patch(before, after)?;
                self.check_patch(&patch, false)?;
                if only.is_none() {
                    self.with_input(
                        &["apply", "--index", "--check", "--whitespace=nowarn", "-"],
                        &patch,
                    )?;
                }
                patch
            }
            _ => return Err(invalid("Unknown local changes operation")),
        };
        p.revision.push_str(&self.worktree_snapshot()?);
        p.patch = Some(patch);
        Ok(())
    }

    pub(super) fn apply_changes(&self, flow: &Workflow, p: &Preview) -> CoreResult<String> {
        let patch = p
            .patch
            .as_deref()
            .ok_or_else(|| invalid("Missing patch preview"))?;
        match flow {
            Workflow::Stash {
                message,
                keep_index,
            } => {
                let mut args = vec!["stash", "push", "--include-untracked"];
                if *keep_index {
                    args.push("--keep-index");
                }
                if !message.is_empty() {
                    args.extend(["-m", message]);
                }
                self.git(&args)
            }
            Workflow::Restore {
                shelf: false,
                id,
                action,
            } => {
                let name = p
                    .target_revision
                    .as_deref()
                    .ok_or_else(|| invalid("Missing stash"))?;
                if self.git(&["rev-parse", "--verify", name])?.trim() != id {
                    return Err(invalid("Stash changed"));
                }
                let op = match action {
                    Restore::Apply => "apply",
                    Restore::Pop => "pop",
                    Restore::Drop => "drop",
                };
                self.run_history(&["stash", op, name])
            }
            Workflow::Shelve { message, .. } => self.shelve_patch(message, patch),
            Workflow::Restore {
                shelf: true,
                id,
                action,
            } => {
                if *action != Restore::Drop {
                    self.with_input(&["apply", "--whitespace=nowarn", "-"], patch)?;
                }
                if *action != Restore::Apply {
                    fs::remove_file(self.shelf_path(id)?).map_err(io)?;
                }
                Ok(String::new())
            }
            Workflow::Export { file, .. } => {
                create_file(&self.patch_path(file)?, patch)?;
                Ok(String::new())
            }
            Workflow::Apply(_) | Workflow::Reformat { only: Some(_), .. } => {
                self.with_input(&["apply", "--whitespace=nowarn", "-"], patch)
            }
            Workflow::Reformat { only: None, .. } => {
                self.with_input(&["apply", "--index", "--whitespace=nowarn", "-"], patch)
            }
            _ => Err(invalid("Unknown saved change operation")),
        }
    }

    pub(super) fn sources(&self, only: Option<&str>) -> CoreResult<Vec<CommitSource>> {
        let mut files = Vec::new();
        let mut total = 0;
        for c in self.status()? {
            if !matches!(
                c.status,
                ChangeKind::Modified | ChangeKind::Added | ChangeKind::Renamed | ChangeKind::Copied
            ) || ![".ets", ".ts", ".js", ".json", ".json5"]
                .iter()
                .any(|ext| c.path.ends_with(ext))
                || !only.map_or(c.staged, |path| path == c.path)
                || files.iter().any(|s: &CommitSource| s.path == c.path)
            {
                continue;
            }
            self.check_path(&c.path)?;
            let text = if only.is_some() {
                read_file(&self.0.join(&c.path), MAX_BYTES)?
            } else {
                self.git(&["cat-file", "blob", &format!(":{}", c.path)])?
            };
            total += text.len();
            if total > REVIEW_BYTES || text.contains('\0') {
                return Err(invalid("Commit sources exceed the review limit"));
            }
            files.push(CommitSource { path: c.path, text });
        }
        Ok(files)
    }
}

pub(in crate::git::vcs) fn format_patch(
    before: &[CommitSource],
    after: &[CommitSource],
) -> CoreResult<String> {
    if before.len() != after.len() {
        return Err(invalid("Invalid formatted file count"));
    }
    let mut patch = String::new();
    for (old, new) in before.iter().zip(after) {
        if old.path != new.path || new.text.contains('\0') {
            return Err(invalid("Invalid formatted file"));
        }
        if old.text == new.text {
            continue;
        }
        let range = |text: &str| {
            if text.is_empty() {
                "0,0".into()
            } else {
                format!("1,{}", text.lines().count())
            }
        };
        patch.push_str(&format!(
            "--- a/{}\t\n+++ b/{}\t\n@@ -{} +{} @@\n",
            old.path,
            old.path,
            range(&old.text),
            range(&new.text)
        ));
        for (sign, text) in [('-', &old.text), ('+', &new.text)] {
            for line in text.split_inclusive('\n') {
                patch.push(sign);
                patch.push_str(line);
                if !line.ends_with('\n') {
                    patch.push_str("\n\\ No newline at end of file\n");
                }
            }
        }
    }
    Ok(patch)
}
