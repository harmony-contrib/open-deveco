//! Session paths are hints only: restore from the current project inventory and disk.
use super::*;
use open_deveco_core::{
    AppServices, FileEncoding, MediaKind, WorkspacePanel, WorkspaceSession, WorkspaceSplit,
    WorkspaceTab,
};
use std::{collections::HashMap, path::Path};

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
        split: s
            .split_mode
            .or_else(|| s.groups.root_axis().map(|a| a.direction()))
            .zip(s.pane_index(GroupId::SPLIT))
            .and_then(|(dir, idx)| {
                Some((
                    match dir {
                        SplitDirection::Right => WorkspaceSplit::Right,
                        SplitDirection::Down => WorkspaceSplit::Down,
                    },
                    path(idx)?,
                ))
            }),
        split_ratio: s.split_ratio,
        dock: Some(s.dock.snapshot()),
        left: WorkspacePanel {
            visible: s.dock.is_open(s.active_left_tab),
            tab: s.active_left_tab.i18n_key().into(),
            size: s.dock.placement(s.active_left_tab).width,
        },
        right: WorkspacePanel {
            visible: s.dock.is_open(s.active_right_tab),
            tab: s.active_right_tab.i18n_key().into(),
            size: s.dock.placement(s.active_right_tab).width,
        },
        bottom: WorkspacePanel {
            visible: s.dock.is_open(s.active_bottom_tab),
            tab: s.active_bottom_tab.i18n_key().into(),
            size: s.dock.placement(s.active_bottom_tab).height,
        },
    }
}

