//! File-local editor presentation. Neither a zoom gesture nor a soft-wrap
//! toggle changes preferences, the underlying buffer or its undo history.
use super::{groups::Presentation, *};

// Keep interactive zoom within the range offered by Settings > Editor > Font.
pub(super) const MIN_SIZE: i16 = 8;
pub(super) const MAX_SIZE: i16 = 48;

pub(super) fn base_size(prefs: &IdePreferences) -> i16 {
    prefs.font_size.clamp(MIN_SIZE as u16, MAX_SIZE as u16) as i16
}

fn interface_scale(prefs: &IdePreferences) -> f32 {
    crate::theme::display::font_scale_for(prefs.interface.font_size)
}

#[cfg(test)]
fn visible_size(prefs: &IdePreferences, view: Presentation) -> f32 {
    f32::from(view.size(prefs))
}

fn visible_size_for(base: i16, view: Presentation) -> f32 {
    f32::from(view.size_with_base(base))
}

fn visible_line_height_for(base: i16, prefs: &IdePreferences, view: Presentation) -> f32 {
    visible_size_for(base, view) * f32::from(prefs.line_height_percent) / 100.
}

#[cfg(test)]
fn visible_line_height(prefs: &IdePreferences, view: Presentation) -> f32 {
    visible_size(prefs, view) * f32::from(prefs.line_height_percent) / 100.
}

// NSH's global text scale implements the interface font size and reaches
// every text node, code views included. Divide only that multiplier out of
// the code view's props: a surface UI scale (desktop zoom) and embedded zoom
// folded into the remaining text scale still grow the editor.
#[cfg(test)]
fn editor_size(prefs: &IdePreferences, view: Presentation) -> f32 {
    visible_size(prefs, view) / interface_scale(prefs)
}

fn editor_size_for(base: i16, prefs: &IdePreferences, view: Presentation) -> f32 {
    visible_size_for(base, view) / interface_scale(prefs)
}

fn editor_line_height_for(base: i16, prefs: &IdePreferences, view: Presentation) -> f32 {
    visible_line_height_for(base, prefs, view) / interface_scale(prefs)
}

#[cfg(test)]
fn editor_line_height(prefs: &IdePreferences, view: Presentation) -> f32 {
    visible_line_height(prefs, view) / interface_scale(prefs)
}

impl Presentation {
    #[cfg(test)]
    fn size(self, prefs: &IdePreferences) -> i16 {
        self.size_with_base(base_size(prefs))
    }

    pub(super) fn size_with_base(self, base: i16) -> i16 {
        (base + self.zoom).clamp(MIN_SIZE, MAX_SIZE)
    }

    #[cfg(test)]
    fn zoom_by(&mut self, prefs: &IdePreferences, delta: i16) {
        // Apply the step to the *visible* size, even after the user has
        // changed their default font while this file was still open.
        self.zoom_by_base(base_size(prefs), delta);
    }

    fn zoom_by_base(&mut self, base: i16, delta: i16) {
        let size = self
            .size_with_base(base)
            .saturating_add(delta)
            .clamp(MIN_SIZE, MAX_SIZE);
        self.zoom = size - base;
    }

    fn toggle_wrap(&mut self, prefs: &IdePreferences) {
        let wrap = !self.wrap.unwrap_or(prefs.wrap);
        self.wrap = (wrap != prefs.wrap).then_some(wrap);
    }
}

impl IdeState {
    pub(super) fn presentation(&self, split: impl Into<GroupId>) -> Presentation {
        self.pane_index(split)
            .and_then(|i| self.files.get(i))
            .and_then(|file| self.groups.presentation.get(&file.full_path))
            .copied()
            .unwrap_or_default()
    }

