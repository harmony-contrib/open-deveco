//! Adaptive IDE surfaces, editor scheme and Ghostty palette.
mod controls;
pub(crate) mod display;
pub(crate) mod interface;
mod palette;
mod preferences;
pub(crate) use controls::{
    choose_icon_theme, combo, editor_scheme, icon_theme_row, preference, quick_menu_entries,
    selector,
};
#[cfg(test)]
use nsh_base::theme_overrides;
use nsh_core::prelude::*;
#[cfg(feature = "terminal")]
pub(crate) use palette::terminal;
pub(crate) use palette::{editor_classes, role};
pub(crate) use preferences::{
    active_icon_theme, apply_plugin_theme, initialize, persist, preview, restore, saved,
    use_plugin_syntax,
};
pub(crate) const DEVECO_THEME_JSON: &str = open_deveco_core::THEME_BASE_JSON;

/// Choosing a plugin or JSON theme is an explicit switch away from an
/// active high-contrast palette. Keep both sub-schemes and the user's
/// preferred night palette for the next time they enable OS sync.
pub(crate) fn select_external(
    mut prefs: open_deveco_core::ThemeSettings,
    custom: Option<std::path::PathBuf>,
) -> open_deveco_core::ThemeSettings {
    if palette::high_contrast(&prefs, nsh_core::element::dark()) {
        prefs.mode = open_deveco_core::ThemeMode::Dark;
    }
    prefs.custom = custom;
    prefs
}

pub(crate) fn success() -> AdaptiveColor {
    role("success")
}
pub(crate) fn warning() -> AdaptiveColor {
    role("warning")
}
pub(crate) fn link() -> AdaptiveColor {
    role("link-foreground")
}

pub(crate) const GIT_LANES: [&str; 6] = [
    "link-foreground",
    "icon-success",
    "icon-warning",
    "icon-data",
    "destructive",
    "icon-code",
];

/// Background roles for project badges. A project keeps the same role across
/// restarts, reordering, themes and high contrast.
pub(crate) const PROJECT_BADGE_ROLES: [&str; 12] = [
    "project-badge",
    "project-badge-1",
    "project-badge-2",
    "project-badge-3",
    "project-badge-4",
    "project-badge-5",
    "project-badge-6",
    "project-badge-7",
    "project-badge-8",
    "project-badge-9",
    "project-badge-10",
    "project-badge-11",
];

/// Keep the label fully opaque when hovering or pressing a filled button.
pub(crate) fn action_fill(
    background: AdaptiveColor,
    foreground: AdaptiveColor,
    amount: f32,
) -> AdaptiveColor {
    let shade = |bg: Hsla, fg: Hsla| {
        if bg.luminance() > fg.luminance() {
            bg.lighten(amount)
        } else {
            bg.darken(amount)
        }
    };
    AdaptiveColor::new(
        shade(background.light, foreground.light),
        shade(background.dark, foreground.dark),
    )
}

const MODAL_OPACITY: f32 = 0.34;
pub(crate) fn modal_overlay() -> AdaptiveColor {
    role("modal-overlay").opacity(MODAL_OPACITY)
}

#[cfg(test)]
pub fn apply_ide_theme() {
    set_tokens(palette::compose(&Default::default(), None, None));
}

#[cfg(test)]
pub(crate) fn apply_test_theme(mode: open_deveco_core::ThemeMode) {
    let prefs = open_deveco_core::ThemeSettings {
        mode,
        ..Default::default()
    };
    set_tokens(palette::compose(&prefs, None, None));
}

pub(crate) fn active_plugin_theme(
    catalog: &open_deveco_core::plugin::Catalog,
) -> Option<&open_deveco_core::plugin::Theme> {
    let id = catalog.active_theme.as_ref()?;
    catalog.themes.iter().find(|theme| &theme.id == id)
}

pub(crate) fn diff_classes() -> nsh_base::DiffViewClasses {
    let mut c = nsh_base::DiffViewClasses::default();
    c.line_added = Some("bg-diff-added/10".into());
    c.line_deleted = Some("bg-diff-removed/10".into());
    c.word_added = Some("bg-diff-added/25".into());
    c.word_deleted = Some("bg-diff-removed/25".into());
    c.indicator_added = Some("text-diff-added".into());
    c.indicator_deleted = Some("text-diff-removed".into());
    c
}

pub(crate) fn flame(matched: bool, shade: usize) -> Hsla {
    if matched {
        return color(role("chart-hit"));
    }
    let from = color(role("chart-low"));
    let to = color(role("chart-high"));
    let t = shade.min(12) as f32 / 12.;
    Hsla {
        h: from.h + (to.h - from.h) * t,
        s: from.s + (to.s - from.s) * t,
        l: from.l + (to.l - from.l) * t,
        a: 1.,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn icon_roles_stay_visible_on_selected_and_idle_rows() {
        let colors = theme_overrides(DEVECO_THEME_JSON).unwrap();
        for role in [
            "icon-code",
            "icon-data",
            "icon-warning",
            "icon-success",
            "ring",
            "muted-foreground",
        ] {
            let ink = colors.color(role).unwrap();
            for surface in ["background", "sidebar", "sidebar-primary"] {
                let bg = colors.color(surface).unwrap();
                assert!(
                    ink.light.contrast_ratio(bg.light) >= 3.,
                    "light {role} on {surface}"
                );
                assert!(
                    ink.dark.contrast_ratio(bg.dark) >= 3.,
                    "dark {role} on {surface}"
                );
            }
        }
    }

    #[test]
    fn text_and_selection_remain_readable_in_both_color_schemes() {
        let tokens = theme_overrides(DEVECO_THEME_JSON).unwrap();
        for (fg, bg) in [
            ("foreground", "background"),
            ("muted-foreground", "card"),
            ("muted-foreground", "sidebar"),
            ("muted-foreground", "muted"),
            ("primary-foreground", "primary"),
            ("secondary-foreground", "secondary"),
            ("popover-foreground", "popover"),
            ("tooltip-foreground", "tooltip"),
            ("tooltip-muted", "tooltip"),
            ("sidebar-primary-foreground", "sidebar-primary"),
            ("destructive", "card"),
        ] {
            let text = tokens.color(fg).unwrap();
            let surface = tokens.color(bg).unwrap();
            assert!(
                text.light.contrast_ratio(surface.light) >= 4.5,
                "light {fg} on {bg}"
            );
            assert!(
                text.dark.contrast_ratio(surface.dark) >= 4.5,
                "dark {fg} on {bg}"
            );
        }
    }
}
