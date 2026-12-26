use super::DEVECO_THEME_JSON;
use nsh_base::{editor::EditorClasses, theme_overrides};
use nsh_core::{element::Tokens, prelude::*};
use open_deveco_core::{
    ColorScheme, ThemeDocument, ThemeMode, ThemeSettings,
    plugin::{Theme, ThemeAppearance},
};
use std::{collections::BTreeMap, sync::LazyLock};

static BASE: LazyLock<Tokens> =
    LazyLock::new(|| theme_overrides(DEVECO_THEME_JSON).expect("built-in theme"));
static HIGH: LazyLock<BTreeMap<String, Hsla>> = LazyLock::new(|| {
    let colors: BTreeMap<String, String> =
        serde_json::from_str(include_str!("contrast.json")).expect("contrast palette");
    colors
        .into_iter()
        .map(|(k, v)| (k, Hsla::parse_hex(&v).expect("contrast color")))
        .collect()
});

// NSH applies set_tokens after the first render. A workspace restored at
// startup can request editor and terminal roles before the action runs.
static INITIAL: LazyLock<Tokens> = LazyLock::new(|| compose(&ThemeSettings::default(), None, None));

pub(crate) fn role(key: &str) -> AdaptiveColor {
    nsh_core::element::try_os()
        .and_then(|_| tokens().color(key))
        .or_else(|| INITIAL.color(key))
        .expect("built-in color role")
}

fn scheme(scheme: ColorScheme, key: &str, inherited: AdaptiveColor) -> AdaptiveColor {
    let fixed = match scheme {
        ColorScheme::Inherit => return inherited,
        ColorScheme::Dark => BASE.color(key).unwrap().dark,
        ColorScheme::Light => BASE.color(key).unwrap().light,
        ColorScheme::HighContrast => HIGH[key],
    };
    AdaptiveColor::new(fixed, fixed)
}

fn overlay(out: &mut Tokens, colors: &BTreeMap<String, String>, dark: bool) {
    for (key, value) in colors {
        if let Some(mut pair) = out.color(key)
            && let Ok(tint) = Hsla::parse_hex(value)
        {
            let resolved = if tint.a < 1.0 && !matches!(key.as_str(), "overlay" | "modal-overlay") {
                let base = if dark { pair.dark } else { pair.light };
                base.blend(tint)
            } else {
                tint
            };
            if dark {
                pair.dark = resolved
            } else {
                pair.light = resolved
            }
            out.set_color(key, pair);
        }
    }
}

fn appearance_targets(appearance: Option<ThemeAppearance>) -> (bool, bool) {
    match appearance {
        Some(ThemeAppearance::Light) => (true, false),
        Some(ThemeAppearance::Dark) => (false, true),
        None => (true, true),
    }
}

pub(super) fn high_contrast(prefs: &ThemeSettings, dark: bool) -> bool {
    prefs.mode == ThemeMode::HighContrast
        || (dark && prefs.mode == ThemeMode::System && prefs.contrast_at_night)
}