    fn update_presentation(
        &mut self,
        split: impl Into<GroupId>,
        f: impl FnOnce(&mut Presentation, &IdePreferences),
    ) {
        let split = split.into();
        let Some(file) = self.pane_index(split).and_then(|i| self.files.get(i)) else {
            return;
        };
        let entry = self
            .groups
            .presentation
            .entry(file.full_path.clone())
            .or_default();
        f(entry, &self.preferences);
        if entry.wrap.is_none() && entry.zoom == 0 {
            self.groups.presentation.remove(&file.full_path);
        }
    }
}

/// The visible font size of a document pane, in editor points.
pub(crate) fn pane_font_size(split: impl Into<GroupId>) -> f32 {
    state().with(|s| visible_size_for(s.editor_base_size(), s.presentation(split)))
}

/// The visible row height of a document pane, in editor points.
pub(crate) fn pane_line_height(split: impl Into<GroupId>) -> f32 {
    state().with(|s| {
        visible_line_height_for(s.editor_base_size(), &s.preferences, s.presentation(split))
    })
}

/// The NSH editor font size for a document pane once the interface
/// font-size multiplier is divided out.
pub(crate) fn pane_editor_font_size(split: impl Into<GroupId>) -> f32 {
    state().with(|s| editor_size_for(s.editor_base_size(), &s.preferences, s.presentation(split)))
}

/// The NSH editor row height for a document pane once the interface
/// font-size multiplier is divided out.
pub(crate) fn pane_editor_line_height(split: impl Into<GroupId>) -> f32 {
    state().with(|s| {
        editor_line_height_for(s.editor_base_size(), &s.preferences, s.presentation(split))
    })
}

/// Converts a code-view point size to the NSH prop value that keeps the
/// code view independent of the interface font size. Embedded hosts fold IDE
/// zoom into the global text scale, so the value still follows that zoom.
pub(crate) fn code_view_points(points: f32) -> f32 {
    state().with(|s| points / interface_scale(&s.preferences))
}

/// The interface font-size multiplier currently applied to chrome text.
pub(crate) fn interface_font_scale() -> f32 {
    state().with(|s| interface_scale(&s.preferences))
}

pub(crate) fn pane_wrap(split: impl Into<GroupId>) -> bool {
    state().with(|s| s.presentation(split).wrap.unwrap_or(s.preferences.wrap))
}

pub(crate) fn zoom_pane(split: impl Into<GroupId>, delta: i16) {
    let split = split.into();
    // Read the effective base before updating so the state observer is not
    // re-entered while the change publishes.
    let base = state().with(|s| s.editor_base_size());
    state().update(|s| {
        s.update_presentation(split, |view, _| view.zoom_by_base(base, delta));
    });
}

pub(crate) fn reset_font_size() {
    state().update(|s| s.update_presentation(s.groups.focused, |view, _| view.zoom = 0));
}

pub(crate) fn toggle_soft_wrap() {
    state().update(|s| s.update_presentation(s.groups.focused, Presentation::toggle_wrap));
}

// Only invalidate the native menu when a checkmark or availability changes.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct PresentationControls {
    pub wrapped: bool,
    pub increase: bool,
    pub decrease: bool,
    pub reset: bool,
}

