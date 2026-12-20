//! An editor mark is an individual HEAD-to-buffer change. It is not the
//! ordinal of a patch hunk: Git coalesces nearby edits and the index can
//! contain its own changes. Resolve on demand and validate again on apply.
use super::*;
use open_deveco_core::plugin::vcs::GitLineChange;

pub(crate) fn editor_hunk(
    workspace: &Path,
    path: &str,
    buffer: &str,
    change: &GitLineChange,
) -> CoreResult<Option<Operation>> {
    let root = repository_root(workspace)?;
    let repo = Repository(&root);
    repo.check_path(path)?;
    let file = root.join(path);
    let meta = file.metadata().map_err(|e| invalid(&e.to_string()))?;
    if !meta.is_file()
        || meta.len() > MAX_BYTES as u64
        || std::fs::read(&file).map_err(|e| invalid(&e.to_string()))? != buffer.as_bytes()
    {
        return Err(invalid("The file changed. Reload before selecting lines."));
    }
    let info = editor_info(&root, path, buffer, false)?;
    let Some(at) = info.changes.iter().position(|c| c == change) else {
        return Err(invalid("The diff changed. Select the hunk again."));
    };
    let old_line = info.changes[..at]
        .iter()
        .fold(change.start, |pos, c| pos + c.removed - c.added);
    let added = buffer
        .lines()
        .skip(change.start as usize)
        .take(change.added as usize)
        .collect::<Vec<_>>();
    for staged in [false, true] {
        let patch = repo.line_patch(path, staged)?;
        let offsets = changes::hunks(&patch);
        for (index, &start) in offsets.iter().enumerate() {
            let end = offsets.get(index + 1).copied().unwrap_or(patch.len());
            let part = &patch[start..end];
            let Some((before, after)) = ranges(part) else {
                continue;
            };
            // The worktree diff uses current editor positions, while a
            // cached diff shares the original positions with HEAD.
            let aligned = if staged {
                before.0 == old_line
            } else {
                after.0 == change.start
            };
            if aligned
                && before.1 == change.removed
                && after.1 == change.added
                && part
                    .lines()
                    .skip(1)
                    .filter_map(|line| line.strip_prefix('-'))
                    .eq(change.original.lines())
                && part
                    .lines()
                    .skip(1)
                    .filter_map(|line| line.strip_prefix('+'))
                    .eq(added.iter().copied())
            {
                return Ok(Some(Operation::Hunk {
                    path: path.to_owned(),
                    action: if staged {
                        HunkAction::Unstage
                    } else {
                        HunkAction::Stage
                    },
                    index,
                    snapshot: patch.into(),
                }));
            }
        }
    }
    Ok(None)
}

// Canonical zero-based line positions. Git uses the preceding line's
// number for a zero-length range and 1-based positions otherwise.
type Lines = (u32, u32);
pub(super) fn ranges(part: &str) -> Option<(Lines, Lines)> {
    fn parse(text: &str) -> Option<Lines> {
        let (line, count) = text.split_once(',').unwrap_or((text, "1"));
        let count = count.parse().ok()?;
        Some((
            line.parse::<u32>()
                .ok()?
                .checked_sub(u32::from(count != 0))?,
            count,
        ))
    }
    let mut header = part.strip_prefix("@@ -")?.split_whitespace();
    Some((
        parse(header.next()?)?,
        parse(header.next()?.strip_prefix('+')?)?,
    ))
}

impl Repository<'_> {
    pub(super) fn line_patch(&self, path: &str, staged: bool) -> CoreResult<String> {
        let mut args = vec![
            "diff",
            "--no-ext-diff",
            "--no-textconv",
            "--no-color",
            "--no-renames",
            "--src-prefix=a/",
            "--dst-prefix=b/",
            "--full-index",
            "--diff-algorithm=histogram",
            "--unified=0",
            "--inter-hunk-context=0",
        ];
        if staged {
            args.push("--cached");
        }
        args.extend(["--", path]);
        self.git(&args)
    }

    pub(super) fn selected_editor_hunk(
        &self,
        path: &str,
        action: HunkAction,
        index: usize,
        snapshot: &str,
    ) -> CoreResult<String> {
        let patch = self.line_patch(path, action == HunkAction::Unstage)?;
        if patch != snapshot {
            return Err(invalid("The diff changed. Select the hunk again."));
        }
        let offsets = changes::hunks(&patch);
        let &start = offsets.get(index).ok_or_else(|| invalid("Missing hunk"))?;
        let end = offsets.get(index + 1).copied().unwrap_or(patch.len());
        let part = &patch[start..end];
        let (before, after) = ranges(part).ok_or_else(|| invalid("Invalid hunk header"))?;
        // A standalone insertion has no context to correct its offset.
        // Both sides must be anchored to the actual target's line; other
        // hunks in the file may already have shifted the opposite side.
        let anchor = if action == HunkAction::Stage {
            before.0
        } else {
            after.0
        };
        let format_range = |n| format!("{},{}", anchor + u32::from(n != 0), n);
        let (_, body) = part
            .split_once('\n')
            .ok_or_else(|| invalid("Invalid hunk"))?;
        Ok(format!(
            "{}@@ -{} +{} @@\n{body}",
            &patch[..offsets[0]],
            format_range(before.1),
            format_range(after.1)
        ))
    }
}