pub(super) fn compose(
    prefs: &ThemeSettings,
    custom: Option<&ThemeDocument>,
    plugin: Option<&Theme>,
) -> Tokens {
    let mut out = BASE.clone();
    let mut syntax = None;
    if let Some(theme) = plugin {
        let (apply_light, apply_dark) = appearance_targets(theme.appearance);
        if apply_dark {
            overlay(&mut out, &theme.colors, true);
        }
        if apply_light {
            overlay(&mut out, &theme.colors, false);
        }
        crate::highlighter::apply_plugin_syntax(&mut out, theme);
    } else if let Some(doc) = custom {
        overlay(&mut out, &doc.colors.light, false);
        overlay(&mut out, &doc.colors.dark, true);
        syntax = Some(&doc.syntax);
    }
    if let Some(syntax) = syntax {
        crate::highlighter::apply_scheme(&mut out, syntax);
    }
    // Protect the workbench and inherited syntax *after* importing colors.
    // A scheduled switch must preserve the user's daytime theme.
    let protect_light = high_contrast(prefs, false);
    let protect_dark = high_contrast(prefs, true);
    if protect_dark {
        for (key, &ink) in HIGH.iter() {
            let light = if protect_light {
                ink
            } else {
                out.color(key).unwrap().light
            };
            out.set_color(key, AdaptiveColor::new(light, ink));
        }
    }
    for (key, _) in BASE.colors().filter(|(k, _)| k.starts_with("syntax-")) {
        out.set_color(key, scheme(prefs.editor, key, out.color(key).unwrap()));
    }
    // A custom scheme may specify document and terminal surfaces separately.
    // Fixed user choices take precedence over the imported role overrides.
    let surface = |component: &str, key: &str, scheme_id: ColorScheme, inherited: AdaptiveColor| {
        let name = format!("{component}-{key}");
        let mut pair = scheme(scheme_id, key, inherited);
        if scheme_id == ColorScheme::Inherit {
            if let Some(theme) = plugin {
                let (apply_light, apply_dark) = appearance_targets(theme.appearance);
                if let Some(ink) = theme
                    .colors
                    .get(&name)
                    .and_then(|s| Hsla::parse_hex(s).ok())
                {
                    if apply_light && !protect_light {
                        pair.light = if ink.a < 1.0 {
                            pair.light.blend(ink)
                        } else {
                            ink
                        };
                    }
                    if apply_dark && !protect_dark {
                        pair.dark = if ink.a < 1.0 {
                            pair.dark.blend(ink)
                        } else {
                            ink
                        };
                    }
                }
            } else if let Some(doc) = custom {
                if !protect_light
                    && let Some(ink) = doc
                        .colors
                        .light
                        .get(&name)
                        .and_then(|s| Hsla::parse_hex(s).ok())
                {
                    pair.light = ink;
                }
                if !protect_dark
                    && let Some(ink) = doc
                        .colors
                        .dark
                        .get(&name)
                        .and_then(|s| Hsla::parse_hex(s).ok())
                {
                    pair.dark = ink;
                }
            }
        }
        (name, pair)
    };
    for key in open_deveco_core::THEME_SURFACE_ROLES {
        let (name, editor) = surface("editor", key, prefs.editor, out.color(key).unwrap());
        out.set_color(&name, editor);
        let (name, terminal) = surface("terminal", key, prefs.terminal, editor);
        out.set_color(&name, terminal);
    }
    for i in 0..16 {
        let key = format!("ansi-{i}");
        let editor = scheme(prefs.editor, &key, out.color(&key).unwrap());
        out.set_color(&key, scheme(prefs.terminal, &key, editor));
    }
    if prefs.terminal == ColorScheme::Inherit && prefs.editor == ColorScheme::Inherit {
        if let Some(theme) = plugin {
            let (apply_light, apply_dark) = appearance_targets(theme.appearance);
            for (i, value) in theme.ansi.iter().take(16).enumerate() {
                if !value.is_empty()
                    && let Ok(ink) = Hsla::parse_hex(value)
                {
                    let key = format!("ansi-{i}");
                    let mut pair = out
                        .color(&key)
                        .unwrap_or_else(|| AdaptiveColor::new(ink, ink));
                    if apply_light && !protect_light {
                        pair.light = ink;
                    }
                    if apply_dark && !protect_dark {
                        pair.dark = ink;
                    }
                    out.set_color(&key, pair);
                }
            }
        } else if !protect_light && let Some(doc) = custom {
            for (i, value) in doc.ansi.iter().enumerate() {
                if let Ok(ink) = Hsla::parse_hex(value) {
                    let key = format!("ansi-{i}");
                    // Retain the complete daytime palette. The active terminal
                    // uses only the contrast palette's 16 colors at night.
                    let dark = if protect_dark {
                        HIGH.get(&key).copied().unwrap_or(ink)
                    } else {
                        ink
                    };
                    out.set_color(&key, AdaptiveColor::new(ink, dark));
                }
            }
        }
    }
    out
}

