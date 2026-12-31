//! Persistent IDE zoom and accessibility apply to the NSH surface shared by
//! all project windows, independently of a document's temporary editor zoom.
use crate::{plugins, store};
use nsh_core::{
    element::{Tokens, engine_context, native, set_font_scale, untracked},
    prelude::*,
};
use open_deveco_core::model::InterfacePreferences;
use std::sync::{Arc, OnceLock};

/// A desktop host that scales the whole surface registers this capability
/// and accepts integer "percent" updates on the named native component.
#[derive(Clone, Default)]
pub struct InterfaceScale(Arc<OnceLock<Vec<String>>>);
impl InterfaceScale {
    /// Cache the native text system's family names on first contact.
    pub fn load_fonts(&self, available: impl FnOnce() -> Vec<String>) {
        self.0.get_or_init(available);
    }

    pub(crate) fn fonts(&self) -> &[String] {
        self.0.get().map_or(&[], Vec::as_slice)
    }

    pub const COMPONENT: &'static str = "open-deveco/interface-scale";
}

pub(crate) const ZOOM_LEVELS: [u16; 8] = [80, 90, 100, 110, 125, 150, 175, 200];
const BASE_FONT_SIZE: u16 = 14;
const MIN_FONT_SIZE: u16 = 8;
const MAX_FONT_SIZE: u16 = 72;

/// The multiplier the interface font-size preference applies to chrome text.
/// Code views divide this out of their own NSH props (see
/// `store::pane_editor_font_size` and `store::code_view_points`) so their
/// typography stays independent of the interface text size.
pub(crate) fn font_scale_for(font_size: u16) -> f32 {
    f32::from(font_size.clamp(MIN_FONT_SIZE, MAX_FONT_SIZE)) / f32::from(BASE_FONT_SIZE)
}

/// The global NSH text multiplier for `prefs`. A desktop host applies the
/// IDE zoom as surface UI scale, while an embedded host folds it into the
/// global text scale. Code views compensate only [`font_scale_for`], so both
/// modes keep zoom scaling the whole surface.
pub(crate) fn global_font_scale(prefs: &InterfacePreferences, surface_scaled: bool) -> f32 {
    let scale = font_scale_for(prefs.font_size);
    if surface_scaled {
        scale
    } else {
        scale * f32::from(prefs.zoom_percent.clamp(80, 200)) / 100.
    }
}

fn next_zoom(value: u16, direction: i8) -> u16 {
    match direction.cmp(&0) {
        std::cmp::Ordering::Equal => 100,
        std::cmp::Ordering::Less => ZOOM_LEVELS
            .into_iter()
            .rev()
            .find(|v| *v < value)
            .unwrap_or(80),
        std::cmp::Ordering::Greater => ZOOM_LEVELS.into_iter().find(|v| *v > value).unwrap_or(200),
    }
}

pub(crate) fn zoom() -> u16 {
    store::effective_zoom_percent()
}

pub(crate) fn can_step(direction: i8) -> bool {
    let current = zoom();
    current != next_zoom(current, direction)
}

pub(crate) fn set_zoom(percent: u16) {
    if zoom() == percent {
        return;
    }
    if store::presentation_mode_active() {
        // Presentation zoom is temporary; leaving restores the saved scale.
        store::set_presentation_zoom(percent);
    } else {
        store::quick_preference(|p| p.interface.zoom_percent = percent);
    }
}

pub(crate) fn step(direction: i8) {
    set_zoom(next_zoom(zoom(), direction));
}

pub(crate) fn attach() -> AnyElement {
    let scaled = engine_context::<InterfaceScale>().is_some();
    let current = computed(store::effective_interface);
    effect(move || {
        let prefs = current.get();
        untracked(|| {
            let active = global::<InterfacePreferences>();
            if active.with_untracked(|p| p == &prefs) {
                return;
            }
            let scale = global_font_scale(&prefs, scaled);
            set_font_scale((scale != 1.).then_some(scale));
            let palette_changed = active.with_untracked(|p| {
                p.red_green != prefs.red_green || p.font_family != prefs.font_family
            });
            active.set(prefs);
            if palette_changed {
                super::apply_plugin_theme(&plugins::catalog());
            }
        });
    });
    if scaled {
        native(InterfaceScale::COMPONENT)
            .absolute()
            .size(px(0.))
            .prop("percent", move || {
                serde_json::Value::from(current.get().zoom_percent.clamp(80, 200))
            })
            .into_element()
    } else {
        view().absolute().size(px(0.)).into_element()
    }
}

