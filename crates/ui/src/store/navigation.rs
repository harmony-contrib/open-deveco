//! Navigation uses paths, not transient indices in the project tree. History
//! and bookmarks are scoped to the current project and use one-based locations.
use super::{IdeState, state};
use std::collections::{BTreeSet, VecDeque};
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, Eq, PartialEq)]
struct Location {
    path: PathBuf,
    line: u32,
    column: u32,
}

#[derive(Clone, Default)]
pub(super) struct Navigation {
    back: VecDeque<Location>,
    forward: VecDeque<Location>,
    marks: BTreeSet<(PathBuf, u32)>,
    recent: VecDeque<PathBuf>,
    cycling: Vec<PathBuf>,
    last_edit: Option<Location>,
    pub(super) arriving: bool,
}
impl Navigation {
    /// Reconcile only after a successful rescan has added supplemental files.
    /// A new file at a previously removed path must not inherit its bookmarks.
    pub(super) fn retain_files<'a>(&mut self, files: impl Iterator<Item = &'a Path>) {
        if self.marks.is_empty() && self.back.is_empty() && self.forward.is_empty() {
            return;
        }
        let paths: std::collections::HashSet<_> = files.collect();
        self.marks
            .retain(|(path, _)| paths.contains(path.as_path()));
        self.back.retain(|p| paths.contains(p.path.as_path()));
        self.forward.retain(|p| paths.contains(p.path.as_path()));
    }

    fn next_mark(&self, here: Option<&(PathBuf, u32)>) -> Option<&(PathBuf, u32)> {
        self.marks
            .iter()
            .find(|mark| Some(*mark) > here)
            .or_else(|| self.marks.first())
    }

    pub(super) fn visit_tab(&mut self, path: &Path) {
        self.cycling.clear();
        self.recent.retain(|item| item != path);
        self.recent.push_front(path.to_path_buf());
        self.recent.truncate(128);
    }

    pub(super) fn rename(&mut self, old: &Path, new: &Path) {
        for path in self.recent.iter_mut().chain(&mut self.cycling) {
            if path == old {
                *path = new.to_path_buf();
            }
        }
        for p in self.back.iter_mut().chain(self.forward.iter_mut()) {
            if p.path == old {
                p.path = new.to_path_buf();
            }
        }
        self.marks = std::mem::take(&mut self.marks)
            .into_iter()
            .map(|(path, line)| {
                if path == old {
                    (new.to_path_buf(), line)
                } else {
                    (path, line)
                }
            })
            .collect();
    }
}

pub(super) fn ordered_tabs(s: &IdeState) -> Vec<usize> {
    let mut order = s.open_tabs.clone();
    order.sort_by_key(|&idx| {
        if s.active_file_index == Some(idx) {
            0
        } else {
            s.files
                .get(idx)
                .and_then(|f| s.navigation.recent.iter().position(|p| *p == f.full_path))
                .map_or(usize::MAX, |rank| rank + 1)
        }
    });
    order
}

pub(crate) fn recent_tabs() -> Vec<usize> {
    state().with(ordered_tabs)
}

pub(crate) fn end_cycle() {
    if state().with_untracked(|s| !s.navigation.cycling.is_empty()) {
        state().update(|s| s.navigation.cycling.clear());
    }
}

/// Freeze the MRU order for a held modifier. File paths survive tree refreshes.
pub(crate) fn cycle_tabs(backwards: bool) {
    let Some((target, order)) = state().with_untracked(|s| {
        let mut order = s.navigation.cycling.clone();
        let path = |i: usize| s.files.get(i).map(|f| &f.full_path);
        if order.is_empty() {
            order = ordered_tabs(s)
                .into_iter()
                .filter_map(path)
                .cloned()
                .collect();
        }
        let active = path(s.active_file_index?)?;
        let at = order.iter().position(|p| p == active)?;
        for step in 1..order.len() {
            let offset = if backwards { order.len() - step } else { step };
            let next = &order[(at + offset) % order.len()];
            if let Some(&idx) = s.open_tabs.iter().find(|&&i| path(i) == Some(next)) {
                return Some((idx, order));
            }
        }
        None
    }) else {
        return;
    };
    crate::editor::activate_file(target);
    state().update(|s| s.navigation.cycling = order);
}

