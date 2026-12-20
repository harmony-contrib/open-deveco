//! Quick preferences on Welcome. Changes use the same store and services as Settings.
use super::*;
use crate::{
    controls::{
        icon_menu_check_action, language_choices, log_choices, option_checkbox, select_trigger,
    },
    theme::{
        combo,
        display::{InterfaceScale, ZOOM_LEVELS},
    },
};
use nsh_base::{SelectEntry, SelectItem, select};

pub(super) fn heading(key: &'static str) -> impl IntoElement {
    text(tr(key))
        .pt_2()
        .text_size(px(15.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(|| theme().foreground)
}

pub(super) fn row(key: &'static str, value: impl IntoElement) -> View {
    view()
        .w_full()
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap_2()
        .child(text(tr(key)).w(px(140.)).text_size(px(13.5)))
        .child(value)
}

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
    let mut menu = combo(key, move || format!("{}{suffix}", current()).into());
    for value in values {
        menu = menu.child(icon_menu_check_action(
            move || current() == value,
            format!("{value}{suffix}"),
            move || choose(value),
        ));
    }
    row(key, menu)
}

fn ui_fonts() -> impl IntoElement {
    let host = nsh_core::element::engine_context::<InterfaceScale>();
    let family = || store::editor_pref(|p| p.interface.font_family.clone());
    let label = move || {
        let name = family();
        if name.is_empty() {
            tr("projects.system")()
        } else {
            name.into()
        }
    };
    select()
        .test_id("customize.font_family")
        .accessibility_label(tr("customize.font_family"))
        .searchable(true)
        .search_placeholder(tr("customize.font_search"))
        .search_accessibility_label(tr("customize.font_search"))
        .w(px(198.))
        .cover(false)
        .items(move || {
            let mut items = vec![SelectItem::new("", tr("projects.system")())];
            let fonts = host.as_deref().map_or(&[][..], InterfaceScale::fonts);
            if fonts.is_empty() {
                items.extend(["sans-serif", "serif", "monospace"].map(|s| SelectItem::new(s, s)));
            } else {
                items.extend(
                    fonts
                        .iter()
                        .map(|name| SelectItem::new(name.clone(), name.clone())),
                );
            }
            items
        })
        .value(move || Some(SharedString::from(family())))
        .trigger(
            select_trigger()
                .h(px(27.))
                .child(text(label).truncate().flex_1().text_size(px(13.5)))
                .child(lucide_icon(Lucide::ChevronDown, 13., || {
                    color(theme().muted_foreground)
                })),
        )
        .popup_style(|s| {
            s.p_1()
                .min_w(px(198.))
                .bg(|| theme().popover)
                .rounded_md()
                .border_1()
                .border_color(|| theme().border)
                .shadow_md()
        })
        .list_style(|s| s.max_h(px(256.)))
        .item_class("focus:bg-accent hover:bg-accent")
        .render_item(|e: &SelectEntry| text(e.title.clone()).text_size(px(13.)).px_2().py_1())
        .on_change(move |value: &Option<SharedString>| {
            if let Some(value) = value {
                store::quick_preference(|p| p.interface.font_family = value.to_string());
            }
        })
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
        .child(numbers(
            "customize.zoom",
            ZOOM_LEVELS,
            "%",
            || store::editor_pref(|p| p.interface.zoom_percent),
            |value| store::quick_preference(|p| p.interface.zoom_percent = value),
        ))
        .child(row("customize.font_family", ui_fonts()))
        .child(numbers(
            "customize.font_size",
            [8, 9, 10, 11, 12, 14, 16, 18, 20, 22, 24, 26, 28, 36, 48, 72],
            "",
            || store::editor_pref(|p| p.interface.font_size),
            |value| store::quick_preference(|p| p.interface.font_size = value),
        ))
        .child(option_checkbox(
            "customize.red_green",
            || store::editor_pref(|p| p.interface.red_green),
            |enabled| store::quick_preference(|p| p.interface.red_green = enabled),
        ))
        .child(recent::customize())
        .child(row("welcome.log_level_title", log_choices()))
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
        Ok(())
    }
}