pub(super) fn apply_palette(palette: &mut Tokens) {
    global::<InterfacePreferences>().with_untracked(|prefs| customize(palette, prefs));
}

fn customize(palette: &mut Tokens, prefs: &InterfacePreferences) {
    if !prefs.font_family.is_empty() {
        palette.set_font("font-sans", prefs.font_family.as_str());
    }
    if prefs.red_green {
        // Blue and vermilion remain distinguishable for red-green deficiencies.
        // Reuse the composed colors so an automatic night switch preserves
        // both the daytime palette and the high-contrast overrides.
        let mut change = |roles: &[&str], key: &str| {
            let tint = palette.color(key).expect("accessibility palette");
            for key in roles {
                palette.set_color(key, tint);
            }
        };
        change(
            &["success", "icon-success", "diff-added"],
            "accessible-success",
        );
        change(
            &[
                "error",
                "destructive",
                "hilog-error",
                "hilog-fatal",
                "diff-removed",
            ],
            "accessible-error",
        );
    }
}

fn scaled_floor(base: f32) -> f32 {
    let scale = font_scale_for(store::effective_interface().font_size);
    if scale <= 1.0 {
        base
    } else {
        ((base + 2.0) * scale).ceil()
    }
}

/// Whether workspace chrome uses DevEco Compact Mode density.
pub(crate) fn compact_mode() -> bool {
    store::compact_mode()
}

/// Main window toolbar height in workspace coordinates.
pub(crate) fn toolbar_height(visible: bool) -> f32 {
    if visible {
        if compact_mode() { 34.0 } else { 40.0 }
    } else {
        34.0
    }
}

/// Horizontal gap between items inside the main toolbar.
pub(crate) fn toolbar_gap() -> f32 {
    if compact_mode() { 2.0 } else { 4.0 }
}

/// Horizontal gap between primary toolbar clusters.
pub(crate) fn toolbar_group_gap() -> f32 {
    if compact_mode() { 4.0 } else { 8.0 }
}

/// Spacer width separating toolbar build/run clusters.
pub(crate) fn toolbar_divider_gap() -> f32 {
    if compact_mode() { 8.0 } else { 12.0 }
}

/// Outer width of left and right tool-window icon rails.
pub(crate) fn stripe_rail_width() -> f32 {
    if compact_mode() { 32.0 } else { 40.0 }
}

/// Outer height of each tool-window stripe icon cell.
pub(crate) fn stripe_row_height() -> f32 {
    if compact_mode() { 32.0 } else { 40.0 }
}

pub(crate) fn stripe_button_width() -> f32 {
    if compact_mode() { 26.0 } else { 30.0 }
}

pub(crate) fn stripe_button_height() -> f32 {
    if compact_mode() { 30.0 } else { 38.0 }
}

pub(crate) fn stripe_button_min_height() -> f32 {
    if compact_mode() { 24.0 } else { 27.0 }
}

pub(crate) fn stripe_inner_size() -> f32 {
    if compact_mode() { 24.0 } else { 30.0 }
}

pub(crate) fn stripe_inner_radius() -> f32 {
    if compact_mode() { 5.0 } else { 6.0 }
}

pub(crate) fn stripe_icon_size() -> f32 {
    if compact_mode() { 16.0 } else { 19.0 }
}

pub(crate) fn stripe_badge_dot_inset() -> (f32, f32) {
    if compact_mode() {
        (3.0, 3.0)
    } else {
        (5.0, 4.0)
    }
}

pub(crate) fn stripe_badge_pill_inset() -> f32 {
    if compact_mode() { 1.0 } else { 2.0 }
}

pub(crate) fn stripe_more_row_height() -> f32 {
    scaled_floor(if compact_mode() { 20.0 } else { 22.0 })
}

/// Standard editor-tab label size at the default interface text scale.
pub(crate) const EDITOR_TAB_LABEL_SIZE: f32 = 13.5;
/// Label size used when "Use small font for labels" is enabled.
pub(crate) const EDITOR_TAB_SMALL_LABEL_SIZE: f32 = 12.0;

/// Whether the editor tab bar uses the compact small-font metrics. Reads the
/// committed preference so callers stay reactive.
pub(crate) fn editor_tab_small_font() -> bool {
    store::editor_pref(|prefs| prefs.editor_options.editor_tabs.small_font)
}