pub(super) fn export(name: String) -> ThemeDocument {
    export_tokens(&tokens(), name)
}
fn export_tokens(tokens: &Tokens, name: String) -> ThemeDocument {
    let mut doc = ThemeDocument {
        name,
        ..Default::default()
    };
    for (key, pair) in tokens.colors() {
        if BASE.color(key).is_some() || key.starts_with("editor-") || key.starts_with("terminal-") {
            doc.colors.light.insert(key.into(), pair.light.to_hex());
            doc.colors.dark.insert(key.into(), pair.dark.to_hex());
        }
    }
    if tokens.color("ansi-16").is_some() {
        doc.ansi = ansi(tokens)
    }
    doc
}

fn ansi(tokens: &Tokens) -> Vec<String> {
    (0..256)
        .map_while(|i| {
            tokens
                .color(&format!("ansi-{i}"))
                .map(|v| color(v).to_hex())
        })
        .collect()
}

#[cfg(feature = "terminal")]
pub(crate) fn terminal() -> SharedString {
    let hex = |key: &str| color(role(key)).to_hex();
    let mut colors = ansi(&tokens());
    if super::preferences::terminal_contrast() {
        colors.truncate(16);
    }
    serde_json::json!({
        "palette":colors,
        "background":hex("terminal-background"),
        "foreground":hex("terminal-foreground"),
        "cursor":hex("terminal-ring"),
        "selectionBackground":hex("terminal-sidebar-primary"),
        "selectionForeground":hex("terminal-sidebar-primary-foreground")
    })
    .to_string()
    .into()
}

pub(crate) fn editor_classes() -> EditorClasses {
    let mut classes = EditorClasses::default();
    classes.line = Some("text-editor-foreground".into());
    classes.gutter = Some("bg-editor-background".into());
    classes.line_number = Some("text-editor-muted-foreground".into());
    classes.active_line_number = Some("text-editor-foreground".into());
    classes.fold_marker = Some("text-editor-muted-foreground".into());
    classes.caret = Some("bg-editor-foreground".into());
    classes.selection = Some("bg-editor-sidebar-primary".into());
    classes.active_line = Some("bg-editor-muted".into());
    classes
}

#[cfg(test)]
mod contrast;

#[cfg(test)]
mod tests {
    use super::*;
    use nsh_testing::Headless;
    #[test]
    fn startup_has_editor_and_console_colors_before_nsh_applies_the_theme() {
        for component in ["editor", "terminal"] {
            for role_name in ["background", "foreground", "sidebar-primary", "ring"] {
                assert_eq!(
                    role(&format!("{component}-{role_name}")),
                    BASE.color(role_name).unwrap()
                );
            }
        }
    }