pub(crate) fn save() {
    if crate::projects::is_detached_window() {
        // Detached editor windows are transient views of a project window's
        // tab and must not overwrite that project's saved session.
        return;
    }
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

pub(super) struct RestoredTabs {
    pub tabs: Vec<usize>,
    pub active: Option<usize>,
    /// Text documents read from disk whose LSP buffers must be opened.
    pub documents: Vec<usize>,
}

pub(super) fn open_tabs(
    services: &AppServices,
    root: &Path,
    files: &mut [FileEntry],
    session: Option<&WorkspaceSession>,
    rules: &[open_deveco_core::model::FileEncodingRule],
) -> RestoredTabs {
    let Some(saved) = session.filter(|s| !s.tabs.is_empty()) else {
        return RestoredTabs {
            tabs: Vec::new(),
            active: None,
            documents: Vec::new(),
        };
    };
    // Index only the paths reported by ProjectService, never read a stale path from SQLite directly.
    let index: HashMap<_, _> = files
        .iter()
        .enumerate()
        .map(|(i, file)| (file.full_path.clone(), i))
        .collect();
    let mut opened = Vec::new();
    let mut documents = Vec::new();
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
        let raster = MediaKind::from_path(&entry.full_path) == Some(MediaKind::Raster);
        if raster {
            // Raster pixels load on demand, never through a text buffer.
            entry.content = Some(SharedString::default());
            entry.pinned = pinned;
            opened.push(idx);
            return;
        }
        let is_media = MediaKind::from_path(&entry.full_path).is_some();
        let encoding = super::format::encoding_rule_for(rules, root, &entry.full_path)
            .unwrap_or(FileEncoding::Utf8);
        match super::format::read_text_with_encoding(
            services.project.as_ref(),
            encoding,
            &entry.full_path,
        ) {
            Ok(text) => {
                if !is_media {
                    documents.push(idx);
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
    RestoredTabs {
        tabs: opened,
        active,
        documents,
    }
}

/// Restore only the dock layout and active tool tabs from a saved session.
/// Used when the user already selected files while the session was loading;
/// the dock can follow the saved layout without replacing editor tabs/cursor.
pub(super) fn restore_dock_layout(s: &mut IdeState, saved: Option<&WorkspaceSession>) {
    s.dock = Default::default();
    s.dock_focus_history.clear();
    s.hidden_tools_snapshot = None;
    let Some(saved) = saved else { return };
    s.active_left_tab = LeftToolTab::ALL
        .into_iter()
        .find(|t| t.i18n_key() == saved.left.tab)
        .unwrap_or(LeftToolTab::Project);
    s.active_right_tab = dock::tools()
        .find_map(|t| match t {
            dock::Tool::Right(tab) if tab.i18n_key() == saved.right.tab => Some(tab),
            _ => None,
        })
        .unwrap_or(RightPanelTab::Previewer);
    s.active_bottom_tab = BottomTab::ALL
        .into_iter()
        .find(|t| t.i18n_key() == saved.bottom.tab)
        .unwrap_or(BottomTab::BuildOutput);
    let layout = saved.dock.clone().unwrap_or_else(|| {
        // Upgrade single-slot layouts by ID. Inspector moved from the right
        // to the bottom and Screen Mirroring now defaults to the left bottom rail.
        let mut layout = open_deveco_core::WorkspaceDock::default();
        let inspector = saved.right.visible && saved.right.tab == BottomTab::Inspector.i18n_key();
        if inspector && !saved.bottom.visible {
            s.active_bottom_tab = BottomTab::Inspector;
        }
        let panels = [
            (
                s.active_left_tab.i18n_key(),
                saved.left.visible,
                saved.left.size,
                None,
            ),
            (
                s.active_right_tab.i18n_key(),
                saved.right.visible && !inspector,
                saved.right.size,
                None,
            ),
            (
                s.active_bottom_tab.i18n_key(),
                saved.bottom.visible || inspector,
                None,
                saved.bottom.size,
            ),
        ];
        for (key, visible, width, height) in panels {
            layout.tools.insert(
                key.into(),
                open_deveco_core::ToolPlacement {
                    width,
                    height,
                    ..Default::default()
                },
            );
            if visible {
                layout.open.push(key.to_owned());
            }
        }
        layout
    });
    s.dock = dock::Layout::restore(layout);
    let api_tool = dock::Tool::Right(RightPanelTab::ApiReference);
    if s.dock.placement(api_tool).mode == dock::Mode::Window {
        s.hide_tool(api_tool);
    }
}

pub(super) fn restore_layout(s: &mut IdeState, saved: Option<&WorkspaceSession>) {
    s.split_ratio = None;
    restore_dock_layout(s, saved);
    s.cursor_line = 0;
    s.cursor_column = 0;
    s.editor_cursor_line = 1;
    s.editor_cursor_col = 1;
    let Some(saved) = saved else { return };
    s.split_ratio = saved.split_ratio.filter(|ratio| *ratio > 0. && *ratio < 1.);
    if let Some((dir, path)) = &saved.split {
        let direction = match dir {
            WorkspaceSplit::Down => SplitDirection::Down,
            WorkspaceSplit::Right => SplitDirection::Right,
        };
        if let Some(idx) = s
            .open_tabs
            .iter()
            .copied()
            .find(|&i| s.files[i].full_path == s.project.root.join(path))
        {
            if !s.groups.has_group(GroupId::SPLIT) {
                s.groups.split_group(GroupId::PRIMARY, direction);
            }
            s.join_group_appended(idx, GroupId::SPLIT);
            s.set_group_active(GroupId::SPLIT, Some(idx));
            s.split_mode = Some(direction);
            if let Some(ratio) = s.split_ratio {
                s.groups.set_weights(&[], &[ratio, 1.0 - ratio]);
            }
        }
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
            let restored = open_tabs(
                &app_services(),
                &s.project.root,
                &mut s.files,
                Some(&saved),
                &s.preferences.editor_options.file_encodings,
            );
            (s.open_tabs, s.active_file_index) = (restored.tabs, restored.active);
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
        assert!(check_history_targets(&[tab_file_path(0).unwrap()].into(), true).is_err());
        assert!(check_history_targets(&[tab_file_path(1).unwrap()].into(), true).is_err());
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
            s.cursor_line = 2;
            s.cursor_column = 8;
            s.editor_cursor_line = 3;
            s.editor_cursor_col = 9;
            s.split_mode = Some(SplitDirection::Down);
            s.split_file_index = Some(1);
            s.dock = dock::Layout::restore(Default::default());
            s.open_tool(BottomTab::Terminal);
            s.split_ratio = Some(0.35);
            for (key, width, height) in [
                (s.active_left_tab.i18n_key(), Some(270.), None),
                (s.active_right_tab.i18n_key(), Some(310.), None),
                (s.active_bottom_tab.i18n_key(), None, Some(180.)),
            ] {
                s.dock.saved.tools.insert(
                    key.into(),
                    open_deveco_core::ToolPlacement {
                        width,
                        height,
                        ..Default::default()
                    },
                );
            }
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
            let restored = open_tabs(
                &app_services(),
                &s.project.root,
                &mut s.files,
                Some(&saved),
                &s.preferences.editor_options.file_encodings,
            );
            (s.open_tabs, s.active_file_index) = (restored.tabs, restored.active);
            assert_eq!(s.open_tabs, vec![0, 1]);
            assert_eq!(s.active_file_index, Some(1));
            assert!(s.files[0].pinned);
            s.files[1].content = Some("first\na😀".into());
            s.split_file_index = None;
            s.split_mode = None;
            s.dock = Default::default();
            s.active_bottom_tab = BottomTab::BuildOutput;
            s.split_ratio = None;
            restore_layout(s, Some(&saved));
            assert_eq!(s.pending_jump, Some((1, 3)));
            assert_eq!(s.split_ratio, Some(0.35));
            assert_eq!(s.dock.placement(s.active_left_tab).width, Some(270.));
            assert_eq!(s.dock.placement(s.active_bottom_tab).height, Some(180.));
            assert_eq!(s.dock.placement(s.active_right_tab).width, Some(310.));
            assert!(!s.tool_visible(LeftToolTab::Project) && s.tool_visible(BottomTab::Terminal));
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

    #[component]
    fn RestoredDock() -> impl IntoElement {
        use dock::{Mode, Slot, Tool};
        let project = Tool::Left(LeftToolTab::Project);
        let hilog = Tool::Bottom(BottomTab::HiLog);
        let debug = Tool::Bottom(BottomTab::Debug);
        let preview = Tool::Right(RightPanelTab::Previewer);
        let assistant = Tool::Right(RightPanelTab::Assistant);
        let mirror = Tool::Bottom(BottomTab::ScreenMirroring);
        assert_eq!(mirror.slot(), Slot::LeftBottom);
        let legacy = WorkspaceSession {
            bottom: WorkspacePanel {
                tab: mirror.key().into(),
                visible: true,
                size: Some(245.),
            },
            left: WorkspacePanel {
                tab: project.key().into(),
                visible: true,
                size: Some(290.),
            },
            ..Default::default()
        };
        state().update(|s| restore_layout(s, Some(&legacy)));
        assert_eq!(dock::at(Slot::LeftBottom), Some(mirror));
        assert_eq!(dock::size(Slot::LeftTop), Some(290.));
        assert_eq!(dock::size(Slot::RightTop), None);
        debug.toggle();
        project.move_to(Slot::BottomLeft);
        assert_eq!(dock::at(Slot::BottomLeft), Some(project));
        assert!(!debug.visible());
        project.move_to(Slot::LeftTop);
        debug.toggle();
        hilog.move_to(Slot::BottomRight);
        dock::set_split(Slot::BottomLeft, 0.65);
        dock::resize(Slot::BottomLeft, 285.);
        assert!(hilog.visible() && debug.visible());
        hilog.toggle();
        assert!(debug.visible() && !hilog.visible());
        hilog.toggle();
        preview.toggle();
        dock::resize(Slot::RightTop, 790.);
        assistant.toggle();
        dock::resize(Slot::RightTop, 460.);
        preview.toggle();
        assert_eq!(dock::size(Slot::RightTop), Some(790.));
        preview.set_mode(Mode::Float);
        assistant.toggle();
        toggle_stripe_pin(preview.key());
        let mut saved = state().with_untracked(snapshot);
        saved
            .dock
            .as_mut()
            .unwrap()
            .open
            .push("removed.tool".into());
        state().update(|s| {
            restore_layout(s, None);
            assert!(!s.tool_visible(debug));
            restore_layout(s, Some(&saved));
        });
        assert_eq!(dock::split(Slot::BottomLeft), 0.65);
        assert_eq!(dock::at(Slot::BottomRight), Some(hilog));
        assert_eq!(dock::at(Slot::BottomLeft), Some(debug));
        assert_eq!(dock::size(Slot::BottomLeft), Some(285.));
        assert_eq!(dock::size(Slot::RightTop), Some(460.));
        assert_eq!(preview.mode(), Mode::Float);
        assert!(preview.visible() && assistant.visible());
        assert!(!stripe_tool_pinned(preview.key()));
        preview.set_mode(Mode::Dock);
        assert!(preview.visible() && !assistant.visible());
        assert_eq!(dock::size(Slot::RightTop), Some(790.));
        text("Layout restored")
    }

    #[test]
    fn dock_restores_moves_splits_independent_sizes_and_floating_tools() -> Result<(), String> {
        let config = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<RestoredDock>());
        nsh_testing::Headless::start(config)
            .unwrap()
            .wait_for("Layout restored")
    }

    #[test]
    fn restore_layout_does_not_auto_open_detached_api_reference_window() {
        let mut s = IdeState::default();
        let api = dock::Tool::Right(RightPanelTab::ApiReference);
        let mut saved_dock = open_deveco_core::WorkspaceDock::default();
        saved_dock.open.push(api.key().to_owned());
        saved_dock.tools.insert(
            api.key().to_owned(),
            open_deveco_core::ToolPlacement {
                slot: None,
                mode: dock::Mode::Window,
                width: None,
                height: None,
            },
        );
        let saved = WorkspaceSession {
            dock: Some(saved_dock),
            ..Default::default()
        };
        restore_layout(&mut s, Some(&saved));
        assert!(!s.tool_visible(api));
    }
}
