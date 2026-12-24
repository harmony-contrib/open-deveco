//! Linked editing belongs to a single buffer revision and one original
//! selection. Rebase peers as typing continues between debounced queries.
use super::*;
use nsh_base::editor::EditorEdit;
use regex::Regex;

#[derive(Clone, Default)]
struct Pairs(std::collections::HashMap<GroupId, Group>);

#[derive(Clone)]
struct Group {
    path: PathBuf,
    source: SharedString,
    primary: usize,
    ranges: Vec<TextRange>,
    pattern: Regex,
}

impl Group {
    fn new(
        path: PathBuf,
        text: SharedString,
        pos: TextPosition,
        mut links: LinkedEditingRanges,
    ) -> Option<Self> {
        let ranges = &mut links.ranges;
        if !(2..=256).contains(&ranges.len()) || ranges.iter().any(|r| r.start.line != r.end.line) {
            return None;
        }
        ranges.sort_by_key(|r| (r.start.line, r.start.column));
        let primary = ranges.iter().position(|r| {
            pos.line == r.start.line && (r.start.column..=r.end.column).contains(&pos.column)
        })?;
        if text.starts_with('\u{feff}') {
            for r in ranges.iter_mut().filter(|r| r.start.line == 0) {
                r.start.column = r.start.column.checked_sub(1)?;
                r.end.column = r.end.column.checked_sub(1)?;
            }
        }
        let source = format::display(text);
        let spans = TextRange::byte_ranges(&source, ranges.iter().copied()).ok()?;
        let pattern = Regex::new(&format!(
            r"\A(?:{})\z",
            links.word_pattern.as_deref().unwrap_or(r"[\w$:\-]+")
        ))
        .ok()?;
        let name = &source[spans[primary].clone()];
        if name.is_empty()
            || !pattern.is_match(name)
            || spans.iter().any(|r| &source[r.clone()] != name)
        {
            return None;
        }
        Some(Self {
            path,
            source,
            primary,
            ranges: links.ranges,
            pattern,
        })
    }

    /// Only mirror a change confined to the original word. Pasting a tag,
    /// formatting multiple lines or receiving an unrelated edit ends the link.
    fn apply(&mut self, next: &str) -> Option<Vec<EditorEdit>> {
        let focus = self.ranges[self.primary];
        let span = TextRange::byte_ranges(&self.source, [focus]).ok()?.pop()?;
        let replacement = next
            .strip_prefix(&self.source[..span.start])?
            .strip_suffix(&self.source[span.end..])?;
        if replacement.contains(['\n', '\r'])
            || !replacement.is_empty() && !self.pattern.is_match(replacement)
        {
            return None;
        }
        let width = replacement.encode_utf16().count() as i64;
        let delta = width - i64::from(focus.end.column - focus.start.column);
        let mut edits = Vec::new();
        let mut shift = 0;
        let mut line = None;
        for (i, r) in self.ranges.iter_mut().enumerate() {
            if line != Some(r.start.line) {
                line = Some(r.start.line);
                shift = 0;
            }
            if i != self.primary {
                let mut peer = *r;
                if r.start.line == focus.start.line && i > self.primary {
                    peer.start.column = u32::try_from(i64::from(peer.start.column) + delta).ok()?;
                    peer.end.column = u32::try_from(i64::from(peer.end.column) + delta).ok()?;
                }
                edits.push(EditorEdit::new(range(peer), replacement.to_owned()));
            }
            r.start.column = u32::try_from(i64::from(r.start.column) + shift).ok()?;
            r.end.column = r.start.column.checked_add(width as u32)?;
            shift += delta;
        }
        Some(edits)
    }
}

pub(super) fn install(
    split: impl Into<GroupId>,
    (path, text): (PathBuf, SharedString),
    pos: TextPosition,
    ranges: LinkedEditingRanges,
) {
    let group = split.into();
    let next = Group::new(path, text, pos, ranges);
    crate::projects::local::<Pairs>().update(|p| {
        if let Some(next) = next {
            p.0.insert(group, next);
        } else {
            p.0.remove(&group);
        }
    });
}

pub(super) fn invalidate(split: impl Into<GroupId>, doc: Option<&(PathBuf, SharedString)>) {
    let split = split.into();
    crate::projects::local::<Pairs>().update(|p| {
        if let Some(g) = p.0.get(&split)
            && !doc
                .is_some_and(|(path, s)| path == &g.path && format::display(s.clone()) == g.source)
        {
            p.0.remove(&split);
        }
    })
}

pub(super) fn mirror(split: impl Into<GroupId>, next: &SharedString) -> Option<SharedString> {
    let split = split.into();
    let slot = crate::projects::local::<Pairs>();
    let mut g = slot.with_untracked(|p| p.0.get(&split).cloned())?;
    if g.source == *next {
        return None;
    }
    let (path, old) = document(split)?;
    if path != g.path || format::display(old) != g.source {
        return None;
    }
    let (_, api) = target(split).api()?;
    if api.selections().len() != 1 || api.value() != next.as_str() {
        return None;
    }
    let edits = g.apply(next)?;
    slot.update(|p| {
        p.0.remove(&split);
    });
    api.edit(edits);
    g.source = api.value().into();
    let result = g.source.clone();
    slot.update(|p| {
        p.0.insert(split, g);
    });
    Some(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn group(primary: u32) -> Group {
        let pos = |column| TextPosition { line: 0, column };
        let links = LinkedEditingRanges {
            ranges: [1, 7]
                .map(|c| TextRange {
                    start: pos(c),
                    end: pos(c + 3),
                })
                .to_vec(),
            word_pattern: Some("[a-z]+".into()),
        };
        Group::new("tag.ets".into(), "<tag></tag>".into(), pos(primary), links).unwrap()
    }
    #[test]
    fn mirrors_names_in_either_direction_and_stops_at_word_boundaries() {
        let mut g = group(2);
        let edits = g.apply("<card></tag>").unwrap();
        assert_eq!(edits[0].range.start.column, 8);
        assert_eq!(g.ranges[1].end.column, 12);
        let edits = group(8).apply("<tag></x>").unwrap();
        assert_eq!(edits[0].range.start.column, 1);
        assert!(group(2).apply("<card id></tag>").is_none());
        assert!(group(2).apply("<tag> </tag>").is_none());
    }
}
