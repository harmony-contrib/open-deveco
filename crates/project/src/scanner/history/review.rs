//! Multi-change review is computed again on confirmation. A client cannot
//! supply alternate target paths, earlier contents or stale disk baselines.
use super::*;
use open_deveco_core::{
    FileEncoding, ProjectService,
    history::{Kind, Review, ReviewMode},
};
use std::collections::BTreeMap;

pub(crate) fn write(
    project: &ProjectManager,
    root: &Path,
    path: &Path,
    text: &str,
) -> CoreResult<()> {
    write_encoded(project, root, path, text.as_bytes(), None)
}

pub(crate) fn write_encoded(
    project: &ProjectManager,
    root: &Path,
    path: &Path,
    content: &[u8],
    encoding_hint: Option<FileEncoding>,
) -> CoreResult<()> {
    let root = entries::directory(root)?;
    let path = entries::resolve(&root, path)?;
    let original = if path.try_exists().map_err(io)? {
        Some(fs::read(&path).map_err(io)?)
    } else {
        None
    };
    if original.as_deref() == Some(content) {
        return Ok(());
    }
    // Resolve the pre-save encoding before writing so unsupported bytes are
    // reported without modifying the file.
    let original_encoding = match &original {
        Some(bytes) => Some(encoding::document_encoding(bytes, encoding_hint)?),
        None => None,
    };
    let change = BytesChange {
        path,
        original,
        next: content.to_vec(),
        original_encoding,
    };
    commit_bytes_with_history(project, &root, &[change], "Before save")
}

pub(crate) fn prepare(
    project: &ProjectManager,
    root: &Path,
    scope: &str,
    directory: bool,
    selected: i64,
    mode: ReviewMode,
) -> CoreResult<Review> {
    let root = entries::directory(root)?;
    let timeline = project.db.history_timeline(&root, scope, directory, "")?;
    let selected_change = timeline
        .revisions
        .iter()
        .find(|r| r.id == selected)
        .ok_or_else(|| invalid("Selected revision is no longer in this scope"))?
        .change_id;
    let mut changes = Vec::new();
    let mut deleted = BTreeSet::new();
    let mut files = BTreeMap::new();
    // Scan newest first. The oldest captured image within this range is
    // the target for each path. Include every member of the selected group.
    for row in timeline.revisions {
        if changes.last() == Some(&selected_change) && row.change_id != selected_change {
            break;
        }
        if mode == ReviewMode::Patch && row.change_id != selected_change {
            continue;
        }
        if changes.last() != Some(&row.change_id) {
            changes.push(row.change_id);
        }
        if row.deletion {
            deleted.insert(row.path.clone());
        }
        files.insert(row.path, row.id);
        if files.len() > MAX_ENTRIES {
            return Err(invalid("Too many files to revert at once"));
        }
    }
    let ids = files.into_values().collect::<Vec<_>>();
    let records = project.db.history_records(&root, &ids, false)?;
    let mut edits = Vec::new();
    let mut total = 0;
    for (revision, bytes) in records {
        let path = entries::resolve(&root, Path::new(&revision.path))?;
        let exists = path.try_exists().map_err(io)?;
        if revision.kind == Kind::Directory {
            if path.is_dir() || mode == ReviewMode::Patch {
                continue;
            }
            if exists {
                return Err(invalid(format!("Path changed type: {}", revision.path)));
            }
        }
        if revision.kind == Kind::Binary && (exists || mode == ReviewMode::Patch) {
            // Directory labels may contain unchanged assets. Only a real
            // binary difference is unsupported by a text patch.
            if exists && snapshot(&path, Path::new(&revision.path), MAX_BYTES)?.bytes == bytes {
                continue;
            }
            return Err(invalid(format!(
                "Cannot patch or overwrite binary data: {}",
                revision.path
            )));
        }
        let mut revision = revision;
        let revision_encoding = if revision.kind == Kind::Text {
            Some(
                revision
                    .encoding
                    .or_else(|| encoding::detect_encoding(&bytes, Some(FileEncoding::Utf8)))
                    .unwrap_or(FileEncoding::Utf8),
            )
        } else {
            None
        };
        let text = if revision.kind == Kind::Text {
            Some(encoding::decode_text(&bytes, revision_encoding))
        } else {
            None
        };
        let current_bytes = if exists {
            Some(fs::read(&path).map_err(io)?)
        } else {
            None
        };
        if exists && current_bytes.as_deref() == Some(bytes.as_slice()) {
            continue;
        }
        let current = match (&current_bytes, revision_encoding) {
            (Some(current), Some(revision_encoding)) => {
                let current_encoding = encoding::detect_encoding(current, Some(revision_encoding))
                    .ok_or_else(|| invalid(format!("Not a text document: {}", revision.path)))?;
                Some(encoding::decode_text(current, Some(current_encoding)))
            }
            _ => None,
        };
        if text.as_ref().is_some_and(|s| s.contains('\0'))
            || current.as_ref().is_some_and(|s| s.contains('\0'))
        {
            return Err(invalid(format!("Not a text document: {}", revision.path)));
        }
        if let Some(encoding) = revision_encoding {
            revision.encoding = Some(encoding);
        }
        if mode == ReviewMode::Rollback && exists && deleted.contains(&revision.path) {
            return Err(invalid(format!(
                "Deleted path was recreated: {}",
                revision.path
            )));
        }
        total += revision.byte_len + current_bytes.as_ref().map_or(0, Vec::len);
        if total > MAX_BYTES {
            return Err(invalid("Review exceeds the history size limit"));
        }
        edits.push(Preview {
            revision,
            text,
            current,
            exists,
        });
    }
    Ok(Review {
        root,
        scope: scope.to_owned(),
        directory,
        selected,
        mode,
        changes,
        files: edits,
    })
}