pub(crate) fn presentation_controls() -> PresentationControls {
    state().with(|s| {
        let view = s.presentation(s.groups.focused);
        let size = view.size_with_base(s.editor_base_size());
        PresentationControls {
            wrapped: s.active_file_index.is_some() && view.wrap.unwrap_or(s.preferences.wrap),
            increase: size < MAX_SIZE,
            decrease: size > MIN_SIZE,
            reset: view.zoom != 0,
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overrides_follow_the_file_across_focus_changes_and_reset_independently() {
        let mut s = IdeState::default();
        s.preferences.font_size = 14;
        s.preferences.wrap = true;
        for path in ["entry/Index.ets", "feature/Index.ets"] {
            s.files.push(FileEntry {
                full_path: path.into(),
                path: path.into(),
                display_name: "Index.ets".into(),
                language: LanguageId::ArkTs,
                content: None,
                dirty: false,
                pinned: false,
            });
        }
        s.active_file_index = Some(0);
        let split = s
            .groups
            .split_group(GroupId::PRIMARY, SplitDirection::Right)
            .unwrap();
        s.join_group(1, split);
        s.set_group_active(split, Some(1));
        s.update_presentation(split, Presentation::toggle_wrap);
        s.update_presentation(split, |v, p| v.zoom_by(p, 2));
        s.change_group(split);
        assert_eq!(s.presentation(split).size(&s.preferences), 16);
        assert_eq!(s.presentation(split).wrap, Some(false));
        assert_eq!(s.presentation(GroupId::PRIMARY).size(&s.preferences), 14);
        assert_eq!(s.presentation(GroupId::PRIMARY).wrap, None);
        assert_eq!(s.preferences.font_size, 14);
        assert!(s.preferences.wrap);
        assert!(!s.files[1].dirty);

        s.set_group_active(split, Some(1));
        s.update_presentation(split, |v, _| v.zoom = 0);
        assert_eq!(s.presentation(split).size(&s.preferences), 14);
        assert_eq!(s.presentation(split).wrap, Some(false));
        assert_eq!(s.presentation(GroupId::PRIMARY).size(&s.preferences), 14);
        assert_eq!(s.presentation(GroupId::PRIMARY).wrap, None);
        s.update_presentation(split, Presentation::toggle_wrap);
        assert!(s.groups.presentation.is_empty());
    }

    #[test]
    fn interface_font_size_does_not_change_code_view_typography() {
        let mut prefs = IdePreferences::default();
        let mut view = Presentation::default();
        assert_eq!(visible_size(&prefs, view), 14.);
        assert_eq!(visible_line_height(&prefs, view), 21.);
        assert_eq!(editor_size(&prefs, view), 14.);
        assert_eq!(editor_line_height(&prefs, view), 21.);

        prefs.interface.font_size = 28;
        assert_eq!(visible_size(&prefs, view), 14.);
        assert_eq!(visible_line_height(&prefs, view), 21.);
        assert!((editor_size(&prefs, view) - 7.).abs() < 1e-6);
        assert!((editor_line_height(&prefs, view) - 10.5).abs() < 1e-6);

        // Per-file zoom still changes the visible size; reset returns to the
        // editor preference rather than the interface font size.
        view.zoom = 2;
        assert_eq!(visible_size(&prefs, view), 16.);
        assert_eq!(visible_line_height(&prefs, view), 24.);
        assert!((editor_size(&prefs, view) - 8.).abs() < 1e-6);
        assert!((editor_line_height(&prefs, view) - 12.).abs() < 1e-6);
        view.zoom = 0;
        prefs.interface.font_size = 14;
        assert_eq!(editor_size(&prefs, view), 14.);

        // Editor font and line-height preferences stay independent too.
        prefs.font_size = 16;
        prefs.line_height_percent = 125;
        assert_eq!(visible_size(&prefs, view), 16.);
        assert_eq!(editor_size(&prefs, view), 16.);
        assert_eq!(editor_line_height(&prefs, view), 20.);
    }

    #[test]
    fn zoom_reverses_immediately_at_limits_and_tracks_font_preferences() {
        let mut prefs = IdePreferences::default();
        let mut view = Presentation::default();
        view.zoom_by(&prefs, i16::MAX);
        assert_eq!(view.size(&prefs), MAX_SIZE);
        view.zoom_by(&prefs, -1);
        assert_eq!(view.size(&prefs), MAX_SIZE - 1);
        view.zoom_by(&prefs, i16::MIN);
        assert_eq!(view.size(&prefs), MIN_SIZE);
        prefs.font_size = MIN_SIZE as u16;
        view.zoom_by(&prefs, 1);
        assert_eq!(view.size(&prefs), MIN_SIZE + 1);
        prefs.font_size = 16;
        assert_eq!(view.size(&prefs), 17);
    }
}
