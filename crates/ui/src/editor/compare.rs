//! Non-blocking, multi-tab Compare Files / Compare Directories workbench.
//!
//! Each comparison owns an editor-group tab. File comparisons show two
//! editable NSH editors with synchronized scrolling, hunk navigation and
//! per-hunk apply controls; directory comparisons add a recursive status tree
//! with filtering and file synchronization above the same diff editor.
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use nsh_base::{
    DiffChange, DiffInline, DiffLayout, DiffView, DiffViewApi, diff_view, editor,
    editor::{
        Editor, EditorApi, EditorDecoration, EditorEvent, EditorFoldRange, EditorPosition,
        EditorRange,
    },
    theme,
};
use nsh_core::{
    element::{KeyOptions, create_root, on_key_with},
    file_dialog::OpenDialog,
    keymap::When,
    prelude::*,
};
use open_deveco_core::diff::{
    ComparisonStatus, DirectoryComparison, TextDiff, apply_hunk_left_to_right,
    apply_hunk_right_to_left, changed_columns, diff_text,
};

use super::CodeViewTypography;
use crate::{
    controls::{button, hint_tooltip, icon_button, scope_chip},
    i18n::tr,
    icons::Lucide,
    services::app_services,
    store,
};

const LINE_HEIGHT: f32 = 20.0;
const FONT_SIZE: f32 = 13.0;

// ── State model ──────────────────────────────────────────────────────────

#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
enum CompareLayout {
    #[default]
    SideBySide,
    Unified,
}

#[derive(Clone, PartialEq, Eq, Debug)]
struct PairOptions {
    layout: CompareLayout,
    ignore_whitespace: bool,
    highlight_words: bool,
    collapse_unchanged: bool,
    soft_wrap: bool,
    show_whitespaces: bool,
    current_hunk: usize,
}

