//! Help opens the Studio guide in the browser or a Quick Start tool in this project.
use super::{RightPanelTab, stripes};
use crate::{
    controls::{button, icon_button},
    i18n::tr,
    icons::Lucide,
    store::{
        self,
        notices::{self, Action, Level},
    },
};
use nsh_base::{ButtonElement, theme};
use nsh_core::prelude::*;

// DevEco Studio 26 hands this stable entry point to the browser. Huawei's
// documentation center resolves its current destination and version.
const GUIDE: &str =
    "https://developer.huawei.com/consumer/cn/doc/harmonyos-guides/ide-tools-overview";

pub(crate) fn open_guide() {
    let result = nsh_core::element::open_url(GUIDE);
    // The menu can unmount before the host replies. Keep the notification
    // and its copy action in the project that requested the guide.
    crate::plugins::app_owner().run(move || {
        spawn(async move {
            // Some hosts only confirm dispatch, not whether a browser launched.
            let (level, message) = if result.await {
                (Level::Info, nsh_core::t!("learn.guide_handoff"))
            } else {
                (
                    Level::Error,
                    format!("{}\n{GUIDE}", nsh_core::t!("learn.guide_error")),
                )
            };
            notices::post(level, message, Some(Action::CopyGuideLink));
        });
    });
}

pub(crate) fn copy_guide() {
    store::copy_text_to_clipboard(&nsh_core::t!("learn.user_guide"), GUIDE.into());
}

#[derive(Default, Clone, Copy)]
struct StartFocus(bool);

const TAB: RightPanelTab = RightPanelTab::QuickStart;

pub(crate) fn open() {
    if store::current_screen() == store::AppScreen::Welcome || crate::app_menu::distraction_free() {
        crate::welcome::show_start();
        return;
    }
    if !TAB.visible() {
        store::select_right_stripe_tab(TAB);
    }
    crate::projects::local::<StartFocus>().set(StartFocus(true));
}

fn close() {
    if TAB.visible() {
        store::select_right_stripe_tab(TAB);
        if let Some((_, editor)) = crate::editor::editing::target().api() {
            editor.focus();
        }
    }
}

fn link(key: &'static str, run: fn()) -> ButtonElement {
    button()
        .test_id(&format!("quick-start.{key}"))
        .max_w(relative(1.))
        .cursor_pointer()
        .on_press(run)
        .rounded(px(3.))
        .py_1()
        .hover(|s| s.bg(|| theme().accent))
        .child(
            text(tr(key))
                .text_size(px(12.5))
                .text_color(|| theme().foreground),
        )
}

fn card(title: &'static str) -> View {
    view()
        .min_w(px(0.))
        .flex_col()
        .items_start()
        .rounded(px(10.))
        .bg(|| theme().sidebar_primary.opacity(0.6))
        .p_4()
        .gap_2()
        .child(
            text(tr(title))
                .w_full()
                .text_size(px(16.))
                .font_weight(FontWeight::SEMIBOLD),
        )
}

fn pair(first: View, second: View) -> View {
    view()
        .w_full()
        .flex_row()
        .flex_wrap()
        .gap_4()
        .children([first, second].map(|card| card.flex_1().min_w(px(166.))))
}

fn tutorial() -> ButtonElement {
    let start = element_ref();
    // Reinvoking Help focuses an already-open tool. Restoring a workspace
    // with this tool visible must leave the editor's focus alone.
    let request = crate::projects::local::<StartFocus>();
    effect(move || {
        if request.get().0 {
            request.set(StartFocus(false));
            nsh_core::element::after_render(move || start.focus());
        }
    });
    button()
        .test_id("quick-start.arkts")
        .element_ref(&start)
        .w_full()
        .flex_col()
        .items_center()
        .gap_2()
        .p_4()
        .rounded(px(10.))
        .bg(|| theme().background)
        .hover(|s| s.bg(|| theme().accent))
        .cursor_pointer()
        .on_press(crate::welcome::show_start)
        .child(
            text(tr("learn.arkts"))
                .text_size(px(16.))
                .font_weight(FontWeight::SEMIBOLD),
        )
        .child(
            text(tr("learn.arkts_intro"))
                .text_size(px(13.))
                .text_center()
                .w_full()
                .text_color(|| theme().muted_foreground),
        )
}

fn resources() -> View {
    view()
        .w_full()
        .flex_col()
        .p_6()
        .gap_4()
        .child(
            text(tr("learn.harmonyos"))
                .text_size(px(24.))
                .font_weight(FontWeight::BOLD)
                .pb_2(),
        )
        .child(tutorial())
        .child(pair(
            card("learn.sample_tutorials")
                .child(link("learn.sample_code", crate::welcome::samples::open)),
            card("menu.help").child(link("maintenance.issue", crate::maintenance::report)),
        ))
        .child(pair(
            card("learn.resources")
                .child(link("learn.studio_guide", open_guide))
                .child(link("learn.copy_guide", copy_guide)),
            card("learn.whats_new")
                .child(link("maintenance.check", crate::maintenance::manual_check)),
        ))
        .child(
            card("learn.shortcuts").w_full().child(
                view()
                    .w_full()
                    .flex_row()
                    .flex_wrap()
                    .gap_3()
                    .child(link("menu.new_project", store::open_new_project_modal))
                    .child(link("menu.open_project", store::open_project_dialog))
                    .child(link(
                        "learn.signing",
                        crate::windows::signing::open_signing_configs,
                    ))
                    .child(link("workbench.keymap", || {
                        store::select_settings_page(store::SettingsPage::Keymap)
                    }))
                    .child(link("kit.partner", store::kit::open_partners)),
            ),
        )
}