    #[test]
    fn palettes_have_the_same_keys_and_readable_semantic_roles() {
        assert_eq!(BASE.colors().count(), HIGH.len());
        for (name, _) in BASE.colors() {
            assert!(HIGH.contains_key(name), "{name}");
        }
        for (name, pair) in BASE.colors().filter(|(name, _)| {
            name.starts_with("syntax-")
                || name.starts_with("diff-")
                || name.starts_with("hilog-")
                || matches!(*name, "warning" | "success" | "error")
        }) {
            let bg = BASE.color("background").unwrap();
            assert!(
                pair.light.contrast_ratio(bg.light) >= 4.5,
                "{name} in light mode"
            );
            assert!(
                pair.dark.contrast_ratio(bg.dark) >= 4.5,
                "{name} in dark mode"
            );
            assert!(
                HIGH[name].contrast_ratio(HIGH["background"]) >= 7.,
                "{name} in high contrast"
            );
        }
    }
    #[test]
    fn explicit_editor_and_terminal_choices_do_not_recolor_the_workbench() {
        let custom = ThemeDocument {
            ansi: vec!["#135579".into(); 256],
            ..Default::default()
        };
        let base = compose(&Default::default(), Some(&custom), None);
        assert_eq!(base.color("ansi-255").unwrap().dark.to_hex(), "#135579");
        let prefs = ThemeSettings {
            mode: ThemeMode::System,
            contrast_at_night: true,
            editor: ColorScheme::Dark,
            terminal: ColorScheme::Light,
            ..Default::default()
        };
        let result = compose(&prefs, Some(&custom), None);
        assert_eq!(result.color("background").unwrap().dark, HIGH["background"]);
        assert_eq!(
            result.color("editor-background").unwrap().light,
            BASE.color("background").unwrap().dark
        );
        assert_eq!(
            result.color("syntax-keyword").unwrap().light,
            BASE.color("syntax-keyword").unwrap().dark
        );
        assert_eq!(
            result.color("terminal-background").unwrap().dark,
            BASE.color("background").unwrap().light
        );
        assert_eq!(
            result.color("ansi-0").unwrap().dark,
            BASE.color("ansi-0").unwrap().light
        );
        assert_eq!(result.color("ansi-255"), None);
    }
    #[test]
    fn custom_themes_with_unknown_roles_or_partial_ansi_overrides_keep_base_colors() {
        let mut mixed = ThemeDocument::default();
        mixed
            .colors
            .light
            .insert("backgroud".into(), "#112233".into());
        mixed
            .colors
            .light
            .insert("background".into(), "#AABBCC".into());
        mixed
            .colors
            .dark
            .insert("background".into(), "#133A55".into());
        let palette = compose(&Default::default(), Some(&mixed), None);
        assert_eq!(
            palette.color("background").unwrap().light.to_hex(),
            "#AABBCC"
        );
        assert_eq!(
            palette.color("background").unwrap().dark.to_hex(),
            "#133A55"
        );
        assert_eq!(palette.color("foreground"), BASE.color("foreground"));
        assert!(palette.color("backgroud").is_none());

        let mut unknown = ThemeDocument::default();
        unknown
            .colors
            .light
            .insert("backgroud".into(), "#112233".into());
        let fallback = compose(&Default::default(), Some(&unknown), None);
        assert_eq!(fallback.color("background"), BASE.color("background"));
        assert!(fallback.color("backgroud").is_none());

        let mut dark_only = ThemeDocument::default();
        dark_only
            .colors
            .dark
            .insert("background".into(), "#133A55".into());
        let night = compose(&Default::default(), Some(&dark_only), None);
        assert_eq!(night.color("background").unwrap().dark.to_hex(), "#133A55");
        assert_eq!(
            night.color("background").unwrap().light,
            BASE.color("background").unwrap().light
        );

        let ansi_only = ThemeDocument {
            ansi: vec!["#135579".into(); 16],
            ..Default::default()
        };
        let terminal = compose(&Default::default(), Some(&ansi_only), None);
        assert_eq!(terminal.color("ansi-15").unwrap().light.to_hex(), "#135579");
        assert_eq!(terminal.color("background"), BASE.color("background"));
    }

    #[test]
    fn custom_scheme_maps_scopes_and_round_trips_surface_overrides() {
        let mut doc = ThemeDocument::default();
        doc.syntax.insert("decorator".into(), "#9944CC".into());
        doc.syntax.insert("keyword".into(), "#3366AA".into());
        doc.syntax.insert("type".into(), "#803801".into());
        doc.colors
            .light
            .insert("editor-background".into(), "#DDEEFF".into());
        let prefs = ThemeSettings {
            terminal: ColorScheme::Dark,
            ..Default::default()
        };
        doc.syntax
            .insert("function.method".into(), "#AAFF77".into());
        let palette = compose(&prefs, Some(&doc), None);
        assert_eq!(palette.color("syntax-title"), BASE.color("syntax-title"));
        for (role, value) in [
            ("syntax-attribute", "#9944CC"),
            ("syntax-keyword", "#3366AA"),
            ("syntax-type", "#803801"),
            ("editor-background", "#DDEEFF"),
            ("terminal-background", "#1E1F22"),
        ] {
            assert_eq!(palette.color(role).unwrap().light.to_hex(), value);
        }
        let restored = compose(
            &Default::default(),
            Some(&export_tokens(&palette, "Saved".into())),
            None,
        );
        for (name, pair) in palette.colors() {
            let loaded = restored.color(name).unwrap();
            assert_eq!(pair.light.to_hex(), loaded.light.to_hex(), "{name}");
            assert_eq!(pair.dark.to_hex(), loaded.dark.to_hex(), "{name}");
        }
    }

