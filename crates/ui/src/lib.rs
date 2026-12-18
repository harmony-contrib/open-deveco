//! `open-deveco-ui` 独立跨平台 UI 模块（基于 NSH）。
//!
//! 严格遵守 `AGENTS.md` 边界约定：
//! - 仅依赖 `open-deveco-core` 抽象层与 `nsh-core` / `nsh-base` / `nsh-ghostty`，不直接绑定具体操作系统后端。
//! - 桌面端由 `crates/desktop` 通过 `nsh-platform-*` 驱动；未来鸿蒙版可通过 `nsh-platform-harmonyos` 直接复用本 crate。

mod app_menu;
mod controls;
mod editor;
mod highlighter;
mod i18n;
mod icons;
mod modals;
mod panels;
mod plugins;
mod services;
mod store;
mod theme;
mod welcome;
mod windows;
mod workspace;

use nsh_base::theme;
use nsh_core::{
    desktop::{QuitMode, TitleBarOptions, TitleBarStyle, WindowAttributes},
    element::desktop::{set_quit_mode, window as desktop_window},
    geometry::Points,
    prelude::*,
};

pub use i18n::LanguageOption;
pub use icons::APP_ICON_SVG;
pub use services::{WorkspaceShellState, inspect_shell_state, set_app_services};
pub use store::{AppScreen, BottomTab, FileEntry, LeftToolTab, RightPanelTab, WelcomeTab};

/// NSH 原生模块注册入口（供桌面宿主或 `nsh` CLI 打包使用）。
#[native_module("open-deveco/ui")]
fn native(registry: &mut Registry) {
    registry.register::<App>();
}

/// Open-DevEco 跨平台根组件，显式声明 NSH 桌面主窗口，默认进入欢迎页。
#[component]
pub fn App() -> impl IntoElement {
    plugins::initialize();
    highlighter::register_ide_languages();
    i18n::init_i18n(store::ui_language());
    store::discover_devices(services::app_services().device, false);
    set_quit_mode(QuitMode::LastWindowClosed);

    let mut title_bar = TitleBarOptions::default();
    title_bar.style = TitleBarStyle::Hidden;
    title_bar.height = Some(Points(34.0));

    let mut attrs = WindowAttributes::default();
    attrs.title_bar = Some(title_bar);
    attrs.min_size = Some(Some(size(Points(840.0), Points(560.0))));

    desktop_window()
        .id("main")
        .title(store::window_title)
        .default_size(size(px(1160.0), px(740.0)))
        .attributes(attrs)
        .content(root_content)
}

/// Application commands remain available while typing in an editor, but
/// must never reach the workspace behind a modal input.
fn bind_main_shortcut(key: &str, run: impl Fn() + 'static) {
    let options = nsh_core::element::KeyOptions {
        when: nsh_core::keymap::When::Always,
        ..Default::default()
    };
    nsh_core::element::on_key_with(key, options, move |_| {
        if !modals::is_open() {
            run();
        }
    });
}

fn root_content() -> impl IntoElement {
    app_menu::install();
    bind_main_shortcut("mod+,", store::open_preferences);
    view()
        .relative()
        .flex_1()
        .w_full()
        .h_full()
        .min_w(px(0.0))
        .min_h(px(0.0))
        .bg(move || theme().background)
        .child(when(
            move || store::current_screen() == AppScreen::Welcome,
            welcome::welcome_screen,
        ))
        .child(when(
            move || store::current_screen() == AppScreen::Workspace,
            workspace::workspace_shell,
        ))
        .child(modals::new_project_modal())
        .child(modals::clone_repo_modal())
        .child(windows::breakpoints::window())
        .child(windows::signing::structure())
        .child(windows::signing::wizard())
        .child(windows::signing::upload())
        .child(windows::ohpm_window())
        .child(windows::device_window())
        .child(windows::settings_window())
        .child(windows::configurations::window())
        .child(welcome::help_window())
        .child(plugins::vcs::merge::window())
        .child(plugins::plugin_window())
}

#[cfg(test)]
mod tests {
    use nsh_engine::{EngineConfig, Points, Root, Size};
    use nsh_testing::Headless;

    use super::*;

    fn start_headless() -> Headless {
        Headless::start(EngineConfig {
            viewport: Size::new(Points(920.0), Points(660.0)),
            ..EngineConfig::new(Root::of::<App>())
        })
        .expect("headless NSH engine should start")
    }

    #[test]
    fn welcome_screen_renders_empty_projects_and_switches_tabs() -> Result<(), String> {
        let mut app = start_headless();
        app.wait_for("Open-DevEco")?;
        app.wait_for("暂无项目")?;

        app.press("自定义")?;
        app.wait_for("外观与主题")?;

        app.press("诊断")?;
        app.wait_for("语言服务 (LSP)")?;

        app.press("学习")?;
        app.wait_for("Open-DevEco 架构说明")?;
        Ok(())
    }

    #[test]
    fn live_language_switching_updates_ui_across_four_yaml_locales() -> Result<(), String> {
        let mut app = start_headless();
        app.wait_for("暂无项目")?;

        app.press("自定义")?;
        app.wait_for("界面语言 / Language")?;

        app.press("繁體中文")?;
        app.wait_for("外觀與佈景主題")?;

        app.press("English")?;
        app.wait_for("Appearance & Theme")?;

        app.press("Русский")?;
        app.wait_for("Оформление и тема")?;

        app.press("简体中文")?;
        app.wait_for("外观与主题")?;
        Ok(())
    }

