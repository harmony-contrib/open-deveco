use super::*;
use crate::{controls, store, welcome, workspace};
use nsh_core::platform::{Os, ReservedRegion, ReservedRegionKind, ReservedRegions};
use nsh_engine::{EngineConfig, Root};
use nsh_testing::Headless;

fn init() {
    crate::theme::apply_ide_theme();
    crate::i18n::init_i18n(crate::LanguageOption::ZhCn);
}

#[component]
fn Welcome() -> impl IntoElement {
    init();
    surface().child(welcome::welcome_screen())
}

#[component]
fn Workspace() -> impl IntoElement {
    init();
    store::seed_plugin_editor();
    surface().child(workspace::workspace_shell())
}

#[component]
fn Form() -> impl IntoElement {
    init();
    surface().child(
        view()
            .flex_1()
            .relative()
            .w_full()
            .child(controls::modal_backdrop(
                "Form",
                controls::modal_shell(560.)
                    .h(px(580.))
                    .child(
                        scroll().w_full().flex_1().min_h(px(0.)).child(
                            view()
                                .w_full()
                                .flex_col()
                                .child(view().h(px(465.)).flex_shrink_0())
                                .child(controls::text_field().test_id("form-input").w_full()),
                        ),
                    )
                    .child(controls::primary_button("OK", || {}).test_id("form-ok")),
            )),
    )
}

#[component]
fn Inline() -> impl IntoElement {
    init();
    store::open_preferences();
    crate::shell()
}

#[test]
fn inline_settings_uses_the_host_insets_once() -> Result<(), String> {
    let mut app = headless(Root::of::<Inline>(), 500., Os::Android);
    app.wait_for("id:settings-search")?;
    app.type_text("id:settings-search", "a")?;
    app.set_environment("keyboard", |e| e.keyboard_height = px(300.))?;
    visible(&app, "settings-search", 500., 520.)?;
    let ok = visible(&app, "settings-ok", 500., 520.)?;
    assert!(ok.bottom() > px(490.));
    Ok(())
}

fn start(root: Root, width: f32) -> Headless {
    headless(root, width, Os::MacOs)
}

fn headless(root: Root, width: f32, os: Os) -> Headless {
    let mut config = EngineConfig::new(root);
    config.environment.os = os;
    config.viewport = Size::new(px(width), px(820.));
    config.environment.safe_area = EdgeInsets {
        top: px(44.),
        bottom: px(28.),
        left: px(24.),
        right: px(24.),
    };
    Headless::start(config).expect("start viewport harness")
}

fn layout(app: &Headless, id: &str) -> Result<Bounds<Points>, String> {
    let item = app
        .screen()
        .layout(&format!("id:{id}"))?
        .ok_or_else(|| format!("missing {id}"))?;
    assert!(!item.clipped, "{id} clipped {:?}", item.bounds);
    Ok(item.bounds)
}

fn visible(app: &Headless, id: &str, width: f32, bottom: f32) -> Result<Bounds<Points>, String> {
    let b = layout(app, id)?;
    assert!(
        b.left() >= px(24.)
            && b.right() <= px(width - 24.)
            && b.top() >= px(44.)
            && b.bottom() <= px(bottom)
            && b.size.width.0 > 0.
            && b.size.height.0 > 0.,
        "{id} {b:?} outside {width} by {bottom}"
    );
    Ok(b)
}

#[test]
fn welcome_and_fold_track_safe_geometry() -> Result<(), String> {
    let mut app = start(nsh_testing::windowed_root::<Welcome>(), 920.);
    app.wait_for("id:welcome-search")?;
    app.type_text("id:welcome-search", "a")?;
    app.set_environment("keyboard and fold", |e| {
        e.keyboard_height = px(300.);
        e.reserved_regions = ReservedRegions::new([ReservedRegion::new(
            ReservedRegionKind::Division,
            Bounds::new(Point::new(px(500.), px(0.)), Size::new(px(8.), px(820.))),
        )]);
    })?;
    for id in [
        "welcome-title",
        "welcome-search",
        "welcome.new_project",
        "welcome.open_project",
        "welcome.clone_repo",
    ] {
        assert!(visible(&app, id, 920., 520.)?.right() <= px(500.));
    }
    app.set_environment("unfold", |e| {
        e.reserved_regions = ReservedRegions::NONE;
        e.keyboard_height = px(0.);
    })?;
    assert!(layout(&app, "welcome.clone_repo")?.right() > px(800.));
    Ok(())
}