fn check(project: &ProjectManager, root: &Path, plan: &Review, mode: ReviewMode) -> CoreResult<()> {
    if plan.mode != mode
        || plan.files.is_empty()
        || &project.review_local_history(root, &plan.scope, plan.directory, plan.selected, mode)?
            != plan
    {
        return Err(invalid(
            "The selected history or files changed. Review them again.",
        ));
    }
    Ok(())
}

pub(crate) fn apply(
    project: &ProjectManager,
    root: &Path,
    review: &Review,
) -> CoreResult<Vec<PathBuf>> {
    check(project, root, review, ReviewMode::Rollback)?;
    let root = &review.root;
    let mut existing = Vec::new();
    let mut missing = Vec::new();
    for item in &review.files {
        let path = entries::resolve(root, Path::new(&item.revision.path))?;
        if item.revision.kind == Kind::Text && item.exists {
            if item.current.is_none() || item.text.is_none() {
                return Err(invalid(format!(
                    "Not a text document: {}",
                    item.revision.path
                )));
            }
            existing.push((
                path,
                item.revision.id,
                item.revision.encoding,
                item.current.clone(),
            ));
        } else {
            missing.push(item.revision.id);
        }
    }
    let ids = existing
        .iter()
        .map(|(_, id, _, _)| *id)
        .chain(missing.iter().copied())
        .collect::<Vec<_>>();
    let mut by_id = project
        .db
        .history_records(root, &ids, false)?
        .into_iter()
        .map(|(revision, bytes)| (revision.id, (revision, bytes)))
        .collect::<BTreeMap<_, _>>();
    let mut changes = Vec::new();
    for (path, id, revision_encoding, expected_current) in existing {
        let (_, next) = by_id
            .remove(&id)
            .ok_or_else(|| invalid("History revision is no longer available"))?;
        let original = fs::read(&path).map_err(io)?;
        let current_encoding = encoding::detect_encoding(&original, revision_encoding)
            .ok_or_else(|| invalid(format!("Not a text document: {}", path.display())))?;
        if Some(encoding::decode_text(&original, Some(current_encoding))) != expected_current {
            return Err(invalid(format!(
                "File changed or not writable: {}",
                path.display()
            )));
        }
        changes.push(BytesChange {
            path,
            original: Some(original),
            next,
            original_encoding: Some(current_encoding),
        });
    }
    let missing_records = missing
        .into_iter()
        .filter_map(|id| by_id.remove(&id))
        .collect::<Vec<_>>();
    let mut paths = publish_missing(root, &missing_records, || {
        commit_bytes_with_history(project, root, &changes, "Before rolling back local history")
    })?;
    paths.extend(changes.into_iter().map(|c| c.path));
    Ok(paths)
}

