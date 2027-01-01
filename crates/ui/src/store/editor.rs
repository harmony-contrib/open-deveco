use std::path::{Path, PathBuf};

use crate::services::app_services;

use super::*;

pub fn tab_language(idx: usize) -> Option<LanguageId> {
    state().with(|s| s.files.get(idx).map(|f| f.language))
}

pub fn tab_file_path(idx: usize) -> Option<PathBuf> {
    state().with(|s| s.files.get(idx).map(|f| f.full_path.clone()))
}

pub fn open_tabs() -> Vec<usize> {
    state().with(|s| {
        s.open_tabs
            .iter()
            .copied()
            .filter(|&idx| idx < s.files.len())
            .collect()
    })
}

pub(crate) fn tab_path(idx: usize) -> SharedString {
    state().with(|s| {
        s.files
            .get(idx)
            .map(|f| f.full_path.display().to_string().into())
            .unwrap_or_default()
    })
}

pub fn tab_label(idx: usize) -> SharedString {
    state().with(|s| {
        s.files
            .get(idx)
            .map(|file| file.display_name.clone())
            .unwrap_or_else(|| "Unknown".into())
    })
}

pub fn is_tab_dirty(idx: usize) -> bool {
    state().with(|s| s.files.get(idx).is_some_and(|file| file.dirty))
}

pub fn is_tab_pinned(idx: usize) -> bool {
    state().with(|s| s.files.get(idx).is_some_and(|f| f.pinned))
}

/// Whether the focused group's active tab is pinned.
pub(crate) fn is_active_tab_pinned() -> bool {
    active_file_index().is_some_and(is_tab_pinned)
}

/// Version-control state shown by editor tabs (blue modified, green added...).
pub fn tab_git_status(idx: usize) -> Option<open_deveco_core::plugin::ChangeKind> {
    super::git::status(idx)
}