/// Editor-tab label text size. NSH applies the interface text multiplier on
/// top, so the label follows interface scaling independently of editor text.
pub(crate) fn editor_tab_label_size() -> f32 {
    if editor_tab_small_font() {
        EDITOR_TAB_SMALL_LABEL_SIZE
    } else {
        EDITOR_TAB_LABEL_SIZE
    }
}

/// Label size for diff, compare and resource tabs sharing the editor tab bar.
pub(crate) fn editor_tab_overlay_label_size() -> f32 {
    if editor_tab_small_font() { 11.5 } else { 13.0 }
}

/// File and type icon size aligned with the current tab label size.
pub(crate) fn editor_tab_icon_size() -> f32 {
    if editor_tab_small_font() { 13.0 } else { 15.0 }
}

pub(crate) fn editor_tab_pin_size() -> f32 {
    if editor_tab_small_font() { 10.0 } else { 11.0 }
}

/// Dirty indicator diameter kept centered inside the close-button slot.
pub(crate) fn editor_tab_dirty_size() -> f32 {
    if editor_tab_small_font() { 6.0 } else { 7.0 }
}

/// Close-button hit slot and its glyph, sized with the tab row.
pub(crate) fn editor_tab_close_size() -> f32 {
    if editor_tab_small_font() { 16.0 } else { 18.0 }
}

pub(crate) fn editor_tab_close_icon_size() -> f32 {
    if editor_tab_small_font() { 11.0 } else { 12.0 }
}

/// Horizontal chrome reserved beside a squeezed or wrapped tab title.
pub(crate) fn editor_tab_title_overhead() -> f32 {
    if editor_tab_small_font() { 76.0 } else { 82.0 }
}

/// Editor tab strip height. The small-font preference reduces the row floor;
/// larger interface text still grows the row so labels never overflow.
pub(crate) fn editor_tab_bar_height() -> f32 {
    let small = editor_tab_small_font();
    let base = scaled_floor(match (compact_mode(), small) {
        (true, true) => 28.0,
        (true, false) => 32.0,
        (false, true) => 34.0,
        (false, false) => 40.0,
    });
    let scale = font_scale().max(1.0);
    if scale > 1.0 {
        base.max(editor_tab_label_size() * scale * 1.2 + 12.0)
    } else {
        base
    }
}

/// Individual editor tab height fitting cleanly above the 1px strip border.
pub(crate) fn editor_tab_height() -> f32 {
    editor_tab_bar_height() - 1.0
}

pub(crate) fn editor_tab_padding_left() -> f32 {
    if compact_mode() { 6.0 } else { 10.0 }
}

pub(crate) fn editor_tab_padding_right() -> f32 {
    if compact_mode() { 4.0 } else { 6.0 }
}

pub(crate) fn editor_tab_gap() -> f32 {
    if compact_mode() { 4.0 } else { 6.0 }
}

/// Docked tool-window header height.
pub(crate) fn dock_header_height() -> f32 {
    scaled_floor(if compact_mode() { 32.0 } else { 40.0 })
}

/// Docked header tab height fitting cleanly above a 1px header bottom border.
pub(crate) fn dock_tab_height() -> f32 {
    dock_header_height() - 1.0
}

/// Project explorer view switcher bar height inside the left panel header.
pub(crate) fn explorer_view_button_height() -> f32 {
    scaled_floor(if compact_mode() { 24.0 } else { 28.0 })
}

/// Project tree row height (scales above compact floor if UI font > 14pt).
pub(crate) fn tree_row_height() -> f32 {
    scaled_floor(if compact_mode() { 18.0 } else { 20.0 })
}

/// Workspace status bar height and item heights.
pub(crate) fn status_bar_height() -> f32 {
    scaled_floor(if compact_mode() { 26.0 } else { 32.0 })
}

pub(crate) fn status_item_height() -> f32 {
    scaled_floor(if compact_mode() { 20.0 } else { 24.0 })
}

pub(crate) fn status_indicator_height() -> f32 {
    scaled_floor(if compact_mode() { 19.0 } else { 22.0 })
}

pub(crate) fn status_bar_padding_x(narrow: bool) -> f32 {
    if narrow {
        4.0
    } else if compact_mode() {
        6.0
    } else {
        10.0
    }
}

