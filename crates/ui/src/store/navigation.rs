//! Navigation uses paths, not transient indices in the project tree. History
//! and bookmarks are scoped to the current project and use one-based locations.
use super::{GroupId, IdeState, state};
use crate::services::app_services;
use open_deveco_core::{BOOKMARK_MNEMONICS, Bookmark, bookmark_mnemonic};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, Eq, PartialEq)]
struct Location {
    path: PathBuf,
    line: u32,
    column: u32,
}

const SNIPPET_RADIUS: usize = 4;
const RECENT_LOCATION_LIMIT: usize = 50;

/// A code position captured for the Recent Locations switcher with a
/// snapshot of up to four surrounding lines.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct RecentLocation {
    pub path: PathBuf,
    pub line: u32,
    pub column: u32,
    pub changed: bool,
    pub lines: Vec<(u32, String)>,
    pub target: usize,
    pub seq: u64,
}

#[derive(Clone, Default)]
pub(super) struct Navigation {
    back: VecDeque<Location>,
    forward: VecDeque<Location>,
    marks: Vec<Bookmark>,
    recent: VecDeque<PathBuf>,
    cycling: Vec<PathBuf>,
    last_edit: Option<Location>,
    recent_locations: VecDeque<RecentLocation>,
    recent_seq: u64,
    dirty: bool,
    pub(super) arriving: bool,
}

fn snippet(content: Option<&str>, line1: u32) -> (Vec<(u32, String)>, usize) {
    let Some(content) = content else {
        return (vec![(line1.max(1), String::new())], 0);
    };
    let lines: Vec<&str> = content.split('\n').collect();
    let target_idx = (line1.saturating_sub(1) as usize).min(lines.len().saturating_sub(1));
    let start = target_idx.saturating_sub(SNIPPET_RADIUS);
    let end = (target_idx + SNIPPET_RADIUS + 1).min(lines.len());
    let rows = lines[start..end]
        .iter()
        .enumerate()
        .map(|(i, line)| {
            (
                (start + i + 1) as u32,
                line.trim_end_matches('\r').to_owned(),
            )
        })
        .collect();
    (rows, target_idx - start)
}

impl Navigation {
    /// Reconcile only after a successful rescan has added supplemental files.
    /// A new file at a previously removed path must not inherit its bookmarks.
    pub(super) fn retain_files<'a>(&mut self, files: impl Iterator<Item = &'a Path>) {
        if self.marks.is_empty() && self.back.is_empty() && self.forward.is_empty() {
            return;
        }
        let paths: std::collections::HashSet<_> = files.collect();
        let before = self.marks.len();
        self.marks
            .retain(|bookmark| paths.contains(bookmark.path.as_path()));
        if self.marks.len() != before {
            self.dirty = true;
        }
        self.recent_locations
            .retain(|location| paths.contains(location.path.as_path()));
        self.back.retain(|p| paths.contains(p.path.as_path()));
        self.forward.retain(|p| paths.contains(p.path.as_path()));
    }

    fn sort_marks(&mut self) {
        self.marks
            .sort_by(|a, b| (a.path.as_path(), a.line).cmp(&(b.path.as_path(), b.line)));
        self.marks
            .dedup_by(|a, b| a.path == b.path && a.line == b.line);
    }

    fn next_mark(&self, here: Option<&(PathBuf, u32)>) -> Option<&Bookmark> {
        let after = |bookmark: &&Bookmark| match here {
            Some((path, line)) => {
                (bookmark.path.as_path(), bookmark.line) > (path.as_path(), *line)
            }
            None => true,
        };
        self.marks.iter().find(after).or_else(|| self.marks.first())
    }

    fn previous_mark(&self, here: Option<&(PathBuf, u32)>) -> Option<&Bookmark> {
        let before = |bookmark: &&Bookmark| match here {
            Some((path, line)) => {
                (bookmark.path.as_path(), bookmark.line) < (path.as_path(), *line)
            }
            None => true,
        };
        self.marks
            .iter()
            .rev()
            .find(before)
            .or_else(|| self.marks.last())
    }

    fn record_recent(&mut self, mut location: RecentLocation) {
        if self
            .recent_locations
            .iter()
            .any(|item| item.path == location.path && item.line == location.line && item.changed)
        {
            location.changed = true;
        }
        self.recent_seq = self.recent_seq.wrapping_add(1);
        location.seq = self.recent_seq;
        self.recent_locations
            .retain(|item| !(item.path == location.path && item.line == location.line));
        self.recent_locations.push_front(location);
        self.recent_locations.truncate(RECENT_LOCATION_LIMIT);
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
        if let Some(edit) = self.last_edit.as_mut()
            && edit.path == old
        {
            edit.path = new.to_path_buf();
        }
        let mut changed = false;
        for bookmark in &mut self.marks {
            if bookmark.path == old {
                bookmark.path = new.to_path_buf();
                changed = true;
            }
        }
        if changed {
            self.dirty = true;
            self.sort_marks();
        }
        for location in &mut self.recent_locations {
            if location.path == old {
                location.path = new.to_path_buf();
            }
        }
    }
}