#[test]
fn workspace_follows_native_button_insets_and_fullscreen() -> Result<(), String> {
    let mut app = start(nsh_testing::windowed_root::<Workspace>(), 1150.);
    use nsh_core::{
        Command, EventKind, EventPayload,
        desktop::{DesktopCommand, WindowEvent},
    };
    app.wait_for("id:toolbar.run")?;
    let window = app
        .screen()
        .commands()
        .iter()
        .find_map(|(id, cmd)| match cmd {
            Command::Desktop(cmd) if matches!(**cmd, DesktopCommand::OpenWindow(_)) => Some(*id),
            _ => None,
        })
        .expect("desktop window");
    let report = |app: &Headless, insets| {
        app.engine().control().dispatch_event(
            window,
            EventKind::Window,
            EventPayload::Window(Box::new(WindowEvent::TitleBar(insets))),
        )
    };
    let controls = EdgeInsets {
        top: px(48.),
        left: px(82.),
        right: px(134.),
        ..Default::default()
    };
    report(&app, controls);
    app.set_environment("window controls", |e| {
        e.safe_area = EdgeInsets::default();
        e.title_bar = controls;
    })?;
    app.wait_for("id:toolbar.run")?;
    let bar = layout(&app, "workspace-toolbar")?;
    assert_eq!(bar.left(), px(82.));
    assert_eq!(bar.right(), px(1016.));
    assert!(layout(&app, "workspace-editor")?.top() >= px(48.));
    report(&app, EdgeInsets::default());
    app.set_environment("fullscreen", |e| e.title_bar = Default::default())?;
    assert_eq!(layout(&app, "workspace-toolbar")?.size.width, px(1150.));
    Ok(())
}

#[test]
fn narrow_workspace_keeps_one_side_and_restores_desktop_layout() -> Result<(), String> {
    let mut app = start(nsh_testing::windowed_root::<Workspace>(), 1150.);
    app.wait_for("预览器")?;
    app.press("预览器")?;
    app.wait_for("刷新预览")?;
    app.set_viewport(Size::new(px(490.), px(820.)))?;
    for id in [
        "toolbar.project",
        "toolbar.run",
        "toolbar.debug",
        "workspace-editor",
        "workspace-footer",
    ] {
        visible(&app, id, 490., 792.)?;
    }
    app.press("预览器")?;
    visible(&app, "workspace-right", 490., 792.)?;
    assert!(app.screen().layout("id:workspace-left")?.is_none());
    app.press("项目")?;
    visible(&app, "workspace-left", 490., 792.)?;
    assert!(app.screen().layout("id:workspace-right")?.is_none());
    app.set_viewport(Size::new(px(1150.), px(820.)))?;
    for id in ["workspace-left", "workspace-right", "workspace-editor"] {
        visible(&app, id, 1150., 792.)?;
    }
    Ok(())
}

#[test]
fn keyboard_reveals_focused_modal_input_and_keeps_footer_reachable() -> Result<(), String> {
    let mut app = start(nsh_testing::windowed_root::<Form>(), 500.);
    app.wait_for("id:form-input")?;
    app.type_text("id:form-input", "a")?;
    app.set_environment("keyboard", |e| e.keyboard_height = px(300.))?;
    assert!(
        visible(&app, "form-input", 500., 520.)?.bottom()
            <= visible(&app, "form-ok", 500., 520.)?.top()
    );
    Ok(())
}

#[cfg(feature = "terminal")]
#[test]
fn keyboard_resizes_terminal_and_editor_without_double_counting_bottom() -> Result<(), String> {
    let mut app = start(nsh_testing::windowed_root::<Workspace>(), 920.);
    app.wait_for("终端")?;
    app.press("终端")?;
    app.wait_for("id:terminal-tab-1")?;
    app.set_environment("keyboard", |e| e.keyboard_height = px(300.))?;
    let dock = visible(&app, "terminal-dock", 920., 520.)?;
    let terminal = visible(&app, "terminal-surface", 920., 520.)?;
    assert!(terminal.bottom() <= dock.bottom());
    assert!(visible(&app, "workspace-editor", 920., 520.)?.bottom() <= dock.top());
    assert_eq!(
        visible(&app, "workspace-footer", 920., 520.)?.bottom(),
        px(520.)
    );
    app.set_environment("hide keyboard", |e| e.keyboard_height = px(0.))?;
    assert_eq!(
        visible(&app, "workspace-footer", 920., 792.)?.bottom(),
        px(792.)
    );
    Ok(())
}

#[component]
fn Host() -> impl IntoElement {
    init();
    crate::shell()
}

#[test]
fn keyboard_keeps_the_project_name_and_footer_in_the_host() -> Result<(), String> {
    let mut app = headless(Root::of::<Host>(), 500., Os::Android);
    app.wait_for("id:welcome.new_project")?;
    app.press("id:welcome.new_project")?;
    app.wait_for("id:wizard-next")?;
    visible(&app, "wizard-next", 500., 792.)?;
    app.press("id:wizard-next")?;
    app.wait_for("id:wizard-name")?;
    app.type_text("id:wizard-name", "Nova")?;
    app.set_environment("keyboard", |e| e.keyboard_height = px(300.))?;
    visible(&app, "wizard-name", 500., 520.)?;
    visible(&app, "wizard-finish", 500., 520.)?;
    Ok(())
}

#[test]
fn hilog_filter_and_results_share_the_shorter_dock() -> Result<(), String> {
    let mut app = start(nsh_testing::windowed_root::<Workspace>(), 750.);
    app.wait_for("HiLog")?;
    app.press("HiLog")?;
    app.wait_for("id:hilog.query")?;
    app.type_text("id:hilog.query", "Log")?;
    app.set_environment("keyboard", |e| e.keyboard_height = px(300.))?;
    let query = visible(&app, "hilog.query", 750., 520.)?;
    let dock = visible(&app, "workspace-dock", 750., 520.)?;
    assert!(query.top() >= dock.top() && query.bottom() < dock.bottom());
    Ok(())
}
