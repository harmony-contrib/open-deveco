//! `open-deveco-ui` 独立跨平台 UI 模块（基于 NSH）。
//!
//! 严格遵守 `AGENTS.md` 边界约定：
//! - 仅依赖 `open-deveco-core` 抽象层与 `nsh-core` / `nsh-base` / `nsh-ghostty`，不直接绑定具体操作系统后端。
//! - 桌面端由 `crates/desktop` 通过 `nsh-platform-*` 驱动；未来鸿蒙版可通过 `nsh-platform-harmonyos` 直接复用本 crate。

mod app_menu;
mod companion;
mod controls;
mod editor;
mod highlighter;
mod i18n;
mod icons;
mod maintenance;
pub use maintenance::set_maintenance;
mod modals;
mod notices;
mod ohpm_readme;
mod panels;
mod plugins;
mod projects;
mod services;
pub use projects::{set_desktop_requests, set_workspace_factory};
mod store;
mod theme;
mod tips;
mod welcome;
mod windows;
mod workbench;
mod workspace;

use nsh_base::theme;
use nsh_core::{
    desktop::{QuitMode, TitleBarOptions, TitleBarStyle, WindowAttributes},
    element::desktop::{set_quit_mode, window as desktop_window},
    geometry::Points,
    prelude::*,
};

pub use i18n::{LanguageOption, set_use_system_language};
pub use icons::APP_ICON_SVG;
pub use projects::{set_confirm_exit, set_host_window_visible};
pub use services::{WorkspaceShellState, inspect_shell_state, set_app_services};
pub use store::mcp::set_mcp_factory;
pub use store::{AppScreen, BottomTab, FileEntry, LeftToolTab, RightPanelTab, WelcomeTab};
pub use theme::display::InterfaceScale;

/// NSH 原生模块注册入口（供桌面宿主或 `nsh` CLI 打包使用）。
#[native_module("open-deveco/ui")]
fn native(registry: &mut Registry) {
    registry.register::<App>();
}

/// Open-DevEco 跨平台根组件，显式声明 NSH 桌面主窗口，默认进入欢迎页。
#[component]
pub fn App() -> impl IntoElement {
    // When WorkspaceId(0) renders inside the platform host root window (Linux),
    // nsh-core's QuitMode::LastWindowClosed does not count ROOT_ID as a user
    // window, so closing the first sub-window (e.g. Settings) would otherwise
    // quit the entire app. Use Explicit mode there and quit when the main
    // project window closes.
    if projects::host_window_visible() {
        set_quit_mode(QuitMode::Explicit);
    } else {
        set_quit_mode(QuitMode::LastWindowClosed);
    }
    if projects::confirm_exit_enabled() {
        nsh_core::element::desktop::on_quit_request(projects::request_exit_confirm);
    }
    nsh_core::element::desktop::on_app_quit(|| async {
        store::shutdown_tool_installs();
        projects::save_all();
    });
    projects::desktop()
}

fn project_window(
    id: String,
    title: impl IntoReactive<String>,
) -> nsh_core::element::desktop::Window {
    let mut title_bar = TitleBarOptions::default();
    title_bar.style = TitleBarStyle::Hidden;
    title_bar.height = Some(Points(34.0));

    let mut attrs = WindowAttributes::default();
    attrs.title_bar = Some(title_bar);
    attrs.min_size = Some(Some(size(Points(460.0), Points(360.0))));
    if projects::confirm_exit_enabled() {
        attrs.close_on_press = Some(false);
    }

    desktop_window()
        .id(id)
        .title(title)
        .default_size(size(px(1160.0), px(740.0)))
        .attributes(attrs)
}

