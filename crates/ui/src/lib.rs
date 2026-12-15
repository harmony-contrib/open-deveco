//! `open-deveco-ui` 独立跨平台 UI 模块（基于 NSH: `nsh-core` + `nsh-base`）。
//!
//! 严格遵守 `AGENTS.md` 边界约定：
//! - 仅依赖 `open-deveco-core` 抽象层与 `nsh-core` / `nsh-base`，不直接绑定具体操作系统后端。
//! - 桌面端由 `crates/desktop` 通过 `nsh-platform-*` 驱动；未来鸿蒙版可通过 `nsh-platform-harmonyos` 直接复用本 crate。

mod controls;
mod services;
mod store;
mod workspace;

use nsh_base::theme;
use nsh_core::{element::desktop::window as app_window, prelude::*};

pub use services::{WorkspaceShellState, inspect_shell_state, set_app_services};
pub use store::{BottomTab, FileEntry, RightPanelTab};

/// NSH 原生模块注册入口（供桌面宿主或 `nsh` CLI 打包使用）。
#[native_module("open-deveco/ui")]
fn native(registry: &mut Registry) {
    registry.register::<App>();
}

/// Open-DevEco 跨平台根组件（桌面端渲染于独立窗口；未来鸿蒙端直接挂载至应用页面）。
#[component]
pub fn App() -> impl IntoElement {
    let content = || {
        view()
            .flex_1()
            .bg(move || theme().background)
            .child(workspace::workspace_shell())
    };
    app_window()
        .id("main")
        .title("Open-DevEco")
        .content(content)
}

#[cfg(test)]
mod tests {
    use nsh_engine::{EngineConfig, Points, Root, Size};
    use nsh_testing::Headless;

    use super::*;

    fn start_headless() -> Headless {
        Headless::start(EngineConfig {
            viewport: Size::new(Points(1280.0), Points(800.0)),
            ..EngineConfig::new(Root::of::<App>())
        })
        .expect("headless NSH engine should start")
    }

    #[test]
    fn nsh_ui_renders_and_switches_files_and_panels_headlessly() -> Result<(), String> {
        let mut app = start_headless();
        app.wait_for("Open-DevEco")?;
        app.wait_for("Index.ets")?;

        app.press("module.json5")?;
        app.wait_for("entry/src/main/module.json5")?;

        app.press("role:button[Lint]")?;
        app.wait_for("No problems detected in active workspace.")?;

        app.press("role:button[Build HAP]")?;
        app.wait_for("entry/src/main/module.json5")?;
        Ok(())
    }
}
