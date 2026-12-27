//! Presentation mode: a temporary, per-window font and distraction-free layout.
//!
//! Entering never writes settings. Effective typography and interface zoom are
//! overlaid on the persisted preferences, while the dock and file presentation
//! state are captured so leaving restores them exactly.
use super::{dock, editor::CompactPane, groups::Presentation, *};
use nsh_core::desktop::WindowMode;
use open_deveco_core::model::InterfacePreferences;
use std::path::PathBuf;

/// DevEco Studio's default presentation scale (125% would only modestly grow
/// the editor; the stock presentation mode uses a 175% IDE scale).
pub(crate) const PRESENTATION_ZOOM_PERCENT: u16 = 175;
/// Default DevEco presentation font size at the stock 14 pt editor font.
pub(crate) const PRESENTATION_MIN_FONT_SIZE: u16 = 24;
const PRESENTATION_FONT_NUMERATOR: u32 = 7;
const PRESENTATION_FONT_DENOMINATOR: u32 = 4;

/// The temporary editor font size selected by presentation mode. It is computed
/// from the current preference rather than written to it, so custom sizes stay
/// intact and a settings change made while presenting is not overwritten.
pub(super) fn presentation_font_size(prefs: &IdePreferences) -> u16 {
    let base = super::presentation::base_size(prefs) as u32;
    let scaled = (base * PRESENTATION_FONT_NUMERATOR / PRESENTATION_FONT_DENOMINATOR) as u16;
    scaled.clamp(
        PRESENTATION_MIN_FONT_SIZE,
        super::presentation::MAX_SIZE as u16,
    )
}

#[derive(Clone)]
pub(super) struct LayoutSnapshot {
    /// The complete dock model, including open tabs, placements, sizes, split
    /// ratios, pins, grouped tabs and removal history.
    pub(super) dock: dock::Layout,
    pub(super) active_left_tab: LeftToolTab,
    pub(super) active_right_tab: RightPanelTab,
    pub(super) active_bottom_tab: BottomTab,
    pub(super) maximized_tool: Option<dock::Tool>,
    pub(super) compact_pane: Option<CompactPane>,
    pub(super) distraction_free: bool,
}

#[derive(Clone)]
pub(super) struct PresentationMode {
    pub(super) layout: LayoutSnapshot,
    pub(super) editor_font_size: u16,
    pub(super) zoom_percent: u16,
    pub(super) presentations: std::collections::HashMap<PathBuf, Presentation>,
}

#[derive(Clone)]
pub(super) struct ZenMode {
    pub(super) layout: LayoutSnapshot,
    pub(super) prior_window_mode: Option<WindowMode>,
}

#[derive(Clone, Default)]
struct WorkspaceWindow(Option<nsh_core::element::desktop::WindowRef>);

impl IdeState {
    fn capture_layout(&self) -> LayoutSnapshot {
        LayoutSnapshot {
            dock: self.dock.clone(),
            active_left_tab: self.active_left_tab,
            active_right_tab: self.active_right_tab,
            active_bottom_tab: self.active_bottom_tab,
            maximized_tool: self.maximized_tool,
            compact_pane: self.compact_pane,
            distraction_free: self.distraction_free,
        }
    }

    fn restore_layout(&mut self, layout: LayoutSnapshot) {
        self.dock = layout.dock;
        self.active_left_tab = layout.active_left_tab;
        self.active_right_tab = layout.active_right_tab;
        self.active_bottom_tab = layout.active_bottom_tab;
        self.maximized_tool = layout.maximized_tool;
        self.compact_pane = layout.compact_pane;
        self.distraction_free = layout.distraction_free;
    }

    pub(super) fn is_presentation_mode(&self) -> bool {
        self.presentation_mode.is_some()
    }

    pub(super) fn is_zen_mode(&self) -> bool {
        self.zen_mode.is_some()
    }

    pub(super) fn is_distraction_free_layout(&self) -> bool {
        self.distraction_free || self.is_presentation_mode() || self.is_zen_mode()
    }

