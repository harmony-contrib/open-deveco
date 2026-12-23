//! Ranges are UTF-8 byte offsets into the captured editor text. Convert only
//! at the NSH boundary, which uses UTF-16 columns and LF line endings.
use imara_diff::{Algorithm, Diff, InternedInput};
use nsh_base::editor::{EditorPosition, EditorRange};
use nsh_core::prelude::SharedString;
use std::ops::Range;

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Hunk {
    pub range: Range<usize>,
    pub text: SharedString,
}

fn lines(source: &str) -> Vec<usize> {
    std::iter::once(0)
        .chain(source.match_indices('\n').map(|(i, _)| i + 1))
        .chain(std::iter::once(source.len()))
        .collect()
}

pub(super) struct Document<'a> {
    source: &'a str,
    starts: Vec<usize>,
}

impl<'a> Document<'a> {
    pub fn new(source: &'a str) -> Self {
        let mut starts = lines(source);
        starts.pop();
        Self { source, starts }
    }
    pub fn position(&self, byte: usize) -> EditorPosition {
        let line = self.starts.partition_point(|&n| n <= byte) - 1;
        let column = self.source[self.starts[line]..byte].encode_utf16().count();
        EditorPosition::new(line as u32, column as u32)
    }
    pub fn range(&self, r: Range<usize>) -> EditorRange {
        EditorRange::new(self.position(r.start), self.position(r.end))
    }
}

fn changes(before: &str, after: &str) -> Vec<(Range<usize>, Range<usize>)> {
    if before == after {
        return Vec::new();
    }
    let input = InternedInput::new(before, after);
    let mut diff = Diff::compute(Algorithm::Histogram, &input);
    diff.postprocess_lines(&input);
    let a = lines(before);
    let b = lines(after);
    diff.hunks()
        .map(|h| {
            (
                a[h.before.start as usize]..a[h.before.end as usize],
                b[h.after.start as usize]..b[h.after.end as usize],
            )
        })
        .collect()
}

pub(super) fn hunks(before: &str, after: &str, base: usize) -> Vec<Hunk> {
    changes(before, after)
        .into_iter()
        .map(|(old, new)| Hunk {
            range: base + old.start..base + old.end,
            text: after[new].to_owned().into(),
        })
        .collect()
}

/// A line or sub-block inside a hunk. `new` is relative to the hunk text and
/// `old` is absolute in the document the hunk applies to.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct HunkPart {
    pub old: Range<usize>,
    pub new: Range<usize>,
    pub text: SharedString,
}

fn line_offsets(text: &str) -> Vec<(usize, usize)> {
    let mut offset = 0;
    text.split_inclusive('\n')
        .map(|line| {
            let start = offset;
            offset += line.len();
            (start, offset)
        })
        .collect()
}

/// Split a replacement hunk into independently applicable line/block parts.
/// Unequal multi-line replacements remain one sub-block to preserve validity.
pub(super) fn parts_of(original: &str, hunk: &Hunk) -> Vec<HunkPart> {
    let old_text = &original[hunk.range.clone()];
    let new_text = hunk.text.as_str();
    let old_lines = line_offsets(old_text);
    let new_lines = line_offsets(new_text);
    let whole = || {
        vec![HunkPart {
            old: hunk.range.clone(),
            new: 0..new_text.len(),
            text: hunk.text.clone(),
        }]
    };
    if old_text == new_text {
        return Vec::new();
    }
    if old_lines.len() == new_lines.len() && old_lines.len() > 1 {
        let parts: Vec<_> = old_lines
            .iter()
            .zip(new_lines.iter())
            .filter_map(|((os, oe), (ns, ne))| {
                let old_line = &old_text[*os..*oe];
                let new_line = &new_text[*ns..*ne];
                (old_line != new_line).then(|| HunkPart {
                    old: hunk.range.start + os..hunk.range.start + oe,
                    new: *ns..*ne,
                    text: new_line.to_owned().into(),
                })
            })
            .collect();
        if !parts.is_empty() {
            return parts;
        }
        return whole();
    }
    if old_text.is_empty() && new_lines.len() > 1 {
        let parts: Vec<_> = new_lines
            .iter()
            .map(|(ns, ne)| HunkPart {
                old: hunk.range.start..hunk.range.start,
                new: *ns..*ne,
                text: new_text[*ns..*ne].to_owned().into(),
            })
            .collect();
        if parts.len() > 1 {
            return parts;
        }
    }
    whole()
}