pub(super) fn ordered_tabs(s: &IdeState) -> Vec<usize> {
    let active = s.pane_index(s.groups.focused).or(s.active_file_index);
    let mut order = s.open_tabs.clone();
    order.sort_by_key(|&idx| {
        if active == Some(idx) {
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
        let active_idx = s.pane_index(s.groups.focused).or(s.active_file_index)?;
        let active = path(active_idx)?;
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
    crate::editor::activate_open_tab(target);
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
pub(super) fn moved(s: &mut IdeState, line: u32) -> bool {
    // Caret events from mounting a new buffer and applying a pending jump
    // are part of the same navigation. Typing on adjacent lines is not a jump.
    if s.pending_jump.is_none()
        && !std::mem::take(&mut s.navigation.arriving)
        && s.editor_cursor_line.abs_diff(line) >= 5
    {
        remember(s);
        return true;
    }
    false
}

pub(super) fn record_current_location(s: &mut IdeState) {
    let Some(file) = s.active_file_index.and_then(|i| s.files.get(i)) else {
        return;
    };
    let path = file.full_path.clone();
    let content = file.content.clone();
    let line = s.editor_cursor_line.max(1);
    let column = s.editor_cursor_col.max(1);
    let (lines, target) = snippet(content.as_deref(), line);
    let location = RecentLocation {
        path,
        line,
        column,
        changed: false,
        lines,
        target,
        seq: 0,
    };
    s.navigation.record_recent(location);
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
    let location = s
        .active_file_index
        .and_then(|i| s.files.get(i))
        .map(|file| {
            let path = file.full_path.clone();
            let content = file.content.clone();
            let (lines, target) = snippet(content.as_deref(), line.max(1));
            RecentLocation {
                path,
                line: line.max(1),
                column: column.max(1),
                changed: false,
                lines,
                target,
                seq: 0,
            }
        });
    if let Some(location) = location {
        s.navigation.record_recent(location);
    }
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

fn persist_if_dirty() {
    let pending = state().with_untracked(|s| {
        s.navigation
            .dirty
            .then(|| (s.project.root.clone(), s.navigation.marks.clone()))
    });
    let Some((root, bookmarks)) = pending else {
        return;
    };
    state().update(|s| s.navigation.dirty = false);
    if root.as_os_str().is_empty() {
        return;
    }
    if let Err(error) = app_services().project.save_bookmarks(&root, &bookmarks) {
        log::warn!("Could not save bookmarks: {error}");
    }
}

/// Flush bookmark mutations performed inside another state update (for example
/// line offsets from an editor edit or a file rename).
pub(crate) fn flush() {
    persist_if_dirty();
}

pub(super) fn install(s: &mut IdeState, mut bookmarks: Vec<Bookmark>) {
    bookmarks.sort_by(|a, b| (a.path.as_path(), a.line).cmp(&(b.path.as_path(), b.line)));
    bookmarks.dedup_by(|a, b| a.path == b.path && a.line == b.line);
    let mut mnemonics = BTreeSet::new();
    for bookmark in &mut bookmarks {
        bookmark.mnemonic = bookmark
            .mnemonic
            .and_then(bookmark_mnemonic)
            .filter(|ch| mnemonics.insert(*ch));
    }
    s.navigation = Navigation {
        marks: bookmarks,
        ..Default::default()
    };
}

/// Load persisted bookmarks for the current project root into state.
#[cfg(test)]
pub(crate) fn reload_bookmarks() {
    let root = state().with_untracked(|s| s.project.root.clone());
    let bookmarks = match app_services().project.load_bookmarks(&root) {
        Ok(bookmarks) => bookmarks,
        Err(error) => {
            log::warn!("Could not load bookmarks: {error}");
            Vec::new()
        }
    };
    state().update(|s| install(s, bookmarks));
}

fn current_bookmark(s: &IdeState) -> Option<Bookmark> {
    let location = current(s)?;
    s.navigation
        .marks
        .iter()
        .find(|bookmark| bookmark.same_location(&location.path, location.line))
        .cloned()
}

pub(crate) fn toggle_bookmark() {
    state().update(|s| {
        if let Some(point) = current(s) {
            let nav = &mut s.navigation;
            if let Some(index) = nav
                .marks
                .iter()
                .position(|mark| mark.same_location(&point.path, point.line))
            {
                nav.marks.remove(index);
            } else {
                nav.marks
                    .push(Bookmark::new(point.path, point.line, point.column));
                nav.sort_marks();
            }
            nav.dirty = true;
        }
    });
    flush();
}

pub(crate) fn bookmarks(split: impl Into<GroupId>) -> Vec<u32> {
    let split = split.into();
    state().with(|s| {
        let idx = s.pane_index(split);
        let Some(file) = idx.and_then(|i| s.files.get(i)) else {
            return vec![];
        };
        s.navigation
            .marks
            .iter()
            .filter_map(|mark| (mark.path == file.full_path).then_some(mark.line))
            .collect()
    })
}
pub(crate) fn has_marks() -> bool {
    state().with(|s| !s.navigation.marks.is_empty())
}
pub(crate) fn next_bookmark() {
    if let Some(bookmark) = state().with_untracked(|s| {
        let here = current(s).map(|c| (c.path, c.line));
        s.navigation.next_mark(here.as_ref()).cloned()
    }) {
        super::open_diagnostic_location(bookmark.path, bookmark.line, bookmark.column);
    }
}
pub(crate) fn previous_bookmark() {
    if let Some(bookmark) = state().with_untracked(|s| {
        let here = current(s).map(|c| (c.path, c.line));
        s.navigation.previous_mark(here.as_ref()).cloned()
    }) {
        super::open_diagnostic_location(bookmark.path, bookmark.line, bookmark.column);
    }
}

pub(crate) fn cursor_location() -> Option<(PathBuf, u32, u32)> {
    state().with(|s| current(s).map(|location| (location.path, location.line, location.column)))
}

pub(crate) fn bookmarks_all() -> Vec<Bookmark> {
    state().with(|s| s.navigation.marks.clone())
}

/// Groups bookmarks by their list. The empty key is the project's default list.
pub(crate) fn bookmark_groups() -> Vec<(String, Vec<Bookmark>)> {
    state().with(|s| {
        let mut groups: BTreeMap<String, Vec<Bookmark>> = BTreeMap::new();
        groups.entry(String::new()).or_default();
        for bookmark in &s.navigation.marks {
            groups
                .entry(bookmark.list.trim().to_owned())
                .or_default()
                .push(bookmark.clone());
        }
        let default = groups.remove("").unwrap_or_default();
        let mut out = vec![(String::new(), default)];
        out.extend(groups);
        out
    })
}

#[cfg(test)]
pub(crate) fn bookmark_description(path: &Path, line: u32) -> Option<String> {
    state().with(|s| {
        s.navigation
            .marks
            .iter()
            .find(|bookmark| bookmark.same_location(path, line))
            .map(|bookmark| bookmark.description.clone())
    })
}

pub(crate) fn set_bookmark_description(path: &Path, line: u32, description: &str) -> bool {
    let mut changed = false;
    state().update(|s| {
        let Some(bookmark) = s
            .navigation
            .marks
            .iter_mut()
            .find(|bookmark| bookmark.same_location(path, line))
        else {
            return;
        };
        if bookmark.description == description {
            return;
        }
        bookmark.description = description.to_owned();
        s.navigation.dirty = true;
        changed = true;
    });
    if changed {
        flush();
    }
    changed
}

pub(crate) fn remove_bookmark(path: &Path, line: u32) -> bool {
    let mut removed = false;
    state().update(|s| {
        let before = s.navigation.marks.len();
        s.navigation
            .marks
            .retain(|bookmark| !bookmark.same_location(path, line));
        removed = s.navigation.marks.len() != before;
        if removed {
            s.navigation.dirty = true;
        }
    });
    if removed {
        flush();
    }
    removed
}

#[cfg(test)]
pub(crate) fn toggle_bookmark_with_mnemonic(key: char, description: &str) -> bool {
    toggle_bookmark_with_mnemonic_inner(key, description, false)
}

fn toggle_bookmark_with_mnemonic_inner(key: char, description: &str, close_modal: bool) -> bool {
    let Some(mnemonic) = bookmark_mnemonic(key) else {
        return false;
    };
    let mut updated = false;
    let mut saved = None;
    state().update(|s| {
        if close_modal {
            s.show_mnemonic_modal = false;
        }
        let Some(point) = current(s) else {
            return;
        };
        let nav = &mut s.navigation;
        let existing = nav
            .marks
            .iter()
            .position(|mark| mark.same_location(&point.path, point.line));
        if let Some(index) = existing {
            if nav.marks[index].mnemonic == Some(mnemonic) {
                nav.marks.remove(index);
            } else {
                for bookmark in &mut nav.marks {
                    if bookmark.mnemonic == Some(mnemonic) {
                        bookmark.mnemonic = None;
                    }
                }
                nav.marks[index].mnemonic = Some(mnemonic);
                nav.marks[index].description = description.trim().to_owned();
            }
        } else {
            for bookmark in &mut nav.marks {
                if bookmark.mnemonic == Some(mnemonic) {
                    bookmark.mnemonic = None;
                }
            }
            let mut bookmark = Bookmark::new(point.path, point.line, point.column);
            bookmark.description = description.trim().to_owned();
            bookmark.mnemonic = Some(mnemonic);
            nav.marks.push(bookmark);
        }
        nav.sort_marks();
        nav.dirty = true;
        updated = true;
        if close_modal {
            saved = Some((s.project.root.clone(), s.navigation.marks.clone()));
        }
    });
    if let Some((root, bookmarks)) = saved {
        if !root.as_os_str().is_empty()
            && let Err(error) = app_services().project.save_bookmarks(&root, &bookmarks)
        {
            log::warn!("Could not save bookmarks: {error}");
        }
    } else if updated {
        flush();
    }
    updated
}

pub(crate) fn bookmark_for_mnemonic(key: char) -> Option<Bookmark> {
    let mnemonic = bookmark_mnemonic(key)?;
    state().with(|s| {
        s.navigation
            .marks
            .iter()
            .find(|bookmark| bookmark.mnemonic == Some(mnemonic))
            .cloned()
    })
}

pub(crate) fn mnemonic_slots() -> Vec<(char, Option<Bookmark>)> {
    state().with(|s| {
        BOOKMARK_MNEMONICS
            .chars()
            .map(|key| {
                let bookmark = s
                    .navigation
                    .marks
                    .iter()
                    .find(|bookmark| bookmark.mnemonic == Some(key))
                    .cloned();
                (key, bookmark)
            })
            .collect()
    })
}

pub(crate) fn jump_to_mnemonic(key: char) -> bool {
    let Some(bookmark) = bookmark_for_mnemonic(key) else {
        return false;
    };
    super::open_diagnostic_location(bookmark.path, bookmark.line, bookmark.column);
    true
}

pub(crate) fn mnemonic_open() -> bool {
    state().with(|s| s.show_mnemonic_modal)
}
pub(crate) fn open_mnemonic_modal() {
    state().update(|s| {
        s.mnemonic_description = current_bookmark(s)
            .map(|bookmark| bookmark.description)
            .unwrap_or_default();
        s.show_mnemonic_modal = true;
    });
}
pub(crate) fn close_mnemonic_modal() {
    state().update(|s| s.show_mnemonic_modal = false);
}
pub(crate) fn mnemonic_description() -> String {
    state().with(|s| s.mnemonic_description.clone())
}
pub(crate) fn set_mnemonic_description(value: String) {
    state().update(|s| s.mnemonic_description = value);
}
pub(crate) fn choose_mnemonic(key: char) {
    let description = mnemonic_description();
    toggle_bookmark_with_mnemonic_inner(key, &description, true);
}

pub(crate) fn recent_locations_open() -> bool {
    state().with(|s| s.show_recent_locations_modal)
}
pub(crate) fn open_recent_locations() {
    state().update(|s| {
        s.show_recent_locations_modal = true;
        s.recent_locations_query.clear();
        s.recent_locations_changed_only = false;
        s.recent_locations_selected = 0;
    });
}
pub(crate) fn close_recent_locations() {
    state().update(|s| s.show_recent_locations_modal = false);
}
pub(crate) fn recent_locations_query() -> String {
    state().with(|s| s.recent_locations_query.clone())
}
pub(crate) fn set_recent_locations_query(value: String) {
    state().update(|s| {
        s.recent_locations_query = value;
        s.recent_locations_selected = 0;
    });
}
pub(crate) fn recent_locations_changed_only() -> bool {
    state().with(|s| s.recent_locations_changed_only)
}
pub(crate) fn toggle_recent_locations_changed_only() {
    state().update(|s| {
        s.recent_locations_changed_only = !s.recent_locations_changed_only;
        s.recent_locations_selected = 0;
    });
}

pub(crate) fn recent_locations() -> Vec<RecentLocation> {
    let query = recent_locations_query().trim().to_lowercase();
    state().with(|s| {
        s.navigation
            .recent_locations
            .iter()
            .filter(|location| !s.recent_locations_changed_only || location.changed)
            .filter(|location| {
                query.is_empty()
                    || crate::plugins::fuzzy_score(&query, location.path.to_string_lossy().as_ref())
                        .is_some()
                    || location
                        .lines
                        .get(location.target)
                        .is_some_and(|(_, line)| {
                            crate::plugins::fuzzy_score(&query, line).is_some()
                        })
            })
            .cloned()
            .collect()
    })
}

pub(crate) fn recent_locations_selected() -> usize {
    state().with(|s| s.recent_locations_selected)
}
pub(crate) fn move_recent_locations_selection(delta: isize) {
    let len = recent_locations().len();
    if len == 0 {
        return;
    }
    state().update(|s| {
        let current = s.recent_locations_selected.min(len - 1) as isize;
        let next = (current + delta).rem_euclid(len as isize) as usize;
        s.recent_locations_selected = next;
    });
}
pub(crate) fn choose_recent_location(index: usize) -> bool {
    let Some(location) = recent_locations().get(index).cloned() else {
        return false;
    };
    close_recent_locations();
    super::open_diagnostic_location(location.path, location.line, location.column);
    true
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
    let line = equal.saturating_add(1);
    nav.last_edit = Some(Location {
        path: path.to_path_buf(),
        line,
        column: 1,
    });
    let (lines, target) = snippet(Some(new), line);
    nav.record_recent(RecentLocation {
        path: path.to_path_buf(),
        line,
        column: 1,
        changed: true,
        lines,
        target,
        seq: 0,
    });
    if !nav.marks.iter().any(|mark| mark.path == path) {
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
    let mut changed = false;
    for mark in &mut nav.marks {
        let next = if mark.path != path || mark.line <= equal {
            mark.line
        } else if mark.line > old_count - tail {
            count.saturating_sub(old_count.saturating_sub(mark.line))
        } else {
            mark.line.min(count - tail).max(1)
        };
        if next != mark.line {
            mark.line = next;
            changed = true;
        }
    }
    if changed {
        nav.dirty = true;
        nav.sort_marks();
    }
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
        nav.marks
            .extend([Bookmark::new(b, 4, 1), Bookmark::new(c, 7, 1)]);
        nav.retain_files([a, c].into_iter());
        let at = |path: &str, line: u32| (PathBuf::from(path), line);
        assert_eq!(
            nav.next_mark(Some(&at("A.ets", 1)))
                .map(|m| (m.path.clone(), m.line)),
            Some(at("C.ets", 7))
        );
        assert_eq!(
            nav.next_mark(Some(&at("C.ets", 9)))
                .map(|m| (m.path.clone(), m.line)),
            Some(at("C.ets", 7))
        );
        nav.retain_files([a].into_iter());
        assert!(nav.marks.is_empty());
        nav.retain_files([a, b, c].into_iter());
        assert_eq!(nav.next_mark(None), None);
    }

    #[test]
    fn bookmarks_track_inserted_and_removed_lines_and_keep_metadata() {
        let path = PathBuf::from("source.ets");
        let mut nav = Navigation::default();
        let mut mark = Bookmark::new(path.clone(), 2, 4);
        mark.description = "entry".into();
        mark.mnemonic = Some('A');
        mark.list = "Review".into();
        nav.marks.push(mark);
        edited(&mut nav, &path, "a\nb\nc", "a\nx\nb\nc");
        let mark = nav.marks.first().unwrap();
        assert_eq!(mark.line, 3);
        assert_eq!(mark.description, "entry");
        assert_eq!(mark.mnemonic, Some('A'));
        assert_eq!(mark.list, "Review");
        edited(&mut nav, &path, "a\nx\nb\nc", "a\nb\nc");
        assert_eq!(nav.marks.first().unwrap().line, 2);
        assert!(nav.recent_locations.front().unwrap().changed);
    }

    #[test]
    fn mnemonic_assignment_moves_unique_keys_and_previous_wraps() {
        let mut nav = Navigation::default();
        let a = Bookmark {
            path: "A.ets".into(),
            line: 3,
            column: 1,
            description: "first".into(),
            mnemonic: Some('1'),
            list: String::new(),
        };
        let b = Bookmark {
            path: "B.ets".into(),
            line: 5,
            column: 1,
            description: "second".into(),
            mnemonic: Some('A'),
            list: "Review".into(),
        };
        nav.marks = vec![a, b];
        nav.sort_marks();
        assert_eq!(
            nav.previous_mark(Some(&(PathBuf::from("B.ets"), 5)))
                .map(|m| m.mnemonic),
            Some(Some('1'))
        );
        assert_eq!(
            nav.previous_mark(Some(&(PathBuf::from("A.ets"), 3)))
                .map(|m| m.mnemonic),
            Some(Some('A'))
        );
        assert_eq!(
            nav.next_mark(Some(&(PathBuf::from("B.ets"), 9)))
                .map(|m| m.mnemonic),
            Some(Some('1'))
        );
    }

    #[test]
    fn recent_location_snippets_include_four_surrounding_lines_and_filter() {
        let content = "l1\nl2\nl3\nl4\nl5\nl6\nl7\nl8\nl9\nl10";
        let (lines, target) = snippet(Some(content), 5);
        assert_eq!(lines.len(), 9);
        assert_eq!(lines[0].0, 1);
        assert_eq!(lines[4], (5, "l5".into()));
        assert_eq!(target, 4);
        let (edge, target) = snippet(Some(content), 1);
        assert_eq!(edge.len(), 5);
        assert_eq!(target, 0);
        let mut nav = Navigation::default();
        nav.record_recent(RecentLocation {
            path: "src/a.ets".into(),
            line: 5,
            column: 1,
            changed: true,
            lines: lines.clone(),
            target,
            seq: 0,
        });
        nav.record_recent(RecentLocation {
            path: "src/b.ets".into(),
            line: 2,
            column: 1,
            changed: false,
            lines: lines.clone(),
            target,
            seq: 0,
        });
        nav.record_recent(RecentLocation {
            path: "src/a.ets".into(),
            line: 5,
            column: 1,
            changed: true,
            lines,
            target,
            seq: 0,
        });
        assert_eq!(nav.recent_locations.len(), 2);
        assert_eq!(nav.recent_locations[0].path, PathBuf::from("src/a.ets"));
        assert_eq!(nav.recent_locations[1].path, PathBuf::from("src/b.ets"));
        assert!(nav.recent_locations[0].seq > nav.recent_locations[1].seq);
    }

    #[test]
    fn cycle_tabs_preserves_split_membership_across_exclusive_shared_and_multi_step_cycles()
    -> Result<(), String> {
        use nsh_core::prelude::*;

        #[component]
        fn Harness() -> impl IntoElement {
            crate::projects::test_scope();
            crate::theme::apply_ide_theme();
            crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
            crate::plugins::initialize();
            let done = signal(false);

            view()
                .size_full()
                .flex_col()
                .child(crate::controls::secondary_button(
                    "Run Cycle Split Check",
                    move || {
                        // 1. Left/Right exclusive split: Primary=[0], Split=[1].
                        super::super::editor::seed_test_files(&[
                            ("A.ets", "a", false, false),
                            ("B.ets", "b", false, false),
                        ]);
                        super::super::editor::split_and_move_tab(
                            1,
                            GroupId::PRIMARY,
                            super::super::SplitDirection::Right,
                        );
                        super::super::groups::focus_group(GroupId::PRIMARY);
                        assert_eq!(super::super::groups::group_tabs(GroupId::PRIMARY), vec![0]);
                        assert_eq!(super::super::groups::group_tabs(GroupId::SPLIT), vec![1]);
                        assert_eq!(super::super::editor::active_file_index(), Some(0));

                        cycle_tabs(false);
                        assert_eq!(super::super::groups::focused_group(), GroupId::SPLIT);
                        assert_eq!(super::super::editor::active_file_index(), Some(1));
                        assert_eq!(super::super::groups::group_tabs(GroupId::PRIMARY), vec![0]);
                        assert_eq!(super::super::groups::group_tabs(GroupId::SPLIT), vec![1]);

                        end_cycle();
                        cycle_tabs(false);
                        assert_eq!(super::super::groups::focused_group(), GroupId::PRIMARY);
                        assert_eq!(super::super::editor::active_file_index(), Some(0));
                        assert_eq!(super::super::groups::group_tabs(GroupId::PRIMARY), vec![0]);
                        assert_eq!(super::super::groups::group_tabs(GroupId::SPLIT), vec![1]);

                        cycle_tabs(true);
                        assert_eq!(super::super::groups::focused_group(), GroupId::SPLIT);
                        assert_eq!(super::super::editor::active_file_index(), Some(1));
                        assert_eq!(super::super::groups::group_tabs(GroupId::PRIMARY), vec![0]);
                        assert_eq!(super::super::groups::group_tabs(GroupId::SPLIT), vec![1]);
                        end_cycle();

                        // 2. Top/Bottom split with shared + exclusive multi-tab groups.
                        // Primary=[0 (A), 2 (Shared)], Split=[1 (B), 3 (C), 2 (Shared)].
                        state().update(|s| *s = IdeState::default());
                        super::super::editor::seed_test_files(&[
                            ("A.ets", "a", false, false),
                            ("B.ets", "b", false, false),
                            ("Shared.ets", "shared", false, false),
                            ("C.ets", "c", false, false),
                        ]);
                        super::super::editor::split_and_move_tab(
                            1,
                            GroupId::PRIMARY,
                            super::super::SplitDirection::Down,
                        );
                        super::super::editor::move_tab(3, GroupId::PRIMARY, GroupId::SPLIT, None);
                        super::super::groups::focus_group(GroupId::PRIMARY);
                        super::super::editor::select_file(2);
                        super::super::editor::select_file(0);
                        super::super::groups::focus_group(GroupId::SPLIT);
                        super::super::editor::select_file(2);
                        // Now Shared (2) is intentionally in both groups; order becomes [0 (A), 3 (C), 1 (B), 2 (Shared)].
                        super::super::editor::select_file(1);
                        super::super::editor::select_file(3);
                        super::super::groups::focus_group(GroupId::PRIMARY);

                        assert_eq!(
                            super::super::groups::group_tabs(GroupId::PRIMARY),
                            vec![0, 2]
                        );
                        assert_eq!(
                            super::super::groups::group_tabs(GroupId::SPLIT),
                            vec![1, 3, 2]
                        );

                        // Multi-step Ctrl+Tab while modifier is held cycles A -> C -> B -> Shared -> A.
                        cycle_tabs(false);
                        assert_eq!(super::super::groups::focused_group(), GroupId::SPLIT);
                        assert_eq!(super::super::editor::active_file_index(), Some(3));
                        assert_eq!(
                            super::super::groups::group_tabs(GroupId::PRIMARY),
                            vec![0, 2]
                        );
                        assert_eq!(
                            super::super::groups::group_tabs(GroupId::SPLIT),
                            vec![1, 3, 2]
                        );

                        cycle_tabs(false);
                        assert_eq!(super::super::groups::focused_group(), GroupId::SPLIT);
                        assert_eq!(super::super::editor::active_file_index(), Some(1));
                        assert_eq!(
                            super::super::groups::group_tabs(GroupId::PRIMARY),
                            vec![0, 2]
                        );
                        assert_eq!(
                            super::super::groups::group_tabs(GroupId::SPLIT),
                            vec![1, 3, 2]
                        );

                        cycle_tabs(false);
                        assert_eq!(super::super::groups::focused_group(), GroupId::SPLIT);
                        assert_eq!(super::super::editor::active_file_index(), Some(2));
                        assert_eq!(
                            super::super::groups::group_tabs(GroupId::PRIMARY),
                            vec![0, 2]
                        );
                        assert_eq!(
                            super::super::groups::group_tabs(GroupId::SPLIT),
                            vec![1, 3, 2]
                        );

                        // Backward step while modifier stays held returns to B in Split without altering tabs.
                        cycle_tabs(true);
                        assert_eq!(super::super::groups::focused_group(), GroupId::SPLIT);
                        assert_eq!(super::super::editor::active_file_index(), Some(1));

                        end_cycle();
                        // Verify departing A before entering Split stayed ahead of skipped inactive C.
                        super::super::editor::select_file(3); // Split active = C
                        super::super::groups::focus_group(GroupId::PRIMARY);
                        super::super::editor::select_file(0); // Primary active = A
                        // Directly activate inactive B in Split from Primary (as Ctrl+Tab would when B is MRU).
                        super::super::editor::select_open_tab(1);
                        assert_eq!(super::super::groups::focused_group(), GroupId::SPLIT);
                        assert_eq!(super::super::editor::active_file_index(), Some(1));
                        // Releasing and pressing Ctrl+Tab returns straight to A in Primary (never detouring via C).
                        end_cycle();
                        cycle_tabs(false);
                        assert_eq!(super::super::groups::focused_group(), GroupId::PRIMARY);
                        assert_eq!(super::super::editor::active_file_index(), Some(0));
                        assert_eq!(
                            super::super::groups::group_tabs(GroupId::PRIMARY),
                            vec![0, 2]
                        );
                        assert_eq!(
                            super::super::groups::group_tabs(GroupId::SPLIT),
                            vec![1, 3, 2]
                        );

                        done.set(true);
                    },
                ))
                .child(when(move || done.get(), || text("cycle-tabs-ok")))
        }

        let mut config = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<Harness>());
        config.viewport = nsh_engine::Size::new(px(900.), px(600.));
        let mut app = nsh_testing::Headless::start(config).unwrap();
        app.wait_for("Run Cycle Split Check")?;
        app.press("Run Cycle Split Check")?;
        app.wait_for("cycle-tabs-ok")?;
        Ok(())
    }
}