    pub(super) fn begin_presentation_mode(&mut self) {
        if self.presentation_mode.is_some() {
            return;
        }
        if let Some(zen) = self.zen_mode.take() {
            self.restore_layout(zen.layout);
        }
        let session = PresentationMode {
            layout: self.capture_layout(),
            editor_font_size: presentation_font_size(&self.preferences),
            zoom_percent: PRESENTATION_ZOOM_PERCENT,
            presentations: self.groups.presentation.clone(),
        };
        self.presentation_mode = Some(session);
    }

    pub(super) fn end_presentation_mode(&mut self) {
        let Some(mode) = self.presentation_mode.take() else {
            return;
        };
        self.restore_layout(mode.layout);
        self.groups.presentation = mode.presentations;
    }

    pub(super) fn begin_zen_mode(&mut self, prior_window_mode: Option<WindowMode>) {
        if self.zen_mode.is_some() {
            return;
        }
        if self.presentation_mode.is_some() {
            self.end_presentation_mode();
        }
        let session = ZenMode {
            layout: self.capture_layout(),
            prior_window_mode,
        };
        self.zen_mode = Some(session);
    }

    pub(super) fn end_zen_mode(&mut self) -> Option<Option<WindowMode>> {
        let mode = self.zen_mode.take()?;
        self.restore_layout(mode.layout);
        Some(mode.prior_window_mode)
    }

    /// The editor preference or presentation override, before per-file zoom.
    pub(super) fn editor_base_size(&self) -> i16 {
        self.presentation_mode.as_ref().map_or_else(
            || super::presentation::base_size(&self.preferences),
            |mode| {
                mode.editor_font_size
                    .min(super::presentation::MAX_SIZE as u16) as i16
            },
        )
    }

    /// The interface preferences applied to this window. Presentation mode
    /// overrides zoom only; the persisted font, family and accessibility
    /// settings stay active.
    pub(super) fn effective_interface(&self) -> InterfacePreferences {
        let mut interface = self.preferences.interface.clone();
        if let Some(mode) = &self.presentation_mode {
            interface.zoom_percent = mode.zoom_percent;
        }
        interface
    }

    pub(super) fn set_presentation_zoom(&mut self, percent: u16) -> bool {
        let Some(mode) = &mut self.presentation_mode else {
            return false;
        };
        mode.zoom_percent = percent;
        true
    }
}

pub(crate) fn presentation_mode_active() -> bool {
    state().with(|s| s.is_presentation_mode())
}

pub(crate) fn zen_mode_active() -> bool {
    state().with(|s| s.is_zen_mode())
}

pub(crate) fn distraction_free() -> bool {
    state().with(|s| s.distraction_free)
}

/// Panels and stripes are hidden in distraction-free, presentation, and zen
/// modes, while dock state is snapshotted and restored by presentation and zen.
pub(crate) fn distraction_free_layout() -> bool {
    state().with(|s| s.is_distraction_free_layout())
}

pub(crate) fn toggle_distraction_free() {
    if presentation_mode_active() || zen_mode_active() {
        return;
    }
    state().update(|s| s.distraction_free = !s.distraction_free);
}

pub(crate) fn status_bar_preference() -> bool {
    state().with(|s| s.preferences.status_bar)
}

pub(crate) fn status_bar_visible() -> bool {
    state().with(|s| !s.is_distraction_free_layout() && s.preferences.status_bar)
}

pub(crate) fn toggle_status_bar() {
    if distraction_free_layout() {
        return;
    }
    let next = !status_bar_preference();
    quick_preference(|prefs| prefs.status_bar = next);
}

pub(crate) fn toolbar_preference() -> bool {
    state().with(|s| s.preferences.toolbar)
}

pub(crate) fn toolbar_visible() -> bool {
    state().with(|s| !s.is_distraction_free_layout() && s.preferences.toolbar)
}

pub(crate) fn toggle_toolbar() {
    if distraction_free_layout() {
        return;
    }
    let next = !toolbar_preference();
    quick_preference(|prefs| prefs.toolbar = next);
}

pub(crate) fn tool_window_bars_preference() -> bool {
    state().with(|s| s.preferences.tool_window_bars)
}

pub(crate) fn tool_window_bars_visible() -> bool {
    state().with(|s| !s.is_distraction_free_layout() && s.preferences.tool_window_bars)
}

pub(crate) fn toggle_tool_window_bars() {
    if distraction_free_layout() {
        return;
    }
    let next = !tool_window_bars_preference();
    quick_preference(|prefs| prefs.tool_window_bars = next);
}

