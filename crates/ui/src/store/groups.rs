//! Physical groups share open documents. The focused group's selected
//! file is the target of workspace commands, independent of its position.
use super::*;
use crate::services::app_services;

#[derive(Clone, Default)]
pub(super) struct Groups {
    pub split_focused: bool,
    pub secondary: Vec<usize>,
    pub secondary_only: HashSet<usize>,
    pub preview: [Option<usize>; 2],
    pub closed: Vec<PathBuf>,
    pub presentation: std::collections::HashMap<PathBuf, Presentation>,
    // One document can have different positions in the two physical panes.
    pub(super) last_lines: [std::collections::HashMap<PathBuf, u32>; 2],
    other_cursor: (u32, u32),
    pub(super) other_diagnostics: Vec<Diagnostic>,
    pub(super) other_folds: Vec<FoldingRange>,
}

#[derive(Default, Clone, Copy)]
pub(super) struct Presentation {
    pub(super) wrap: Option<bool>,
    pub(super) zoom: i16,
}

impl IdeState {
    pub(super) fn remember_tab_line(&mut self) {
        if let Some(file) = self.active_file_index.and_then(|i| self.files.get(i))
            && super::format::is_text(&file.full_path)
        {
            self.groups.last_lines[self.groups.split_focused as usize]
                .insert(file.full_path.clone(), self.editor_cursor_line.max(1));
        }
    }
    pub(super) fn tab_line(&self, index: usize, split: bool) -> Option<u32> {
        let f = self.files.get(index)?;
        let in_group = if split {
            self.groups.secondary.contains(&index)
        } else {
            !self.groups.secondary_only.contains(&index)
        };
        if !in_group || !self.open_tabs.contains(&index) || !super::format::is_text(&f.full_path) {
            return None;
        }
        if self.pane_index(split) == Some(index) {
            return if self.groups.split_focused == split {
                Some(self.editor_cursor_line.max(1))
            } else {
                Some(self.groups.other_cursor.0.saturating_add(1))
            };
        }
        self.groups.last_lines[split as usize]
            .get(&f.full_path)
            .copied()
    }

    pub(super) fn primary_cursor(&self) -> (u32, u32) {
        if self.groups.split_focused {
            let (l, c) = self.groups.other_cursor;
            (l + 1, c + 1)
        } else {
            (self.editor_cursor_line, self.editor_cursor_col)
        }
    }
    pub(super) fn pane_index(&self, split: bool) -> Option<usize> {
        if self.groups.split_focused == split {
            self.active_file_index
        } else {
            self.split_file_index
        }
    }
    pub(super) fn group_tabs(&self, split: bool) -> Vec<usize> {
        let mut tabs: Vec<_> = if split {
            self.groups
                .secondary
                .iter()
                .copied()
                .filter(|i| self.open_tabs.contains(i))
                .collect()
        } else {
            self.open_tabs
                .iter()
                .copied()
                .filter(|i| !self.groups.secondary_only.contains(i))
                .collect()
        };
        if self.preferences.editor_options.editor_tabs.alphabetical {
            tabs.sort_by_cached_key(|&i| {
                self.files
                    .get(i)
                    .map(|f| (!f.pinned, f.display_name.to_lowercase()))
            });
        }
        tabs
    }
    pub(super) fn join_group(&mut self, index: usize, split: bool) {
        if split {
            if !self.open_tabs.contains(&index) {
                self.groups.secondary_only.insert(index);
            }
            if !self.groups.secondary.contains(&index) {
                self.groups.secondary.push(index);
            }
        } else {
            self.groups.secondary_only.remove(&index);
        }
        if !self.open_tabs.contains(&index) {
            self.open_tabs.push(index);
        }
    }
    pub(super) fn promote(&mut self, index: usize) {
        for p in &mut self.groups.preview {
            if *p == Some(index) {
                *p = None;
            }
        }
    }
    pub(super) fn set_companion(&mut self, index: Option<usize>) {
        if index.is_none() || self.split_file_index != index {
            self.groups.other_folds.clear();
            self.groups.other_diagnostics.clear();
            self.groups.other_cursor = (0, 0);
            self.split_file_index = index;
        }
    }
    pub(super) fn unsplit(&mut self) {
        self.groups.split_focused = false;
        self.groups.last_lines[1].clear();
        self.groups.secondary.clear();
        self.groups.secondary_only.clear();
        self.groups.preview[1] = None;
        self.set_companion(None);
        self.split_mode = None;
    }
    pub(super) fn change_group(&mut self, split: bool) {
        if self.split_mode.is_none() || self.groups.split_focused == split {
            return;
        }
        self.groups.split_focused = split;
        std::mem::swap(&mut self.active_file_index, &mut self.split_file_index);
        let cursor = std::mem::replace(
            &mut self.groups.other_cursor,
            (self.cursor_line, self.cursor_column),
        );
        (self.cursor_line, self.cursor_column) = cursor;
        (self.editor_cursor_line, self.editor_cursor_col) = (cursor.0 + 1, cursor.1 + 1);
        if self.active_file_index != self.split_file_index {
            std::mem::swap(&mut self.diagnostics, &mut self.groups.other_diagnostics);
            std::mem::swap(&mut self.folding_ranges, &mut self.groups.other_folds);
            self.outline.clear();
            super::lsp::schedule_active_analysis(&app_services(), self);
        }
        self.pending_jump = None;
        self.signature_help = None;
        self.showing_actions = false;
        self.code_actions.clear();
        self.navigation.arriving = true;
        super::project::reveal_active_ancestors(self);
    }
}

