//! Help opens the Studio guide in the browser or a Quick Start tool in this project.
use super::{RightPanelTab, stripes};
use crate::{
    controls::{button, command_shortcut_label, hint_tooltip, icon_button},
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

pub(crate) fn focus_panel() {
    crate::projects::local::<StartFocus>().set(StartFocus(true));
}

pub(crate) fn open() {
    if store::current_screen() == store::AppScreen::Welcome || store::distraction_free_layout() {
        crate::welcome::show_start();
        return;
    }
    if !TAB.visible() {
        store::select_right_stripe_tab(TAB);
    }
    focus_panel();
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
        .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
        .disabled_style(|s| s.opacity(0.45))
        .child(
            text(tr(key))
                .text_size(px(12.5))
                .text_color(|| theme().foreground),
        )
}

fn item_link(test_id: String, key: &'static str, run: impl Fn() + 'static) -> ButtonElement {
    button()
        .test_id(&test_id)
        .max_w(relative(1.))
        .cursor_pointer()
        .on_press(run)
        .rounded(px(4.))
        .px_1()
        .py_1()
        .hover(|s| s.bg(|| theme().accent))
        .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
        .child(
            text(tr(key))
                .text_size(px(12.))
                .text_color(crate::theme::link),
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

fn project_structure() -> View {
    let root = computed(store::current_project_root);
    let modules = computed(store::project_modules);
    let project = computed(store::project_name);
    card("learn.project_structure")
        .w_full()
        .child(dynamic(move || {
            let root = root.get();
            let modules = modules.get();
            let project = project.get();
            let mut body = view().w_full().flex_col().gap_2();
            body = body.child(
                text(move || {
                    SharedString::from(format!(
                        "{}: {}",
                        nsh_core::t!("learn.current_project"),
                        project
                    ))
                })
                .text_size(px(12.5))
                .text_color(|| theme().muted_foreground),
            );
            if modules.is_empty() {
                body = body.child(
                    text(tr("learn.no_project"))
                        .text_size(px(12.5))
                        .text_color(|| theme().muted_foreground),
                );
            } else {
                for module in modules {
                    let name = module.name.clone();
                    let module_root = module.root.clone();
                    let config = {
                        let main = module_root.join("src").join("main").join("module.json5");
                        if main.exists() {
                            main
                        } else {
                            module_root.join("src").join("main").join("module.json")
                        }
                    };
                    let build = module_root.join("build-profile.json5");
                    let config_run = config.clone();
                    let build_run = build.clone();
                    body = body.child(
                        view()
                            .w_full()
                            .flex_row()
                            .items_center()
                            .flex_wrap()
                            .gap_2()
                            .child(
                                text(name.clone())
                                    .flex_1()
                                    .min_w(px(60.))
                                    .text_size(px(12.5))
                                    .font_weight(FontWeight::SEMIBOLD),
                            )
                            .child(item_link(
                                format!("quick-start.module-{name}-config"),
                                "learn.module_config",
                                move || store::open_tab_by_path(&config_run),
                            ))
                            .child(item_link(
                                format!("quick-start.module-{name}-build"),
                                "learn.module_build_profile",
                                move || store::open_tab_by_path(&build_run),
                            )),
                    );
                }
            }
            let build_profile = root.join("build-profile.json5");
            let oh_package = root.join("oh-package.json5");
            let app_config = root.join("AppScope/app.json5");
            body = body.child(
                view()
                    .w_full()
                    .flex_row()
                    .flex_wrap()
                    .gap_2()
                    .child(item_link(
                        "quick-start.project-build-profile".into(),
                        "learn.project_build_profile",
                        move || store::open_tab_by_path(&build_profile),
                    ))
                    .child(item_link(
                        "quick-start.project-oh-package".into(),
                        "learn.oh_package",
                        move || store::open_tab_by_path(&oh_package),
                    ))
                    .child(item_link(
                        "quick-start.project-app-config".into(),
                        "learn.app_config",
                        move || store::open_tab_by_path(&app_config),
                    )),
            );
            body.into_element()
        }))
}

fn shortcut_reference() -> View {
    const ITEMS: [(&str, &str); 7] = [
        ("workbench.everywhere", "workbench.everywhere"),
        ("workbench.commands", "workbench.commands"),
        ("menu.open_project", "menu.open_project"),
        ("menu.save_file", "menu.save_file"),
        ("menu.find_in_files", "menu.find_in_files"),
        ("menu.build_target", "menu.build_target"),
        ("toolbar.run", "toolbar.run"),
    ];
    card("learn.shortcut_quick_reference").w_full().child(
        view()
            .w_full()
            .flex_col()
            .gap_1()
            .children(ITEMS.map(|(label, action)| {
                view()
                    .test_id(&format!("quick-start.shortcut.{action}"))
                    .w_full()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .py_1()
                    .child(text(tr(label)).text_size(px(12.5)))
                    .child(
                        text(move || command_shortcut_label(action))
                            .text_size(px(11.5))
                            .text_color(|| theme().muted_foreground),
                    )
            }))
            .child(item_link(
                "quick-start.open-keymap".into(),
                "learn.open_keymap",
                || store::select_settings_page(store::SettingsPage::Keymap),
            )),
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
                .child(link("learn.sample_code", crate::welcome::samples::open))
                .child(link("learn.api_reference", store::source::reference::open)),
            card("menu.help").child(link("maintenance.issue", crate::maintenance::report)),
        ))
        .child(pair(
            card("learn.resources")
                .child(link("learn.studio_guide", open_guide))
                .child(link("learn.copy_guide", copy_guide)),
            card("learn.whats_new").child(if crate::maintenance::update_check_supported() {
                link("maintenance.check", crate::maintenance::manual_check).into_element()
            } else {
                view()
                    .w_full()
                    .flex_col()
                    .gap_1()
                    .child(
                        link("maintenance.check", || {})
                            .disabled(true)
                            .tooltip(hint_tooltip(tr("maintenance.check_unavailable"))),
                    )
                    .child(
                        text(tr("maintenance.check_unavailable"))
                            .test_id("quick-start.maintenance.check-unavailable")
                            .text_size(px(11.5))
                            .text_color(|| theme().muted_foreground),
                    )
                    .into_element()
            }),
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
        .child(project_structure())
        .child(shortcut_reference())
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
            crate::panels::on_header_double_click(
                view()
                    .w_full()
                    .h(move || px(crate::theme::display::dock_header_height()))
                    .flex_shrink_0()
                    .px_3()
                    .flex_row()
                    .items_center()
                    .border_b_1()
                    .border_color(|| theme().border),
            )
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

    static RAPID_ROOT: std::sync::Mutex<Option<std::path::PathBuf>> = std::sync::Mutex::new(None);

    #[component]
    fn ProjectContextHarness() -> impl IntoElement {
        crate::projects::test_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::LanguageOption::En);
        crate::plugins::initialize();
        store::seed_plugin_editor();
        let root = RAPID_ROOT.lock().unwrap().clone().expect("project root");
        let entry = root.join("entry");
        store::seed_project_context(
            root,
            "DemoApp",
            vec![open_deveco_core::ModuleInfo {
                name: "entry".into(),
                kind: open_deveco_core::ModuleKind::Entry,
                root: entry,
                targets: vec![],
                abilities: vec![],
                device_types: vec![],
            }],
        );
        view()
            .size_full()
            .flex_col()
            .child(
                text(move || {
                    store::active_file_path()
                        .map(|path| path.display().to_string())
                        .unwrap_or_default()
                })
                .test_id("quick-start.active-path"),
            )
            .child(
                text(move || format!("api {}", crate::store::source::reference::window_open()))
                    .test_id("quick-start.api-state"),
            )
            .child(when(store::show_settings_modal, || {
                text(|| format!("{:?} open", store::settings_page()))
            }))
            .child(view().flex_1().min_h(px(0.)).child(panel()))
            .child(crate::notices::stack())
    }

    #[test]
    fn quick_start_opens_project_configs_shortcuts_and_api_reference() -> Result<(), String> {
        let dir = tempfile::tempdir().map_err(|error| error.to_string())?;
        let root = dir.path().to_path_buf();
        let module_dir = root.join("entry").join("src").join("main");
        std::fs::create_dir_all(&module_dir).map_err(|error| error.to_string())?;
        for path in [
            module_dir.join("module.json5"),
            root.join("entry").join("build-profile.json5"),
            root.join("build-profile.json5"),
            root.join("oh-package.json5"),
        ] {
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
            }
            std::fs::write(&path, "{}").map_err(|error| error.to_string())?;
        }
        *RAPID_ROOT.lock().unwrap() = Some(root.clone());
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<ProjectContextHarness>());
        config.environment.os = nsh_core::platform::Os::MacOs;
        config.viewport = Size::new(px(760.), px(1800.));
        let mut ui = Headless::start(config).unwrap();

        ui.wait_for("Project Structure")?;
        ui.wait_for("Current project: DemoApp")?;
        ui.wait_for("id:quick-start.shortcut.workbench.commands")?;
        ui.wait_for("id:quick-start.learn.api_reference")?;

        ui.press("id:quick-start.module-entry-config")?;
        ui.wait_for(&module_dir.join("module.json5").display().to_string())?;
        ui.press("id:quick-start.module-entry-build")?;
        ui.wait_for(
            &root
                .join("entry")
                .join("build-profile.json5")
                .display()
                .to_string(),
        )?;
        ui.press("id:quick-start.project-oh-package")?;
        ui.wait_for(&root.join("oh-package.json5").display().to_string())?;

        ui.press("id:quick-start.open-keymap")?;
        ui.wait_for("Keymap open")?;
        ui.press("id:quick-start.learn.api_reference")?;
        ui.wait_for("api true")?;
        *RAPID_ROOT.lock().unwrap() = None;
        Ok(())
    }

    #[derive(Default)]
    struct QuickStartUpdateService;

    impl open_deveco_core::AppMaintenanceService for QuickStartUpdateService {
        fn check_update(
            &self,
            _: open_deveco_core::UpdateChannel,
            _: &str,
        ) -> open_deveco_core::CoreResult<Option<open_deveco_core::AppUpdateInfo>> {
            Ok(None)
        }

        fn export_bundle(
            &self,
            _: &[(String, String)],
        ) -> open_deveco_core::CoreResult<open_deveco_core::DiagnosticBundle> {
            Err(open_deveco_core::CoreError::NotImplemented(
                "diagnostic bundle",
            ))
        }

        fn take_crash_report(&self) -> Option<std::path::PathBuf> {
            None
        }

        fn memory_bytes(&self) -> Option<u64> {
            None
        }
    }

    #[component]
    fn QuickStartUpdateHarness() -> impl IntoElement {
        crate::projects::test_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::LanguageOption::En);
        crate::plugins::initialize();
        view()
            .size_full()
            .flex_col()
            .child(view().flex_1().min_h(px(0.)).child(panel()))
    }

    #[test]
    fn whats_new_check_updates_gates_on_maintenance_service() -> Result<(), String> {
        let _lock = crate::maintenance::SERVICE_TEST_LOCK
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        {
            let _service = crate::maintenance::set_test_service(None);
            let mut config =
                EngineConfig::new(nsh_testing::windowed_root::<QuickStartUpdateHarness>());
            config.environment.os = nsh_core::platform::Os::MacOs;
            config.viewport = Size::new(px(760.), px(1000.));
            let mut ui = Headless::start(config).map_err(|error| error.to_string())?;
            ui.wait_for("id:quick-start.maintenance.check")?;
            ui.wait_for("id:quick-start.maintenance.check-unavailable")?;
            assert!(!ui.screen().enabled("id:quick-start.maintenance.check")?);
        }
        {
            let _service = crate::maintenance::set_test_service(Some(std::sync::Arc::new(
                QuickStartUpdateService,
            )));
            let mut config =
                EngineConfig::new(nsh_testing::windowed_root::<QuickStartUpdateHarness>());
            config.environment.os = nsh_core::platform::Os::MacOs;
            config.viewport = Size::new(px(760.), px(1000.));
            let mut ui = Headless::start(config).map_err(|error| error.to_string())?;
            ui.wait_for("id:quick-start.maintenance.check")?;
            assert!(ui.screen().enabled("id:quick-start.maintenance.check")?);
            assert_eq!(
                ui.screen()
                    .count("id:quick-start.maintenance.check-unavailable")?,
                0
            );
        }
        Ok(())
    }

    #[component]
    fn EmptyWorkspaceQuickStartHarness() -> impl IntoElement {
        crate::projects::test_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::LanguageOption::En);
        crate::plugins::initialize();
        store::seed_plugin_editor();
        store::close_all_tabs();
        view()
            .size_full()
            .flex_col()
            .child(text(|| {
                format!(
                    "Screen:{:?} Tabs:{:?} Active:{:?}",
                    store::current_screen(),
                    store::open_tabs(),
                    store::active_file_index(),
                )
            }))
            .child(crate::workspace::workspace_shell())
    }

    #[component]
    fn DarkDirtyQuickStartHarness() -> impl IntoElement {
        crate::projects::test_scope();
        crate::theme::apply_ide_theme();
        crate::theme::preview(
            open_deveco_core::ThemeSettings {
                mode: open_deveco_core::ThemeMode::Dark,
                ..Default::default()
            },
            None,
        );
        crate::i18n::init_i18n(crate::LanguageOption::En);
        crate::plugins::initialize();
        store::seed_plugin_editor();
        if !store::LeftToolTab::Project.visible() {
            store::select_left_stripe_tab(store::LeftToolTab::Project);
        }
        store::update_active_content("unsaved".into());
        view()
            .size_full()
            .flex_col()
            .child(text(|| {
                format!(
                    "Screen:{:?} {:?} {:?} {} {}",
                    store::current_screen(),
                    store::open_tabs(),
                    store::active_file_index(),
                    store::is_tab_dirty(0),
                    store::active_content(),
                )
            }))
            .child(crate::workspace::workspace_shell())
    }

    #[test]
    fn quick_start_opens_from_more_tools_in_empty_and_dirty_workspaces_across_themes()
    -> Result<(), String> {
        let timeout = Duration::from_secs(2);

        // 1. Empty workspace (no modules, no open tabs) opens Quick Start without returning to Welcome.
        let mut empty_cfg =
            EngineConfig::new(nsh_testing::windowed_root::<EmptyWorkspaceQuickStartHarness>());
        empty_cfg.environment.os = nsh_core::platform::Os::MacOs;
        empty_cfg.viewport = Size::new(px(1160.), px(740.));
        let mut empty_ui = Headless::start(empty_cfg).unwrap();
        empty_ui.wait_for("Screen:Workspace Tabs:[] Active:None")?;
        empty_ui.press("id:stripe.more")?;
        empty_ui.wait_for("id:stripe.search")?;
        empty_ui.type_text("id:stripe.search", "Quick Start")?;
        empty_ui.wait_for("id:stripe.open.learn.start >> Quick Start")?;
        empty_ui.press_key("enter")?;
        empty_ui.wait_for_gone("id:stripe.search", timeout)?;
        empty_ui.wait_for("id:dock.RightTop >> id:quick-start")?;
        empty_ui
            .wait_for("Open a project to open its module structure and configuration files.")?;
        empty_ui.wait_for("Screen:Workspace Tabs:[] Active:None")?;
        empty_ui.press_key("escape")?;
        empty_ui.wait_for_gone("id:quick-start", timeout)?;
        empty_ui.wait_for("Screen:Workspace Tabs:[] Active:None")?;

        // 2. Active dirty buffer preserves edits, screen, and cursor focus across Light & Dark themes.
        for dark in [false, true] {
            let root = if dark {
                nsh_testing::windowed_root::<DarkDirtyQuickStartHarness>()
            } else {
                nsh_testing::windowed_root::<Harness>()
            };
            let mut cfg = EngineConfig::new(root);
            cfg.environment.os = nsh_core::platform::Os::MacOs;
            cfg.viewport = Size::new(px(1160.), px(740.));
            let mut ui = Headless::start(cfg).unwrap();
            let initial = if dark {
                "Screen:Workspace [0, 1] Some(0) true unsaved"
            } else {
                BUFFER
            };
            let edited = if dark {
                "Screen:Workspace [0, 1] Some(0) true xunsaved"
            } else {
                "[0, 1] Some(0) true xunsaved"
            };
            ui.wait_for(initial)?;
            ui.press("id:stripe.more")?;
            ui.wait_for("id:stripe.search")?;
            ui.type_text("id:stripe.search", "Quick Start")?;
            ui.wait_for("id:stripe.open.learn.start >> Quick Start")?;
            ui.press_key("enter")?;
            ui.wait_for_gone("id:stripe.search", timeout)?;
            ui.wait_for("id:dock.RightTop >> id:quick-start")?;
            ui.wait_for("id:quick-start.arkts")?;
            ui.wait_for(initial)?;
            ui.press_key("escape")?;
            ui.wait_for_gone("id:quick-start", timeout)?;
            ui.wait_for(initial)?;
            ui.press_key("x")?;
            ui.wait_for(edited)?;
        }
        Ok(())
    }
}
