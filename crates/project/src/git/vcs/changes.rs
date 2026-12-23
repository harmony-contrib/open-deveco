//! Read-only history, editor overlays and exact, repository-generated hunks.
use super::*;
use imara_diff::{Algorithm, Diff, InternedInput};
use open_deveco_core::plugin::vcs::{AnnotateOptions, GitEditorInfo, GitHunk, GitLineChange};

pub(crate) fn editor_info(
    workspace: &Path,
    path: &str,
    buffer: &str,
    annotate: bool,
) -> CoreResult<GitEditorInfo> {
    let options = AnnotateOptions::default();
    editor_info_with(workspace, path, buffer, annotate.then_some(&options))
}

pub(crate) fn editor_info_with(
    workspace: &Path,
    path: &str,
    buffer: &str,
    annotate: Option<&AnnotateOptions>,
) -> CoreResult<GitEditorInfo> {
    if buffer.len() > MAX_BYTES || buffer.contains('\0') {
        return Err(invalid("Select a text buffer of at most 1 MiB"));
    }
    let root = repository_root(workspace)?;
    let repo = Repository(&root);
    repo.check_path(path)?;
    let head = repo.head()?;
    let (original, tracked) = head_source(&repo, &head, path)?;
    let changes = line_changes(&original, buffer);
    let annotations = if let Some(options) = annotate
        && tracked
        && !buffer.is_empty()
    {
        repo.blame_with(path, None, Some(buffer), options)?
    } else {
        Vec::new()
    };
    Ok(GitEditorInfo {
        changes,
        annotations,
    })
}

fn head_source(repo: &Repository<'_>, head: &str, path: &str) -> CoreResult<(String, bool)> {
    let blob = if head.is_empty() {
        None
    } else {
        let entries = repo.git(&["ls-tree", "-z", head, "--", path])?;
        entries
            .split_once('\t')
            .and_then(|(meta, _)| {
                meta.strip_prefix("100644 blob ")
                    .or_else(|| meta.strip_prefix("100755 blob "))
            })
            .map(str::to_owned)
    };
    let original = match &blob {
        Some(id) => repo.git(&["cat-file", "blob", id])?,
        None => String::new(),
    };
    if original.contains('\0') {
        return Err(invalid("Cannot compare binary content"));
    }
    Ok((original, blob.is_some()))
}

fn line_changes(original: &str, buffer: &str) -> Vec<GitLineChange> {
    let input = InternedInput::new(original, buffer);
    let mut diff = Diff::compute(Algorithm::Histogram, &input);
    diff.postprocess_lines(&input);
    let offsets = std::iter::once(0)
        .chain(original.match_indices('\n').map(|(i, _)| i + 1))
        .chain(std::iter::once(original.len()))
        .collect::<Vec<_>>();
    diff.hunks()
        .map(|h| GitLineChange {
            start: h.after.start,
            removed: h.before.end - h.before.start,
            added: h.after.end - h.after.start,
            original: original[offsets[h.before.start as usize]..offsets[h.before.end as usize]]
                .into(),
        })
        .collect()
}

