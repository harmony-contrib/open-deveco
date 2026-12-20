//! Session paths are hints only: restore from the current project inventory and disk.
use super::*;
use open_deveco_core::{
    AppServices, MediaKind, WorkspacePanel, WorkspaceSession, WorkspaceSplit, WorkspaceTab,
};
use std::{collections::HashMap, path::Path};

#[derive(Default, Clone, Copy)]
pub(crate) struct Sizes {
    pub left: Option<f32>,
    pub right: Option<f32>,
    pub bottom: Option<f32>,
    pub split: Option<f32>,
}

pub(crate) fn sizes() -> Sizes {
    state().with(|s| s.sizes)
}

pub(crate) fn resized(change: impl FnOnce(&mut Sizes)) {
    state().update(|s| change(&mut s.sizes))
}

fn snapshot(s: &IdeState) -> WorkspaceSession {
    let path = |i| {
        s.files.get(i).map(|f: &FileEntry| {
            f.full_path
                .strip_prefix(&s.project.root)
                .unwrap_or(&f.full_path)
                .to_owned()
        })
    };
    WorkspaceSession {
        tabs: s
            .open_tabs
            .iter()
            .filter_map(|&i| {
                Some(WorkspaceTab {
                    path: path(i)?,
                    pinned: s.files[i].pinned,
                })
            })
            .collect(),
        active: s.pane_index(false).and_then(path),
        cursor: s.pane_index(false).map(|_| s.primary_cursor()),
        split: s.split_mode.zip(s.pane_index(true)).and_then(|(dir, idx)| {
            Some((
                match dir {
                    SplitDirection::Right => WorkspaceSplit::Right,
                    SplitDirection::Down => WorkspaceSplit::Down,
                },
                path(idx)?,
            ))
        }),
        split_ratio: s.sizes.split,
        left: WorkspacePanel {
            visible: s.show_left_sidebar,
            tab: s.active_left_tab.i18n_key().into(),
            size: s.sizes.left,
        },
        right: WorkspacePanel {
            visible: s.show_right_panel,
            tab: s.active_right_tab.i18n_key().into(),
            size: s.sizes.right,
        },
        bottom: WorkspacePanel {
            visible: s.show_bottom_panel,
            tab: s.active_bottom_tab.i18n_key().into(),
            size: s.sizes.bottom,
        },
    }
}

pub(crate) fn save() {
    let Some((root, session)) = state().with_untracked(|s| {
        (s.screen == AppScreen::Workspace).then(|| (s.project.root.clone(), snapshot(s)))
    }) else {
        return;
    };
    if let Err(err) = app_services()
        .project
        .save_workspace_session(&root, &session)
    {
        log::warn!("Could not save workspace session: {err}");
    }
}

pub(super) fn open_tabs(
    services: &AppServices,
    root: &Path,
    files: &mut [FileEntry],
    session: Option<&WorkspaceSession>,
) -> (Vec<usize>, Option<usize>) {
    let Some(saved) = session.filter(|s| !s.tabs.is_empty()) else {
        return (Vec::new(), None);
    };
    // Index only the paths reported by ProjectService, never read a stale path from SQLite directly.
    let index: HashMap<_, _> = files
        .iter()
        .enumerate()
        .map(|(i, file)| (file.full_path.clone(), i))
        .collect();
    let mut opened = Vec::new();
    let mut open = |idx: usize, pinned: bool| {
        let entry = &mut files[idx];
        if super::analysis::is_package(&entry.full_path) {
            entry.pinned = pinned;
            opened.push(idx);
            return;
        }
        if entry.content.is_some() {
            return;
        }
        if MediaKind::from_path(&entry.full_path).is_some() {
            // The media service loads the actual pixels on demand, never through a text buffer.
            entry.content = Some(SharedString::default());
            entry.pinned = pinned;
            opened.push(idx);
            return;
        }
        match services.project.read_project_file(&entry.full_path) {
            Ok(text) => {
                if let Err(e) = services
                    .lsp
                    .open_document(&entry.full_path, entry.language, &text)
                {
                    log::warn!("LSP open {}: {e}", entry.full_path.display());
                }
                entry.content = Some(text.into());
                entry.pinned = pinned;
                opened.push(idx);
            }
            Err(e) => log::warn!("Cannot restore {}: {e}", entry.full_path.display()),
        }
    };
    for tab in &saved.tabs {
        if let Some(&idx) = index.get(&root.join(&tab.path)) {
            open(idx, tab.pinned)
        }
    }
    let active = saved
        .active
        .as_ref()
        .and_then(|p| index.get(&root.join(p)).copied())
        .filter(|idx| opened.contains(idx))
        .or_else(|| opened.first().copied());
    (opened, active)
}