impl Default for PairOptions {
    fn default() -> Self {
        Self {
            layout: CompareLayout::SideBySide,
            ignore_whitespace: false,
            highlight_words: true,
            collapse_unchanged: false,
            soft_wrap: false,
            show_whitespaces: false,
            current_hunk: 0,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Side {
    Left,
    Right,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
enum Origin {
    #[default]
    File,
    Clipboard,
    Value,
}

#[derive(Clone, Default, PartialEq, Eq)]
struct SideState {
    label: SharedString,
    path: Option<PathBuf>,
    origin: Origin,
    exists: bool,
    text: String,
    baseline: String,
    editable: bool,
    language: SharedString,
}

impl SideState {
    fn dirty(&self) -> bool {
        self.text != self.baseline
    }
}

#[derive(Clone, Default)]
struct PairState {
    left: SideState,
    right: SideState,
    options: PairOptions,
    diff: TextDiff,
    notice: Option<String>,
}

impl PairState {
    fn recompute(&mut self) {
        self.diff = diff_text(
            &self.left.text,
            &self.right.text,
            self.options.ignore_whitespace,
        );
        if self.diff.hunks.is_empty() {
            self.options.current_hunk = 0;
        } else if self.options.current_hunk >= self.diff.hunks.len() {
            self.options.current_hunk = self.diff.hunks.len() - 1;
        }
    }

    fn swap(&mut self) {
        std::mem::swap(&mut self.left, &mut self.right);
        self.recompute();
    }
}

fn side_ref(pair: &PairState, side: Side) -> &SideState {
    match side {
        Side::Left => &pair.left,
        Side::Right => &pair.right,
    }
}

fn side_mut(pair: &mut PairState, side: Side) -> &mut SideState {
    match side {
        Side::Left => &mut pair.left,
        Side::Right => &mut pair.right,
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Default)]
enum DirFilter {
    #[default]
    All,
    Differences,
    LeftOnly,
    RightOnly,
    Modified,
    Unchanged,
}

impl DirFilter {
    fn matches(self, status: ComparisonStatus) -> bool {
        match self {
            Self::All => true,
            Self::Differences => status.differs(),
            Self::LeftOnly => status == ComparisonStatus::LeftOnly,
            Self::RightOnly => status == ComparisonStatus::RightOnly,
            Self::Modified => status == ComparisonStatus::Modified,
            Self::Unchanged => status == ComparisonStatus::Unchanged,
        }
    }

    fn label_key(self) -> &'static str {
        match self {
            Self::All => "compare.filter_all",
            Self::Differences => "compare.differences",
            Self::LeftOnly => "compare.left_only",
            Self::RightOnly => "compare.right_only",
            Self::Modified => "compare.modified",
            Self::Unchanged => "compare.unchanged",
        }
    }

    fn id(self) -> &'static str {
        match self {
            Self::All => "compare.filter-all",
            Self::Differences => "compare.filter-differences",
            Self::LeftOnly => "compare.filter-left",
            Self::RightOnly => "compare.filter-right",
            Self::Modified => "compare.filter-modified",
            Self::Unchanged => "compare.filter-unchanged",
        }
    }
}

#[derive(Clone, Default)]
struct DirectoryState {
    left_root: PathBuf,
    right_root: PathBuf,
    result: Option<Result<DirectoryComparison, String>>,
    loading: bool,
    filter: DirFilter,
    collapsed: BTreeSet<String>,
    selected: Option<String>,
    pair: Option<PairState>,
    pair_loading: bool,
    pair_serial: u64,
}

#[derive(Clone, PartialEq, Eq)]
enum TabRequest {
    File {
        left: PathBuf,
        right: Option<PathBuf>,
    },
    Value {
        name: String,
        value: String,
    },
    Directory {
        left: PathBuf,
        right: PathBuf,
    },
    DiskConflict {
        path: PathBuf,
    },
}

#[derive(Clone, PartialEq, Eq, Default)]
enum Status {
    #[default]
    Loading,
    Ready,
    Failed(String),
}

#[derive(Clone)]
struct CompareTab {
    title: SharedString,
    request: TabRequest,
    status: Status,
    serial: u64,
    pair: Option<PairState>,
    directory: Option<DirectoryState>,
}

impl CompareTab {
    fn pair_ref(&self) -> Option<&PairState> {
        match self.request {
            TabRequest::Directory { .. } => self.directory.as_ref().and_then(|d| d.pair.as_ref()),
            _ => self.pair.as_ref(),
        }
    }

    fn pair_mut(&mut self) -> Option<&mut PairState> {
        match self.request {
            TabRequest::Directory { .. } => self.directory.as_mut().and_then(|d| d.pair.as_mut()),
            _ => self.pair.as_mut(),
        }
    }

    fn dirty(&self) -> bool {
        self.pair_ref()
            .is_some_and(|pair| pair.left.dirty() || pair.right.dirty())
    }
}

fn pair_for(tab: &CompareTab) -> Option<&PairState> {
    tab.pair_ref()
}

fn pair_for_mut(tab: &mut CompareTab) -> Option<&mut PairState> {
    tab.pair_mut()
}

fn create_tab_signal(tab: CompareTab) -> (Owner, Signal<CompareTab>) {
    crate::plugins::app_owner().run(|| create_root(|| signal_with(tab, SignalEquals::Never)))
}

#[derive(Clone)]
struct TabEntry {
    id: u64,
    owner: Owner,
    data: Signal<CompareTab>,
}

#[derive(Clone, Default)]
struct Group {
    tabs: Vec<TabEntry>,
    active: Option<u64>,
}

#[derive(Clone, Default)]
struct CompareTabs {
    groups: [Group; 2],
    next_id: u64,
}

fn tabs() -> Signal<CompareTabs> {
    crate::projects::local::<CompareTabs>()
}

fn dispose_later(owner: Owner) {
    crate::projects::after_render(move || {
        if owner.is_live() {
            owner.dispose();
        }
    });
}

#[derive(Clone, Default)]
struct Selection {
    path: Option<PathBuf>,
    is_dir: Option<bool>,
}

fn selection_state() -> Signal<Selection> {
    crate::projects::local::<Selection>()
}

// ── Open / close / tab management ────────────────────────────────────────

pub(crate) fn reset_workspace() {
    let state = tabs();
    let owners: Vec<Owner> = state.with_untracked(|tabs| {
        tabs.groups
            .iter()
            .flat_map(|group| group.tabs.iter().map(|entry| entry.owner))
            .collect()
    });
    for owner in owners {
        dispose_later(owner);
    }
    state.update(|tabs| {
        tabs.groups = [Group::default(), Group::default()];
    });
    selection_state().set(Selection::default());
}

pub(crate) fn has_tabs(split: bool) -> bool {
    tabs().with(|tabs| !tabs.groups[split as usize].tabs.is_empty())
}

pub(crate) fn visible(split: bool) -> bool {
    tabs().with(|tabs| {
        let group = &tabs.groups[split as usize];
        group
            .active
            .is_some_and(|id| group.tabs.iter().any(|entry| entry.id == id))
    })
}

pub(crate) fn focused() -> bool {
    visible(store::split_focused())
}

fn active_entry(split: bool) -> Option<TabEntry> {
    tabs().with(|tabs| {
        let group = &tabs.groups[split as usize];
        let id = group.active?;
        group.tabs.iter().find(|entry| entry.id == id).cloned()
    })
}

pub(crate) fn source(split: bool) {
    let state = tabs();
    if state.with_untracked(|tabs| tabs.groups[split as usize].active.is_some()) {
        state.update(|tabs| tabs.groups[split as usize].active = None);
    }
}

pub(crate) fn close_group(split: bool) {
    let state = tabs();
    let mut old = Group::default();
    state.update(|tabs| old = std::mem::take(&mut tabs.groups[split as usize]));
    for entry in old.tabs {
        dispose_later(entry.owner);
    }
}

pub(crate) fn close_active(split: bool) -> bool {
    let state = tabs();
    let mut removed = None;
    state.update(|tabs| {
        let group = &mut tabs.groups[split as usize];
        let Some(id) = group.active else {
            return;
        };
        if let Some(index) = group.tabs.iter().position(|entry| entry.id == id) {
            removed = Some(group.tabs.remove(index));
            group.active = group.tabs.last().map(|entry| entry.id);
        } else {
            group.active = None;
        }
    });
    if let Some(entry) = removed {
        dispose_later(entry.owner);
        true
    } else {
        false
    }
}

pub(crate) fn split_active(direction: store::SplitDirection) {
    let split = store::split_focused();
    if split {
        return;
    }
    let Some(entry) = active_entry(false) else {
        return;
    };
    store::ensure_compare_split(direction);
    move_entry_to_group(entry.id, true);
}

fn activate(split: bool, id: u64) {
    store::focus_group(split);
    crate::plugins::vcs::diff_tabs::source(split);
    crate::windows::resources::string_tabs::source(split);
    tabs().update(|tabs| {
        let group = &mut tabs.groups[split as usize];
        if group.tabs.iter().any(|entry| entry.id == id) {
            group.active = Some(id);
        }
    });
}

fn open_tab(
    split: bool,
    request: TabRequest,
    title: SharedString,
) -> (u64, Owner, Signal<CompareTab>) {
    let state = tabs();
    let existing = state.with_untracked(|tabs| {
        for (index, group) in tabs.groups.iter().enumerate() {
            for entry in &group.tabs {
                if entry.data.with_untracked(|tab| tab.request == request) {
                    return Some((index == 1, entry.id, entry.owner, entry.data));
                }
            }
        }
        None
    });
    if let Some((found_split, id, owner, data)) = existing {
        activate(found_split, id);
        return (id, owner, data);
    }
    let id = state.with_untracked(|tabs| tabs.next_id.wrapping_add(1));
    let tab = CompareTab {
        title,
        request,
        status: Status::Loading,
        serial: 1,
        pair: None,
        directory: None,
    };
    let (owner, data) = create_tab_signal(tab);
    state.update(|tabs| {
        tabs.next_id = id;
        tabs.groups[split as usize]
            .tabs
            .push(TabEntry { id, owner, data });
    });
    activate(split, id);
    (id, owner, data)
}

fn move_entry_to_group(id: u64, target: bool) {
    let state = tabs();
    let mut moved: Option<TabEntry> = None;
    let mut from_target = false;
    let mut present = false;
    state.update(|tabs| {
        for split in [false, true] {
            let group = &mut tabs.groups[split as usize];
            if let Some(index) = group.tabs.iter().position(|entry| entry.id == id) {
                present = true;
                if split == target {
                    from_target = true;
                } else {
                    moved = Some(group.tabs.remove(index));
                    if group.active == Some(id) {
                        group.active = group.tabs.last().map(|entry| entry.id);
                    }
                }
            }
        }
        if let Some(entry) = moved.take() {
            tabs.groups[target as usize].tabs.push(entry);
        }
    });
    if present || from_target {
        activate(target, id);
    }
}

fn title_for(request: &TabRequest) -> SharedString {
    match request {
        TabRequest::File { left, right } => {
            let right = right
                .as_deref()
                .map(name)
                .unwrap_or_else(|| nsh_core::t!("compare.clipboard").to_string());
            format!("{} ↔ {}", name(left), right).into()
        }
        TabRequest::Value { name, .. } => {
            format!("{} ↔ {}", name, nsh_core::t!("compare.clipboard")).into()
        }
        TabRequest::Directory { left, right } => format!(
            "{}: {} ↔ {}",
            nsh_core::t!("compare.directories"),
            name(left),
            name(right)
        )
        .into(),
        TabRequest::DiskConflict { path } => format!(
            "{} ({} ↔ {})",
            name(path),
            nsh_core::t!("editor.conflict.memory_side"),
            nsh_core::t!("editor.conflict.disk_side")
        )
        .into(),
    }
}

fn name(path: &Path) -> String {
    path.file_name()
        .unwrap_or(path.as_os_str())
        .to_string_lossy()
        .into_owned()
}

pub(crate) fn has_selected() -> bool {
    selection_state().with(|selection| selection.path.is_some())
}

/// Title of the active comparison in the focused editor group, if any.
#[cfg(test)]
pub(crate) fn active_title() -> Option<SharedString> {
    active_entry(store::split_focused())
        .map(|entry| entry.data.with_untracked(|tab| tab.title.clone()))
}

/// Number of open comparison tabs in both editor groups.
#[cfg(test)]
pub(crate) fn open_count() -> usize {
    tabs().with(|tabs| tabs.groups.iter().map(|group| group.tabs.len()).sum())
}

pub(crate) fn select_for_compare(path: PathBuf) {
    let is_dir = path.is_dir();
    select_for_compare_kind(path, is_dir);
}

pub(crate) fn select_for_compare_kind(path: PathBuf, is_dir: bool) {
    let label = name(&path);
    selection_state().update(|selection| {
        selection.path = Some(path);
        selection.is_dir = Some(is_dir);
    });
    store::set_status_custom(format!("{}: {label}", tr("compare.selected")()));
}

// ── Launching comparisons ────────────────────────────────────────────────

enum Source {
    Disk(PathBuf),
    Buffer(String),
}

impl Source {
    fn file(path: PathBuf) -> Self {
        if let Some(file) = store::search_file_index(&path).and_then(store::plugin_file)
            && file.dirty
            && let Some(text) = file.content
        {
            return Self::Buffer(text.to_string());
        }
        Self::Disk(path)
    }

    fn read(
        self,
        read: impl FnOnce(&Path) -> open_deveco_core::CoreResult<String>,
        label: &str,
        binary: &str,
    ) -> Result<String, String> {
        let text = match self {
            Self::Buffer(text) => text,
            Self::Disk(path) => read(&path).map_err(|error| format!("{label}: {error}"))?,
        };
        if text.contains('\0') {
            return Err(format!("{label}: {binary}"));
        }
        Ok(store::format::display(SharedString::from(text)).to_string())
    }
}

fn language_for(path: &Path) -> SharedString {
    let catalog = app_services().plugins.catalog();
    let language = open_deveco_core::LanguageId::from_path(path, &catalog);
    crate::highlighter::editor_language_name(path, language).into()
}

fn file_side(path: PathBuf, text: String, exists: bool) -> SideState {
    let editable = store::compare_path_editable(&path);
    SideState {
        label: name(&path).into(),
        language: language_for(&path),
        path: Some(path),
        origin: Origin::File,
        exists,
        baseline: text.clone(),
        text,
        editable,
    }
}

fn virtual_side(label: &str, origin: Origin, text: String) -> SideState {
    SideState {
        label: SharedString::from(label.to_owned()),
        path: None,
        origin,
        exists: true,
        baseline: text.clone(),
        text,
        editable: false,
        language: "plaintext".into(),
    }
}

fn build_file_sides(
    request: &TabRequest,
    left_text: String,
    right_text: String,
) -> (SideState, SideState) {
    match request {
        TabRequest::File { left, right } => {
            let left_side = file_side(left.clone(), left_text, true);
            let right_side = match right {
                Some(path) => file_side(path.clone(), right_text, true),
                None => virtual_side(
                    &nsh_core::t!("compare.clipboard"),
                    Origin::Clipboard,
                    right_text,
                ),
            };
            (left_side, right_side)
        }
        TabRequest::Value { name, .. } => (
            virtual_side(name, Origin::Value, left_text),
            virtual_side(
                &nsh_core::t!("compare.clipboard"),
                Origin::Clipboard,
                right_text,
            ),
        ),
        TabRequest::Directory { .. } => (
            virtual_side("", Origin::Value, left_text),
            virtual_side("", Origin::Value, right_text),
        ),
        TabRequest::DiskConflict { path } => {
            let mut left = file_side(path.clone(), left_text, true);
            left.label = nsh_core::t!("editor.conflict.memory_side").into();
            let mut right = virtual_side(
                &nsh_core::t!("editor.conflict.disk_side"),
                Origin::Value,
                right_text,
            );
            right.language = language_for(path);
            (left, right)
        }
    }
}

fn spawn_file_load(owner: Owner, data: Signal<CompareTab>, serial: u64, request: TabRequest) {
    let project = app_services().project;
    crate::plugins::app_owner().run(move || {
        spawn(async move {
            let (left_source, right_source, left_name, right_name) = match &request {
                TabRequest::File { left, right } => {
                    let left_name = name(left);
                    let right_name = right
                        .as_deref()
                        .map(name)
                        .unwrap_or_else(|| nsh_core::t!("compare.clipboard").to_string());
                    let left_source = Source::file(left.clone());
                    let right_source = match right {
                        Some(path) => Source::file(path.clone()),
                        None => {
                            let text = clipboard_text().await;
                            Source::Buffer(text.to_string())
                        }
                    };
                    (left_source, right_source, left_name, right_name)
                }
                TabRequest::Value { name, value } => {
                    let clipboard = clipboard_text().await.to_string();
                    (
                        Source::Buffer(value.clone()),
                        Source::Buffer(clipboard),
                        name.clone(),
                        nsh_core::t!("compare.clipboard").to_string(),
                    )
                }
                TabRequest::Directory { .. } => return,
                TabRequest::DiskConflict { path } => {
                    let mem = store::search_file_index(path)
                        .and_then(store::plugin_file)
                        .and_then(|file| file.content)
                        .map(|text| Source::Buffer(text.to_string()))
                        .unwrap_or_else(|| Source::Disk(path.clone()));
                    (
                        mem,
                        Source::Disk(path.clone()),
                        nsh_core::t!("editor.conflict.memory_side").to_string(),
                        nsh_core::t!("editor.conflict.disk_side").to_string(),
                    )
                }
            };
            let binary = nsh_core::t!("compare.binary").to_string();
            let result = blocking(move || {
                let read = |file: &Path| project.read_project_file(file);
                let left = left_source.read(read, &left_name, &binary)?;
                let right = right_source.read(read, &right_name, &binary)?;
                Ok::<_, String>((left, right))
            })
            .await
            .map_err(|error| error.to_string())
            .and_then(|result| result);
            if !owner.is_live() {
                return;
            }
            owner.run(move || {
                let sides = match &result {
                    Ok((left, right)) => {
                        Some(build_file_sides(&request, left.clone(), right.clone()))
                    }
                    Err(_) => None,
                };
                data.update(|tab| {
                    if tab.serial != serial {
                        return;
                    }
                    match sides {
                        Some((left, right)) => {
                            let mut pair = PairState {
                                left,
                                right,
                                ..Default::default()
                            };
                            pair.recompute();
                            tab.pair = Some(pair);
                            tab.status = Status::Ready;
                        }
                        None => {
                            if let Err(message) = result {
                                tab.status = Status::Failed(message);
                            }
                        }
                    }
                });
            });
        });
    });
}

fn open_file_compare(left: PathBuf, right: Option<PathBuf>) {
    let request = TabRequest::File { left, right };
    let title = title_for(&request);
    let split = store::split_focused();
    let (_id, owner, data) = open_tab(split, request.clone(), title);
    let serial = {
        let mut serial = 0;
        data.update(|tab| {
            tab.serial = tab.serial.wrapping_add(1);
            serial = tab.serial;
            tab.status = Status::Loading;
            tab.pair = None;
        });
        serial
    };
    spawn_file_load(owner, data, serial, request);
}

pub(crate) fn compare_paths(left: PathBuf, right: PathBuf) {
    open_file_compare(left, Some(right));
}

pub(crate) fn compare_memory_with_disk(path: PathBuf, memory_text: String, disk_text: String) {
    let request = TabRequest::DiskConflict { path };
    let title = title_for(&request);
    let split = store::split_focused();
    let (_id, _owner, data) = open_tab(split, request.clone(), title.clone());
    let left_text = store::format::display(SharedString::from(memory_text)).to_string();
    let right_text = store::format::display(SharedString::from(disk_text)).to_string();
    let (left, right) = build_file_sides(&request, left_text, right_text);
    data.update(|tab| {
        tab.title = title.clone();
        tab.serial = tab.serial.wrapping_add(1);
        let mut pair = PairState {
            left,
            right,
            ..Default::default()
        };
        pair.recompute();
        tab.pair = Some(pair);
        tab.status = Status::Ready;
    });
}

fn compare(left: PathBuf, right: Option<PathBuf>) {
    open_file_compare(left, right);
}

pub(crate) fn compare_with_selected(right: PathBuf) {
    let is_dir = right.is_dir();
    compare_with_selected_kind(right, is_dir);
}

pub(crate) fn compare_with_selected_kind(right: PathBuf, right_dir: bool) {
    let Some((left, left_kind)) = selection_state()
        .with_untracked(|selection| selection.path.clone().map(|path| (path, selection.is_dir)))
    else {
        select_for_compare_kind(right, right_dir);
        return;
    };
    let left_dir = left_kind.unwrap_or_else(|| left.is_dir());
    let right_dir = right_dir || right.is_dir();
    if left_dir && right_dir {
        compare_directories(left, right);
    } else if !left_dir && !right_dir {
        compare_paths(left, right);
    } else {
        store::set_status_custom(tr("compare.mixed_paths")());
    }
}

pub(crate) fn compare_with_picked_file(left: PathBuf) {
    crate::plugins::app_owner().run(move || {
        spawn(async move {
            let dialog = OpenDialog::files().title(nsh_core::t!("compare.with_file"));
            match pick_paths(dialog).await {
                Ok(Some(paths)) => {
                    if let Some(right) = paths.into_iter().next() {
                        compare_paths(left, right);
                    }
                }
                Ok(None) => {}
                Err(error) => store::set_status_custom(error.to_string()),
            }
        });
    });
}

pub(crate) fn compare_with_picked_folder(left: PathBuf) {
    crate::plugins::app_owner().run(move || {
        spawn(async move {
            let dialog = OpenDialog::folders().title(nsh_core::t!("compare.with_folder"));
            match pick_paths(dialog).await {
                Ok(Some(paths)) => {
                    if let Some(right) = paths.into_iter().next() {
                        compare_directories(left, right);
                    }
                }
                Ok(None) => {}
                Err(error) => store::set_status_custom(error.to_string()),
            }
        });
    });
}

pub(crate) fn compare_two_files_dialog() {
    crate::plugins::app_owner().run(move || {
        spawn(async move {
            let dialog = OpenDialog::files()
                .multiple(true)
                .title(nsh_core::t!("compare.files"));
            match pick_paths(dialog).await {
                Ok(Some(paths)) if paths.len() >= 2 => {
                    compare_paths(paths[0].clone(), paths[1].clone());
                }
                Ok(Some(paths)) if paths.len() == 1 => {
                    let first = paths[0].clone();
                    let dialog = OpenDialog::files().title(nsh_core::t!("compare.files"));
                    match pick_paths(dialog).await {
                        Ok(Some(second)) => {
                            if let Some(second) = second.into_iter().next() {
                                compare_paths(first, second);
                            }
                        }
                        Ok(None) => {}
                        Err(error) => store::set_status_custom(error.to_string()),
                    }
                }
                Ok(_) => {}
                Err(error) => store::set_status_custom(error.to_string()),
            }
        });
    });
}

pub(crate) fn compare_directories_dialog() {
    crate::plugins::app_owner().run(move || {
        spawn(async move {
            let dialog = OpenDialog::folders()
                .multiple(true)
                .title(nsh_core::t!("compare.directories"));
            match pick_paths(dialog).await {
                Ok(Some(paths)) if paths.len() >= 2 => {
                    compare_directories(paths[0].clone(), paths[1].clone());
                }
                Ok(Some(paths)) if paths.len() == 1 => {
                    let first = paths[0].clone();
                    let dialog = OpenDialog::folders().title(nsh_core::t!("compare.directories"));
                    match pick_paths(dialog).await {
                        Ok(Some(second)) => {
                            if let Some(second) = second.into_iter().next() {
                                compare_directories(first, second);
                            }
                        }
                        Ok(None) => {}
                        Err(error) => store::set_status_custom(error.to_string()),
                    }
                }
                Ok(_) => {}
                Err(error) => store::set_status_custom(error.to_string()),
            }
        });
    });
}

pub(crate) fn compare_with_clipboard(path: PathBuf) {
    compare(path, None);
}

/// Compare a debugger value with the clipboard without touching a file.
pub(crate) fn compare_value_with_clipboard(name: String, value: String) {
    let request = TabRequest::Value {
        name: name.clone(),
        value,
    };
    let title = title_for(&request);
    let split = store::split_focused();
    let (_id, owner, data) = open_tab(split, request.clone(), title);
    let serial = {
        let mut serial = 0;
        data.update(|tab| {
            tab.serial = tab.serial.wrapping_add(1);
            serial = tab.serial;
            tab.status = Status::Loading;
            tab.pair = None;
        });
        serial
    };
    spawn_file_load(owner, data, serial, request);
}

pub(crate) fn compare_directories(left: PathBuf, right: PathBuf) {
    if left == right {
        store::set_status_custom(tr("compare.same_path")());
        return;
    }
    if left.is_file() && right.is_file() {
        compare_paths(left, right);
        return;
    }
    if left.is_file() != right.is_file() {
        store::set_status_custom(tr("compare.mixed_paths")());
        return;
    }
    let request = TabRequest::Directory {
        left: left.clone(),
        right: right.clone(),
    };
    let title = title_for(&request);
    let split = store::split_focused();
    let (_id, owner, data) = open_tab(split, request, title);
    data.update(|tab| {
        tab.serial = tab.serial.wrapping_add(1);
        tab.status = Status::Loading;
        tab.directory = Some(DirectoryState {
            left_root: left.clone(),
            right_root: right.clone(),
            ..Default::default()
        });
    });
    let serial = data.with_untracked(|tab| tab.serial);
    spawn_directory_load(owner, data, serial, left, right);
}

pub(crate) fn compare_selected_paths(paths: &[(PathBuf, bool)]) {
    if paths.len() != 2 {
        store::set_status_custom(tr("compare.need_two")());
        return;
    }
    let (left, left_dir) = paths[0].clone();
    let (right, right_dir) = paths[1].clone();
    match (left_dir, right_dir) {
        (true, true) => compare_directories(left, right),
        (false, false) => compare_paths(left, right),
        _ => store::set_status_custom(tr("compare.mixed_paths")()),
    }
}

pub(crate) fn selected_compare_paths() -> Vec<(PathBuf, bool)> {
    store::tree_ops::selected_paths()
}

// ── Directory comparison loading / synchronization ───────────────────────

fn spawn_directory_load(
    owner: Owner,
    data: Signal<CompareTab>,
    serial: u64,
    left: PathBuf,
    right: PathBuf,
) {
    let project = app_services().project;
    crate::plugins::app_owner().run(move || {
        spawn(async move {
            let outcome = blocking(move || project.compare_directories(&left, &right))
                .await
                .map_err(|error| error.to_string())
                .and_then(|result| result.map_err(|error| error.to_string()));
            if !owner.is_live() {
                return;
            }
            owner.run(move || {
                let first = outcome.as_ref().ok().and_then(|comparison| {
                    comparison
                        .entries
                        .iter()
                        .find(|entry| entry.status.differs())
                        .or_else(|| comparison.entries.first())
                        .map(|entry| entry.relative_path.clone())
                });
                let kept = data.with_untracked(|tab| {
                    tab.directory
                        .as_ref()
                        .and_then(|directory| directory.selected.clone())
                });
                data.update(|tab| {
                    if tab.serial != serial {
                        return;
                    }
                    let Some(directory) = &mut tab.directory else {
                        return;
                    };
                    directory.loading = false;
                    match outcome {
                        Ok(comparison) => {
                            let valid = kept.as_ref().is_some_and(|relative| {
                                comparison
                                    .entries
                                    .iter()
                                    .any(|entry| &entry.relative_path == relative)
                            });
                            if !valid {
                                directory.selected = None;
                            }
                            directory.result = Some(Ok(comparison));
                            tab.status = Status::Ready;
                        }
                        Err(error) => {
                            directory.result = Some(Err(error.clone()));
                            tab.status = Status::Failed(error);
                        }
                    }
                });
                let next = data.with_untracked(|tab| {
                    tab.directory
                        .as_ref()
                        .and_then(|directory| directory.selected.clone())
                });
                if let Some(relative) = next.or(first) {
                    select_directory_entry(owner, data, relative);
                }
            });
        });
    });
}

fn reload_directory(owner: Owner, data: Signal<CompareTab>) {
    let Some((left, right)) = data.with_untracked(|tab| match &tab.request {
        TabRequest::Directory { left, right } => Some((left.clone(), right.clone())),
        _ => None,
    }) else {
        return;
    };
    let serial = {
        let mut serial = 0;
        data.update(|tab| {
            tab.serial = tab.serial.wrapping_add(1);
            serial = tab.serial;
            if let Some(directory) = &mut tab.directory {
                directory.loading = true;
            }
        });
        serial
    };
    spawn_directory_load(owner, data, serial, left, right);
}

fn select_directory_entry(owner: Owner, data: Signal<CompareTab>, relative: String) {
    let Some((left_root, right_root)) = data.with_untracked(|tab| {
        tab.directory
            .as_ref()
            .map(|directory| (directory.left_root.clone(), directory.right_root.clone()))
    }) else {
        return;
    };
    let status = data.with_untracked(|tab| {
        tab.directory.as_ref().and_then(|directory| {
            directory
                .result
                .as_ref()
                .and_then(|result| result.as_ref().ok())
                .and_then(|comparison| {
                    comparison
                        .entries
                        .iter()
                        .find(|entry| entry.relative_path == relative)
                        .map(|entry| entry.status)
                })
        })
    });
    let options = data.with_untracked(|tab| {
        tab.directory
            .as_ref()
            .and_then(|directory| directory.pair.as_ref().map(|pair| pair.options.clone()))
            .unwrap_or_default()
    });
    let serial = {
        let mut serial = 0;
        data.update(|tab| {
            if let Some(directory) = &mut tab.directory {
                directory.selected = Some(relative.clone());
                directory.pair = None;
                directory.pair_loading = true;
                directory.pair_serial = directory.pair_serial.wrapping_add(1);
                serial = directory.pair_serial;
            }
        });
        serial
    };
    let left_path = left_root.join(&relative);
    let right_path = right_root.join(&relative);
    let left_exists = !matches!(status, Some(ComparisonStatus::RightOnly));
    let right_exists = !matches!(status, Some(ComparisonStatus::LeftOnly));
    let project = app_services().project;
    crate::plugins::app_owner().run(move || {
        spawn(async move {
            let left_read_path = left_path.clone();
            let right_read_path = right_path.clone();
            let outcome = blocking(move || {
                let left = if left_exists {
                    project.read_project_file(&left_read_path)
                } else {
                    Ok(String::new())
                };
                let right = if right_exists {
                    project.read_project_file(&right_read_path)
                } else {
                    Ok(String::new())
                };
                (left, right)
            })
            .await;
            if !owner.is_live() {
                return;
            }
            owner.run(move || {
                data.update(|tab| {
                    let Some(directory) = &mut tab.directory else {
                        return;
                    };
                    if directory.pair_serial != serial || !directory.pair_loading {
                        return;
                    }
                    directory.pair_loading = false;
                    let (left_result, right_result) = match outcome {
                        Ok(pair) => pair,
                        Err(error) => {
                            let message = error.to_string();
                            (
                                Err(open_deveco_core::CoreError::Internal(message.clone())),
                                Err(open_deveco_core::CoreError::Internal(message)),
                            )
                        }
                    };
                    let (left_text, left_error) = match left_result {
                        Ok(text) => (
                            store::format::display(SharedString::from(text)).to_string(),
                            None,
                        ),
                        Err(error) => (String::new(), Some(error.to_string())),
                    };
                    let (right_text, right_error) = match right_result {
                        Ok(text) => (
                            store::format::display(SharedString::from(text)).to_string(),
                            None,
                        ),
                        Err(error) => (String::new(), Some(error.to_string())),
                    };
                    let mut notices = Vec::new();
                    if let Some(error) = &left_error {
                        notices.push(format!("{}: {error}", relative));
                    }
                    if let Some(error) = &right_error {
                        notices.push(format!("{}: {error}", relative));
                    }
                    let left_side = SideState {
                        label: relative.clone().into(),
                        path: Some(left_path.clone()),
                        origin: Origin::File,
                        exists: left_exists,
                        text: left_text.clone(),
                        baseline: left_text,
                        editable: left_error.is_none() && store::compare_path_editable(&left_path),
                        language: language_for(&left_path),
                    };
                    let right_side = SideState {
                        label: relative.clone().into(),
                        path: Some(right_path.clone()),
                        origin: Origin::File,
                        exists: right_exists,
                        text: right_text.clone(),
                        baseline: right_text,
                        editable: right_error.is_none()
                            && store::compare_path_editable(&right_path),
                        language: language_for(&right_path),
                    };
                    let mut pair = PairState {
                        left: left_side,
                        right: right_side,
                        options: PairOptions {
                            current_hunk: 0,
                            ..options.clone()
                        },
                        diff: TextDiff::default(),
                        notice: (!notices.is_empty()).then(|| notices.join("\n")),
                    };
                    pair.recompute();
                    directory.pair = Some(pair);
                });
            });
        });
    });
}

fn sync_directory_entry(
    owner: Owner,
    data: Signal<CompareTab>,
    relative: String,
    left_to_right: bool,
) {
    let Some((left_root, right_root)) = data.with_untracked(|tab| {
        tab.directory
            .as_ref()
            .map(|directory| (directory.left_root.clone(), directory.right_root.clone()))
    }) else {
        return;
    };
    let (source, target) = if left_to_right {
        (left_root.join(&relative), right_root.join(&relative))
    } else {
        (right_root.join(&relative), left_root.join(&relative))
    };
    let project = app_services().project;
    crate::plugins::app_owner().run(move || {
        spawn(async move {
            let result = blocking(move || project.sync_comparison_entry(&source, &target))
                .await
                .map_err(|error| error.to_string())
                .and_then(|result| result.map_err(|error| error.to_string()));
            if !owner.is_live() {
                return;
            }
            owner.run(move || match result {
                Ok(()) => reload_directory(owner, data),
                Err(error) => store::set_status_custom(error),
            });
        });
    });
}

// ── Editing actions ──────────────────────────────────────────────────────

fn sync_open_buffer(path: &Path, text: &str) {
    if let Some(index) = store::search_file_index(path) {
        store::update_file_content(index, SharedString::from(text.to_owned()));
    }
}

fn edit_side(data: Signal<CompareTab>, side: Side, next: String) {
    let mut sync = None;
    data.update(|tab| {
        let Some(pair) = pair_for_mut(tab) else {
            return;
        };
        {
            let state = side_mut(pair, side);
            if !state.editable || state.text == next {
                return;
            }
            state.text = next.clone();
            if state.origin == Origin::File {
                sync = state.path.clone().map(|path| (path, next.clone()));
            }
        }
        pair.recompute();
    });
    if let Some((path, text)) = sync {
        sync_open_buffer(&path, &text);
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ApplyDirection {
    LeftToRight,
    RightToLeft,
}

fn apply_hunk(data: Signal<CompareTab>, index: usize, direction: ApplyDirection) {
    let mut sync = None;
    data.update(|tab| {
        let Some(pair) = pair_for_mut(tab) else {
            return;
        };
        let Some(hunk) = pair.diff.hunks.get(index).copied() else {
            return;
        };
        match direction {
            ApplyDirection::LeftToRight => {
                let next = apply_hunk_left_to_right(&pair.left.text, &pair.right.text, &hunk);
                if next != pair.right.text {
                    pair.right.text = next.clone();
                    if pair.right.origin == Origin::File {
                        sync = pair.right.path.clone().map(|path| (path, next));
                    }
                }
            }
            ApplyDirection::RightToLeft => {
                let next = apply_hunk_right_to_left(&pair.left.text, &pair.right.text, &hunk);
                if next != pair.left.text {
                    pair.left.text = next.clone();
                    if pair.left.origin == Origin::File {
                        sync = pair.left.path.clone().map(|path| (path, next));
                    }
                }
            }
        }
        pair.recompute();
    });
    if let Some((path, text)) = sync {
        sync_open_buffer(&path, &text);
    }
}

fn swap_sides(data: Signal<CompareTab>) {
    data.update(|tab| {
        if let Some(pair) = pair_for_mut(tab) {
            pair.swap();
        }
    });
}

fn set_layout(data: Signal<CompareTab>, layout: CompareLayout) {
    data.update(|tab| {
        if let Some(pair) = pair_for_mut(tab) {
            pair.options.layout = layout;
        }
    });
}

fn toggle_ignore_whitespace(data: Signal<CompareTab>) {
    data.update(|tab| {
        if let Some(pair) = pair_for_mut(tab) {
            pair.options.ignore_whitespace = !pair.options.ignore_whitespace;
            pair.recompute();
        }
    });
}

fn set_highlight_words(data: Signal<CompareTab>, words: bool) {
    data.update(|tab| {
        if let Some(pair) = pair_for_mut(tab) {
            pair.options.highlight_words = words;
        }
    });
}

fn toggle_collapse(data: Signal<CompareTab>) {
    data.update(|tab| {
        if let Some(pair) = pair_for_mut(tab) {
            pair.options.collapse_unchanged = !pair.options.collapse_unchanged;
        }
    });
}

fn toggle_soft_wrap(data: Signal<CompareTab>) {
    data.update(|tab| {
        if let Some(pair) = pair_for_mut(tab) {
            pair.options.soft_wrap = !pair.options.soft_wrap;
        }
    });
}

fn toggle_whitespaces(data: Signal<CompareTab>) {
    data.update(|tab| {
        if let Some(pair) = pair_for_mut(tab) {
            pair.options.show_whitespaces = !pair.options.show_whitespaces;
        }
    });
}

fn revert_pair(data: Signal<CompareTab>) {
    let mut sync = Vec::new();
    data.update(|tab| {
        if let Some(pair) = pair_for_mut(tab) {
            pair.left.text = pair.left.baseline.clone();
            pair.right.text = pair.right.baseline.clone();
            for side in [Side::Left, Side::Right] {
                let state = side_ref(pair, side);
                if state.origin == Origin::File
                    && let Some(path) = state.path.clone()
                {
                    sync.push((path, state.text.clone()));
                }
            }
            pair.recompute();
        }
    });
    for (path, text) in sync {
        sync_open_buffer(&path, &text);
    }
}

// ── Saving ───────────────────────────────────────────────────────────────

pub(crate) fn can_save() -> bool {
    let split = store::split_focused();
    active_entry(split).is_some_and(|entry| entry.data.with_untracked(|tab| tab.dirty()))
}

pub(crate) fn save_active() -> bool {
    let split = store::split_focused();
    let Some(entry) = active_entry(split) else {
        return false;
    };
    save_tab(entry.owner, entry.data);
    true
}

/// Route Ctrl/Cmd+S to the compare tab when it owns the focused editor group.
pub(crate) fn save_active_or_source() {
    if focus_compare() {
        save_active();
    } else {
        store::save_active_file();
    }
}

fn focus_compare() -> bool {
    focused()
}

fn save_tab(owner: Owner, data: Signal<CompareTab>) {
    let mut saves: Vec<(PathBuf, String)> = Vec::new();
    let mut directory_tab = false;
    data.update(|tab| {
        directory_tab = matches!(tab.request, TabRequest::Directory { .. });
        let Some(pair) = pair_for_mut(tab) else {
            return;
        };
        for side in [Side::Left, Side::Right] {
            let state = side_ref(pair, side);
            if state.editable
                && state.origin == Origin::File
                && state.dirty()
                && let Some(path) = state.path.clone()
            {
                saves.push((path, state.text.clone()));
            }
        }
    });
    let mut failed = false;
    for (path, text) in &saves {
        match store::save_compare_path(path, text) {
            Ok(()) => {
                data.update(|tab| {
                    if let Some(pair) = pair_for_mut(tab) {
                        for side in [Side::Left, Side::Right] {
                            let state = side_mut(pair, side);
                            if state.path.as_deref() == Some(path.as_path()) {
                                state.baseline = text.clone();
                            }
                        }
                    }
                });
            }
            Err(error) => {
                failed = true;
                store::set_status_custom(format!("{}: {error}", path.display()));
            }
        }
    }
    if directory_tab && !saves.is_empty() && !failed {
        reload_directory(owner, data);
    }
}

// ── Rendering: tab strip and content ─────────────────────────────────────

fn dirty_dot(data: Signal<CompareTab>) -> impl IntoElement {
    let dirty = computed(move || data.with(|tab| tab.dirty()));
    when(
        move || dirty.get(),
        || {
            view()
                .test_id("compare-tab-unsaved")
                .accessible(true)
                .label(tr("editor.unsaved"))
                .w(move || px(crate::theme::display::editor_tab_dirty_size()))
                .h(move || px(crate::theme::display::editor_tab_dirty_size()))
                .flex_shrink_0()
                .rounded_full()
                .bg(|| theme().ring)
        },
    )
}

fn close_tab(split: bool, id: u64) {
    let state = tabs();
    let mut removed = None;
    state.update(|tabs| {
        let group = &mut tabs.groups[split as usize];
        if let Some(index) = group.tabs.iter().position(|entry| entry.id == id) {
            removed = Some(group.tabs.remove(index));
            if group.active == Some(id) {
                group.active = group.tabs.last().map(|entry| entry.id);
            }
        }
    });
    if let Some(entry) = removed {
        dispose_later(entry.owner);
        if split == store::split_focused()
            && state.with_untracked(|tabs| tabs.groups[split as usize].active.is_none())
        {
            crate::projects::after_render(|| crate::plugins::EditorTarget::active().focus_source());
        }
    }
}

fn compare_tab(split: bool, id: u64, data: Signal<CompareTab>) -> impl IntoElement {
    let active =
        computed(move || tabs().with(|tabs| tabs.groups[split as usize].active == Some(id)));
    let anchor = element_ref();
    effect(move || {
        if active.get() {
            anchor.reveal(Default::default());
        }
    });
    let title = move || data.with(|tab| tab.title.clone());
    view()
        .element_ref(&anchor)
        .h(move || px(crate::theme::display::editor_tab_height()))
        .flex_shrink_0()
        .flex_row()
        .items_center()
        .pr_1()
        .bg(move || {
            if active.get() {
                theme().background
            } else {
                theme().sidebar
            }
        })
        .hover(move |s| {
            s.bg(move || {
                if active.get() {
                    theme().background
                } else {
                    theme().sidebar_accent
                }
            })
        })
        .border_b(px(2.))
        .border_color(move || {
            if active.get() {
                theme().ring
            } else {
                theme().sidebar
            }
        })
        .on_mouse_up(move |event: &nsh_core::MouseEvent| {
            if event.button == Some(nsh_core::MouseButton::Middle) {
                close_tab(split, id);
            }
        })
        .child(
            view()
                .test_id(&format!("compare-tab-{id}"))
                .role(AccessibilityRole::Tab)
                .accessible(true)
                .label(title)
                .focusable(true)
                .accessibility_state(move || AccessibilityState {
                    selected: active.get(),
                    ..Default::default()
                })
                .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
                .tooltip(hint_tooltip(title))
                .h_full()
                .flex_row()
                .items_center()
                .gap_1p5()
                .px_2()
                .on_press(move |_: &PressEvent| {
                    store::focus_group(split);
                    activate(split, id);
                })
                .drag_value(DragValue::new(CompareDrag(id)))
                .drag_preview(
                    view()
                        .px_2()
                        .py_1()
                        .rounded_md()
                        .bg(|| theme().popover)
                        .border_1()
                        .border_color(|| theme().border)
                        .shadow_md()
                        .child(text(title).text_color(|| theme().popover_foreground)),
                )
                .child(crate::controls::reactive_lucide_icon(
                    Lucide::GitCompare,
                    crate::theme::display::editor_tab_icon_size,
                    || color(theme().ring),
                ))
                .child(
                    text(title)
                        .max_w(px(240.))
                        .truncate()
                        .text_size(move || {
                            px(crate::theme::display::editor_tab_overlay_label_size())
                        })
                        .text_color(|| theme().foreground),
                )
                .child(dirty_dot(data)),
        )
        .child(
            icon_button(
                Lucide::X,
                tr("tab_menu.close"),
                || false,
                move || close_tab(split, id),
            )
            .test_id(&format!("compare-close-{id}")),
        )
}

pub(crate) fn strip(split: bool) -> impl IntoElement {
    let entries = computed(move || {
        tabs().with(|tabs| {
            tabs.groups[split as usize]
                .tabs
                .iter()
                .map(|entry| (entry.id, entry.data))
                .collect::<Vec<_>>()
        })
    });
    dynamic(move || {
        view().flex_row().items_center().flex_shrink_0().children(
            entries
                .get()
                .into_iter()
                .map(|(id, data)| compare_tab(split, id, data)),
        )
    })
}

pub(crate) fn content(split: bool) -> impl IntoElement {
    view()
        .flex_1()
        .w_full()
        .min_w(px(0.))
        .min_h(px(0.))
        .child(dynamic(move || {
            let active = tabs().with(|tabs| {
                let group = &tabs.groups[split as usize];
                let id = group.active?;
                group
                    .tabs
                    .iter()
                    .find(|entry| entry.id == id)
                    .map(|entry| (entry.owner, entry.data))
            });
            match active {
                Some((owner, data)) => render_tab(split, owner, data),
                None => view().into_element(),
            }
        }))
}

fn render_tab(split: bool, owner: Owner, data: Signal<CompareTab>) -> AnyElement {
    let loading = computed(move || data.with(|tab| matches!(tab.status, Status::Loading)));
    let failed = computed(move || data.with(|tab| matches!(tab.status, Status::Failed(_))));
    let ready = computed(move || data.with(|tab| matches!(tab.status, Status::Ready)));
    let directory = data.with_untracked(|tab| matches!(tab.request, TabRequest::Directory { .. }));
    view()
        .size_full()
        .flex_col()
        .min_w(px(0.))
        .min_h(px(0.))
        .child(when(
            move || loading.get(),
            || {
                view()
                    .flex_1()
                    .w_full()
                    .items_center()
                    .justify_center()
                    .child(
                        text(tr("compare.comparing"))
                            .text_size(px(13.))
                            .text_color(|| theme().muted_foreground),
                    )
            },
        ))
        .child(when(
            move || failed.get(),
            move || {
                view()
                    .flex_1()
                    .w_full()
                    .items_center()
                    .justify_center()
                    .child(
                        text(move || {
                            SharedString::from(data.with(|tab| match &tab.status {
                                Status::Failed(message) => message.clone(),
                                _ => String::new(),
                            }))
                        })
                        .test_id("compare-error")
                        .text_size(px(13.))
                        .text_color(|| theme().destructive),
                    )
            },
        ))
        .child(when(
            move || ready.get(),
            move || {
                if directory {
                    directory_view(split, owner, data).into_element()
                } else {
                    pair_editor(split, owner, data).into_element()
                }
            },
        ))
        .into_element()
}

// ── Diff editor ──────────────────────────────────────────────────────────

#[derive(Clone, Copy)]
struct Nav {
    split: bool,
    data: Signal<CompareTab>,
    left: ComponentRef<Editor>,
    right: ComponentRef<Editor>,
    diff: ComponentRef<DiffView>,
}

impl Nav {
    fn step(self, forward: bool) {
        if crate::modals::is_open() || self.split != store::split_focused() {
            return;
        }
        let mut target = None;
        self.data.update(|tab| {
            let Some(pair) = pair_for_mut(tab) else {
                return;
            };
            let next = if forward {
                pair.diff.next_hunk(pair.options.current_hunk)
            } else {
                pair.diff.previous_hunk(pair.options.current_hunk)
            };
            if let Some(next) = next {
                pair.options.current_hunk = next;
                let hunk = pair.diff.hunks[next];
                target = Some((hunk.old_start, hunk.new_start, next as u32));
            }
        });
        if let Some((old_line, new_line, index)) = target {
            if let Some(api) = self.left.api::<EditorApi>() {
                api.scroll_to_line(old_line);
            }
            if let Some(api) = self.right.api::<EditorApi>() {
                api.scroll_to_line(new_line);
            }
            if let Some(api) = self.diff.api::<DiffViewApi>() {
                api.go_to_hunk(index);
            }
        }
    }
}

fn hunk_position(data: Signal<CompareTab>) -> String {
    data.with(|tab| {
        let Some(pair) = pair_for(tab) else {
            return "0 / 0".to_owned();
        };
        let total = pair.diff.hunks.len();
        if total == 0 {
            "0 / 0".to_owned()
        } else {
            format!(
                "{} / {}",
                pair.options.current_hunk.min(total - 1) + 1,
                total
            )
        }
    })
}

fn pair_editor(split: bool, _owner: Owner, data: Signal<CompareTab>) -> impl IntoElement {
    let left_ref = component_ref::<Editor>();
    let right_ref = component_ref::<Editor>();
    let diff_ref = component_ref::<DiffView>();
    let nav = Nav {
        split,
        data,
        left: left_ref,
        right: right_ref,
        diff: diff_ref,
    };
    for (key, forward) in [("f7", true), ("shift+f7", false)] {
        on_key_with(
            key,
            KeyOptions {
                when: When::Always,
                ..Default::default()
            },
            move |_| nav.step(forward),
        );
    }
    on_key_with(
        "mod+s",
        KeyOptions {
            when: When::Always,
            ..Default::default()
        },
        move |_| {
            if split == store::split_focused() {
                save_active();
            }
        },
    );
    let layout = computed(move || {
        data.with(|tab| {
            pair_for(tab)
                .map(|pair| pair.options.layout)
                .unwrap_or_default()
        })
    });
    let notice =
        computed(move || data.with(|tab| pair_for(tab).and_then(|pair| pair.notice.clone())));
    let scroll = signal(0f32);
    view()
        .size_full()
        .flex_col()
        .flex_1()
        .min_w(px(0.))
        .min_h(px(0.))
        .child(pair_toolbar(data, nav))
        .child(when(
            move || notice.get().is_some(),
            move || {
                view()
                    .flex_1()
                    .w_full()
                    .items_center()
                    .justify_center()
                    .child(
                        text(move || SharedString::from(notice.get().unwrap_or_default()))
                            .test_id("compare-pair-error")
                            .text_size(px(13.))
                            .text_color(|| theme().destructive),
                    )
            },
        ))
        .child(when(
            move || notice.get().is_none() && layout.get() == CompareLayout::SideBySide,
            move || side_by_side(split, data, left_ref, right_ref, scroll),
        ))
        .child(when(
            move || notice.get().is_none() && layout.get() == CompareLayout::Unified,
            move || unified_view(data, diff_ref),
        ))
}

fn pair_toolbar(data: Signal<CompareTab>, nav: Nav) -> View {
    let has_diff =
        computed(move || data.with(|tab| pair_for(tab).is_some_and(|pair| !pair.diff.is_empty())));
    let empty_diff = computed(move || {
        data.with(|tab| {
            pair_for(tab).is_some_and(|pair| pair.diff.is_empty() && pair.notice.is_none())
        })
    });
    view()
        .w_full()
        .h(px(36.))
        .flex_shrink_0()
        .flex_row()
        .items_center()
        .gap_1()
        .px_2()
        .border_b_1()
        .border_color(|| theme().border)
        .child(
            icon_button(
                Lucide::ChevronUp,
                tr("compare.previous_difference"),
                || false,
                move || nav.step(false),
            )
            .test_id("compare.prev")
            .disabled(move || !has_diff.get()),
        )
        .child(
            icon_button(
                Lucide::ChevronDown,
                tr("compare.next_difference"),
                || false,
                move || nav.step(true),
            )
            .test_id("compare.next")
            .disabled(move || !has_diff.get()),
        )
        .child(
            text(move || SharedString::from(hunk_position(data)))
                .test_id("compare.hunk-position")
                .text_size(px(11.5))
                .text_color(|| theme().muted_foreground),
        )
        .child(
            scope_chip(
                tr("compare.side_by_side"),
                move || {
                    data.with(|tab| {
                        pair_for(tab)
                            .is_some_and(|pair| pair.options.layout == CompareLayout::SideBySide)
                    })
                },
                move || set_layout(data, CompareLayout::SideBySide),
            )
            .test_id("compare.layout-side"),
        )
        .child(
            scope_chip(
                tr("compare.unified"),
                move || {
                    data.with(|tab| {
                        pair_for(tab)
                            .is_some_and(|pair| pair.options.layout == CompareLayout::Unified)
                    })
                },
                move || set_layout(data, CompareLayout::Unified),
            )
            .test_id("compare.layout-unified"),
        )
        .child(
            scope_chip(
                tr("compare.ignore_whitespace"),
                move || {
                    data.with(|tab| {
                        pair_for(tab).is_some_and(|pair| pair.options.ignore_whitespace)
                    })
                },
                move || toggle_ignore_whitespace(data),
            )
            .test_id("compare.ignore-whitespace"),
        )
        .child(
            scope_chip(
                tr("compare.highlight_lines"),
                move || {
                    data.with(|tab| pair_for(tab).is_some_and(|pair| !pair.options.highlight_words))
                },
                move || set_highlight_words(data, false),
            )
            .test_id("compare.highlight-lines"),
        )
        .child(
            scope_chip(
                tr("compare.highlight_words"),
                move || {
                    data.with(|tab| pair_for(tab).is_some_and(|pair| pair.options.highlight_words))
                },
                move || set_highlight_words(data, true),
            )
            .test_id("compare.highlight-words"),
        )
        .child(
            icon_button(
                Lucide::ArrowLeftRight,
                tr("compare.swap"),
                || false,
                move || swap_sides(data),
            )
            .test_id("compare.swap"),
        )
        .child(
            icon_button(
                Lucide::ChevronsDownUp,
                tr("compare.collapse"),
                move || {
                    data.with(|tab| {
                        pair_for(tab).is_some_and(|pair| pair.options.collapse_unchanged)
                    })
                },
                move || toggle_collapse(data),
            )
            .test_id("compare.collapse"),
        )
        .child(
            icon_button(
                Lucide::TextWrap,
                tr("compare.soft_wrap"),
                move || data.with(|tab| pair_for(tab).is_some_and(|pair| pair.options.soft_wrap)),
                move || toggle_soft_wrap(data),
            )
            .test_id("compare.soft-wrap"),
        )
        .child(
            icon_button(
                Lucide::Space,
                tr("compare.show_whitespaces"),
                move || {
                    data.with(|tab| pair_for(tab).is_some_and(|pair| pair.options.show_whitespaces))
                },
                move || toggle_whitespaces(data),
            )
            .test_id("compare.show-whitespaces"),
        )
        .child(
            icon_button(
                Lucide::RotateCcw,
                tr("compare.reload"),
                || false,
                move || revert_pair(data),
            )
            .test_id("compare.reload"),
        )
        .child(view().flex_1())
        .child(when(
            move || empty_diff.get(),
            || {
                text(tr("vcs.no_diff"))
                    .text_size(px(11.5))
                    .text_color(|| theme().muted_foreground)
            },
        ))
}

fn side_header(data: Signal<CompareTab>, side: Side) -> View {
    let label = move || {
        data.with(|tab| {
            let state = pair_for(tab).map(|pair| side_ref(pair, side));
            match state {
                Some(state) => {
                    let dirty = if state.dirty() { " *" } else { "" };
                    SharedString::from(format!("{}{dirty}", state.label))
                }
                None => SharedString::default(),
            }
        })
    };
    view()
        .flex_1()
        .min_w(px(0.))
        .h_full()
        .flex_row()
        .items_center()
        .px_2()
        .gap_1p5()
        .child(crate::controls::lucide_icon(Lucide::FileDiff, 13., || {
            color(theme().muted_foreground)
        }))
        .child(
            text(label)
                .truncate()
                .text_size(px(12.))
                .font_weight(FontWeight::MEDIUM)
                .text_color(|| theme().foreground),
        )
}

fn side_by_side(
    split: bool,
    data: Signal<CompareTab>,
    left_ref: ComponentRef<Editor>,
    right_ref: ComponentRef<Editor>,
    scroll: Signal<f32>,
) -> View {
    view()
        .flex_1()
        .w_full()
        .min_h(px(0.))
        .min_w(px(0.))
        .flex_col()
        .child(
            view()
                .flex_row()
                .h(px(24.))
                .w_full()
                .flex_shrink_0()
                .border_b_1()
                .border_color(|| theme().border)
                .child(side_header(data, Side::Left))
                .child(view().w(px(52.)).h_full().flex_shrink_0())
                .child(side_header(data, Side::Right)),
        )
        .child(
            view()
                .flex_1()
                .w_full()
                .min_h(px(0.))
                .min_w(px(0.))
                .flex_row()
                .child(side_editor(
                    split,
                    data,
                    Side::Left,
                    left_ref,
                    right_ref,
                    scroll,
                ))
                .child(hunk_band(data, scroll))
                .child(side_editor(
                    split,
                    data,
                    Side::Right,
                    right_ref,
                    left_ref,
                    scroll,
                )),
        )
}

fn side_editor(
    split: bool,
    data: Signal<CompareTab>,
    side: Side,
    editor_ref: ComponentRef<Editor>,
    other_ref: ComponentRef<Editor>,
    scroll: Signal<f32>,
) -> View {
    let read_only =
        move || data.with(|tab| pair_for(tab).is_none_or(|pair| !side_ref(pair, side).editable));
    let auto_focus = computed(move || {
        data.with(|tab| pair_for(tab).is_some_and(|pair| side_ref(pair, side).editable))
    });
    let id = if side == Side::Left {
        "compare-editor-left"
    } else {
        "compare-editor-right"
    };
    let label_key = if side == Side::Left {
        "compare.left_editor"
    } else {
        "compare.right_editor"
    };
    view()
        .relative()
        .flex_1()
        .min_w(px(0.))
        .min_h(px(0.))
        .h_full()
        .flex_col()
        .child(
            editor()
                .test_id(id)
                .component_ref(&editor_ref)
                .flex_1()
                .w_full()
                .h_full()
                .min_w(px(0.))
                .min_h(px(0.))
                .classes(crate::theme::editor_classes())
                .bg(|| crate::theme::role("editor-background"))
                .text_color(|| crate::theme::role("editor-foreground"))
                .font_family(|| {
                    store::editor_pref(|prefs| {
                        crate::editor::typography::editor_font_family(
                            &prefs.editor_font,
                            &prefs.fallback_font,
                        )
                    })
                })
                .fixed_code_typography(FONT_SIZE, LINE_HEIGHT)
                .tab_size(move || Some(4))
                .hard_tabs(move || Some(false))
                .line_numbers(true)
                .active_line(true)
                .indent_guides(true)
                .folding(true)
                .read_only(read_only)
                .auto_focus(move || auto_focus.get())
                .value(move || {
                    Some(SharedString::from(data.with(|tab| {
                        pair_for(tab)
                            .map(|pair| side_ref(pair, side).text.clone())
                            .unwrap_or_default()
                    })))
                })
                .language(move || {
                    Some(SharedString::from(data.with(|tab| {
                        pair_for(tab)
                            .map(|pair| side_ref(pair, side).language.to_string())
                            .unwrap_or_default()
                    })))
                })
                .soft_wrap(move || {
                    data.with(|tab| pair_for(tab).is_some_and(|pair| pair.options.soft_wrap))
                })
                .show_whitespaces(move || {
                    data.with(|tab| pair_for(tab).is_some_and(|pair| pair.options.show_whitespaces))
                })
                .decorations(move || {
                    data.with(|tab| {
                        pair_for(tab)
                            .map(|pair| side_decorations(pair, side))
                            .unwrap_or_default()
                    })
                })
                .fold_ranges(move || {
                    Some(data.with(|tab| {
                        pair_for(tab)
                            .map(|pair| side_fold_ranges(pair, side))
                            .unwrap_or_default()
                    }))
                })
                .accessibility_label(tr(label_key))
                .on_focus(move || {
                    store::focus_group(split);
                })
                .on_change(move |next: &SharedString| {
                    edit_side(data, side, next.to_string());
                })
                .on_scroll(move |event: &EditorEvent| {
                    let EditorEvent::Scroll(point, _, _) = event else {
                        return;
                    };
                    if let Some(api) = other_ref.api::<EditorApi>() {
                        let mut offset = api.scroll_offset();
                        if offset.y != point.y {
                            offset.y = point.y;
                            api.set_scroll_offset(offset);
                        }
                    }
                    let next = point.y.0;
                    if (scroll.get_untracked() - next).abs() > 0.01 {
                        scroll.set(next);
                    }
                }),
        )
}

fn side_decorations(pair: &PairState, side: Side) -> Vec<EditorDecoration> {
    let mut decorations = Vec::new();
    let text = match side {
        Side::Left => &pair.left.text,
        Side::Right => &pair.right.text,
    };
    let lines: Vec<&str> = text.split('\n').collect();
    let left = side == Side::Left;
    let changed = if left {
        &pair.diff.old_changed
    } else {
        &pair.diff.new_changed
    };
    let line_class = if left {
        if pair.options.highlight_words {
            "bg-diff-removed/10"
        } else {
            "bg-diff-removed/20"
        }
    } else if pair.options.highlight_words {
        "bg-diff-added/10"
    } else {
        "bg-diff-added/20"
    };
    for (line, is_changed) in changed.iter().enumerate() {
        if !*is_changed {
            continue;
        }
        let line_text = lines.get(line).copied().unwrap_or_default();
        let end = line_text.encode_utf16().count() as u32;
        let mut decoration = EditorDecoration::default();
        decoration.range = EditorRange::new(
            EditorPosition::new(line as u32, 0),
            EditorPosition::new(line as u32, end),
        );
        decoration.line_class = Some(line_class.into());
        decorations.push(decoration);
    }
    if pair.options.highlight_words {
        let left_lines: Vec<&str> = pair.left.text.split('\n').collect();
        let right_lines: Vec<&str> = pair.right.text.split('\n').collect();
        let class = if left {
            "bg-diff-removed/25"
        } else {
            "bg-diff-added/25"
        };
        for hunk in &pair.diff.hunks {
            let pairs = hunk.old_lines.min(hunk.new_lines);
            for offset in 0..pairs {
                let old_index = (hunk.old_start + offset) as usize;
                let new_index = (hunk.new_start + offset) as usize;
                let old_line = left_lines.get(old_index).copied().unwrap_or_default();
                let new_line = right_lines.get(new_index).copied().unwrap_or_default();
                let (old_cols, new_cols) = changed_columns(old_line, new_line);
                let (line_index, cols) = if left {
                    (old_index, old_cols)
                } else {
                    (new_index, new_cols)
                };
                for (start, end) in cols {
                    let mut decoration = EditorDecoration::default();
                    decoration.range = EditorRange::new(
                        EditorPosition::new(line_index as u32, start),
                        EditorPosition::new(line_index as u32, end),
                    );
                    decoration.class = Some(class.into());
                    decorations.push(decoration);
                }
            }
        }
    }
    decorations
}

fn side_fold_ranges(pair: &PairState, side: Side) -> Vec<EditorFoldRange> {
    if !pair.options.collapse_unchanged {
        return Vec::new();
    }
    let left = side == Side::Left;
    let line_count = if left {
        pair.diff.old_line_count
    } else {
        pair.diff.new_line_count
    };
    let mut ranges = Vec::new();
    let mut previous_end = 0u32;
    for hunk in &pair.diff.hunks {
        let (start, count) = if left {
            (hunk.old_start, hunk.old_lines)
        } else {
            (hunk.new_start, hunk.new_lines)
        };
        if start > previous_end + 3 {
            ranges.push(EditorFoldRange::new(previous_end, start - 2));
        }
        previous_end = (start + count).min(line_count);
    }
    if line_count > previous_end + 3 {
        ranges.push(EditorFoldRange::new(previous_end, line_count - 2));
    }
    if pair.diff.hunks.is_empty() && line_count > 4 {
        ranges.push(EditorFoldRange::new(1, line_count - 2));
    }
    ranges
}

fn hunk_button(
    data: Signal<CompareTab>,
    index: usize,
    direction: ApplyDirection,
    active: bool,
) -> impl IntoElement {
    let (glyph, label, id) = match direction {
        ApplyDirection::LeftToRight => (
            ">>",
            "compare.apply_left_to_right",
            format!("compare.apply-right-{index}"),
        ),
        ApplyDirection::RightToLeft => (
            "<<",
            "compare.apply_right_to_left",
            format!("compare.apply-left-{index}"),
        ),
    };
    button()
        .test_id(&id)
        .accessibility_label(tr(label))
        .on_press(move || apply_hunk(data, index, direction))
        .w(px(22.))
        .h(px(18.))
        .flex_shrink_0()
        .items_center()
        .justify_center()
        .rounded(px(3.))
        .border_1()
        .border_color(|| theme().border)
        .cursor_pointer()
        .bg(move || {
            if active {
                theme().primary
            } else {
                theme().popover
            }
        })
        .hover(|s| s.bg(|| theme().accent))
        .child(
            text(glyph)
                .text_size(px(10.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(move || {
                    if active {
                        theme().primary_foreground
                    } else {
                        theme().foreground
                    }
                }),
        )
}

fn hunk_band(data: Signal<CompareTab>, scroll: Signal<f32>) -> View {
    view()
        .relative()
        .w(px(52.))
        .h_full()
        .flex_shrink_0()
        .overflow_hidden()
        .bg(|| theme().secondary)
        .border_l_1()
        .border_r_1()
        .border_color(|| theme().border)
        .child(dynamic(move || {
            let scroll_y = scroll.get();
            let (hunks, current) = data.with(|tab| {
                pair_for(tab)
                    .map(|pair| (pair.diff.hunks.clone(), pair.options.current_hunk))
                    .unwrap_or_default()
            });
            let mut layer = view().relative().size_full();
            layer = layer.child(
                view()
                    .absolute()
                    .left(px(26.))
                    .top_0()
                    .bottom_0()
                    .w(px(1.))
                    .bg(|| theme().border),
            );
            for (index, hunk) in hunks.into_iter().enumerate() {
                let top = hunk.new_start as f32 * LINE_HEIGHT - scroll_y + 2.0;
                let active = index == current;
                layer = layer.child(
                    view()
                        .absolute()
                        .left_0()
                        .right_0()
                        .top(px(top))
                        .h(px(22.))
                        .flex_row()
                        .items_center()
                        .justify_center()
                        .gap_1()
                        .when(active, |row| row.rounded(px(3.)).bg(|| theme().accent))
                        .child(hunk_button(
                            data,
                            index,
                            ApplyDirection::RightToLeft,
                            active,
                        ))
                        .child(hunk_button(
                            data,
                            index,
                            ApplyDirection::LeftToRight,
                            active,
                        )),
                );
            }
            layer
        }))
}

fn unified_view(data: Signal<CompareTab>, diff_ref: ComponentRef<DiffView>) -> View {
    view()
        .flex_1()
        .w_full()
        .min_h(px(0.))
        .min_w(px(0.))
        .flex_col()
        .child(
            view()
                .flex_row()
                .h(px(24.))
                .w_full()
                .flex_shrink_0()
                .border_b_1()
                .border_color(|| theme().border)
                .child(side_header(data, Side::Right)),
        )
        .child(
            diff_view()
                .test_id("compare-unified")
                .classes(crate::theme::diff_classes())
                .component_ref(&diff_ref)
                .size_full()
                .flex_1()
                .min_w(px(0.))
                .min_h(px(0.))
                .layout(|| DiffLayout::Unified)
                .fixed_code_typography(FONT_SIZE, LINE_HEIGHT)
                .old_value(move || {
                    Some(SharedString::from(data.with(|tab| {
                        pair_for(tab)
                            .map(|pair| pair.left.text.clone())
                            .unwrap_or_default()
                    })))
                })
                .new_value(move || {
                    Some(SharedString::from(data.with(|tab| {
                        pair_for(tab)
                            .map(|pair| pair.right.text.clone())
                            .unwrap_or_default()
                    })))
                })
                .language(move || {
                    Some(SharedString::from(data.with(|tab| {
                        pair_for(tab)
                            .map(|pair| pair.right.language.to_string())
                            .unwrap_or_default()
                    })))
                })
                .ignore_whitespace(move || {
                    data.with(|tab| {
                        pair_for(tab).is_some_and(|pair| pair.options.ignore_whitespace)
                    })
                })
                .inline(move || {
                    if data
                        .with(|tab| pair_for(tab).is_some_and(|pair| pair.options.highlight_words))
                    {
                        DiffInline::Word
                    } else {
                        DiffInline::None
                    }
                })
                .soft_wrap(move || {
                    data.with(|tab| pair_for(tab).is_some_and(|pair| pair.options.soft_wrap))
                })
                .expand_all(move || {
                    data.with(|tab| {
                        pair_for(tab).is_some_and(|pair| !pair.options.collapse_unchanged)
                    })
                })
                .render_hunk_actions(move |hunk: &nsh_base::DiffHunk| {
                    let index = hunk.index as usize;
                    view()
                        .flex_row()
                        .items_center()
                        .gap_1()
                        .child(hunk_button(data, index, ApplyDirection::RightToLeft, false))
                        .child(hunk_button(data, index, ApplyDirection::LeftToRight, false))
                })
                .on_change(move |change: &DiffChange| {
                    let mut sync = Vec::new();
                    data.update(|tab| {
                        if let Some(pair) = pair_for_mut(tab) {
                            if pair.left.text != change.old_value {
                                pair.left.text = change.old_value.clone();
                                if pair.left.origin == Origin::File
                                    && let Some(path) = pair.left.path.clone()
                                {
                                    sync.push((path, pair.left.text.clone()));
                                }
                            }
                            if pair.right.text != change.new_value {
                                pair.right.text = change.new_value.clone();
                                if pair.right.origin == Origin::File
                                    && let Some(path) = pair.right.path.clone()
                                {
                                    sync.push((path, pair.right.text.clone()));
                                }
                            }
                            pair.recompute();
                        }
                    });
                    for (path, text) in sync {
                        sync_open_buffer(&path, &text);
                    }
                }),
        )
}

// ── Directory view ───────────────────────────────────────────────────────

#[derive(Clone, PartialEq, Eq)]
struct DirRow {
    path: String,
    name: String,
    depth: usize,
    is_dir: bool,
    status: Option<ComparisonStatus>,
}

#[derive(Default)]
struct DirTree {
    dirs: BTreeMap<String, DirTree>,
    files: BTreeMap<String, (String, ComparisonStatus)>,
}

fn insert_dir_entry(node: &mut DirTree, parts: &[&str], full_path: &str, status: ComparisonStatus) {
    let Some((first, rest)) = parts.split_first() else {
        return;
    };
    if rest.is_empty() {
        node.files
            .insert((*first).to_string(), (full_path.to_string(), status));
    } else {
        insert_dir_entry(
            node.dirs.entry((*first).to_string()).or_default(),
            rest,
            full_path,
            status,
        );
    }
}

fn flatten_dir_tree(
    node: &DirTree,
    prefix: &str,
    depth: usize,
    collapsed: &BTreeSet<String>,
    rows: &mut Vec<DirRow>,
) {
    for (name, child) in &node.dirs {
        let path = if prefix.is_empty() {
            name.clone()
        } else {
            format!("{prefix}/{name}")
        };
        rows.push(DirRow {
            path: path.clone(),
            name: name.clone(),
            depth,
            is_dir: true,
            status: None,
        });
        if !collapsed.contains(&path) {
            flatten_dir_tree(child, &path, depth + 1, collapsed, rows);
        }
    }
    for (name, (full_path, status)) in &node.files {
        rows.push(DirRow {
            path: full_path.clone(),
            name: name.clone(),
            depth,
            is_dir: false,
            status: Some(*status),
        });
    }
}

fn directory_rows(tab: &CompareTab) -> Vec<DirRow> {
    let Some(directory) = &tab.directory else {
        return Vec::new();
    };
    let Some(Ok(comparison)) = &directory.result else {
        return Vec::new();
    };
    let mut tree = DirTree::default();
    for entry in &comparison.entries {
        if !directory.filter.matches(entry.status) {
            continue;
        }
        let parts: Vec<&str> = entry.relative_path.split('/').collect();
        insert_dir_entry(&mut tree, &parts, &entry.relative_path, entry.status);
    }
    let mut rows = Vec::new();
    flatten_dir_tree(&tree, "", 0, &directory.collapsed, &mut rows);
    rows
}

fn status_key(status: ComparisonStatus) -> &'static str {
    match status {
        ComparisonStatus::LeftOnly => "compare.left_only",
        ComparisonStatus::RightOnly => "compare.right_only",
        ComparisonStatus::Modified => "compare.modified",
        ComparisonStatus::Unchanged => "compare.unchanged",
    }
}

fn status_tone(status: ComparisonStatus) -> AdaptiveColor {
    match status {
        ComparisonStatus::LeftOnly => theme().destructive,
        ComparisonStatus::RightOnly => crate::theme::link(),
        ComparisonStatus::Modified => crate::theme::warning(),
        ComparisonStatus::Unchanged => theme().muted_foreground,
    }
}

fn directory_view(split: bool, owner: Owner, data: Signal<CompareTab>) -> impl IntoElement {
    let rows = computed(move || data.with(directory_rows));
    let loading = computed(move || {
        data.with(|tab| {
            tab.directory
                .as_ref()
                .is_some_and(|directory| directory.loading)
        })
    });
    let pair_loading = computed(move || {
        data.with(|tab| {
            tab.directory
                .as_ref()
                .is_some_and(|directory| directory.pair_loading)
        })
    });
    let has_pair = computed(move || {
        data.with(|tab| {
            tab.directory
                .as_ref()
                .is_some_and(|directory| directory.pair.is_some())
        })
    });
    let counts = computed(move || {
        data.with(|tab| {
            tab.directory
                .as_ref()
                .and_then(|directory| directory.result.as_ref())
                .and_then(|result| result.as_ref().ok())
                .map(DirectoryComparison::counts)
                .unwrap_or_default()
        })
    });
    let headings = view()
        .w_full()
        .flex_row()
        .items_center()
        .gap_2()
        .px_2()
        .h(px(30.))
        .flex_shrink_0()
        .border_b_1()
        .border_color(|| theme().border)
        .child(
            text(move || {
                SharedString::from(data.with(|tab| {
                    tab.directory
                        .as_ref()
                        .map(|directory| directory.left_root.display().to_string())
                        .unwrap_or_default()
                }))
            })
            .flex_1()
            .truncate()
            .text_size(px(12.))
            .text_color(|| theme().foreground),
        )
        .child(
            text("↔")
                .text_size(px(13.))
                .text_color(|| theme().muted_foreground),
        )
        .child(
            text(move || {
                SharedString::from(data.with(|tab| {
                    tab.directory
                        .as_ref()
                        .map(|directory| directory.right_root.display().to_string())
                        .unwrap_or_default()
                }))
            })
            .flex_1()
            .truncate()
            .text_size(px(12.))
            .text_color(|| theme().foreground),
        )
        .child(
            icon_button(
                Lucide::RefreshCw,
                tr("compare.refresh"),
                move || loading.get(),
                move || reload_directory(owner, data),
            )
            .test_id("compare.dir-refresh"),
        );
    let summary = view()
        .w_full()
        .flex_row()
        .items_center()
        .flex_wrap()
        .gap_1p5()
        .px_2()
        .py_1()
        .flex_shrink_0()
        .child(
            text(move || {
                SharedString::from(format!(
                    "{}: {}",
                    tr("compare.left_only")(),
                    counts.get().left_only
                ))
            })
            .test_id("compare.count-left")
            .text_size(px(11.5))
            .text_color(|| theme().destructive),
        )
        .child(
            text(move || {
                SharedString::from(format!(
                    "{}: {}",
                    tr("compare.right_only")(),
                    counts.get().right_only
                ))
            })
            .test_id("compare.count-right")
            .text_size(px(11.5))
            .text_color(crate::theme::link),
        )
        .child(
            text(move || {
                SharedString::from(format!(
                    "{}: {}",
                    tr("compare.modified")(),
                    counts.get().modified
                ))
            })
            .test_id("compare.count-modified")
            .text_size(px(11.5))
            .text_color(crate::theme::warning),
        )
        .child(
            text(move || {
                SharedString::from(format!(
                    "{}: {}",
                    tr("compare.unchanged")(),
                    counts.get().unchanged
                ))
            })
            .test_id("compare.count-unchanged")
            .text_size(px(11.5))
            .text_color(|| theme().muted_foreground),
        )
        .child(view().flex_1())
        .child(each(
            move || {
                vec![
                    DirFilter::All,
                    DirFilter::Differences,
                    DirFilter::LeftOnly,
                    DirFilter::RightOnly,
                    DirFilter::Modified,
                    DirFilter::Unchanged,
                ]
            },
            |filter| *filter,
            move |item, _| {
                let filter = item.get_untracked();
                scope_chip(
                    tr(filter.label_key()),
                    move || {
                        data.with(|tab| {
                            tab.directory
                                .as_ref()
                                .is_some_and(|directory| directory.filter == filter)
                        })
                    },
                    move || {
                        data.update(|tab| {
                            if let Some(directory) = &mut tab.directory {
                                directory.filter = filter;
                            }
                        });
                    },
                )
                .test_id(filter.id())
            },
        ));
    let tree = view()
        .w_full()
        .h(px(210.))
        .flex_shrink_0()
        .overflow_hidden()
        .border_b_1()
        .border_color(|| theme().border)
        .child(scroll().size_full().child(dynamic(move || {
            let list = rows.get();
            if list.is_empty() {
                return view()
                    .size_full()
                    .items_center()
                    .justify_center()
                    .child(
                        text(tr("compare.no_entries"))
                            .text_size(px(12.))
                            .text_color(|| theme().muted_foreground),
                    )
                    .into_element();
            }
            view()
                .flex_col()
                .w_full()
                .py_1()
                .children(
                    list.into_iter()
                        .map(|row| directory_row(split, owner, data, row)),
                )
                .into_element()
        })));
    let bottom = view()
        .flex_1()
        .w_full()
        .min_h(px(0.))
        .min_w(px(0.))
        .flex_col()
        .child(when(
            move || pair_loading.get(),
            || {
                view()
                    .flex_1()
                    .w_full()
                    .items_center()
                    .justify_center()
                    .child(
                        text(tr("compare.comparing"))
                            .text_size(px(13.))
                            .text_color(|| theme().muted_foreground),
                    )
            },
        ))
        .child(when(
            move || has_pair.get(),
            move || pair_editor(split, owner, data),
        ))
        .child(when(
            move || !pair_loading.get() && !has_pair.get(),
            || {
                view()
                    .flex_1()
                    .w_full()
                    .items_center()
                    .justify_center()
                    .child(
                        text(tr("compare.select_entry"))
                            .text_size(px(12.5))
                            .text_color(|| theme().muted_foreground),
                    )
            },
        ));
    view()
        .size_full()
        .flex_col()
        .flex_1()
        .min_w(px(0.))
        .min_h(px(0.))
        .child(headings)
        .child(summary)
        .child(tree)
        .child(bottom)
}

fn directory_row(_split: bool, owner: Owner, data: Signal<CompareTab>, row: DirRow) -> AnyElement {
    let id = if row.is_dir {
        format!("compare-dir-dir:{}", row.path)
    } else {
        format!("compare-dir-entry:{}", row.path)
    };
    let row_path = row.path.clone();
    let selected_path = row.path.clone();
    let icon_path = row.path.clone();
    let is_dir = row.is_dir;
    let content = view()
        .test_id(&id)
        .role(AccessibilityRole::TreeItem)
        .flex_1()
        .min_w(px(0.))
        .h(px(22.))
        .flex_row()
        .items_center()
        .gap_1p5()
        .pl(px(8. + row.depth as f32 * 14.))
        .pr_1()
        .rounded(px(3.))
        .bg(move || {
            let selected = !is_dir
                && data.with(|tab| {
                    tab.directory.as_ref().is_some_and(|directory| {
                        directory.selected.as_deref() == Some(selected_path.as_str())
                    })
                });
            if selected {
                theme().sidebar_primary
            } else {
                AdaptiveColor::TRANSPARENT
            }
        })
        .hover(|s| s.bg(|| theme().accent))
        .child(crate::controls::lucide_icon(
            move || {
                if is_dir {
                    if data.with(|tab| {
                        tab.directory
                            .as_ref()
                            .is_some_and(|directory| directory.collapsed.contains(&icon_path))
                    }) {
                        Lucide::Folder
                    } else {
                        Lucide::FolderOpen
                    }
                } else {
                    Lucide::FileText
                }
            },
            13.,
            || color(theme().muted_foreground),
        ))
        .child(
            text(SharedString::from(row.name.clone()))
                .flex_1()
                .min_w(px(0.))
                .truncate()
                .text_size(px(12.5))
                .text_color(move || {
                    let selected = !is_dir
                        && data.with(|tab| {
                            tab.directory.as_ref().is_some_and(|directory| {
                                directory.selected.as_deref() == Some(row_path.as_str())
                            })
                        });
                    if selected {
                        theme().sidebar_primary_foreground
                    } else {
                        theme().foreground
                    }
                }),
        );
    let content = if row.is_dir {
        let path = row.path.clone();
        content.on_press(move |_: &PressEvent| {
            data.update(|tab| {
                if let Some(directory) = &mut tab.directory
                    && !directory.collapsed.remove(&path)
                {
                    directory.collapsed.insert(path.clone());
                }
            });
        })
    } else {
        let path = row.path.clone();
        content.on_press(move |_: &PressEvent| {
            select_directory_entry(owner, data, path.clone());
        })
    };
    let mut line = view().w_full().flex_row().items_center();
    if let Some(status) = row.status {
        line = line.child(content).child(
            text(tr(status_key(status)))
                .flex_shrink_0()
                .mr_1()
                .text_size(px(10.5))
                .text_color(move || status_tone(status)),
        );
        match status {
            ComparisonStatus::LeftOnly => {
                line = line.child(sync_button(
                    owner,
                    data,
                    row.path.clone(),
                    true,
                    "compare.sync_right",
                    &format!("compare-sync-right:{}", row.path),
                ));
            }
            ComparisonStatus::RightOnly => {
                line = line.child(sync_button(
                    owner,
                    data,
                    row.path.clone(),
                    false,
                    "compare.sync_left",
                    &format!("compare-sync-left:{}", row.path),
                ));
            }
            ComparisonStatus::Modified => {
                line = line
                    .child(sync_button(
                        owner,
                        data,
                        row.path.clone(),
                        false,
                        "compare.sync_left",
                        &format!("compare-sync-left:{}", row.path),
                    ))
                    .child(sync_button(
                        owner,
                        data,
                        row.path.clone(),
                        true,
                        "compare.sync_right",
                        &format!("compare-sync-right:{}", row.path),
                    ));
            }
            ComparisonStatus::Unchanged => {}
        }
    } else {
        line = line.child(content);
    }
    line.into_element()
}

fn sync_button(
    owner: Owner,
    data: Signal<CompareTab>,
    relative: String,
    left_to_right: bool,
    label: &'static str,
    id: &str,
) -> impl IntoElement {
    button()
        .test_id(id)
        .accessibility_label(tr(label))
        .on_press(move || sync_directory_entry(owner, data, relative.clone(), left_to_right))
        .w(px(20.))
        .h(px(18.))
        .flex_shrink_0()
        .mr_1()
        .items_center()
        .justify_center()
        .rounded(px(3.))
        .border_1()
        .border_color(|| theme().border)
        .cursor_pointer()
        .bg(|| theme().popover)
        .hover(|s| s.bg(|| theme().accent))
        .child(crate::controls::lucide_icon(
            if left_to_right {
                Lucide::ArrowRight
            } else {
                Lucide::ArrowLeft
            },
            12.,
            || color(theme().foreground),
        ))
}

// ── Compatibility entry points and drag / drop ───────────────────────────

pub(crate) fn compare_modal() -> impl IntoElement {
    view()
}

#[derive(Clone, Copy)]
pub(crate) struct CompareDrag(pub u64);

pub(crate) fn dragging(value: &DragValue) -> Option<u64> {
    value.downcast_ref::<CompareDrag>().map(|drag| drag.0)
}

pub(crate) fn drop_on_group(id: u64, split: bool) {
    if split {
        store::ensure_compare_split(store::SplitDirection::Right);
    }
    move_entry_to_group(id, split);
}

pub(crate) fn drop_on_split(id: u64, direction: store::SplitDirection) {
    store::ensure_compare_split(direction);
    move_entry_to_group(id, true);
}

#[cfg(test)]
mod tests {
    use super::*;
    use open_deveco_core::{
        CoreError, CoreResult, LogRecordLevel, OutlineSymbol, ProjectInfo, ProjectService,
        ProjectTreeItem, RecentProjectRecord, ResourceEntry, ToolchainSettings,
    };
    use std::sync::Arc;

    struct DiskProject;

    impl ProjectService for DiskProject {
        fn name(&self) -> &'static str {
            "compare-disk-test"
        }
        fn detect_project(&self, root: &Path) -> CoreResult<ProjectInfo> {
            Ok(ProjectInfo {
                arkui_x: None,
                name: "open-deveco".into(),
                root: root.to_path_buf(),
                bundle_name: Some("com.opendeveco.sample".into()),
                modules: Vec::new(),
                products: Vec::new(),
                build_modes: Vec::new(),
            })
        }
        fn list_recent_projects(&self) -> CoreResult<Vec<RecentProjectRecord>> {
            Ok(Vec::new())
        }
        fn save_recent_project(&self, _: &ProjectInfo) -> CoreResult<()> {
            Ok(())
        }
        fn list_project_files(&self, _: &Path) -> CoreResult<Vec<ProjectTreeItem>> {
            Ok(Vec::new())
        }
        fn read_project_file(&self, path: &Path) -> CoreResult<String> {
            std::fs::read_to_string(path)
                .map_err(|error| CoreError::InvalidInput(error.to_string()))
        }
        fn write_project_file(&self, path: &Path, content: &str) -> CoreResult<()> {
            std::fs::write(path, content)
                .map_err(|error| CoreError::ProcessFailed(error.to_string()))
        }
        fn write_compare_file(&self, path: &Path, content: &str) -> CoreResult<()> {
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent)
                    .map_err(|error| CoreError::Internal(error.to_string()))?;
            }
            self.write_project_file(path, content)
        }
        fn compare_directories(
            &self,
            left: &Path,
            right: &Path,
        ) -> CoreResult<open_deveco_core::diff::DirectoryComparison> {
            open_deveco_core::diff::compare_directories(left, right)
        }
        fn sync_comparison_entry(&self, source: &Path, target: &Path) -> CoreResult<()> {
            open_deveco_core::diff::sync_comparison_entry(source, target)
        }
        fn rename_project_file(&self, _: &Path, _: &Path) -> CoreResult<()> {
            Ok(())
        }
        fn create_project_entry(&self, _: &Path, _: &Path, _: bool) -> CoreResult<()> {
            Ok(())
        }
        fn delete_project_entry(&self, _: &Path, _: &Path) -> CoreResult<()> {
            Ok(())
        }
        fn index_resources(&self, _: &Path) -> CoreResult<Vec<ResourceEntry>> {
            Ok(Vec::new())
        }
        fn extract_outline(&self, _: &Path, _: &str) -> CoreResult<Vec<OutlineSymbol>> {
            Ok(Vec::new())
        }
        fn load_toolchain_settings(&self) -> CoreResult<ToolchainSettings> {
            Ok(ToolchainSettings::default())
        }
        fn save_toolchain_settings(&self, _: &ToolchainSettings) -> CoreResult<()> {
            Ok(())
        }
        fn load_ui_locale(&self) -> CoreResult<Option<String>> {
            Ok(None)
        }
        fn save_ui_locale(&self, _: Option<&str>) -> CoreResult<()> {
            Ok(())
        }
        fn load_log_level(&self) -> CoreResult<Option<String>> {
            Ok(None)
        }
        fn save_log_level(&self, _: LogRecordLevel) -> CoreResult<()> {
            Ok(())
        }
        fn detect_toolchain_settings(&self) -> CoreResult<ToolchainSettings> {
            Ok(ToolchainSettings::default())
        }
        fn watch_workspace(&self, _: &Path) -> CoreResult<()> {
            Ok(())
        }
        fn take_workspace_changed(&self) -> bool {
            false
        }
        fn resolve_resource(&self, _: &Path, _: &str) -> CoreResult<Option<String>> {
            Ok(None)
        }
    }

    struct RestoreServices(open_deveco_core::AppServices);

    impl Drop for RestoreServices {
        fn drop(&mut self) {
            crate::services::set_app_services(self.0.clone());
        }
    }

    fn disk_services() -> RestoreServices {
        let services = crate::services::default_services();
        let restore = RestoreServices(services.clone());
        crate::services::set_app_services(open_deveco_core::AppServices {
            project: Arc::new(DiskProject),
            ..services
        });
        restore
    }

    #[test]
    fn read_failures_and_binary_inputs_never_become_empty_text() {
        let disk = || Source::Disk("test.bin".into());
        let err = disk()
            .read(
                |_| {
                    Err(open_deveco_core::CoreError::InvalidInput(
                        "unreadable".into(),
                    ))
                },
                "test.bin",
                "binary",
            )
            .unwrap_err();
        assert!(err.contains("test.bin") && err.contains("unreadable"));
        assert_eq!(
            disk()
                .read(|_| Ok("test\0data".into()), "test.bin", "binary")
                .unwrap_err(),
            "test.bin: binary"
        );
        assert_eq!(
            disk()
                .read(|_| Ok("\u{feff}one\r\ntwo\r".into()), "readme", "binary")
                .unwrap(),
            "one\ntwo\n"
        );
    }

    #[test]
    fn pair_options_recompute_and_apply_hunks() {
        let mut pair = PairState {
            left: SideState {
                text: "a\nb\nc\n".into(),
                baseline: "a\nb\nc\n".into(),
                ..Default::default()
            },
            right: SideState {
                text: "a\nB\nc\nd\n".into(),
                baseline: "a\nB\nc\nd\n".into(),
                ..Default::default()
            },
            ..Default::default()
        };
        pair.recompute();
        assert_eq!(pair.diff.hunks.len(), 2);
        apply_hunk_to_pair(&mut pair, 0, ApplyDirection::LeftToRight);
        assert_eq!(pair.right.text, "a\nb\nc\nd\n");
        assert!(pair.right.dirty());
    }

    fn apply_hunk_to_pair(pair: &mut PairState, index: usize, direction: ApplyDirection) {
        let hunk = pair.diff.hunks[index];
        match direction {
            ApplyDirection::LeftToRight => {
                pair.right.text =
                    apply_hunk_left_to_right(&pair.left.text, &pair.right.text, &hunk);
            }
            ApplyDirection::RightToLeft => {
                pair.left.text = apply_hunk_right_to_left(&pair.left.text, &pair.right.text, &hunk);
            }
        }
        pair.recompute();
    }

    #[test]
    fn directory_rows_filter_recursively_and_keep_ancestors() {
        let comparison = DirectoryComparison {
            left_root: "/left".into(),
            right_root: "/right".into(),
            entries: vec![
                open_deveco_core::diff::DirectoryCompareEntry {
                    relative_path: "entry/src/Main.ets".into(),
                    status: ComparisonStatus::Modified,
                    left_size: Some(1),
                    right_size: Some(2),
                },
                open_deveco_core::diff::DirectoryCompareEntry {
                    relative_path: "entry/src/Same.ets".into(),
                    status: ComparisonStatus::Unchanged,
                    left_size: Some(1),
                    right_size: Some(1),
                },
                open_deveco_core::diff::DirectoryCompareEntry {
                    relative_path: "only/left.txt".into(),
                    status: ComparisonStatus::LeftOnly,
                    left_size: Some(1),
                    right_size: None,
                },
            ],
        };
        let tab = CompareTab {
            title: "".into(),
            request: TabRequest::Directory {
                left: "/left".into(),
                right: "/right".into(),
            },
            status: Status::Ready,
            serial: 1,
            pair: None,
            directory: Some(DirectoryState {
                left_root: "/left".into(),
                right_root: "/right".into(),
                result: Some(Ok(comparison)),
                filter: DirFilter::Modified,
                ..Default::default()
            }),
        };
        let rows = directory_rows(&tab);
        let paths: Vec<_> = rows.iter().map(|row| row.path.as_str()).collect();
        assert_eq!(paths, vec!["entry", "entry/src", "entry/src/Main.ets"]);
        let mut tab = tab;
        tab.directory.as_mut().unwrap().filter = DirFilter::All;
        tab.directory
            .as_mut()
            .unwrap()
            .collapsed
            .insert("entry/src".into());
        let rows = directory_rows(&tab);
        let paths: Vec<_> = rows.iter().map(|row| row.path.as_str()).collect();
        assert_eq!(paths, vec!["entry", "entry/src", "only", "only/left.txt"]);
    }

    fn apply_root() -> PathBuf {
        std::env::temp_dir().join(format!("open-deveco-compare-apply-{}", std::process::id()))
    }

    fn active_directory_root() -> PathBuf {
        std::env::temp_dir().join(format!("open-deveco-compare-dir-{}", std::process::id()))
    }

    #[component]
    fn Compare() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        crate::plugins::initialize();
        store::seed_plugin_editor();
        crate::workbench::apply_keymap(Default::default());
        crate::workbench::bind(false);
        store::update_file_content(0, "unsaved left".into());
        store::update_file_content(1, "unsaved right".into());
        let button = |id: &'static str, label: &'static str, action: fn()| {
            nsh_base::button().test_id(id).on_press(action).child(label)
        };
        view()
            .size_full()
            .flex_col()
            .child(button("compare.open-tabs", "Open tabs", || {
                reset_workspace();
                compare_paths("active.ets".into(), "inactive.rs".into());
            }))
            .child(button("compare.open-apply", "Open apply", || {
                reset_workspace();
                let root = apply_root();
                compare_paths(root.join("left.ets"), root.join("right.ets"));
            }))
            .child(button("compare.open-dir", "Open directory", || {
                reset_workspace();
                let root = active_directory_root();
                compare_directories(root.join("left"), root.join("right"));
            }))
            .child(crate::editor::editor_pane())
    }

    #[test]
    fn edits_sync_scroll_and_apply_use_tabs() -> Result<(), String> {
        let mut config = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<Compare>());
        config.environment.os = nsh_core::platform::Os::MacOs;
        config.viewport = nsh_engine::Size::new(px(1280.), px(760.));
        let mut app = nsh_testing::Headless::start(config).unwrap();
        app.wait_for("id:compare.open-tabs")?;
        app.press("id:compare.open-tabs")?;
        app.wait_for("id:compare-editor-left")?;
        app.wait_for("id:compare-editor-right")?;
        app.wait_for("role:tab[active.ets ↔ inactive.rs]")?;
        app.press_key("x")?;
        app.wait_for("id:compare-tab-unsaved")?;
        app.press("id:compare.next")?;
        app.wait_for("1 / 1")?;
        app.press("id:compare.ignore-whitespace")?;
        app.press("id:compare.swap")?;
        app.press("id:compare.layout-unified")?;
        app.wait_for("id:compare-unified")?;
        Ok(())
    }

