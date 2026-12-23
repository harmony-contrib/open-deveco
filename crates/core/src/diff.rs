//! Pure line-based text diff and recursive directory comparison models.
//!
//! The UI diff editor computes hunks locally from two editable buffers, so it
//! cannot wait on a process or service round trip. Keep the algorithm here,
//! deterministic and free of business dependencies, and share the result
//! types with the project service that compares directories.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

/// One changed block between two texts.
///
/// Line numbers are zero-based and half-open: `old_start..old_start + old_lines`
/// in the left text and `new_start..new_start + new_lines` in the right text.
/// A zero count is a pure insertion or deletion at the given line boundary.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct DiffHunk {
    pub old_start: u32,
    pub old_lines: u32,
    pub new_start: u32,
    pub new_lines: u32,
}

impl DiffHunk {
    /// Whether the hunk only adds lines on the right side.
    pub fn is_insertion(&self) -> bool {
        self.old_lines == 0 && self.new_lines > 0
    }

    /// Whether the hunk only removes lines from the left side.
    pub fn is_deletion(&self) -> bool {
        self.old_lines > 0 && self.new_lines == 0
    }
}

/// The changes between two texts, plus per-line change markers used by the
/// editable two-sided diff view.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TextDiff {
    pub hunks: Vec<DiffHunk>,
    /// One marker per left line: that line belongs to a change.
    pub old_changed: Vec<bool>,
    /// One marker per right line: that line belongs to a change.
    pub new_changed: Vec<bool>,
    pub added: u32,
    pub removed: u32,
    pub old_line_count: u32,
    pub new_line_count: u32,
}

impl TextDiff {
    /// True when both texts have the same lines under the active whitespace
    /// rules.
    pub fn is_empty(&self) -> bool {
        self.hunks.is_empty()
    }

    /// Number of changes.
    pub fn len(&self) -> usize {
        self.hunks.len()
    }

    /// The hunk at `index`, or the first/last hunk when `index` is past an
    /// end. `None` when there are no changes.
    pub fn hunk_at(&self, index: usize) -> Option<&DiffHunk> {
        if self.hunks.is_empty() {
            return None;
        }
        self.hunks.get(index).or_else(|| self.hunks.last())
    }

    /// The next hunk index, wrapping around.
    pub fn next_hunk(&self, current: usize) -> Option<usize> {
        (!self.hunks.is_empty()).then(|| (current + 1) % self.hunks.len())
    }

