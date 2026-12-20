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

pub(crate) fn step(direction: i8) {
    let previous = store::editor_pref(|p| p.interface.zoom_percent);
    let percent = next_zoom(previous, direction);
    if previous != percent {
        store::quick_preference(|p| p.interface.zoom_percent = percent)
    }
}

pub(crate) fn attach() -> AnyElement {
    for (key, direction) in [("ctrl+alt+=", 1), ("ctrl+alt+-", -1), ("ctrl+alt+0", 0)] {
        crate::bind_main_shortcut(key, move || step(direction));
    }
    let scaled = engine_context::<InterfaceScale>().is_some();
    let current = computed(|| store::editor_pref(|p| p.interface.clone()));
    effect(move || {
        let prefs = current.get();
        untracked(|| {
            let active = global::<InterfacePreferences>();
            if active.with_untracked(|p| p == &prefs) {
                return;
            }
            let mut scale = f32::from(prefs.font_size.clamp(8, 72)) / 14.;
            // Embedded hosts without native zoom still honor text size.
            if !scaled {
                scale *= f32::from(prefs.zoom_percent.clamp(80, 200)) / 100.;
            }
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
        let mut change = |roles: &[&str], light, dark| {
            let tint = AdaptiveColor::new(
                Hsla::parse_hex(light).expect("built-in light color"),
                Hsla::parse_hex(dark).expect("built-in dark color"),
            );
            for key in roles {
                palette.set_color(key, tint);
            }
        };
        change(
            &["success", "icon-success", "diff-added"],
            "#005A9C",
            "#74BFFF",
        );
        change(
            &[
                "error",
                "destructive",
                "hilog-error",
                "hilog-fatal",
                "diff-removed",
            ],
            "#A84300",
            "#FFAB66",
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