    #[test]
    fn applying_a_hunk_and_saving_writes_the_right_file() -> Result<(), String> {
        let restore = disk_services();
        let root = apply_root();
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let left_path = root.join("left.ets");
        let right_path = root.join("right.ets");
        std::fs::write(&left_path, "one\ntwo\nthree\n").unwrap();
        std::fs::write(&right_path, "one\nTWO\nthree\n").unwrap();
        let mut config = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<Compare>());
        config.environment.os = nsh_core::platform::Os::MacOs;
        config.viewport = nsh_engine::Size::new(px(1280.), px(760.));
        let mut app = nsh_testing::Headless::start(config).unwrap();
        app.wait_for("id:compare.open-apply")?;
        app.press("id:compare.open-apply")?;
        app.wait_for("id:compare-editor-right")?;
        app.wait_for("id:compare.apply-right-0")?;
        app.press("id:compare.apply-right-0")?;
        app.wait_for("id:compare-tab-unsaved")?;
        app.press_key("mod+s")?;
        app.wait_for_gone("id:compare-tab-unsaved", std::time::Duration::from_secs(1))?;
        assert_eq!(
            std::fs::read_to_string(&right_path).unwrap(),
            "one\ntwo\nthree\n"
        );
        drop(app);
        drop(restore);
        let _ = std::fs::remove_dir_all(root);
        Ok(())
    }

    #[test]
    fn directory_compare_filters_syncs_and_opens_file_diffs() -> Result<(), String> {
        let restore = disk_services();
        let root = active_directory_root();
        let _ = std::fs::remove_dir_all(&root);
        let left = root.join("left");
        let right = root.join("right");
        std::fs::create_dir_all(&left).unwrap();
        std::fs::create_dir_all(&right).unwrap();
        std::fs::write(left.join("main.ets"), "one\n").unwrap();
        std::fs::write(right.join("main.ets"), "two\n").unwrap();
        std::fs::write(left.join("only-left.ets"), "extra\n").unwrap();
        let mut config = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<Compare>());
        config.environment.os = nsh_core::platform::Os::MacOs;
        config.viewport = nsh_engine::Size::new(px(1280.), px(760.));
        let mut app = nsh_testing::Headless::start(config).unwrap();
        app.wait_for("id:compare.open-dir")?;
        app.press("id:compare.open-dir")?;
        app.wait_for("id:compare-dir-entry:main.ets")?;
        app.wait_for("Modified: 1")?;
        app.wait_for("Left only: 1")?;
        app.wait_for("id:compare-editor-right")?;
        app.press("id:compare.filter-left")?;
        app.wait_for("id:compare-dir-entry:only-left.ets")?;
        app.press("id:compare-sync-right:only-left.ets")?;
        app.wait_for("Left only: 0")?;
        assert_eq!(
            std::fs::read_to_string(right.join("only-left.ets")).unwrap(),
            "extra\n"
        );
        app.press("id:compare.filter-all")?;
        app.wait_for("id:compare-editor-right")?;
        drop(app);
        drop(restore);
        let _ = std::fs::remove_dir_all(root);
        Ok(())
    }
}
