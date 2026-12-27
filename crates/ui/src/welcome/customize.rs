//! Quick preferences on Welcome. Changes use the same store and services as Settings.
use super::*;
use crate::{
    controls::{language_choices, log_choices},
    theme::interface::{Form, number_combo},
};

pub(super) fn heading(key: &'static str) -> impl IntoElement {
    text(tr(key))
        .pt_2()
        .text_size(px(15.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(|| theme().foreground)
}

pub(super) use crate::theme::preference as row;

pub(super) fn link(key: &'static str, run: impl Fn() + 'static) -> impl IntoElement {
    button()
        .test_id(key)
        .accessibility_label(tr(key))
        .on_press(run)
        .py_1()
        .rounded(px(3.))
        .cursor_pointer()
        .hover(|s| s.bg(|| theme().accent))
        .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
        .child(
            text(tr(key))
                .text_size(px(13.5))
                .text_color(|| theme().ring),
        )
}

pub(super) fn numbers(
    key: &'static str,
    values: impl IntoIterator<Item = u16>,
    suffix: &'static str,
    current: fn() -> u16,
    choose: fn(u16),
) -> impl IntoElement {
    row(key, number_combo(key, values, suffix, current, choose))
}

fn form() -> impl IntoElement {
    view()
        .w_full()
        .min_w(px(0.))
        .p_5()
        .flex_col()
        .gap_2()
        .child(heading("welcome.appearance_title"))
        .child(crate::theme::selector(false))
        .child(heading("welcome.language_title"))
        .child(language_choices())
        .child(heading("customize.accessibility"))
        .child(row("customize.zoom", Form::Welcome.zoom()))
        .child(row("customize.font_family", Form::Welcome.font_family()))
        .child(row("customize.font_size", Form::Welcome.font_size()))
        .child(Form::Welcome.red_green())
        .child(recent::customize())
        .child(heading("ide_maintenance.manage"))
        .child(
            view()
                .w_full()
                .min_w(px(0.))
                .flex_row()
                .flex_wrap()
                .gap_3()
                .child(link(
                    "ide_maintenance.import",
                    crate::maintenance::import_settings,
                ))
                .child(link(
                    "ide_maintenance.export",
                    crate::maintenance::export_settings,
                ))
                .child(link(
                    "ide_maintenance.restore",
                    crate::maintenance::restore_settings,
                )),
        )
        .child(heading("welcome.log_level_title"))
        .child(log_choices())
}

pub(super) fn panel() -> impl IntoElement {
    view()
        .flex_1()
        .w_full()
        .min_w(px(0.))
        .min_h(px(0.))
        .flex_col()
        .child(
            scroll()
                .test_id("customize.form")
                .w_full()
                .flex_1()
                .min_h(px(0.))
                .child(form()),
        )
        .child(
            view()
                .w_full()
                .flex_row()
                .flex_wrap()
                .gap_4()
                .px_5()
                .py_2()
                .border_t_1()
                .border_color(|| theme().border)
                .child(link("menu.sdk_manager", store::open_sdk_settings))
                .child(link("customize.all_settings", store::open_preferences)),
        )
}

#[cfg(test)]
mod tests {
    use nsh_engine::{EngineConfig, Points, Root, Size};
    use nsh_testing::Headless;

    use super::*;

    #[component]
    fn NarrowCustomize() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::LanguageOption::En);
        crate::plugins::initialize();
        store::set_welcome_tab(WelcomeTab::Customize);
        store::welcome_error("Cannot save preferences".into());
        welcome_content()
    }

    #[test]
    fn narrow_customize_wraps_log_levels_and_surfaces_save_errors() -> Result<(), String> {
        let mut app = Headless::start(EngineConfig {
            viewport: Size::new(Points(230.), Points(520.)),
            ..EngineConfig::new(nsh_testing::windowed_root::<NarrowCustomize>())
        })
        .expect("Customize");
        app.wait_for("Cannot save preferences")?;
        app.scroll("id:customize.form", px(5000.))?;
        let error = app.screen().layout("Error (Default)")?.unwrap().bounds;
        let info = app.screen().layout("Info")?.unwrap().bounds;
        assert!(info.top() >= error.bottom(), "{error:?} {info:?}");
        assert!(info.right() <= px(230.));
        Ok(())
    }

    #[test]
    fn zoom_menu_shortcuts_and_keymap_share_the_visible_window() -> Result<(), String> {
        let mut config = EngineConfig {
            viewport: Size::new(Points(1160.), Points(840.)),
            ..EngineConfig::new(Root::of::<crate::App>())
        };
        config.environment.os = nsh_core::platform::Os::MacOs;
        let mut app = Headless::start(config).expect("welcome window");
        app.wait_for("自定义")?;
        app.press("自定义")?;
        app.wait_for("id:customize.zoom")?;
        app.press("id:customize.zoom")?;
        app.press("125%")?;
        app.wait_for("125%")?;
        app.press_key("ctrl+alt+-")?;
        app.wait_for("110%")?;
        app.press_key("ctrl+alt+=")?;
        app.wait_for("125%")?;
        app.press_key("ctrl+alt+0")?;
        app.wait_for("100%")?;
        app.press("id:welcome.configure_action")?;
        app.wait_for("id:keymap.filter")?;
        app.press_key("escape")?;
        app.wait_for("id:customize.font_size")?;
        app.press_key("ctrl+alt+=")?;
        app.wait_for("110%")?;
        app.press_key("ctrl+alt+0")?;
        app.wait_for("100%")?;
        Ok(())
    }
}