pub(crate) fn effective_interface() -> InterfacePreferences {
    state().with(|s| s.effective_interface())
}

pub(crate) fn effective_zoom_percent() -> u16 {
    state().with(|s| s.effective_interface().zoom_percent)
}

pub(crate) fn set_presentation_zoom(percent: u16) {
    state().update(|s| {
        s.set_presentation_zoom(percent);
    });
}

fn focus_editor() {
    crate::projects::after_render(|| {
        crate::plugins::EditorTarget::active().focus_source();
    });
}

fn workspace_window() -> Option<nsh_core::element::desktop::WindowRef> {
    crate::projects::local::<WorkspaceWindow>().with_untracked(|slot| slot.0.clone())
}

/// Bind the workspace host window so Zen Mode can snapshot and restore
/// full-screen state and exit cleanly if OS full-screen ends externally.
pub(crate) fn bind_workspace_window(window: nsh_core::element::desktop::WindowRef) {
    crate::projects::local::<WorkspaceWindow>().set(WorkspaceWindow(Some(window.clone())));
    let was_fullscreen = std::cell::Cell::new(false);
    effect(move || {
        let is_fullscreen = window
            .state()
            .is_some_and(|s| s.mode == WindowMode::FullScreen);
        let was = was_fullscreen.replace(is_fullscreen);
        if was && !is_fullscreen {
            untracked(|| {
                if zen_mode_active() {
                    finish_zen_mode(false, true);
                }
            });
        }
    });
}

pub(crate) fn enter_presentation_mode() {
    if presentation_mode_active() {
        return;
    }
    if zen_mode_active() {
        exit_zen_mode();
    }
    state().update(|s| s.begin_presentation_mode());
    dock::set_active_tool(None);
    focus_editor();
}

pub(crate) fn exit_presentation_mode() {
    if !presentation_mode_active() {
        return;
    }
    state().update(|s| s.end_presentation_mode());
    dock::set_active_tool(None);
    focus_editor();
}

pub(crate) fn toggle_presentation_mode() {
    if presentation_mode_active() {
        exit_presentation_mode();
    } else {
        enter_presentation_mode();
    }
}

pub(crate) fn enter_zen_mode() {
    if zen_mode_active() {
        return;
    }
    if presentation_mode_active() {
        exit_presentation_mode();
    }
    let window = workspace_window();
    let prior_mode = window.as_ref().and_then(|w| w.state()).map(|s| s.mode);
    state().update(|s| s.begin_zen_mode(prior_mode));
    dock::set_active_tool(None);
    focus_editor();
    if prior_mode != Some(WindowMode::FullScreen)
        && let Some(window) = window
    {
        window.set_mode(WindowMode::FullScreen);
    }
}

fn finish_zen_mode(restore_window: bool, restore_focus: bool) {
    if !zen_mode_active() {
        return;
    }
    let mut prior = None;
    state().update(|s| prior = s.end_zen_mode());
    dock::set_active_tool(None);
    if restore_focus {
        focus_editor();
    }
    if restore_window
        && let Some(Some(prev)) = prior
        && prev != WindowMode::FullScreen
        && let Some(window) = workspace_window()
    {
        window.set_mode(prev);
    }
}

pub(crate) fn exit_zen_mode() {
    finish_zen_mode(true, true);
}

pub(crate) fn exit_zen_mode_for_navigation() {
    finish_zen_mode(true, false);
}

pub(crate) fn toggle_zen_mode() {
    if zen_mode_active() {
        exit_zen_mode();
    } else {
        enter_zen_mode();
    }
}

pub(crate) fn presentation_assistant_enabled() -> bool {
    state().with(|s| s.preferences.presentation_assistant)
}

pub(crate) fn set_presentation_assistant(enabled: bool) {
    quick_preference(|prefs| prefs.presentation_assistant = enabled);
    if !enabled {
        crate::workspace::presentation_assistant::clear();
    }
}

pub(crate) fn toggle_presentation_assistant() {
    set_presentation_assistant(!presentation_assistant_enabled());
}

pub(crate) fn compact_mode() -> bool {
    state().with(|s| s.preferences.compact_mode)
}

