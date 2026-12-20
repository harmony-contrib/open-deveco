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
