//! Navigation uses paths, not transient indices in the project tree. History
//! and bookmarks are scoped to the current project and use one-based locations.
use super::{GroupId, IdeState, state};
use crate::services::app_services;
use open_deveco_core::model::{BookmarkList, BookmarkListNameError, BookmarkWorkspaceLists};
use open_deveco_core::{BOOKMARK_MNEMONICS, Bookmark, bookmark_mnemonic};
use std::borrow::Cow;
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
const RECENT_FILE_LIMIT: usize = 50;
const EDIT_HISTORY_LIMIT: usize = 128;

/// The single-line range of the newest edit, used to coalesce consecutive
/// typing without merging separate edits elsewhere on the same line.
#[derive(Clone, Debug, PartialEq, Eq)]
struct EditTail {
    path: PathBuf,
    line: u32,
    start_column: u32,
    end_column: u32,
}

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

/// A file-level recent entry, deduplicated by full path.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct RecentFile {
    pub path: PathBuf,
    pub name: String,
    pub location: String,
}

#[derive(Clone, Default)]
pub(super) struct Navigation {
    back: VecDeque<Location>,
    forward: VecDeque<Location>,
    marks: Vec<Bookmark>,
    bookmark_lists: Vec<BookmarkList>,
    active_bookmark_list: String,
    default_list_collapsed: bool,
    breakpoints_collapsed: bool,
    lists_dirty: bool,
    lists_loaded_for: Option<PathBuf>,
    recent: VecDeque<PathBuf>,
    /// Recently opened or focused files, deduplicated by path (most recent first).
    recent_files: VecDeque<PathBuf>,
    /// Recently edited files, deduplicated by path (most recent edit first).
    recent_changed: VecDeque<PathBuf>,
    cycling: Vec<PathBuf>,
    edit_history: VecDeque<Location>,
    edit_cursor: usize,
    edit_tail: Option<EditTail>,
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
        if self.marks.is_empty()
            && self.back.is_empty()
            && self.forward.is_empty()
            && self.recent_files.is_empty()
            && self.recent_changed.is_empty()
            && self.edit_history.is_empty()
        {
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
        self.recent_files
            .retain(|path| paths.contains(path.as_path()));
        self.recent_changed
            .retain(|path| paths.contains(path.as_path()));
        self.back.retain(|p| paths.contains(p.path.as_path()));
        self.forward.retain(|p| paths.contains(p.path.as_path()));
        let retained_before = self
            .edit_history
            .iter()
            .take(self.edit_cursor.min(self.edit_history.len()))
            .filter(|location| paths.contains(location.path.as_path()))
            .count();
        self.edit_history
            .retain(|location| paths.contains(location.path.as_path()));
        self.edit_cursor = retained_before.min(self.edit_history.len());
        if self
            .edit_tail
            .as_ref()
            .is_some_and(|tail| !paths.contains(tail.path.as_path()))
        {
            self.edit_tail = None;
        }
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

    fn push_recent_file(list: &mut VecDeque<PathBuf>, path: &Path) {
        list.retain(|item| item != path);
        list.push_front(path.to_path_buf());
        list.truncate(RECENT_FILE_LIMIT);
    }

    /// Record a file the user opened or focused. Re-visiting an already
    /// recorded path only moves its single entry to the front.
    pub(super) fn visit_file(&mut self, path: &Path) {
        Self::push_recent_file(&mut self.recent_files, path);
    }

    /// Record an edit without adding another entry for each edited position.
    pub(super) fn changed_file(&mut self, path: &Path) {
        Self::push_recent_file(&mut self.recent_files, path);
        Self::push_recent_file(&mut self.recent_changed, path);
    }

    fn dedup_paths(list: &mut VecDeque<PathBuf>) {
        let mut seen = BTreeSet::new();
        list.retain(|path| seen.insert(path.clone()));
    }

    pub(super) fn visit_tab(&mut self, path: &Path) {
        self.edit_tail = None;
        self.cycling.clear();
        self.recent.retain(|item| item != path);
        self.recent.push_front(path.to_path_buf());
        self.recent.truncate(128);
        self.visit_file(path);
    }

    /// The next edit location in one direction and the cursor after visiting it.
    fn edit_destination(&self, forward: bool) -> Option<(Location, usize)> {
        let cursor = if forward {
            self.edit_cursor.checked_add(1)?
        } else {
            self.edit_cursor.checked_sub(1)?
        };
        self.edit_history
            .get(cursor)
            .cloned()
            .map(|location| (location, cursor))
    }

    pub(super) fn rename(&mut self, old: &Path, new: &Path) {
        for path in self.recent.iter_mut().chain(&mut self.cycling) {
            if path == old {
                *path = new.to_path_buf();
            }
        }
        for path in self
            .recent_files
            .iter_mut()
            .chain(self.recent_changed.iter_mut())
        {
            if path == old {
                *path = new.to_path_buf();
            }
        }
        Self::dedup_paths(&mut self.recent_files);
        Self::dedup_paths(&mut self.recent_changed);
        for p in self.back.iter_mut().chain(self.forward.iter_mut()) {
            if p.path == old {
                p.path = new.to_path_buf();
            }
        }
        for edit in &mut self.edit_history {
            if edit.path == old {
                edit.path = new.to_path_buf();
            }
        }
        if let Some(tail) = self.edit_tail.as_mut()
            && tail.path == old
        {
            tail.path = new.to_path_buf();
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
    s.navigation.edit_tail = None;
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
    s.navigation.edit_tail = None;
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

fn sync_lists_from_marks(nav: &mut Navigation) {
    let mut known: BTreeSet<String> = nav
        .bookmark_lists
        .iter()
        .map(|list| list.name.trim().to_owned())
        .collect();
    for mark in &mut nav.marks {
        let trimmed = mark.list.trim().to_owned();
        if mark.list != trimmed {
            mark.list = trimmed.clone();
        }
        if !trimmed.is_empty() && known.insert(trimmed.clone()) {
            nav.bookmark_lists.push(BookmarkList {
                name: trimmed,
                collapsed: false,
            });
        }
    }
    if !nav.active_bookmark_list.is_empty() && !known.contains(nav.active_bookmark_list.trim()) {
        nav.active_bookmark_list.clear();
    }
}

fn bookmark_lists_snapshot(nav: &Navigation) -> BookmarkWorkspaceLists {
    let mut lists = Vec::new();
    let mut seen = BTreeSet::new();
    for list in &nav.bookmark_lists {
        let trimmed = list.name.trim().to_owned();
        if !trimmed.is_empty() && seen.insert(trimmed.clone()) {
            lists.push(BookmarkList {
                name: trimmed,
                collapsed: list.collapsed,
            });
        }
    }
    for mark in &nav.marks {
        let trimmed = mark.list.trim().to_owned();
        if !trimmed.is_empty() && seen.insert(trimmed.clone()) {
            lists.push(BookmarkList {
                name: trimmed,
                collapsed: false,
            });
        }
    }
    let active_list = nav.active_bookmark_list.trim().to_owned();
    let active_list = if !active_list.is_empty() && seen.contains(&active_list) {
        active_list
    } else {
        String::new()
    };
    BookmarkWorkspaceLists {
        lists,
        active_list,
        default_collapsed: nav.default_list_collapsed,
        breakpoints_collapsed: nav.breakpoints_collapsed,
    }
}

fn apply_loaded_lists(nav: &mut Navigation, loaded: BookmarkWorkspaceLists) {
    if !nav.lists_dirty {
        nav.bookmark_lists.clear();
        let mut seen = BTreeSet::new();
        for list in loaded.lists {
            let trimmed = list.name.trim().to_owned();
            if !trimmed.is_empty() && seen.insert(trimmed.clone()) {
                nav.bookmark_lists.push(BookmarkList {
                    name: trimmed,
                    collapsed: list.collapsed,
                });
            }
        }
        let active = loaded.active_list.trim().to_owned();
        nav.active_bookmark_list = if !active.is_empty() && seen.contains(&active) {
            active
        } else {
            String::new()
        };
        nav.default_list_collapsed = loaded.default_collapsed;
        nav.breakpoints_collapsed = loaded.breakpoints_collapsed;
    }
    sync_lists_from_marks(nav);
}

fn persist_if_dirty() {
    let pending = state().with_untracked(|s| {
        let bookmarks = s.navigation.dirty.then(|| s.navigation.marks.clone());
        let lists = s
            .navigation
            .lists_dirty
            .then(|| bookmark_lists_snapshot(&s.navigation));
        (bookmarks.is_some() || lists.is_some()).then(|| (s.project.root.clone(), bookmarks, lists))
    });
    let Some((root, bookmarks, lists)) = pending else {
        return;
    };
    state().update(|s| {
        if bookmarks.is_some() {
            s.navigation.dirty = false;
        }
        if lists.is_some() {
            s.navigation.lists_dirty = false;
        }
    });
    if root.as_os_str().is_empty() {
        return;
    }
    let project = app_services().project;
    if let Some(bookmarks) = bookmarks
        && let Err(error) = project.save_bookmarks(&root, &bookmarks)
    {
        log::warn!("Could not save bookmarks: {error}");
    }
    if let Some(lists) = lists
        && let Err(error) = project.save_bookmark_lists(&root, &lists)
        && !matches!(error, open_deveco_core::CoreError::NotImplemented(_))
    {
        log::warn!("Could not save bookmark lists: {error}");
    }
}

/// Flush bookmark mutations performed inside another state update (for example
/// line offsets from an editor edit or a file rename).
pub(crate) fn flush() {
    persist_if_dirty();
}

pub(crate) fn project_root() -> PathBuf {
    state().with(|s| s.project.root.clone())
}

pub(crate) fn ensure_bookmark_lists_loaded() {
    let root = state().with_untracked(|s| {
        let root = &s.project.root;
        if root.as_os_str().is_empty() || s.navigation.lists_loaded_for.as_ref() == Some(root) {
            None
        } else {
            Some(root.clone())
        }
    });
    let Some(root) = root else {
        return;
    };
    let loaded = app_services().project.load_bookmark_lists(&root);
    state().update(|s| {
        if s.project.root != root || s.navigation.lists_loaded_for.as_ref() == Some(&root) {
            return;
        }
        if let Ok(loaded) = loaded {
            apply_loaded_lists(&mut s.navigation, loaded);
        } else {
            sync_lists_from_marks(&mut s.navigation);
        }
        s.navigation.lists_loaded_for = Some(root);
    });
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
        bookmark.list = bookmark.list.trim().to_owned();
    }
    let mut nav = Navigation {
        marks: bookmarks,
        ..Default::default()
    };
    sync_lists_from_marks(&mut nav);
    s.navigation = nav;
    // Recent files belong to the project session and must not leak into the next one.
    s.show_recent_files_modal = false;
    s.recent_files_query.clear();
    s.recent_files_changed_only = false;
    s.recent_files_selected = 0;
    s.recent_files_return_focus = Default::default();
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
    let lists = if root.as_os_str().is_empty() {
        Ok(BookmarkWorkspaceLists::default())
    } else {
        app_services().project.load_bookmark_lists(&root)
    };
    state().update(|s| {
        install(s, bookmarks);
        if let Ok(loaded) = lists {
            apply_loaded_lists(&mut s.navigation, loaded);
        }
        if !root.as_os_str().is_empty() {
            s.navigation.lists_loaded_for = Some(root);
        }
    });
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
    ensure_bookmark_lists_loaded();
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
                let mut mark = Bookmark::new(point.path, point.line, point.column);
                mark.list = nav.active_bookmark_list.clone();
                nav.marks.push(mark);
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

/// Groups bookmarks by their list, preserving empty named lists.
/// The empty key is the project's default list.
pub(crate) fn bookmark_groups() -> Vec<(String, Vec<Bookmark>)> {
    state().with(|s| {
        let mut grouped: BTreeMap<String, Vec<Bookmark>> = BTreeMap::new();
        for bookmark in &s.navigation.marks {
            grouped
                .entry(bookmark.list.trim().to_owned())
                .or_default()
                .push(bookmark.clone());
        }
        let default = grouped.remove("").unwrap_or_default();
        let mut out = vec![(String::new(), default)];
        let mut seen = BTreeSet::new();
        for list in &s.navigation.bookmark_lists {
            let key = list.name.trim().to_owned();
            if key.is_empty() || !seen.insert(key.clone()) {
                continue;
            }
            let items = grouped.remove(&key).unwrap_or_default();
            out.push((key, items));
        }
        for (key, items) in grouped {
            if !key.is_empty() && seen.insert(key.clone()) {
                out.push((key, items));
            }
        }
        out
    })
}

pub(crate) fn active_bookmark_list() -> String {
    state().with(|s| s.navigation.active_bookmark_list.clone())
}

pub(crate) fn bookmark_collapse_snapshot() -> (bool, BTreeMap<String, bool>, bool) {
    state().with(|s| {
        let mut custom = BTreeMap::new();
        for list in &s.navigation.bookmark_lists {
            let key = list.name.trim().to_owned();
            if !key.is_empty() {
                custom.insert(key, list.collapsed);
            }
        }
        (
            s.navigation.default_list_collapsed,
            custom,
            s.navigation.breakpoints_collapsed,
        )
    })
}

fn mark_lists_mutated(s: &mut IdeState) {
    s.navigation.lists_dirty = true;
    if !s.project.root.as_os_str().is_empty() {
        s.navigation.lists_loaded_for = Some(s.project.root.clone());
    }
}

fn validate_list_name_in_state(
    s: &IdeState,
    name: &str,
    renaming_from: Option<&str>,
    default_label: &str,
) -> Result<String, BookmarkListNameError> {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return Err(BookmarkListNameError::Empty);
    }
    if let Some(old) = renaming_from
        && old.trim().is_empty()
    {
        return Err(BookmarkListNameError::Protected);
    }
    let project_title = s.project.name.trim();
    let fallback_default = default_label.trim();
    if (!project_title.is_empty() && trimmed == project_title)
        || (!fallback_default.is_empty() && trimmed == fallback_default)
    {
        return Err(BookmarkListNameError::Duplicate);
    }
    if let Some(old) = renaming_from
        && trimmed == old.trim()
    {
        return Ok(trimmed.to_owned());
    }
    let old_trimmed = renaming_from.map(str::trim);
    let duplicate_list = s
        .navigation
        .bookmark_lists
        .iter()
        .any(|list| list.name.trim() == trimmed && old_trimmed != Some(list.name.trim()));
    let duplicate_mark_list = s.navigation.marks.iter().any(|mark| {
        let existing = mark.list.trim();
        !existing.is_empty() && existing == trimmed && old_trimmed != Some(existing)
    });
    if duplicate_list || duplicate_mark_list {
        return Err(BookmarkListNameError::Duplicate);
    }
    Ok(trimmed.to_owned())
}

pub(crate) fn validate_bookmark_list_name(
    name: &str,
    renaming_from: Option<&str>,
    default_label: &str,
) -> Result<String, BookmarkListNameError> {
    state().with(|s| validate_list_name_in_state(s, name, renaming_from, default_label))
}

pub(crate) fn create_bookmark_list(
    name: &str,
    default_label: &str,
    make_default: bool,
) -> Result<String, BookmarkListNameError> {
    ensure_bookmark_lists_loaded();
    let mut outcome = Err(BookmarkListNameError::Empty);
    state().update(|s| {
        sync_lists_from_marks(&mut s.navigation);
        match validate_list_name_in_state(s, name, None, default_label) {
            Ok(valid) => {
                s.navigation.bookmark_lists.push(BookmarkList {
                    name: valid.clone(),
                    collapsed: false,
                });
                if make_default {
                    s.navigation.active_bookmark_list = valid.clone();
                }
                mark_lists_mutated(s);
                outcome = Ok(valid);
            }
            Err(err) => outcome = Err(err),
        }
    });
    if outcome.is_ok() {
        flush();
    }
    outcome
}

pub(crate) fn rename_bookmark_list(
    old_name: &str,
    new_name: &str,
    default_label: &str,
    make_default: Option<bool>,
) -> Result<String, BookmarkListNameError> {
    ensure_bookmark_lists_loaded();
    let old_trimmed = old_name.trim().to_owned();
    if old_trimmed.is_empty() {
        return Err(BookmarkListNameError::Protected);
    }
    let mut outcome = Err(BookmarkListNameError::Protected);
    state().update(|s| {
        sync_lists_from_marks(&mut s.navigation);
        let Some(pos) = s
            .navigation
            .bookmark_lists
            .iter()
            .position(|list| list.name.trim() == old_trimmed)
        else {
            outcome = Err(BookmarkListNameError::Protected);
            return;
        };
        match validate_list_name_in_state(s, new_name, Some(&old_trimmed), default_label) {
            Ok(valid) => {
                let mut changed = false;
                if s.navigation.bookmark_lists[pos].name != valid {
                    s.navigation.bookmark_lists[pos].name = valid.clone();
                    for mark in &mut s.navigation.marks {
                        if mark.list.trim() == old_trimmed {
                            mark.list = valid.clone();
                            s.navigation.dirty = true;
                        }
                    }
                    if s.navigation.active_bookmark_list.trim() == old_trimmed {
                        s.navigation.active_bookmark_list = valid.clone();
                    }
                    changed = true;
                }
                if let Some(make_default) = make_default {
                    if make_default && s.navigation.active_bookmark_list != valid {
                        s.navigation.active_bookmark_list = valid.clone();
                        changed = true;
                    } else if !make_default && s.navigation.active_bookmark_list == valid {
                        s.navigation.active_bookmark_list.clear();
                        changed = true;
                    }
                }
                if changed {
                    mark_lists_mutated(s);
                }
                outcome = Ok(valid);
            }
            Err(err) => outcome = Err(err),
        }
    });
    if outcome.is_ok() {
        flush();
    }
    outcome
}

pub(crate) fn delete_bookmark_list(name: &str) -> bool {
    ensure_bookmark_lists_loaded();
    let target = name.trim().to_owned();
    if target.is_empty() {
        return false;
    }
    let mut deleted = false;
    state().update(|s| {
        sync_lists_from_marks(&mut s.navigation);
        let before = s.navigation.bookmark_lists.len();
        s.navigation
            .bookmark_lists
            .retain(|list| list.name.trim() != target);
        if s.navigation.bookmark_lists.len() != before {
            for mark in &mut s.navigation.marks {
                if mark.list.trim() == target {
                    mark.list.clear();
                    s.navigation.dirty = true;
                }
            }
            if s.navigation.active_bookmark_list.trim() == target {
                s.navigation.active_bookmark_list.clear();
            }
            mark_lists_mutated(s);
            deleted = true;
        }
    });
    if deleted {
        flush();
    }
    deleted
}

pub(crate) fn set_active_bookmark_list(name: &str) -> bool {
    ensure_bookmark_lists_loaded();
    let target = name.trim().to_owned();
    let mut changed = false;
    state().update(|s| {
        sync_lists_from_marks(&mut s.navigation);
        let exists = target.is_empty()
            || s.navigation
                .bookmark_lists
                .iter()
                .any(|list| list.name.trim() == target);
        if exists && s.navigation.active_bookmark_list != target {
            s.navigation.active_bookmark_list = target;
            mark_lists_mutated(s);
            changed = true;
        }
    });
    if changed {
        flush();
    }
    changed
}

pub(crate) fn move_bookmark_to_list(path: &Path, line: u32, target_list: &str) -> bool {
    ensure_bookmark_lists_loaded();
    let target = target_list.trim().to_owned();
    let mut changed = false;
    state().update(|s| {
        sync_lists_from_marks(&mut s.navigation);
        let Some(bookmark) = s
            .navigation
            .marks
            .iter_mut()
            .find(|bookmark| bookmark.same_location(path, line))
        else {
            return;
        };
        if bookmark.list.trim() == target {
            return;
        }
        bookmark.list = target.clone();
        s.navigation.dirty = true;
        if !target.is_empty()
            && !s
                .navigation
                .bookmark_lists
                .iter()
                .any(|list| list.name.trim() == target)
        {
            s.navigation.bookmark_lists.push(BookmarkList {
                name: target,
                collapsed: false,
            });
            mark_lists_mutated(s);
        }
        changed = true;
    });
    if changed {
        flush();
    }
    changed
}

pub(crate) fn toggle_bookmark_list_collapsed(key: &str) {
    ensure_bookmark_lists_loaded();
    let target = key.trim().to_owned();
    state().update(|s| {
        sync_lists_from_marks(&mut s.navigation);
        if target.is_empty() {
            s.navigation.default_list_collapsed = !s.navigation.default_list_collapsed;
            mark_lists_mutated(s);
        } else if let Some(list) = s
            .navigation
            .bookmark_lists
            .iter_mut()
            .find(|list| list.name.trim() == target)
        {
            list.collapsed = !list.collapsed;
            mark_lists_mutated(s);
        }
    });
    flush();
}

pub(crate) fn toggle_breakpoints_collapsed() {
    ensure_bookmark_lists_loaded();
    state().update(|s| {
        s.navigation.breakpoints_collapsed = !s.navigation.breakpoints_collapsed;
        mark_lists_mutated(s);
    });
    flush();
}

pub(crate) fn set_all_bookmark_groups_collapsed(collapsed: bool) {
    ensure_bookmark_lists_loaded();
    let mut changed = false;
    state().update(|s| {
        sync_lists_from_marks(&mut s.navigation);
        if s.navigation.default_list_collapsed != collapsed {
            s.navigation.default_list_collapsed = collapsed;
            changed = true;
        }
        if s.navigation.breakpoints_collapsed != collapsed {
            s.navigation.breakpoints_collapsed = collapsed;
            changed = true;
        }
        for list in &mut s.navigation.bookmark_lists {
            if list.collapsed != collapsed {
                list.collapsed = collapsed;
                changed = true;
            }
        }
        if changed {
            mark_lists_mutated(s);
        }
    });
    if changed {
        flush();
    }
}

pub(crate) fn expand_all_bookmark_lists() {
    set_all_bookmark_groups_collapsed(false);
}

pub(crate) fn collapse_all_bookmark_lists() {
    set_all_bookmark_groups_collapsed(true);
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
    ensure_bookmark_lists_loaded();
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
            bookmark.list = nav.active_bookmark_list.clone();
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

pub(crate) fn recent_files_open() -> bool {
    state().with(|s| s.show_recent_files_modal)
}
fn open_recent_files_modal(changed_only: bool) {
    let return_focus = crate::controls::viewport::InputFocus::capture();
    state().update(|s| {
        s.show_recent_files_modal = true;
        s.recent_files_query.clear();
        s.recent_files_changed_only = changed_only;
        s.recent_files_selected = 0;
        s.recent_files_return_focus = return_focus;
    });
}
pub(crate) fn open_recent_files() {
    open_recent_files_modal(false);
}
pub(crate) fn open_recent_changed_files() {
    open_recent_files_modal(true);
}
fn hide_recent_files() -> Option<crate::controls::viewport::InputFocus> {
    let focus = state().with_untracked(|s| {
        s.show_recent_files_modal
            .then_some(s.recent_files_return_focus)
    });
    state().update(|s| {
        if s.show_recent_files_modal {
            s.show_recent_files_modal = false;
            s.recent_files_return_focus = Default::default();
        }
        s.recent_files_changed_only = false;
    });
    focus
}
fn restore_recent_files_focus(focus: crate::controls::viewport::InputFocus) {
    crate::projects::after_render(move || {
        if crate::modals::is_open() {
            return;
        }
        if focus == crate::controls::viewport::InputFocus::None {
            crate::plugins::EditorTarget::active().focus_source();
        } else {
            focus.restore();
        }
    });
}
pub(crate) fn close_recent_files() {
    if let Some(focus) = hide_recent_files() {
        restore_recent_files_focus(focus);
    }
}
pub(crate) fn recent_files_query() -> String {
    state().with(|s| s.recent_files_query.clone())
}
pub(crate) fn set_recent_files_query(value: String) {
    state().update(|s| {
        s.recent_files_query = value;
        s.recent_files_selected = 0;
    });
}
pub(crate) fn recent_files_changed_only() -> bool {
    state().with(|s| s.recent_files_changed_only)
}
pub(crate) fn toggle_recent_files_changed_only() {
    state().update(|s| {
        s.recent_files_changed_only = !s.recent_files_changed_only;
        s.recent_files_selected = 0;
    });
}

fn recent_file_row(path: &Path) -> RecentFile {
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("file")
        .to_owned();
    let location = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .map(|parent| parent.to_string_lossy().replace('\\', "/"))
        .unwrap_or_else(|| path.to_string_lossy().replace('\\', "/"));
    RecentFile {
        path: path.to_path_buf(),
        name,
        location,
    }
}

pub(crate) fn recent_files() -> Vec<RecentFile> {
    let query = recent_files_query().trim().to_lowercase();
    state().with(|s| {
        let changed_only = s.recent_files_changed_only;
        let source = if changed_only {
            &s.navigation.recent_changed
        } else {
            &s.navigation.recent_files
        };
        source
            .iter()
            .filter(|path| s.files.iter().any(|file| &file.full_path == *path))
            .filter(|path| {
                if query.is_empty() {
                    return true;
                }
                let text = path.to_string_lossy();
                let name = path
                    .file_name()
                    .and_then(|name| name.to_str())
                    .unwrap_or_default();
                crate::plugins::fuzzy_score(&query, &text).is_some()
                    || crate::plugins::fuzzy_score(&query, name).is_some()
            })
            .map(|path| recent_file_row(path))
            .collect()
    })
}

pub(crate) fn recent_files_selected() -> usize {
    state().with(|s| s.recent_files_selected)
}
pub(crate) fn move_recent_files_selection(delta: isize) {
    let len = recent_files().len();
    if len == 0 {
        return;
    }
    state().update(|s| {
        let current = s.recent_files_selected.min(len - 1) as isize;
        let next = (current + delta).rem_euclid(len as isize) as usize;
        s.recent_files_selected = next;
    });
}
pub(crate) fn choose_recent_file(index: usize) -> bool {
    let Some(file) = recent_files().get(index).cloned() else {
        return false;
    };
    let return_focus = hide_recent_files();
    let opened = match state().with(|s| {
        s.files
            .iter()
            .position(|entry| entry.full_path == file.path)
    }) {
        Some(index) => {
            if state().with(|s| s.open_tabs.contains(&index)) {
                crate::editor::activate_open_tab(index);
            } else {
                crate::editor::activate_file(index);
            }
            true
        }
        None => super::try_open_diagnostic_location(file.path.clone(), 1, 1),
    };
    if !opened && let Some(focus) = return_focus {
        restore_recent_files_focus(focus);
    }
    opened
}

pub(crate) fn can_last_edit() -> bool {
    state().with(|s| s.navigation.edit_cursor > 0)
}
pub(crate) fn can_next_edit() -> bool {
    state().with(|s| {
        let nav = &s.navigation;
        nav.edit_cursor + 1 < nav.edit_history.len()
    })
}
fn navigate_edit(forward: bool) {
    let Some((location, cursor)) =
        state().with_untracked(|s| s.navigation.edit_destination(forward))
    else {
        return;
    };
    if super::try_open_diagnostic_location(location.path, location.line, location.column) {
        state().update(|s| {
            s.navigation.edit_cursor = cursor;
            s.navigation.edit_tail = None;
        });
    }
}
pub(crate) fn last_edit() {
    navigate_edit(false);
}
pub(crate) fn next_edit() {
    navigate_edit(true);
}

/// Normalize editor text to the LF/no-BOM representation used for caret
/// positions while avoiding an allocation for already normalized buffers.
fn display_text(text: &str) -> Cow<'_, str> {
    let body = text.strip_prefix('\u{feff}').unwrap_or(text);
    if body.contains('\r') {
        Cow::Owned(body.replace("\r\n", "\n").replace('\r', "\n"))
    } else {
        Cow::Borrowed(body)
    }
}

fn common_prefix_bytes(a: &str, b: &str) -> usize {
    let mut bytes = 0;
    for (left, right) in a.chars().zip(b.chars()) {
        if left != right {
            break;
        }
        bytes += left.len_utf8();
    }
    bytes
}

fn common_suffix_bytes(a: &str, b: &str) -> usize {
    let mut bytes = 0;
    for (left, right) in a.chars().rev().zip(b.chars().rev()) {
        if left != right {
            break;
        }
        bytes += left.len_utf8();
    }
    bytes
}

/// One-based line and UTF-16 caret column at a byte offset in `text`.
fn text_position(text: &str, byte: usize) -> (u32, u32) {
    let byte = byte.min(text.len());
    let prefix = &text[..byte];
    let line = prefix.bytes().filter(|&b| b == b'\n').count() as u32 + 1;
    let line_start = prefix.rfind('\n').map_or(0, |index| index + 1);
    let column = prefix[line_start..].encode_utf16().count() as u32 + 1;
    (line, column)
}

pub(super) fn edited(nav: &mut Navigation, path: &Path, old: &str, new: &str) {
    let old = display_text(old);
    let new = display_text(new);
    if old == new {
        return;
    }
    nav.changed_file(path);
    let old = old.as_ref();
    let new = new.as_ref();
    let prefix = common_prefix_bytes(old, new);
    let suffix = common_suffix_bytes(&old[prefix..], &new[prefix..]);
    let new_end = new.len() - suffix;
    let (line, column) = text_position(new, prefix);
    let (end_line, end_column) = text_position(new, new_end);
    let coalesce = nav
        .edit_tail
        .as_ref()
        .filter(|tail| {
            nav.edit_cursor == nav.edit_history.len()
                && tail.path == path
                && tail.line == line
                && line == end_line
                && tail.start_column <= end_column.saturating_add(1)
                && column <= tail.end_column.saturating_add(1)
        })
        .cloned();
    if let Some(tail) = coalesce {
        let start_column = tail.start_column.min(column);
        let end_column = tail.end_column.max(end_column);
        if let Some(last) = nav.edit_history.back_mut() {
            last.path = path.to_path_buf();
            last.line = line;
            last.column = start_column;
        }
        nav.edit_tail = Some(EditTail {
            path: path.to_path_buf(),
            line,
            start_column,
            end_column,
        });
    } else {
        if nav.edit_history.len() == EDIT_HISTORY_LIMIT {
            nav.edit_history.pop_front();
        }
        nav.edit_history.push_back(Location {
            path: path.to_path_buf(),
            line,
            column,
        });
        nav.edit_cursor = nav.edit_history.len();
        nav.edit_tail = (line == end_line).then(|| EditTail {
            path: path.to_path_buf(),
            line,
            start_column: column,
            end_column,
        });
    }
    let (lines, target) = snippet(Some(new), line);
    nav.record_recent(RecentLocation {
        path: path.to_path_buf(),
        line,
        column,
        changed: true,
        lines,
        target,
        seq: 0,
    });
    if !nav.marks.iter().any(|mark| mark.path == path) {
        return;
    }
    let equal = old
        .split('\n')
        .zip(new.split('\n'))
        .take_while(|(a, b)| a == b)
        .count() as u32;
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
    fn recent_files_dedupe_track_edits_rename_and_remove_missing_paths() {
        let mut nav = Navigation::default();
        let a = Path::new("pkgA/Index.ets");
        let b = Path::new("pkgB/Index.ets");
        let c = Path::new("C.ets");
        let renamed = Path::new("pkgA/Renamed.ets");
        let list = |paths: &VecDeque<PathBuf>| paths.iter().cloned().collect::<Vec<_>>();
        for path in [a, b, c] {
            nav.visit_file(path);
        }
        assert_eq!(
            list(&nav.recent_files),
            vec![c.to_path_buf(), b.to_path_buf(), a.to_path_buf()]
        );
        nav.changed_file(a);
        edited(&mut nav, a, "one\ntwo", "one\nchanged");
        nav.changed_file(a);
        assert_eq!(
            list(&nav.recent_files),
            vec![a.to_path_buf(), c.to_path_buf(), b.to_path_buf()]
        );
        assert_eq!(list(&nav.recent_changed), vec![a.to_path_buf()]);
        assert_eq!(nav.recent_files.len(), 3);
        assert_eq!(nav.recent_changed.len(), 1);

        nav.visit_file(renamed);
        nav.changed_file(renamed);
        nav.rename(a, renamed);
        assert_eq!(
            list(&nav.recent_files),
            vec![renamed.to_path_buf(), c.to_path_buf(), b.to_path_buf()]
        );
        assert_eq!(list(&nav.recent_changed), vec![renamed.to_path_buf()]);
        assert!(!nav.recent_files.iter().any(|path| path == a));

        nav.retain_files([b, renamed].into_iter());
        assert_eq!(
            list(&nav.recent_files),
            vec![renamed.to_path_buf(), b.to_path_buf()]
        );
        assert_eq!(list(&nav.recent_changed), vec![renamed.to_path_buf()]);

        let mut only_recent = Navigation::default();
        only_recent.visit_file(c);
        only_recent.retain_files(std::iter::empty());
        assert!(only_recent.recent_files.is_empty());
    }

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

    #[test]
    fn bookmark_lists_validate_rename_collapse_and_preserve_locations() -> Result<(), String> {
        use nsh_core::prelude::*;

        #[component]
        fn ListsStoreHarness() -> impl IntoElement {
            crate::projects::test_scope();
            crate::theme::apply_ide_theme();
            crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
            crate::plugins::initialize();
            let ok = signal(false);

            view()
                .size_full()
                .flex_col()
                .child(crate::controls::secondary_button(
                    "Run Bookmark Lists Store Check",
                    move || {
                        super::super::seed_project_root(PathBuf::from("/samples/nav-lists-342"));
                        state().update(|s| {
                            s.project.name = "MyApp".into();
                        });
                        super::super::editor::seed_test_files(&[
                            ("A.ets", "a1\na2\na3\na4", false, false),
                            ("B.ets", "b1\nb2\nb3\nb4", false, false),
                        ]);

                        assert_eq!(
                            create_bookmark_list("   ", "MyApp", false),
                            Err(BookmarkListNameError::Empty)
                        );
                        assert_eq!(
                            create_bookmark_list("MyApp", "MyApp", false),
                            Err(BookmarkListNameError::Duplicate)
                        );
                        assert_eq!(
                            rename_bookmark_list("", "Renamed", "MyApp", None),
                            Err(BookmarkListNameError::Protected)
                        );
                        assert!(!delete_bookmark_list(""));

                        assert_eq!(
                            create_bookmark_list(" Sprint ", "MyApp", true),
                            Ok("Sprint".into())
                        );
                        assert_eq!(
                            create_bookmark_list("Sprint", "MyApp", false),
                            Err(BookmarkListNameError::Duplicate)
                        );
                        assert_eq!(
                            create_bookmark_list("Review", "MyApp", false),
                            Ok("Review".into())
                        );
                        assert_eq!(active_bookmark_list(), "Sprint");

                        super::super::set_editor_cursor_pos(3, 2);
                        toggle_bookmark();
                        super::super::editor::select_file(1);
                        super::super::set_editor_cursor_pos(2, 4);
                        assert!(toggle_bookmark_with_mnemonic('K', "Second"));
                        assert!(move_bookmark_to_list(Path::new("B.ets"), 2, "Review"));

                        toggle_bookmark_list_collapsed("Review");
                        assert_eq!(
                            bookmark_collapse_snapshot().1.get("Review").copied(),
                            Some(true)
                        );

                        assert_eq!(
                            rename_bookmark_list("Review", "  ", "MyApp", None),
                            Err(BookmarkListNameError::Empty)
                        );
                        assert_eq!(
                            rename_bookmark_list("Review", "Sprint", "MyApp", None),
                            Err(BookmarkListNameError::Duplicate)
                        );
                        assert_eq!(
                            rename_bookmark_list("Review", "QA", "MyApp", Some(true)),
                            Ok("QA".into())
                        );
                        assert_eq!(active_bookmark_list(), "QA");
                        assert_eq!(
                            bookmark_collapse_snapshot().1.get("QA").copied(),
                            Some(true)
                        );

                        let groups = bookmark_groups();
                        assert_eq!(groups.len(), 3);
                        assert_eq!(groups[0].0, "");
                        assert_eq!(groups[1].0, "Sprint");
                        assert_eq!(groups[1].1.len(), 1);
                        assert_eq!(groups[1].1[0].path, PathBuf::from("A.ets"));
                        assert_eq!(groups[1].1[0].line, 3);
                        assert_eq!(groups[2].0, "QA");
                        assert_eq!(groups[2].1.len(), 1);
                        assert_eq!(groups[2].1[0].path, PathBuf::from("B.ets"));
                        assert_eq!(groups[2].1[0].line, 2);
                        assert_eq!(groups[2].1[0].column, 4);
                        assert_eq!(groups[2].1[0].description, "Second");
                        assert_eq!(groups[2].1[0].mnemonic, Some('K'));

                        collapse_all_bookmark_lists();
                        let (def_c, map_c, bp_c) = bookmark_collapse_snapshot();
                        assert!(def_c && bp_c);
                        assert!(map_c.values().all(|&v| v));
                        expand_all_bookmark_lists();
                        let (def_e, map_e, bp_e) = bookmark_collapse_snapshot();
                        assert!(!def_e && !bp_e);
                        assert!(map_e.values().all(|&v| !v));

                        assert!(delete_bookmark_list("QA"));
                        assert_eq!(active_bookmark_list(), "");
                        let after_del = bookmark_groups();
                        assert_eq!(after_del[0].1.len(), 1);
                        assert_eq!(after_del[0].1[0].path, PathBuf::from("B.ets"));

                        ok.set(true);
                    },
                ))
                .child(when(move || ok.get(), || text("bookmark-lists-ok")))
        }

        let mut config =
            nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<ListsStoreHarness>());
        config.viewport = nsh_engine::Size::new(px(900.), px(600.));
        let mut app = nsh_testing::Headless::start(config).unwrap();
        app.wait_for("Run Bookmark Lists Store Check")?;
        app.press("Run Bookmark Lists Store Check")?;
        app.wait_for("bookmark-lists-ok")?;
        Ok(())
    }

    #[test]
    fn recent_files_reopen_closed_files_filter_changes_and_scope_to_project() -> Result<(), String>
    {
        use nsh_core::prelude::*;

        #[component]
        fn RecentFilesFlowHarness() -> impl IntoElement {
            crate::projects::test_scope();
            crate::theme::apply_ide_theme();
            crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
            crate::plugins::initialize();
            crate::workbench::apply_keymap(Default::default());
            crate::workbench::bind(false);
            let done = signal(false);
            view()
                .size_full()
                .flex_col()
                .child(crate::controls::secondary_button(
                    "Run Recent Files Flow",
                    move || {
                        state().update(|s| *s = IdeState::default());
                        super::super::seed_project_root(PathBuf::from("/samples/recent-files-956"));
                        super::super::editor::seed_test_files(&[
                            ("pkgA/Index.ets", "a1\na2\na3\na4\na5", false, false),
                            ("pkgB/Index.ets", "b1\nb2\nb3", false, false),
                            ("C.ets", "c1\nc2", false, false),
                        ]);
                        super::super::editor::select_file(0);
                        super::super::update_active_content("a1\na2\nedit1\na4\na5".into());
                        super::super::set_editor_cursor_pos(4, 1);
                        super::super::update_active_content("a1\na2\nedit1\na4\nedit2".into());
                        super::super::editor::select_file(1);
                        super::super::editor::select_file(2);
                        state().update(|s| s.files[0].dirty = false);
                        super::super::editor::close_tab(0);
                        assert_eq!(state().with(|s| s.open_tabs.clone()), vec![1, 2]);

                        // A edited at two positions is still one file-level entry.
                        let rows = recent_files();
                        assert_eq!(
                            rows.iter()
                                .filter(|row| row.path == Path::new("pkgA/Index.ets"))
                                .count(),
                            1
                        );
                        assert!(rows.iter().any(|row| row.path == Path::new("C.ets")));

                        // Duplicate basenames stay distinct and path search picks one.
                        set_recent_files_query("pkgA".into());
                        let filtered = recent_files();
                        assert_eq!(filtered.len(), 1);
                        assert_eq!(filtered[0].name, "Index.ets");
                        assert_eq!(filtered[0].path, Path::new("pkgA/Index.ets"));
                        assert!(choose_recent_file(0));
                        assert_eq!(super::super::editor::active_file_index(), Some(0));
                        assert!(state().with(|s| s.open_tabs.contains(&0)));

                        // Recently Changed Files excludes browse-only files.
                        set_recent_files_query(String::new());
                        open_recent_changed_files();
                        assert!(recent_files_changed_only());
                        assert_eq!(
                            recent_files()
                                .into_iter()
                                .map(|row| row.path)
                                .collect::<Vec<_>>(),
                            vec![PathBuf::from("pkgA/Index.ets")]
                        );
                        close_recent_files();

                        // Choosing a file open in another split focuses that
                        // group instead of duplicating the tab.
                        super::super::editor::split_and_move_tab(
                            1,
                            GroupId::PRIMARY,
                            super::super::SplitDirection::Right,
                        );
                        super::super::groups::focus_group(GroupId::PRIMARY);
                        let primary_before = super::super::groups::group_tabs(GroupId::PRIMARY);
                        assert_eq!(super::super::groups::group_tabs(GroupId::SPLIT), vec![1]);
                        set_recent_files_query("pkgB".into());
                        let rows = recent_files();
                        assert_eq!(rows.len(), 1);
                        assert_eq!(rows[0].path, Path::new("pkgB/Index.ets"));
                        assert!(choose_recent_file(0));
                        assert_eq!(super::super::groups::focused_group(), GroupId::SPLIT);
                        assert_eq!(super::super::editor::active_file_index(), Some(1));
                        assert_eq!(
                            super::super::groups::group_tabs(GroupId::PRIMARY),
                            primary_before
                        );
                        assert_eq!(super::super::groups::group_tabs(GroupId::SPLIT), vec![1]);

                        // Rename updates both lists once.
                        set_recent_files_query(String::new());
                        state().update(|s| {
                            let old = PathBuf::from("pkgA/Index.ets");
                            let new = PathBuf::from("pkgA/Main.ets");
                            if let Some(file) = s.files.iter_mut().find(|f| f.full_path == old) {
                                file.full_path = new.clone();
                                file.path = "pkgA/Main.ets".into();
                                file.display_name = "Main.ets".into();
                            }
                            s.navigation.rename(&old, &new);
                        });
                        assert_eq!(
                            recent_files()
                                .iter()
                                .filter(|row| row.path == Path::new("pkgA/Main.ets"))
                                .count(),
                            1
                        );
                        assert!(
                            !recent_files()
                                .iter()
                                .any(|row| row.path == Path::new("pkgA/Index.ets"))
                        );

                        // A removed file is pruned from both lists.
                        state().update(|s| {
                            let keep: Vec<PathBuf> = s
                                .files
                                .iter()
                                .filter(|file| file.full_path != Path::new("pkgA/Main.ets"))
                                .map(|file| file.full_path.clone())
                                .collect();
                            s.navigation.retain_files(keep.iter().map(PathBuf::as_path));
                        });
                        open_recent_changed_files();
                        assert!(!recent_files().iter().any(|row| row.name == "Main.ets"));
                        close_recent_files();

                        // Project switch resets file history and a stale picker.
                        open_recent_files();
                        state().update(|s| install(s, Vec::new()));
                        assert!(!recent_files_open());
                        assert!(recent_files().is_empty());
                        done.set(true);
                    },
                ))
                .child(when(move || done.get(), || text("recent-files-flow-ok")))
        }

        let mut config =
            nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<RecentFilesFlowHarness>());
        config.viewport = nsh_engine::Size::new(px(900.), px(600.));
        let mut app = nsh_testing::Headless::start(config).unwrap();
        app.wait_for("Run Recent Files Flow")?;
        app.press("Run Recent Files Flow")?;
        app.wait_for("recent-files-flow-ok")?;
        Ok(())
    }

    fn previous_edit(nav: &mut Navigation) -> Option<Location> {
        let (location, cursor) = nav.edit_destination(false)?;
        nav.edit_cursor = cursor;
        nav.edit_tail = None;
        Some(location)
    }

    fn next_edit_location(nav: &mut Navigation) -> Option<Location> {
        let (location, cursor) = nav.edit_destination(true)?;
        nav.edit_cursor = cursor;
        nav.edit_tail = None;
        Some(location)
    }

    #[test]
    fn edit_history_records_columns_and_walks_both_directions() {
        let mut nav = Navigation::default();
        let a = Path::new("A.ets");
        let b = Path::new("B.ets");
        let c = Path::new("C.ets");
        edited(&mut nav, a, "alpha\nbeta", "alpha\nbeXta");
        edited(&mut nav, b, "one\ntwo", "one\ntwoY");
        nav.visit_tab(c);
        assert_eq!(nav.edit_history.len(), 2);
        assert_eq!(
            nav.edit_history[0],
            Location {
                path: a.into(),
                line: 2,
                column: 3,
            }
        );
        assert_eq!(
            nav.edit_history[1],
            Location {
                path: b.into(),
                line: 2,
                column: 4,
            }
        );
        assert_eq!(previous_edit(&mut nav).unwrap().path, PathBuf::from(b));
        assert_eq!(previous_edit(&mut nav).unwrap().path, PathBuf::from(a));
        assert!(previous_edit(&mut nav).is_none());
        assert_eq!(next_edit_location(&mut nav).unwrap().path, PathBuf::from(b));
        assert!(next_edit_location(&mut nav).is_none());
        assert_eq!(nav.edit_history.len(), 2);
    }

    #[test]
    fn edit_columns_count_utf16_units_and_normalized_lines() {
        let mut nav = Navigation::default();
        let path = Path::new("A.ets");
        edited(&mut nav, path, "📦中文ab", "📦中文Xab");
        assert_eq!(
            nav.edit_history.back().unwrap(),
            &Location {
                path: path.into(),
                line: 1,
                column: 5,
            }
        );
        edited(&mut nav, path, "📦a\n中文b", "📦a\n中X文b");
        assert_eq!(
            nav.edit_history.back().unwrap(),
            &Location {
                path: path.into(),
                line: 2,
                column: 2,
            }
        );
        let crlf = Path::new("C.ets");
        edited(&mut nav, crlf, "\u{feff}a\r\nbc", "\u{feff}a\r\nbXc");
        assert_eq!(
            nav.edit_history.back().unwrap(),
            &Location {
                path: crlf.into(),
                line: 2,
                column: 2,
            }
        );
        assert_eq!(nav.edit_history.len(), 3);
    }

    #[test]
    fn consecutive_typing_coalesces_but_separate_or_browsed_edits_do_not() {
        let mut nav = Navigation::default();
        let path = Path::new("A.ets");
        edited(&mut nav, path, "let x = ", "let x = a");
        edited(&mut nav, path, "let x = a", "let x = ab");
        edited(&mut nav, path, "let x = ab", "let x = abc");
        assert_eq!(nav.edit_history.len(), 1);
        assert_eq!(
            nav.edit_history[0],
            Location {
                path: path.into(),
                line: 1,
                column: 9,
            }
        );
        edited(&mut nav, path, "let x = abc", "Let x = abc");
        assert_eq!(nav.edit_history.len(), 2);
        assert_eq!(nav.edit_history[1].column, 1);
        nav.visit_tab(path);
        edited(&mut nav, path, "Let x = abc", "Let x = abcd");
        assert_eq!(nav.edit_history.len(), 3);
        assert_eq!(nav.edit_history[2].column, 12);
    }

    #[test]
    fn undo_merges_at_the_changed_column_and_keeps_history_stable() {
        let mut nav = Navigation::default();
        let path = Path::new("A.ets");
        edited(&mut nav, path, "one\ntwo\nthree", "one\ntwoX\nthree");
        edited(&mut nav, path, "one\ntwoX\nthree", "one\ntwo\nthree");
        assert_eq!(nav.edit_history.len(), 1);
        assert_eq!(
            nav.edit_history[0],
            Location {
                path: path.into(),
                line: 2,
                column: 4,
            }
        );
        edited(&mut nav, path, "one\ntwo\nthree", "one\nXtwo\nthree");
        edited(&mut nav, path, "one\nXtwo\nthree", "one\ntwo\nthree");
        assert_eq!(nav.edit_history.len(), 2);
        assert_eq!(
            nav.edit_history[1],
            Location {
                path: path.into(),
                line: 2,
                column: 1,
            }
        );
    }

    #[test]
    fn edit_history_is_bounded_and_oldest_entries_drop() {
        let mut nav = Navigation::default();
        for index in 0..EDIT_HISTORY_LIMIT + 10 {
            let path = PathBuf::from(format!("F{index}.ets"));
            edited(&mut nav, &path, "a", "b");
        }
        assert_eq!(nav.edit_history.len(), EDIT_HISTORY_LIMIT);
        assert_eq!(nav.edit_cursor, EDIT_HISTORY_LIMIT);
        assert_eq!(
            nav.edit_history.front().unwrap().path,
            PathBuf::from("F10.ets")
        );
        let mut steps = 0;
        while previous_edit(&mut nav).is_some() {
            steps += 1;
        }
        assert_eq!(steps, EDIT_HISTORY_LIMIT);
    }

    #[test]
    fn rename_and_rescan_update_edit_history_paths() {
        let mut nav = Navigation::default();
        let a = Path::new("A.ets");
        let b = Path::new("B.ets");
        let renamed = Path::new("Renamed.ets");
        edited(&mut nav, a, "a", "b");
        edited(&mut nav, a, "b", "c");
        assert_eq!(nav.edit_history.len(), 1);
        nav.rename(a, renamed);
        assert_eq!(nav.edit_history[0].path, PathBuf::from(renamed));
        edited(&mut nav, renamed, "c", "d");
        assert_eq!(nav.edit_history.len(), 1);
        assert_eq!(nav.edit_history[0].path, PathBuf::from(renamed));
        edited(&mut nav, b, "x", "y");
        assert_eq!(nav.edit_history.len(), 2);
        nav.retain_files([renamed].into_iter());
        assert_eq!(nav.edit_history.len(), 1);
        assert_eq!(nav.edit_history[0].path, PathBuf::from(renamed));
        assert_eq!(
            previous_edit(&mut nav).map(|location| location.path),
            Some(PathBuf::from(renamed))
        );
        assert!(previous_edit(&mut nav).is_none());
    }

    #[test]
    fn unchanged_or_browsing_updates_do_not_record_edits_or_jumps() {
        let mut nav = Navigation::default();
        let path = Path::new("A.ets");
        edited(&mut nav, path, "same", "same");
        edited(&mut nav, path, "\u{feff}a\r\nb", "a\nb");
        nav.visit_tab(path);
        assert!(nav.edit_history.is_empty());
        assert!(nav.edit_destination(false).is_none());
        edited(&mut nav, path, "a", "b");
        let before = nav.edit_history.clone();
        assert!(previous_edit(&mut nav).is_some());
        assert_eq!(next_edit_location(&mut nav), None);
        assert_eq!(nav.edit_history, before);
        edited(&mut nav, path, "b", "b");
        assert_eq!(nav.edit_history, before);
    }

    #[test]
    fn last_and_next_edit_focus_split_groups_without_recording_jumps() -> Result<(), String> {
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
                    "Run Edit History Check",
                    move || {
                        super::super::editor::seed_test_files(&[
                            ("A.ets", "one\ntwo\nthree", false, false),
                            ("B.ets", "alpha\nbeta\ngamma", false, false),
                            ("C.ets", "c1\nc2", false, false),
                        ]);
                        super::super::editor::split_and_move_tab(
                            1,
                            GroupId::PRIMARY,
                            super::super::SplitDirection::Right,
                        );
                        super::super::update_file_content(1, "alpha\nbetaX\ngamma".into());
                        super::super::groups::focus_group(GroupId::PRIMARY);
                        super::super::editor::select_file(0);
                        super::super::update_file_content(0, "one\ntwo\nthreeX".into());
                        super::super::editor::select_file(2);
                        assert_eq!(
                            state().with_untracked(|s| s.navigation.edit_history.len()),
                            2
                        );

                        last_edit();
                        assert_eq!(super::super::groups::focused_group(), GroupId::PRIMARY);
                        assert_eq!(super::super::editor::active_file_index(), Some(0));
                        assert_eq!(super::super::editor_cursor_pos(), (3, 6));

                        last_edit();
                        assert_eq!(super::super::groups::focused_group(), GroupId::SPLIT);
                        assert_eq!(super::super::editor::active_file_index(), Some(1));
                        assert_eq!(super::super::editor_cursor_pos(), (2, 5));
                        assert!(!super::super::groups::group_tabs(GroupId::PRIMARY).contains(&1));
                        assert!(super::super::groups::group_tabs(GroupId::SPLIT).contains(&1));

                        next_edit();
                        assert_eq!(super::super::groups::focused_group(), GroupId::PRIMARY);
                        assert_eq!(super::super::editor::active_file_index(), Some(0));
                        assert_eq!(super::super::editor_cursor_pos(), (3, 6));
                        assert_eq!(
                            state().with_untracked(|s| s.navigation.edit_history.len()),
                            2
                        );
                        done.set(true);
                    },
                ))
                .child(when(move || done.get(), || text("edit-history-ok")))
        }

        let mut config = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<Harness>());
        config.viewport = nsh_engine::Size::new(px(900.), px(600.));
        let mut app = nsh_testing::Headless::start(config).unwrap();
        app.wait_for("Run Edit History Check")?;
        app.press("Run Edit History Check")?;
        app.wait_for("edit-history-ok")?;
        Ok(())
    }
}