pub(crate) fn export(
    project: &ProjectManager,
    root: &Path,
    review: &Review,
    destination: &Path,
    reverse: bool,
) -> CoreResult<()> {
    check(project, root, review, ReviewMode::Patch)?;
    let parent = destination
        .parent()
        .ok_or_else(|| invalid("Expected a patch destination"))?;
    let parent = entries::directory(parent)?;
    let name = destination
        .file_name()
        .ok_or_else(|| invalid("Expected a patch file name"))?;
    if !destination.is_absolute()
        || parent.starts_with(&review.root)
        || !destination
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("patch") || e.eq_ignore_ascii_case("diff"))
    {
        return Err(invalid(
            "Choose a new .patch or .diff file outside the project",
        ));
    }
    let mut file = NamedTempFile::new_in(&parent).map_err(io)?;
    for item in &review.files {
        let (mut before, mut after) = (item.text.as_deref(), item.current.as_deref());
        if reverse {
            std::mem::swap(&mut before, &mut after);
        }
        unified(&mut file, &item.revision.path, before, after)?;
    }
    file.as_file().sync_all().map_err(io)?;
    file.persist_noclobber(parent.join(name)).map_err(io)?;
    Ok(())
}

// Keep line endings verbatim and coalesce overlapping context. Unlike a
// display-only diff this needs zero-length ranges and EOF markers for apply.
fn unified(
    out: &mut impl Write,
    path: &str,
    left: Option<&str>,
    right: Option<&str>,
) -> CoreResult<()> {
    use imara_diff::{Algorithm, Diff, InternedInput};
    if path
        .chars()
        .any(|c| c.is_control() || matches!(c, '"' | '\\'))
    {
        return Err(invalid("Unsupported patch path"));
    }
    writeln!(out, "diff --git a/{path} b/{path}").map_err(io)?;
    if left.is_none() {
        writeln!(out, "new file mode 100644").map_err(io)?;
    }
    if right.is_none() {
        writeln!(out, "deleted file mode 100644").map_err(io)?;
    }
    let old = left.map_or_else(|| "/dev/null".into(), |_| format!("a/{path}"));
    let new = right.map_or_else(|| "/dev/null".into(), |_| format!("b/{path}"));
    let (before, after) = (left.unwrap_or_default(), right.unwrap_or_default());
    if before == after {
        return Ok(());
    }
    writeln!(out, "--- {old}\t\n+++ {new}\t").map_err(io)?;
    let input = InternedInput::new(before, after);
    let mut diff = Diff::compute(Algorithm::Histogram, &input);
    diff.postprocess_lines(&input);
    let a: Vec<_> = before.split_inclusive('\n').collect();
    let b: Vec<_> = after.split_inclusive('\n').collect();
    let hunks: Vec<_> = diff.hunks().collect();
    let mut i = 0;
    while i < hunks.len() {
        let first = i;
        while i + 1 < hunks.len() && hunks[i + 1].before.start - hunks[i].before.end <= 6 {
            i += 1;
        }
        let old_start = (hunks[first].before.start as usize).saturating_sub(3);
        let new_start = (hunks[first].after.start as usize).saturating_sub(3);
        let old_end = (hunks[i].before.end as usize + 3).min(a.len());
        let new_end = (hunks[i].after.end as usize + 3).min(b.len());
        let old_lines = old_end - old_start;
        let new_lines = new_end - new_start;
        writeln!(
            out,
            "@@ -{},{} +{},{} @@",
            old_start + usize::from(old_lines != 0),
            old_lines,
            new_start + usize::from(new_lines != 0),
            new_lines
        )
        .map_err(io)?;
        let mut cursor = old_start;
        for hunk in &hunks[first..=i] {
            lines(out, ' ', &a[cursor..hunk.before.start as usize])?;
            lines(
                out,
                '-',
                &a[hunk.before.start as usize..hunk.before.end as usize],
            )?;
            lines(
                out,
                '+',
                &b[hunk.after.start as usize..hunk.after.end as usize],
            )?;
            cursor = hunk.before.end as usize;
        }
        lines(out, ' ', &a[cursor..old_end])?;
        i += 1;
    }
    Ok(())
}
fn lines(out: &mut impl Write, marker: char, items: &[&str]) -> CoreResult<()> {
    for line in items {
        write!(out, "{marker}{line}").map_err(io)?;
        if !line.ends_with('\n') {
            writeln!(out, "\n\\ No newline at end of file").map_err(io)?;
        }
    }
    Ok(())
}
