use super::*;
use crate::theme::{GIT_LANES, MODAL_OPACITY, PROJECT_BADGE_ROLES, action_fill};

#[test]
fn controls_links_previews_and_git_lanes_survive_all_background_states() {
    for mode in [ThemeMode::Light, ThemeMode::Dark, ThemeMode::HighContrast] {
        let prefs = ThemeSettings {
            mode,
            ..Default::default()
        };
        let palette = compose(&prefs, None, None);
        let ink = |key: &str| {
            let pair = palette.color(key).unwrap();
            if mode == ThemeMode::Light {
                pair.light
            } else {
                pair.dark
            }
        };
        let text = if mode == ThemeMode::HighContrast {
            7.
        } else {
            4.5
        };
        let outline = if mode == ThemeMode::HighContrast {
            7.
        } else {
            3.
        };
        let check = |fg: &str, bg: &str, minimum: f32| {
            let ratio = ink(fg).contrast_ratio(ink(bg));
            assert!(ratio >= minimum, "{mode:?}: {fg} on {bg} was {ratio}");
        };
        for (label, fill) in [
            ("primary-foreground", "primary"),
            ("destructive-foreground", "destructive"),
        ] {
            check(label, fill, text);
            let foreground = palette.color(label).unwrap();
            let background = palette.color(fill).unwrap();
            for amount in [0.08, 0.16] {
                let pressed = action_fill(background, foreground, amount);
                let color = if mode == ThemeMode::Light {
                    pressed.light
                } else {
                    pressed.dark
                };
                assert!(
                    ink(label).contrast_ratio(color) >= text,
                    "{mode:?}: {label} when pressed"
                );
            }
        }
        for bg in ["secondary", "accent", "sidebar-primary"] {
            check("input", bg, outline);
            check("secondary-foreground", bg, text);
            check("button-border", bg, outline);
        }
        for bg in [
            "background",
            "card",
            "muted",
            "sidebar",
            "sidebar-primary",
            "accent",
            "popover",
        ] {
            check("input", bg, outline);
            for fg in ["link-foreground", "ring", "destructive", "muted-foreground"] {
                check(fg, bg, text);
            }
            for lane in GIT_LANES {
                check(lane, bg, outline);
            }
        }
        let mut badge_colors = std::collections::BTreeSet::new();
        for role in PROJECT_BADGE_ROLES {
            check("primary-foreground", role, text);
            let background = ink(role);
            assert!(
                background.readable_text().contrast_ratio(background) >= text,
                "{mode:?}: readable badge ink on {role}"
            );
            assert!(
                badge_colors.insert(background.to_hex()),
                "{mode:?}: {role} duplicates another project badge color"
            );
        }
        check("preview-on-button", "preview-button", text);
        for bg in ["preview-surface", "preview-placeholder"] {
            check("preview-content", bg, text);
            check("preview-muted", bg, text);
        }
        for bg in [
            "preview-surface",
            "preview-placeholder",
            "popover",
            "accent",
        ] {
            check("preview-frame", bg, text);
            check("preview-focus", bg, text);
        }
        check("modal-border", "popover", text);
        let backdrop = ink("background").blend(ink("modal-overlay").opacity(MODAL_OPACITY));
        assert_ne!(backdrop, ink("background"));
        assert!(
            ink("modal-border").contrast_ratio(backdrop) >= outline,
            "{mode:?}: modal outline"
        );
    }
}

#[test]
fn plugin_and_custom_colors_cannot_override_high_contrast_or_inherited_syntax() {
    let sample = "#426095";
    let plugin = Theme {
        colors: HIGH
            .keys()
            .map(|key| (key.clone(), sample.to_owned()))
            .collect(),
        syntax: BTreeMap::from([("keyword".into(), sample.into())]),
        ..Default::default()
    };
    let mut custom = ThemeDocument {
        syntax: plugin.syntax.clone(),
        ansi: vec![sample.into(); 256],
        ..Default::default()
    };
    for slot in [&mut custom.colors.light, &mut custom.colors.dark] {
        slot.clone_from(&plugin.colors);
        slot.insert("editor-background".into(), sample.into());
        slot.insert("terminal-foreground".into(), sample.into());
    }
    let day = Hsla::parse_hex(sample).unwrap();
    for (document, extension) in [(None, Some(&plugin)), (Some(&custom), None)] {
        for mode in [ThemeMode::HighContrast, ThemeMode::System] {
            let prefs = ThemeSettings {
                mode,
                contrast_at_night: true,
                ..Default::default()
            };
            let tokens = compose(&prefs, document, extension);
            let verify = |name: &str, expected: Hsla| {
                let pair = tokens.color(name).unwrap();
                assert_eq!(pair.dark, expected, "{mode:?}: {name} at night");
                assert_eq!(
                    pair.light,
                    if mode == ThemeMode::System {
                        day
                    } else {
                        expected
                    },
                    "{mode:?}: {name} by day"
                );
            };
            for (name, &expected) in HIGH.iter() {
                verify(name, expected);
            }
            verify("editor-background", HIGH["background"]);
            verify("terminal-foreground", HIGH["foreground"]);
            if mode == ThemeMode::System && document.is_some() {
                assert_eq!(tokens.color("ansi-255").unwrap().light, day);
            }
        }
    }
}