fn current(s: &IdeState) -> Option<Location> {
    let file = s.files.get(s.active_file_index?)?;
    Some(Location {
        path: file.full_path.clone(),
        line: s.editor_cursor_line,
        column: s.editor_cursor_col,
    })
}
fn push(stack: &mut VecDeque<Location>, point: Location) {
    if stack.back() != Some(&point) {
        if stack.len() == 128 {
            stack.pop_front();
        }
        stack.push_back(point);
    }
}
pub(super) fn remember(s: &mut IdeState) {
    if let Some(point) = current(s) {
        push(&mut s.navigation.back, point);
        s.navigation.forward.clear();
    }
}
pub(super) fn moved(s: &mut IdeState, line: u32) {
    // Caret events from mounting a new buffer and applying a pending jump
    // are part of the same navigation. Typing on adjacent lines is not a jump.
    if s.pending_jump.is_none()
        && !std::mem::take(&mut s.navigation.arriving)
        && s.editor_cursor_line.abs_diff(line) >= 5
    {
        remember(s);
    }
}

// Stacks are pruned once on refresh. Menu and shortcut predicates need
// only skip the current caret, without scanning the tree on every move.
fn destination(s: &IdeState, forward: bool) -> Option<&Location> {
    let stack = if forward {
        &s.navigation.forward
    } else {
        &s.navigation.back
    };
    let active = s.active_file_index.and_then(|idx| s.files.get(idx));
    stack.iter().rev().find(|p| {
        p.line != s.editor_cursor_line
            || p.column != s.editor_cursor_col
            || active.is_none_or(|file| file.full_path != p.path)
    })
}

fn travel(forward: bool) {
    let Some((idx, point)) = state().with_untracked(|s| {
        let point = destination(s, forward)?;
        s.files
            .iter()
            .position(|f| f.full_path == point.path)
            .map(|i| (i, point.clone()))
    }) else {
        return;
    };
    let source = state().with_untracked(current);
    super::editor::select(idx, false);
    state().update(|s| {
        if s.active_file_index != Some(idx) {
            return;
        }
        let nav = &mut s.navigation;
        let (from, to) = if forward {
            (&mut nav.forward, &mut nav.back)
        } else {
            (&mut nav.back, &mut nav.forward)
        };
        while let Some(p) = from.pop_back() {
            if p == point {
                break;
            }
        }
        if let Some(source) = source {
            push(to, source);
        }
        request(s, point.line, point.column);
    });
}

pub(super) fn request(s: &mut IdeState, line: u32, column: u32) {
    s.navigation.arriving = true;
    s.pending_jump = Some((line.saturating_sub(1), column.saturating_sub(1)));
    s.editor_cursor_line = line;
    s.editor_cursor_col = column;
}
pub(crate) fn can_back() -> bool {
    state().with(|s| destination(s, false).is_some())
}
pub(crate) fn can_forward() -> bool {
    state().with(|s| destination(s, true).is_some())
}
pub(crate) fn back() {
    travel(false)
}
pub(crate) fn forward() {
    travel(true)
}
pub(crate) fn jump(line: u32, column: u32) {
    state().update(|s| {
        if (line, column) != (s.editor_cursor_line, s.editor_cursor_col) {
            remember(s);
        }
        request(s, line, column);
    });
}

