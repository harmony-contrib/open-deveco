//! File-local editor presentation. Neither a zoom gesture nor a soft-wrap
//! toggle changes preferences, the underlying buffer or its undo history.
use super::{groups::Presentation, *};

// Keep interactive zoom within the range offered by Settings > Editor > Font.
const MIN_SIZE: i16 = 8;
const MAX_SIZE: i16 = 48;

fn base_size(prefs: &IdePreferences) -> i16 {
    prefs.font_size.clamp(MIN_SIZE as u16, MAX_SIZE as u16) as i16
}

impl Presentation {
    fn size(self, prefs: &IdePreferences) -> i16 {
        (base_size(prefs) + self.zoom).clamp(MIN_SIZE, MAX_SIZE)
    }

    fn zoom_by(&mut self, prefs: &IdePreferences, delta: i16) {
        // Apply the step to the *visible* size, even after the user has
        // changed their default font while this file was still open.
        let size = self
            .size(prefs)
            .saturating_add(delta)
            .clamp(MIN_SIZE, MAX_SIZE);
        self.zoom = size - base_size(prefs);
    }

    fn toggle_wrap(&mut self, prefs: &IdePreferences) {
        let wrap = !self.wrap.unwrap_or(prefs.wrap);
        self.wrap = (wrap != prefs.wrap).then_some(wrap);
    }
}

impl IdeState {
    fn presentation(&self, split: bool) -> Presentation {
        self.pane_index(split)
            .and_then(|i| self.files.get(i))
            .and_then(|file| self.groups.presentation.get(&file.full_path))
            .copied()
            .unwrap_or_default()
    }

    fn update_presentation(
        &mut self,
        split: bool,
        f: impl FnOnce(&mut Presentation, &IdePreferences),
    ) {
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

pub(crate) fn pane_font_size(split: bool) -> f32 {
    state().with(|s| f32::from(s.presentation(split).size(&s.preferences)))
}

pub(crate) fn pane_wrap(split: bool) -> bool {
    state().with(|s| s.presentation(split).wrap.unwrap_or(s.preferences.wrap))
}

pub(crate) fn zoom_pane(split: bool, delta: i16) {
    state().update(|s| s.update_presentation(split, |view, prefs| view.zoom_by(prefs, delta)));
}

pub(crate) fn reset_font_size() {
    state().update(|s| s.update_presentation(s.groups.split_focused, |view, _| view.zoom = 0));
}

pub(crate) fn toggle_soft_wrap() {
    state().update(|s| s.update_presentation(s.groups.split_focused, Presentation::toggle_wrap));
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
        let view = s.presentation(s.groups.split_focused);
        let size = view.size(&s.preferences);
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
        s.split_file_index = Some(1);
        s.update_presentation(true, Presentation::toggle_wrap);
        s.update_presentation(true, |v, p| v.zoom_by(p, 2));
        s.groups.split_focused = true;
        std::mem::swap(&mut s.active_file_index, &mut s.split_file_index);
        assert_eq!(s.presentation(true).size(&s.preferences), 16);
        assert_eq!(s.presentation(true).wrap, Some(false));
        assert_eq!(s.presentation(false).size(&s.preferences), 14);
        assert_eq!(s.presentation(false).wrap, None);
        assert_eq!(s.preferences.font_size, 14);
        assert!(s.preferences.wrap);
        assert!(!s.files[1].dirty);

        s.split_file_index = Some(1);
        s.update_presentation(true, |v, _| v.zoom = 0);
        assert_eq!(s.presentation(false).size(&s.preferences), 14);
        assert_eq!(s.presentation(false).wrap, Some(false));
        s.update_presentation(true, Presentation::toggle_wrap);
        assert!(s.groups.presentation.is_empty());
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
