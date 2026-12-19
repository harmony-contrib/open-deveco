//! Read-only history, editor overlays and exact, repository-generated hunks.
use super::*;
use imara_diff::{Algorithm, Diff, InternedInput};
use open_deveco_core::plugin::vcs::{GitEditorInfo, GitHunk, GitLineChange};

pub(crate) fn editor_info(
    workspace: &Path,
    path: &str,
    buffer: &str,
    annotate: bool,
) -> CoreResult<GitEditorInfo> {
    if buffer.len() > MAX_BYTES || buffer.contains('\0') {
        return Err(invalid("Select a text buffer of at most 1 MiB"));
    }
    let root = repository_root(workspace)?;
    let repo = Repository(&root);
    repo.check_path(path)?;
    let head = repo.head()?;
    let blob = if head.is_empty() {
        None
    } else {
        let entries = repo.git(&["ls-tree", "-z", &head, "--", path])?;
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
    let input = InternedInput::new(original.as_str(), buffer);
    let mut diff = Diff::compute(Algorithm::Histogram, &input);
    diff.postprocess_lines(&input);
    let changes = diff
        .hunks()
        .map(|h| GitLineChange {
            start: h.after.start,
            removed: h.before.end - h.before.start,
            added: h.after.end - h.after.start,
        })
        .collect();
    let annotations = if annotate && blob.is_some() && !buffer.is_empty() {
        let data = repo.with_input(
            &[
                "blame",
                "--line-porcelain",
                "--no-textconv",
                "--contents",
                "-",
                "--",
                path,
            ],
            buffer,
        )?;
        Repository::parse_blame(&data)?
    } else {
        Vec::new()
    };
    Ok(GitEditorInfo {
        changes,
        annotations,
    })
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
fn hunks(patch: &str) -> Vec<usize> {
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
            return Err(invalid("The diff changed. Select the hunk again."));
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
