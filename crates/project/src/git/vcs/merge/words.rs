//! Word edits are relative to the common ancestor. Never infer a merge by
//! combining the final strings or by discarding whitespace.
use super::ConflictRegion;
use imara_diff::{Algorithm, Diff, InternedInput};
use open_deveco_core::plugin::vcs::ConflictEdits;
use std::ops::Range;

#[derive(PartialEq)]
struct Edit<'a> {
    before: Range<usize>,
    after: Range<usize>,
    replacement: &'a str,
}

// Keep identifiers intact, punctuation separate, and preserve all byte
// boundaries (including CRLF) for the eventual replacement.
fn offsets(source: &str) -> Vec<usize> {
    let mut starts = Vec::new();
    let mut previous = None;
    for (at, ch) in source.char_indices() {
        let group = if ch.is_alphanumeric() || ch == '_' {
            Some(0)
        } else if ch == ' ' || ch == '\t' {
            Some(1)
        } else {
            None
        };
        if group.is_none() || previous != group {
            starts.push(at);
        }
        previous = group;
    }
    starts.push(source.len());
    starts
}

fn edits<'a>(a: &str, b: &'a str) -> Vec<Edit<'a>> {
    if a == b {
        return Vec::new();
    }
    let before = offsets(a);
    let after = offsets(b);
    let mut input = InternedInput::default();
    input.update_before(before.windows(2).map(|w| &a[w[0]..w[1]]));
    input.update_after(after.windows(2).map(|w| &b[w[0]..w[1]]));
    Diff::compute(Algorithm::Histogram, &input)
        .hunks()
        .map(|h| {
            let old = before[h.before.start as usize]..before[h.before.end as usize];
            let new = after[h.after.start as usize]..after[h.after.end as usize];
            Edit {
                before: old,
                replacement: &b[new.clone()],
                after: new,
            }
        })
        .collect()
}

fn combine(base: &str, mut all: Vec<Edit<'_>>) -> Option<String> {
    all.sort_by_key(|e| (e.before.start, e.before.end));
    all.dedup_by(|a, b| a.before == b.before && a.replacement == b.replacement);
    let mut result = String::new();
    let mut cursor = 0;
    let mut last_start = None;
    for e in all {
        // Two different insertions at the same boundary have no safe order.
        if e.before.start < cursor || last_start == Some(e.before.start) {
            return None;
        }
        result.push_str(&base[cursor..e.before.start]);
        result.push_str(e.replacement);
        last_start = Some(e.before.start);
        cursor = e.before.end;
    }
    result.push_str(&base[cursor..]);
    Some(result)
}

pub(super) fn analyze(r: &ConflictRegion) -> ConflictEdits {
    let mut out = ConflictEdits::default();
    let Some(base) = r.base.as_deref() else {
        for e in edits(&r.ours, &r.theirs) {
            out.words[0].push(e.before);
            out.words[2].push(e.after);
        }
        if r.ours == r.theirs {
            out.simple = Some(r.ours.clone());
        }
        return out;
    };
    let mut all = Vec::new();
    for (i, text) in [(0, &r.ours), (2, &r.theirs)] {
        for edit in edits(base, text) {
            if !edit.before.is_empty() {
                out.words[1].push(edit.before.clone());
            }
            if !edit.after.is_empty() {
                out.words[i].push(edit.after.clone());
            }
            all.push(edit);
        }
    }
    out.words[1].sort_unstable_by_key(|r| (r.start, r.end));
    out.words[1].dedup();
    out.simple = combine(base, all);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    fn sample(a: &str, base: &str, b: &str) -> ConflictEdits {
        analyze(&ConflictRegion {
            range: 0..0,
            ours: a.into(),
            base: Some(base.into()),
            theirs: b.into(),
            edits: Default::default(),
        })
    }
    #[test]
    fn independent_word_changes_keep_crlf_unicode_and_context() {
        let left = "let 名称 = label(42, true)\r\n";
        let base = "let 名称 = label(10, true)\r\n";
        let right = "let 名称 = label(10, false)\r\n";
        let changes = sample(left, base, right);
        assert_eq!(
            changes.simple.as_deref(),
            Some("let 名称 = label(42, false)\r\n")
        );
        assert_eq!(&left[changes.words[0][0].clone()], "42");
        assert_eq!(&right[changes.words[2][0].clone()], "false");
        assert_eq!(changes.words[1].len(), 2);
    }
    #[test]
    fn shared_edits_are_deduplicated_but_overlaps_require_a_choice() {
        assert!(sample("red", "blue", "yellow").simple.is_none());
        assert!(sample("a(1)", "a()", "a(2)").simple.is_none());
        assert!(sample("a ", "a", "a\t").simple.is_none());
        assert_eq!(
            sample("abc()", "abc", "abc()").simple.as_deref(),
            Some("abc()")
        );
        assert_eq!(sample("", "abc", "abc").simple.as_deref(), Some(""));
    }
}