    /// The previous hunk index, wrapping around.
    pub fn previous_hunk(&self, current: usize) -> Option<usize> {
        (!self.hunks.is_empty()).then(|| {
            let count = self.hunks.len();
            (current % count + count - 1) % count
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Op {
    Equal(usize, usize),
    Delete(usize),
    Insert(usize),
}

/// Split `text` into lines while keeping each line's original ending.
fn split_lines(text: &str) -> Vec<&str> {
    if text.is_empty() {
        Vec::new()
    } else {
        text.split_inclusive('\n').collect()
    }
}

/// Byte offsets of every line boundary, plus `text.len()` at the end.
/// `offsets.len() - 1` is the number of lines.
fn line_offsets(text: &str) -> Vec<usize> {
    let mut offsets = vec![0];
    for (index, byte) in text.bytes().enumerate() {
        if byte == b'\n' {
            offsets.push(index + 1);
        }
    }
    if offsets.last().copied().unwrap_or(0) != text.len() {
        offsets.push(text.len());
    }
    offsets
}

fn normalized(line: &str, ignore_whitespace: bool) -> String {
    if !ignore_whitespace {
        return line.to_owned();
    }
    let (body, ending) = match line.strip_suffix('\n') {
        Some(body) => (body, "\n"),
        None => (line, ""),
    };
    let mut out = String::with_capacity(line.len());
    out.extend(body.chars().filter(|ch| !ch.is_whitespace()));
    out.push_str(ending);
    out
}

fn myers(old: &[String], new: &[String]) -> Vec<Op> {
    let n = old.len() as isize;
    let m = new.len() as isize;
    if n == 0 {
        return (0..new.len()).map(Op::Insert).collect();
    }
    if m == 0 {
        return (0..old.len()).map(Op::Delete).collect();
    }
    let max = (n + m) as usize;
    let offset = max as isize;
    let mut v = vec![0isize; 2 * max + 1];
    let mut trace: Vec<Vec<isize>> = Vec::new();
    'search: for d in 0..=max as isize {
        trace.push(v.clone());
        let mut k = -d;
        while k <= d {
            let idx = (k + offset) as usize;
            let mut x = if k == -d || (k != d && v[idx - 1] < v[idx + 1]) {
                v[idx + 1]
            } else {
                v[idx - 1] + 1
            };
            let mut y = x - k;
            while x < n && y < m && old[x as usize] == new[y as usize] {
                x += 1;
                y += 1;
            }
            v[idx] = x;
            if x >= n && y >= m {
                break 'search;
            }
            k += 2;
        }
    }

    let mut x = n;
    let mut y = m;
    let mut ops = Vec::new();
    for d in (0..trace.len() as isize).rev() {
        let snapshot = &trace[d as usize];
        let k = x - y;
        let idx = (k + offset) as usize;
        let prev_k = if k == -d || (k != d && snapshot[idx - 1] < snapshot[idx + 1]) {
            k + 1
        } else {
            k - 1
        };
        let prev_x = if d == 0 {
            0
        } else {
            snapshot[(prev_k + offset) as usize]
        };
        let prev_y = prev_x - prev_k;
        while x > prev_x && y > prev_y {
            x -= 1;
            y -= 1;
            ops.push(Op::Equal(x as usize, y as usize));
        }
        if d > 0 {
            if x == prev_x {
                y -= 1;
                ops.push(Op::Insert(y as usize));
            } else {
                x -= 1;
                ops.push(Op::Delete(x as usize));
            }
        }
    }
    ops.reverse();
    ops
}

fn diff_ops(old: &[String], new: &[String]) -> Vec<Op> {
    let mut prefix = 0;
    while prefix < old.len() && prefix < new.len() && old[prefix] == new[prefix] {
        prefix += 1;
    }
    let old_rest = old.len() - prefix;
    let new_rest = new.len() - prefix;
    let mut suffix = 0;
    while suffix < old_rest
        && suffix < new_rest
        && old[old.len() - 1 - suffix] == new[new.len() - 1 - suffix]
    {
        suffix += 1;
    }
    let mut ops = Vec::with_capacity(old.len() + new.len());
    for index in 0..prefix {
        ops.push(Op::Equal(index, index));
    }
    let old_mid = &old[prefix..old.len() - suffix];
    let new_mid = &new[prefix..new.len() - suffix];
    for op in myers(old_mid, new_mid) {
        ops.push(match op {
            Op::Equal(i, j) => Op::Equal(i + prefix, j + prefix),
            Op::Delete(i) => Op::Delete(i + prefix),
            Op::Insert(j) => Op::Insert(j + prefix),
        });
    }
    for index in 0..suffix {
        ops.push(Op::Equal(
            old.len() - suffix + index,
            new.len() - suffix + index,
        ));
    }
    ops
}

/// Compare two texts line by line.
///
/// With `ignore_whitespace`, whitespace inside a line is ignored while a
/// missing final line break still counts as a difference.
pub fn diff_text(old: &str, new: &str, ignore_whitespace: bool) -> TextDiff {
    let old_lines = split_lines(old);
    let new_lines = split_lines(new);
    let old_keys: Vec<String> = old_lines
        .iter()
        .map(|line| normalized(line, ignore_whitespace))
        .collect();
    let new_keys: Vec<String> = new_lines
        .iter()
        .map(|line| normalized(line, ignore_whitespace))
        .collect();
    let ops = diff_ops(&old_keys, &new_keys);
    let mut old_changed = vec![false; old_lines.len()];
    let mut new_changed = vec![false; new_lines.len()];
    let mut hunks = Vec::new();
    let mut old_pos = 0usize;
    let mut new_pos = 0usize;
    let mut added = 0u32;
    let mut removed = 0u32;
    let mut index = 0usize;
    while index < ops.len() {
        match ops[index] {
            Op::Equal(..) => {
                old_pos += 1;
                new_pos += 1;
                index += 1;
            }
            _ => {
                let old_start = old_pos;
                let new_start = new_pos;
                let old_lines_count = old_pos;
                let new_lines_count = new_pos;
                while index < ops.len() {
                    match ops[index] {
                        Op::Delete(line) => {
                            old_changed[line] = true;
                            old_pos += 1;
                            removed += 1;
                        }
                        Op::Insert(line) => {
                            new_changed[line] = true;
                            new_pos += 1;
                            added += 1;
                        }
                        Op::Equal(..) => break,
                    }
                    index += 1;
                }
                hunks.push(DiffHunk {
                    old_start: old_start as u32,
                    old_lines: (old_pos - old_lines_count) as u32,
                    new_start: new_start as u32,
                    new_lines: (new_pos - new_lines_count) as u32,
                });
            }
        }
    }
    TextDiff {
        hunks,
        old_changed,
        new_changed,
        added,
        removed,
        old_line_count: old_lines.len() as u32,
        new_line_count: new_lines.len() as u32,
    }
}

fn line_slice<'a>(text: &'a str, offsets: &[usize], start: u32, count: u32) -> &'a str {
    let line_count = offsets.len().saturating_sub(1);
    let start = (start as usize).min(line_count);
    let end = (start + count as usize).min(line_count);
    &text[offsets[start]..offsets[end]]
}

/// Replace `count` lines starting at `start` in `target` with `replacement`.
/// Line breaks are preserved exactly, including a missing final line break.
pub fn splice_lines(target: &str, start: u32, count: u32, replacement: &str) -> String {
    let offsets = line_offsets(target);
    let line_count = offsets.len().saturating_sub(1);
    let start_line = (start as usize).min(line_count);
    let end_line = (start_line + count as usize).min(line_count);
    let start_byte = offsets[start_line];
    let end_byte = offsets[end_line];
    let mut out = String::with_capacity(
        target.len() + replacement.len() + 1usize.saturating_sub(end_byte - start_byte),
    );
    out.push_str(&target[..start_byte]);
    if !replacement.is_empty() {
        if start_byte > 0 && !out.ends_with('\n') {
            out.push('\n');
        }
        out.push_str(replacement);
        if end_byte < target.len() && !replacement.ends_with('\n') {
            out.push('\n');
        }
    }
    out.push_str(&target[end_byte..]);
    out
}

/// Copy a left-side hunk into the right text.
pub fn apply_hunk_left_to_right(left: &str, right: &str, hunk: &DiffHunk) -> String {
    let offsets = line_offsets(left);
    let replacement = line_slice(left, &offsets, hunk.old_start, hunk.old_lines);
    splice_lines(right, hunk.new_start, hunk.new_lines, replacement)
}

/// Copy a right-side hunk into the left text.
pub fn apply_hunk_right_to_left(left: &str, right: &str, hunk: &DiffHunk) -> String {
    let offsets = line_offsets(right);
    let replacement = line_slice(right, &offsets, hunk.new_start, hunk.new_lines);
    splice_lines(left, hunk.old_start, hunk.old_lines, replacement)
}

/// UTF-16 column spans that differ inside a pair of changed lines. Used to
/// draw word-level highlights over line-level tints.
pub type ColumnSpan = (u32, u32);

pub fn changed_columns(old_line: &str, new_line: &str) -> (Vec<ColumnSpan>, Vec<ColumnSpan>) {
    let old_line = old_line.strip_suffix('\n').unwrap_or(old_line);
    let new_line = new_line.strip_suffix('\n').unwrap_or(new_line);
    if old_line == new_line {
        return (Vec::new(), Vec::new());
    }
    let old_chars: Vec<char> = old_line.chars().collect();
    let new_chars: Vec<char> = new_line.chars().collect();
    let mut prefix = 0;
    while prefix < old_chars.len()
        && prefix < new_chars.len()
        && old_chars[prefix] == new_chars[prefix]
    {
        prefix += 1;
    }
    let mut suffix = 0;
    while suffix < old_chars.len() - prefix
        && suffix < new_chars.len() - prefix
        && old_chars[old_chars.len() - 1 - suffix] == new_chars[new_chars.len() - 1 - suffix]
    {
        suffix += 1;
    }
    let span = |chars: &[char], prefix: usize, suffix: usize| -> Vec<(u32, u32)> {
        let start = prefix;
        let end = chars.len() - suffix;
        if start >= end {
            return Vec::new();
        }
        let column = |index: usize| chars[..index].iter().map(|c| c.len_utf16() as u32).sum();
        vec![(column(start), column(end))]
    };
    (
        span(&old_chars, prefix, suffix),
        span(&new_chars, prefix, suffix),
    )
}

/// Status of one path in a recursive directory comparison.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ComparisonStatus {
    /// Present only on the left side.
    LeftOnly,
    /// Present only on the right side.
    RightOnly,
    /// Present on both sides with different content.
    Modified,
    /// Present on both sides with identical content.
    Unchanged,
}