    #[test]
    fn settings_shortcut_opens_preferences_from_welcome() -> Result<(), String> {
        let mut app = start_headless();
        app.wait_for("Open-DevEco")?;
        app.press_key("mod+,")?;
        app.wait_for("主题配色")?;
        app.press("关闭")
    }

    #[test]
    fn preferences_belong_to_the_visible_window_and_close_with_it() -> Result<(), String> {
        let mut config = EngineConfig::new(Root::of::<App>());
        config.environment.os = nsh_core::platform::Os::MacOs;
        let mut app = Headless::start(config).expect("start desktop");
        app.wait_for("Open-DevEco")?;
        assert_eq!(app.window_ids()?, ["main"]);
        for _ in 0..2 {
            app.press_key("mod+,")?;
            app.wait_for("id:settings-search")?;
            assert_eq!(app.window_ids()?, ["main", "open-deveco-preferences"]);
            app.press_window_close("open-deveco-preferences")?;
            assert_eq!(app.window_ids()?, ["main"]);
        }
        app.press_key("mod+,")?;
        app.wait_for("id:settings-search")?;
        // Counting declared windows alone misses the platform's hidden host.
        app.press_window_close("main")?;
        assert!(app.window_ids()?.is_empty());
        Ok(())
    }

    #[test]
    fn project_dialogs_keep_focus_and_reopen_on_the_first_step() -> Result<(), String> {
        let mut config = EngineConfig::new(Root::of::<App>());
        config.environment.os = nsh_core::platform::Os::MacOs;
        let mut app = Headless::start(config).expect("start desktop");
        app.wait_for("新建项目")?;
        // Cmd+O is registered only by the native menu.
        app.on_pick_paths(vec![])?;
        app.press_key("mod+o")?;
        assert_eq!(app.screen().file_requests().len(), 1);
        app.press("新建项目")?;
        app.wait_for("选择项目模板")?;
        app.press("下一步")?;
        app.wait_for("配置项目")?;
        app.press_key("mod+o")?;
        assert_eq!(app.screen().file_requests().len(), 1);
        app.press_key("mod+,")?;
        assert_eq!(app.window_ids()?, ["main", "open-deveco-new-project"]);
        app.press_key("escape")?;
        assert_eq!(app.window_ids()?, ["main"]);
        app.press("新建项目")?;
        app.wait_for("选择项目模板")?;
        app.press("取消")?;
        app.press("克隆仓库")?;
        app.wait_for("从 Git 仓库克隆")?;
        app.press_key("escape")?;
        assert_eq!(app.window_ids()?, ["main"]);
        app.press_key("mod+,")?;
        app.wait_for("id:settings-search")?;
        app.press_key("escape")?;
        assert_eq!(app.window_ids()?, ["main"]);
        Ok(())
    }

    #[test]
    fn detached_settings_window_opens_from_customize() -> Result<(), String> {
        let mut app = start_headless();
        app.wait_for("Open-DevEco")?;
        app.press("自定义")?;
        app.press("SDK 与工具链")?;
        app.wait_for("自动探测")?;
        app.press("取消")?;
        Ok(())
    }

    #[component]
    fn TypeScriptEditorProbe() -> impl IntoElement {
        crate::highlighter::register_ide_languages();
        nsh_base::editor::editor()
            .w(px(700.0))
            .h(px(300.0))
            .value(move || {
                Some(SharedString::from(
                    "import type { AsyncCallback } from './@ohos.base';\ndeclare namespace statfs {\n  function getFreeSize(): void;\n}\n",
                ))
            })
            .language(move || Some(SharedString::from("typescript")))
    }

    #[test]
    fn typescript_dts_uses_syntax_highlighting() -> Result<(), String> {
        let mut app = Headless::start(EngineConfig {
            viewport: Size::new(Points(800.0), Points(400.0)),
            ..EngineConfig::new(Root::of::<TypeScriptEditorProbe>())
        })
        .map_err(|e| e.to_string())?;
        app.wait_for("text:/AsyncCallback/")
            .map_err(|e| e.to_string())?;
        let mut highlighted = false;
        for _ in 0..20 {
            std::thread::sleep(std::time::Duration::from_millis(30));
            app.settle();
            if let (Ok(keyword), Ok(title)) = (
                app.screen().span_style("text:import"),
                app.screen().span_style("text:AsyncCallback"),
            ) && keyword.color != title.color
            {
                highlighted = true;
                break;
            }
        }
        assert!(highlighted, "typescript tokens should have distinct colors");
        Ok(())
    }

    #[test]
    fn welcome_action_buttons_open_new_project_and_clone_repo_modals() -> Result<(), String> {
        let mut app = start_headless();
        app.wait_for("Open-DevEco")?;

        app.press("新建项目")?;
        app.wait_for("新建 HarmonyOS / OpenHarmony 项目")?;
        app.press("取消")?;

        app.press("克隆仓库")?;
        app.wait_for("从 Git 仓库克隆")?;
        app.press("取消")?;
        Ok(())
    }
}