pub(crate) fn pane_file_index(split: bool) -> Option<usize> {
    state().with(|s| s.pane_index(split))
}
pub(crate) fn group_tabs(split: bool) -> Vec<usize> {
    state().with(|s| s.group_tabs(split))
}
pub(crate) fn split_focused() -> bool {
    state().with(|s| s.groups.split_focused)
}
pub(crate) fn focus_group(split: bool) {
    let split = split && split_mode().is_some();
    if state().with_untracked(|s| s.groups.split_focused != split && s.split_mode.is_some()) {
        state().update(|s| s.change_group(split));
    }
}
pub(crate) fn focused_file_diagnostics() -> Vec<Diagnostic> {
    active_file_diagnostics()
}
pub(crate) fn pane_diagnostics(split: bool) -> Vec<Diagnostic> {
    state().with(|s| {
        let Some(f) = s.pane_index(split).and_then(|i| s.files.get(i)) else {
            return Vec::new();
        };
        let local = if split == s.groups.split_focused || s.split_file_index == s.active_file_index
        {
            &s.diagnostics
        } else {
            &s.groups.other_diagnostics
        };
        s.native_diagnostics
            .iter()
            .chain(local)
            .filter(|d| d.file == f.full_path || d.file.ends_with(f.path.as_str()))
            .cloned()
            .collect()
    })
}
pub(crate) fn pane_folds(split: bool) -> Vec<FoldingRange> {
    state().with(|s| {
        if split == s.groups.split_focused || s.split_file_index == s.active_file_index {
            s.folding_ranges.clone()
        } else {
            s.groups.other_folds.clone()
        }
    })
}

pub(crate) fn preview_tab(split: bool, index: usize) -> bool {
    state().with(|s| {
        s.preferences.editor_options.editor_tabs.preview
            && s.groups.preview[split as usize] == Some(index)
            && s.files.get(index).is_some_and(|f| !f.pinned && !f.dirty)
    })
}
pub(crate) fn keep_tab(split: bool, index: usize) {
    state().update(|s| {
        let preview = &mut s.groups.preview[split as usize];
        if *preview == Some(index) {
            *preview = None;
        }
    });
}

pub(crate) fn preview_file(index: usize) {
    if !editor_pref(|p| p.editor_options.editor_tabs.preview) {
        select_file(index);
        return;
    }
    let split = split_focused();
    let old = state().with_untracked(|s| s.groups.preview[split as usize]);
    if group_tabs(split).contains(&index) {
        select_file(index);
        return;
    }
    select_file(index);
    if active_file_index() != Some(index) {
        return;
    }
    if let Some(prev) = old
        && prev != index
        && preview_tab(split, prev)
    {
        super::editor::discard_preview(prev);
    }
    state().update(|s| s.groups.preview[split as usize] = Some(index));
}
pub(crate) fn can_reopen_tab() -> bool {
    state().with(|s| {
        s.groups
            .closed
            .iter()
            .any(|p| s.files.iter().any(|f| &f.full_path == p))
    })
}
pub(crate) fn reopen_tab() {
    let mut file = None;
    state().update(|s| {
        while let Some(path) = s.groups.closed.pop() {
            if let Some(i) = s.files.iter().position(|f| f.full_path == path) {
                file = Some(i);
                break;
            }
        }
    });
    if let Some(idx) = file {
        crate::editor::activate_file(idx);
    }
}