impl ComparisonStatus {
    /// Whether the entry differs between the two sides.
    pub fn differs(self) -> bool {
        !matches!(self, Self::Unchanged)
    }
}

/// One file entry of a directory comparison.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DirectoryCompareEntry {
    /// Slash-separated path relative to both roots.
    pub relative_path: String,
    pub status: ComparisonStatus,
    pub left_size: Option<u64>,
    pub right_size: Option<u64>,
}

/// Result of comparing two directories recursively.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DirectoryComparison {
    pub left_root: PathBuf,
    pub right_root: PathBuf,
    pub entries: Vec<DirectoryCompareEntry>,
}

/// Entry counts for each directory comparison status.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DirectoryCompareCounts {
    pub left_only: usize,
    pub right_only: usize,
    pub modified: usize,
    pub unchanged: usize,
    pub total: usize,
}

impl DirectoryComparison {
    /// Counts per status, inclusive of unchanged files.
    pub fn counts(&self) -> DirectoryCompareCounts {
        let mut counts = DirectoryCompareCounts::default();
        for entry in &self.entries {
            counts.total += 1;
            match entry.status {
                ComparisonStatus::LeftOnly => counts.left_only += 1,
                ComparisonStatus::RightOnly => counts.right_only += 1,
                ComparisonStatus::Modified => counts.modified += 1,
                ComparisonStatus::Unchanged => counts.unchanged += 1,
            }
        }
        counts
    }