/// Application commands remain available while typing in an editor, but
/// must never reach the workspace behind a modal input.
fn bind_main_shortcut(key: &str, run: impl Fn() + 'static) {
    // An app binding consumes the key before the focused view sees it,
    // even if the callback is blocked by the settings dialog.
    if workbench::recording() {
        return;
    }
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

fn initialize_ui() {
    plugins::initialize();
    theme::initialize();
    highlighter::register_ide_languages();
    i18n::init_i18n(store::ui_language());
    store::check_arkdown_version_on_startup();
}

/// Render the welcome screen and workbench inside a host-owned surface.
/// Child windows follow the capabilities of the NSH host.
pub fn embedded_app(
    services: open_deveco_core::CoreResult<open_deveco_core::AppServices>,
) -> impl IntoElement {
    match services {
        Ok(services) => {
            set_app_services(services);
            initialize_ui();
            // A host-owned surface outlives its last tool window. NSH must
            // not terminate the Ability when the project wizard is dismissed.
            set_quit_mode(QuitMode::Explicit);
            nsh_core::element::desktop::on_app_quit(|| async {
                store::shutdown_tool_installs();
                store::session::save();
            });
            shell().into_element()
        }
        Err(error) => {
            i18n::init_i18n(store::ui_language());
            controls::viewport::surface()
                .p_4()
                .child(text(nsh_core::t!("status.host_error")))
                .child(text(error.to_string()))
                .into_element()
        }
    }
}

fn root_content() -> impl IntoElement {
    store::discover_devices(services::app_services().device, false);
    store::emulator::refresh(false);
    let _emulator_poll = set_interval(std::time::Duration::from_millis(400), store::emulator::poll);
    let _plugin_poll = set_interval(
        std::time::Duration::from_millis(100),
        crate::plugins::poll_host_events,
    );
    app_menu::install();
    maintenance::start();
    shell()
}

fn shell() -> impl IntoElement {
    crate::modals::provide_escape_scope();
    store::notices::start_clock();
    maintenance::start_monitor();
    // On Workspace, `poll_runtime_streams` already polls OHPM streams every
    // 120ms; only poll here on the Welcome screen to avoid duplicate polling.
    let _ohpm_poll = set_interval(std::time::Duration::from_millis(120), || {
        if store::current_screen() != store::AppScreen::Workspace {
            store::poll_ohpm_streams();
        }
    });
    let inline = !os().is_desktop() || idiom() == nsh_core::platform::Idiom::Terminal;
    if inline {
        provide_context(windows::InlineHost);
    }
    controls::viewport::surface().child(
        view()
            .test_id("usable-shell")
            .relative()
            .flex_1()
            .w_full()
            .h_full()
            .min_w(px(0.0))
            .min_h(px(0.0))
            .bg(move || theme().background)
            .can_drop(crate::editor::group_tabs::accepts_tab)
            .on_drop(crate::editor::group_tabs::detach_drop)
            .child(theme::display::attach())
            .child(
                windows::project_page()
                    .child(when(
                        move || store::current_screen() == AppScreen::Welcome,
                        || {
                            workbench::bind(true);
                            welcome::welcome_screen()
                        },
                    ))
                    .child(when(
                        move || store::current_screen() == AppScreen::Workspace,
                        workspace::workspace_shell,
                    )),
            )
            .child(projects::open_prompt())
            .child(projects::trust_prompt())
            .child(windows::tool_update::prompt())
            .child(welcome::recent::dialog())
            .child(welcome::samples::window())
            .child(modals::new_project_modal())
            .child(modals::folders::window())
            .child(modals::clone_repo_modal())
            .child(windows::attach::window())
            .child(windows::launch::window())
            .children(windows::layouts::windows())
            .child(windows::debug_targets::windows())
            .child(windows::breakpoints::window())
            .child(windows::evaluate::dialog())
            .child(windows::debug_values::dialog())
            .child(windows::debug_threads::dialog())
            .child(windows::signing::structure())
            .child(windows::signing::wizard())
            .child(windows::signing::release_window())
            .child(windows::signing::upload())
            .child(windows::resources::table_window())
            .child(windows::resources::layered_icon_window())
            .child(windows::resources::convert_window())
            .child(when(
                move || inline || store::current_screen() == AppScreen::Welcome,
                windows::ohpm_window,
            ))
            .child(panels::kit::partners_window())
            .child(windows::device_window())
            .child(windows::wireless::dialog())
            .child(windows::troubleshoot::dialog())
            .child(windows::settings_window())
            .child(panels::search::window())
            .child(panels::search::scope_window())
            .child(tips::window())
            .child(maintenance::notice_window())
            .child(maintenance::about_window())
            .child(maintenance::snapshot_window())
            .child(maintenance::survey_window())
            .child(plugins::diagnosis_window())
            .child(windows::settings::mcp::approval_window())
            .child(windows::configurations::window())
            .child(windows::test_configuration::window())
            .child(windows::scaffold::module_window())
            .child(windows::scaffold::source_window())
            .child(windows::scaffold::file_window())
            .child(windows::transfer::window())
            .child(windows::transfer::conflict_window())
            .child(welcome::help_window())
            .child(plugins::vcs::merge::window())
            .child(plugins::plugin_window())
            .child(plugins::template_wizard::window())
            .child(notices::stack()),
    )
}

#[cfg(test)]
mod tests {
    use nsh_engine::{EngineConfig, Points, Root, Size};
    use nsh_testing::Headless;
    use std::path::PathBuf;
    use std::sync::Arc;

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
        let mut config = EngineConfig::new(Root::of::<App>());
        config.environment.os = nsh_core::platform::Os::MacOs;
        let mut app = Headless::start(config).expect("start desktop welcome");
        app.wait_for("Open-DevEco")?;
        app.wait_for("暂无项目")?;

        app.press("自定义")?;
        app.wait_for("外观与主题")?;

        app.press("id:welcome.plugins")?;
        app.wait_for("插件市场")?;
        app.wait_for("已安装")?;
        assert_eq!(app.window_ids()?, ["main"]);
        app.press("诊断")?;
        app.wait_for("语言服务 (LSP)")?;

        app.press("学习")?;
        app.wait_for("id:learn.samples")?;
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
        app.press("取消")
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
        app.press("id:welcome.new_project")?;
        app.wait_for("选择项目模板")?;
        app.press("下一步")?;
        app.wait_for("配置项目")?;
        app.press_key("mod+o")?;
        assert_eq!(app.screen().file_requests().len(), 1);
        app.press_key("mod+,")?;
        assert_eq!(app.window_ids()?, ["main", "open-deveco-new-project"]);
        app.press_key("escape")?;
        assert_eq!(app.window_ids()?, ["main"]);
        app.press("id:welcome.new_project")?;
        app.wait_for("选择项目模板")?;
        app.press("取消")?;
        app.press("id:welcome.clone_repo")?;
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
        app.press("id:menu.sdk_manager")?;
        app.wait_for("SDK 来源与安装目录")?;
        app.press("取消")?;
        app.press("id:customize.all_settings")?;
        app.wait_for("主题配色")?;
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

    #[component]
    fn TypingHighlightProbe() -> impl IntoElement {
        let mut services = crate::services::app_services();
        services.syntax = Arc::new(open_deveco_syntax::SyntaxManager::new(
            services.plugins.clone(),
        ));
        crate::services::set_app_services(services);
        crate::highlighter::register_ide_languages();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::LanguageOption::ZhCn);
        crate::plugins::initialize();
        crate::store::seed_plugin_editor_arkts(
            "import { common } from \"@kit.AbilityKit\";\nimport { KeyboardAvoidMode } from \"@kit.ArkUI\";\n",
        );
        view().size_full().child(crate::editor::editor_pane())
    }

    #[test]
    fn editor_highlights_newly_typed_import_line() -> Result<(), String> {
        let mut app = Headless::start(EngineConfig {
            viewport: Size::new(Points(800.0), Points(400.0)),
            ..EngineConfig::new(Root::of::<TypingHighlightProbe>())
        })
        .map_err(|e| e.to_string())?;
        app.wait_for("text:/KeyboardAvoidMode/")
            .map_err(|e| e.to_string())?;
        let editor_label = "label:代码编辑器";
        app.type_text(editor_label, "").map_err(|e| e.to_string())?;
        app.press_key("ctrl+home").map_err(|e| e.to_string())?;
        let inserted = "import { AbilityResult } from '@ohos.app.ability.common';\n";
        for ch in inserted.chars() {
            let mut buf = [0u8; 4];
            app.type_text(editor_label, ch.encode_utf8(&mut buf))
                .map_err(|e| e.to_string())?;
        }
        app.wait_for("text:/AbilityResult/")
            .map_err(|e| e.to_string())?;
        let mut result = String::new();
        for _ in 0..40 {
            std::thread::sleep(std::time::Duration::from_millis(50));
            app.settle();
            let new_import = app.screen().span_style("text:import >> nth=0");
            let old_import = app.screen().span_style("text:import >> nth=1");
            let symbol = app.screen().span_style("text:AbilityResult");
            let reference = app.screen().span_style("text:KeyboardAvoidMode");
            if let (Ok(new_import), Ok(old_import), Ok(symbol), Ok(reference)) =
                (new_import, old_import, symbol, reference)
            {
                result = format!(
                    "new_import={:?} old_import={:?} symbol={:?} reference={:?}",
                    new_import.color, old_import.color, symbol.color, reference.color
                );
                if new_import.color == old_import.color
                    && symbol.color == reference.color
                    && new_import.color != symbol.color
                {
                    return Ok(());
                }
            }
        }
        Err(format!("newly typed line not highlighted: {result}"))
    }

    #[test]
    fn welcome_action_buttons_open_new_project_and_clone_repo_modals() -> Result<(), String> {
        let mut app = start_headless();
        app.wait_for("Open-DevEco")?;

        app.press("id:welcome.quick.new")?;
        app.wait_for("创建项目")?;
        app.press("取消")?;

        app.press("id:welcome.quick.clone")?;
        app.wait_for("从 Git 仓库克隆")?;
        app.press("取消")?;
        Ok(())
    }

    /// Real-filesystem project service used by the async restore tests so the
    /// background loader can read files, restore sessions and report watches.
    #[derive(Default)]
    struct AsyncRestoreProject {
        sessions: std::sync::Mutex<
            std::collections::HashMap<PathBuf, open_deveco_core::WorkspaceSession>,
        >,
        changes: std::sync::Mutex<Option<Vec<PathBuf>>>,
    }

    impl AsyncRestoreProject {
        fn key(root: &std::path::Path) -> PathBuf {
            open_deveco_core::path::normalize_workspace_path(root)
        }

        fn set_session(&self, root: &std::path::Path, session: open_deveco_core::WorkspaceSession) {
            self.sessions
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .insert(Self::key(root), session);
        }

        fn set_changes(&self, paths: Vec<PathBuf>) {
            *self.changes.lock().unwrap_or_else(|e| e.into_inner()) = Some(paths);
        }
    }

    impl open_deveco_core::ProjectService for AsyncRestoreProject {
        fn name(&self) -> &'static str {
            "async-restore-test-project"
        }

        fn detect_project(
            &self,
            root: &std::path::Path,
        ) -> open_deveco_core::CoreResult<open_deveco_core::ProjectInfo> {
            Ok(open_deveco_core::ProjectInfo {
                arkui_x: None,
                name: root
                    .file_name()
                    .and_then(|name| name.to_str())
                    .unwrap_or("restore-test")
                    .to_owned(),
                root: root.to_path_buf(),
                bundle_name: None,
                modules: Vec::new(),
                products: Vec::new(),
                build_modes: Vec::new(),
            })
        }

        fn list_recent_projects(
            &self,
        ) -> open_deveco_core::CoreResult<Vec<open_deveco_core::RecentProjectRecord>> {
            Ok(Vec::new())
        }

        fn save_recent_project(
            &self,
            _: &open_deveco_core::ProjectInfo,
        ) -> open_deveco_core::CoreResult<()> {
            Ok(())
        }

        fn list_project_files(
            &self,
            root: &std::path::Path,
        ) -> open_deveco_core::CoreResult<Vec<open_deveco_core::ProjectTreeItem>> {
            fn visit(
                root: &std::path::Path,
                dir: &std::path::Path,
                out: &mut Vec<open_deveco_core::ProjectTreeItem>,
            ) -> std::io::Result<()> {
                let mut entries = std::fs::read_dir(dir)?.collect::<std::io::Result<Vec<_>>>()?;
                entries.sort_by_key(|entry| entry.file_name());
                for entry in entries {
                    let path = entry.path();
                    let Ok(rel) = path.strip_prefix(root) else {
                        continue;
                    };
                    let rel = rel.to_string_lossy().replace('\\', "/");
                    let parent = rel.rsplit_once('/').map(|(parent, _)| parent.to_owned());
                    let is_dir = entry.file_type().is_ok_and(|kind| kind.is_dir());
                    out.push(open_deveco_core::ProjectTreeItem {
                        relative_path: rel.clone(),
                        name: entry.file_name().to_string_lossy().into_owned(),
                        parent_relative_path: parent,
                        depth: rel.matches('/').count(),
                        is_dir,
                        language: None,
                        directory_role: None,
                        module_kind: None,
                        modified_ms: None,
                    });
                    if is_dir {
                        visit(root, &path, out)?;
                    }
                }
                Ok(())
            }
            let mut items = Vec::new();
            visit(root, root, &mut items)
                .map_err(|error| open_deveco_core::CoreError::Internal(error.to_string()))?;
            Ok(items)
        }

        fn read_project_file(
            &self,
            path: &std::path::Path,
        ) -> open_deveco_core::CoreResult<String> {
            std::fs::read_to_string(path)
                .map_err(|error| open_deveco_core::CoreError::Internal(error.to_string()))
        }

        fn write_project_file(
            &self,
            path: &std::path::Path,
            content: &str,
        ) -> open_deveco_core::CoreResult<()> {
            std::fs::write(path, content)
                .map_err(|error| open_deveco_core::CoreError::Internal(error.to_string()))
        }

        fn rename_project_file(
            &self,
            old_path: &std::path::Path,
            new_path: &std::path::Path,
        ) -> open_deveco_core::CoreResult<()> {
            std::fs::rename(old_path, new_path)
                .map_err(|error| open_deveco_core::CoreError::Internal(error.to_string()))
        }

        fn create_project_entry(
            &self,
            root: &std::path::Path,
            relative_path: &std::path::Path,
            is_dir: bool,
        ) -> open_deveco_core::CoreResult<()> {
            let path = root.join(relative_path);
            let result = if is_dir {
                std::fs::create_dir_all(path)
            } else {
                std::fs::write(path, "")
            };
            result.map_err(|error| open_deveco_core::CoreError::Internal(error.to_string()))
        }

        fn delete_project_entry(
            &self,
            root: &std::path::Path,
            relative_path: &std::path::Path,
        ) -> open_deveco_core::CoreResult<()> {
            let path = root.join(relative_path);
            let result = if path.is_dir() {
                std::fs::remove_dir_all(path)
            } else {
                std::fs::remove_file(path)
            };
            result.map_err(|error| open_deveco_core::CoreError::Internal(error.to_string()))
        }

        fn index_resources(
            &self,
            _: &std::path::Path,
        ) -> open_deveco_core::CoreResult<Vec<open_deveco_core::ResourceEntry>> {
            Ok(Vec::new())
        }

        fn extract_outline(
            &self,
            _: &std::path::Path,
            _: &str,
        ) -> open_deveco_core::CoreResult<Vec<open_deveco_core::OutlineSymbol>> {
            Ok(Vec::new())
        }

        fn load_toolchain_settings(
            &self,
        ) -> open_deveco_core::CoreResult<open_deveco_core::ToolchainSettings> {
            Ok(Default::default())
        }

        fn save_toolchain_settings(
            &self,
            _: &open_deveco_core::ToolchainSettings,
        ) -> open_deveco_core::CoreResult<()> {
            Ok(())
        }

        fn load_ui_locale(&self) -> open_deveco_core::CoreResult<Option<String>> {
            Ok(Some("en".to_owned()))
        }

        fn save_ui_locale(&self, _: Option<&str>) -> open_deveco_core::CoreResult<()> {
            Ok(())
        }

        fn load_log_level(&self) -> open_deveco_core::CoreResult<Option<String>> {
            Ok(None)
        }

        fn save_log_level(
            &self,
            _: open_deveco_core::LogRecordLevel,
        ) -> open_deveco_core::CoreResult<()> {
            Ok(())
        }

        fn detect_toolchain_settings(
            &self,
        ) -> open_deveco_core::CoreResult<open_deveco_core::ToolchainSettings> {
            Ok(Default::default())
        }

        fn watch_workspace(&self, _: &std::path::Path) -> open_deveco_core::CoreResult<()> {
            Ok(())
        }

        fn take_workspace_changed(&self) -> bool {
            false
        }

        fn take_workspace_changes(&self) -> Option<Vec<PathBuf>> {
            self.changes
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .take()
        }

        fn resolve_resource(
            &self,
            _: &std::path::Path,
            _: &str,
        ) -> open_deveco_core::CoreResult<Option<String>> {
            Ok(None)
        }

        fn load_workspace_session(
            &self,
            root: &std::path::Path,
        ) -> open_deveco_core::CoreResult<Option<open_deveco_core::WorkspaceSession>> {
            Ok(self
                .sessions
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .get(&Self::key(root))
                .cloned())
        }

        fn save_workspace_session(
            &self,
            root: &std::path::Path,
            session: &open_deveco_core::WorkspaceSession,
        ) -> open_deveco_core::CoreResult<()> {
            self.set_session(root, session.clone());
            Ok(())
        }

        fn save_preferences(
            &self,
            _: &open_deveco_core::IdePreferences,
        ) -> open_deveco_core::CoreResult<()> {
            Ok(())
        }
    }

    struct RestoreAppServices(open_deveco_core::AppServices);

    impl Drop for RestoreAppServices {
        fn drop(&mut self) {
            crate::services::set_app_services(self.0.clone());
        }
    }

    fn install_async_restore_project(project: Arc<AsyncRestoreProject>) -> RestoreAppServices {
        let original = crate::services::app_services();
        let mut services = crate::services::test_services();
        services.project = project;
        crate::services::set_app_services(services);
        RestoreAppServices(original)
    }

    fn restore_app(initial: PathBuf) -> Result<Headless, String> {
        set_desktop_requests(vec![(initial, 0)], || None);
        let mut config = EngineConfig::new(Root::of::<App>());
        config.environment.os = nsh_core::platform::Os::MacOs;
        config.environment.idiom = nsh_core::platform::Idiom::Desktop;
        config.viewport = Size::new(Points(1280.0), Points(820.0));
        Headless::start(config).map_err(|error| error.to_string())
    }

    #[test]
    fn async_restore_with_native_menu_finishes_without_panicking_and_detects_conflicts()
    -> Result<(), String> {
        let dir = tempfile::tempdir().map_err(|error| error.to_string())?;
        let root = open_deveco_core::path::normalize_workspace_path(dir.path());
        let src = root.join("src");
        std::fs::create_dir_all(&src).map_err(|error| error.to_string())?;
        let file = src.join("Main.ets");
        std::fs::write(&file, "main_marker\n").map_err(|error| error.to_string())?;

        let project = Arc::new(AsyncRestoreProject::default());
        let _services = install_async_restore_project(project.clone());
        let mut app = restore_app(root.clone())?;
        app.wait_for("id:trust-preview")?;
        app.press("id:trust-preview")?;

        app.wait_for("id:project-node:src/Main.ets")?;
        app.wait_for("id:editor-tab-0")?;
        app.wait_for("id:workspace-editor")?;
        let loading_timeout = std::time::Duration::from_secs(3);
        app.wait_for_gone("id:project-tree-loading", loading_timeout)?;
        app.wait_for_gone("id:editor-area-loading", loading_timeout)?;
        app.wait_for_gone("id:loading-status-indicator", loading_timeout)?;
        app.wait_for("text:/main_marker/")?;

        // The editor remains operative after restoration.
        app.type_text("label:Code Editor", "x")?;
        app.wait_for("id:tab-unsaved")?;

        // An external edit reaches the watcher refresh and raises the conflict banner.
        std::fs::write(&file, "external_marker\n").map_err(|error| error.to_string())?;
        project.set_changes(vec![file]);
        app.wait_for("id:editor-banners >> id:editor-banner.disk-conflict")
    }

    #[test]
    fn async_restore_reopens_multiple_tabs_and_switches_projects_with_native_menu()
    -> Result<(), String> {
        let dir_a = tempfile::tempdir().map_err(|error| error.to_string())?;
        let root_a = open_deveco_core::path::normalize_workspace_path(dir_a.path());
        std::fs::create_dir_all(root_a.join("src")).map_err(|error| error.to_string())?;
        std::fs::write(root_a.join("src/a.rs"), "alpha_marker\n")
            .map_err(|error| error.to_string())?;
        std::fs::write(root_a.join("src/b.rs"), "beta_marker\n")
            .map_err(|error| error.to_string())?;

        let dir_b = tempfile::tempdir().map_err(|error| error.to_string())?;
        let root_b = open_deveco_core::path::normalize_workspace_path(dir_b.path());
        std::fs::create_dir_all(root_b.join("src")).map_err(|error| error.to_string())?;
        std::fs::write(root_b.join("src/c.rs"), "gamma_marker\n")
            .map_err(|error| error.to_string())?;

        let project = Arc::new(AsyncRestoreProject::default());
        project.set_session(
            &root_a,
            open_deveco_core::WorkspaceSession {
                tabs: vec![
                    open_deveco_core::WorkspaceTab {
                        path: "src/a.rs".into(),
                        pinned: false,
                    },
                    open_deveco_core::WorkspaceTab {
                        path: "src/b.rs".into(),
                        pinned: false,
                    },
                ],
                active: Some("src/b.rs".into()),
                left: open_deveco_core::WorkspacePanel {
                    tab: "tabs.project".into(),
                    visible: true,
                    size: Some(270.),
                },
                ..Default::default()
            },
        );
        let _services = install_async_restore_project(project);
        let mut app = restore_app(root_a)?;
        app.wait_for("id:trust-preview")?;
        app.press("id:trust-preview")?;

        app.wait_for("id:project-node:src/a.rs")?;
        app.wait_for("id:project-node:src/b.rs")?;
        app.wait_for("id:editor-tab-0")?;
        app.wait_for("id:editor-tab-1")?;
        app.wait_for("text:/beta_marker/")?;
        let loading_timeout = std::time::Duration::from_secs(3);
        app.wait_for_gone("id:project-tree-loading", loading_timeout)?;
        app.wait_for_gone("id:editor-area-loading", loading_timeout)?;
        app.wait_for_gone("id:loading-status-indicator", loading_timeout)?;

        // Both restored tabs stay switchable and their buffers remain loaded.
        app.press("id:editor-tab-0")?;
        app.wait_for("text:/alpha_marker/")?;
        app.press("id:editor-tab-1")?;
        app.wait_for("text:/beta_marker/")?;

        // Switch projects through the native Open Project menu action.
        app.on_pick_paths(vec![root_b.clone()])?;
        app.press_key("mod+o")?;
        app.wait_for("This Window")?;
        app.press("This Window")?;
        app.wait_for("id:trust-preview")?;
        app.press("id:trust-preview")?;
        app.wait_for("id:project-node:src/c.rs")?;
        app.wait_for_gone("id:project-node:src/a.rs", loading_timeout)?;
        app.wait_for_gone("id:project-tree-loading", loading_timeout)?;
        app.wait_for_gone("id:editor-area-loading", loading_timeout)?;
        app.wait_for_gone("id:loading-status-indicator", loading_timeout)?;
        app.wait_for("text:/gamma_marker/")?;
        app.type_text("label:Code Editor", "x")?;
        app.wait_for("id:tab-unsaved")
    }
}