/// Editor breadcrumbs bar and segment heights.
pub(crate) fn breadcrumbs_height() -> f32 {
    scaled_floor(if compact_mode() { 22.0 } else { 27.0 })
}

pub(crate) fn breadcrumb_segment_height() -> f32 {
    scaled_floor(if compact_mode() { 19.0 } else { 23.0 })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn red_green_assistance_preserves_high_contrast_with_plugins() {
        use open_deveco_core::{ThemeMode, ThemeSettings, plugin::Theme};
        let mut plugin = Theme::default();
        for role in ["accessible-success", "accessible-error"] {
            plugin.colors.insert(role.into(), "#080808".into());
        }
        for mode in [ThemeMode::HighContrast, ThemeMode::System] {
            let prefs = ThemeSettings {
                mode,
                contrast_at_night: true,
                ..Default::default()
            };
            let mut palette = super::super::palette::compose(&prefs, None, Some(&plugin));
            customize(
                &mut palette,
                &InterfacePreferences {
                    red_green: true,
                    ..Default::default()
                },
            );
            let color = |role| palette.color(role).unwrap();
            for role in [
                "success",
                "icon-success",
                "destructive",
                "diff-removed",
                "hilog-error",
            ] {
                let tint = color(role);
                for surface in ["background", "sidebar-primary", "accent", "popover"] {
                    assert!(
                        tint.dark.contrast_ratio(color(surface).dark) >= 7.,
                        "{role}"
                    );
                    if mode == ThemeMode::HighContrast {
                        assert_eq!(tint.light, tint.dark);
                    }
                }
            }
            let action = color("destructive").dark;
            assert!(action.contrast_ratio(color("destructive-foreground").dark) >= 7.);
        }
    }

    #[test]
    fn interface_font_scale_stays_apart_from_surface_zoom() {
        let mut prefs = InterfacePreferences::default();
        assert_eq!(font_scale_for(prefs.font_size), 1.);
        assert_eq!(global_font_scale(&prefs, true), 1.);
        assert_eq!(global_font_scale(&prefs, false), 1.);

        prefs.font_size = 28;
        assert_eq!(font_scale_for(28), 2.);
        // A desktop host keeps zoom on the surface scale; the global text
        // multiplier carries only the interface font size.
        prefs.zoom_percent = 150;
        assert_eq!(global_font_scale(&prefs, true), 2.);
        // An embedded host without surface UI scale folds zoom into the text
        // multiplier. Code views divide only `font_scale_for`, so their text
        // still grows with zoom but not with the interface font size.
        assert_eq!(global_font_scale(&prefs, false), 3.);

        // Default interface size still hands NSH `None` (system text scale).
        let default = InterfacePreferences::default();
        assert_eq!(global_font_scale(&default, true), 1.);
        assert_eq!(global_font_scale(&default, false), 1.);
        assert_eq!(font_scale_for(0), 8. / 14.);
        assert_eq!(font_scale_for(u16::MAX), 72. / 14.);
    }

    #[test]
    fn zoom_steps_are_bounded_and_reset_from_nonstandard_scales() {
        assert_eq!(next_zoom(80, -1), 80);
        assert_eq!(next_zoom(200, 1), 200);
        assert_eq!(next_zoom(120, 1), 125);
        assert_eq!(next_zoom(120, -1), 110);
        assert_eq!(next_zoom(200, 0), 100);
        for pair in ZOOM_LEVELS.windows(2) {
            assert_eq!(next_zoom(pair[0], 1), pair[1]);
            assert_eq!(next_zoom(pair[1], -1), pair[0]);
        }
    }

    #[test]
    fn accessibility_changes_the_ui_typeface_and_semantic_diffs_only_when_enabled() {
        let base = super::super::palette::compose(&Default::default(), None, None);
        let mut custom = base.clone();
        customize(
            &mut custom,
            &InterfacePreferences {
                font_family: "Arial".into(),
                red_green: true,
                ..Default::default()
            },
        );
        assert_eq!(custom.font("font-sans").unwrap().as_ref(), "Arial");
        assert_eq!(custom.font("font-mono"), base.font("font-mono"));
        for key in ["success", "diff-added", "diff-removed", "hilog-error"] {
            assert_ne!(custom.color(key), base.color(key));
        }
        let mut reset = base.clone();
        customize(&mut reset, &Default::default());
        assert_eq!(reset.color("success"), base.color("success"));
        assert_eq!(reset.font("font-sans"), base.font("font-sans"));
    }
}