/// Apply non-overlapping baseline hunks in order to produce the proposal.
pub(super) fn apply_hunks(before: &str, hunks: &[Hunk]) -> String {
    let mut result = String::with_capacity(before.len());
    let mut cursor = 0;
    for hunk in hunks {
        if hunk.range.start < cursor || hunk.range.end > before.len() {
            continue;
        }
        result.push_str(&before[cursor..hunk.range.start]);
        result.push_str(&hunk.text);
        cursor = hunk.range.end;
    }
    result.push_str(&before[cursor..]);
    result
}

fn saturating_shift(value: usize, delta: isize) -> usize {
    if delta >= 0 {
        value.saturating_add(delta as usize)
    } else {
        value.saturating_sub(delta.unsigned_abs())
    }
}

/// Track a baseline range through non-overlapping hunks applied in order.
pub(super) fn map_range(range: &Range<usize>, hunks: &[Hunk]) -> Range<usize> {
    let mut start = range.start;
    let mut end = range.end;
    for hunk in hunks {
        let delta = hunk.text.len() as isize - hunk.range.len() as isize;
        let inserts_at_start = hunk.range.is_empty() && hunk.range.start == start;
        if hunk.range.end <= start && !inserts_at_start {
            start = saturating_shift(start, delta);
            end = saturating_shift(end, delta);
        } else if hunk.range.start < end && !(hunk.range.start >= range.end && range.is_empty()) {
            end = saturating_shift(end, delta).max(start);
        }
    }
    start..end
}

/// Relocate through unrelated changes. Trimming both edges of each changed
/// run allows a prefix edit on the very same line as the selected code.
/// Never search the whole document for a similar-looking replacement target.
pub(super) struct Alignment<'a> {
    original: &'a str,
    current: &'a str,
    edits: Vec<(Range<usize>, Range<usize>)>,
}

impl<'a> Alignment<'a> {
    pub fn new(original: &'a str, current: &'a str) -> Self {
        let mut edits = Vec::new();
        for (mut old, mut new) in changes(original, current) {
            let a = &original[old.clone()];
            let b = &current[new.clone()];
            let prefix: usize = a
                .chars()
                .zip(b.chars())
                .take_while(|(a, b)| a == b)
                .map(|(ch, _)| ch.len_utf8())
                .sum();
            let suffix: usize = a[prefix..]
                .chars()
                .rev()
                .zip(b[prefix..].chars().rev())
                .take_while(|(a, b)| a == b)
                .map(|(ch, _)| ch.len_utf8())
                .sum();
            old.start += prefix;
            new.start += prefix;
            old.end -= suffix;
            new.end -= suffix;
            // Changes on *both* sides of a selection can occupy one line
            // hunk. Resolve the inner edits without diffing a whole buffer
            // character-by-character when a file has been replaced.
            if old.is_empty() || new.is_empty() || old.len() + new.len() > 8192 {
                edits.push((old, new));
                continue;
            }
            let a = &original[old.clone()];
            let b = &current[new.clone()];
            let mut input = InternedInput::<char>::default();
            input.update_before(a.chars());
            input.update_after(b.chars());
            let offsets = |text: &str, base: usize| {
                text.char_indices()
                    .map(|(byte, _)| base + byte)
                    .chain(std::iter::once(base + text.len()))
                    .collect::<Vec<_>>()
            };
            let x = offsets(a, old.start);
            let y = offsets(b, new.start);
            let diff = Diff::compute(Algorithm::Myers, &input);
            edits.extend(diff.hunks().map(|h| {
                (
                    x[h.before.start as usize]..x[h.before.end as usize],
                    y[h.after.start as usize]..y[h.after.end as usize],
                )
            }));
        }
        Self {
            original,
            current,
            edits,
        }
    }