pub(crate) fn lint_changes(workspace: &Path) -> CoreResult<Vec<open_deveco_core::LintChange>> {
    use open_deveco_core::{LanguageId, LintChange};
    let root = repository_root(workspace)?;
    let repo = Repository(&root);
    let head = repo.head()?;
    // An index entry and a worktree entry can describe the same destination.
    // Preserve the original HEAD name for a staged rename followed by edits.
    let mut paths = std::collections::BTreeMap::new();
    for change in repo.status()? {
        paths.entry(change.path).or_insert(change.previous);
    }
    let mut files = Vec::new();
    for (path, previous) in paths {
        let relative = Path::new(&path);
        let element = matches!(
            relative.extension().and_then(|e| e.to_str()),
            Some("json" | "json5")
        ) && relative.parent().is_some_and(|p| p.ends_with("element"))
            && relative
                .ancestors()
                .nth(3)
                .is_some_and(|p| p.ends_with("resources"));
        if !element
            && !matches!(
                LanguageId::builtin(relative),
                Some(LanguageId::ArkTs | LanguageId::TypeScript | LanguageId::Cpp)
            )
            && relative
                .file_name()
                .is_none_or(|name| name != "module.json5")
        {
            continue;
        }
        let full = root.join(relative);
        repo.check_path(&path)?;
        if !full.try_exists().map_err(|e| invalid(&e.to_string()))? {
            continue;
        }
        let meta = full.metadata().map_err(|e| invalid(&e.to_string()))?;
        if !meta.is_file() {
            continue;
        }
        if meta.len() > MAX_BYTES as u64 {
            return Err(invalid(&format!(
                "Git inspection file exceeds 1 MiB: {path}"
            )));
        }
        let source =
            std::fs::read_to_string(&full).map_err(|e| invalid(&format!("{path}: {e}")))?;
        let (before, _) = head_source(&repo, &head, previous.as_deref().unwrap_or(&path))?;
        let lines: Vec<_> = line_changes(&before, &source)
            .into_iter()
            .filter(|h| h.added > 0)
            .map(|h| h.start..h.start + h.added)
            .collect();
        if !lines.is_empty() {
            files.push(LintChange {
                relative_path: relative.into(),
                source,
                lines,
            });
        }
    }
    Ok(files)
}

/// Restrict a formatter's output to Git changes. Never splice half of a
/// multi-line rewrite. Adjacent spacing-only changes can be split by line.
pub(crate) fn format_changes(before: &str, formatted: &str, changes: &[GitLineChange]) -> String {
    if changes.is_empty() || before == formatted {
        return before.to_owned();
    }
    let old: Vec<_> = before.split_inclusive('\n').collect();
    let new: Vec<_> = formatted.split_inclusive('\n').collect();
    let input = InternedInput::new(before, formatted);
    let mut diff = Diff::compute(Algorithm::Histogram, &input);
    diff.postprocess_lines(&input);
    let mut touched = vec![false; old.len()];
    for change in changes {
        let a = change.start as usize;
        touched[a..a + change.added as usize].fill(true);
    }
    let mut output = String::with_capacity(formatted.len());
    let mut pos = 0;
    for h in diff.hunks() {
        let a = h.before.start as usize;
        let b = h.before.end as usize;
        output.extend(old[pos..a].iter().copied());
        pos = b;
        let replacement = &new[h.after.start as usize..h.after.end as usize];
        let original = &old[a..b];
        if (a < b && touched[a..b].iter().all(|x| *x))
            || (a == b && (a == 0 || touched[a - 1]) && (a == old.len() || touched[a]))
        {
            output.extend(replacement.iter().copied());
        } else if original.len() == replacement.len()
            && original.iter().zip(replacement).all(|(l, r)| {
                l.chars()
                    .filter(|c| !c.is_whitespace())
                    .eq(r.chars().filter(|c| !c.is_whitespace()))
            })
        {
            for (i, (&left, &right)) in original.iter().zip(replacement).enumerate() {
                output.push_str(if touched[a + i] { right } else { left });
            }
        } else {
            output.extend(original.iter().copied());
        }
    }
    output.extend(old[pos..].iter().copied());
    output
}

#[test]
fn format_only_changed_buffer_lines() {
    let changes = [GitLineChange {
        start: 1,
        removed: 1,
        added: 1,
        original: "b=2\n".into(),
    }];
    assert_eq!(
        format_changes("a=1\nb=2\nc=3", "a = 1\nb = 2\nc = 3\n", &changes),
        "a=1\nb = 2\nc=3"
    );
    assert_eq!(
        format_changes("a\nb(c)\nd\n", "a\nb(\n  c\n)\nd\n", &changes),
        "a\nb(\n  c\n)\nd\n"
    );
    assert_eq!(
        format_changes("a\nb\nc\n", "a + b\nc\n", &changes),
        "a\nb\nc\n"
    );
}