/// The symbol provider uses one-based lines. A column is a UTF-16 caret
/// offset like the editor's selection model.
pub(crate) fn parse_target(value: &str, at: u32, text: &str) -> Option<(u32, u32)> {
    let (line, column) = value.trim().split_once(':').unwrap_or((value, "1"));
    let line = if line.trim().is_empty() && value.contains(':') {
        at
    } else {
        line.trim().parse().ok()?
    };
    let column = column.trim().parse::<u32>().ok()?;
    let row = text
        .split('\n')
        .nth(line.checked_sub(1)? as usize)?
        .trim_end_matches('\r');
    let offset = column.checked_sub(1)? as usize;
    if offset > row.encode_utf16().count()
        || row
            .encode_utf16()
            .nth(offset)
            .is_some_and(|unit| (0xdc00..=0xdfff).contains(&unit))
    {
        return None;
    }
    Some((line, column))
}

pub(crate) fn toggle_bookmark() {
    state().update(|s| {
        if let Some(point) = current(s) {
            let mark = (point.path, point.line);
            if !s.navigation.marks.remove(&mark) {
                s.navigation.marks.insert(mark);
            }
        }
    });
}
pub(crate) fn bookmarks(split: bool) -> Vec<u32> {
    state().with(|s| {
        let idx = s.pane_index(split);
        let Some(file) = idx.and_then(|i| s.files.get(i)) else {
            return vec![];
        };
        s.navigation
            .marks
            .iter()
            .filter_map(|(p, line)| (p == &file.full_path).then_some(*line))
            .collect()
    })
}
pub(crate) fn has_marks() -> bool {
    state().with(|s| !s.navigation.marks.is_empty())
}
pub(crate) fn next_bookmark() {
    if let Some((p, l)) = state().with_untracked(|s| {
        let here = current(s).map(|c| (c.path, c.line));
        s.navigation.next_mark(here.as_ref()).cloned()
    }) {
        super::open_diagnostic_location(p, l, 1);
    }
}
pub(crate) fn can_last_edit() -> bool {
    state().with(|s| s.navigation.last_edit.is_some())
}
pub(crate) fn last_edit() {
    if let Some(loc) = state().with_untracked(|s| s.navigation.last_edit.clone()) {
        super::open_diagnostic_location(loc.path, loc.line, loc.column);
    }
}
pub(super) fn edited(nav: &mut Navigation, path: &Path, old: &str, new: &str) {
    let equal = old
        .split('\n')
        .zip(new.split('\n'))
        .take_while(|(a, b)| a == b)
        .count() as u32;
    nav.last_edit = Some(Location {
        path: path.to_path_buf(),
        line: equal.saturating_add(1),
        column: 1,
    });
    if !nav.marks.iter().any(|(p, _)| p == path) {
        return;
    }
    let old_count = old.split('\n').count() as u32;
    let count = new.split('\n').count() as u32;
    if count == old_count {
        return;
    }
    let tail = old
        .rsplit('\n')
        .zip(new.rsplit('\n'))
        .take((old_count.min(count) - equal) as usize)
        .take_while(|(a, b)| a == b)
        .count() as u32;
    nav.marks = std::mem::take(&mut nav.marks)
        .into_iter()
        .map(|(p, line)| {
            let line = if p != path || line <= equal {
                line
            } else if line > old_count - tail {
                count.saturating_sub(old_count.saturating_sub(line))
            } else {
                line.min(count - tail).max(1)
            };
            (p, line)
        })
        .collect();
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn navigation_requires_a_real_utf16_caret() {
        let text = "one\n📦abc\n";
        for (value, want) in [
            ("1", Some((1, 1))),
            (" 2:3 ", Some((2, 3))),
            (":6", Some((2, 6))),
            ("3:1", Some((3, 1))),
            ("2:2", None),
            ("4", None),
            ("0", None),
            ("1:0", None),
            ("", None),
            ("2:8", None),
        ] {
            assert_eq!(parse_target(value, 2, text), want, "{value}");
        }
    }
    #[test]
    fn history_availability_matches_the_next_surviving_location_both_ways() {
        let mut s = IdeState::default();
        for name in ["A.ets", "C.ets"] {
            s.files.push(super::super::FileEntry {
                full_path: name.into(),
                path: name.into(),
                display_name: name.into(),
                content: Some("abc".into()),
                language: open_deveco_core::LanguageId::ArkTs,
                dirty: false,
                pinned: false,
            });
        }
        s.active_file_index = Some(0);
        let here = current(&s).unwrap();
        let other = Location {
            path: "C.ets".into(),
            ..here.clone()
        };
        let stale = Location {
            path: "B.ets".into(),
            ..here.clone()
        };
        for stack in [&mut s.navigation.back, &mut s.navigation.forward] {
            stack.extend([other.clone(), stale.clone(), here.clone()]);
        }
        s.navigation
            .retain_files(s.files.iter().map(|f| f.full_path.as_path()));
        for forward in [false, true] {
            assert_eq!(destination(&s, forward), Some(&other));
        }
        s.navigation.retain_files([Path::new("A.ets")].into_iter());
        assert_eq!(destination(&s, false), None);
        assert_eq!(destination(&s, true), None);
        s.editor_cursor_line += 1;
        assert_eq!(destination(&s, true), Some(&here));
        s.navigation.retain_files(std::iter::empty());
        assert!(s.navigation.back.is_empty() && s.navigation.forward.is_empty());
    }

    #[test]
    fn mixed_line_endings_use_logical_utf16_search_positions() {
        let mut state = IdeState::default();
        let text = super::super::format::display(
            "\u{feff}foo\rfoo\r\n🌳中foo foo\n\tfoo\r\n\u{feff}foo".into(),
        );
        for (line, column) in [(1, 1), (2, 1), (3, 4), (3, 8), (4, 2), (5, 2)] {
            request(&mut state, line, column);
            let (row, offset) = state.pending_jump.take().unwrap();
            let word = text
                .split('\n')
                .nth(row as usize)
                .unwrap()
                .encode_utf16()
                .skip(offset as usize)
                .take(3)
                .collect::<Vec<_>>();
            assert_eq!(String::from_utf16(&word).unwrap(), "foo");
        }
    }

    #[test]
    fn initial_buffer_selection_is_part_of_the_file_switch() {
        let mut s = IdeState::default();
        s.files.push(super::super::FileEntry {
            full_path: PathBuf::from("second.ets"),
            path: "second.ets".into(),
            display_name: "second.ets".into(),
            content: Some("a\nb\nc\nd\ne\nf\ng\nh".into()),
            language: open_deveco_core::LanguageId::ArkTs,
            dirty: false,
            pinned: false,
        });
        s.active_file_index = Some(0);
        s.navigation.arriving = true;
        moved(&mut s, 8);
        assert!(s.navigation.back.is_empty());
        s.editor_cursor_line = 8;
        moved(&mut s, 1);
        assert_eq!(s.navigation.back.back().unwrap().line, 8);
    }
    #[test]
    fn a_rescan_removes_missing_bookmarks_before_the_next_jump() {
        let mut nav = Navigation::default();
        let a = Path::new("A.ets");
        let b = Path::new("B.ets");
        let c = Path::new("C.ets");
        nav.marks.extend([(b.into(), 4), (c.into(), 7)]);
        nav.retain_files([a, c].into_iter());
        assert_eq!(nav.next_mark(Some(&(a.into(), 1))), Some(&(c.into(), 7)));
        assert_eq!(nav.next_mark(Some(&(c.into(), 9))), Some(&(c.into(), 7)));
        nav.retain_files([a].into_iter());
        assert!(nav.marks.is_empty());
        nav.retain_files([a, b, c].into_iter());
        assert_eq!(nav.next_mark(None), None);
    }

    #[test]
    fn bookmarks_track_inserted_and_removed_lines() {
        let path = PathBuf::from("source.ets");
        let mut nav = Navigation::default();
        nav.marks.insert((path.clone(), 2));
        edited(&mut nav, &path, "a\nb\nc", "a\nx\nb\nc");
        assert!(nav.marks.contains(&(path.clone(), 3)));
        edited(&mut nav, &path, "a\nx\nb\nc", "a\nb\nc");
        assert!(nav.marks.contains(&(path, 2)));
    }
}