    #[component]
    fn Harness() -> impl IntoElement {
        crate::i18n::init_i18n(crate::LanguageOption::En);
        crate::plugins::initialize();
        crate::store::open_preferences();
        view()
            .flex_col()
            .w_full()
            .child(super::super::selector(true))
            .child(text(|| {
                format!(
                    "Surface {} · Editor {}",
                    color(role("background")).to_hex(),
                    color(role("editor-background")).to_hex()
                )
            }))
            .child(
                nsh_base::button()
                    .on_press(crate::store::close_settings_modal)
                    .child(text("Cancel")),
            )
    }
    #[test]
    fn sync_follows_os_and_cancel_restores_previewed_theme() -> Result<(), String> {
        let mut cfg = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<Harness>());
        cfg.viewport = nsh_engine::Size::new(px(820.), px(480.));
        cfg.environment.color_scheme = nsh_core::platform::ColorScheme::Light;
        let mut ui = Headless::start(cfg).unwrap();
        ui.wait_for("Surface #FFFFFF · Editor #FFFFFF")?;
        ui.set_environment("night", |env| {
            env.color_scheme = nsh_core::platform::ColorScheme::Dark
        })?;
        ui.wait_for("Surface #1E1F22 · Editor #1E1F22")?;
        ui.press("id:appearance.theme")?;
        ui.press("High Contrast")?;
        ui.wait_for("Surface #000000 · Editor #000000")?;
        ui.wait_for_gone("Dark", std::time::Duration::from_secs(1))?;
        ui.press("id:appearance.scheme")?;
        ui.press("Light")?;
        ui.wait_for("Surface #000000 · Editor #FFFFFF")?;
        ui.wait_for_gone("Dark", std::time::Duration::from_secs(1))?;
        ui.press("Cancel")?;
        ui.wait_for("Surface #1E1F22 · Editor #1E1F22")?;
        Ok(())
    }

    #[test]
    fn zed_light_and_dark_themes_layer_onto_separate_bases_and_map_ansi_surfaces() {
        let mut latte = Theme {
            id: "catppuccin.latte".into(),
            name: "Catppuccin Latte".into(),
            appearance: Some(ThemeAppearance::Light),
            ansi: vec![
                "#5c5f77".into(),
                "#d20f39".into(),
                "#40a02b".into(),
                String::new(),
            ],
            ..Default::default()
        };
        latte.colors.insert("background".into(), "#eff1f5".into());
        latte
            .colors
            .insert("editor-background".into(), "#ffffff".into());
        latte
            .colors
            .insert("terminal-background".into(), "#e6e9ef".into());
        latte.syntax.insert("keyword".into(), "#8839ef".into());

        let light_palette = compose(&ThemeSettings::default(), None, Some(&latte));
        assert_eq!(
            light_palette.color("background").unwrap().light.to_hex(),
            "#EFF1F5"
        );
        assert_eq!(
            light_palette.color("background").unwrap().dark,
            BASE.color("background").unwrap().dark
        );
        assert_eq!(
            light_palette
                .color("editor-background")
                .unwrap()
                .light
                .to_hex(),
            "#FFFFFF"
        );
        assert_eq!(
            light_palette
                .color("terminal-background")
                .unwrap()
                .light
                .to_hex(),
            "#E6E9EF"
        );
        assert_eq!(
            light_palette.color("ansi-1").unwrap().light.to_hex(),
            "#D20F39"
        );
        assert_eq!(
            light_palette.color("ansi-1").unwrap().dark,
            BASE.color("ansi-1").unwrap().dark
        );
        assert_eq!(
            light_palette
                .color("syntax-keyword")
                .unwrap()
                .light
                .to_hex(),
            "#8839EF"
        );
        assert_eq!(
            light_palette.color("syntax-keyword").unwrap().dark,
            BASE.color("syntax-keyword").unwrap().dark
        );

        let mut mocha = Theme {
            id: "catppuccin.mocha".into(),
            name: "Catppuccin Mocha".into(),
            appearance: Some(ThemeAppearance::Dark),
            ansi: vec!["#45475a".into(), "#f38ba8".into()],
            ..Default::default()
        };
        mocha.colors.insert("background".into(), "#1e1e2e".into());
        mocha
            .colors
            .insert("editor-background".into(), "#181825".into());
        mocha.syntax.insert("keyword".into(), "#cba6f7".into());

        let dark_palette = compose(&ThemeSettings::default(), None, Some(&mocha));
        assert_eq!(
            dark_palette.color("background").unwrap().dark.to_hex(),
            "#1E1E2E"
        );
        assert_eq!(
            dark_palette.color("background").unwrap().light,
            BASE.color("background").unwrap().light
        );
        assert_eq!(
            dark_palette
                .color("editor-background")
                .unwrap()
                .dark
                .to_hex(),
            "#181825"
        );
        assert_eq!(
            dark_palette.color("ansi-1").unwrap().dark.to_hex(),
            "#F38BA8"
        );
        assert_eq!(
            dark_palette.color("syntax-keyword").unwrap().dark.to_hex(),
            "#CBA6F7"
        );
    }

    #[test]
    fn zed_theme_family_switching_updates_light_and_dark_color_schemes_in_headless_ui()
    -> Result<(), String> {
        use crate::services::{app_services, set_app_services};
        use open_deveco_core::{
            AppServices,
            plugin::{Catalog, PluginService},
        };
        use std::sync::{Arc, Mutex};

        struct ZedPlugins(Mutex<Catalog>);
        impl PluginService for ZedPlugins {
            fn catalog(&self) -> Arc<Catalog> {
                Arc::new(self.0.lock().unwrap().clone())
            }
            fn set_theme(&self, theme: Option<&str>) -> Result<(), String> {
                let mut catalog = self.0.lock().unwrap();
                catalog.active_theme = theme.map(str::to_owned);
                catalog.generation += 1;
                Ok(())
            }
        }
        struct Restore(AppServices);
        impl Drop for Restore {
            fn drop(&mut self) {
                set_app_services(self.0.clone());
            }
        }

        let mut latte = Theme {
            id: "zed.latte".into(),
            name: "Latte".into(),
            appearance: Some(ThemeAppearance::Light),
            ..Default::default()
        };
        latte.colors.insert("background".into(), "#eff1f5".into());
        latte
            .colors
            .insert("editor-background".into(), "#f8f9fc".into());

        let mut mocha = Theme {
            id: "zed.mocha".into(),
            name: "Mocha".into(),
            appearance: Some(ThemeAppearance::Dark),
            ..Default::default()
        };
        mocha.colors.insert("background".into(), "#1e1e2e".into());
        mocha
            .colors
            .insert("editor-background".into(), "#11111b".into());

        let old = app_services();
        let _restore = Restore(old.clone());
        let plugins = Arc::new(ZedPlugins(Mutex::new(Catalog {
            generation: 1,
            themes: vec![latte, mocha],
            ..Default::default()
        })));
        set_app_services(AppServices { plugins, ..old });

        let mut cfg = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<Harness>());
        cfg.viewport = nsh_engine::Size::new(px(820.), px(480.));
        // Start in Dark OS mode, then pick Light Zed theme ("Latte") -> must render Light palette!
        cfg.environment.color_scheme = nsh_core::platform::ColorScheme::Dark;
        let mut ui = Headless::start(cfg).unwrap();
        ui.wait_for("Surface #1E1F22 · Editor #1E1F22")?;
        ui.press("id:appearance.theme")?;
        ui.press("Latte")?;
        ui.wait_for("Surface #EFF1F5 · Editor #F8F9FC")?;
        ui.press("id:appearance.theme")?;
        ui.press("Mocha")?;
        ui.wait_for("Surface #1E1E2E · Editor #11111B")?;
        ui.press("Cancel")?;
        ui.wait_for("Surface #1E1F22 · Editor #1E1F22")
    }
}