pub(crate) fn tab_title(index: usize) -> SharedString {
    state().with(|s| {
        let Some(file) = s.files.get(index) else {
            return SharedString::default();
        };
        let options = s.preferences.editor_options.editor_tabs;
        let peers = s
            .open_tabs
            .iter()
            .filter(|&&i| i != index)
            .filter_map(|&i| s.files.get(i))
            .filter(|f| options.parent_on_duplicate && f.display_name == file.display_name);
        let path = file.path.as_str();
        let mut start = path.rfind(['/', '\\']).map_or(0, |i| i + 1);
        for other in peers {
            while start > 0
                && other
                    .path
                    .as_str()
                    .strip_suffix(&path[start..])
                    .is_some_and(|prefix| prefix.is_empty() || prefix.ends_with(['/', '\\']))
            {
                start = path[..start - 1].rfind(['/', '\\']).map_or(0, |i| i + 1);
            }
        }
        let mut title = path[start..].to_owned();
        if !options.extensions
            && let Some(ext) = file.full_path.extension().and_then(|v| v.to_str())
            && let Some(stem) = title.strip_suffix(&format!(".{ext}"))
        {
            title.truncate(stem.len());
        }
        title.into()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn path_and_line_is_specific_to_the_clicked_group_and_never_moves_focus() {
        let mut s = IdeState {
            files: ["A.ets", "B.ets", "image.png"]
                .into_iter()
                .map(|name| FileEntry {
                    full_path: name.into(),
                    path: name.into(),
                    display_name: name.into(),
                    language: LanguageId::ArkTs,
                    content: Some("text".into()),
                    dirty: false,
                    pinned: false,
                })
                .collect(),
            open_tabs: vec![0, 1, 2],
            active_file_index: Some(0),
            editor_cursor_line: 25,
            ..Default::default()
        };
        assert_eq!(s.tab_line(0, false), Some(25));
        assert_eq!(s.tab_line(1, false), None);
        assert_eq!(s.tab_line(2, false), None);
        s.remember_tab_line();
        s.active_file_index = Some(1);
        s.editor_cursor_line = 7;
        s.groups.secondary = vec![0];
        s.split_file_index = Some(0);
        s.groups.other_cursor = (40, 3);
        assert_eq!(s.tab_line(0, false), Some(25));
        assert_eq!(s.tab_line(0, true), Some(41));
        assert_eq!(s.tab_line(1, true), None);
        assert_eq!(s.active_file_index, Some(1));
        assert_eq!(s.editor_cursor_line, 7);
        assert_eq!(s.groups.other_cursor, (40, 3));
    }

    #[test]
    fn replacing_the_companion_clears_only_its_document_state() {
        let mut s = IdeState::default();
        s.set_companion(Some(1));
        s.groups.other_cursor = (3, 2);
        s.groups.other_folds.push(FoldingRange {
            start_line: 2,
            end_line: 6,
            kind: None,
        });
        s.groups.other_diagnostics.push(Diagnostic {
            file: "old.ets".into(),
            line: 2,
            column: 0,
            severity: DiagnosticSeverity::Error,
            message: "old".into(),
            code: None,
            range: None,
        });
        s.set_companion(Some(1));
        assert_eq!(s.groups.other_cursor, (3, 2));
        assert_eq!(s.groups.other_folds.len(), 1);
        assert_eq!(s.groups.other_diagnostics.len(), 1);
        s.set_companion(Some(2));
        assert_eq!(s.groups.other_cursor, (0, 0));
        assert!(s.groups.other_folds.is_empty());
        assert!(s.groups.other_diagnostics.is_empty());
    }

    #[component]
    fn GroupCommands() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        crate::plugins::initialize();
        seed_plugin_editor();
        split_tab(1, SplitDirection::Right);
        assert!(can_close_other_tabs(false, 1));
        assert!(!can_close_other_tabs(true, 1));
        toggle_pin_tab(1);
        for split in [true, false] {
            focus_group(split);
            assert!(can_close_all_tabs(false));
            assert!(!can_close_all_tabs(true));
            assert!(can_close_unmodified_tabs(false));
            assert!(!can_close_unmodified_tabs(true));
        }
        text("Group actions checked")
    }

    #[test]
    fn close_commands_check_the_context_menu_group_even_when_unfocused() -> Result<(), String> {
        let config = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<GroupCommands>());
        nsh_testing::Headless::start(config)
            .unwrap()
            .wait_for("Group actions checked")
    }
}