pub(crate) fn set_compact_mode(enabled: bool) {
    quick_preference(|prefs| prefs.compact_mode = enabled);
}

pub(crate) fn toggle_compact_mode() {
    set_compact_mode(!compact_mode());
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::{BottomTab, LeftToolTab, RightPanelTab, SplitDirection};
    use open_deveco_core::LanguageId;

    fn state_with_file() -> IdeState {
        let mut s = IdeState::default();
        let path = PathBuf::from("entry/Index.ets");
        s.files.push(FileEntry {
            full_path: path.clone(),
            path: "Index.ets".into(),
            display_name: "Index.ets".into(),
            language: LanguageId::ArkTs,
            content: None,
            dirty: false,
            pinned: false,
        });
        s.open_tabs = vec![0];
        s.active_file_index = Some(0);
        s.groups.presentation.insert(
            path,
            Presentation {
                wrap: Some(false),
                zoom: 2,
            },
        );
        s
    }

    #[test]
    fn presentation_font_size_scales_from_custom_preferences_with_a_dev_eco_floor() {
        let mut prefs = IdePreferences::default();
        assert_eq!(presentation_font_size(&prefs), 24);
        prefs.font_size = 8;
        assert_eq!(presentation_font_size(&prefs), 24);
        prefs.font_size = 16;
        assert_eq!(presentation_font_size(&prefs), 28);
        prefs.font_size = 18;
        assert_eq!(presentation_font_size(&prefs), 31);
        prefs.font_size = 24;
        assert_eq!(presentation_font_size(&prefs), 42);
        prefs.font_size = 48;
        assert_eq!(presentation_font_size(&prefs), 48);
    }

    #[test]
    fn presentation_mode_round_trips_font_zoom_dock_and_panels_without_writing_preferences() {
        let mut s = state_with_file();
        s.preferences.font_size = 18;
        s.preferences.interface.font_size = 16;
        s.preferences.interface.zoom_percent = 125;
        s.preferences.wrap = true;
        s.distraction_free = true;
        s.open_tool(dock::Tool::Bottom(BottomTab::Terminal));
        s.active_left_tab = LeftToolTab::Project;
        s.active_bottom_tab = BottomTab::Terminal;
        s.maximized_tool = Some(dock::Tool::Bottom(BottomTab::Terminal));
        s.compact_pane = Some(CompactPane::Editor);
        s.split_mode = Some(SplitDirection::Right);
        s.split_file_index = Some(0);

        let saved_dock = s.dock.snapshot();
        let saved_presentations = s.groups.presentation.clone();
        let saved_preferences = s.preferences.clone();
        let before = s
            .presentation(GroupId::PRIMARY)
            .size_with_base(s.editor_base_size());
        assert_eq!(before, 20); // 18 pt preference plus 2 pt per-file zoom

        s.begin_presentation_mode();
        assert!(s.is_presentation_mode());
        assert_eq!(s.preferences, saved_preferences);
        assert_eq!(s.editor_base_size(), 31);
        let presenting = s
            .presentation(GroupId::PRIMARY)
            .size_with_base(s.editor_base_size());
        assert_eq!(presenting, 33); // 31 pt presentation base plus the file zoom
        let interface = s.effective_interface();
        assert_eq!(interface.zoom_percent, PRESENTATION_ZOOM_PERCENT);
        assert_eq!(interface.font_size, 16);
        assert!(s.distraction_free);

        // Changes made while presenting are temporary except persisted settings.
        s.set_presentation_zoom(150);
        assert_eq!(s.effective_interface().zoom_percent, 150);
        s.open_tool(dock::Tool::Bottom(BottomTab::Problems));
        s.active_bottom_tab = BottomTab::Problems;
        s.maximized_tool = None;
        s.compact_pane = Some(CompactPane::Left);
        s.groups.presentation.clear();
        s.distraction_free = false;
        s.preferences.font_size = 20;
        s.preferences.interface.zoom_percent = 110;

        s.end_presentation_mode();
        assert!(!s.is_presentation_mode());
        assert_eq!(s.dock.snapshot(), saved_dock);
        assert_eq!(s.active_left_tab, LeftToolTab::Project);
        assert_eq!(s.active_right_tab, RightPanelTab::Previewer);
        assert_eq!(s.active_bottom_tab, BottomTab::Terminal);
        assert_eq!(
            s.maximized_tool,
            Some(dock::Tool::Bottom(BottomTab::Terminal))
        );
        assert_eq!(s.compact_pane, Some(CompactPane::Editor));
        assert!(s.distraction_free);
        assert_eq!(s.groups.presentation, saved_presentations);
        // Settings changed while presenting remain persisted and visible;
        // presentation never restores over or writes non-presentation settings.
        assert_eq!(s.preferences.font_size, 20);
        assert_eq!(s.preferences.interface.zoom_percent, 110);
        assert_eq!(s.editor_base_size(), 20);
        assert_eq!(s.effective_interface().zoom_percent, 110);
        assert_eq!(
            s.presentation(GroupId::PRIMARY)
                .size_with_base(s.editor_base_size()),
            22
        );
    }

    #[test]
    fn presentation_zoom_and_font_overrides_never_touch_preferences() {
        let mut s = state_with_file();
        s.preferences.font_size = 18;
        s.preferences.interface.zoom_percent = 125;
        let original = s.preferences.clone();

        s.begin_presentation_mode();
        s.set_presentation_zoom(200);
        assert_eq!(s.editor_base_size(), 31);
        assert_eq!(s.effective_interface().zoom_percent, 200);
        assert_eq!(s.preferences, original);

        s.end_presentation_mode();
        assert_eq!(s.preferences, original);
        assert_eq!(s.editor_base_size(), 18);
        assert_eq!(s.effective_interface().zoom_percent, 125);
    }

    #[test]
    fn presentation_mode_is_window_local_and_does_not_change_other_projects() {
        let mut presenting = IdeState::default();
        presenting.preferences.font_size = 18;
        presenting.begin_presentation_mode();
        assert_eq!(presenting.editor_base_size(), 31);
        assert_eq!(presenting.preferences.font_size, 18);

        let other = IdeState::default();
        assert!(!other.is_presentation_mode());
        assert_eq!(other.preferences.font_size, 14);
        assert_eq!(other.editor_base_size(), 14);
        assert_eq!(other.effective_interface().zoom_percent, 100);
    }

    #[test]
    fn status_bar_preference_survives_distraction_free_and_presentation_mode() {
        let mut s = state_with_file();
        assert!(s.preferences.status_bar);
        assert!(!s.distraction_free);

        let visible = |st: &IdeState| {
            !st.distraction_free && !st.is_presentation_mode() && st.preferences.status_bar
        };

        assert!(visible(&s));

        // Hiding the status bar does not enable distraction-free mode.
        s.preferences.status_bar = false;
        assert!(!s.distraction_free);
        assert!(!visible(&s));

        // Entering and exiting presentation mode keeps user's hidden status bar choice.
        s.begin_presentation_mode();
        assert!(!visible(&s));
        s.end_presentation_mode();
        assert!(!visible(&s));
        assert!(!s.preferences.status_bar);

        // Turning the status bar back on hides temporarily during distraction-free and
        // presentation mode, then restores visible on exit.
        s.preferences.status_bar = true;
        assert!(visible(&s));
        s.distraction_free = true;
        assert!(!visible(&s));
        s.distraction_free = false;
        assert!(visible(&s));

        s.begin_presentation_mode();
        assert!(!visible(&s));
        s.end_presentation_mode();
        assert!(visible(&s));
        assert!(s.preferences.status_bar);
    }

    #[test]
    fn toolbar_preference_survives_distraction_free_and_presentation_mode() {
        let mut s = state_with_file();
        assert!(s.preferences.toolbar);
        assert!(!s.distraction_free);

        let visible = |st: &IdeState| {
            !st.distraction_free && !st.is_presentation_mode() && st.preferences.toolbar
        };

        assert!(visible(&s));

        // Hiding the main toolbar does not enable distraction-free mode.
        s.preferences.toolbar = false;
        assert!(!s.distraction_free);
        assert!(!visible(&s));

        // Entering and exiting presentation mode keeps user's hidden toolbar choice.
        s.begin_presentation_mode();
        assert!(!visible(&s));
        s.end_presentation_mode();
        assert!(!visible(&s));
        assert!(!s.preferences.toolbar);

        // Turning toolbar back on hides temporarily during distraction-free and
        // presentation mode, then restores visible on exit.
        s.preferences.toolbar = true;
        assert!(visible(&s));
        s.distraction_free = true;
        assert!(!visible(&s));
        s.distraction_free = false;
        assert!(visible(&s));

        s.begin_presentation_mode();
        assert!(!visible(&s));
        s.end_presentation_mode();
        assert!(visible(&s));
        assert!(s.preferences.toolbar);
    }

    #[test]
    fn zen_mode_snapshots_and_restores_window_mode_distraction_free_and_dock_without_font_overrides()
     {
        let mut s = state_with_file();
        s.preferences.font_size = 18;
        s.preferences.interface.font_size = 16;
        s.preferences.interface.zoom_percent = 125;
        s.distraction_free = false;
        s.open_tool(dock::Tool::Bottom(BottomTab::Terminal));
        s.active_left_tab = LeftToolTab::Project;
        s.active_right_tab = RightPanelTab::Assistant;
        s.active_bottom_tab = BottomTab::Terminal;
        s.maximized_tool = Some(dock::Tool::Bottom(BottomTab::Terminal));
        s.compact_pane = Some(CompactPane::Editor);
        let saved_dock = s.dock.snapshot();

        // 1. Enter from windowed state (`WindowMode::Normal`) with `distraction_free = false`.
        s.begin_zen_mode(Some(WindowMode::Normal));
        assert!(s.is_zen_mode());
        assert!(s.is_distraction_free_layout());
        // Zen mode hides chrome without forcing Presentation Mode font/zoom scaling.
        assert!(!s.distraction_free);
        assert_eq!(s.editor_base_size(), 18);
        assert_eq!(s.effective_interface().zoom_percent, 125);

        // Mutate dock/tabs transiently during Zen Mode.
        s.open_tool(dock::Tool::Bottom(BottomTab::Problems));
        s.active_left_tab = LeftToolTab::Bookmarks;
        s.active_right_tab = RightPanelTab::Previewer;
        s.active_bottom_tab = BottomTab::Problems;
        s.maximized_tool = None;
        s.compact_pane = Some(CompactPane::Left);

        let restored = s.end_zen_mode();
        assert_eq!(restored, Some(Some(WindowMode::Normal)));
        assert!(!s.is_zen_mode());
        assert!(!s.is_distraction_free_layout());
        assert!(!s.distraction_free);
        assert_eq!(s.dock.snapshot(), saved_dock);
        assert_eq!(s.active_left_tab, LeftToolTab::Project);
        assert_eq!(s.active_right_tab, RightPanelTab::Assistant);
        assert_eq!(s.active_bottom_tab, BottomTab::Terminal);
        assert_eq!(
            s.maximized_tool,
            Some(dock::Tool::Bottom(BottomTab::Terminal))
        );
        assert_eq!(s.compact_pane, Some(CompactPane::Editor));

        // 2. Enter from already FullScreen + already Distraction Free (`true`).
        s.distraction_free = true;
        s.begin_zen_mode(Some(WindowMode::FullScreen));
        assert!(s.is_zen_mode());
        assert!(s.is_distraction_free_layout());
        let restored_fs = s.end_zen_mode();
        assert_eq!(restored_fs, Some(Some(WindowMode::FullScreen)));
        assert!(!s.is_zen_mode());
        assert!(s.distraction_free);
        assert!(s.is_distraction_free_layout());

        // 3. Interplay with Presentation Mode never stacks or loses original dock state.
        s.distraction_free = false;
        s.begin_presentation_mode();
        assert!(s.is_presentation_mode());
        assert_eq!(s.editor_base_size(), 31);
        s.begin_zen_mode(Some(WindowMode::Maximized));
        assert!(!s.is_presentation_mode());
        assert!(s.is_zen_mode());
        assert_eq!(s.editor_base_size(), 18);
        assert_eq!(s.effective_interface().zoom_percent, 125);
        assert!(!s.distraction_free);

        s.begin_presentation_mode();
        assert!(!s.is_zen_mode());
        assert!(s.is_presentation_mode());
        s.end_presentation_mode();
        assert!(!s.is_presentation_mode());
        assert_eq!(s.dock.snapshot(), saved_dock);
        assert!(!s.distraction_free);
    }
}