    /// Entries matching a filter.
    pub fn entries_matching(
        &self,
        filter: Option<ComparisonStatus>,
    ) -> impl Iterator<Item = &DirectoryCompareEntry> {
        self.entries
            .iter()
            .filter(move |entry| filter.is_none_or(|status| entry.status == status))
    }
}

/// Collect every file under `root` as a slash-separated relative path.
fn walk_files(
    root: &Path,
    prefix: &Path,
    out: &mut BTreeMap<String, PathBuf>,
) -> std::io::Result<()> {
    let mut entries: Vec<_> = std::fs::read_dir(root)?.collect::<std::io::Result<Vec<_>>>()?;
    entries.sort_by_key(|entry| entry.file_name());
    for entry in entries {
        let file_type = entry.file_type()?;
        if file_type.is_symlink() {
            continue;
        }
        let relative = prefix.join(entry.file_name());
        if file_type.is_dir() {
            walk_files(&entry.path(), &relative, out)?;
        } else if file_type.is_file() {
            let key = relative
                .components()
                .map(|part| part.as_os_str().to_string_lossy())
                .collect::<Vec<_>>()
                .join("/");
            out.insert(key, entry.path());
        }
    }
    Ok(())
}

fn walk_relative(root: &Path) -> crate::CoreResult<BTreeMap<String, PathBuf>> {
    let metadata = std::fs::metadata(root).map_err(|error| {
        crate::CoreError::InvalidInput(format!("cannot access {}: {error}", root.display()))
    })?;
    if !metadata.is_dir() {
        return Err(crate::CoreError::InvalidInput(format!(
            "not a directory: {}",
            root.display()
        )));
    }
    let mut out = BTreeMap::new();
    walk_files(root, Path::new(""), &mut out).map_err(|error| {
        crate::CoreError::Internal(format!("cannot scan {}: {error}", root.display()))
    })?;
    Ok(out)
}