    pub fn locate(&self, range: &Range<usize>) -> Option<Range<usize>> {
        let offset = self
            .edits
            .partition_point(|(old, _)| old.end <= range.start);
        let mut start = range.start;
        if offset > 0 {
            let (old, new) = &self.edits[offset - 1];
            // An insertion directly at the original empty cursor is ambiguous.
            if range.is_empty() && old.is_empty() && old.end == range.start {
                return None;
            }
            start = new.end + (range.start - old.end);
        }
        if self.edits.get(offset).is_some_and(|(old, _)| {
            old.start < range.end || (range.is_empty() && old.start <= range.start)
        }) {
            return None;
        }
        let found = start..start + range.len();
        (self.current.get(found.clone())? == self.original.get(range.clone())?).then_some(found)
    }
}

/// Incorporate just our accepted edit into the baseline. Any independent
/// edits in the live buffer remain untrusted on the next acceptance.
pub(super) fn advance(original: &mut SharedString, remaining: &mut [Hunk], applied: Hunk) {
    let mut next = original.to_string();
    next.replace_range(applied.range.clone(), &applied.text);
    *original = next.into();
    for hunk in remaining {
        if hunk.range.start >= applied.range.end {
            let shift = |byte| byte - applied.range.len() + applied.text.len();
            hunk.range = shift(hunk.range.start)..shift(hunk.range.end);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parts_split_equal_line_hunks_and_map_ranges_through_pending_edits() {
        let original = "one\ntwo\nthree";
        let hunk = Hunk {
            range: 0..8,
            text: "ONE\nTWO\n".into(),
        };
        let parts = parts_of(original, &hunk);
        assert_eq!(parts.len(), 2);
        assert_eq!(&original[parts[0].old.clone()], "one\n");
        assert_eq!(parts[1].text.as_str(), "TWO\n");
        let mapped = map_range(&(0..original.len()), std::slice::from_ref(&hunk));
        assert_eq!(mapped, 0..original.len());
        let inserted = Hunk {
            range: 0..0,
            text: "prefix\n".into(),
        };
        assert_eq!(
            map_range(&(0..original.len()), &[inserted]),
            0..original.len() + "prefix\n".len()
        );
        assert_eq!(apply_hunks(original, &[hunk]), "ONE\nTWO\nthree");
    }

    #[test]
    fn rebases_the_original_range_without_following_matching_text_elsewhere() {
        let old = "开头\nx = value\nvalue\n";
        let range = old.find("value").unwrap()..old.find("value").unwrap() + 5;
        let live = "🌟\n开头\nlet x = value\nvalue\n";
        let found = Alignment::new(old, live).locate(&range).unwrap();
        assert_eq!(&live[found.clone()], "value");
        assert_eq!(
            Document::new(live).position(found.start),
            EditorPosition::new(2, 8)
        );
        assert_eq!(
            Alignment::new(old, "开头\nx = other\nvalue\n").locate(&range),
            None
        );
        let old = "left(value)right";
        let live = "🌟(value)😀";
        assert_eq!(Alignment::new(old, live).locate(&(5..10)), Some(5..10));
        assert_eq!(Alignment::new("a🌟b", "a🌟xb").locate(&(5..5)), None);
        assert_eq!(Document::new("a🌟b").position(5), EditorPosition::new(0, 3));
    }

    #[test]
    fn accepting_out_of_order_and_rejecting_keeps_newlines_and_unicode() {
        let mut original: SharedString = "A\nB\nC\nD\nE".into();
        let mut items = hunks(&original, "🐾\nA1\nB\nD\nE2", 0);
        assert_eq!(items.len(), 3);
        let skipped = items.remove(1);
        assert!(skipped.text.is_empty());
        let last = items.pop().unwrap();
        advance(&mut original, &mut items, last);
        let first = items.remove(0);
        advance(&mut original, &mut items, first);
        assert_eq!(original.as_str(), "🐾\nA1\nB\nC\nD\nE2");
        let mut items = hunks("x\ny\nz", "a\nb\ny\nc", 0);
        let first = items.remove(0);
        let mut original = SharedString::from("x\ny\nz");
        advance(&mut original, &mut items, first);
        assert_eq!(&original[items[0].range.clone()], "z");
    }
}
