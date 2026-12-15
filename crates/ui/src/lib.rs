//! `open-deveco-ui` 独立跨平台 UI 模块（基于 NSH: `nsh-core` + `nsh-base`）。
//!
//! 严格遵守 `AGENTS.md` 边界约定：
//! - 仅依赖 `open-deveco-core` 抽象层与 `nsh-core` / `nsh-base`，不直接绑定具体操作系统后端。
//! - 桌面端由 `crates/desktop` 通过 `nsh-platform-*` 驱动；未来鸿蒙版可通过 `nsh-platform-harmonyos` 直接复用本 crate。

mod controls;
mod icons;
mod services;
mod store;
mod theme;
mod welcome;
mod workspace;

use nsh_base::theme;
use nsh_core::{element::desktop::window as app_window, prelude::*};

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
    let content = || {
        view()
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
    };
    app_window()
        .id("main")
        .title(store::window_title)
        .content(content)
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
}
