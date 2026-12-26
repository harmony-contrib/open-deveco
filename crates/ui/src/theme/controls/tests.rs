use super::*;
use crate::{
    controls::secondary_button,
    services::{app_services, set_app_services},
};
use open_deveco_core::{
    AppServices,
    plugin::{Catalog, IconTheme, PluginService, Theme},
};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

struct Plugins(AtomicBool);
impl PluginService for Plugins {
    fn catalog(&self) -> Arc<Catalog> {
        let available = self.0.load(Ordering::Relaxed);
        let mut catalog = Catalog {
            generation: u64::from(available),
            ..Default::default()
        };
        if available {
            catalog.themes.push(Theme {
                id: "ocean".into(),
                name: "Ocean".into(),
                colors: [("background".into(), "#245987".into())].into(),
                ..Default::default()
            });
            catalog.icon_themes.push(IconTheme {
                id: "ocean-icons".into(),
                plugin_id: "ocean".into(),
                family: "Ocean Icons".into(),
                name: "Ocean Icons".into(),
                ..Default::default()
            });
        }
        Arc::new(catalog)
    }
}

#[component]
fn Themes() -> impl IntoElement {
    crate::i18n::init_i18n(crate::LanguageOption::En);
    plugins::initialize();
    store::open_preferences();
    assert_eq!(
        crate::theme::flame(false, usize::MAX),
        crate::theme::flame(false, 12)
    );
    view()
        .w_full()
        .flex_col()
        .child(crate::controls::text_field().test_id("before-theme"))
        .child(selector(true))
        .child(icon_theme_row(true))
        .child(text(|| {
            format!(
                "Current {:?} {}",
                selected_mode(true),
                color(crate::theme::role("background")).to_hex()
            )
        }))
        .child(secondary_button("Refresh", || {
            plugins::refresh_catalog();
        }))
        .child(secondary_button("From manager", || {
            store::choose_theme(Some("ocean".into()))
        }))
}

#[test]
fn keyboard_theme_picker_tracks_system_checkmarks_and_plugin_changes() -> Result<(), String> {
    struct Restore(AppServices);
    impl Drop for Restore {
        fn drop(&mut self) {
            set_app_services(self.0.clone());
        }
    }
    let old = app_services();
    let _restore = Restore(old.clone());
    let plugins = Arc::new(Plugins(AtomicBool::new(false)));
    set_app_services(AppServices {
        plugins: plugins.clone(),
        ..old
    });
    let mut cfg = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<Themes>());
    cfg.environment.os = nsh_core::platform::Os::MacOs;
    cfg.environment.idiom = nsh_core::platform::Idiom::Desktop;
    cfg.environment.color_scheme = nsh_core::platform::ColorScheme::Light;
    cfg.viewport = nsh_engine::Size::new(px(820.), px(480.));
    let mut app = nsh_testing::Headless::start(cfg).unwrap();
    app.wait_for("label:Theme: Light")?;
    app.wait_for("Current Some(Light) #FFFFFF")?;
    app.set_environment("night", |env| {
        env.color_scheme = nsh_core::platform::ColorScheme::Dark
    })?;
    app.wait_for("Current Some(Dark) #1E1F22")?;
    app.type_text("id:before-theme", "x")?;
    app.press_key("tab")?;
    app.press_key("space")?;
    app.wait_for("role:menuitemradio[Dark]")?;
    assert_eq!(
        app.screen()
            .accessibility_state("role:menuitemradio[Dark]")?
            .checked,
        Some(nsh_core::Checked::True)
    );
    app.press_key("escape")?;
    app.wait_for_gone(
        "role:menuitemradio[Dark]",
        std::time::Duration::from_secs(1),
    )?;
    app.wait_for("label:Theme: Dark")?;
    app.press_key("enter")?;
    app.wait_for("role:menuitemradio[High Contrast]")?;
    app.press("High Contrast")?;
    app.wait_for("Current Some(HighContrast) #000000")?;
    plugins.0.store(true, Ordering::Relaxed);
    app.press("Refresh")?;
    app.press("id:appearance.theme")?;
    app.press("Ocean")?;
    app.wait_for("Current None #245987")?;
    app.wait_for("label:Theme: Ocean")?;
    app.press("id:appearance.theme")?;
    app.wait_for("role:menuitemradio[Ocean]")?;
    assert_eq!(
        app.screen()
            .accessibility_state("role:menuitemradio[Ocean]")?
            .checked,
        Some(nsh_core::Checked::True)
    );
    app.press("High Contrast")?;
    app.wait_for("Current Some(HighContrast) #000000")?;
    app.press("From manager")?;
    app.wait_for("Current None #245987")?;

    app.press("id:appearance.icon_theme")?;
    app.wait_for("role:menuitemradio[Ocean Icons]")?;
    app.press("Ocean Icons")?;
    app.wait_for_gone(
        "role:menuitemradio[Ocean Icons]",
        std::time::Duration::from_secs(1),
    )?;
    app.wait_for("label:Icon theme: Ocean Icons")?;
    app.press("id:appearance.icon_theme")?;
    app.wait_for("role:menuitemradio[Built-in Default]")?;
    app.press("Built-in Default")?;
    app.wait_for_gone(
        "role:menuitemradio[Built-in Default]",
        std::time::Duration::from_secs(1),
    )?;
    app.wait_for("label:Icon theme: Built-in Default")
}