/// Recursively compare two directories by content, returning entries sorted by
/// relative path.
pub fn compare_directories(
    left_root: &Path,
    right_root: &Path,
) -> crate::CoreResult<DirectoryComparison> {
    let left = walk_relative(left_root)?;
    let right = walk_relative(right_root)?;
    let paths: BTreeSet<String> = left.keys().chain(right.keys()).cloned().collect();
    let mut entries = Vec::with_capacity(paths.len());
    for relative_path in paths {
        match (left.get(&relative_path), right.get(&relative_path)) {
            (Some(left_path), None) => entries.push(DirectoryCompareEntry {
                relative_path,
                status: ComparisonStatus::LeftOnly,
                left_size: std::fs::metadata(left_path).ok().map(|m| m.len()),
                right_size: None,
            }),
            (None, Some(right_path)) => entries.push(DirectoryCompareEntry {
                relative_path,
                status: ComparisonStatus::RightOnly,
                left_size: None,
                right_size: std::fs::metadata(right_path).ok().map(|m| m.len()),
            }),
            (Some(left_path), Some(right_path)) => {
                let left_meta = std::fs::metadata(left_path).ok();
                let right_meta = std::fs::metadata(right_path).ok();
                let left_size = left_meta.as_ref().map(|m| m.len());
                let right_size = right_meta.as_ref().map(|m| m.len());
                let same_size = left_size.is_some() && left_size == right_size;
                let identical =
                    same_size && std::fs::read(left_path).ok() == std::fs::read(right_path).ok();
                entries.push(DirectoryCompareEntry {
                    relative_path,
                    status: if identical {
                        ComparisonStatus::Unchanged
                    } else {
                        ComparisonStatus::Modified
                    },
                    left_size,
                    right_size,
                });
            }
            (None, None) => {}
        }
    }
    Ok(DirectoryComparison {
        left_root: left_root.to_path_buf(),
        right_root: right_root.to_path_buf(),
        entries,
    })
}

/// Copy one file or directory tree from `source` to `target`, replacing an
/// existing file at the destination and creating missing parent directories.
pub fn sync_comparison_entry(source: &Path, target: &Path) -> crate::CoreResult<()> {
    let metadata = std::fs::metadata(source).map_err(|error| {
        crate::CoreError::InvalidInput(format!("cannot access {}: {error}", source.display()))
    })?;
    if let Some(parent) = target.parent() {
        std::fs::create_dir_all(parent).map_err(|error| {
            crate::CoreError::Internal(format!("cannot create {}: {error}", parent.display()))
        })?;
    }
    if metadata.is_dir() {
        copy_directory(source, target)
    } else {
        std::fs::copy(source, target).map(|_| ()).map_err(|error| {
            crate::CoreError::ProcessFailed(format!(
                "cannot copy {} to {}: {error}",
                source.display(),
                target.display()
            ))
        })
    }
}