// Only split ordinary text modifications. A partial add/delete, mode change,
// binary patch or rename would also change metadata for the entire file.
pub(super) fn hunks(patch: &str) -> Vec<usize> {
    let offsets = patch
        .match_indices("\n@@ ")
        .map(|(n, _)| n + 1)
        .collect::<Vec<_>>();
    let Some(&first) = offsets.first() else {
        return vec![];
    };
    if patch[..first].lines().any(|line| {
        line.contains(" mode ") || line.starts_with("rename ") || line.starts_with("copy ")
    }) || patch.contains("\ndiff --git ")
    {
        return vec![];
    }
    offsets
}

impl Repository<'_> {
    pub(super) fn rename_source<'a>(
        &self,
        changes: &'a [VcsChange],
        path: &str,
        staged: bool,
    ) -> CoreResult<Option<&'a str>> {
        let old = changes
            .iter()
            .find(|c| c.path == path && c.staged == staged && c.status == ChangeKind::Renamed)
            .and_then(|c| c.previous.as_deref());
        if let Some(old) = old {
            self.check_path(old)?;
        }
        Ok(old)
    }

    pub(super) fn file_patch(
        &self,
        changes: &[VcsChange],
        path: &str,
        staged: bool,
    ) -> CoreResult<String> {
        if let Some(old) = self.rename_source(changes, path, staged)? {
            let mut args = vec![
                "diff",
                "--no-color",
                "--no-textconv",
                "--no-ext-diff",
                "--find-renames",
                "--full-index",
            ];
            if staged {
                args.push("--cached");
            }
            args.extend(["--", old, path]);
            return self.git(&args);
        }
        self.diff(path, staged)
    }

    pub(super) fn inspect(&self, path: &str, staged: bool) -> CoreResult<Response> {
        let changes = self.status()?;
        let patch = self.file_patch(&changes, path, staged)?;
        let hunks = if changes
            .iter()
            .any(|c| c.path == path && c.staged == staged && c.status == ChangeKind::Modified)
        {
            let starts = hunks(&patch);
            starts
                .iter()
                .enumerate()
                .map(|(i, &offset)| GitHunk {
                    header: patch[offset..]
                        .lines()
                        .next()
                        .unwrap_or_default()
                        .to_owned(),
                    range: offset..starts.get(i + 1).copied().unwrap_or(patch.len()),
                })
                .collect()
        } else {
            vec![]
        };
        Ok(Response::Patch {
            patch: patch.into(),
            hunks,
        })
    }

    pub(super) fn selected_hunk(
        &self,
        changes: &[VcsChange],
        path: &str,
        action: HunkAction,
        index: usize,
        snapshot: &str,
    ) -> CoreResult<String> {
        let staged = action == HunkAction::Unstage;
        if !changes
            .iter()
            .any(|c| c.path == path && c.staged == staged && c.status == ChangeKind::Modified)
        {
            return Err(invalid("Select a modified text file"));
        }
        let patch = self.patch(Some(path), staged)?;
        if patch != snapshot {
            return self.selected_editor_hunk(path, action, index, snapshot);
        }
        let offsets = hunks(&patch);
        let &start = offsets
            .get(index)
            .ok_or_else(|| invalid("Hunk no longer available"))?;
        let end = offsets.get(index + 1).copied().unwrap_or(patch.len());
        Ok(format!("{}{}", &patch[..offsets[0]], &patch[start..end]))
    }

    pub(super) fn apply_hunk(&self, action: HunkAction, patch: &str) -> CoreResult<String> {
        let mut args = vec!["apply", "--whitespace=nowarn"];
        if !patch.lines().any(|line| line.starts_with(' ')) {
            args.push("--unidiff-zero");
        }
        if action != HunkAction::Discard {
            args.push("--cached");
        }
        if action != HunkAction::Stage {
            args.push("--reverse");
        }
        args.push("-");
        self.with_input(&args, patch)
    }
}