/// Whether the document currently has any error diagnostic, including
/// compiler/project diagnostics outside the focused group.
pub fn tab_has_error(idx: usize) -> bool {
    let report = super::inspection::report().with(|r| r.items.clone());
    let linter = super::inspection::linter::results().with(|r| r.items.clone());
    state().with(|s| {
        let Some(file) = s.files.get(idx) else {
            return false;
        };
        let matches = |d: &Diagnostic| {
            d.severity == DiagnosticSeverity::Error
                && (d.file == file.full_path
                    || d.file.ends_with(file.path.as_str())
                    || (!d.file.as_os_str().is_empty() && file.full_path.ends_with(&d.file)))
        };
        s.native_diagnostics
            .iter()
            .chain(&s.diagnostics)
            .chain(
                s.groups
                    .group_ids()
                    .into_iter()
                    .filter_map(|id| s.groups.group(id))
                    .flat_map(|g| g.diagnostics.iter()),
            )
            .any(&matches)
            || report
                .as_ref()
                .is_some_and(|items| items.iter().any(&matches))
            || linter
                .as_ref()
                .is_some_and(|items| items.iter().any(matches))
    })
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum TabTarget {
    File(usize),
    GitPreview,
    GitReview,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct DiskConflict {
    pub(crate) path: PathBuf,
    pub(crate) label: String,
    pub(crate) memory_text: SharedString,
    pub(crate) disk_text: SharedString,
    pub(crate) error: Option<String>,
    pub(crate) notice: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct EncodingConflict {
    pub(crate) path: PathBuf,
    pub(crate) label: String,
    pub(crate) encoding: open_deveco_core::FileEncoding,
    pub(crate) snapshot: SharedString,
    pub(crate) problem: super::format::Unencodable,
}

impl EncodingConflict {
    pub(crate) fn characters_display(&self) -> String {
        self.problem.display_list(16)
    }
}

#[derive(Clone, Default)]
struct DiskSyncState {
    baselines: std::collections::HashMap<PathBuf, SharedString>,
    conflicts: std::collections::HashMap<PathBuf, SharedString>,
    dismissed_banners: std::collections::HashMap<PathBuf, SharedString>,
    dialog: Option<DiskConflict>,
    encoding_dialog: Option<EncodingConflict>,
}

fn disk_sync() -> Option<Signal<DiskSyncState>> {
    nsh_core::prelude::try_global::<()>()?;
    Some(crate::projects::local::<DiskSyncState>())
}

#[derive(Clone, Default)]
struct SyntaxOverrides(std::collections::HashMap<PathBuf, &'static str>);

fn syntax_overrides() -> Option<Signal<SyntaxOverrides>> {
    nsh_core::prelude::try_global::<()>()?;
    Some(crate::projects::local::<SyntaxOverrides>())
}

fn rename_syntax_override(old_path: &Path, new_path: PathBuf) {
    if let Some(overrides) = syntax_overrides() {
        overrides.update(|m| {
            if let Some(id) = m.0.remove(old_path) {
                m.0.insert(new_path, id);
            }
        });
    }
}

pub(crate) fn disk_conflict() -> Option<DiskConflict> {
    disk_sync().and_then(|d| d.with(|d| d.dialog.clone()))
}

pub(crate) fn disk_conflict_open() -> bool {
    disk_sync().is_some_and(|d| d.with(|d| d.dialog.is_some()))
}

pub(crate) fn close_disk_conflict() {
    if let Some(d) = disk_sync() {
        d.update(|d| d.dialog = None);
    }
}

pub(crate) fn encoding_conflict() -> Option<EncodingConflict> {
    disk_sync().and_then(|d| d.with(|d| d.encoding_dialog.clone()))
}

pub(crate) fn encoding_conflict_open() -> bool {
    disk_sync().is_some_and(|d| d.with(|d| d.encoding_dialog.is_some()))
}

pub(crate) fn cancel_encoding_conflict() {
    if let Some(d) = disk_sync() {
        d.update(|d| d.encoding_dialog = None);
    }
}

/// Retry a blocked save with UTF-8, keeping both the on-disk file and the
/// edited buffer intact until the lossless write actually succeeds.
pub(crate) fn save_encoding_conflict_as_utf8(path: &Path) {
    let Some(conflict) = encoding_conflict().filter(|c| c.path == path) else {
        cancel_encoding_conflict();
        return;
    };
    let Some(idx) =
        state().with_untracked(|s| s.files.iter().position(|f| f.full_path == conflict.path))
    else {
        cancel_encoding_conflict();
        return;
    };
    cancel_encoding_conflict();
    state().update(|s| {
        super::format::set_encoding(s, path, open_deveco_core::FileEncoding::Utf8);
    });
    write_file_inner(idx, Some(conflict.snapshot), false, false);
}

pub(crate) fn has_disk_baseline(path: &Path) -> bool {
    disk_sync().is_some_and(|d| d.with_untracked(|d| d.baselines.contains_key(path)))
}

pub(super) fn disk_baseline(path: &Path) -> Option<SharedString> {
    disk_sync().and_then(|d| d.with_untracked(|d| d.baselines.get(path).cloned()))
}

pub(crate) fn pane_disk_conflict(split: impl Into<GroupId>) -> Option<(PathBuf, SharedString)> {
    let group = split.into();
    let (path, dirty) = state().with(|s| {
        s.pane_index(group)
            .and_then(|i| s.files.get(i))
            .map(|f| (f.full_path.clone(), f.dirty))
    })?;
    if !dirty {
        return None;
    }
    disk_sync().and_then(|d| {
        d.with(|d| {
            let disk_text = d.conflicts.get(&path)?;
            if d.dismissed_banners.get(&path) == Some(disk_text) {
                return None;
            }
            Some((path, disk_text.clone()))
        })
    })
}

pub(crate) fn dismiss_disk_conflict_banner(path: &Path) {
    if let Some(d) = disk_sync() {
        d.update(|d| {
            if let Some(text) = d.conflicts.get(path).cloned() {
                d.dismissed_banners.insert(path.to_path_buf(), text);
            }
        });
    }
}

pub(super) enum DiskSyncOp {
    ClearAll,
    ClearPath(PathBuf),
    Baseline(PathBuf, SharedString),
    Conflict(PathBuf, SharedString),
    ClearConflict(PathBuf),
    Retain(std::collections::HashSet<PathBuf>),
}

#[derive(Default)]
struct DeferredTabOps {
    disk: Vec<DiskSyncOp>,
    media: Vec<(bool, PathBuf)>,
}

impl DeferredTabOps {
    fn flush(self) {
        apply_disk_sync_ops(self.disk);
        for (split, path) in self.media {
            crate::editor::media::invalidate_pane_path(split, &path);
        }
    }
}

/// Replace the complete disk baseline set in one write so session restore and
/// project switches publish a coherent baseline snapshot.
pub(super) fn replace_disk_baselines(baselines: Vec<(PathBuf, SharedString)>) {
    if let Some(d) = disk_sync() {
        d.set(DiskSyncState {
            baselines: baselines.into_iter().collect(),
            ..Default::default()
        });
    }
}

pub(super) fn apply_disk_sync_ops(ops: Vec<DiskSyncOp>) {
    if ops.is_empty() {
        return;
    }
    let Some(d) = disk_sync() else {
        return;
    };
    d.update(|d| {
        for op in ops {
            match op {
                DiskSyncOp::ClearAll => *d = DiskSyncState::default(),
                DiskSyncOp::ClearPath(path) => {
                    d.baselines.remove(&path);
                    d.conflicts.remove(&path);
                    d.dismissed_banners.remove(&path);
                    if d.dialog.as_ref().is_some_and(|c| c.path == path) {
                        d.dialog = None;
                    }
                    if d.encoding_dialog.as_ref().is_some_and(|c| c.path == path) {
                        d.encoding_dialog = None;
                    }
                }
                DiskSyncOp::Baseline(path, text) => {
                    d.baselines.insert(path.clone(), text);
                    d.conflicts.remove(&path);
                    d.dismissed_banners.remove(&path);
                    if d.dialog.as_ref().is_some_and(|c| c.path == path) {
                        d.dialog = None;
                    }
                }
                DiskSyncOp::Conflict(path, disk_text) => {
                    if d.conflicts.get(&path) != Some(&disk_text) {
                        d.dismissed_banners.remove(&path);
                        d.conflicts.insert(path, disk_text);
                    }
                }
                DiskSyncOp::ClearConflict(path) => {
                    d.conflicts.remove(&path);
                    d.dismissed_banners.remove(&path);
                }
                DiskSyncOp::Retain(keep) => {
                    d.baselines.retain(|path, _| keep.contains(path));
                    d.conflicts.retain(|path, _| keep.contains(path));
                    d.dismissed_banners.retain(|path, _| keep.contains(path));
                    if d.dialog.as_ref().is_some_and(|c| !keep.contains(&c.path)) {
                        d.dialog = None;
                    }
                    if d.encoding_dialog
                        .as_ref()
                        .is_some_and(|c| !keep.contains(&c.path))
                    {
                        d.encoding_dialog = None;
                    }
                }
            }
        }
    });
}

pub(super) fn clear_disk_sync() {
    apply_disk_sync_ops(vec![DiskSyncOp::ClearAll]);
}

pub(super) fn record_disk_baseline(path: PathBuf, text: SharedString) {
    apply_disk_sync_ops(vec![DiskSyncOp::Baseline(path, text)]);
}

fn record_disk_conflict(path: PathBuf, disk_text: SharedString) {
    apply_disk_sync_ops(vec![DiskSyncOp::Conflict(path, disk_text)]);
}

pub(super) fn clear_disk_path(path: &Path) {
    apply_disk_sync_ops(vec![DiskSyncOp::ClearPath(path.to_path_buf())]);
}

pub(super) fn retained_disk_paths(s: &IdeState) -> std::collections::HashSet<PathBuf> {
    s.open_tabs
        .iter()
        .filter_map(|&idx| s.files.get(idx).map(|f| f.full_path.clone()))
        .collect()
}

pub(super) fn read_disk_text_with_encoding(
    services: &open_deveco_core::AppServices,
    encoding: open_deveco_core::FileEncoding,
    path: &Path,
) -> open_deveco_core::CoreResult<String> {
    super::format::read_text_with_encoding(services.project.as_ref(), encoding, path)
}

pub(super) fn apply_disk_reload(
    s: &mut IdeState,
    services: &open_deveco_core::AppServices,
    idx: usize,
    disk_text: String,
    disk_ops: &mut Vec<DiskSyncOp>,
) -> Option<super::debug::BreakpointEditSync> {
    let path = s.files.get(idx)?.full_path.clone();
    let disk_encoding = super::format::disk_encoding_for(s, &path);
    let file = s.files.get_mut(idx)?;
    let language = file.language;
    let prev = file.content.clone();
    let next_shared: SharedString = disk_text.clone().into();
    file.content = Some(next_shared.clone());
    file.dirty = false;
    super::format::discard_pending_encoding(&mut s.formats, &path);
    super::format::record_disk_encoding(&mut s.formats, &path, disk_encoding);
    let media =
        open_deveco_core::MediaKind::from_path(&path).is_some() || analysis::is_package(&path);
    if !media && let Err(err) = services.lsp.change_document(&path, language, &disk_text) {
        log::warn!("LSP document reload ({}): {err}", path.display());
    }
    if s.plugin_undo
        .as_ref()
        .is_some_and(|undo| undo.contains(&path))
    {
        s.plugin_undo = None;
    }
    disk_ops.push(DiskSyncOp::Baseline(path.clone(), next_shared));
    prev.and_then(|old| {
        super::debug::migrate_breakpoints_on_edit(s, &path, &old, &disk_text, false)
    })
}

pub(super) fn reconcile_disk_file(
    s: &mut IdeState,
    services: &open_deveco_core::AppServices,
    idx: usize,
    disk_text: String,
    disk_ops: &mut Vec<DiskSyncOp>,
) -> (bool, Option<super::debug::BreakpointEditSync>) {
    let Some(file) = s.files.get(idx) else {
        return (false, None);
    };
    if !super::format::is_text(&file.full_path) || analysis::is_package(&file.full_path) {
        return (false, None);
    }
    let path = file.full_path.clone();
    let Some(baseline) =
        disk_sync().and_then(|d| d.with_untracked(|d| d.baselines.get(&path).cloned()))
    else {
        return (false, None);
    };
    if disk_text == baseline.as_str() {
        disk_ops.push(DiskSyncOp::ClearConflict(path));
        return (false, None);
    }
    if !file.dirty {
        return (
            true,
            apply_disk_reload(s, services, idx, disk_text, disk_ops),
        );
    }
    if file.content.as_deref() == Some(disk_text.as_str()) {
        if !super::format::has_pending_encoding(&s.formats, &path)
            && let Some(f) = s.files.get_mut(idx)
        {
            f.dirty = false;
        }
        disk_ops.push(DiskSyncOp::Baseline(path, disk_text.into()));
        return (false, None);
    }
    disk_ops.push(DiskSyncOp::Conflict(path, disk_text.into()));
    (false, None)
}

fn prepare_save_conflict(idx: usize, requested: Option<&SharedString>) -> Option<DiskConflict> {
    let services = app_services();
    let (full_path, label, encoding, baseline, memory_text) = state().with_untracked(|s| {
        let file = s.files.get(idx)?;
        if analysis::is_package(&file.full_path)
            || super::tree_view::readonly(s, &file.full_path)
            || open_deveco_core::MediaKind::from_path(&file.full_path)
                == Some(open_deveco_core::MediaKind::Raster)
        {
            return None;
        }
        let content = file.content.as_ref()?;
        let baseline = disk_sync()
            .and_then(|d| d.with_untracked(|d| d.baselines.get(&file.full_path).cloned()))?;
        let memory_text = requested.cloned().unwrap_or_else(|| content.clone());
        Some((
            file.full_path.clone(),
            file.path.to_string(),
            super::format::disk_encoding_for(s, &file.full_path),
            baseline,
            memory_text,
        ))
    })?;
    let Ok(disk_text) = read_disk_text_with_encoding(&services, encoding, &full_path) else {
        return None;
    };
    if disk_text == baseline.as_str() || disk_text == memory_text.as_str() {
        return None;
    }
    let disk_shared: SharedString = disk_text.into();
    record_disk_conflict(full_path.clone(), disk_shared.clone());
    let conflict = DiskConflict {
        path: full_path,
        label,
        memory_text,
        disk_text: disk_shared,
        error: None,
        notice: None,
    };
    if let Some(d) = disk_sync() {
        d.update(|d| d.dialog = Some(conflict.clone()));
    }
    Some(conflict)
}

pub(crate) fn resolve_disk_conflict_reload(path: &Path) {
    let services = app_services();
    let encoding = state().with_untracked(|s| super::format::disk_encoding_for(s, path));
    let disk_text = match read_disk_text_with_encoding(&services, encoding, path) {
        Ok(text) => text,
        Err(err) => {
            let message = err.to_string();
            if let Some(d) = disk_sync() {
                d.update(|d| {
                    if let Some(dialog) = d.dialog.as_mut()
                        && dialog.path == path
                    {
                        dialog.error = Some(message.clone());
                    }
                });
            }
            set_status_custom(message);
            return;
        }
    };
    let mut bp_sync = None;
    let mut reloaded_label = None;
    let mut disk_ops = Vec::new();
    state().update(|s| {
        let Some(idx) = s.files.iter().position(|f| f.full_path == path) else {
            disk_ops.push(DiskSyncOp::ClearPath(path.to_path_buf()));
            return;
        };
        reloaded_label = Some(s.files[idx].path.clone());
        bp_sync = apply_disk_reload(s, &services, idx, disk_text, &mut disk_ops);
        if s.open_tabs.contains(&idx) {
            refresh_active_lsp_analysis(&services, s);
        }
        if let Some(rel) = &reloaded_label {
            let msg = format!("{}{rel}", nsh_core::t!("editor.conflict.reloaded"));
            s.status_message = StatusText::Custom(msg.clone().into());
            push_log(s, format!("[fs] {msg}"));
        }
    });
    apply_disk_sync_ops(disk_ops);
    super::debug::apply_breakpoint_edit_sync(bp_sync);
    crate::projects::after_render(|| crate::plugins::EditorTarget::active().focus_source());
}

pub(crate) fn resolve_disk_conflict_overwrite(path: &Path) {
    let services = app_services();
    let modal_info = disk_sync().and_then(|d| {
        d.with_untracked(|d| {
            d.dialog
                .as_ref()
                .filter(|c| c.path == path)
                .map(|c| (c.memory_text.clone(), c.disk_text.clone()))
                .or_else(|| {
                    d.conflicts
                        .get(path)
                        .map(|disk| (SharedString::default(), disk.clone()))
                })
        })
    });
    let Some((idx, label, memory_text, encoding, expected_disk)) = state().with_untracked(|s| {
        let idx = s.files.iter().position(|f| f.full_path == path)?;
        let file = &s.files[idx];
        let encoding = super::format::disk_encoding_for(s, path);
        let memory = modal_info
            .as_ref()
            .filter(|(m, _)| !m.is_empty() || file.content.is_none())
            .map(|(m, _)| m.clone())
            .or_else(|| file.content.clone())?;
        let expected = modal_info.map(|(_, d)| d);
        Some((idx, file.path.to_string(), memory, encoding, expected))
    }) else {
        close_disk_conflict();
        return;
    };
    if let Some(expected) = expected_disk
        && let Ok(fresh_disk) = read_disk_text_with_encoding(&services, encoding, path)
        && fresh_disk != expected.as_str()
        && fresh_disk != memory_text.as_str()
    {
        let fresh_shared: SharedString = fresh_disk.into();
        record_disk_conflict(path.to_path_buf(), fresh_shared.clone());
        if let Some(d) = disk_sync() {
            d.update(|d| {
                let notice = Some(nsh_core::t!("editor.conflict.updated").to_string());
                if let Some(dialog) = d.dialog.as_mut()
                    && dialog.path == path
                {
                    dialog.disk_text = fresh_shared.clone();
                    dialog.notice = notice;
                    dialog.error = None;
                } else {
                    d.dialog = Some(DiskConflict {
                        path: path.to_path_buf(),
                        label,
                        memory_text,
                        disk_text: fresh_shared.clone(),
                        error: None,
                        notice,
                    });
                }
            });
        }
        return;
    }
    let ok = write_file_inner(idx, Some(memory_text.clone()), true, true);
    if ok {
        if let Some(d) = disk_sync() {
            d.update(|d| {
                d.conflicts.remove(path);
                d.dismissed_banners.remove(path);
                if d.dialog.as_ref().is_some_and(|c| c.path == path) {
                    d.dialog = None;
                }
            });
        }
        crate::projects::after_render(|| crate::plugins::EditorTarget::active().focus_source());
    } else if !encoding_conflict_open() {
        let err = status_message().to_string();
        if let Some(d) = disk_sync() {
            d.update(|d| {
                if let Some(dialog) = d.dialog.as_mut()
                    && dialog.path == path
                {
                    dialog.error = Some(err);
                }
            });
        }
    }
}

pub(crate) fn open_disk_conflict_compare(path: &Path) {
    let services = app_services();
    let (memory_text, encoding, fallback_disk) = state().with_untracked(|s| {
        let file = s.files.iter().find(|f| f.full_path == path);
        let mem = disk_sync()
            .and_then(|d| {
                d.with_untracked(|d| {
                    d.dialog
                        .as_ref()
                        .filter(|c| c.path == path)
                        .map(|c| c.memory_text.to_string())
                })
            })
            .or_else(|| {
                file.and_then(|f| f.content.as_ref())
                    .map(ToString::to_string)
            })
            .unwrap_or_default();
        let disk = disk_sync()
            .and_then(|d| {
                d.with_untracked(|d| {
                    d.dialog
                        .as_ref()
                        .filter(|c| c.path == path)
                        .map(|c| c.disk_text.to_string())
                        .or_else(|| d.conflicts.get(path).map(ToString::to_string))
                })
            })
            .unwrap_or_default();
        (mem, super::format::disk_encoding_for(s, path), disk)
    });
    let disk_text =
        read_disk_text_with_encoding(&services, encoding, path).unwrap_or(fallback_disk);
    close_disk_conflict();
    crate::editor::compare::compare_memory_with_disk(path.to_path_buf(), memory_text, disk_text);
}

pub(crate) fn can_close_target_other_tabs(split: impl Into<GroupId>, target: TabTarget) -> bool {
    let group = split.into();
    let git = crate::plugins::vcs::diff_tabs::group_tabs(group.legacy_split());
    state().with(|s| can_close_batch(s, group, git, Closing::Others, Some(target)))
}

pub(crate) fn can_close_target_side_tabs(
    split: impl Into<GroupId>,
    target: TabTarget,
    left: bool,
) -> bool {
    let group = split.into();
    let git = crate::plugins::vcs::diff_tabs::group_tabs(group.legacy_split());
    let mode = if left { Closing::Left } else { Closing::Right };
    state().with(|s| can_close_batch(s, group, git, mode, Some(target)))
}

pub fn can_close_all_tabs(split: impl Into<GroupId>) -> bool {
    let group = split.into();
    let git = crate::plugins::vcs::diff_tabs::group_tabs(group.legacy_split());
    state().with(|s| can_close_batch(s, group, git, Closing::All, None))
}

pub fn can_close_unmodified_tabs(split: impl Into<GroupId>) -> bool {
    let group = split.into();
    state().with(|s| {
        s.group_tabs(group)
            .iter()
            .any(|&idx| s.files.get(idx).is_some_and(|f| !f.dirty && !f.pinned))
    })
}

pub fn can_close_read_only_tabs(split: impl Into<GroupId>) -> bool {
    let group = split.into();
    state().with(|s| {
        s.group_tabs(group).iter().any(|&idx| {
            s.files
                .get(idx)
                .is_some_and(|f| !f.dirty && !f.pinned && super::format::read_only(s, f))
        })
    })
}

pub(crate) fn pane_document(split: impl Into<GroupId>) -> Vec<(SharedString, u64)> {
    let group = split.into();
    state().with(|s| {
        s.pane_index(group)
            .and_then(|index| s.files.get(index))
            .map(|f| (f.path.clone(), s.binding_revision))
            .into_iter()
            .collect()
    })
}

pub(crate) fn focus_binding() -> bool {
    state().with_untracked(|s| s.binding_revision != 0 && s.pending_jump.is_some())
}
pub fn active_file_index() -> Option<usize> {
    state().with(|s| s.active_file_index)
}

#[cfg(test)]
pub fn active_file_path() -> Option<PathBuf> {
    state().with(|s| {
        s.active_file_index
            .and_then(|idx| s.files.get(idx))
            .map(|f| f.full_path.clone())
    })
}

pub(crate) fn pane_path(split: impl Into<GroupId>) -> Option<PathBuf> {
    let group = split.into();
    state().with(|s| {
        s.pane_index(group)
            .and_then(|i| s.files.get(i))
            .map(|f| f.full_path.clone())
    })
}
pub(crate) fn pane_content(split: impl Into<GroupId>) -> SharedString {
    let group = split.into();
    state().with(|s| {
        s.pane_index(group)
            .and_then(|i| s.files.get(i))
            .and_then(|f| f.content.clone())
            .unwrap_or_default()
    })
}
#[derive(Clone, Default)]
struct PaneScrollOffsets(std::collections::HashMap<(GroupId, PathBuf), (f32, f32)>);

/// Returns the last recorded scroll offset for a group's file, if any.
pub(crate) fn pane_scroll_offset(group: GroupId, path: &Path) -> Option<(f32, f32)> {
    crate::projects::local::<PaneScrollOffsets>()
        .with_untracked(|offsets| offsets.0.get(&(group, path.to_path_buf())).copied())
}

/// Records a group's editor scroll offset for restoration after remounts.
pub(crate) fn set_pane_scroll_offset(group: GroupId, path: PathBuf, x: f32, y: f32) {
    let slot = crate::projects::local::<PaneScrollOffsets>();
    let next = (x, y);
    if slot.with_untracked(|offsets| {
        offsets
            .0
            .get(&(group, path.clone()))
            .is_some_and(|current| *current == next)
    }) {
        return;
    }
    slot.update(|offsets| {
        offsets.0.insert((group, path), next);
    });
}

/// 0-based caret owned by a group, used to restore selection on remount.
pub(crate) fn pane_cursor(split: impl Into<GroupId>) -> (u32, u32) {
    let group = split.into();
    state().with(|s| {
        if group == s.groups.focused {
            (s.cursor_line, s.cursor_column)
        } else {
            s.groups.group(group).map(|g| g.cursor).unwrap_or((0, 0))
        }
    })
}

pub(crate) fn pane_language(split: impl Into<GroupId>) -> SharedString {
    let group = split.into();
    state().with(|s| {
        s.pane_index(group)
            .and_then(|i| s.files.get(i))
            .map(|file| editor_language(s, file))
            .unwrap_or_else(|| "plaintext".into())
    })
}

pub fn active_content() -> SharedString {
    state().with(|s| {
        s.active_file_index
            .and_then(|idx| s.files.get(idx))
            .and_then(|f| f.content.clone())
            .unwrap_or_default()
    })
}

fn editor_language(s: &IdeState, file: &FileEntry) -> SharedString {
    resolve_editor_mode(s, file).0
}

pub(super) fn resolve_editor_mode(s: &IdeState, file: &FileEntry) -> (SharedString, SharedString) {
    if let Some(mode) = s.formats.get(&file.full_path).and_then(|o| o.language) {
        if let Some(syntax_id) = syntax_overrides()
            .and_then(|overrides| overrides.with(|m| m.0.get(&file.full_path).copied()))
        {
            return (syntax_id.into(), syntax_label(syntax_id).into());
        }
        if mode == LanguageId::Plugin {
            return resolve_auto_mode(&file.full_path, LanguageId::Plugin);
        }
        let (syntax_id, label) = syntax_mode_for_language_id(mode);
        return (syntax_id.into(), label.into());
    }
    if let Some(configured) = configured_language(&file.full_path, &s.preferences) {
        if configured == LanguageId::Plugin {
            return resolve_auto_mode(&file.full_path, LanguageId::Plugin);
        }
        let (syntax_id, label) = syntax_mode_for_language_id(configured);
        return (syntax_id.into(), label.into());
    }
    resolve_auto_mode_with_content(&file.full_path, file.language, file.content.as_deref())
}

fn resolve_auto_mode(path: &Path, language: LanguageId) -> (SharedString, SharedString) {
    resolve_auto_mode_with_content(path, language, None)
}

fn resolve_auto_mode_with_content(
    path: &Path,
    language: LanguageId,
    content: Option<&str>,
) -> (SharedString, SharedString) {
    let text = content.unwrap_or_default();
    let (syntax_name, plugin_label) =
        crate::highlighter::editor_mode_for_content(path, text, language);
    let label = plugin_label
        .map(SharedString::from)
        .unwrap_or_else(|| syntax_label(syntax_name).into());
    (syntax_name.into(), label)
}

/// Resolve a configured file-type association by name.
pub(crate) fn language_from_setting(name: &str) -> Option<LanguageId> {
    LanguageId::from_setting_name(name)
}

fn configured_language(path: &Path, prefs: &super::IdePreferences) -> Option<LanguageId> {
    let ext = path.extension().and_then(|ext| ext.to_str())?;
    let rule = prefs.editor_options.file_types.iter().find(|rule| {
        let extension = open_deveco_core::model::normalized_file_type_extension(&rule.extension);
        open_deveco_core::model::valid_file_type_extension(&extension)
            && extension.eq_ignore_ascii_case(ext)
    })?;
    language_from_setting(&rule.language)
}

/// Resolve the language when preferences and the plugin catalog were already captured.
pub(crate) fn language_for_prefs_with(
    path: &Path,
    prefs: &super::IdePreferences,
    catalog: &open_deveco_core::plugin::Catalog,
) -> LanguageId {
    configured_language(path, prefs).unwrap_or_else(|| LanguageId::from_path(path, catalog))
}

/// Resolve the language when preferences were already borrowed from state.
pub(crate) fn language_for_prefs(path: &Path, prefs: &super::IdePreferences) -> LanguageId {
    language_for_prefs_with(path, prefs, &app_services().plugins.catalog())
}

/// File Types associations take precedence over built-in/plugin detection.
pub(crate) fn language_for_path(path: &Path) -> LanguageId {
    if let Some(language) = super::editor_pref(|p| configured_language(path, p)) {
        return language;
    }
    LanguageId::from_path(path, &app_services().plugins.catalog())
}

pub fn plugin_language_id(name: &str) -> String {
    let path = Path::new(name);
    let catalog = app_services().plugins.catalog();
    match language_for_path(path) {
        LanguageId::ArkTs => "arkts",
        LanguageId::Hml => "hml",
        LanguageId::Css => "css",
        LanguageId::TypeScript => "typescript",
        LanguageId::Json5 => "json5",
        LanguageId::Cpp => "cpp",
        LanguageId::Cangjie => "cangjie",
        LanguageId::Rust => "rust",
        LanguageId::Idl => "idl",
        LanguageId::CMake => "cmake",
        LanguageId::Taihe => "taihe",
        LanguageId::PlainText => "plaintext",
        LanguageId::Plugin => {
            return catalog
                .language_for_path(path)
                .map(|l| l.id.clone())
                .unwrap_or_default();
        }
    }
    .to_owned()
}

/// Rebind open files, inactive tabs and the explorer without recreating buffers.
pub fn refresh_plugin_languages() {
    let services = app_services();
    let catalog = services.plugins.catalog();
    crate::highlighter::register_plugin_languages(&catalog);
    state().update(|s| {
        s.plugin_preview = None;
        s.refactor_preview = None;
        s.undo_prompt = None;
        s.show_workspace_symbol_modal = false;
        s.workspace_symbol_results.clear();
        s.workspace_symbol_status = lsp::WorkspaceSymbolStatus::Idle;
        let prefs = s.preferences.clone();
        for file in &mut s.files {
            let manual = s
                .formats
                .get(&file.full_path)
                .and_then(|o| o.language)
                .is_some();
            if !manual && matches!(file.language, LanguageId::Plugin | LanguageId::PlainText) {
                file.language = language_for_prefs(&file.full_path, &prefs);
            }
        }
        for node in &mut s.tree_nodes {
            if let Some(file) = node.file_index.and_then(|idx| s.files.get(idx)) {
                node.language = (file.language != LanguageId::PlainText).then_some(file.language);
            }
        }
        super::tree_view::changed(s);
        // Auxiliary providers may serve native languages too.
        if s.active_file_index.is_some() {
            s.code_actions.clear();
            s.binding_edit = None;
            s.showing_actions = false;
            s.signature_help = None;
            s.reference_workspace.clear();
            s.reference_results.clear();
            refresh_active_lsp_analysis(&services, s);
        }
    });
    super::lsp::update_plugin_inventory();
}

/// Re-resolve File Types associations for open and indexed files after the
/// saved preferences change. Manual per-file language overrides win, and
/// buffers, cursors, dirty state and undo history are preserved.
pub(crate) fn refresh_file_type_languages() {
    let services = app_services();
    let catalog = services.plugins.catalog();
    let prefs = state().with_untracked(|s| s.preferences.clone());
    let mut changed = false;
    state().update(|s| {
        let mut documents = Vec::new();
        let mut active_changed = false;
        for index in 0..s.files.len() {
            let path = s.files[index].full_path.clone();
            if s.formats
                .get(&path)
                .and_then(|options| options.language)
                .is_some()
            {
                continue;
            }
            let next = language_for_prefs_with(&path, &prefs, &catalog);
            let previous = s.files[index].language;
            if previous == next {
                continue;
            }
            let content = s.files[index].content.clone();
            s.files[index].language = next;
            changed = true;
            if s.active_file_index == Some(index) {
                active_changed = true;
            }
            if open_deveco_core::MediaKind::from_path(&path).is_none()
                && !analysis::is_package(&path)
                && let Some(body) = content
            {
                documents.push((path, next, body));
            }
        }
        if !changed {
            return;
        }
        for node in &mut s.tree_nodes {
            if let Some(file) = node.file_index.and_then(|idx| s.files.get(idx)) {
                node.language = (file.language != LanguageId::PlainText).then_some(file.language);
            }
        }
        super::tree_view::changed(s);
        for (path, language, body) in documents {
            if let Err(error) = services.lsp.close_document(&path) {
                log::warn!(
                    "LSP close after File Types change {}: {error}",
                    path.display()
                );
            }
            if let Err(error) = services.lsp.open_document(&path, language, &body) {
                log::warn!(
                    "LSP open after File Types change {}: {error}",
                    path.display()
                );
            }
        }
        if active_changed && s.active_file_index.is_some() {
            s.code_actions.clear();
            s.binding_edit = None;
            s.showing_actions = false;
            s.signature_help = None;
            s.reference_workspace.clear();
            s.reference_results.clear();
            refresh_active_lsp_analysis(&services, s);
        }
    });
    if changed {
        super::lsp::update_plugin_inventory();
    }
}

pub fn split_mode() -> Option<SplitDirection> {
    state().with(|s| {
        s.groups
            .root_axis()
            .map(SplitAxis::direction)
            .or(s.split_mode)
    })
}

/// Number of physical editor groups currently visible in the split tree.
pub fn editor_group_count() -> usize {
    state().with(|s| s.groups.leaf_count())
}

pub fn rename_target() -> Option<usize> {
    state().with(|s| s.rename_target)
}

pub fn rename_draft() -> String {
    state().with(|s| s.rename_draft.clone())
}

pub fn rename_error() -> Option<SharedString> {
    state().with(|s| s.rename_error.clone())
}

pub(crate) const SYNTAX_LANGUAGES: [(&str, &str); 25] = [
    ("arkts", "ArkTS"),
    ("typescript", "TypeScript"),
    ("javascript", "JavaScript"),
    ("tsx", "TSX"),
    ("jsx", "JSX"),
    ("hml", "HML"),
    ("css", "CSS"),
    ("html", "HTML"),
    ("json5", "JSON5"),
    ("json", "JSON"),
    ("c", "C"),
    ("cpp", "C++"),
    ("cangjie", "Cangjie"),
    ("rust", "Rust"),
    ("idl", "IDL"),
    ("taihe", "Taihe"),
    ("cmake", "CMake"),
    ("python", "Python"),
    ("go", "Go"),
    ("java", "Java"),
    ("bash", "Shell"),
    ("yaml", "YAML"),
    ("toml", "TOML"),
    ("markdown", "Markdown"),
    ("plaintext", "Plain"),
];

pub(crate) fn syntax_label(syntax_id: &str) -> &'static str {
    SYNTAX_LANGUAGES
        .iter()
        .find(|(id, _)| *id == syntax_id)
        .map(|(_, label)| *label)
        .unwrap_or("Plain")
}

fn syntax_mode_for_language_id(language: LanguageId) -> (&'static str, &'static str) {
    let id = match language {
        LanguageId::ArkTs => "arkts",
        LanguageId::TypeScript => "typescript",
        LanguageId::Hml => "hml",
        LanguageId::Css => "css",
        LanguageId::Cpp => "cpp",
        LanguageId::Rust => "rust",
        LanguageId::Idl => "idl",
        LanguageId::CMake => "cmake",
        LanguageId::Taihe => "taihe",
        LanguageId::Json5 => "json5",
        LanguageId::Cangjie => "cangjie",
        _ => "plaintext",
    };
    (id, syntax_label(id))
}

fn language_id_for_syntax(syntax_id: &str) -> LanguageId {
    match syntax_id {
        "arkts" => LanguageId::ArkTs,
        "typescript" | "tsx" | "javascript" | "jsx" => LanguageId::TypeScript,
        "hml" => LanguageId::Hml,
        "css" => LanguageId::Css,
        "c" | "cpp" => LanguageId::Cpp,
        "rust" => LanguageId::Rust,
        "idl" => LanguageId::Idl,
        "cmake" => LanguageId::CMake,
        "taihe" => LanguageId::Taihe,
        "json" | "json5" => LanguageId::Json5,
        "cangjie" => LanguageId::Cangjie,
        _ => LanguageId::PlainText,
    }
}

pub fn active_language_label() -> SharedString {
    state().with(|s| {
        let Some(file) = s
            .pane_index(s.groups.focused)
            .or(s.active_file_index)
            .and_then(|i| s.files.get(i))
        else {
            return "Plain".into();
        };
        resolve_editor_mode(s, file).1
    })
}

#[cfg(test)]
pub fn set_language(language: Option<LanguageId>) {
    set_language_inner(language, None);
}

pub(crate) fn set_language_mode(syntax_id: Option<&'static str>) {
    set_language_inner(syntax_id.map(language_id_for_syntax), syntax_id);
}

fn set_language_inner(language: Option<LanguageId>, syntax_override: Option<&'static str>) {
    let services = app_services();
    nsh_core::prelude::batch(|| {
        let mut override_update: Option<(PathBuf, Option<&'static str>, Vec<PathBuf>)> = None;
        state().update(|s| {
            let Some(idx) = s.pane_index(s.groups.focused).or(s.active_file_index) else {
                return;
            };
            let Some(file) = s.files.get_mut(idx) else {
                return;
            };
            if !super::format::is_text(&file.full_path) {
                return;
            }
            let next =
                language.unwrap_or_else(|| language_for_prefs(&file.full_path, &s.preferences));
            if file.language != next
                && let Some(body) = &file.content
            {
                if let Err(err) = services.lsp.close_document(&file.full_path) {
                    s.status_message = StatusText::Custom(err.to_string().into());
                    return;
                }
                if let Err(err) = services.lsp.open_document(&file.full_path, next, body) {
                    if let Err(restore) =
                        services
                            .lsp
                            .open_document(&file.full_path, file.language, body)
                    {
                        log::warn!("Restoring editor language after failed change: {restore}");
                    }
                    s.status_message = StatusText::Custom(err.to_string().into());
                    return;
                }
            }
            s.formats
                .entry(file.full_path.clone())
                .or_default()
                .language = language;
            let path = file.full_path.clone();
            file.language = next;
            for n in &mut s.tree_nodes {
                if n.file_index == Some(idx) {
                    n.language = (next != LanguageId::PlainText).then_some(next);
                }
            }
            super::tree_view::changed(s);
            s.signature_help = None;
            refresh_active_lsp_analysis(&services, s);
            let active_override_paths = s
                .formats
                .iter()
                .filter(|(_, o)| o.language.is_some())
                .map(|(p, _)| p.clone())
                .collect();
            override_update = Some((path, syntax_override, active_override_paths));
        });
        if let Some((path, next_syntax, active_paths)) = override_update
            && let Some(overrides) = syntax_overrides()
        {
            overrides.update(|m| {
                m.0.retain(|existing, _| active_paths.contains(existing));
                if let Some(id) = next_syntax {
                    m.0.insert(path, id);
                } else {
                    m.0.remove(&path);
                }
            });
        }
    });
}

/// Temporary narrow layout. Do not write collapsed panes to the desktop session.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum CompactPane {
    Editor,
    Left,
    Right,
}

pub(crate) fn compact_workspace(compact: bool) {
    if state().with(|s| s.compact_pane.is_some()) != compact {
        state().update(|s| s.compact_pane = compact.then_some(CompactPane::Editor));
    }
}

impl IdeState {
    fn dismiss_side(&mut self) -> bool {
        if let Some(pane) = &mut self.compact_pane {
            *pane = CompactPane::Editor;
            true
        } else {
            false
        }
    }
}

pub use super::dock::{
    active_bottom_tab, active_left_tab, active_right_tab, select_bottom_stripe_tab,
    select_left_stripe_tab, select_right_stripe_tab, show_bottom_panel, show_left_sidebar,
    show_right_panel, toggle_bottom_panel, toggle_left_sidebar, toggle_right_panel,
};

pub(crate) fn lite_companion() -> Option<usize> {
    state().with(|s| {
        let path = &s.files.get(s.active_file_index?)?.full_path;
        let order = ["hml", "css", "js", "ts"];
        let extension = path.extension()?.to_str()?;
        let current = order.iter().position(|&ext| ext == extension)?;
        let mut indices = [None; 4];
        for (i, f) in s.files.iter().enumerate() {
            if f.full_path.parent() == path.parent()
                && f.full_path.file_stem() == path.file_stem()
                && let Some(index) = order
                    .iter()
                    .position(|&ext| f.full_path.extension().and_then(|e| e.to_str()) == Some(ext))
            {
                indices[index] = Some(i);
            }
        }
        indices[0]?;
        (1..order.len()).find_map(|n| indices[(current + n) % order.len()])
    })
}

pub(crate) fn open_lite_companion() {
    if let Some(index) = lite_companion() {
        select_file(index)
    }
}

fn resolve_tab_group(s: &IdeState, index: usize) -> Option<GroupId> {
    if !s.open_tabs.contains(&index) {
        return None;
    }
    let focused = s.groups.focused;
    if s.groups.contains(focused, index) {
        return Some(focused);
    }
    s.groups
        .group_ids()
        .into_iter()
        .find(|&id| id != focused && s.groups.contains(id, index))
}

pub fn select_file(index: usize) {
    select(index, true);
}

pub(crate) fn select_open_tab(index: usize) {
    select_with(index, true, true);
}

pub(super) fn select(index: usize, record: bool) {
    select_with(index, record, false);
}

fn select_with(index: usize, record: bool, focus_owner: bool) {
    let (target_group, target_pane_file) = state().with_untracked(|s| {
        let group = if focus_owner {
            resolve_tab_group(s, index).unwrap_or(s.groups.focused)
        } else {
            s.groups.focused
        };
        (group, s.pane_index(group))
    });
    if target_pane_file != Some(index) && !crate::editor::manifest::apply_if_open() {
        return;
    }
    let target_split = target_group.legacy_split();
    crate::plugins::vcs::diff_tabs::source(target_split);
    crate::windows::resources::string_tabs::source(target_split);
    crate::editor::compare::source(target_split);
    if let Some(path) = state().with_untracked(|s| {
        let file = &s.files.get(index)?.full_path;
        file.extension()?
            .eq_ignore_ascii_case("arkli")
            .then(|| file.clone())
    }) {
        crate::panels::inspector::open_archive(path);
        return;
    }
    let services = app_services();
    let pre_check = state().with_untracked(|s| {
        let entry = s.files.get(index)?;
        if analysis::is_package(&entry.full_path)
            || open_deveco_core::MediaKind::from_path(&entry.full_path)
                == Some(open_deveco_core::MediaKind::Raster)
            || !super::format::is_text(&entry.full_path)
        {
            return None;
        }
        let needs_load = entry.content.is_none()
            || (!s.open_tabs.contains(&index)
                && !entry.dirty
                && super::lsp::plugin_target(entry, &services.plugins.catalog()));
        if !needs_load && !has_disk_baseline(&entry.full_path) {
            return None;
        }
        Some((
            entry.full_path.clone(),
            super::format::disk_encoding_for(s, &entry.full_path),
            needs_load,
        ))
    });
    let pre_disk = pre_check.as_ref().map(|(path, encoding, _)| {
        (
            path.clone(),
            read_disk_text_with_encoding(&services, *encoding, path),
        )
    });
    let mut bp_sync = None;
    let mut deferred = DeferredTabOps::default();
    state().update(|s| {
        if index < s.files.len() {
            s.workspace_files_interacted = true;
        }
        s.dismiss_side();
        let fallback_encoding = s
            .files
            .get(index)
            .map(|entry| super::format::disk_encoding_for(s, &entry.full_path))
            .unwrap_or(open_deveco_core::FileEncoding::Utf8);
        let (full_path, rel_path, language, loaded_text, media) = {
            let Some(entry) = s.files.get_mut(index) else {
                return;
            };
            if analysis::is_package(&entry.full_path) {
                let target_group = if focus_owner {
                    resolve_tab_group(s, index).unwrap_or(s.groups.focused)
                } else {
                    s.groups.focused
                };
                if s.groups.focused != target_group {
                    s.change_group(target_group);
                }
                let group = s.groups.focused;
                s.join_group(index, group);
                s.active_file_index = Some(index);
                enforce_tab_limit(s, group, &mut deferred);
                s.diagnostics.clear();
                s.outline.clear();
                s.folding_ranges.clear();
                s.pending_jump = None;
                super::project::reveal_active_ancestors(s);
                return;
            }
            let media = open_deveco_core::MediaKind::from_path(&entry.full_path).is_some();
            let raster = open_deveco_core::MediaKind::from_path(&entry.full_path)
                == Some(open_deveco_core::MediaKind::Raster);
            let mut loaded_from_disk = false;
            if raster {
                if entry.content.is_none() {
                    entry.content = Some(SharedString::default());
                }
            } else if entry.content.is_none()
                || (!s.open_tabs.contains(&index)
                    && !entry.dirty
                    && super::lsp::plugin_target(entry, &services.plugins.catalog()))
            {
                let disk_res = match &pre_disk {
                    Some((p, res)) if p == &entry.full_path => res.clone(),
                    _ => {
                        read_disk_text_with_encoding(&services, fallback_encoding, &entry.full_path)
                    }
                };
                match disk_res {
                    Ok(text) => {
                        let shared: SharedString = text.into();
                        let full_path = entry.full_path.clone();
                        entry.content = Some(shared.clone());
                        super::format::record_disk_encoding(
                            &mut s.formats,
                            &full_path,
                            fallback_encoding,
                        );
                        deferred.disk.push(DiskSyncOp::Baseline(full_path, shared));
                        loaded_from_disk = true;
                    }
                    Err(err) => {
                        let msg = format!(
                            "{}: {} ({err})",
                            nsh_core::t!("status.err_read_file"),
                            entry.path
                        );
                        s.status_message = StatusText::Custom(msg.clone().into());
                        push_log(s, format!("[fs] {msg}"));
                        return;
                    }
                }
            }
            let entry_path = entry.full_path.clone();
            if !raster
                && !loaded_from_disk
                && let Some((checked_path, Ok(disk_text))) = &pre_disk
                && checked_path == &entry_path
            {
                let (_, sync) =
                    reconcile_disk_file(s, &services, index, disk_text.clone(), &mut deferred.disk);
                bp_sync = sync;
            }
            let Some(entry) = s.files.get(index) else {
                return;
            };
            (
                entry.full_path.clone(),
                entry.path.clone(),
                entry.language,
                entry.content.clone().unwrap_or_default(),
                media,
            )
        };

        let prev_idx = s.active_file_index;
        let prev_path = prev_idx.and_then(|i| s.files.get(i).map(|f| f.full_path.clone()));
        let target_group = if focus_owner {
            resolve_tab_group(s, index).unwrap_or(s.groups.focused)
        } else {
            s.groups.focused
        };
        let switching_group = s.groups.focused != target_group;
        let switching_in_target = s.pane_index(target_group) != Some(index);
        if switching_group {
            if record && switching_in_target {
                super::navigation::remember(s);
            }
            if switching_in_target {
                if let Some(prev_target_idx) = s.pane_index(target_group)
                    && let Some(prev_file) = s.files.get(prev_target_idx)
                    && super::format::is_text(&prev_file.full_path)
                    && let Some(g) = s.groups.group_mut(target_group)
                {
                    g.last_lines.insert(
                        prev_file.full_path.clone(),
                        g.cursor.0.saturating_add(1).max(1),
                    );
                }
                s.set_group_active(target_group, Some(index));
            }
            s.change_group(target_group);
        }
        let group = s.groups.focused;
        s.join_group(index, group);
        if !switching_group && switching_in_target {
            s.remember_tab_line();
            if record {
                super::navigation::remember(s);
            }
            // Replacing the NSH buffer reports a new selection. It belongs
            // to this switch and must not push another entry at line one.
            s.navigation.arriving = true;
            s.pending_jump = None;
            s.editor_cursor_line = 1;
            s.editor_cursor_col = 1;
        } else if switching_group && switching_in_target {
            s.pending_jump = None;
            s.editor_cursor_line = 1;
            s.editor_cursor_col = 1;
        }
        if let Some(old_path) = prev_path
            && (switching_group || switching_in_target)
            && old_path != full_path
        {
            s.navigation.visit_tab(&old_path);
        }
        let switched = prev_idx != Some(index);
        s.active_file_index = Some(index);
        s.navigation.visit_file(&full_path);
        enforce_tab_limit(s, group, &mut deferred);
        super::project::reveal_active_ancestors(s);
        if switched && record {
            super::navigation::record_current_location(s);
        }
        if !media {
            let _ = services
                .lsp
                .open_document(&full_path, language, loaded_text.as_str());
            refresh_active_lsp_analysis(&services, s);
        } else {
            s.diagnostics.clear();
            s.folding_ranges.clear();
            s.outline.clear();
        }
        s.status_message =
            StatusText::Custom(format!("{}{rel_path}", nsh_core::t!("status.opened_file")).into());
    });
    deferred.flush();
    super::debug::apply_breakpoint_edit_sync(bp_sync);
}

// The cap is per physical group. Pinned and unsaved documents never become
// implicit close decisions; an all-protected group may exceed the cap.
fn enforce_tab_limit(s: &mut IdeState, group: GroupId, deferred: &mut DeferredTabOps) {
    use open_deveco_core::model::TabPolicy;
    let policy = s.preferences.editor_options.editor_tabs;
    let limit = usize::from(policy.limit.clamp(1, 1000));
    let tabs = s.group_tabs(group);
    if tabs.len() <= limit {
        return;
    }
    let needed = tabs.len() - limit;
    let mut candidates = if policy.policy == TabPolicy::Unused {
        super::navigation::ordered_tabs(s)
            .into_iter()
            .rev()
            .filter(|idx| tabs.contains(idx))
            .collect::<Vec<_>>()
    } else {
        tabs.to_vec()
    };
    candidates.retain(|&i| {
        s.pane_index(group) != Some(i) && s.files.get(i).is_some_and(|f| !f.dirty && !f.pinned)
    });
    candidates.sort_by_key(|&i| s.groups.group(group).and_then(|g| g.preview) != Some(i));
    for index in candidates.into_iter().take(needed) {
        remove_tab(s, index, group, true, deferred);
    }
}
#[cfg(test)]
pub(crate) fn seed_smart_keys(settings: open_deveco_core::model::SmartKeys) {
    state().update(|s| s.preferences.editor_options.smart_keys = settings);
}

#[cfg(test)]
pub(crate) fn seed_language_style(
    language: open_deveco_core::LanguageId,
    style: Option<open_deveco_core::model::LanguageStyle>,
) {
    use open_deveco_core::LanguageId;
    state().update(|s| {
        let styles = &mut s.preferences.editor_options.code_style;
        match language {
            LanguageId::ArkTs => styles.arkts = style,
            LanguageId::TypeScript => styles.typescript = style,
            LanguageId::Json5 => styles.json5 = style,
            LanguageId::Cpp => styles.cpp = style,
            LanguageId::Hml => styles.xml = style,
            LanguageId::Css => styles.css = style,
            _ => {}
        }
    });
}

pub(crate) fn apply_editor_tabs() {
    let mut deferred = DeferredTabOps::default();
    state().update(|s| {
        if !s.preferences.editor_options.editor_tabs.preview {
            for id in s.groups.group_ids() {
                if let Some(group) = s.groups.group_mut(id) {
                    group.preview = None;
                }
            }
        }
        for id in s.groups.group_ids() {
            enforce_tab_limit(s, id, &mut deferred);
        }
    });
    deferred.flush();
}

fn group_has_overlay_tabs(group: GroupId) -> bool {
    let split = group.legacy_split();
    if crate::plugins::vcs::diff_tabs::group_tabs_untracked(split).any() {
        return true;
    }
    crate::plugins::vcs::diff_tabs::has_project_scope()
        && (crate::windows::resources::string_tabs::has_tabs(split)
            || crate::editor::compare::has_tabs(split))
}

fn collapse_empty_split_if_needed() {
    let should_collapse = state().with_untracked(|s| {
        let focused = s.groups.focused;
        !focused.is_primary()
            && s.groups.leaf_count() > 1
            && s.group_tabs(focused).is_empty()
            && !group_has_overlay_tabs(focused)
    });
    if !should_collapse {
        return;
    }
    state().update(|s| {
        let focused = s.groups.focused;
        if !focused.is_primary() && s.groups.leaf_count() > 1 && s.group_tabs(focused).is_empty() {
            s.close_group_transfer(focused);
            let next_group = s.groups.focused;
            let remaining = s.group_tabs(next_group);
            let next = s
                .active_file_index
                .filter(|i| remaining.contains(i))
                .or_else(|| remaining.first().copied());
            s.active_file_index = next;
            s.set_group_active(next_group, next);
        }
    });
}

fn reconcile_open_tabs(s: &mut IdeState, preferred_pos: Option<usize>, previous: Option<usize>) {
    let group = s.groups.focused;
    let tabs = s.group_tabs(group);
    if tabs.is_empty() {
        if s.groups.leaf_count() > 1 && !group_has_overlay_tabs(group) {
            s.close_group_transfer(group);
        }
        let focused = s.groups.focused;
        let remaining = s.group_tabs(focused);
        let next = s
            .active_file_index
            .filter(|i| remaining.contains(i))
            .or_else(|| remaining.first().copied());
        s.active_file_index = next;
        s.set_group_active(focused, next);
    } else if !s.active_file_index.is_some_and(|i| tabs.contains(&i)) {
        use open_deveco_core::model::AfterClose;
        let position = preferred_pos.unwrap_or(0);
        let next = match s.preferences.editor_options.editor_tabs.after_close {
            AfterClose::Left => position.saturating_sub(1),
            AfterClose::Right => position,
            AfterClose::Recent => super::navigation::ordered_tabs(s)
                .into_iter()
                .find_map(|idx| tabs.iter().position(|&i| i == idx))
                .unwrap_or(position),
        };
        let next = tabs[next.min(tabs.len() - 1)];
        s.active_file_index = Some(next);
        s.set_group_active(group, Some(next));
    }
    if previous != s.active_file_index {
        super::project::reveal_active_ancestors(s);
        s.outline.clear();
        s.diagnostics.clear();
        s.folding_ranges.clear();
        if s.active_file_index
            .and_then(|i| s.files.get(i))
            .is_some_and(|file| file.content.is_some())
        {
            refresh_active_lsp_analysis(&app_services(), s);
        }
    }
}

// Only the final view releases the shared buffer and its LSP/undo state.
fn remove_tab(
    s: &mut IdeState,
    index: usize,
    group: impl Into<GroupId>,
    record: bool,
    deferred: &mut DeferredTabOps,
) {
    let group = group.into();
    let mut closed_media: Option<(bool, PathBuf)> = None;
    if let Some(file) = s.files.get(index) {
        if let Some(g) = s.groups.group_mut(group) {
            g.last_lines.remove(&file.full_path);
        }
        if record {
            s.groups.closed.push(file.full_path.clone());
        }
        if open_deveco_core::MediaKind::from_path(&file.full_path)
            == Some(open_deveco_core::MediaKind::Raster)
        {
            let clear_split = !group.is_primary();
            let keep_split = clear_split
                && s.groups
                    .group_ids()
                    .into_iter()
                    .any(|id| !id.is_primary() && id != group && s.groups.contains(id, index));
            if !keep_split {
                closed_media = Some((clear_split, file.full_path.clone()));
            }
        }
    }
    if let Some(media) = closed_media {
        deferred.media.push(media);
    }
    if let Some(g) = s.groups.group_mut(group)
        && g.preview == Some(index)
    {
        g.preview = None;
    }
    if group.is_primary() {
        let other = s
            .groups
            .group_ids()
            .into_iter()
            .any(|id| !id.is_primary() && s.groups.contains(id, index));
        if other {
            // Other groups still show this document; keep its buffer open.
            s.groups.primary_excluded.insert(index);
            return;
        }
        s.groups.primary_excluded.remove(&index);
    } else {
        if let Some(g) = s.groups.group_mut(group) {
            g.tabs.retain(|&i| i != index);
        }
        let other = s
            .groups
            .group_ids()
            .into_iter()
            .any(|id| id != group && s.groups.contains(id, index));
        if other {
            return;
        }
        s.groups.primary_excluded.remove(&index);
    }
    s.open_tabs.retain(|&i| i != index);
    super::requests::cancel_save(index);
    let Some(file) = s.files.get_mut(index) else {
        return;
    };
    s.groups.presentation.remove(&file.full_path);
    file.pinned = false;
    let removed_path = file.full_path.clone();
    let keep_cached = !has_disk_baseline(&removed_path) || file.dirty;
    if !keep_cached {
        file.content = None;
    }
    if s.plugin_undo
        .as_ref()
        .is_some_and(|undo| undo.contains(&removed_path))
    {
        s.plugin_undo = None;
    }
    s.workspace_symbol_results
        .retain(|symbol| symbol.file != removed_path);
    if let Err(err) = app_services().lsp.close_document(&removed_path) {
        log::warn!("LSP close: {err}");
    }
    deferred.disk.push(DiskSyncOp::ClearPath(removed_path));
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum Closing {
    One,
    Others,
    Left,
    Right,
    All,
    Unmodified,
    ReadOnly,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
struct BatchSelection {
    at: usize,
    git: crate::plugins::vcs::diff_tabs::GroupTabs,
}

fn batch_selection(
    file_tabs: &[usize],
    git: crate::plugins::vcs::diff_tabs::GroupTabs,
    mode: Closing,
    target: Option<TabTarget>,
) -> Option<BatchSelection> {
    let preview_pos = file_tabs.len();
    let review_pos = preview_pos + usize::from(git.preview);
    let at = match target {
        Some(TabTarget::File(index)) => file_tabs.iter().position(|&i| i == index)?,
        Some(TabTarget::GitPreview) => git.preview.then_some(preview_pos)?,
        Some(TabTarget::GitReview) => git.review.then_some(review_pos)?,
        None => 0,
    };
    let closes_pos = |pos: usize| match mode {
        Closing::One => pos == at,
        Closing::Others => pos != at,
        Closing::Left => pos < at,
        Closing::Right => pos > at,
        Closing::All => true,
        Closing::Unmodified | Closing::ReadOnly => false,
    };
    let close_git = crate::plugins::vcs::diff_tabs::GroupTabs {
        preview: git.preview && closes_pos(preview_pos),
        review: git.review && closes_pos(review_pos),
    };
    Some(BatchSelection { at, git: close_git })
}

fn should_close_file(s: &IdeState, file: &FileEntry, mode: Closing, pos: usize, at: usize) -> bool {
    if mode != Closing::One && file.pinned {
        return false;
    }
    match mode {
        Closing::One => pos == at,
        Closing::Others => pos != at,
        Closing::Left => pos < at,
        Closing::Right => pos > at,
        Closing::All => true,
        Closing::Unmodified => !file.dirty,
        Closing::ReadOnly => !file.dirty && super::format::read_only(s, file),
    }
}

fn can_close_batch(
    s: &IdeState,
    group: GroupId,
    git: crate::plugins::vcs::diff_tabs::GroupTabs,
    mode: Closing,
    target: Option<TabTarget>,
) -> bool {
    let file_tabs = s.group_tabs(group);
    let Some(sel) = batch_selection(&file_tabs, git, mode, target) else {
        return false;
    };
    if sel.git.any() {
        return true;
    }
    file_tabs.iter().enumerate().any(|(pos, &i)| {
        s.files
            .get(i)
            .is_some_and(|file| should_close_file(s, file, mode, pos, sel.at))
    })
}

struct ClosingTab {
    path: PathBuf,
    // Saving and discarding are both decisions about the displayed revision.
    dirty: Option<SharedString>,
}

#[derive(Clone)]
pub(crate) struct ClosePlan {
    root: PathBuf,
    group: GroupId,
    mode: Closing,
    keep: Option<PathBuf>,
    tabs: std::rc::Rc<[ClosingTab]>,
    git: crate::plugins::vcs::diff_tabs::GroupTabs,
}

fn final_view(s: &IdeState, group: GroupId, index: usize) -> bool {
    s.groups.is_final_view(group, index)
}

impl ClosePlan {
    fn capture(
        s: &IdeState,
        group_id: GroupId,
        git: crate::plugins::vcs::diff_tabs::GroupTabs,
        mode: Closing,
        target: Option<TabTarget>,
    ) -> Option<Self> {
        let group = s.group_tabs(group_id);
        let sel = batch_selection(&group, git, mode, target)?;
        let tabs = group
            .iter()
            .enumerate()
            .filter_map(|(pos, &i)| {
                let file = s.files.get(i)?;
                should_close_file(s, file, mode, pos, sel.at).then(|| ClosingTab {
                    path: file.full_path.clone(),
                    dirty: file
                        .content
                        .clone()
                        .filter(|_| file.dirty && final_view(s, group_id, i)),
                })
            })
            .collect();
        let keep = match target {
            Some(TabTarget::File(i)) if mode == Closing::Others => {
                s.files.get(i).map(|f| f.full_path.clone())
            }
            _ => None,
        };
        Some(Self {
            root: s.project.root.clone(),
            group: group_id,
            mode,
            keep,
            tabs,
            git: sel.git,
        })
    }

    pub(crate) fn labels(&self) -> Vec<String> {
        self.tabs
            .iter()
            .filter(|tab| tab.dirty.is_some())
            .map(|tab| {
                tab.path
                    .strip_prefix(&self.root)
                    .unwrap_or(&tab.path)
                    .display()
                    .to_string()
            })
            .collect()
    }

    pub(crate) fn complete(&self, save: bool) -> Result<(), String> {
        // Resolve paths again. A file watcher may have reordered the index
        // or retired a document while the user was reading the dialog.
        let (indices, dirty) = state()
            .with_untracked(|s| {
                if s.project.root != self.root || s.groups.focused != self.group {
                    return None;
                }
                let group: std::collections::HashMap<_, _> = s
                    .group_tabs(self.group)
                    .into_iter()
                    .map(|i| (&s.files[i].full_path, i))
                    .collect();
                let mut indices = HashSet::new();
                let mut dirty = Vec::new();
                for tab in self.tabs.iter() {
                    let &i = group.get(&tab.path)?;
                    let file = &s.files[i];
                    if file.dirty && final_view(s, self.group, i) {
                        if file.content.is_none() || file.content != tab.dirty {
                            return None;
                        }
                        dirty.push(i);
                    }
                    indices.insert(i);
                }
                Some((indices, dirty))
            })
            .ok_or_else(|| nsh_core::t!("editor.close_changed"))?;
        for &index in &dirty {
            super::requests::cancel_save(index);
            if save {
                write_file(index, None);
                if is_tab_dirty(index) {
                    return Err(status_message().to_string());
                }
            }
        }
        let legacy_split = self.group.legacy_split();
        if self.git.any() {
            crate::plugins::vcs::diff_tabs::close_group_tabs(legacy_split, self.git);
        }
        if self.mode == Closing::All {
            crate::windows::resources::string_tabs::close_clean(legacy_split);
            crate::editor::compare::close_group(legacy_split);
        }
        let mut deferred = DeferredTabOps::default();
        // Disk conflict observers (including the native menu) also read
        // IdeState. Publish both signals only after the last tab is removed.
        nsh_core::prelude::batch(|| {
            state().update(|s| {
                if !save {
                    for index in dirty {
                        let file = &mut s.files[index];
                        // Force the next open through ProjectService instead of
                        // resurrecting the discarded contents from the cache.
                        let discarded_path = file.full_path.clone();
                        file.content = None;
                        file.dirty = false;
                        super::format::discard_encoding(&mut s.formats, &discarded_path);
                        deferred.disk.push(DiskSyncOp::ClearPath(discarded_path));
                    }
                }
                let previous = s.active_file_index;
                let preferred = if self.mode == Closing::One {
                    let tabs = s.group_tabs(self.group);
                    let Some(pos) = tabs.iter().position(|i| indices.contains(i)) else {
                        return;
                    };
                    remove_tab(s, tabs[pos], self.group, true, &mut deferred);
                    Some(pos)
                } else {
                    let closed = retain_tabs(s, |idx, _| !indices.contains(&idx), &mut deferred);
                    match self.mode {
                        Closing::All => {
                            s.status_message = StatusText::Key("status.closed_all_tabs")
                        }
                        Closing::Others => {
                            if let Some(keep) = &self.keep {
                                s.active_file_index = s
                                    .open_tabs
                                    .iter()
                                    .copied()
                                    .find(|&i| &s.files[i].full_path == keep);
                            }
                            s.status_message = StatusText::Key("status.closed_other_tabs");
                        }
                        Closing::Unmodified => {
                            s.status_message = StatusText::Custom(
                                format!(
                                    "{}{closed}",
                                    nsh_core::t!("status.closed_unmodified_tabs")
                                )
                                .into(),
                            )
                        }
                        Closing::ReadOnly => {
                            s.status_message = StatusText::Custom(
                                format!("{}{closed}", nsh_core::t!("status.closed_read_only_tabs"))
                                    .into(),
                            )
                        }
                        _ => {}
                    }
                    None
                };
                reconcile_open_tabs(s, preferred, previous);
            });
            deferred.flush();
        });
        let legacy_split = self.group.legacy_split();
        let no_files_left = state().with_untracked(|s| s.group_tabs(self.group).is_empty());
        if (no_files_left || (self.mode == Closing::Others && self.keep.is_none()))
            && matches!(self.mode, Closing::Others | Closing::Left | Closing::One)
            && crate::plugins::vcs::diff_tabs::group_tabs_untracked(legacy_split).any()
        {
            crate::plugins::vcs::diff_tabs::ensure_visible(legacy_split);
        }
        collapse_empty_split_if_needed();
        crate::projects::after_render(|| crate::plugins::EditorTarget::active().focus_source());
        Ok(())
    }
}

fn close(mode: Closing, index: Option<usize>) {
    let group = state().with_untracked(|s| s.groups.focused);
    close_in_group(group, mode, index.map(TabTarget::File));
}

fn close_in_group(group: GroupId, mode: Closing, target: Option<TabTarget>) {
    if crate::editor::close::is_open() {
        return;
    }
    focus_group(group);
    let git = crate::plugins::vcs::diff_tabs::group_tabs_untracked(group.legacy_split());
    let capture = || {
        state().with_untracked(|s| {
            let target_group = if s.groups.has_group(group) {
                group
            } else {
                s.groups.focused
            };
            ClosePlan::capture(s, target_group, git, mode, target)
        })
    };
    let Some(mut plan) = capture() else { return };
    if mode != Closing::All && plan.tabs.is_empty() && !plan.git.any() {
        return;
    }
    if plan.group.is_primary()
        && crate::editor::manifest::opened()
        && active_file_index()
            .and_then(tab_file_path)
            .is_some_and(|path| plan.tabs.iter().any(|tab| tab.path == path))
    {
        if !crate::editor::manifest::apply_if_open() {
            return;
        }
        let Some(after_apply) = capture() else { return };
        plan = after_apply;
    }
    if plan.tabs.iter().any(|tab| tab.dirty.is_some()) {
        crate::editor::close::present(plan);
    } else if let Err(e) = plan.complete(true) {
        set_status_custom(e);
    }
}

pub fn close_tab(index: usize) {
    close(Closing::One, Some(index))
}

pub(crate) fn close_target_tab(split: impl Into<GroupId>, target: TabTarget) {
    close_in_group(split.into(), Closing::One, Some(target));
}

pub(crate) fn close_target_other_tabs(split: impl Into<GroupId>, target: TabTarget) {
    close_in_group(split.into(), Closing::Others, Some(target));
}

pub(crate) fn close_target_side_tabs(split: impl Into<GroupId>, target: TabTarget, left: bool) {
    close_in_group(
        split.into(),
        if left { Closing::Left } else { Closing::Right },
        Some(target),
    );
}

pub(crate) fn close_group_all_tabs(split: impl Into<GroupId>) {
    close_in_group(split.into(), Closing::All, None);
}

pub(super) fn discard_preview(index: usize) {
    let mut deferred = DeferredTabOps::default();
    state().update(|s| {
        let group = s.groups.focused;
        if s.groups.group(group).and_then(|g| g.preview) != Some(index)
            || s.files.get(index).is_none_or(|f| f.pinned || f.dirty)
        {
            return;
        }
        let previous = s.active_file_index;
        remove_tab(s, index, group, false, &mut deferred);
        reconcile_open_tabs(s, None, previous);
    });
    deferred.flush();
}

pub fn close_active_tab() {
    if crate::editor::compare::close_active(super::split_focused())
        || crate::plugins::vcs::diff_tabs::close_active(super::split_focused())
        || crate::windows::resources::string_tabs::close_active(super::split_focused())
    {
        collapse_empty_split_if_needed();
        return;
    }
    if let Some(idx) = active_file_index() {
        close_tab(idx);
    }
}

fn retain_tabs(
    s: &mut IdeState,
    keep: impl Fn(usize, &FileEntry) -> bool,
    deferred: &mut DeferredTabOps,
) -> usize {
    let group = s.groups.focused;
    let mut closed = 0;
    for i in s.group_tabs(group) {
        if s.files
            .get(i)
            .is_some_and(|file| file.pinned || keep(i, file))
        {
            continue;
        }
        remove_tab(s, i, group, true, deferred);
        closed += 1;
    }
    closed
}

pub(crate) fn can_copy_path_line(index: usize, split: impl Into<GroupId>) -> bool {
    state().with(|s| s.tab_line(index, split).is_some())
}

pub(crate) fn copy_path_line(index: usize, split: impl Into<GroupId>) {
    let value = state().with_untracked(|s| {
        let line = s.tab_line(index, split)?;
        Some(format!(
            "{}:{line}",
            s.files.get(index)?.full_path.display()
        ))
    });
    if let Some(value) = value {
        copy_text_to_clipboard(&nsh_core::t!("tab_menu.copy_path_line"), value);
    }
}

pub(crate) fn move_tab(
    index: usize,
    from: impl Into<GroupId>,
    to: impl Into<GroupId>,
    before: Option<usize>,
) {
    let from = from.into();
    let to = to.into();
    if !group_tabs(from).contains(&index)
        || !state().with(|s| s.groups.has_group(to))
        || (from == to && before == Some(index))
    {
        return;
    }
    let mut destination = to;
    let mut deferred = DeferredTabOps::default();
    state().update(|s| {
        s.promote(index);
        if from != to {
            let before_move = s.group_tabs(from);
            let pos = before_move
                .iter()
                .position(|&i| i == index)
                .unwrap_or_default();
            s.join_group_appended(index, to);
            remove_tab(s, index, from, false, &mut deferred);
            let left = s.group_tabs(from);
            if left.is_empty() && s.groups.leaf_count() > 1 {
                s.close_group_transfer(from);
            } else if s.pane_index(from) == Some(index) {
                let next = left.get(pos.min(left.len().saturating_sub(1))).copied();
                if s.groups.focused == from {
                    s.active_file_index = next;
                    s.diagnostics.clear();
                    s.folding_ranges.clear();
                    s.outline.clear();
                    (s.cursor_line, s.cursor_column) = (0, 0);
                    (s.editor_cursor_line, s.editor_cursor_col) = (1, 1);
                } else {
                    s.set_group_active(from, next);
                }
            }
        }
        let reorder = |order: &mut Vec<usize>, index: usize| {
            order.retain(|&i| i != index);
            let dest = before
                .and_then(|b| order.iter().position(|&i| i == b))
                .unwrap_or(order.len());
            order.insert(dest, index);
        };
        let pinned: HashSet<usize> = s
            .files
            .iter()
            .enumerate()
            .filter(|(_, f)| f.pinned)
            .map(|(i, _)| i)
            .collect();
        let rekeyed = !to.is_primary() && !s.groups.has_group(to);
        if to.is_primary() || rekeyed {
            reorder(&mut s.open_tabs, index);
            s.open_tabs.sort_by_key(|i| !pinned.contains(i));
            if rekeyed {
                destination = GroupId::PRIMARY;
            }
        } else if let Some(group) = s.groups.group_mut(to) {
            reorder(&mut group.tabs, index);
            group.tabs.sort_by_key(|i| !pinned.contains(i));
        }
    });
    deferred.flush();
    focus_group(destination);
    crate::editor::activate_file(index);
}

/// Move the tab to the visually adjacent group (the other half of a split).
pub(crate) fn move_tab_to_opposite(index: usize, from: impl Into<GroupId>) {
    let from = from.into();
    let Some(dest) = state().with(|s| s.groups.opposite_group(from)) else {
        return;
    };
    move_tab(index, from, dest, None);
}

#[cfg(test)]
pub(crate) fn close_all_tabs() {
    close(Closing::All, None)
}

pub fn close_unmodified_tabs() {
    close(Closing::Unmodified, None)
}

pub fn close_read_only_tabs() {
    close(Closing::ReadOnly, None)
}

pub fn toggle_pin_tab(index: usize) {
    state().update(|s| {
        let Some(file) = s.files.get_mut(index) else {
            return;
        };
        file.pinned = !file.pinned;
        let now_pinned = file.pinned;
        let name = file.display_name.clone();

        // 将已固定标签页前置，未固定标签页按原顺序保留在右侧
        let pinned: HashSet<usize> = s
            .files
            .iter()
            .enumerate()
            .filter(|(_, f)| f.pinned)
            .map(|(i, _)| i)
            .collect();
        let mut pinned_tabs = Vec::new();
        let mut regular_tabs = Vec::new();
        for &tab_idx in &s.open_tabs {
            if pinned.contains(&tab_idx) {
                pinned_tabs.push(tab_idx);
            } else {
                regular_tabs.push(tab_idx);
            }
        }
        pinned_tabs.extend(regular_tabs);
        s.open_tabs = pinned_tabs;
        s.promote(index);
        for group in s.all_groups_mut() {
            group.tabs.sort_by_key(|i| !pinned.contains(i));
        }

        s.status_message = StatusText::Custom(
            if now_pinned {
                format!("{}{name}", nsh_core::t!("status.tab_pinned"))
            } else {
                format!("{}{name}", nsh_core::t!("status.tab_unpinned"))
            }
            .into(),
        );
    });
}

pub fn copy_tab_path(index: usize, kind: CopyPathKind) {
    let Some((value, label)) = state().with_untracked(|s| {
        let file = s.files.get(index)?;
        Some(match kind {
            CopyPathKind::Absolute => (
                file.full_path.display().to_string(),
                nsh_core::t!("status.copy_abs"),
            ),
            CopyPathKind::Relative => (file.path.to_string(), nsh_core::t!("status.copy_rel")),
            CopyPathKind::FileName => (
                file.display_name.to_string(),
                nsh_core::t!("status.copy_name"),
            ),
        })
    }) else {
        return;
    };
    copy_text_to_clipboard(&label, value);
}

fn can_split_index(s: &IdeState, index: usize) -> bool {
    s.files
        .get(index)
        .is_some_and(|f| !analysis::is_package(&f.full_path))
}

pub(crate) fn can_split_tab(index: usize) -> bool {
    state().with(|s| can_split_index(s, index))
}

pub(crate) fn can_split_active() -> bool {
    state().with(|s| s.active_file_index.is_some_and(|i| can_split_index(s, i)))
}

/// Create a sibling group for `target`, optionally moving the tab instead of
/// keeping a second view. Returns the new group id when the split succeeded.
fn split_into(
    index: usize,
    target: GroupId,
    dir: SplitDirection,
    move_tab: bool,
    focus_new: bool,
) -> Option<GroupId> {
    let ui = state();
    let owner = crate::projects::owner();
    if ui.with_untracked(|s| {
        s.files
            .get(index)
            .is_some_and(|f| analysis::is_package(&f.full_path))
    }) {
        return None;
    }
    let target = ui.with_untracked(|s| {
        if s.groups.has_group(target) {
            target
        } else if s.groups.has_group(s.groups.focused) {
            s.groups.focused
        } else {
            GroupId::PRIMARY
        }
    });
    let services = app_services();
    let mut created = None;
    let mut deferred = DeferredTabOps::default();
    ui.update(|s| {
        let (display_name, rel_path) = {
            let encoding = s
                .files
                .get(index)
                .map(|entry| super::format::disk_encoding_for(s, &entry.full_path));
            let Some(entry) = s.files.get_mut(index) else {
                return;
            };
            if open_deveco_core::MediaKind::from_path(&entry.full_path)
                == Some(open_deveco_core::MediaKind::Raster)
            {
                entry.content = Some(SharedString::default());
            } else if entry.content.is_none() {
                let encoding = encoding.unwrap_or(open_deveco_core::FileEncoding::Utf8);
                match read_disk_text_with_encoding(&services, encoding, &entry.full_path) {
                    Ok(text) => {
                        let shared: SharedString = text.into();
                        let full_path = entry.full_path.clone();
                        entry.content = Some(shared.clone());
                        super::format::record_disk_encoding(&mut s.formats, &full_path, encoding);
                        deferred.disk.push(DiskSyncOp::Baseline(full_path, shared));
                    }
                    Err(err) => {
                        let msg = format!(
                            "{}: {} ({err})",
                            nsh_core::t!("status.err_read_file"),
                            entry.path
                        );
                        s.status_message = StatusText::Custom(msg.clone().into());
                        push_log(s, format!("[fs] {msg}"));
                        return;
                    }
                }
            }
            (entry.display_name.clone(), entry.path.clone())
        };
        if !s.open_tabs.contains(&index) {
            let entry = &s.files[index];
            if open_deveco_core::MediaKind::from_path(&entry.full_path).is_none()
                && let Err(err) = services.lsp.open_document(
                    &entry.full_path,
                    entry.language,
                    entry.content.as_deref().unwrap_or(""),
                )
            {
                log::warn!("LSP split editor open: {err}");
            }
        }
        s.join_group_appended(index, target);
        s.sync_focused_group();
        let source_cursor = if target == s.groups.focused {
            (s.cursor_line, s.cursor_column)
        } else {
            s.groups.group(target).map(|g| g.cursor).unwrap_or((0, 0))
        };
        let Some(mut new_group) = s.groups.split_group(target, dir) else {
            return;
        };
        s.join_group_appended(index, new_group);
        if let Some(group) = s.groups.group_mut(new_group) {
            group.active = Some(index);
            group.cursor = source_cursor;
            group.preview = None;
        }
        if move_tab {
            remove_tab(s, index, target, false, &mut deferred);
            let left = s.group_tabs(target);
            if left.is_empty() && s.groups.leaf_count() > 1 {
                let rekeyed = target.is_primary();
                s.close_group_transfer(target);
                if rekeyed && !s.groups.has_group(new_group) {
                    new_group = GroupId::PRIMARY;
                }
            } else if s.pane_index(target) == Some(index) {
                let next = left.first().copied();
                if target == s.groups.focused {
                    s.active_file_index = next;
                } else {
                    s.set_group_active(target, next);
                }
            }
        }
        s.reconcile_split_mode();
        if focus_new {
            s.change_group(new_group);
        }
        enforce_tab_limit(s, new_group, &mut deferred);
        let dir_key = match dir {
            SplitDirection::Right => "status.split_right_done",
            SplitDirection::Down => "status.split_down_done",
        };
        s.status_message =
            StatusText::Custom(format!("{}{display_name}", nsh_core::t!(dir_key)).into());
        push_log(s, format!("[editor] {}{rel_path}", nsh_core::t!(dir_key)));
        created = Some(new_group);
    });
    deferred.flush();
    if focus_new && let Some(group) = created {
        crate::projects::after_render_owner(owner, move || {
            crate::plugins::EditorTarget::from_group(group).focus_source();
        });
    }
    created
}

pub fn split_tab(index: usize, dir: SplitDirection) {
    let ui = state();
    let owner = crate::projects::owner();
    let target = ui.with_untracked(|s| {
        if s.groups.contains(s.groups.focused, index) {
            s.groups.focused
        } else if let Some(group) = s
            .groups
            .group_ids()
            .into_iter()
            .find(|&id| s.groups.contains(id, index))
        {
            group
        } else {
            s.groups.focused
        }
    });
    let copy_view = crate::plugins::EditorTarget::from_group(target).index() == Some(index);
    let Some(new_group) = split_into(index, target, dir, false, true) else {
        return;
    };
    if !copy_view {
        return;
    }
    if ui.with_untracked(|s| s.pane_index(new_group)) == Some(index) {
        crate::projects::after_render_owner(owner, move || {
            let split = crate::plugins::EditorTarget::from_group(new_group);
            if split.index() != Some(index) || !split.visible() {
                return;
            }
            // A new view of this file starts at the same position. Changing
            // the splitter orientation keeps the independent selections.
            let source_target = crate::plugins::EditorTarget::from_group(target);
            if source_target.index() == Some(index)
                && source_target.visible()
                && let Some((_, source)) = source_target.api()
                && let Some((_, destination)) = split.api()
            {
                destination.set_selections(source.selections());
                destination.set_scroll_offset(source.scroll_offset());
            }
            split.focus_source();
        });
    }
}

/// Split a specific group, copying the tab view into the new group.
pub(crate) fn split_tab_in(
    index: usize,
    target: impl Into<GroupId>,
    dir: SplitDirection,
    move_tab: bool,
) -> Option<GroupId> {
    split_into(index, target.into(), dir, move_tab, true)
}

/// Split the tab's group and move the tab into the new group.
pub fn split_and_move_tab(index: usize, from: impl Into<GroupId>, dir: SplitDirection) {
    let from = from.into();
    split_into(index, from, dir, true, true);
}

/// Whether the focused editor group belongs to a split layer whose axis can be
/// toggled. Disabled when no split exists.
pub fn can_change_splitter_orientation() -> bool {
    state().with(|s| s.groups.can_toggle_orientation())
}

/// Toggle the current split layer between Left/Right and Top/Bottom without
/// adding, removing or resetting any editor group.
pub fn change_splitter_orientation() {
    state().update(|s| {
        s.toggle_split_orientation();
    });
}

/// Close one editor group, merging its tabs into a surviving neighbor.
pub fn close_editor_group(group: impl Into<GroupId>) {
    let group = group.into();
    let mut closed = false;
    state().update(|s| {
        if s.close_group_transfer(group) {
            closed = true;
            s.status_message = StatusText::Key("status.split_closed");
        }
    });
    if closed {
        crate::projects::after_render(|| crate::plugins::EditorTarget::active().focus_source());
    }
}

/// Close one split adjacent to the focused group, merging its tabs into a
/// surviving neighbor. The scope is always one group regardless of whether
/// the focused group is primary or secondary.
pub fn close_split() {
    let mut closed = false;
    let mut deferred = DeferredTabOps::default();
    state().update(|s| {
        closed = s.close_adjacent_split();
        if closed {
            enforce_tab_limit(s, GroupId::PRIMARY, &mut deferred);
            s.status_message = StatusText::Key("status.split_closed");
        }
    });
    deferred.flush();
    if closed {
        crate::projects::after_render(|| crate::plugins::EditorTarget::active().focus_source());
    }
}

/// Remove every split and restore a single editor, keeping the focused
/// document, cursor and all open tabs in the primary group.
pub fn close_split_all() {
    let mut closed = false;
    let mut deferred = DeferredTabOps::default();
    state().update(|s| {
        closed = s.unsplit_all();
        if closed {
            enforce_tab_limit(s, GroupId::PRIMARY, &mut deferred);
            s.status_message = StatusText::Key("status.split_closed");
        }
    });
    deferred.flush();
    if closed {
        crate::projects::after_render(|| crate::plugins::EditorTarget::active().focus_source());
    }
}

/// Open a detached editor window for the tab and remove it from this window.
/// Detached windows share the disk-backed document, so tabs with unsaved
/// edits must be saved before they can be moved to another window.
pub(crate) fn detach_tab(index: usize, group: impl Into<GroupId>) {
    let group = group.into();
    let Some((path, line, dirty)) = state().with_untracked(|s| {
        let file = s.files.get(index)?;
        let line = s.tab_line(index, group).unwrap_or(1);
        Some((file.full_path.clone(), line, file.dirty))
    }) else {
        return;
    };
    if dirty {
        return;
    }
    let detached = if group.is_primary() {
        crate::projects::detach_tab(path, line)
    } else {
        crate::projects::detach_tab_in_group(path, line, group.index())
    };
    if !detached {
        return;
    }
    let mut deferred = DeferredTabOps::default();
    state().update(|s| {
        let previous = s.active_file_index;
        remove_tab(s, index, group, false, &mut deferred);
        if s.groups.focused == group {
            reconcile_open_tabs(s, None, previous);
        } else if s.group_tabs(group).is_empty() && s.groups.leaf_count() > 1 {
            s.close_group_transfer(group);
        }
    });
    deferred.flush();
}

/// Merge the detached editor window back into its originating project window.
pub(crate) fn merge_detached_window() {
    let dirty = state().with_untracked(|s| {
        s.active_file_index
            .and_then(|i| s.files.get(i))
            .is_some_and(|file| file.dirty)
    });
    if dirty && let Some(index) = active_file_index() {
        write_file(index, None);
        if state().with_untracked(|s| s.files.get(index).is_some_and(|file| file.dirty)) {
            return;
        }
    }
    crate::projects::merge_detached_back();
}

fn set_clipboard_status(root: &std::path::Path, message: String) {
    state().update(|s| {
        if s.project.root == root {
            s.status_message = StatusText::Custom(message.into());
        }
    });
}

fn clipboard_status_message(
    write: nsh_core::element::ClipboardWrite,
    label: Option<&str>,
) -> Option<String> {
    use nsh_core::element::ClipboardWrite;
    match write {
        ClipboardWrite::Failed => Some(nsh_core::t!("maintenance.copy_failed")),
        ClipboardWrite::Requested => Some(nsh_core::t!("status.clipboard_requested")),
        ClipboardWrite::Written => {
            label.map(|l| format!("{}{l}", nsh_core::t!("status.copied_prefix")))
        }
    }
}

fn apply_clipboard_outcome(
    root: &std::path::Path,
    write: nsh_core::element::ClipboardWrite,
    label: Option<&str>,
) {
    let Some(message) = clipboard_status_message(write, label) else {
        return;
    };
    set_clipboard_status(root, message);
}

fn report_os_result(root: &std::path::Path, message: String) {
    state().update(|s| {
        if s.project.root == root {
            s.status_message = StatusText::Custom(message.clone().into());
            push_log(s, format!("[os] {message}"));
        }
    });
}

pub(super) fn write_clipboard(value: String, label: Option<String>) {
    let root = current_project_root();
    let result = set_clipboard_text(value);
    crate::plugins::app_owner().run(move || {
        spawn(async move {
            // Keep copied source snippets and clipboard summaries out of build logs.
            apply_clipboard_outcome(&root, result.await, label.as_deref());
        });
    });
}

pub fn copy_text_to_clipboard(label: &str, value: String) {
    write_clipboard(value, Some(label.to_string()));
}

pub fn copy_path(path: &std::path::Path, kind: CopyPathKind) {
    let (value, label) = match kind {
        CopyPathKind::Absolute => (path.display().to_string(), nsh_core::t!("status.copy_abs")),
        CopyPathKind::Relative => (
            open_deveco_core::path::to_posix_rel_path(&current_project_root(), path)
                .unwrap_or_else(|| path.display().to_string()),
            nsh_core::t!("status.copy_rel"),
        ),
        CopyPathKind::FileName => (
            path.file_name()
                .and_then(|n| n.to_str())
                .map(str::to_owned)
                .unwrap_or_else(|| path.display().to_string()),
            nsh_core::t!("status.copy_name"),
        ),
    };
    copy_text_to_clipboard(&label, value);
}

fn open_path_in_os(target: &std::path::Path, reveal: bool) {
    let root = current_project_root();
    let display = open_deveco_core::path::display_path(target);
    let (answer, key) = if reveal {
        (
            nsh_core::element::reveal_path(target),
            "status.revealed_in_fm",
        )
    } else {
        (nsh_core::element::open_path(target), "status.opened_in_app")
    };
    crate::plugins::app_owner().run(move || {
        spawn(async move {
            let message = match answer.await {
                Ok(()) => format!("{}{display}", nsh_core::t!(key)),
                Err(error) => format!(
                    "{} · {display} · {error}",
                    nsh_core::t!("status.path_action_failed")
                ),
            };
            report_os_result(&root, message);
        });
    });
}

pub fn open_path_in_file_manager(path: &std::path::Path) {
    open_path_in_os(path, true);
}

pub fn open_path_in_terminal(path: &std::path::Path) {
    #[cfg(feature = "terminal")]
    {
        let dir = if path.is_dir() {
            path.to_path_buf()
        } else {
            path.parent()
                .map(std::path::Path::to_path_buf)
                .unwrap_or_else(|| state().with(|s| s.project.root.clone()))
        };
        terminal::open(dir);
    }
    #[cfg(not(feature = "terminal"))]
    let _ = path;
    state().update(|s| {
        s.open_tool(BottomTab::Terminal);
    });
}

pub fn open_in_file_manager(index: usize) {
    if let Some(path) = state().with_untracked(|s| s.files.get(index).map(|f| f.full_path.clone()))
    {
        open_path_in_file_manager(&path);
    }
}

pub fn open_in_system_app(index: usize) {
    if let Some(path) = state().with_untracked(|s| s.files.get(index).map(|f| f.full_path.clone()))
    {
        open_path_in_os(&path, false);
    }
}

pub fn open_in_terminal(index: usize) {
    let dir = state().with(|s| {
        let file = s.files.get(index)?;
        Some(
            file.full_path
                .parent()
                .unwrap_or(&s.project.root)
                .to_owned(),
        )
    });
    if let Some(_dir) = dir {
        #[cfg(feature = "terminal")]
        terminal::open(_dir);
        state().update(|s| {
            s.open_tool(BottomTab::Terminal);
        });
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct HistoryTarget {
    pub root: PathBuf,
    pub path: String,
    pub directory: bool,
    pub put_label: bool,
}

// Tree IDs and non-primary tabs can carry numeric prefixes or absolute
// names. Persist only the path relative to the owning physical workspace.
fn history_owner(s: &IdeState, path: &Path) -> Option<(PathBuf, String)> {
    let owner = s
        .folders
        .iter()
        .chain(std::iter::once(&s.project.root))
        .filter(|root| path.starts_with(root))
        .max_by_key(|root| root.components().count())?;
    let relative = open_deveco_core::path::to_posix_rel_path(owner, path)?;
    Some((owner.clone(), relative))
}

pub(crate) fn open_history_path(path: &Path, directory: bool, put_label: bool) {
    state().update(|s| {
        let Some((root, path)) = history_owner(s, path) else {
            s.status_message = StatusText::Custom(nsh_core::t!("failures.workspace_root").into());
            return;
        };
        s.local_history_modal = Some(HistoryTarget {
            root,
            path,
            directory,
            put_label,
        });
    });
}

pub(crate) fn open_selected_history(put_label: bool) {
    if let Some(node) = super::tree_ops::selected_node(&visible_tree_nodes())
        && !super::tree_view::external(&node.id)
        && let Some(path) = super::tree_view::path(&node.id)
    {
        open_history_path(&path, node.is_dir, put_label);
    } else if let Some(path) = active_file_index().and_then(tab_file_path) {
        open_history_path(&path, false, put_label);
    } else {
        open_history_path(&current_project_root(), true, put_label);
    }
}

pub fn open_local_history_stub(index: usize, action: &'static str) {
    if let Some(path) = tab_file_path(index) {
        open_history_path(&path, false, action == "put_label");
    }
}

pub fn begin_rename_tab(index: usize) {
    super::tree_ops::cancel();
    state().update(|s| {
        let Some(file) = s.files.get(index) else {
            return;
        };
        if super::format::read_only(s, file) {
            return;
        }
        s.rename_target = Some(index);
        s.rename_draft = file.display_name.to_string();
        s.rename_error = None;
        s.creating_entry = false;
        s.open_tool(LeftToolTab::Project);
        super::project::reveal_ancestors(s, index);
    });
}

pub fn set_rename_draft(next: String) {
    state().update(|s| {
        s.rename_error = if super::tree_ops::active_edit() == Some(super::tree_ops::Edit::Move) {
            None
        } else {
            super::project::name_error(&next)
        };
        s.rename_draft = next;
    });
}

pub fn cancel_rename_tab() {
    super::tree_ops::cancel();
    state().update(|s| {
        s.rename_target = None;
        s.rename_draft.clear();
        s.rename_error = None;
    });
}

pub fn commit_rename_tab() {
    if super::tree_ops::submit() {
        return;
    }
    if state().with_untracked(|s| {
        s.rename_target
            .and_then(|i| s.files.get(i))
            .is_some_and(|file| super::format::read_only(s, file))
    }) {
        state().update(|s| s.rename_error = Some(nsh_core::t!("plugins.editor_readonly").into()));
        return;
    }
    let script_move = state().with_untracked(|s| {
        let file = s.files.get(s.rename_target?)?;
        let name = s.rename_draft.trim();
        if name.contains(['/', '\\'])
            || name == file.display_name.as_str()
            || !source::script(&file.full_path)
        {
            return None;
        }
        let to = file.full_path.parent()?.join(name);
        source::script(&to).then(|| (file.full_path.clone(), to))
    });
    if let Some((from, to)) = script_move {
        cancel_rename_tab();
        source::move_entry(from, Some(to));
        return;
    }
    let services = app_services();
    let mut points = None;
    let mut renamed_override: Option<(PathBuf, PathBuf)> = None;
    state().update(|s| {
        let Some(idx) = s.rename_target else {
            return;
        };
        let new_name = s.rename_draft.trim().to_owned();
        if let Some(error) = super::project::name_error(&new_name) {
            s.rename_error = Some(error);
            return;
        }
        let Some(file) = s.files.get(idx).cloned() else {
            s.rename_target = None;
            return;
        };
        if new_name == file.display_name.as_str() {
            s.rename_target = None;
            s.rename_draft.clear();
            s.rename_error = None;
            return;
        }
        let Some(parent_dir) = file.full_path.parent() else {
            s.rename_error = Some(nsh_core::t!("status.err_resolve_parent").into());
            return;
        };
        let new_full_path = parent_dir.join(&new_name);
        if let Err(err) = services
            .project
            .rename_project_file(&file.full_path, &new_full_path)
        {
            s.rename_error =
                Some(format!("{}: {err}", nsh_core::t!("status.err_rename_failed")).into());
            return;
        }

        let old_rel = file.path.clone();
        let new_rel: SharedString = match old_rel.rsplit_once('/') {
            Some((dir_prefix, _)) => format!("{dir_prefix}/{new_name}").into(),
            None => new_name.clone().into(),
        };
        let new_lang = s
            .formats
            .get(&file.full_path)
            .and_then(|o| o.language)
            .unwrap_or_else(|| language_for_prefs(&new_full_path, &s.preferences));
        let new_media = open_deveco_core::MediaKind::from_path(&new_full_path).is_some();

        super::tree_view::renamed_file(s, &file.full_path, &new_full_path);
        if let Some(view) = s.groups.presentation.remove(&file.full_path) {
            s.groups.presentation.insert(new_full_path.clone(), view);
        }
        if s.breakpoints.iter().any(|point| {
            super::debug::same_source_path(&point.file, &file.full_path)
                || point.after.as_ref().is_some_and(|(dep_file, _)| {
                    super::debug::same_source_path(dep_file, &file.full_path)
                })
        }) {
            let mut moved = s.breakpoints.clone();
            for point in &mut moved {
                if super::debug::same_source_path(&point.file, &file.full_path) {
                    point.file = new_full_path.clone();
                    point.verified = false;
                    point.verification_message = None;
                }
                if let Some((dep_file, _)) = point.after.as_mut()
                    && super::debug::same_source_path(dep_file, &file.full_path)
                {
                    *dep_file = new_full_path.clone();
                }
            }
            points = Some(moved);
        }
        for snap in &mut s.removed_line_breakpoints {
            if super::debug::same_source_path(&snap.path, &file.full_path) {
                snap.path = new_full_path.clone();
            }
        }
        if let Some(entry) = s.files.get_mut(idx) {
            s.navigation.rename(&entry.full_path, &new_full_path);
            if let Some(format) = s.formats.remove(&entry.full_path) {
                if format.language.is_some() {
                    renamed_override = Some((entry.full_path.clone(), new_full_path.clone()));
                }
                s.formats.insert(new_full_path.clone(), format);
            }
            entry.full_path = new_full_path;
            entry.path = new_rel.clone();
            entry.display_name = new_name.clone().into();
            entry.language = new_lang;
            if new_media {
                let _ = services.lsp.close_document(&file.full_path);
            } else if let Some(text) = &entry.content {
                s.workspace_symbol_results
                    .retain(|symbol| symbol.file != file.full_path);
                let _ = services.lsp.close_document(&file.full_path);
                let _ = services.lsp.open_document(&entry.full_path, new_lang, text);
            }
        }
        for node in &mut s.tree_nodes {
            if node.file_index == Some(idx) {
                let old_id = node.id.clone();
                node.id = node.id.rsplit_once('/').map_or_else(
                    || new_name.clone().into(),
                    |(prefix, _)| format!("{prefix}/{new_name}").into(),
                );
                super::tree_ops::renamed(&old_id, &node.id);
                node.name = new_name.clone().into();
                node.language = (new_lang != LanguageId::PlainText).then_some(new_lang);
            }
        }

        super::tree_view::changed(s);
        if s.active_file_index == Some(idx) {
            refresh_active_lsp_analysis(&services, s);
        }

        s.rename_target = None;
        s.rename_draft.clear();
        s.rename_error = None;
        s.status_message = StatusText::Custom(
            format!(
                "{}{} -> {}",
                nsh_core::t!("status.renamed_file"),
                old_rel,
                new_rel
            )
            .into(),
        );
        push_log(s, format!("[fs] {}", s.status_message.resolve()));
    });
    super::navigation::flush();
    if let Some(points) = points {
        super::debug::update_breakpoints(points, None);
    }
    if let Some((old_path, new_path)) = renamed_override {
        rename_syntax_override(&old_path, new_path);
    }
}

pub fn update_active_content(next: SharedString) {
    if let Some(index) = active_file_index() {
        update_file_content(index, next);
    }
}

pub(crate) fn update_file_content(idx: usize, next: SharedString) {
    let services = app_services();
    let encoded = state().with_untracked(|s| {
        let file = s.files.get(idx)?;
        if super::tree_view::readonly(s, &file.full_path)
            || open_deveco_core::MediaKind::from_path(&file.full_path)
                == Some(open_deveco_core::MediaKind::Raster)
            || analysis::is_package(&file.full_path)
        {
            return None;
        }
        let encoded = super::format::encode(s, file, next);
        (file.content.as_ref() != Some(&encoded)).then_some(encoded)
    });
    let Some(next) = encoded else {
        return;
    };
    let mut bp_sync = None;
    state().update(|s| {
        let (full_path, language, prev_content, next, media) = {
            let Some(file) = s.files.get_mut(idx) else {
                return;
            };
            if file.content.as_ref() == Some(&next) {
                return;
            }
            let prev_content = file.content.clone();
            super::navigation::edited(
                &mut s.navigation,
                &file.full_path,
                prev_content.as_deref().unwrap_or(""),
                &next,
            );
            file.content = Some(next.clone());
            file.dirty = true;
            let media = open_deveco_core::MediaKind::from_path(&file.full_path).is_some();
            (
                file.full_path.clone(),
                file.language,
                prev_content,
                next,
                media,
            )
        };
        super::format::clear_encoding_only_dirty(&mut s.formats, &full_path);
        bp_sync = super::debug::migrate_breakpoints_on_edit(
            s,
            &full_path,
            prev_content.as_deref().unwrap_or(""),
            &next,
            true,
        );
        s.promote(idx);
        super::banners::note_edit(s, &full_path);
        if !media {
            let _ = services
                .lsp
                .change_document(&full_path, language, next.as_str());
            if s.active_file_index == Some(idx) {
                refresh_active_lsp_analysis(&services, s);
            }
        }
    });
    super::debug::apply_breakpoint_edit_sync(bp_sync);
    super::navigation::flush();
    if active_file_index() == Some(idx) {
        refresh_signature_help();
    }
}

pub fn save_active_file() {
    if !crate::editor::manifest::apply_if_open() {
        return;
    }
    if let Some(index) = active_file_index()
        && prepare_save_conflict(index, None).is_some()
    {
        return;
    }
    super::lsp::save::save();
}

pub(super) fn write_active_file() {
    if let Some(index) = active_file_index() {
        super::requests::cancel_save(index);
        write_file(index, None);
    }
}

/// A user can keep typing while optional save actions run. In that case
/// persist the revision they saved and keep subsequent edits dirty.
pub(super) fn write_file(idx: usize, requested: Option<SharedString>) {
    let _ = write_file_inner(idx, requested, false, true);
}

/// Save the buffer before an encoding reload and report whether the write
/// succeeded, leaving the dirty state untouched on failure.
pub(super) fn save_for_encoding_reload(idx: usize) -> bool {
    super::requests::cancel_save(idx);
    write_file_inner(idx, None, false, true)
}

pub(super) fn write_file_verified(idx: usize, requested: Option<SharedString>) {
    let _ = write_file_inner(idx, requested, false, false);
}

fn write_file_inner(
    idx: usize,
    requested: Option<SharedString>,
    force: bool,
    enforce_will_save: bool,
) -> bool {
    if !force && prepare_save_conflict(idx, requested.as_ref()).is_some() {
        return false;
    }
    let mut request_snapshot = requested.clone();
    if enforce_will_save {
        let hook_input = state().with_untracked(|s| {
            let file = s.files.get(idx)?;
            if analysis::is_package(&file.full_path)
                || super::tree_view::readonly(s, &file.full_path)
                || open_deveco_core::MediaKind::from_path(&file.full_path)
                    == Some(open_deveco_core::MediaKind::Raster)
            {
                return None;
            }
            let content = file.content.as_ref()?;
            let snapshot = request_snapshot.clone().unwrap_or_else(|| content.clone());
            Some((file.full_path.clone(), s.project.root.clone(), snapshot))
        });
        if let Some((path, root, snapshot)) = hook_input {
            match super::lsp::save::enforce_sync_will_save(
                &path,
                &root,
                snapshot.as_str(),
                "manual",
            ) {
                Ok(Some(transformed)) => {
                    let next: SharedString = transformed.into();
                    request_snapshot = Some(next.clone());
                    if requested.is_none() {
                        state().update(|s| {
                            if let Some(file) = s.files.get_mut(idx)
                                && file.full_path == path
                                && file.content.as_ref() == Some(&snapshot)
                            {
                                file.content = Some(next.clone());
                            }
                        });
                    }
                }
                Ok(None) => {}
                Err(reason) => {
                    log::warn!("Save blocked by document.willSave: {reason}");
                    state().update(|s| {
                        s.status_message = StatusText::Custom(reason.clone().into());
                        push_log(s, format!("[document.willSave] {reason}"));
                    });
                    return false;
                }
            }
        }
    }
    let requested = request_snapshot;
    let mut profile = false;
    let mut written = None;
    let mut encoding_failure: Option<EncodingConflict> = None;
    let services = app_services();
    state().update(|s| {
        if s.files.get(idx).is_none_or(|file| {
            analysis::is_package(&file.full_path) || super::tree_view::readonly(s, &file.full_path)
        }) {
            return;
        }
        let changed = s.files[idx].dirty;
        let tracked = s
            .files
            .get(idx)
            .and_then(|file| history_owner(s, &file.full_path));
        let encoding = super::format::encoding_for(s, &s.files[idx].full_path);
        let disk_encoding = super::format::disk_encoding_for(s, &s.files[idx].full_path);
        let (full_path, rel_path, saved_snapshot, write_res) = {
            let Some(file) = s.files.get_mut(idx) else {
                return;
            };
            // Raster media is rendered from disk; never overwrite it with the
            // empty placeholder buffer that keeps the tab model uniform. SVG
            // source is editable so the vector preview updates live.
            if open_deveco_core::MediaKind::from_path(&file.full_path)
                == Some(open_deveco_core::MediaKind::Raster)
            {
                return;
            }
            let Some(content) = file.content.as_ref() else {
                return;
            };
            let full_path = file.full_path.clone();
            let rel_path = file.path.to_string();
            let raw_snapshot = requested.unwrap_or_else(|| content.clone());
            let snapshot = super::format::normalize_for_disk(raw_snapshot.as_str(), encoding)
                .unwrap_or_else(|| raw_snapshot.clone());
            let bytes = match super::format::encode_bytes(snapshot.as_str(), encoding) {
                Ok(bytes) => bytes,
                Err(problem) => {
                    let message = nsh_core::t!(
                        "status.save_encoding_conflict",
                        encoding = encoding.label(),
                        file = rel_path
                    );
                    s.status_message = StatusText::Custom(message.clone().into());
                    push_log(s, format!("[fs] {message}"));
                    log::warn!(
                        "Save blocked for {rel_path}: {encoding:?} cannot represent all characters"
                    );
                    encoding_failure = Some(EncodingConflict {
                        path: full_path,
                        label: rel_path,
                        encoding,
                        snapshot,
                        problem,
                    });
                    return;
                }
            };
            let saved_text = std::str::from_utf8(&bytes).ok().map(str::to_owned);
            let res = if let Some((owner, path)) = &tracked {
                services.project.write_history_encoded_document(
                    owner,
                    Path::new(path),
                    &bytes,
                    disk_encoding,
                )
            } else {
                services
                    .project
                    .write_project_file_bytes(&full_path, &bytes)
            };
            if res.is_ok() && *content == raw_snapshot {
                file.dirty = false;
                if snapshot != raw_snapshot {
                    file.content = Some(snapshot.clone());
                } else if let Some(text) = &saved_text
                    && file.content.as_deref() != Some(text.as_str())
                {
                    file.content = Some(text.clone().into());
                }
            }
            let saved_snapshot: SharedString =
                saved_text.map_or_else(|| snapshot.clone(), |text| text.into());
            (full_path, file.path.clone(), saved_snapshot, res)
        };
        match write_res {
            Ok(()) => {
                super::format::mark_saved(&mut s.formats, &full_path);
                super::format::record_disk_encoding(&mut s.formats, &full_path, encoding);
                if let Some(history) = s.plugin_undo.as_mut() {
                    history.saved(&full_path, &saved_snapshot);
                }
                profile = full_path == s.project.root.join("build-profile.json5");
                super::banners::note_edit(s, &full_path);
                log::info!("Saved file {}", rel_path);
                crate::plugins::saved(&full_path);
                if changed {
                    super::build::saved(s, &full_path)
                }
                if !s.preview_watched {
                    s.preview_revision = s.preview_revision.wrapping_add(1);
                }
                if s.active_file_index == Some(idx) {
                    refresh_active_lsp_analysis(&services, s);
                }
                s.status_message = StatusText::Custom(
                    format!("{}{rel_path}", nsh_core::t!("status.saved_file")).into(),
                );
                push_log(s, format!("[fs] {}", s.status_message.resolve()));
                written = Some((full_path, saved_snapshot, encoding));
            }
            Err(err) => {
                log::error!("Failed to save active file {rel_path}: {err}");
                s.status_message = StatusText::Custom(
                    format!("{}: {err}", nsh_core::t!("status.save_file_failed")).into(),
                );
                push_log(
                    s,
                    format!(
                        "[fs] {} ({rel_path}): {err}",
                        nsh_core::t!("status.save_file_failed")
                    ),
                );
            }
        }
    });
    if let Some(conflict) = encoding_failure {
        if let Some(d) = disk_sync() {
            d.update(|d| d.encoding_dialog = Some(conflict));
        }
        return false;
    }
    if let Some((path, snapshot, encoding)) = written {
        if has_disk_baseline(&path)
            || read_disk_text_with_encoding(&services, encoding, &path)
                .ok()
                .as_deref()
                == Some(snapshot.as_str())
        {
            record_disk_baseline(path.clone(), snapshot.clone());
        }
        if let Err(e) = services
            .lsp
            .did_save(&path, &super::format::display(snapshot))
        {
            log::warn!("LSP didSave: {e}");
        }
        super::todo::refresh_file(&path);
        if nsh_core::prelude::try_global::<()>().is_some()
            && let Some((root, relative)) = super::git::locate(&path)
        {
            crate::plugins::vcs::diff_tabs::refresh_path(&root, &relative);
            super::git::refresh();
        }
        super::testing::saved();
        super::inspection::changed();
        if profile {
            super::migration::profile_changed();
        }
        return true;
    }
    super::testing::saved();
    super::inspection::changed();
    if profile {
        super::migration::profile_changed();
    }
    false
}

/// Accept only an unambiguous source already indexed by the open project.
/// Ark runtime URLs can prepend a device path or a bundle/module prefix.
pub(crate) fn open_profile_source(module: &str, line: u32, column: u32) -> bool {
    let path = module
        .rsplit('|')
        .next()
        .unwrap_or_default()
        .replace('\\', "/");
    let path = std::path::Path::new(&path);
    let file = state().with_untracked(|s| {
        let mut candidates = s.files.iter().filter(|file| {
            let rel = std::path::Path::new(file.path.as_str());
            path.ends_with(rel) || rel.ends_with(path)
        });
        let first = candidates.next()?;
        candidates.next().is_none().then(|| first.full_path.clone())
    });
    if let Some(file) = file {
        open_diagnostic_location(file, line, column);
        true
    } else {
        false
    }
}

/// Drop a clean cached buffer so reopening reads the disk revision again.
/// Used when a detached window hands a saved document back to its origin.
pub(crate) fn reload_clean_path(path: &Path) {
    let mut cleared = false;
    state().update(|s| {
        if let Some(file) = s.files.iter_mut().find(|file| file.full_path == path)
            && !file.dirty
        {
            file.content = None;
            cleared = true;
        }
    });
    if cleared {
        clear_disk_path(path);
    }
}

pub fn open_diagnostic_location(file: PathBuf, line: u32, column: u32) {
    let _ = try_open_diagnostic_location(file, line, column);
}

/// Opens a source location and reports whether an editor tab now shows it.
/// Missing or unreadable files return `false` so callers can show feedback.
pub fn try_open_diagnostic_location(file: PathBuf, line: u32, column: u32) -> bool {
    // Use the normal open path for indexed files as well. This registers
    // the formerly unopened buffer with the LSP and reloads clean stale tabs.
    let existing = indexed_file(&file);
    if let Some(idx) = existing {
        state().update(super::navigation::remember);
        // Focus the group already showing the file instead of duplicating its
        // tab into the focused split.
        select_with(idx, false, true);
        state().update(|s| {
            if s.active_file_index == Some(idx) {
                super::navigation::request(s, line, column);
                s.status_message =
                    StatusText::Custom(format!("{}:{line}:{column}", file.display()).into());
            }
        });
        return true;
    }
    let services = app_services();
    let encoding = state().with_untracked(|s| super::format::disk_encoding_for(s, &file));
    let mut opened = false;
    let mut baseline = None;
    state().update(|s| {
        let media = open_deveco_core::MediaKind::from_path(&file).is_some();
        let raster = open_deveco_core::MediaKind::from_path(&file)
            == Some(open_deveco_core::MediaKind::Raster);
        let readable = if raster {
            file.is_file().then(String::new)
        } else if file.is_file() {
            read_disk_text_with_encoding(&services, encoding, &file).ok()
        } else {
            None
        };
        if let Some(text) = readable {
            let rel = open_deveco_core::path::to_posix_rel_path(&s.project.root, &file)
                .unwrap_or_else(|| file.display().to_string());
            let name = file
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("file")
                .to_owned();
            let language = language_for_prefs(&file, &s.preferences);
            super::tree_view::register_extra_file(s, &file);
            let idx = s.files.len();
            s.files.push(FileEntry {
                full_path: file.clone(),
                path: rel.into(),
                display_name: name.into(),
                language,
                content: Some(text.clone().into()),
                dirty: false,
                pinned: false,
            });
            super::navigation::remember(s);
            let group = s.groups.focused;
            s.join_group(idx, group);
            s.active_file_index = Some(idx);
            s.navigation.visit_file(&file);
            super::navigation::request(s, line, column);
            if !raster {
                super::format::record_disk_encoding(&mut s.formats, &file, encoding);
                baseline = Some((file.clone(), text.clone().into()));
            }
            if !media {
                let _ = services.lsp.open_document(&file, language, &text);
                refresh_active_lsp_analysis(&services, s);
            }
            s.status_message =
                StatusText::Custom(format!("{}:{line}:{column}", file.display()).into());
            opened = true;
        }
    });
    if let Some((path, text)) = baseline {
        record_disk_baseline(path, text);
    }
    opened
}

/// 返回当前激活文件对应的诊断信息（供编辑器内联波浪线高亮）。
pub fn active_file_diagnostics() -> Vec<Diagnostic> {
    pane_diagnostics(focused_group())
}

#[cfg(test)]
pub(crate) fn seed_active_diagnostics(diagnostics: Vec<Diagnostic>) {
    state().update(|s| s.diagnostics = diagnostics);
}

/// 读取并消费待跳转的光标行列位置（0-based）。
pub(crate) fn has_pending_jump() -> bool {
    state().with(|s| s.pending_jump.is_some())
}

#[cfg(test)]
pub(crate) fn pending_jump_target() -> Option<(u32, u32)> {
    state().with(|s| s.pending_jump)
}

pub fn take_pending_jump() -> Option<(u32, u32)> {
    state().with_untracked(|s| s.pending_jump).inspect(|_| {
        state().update(|s| s.pending_jump = None);
    })
}

pub(super) fn indexed_file(path: &Path) -> Option<usize> {
    state().with(|s| {
        let find = |p: &Path| s.files.iter().position(|file| file.full_path == p);
        find(path).or_else(|| {
            let canonical = open_deveco_core::path::canonicalize_clean(path).ok()?;
            find(&canonical).or_else(|| {
                s.files.iter().position(|file| {
                    open_deveco_core::path::canonicalize_clean(&file.full_path)
                        .is_ok_and(|p| p == canonical)
                })
            })
        })
    })
}

pub fn open_tab_by_path(full_path: &Path) {
    if analysis::is_package(full_path) {
        analysis::open_package(full_path.to_path_buf());
    } else if let Some(idx) = indexed_file(full_path) {
        select_file(idx);
    } else {
        open_diagnostic_location(full_path.to_path_buf(), 1, 1);
    }
}

pub(crate) fn source_text_for_path(path: &std::path::Path) -> Option<String> {
    state().with(|s| {
        s.files
            .iter()
            .find(|file| file.full_path == path)
            .or_else(|| {
                s.files
                    .iter()
                    .find(|file| file.full_path.ends_with(path) || path.ends_with(&file.full_path))
            })
            .and_then(|file| file.content.as_ref().map(ToString::to_string))
    })
}

pub(crate) fn active_file_snapshot() -> Option<(PathBuf, SharedString)> {
    active_file_snapshot_in(focused_group())
}

pub(crate) fn active_file_snapshot_in(
    group: impl Into<GroupId>,
) -> Option<(PathBuf, SharedString)> {
    let group = group.into();
    state().with(|s| {
        s.pane_index(group)
            .and_then(|idx| s.files.get(idx))
            .filter(|f| open_deveco_core::MediaKind::from_path(&f.full_path).is_none())
            .map(|f| (f.full_path.clone(), f.content.clone().unwrap_or_default()))
    })
}

// Watcher rescans can reorder the file list, detach a folder, or move
// ownership to a newly attached nested workspace while a dialog is open.
pub(crate) fn history_file_is_current(target: &HistoryTarget, path: &Path) -> bool {
    state().with_untracked(|s| {
        s.local_history_modal.as_ref() == Some(target)
            && history_owner(s, path)
                .is_some_and(|(root, relative)| root == target.root && relative == target.path)
            && s.files.iter().any(|file| file.full_path == path)
    })
}

pub(crate) fn history_buffer(path: &Path) -> Option<String> {
    state().with_untracked(|s| {
        s.files
            .iter()
            .find(|f| f.full_path == path && f.dirty)
            .and_then(|file| file.content.as_ref().map(ToString::to_string))
    })
}

pub(crate) fn check_history_targets(
    paths: &std::collections::HashSet<PathBuf>,
    replace_file: bool,
) -> Result<(), String> {
    state().with_untracked(|s| {
        let blocked = || nsh_core::t!("modals.history_not_editable");
        if paths.iter().any(|path| super::tree_view::readonly(s, path)) {
            return Err(blocked());
        }
        for file in &s.files {
            if paths.contains(&file.full_path)
                && (super::format::read_only(s, file)
                    || open_deveco_core::MediaKind::from_path(&file.full_path).is_some())
            {
                return Err(blocked());
            }
            if file.dirty
                && file.full_path.ancestors().any(|path| paths.contains(path))
                && (!replace_file
                    || paths.len() != 1
                    || !paths.contains(&file.full_path)
                    || file.content.is_none())
            {
                return Err(nsh_core::t!("history_tools.unsaved"));
            }
        }
        Ok(())
    })
}

#[allow(dead_code)]
pub(crate) fn history_restored(paths: &[PathBuf], backed_up: Option<&str>) {
    history_restored_encoded(paths, backed_up, &[]);
}

pub(crate) fn history_restored_encoded(
    paths: &[PathBuf],
    backed_up: Option<&str>,
    encodings: &[(PathBuf, Option<open_deveco_core::FileEncoding>)],
) {
    if let ([path], Some(before)) = (paths, backed_up) {
        // Never clear edits made after the confirmation.
        state().update(|s| {
            if let Some(file) = s
                .files
                .iter_mut()
                .find(|f| f.full_path == *path && f.dirty && f.content.as_deref() == Some(before))
            {
                file.dirty = false;
            }
        });
    }
    if !encodings.is_empty() {
        state().update(|s| {
            for (path, encoding) in encodings {
                if let Some(encoding) = encoding {
                    super::format::restore_disk_encoding(s, path, *encoding);
                }
            }
        });
    }
    if let [path] = paths {
        crate::plugins::saved(path);
    }
    files_written(paths);
    set_status_custom(format!(
        "{} ({})",
        nsh_core::t!("history_tools.restored"),
        paths.len()
    ));
}

pub fn editor_cursor_pos() -> (u32, u32) {
    state().with(|s| (s.editor_cursor_line, s.editor_cursor_col))
}

pub fn set_editor_cursor_pos(line1: u32, col1: u32) {
    let clamped_line1 = line1.max(1);
    let clamped_col1 = col1.max(1);
    let line0 = line1.saturating_sub(1);
    let col0 = col1.saturating_sub(1);
    let needs_update = state().with_untracked(|s| {
        let group_cursor = s
            .groups
            .group(s.groups.focused)
            .is_some_and(|g| g.cursor != (line0, col0));
        s.navigation.arriving
            || s.editor_cursor_line != clamped_line1
            || s.editor_cursor_col != clamped_col1
            || s.cursor_line != line0
            || s.cursor_column != col0
            || group_cursor
            || (s.pending_jump.is_none() && s.editor_cursor_line.abs_diff(line1) >= 5)
    });
    if !needs_update {
        return;
    }
    let mut jumped = false;
    state().update(|s| {
        jumped = super::navigation::moved(s, line1);
        s.editor_cursor_line = clamped_line1;
        s.editor_cursor_col = clamped_col1;
        s.cursor_line = line0;
        s.cursor_column = col0;
        let focused = s.groups.focused;
        if let Some(group) = s.groups.group_mut(focused) {
            group.cursor = (line0, col0);
        }
        if jumped {
            super::navigation::record_current_location(s);
        }
    });
}

pub(crate) fn local_history_modal() -> Option<HistoryTarget> {
    state().with(|s| s.local_history_modal.clone())
}

pub fn close_local_history_modal() {
    state().update(|s| s.local_history_modal = None);
}

#[derive(Clone, Default)]
struct ColumnSelection(bool);

pub fn column_selection_mode() -> bool {
    crate::projects::local::<ColumnSelection>().with(|c| c.0)
}

pub fn toggle_column_selection_mode() {
    crate::projects::local::<ColumnSelection>().update(|c| c.0 = !c.0);
    let enabled = column_selection_mode();
    state().update(|s| {
        s.status_message = StatusText::DebugNotice(
            nsh_core::t!(if enabled {
                "editor.column_selection_on"
            } else {
                "editor.column_selection_off"
            })
            .into(),
        );
    });
}

fn edit_general(f: impl FnOnce(&mut open_deveco_core::model::GeneralOptions) + Copy) {
    super::settings::quick_preference(|p| f(&mut p.editor_options.general));
}

pub(crate) fn toggle_whitespaces() {
    edit_general(|g| g.whitespaces = !g.whitespaces);
}
pub(crate) fn toggle_indent_guides() {
    edit_general(|g| g.indent_guides = !g.indent_guides);
}
pub(crate) fn toggle_active_line() {
    edit_general(|g| g.active_line = !g.active_line);
}
pub(crate) fn toggle_line_numbers() {
    edit_general(|g| g.line_numbers = !g.line_numbers);
}
pub(crate) fn toggle_rulers() {
    edit_general(|g| g.rulers = !g.rulers);
}
pub(crate) fn toggle_scroll_beyond_last_line() {
    edit_general(|g| g.scroll_beyond_last_line = !g.scroll_beyond_last_line);
}
pub(crate) fn toggle_ligatures() {
    super::settings::quick_preference(|p| p.ligatures = !p.ligatures);
}

pub(crate) fn sticky_lines_enabled() -> bool {
    editor_pref(|p| p.editor_options.sticky_lines.enabled)
}
pub(crate) fn sticky_lines_max() -> u8 {
    editor_pref(|p| p.editor_options.sticky_lines.max_lines.clamp(1, 10))
}
pub(crate) fn toggle_sticky_lines() {
    super::settings::quick_preference(|p| {
        p.editor_options.sticky_lines.enabled = !p.editor_options.sticky_lines.enabled
    });
}
pub(crate) fn set_sticky_lines_max(lines: u8) {
    let lines = lines.clamp(1, 10);
    super::settings::quick_preference(|p| p.editor_options.sticky_lines.max_lines = lines);
}

pub fn reload_all_from_disk() {
    let services = app_services();
    let paths: Vec<(usize, std::path::PathBuf, open_deveco_core::FileEncoding)> = state()
        .with_untracked(|s| {
            s.files
                .iter()
                .enumerate()
                .filter(|(i, f)| {
                    !f.dirty
                        && super::format::is_text(&f.full_path)
                        && (s.open_tabs.contains(i) || f.content.is_some())
                })
                .map(|(i, f)| {
                    (
                        i,
                        f.full_path.clone(),
                        super::format::disk_encoding_for(s, &f.full_path),
                    )
                })
                .collect()
        });
    let mut reloaded = 0usize;
    let mut bp_syncs = Vec::new();
    let mut disk_ops = Vec::new();
    for (idx, path, encoding) in paths {
        if let Ok(decoded) = read_disk_text_with_encoding(&services, encoding, &path) {
            state().update(|s| {
                if let Some(sync) = apply_disk_reload(s, &services, idx, decoded, &mut disk_ops) {
                    bp_syncs.push(sync);
                }
            });
            reloaded += 1;
        }
    }
    apply_disk_sync_ops(disk_ops);
    super::debug::apply_breakpoint_edit_syncs(bp_syncs);
    state().update(|s| {
        if reloaded > 0 {
            refresh_active_lsp_analysis(&services, s);
        }
        s.status_message = StatusText::DebugNotice(
            format!("{} ({reloaded})", nsh_core::t!("menu.reload_all")).into(),
        );
    });
}

pub fn invalidate_caches() {
    state().update(|s| {
        s.hvigor = None;
        s.diagnostics.clear();
        s.status_message = StatusText::Key("status_bar.caches_invalidated");
    });
    super::refresh_workspace_tree();
    super::restart_language_servers();
}

/// Whether a file can be edited from a compare tab without bypassing readonly
/// rules, media previews or unsupported package archives.
pub(crate) fn compare_path_editable(path: &Path) -> bool {
    state().with(|s| super::format::is_text(path) && !super::tree_view::readonly(s, path))
}

/// Write one side of a compare tab. Open buffers go through the regular save
/// pipeline so encoding, history and LSP notifications stay consistent;
/// unindexed files use the project service and may create missing parents.
pub(crate) fn save_compare_path(path: &Path, text: &str) -> Result<(), String> {
    let services = app_services();
    let index = state().with_untracked(|s| s.files.iter().position(|f| f.full_path == path));
    if let Some(index) = index {
        if state().with_untracked(|s| {
            s.files
                .get(index)
                .is_some_and(|file| super::format::read_only(s, file))
        }) {
            return Err(nsh_core::t!("compare.read_only").to_string());
        }
        update_file_content(index, text.to_owned().into());
        write_file(index, None);
        if is_tab_dirty(index) {
            return Err(status_message().to_string());
        }
        return Ok(());
    }
    if !compare_path_editable(path) {
        return Err(nsh_core::t!("compare.read_only").to_string());
    }
    let root = state().with_untracked(|s| s.project.root.clone());
    let final_text = match super::lsp::save::enforce_sync_will_save(path, &root, text, "manual")? {
        Some(updated) => updated,
        None => text.to_owned(),
    };
    services
        .project
        .write_compare_file(path, &final_text)
        .map_err(|error| error.to_string())?;
    crate::plugins::saved(path);
    super::todo::refresh_file(path);
    set_status_custom(format!(
        "{}{}",
        nsh_core::t!("status.saved_file"),
        path.display()
    ));
    Ok(())
}

/// Create the secondary editor group for a compare tab when no source tab has
/// split the workspace yet.
pub(crate) fn ensure_compare_split(direction: SplitDirection) {
    state().update(|s| {
        if !s.groups.has_group(GroupId::SPLIT) {
            s.groups.split_group(GroupId::PRIMARY, direction);
        }
        if s.split_mode.is_none() {
            s.split_mode = Some(direction);
        }
    });
}

#[cfg(test)]
pub(crate) fn seed_test_files(entries: &[(&str, &str, bool, bool)]) {
    state().update(|s| {
        s.screen = AppScreen::Workspace;
        s.files = entries
            .iter()
            .map(|&(name, content, pinned, dirty)| FileEntry {
                full_path: PathBuf::from(name),
                path: name.to_owned().into(),
                display_name: name.to_owned().into(),
                language: open_deveco_core::LanguageId::ArkTs,
                content: Some(content.to_owned().into()),
                dirty,
                pinned,
            })
            .collect();
        s.open_tabs = (0..entries.len()).collect();
        s.active_file_index = (!entries.is_empty()).then_some(0);
    });
}

#[cfg(test)]
pub(crate) fn test_seed_language_files(entries: &[(&str, LanguageId, &str)]) {
    state().update(|s| {
        s.screen = AppScreen::Workspace;
        s.formats.clear();
        s.files = entries
            .iter()
            .map(|&(name, language, content)| FileEntry {
                full_path: PathBuf::from(name),
                path: name.to_owned().into(),
                display_name: name.to_owned().into(),
                language,
                content: Some(content.to_owned().into()),
                dirty: false,
                pinned: false,
            })
            .collect();
        s.open_tabs = (0..entries.len()).collect();
        s.active_file_index = (!entries.is_empty()).then_some(0);
    });
    if let Some(overrides) = syntax_overrides() {
        overrides.update(|m| m.0.clear());
    }
}

#[cfg(test)]
mod tab_tests {
    use super::*;
    use open_deveco_core::{CoreResult, ProjectTreeItem};
    use std::sync::Arc;

    struct DiskProject(std::sync::Mutex<Option<Vec<PathBuf>>>);
    impl open_deveco_core::ProjectService for DiskProject {
        fn name(&self) -> &'static str {
            "disk-conflict-test-project"
        }
        fn detect_project(&self, root: &Path) -> CoreResult<open_deveco_core::ProjectInfo> {
            Ok(open_deveco_core::ProjectInfo {
                arkui_x: None,
                name: "disk-conflict".into(),
                root: root.to_path_buf(),
                bundle_name: None,
                modules: Vec::new(),
                products: Vec::new(),
                build_modes: Vec::new(),
            })
        }
        fn list_recent_projects(&self) -> CoreResult<Vec<open_deveco_core::RecentProjectRecord>> {
            Ok(Vec::new())
        }
        fn save_recent_project(&self, _: &open_deveco_core::ProjectInfo) -> CoreResult<()> {
            Ok(())
        }
        fn list_project_files(&self, _: &Path) -> CoreResult<Vec<ProjectTreeItem>> {
            Ok(vec![ProjectTreeItem {
                relative_path: "A.ets".into(),
                name: "A.ets".into(),
                parent_relative_path: None,
                depth: 0,
                is_dir: false,
                language: Some(LanguageId::ArkTs),
                directory_role: None,
                module_kind: None,
                modified_ms: None,
            }])
        }
        fn read_project_file(&self, path: &Path) -> CoreResult<String> {
            std::fs::read_to_string(path)
                .map_err(|e| open_deveco_core::CoreError::Internal(e.to_string()))
        }
        fn write_project_file(&self, path: &Path, content: &str) -> CoreResult<()> {
            std::fs::write(path, content)
                .map_err(|e| open_deveco_core::CoreError::Internal(e.to_string()))
        }
        fn write_project_file_bytes(&self, path: &Path, content: &[u8]) -> CoreResult<()> {
            std::fs::write(path, content)
                .map_err(|e| open_deveco_core::CoreError::Internal(e.to_string()))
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
        fn index_resources(&self, _: &Path) -> CoreResult<Vec<open_deveco_core::ResourceEntry>> {
            Ok(Vec::new())
        }
        fn extract_outline(
            &self,
            _: &Path,
            _: &str,
        ) -> CoreResult<Vec<open_deveco_core::OutlineSymbol>> {
            Ok(Vec::new())
        }
        fn load_toolchain_settings(&self) -> CoreResult<open_deveco_core::ToolchainSettings> {
            Ok(Default::default())
        }
        fn save_toolchain_settings(
            &self,
            _: &open_deveco_core::ToolchainSettings,
        ) -> CoreResult<()> {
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
        fn save_log_level(&self, _: open_deveco_core::LogRecordLevel) -> CoreResult<()> {
            Ok(())
        }
        fn detect_toolchain_settings(&self) -> CoreResult<open_deveco_core::ToolchainSettings> {
            Ok(Default::default())
        }
        fn watch_workspace(&self, _: &Path) -> CoreResult<()> {
            Ok(())
        }
        fn take_workspace_changed(&self) -> bool {
            false
        }
        fn take_workspace_changes(&self) -> Option<Vec<PathBuf>> {
            self.0.lock().unwrap().take()
        }
        fn resolve_resource(&self, _: &Path, _: &str) -> CoreResult<Option<String>> {
            Ok(None)
        }
    }

    #[component]
    fn Rename() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        crate::plugins::initialize();
        seed_plugin_editor();
        state().update(|s| {
            let path = s.files[1].full_path.clone();
            s.breakpoints.push(SourceBreakpoint {
                file: path.clone(),
                verified: true,
                line: 17,
                ..Default::default()
            });
            s.groups.presentation.insert(
                path,
                Presentation {
                    wrap: Some(false),
                    zoom: 3,
                },
            );
        });
        begin_rename_tab(1);
        set_rename_draft("moved.rs".into());
        commit_rename_tab();
        state().with_untracked(|s| {
            let path = PathBuf::from("moved.rs");
            assert_eq!(s.files[1].full_path, path);
            assert_eq!(s.breakpoints[0].file, path);
            assert_eq!(s.breakpoints[0].line, 17);
            assert!(!s.breakpoints[0].verified);
            assert_eq!(s.groups.presentation[&path].zoom, 3);
            assert_eq!(s.groups.presentation[&path].wrap, Some(false));
        });
        crate::store::format::toggle_lock();
        begin_rename_tab(0);
        assert!(state().with_untracked(|s| s.rename_target.is_none()));
        text("Rename complete")
    }

    #[test]
    fn rename_moves_breakpoints_and_presentation_and_respects_the_lock() -> Result<(), String> {
        let config = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<Rename>());
        nsh_testing::Headless::start(config)
            .unwrap()
            .wait_for("Rename complete")
    }

    #[test]
    fn closing_the_last_split_tab_restores_the_remaining_caret() {
        let mut s = IdeState::default();
        s.files.push(FileEntry {
            full_path: "f0.ets".to_string().into(),
            path: "f0.ets".to_string().into(),
            display_name: "f0.ets".to_string().into(),
            language: open_deveco_core::LanguageId::PlainText,
            content: Some(String::new().into()),
            dirty: false,
            pinned: false,
        });
        s.open_tabs.push(0);
        s.active_file_index = Some(0);
        let split = s
            .groups
            .split_group(GroupId::PRIMARY, SplitDirection::Right)
            .unwrap();
        s.join_group(0, split);
        s.set_group_active(split, Some(0));
        s.split_mode = Some(SplitDirection::Right);
        (s.cursor_line, s.cursor_column) = (4, 14);
        s.change_group(split);
        (s.cursor_line, s.cursor_column) = (9, 1);
        remove_tab(&mut s, 0, split, true, &mut DeferredTabOps::default());
        reconcile_open_tabs(&mut s, Some(0), Some(0));
        assert_eq!(s.split_mode, None);
        assert_eq!(s.active_file_index, Some(0));
        assert_eq!((s.cursor_line, s.cursor_column), (4, 14));
        assert_eq!((s.editor_cursor_line, s.editor_cursor_col), (5, 15));
    }

    #[test]
    fn tab_policy_protects_dirty_and_pinned_files_and_uses_per_group_recency() {
        use open_deveco_core::model::{AfterClose, TabPolicy};
        let mut s = IdeState::default();
        for (i, name) in ["z.ts", "b.ts", "d.ts", "a.ts", "c.ts"]
            .into_iter()
            .enumerate()
        {
            s.open_tabs.push(i);
            s.files.push(FileEntry {
                full_path: PathBuf::from(name),
                path: name.into(),
                display_name: name.into(),
                language: LanguageId::TypeScript,
                content: None,
                dirty: i == 1,
                pinned: i == 0,
            });
        }
        s.active_file_index = Some(4);
        let split = s
            .groups
            .split_group(GroupId::PRIMARY, SplitDirection::Right)
            .unwrap();
        s.join_group(2, split);
        s.join_group(3, split);
        s.groups.primary_excluded.insert(2);
        s.groups.primary_excluded.insert(3);
        s.set_group_active(split, Some(3));
        s.navigation.visit_tab(&s.files[3].full_path);
        s.navigation.visit_tab(&s.files[2].full_path);
        s.preferences.editor_options.editor_tabs.limit = 4;
        s.preferences.editor_options.editor_tabs.policy = TabPolicy::Unused;
        let mut deferred = DeferredTabOps::default();
        enforce_tab_limit(&mut s, GroupId::PRIMARY, &mut deferred);
        enforce_tab_limit(&mut s, split, &mut deferred);
        assert_eq!(s.group_tabs(GroupId::PRIMARY), vec![0, 1, 4]);
        assert_eq!(s.group_tabs(split), vec![2, 3]);
        s.preferences.editor_options.editor_tabs.limit = 1;
        enforce_tab_limit(&mut s, split, &mut deferred);
        assert_eq!(s.group_tabs(split), vec![3]);
        assert_eq!(s.group_tabs(GroupId::PRIMARY), vec![0, 1, 4]);
        s.preferences.editor_options.editor_tabs.after_close = AfterClose::Recent;
        remove_tab(&mut s, 4, GroupId::PRIMARY, false, &mut deferred);
        reconcile_open_tabs(&mut s, Some(0), Some(4));
        assert_eq!(s.active_file_index, Some(0));
        enforce_tab_limit(&mut s, GroupId::PRIMARY, &mut deferred);
        assert_eq!(s.group_tabs(GroupId::PRIMARY), vec![0, 1]);
    }

    #[test]
    fn closing_unmodified_tabs_retires_only_their_symbols() {
        let mut s = IdeState::default();
        for (i, name) in ["pinned.demo", "dirty.demo", "old.demo"]
            .into_iter()
            .enumerate()
        {
            s.open_tabs.push(i);
            s.files.push(FileEntry {
                full_path: PathBuf::from(name),
                path: name.into(),
                display_name: name.into(),
                language: LanguageId::Plugin,
                content: None,
                dirty: i == 1,
                pinned: i == 0,
            });
            s.workspace_symbol_results.push(WorkspaceSymbol {
                file: PathBuf::from(name),
                name: name.into(),
                container: None,
                kind: Default::default(),
                range: Default::default(),
            });
        }
        s.active_file_index = Some(2);
        s.outline.push(OutlineSymbol {
            name: "old".into(),
            kind: "function".into(),
            line: 1,
            depth: 0,
            ..Default::default()
        });
        assert_eq!(
            retain_tabs(&mut s, |_, file| file.dirty, &mut DeferredTabOps::default()),
            1
        );
        reconcile_open_tabs(&mut s, None, Some(2));
        assert_eq!(s.active_file_index, Some(0));
        assert_eq!(s.open_tabs, vec![0, 1]);
        assert!(s.outline.is_empty());
        assert_eq!(s.workspace_symbol_results.len(), 2);
        assert_eq!(s.workspace_symbol_results[1].name, "dirty.demo");
    }

    #[test]
    fn closing_read_only_tabs_uses_file_state_and_protects_pinned_and_dirty_tabs() {
        let make_file = |name: &'static str, dirty: bool, pinned: bool| FileEntry {
            full_path: PathBuf::from(name),
            path: name.into(),
            display_name: name.into(),
            language: LanguageId::ArkTs,
            content: Some("body".into()),
            dirty,
            pinned,
        };
        let mut s = IdeState::default();
        s.files = vec![
            make_file("editable.ets", false, false),
            make_file("locked.ets", false, false),
            make_file("/sdk/api/readonly.ets", false, false),
            make_file("oh_modules/dep/index.ets", false, false),
            make_file("pinned-readonly.ets", false, true),
            make_file("dirty-readonly.ets", true, false),
        ];
        s.open_tabs = (0..s.files.len()).collect();
        s.active_file_index = Some(0);
        s.toolchain.sdk_path = Some("/sdk".into());
        for index in [1, 4, 5] {
            let path = s.files[index].full_path.clone();
            super::super::format::set_locked(&mut s, &path, true);
        }
        let git = crate::plugins::vcs::diff_tabs::GroupTabs {
            preview: false,
            review: false,
        };
        assert!(can_close_batch(
            &s,
            GroupId::PRIMARY,
            git,
            Closing::ReadOnly,
            None
        ));
        let plan = ClosePlan::capture(&s, GroupId::PRIMARY, git, Closing::ReadOnly, None).unwrap();
        assert_eq!(
            plan.tabs
                .iter()
                .map(|tab| tab.path.clone())
                .collect::<Vec<_>>(),
            vec![
                PathBuf::from("locked.ets"),
                PathBuf::from("/sdk/api/readonly.ets"),
                PathBuf::from("oh_modules/dep/index.ets"),
            ]
        );
        assert!(plan.tabs.iter().all(|tab| tab.dirty.is_none()));
        assert!(!plan.git.any());

        let editable_only = IdeState {
            files: vec![
                make_file("editable.ets", false, false),
                make_file("unmodified.ets", false, false),
            ],
            open_tabs: vec![0, 1],
            active_file_index: Some(0),
            ..Default::default()
        };
        assert!(!can_close_batch(
            &editable_only,
            GroupId::PRIMARY,
            git,
            Closing::ReadOnly,
            None
        ));

        let mut pinned_only = IdeState {
            files: vec![
                make_file("pinned-editable.ets", false, true),
                make_file("pinned-readonly.ets", false, true),
            ],
            open_tabs: vec![0, 1],
            active_file_index: Some(0),
            ..Default::default()
        };
        let pinned_path = pinned_only.files[1].full_path.clone();
        super::super::format::set_locked(&mut pinned_only, &pinned_path, true);
        assert!(!can_close_batch(
            &pinned_only,
            GroupId::PRIMARY,
            git,
            Closing::ReadOnly,
            None
        ));
        assert!(!can_close_batch(
            &pinned_only,
            GroupId::PRIMARY,
            git,
            Closing::All,
            None
        ));
    }

    #[test]
    fn package_tabs_cannot_split_and_do_not_pollute_split_state() {
        let s = IdeState {
            files: vec![
                FileEntry {
                    full_path: PathBuf::from("entry/build/entry-default-signed.hap"),
                    path: "entry/build/entry-default-signed.hap".into(),
                    display_name: "entry-default-signed.hap".into(),
                    language: LanguageId::PlainText,
                    content: None,
                    dirty: false,
                    pinned: false,
                },
                FileEntry {
                    full_path: PathBuf::from("entry/src/main/ets/Index.ets"),
                    path: "entry/src/main/ets/Index.ets".into(),
                    display_name: "Index.ets".into(),
                    language: LanguageId::ArkTs,
                    content: Some("".into()),
                    dirty: false,
                    pinned: false,
                },
            ],
            open_tabs: vec![0, 1],
            active_file_index: Some(0),
            ..Default::default()
        };
        assert!(!can_split_index(&s, 0));
        assert!(can_split_index(&s, 1));
    }

    #[test]
    fn selecting_package_tab_clears_active_file_diagnostics_and_counts() -> Result<(), String> {
        use nsh_testing::Headless;

        #[component]
        fn PackageDiagnosticsHarness() -> impl IntoElement {
            untracked(|| {
                crate::projects::test_scope();
                crate::i18n::init_i18n(crate::LanguageOption::En);
                state().update(|s| {
                    s.files = vec![
                        FileEntry {
                            full_path: PathBuf::from("/workspace/demo/Index.ets"),
                            path: "Index.ets".into(),
                            display_name: "Index.ets".into(),
                            language: LanguageId::ArkTs,
                            content: Some("export const a = 1;\n".into()),
                            dirty: false,
                            pinned: false,
                        },
                        FileEntry {
                            full_path: PathBuf::from("/workspace/demo/entry.hap"),
                            path: "entry.hap".into(),
                            display_name: "entry.hap".into(),
                            language: LanguageId::PlainText,
                            content: None,
                            dirty: false,
                            pinned: false,
                        },
                    ];
                    s.open_tabs = vec![0, 1];
                    s.active_file_index = Some(0);
                    s.diagnostics = vec![open_deveco_core::Diagnostic {
                        file: PathBuf::from("/workspace/demo/Index.ets"),
                        line: 1,
                        column: 1,
                        severity: open_deveco_core::DiagnosticSeverity::Error,
                        code: None,
                        message: "boom".into(),
                        range: None,
                    }];
                });
            });
            let status = signal(String::from("ready"));
            view().child(text(move || status.get())).child(
                nsh_base::button()
                    .test_id("verify")
                    .on_press(move || {
                        assert_eq!(super::build::diagnostics_counts(), (1, 0));
                        select_file(1);
                        assert_eq!(super::build::diagnostics_counts(), (0, 0));
                        assert!(super::build::diagnostics().is_empty());
                        status.set("ok".into());
                    })
                    .child(text("Verify")),
            )
        }

        let mut app = Headless::start(nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<
            PackageDiagnosticsHarness,
        >()))
        .unwrap();
        app.wait_for("text:ready")?;
        app.press("id:verify")?;
        app.wait_for("text:ok")?;
        Ok(())
    }

    #[test]
    fn clipboard_written_feedback_formats_localized_action_labels_without_build_logs()
    -> Result<(), String> {
        use nsh_core::element::ClipboardWrite;
        use nsh_testing::Headless;

        #[component]
        fn ClipboardFeedbackHarness() -> impl IntoElement {
            crate::projects::test_scope();
            crate::i18n::init_i18n(crate::LanguageOption::En);
            let root = PathBuf::from("/workspace/clipboard-test");
            seed_workspace_symbol_fixture(
                root.clone(),
                Vec::new(),
                vec![root.join("UNIQUE_WRITTEN_MARKER_323.ets")],
            );
            assert_eq!(
                clipboard_status_message(
                    ClipboardWrite::Written,
                    Some(&nsh_core::t!("context.copy_line")),
                ),
                Some("Copied Copy Line".to_owned())
            );
            assert_eq!(
                clipboard_status_message(
                    ClipboardWrite::Written,
                    Some(&nsh_core::t!("context.copy_symbol")),
                ),
                Some("Copied Copy Symbol Name".to_owned())
            );
            assert_eq!(
                clipboard_status_message(
                    ClipboardWrite::Written,
                    Some(&nsh_core::t!("tab_menu.copy_path_line")),
                ),
                Some("Copied Path with Line Number".to_owned())
            );
            assert_eq!(
                clipboard_status_message(ClipboardWrite::Written, None),
                None
            );
            assert_eq!(
                clipboard_status_message(ClipboardWrite::Requested, Some("ignored")),
                Some("Copy requested".to_owned())
            );
            assert_eq!(
                clipboard_status_message(ClipboardWrite::Failed, Some("ignored")),
                Some("Copy failed. Please try again.".to_owned())
            );

            apply_clipboard_outcome(
                &root,
                ClipboardWrite::Written,
                Some(&nsh_core::t!("tab_menu.copy_path_line")),
            );
            view()
                .child(text(|| format!("status={}", status_message())))
                .child(text(|| {
                    format!(
                        "build_count={}",
                        super::build_output::lines(super::build_output::Page::Build).len()
                    )
                }))
        }

        let config =
            nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<ClipboardFeedbackHarness>());
        let mut app = Headless::start(config).unwrap();
        app.wait_for("status=Copied Path with Line Number")?;
        app.wait_for("build_count=0")?;
        Ok(())
    }

    #[test]
    fn batch_close_enablement_and_capture_include_group_git_diff_tabs() {
        let make_file = |name: &'static str, pinned: bool, dirty: bool| FileEntry {
            full_path: PathBuf::from(name),
            path: name.into(),
            display_name: name.into(),
            language: open_deveco_core::LanguageId::ArkTs,
            content: Some("body".into()),
            dirty,
            pinned,
        };
        let preview_only = crate::plugins::vcs::diff_tabs::GroupTabs {
            preview: true,
            review: false,
        };
        let preview_and_review = crate::plugins::vcs::diff_tabs::GroupTabs {
            preview: true,
            review: true,
        };

        // Single source file + Git diff preview in the primary group.
        let single = IdeState {
            files: vec![make_file("main.ets", false, false)],
            open_tabs: vec![0],
            active_file_index: Some(0),
            ..Default::default()
        };
        assert!(can_close_batch(
            &single,
            GroupId::PRIMARY,
            preview_only,
            Closing::Others,
            Some(TabTarget::File(0)),
        ));
        assert!(can_close_batch(
            &single,
            GroupId::PRIMARY,
            preview_only,
            Closing::Right,
            Some(TabTarget::File(0)),
        ));
        assert!(!can_close_batch(
            &single,
            GroupId::PRIMARY,
            preview_only,
            Closing::Left,
            Some(TabTarget::File(0)),
        ));
        let others = ClosePlan::capture(
            &single,
            GroupId::PRIMARY,
            preview_only,
            Closing::Others,
            Some(TabTarget::File(0)),
        )
        .unwrap();
        assert!(others.tabs.is_empty());
        assert_eq!(others.git, preview_only);
        let right = ClosePlan::capture(
            &single,
            GroupId::PRIMARY,
            preview_only,
            Closing::Right,
            Some(TabTarget::File(0)),
        )
        .unwrap();
        assert!(right.tabs.is_empty());
        assert_eq!(right.git, preview_only);

        // Split group with pinned, clean target, dirty file, Git preview, and Git review tab.
        let mut split = IdeState {
            files: vec![
                make_file("pinned.ets", true, false),
                make_file("target.ets", false, false),
                make_file("dirty.ets", false, true),
            ],
            open_tabs: vec![0, 1, 2],
            ..Default::default()
        };
        let right_group = split
            .groups
            .split_group(GroupId::PRIMARY, SplitDirection::Right)
            .unwrap();
        for idx in 0..3 {
            split.join_group(idx, right_group);
        }
        split.groups.primary_excluded = [0, 1, 2].into_iter().collect();

        assert!(!can_close_batch(
            &split,
            right_group,
            preview_and_review,
            Closing::Left,
            Some(TabTarget::File(1)),
        ));
        let file_others = ClosePlan::capture(
            &split,
            right_group,
            preview_and_review,
            Closing::Others,
            Some(TabTarget::File(1)),
        )
        .unwrap();
        assert_eq!(file_others.tabs.len(), 1);
        assert_eq!(file_others.tabs[0].path, PathBuf::from("dirty.ets"));
        assert!(file_others.tabs[0].dirty.is_some());
        assert_eq!(file_others.git, preview_and_review);

        let from_preview_others = ClosePlan::capture(
            &split,
            right_group,
            preview_and_review,
            Closing::Others,
            Some(TabTarget::GitPreview),
        )
        .unwrap();
        let closed_paths: Vec<PathBuf> = from_preview_others
            .tabs
            .iter()
            .map(|t| t.path.clone())
            .collect();
        assert_eq!(
            closed_paths,
            vec![PathBuf::from("target.ets"), PathBuf::from("dirty.ets")]
        );
        assert_eq!(
            from_preview_others.git,
            crate::plugins::vcs::diff_tabs::GroupTabs {
                preview: false,
                review: true,
            }
        );

        let from_preview_right = ClosePlan::capture(
            &split,
            right_group,
            preview_and_review,
            Closing::Right,
            Some(TabTarget::GitPreview),
        )
        .unwrap();
        assert!(from_preview_right.tabs.is_empty());
        assert_eq!(
            from_preview_right.git,
            crate::plugins::vcs::diff_tabs::GroupTabs {
                preview: false,
                review: true,
            }
        );

        let from_review_left = ClosePlan::capture(
            &split,
            right_group,
            preview_and_review,
            Closing::Left,
            Some(TabTarget::GitReview),
        )
        .unwrap();
        assert_eq!(from_review_left.tabs.len(), 2);
        assert_eq!(from_review_left.git, preview_only);
        assert!(!can_close_batch(
            &split,
            right_group,
            preview_and_review,
            Closing::Right,
            Some(TabTarget::GitReview),
        ));
    }

    #[test]
    fn tab_insertion_applies_to_primary_and_split_open_paths() -> Result<(), String> {
        use nsh_testing::Headless;

        #[component]
        fn Harness() -> impl IntoElement {
            crate::projects::test_scope();
            crate::theme::apply_ide_theme();
            crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
            crate::plugins::initialize();
            seed_test_files(&[
                ("A.ets", "a", false, false),
                ("B.ets", "b", false, false),
                ("C.ets", "c", false, false),
                ("D.ets", "d", false, false),
            ]);
            let status = signal(String::from("ready"));
            view()
                .size_full()
                .flex_col()
                .child(
                    nsh_base::button()
                        .test_id("open-primary")
                        .on_press(move || {
                            state().update(|s| {
                                s.open_tabs = vec![0, 1, 2];
                                s.groups = Default::default();
                                s.active_file_index = Some(1);
                                if let Some(group) = s.groups.group_mut(GroupId::PRIMARY) {
                                    group.active = Some(1);
                                }
                                let tabs = &mut s.preferences.editor_options.editor_tabs;
                                tabs.insertion =
                                    open_deveco_core::model::TabInsertion::NextToCurrent;
                            });
                            select_file(3);
                            let order = state().with_untracked(|s| s.group_tabs(GroupId::PRIMARY));
                            assert_eq!(order, vec![0, 1, 3, 2]);
                            status.set(format!("primary {order:?}"));
                        })
                        .child(text("Open primary")),
                )
                .child(
                    nsh_base::button()
                        .test_id("open-split")
                        .on_press(move || {
                            state().update(|s| {
                                s.open_tabs = vec![0, 1, 2];
                                s.groups = Default::default();
                                s.active_file_index = Some(0);
                                let split = s
                                    .groups
                                    .split_group(GroupId::PRIMARY, SplitDirection::Right)
                                    .unwrap();
                                for index in 0..3 {
                                    s.join_group_appended(index, split);
                                }
                                s.groups.focused = split;
                                s.active_file_index = Some(1);
                                s.split_mode = Some(SplitDirection::Right);
                                s.split_file_index = Some(1);
                                if let Some(group) = s.groups.group_mut(split) {
                                    group.active = Some(1);
                                }
                                let tabs = &mut s.preferences.editor_options.editor_tabs;
                                tabs.insertion =
                                    open_deveco_core::model::TabInsertion::NextToCurrent;
                            });
                            select_file(3);
                            let (primary, split, active) = state().with_untracked(|s| {
                                (
                                    s.group_tabs(GroupId::PRIMARY),
                                    s.group_tabs(GroupId::SPLIT),
                                    s.active_file_index,
                                )
                            });
                            assert_eq!(primary, vec![0, 1, 2]);
                            assert_eq!(split, vec![0, 1, 3, 2]);
                            assert_eq!(active, Some(3));
                            status.set(format!("split {split:?}"));
                        })
                        .child(text("Open split")),
                )
                .child(text(move || status.get()))
        }

        let config = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<Harness>());
        let mut app = Headless::start(config).unwrap();
        app.wait_for("ready")?;
        app.press("id:open-primary")?;
        app.wait_for("primary [0, 1, 3, 2]")?;
        app.press("id:open-split")?;
        app.wait_for("split [0, 1, 3, 2]")?;
        Ok(())
    }

    #[test]
    fn preview_tab_reuse_follows_insertion_policy() -> Result<(), String> {
        use nsh_testing::Headless;

        #[component]
        fn Harness() -> impl IntoElement {
            crate::projects::test_scope();
            crate::theme::apply_ide_theme();
            crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
            crate::plugins::initialize();
            seed_test_files(&[
                ("A.ets", "a", false, false),
                ("B.ets", "b", false, false),
                ("C.ets", "c", false, false),
                ("P.ets", "p", false, false),
                ("D.ets", "d", false, false),
            ]);
            let status = signal(String::from("ready"));
            view()
                .size_full()
                .flex_col()
                .child(
                    nsh_base::button()
                        .test_id("open-preview")
                        .on_press(move || {
                            state().update(|s| {
                                s.open_tabs = vec![0, 1, 2, 3];
                                s.groups = Default::default();
                                s.active_file_index = Some(1);
                                if let Some(group) = s.groups.group_mut(GroupId::PRIMARY) {
                                    group.active = Some(1);
                                    group.preview = Some(3);
                                }
                                let tabs = &mut s.preferences.editor_options.editor_tabs;
                                tabs.preview = true;
                                tabs.insertion =
                                    open_deveco_core::model::TabInsertion::NextToCurrent;
                            });
                            crate::store::preview_file(4);
                            let (order, preview, active, old_open) = state().with_untracked(|s| {
                                (
                                    s.group_tabs(GroupId::PRIMARY),
                                    s.groups
                                        .group(GroupId::PRIMARY)
                                        .and_then(|group| group.preview),
                                    s.active_file_index,
                                    s.open_tabs.contains(&3),
                                )
                            });
                            assert_eq!(order, vec![0, 1, 4, 2]);
                            assert_eq!(preview, Some(4));
                            assert_eq!(active, Some(4));
                            assert!(!old_open);
                            assert!(crate::store::preview_tab(GroupId::PRIMARY, 4));
                            status.set(format!("preview {order:?}"));
                        })
                        .child(text("Open preview")),
                )
                .child(text(move || status.get()))
        }

        let config = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<Harness>());
        let mut app = Headless::start(config).unwrap();
        app.wait_for("ready")?;
        app.press("id:open-preview")?;
        app.wait_for("preview [0, 1, 4, 2]")?;
        Ok(())
    }

    #[test]
    fn batch_close_in_split_group_keeps_other_group_files_and_diff_tabs_intact()
    -> Result<(), String> {
        #[component]
        fn Harness() -> impl IntoElement {
            crate::projects::test_scope();
            crate::theme::apply_ide_theme();
            crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
            crate::plugins::initialize();
            seed_test_files(&[
                ("p.ets", "body-0", true, false),
                ("k.ets", "body-1", false, false),
                ("d.ets", "body-2", false, true),
                ("s.ets", "body-3", false, false),
            ]);
            select_file(1);
            split_tab_in(3, GroupId::PRIMARY, SplitDirection::Right, true);
            crate::plugins::vcs::diff_tabs::seed_preview(false, "a.ets");
            crate::plugins::vcs::diff_tabs::seed_preview(true, "b.ets");
            focus_group(GroupId::PRIMARY);

            view()
                .size_full()
                .flex_col()
                .child(
                    nsh_base::button()
                        .child(text("Run Close Others"))
                        .on_press(|| {
                            assert!(can_close_target_other_tabs(
                                GroupId::PRIMARY,
                                TabTarget::File(1),
                            ));
                            assert!(can_close_target_side_tabs(
                                GroupId::PRIMARY,
                                TabTarget::File(1),
                                false,
                            ));
                            assert!(!can_close_target_side_tabs(
                                GroupId::PRIMARY,
                                TabTarget::File(1),
                                true,
                            ));
                            close_target_other_tabs(GroupId::PRIMARY, TabTarget::File(1));
                        }),
                )
                .child(text(|| {
                    format!(
                        "State A {:?} {} B {:?} {}",
                        group_tabs(GroupId::PRIMARY),
                        crate::plugins::vcs::diff_tabs::has_preview(false),
                        group_tabs(GroupId::SPLIT),
                        crate::plugins::vcs::diff_tabs::has_preview(true),
                    )
                }))
                .child(when(
                    crate::editor::close::is_open,
                    crate::editor::close::dialog,
                ))
        }

        let config = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<Harness>());
        let mut app = nsh_testing::Headless::start(config).unwrap();
        app.wait_for("State A [0, 1, 2] true B [3] true")?;
        app.press("Run Close Others")?;
        app.wait_for("id:close-cancel")?;
        // Dirty confirmation open: diff tab in Group A must still be present.
        app.wait_for("State A [0, 1, 2] true B [3] true")?;
        app.press("id:close-cancel")?;
        app.wait_for_gone("id:close-cancel", std::time::Duration::from_secs(1))?;
        app.wait_for("State A [0, 1, 2] true B [3] true")?;

        app.press("Run Close Others")?;
        app.wait_for("id:close-discard")?;
        app.press("id:close-discard")?;
        app.wait_for("State A [0, 1] false B [3] true")
    }

    #[test]
    fn save_conflict_blocks_overwrite_and_reconciles_reload_overwrite_and_disk_race()
    -> Result<(), String> {
        use crate::services::{app_services, set_app_services};
        use open_deveco_core::{AppServices, CoreResult, Diagnostic, LanguageId};
        use std::sync::{Arc, Mutex};

        #[derive(Default)]
        struct DiskLsp {
            changes: Mutex<Vec<String>>,
            saves: Mutex<Vec<String>>,
        }
        impl open_deveco_core::LspService for DiskLsp {
            fn name(&self) -> &'static str {
                "disk-conflict-test-lsp"
            }
            fn open_document(&self, _: &Path, _: LanguageId, _: &str) -> CoreResult<()> {
                Ok(())
            }
            fn change_document(&self, _: &Path, _: LanguageId, content: &str) -> CoreResult<()> {
                self.changes.lock().unwrap().push(content.to_owned());
                Ok(())
            }
            fn did_save(&self, _: &Path, content: &str) -> CoreResult<()> {
                self.saves.lock().unwrap().push(content.to_owned());
                Ok(())
            }
            fn lint_document(&self, _: &Path, _: &str) -> CoreResult<Vec<Diagnostic>> {
                Ok(Vec::new())
            }
            fn format_document(&self, _: &Path, content: &str) -> CoreResult<String> {
                Ok(content.to_owned())
            }
        }

        struct Restore(AppServices);
        impl Drop for Restore {
            fn drop(&mut self) {
                set_app_services(self.0.clone());
            }
        }

        use nsh_core::prelude::*;

        #[derive(Clone)]
        struct TestCtx {
            root: PathBuf,
            file: PathBuf,
            lsp: Arc<DiskLsp>,
        }
        static CTX: Mutex<Option<TestCtx>> = Mutex::new(None);
        struct ClearCtx;
        impl Drop for ClearCtx {
            fn drop(&mut self) {
                *CTX.lock().unwrap() = None;
            }
        }
        let _clear = ClearCtx;

        let dir = tempfile::tempdir().unwrap();
        let root = open_deveco_core::path::normalize_workspace_path(dir.path());
        let file = root.join("A.ets");
        std::fs::write(&file, "v1").unwrap();

        let original = app_services();
        let _restore = Restore(original.clone());
        let lsp = Arc::new(DiskLsp::default());
        set_app_services(AppServices {
            project: Arc::new(DiskProject(Mutex::new(None))),
            lsp: lsp.clone(),
            ..original
        });
        *CTX.lock().unwrap() = Some(TestCtx { root, file, lsp });

        #[component]
        fn Harness() -> impl IntoElement {
            crate::projects::test_scope();
            crate::theme::apply_ide_theme();
            crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
            crate::plugins::initialize();
            let done = signal(false);
            let ctx = CTX.lock().unwrap().clone().unwrap();
            super::project::open_here(vec![ctx.root]);
            focus_group(GroupId::PRIMARY);
            select_file(0);

            view()
                .size_full()
                .flex_col()
                .child(crate::controls::secondary_button(
                    "Run Disk Conflict Store Check",
                    move || {
                        let file = ctx.file.clone();
                        let lsp = ctx.lsp.clone();

                        // External disk edit before refresh + local edit + Save blocks overwrite cleanly.
                        std::fs::write(&file, "external_v2").unwrap();
                        update_active_content("local_v1".into());
                        save_active_file();
                        assert_eq!(std::fs::read_to_string(&file).unwrap(), "external_v2");
                        assert!(is_tab_dirty(0));
                        assert!(lsp.saves.lock().unwrap().is_empty());
                        assert_eq!(disk_conflict().unwrap().disk_text.as_str(), "external_v2");
                        assert!(pane_disk_conflict(GroupId::PRIMARY).is_some());

                        // External disk changes a 2nd time while modal is open -> overwrite guard refreshes dialog instead of clobbering.
                        std::fs::write(&file, "external_v3").unwrap();
                        resolve_disk_conflict_overwrite(&file);
                        assert_eq!(std::fs::read_to_string(&file).unwrap(), "external_v3");
                        let refreshed = disk_conflict().unwrap();
                        assert_eq!(refreshed.disk_text.as_str(), "external_v3");
                        assert!(refreshed.notice.is_some());

                        // Confirming overwrite against latest disk snapshot writes local content and updates baseline.
                        resolve_disk_conflict_overwrite(&file);
                        assert_eq!(std::fs::read_to_string(&file).unwrap(), "local_v1");
                        assert!(!is_tab_dirty(0));
                        assert!(disk_conflict().is_none());
                        assert!(pane_disk_conflict(GroupId::PRIMARY).is_none());
                        assert_eq!(lsp.saves.lock().unwrap().as_slice(), ["local_v1"]);

                        // External change + Reload from Disk replaces buffer cleanly and updates LSP + reload_all_from_disk.
                        std::fs::write(&file, "external_v4").unwrap();
                        update_active_content("local_v2".into());
                        save_active_file();
                        assert!(disk_conflict().is_some());
                        resolve_disk_conflict_reload(&file);
                        assert_eq!(active_content().as_str(), "external_v4");
                        assert!(!is_tab_dirty(0));
                        assert!(disk_conflict().is_none());
                        assert!(
                            lsp.changes
                                .lock()
                                .unwrap()
                                .iter()
                                .any(|c| c == "external_v4")
                        );

                        std::fs::write(&file, "external_v5").unwrap();
                        reload_all_from_disk();
                        assert_eq!(active_content().as_str(), "external_v5");
                        assert!(
                            lsp.changes
                                .lock()
                                .unwrap()
                                .iter()
                                .any(|c| c == "external_v5")
                        );
                        done.set(true);
                    },
                ))
                .child(when(move || done.get(), || text("disk-store-ok")))
        }

        let mut config = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<Harness>());
        config.viewport = nsh_engine::Size::new(px(900.), px(600.));
        let mut app = nsh_testing::Headless::start(config).unwrap();
        app.wait_for("Run Disk Conflict Store Check")?;
        app.press("Run Disk Conflict Store Check")?;
        app.wait_for("disk-store-ok")?;
        Ok(())
    }

    struct ServicesRestore(open_deveco_core::AppServices);
    impl Drop for ServicesRestore {
        fn drop(&mut self) {
            crate::services::set_app_services(self.0.clone());
        }
    }

    #[test]
    fn resolve_editor_mode_matches_builtin_syntax_without_plugins() {
        let original = app_services();
        let _restore = ServicesRestore(original.clone());
        let mut services = original.clone();
        services.syntax = Arc::new(open_deveco_syntax::SyntaxManager::new(
            services.plugins.clone(),
        ));
        crate::services::set_app_services(services);

        let mut s = IdeState::default();
        let cases = [
            ("script.py", LanguageId::PlainText, "python", "Python"),
            ("README.md", LanguageId::PlainText, "markdown", "Markdown"),
            ("app.js", LanguageId::TypeScript, "javascript", "JavaScript"),
            ("App.tsx", LanguageId::TypeScript, "tsx", "TSX"),
            ("App.jsx", LanguageId::TypeScript, "jsx", "JSX"),
            ("main.c", LanguageId::Cpp, "c", "C"),
            ("main.cpp", LanguageId::Cpp, "cpp", "C++"),
            ("package.json", LanguageId::Json5, "json", "JSON"),
            ("build-profile.json5", LanguageId::Json5, "json5", "JSON5"),
            ("service.idl", LanguageId::Idl, "idl", "IDL"),
            ("api.taihe", LanguageId::Taihe, "taihe", "Taihe"),
            ("Index.ets", LanguageId::ArkTs, "arkts", "ArkTS"),
            (
                "index.ts",
                LanguageId::TypeScript,
                "typescript",
                "TypeScript",
            ),
            ("lib.rs", LanguageId::Rust, "rust", "Rust"),
            ("main.cj", LanguageId::Cangjie, "cangjie", "Cangjie"),
            ("CMakeLists.txt", LanguageId::CMake, "cmake", "CMake"),
            ("main.go", LanguageId::PlainText, "go", "Go"),
            ("Main.java", LanguageId::PlainText, "java", "Java"),
            ("index.html", LanguageId::PlainText, "html", "HTML"),
            ("run.sh", LanguageId::PlainText, "bash", "Shell"),
            ("config.yaml", LanguageId::PlainText, "yaml", "YAML"),
            ("Cargo.toml", LanguageId::PlainText, "toml", "TOML"),
            ("notes.txt", LanguageId::PlainText, "plaintext", "Plain"),
        ];
        for (name, lang, expected_syntax, expected_label) in cases {
            let entry = FileEntry {
                full_path: PathBuf::from(name),
                path: name.into(),
                display_name: name.into(),
                language: lang,
                content: Some(String::new().into()),
                dirty: false,
                pinned: false,
            };
            let (syntax_id, label) = resolve_editor_mode(&s, &entry);
            assert_eq!(syntax_id.as_str(), expected_syntax, "syntax for {name}");
            assert_eq!(label.as_str(), expected_label, "label for {name}");
            assert_eq!(editor_language(&s, &entry).as_str(), expected_syntax);
        }

        // File Type setting rules apply before built-in auto-detection.
        s.preferences
            .editor_options
            .file_types
            .push(open_deveco_core::model::FileTypeRule {
                extension: "idl".into(),
                language: "plaintext".into(),
            });
        let idl_entry = FileEntry {
            full_path: PathBuf::from("service.idl"),
            path: "service.idl".into(),
            display_name: "service.idl".into(),
            language: LanguageId::PlainText,
            content: Some(String::new().into()),
            dirty: false,
            pinned: false,
        };
        assert_eq!(
            resolve_editor_mode(&s, &idl_entry),
            ("plaintext".into(), "Plain".into())
        );

        // Explicit per-file override takes precedence over File Types and built-ins.
        s.formats
            .entry(PathBuf::from("service.idl"))
            .or_default()
            .language = Some(LanguageId::Rust);
        assert_eq!(
            resolve_editor_mode(&s, &idl_entry),
            ("rust".into(), "Rust".into())
        );
    }

    #[test]
    fn file_type_plaintext_association_resolves_ets_and_migrates_empty_language() {
        let path = Path::new("entry/src/main/ets/pages/active.ets");
        let catalog = app_services().plugins.catalog();
        assert_eq!(
            language_for_prefs_with(path, &open_deveco_core::IdePreferences::default(), &catalog),
            LanguageId::ArkTs
        );

        let mut prefs = open_deveco_core::IdePreferences::default();
        prefs
            .editor_options
            .file_types
            .push(open_deveco_core::model::FileTypeRule {
                extension: "ets".into(),
                language: "plaintext".into(),
            });
        assert_eq!(
            language_for_prefs_with(path, &prefs, &catalog),
            LanguageId::PlainText
        );
        assert_eq!(language_for_prefs(path, &prefs), LanguageId::PlainText);

        // Legacy preferences with an empty language migrate to Plain Text on load.
        let legacy: open_deveco_core::IdePreferences = serde_json::from_str(
            r#"{"editor_options":{"file_types":[{"extension":"ets","language":""}]}}"#,
        )
        .unwrap();
        assert_eq!(legacy.editor_options.file_types[0].language, "plaintext");
        assert_eq!(
            language_for_prefs_with(path, &legacy, &catalog),
            LanguageId::PlainText
        );

        // Preferences loaded outside serde are normalized by the same migration.
        let mut in_memory = open_deveco_core::IdePreferences::default();
        in_memory
            .editor_options
            .file_types
            .push(open_deveco_core::model::FileTypeRule {
                extension: "ets".into(),
                language: "  ".into(),
            });
        in_memory.normalize_file_types();
        assert_eq!(in_memory.editor_options.file_types[0].language, "plaintext");
        assert_eq!(
            language_for_prefs_with(path, &in_memory, &catalog),
            LanguageId::PlainText
        );

        let default_rule = open_deveco_core::model::FileTypeRule::default();
        assert_eq!(default_rule.language, "plaintext");
    }

    #[test]
    fn file_type_extension_rules_resolve_ets_after_normalization() {
        let path = Path::new("entry/src/main/ets/pages/active.ets");
        let catalog = app_services().plugins.catalog();
        let rule = |extension: &str, language: &str| {
            let mut prefs = open_deveco_core::IdePreferences::default();
            prefs
                .editor_options
                .file_types
                .push(open_deveco_core::model::FileTypeRule {
                    extension: extension.into(),
                    language: language.into(),
                });
            prefs
        };

        // A valid single-segment rule maps active.ets to the chosen language.
        assert_eq!(
            language_for_prefs_with(path, &rule("ets", "rust"), &catalog),
            LanguageId::Rust
        );

        // Clear `*.ets` spelling is canonicalized on load and still resolves.
        let loaded: open_deveco_core::IdePreferences = serde_json::from_str(
            r#"{"editor_options":{"file_types":[{"extension":"*.ets","language":"rust"}]}}"#,
        )
        .unwrap();
        assert_eq!(loaded.editor_options.file_types[0].extension, "ets");
        assert_eq!(
            language_for_prefs_with(path, &loaded, &catalog),
            LanguageId::Rust
        );

        // In-memory legacy data that skipped load normalization resolves too.
        assert_eq!(
            language_for_prefs_with(path, &rule("  *.ETS ", "rust"), &catalog),
            LanguageId::Rust
        );

        // Composite or malformed patterns never silently claim active.ets.
        for invalid in ["*.d.ts", "d.ts", "ets.ts", "ets*", "ets/", ""] {
            assert_eq!(
                language_for_prefs_with(path, &rule(invalid, "rust"), &catalog),
                LanguageId::ArkTs,
                "{invalid}"
            );
        }
    }

    #[test]
    fn language_mode_overrides_persist_across_refresh_rename_and_split() -> Result<(), String> {
        let original = app_services();
        let _restore = ServicesRestore(original.clone());
        let mut services = original.clone();
        services.syntax = Arc::new(open_deveco_syntax::SyntaxManager::new(
            services.plugins.clone(),
        ));
        crate::services::set_app_services(services);

        #[component]
        fn Harness() -> impl IntoElement {
            let done = signal(false);
            let dir_guard = std::rc::Rc::new(tempfile::tempdir().unwrap());
            view()
                .child(
                    crate::controls::button()
                        .child("Run Language Store Check")
                        .on_press(move || {
                            let dir = dir_guard.path().to_path_buf();
                            crate::plugins::initialize();
                            let files = [
                                ("script.py", LanguageId::PlainText),
                                ("README.md", LanguageId::PlainText),
                                ("app.js", LanguageId::TypeScript),
                                ("service.idl", LanguageId::Idl),
                                ("api.taihe", LanguageId::Taihe),
                                ("notes.txt", LanguageId::PlainText),
                            ];
                            let txt_disk = dir.join("notes.txt");
                            let _ = std::fs::write(&txt_disk, "def greet():\n    return 1\n");
                            state().update(|s| {
                                s.screen = AppScreen::Workspace;
                                s.project.root = dir.clone();
                                s.files = files
                                    .iter()
                                    .map(|(name, lang)| {
                                        let full_path = if *name == "notes.txt" {
                                            txt_disk.clone()
                                        } else {
                                            dir.join(name)
                                        };
                                        FileEntry {
                                            full_path,
                                            path: (*name).into(),
                                            display_name: (*name).into(),
                                            language: *lang,
                                            content: Some("content".into()),
                                            dirty: false,
                                            pinned: false,
                                        }
                                    })
                                    .collect();
                                s.open_tabs = (0..files.len()).collect();
                                s.active_file_index = Some(0);
                            });

                            assert_eq!(active_language_label().as_str(), "Python");
                            assert_eq!(pane_language(GroupId::PRIMARY).as_str(), "python");

                            select_file(1);
                            assert_eq!(active_language_label().as_str(), "Markdown");
                            assert_eq!(pane_language(GroupId::PRIMARY).as_str(), "markdown");

                            select_file(2);
                            assert_eq!(active_language_label().as_str(), "JavaScript");
                            assert_eq!(pane_language(GroupId::PRIMARY).as_str(), "javascript");

                            select_file(3);
                            assert_eq!(active_language_label().as_str(), "IDL");
                            assert_eq!(pane_language(GroupId::PRIMARY).as_str(), "idl");

                            // Explicitly force service.idl to Plain and verify plugin refresh does not revert it.
                            set_language_mode(Some("plaintext"));
                            assert_eq!(active_language_label().as_str(), "Plain");
                            assert_eq!(pane_language(GroupId::PRIMARY).as_str(), "plaintext");
                            refresh_plugin_languages();
                            assert_eq!(active_language_label().as_str(), "Plain");
                            assert_eq!(pane_language(GroupId::PRIMARY).as_str(), "plaintext");

                            // Switch to script.py and verify split pane shows independent modes.
                            state().update(|s| {
                                let split = s
                                    .groups
                                    .split_group(GroupId::PRIMARY, SplitDirection::Right)
                                    .unwrap();
                                s.join_group(3, split);
                                s.set_group_active(split, Some(3));
                                s.split_mode = Some(SplitDirection::Right);
                            });
                            select_file(0);
                            assert_eq!(active_language_label().as_str(), "Python");
                            assert_eq!(pane_language(GroupId::PRIMARY).as_str(), "python");
                            assert_eq!(pane_language(GroupId::SPLIT).as_str(), "plaintext");

                            // Select Python manually on notes.txt, verify rename preserves override, then clear to Auto.
                            select_file(5);
                            assert_eq!(active_language_label().as_str(), "Plain");
                            set_language_mode(Some("python"));
                            assert_eq!(active_language_label().as_str(), "Python");
                            assert_eq!(pane_language(GroupId::PRIMARY).as_str(), "python");

                            // Calling legacy set_language clears stale SyntaxOverrides entry cleanly.
                            set_language(Some(LanguageId::Rust));
                            assert_eq!(active_language_label().as_str(), "Rust");
                            assert_eq!(pane_language(GroupId::PRIMARY).as_str(), "rust");

                            set_language_mode(Some("python"));
                            begin_rename_tab(5);
                            set_rename_draft("notes2.txt".into());
                            commit_rename_tab();
                            assert_eq!(active_language_label().as_str(), "Python");
                            assert_eq!(pane_language(GroupId::PRIMARY).as_str(), "python");

                            set_language_mode(None);
                            assert_eq!(active_language_label().as_str(), "Plain");
                            assert_eq!(pane_language(GroupId::PRIMARY).as_str(), "plaintext");

                            done.set(true);
                        }),
                )
                .child(when(move || done.get(), || text("language-store-ok")))
        }

        let mut config = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<Harness>());
        config.viewport = nsh_engine::Size::new(px(900.), px(600.));
        let mut app = nsh_testing::Headless::start(config).unwrap();
        app.wait_for("Run Language Store Check")?;
        app.press("Run Language Store Check")?;
        app.wait_for("language-store-ok")?;
        Ok(())
    }

    #[test]
    fn encoding_only_conversion_is_dirty_and_saves_utf16_bytes_after_close_prompt()
    -> Result<(), String> {
        use open_deveco_core::{FileEncoding, LanguageId};
        use std::sync::Mutex;

        #[derive(Clone)]
        struct Fixture {
            root: PathBuf,
            file: PathBuf,
        }
        static FIXTURE: Mutex<Option<Fixture>> = Mutex::new(None);
        struct ClearFixture;
        impl Drop for ClearFixture {
            fn drop(&mut self) {
                *FIXTURE.lock().unwrap() = None;
            }
        }
        let _clear = ClearFixture;

        let dir = tempfile::tempdir().unwrap();
        let root = open_deveco_core::path::normalize_workspace_path(dir.path());
        let file = root.join("sample.txt");
        let sample = "alpha\nbeta\n";
        let original = sample.as_bytes().to_vec();
        std::fs::write(&file, &original).unwrap();
        *FIXTURE.lock().unwrap() = Some(Fixture {
            root: root.clone(),
            file: file.clone(),
        });

        let mut expected = vec![0xFF, 0xFE];
        for unit in sample.encode_utf16() {
            expected.extend_from_slice(&unit.to_le_bytes());
        }

        #[component]
        fn Harness() -> impl IntoElement {
            crate::projects::test_scope();
            crate::projects::test_focus_scope();
            crate::theme::apply_ide_theme();
            crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
            crate::plugins::initialize();
            let fixture = FIXTURE.lock().unwrap().clone().unwrap();
            state().update(|s| {
                s.screen = AppScreen::Workspace;
                s.project.root = fixture.root.clone();
                s.project.name = "encoding-test".into();
                s.files = vec![FileEntry {
                    full_path: fixture.file.clone(),
                    path: "sample.txt".into(),
                    display_name: "sample.txt".into(),
                    language: LanguageId::PlainText,
                    content: Some("alpha\nbeta\n".into()),
                    dirty: false,
                    pinned: false,
                }];
                s.open_tabs = vec![0];
                s.active_file_index = Some(0);
            });
            view()
                .size_full()
                .flex_col()
                .child(
                    crate::controls::secondary_button("Convert", || {
                        crate::store::format::convert_to_encoding(FileEncoding::Utf16Le);
                    })
                    .test_id("enc-convert"),
                )
                .child(
                    crate::controls::secondary_button("Close", || close_tab(0))
                        .test_id("enc-close"),
                )
                .child(
                    crate::controls::secondary_button("Reopen", crate::store::groups::reopen_tab)
                        .test_id("enc-reopen"),
                )
                .child(
                    text(move || {
                        let dirty = active_file_index().is_some_and(is_tab_dirty);
                        let content: String = active_content().as_str().replace('\n', "\\n");
                        format!(
                            "tabs={:?} dirty={dirty} enc={} content={}",
                            open_tabs(),
                            crate::store::format::encoding().label(),
                            content
                        )
                    })
                    .test_id("enc-state"),
                )
                .child(text(status_message))
                .child(when(
                    crate::editor::close::is_open,
                    crate::editor::close::dialog,
                ))
        }

        let config = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<Harness>());
        let mut app = nsh_testing::Headless::start(config).unwrap();
        app.wait_for("tabs=[0] dirty=false enc=UTF-8 content=alpha\\nbeta\\n")?;

        app.press("id:enc-convert")?;
        app.wait_for("tabs=[0] dirty=true enc=UTF-16 LE content=alpha\\nbeta\\n")?;
        app.wait_for("text:/Save to write changes/")?;
        assert_eq!(std::fs::read(&file).unwrap(), original);

        app.press("id:enc-close")?;
        app.wait_for("id:close-dirty")?;
        app.wait_for("id:close-cancel")?;
        assert_eq!(std::fs::read(&file).unwrap(), original);
        app.press("id:close-cancel")?;
        app.wait_for_gone("id:close-dirty", std::time::Duration::from_secs(1))?;
        app.wait_for("tabs=[0] dirty=true enc=UTF-16 LE content=alpha\\nbeta\\n")?;
        assert_eq!(std::fs::read(&file).unwrap(), original);

        app.press("id:enc-close")?;
        app.wait_for("id:close-save")?;
        app.press("id:close-save")?;
        app.wait_for_gone("id:close-dirty", std::time::Duration::from_secs(1))?;
        app.wait_for(r"text:/^tabs=\[\]/")?;
        app.wait_for("Saved file: sample.txt")?;
        assert_eq!(std::fs::read(&file).unwrap(), expected);

        app.press("id:enc-reopen")?;
        app.wait_for("tabs=[0] dirty=false enc=UTF-16 LE content=alpha\\nbeta\\n")?;
        Ok(())
    }

    #[test]
    fn encoding_conversion_save_failure_keeps_pending_document_and_cancel_close()
    -> Result<(), String> {
        use open_deveco_core::{FileEncoding, LanguageId};
        use std::sync::Mutex;

        #[derive(Clone)]
        struct Fixture {
            root: PathBuf,
            file: PathBuf,
        }
        static FIXTURE: Mutex<Option<Fixture>> = Mutex::new(None);
        struct ClearFixture;
        impl Drop for ClearFixture {
            fn drop(&mut self) {
                *FIXTURE.lock().unwrap() = None;
            }
        }
        let _clear = ClearFixture;

        let dir = tempfile::tempdir().unwrap();
        let root = open_deveco_core::path::normalize_workspace_path(dir.path());
        let file = root.join("sample.txt");
        std::fs::write(&file, "alpha\nbeta\n").unwrap();
        *FIXTURE.lock().unwrap() = Some(Fixture {
            root: root.clone(),
            file: file.clone(),
        });

        #[component]
        fn Harness() -> impl IntoElement {
            crate::projects::test_scope();
            crate::projects::test_focus_scope();
            crate::theme::apply_ide_theme();
            crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
            crate::plugins::initialize();
            let fixture = FIXTURE.lock().unwrap().clone().unwrap();
            state().update(|s| {
                s.screen = AppScreen::Workspace;
                s.project.root = fixture.root.clone();
                s.project.name = "encoding-failure-test".into();
                s.files = vec![FileEntry {
                    full_path: fixture.file.clone(),
                    path: "sample.txt".into(),
                    display_name: "sample.txt".into(),
                    language: LanguageId::PlainText,
                    content: Some("alpha\nbeta\n".into()),
                    dirty: false,
                    pinned: false,
                }];
                s.open_tabs = vec![0];
                s.active_file_index = Some(0);
            });
            view()
                .size_full()
                .flex_col()
                .child(
                    crate::controls::secondary_button("Convert", || {
                        crate::store::format::convert_to_encoding(FileEncoding::Utf16Le);
                    })
                    .test_id("enc-fail-convert"),
                )
                .child(
                    crate::controls::secondary_button("Close", || close_tab(0))
                        .test_id("enc-fail-close"),
                )
                .child(
                    text(move || {
                        let dirty = active_file_index().is_some_and(is_tab_dirty);
                        let content: String = active_content().as_str().replace('\n', "\\n");
                        format!(
                            "tabs={:?} dirty={dirty} enc={} content={}",
                            open_tabs(),
                            crate::store::format::encoding().label(),
                            content
                        )
                    })
                    .test_id("enc-fail-state"),
                )
                .child(text(status_message))
                .child(when(
                    crate::editor::close::is_open,
                    crate::editor::close::dialog,
                ))
        }

        let config = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<Harness>());
        let mut app = nsh_testing::Headless::start(config).unwrap();
        app.wait_for("tabs=[0] dirty=false enc=UTF-8 content=alpha\\nbeta\\n")?;
        app.press("id:enc-fail-convert")?;
        app.wait_for("tabs=[0] dirty=true enc=UTF-16 LE content=alpha\\nbeta\\n")?;
        app.press("id:enc-fail-close")?;
        app.wait_for("id:close-save")?;
        std::fs::remove_file(&file).unwrap();
        std::fs::create_dir(&file).unwrap();
        app.press("id:close-save")?;
        app.wait_for("text:/Save failed/")?;
        app.wait_for("tabs=[0] dirty=true enc=UTF-16 LE content=alpha\\nbeta\\n")?;
        app.wait_for("id:close-cancel")?;
        assert!(file.is_dir());
        app.press("id:close-cancel")?;
        app.wait_for_gone("id:close-dirty", std::time::Duration::from_secs(1))?;
        app.wait_for("tabs=[0] dirty=true enc=UTF-16 LE content=alpha\\nbeta\\n")?;
        Ok(())
    }

    #[test]
    fn save_rejects_unrepresentable_iso_8859_1_text_and_utf8_fallback_round_trips()
    -> Result<(), String> {
        use crate::services::{app_services, set_app_services};
        use open_deveco_core::AppServices;
        use std::sync::{Arc, Mutex};

        struct Restore(AppServices);
        impl Drop for Restore {
            fn drop(&mut self) {
                set_app_services(self.0.clone());
            }
        }
        #[derive(Clone)]
        struct Ctx {
            root: PathBuf,
            file: PathBuf,
        }
        static CTX: Mutex<Option<Ctx>> = Mutex::new(None);
        struct ClearCtx;
        impl Drop for ClearCtx {
            fn drop(&mut self) {
                *CTX.lock().unwrap() = None;
            }
        }
        let _clear = ClearCtx;

        let dir = tempfile::tempdir().unwrap();
        let root = open_deveco_core::path::normalize_workspace_path(dir.path());
        let file = root.join("A.ets");
        std::fs::write(&file, "café\n").unwrap();
        let original = app_services();
        let _restore = Restore(original.clone());
        set_app_services(AppServices {
            project: Arc::new(DiskProject(Mutex::new(None))),
            ..original
        });
        *CTX.lock().unwrap() = Some(Ctx { root, file });

        #[component]
        fn Harness() -> impl IntoElement {
            crate::projects::test_scope();
            crate::theme::apply_ide_theme();
            crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
            crate::plugins::initialize();
            let done = signal(false);
            let ctx = CTX.lock().unwrap().clone().unwrap();
            super::project::open_here(vec![ctx.root]);
            focus_group(GroupId::PRIMARY);
            select_file(0);

            view()
                .size_full()
                .flex_col()
                .child(crate::controls::secondary_button(
                    "Run Encoding Save Check",
                    move || {
                        let file = ctx.file.clone();
                        // Representable ISO-8859-1 text writes Latin-1 bytes and reopens intact.
                        update_active_content("café résumé".into());
                        assert!(is_tab_dirty(0));
                        super::format::convert_to_encoding(
                            open_deveco_core::FileEncoding::Iso88591,
                        );
                        save_active_file();
                        assert!(!is_tab_dirty(0));
                        assert!(!encoding_conflict_open());
                        assert_eq!(std::fs::read(&file).unwrap(), b"caf\xE9 r\xE9sum\xE9");
                        super::format::reload_with_encoding_blocking(
                            open_deveco_core::FileEncoding::Iso88591,
                        );
                        assert_eq!(active_content().as_str(), "café résumé");

                        // Unrepresentable text blocks before writing, keeping disk and dirty state.
                        update_active_content("café 中文 中文".into());
                        super::format::convert_to_encoding(
                            open_deveco_core::FileEncoding::Iso88591,
                        );
                        let before = std::fs::read(&file).unwrap();
                        save_active_file();
                        assert_eq!(std::fs::read(&file).unwrap(), before);
                        assert!(is_tab_dirty(0));
                        assert_eq!(active_content().as_str(), "café 中文 中文");
                        let conflict = encoding_conflict().expect("encoding conflict dialog");
                        assert_eq!(conflict.encoding, open_deveco_core::FileEncoding::Iso88591);
                        assert_eq!(conflict.problem.total, 4);
                        assert_eq!(conflict.problem.chars, vec![('中', 2), ('文', 2)]);
                        assert_eq!(
                            conflict.characters_display(),
                            "中 (U+4E2D) ×2, 文 (U+6587) ×2"
                        );
                        assert!(status_message().contains("Save blocked"));
                        assert!(status_message().contains("ISO-8859-1"));

                        // Cancel keeps the file, dirty buffer and selected encoding unchanged.
                        cancel_encoding_conflict();
                        assert!(!encoding_conflict_open());
                        assert!(is_tab_dirty(0));
                        assert_eq!(std::fs::read(&file).unwrap(), before);
                        assert_eq!(
                            super::format::encoding(),
                            open_deveco_core::FileEncoding::Iso88591
                        );

                        // Retrying with UTF-8 saves every character losslessly.
                        save_active_file();
                        assert!(encoding_conflict_open());
                        save_encoding_conflict_as_utf8(&file);
                        assert!(!encoding_conflict_open());
                        assert!(!is_tab_dirty(0));
                        assert_eq!(
                            super::format::encoding(),
                            open_deveco_core::FileEncoding::Utf8
                        );
                        assert_eq!(std::fs::read(&file).unwrap(), "café 中文 中文".as_bytes());
                        super::format::reload_with_encoding_blocking(
                            open_deveco_core::FileEncoding::Utf8,
                        );
                        assert_eq!(active_content().as_str(), "café 中文 中文");
                        assert_eq!(std::fs::read(&file).unwrap(), "café 中文 中文".as_bytes());
                        done.set(true);
                    },
                ))
                .child(when(move || done.get(), || text("encoding-save-ok")))
        }

        let mut config = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<Harness>());
        config.viewport = nsh_engine::Size::new(px(900.), px(600.));
        let mut app = nsh_testing::Headless::start(config).unwrap();
        app.wait_for("Run Encoding Save Check")?;
        app.press("Run Encoding Save Check")?;
        app.wait_for("encoding-save-ok")?;
        Ok(())
    }

    #[test]
    fn bom_toggle_respects_encoding_and_writes_matching_bytes() -> Result<(), String> {
        use crate::services::{app_services, set_app_services};
        use open_deveco_core::{AppServices, FileEncoding, LanguageId};
        use std::sync::{Arc, Mutex};

        struct Restore(AppServices);
        impl Drop for Restore {
            fn drop(&mut self) {
                set_app_services(self.0.clone());
            }
        }
        #[derive(Clone)]
        struct Ctx {
            root: PathBuf,
            file: PathBuf,
        }
        static CTX: Mutex<Option<Ctx>> = Mutex::new(None);
        struct ClearCtx;
        impl Drop for ClearCtx {
            fn drop(&mut self) {
                *CTX.lock().unwrap() = None;
            }
        }
        let _clear = ClearCtx;

        let dir = tempfile::tempdir().unwrap();
        let root = open_deveco_core::path::normalize_workspace_path(dir.path());
        let file = root.join("sample.txt");
        let sample = "中文\n";
        let original = sample.as_bytes().to_vec();
        std::fs::write(&file, &original).unwrap();
        let original_services = app_services();
        let _restore = Restore(original_services.clone());
        set_app_services(AppServices {
            project: Arc::new(DiskProject(Mutex::new(None))),
            ..original_services
        });
        *CTX.lock().unwrap() = Some(Ctx {
            root: root.clone(),
            file: file.clone(),
        });

        #[component]
        fn Harness() -> impl IntoElement {
            crate::projects::test_scope();
            crate::projects::test_focus_scope();
            crate::theme::apply_ide_theme();
            crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
            crate::plugins::initialize();
            let ctx = CTX.lock().unwrap().clone().unwrap();
            state().update(|s| {
                s.screen = AppScreen::Workspace;
                s.project.root = ctx.root.clone();
                s.project.name = "bom-menu-test".into();
                s.files = vec![FileEntry {
                    full_path: ctx.file.clone(),
                    path: "sample.txt".into(),
                    display_name: "sample.txt".into(),
                    language: LanguageId::PlainText,
                    content: Some("中文\n".into()),
                    dirty: false,
                    pinned: false,
                }];
                s.open_tabs = vec![0];
                s.active_file_index = Some(0);
            });
            let convert =
                |encoding: FileEncoding| move || super::format::convert_to_encoding(encoding);
            view()
                .size_full()
                .flex_col()
                .child(
                    view()
                        .flex_row()
                        .flex_wrap()
                        .gap_1()
                        .child(
                            crate::controls::secondary_button(
                                "Toggle BOM",
                                super::format::toggle_bom,
                            )
                            .test_id("bom-toggle"),
                        )
                        .child(
                            crate::controls::secondary_button("Save", save_active_file)
                                .test_id("bom-save"),
                        )
                        .child(
                            crate::controls::secondary_button("Set Latin", || {
                                update_active_content("café\n".into());
                            })
                            .test_id("bom-latin"),
                        )
                        .child(
                            crate::controls::secondary_button("GBK", convert(FileEncoding::Gbk))
                                .test_id("bom-enc-gbk"),
                        )
                        .child(
                            crate::controls::secondary_button(
                                "UTF16LE",
                                convert(FileEncoding::Utf16Le),
                            )
                            .test_id("bom-enc-utf16le"),
                        )
                        .child(
                            crate::controls::secondary_button(
                                "UTF16BE",
                                convert(FileEncoding::Utf16Be),
                            )
                            .test_id("bom-enc-utf16be"),
                        )
                        .child(
                            crate::controls::secondary_button("UTF8", convert(FileEncoding::Utf8))
                                .test_id("bom-enc-utf8"),
                        )
                        .child(
                            crate::controls::secondary_button(
                                "ISO",
                                convert(FileEncoding::Iso88591),
                            )
                            .test_id("bom-enc-iso"),
                        ),
                )
                .child(view().test_id("bom-state").child(text(|| {
                    let dirty = active_file_index().is_some_and(is_tab_dirty);
                    format!(
                        "BOM state enc={} dirty={dirty}",
                        super::format::encoding().label()
                    )
                })))
                .child(text(status_message))
        }

        let config = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<Harness>());
        let mut app = nsh_testing::Headless::start(config).unwrap();

        let utf8_bom = [&[0xEF, 0xBB, 0xBF][..], original.as_slice()].concat();
        let gbk = vec![0xD6, 0xD0, 0xCE, 0xC4, 0x0A];
        let mut utf16_le = vec![0xFF, 0xFE];
        let mut utf16_be = vec![0xFE, 0xFF];
        for unit in sample.encode_utf16() {
            utf16_le.extend_from_slice(&unit.to_le_bytes());
            utf16_be.extend_from_slice(&unit.to_be_bytes());
        }

        app.wait_for("id:bom-state >> BOM state enc=UTF-8 dirty=false")?;

        // UTF-8 can add and remove a UTF-8 BOM; disk changes only on save.
        app.press("id:bom-toggle")?;
        app.wait_for("id:bom-state >> BOM state enc=UTF-8 BOM dirty=true")?;
        app.wait_for("text:/Save to write changes/")?;
        assert_eq!(std::fs::read(&file).unwrap(), original);
        app.press("id:bom-save")?;
        app.wait_for("id:bom-state >> BOM state enc=UTF-8 BOM dirty=false")?;
        assert_eq!(std::fs::read(&file).unwrap(), utf8_bom);

        app.press("id:bom-toggle")?;
        app.wait_for("id:bom-state >> BOM state enc=UTF-8 dirty=true")?;
        assert_eq!(std::fs::read(&file).unwrap(), utf8_bom);
        app.press("id:bom-save")?;
        app.wait_for("id:bom-state >> BOM state enc=UTF-8 dirty=false")?;
        assert_eq!(std::fs::read(&file).unwrap(), original);

        // GBK has no BOM action and must stay GBK; saved bytes are GBK.
        app.press("id:bom-enc-gbk")?;
        app.wait_for("id:bom-state >> BOM state enc=GBK dirty=true")?;
        app.press("id:bom-toggle")?;
        app.wait_for("id:bom-state >> BOM state enc=GBK dirty=true")?;
        app.press("id:bom-save")?;
        app.wait_for("id:bom-state >> BOM state enc=GBK dirty=false")?;
        assert_eq!(std::fs::read(&file).unwrap(), gbk);

        // UTF-16 LE/BE keep their intrinsic BOM and never switch to UTF-8.
        app.press("id:bom-enc-utf16le")?;
        app.wait_for("id:bom-state >> BOM state enc=UTF-16 LE dirty=true")?;
        app.press("id:bom-toggle")?;
        app.wait_for("id:bom-state >> BOM state enc=UTF-16 LE dirty=true")?;
        app.press("id:bom-save")?;
        app.wait_for("id:bom-state >> BOM state enc=UTF-16 LE dirty=false")?;
        assert_eq!(std::fs::read(&file).unwrap(), utf16_le);

        app.press("id:bom-enc-utf16be")?;
        app.wait_for("id:bom-state >> BOM state enc=UTF-16 BE dirty=true")?;
        app.press("id:bom-toggle")?;
        app.wait_for("id:bom-state >> BOM state enc=UTF-16 BE dirty=true")?;
        app.press("id:bom-save")?;
        app.wait_for("id:bom-state >> BOM state enc=UTF-16 BE dirty=false")?;
        assert_eq!(std::fs::read(&file).unwrap(), utf16_be);

        // Adding BOM to a pending UTF-8 conversion keeps it pending until save.
        app.press("id:bom-enc-utf8")?;
        app.wait_for("id:bom-state >> BOM state enc=UTF-8 dirty=true")?;
        app.press("id:bom-toggle")?;
        app.wait_for("id:bom-state >> BOM state enc=UTF-8 BOM dirty=true")?;
        app.wait_for("text:/Save to write changes/")?;
        assert_eq!(std::fs::read(&file).unwrap(), utf16_be);
        app.press("id:bom-save")?;
        app.wait_for("id:bom-state >> BOM state enc=UTF-8 BOM dirty=false")?;
        assert_eq!(std::fs::read(&file).unwrap(), utf8_bom);
        app.press("id:bom-toggle")?;
        app.wait_for("id:bom-state >> BOM state enc=UTF-8 dirty=true")?;
        app.press("id:bom-save")?;
        app.wait_for("id:bom-state >> BOM state enc=UTF-8 dirty=false")?;
        assert_eq!(std::fs::read(&file).unwrap(), original);

        // ISO-8859-1 has no BOM action and writes Latin-1 bytes.
        app.press("id:bom-latin")?;
        app.wait_for("id:bom-state >> BOM state enc=UTF-8 dirty=true")?;
        app.press("id:bom-enc-iso")?;
        app.wait_for("id:bom-state >> BOM state enc=ISO-8859-1 dirty=true")?;
        app.press("id:bom-toggle")?;
        app.wait_for("id:bom-state >> BOM state enc=ISO-8859-1 dirty=true")?;
        app.press("id:bom-save")?;
        app.wait_for("id:bom-state >> BOM state enc=ISO-8859-1 dirty=false")?;
        assert_eq!(std::fs::read(&file).unwrap(), b"caf\xE9\n");
        Ok(())
    }

    #[test]
    fn utf8_bom_rule_saves_canonical_bytes_through_project_service() -> Result<(), String> {
        use crate::services::{app_services, set_app_services};
        use open_deveco_core::{
            AppServices, CoreResult, FileEncoding, LanguageId, ProjectService,
            model::FileEncodingRule,
        };
        use std::sync::{Arc, Mutex};

        #[derive(Default)]
        struct BomProject {
            history: Mutex<Vec<(String, String, String)>>,
            bytes_writes: Mutex<Vec<(PathBuf, Vec<u8>)>>,
        }
        impl BomProject {
            fn fail(error: impl ToString) -> open_deveco_core::CoreError {
                open_deveco_core::CoreError::Internal(error.to_string())
            }
        }
        impl ProjectService for BomProject {
            fn name(&self) -> &'static str {
                "bom-rule-test-project"
            }
            fn detect_project(&self, root: &Path) -> CoreResult<open_deveco_core::ProjectInfo> {
                Ok(open_deveco_core::ProjectInfo {
                    arkui_x: None,
                    name: "bom-rule".into(),
                    root: root.to_path_buf(),
                    bundle_name: None,
                    modules: Vec::new(),
                    products: Vec::new(),
                    build_modes: Vec::new(),
                })
            }
            fn list_recent_projects(
                &self,
            ) -> CoreResult<Vec<open_deveco_core::RecentProjectRecord>> {
                Ok(Vec::new())
            }
            fn save_recent_project(&self, _: &open_deveco_core::ProjectInfo) -> CoreResult<()> {
                Ok(())
            }
            fn list_project_files(&self, _: &Path) -> CoreResult<Vec<ProjectTreeItem>> {
                Ok(Vec::new())
            }
            fn read_project_file(&self, path: &Path) -> CoreResult<String> {
                std::fs::read_to_string(path).map_err(Self::fail)
            }
            fn read_project_file_bytes(&self, path: &Path) -> std::io::Result<Vec<u8>> {
                std::fs::read(path)
            }
            fn write_project_file(&self, path: &Path, content: &str) -> CoreResult<()> {
                std::fs::write(path, content).map_err(Self::fail)
            }
            fn write_project_file_bytes(&self, path: &Path, content: &[u8]) -> CoreResult<()> {
                self.bytes_writes
                    .lock()
                    .unwrap()
                    .push((path.to_path_buf(), content.to_vec()));
                std::fs::write(path, content).map_err(Self::fail)
            }
            fn write_history_document(
                &self,
                root: &Path,
                path: &Path,
                content: &str,
            ) -> CoreResult<()> {
                let full = root.join(path);
                let original = std::fs::read_to_string(&full).ok();
                if original.as_deref() == Some(content) {
                    return Ok(());
                }
                self.history.lock().unwrap().push((
                    path.to_string_lossy().into_owned(),
                    original.unwrap_or_default(),
                    content.to_owned(),
                ));
                std::fs::write(&full, content).map_err(Self::fail)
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
            fn index_resources(
                &self,
                _: &Path,
            ) -> CoreResult<Vec<open_deveco_core::ResourceEntry>> {
                Ok(Vec::new())
            }
            fn extract_outline(
                &self,
                _: &Path,
                _: &str,
            ) -> CoreResult<Vec<open_deveco_core::OutlineSymbol>> {
                Ok(Vec::new())
            }
            fn load_toolchain_settings(&self) -> CoreResult<open_deveco_core::ToolchainSettings> {
                Ok(Default::default())
            }
            fn save_toolchain_settings(
                &self,
                _: &open_deveco_core::ToolchainSettings,
            ) -> CoreResult<()> {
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
            fn save_log_level(&self, _: open_deveco_core::LogRecordLevel) -> CoreResult<()> {
                Ok(())
            }
            fn detect_toolchain_settings(&self) -> CoreResult<open_deveco_core::ToolchainSettings> {
                Ok(Default::default())
            }
            fn watch_workspace(&self, _: &Path) -> CoreResult<()> {
                Ok(())
            }
            fn take_workspace_changed(&self) -> bool {
                false
            }
            fn take_workspace_changes(&self) -> Option<Vec<PathBuf>> {
                self.bytes_writes.lock().unwrap().last().map(|_| Vec::new())
            }
            fn resolve_resource(&self, _: &Path, _: &str) -> CoreResult<Option<String>> {
                Ok(None)
            }
        }

        struct Restore(AppServices);
        impl Drop for Restore {
            fn drop(&mut self) {
                set_app_services(self.0.clone());
            }
        }

        #[derive(Clone)]
        struct Ctx {
            root: PathBuf,
            tracked: PathBuf,
            untracked: PathBuf,
            project: Arc<BomProject>,
        }
        static CTX: Mutex<Option<Ctx>> = Mutex::new(None);
        struct ClearCtx;
        impl Drop for ClearCtx {
            fn drop(&mut self) {
                *CTX.lock().unwrap() = None;
            }
        }
        let _clear = ClearCtx;

        let project_dir = tempfile::tempdir().unwrap();
        let outside_dir = tempfile::tempdir().unwrap();
        let root = open_deveco_core::path::normalize_workspace_path(project_dir.path());
        let tracked = root.join("active.ets");
        let untracked = open_deveco_core::path::normalize_workspace_path(outside_dir.path())
            .join("outside.ets");
        std::fs::write(&tracked, b"alpha\n").unwrap();
        std::fs::write(&untracked, b"alpha\n").unwrap();
        let original_services = app_services();
        let _restore = Restore(original_services.clone());
        let project = Arc::new(BomProject::default());
        set_app_services(AppServices {
            project: project.clone(),
            ..original_services
        });
        *CTX.lock().unwrap() = Some(Ctx {
            root: root.clone(),
            tracked: tracked.clone(),
            untracked: untracked.clone(),
            project,
        });

        #[component]
        fn Harness() -> impl IntoElement {
            crate::projects::test_scope();
            crate::projects::test_focus_scope();
            crate::theme::apply_ide_theme();
            crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
            crate::plugins::initialize();
            let done = signal(false);
            let ctx = CTX.lock().unwrap().clone().unwrap();
            view()
                .size_full()
                .flex_col()
                .child(
                    crate::controls::secondary_button("Run BOM Save Check", move || {
                        let ctx = ctx.clone();
                        let mut alpha_bom = b"\xEF\xBB\xBF".to_vec();
                        alpha_bom.extend_from_slice(b"alpha\n");
                        let mut beta_bom = b"\xEF\xBB\xBF".to_vec();
                        beta_bom.extend_from_slice(b"beta\n");
                        state().update(|s| {
                            s.screen = AppScreen::Workspace;
                            s.project.root = ctx.root.clone();
                            s.project.name = "bom-rule-test".into();
                            s.preferences.editor_options.file_encodings = vec![
                                FileEncodingRule {
                                    pattern: "*.ets".into(),
                                    encoding: FileEncoding::Utf8Bom,
                                },
                                FileEncodingRule {
                                    pattern: ctx.untracked.to_string_lossy().into_owned(),
                                    encoding: FileEncoding::Utf8Bom,
                                },
                            ];
                            s.files = vec![
                                FileEntry {
                                    full_path: ctx.tracked.clone(),
                                    path: "active.ets".into(),
                                    display_name: "active.ets".into(),
                                    language: LanguageId::ArkTs,
                                    content: Some("alpha\n".into()),
                                    dirty: false,
                                    pinned: false,
                                },
                                FileEntry {
                                    full_path: ctx.untracked.clone(),
                                    path: "outside.ets".into(),
                                    display_name: "outside.ets".into(),
                                    language: LanguageId::ArkTs,
                                    content: Some("alpha\n".into()),
                                    dirty: false,
                                    pinned: false,
                                },
                            ];
                            s.open_tabs = vec![0, 1];
                            s.active_file_index = Some(0);
                            s.formats.clear();
                            s.groups = Default::default();
                        });
                        focus_group(GroupId::PRIMARY);
                        clear_disk_sync();
                        select_file(0);
                        assert_eq!(super::format::encoding(), FileEncoding::Utf8Bom);

                        // First save adds BOM through the history/document service.
                        save_active_file();
                        assert_eq!(std::fs::read(&ctx.tracked).unwrap(), alpha_bom);
                        assert_eq!(active_content().as_str(), "\u{feff}alpha\n");
                        {
                            let history = ctx.project.history.lock().unwrap();
                            assert_eq!(history.len(), 1);
                            assert_eq!(history[0].0, "active.ets");
                            assert_eq!(history[0].1, "alpha\n");
                            assert_eq!(history[0].2, "\u{feff}alpha\n");
                        }

                        // A second save neither duplicates BOM bytes nor history.
                        save_active_file();
                        assert_eq!(std::fs::read(&ctx.tracked).unwrap(), alpha_bom);
                        assert_eq!(ctx.project.history.lock().unwrap().len(), 1);

                        update_active_content("beta\n".into());
                        save_active_file();
                        assert_eq!(std::fs::read(&ctx.tracked).unwrap(), beta_bom);
                        {
                            let history = ctx.project.history.lock().unwrap();
                            let last = history.last().unwrap();
                            assert_eq!(last.1, "\u{feff}alpha\n");
                            assert_eq!(last.2, "\u{feff}beta\n");
                        }

                        // Clearing to UTF-8 stays pending until save, then
                        // writes no BOM and keeps the manual override.
                        super::format::convert_to_encoding(FileEncoding::Utf8);
                        assert!(is_tab_dirty(0));
                        assert_eq!(std::fs::read(&ctx.tracked).unwrap(), beta_bom);
                        save_active_file();
                        assert!(!is_tab_dirty(0));
                        assert_eq!(std::fs::read(&ctx.tracked).unwrap(), b"beta\n");
                        save_active_file();
                        assert_eq!(std::fs::read(&ctx.tracked).unwrap(), b"beta\n");
                        {
                            let history = ctx.project.history.lock().unwrap();
                            let last = history.last().unwrap();
                            assert_eq!(last.1, "\u{feff}beta\n");
                            assert_eq!(last.2, "beta\n");
                        }

                        // An explicit manual override back to UTF-8 BOM wins
                        // over the file rule and writes BOM bytes again.
                        super::format::convert_to_encoding(FileEncoding::Utf8Bom);
                        save_active_file();
                        assert_eq!(std::fs::read(&ctx.tracked).unwrap(), beta_bom);

                        // A file outside the workspace uses the raw byte writer.
                        select_file(1);
                        assert_eq!(super::format::encoding(), FileEncoding::Utf8Bom);
                        save_active_file();
                        assert_eq!(std::fs::read(&ctx.untracked).unwrap(), alpha_bom);
                        {
                            let writes = ctx.project.bytes_writes.lock().unwrap();
                            let last = writes.last().unwrap();
                            assert_eq!(last.0, ctx.untracked);
                            assert_eq!(last.1, alpha_bom);
                        }
                        save_active_file();
                        assert_eq!(std::fs::read(&ctx.untracked).unwrap(), alpha_bom);
                        super::format::convert_to_encoding(FileEncoding::Utf8);
                        save_active_file();
                        assert_eq!(std::fs::read(&ctx.untracked).unwrap(), b"alpha\n");
                        done.set(true);
                    })
                    .test_id("bom-rule-run"),
                )
                .child(when(move || done.get(), || text("bom-rule-save-ok")))
        }

        let config = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<Harness>());
        let mut app = nsh_testing::Headless::start(config).unwrap();
        app.wait_for("id:bom-rule-run")?;
        app.press("id:bom-rule-run")?;
        app.wait_for("bom-rule-save-ok")?;
        Ok(())
    }

    #[test]
    fn encoding_rules_drive_status_menu_save_override_and_tab_switch() -> Result<(), String> {
        use crate::services::{app_services, set_app_services};
        use nsh_testing::Headless;
        use open_deveco_core::{AppServices, FileEncoding, LanguageId};

        struct Restore(AppServices);
        impl Drop for Restore {
            fn drop(&mut self) {
                set_app_services(self.0.clone());
            }
        }
        #[derive(Clone)]
        struct Fixture {
            root: PathBuf,
            a: PathBuf,
            b: PathBuf,
        }
        static FIXTURE: std::sync::Mutex<Option<Fixture>> = std::sync::Mutex::new(None);
        struct ClearFixture;
        impl Drop for ClearFixture {
            fn drop(&mut self) {
                *FIXTURE.lock().unwrap() = None;
            }
        }

        #[component]
        fn Harness() -> impl IntoElement {
            crate::projects::test_scope();
            crate::projects::test_focus_scope();
            crate::theme::apply_ide_theme();
            crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
            crate::plugins::initialize();
            crate::highlighter::register_ide_languages();
            let fixture = FIXTURE.lock().unwrap().clone().unwrap();
            state().update(|s| {
                s.screen = AppScreen::Workspace;
                s.project.root = fixture.root.clone();
                s.project.name = "encoding-rule-test".into();
                s.formats.clear();
                s.files = vec![
                    FileEntry {
                        full_path: fixture.a.clone(),
                        path: "active.ets".into(),
                        display_name: "active.ets".into(),
                        language: LanguageId::ArkTs,
                        content: None,
                        dirty: false,
                        pinned: false,
                    },
                    FileEntry {
                        full_path: fixture.b.clone(),
                        path: "notes.txt".into(),
                        display_name: "notes.txt".into(),
                        language: LanguageId::PlainText,
                        content: Some("其他\n".into()),
                        dirty: false,
                        pinned: false,
                    },
                ];
                s.open_tabs = vec![0, 1];
                s.active_file_index = Some(0);
            });
            crate::workbench::bind(false);
            view()
                .size_full()
                .flex_col()
                .child(crate::editor::status::controls())
                .child(
                    view()
                        .flex_row()
                        .flex_wrap()
                        .gap_1()
                        .child(
                            crate::controls::secondary_button("Open A", || select_file(0))
                                .test_id("enc-open"),
                        )
                        .child(
                            crate::controls::secondary_button("Tab B", || select_file(1))
                                .test_id("enc-tab-b"),
                        )
                        .child(
                            crate::controls::secondary_button("Tab A", || select_file(0))
                                .test_id("enc-tab-a"),
                        )
                        .child(
                            crate::controls::secondary_button("Edit A", || {
                                update_active_content("中文A\n".into());
                            })
                            .test_id("enc-edit-a"),
                        )
                        .child(
                            crate::controls::secondary_button("Edit B1", || {
                                update_active_content("其他B\n".into());
                            })
                            .test_id("enc-edit-b1"),
                        )
                        .child(
                            crate::controls::secondary_button("Edit B2", || {
                                update_active_content("其他C\n".into());
                            })
                            .test_id("enc-edit-b2"),
                        )
                        .child(
                            crate::controls::secondary_button("Save", save_active_file)
                                .test_id("enc-save"),
                        )
                        .child(
                            crate::controls::secondary_button("Override UTF8", || {
                                super::format::convert_to_encoding(FileEncoding::Utf8);
                            })
                            .test_id("enc-override-utf8"),
                        )
                        .child(
                            crate::controls::secondary_button("Rule ETS GBK", || {
                                state().update(|s| {
                                    s.preferences.editor_options.file_encodings =
                                        vec![open_deveco_core::model::FileEncodingRule {
                                            pattern: "*.ets".into(),
                                            encoding: FileEncoding::Gbk,
                                        }];
                                });
                            })
                            .test_id("enc-rule-gbk"),
                        )
                        .child(
                            crate::controls::secondary_button("Rule TXT GBK", || {
                                state().update(|s| {
                                    s.preferences.editor_options.file_encodings = vec![
                                        open_deveco_core::model::FileEncodingRule {
                                            pattern: "*.ets".into(),
                                            encoding: FileEncoding::Gbk,
                                        },
                                        open_deveco_core::model::FileEncodingRule {
                                            pattern: "*.txt".into(),
                                            encoding: FileEncoding::Gbk,
                                        },
                                    ];
                                });
                            })
                            .test_id("enc-rule-txt-gbk"),
                        )
                        .child(
                            crate::controls::secondary_button("Rule TXT UTF16LE", || {
                                state().update(|s| {
                                    s.preferences.editor_options.file_encodings = vec![
                                        open_deveco_core::model::FileEncodingRule {
                                            pattern: "*.ets".into(),
                                            encoding: FileEncoding::Gbk,
                                        },
                                        open_deveco_core::model::FileEncodingRule {
                                            pattern: "*.txt".into(),
                                            encoding: FileEncoding::Utf16Le,
                                        },
                                    ];
                                });
                            })
                            .test_id("enc-rule-txt-utf16le"),
                        ),
                )
                .child(
                    view()
                        .test_id("enc-state")
                        .child(text(|| {
                            format!("Status encoding {}", super::format::encoding().label())
                        }))
                        .child(text(|| {
                            format!("Content {}", active_content().as_str().replace('\n', "\\n"))
                        }))
                        .child(text(|| {
                            let dirty = active_file_index().is_some_and(is_tab_dirty);
                            format!("Dirty {dirty}")
                        })),
                )
                .child(text(status_message))
        }

        fn radio_checked(app: &Headless, label: &str) -> Result<Option<bool>, String> {
            let node = app
                .screen()
                .accessibility(Some(&format!("role:menuitemradio[/^{label}$/]")))?;
            Ok(node
                .and_then(|n| n.checked)
                .map(|c| c == nsh_core::Checked::True))
        }

        fn assert_encoding(app: &mut Headless, label: &str) -> Result<(), String> {
            app.wait_for(&format!("Status encoding {label}"))?;
            let trigger = app
                .screen()
                .accessibility(Some("id:status-encoding"))?
                .map(|n| n.name)
                .unwrap_or_default();
            assert_eq!(trigger, label, "status bar encoding label");
            app.press("id:status-encoding")?;
            app.wait_for("id:status-encoding-convert")?;
            app.press("id:status-encoding-convert")?;
            app.wait_for(&format!("role:menuitemradio[/^{label}$/]"))?;
            assert_eq!(
                radio_checked(app, label)?,
                Some(true),
                "encoding menu should mark {label}"
            );
            for other in ["UTF-8", "GBK", "UTF-16 LE"] {
                if other != label {
                    assert_ne!(
                        radio_checked(app, other)?,
                        Some(true),
                        "{other} must not be marked while {label} is active"
                    );
                }
            }
            app.press_key("escape")?;
            app.press_key("escape")?;
            app.wait_for_gone(
                "id:status-encoding-convert",
                std::time::Duration::from_secs(1),
            )?;
            Ok(())
        }

        let dir = tempfile::tempdir().unwrap();
        let root = open_deveco_core::path::normalize_workspace_path(dir.path());
        let a = root.join("active.ets");
        let b = root.join("notes.txt");
        let gbk_original = vec![0xD6, 0xD0, 0xCE, 0xC4, 0x0A];
        std::fs::write(&a, &gbk_original).unwrap();
        std::fs::write(&b, "其他\n".as_bytes()).unwrap();
        *FIXTURE.lock().unwrap() = Some(Fixture {
            root: root.clone(),
            a: a.clone(),
            b: b.clone(),
        });
        let _clear = ClearFixture;
        let original_services = app_services();
        let _restore = Restore(original_services.clone());
        set_app_services(AppServices {
            project: Arc::new(DiskProject(std::sync::Mutex::new(None))),
            ..original_services
        });

        let mut config = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<Harness>());
        config.viewport = nsh_engine::Size::new(px(1280.), px(800.));
        config.environment.os = nsh_core::platform::Os::Linux;
        let mut app = Headless::start(config).unwrap();
        app.wait_for("Status encoding UTF-8")?;

        // A rule applies before opening: the GBK bytes load and show as GBK.
        app.press("id:enc-rule-gbk")?;
        assert_encoding(&mut app, "GBK")?;
        app.press("id:enc-open")?;
        app.wait_for("Content 中文\\n")?;
        app.wait_for("Dirty false")?;
        assert_encoding(&mut app, "GBK")?;

        // Editing under a rule keeps the effective GBK display and writes GBK.
        app.press("id:enc-edit-a")?;
        app.wait_for("Content 中文A\\n")?;
        app.wait_for("Dirty true")?;
        assert_encoding(&mut app, "GBK")?;
        assert_eq!(std::fs::read(&a).unwrap(), gbk_original);
        app.press("id:enc-save")?;
        app.wait_for("Dirty false")?;
        assert_eq!(
            std::fs::read(&a).unwrap(),
            vec![0xD6, 0xD0, 0xCE, 0xC4, 0x41, 0x0A]
        );
        assert_encoding(&mut app, "GBK")?;

        // Switching tabs switches the effective encoding with it.
        app.press("id:enc-tab-b")?;
        app.wait_for("Content 其他\\n")?;
        assert_encoding(&mut app, "UTF-8")?;
        app.press("id:enc-tab-a")?;
        app.wait_for("Content 中文A\\n")?;
        assert_encoding(&mut app, "GBK")?;

        // Changing a rule immediately updates the target and next save bytes.
        app.press("id:enc-tab-b")?;
        app.wait_for("Content 其他\\n")?;
        app.press("id:enc-rule-txt-gbk")?;
        assert_encoding(&mut app, "GBK")?;
        app.press("id:enc-edit-b1")?;
        app.wait_for("Content 其他B\\n")?;
        app.wait_for("Dirty true")?;
        app.press("id:enc-save")?;
        app.wait_for("Dirty false")?;
        assert_eq!(
            std::fs::read(&b).unwrap(),
            vec![0xC6, 0xE4, 0xCB, 0xFB, 0x42, 0x0A]
        );
        assert_encoding(&mut app, "GBK")?;

        app.press("id:enc-rule-txt-utf16le")?;
        assert_encoding(&mut app, "UTF-16 LE")?;
        app.press("id:enc-edit-b2")?;
        app.wait_for("Content 其他C\\n")?;
        app.wait_for("Dirty true")?;
        app.press("id:enc-save")?;
        app.wait_for("Dirty false")?;
        let mut expected_utf16 = vec![0xFF, 0xFE];
        for unit in "其他C\n".encode_utf16() {
            expected_utf16.extend_from_slice(&unit.to_le_bytes());
        }
        assert_eq!(std::fs::read(&b).unwrap(), expected_utf16);
        assert_encoding(&mut app, "UTF-16 LE")?;

        // An explicit single-file override beats the ETS rule until saved.
        app.press("id:enc-tab-a")?;
        app.wait_for("Content 中文A\\n")?;
        assert_encoding(&mut app, "GBK")?;
        app.press("id:enc-override-utf8")?;
        assert_encoding(&mut app, "UTF-8")?;
        app.wait_for("Dirty true")?;
        assert_eq!(
            std::fs::read(&a).unwrap(),
            vec![0xD6, 0xD0, 0xCE, 0xC4, 0x41, 0x0A]
        );
        app.press("id:enc-save")?;
        app.wait_for("Dirty false")?;
        assert_eq!(std::fs::read(&a).unwrap(), "中文A\n".as_bytes());
        assert_encoding(&mut app, "UTF-8")?;

        // The override is remembered across tabs while B follows its own rule.
        app.press("id:enc-tab-b")?;
        app.wait_for("Content 其他C\\n")?;
        assert_encoding(&mut app, "UTF-16 LE")?;
        app.press("id:enc-tab-a")?;
        app.wait_for("Content 中文A\\n")?;
        assert_encoding(&mut app, "UTF-8")?;
        Ok(())
    }
    #[test]
    fn non_utf8_tracked_saves_use_history_encoding_and_untracked_falls_back() -> Result<(), String>
    {
        use crate::services::{app_services, set_app_services};
        use open_deveco_core::{
            AppServices, CoreResult, FileEncoding, FileEncoding as Encoding, LanguageId,
            LogRecordLevel, OutlineSymbol, ProjectInfo, ProjectService, ProjectTreeItem,
            RecentProjectRecord, ResourceEntry, ToolchainSettings, model::FileEncodingRule,
        };
        use std::sync::{Arc, Mutex};

        struct Restore(AppServices);
        impl Drop for Restore {
            fn drop(&mut self) {
                set_app_services(self.0.clone());
            }
        }
        type HistoryEntry = (PathBuf, Vec<u8>, Vec<u8>, Encoding);
        type WriteEntry = (PathBuf, Vec<u8>);
        #[derive(Default)]
        struct EncodingProject {
            history: Mutex<Vec<HistoryEntry>>,
            writes: Mutex<Vec<WriteEntry>>,
        }
        impl EncodingProject {
            fn fail(error: impl ToString) -> open_deveco_core::CoreError {
                open_deveco_core::CoreError::Internal(error.to_string())
            }
        }
        impl ProjectService for EncodingProject {
            fn name(&self) -> &'static str {
                "encoding-history-project"
            }
            fn detect_project(&self, root: &Path) -> CoreResult<ProjectInfo> {
                Ok(ProjectInfo {
                    arkui_x: None,
                    name: "encoding".into(),
                    root: root.to_path_buf(),
                    bundle_name: None,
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
                std::fs::read_to_string(path).map_err(Self::fail)
            }
            fn write_project_file(&self, path: &Path, content: &str) -> CoreResult<()> {
                std::fs::write(path, content).map_err(Self::fail)
            }
            fn write_project_file_bytes(&self, path: &Path, content: &[u8]) -> CoreResult<()> {
                self.writes
                    .lock()
                    .unwrap()
                    .push((path.to_path_buf(), content.to_vec()));
                std::fs::write(path, content).map_err(Self::fail)
            }
            fn write_history_document(
                &self,
                root: &Path,
                path: &Path,
                content: &str,
            ) -> CoreResult<()> {
                let full = root.join(path);
                let original = std::fs::read(&full).unwrap_or_default();
                self.history.lock().unwrap().push((
                    full.clone(),
                    original,
                    content.as_bytes().to_vec(),
                    Encoding::Utf8,
                ));
                std::fs::write(&full, content).map_err(Self::fail)
            }
            fn write_history_encoded_document(
                &self,
                root: &Path,
                path: &Path,
                content: &[u8],
                encoding: Encoding,
            ) -> CoreResult<()> {
                let full = root.join(path);
                let original = std::fs::read(&full).unwrap_or_default();
                self.history.lock().unwrap().push((
                    full.clone(),
                    original,
                    content.to_vec(),
                    encoding,
                ));
                std::fs::write(&full, content).map_err(Self::fail)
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
                Ok(Default::default())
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
                Ok(Default::default())
            }
            fn watch_workspace(&self, _: &Path) -> CoreResult<()> {
                Ok(())
            }
            fn take_workspace_changed(&self) -> bool {
                false
            }
            fn take_workspace_changes(&self) -> Option<Vec<PathBuf>> {
                None
            }
            fn resolve_resource(&self, _: &Path, _: &str) -> CoreResult<Option<String>> {
                Ok(None)
            }
        }
        #[derive(Clone)]
        struct Ctx {
            root: PathBuf,
            gbk: PathBuf,
            utf16: PathBuf,
            utf8: PathBuf,
            untracked: PathBuf,
            gbk_original: Vec<u8>,
            utf16_original: Vec<u8>,
            utf8_original: Vec<u8>,
            project: Arc<EncodingProject>,
        }
        static CTX: Mutex<Option<Ctx>> = Mutex::new(None);
        struct ClearCtx;
        impl Drop for ClearCtx {
            fn drop(&mut self) {
                *CTX.lock().unwrap() = None;
            }
        }
        let _clear = ClearCtx;
        let project_dir = tempfile::tempdir().unwrap();
        let outside_dir = tempfile::tempdir().unwrap();
        let root = open_deveco_core::path::normalize_workspace_path(project_dir.path());
        let gbk = root.join("gbk.ets");
        let utf16 = root.join("utf16.ets");
        let utf8 = root.join("utf8.ets");
        let untracked = open_deveco_core::path::normalize_workspace_path(outside_dir.path())
            .join("outside.ets");
        let gbk_original = b"\xD6\xD0\xCE\xC4\n".to_vec();
        let mut utf16_original = vec![0xFF, 0xFE];
        for unit in "中文\n".encode_utf16() {
            utf16_original.extend_from_slice(&unit.to_le_bytes());
        }
        let utf8_original = "中文\n".as_bytes().to_vec();
        std::fs::write(&gbk, &gbk_original).unwrap();
        std::fs::write(&utf16, &utf16_original).unwrap();
        std::fs::write(&utf8, &utf8_original).unwrap();
        std::fs::write(&untracked, &gbk_original).unwrap();
        let original_services = app_services();
        let _restore = Restore(original_services.clone());
        let project = Arc::new(EncodingProject::default());
        set_app_services(AppServices {
            project: project.clone(),
            ..original_services
        });
        *CTX.lock().unwrap() = Some(Ctx {
            root: root.clone(),
            gbk: gbk.clone(),
            utf16: utf16.clone(),
            utf8: utf8.clone(),
            untracked: untracked.clone(),
            gbk_original: gbk_original.clone(),
            utf16_original: utf16_original.clone(),
            utf8_original: utf8_original.clone(),
            project,
        });

        #[component]
        fn Harness() -> impl IntoElement {
            crate::projects::test_scope();
            crate::projects::test_focus_scope();
            crate::theme::apply_ide_theme();
            crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
            crate::plugins::initialize();
            let done = signal(false);
            let ctx = CTX.lock().unwrap().clone().unwrap();
            view()
                .size_full()
                .flex_col()
                .child(
                    crate::controls::secondary_button("Run Encoding History Check", move || {
                        let ctx = ctx.clone();
                        state().update(|s| {
                            s.screen = AppScreen::Workspace;
                            s.project.root = ctx.root.clone();
                            s.project.name = "encoding-history".into();
                            s.folders.clear();
                            s.preferences.editor_options.file_encodings = vec![
                                FileEncodingRule {
                                    pattern: "gbk.ets".into(),
                                    encoding: FileEncoding::Gbk,
                                },
                                FileEncodingRule {
                                    pattern: "utf16.ets".into(),
                                    encoding: FileEncoding::Utf16Le,
                                },
                                FileEncodingRule {
                                    pattern: "utf8.ets".into(),
                                    encoding: FileEncoding::Utf8,
                                },
                                FileEncodingRule {
                                    pattern: ctx.untracked.to_string_lossy().into_owned(),
                                    encoding: FileEncoding::Gbk,
                                },
                            ];
                            s.files = vec![
                                FileEntry {
                                    full_path: ctx.gbk.clone(),
                                    path: "gbk.ets".into(),
                                    display_name: "gbk.ets".into(),
                                    language: LanguageId::ArkTs,
                                    content: Some("中文\n".into()),
                                    dirty: false,
                                    pinned: false,
                                },
                                FileEntry {
                                    full_path: ctx.utf16.clone(),
                                    path: "utf16.ets".into(),
                                    display_name: "utf16.ets".into(),
                                    language: LanguageId::ArkTs,
                                    content: Some("中文\n".into()),
                                    dirty: false,
                                    pinned: false,
                                },
                                FileEntry {
                                    full_path: ctx.utf8.clone(),
                                    path: "utf8.ets".into(),
                                    display_name: "utf8.ets".into(),
                                    language: LanguageId::ArkTs,
                                    content: Some("中文\n".into()),
                                    dirty: false,
                                    pinned: false,
                                },
                                FileEntry {
                                    full_path: ctx.untracked.clone(),
                                    path: "outside.ets".into(),
                                    display_name: "outside.ets".into(),
                                    language: LanguageId::ArkTs,
                                    content: Some("中文\n".into()),
                                    dirty: false,
                                    pinned: false,
                                },
                            ];
                            s.open_tabs = vec![0, 1, 2, 3];
                            s.active_file_index = Some(0);
                            s.formats.clear();
                            s.groups = Default::default();
                        });
                        crate::projects::test_focus_scope();
                        focus_group(GroupId::PRIMARY);
                        clear_disk_sync();

                        let gbk_new = encoding_rs::GBK.encode("新中文\n").0.into_owned();
                        let mut utf16_new = vec![0xFF, 0xFE];
                        for unit in "新中文\n".encode_utf16() {
                            utf16_new.extend_from_slice(&unit.to_le_bytes());
                        }
                        let utf8_new = "新中文\n".as_bytes().to_vec();
                        for (idx, expected) in [
                            (0usize, gbk_new.clone()),
                            (1usize, utf16_new.clone()),
                            (2usize, utf8_new.clone()),
                        ] {
                            select_file(idx);
                            update_active_content("新中文\n".into());
                            save_active_file();
                            let path = match idx {
                                0 => &ctx.gbk,
                                1 => &ctx.utf16,
                                _ => &ctx.utf8,
                            };
                            assert_eq!(std::fs::read(path).unwrap(), expected);
                        }
                        select_file(3);
                        update_active_content("新中文\n".into());
                        save_active_file();
                        assert_eq!(std::fs::read(&ctx.untracked).unwrap(), gbk_new);

                        let history = ctx.project.history.lock().unwrap();
                        assert_eq!(history.len(), 3);
                        assert_eq!(history[0].0, ctx.gbk);
                        assert_eq!(history[0].1, ctx.gbk_original);
                        assert_eq!(history[0].2, gbk_new);
                        assert_eq!(history[0].3, FileEncoding::Gbk);
                        assert_eq!(history[1].0, ctx.utf16);
                        assert_eq!(history[1].1, ctx.utf16_original);
                        assert_eq!(history[1].2, utf16_new);
                        assert_eq!(history[1].3, FileEncoding::Utf16Le);
                        assert_eq!(history[2].0, ctx.utf8);
                        assert_eq!(history[2].1, ctx.utf8_original);
                        assert_eq!(history[2].2, utf8_new);
                        assert_eq!(history[2].3, FileEncoding::Utf8);
                        let writes = ctx.project.writes.lock().unwrap();
                        assert_eq!(writes.len(), 1);
                        assert_eq!(writes[0].0, ctx.untracked);
                        assert_eq!(writes[0].1, gbk_new);
                        done.set(true);
                    })
                    .test_id("encoding-history-run"),
                )
                .child(when(move || done.get(), || text("encoding-history-ok")))
        }

        let config = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<Harness>());
        let mut app = nsh_testing::Headless::start(config).unwrap();
        app.wait_for("id:encoding-history-run")?;
        app.press("id:encoding-history-run")?;
        app.wait_for("encoding-history-ok")?;
        Ok(())
    }
}