fn copy_directory(source: &Path, target: &Path) -> crate::CoreResult<()> {
    std::fs::create_dir_all(target).map_err(|error| {
        crate::CoreError::Internal(format!("cannot create {}: {error}", target.display()))
    })?;
    for entry in std::fs::read_dir(source).map_err(|error| {
        crate::CoreError::Internal(format!("cannot read {}: {error}", source.display()))
    })? {
        let entry = entry.map_err(|error| crate::CoreError::Internal(error.to_string()))?;
        let file_type = entry
            .file_type()
            .map_err(|error| crate::CoreError::Internal(error.to_string()))?;
        if file_type.is_symlink() {
            continue;
        }
        let destination = target.join(entry.file_name());
        if file_type.is_dir() {
            copy_directory(&entry.path(), &destination)?;
        } else if file_type.is_file() {
            std::fs::copy(entry.path(), &destination).map_err(|error| {
                crate::CoreError::ProcessFailed(format!(
                    "cannot copy {}: {error}",
                    destination.display()
                ))
            })?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn computes_contiguous_hunks_and_line_markers() {
        let diff = diff_text("a\nb\nc\nd\n", "a\nB\nc\nd\nE\n", false);
        assert_eq!(
            diff.hunks,
            vec![
                DiffHunk {
                    old_start: 1,
                    old_lines: 1,
                    new_start: 1,
                    new_lines: 1,
                },
                DiffHunk {
                    old_start: 4,
                    old_lines: 0,
                    new_start: 4,
                    new_lines: 1,
                },
            ]
        );
        assert_eq!(diff.old_changed, vec![false, true, false, false]);
        assert_eq!(diff.new_changed, vec![false, true, false, false, true]);
        assert_eq!((diff.added, diff.removed), (2, 1));
    }

    #[test]
    fn ignore_whitespace_keeps_a_missing_final_line_break() {
        let spaced = diff_text("let x = 1;\n", "  let   x=1;\n", true);
        assert!(spaced.is_empty());
        let missing_newline = diff_text("let x = 1;\n", "let x = 1;", true);
        assert_eq!(missing_newline.len(), 1);
    }

    #[test]
    fn applies_hunks_in_both_directions_without_changing_line_endings() {
        let left = "one\ntwo\nthree\nfour\n";
        let right = "one\nTWO\nthree\nfour\nfive\n";
        let diff = diff_text(left, right, false);
        assert_eq!(diff.len(), 2);
        let first = diff.hunks[0];
        let updated_right = apply_hunk_left_to_right(left, right, &first);
        assert_eq!(updated_right, "one\ntwo\nthree\nfour\nfive\n");
        let second = diff.hunks[1];
        let updated_left = apply_hunk_right_to_left(left, right, &second);
        assert_eq!(updated_left, "one\ntwo\nthree\nfour\nfive\n");
    }

    #[test]
    fn inserting_after_a_line_without_a_newline_adds_the_separator() {
        assert_eq!(splice_lines("a\nb", 2, 0, "c\n"), "a\nb\nc\n");
        assert_eq!(splice_lines("a\nb", 0, 1, "x"), "x\nb");
    }

    #[test]
    fn changed_columns_report_utf16_word_ranges() {
        let (old, new) = changed_columns("let value = 1;", "let value = 22;");
        assert_eq!(old, vec![(12, 13)]);
        assert_eq!(new, vec![(12, 14)]);
        let (old, new) = changed_columns("same", "same");
        assert!(old.is_empty() && new.is_empty());
    }

    #[test]
    fn compares_directories_recursively_and_syncs_files() {
        let root = std::env::temp_dir().join(format!(
            "open-deveco-diff-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let left = root.join("left");
        let right = root.join("right");
        std::fs::create_dir_all(left.join("entry/src")).unwrap();
        std::fs::create_dir_all(right.join("entry/src")).unwrap();
        std::fs::write(left.join("entry/src/Main.ets"), "left").unwrap();
        std::fs::write(right.join("entry/src.json"), "same").unwrap();
        std::fs::write(left.join("entry/src.json"), "same").unwrap();
        std::fs::write(right.join("entry/src/Main.ets"), "right").unwrap();
        std::fs::write(left.join("only-left.txt"), "a").unwrap();
        std::fs::write(right.join("only-right.txt"), "b").unwrap();

        let comparison = compare_directories(&left, &right).unwrap();
        let counts = comparison.counts();
        assert_eq!(
            counts,
            DirectoryCompareCounts {
                left_only: 1,
                right_only: 1,
                modified: 1,
                unchanged: 1,
                total: 4,
            }
        );
        let modified = comparison
            .entries
            .iter()
            .find(|entry| entry.relative_path == "entry/src/Main.ets")
            .unwrap();
        assert_eq!(modified.status, ComparisonStatus::Modified);

        sync_comparison_entry(
            &left.join("only-left.txt"),
            &right.join("nested/only-left.txt"),
        )
        .unwrap();
        assert_eq!(
            std::fs::read_to_string(right.join("nested/only-left.txt")).unwrap(),
            "a"
        );
        let _ = std::fs::remove_dir_all(root);
    }
}