pub(super) fn panel() -> View {
    let (root, focused) = super::docking::tool_focus();
    effect(move || {
        if focused.get() && !crate::modals::is_open() {
            crate::modals::dismiss_on_escape(close);
        }
    });
    view()
        .test_id("quick-start")
        .element_ref(&root)
        .size_full()
        .flex_col()
        .min_h(px(0.))
        .min_w(px(0.))
        .bg(|| theme().sidebar)
        .text_color(|| theme().foreground)
        .child(
            view()
                .w_full()
                .h(px(40.))
                .flex_shrink_0()
                .px_3()
                .flex_row()
                .items_center()
                .border_b_1()
                .border_color(|| theme().border)
                .child(
                    text(tr(TAB.i18n_key()))
                        .flex_1()
                        .min_w(px(0.))
                        .truncate()
                        .text_size(px(13.))
                        .font_weight(FontWeight::SEMIBOLD),
                )
                .child(stripes::tool_options(TAB.into(), "learn.options"))
                .child(icon_button(
                    Lucide::Minus,
                    tr("explorer.hide_right_panel"),
                    || false,
                    close,
                )),
        )
        .child(scroll().w_full().flex_1().min_h(px(0.)).child(resources()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workbench;
    use nsh_engine::{EngineConfig, Size};
    use nsh_testing::Headless;
    use std::time::Duration;

    #[component]
    fn Harness() -> impl IntoElement {
        crate::projects::test_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::LanguageOption::En);
        crate::plugins::initialize();
        store::seed_plugin_editor();
        if !store::LeftToolTab::Project.visible() {
            store::select_left_stripe_tab(store::LeftToolTab::Project);
        }
        store::update_active_content("unsaved".into());
        let mut keys = open_deveco_core::KeymapSettings::default();
        let overrides = keys.overrides.entry(keys.preset).or_default();
        overrides.insert("learn.user_guide".into(), "ctrl+alt+8".into());
        overrides.insert("learn.start".into(), "ctrl+alt+9".into());
        workbench::apply_keymap(keys);
        view()
            .size_full()
            .flex_col()
            .child(text(|| {
                format!(
                    "{:?} {:?} {} {}",
                    store::open_tabs(),
                    store::active_file_index(),
                    store::is_tab_dirty(0),
                    store::active_content()
                )
            }))
            .child(crate::workspace::workspace_shell())
            .child(crate::notices::stack())
    }

    fn start() -> Headless {
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<Harness>());
        config.environment.os = nsh_core::platform::Os::MacOs;
        config.viewport = Size::new(px(1160.), px(740.));
        Headless::start(config).unwrap()
    }

    const BUFFER: &str = "[0, 1] Some(0) true unsaved";

    #[test]
    fn quick_start_fits_beside_the_project_tree_and_editor() -> Result<(), String> {
        let mut ui = start();
        ui.wait_for(BUFFER)?;
        ui.wait_for("id:dock.LeftTop")?;
        ui.press_key("ctrl+alt+9")?;
        ui.wait_for("id:quick-start.arkts")?;
        let screen = ui.screen();
        let panel = screen.layout("id:quick-start")?.unwrap().bounds;
        let stripe = screen.layout("id:stripe.right")?.unwrap().bounds;
        assert!(panel.right() <= stripe.left(), "{panel:?} {stripe:?}");
        Ok(())
    }

    #[test]
    fn user_guide_handoff_and_failure_both_offer_the_requested_url() -> Result<(), String> {
        for fails in [false, true] {
            let mut ui = start();
            ui.wait_for(BUFFER)?;
            ui.set_clipboard(Some("unrelated".into()));
            if fails {
                ui.fail_open_urls(GUIDE)?;
            }
            ui.press_key("ctrl+alt+8")?;
            ui.wait_for(if fails {
                "text:/Could not open the User Guide/"
            } else {
                "text:/If the User Guide/"
            })?;
            assert_eq!(ui.screen().opened_urls(), [GUIDE]);
            assert_eq!(ui.screen().count("id:quick-start")?, 0);
            assert_eq!(ui.screen().clipboard(), Some("unrelated"));
            ui.press("id:learn.copy_guide")?;
            assert_eq!(ui.screen().clipboard(), Some(GUIDE));
            ui.wait_for(BUFFER)?;
        }
        Ok(())
    }

    #[test]
    fn quick_start_docks_on_the_right_and_escape_returns_to_the_buffer() -> Result<(), String> {
        let mut ui = start();
        ui.wait_for(BUFFER)?;
        ui.press_key("ctrl+alt+9")?;
        ui.wait_for("id:dock.RightTop >> id:quick-start")?;
        ui.wait_for("id:quick-start.arkts")?;
        ui.press_key("ctrl+alt+9")?;
        assert_eq!(ui.screen().count("id:quick-start")?, 1);
        ui.press_key("escape")?;
        ui.wait_for_gone("id:quick-start", Duration::from_secs(1))?;
        ui.wait_for(BUFFER)?;
        ui.press_key("x")?;
        ui.wait_for("[0, 1] Some(0) true xunsaved")?;
        ui.press("id:stripe.tool.learn.start >> Quick Start")?;
        ui.press("id:quick-start.learn.copy_guide")?;
        assert_eq!(ui.screen().clipboard(), Some(GUIDE));
        assert!(ui.screen().opened_urls().is_empty());
        ui.press("id:quick-start.learn.studio_guide")?;
        ui.wait_for("id:learn.copy_guide")?;
        assert_eq!(ui.screen().opened_urls(), [GUIDE]);
        ui.wait_for("[0, 1] Some(0) true xunsaved")
    }
}
