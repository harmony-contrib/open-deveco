//! `open-deveco-ui` 独立跨平台 UI 模块（基于 NSH: `nsh-core` + `nsh-base`）。
//!
//! 严格遵守 `AGENTS.md` 边界约定：
//! - 仅依赖 `open-deveco-core` 抽象层与 `nsh-core` / `nsh-base`，不直接绑定具体操作系统后端。
//! - 桌面端由 `crates/desktop` 通过 `nsh-platform-*` 驱动；未来鸿蒙版可通过 `nsh-platform-harmonyos` 直接复用本 crate。

mod controls;
mod editor;
mod highlighter;
mod i18n;
mod icons;
mod modals;
mod panels;
mod services;
mod store;
mod theme;
mod welcome;
mod windows;
mod workspace;

use nsh_base::theme;
use nsh_core::{
    desktop::{TitleBarOptions, TitleBarStyle, WindowAttributes},
    element::desktop::main_window,
    geometry::Points,
    prelude::*,
};

pub use i18n::LanguageOption;
pub use icons::{APP_ICON_SVG, LUCIDE_FONT};
pub use services::{WorkspaceShellState, inspect_shell_state, set_app_services};
pub use store::{AppScreen, BottomTab, FileEntry, LeftToolTab, RightPanelTab, WelcomeTab};

/// NSH 原生模块注册入口（供桌面宿主或 `nsh` CLI 打包使用）。
#[native_module("open-deveco/ui")]
fn native(registry: &mut Registry) {
    registry.register::<App>();
}

/// Open-DevEco 跨平台根组件（默认进入欢迎启动页，导入/打开项目后进入主工作区）。
#[component]
pub fn App() -> impl IntoElement {
    drop(register_font(icons::LUCIDE_FONT));
    theme::apply_ide_theme();
    highlighter::register_ide_languages();
    i18n::init_i18n(store::ui_language());

    let win = main_window();
    effect(move || {
        let mut attrs = WindowAttributes::default();
        let mut title_bar = TitleBarOptions::default();
        title_bar.style = TitleBarStyle::Hidden;
        title_bar.height = Some(Points(34.0));
        attrs.title = Some(store::window_title());
        attrs.title_bar = Some(title_bar);
        win.set(attrs);
    });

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
        .child(windows::ohpm_window())
        .child(windows::device_window())
        .child(windows::settings_window())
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
            ) {
                if keyword.color != title.color {
                    highlighted = true;
                    break;
                }
            }
        }
        assert!(highlighted, "typescript tokens should have distinct colors");
        Ok(())
    }

}
