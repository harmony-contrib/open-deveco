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

struct Section<'a> {
    path: String,
    change: VcsChange,
    text: &'a str,
}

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

pub(super) fn create_file(file: &Path, data: &str) -> CoreResult<()> {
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
        let parent = format!("{name}^1");
        let mut patch = self.git(&[
            "diff",
            "--no-color",
            "--no-ext-diff",
            "--no-textconv",
            "--binary",
            "--no-renames",
            "--src-prefix=a/",
            "--dst-prefix=b/",
            &parent,
            &name,
        ])?;
        let third = format!("{name}^3");
        if self
            .run(&["rev-parse", "--verify", "--quiet", &third])?
            .success()
        {
            let names = self.git(&["ls-tree", "-r", "--name-only", "-z", &third])?;
            let untracked: Vec<&str> = names
                .split_terminator('\0')
                .filter(|path| valid_path(path))
                .collect();
            let mut start = 0;
            while start < untracked.len() {
                let mut batch = Vec::new();
                let mut bytes = 0;
                while start < untracked.len() && (batch.is_empty() || bytes < 8192) {
                    let path = untracked[start];
                    bytes += path.len() + 3;
                    batch.push(path);
                    start += 1;
                }
                let mut args = vec![
                    "diff",
                    "--no-color",
                    "--no-ext-diff",
                    "--no-textconv",
                    "--binary",
                    "--no-renames",
                    "--src-prefix=a/",
                    "--dst-prefix=b/",
                ];
                args.push(&parent);
                args.push(&third);
                args.push("--");
                args.extend(batch);
                patch.push_str(&self.git(&args)?);
            }
        }
        Ok((name, patch))
    }

    fn patch_sections<'a>(&self, patch: &'a str) -> CoreResult<Vec<Section<'a>>> {
        if patch.trim().is_empty() {
            return Ok(Vec::new());
        }
        let numstat = self.with_input(&["apply", "--numstat", "-z", "-"], patch)?;
        let paths = numstat
            .split_terminator('\0')
            .filter_map(|entry| {
                let mut fields = entry.splitn(3, '\t');
                fields.next()?;
                fields.next()?;
                fields
                    .next()
                    .map(|path| path.trim_end_matches('\r').to_owned())
            })
            .collect::<Vec<_>>();
        let mut starts = Vec::new();
        if patch.starts_with("diff --git ") {
            starts.push(0);
        }
        for (at, _) in patch.match_indices("\ndiff --git ") {
            starts.push(at + 1);
        }
        if starts.is_empty() || starts.len() != paths.len() {
            return Err(invalid("Invalid saved patch"));
        }
        let mut sections = Vec::new();
        for (i, &start) in starts.iter().enumerate() {
            let end = starts.get(i + 1).copied().unwrap_or(patch.len());
            let text = &patch[start..end];
            let path = paths[i].clone();
            if !valid_path(&path) {
                return Err(invalid("Unsupported saved patch path"));
            }
            let status = if text
                .lines()
                .any(|line| line == "new file mode" || line.starts_with("new file mode "))
            {
                ChangeKind::Added
            } else if text
                .lines()
                .any(|line| line == "deleted file mode" || line.starts_with("deleted file mode "))
            {
                ChangeKind::Deleted
            } else {
                ChangeKind::Modified
            };
            sections.push(Section {
                path: path.clone(),
                change: VcsChange {
                    path,
                    status,
                    staged: false,
                    previous: None,
                    message: String::new(),
                },
                text,
            });
        }
        Ok(sections)
    }

    pub(super) fn saved_files(&self, shelf: bool, id: &str) -> CoreResult<Vec<VcsChange>> {
        let (_, patch) = self.saved_diff(shelf, id)?;
        Ok(self
            .patch_sections(&patch)?
            .into_iter()
            .map(|section| section.change)
            .collect())
    }

    pub(super) fn saved_file_diff(&self, shelf: bool, id: &str, path: &str) -> CoreResult<String> {
        if !valid_path(path) {
            return Err(invalid("Invalid VCS file path"));
        }
        let (_, patch) = self.saved_diff(shelf, id)?;
        let mut found = false;
        let mut selected = String::new();
        for section in self.patch_sections(&patch)? {
            if section.path == path {
                found = true;
                selected.push_str(section.text);
            }
        }
        if !found {
            return Err(invalid("File is not part of the saved change"));
        }
        Ok(selected)
    }

    fn selected_saved_patch(
        &self,
        shelf: bool,
        id: &str,
        paths: &[String],
    ) -> CoreResult<(String, String, String)> {
        if paths.is_empty() || paths.len() > MAX_CHANGES {
            return Err(invalid("Select files to restore"));
        }
        let wanted = paths
            .iter()
            .cloned()
            .collect::<std::collections::BTreeSet<_>>();
        if wanted.len() != paths.len() {
            return Err(invalid("Duplicate saved file selection"));
        }
        for path in &wanted {
            if !valid_path(path) {
                return Err(invalid("Invalid VCS file path"));
            }
        }
        let (title, patch) = self.saved_diff(shelf, id)?;
        let sections = self.patch_sections(&patch)?;
        let mut found = std::collections::BTreeSet::new();
        let mut selected = String::new();
        let mut remaining = String::new();
        for section in sections {
            if wanted.contains(&section.path) {
                found.insert(section.path.clone());
                selected.push_str(section.text);
            } else {
                remaining.push_str(section.text);
            }
        }
        if found.len() != wanted.len() {
            return Err(invalid("Selected files are not part of the saved change"));
        }
        Ok((title, selected, remaining))
    }

    fn write_shelf(&self, id: &str, title: &str, patch: &str) -> CoreResult<()> {
        let path = self.shelf_path(id)?;
        if patch.trim().is_empty() {
            fs::remove_file(path).map_err(io)?;
            return Ok(());
        }
        let dir = path
            .parent()
            .ok_or_else(|| invalid("Missing shelf directory"))?;
        let mut tmp = tempfile::NamedTempFile::new_in(dir).map_err(io)?;
        tmp.write_all(format!("{title}\n{patch}").as_bytes())
            .and_then(|()| tmp.as_file().sync_all())
            .map_err(io)?;
        tmp.persist(&path).map_err(|e| io(e.error))?;
        Ok(())
    }

    fn requested_paths(&self, paths: &[String]) -> CoreResult<Vec<String>> {
        if paths.is_empty() || paths.len() > MAX_CHANGES {
            return Err(invalid("Select files to review"));
        }
        let mut unique = std::collections::BTreeSet::new();
        for path in paths {
            self.check_path(path)?;
            if !unique.insert(path.clone()) {
                return Err(invalid("Duplicate file selection"));
            }
        }
        Ok(unique.into_iter().collect())
    }

    fn with_path_args(&self, base: &[&str], paths: &[String]) -> CoreResult<String> {
        let mut output = String::new();
        let mut args = base.iter().map(|arg| arg.to_string()).collect::<Vec<_>>();
        args.push("--".into());
        let mut bytes = 0;
        let flush = |args: &mut Vec<String>, output: &mut String| -> CoreResult<()> {
            if args.len() > base.len() + 1 {
                let refs = args.iter().map(String::as_str).collect::<Vec<_>>();
                output.push_str(&self.git(&refs)?);
                args.truncate(base.len() + 1);
            }
            Ok(())
        };
        for path in paths {
            if !valid_path(path) {
                return Err(invalid("Invalid VCS file path"));
            }
            args.push(path.clone());
            bytes += path.len() + 3;
            if bytes >= 8192 {
                flush(&mut args, &mut output)?;
                bytes = 0;
            }
        }
        flush(&mut args, &mut output)?;
        Ok(output)
    }

    fn pathspec_file(&self, paths: &[String]) -> CoreResult<tempfile::NamedTempFile> {
        let mut file = tempfile::NamedTempFile::new().map_err(io)?;
        for path in paths {
            file.write_all(path.as_bytes()).map_err(io)?;
            file.write_all(b"\0").map_err(io)?;
        }
        file.flush().map_err(io)?;
        Ok(file)
    }

    fn ignore_update(&self, paths: &[String]) -> CoreResult<(String, String, Vec<String>)> {
        if paths.is_empty() || paths.len() > MAX_CHANGES {
            return Err(invalid("Select files to ignore"));
        }
        let mut patterns = Vec::new();
        let mut seen = std::collections::BTreeSet::new();
        for path in paths {
            if !valid_path(path) {
                return Err(invalid("Invalid VCS file path"));
            }
            if !seen.insert(path.clone()) {
                continue;
            }
            let full = self.0.join(path);
            let dir = match full.symlink_metadata() {
                Ok(meta) => {
                    if meta.file_type().is_symlink() {
                        return Err(invalid("Cannot ignore symbolic links"));
                    }
                    meta.is_dir()
                }
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => false,
                Err(err) => return Err(io(err)),
            };
            let mut pattern = String::from("/");
            for ch in path.chars() {
                if matches!(ch, '\\' | '*' | '?' | '[' | ']' | ' ' | '!' | '#') {
                    pattern.push('\\');
                }
                pattern.push(ch);
            }
            if dir {
                pattern.push('/');
            }
            patterns.push(pattern);
        }
        let file = self.0.join(".gitignore");
        let existing = match file.symlink_metadata() {
            Ok(meta) => {
                if meta.file_type().is_symlink() || !meta.is_file() {
                    return Err(invalid("Invalid .gitignore file"));
                }
                if meta.len() > MAX_BYTES as u64 {
                    return Err(invalid("Select a smaller .gitignore file"));
                }
                read_file(&file, MAX_BYTES)?
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => String::new(),
            Err(err) => return Err(io(err)),
        };
        let lines = existing.lines().collect::<std::collections::BTreeSet<_>>();
        let mut added = Vec::new();
        for pattern in patterns {
            if !lines.contains(pattern.as_str()) {
                added.push(pattern);
            }
        }
        if added.is_empty() {
            return Err(invalid("Files are already listed in .gitignore"));
        }
        let mut updated = existing.clone();
        if !updated.is_empty() && !updated.ends_with('\n') {
            updated.push('\n');
        }
        for pattern in &added {
            updated.push_str(pattern);
            updated.push('\n');
        }
        Ok((existing, updated, added))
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

    pub(super) fn patch_path(&self, file: &str) -> CoreResult<PathBuf> {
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
            Workflow::StashFiles {
                paths,
                message,
                keep_index,
            } => {
                check_message(message)?;
                let paths = self.requested_paths(paths)?;
                let patch = self.selected_patch(changes, &paths, false)?;
                p.detail.push_str(&format!(
                    "\ngit stash push --include-untracked{} · {message}\n{}",
                    if *keep_index { " --keep-index" } else { "" },
                    paths.join("\n")
                ));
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
            Workflow::RestoreSelected {
                shelf,
                id,
                paths,
                action,
            } => {
                let paths = self.requested_paths(paths)?;
                let (name, patch, remaining) = self.selected_saved_patch(*shelf, id, &paths)?;
                let all = remaining.trim().is_empty();
                if !*shelf && *action != Restore::Apply && !all {
                    return Err(invalid("Select all files to pop or drop a stash"));
                }
                if (*shelf && *action != Restore::Drop)
                    || (!*shelf && *action == Restore::Apply && !all)
                {
                    self.check_patch(&patch, false)?;
                }
                p.detail
                    .push_str(&format!("\n{action:?} · {name}\n{}", paths.join("\n")));
                p.target_revision = Some(name);
                p.revision.push_str(&self.with_input(
                    &["hash-object", "--stdin"],
                    &format!("{id}\n{patch}\n{remaining}"),
                )?);
                patch
            }
            Workflow::UnstashBranch { shelf, id, branch } => {
                self.verify_branch(branch)?;
                if self.branches()?.iter().any(|name| name == branch) {
                    return Err(invalid("Branch already exists"));
                }
                if !changes.is_empty() {
                    return Err(invalid("Commit or stash local changes first"));
                }
                let (name, patch) = self.saved_diff(*shelf, id)?;
                if *shelf {
                    p.detail
                        .push_str(&format!("\ngit checkout -b {branch}\nshelf · {id}"));
                } else {
                    p.detail
                        .push_str(&format!("\ngit stash branch {branch} {name}\n{id}"));
                    p.target_revision = Some(name);
                }
                p.revision.push_str(
                    &self.with_input(&["hash-object", "--stdin"], &format!("{id}\n{patch}"))?,
                );
                if *shelf {
                    self.check_patch(&patch, false)?;
                }
                patch
            }
            Workflow::ClearStashes => {
                let stashes = self.stashes()?;
                if stashes.is_empty() {
                    return Err(invalid("No stashes to clear"));
                }
                p.detail.push_str(&format!(
                    "\ngit stash clear · {}\n{}",
                    stashes.len(),
                    stashes
                        .iter()
                        .map(|item| item.id.as_str())
                        .collect::<Vec<_>>()
                        .join("\n")
                ));
                for item in &stashes {
                    p.revision.push_str(&item.id);
                }
                String::new()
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
            Workflow::Ignore { paths } => {
                let (existing, _, added) = self.ignore_update(paths)?;
                p.detail.push_str(&format!(
                    "\n.gitignore\n{}",
                    added
                        .iter()
                        .map(String::as_str)
                        .collect::<Vec<_>>()
                        .join("\n")
                ));
                p.revision
                    .push_str(&self.with_input(&["hash-object", "--stdin"], &existing)?);
                String::new()
            }
            Workflow::DeleteUntracked { paths } => {
                let paths = self.requested_paths(paths)?;
                for path in &paths {
                    let change = changes
                        .iter()
                        .find(|change| change.path == *path && !change.staged)
                        .ok_or_else(|| invalid("Selected file is no longer untracked"))?;
                    if change.status != ChangeKind::Untracked {
                        return Err(invalid("Only untracked files can be deleted"));
                    }
                    let meta = self.0.join(path).symlink_metadata().map_err(io)?;
                    if meta.file_type().is_symlink() || !meta.is_file() {
                        return Err(invalid("Select untracked regular files"));
                    }
                    p.revision
                        .push_str(&self.git(&["hash-object", "--no-filters", "--", path])?);
                }
                p.detail
                    .push_str(&format!("\nDelete untracked files\n{}", paths.join("\n")));
                String::new()
            }
            Workflow::Discard { paths } => {
                let paths = self.requested_paths(paths)?;
                for path in &paths {
                    let change = changes
                        .iter()
                        .find(|change| change.path == *path && !change.staged)
                        .ok_or_else(|| invalid("Selected change is no longer available"))?;
                    if !matches!(change.status, ChangeKind::Modified | ChangeKind::Deleted) {
                        return Err(invalid("Only tracked worktree edits can be discarded"));
                    }
                }
                p.detail
                    .push_str(&format!("\nRollback\n{}", paths.join("\n")));
                p.revision
                    .push_str(&self.with_path_args(&["ls-files", "--stage", "-z"], &paths)?);
                self.with_path_args(
                    &[
                        "diff",
                        "--no-color",
                        "--no-ext-diff",
                        "--no-textconv",
                        "--full-index",
                        "--no-renames",
                    ],
                    &paths,
                )?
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
            Workflow::StashFiles {
                paths,
                message,
                keep_index,
            } => {
                let paths = self.requested_paths(paths)?;
                let file = self.pathspec_file(&paths)?;
                let file_path = file
                    .path()
                    .to_str()
                    .ok_or_else(|| invalid("Invalid pathspec path"))?;
                let mut args = vec![
                    "stash".to_owned(),
                    "push".to_owned(),
                    "--include-untracked".to_owned(),
                ];
                if *keep_index {
                    args.push("--keep-index".into());
                }
                if !message.is_empty() {
                    args.push("-m".into());
                    args.push(message.clone());
                }
                args.push(format!("--pathspec-from-file={file_path}"));
                args.push("--pathspec-file-nul".into());
                let refs = args.iter().map(String::as_str).collect::<Vec<_>>();
                self.git(&refs)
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
            Workflow::RestoreSelected {
                shelf,
                id,
                paths,
                action,
            } => {
                let selected = self.requested_paths(paths)?;
                let (name, selected_patch, remaining) =
                    self.selected_saved_patch(*shelf, id, &selected)?;
                if *shelf {
                    if *action != Restore::Drop {
                        self.with_input(&["apply", "--whitespace=nowarn", "-"], &selected_patch)?;
                    }
                    if *action != Restore::Apply {
                        self.write_shelf(id, &name, &remaining)?;
                    }
                    Ok(String::new())
                } else {
                    let stash = p.target_revision.as_deref().unwrap_or(name.as_str());
                    if self.git(&["rev-parse", "--verify", stash])?.trim() != id {
                        return Err(invalid("Stash changed"));
                    }
                    if remaining.trim().is_empty() {
                        let op = match action {
                            Restore::Apply => "apply",
                            Restore::Pop => "pop",
                            Restore::Drop => "drop",
                        };
                        if *action == Restore::Pop {
                            self.run_history(&["stash", "pop", stash])
                        } else {
                            self.run_history(&["stash", op, stash])
                        }
                    } else if *action == Restore::Apply {
                        self.with_input(&["apply", "--whitespace=nowarn", "-"], &selected_patch)
                    } else {
                        Err(invalid("Select all files to pop or drop a stash"))
                    }
                }
            }
            Workflow::UnstashBranch { shelf, id, branch } => {
                if *shelf {
                    let (_, patch) = self.saved_diff(true, id)?;
                    self.git(&["checkout", "-b", branch, "--"])?;
                    if let Err(err) =
                        self.with_input(&["apply", "--whitespace=nowarn", "-"], &patch)
                    {
                        let _ = self.run(&["checkout", "--detach"]);
                        let _ = self.run(&["branch", "-D", branch]);
                        return Err(err);
                    }
                    fs::remove_file(self.shelf_path(id)?).map_err(io)?;
                    Ok(String::new())
                } else {
                    let name = p
                        .target_revision
                        .as_deref()
                        .ok_or_else(|| invalid("Missing stash"))?;
                    if self.git(&["rev-parse", "--verify", name])?.trim() != id {
                        return Err(invalid("Stash changed"));
                    }
                    self.run_history(&["stash", "branch", branch, name])
                }
            }
            Workflow::ClearStashes => self.git(&["stash", "clear"]),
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
            Workflow::Ignore { paths } => {
                let (_, updated, _) = self.ignore_update(paths)?;
                let path = self.0.join(".gitignore");
                let mut tmp = tempfile::NamedTempFile::new_in(self.0).map_err(io)?;
                if let Ok(meta) = path.metadata() {
                    tmp.as_file()
                        .set_permissions(meta.permissions())
                        .map_err(io)?;
                }
                tmp.write_all(updated.as_bytes())
                    .and_then(|()| tmp.as_file().sync_all())
                    .map_err(io)?;
                tmp.persist(&path).map_err(|err| io(err.error))?;
                Ok(String::new())
            }
            Workflow::DeleteUntracked { paths } => {
                let paths = self.requested_paths(paths)?;
                for path in &paths {
                    let full = self.0.join(path);
                    let meta = full.symlink_metadata().map_err(io)?;
                    if meta.file_type().is_symlink() || !meta.is_file() {
                        return Err(invalid("Select untracked regular files"));
                    }
                }
                for path in &paths {
                    fs::remove_file(self.0.join(path)).map_err(io)?;
                }
                Ok(String::new())
            }
            Workflow::Discard { paths } => {
                let paths = self.requested_paths(paths)?;
                let mut input = String::new();
                for path in &paths {
                    input.push_str(path);
                    input.push('\0');
                }
                self.with_input(
                    &[
                        "restore",
                        "--worktree",
                        "--pathspec-from-file=-",
                        "--pathspec-file-nul",
                    ],
                    &input,
                )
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