pub(super) fn restore_layout(s: &mut IdeState, saved: Option<&WorkspaceSession>) {
    s.sizes = Sizes::default();
    s.cursor_line = 0;
    s.cursor_column = 0;
    s.editor_cursor_line = 1;
    s.editor_cursor_col = 1;
    let Some(saved) = saved else { return };
    s.show_left_sidebar = saved.left.visible;
    s.show_right_panel = saved.right.visible;
    s.show_bottom_panel = saved.bottom.visible;
    s.active_left_tab = [
        LeftToolTab::Project,
        LeftToolTab::Resource,
        LeftToolTab::Structure,
        LeftToolTab::Cloud,
        LeftToolTab::Search,
        LeftToolTab::Git,
    ]
    .into_iter()
    .find(|t| t.i18n_key() == saved.left.tab)
    .unwrap_or(LeftToolTab::Project);
    s.active_right_tab = [
        RightPanelTab::Kits,
        RightPanelTab::Previewer,
        RightPanelTab::AppAnalyzer,
        RightPanelTab::Notifications,
        RightPanelTab::Assistant,
        RightPanelTab::Database,
        RightPanelTab::Obfuscation,
        RightPanelTab::Hvigor,
        RightPanelTab::DeviceFiles,
        RightPanelTab::Hierarchy,
        RightPanelTab::ApiReference,
    ]
    .into_iter()
    .find(|t| t.i18n_key() == saved.right.tab)
    .unwrap_or(RightPanelTab::Previewer);
    s.active_bottom_tab = BottomTab::ALL
        .into_iter()
        .find(|t| t.i18n_key() == saved.bottom.tab)
        .unwrap_or(BottomTab::BuildOutput);
    if saved.right.visible && saved.right.tab == BottomTab::Inspector.i18n_key() {
        s.show_right_panel = false;
        if !saved.bottom.visible {
            s.show_bottom_panel = true;
            s.active_bottom_tab = BottomTab::Inspector;
        }
    }
    let valid = |v: &f32| v.is_finite() && *v > 0.;
    s.sizes = Sizes {
        left: saved.left.size.filter(valid),
        right: saved.right.size.filter(valid),
        bottom: saved.bottom.size.filter(valid),
        split: saved
            .split_ratio
            .filter(|ratio| (0.0..1.0).contains(ratio) && *ratio > 0.),
    };
    if let Some((dir, path)) = &saved.split
        && let Some(idx) = s
            .open_tabs
            .iter()
            .copied()
            .find(|&i| s.files[i].full_path == s.project.root.join(path))
    {
        s.join_group(idx, true);
        s.split_file_index = Some(idx);
        s.split_mode = Some(match dir {
            WorkspaceSplit::Down => SplitDirection::Down,
            WorkspaceSplit::Right => SplitDirection::Right,
        });
    }
    if let Some(entry) = s.active_file_index.and_then(|i| s.files.get(i))
        && let Some(active) = saved.active.as_ref()
        && s.project.root.join(active) == entry.full_path
        && MediaKind::from_path(&entry.full_path).is_none()
        && let Some((row, col)) = saved.cursor
        && let Some(text) = entry.content.as_deref()
    {
        // The source may have changed outside the IDE since this snapshot.
        let (line, content) = text
            .split('\n')
            .enumerate()
            .take(row.max(1) as usize)
            .last()
            .unwrap_or_default();
        s.cursor_line = line as u32;
        // NSH positions use UTF-16 units. Stay on a character boundary if
        // the saved column now falls in the middle of a surrogate pair.
        let target = col.saturating_sub(1);
        let mut column = 0;
        for ch in content.trim_end_matches('\r').chars() {
            let next = column + ch.len_utf16() as u32;
            if next > target {
                break;
            }
            column = next;
        }
        s.cursor_column = column;
        s.editor_cursor_line = s.cursor_line + 1;
        s.editor_cursor_col = s.cursor_column + 1;
        s.pending_jump = Some((s.cursor_line, s.cursor_column));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[component]
    fn RestoredMedia() -> impl IntoElement {
        crate::i18n::init_i18n(LanguageOption::En);
        crate::theme::apply_ide_theme();
        seed_plugin_editor();
        state().update(|s| {
            s.project.root = PathBuf::from("gallery");
            for (file, name) in s.files.iter_mut().zip(["photo.png", "icon.svg"]) {
                file.full_path = s.project.root.join(name);
                file.content = None;
            }
            s.files[0].pinned = true;
            s.split_mode = Some(SplitDirection::Right);
            s.split_file_index = Some(1);
            let saved = snapshot(s);
            s.files[0].pinned = false;
            s.split_mode = None;
            s.split_file_index = None;
            (s.open_tabs, s.active_file_index) =
                open_tabs(&app_services(), &s.project.root, &mut s.files, Some(&saved));
            restore_layout(s, Some(&saved));
            assert_eq!(s.open_tabs, [0, 1]);
            assert_eq!(s.active_file_index, Some(0));
            assert!(s.files[0].pinned);
            assert_eq!(s.split_mode, Some(SplitDirection::Right));
            assert_eq!(s.split_file_index, Some(1));
            assert_eq!(s.pending_jump, None);
        });
        assert_eq!(pane_path(true), Some(PathBuf::from("gallery/icon.svg")));
        update_active_content("changed".into());
        focus_group(true);
        assert_eq!(active_file_index(), Some(1));
        update_active_content("changed".into());
        assert!(file_info_at(0).is_none());
        apply_restored_file_content(1, "changed".into(), String::new());
        state().with_untracked(|s| {
            for file in &s.files {
                assert_eq!(file.content.as_deref(), Some(""));
                assert!(!file.dirty);
            }
        });
        text("Restored media")
    }

    #[test]
    fn restores_media_splits_without_reading_or_editing_source_text() -> Result<(), String> {
        let config = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<RestoredMedia>());
        nsh_testing::Headless::start(config)
            .unwrap()
            .wait_for("Restored media")
    }

    #[component]
    fn RestoredWorkspace() -> impl IntoElement {
        crate::i18n::init_i18n(LanguageOption::En);
        crate::theme::apply_ide_theme();
        seed_plugin_editor();
        state().update(|s| {
            s.project.root = PathBuf::from("sample");
            for file in &mut s.files {
                file.full_path = s.project.root.join(&file.full_path);
            }
            s.files[1].pinned = true;
            s.open_tabs = vec![1, 0];
            s.editor_cursor_line = 3;
            s.editor_cursor_col = 9;
            s.split_mode = Some(SplitDirection::Down);
            s.split_file_index = Some(1);
            s.show_left_sidebar = false;
            s.show_bottom_panel = true;
            s.active_bottom_tab = BottomTab::Terminal;
            s.sizes = Sizes {
                left: Some(270.),
                right: Some(310.),
                bottom: Some(180.),
                split: Some(0.35),
            };
            let mut saved = snapshot(s);
            saved.tabs.push(WorkspaceTab {
                path: PathBuf::from("removed"),
                pinned: true,
            });
            s.files.reverse();
            for file in &mut s.files {
                file.content = None;
                file.pinned = false;
            }
            (s.open_tabs, s.active_file_index) =
                open_tabs(&app_services(), &s.project.root, &mut s.files, Some(&saved));
            assert_eq!(s.open_tabs, vec![0, 1]);
            assert_eq!(s.active_file_index, Some(1));
            assert!(s.files[0].pinned);
            s.files[1].content = Some("first\na😀".into());
            s.split_file_index = None;
            s.split_mode = None;
            s.show_left_sidebar = true;
            s.show_bottom_panel = false;
            s.active_bottom_tab = BottomTab::BuildOutput;
            s.sizes = Sizes::default();
            restore_layout(s, Some(&saved));
            assert_eq!(s.pending_jump, Some((1, 3)));
            assert_eq!(s.sizes.split, Some(0.35));
            assert_eq!(s.sizes.left, Some(270.));
            assert_eq!(s.sizes.bottom, Some(180.));
            assert_eq!(s.sizes.right, Some(310.));
            assert!(!s.show_left_sidebar && s.show_bottom_panel);
            assert_eq!(s.split_mode, Some(SplitDirection::Down));
            assert_eq!(s.split_file_index, Some(0));
            assert_eq!(s.active_bottom_tab, BottomTab::Terminal);
        });
        text("Restored")
    }

    #[test]
    fn restores_by_path_and_clamps_the_caret_after_external_edits() -> Result<(), String> {
        let config =
            nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<RestoredWorkspace>());
        nsh_testing::Headless::start(config)
            .unwrap()
            .wait_for("Restored")
    }
}
