use super::*;
use nsh_engine::{EngineConfig, Size};
use nsh_testing::Headless;
use std::time::Duration;

#[component]
fn Harness() -> impl IntoElement {
    crate::theme::apply_ide_theme();
    crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
    crate::plugins::initialize();
    seed_plugin_editor();
    state().update(|s| {
        begin(s, Some(Rerun::Sync), OutputActivation::Show);
        push_log(s, "Synced packages");
        s.output.finish(true, false, None);
        let request = configurations::request(s, open_deveco_core::BuildTask::Rebuild);
        begin(
            s,
            Some(Rerun::Task(Arc::new(request))),
            OutputActivation::Show,
        );
        let report = BuildReport {
            task_timings: vec![
                BuildTaskTiming {
                    task: "CompileArkTS".into(),
                    elapsed_ms: 84,
                    ..Default::default()
                },
                BuildTaskTiming {
                    task: "worker".into(),
                    nested: true,
                    ..Default::default()
                },
            ],
            elapsed_ms: 2040,
            diagnostics: [DiagnosticSeverity::Error, DiagnosticSeverity::Warning]
                .into_iter()
                .enumerate()
                .map(|(i, severity)| Diagnostic {
                    severity,
                    file: "active.ets".into(),
                    line: i as u32 + 1,
                    column: 3,
                    message: format!("Message {i}"),
                    range: None,
                    code: None,
                })
                .collect(),
            logs: vec!["CompileArkTS".into(), "ERROR: failed".into()],
            ..Default::default()
        };
        s.output.finish(false, false, Some(&report));
        s.analysis.record(&report);
    });
    view()
        .flex_col()
        .w_full()
        .h_full()
        .child(crate::panels::logs_panel())
        .child(text(status_message))
        .child(crate::controls::floating_context_menu_layer())
}

fn start() -> Headless {
    let mut cfg = EngineConfig::new(nsh_testing::windowed_root::<Harness>());
    cfg.environment.os = nsh_core::platform::Os::MacOs;
    cfg.viewport = Size::new(px(990.), px(360.));
    Headless::start(cfg).unwrap()
}

#[test]
fn build_tabs_keep_separate_output_and_analyzer_history() -> Result<(), String> {
    let mut app = start();
    app.wait_for("id:build-task-0")?;
    assert!(app.screen().layout("id:build-task-1")?.is_none());
    app.press("id:build-tab-toolbar.sync")?;
    app.wait_for("Synced packages")?;
    app.press("id:build-tab-analysis.output")?;
    app.press("id:build-copy")?;
    assert_eq!(
        app.screen().clipboard(),
        Some("CompileArkTS\nERROR: failed")
    );
    app.press("id:build-filter")?;
    app.type_text("id:build-filter-field", "error")?;
    app.press("id:build-copy")?;
    assert_eq!(app.screen().clipboard(), Some("ERROR: failed"));
    app.press("id:build-clear")?;
    app.press("id:build-tab-toolbar.sync")?;
    app.wait_for("Synced packages")?;
    app.press("id:close-toolbar.sync")?;
    app.wait_for("id:build-task-0")?;
    app.press("id:build-analyzer-open")?;
    app.wait_for("id:build-analysis")?;
    app.press("id:close-analysis.build")?;
    app.wait_for("id:build-task-0")
}

#[test]
fn tree_filters_and_problem_navigation_follow_visible_rows() -> Result<(), String> {
    let mut app = start();
    app.wait_for("id:build-issue-1")?;
    app.press("id:build-collapse")?;
    app.wait_for_gone("id:build-issue-1", Duration::from_secs(1))?;
    app.press("id:build-expand")?;
    app.wait_for("id:build-issue-1")?;
    app.press("id:build-previous")?;
    app.wait_for("id:build-output-list >> active.ets:2:3")?;
    assert!(app.screen().selected("id:build-issue-1")?);
    app.press("id:build-next")?;
    app.wait_for("id:build-output-list >> active.ets:1:3")?;
    assert!(app.screen().selected("id:build-issue-0")?);
    app.press("id:build-warnings")?;
    app.wait_for_gone("id:build-issue-1", Duration::from_secs(1))?;
    app.press("id:build-previous")?;
    app.wait_for("id:build-output-list >> active.ets:1:3")?;
    assert!(app.screen().selected("id:build-issue-0")?);
    app.press("id:build-task-0")?;
    app.wait_until("id:build-task-0 selected", Duration::from_secs(5), |s| {
        s.selected("id:build-task-0") == Ok(true)
    })?;
    app.wait_for_gone(
        "id:build-output-list >> active.ets:1:3",
        Duration::from_secs(5),
    )?;
    app.wait_for("id:build-output-list >> CompileArkTS   84 ms")?;
    app.press("id:build-copy")?;
    let copied = app.screen().clipboard().unwrap_or_default().to_owned();
    assert!(
        copied.contains("CompileArkTS   84 ms"),
        "unexpected copied task output: {copied:?}"
    );
    Ok(())
}

#[test]
fn tree_and_console_fit_the_dock() -> Result<(), String> {
    let mut app = start();
    app.wait_for("id:build-console")?;
    for width in [990., 620., 1200.] {
        app.set_viewport(Size::new(px(width), px(330.)))?;
        let mut right = px(0.);
        for id in ["build-rerun", "build-tree", "build-console"] {
            let layout = app.screen().layout(&format!("id:{id}"))?.unwrap();
            assert!(
                !layout.clipped && layout.bounds.origin.x >= right,
                "{width} {id} {layout:?}"
            );
            right = layout.bounds.origin.x + layout.bounds.size.width;
            assert!(right <= px(width), "{width} {id} {layout:?}");
        }
    }
    app.set_viewport(Size::new(px(430.), px(320.)))?;
    app.press("id:build-toggle-tree")?;
    app.wait_for("id:build-wrap")?;
    app.press("id:build-wrap")?;
    app.press("id:build-end")?;
    assert!(!app.screen().layout("id:build-copy")?.unwrap().clipped);
    Ok(())
}

#[test]
fn rerun_uses_the_selected_job_and_stop_keeps_its_output() -> Result<(), String> {
    let mut app = start();
    app.wait_for("id:build-rerun")?;
    app.press("id:build-rerun")?;
    app.wait_for("Rebuild Project")?;
    app.wait_for("id:build-stop")?;
    app.press("id:build-stop")?;
    app.wait_for("Stopping task…")?;
    app.press("id:build-tab-toolbar.sync")?;
    app.wait_for("Synced packages")?;
    assert!(!app.screen().enabled("id:build-stop")?);
    app.press("id:build-tab-analysis.output")?;
    app.wait_for("Stopping task…")
}

#[test]
fn live_output_is_bounded_and_is_never_replayed_by_a_report() {
    let mut output = Outputs::default();
    output.sync.summary = Arc::new(Summary {
        status: Status::Running,
        ..Default::default()
    });
    output.stream((0..=MAX_LINES).map(|i| i.to_string()).collect());
    let report = BuildReport {
        success: true,
        logs: vec!["duplicate".into()],
        ..Default::default()
    };
    output.finish(true, false, Some(&report));
    assert_eq!(output.sync.lines.len(), MAX_LINES);
    assert_eq!(output.sync.lines.front().unwrap().as_str(), "1");
    assert_eq!(
        output.sync.lines.back().unwrap().as_str(),
        MAX_LINES.to_string()
    );
    output.stream(vec!["new build".to_string()]);
    output.finish(false, true, None);
    assert_eq!(output.build.summary.status, Status::Cancelled);
    assert_eq!(output.sync.summary.status, Status::Success);
    assert_eq!(output.build.lines.len(), 1);
}

#[component]
fn EmptyPanel() -> impl IntoElement {
    crate::theme::apply_ide_theme();
    crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
    seed_plugin_editor();
    crate::panels::logs_panel()
}

#[test]
fn empty_analyzer_has_no_report_controls_or_phantom_build_tab() -> Result<(), String> {
    let mut cfg = EngineConfig::new(nsh_testing::windowed_root::<EmptyPanel>());
    cfg.viewport = Size::new(px(960.), px(330.));
    let mut app = Headless::start(cfg).unwrap();
    app.wait_for("id:build-analyzer-open")?;
    app.press("id:build-analyzer-open")?;
    app.wait_for("No History")?;
    assert_eq!(app.screen().count("text:Overview")?, 0);
    app.wait_for("id:analysis.import")?;
    assert!(
        app.screen()
            .layout("id:build-tab-analysis.output")?
            .is_none()
    );
    app.press("id:close-analysis.build")?;
    app.wait_for("id:build-tab-analysis.output")
}

#[test]
fn console_context_copy_does_not_write_back_into_the_log() -> Result<(), String> {
    let mut app = start();
    app.wait_for("id:build-log-text")?;
    app.right_click("id:build-log-text")?;
    app.wait_for("Copy Visible Output")?;
    app.press("Copy Visible Output")?;
    let expected = Some("CompileArkTS\nERROR: failed");
    assert_eq!(app.screen().clipboard(), expected);
    app.press("id:build-copy")?;
    assert_eq!(app.screen().clipboard(), expected);
    Ok(())
}

#[test]
fn file_group_limits_the_console_and_navigation_unfolds_matching_rows() -> Result<(), String> {
    let mut app = start();
    app.wait_for("id:build-file-0")?;
    app.press("id:build-file-0")?;
    app.press_key("left")?;
    app.wait_for_gone("id:build-issue-0", Duration::from_secs(1))?;
    app.press_key("right")?;
    app.wait_for("id:build-issue-0")?;
    app.press("id:build-copy")?;
    let copied = app.screen().clipboard().unwrap().to_owned();
    assert!(copied.contains("active.ets:1:3") && copied.contains("active.ets:2:3"));
    app.press("id:build-file-0")?;
    app.wait_for_gone("id:build-issue-0", Duration::from_secs(1))?;
    app.press("id:build-next")?;
    app.wait_for("id:build-issue-0")
}

#[test]
fn long_build_preserves_the_first_error_after_two_thousand_lines() {
    let mut batch = Outputs::default();
    batch.stream(vec!["error: first compiler diagnostic".into()]);
    batch.stream((0..3500).map(|i| i.to_string()).collect());
    assert_eq!(batch.build.lines[0], "error: first compiler diagnostic");
}

#[component]
fn FixMenuHarness() -> impl IntoElement {
    crate::theme::apply_ide_theme();
    crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
    crate::plugins::initialize();
    seed_plugin_editor();
    state().update(|s| {
        begin(s, Some(Rerun::Sync), OutputActivation::Show);
        push_log(s, "Synced packages");
        s.output.finish(true, false, None);
        let request = configurations::request(s, open_deveco_core::BuildTask::Rebuild);
        begin(
            s,
            Some(Rerun::Task(Arc::new(request))),
            OutputActivation::Show,
        );
        push_log(s, "ERROR active.ets:1:3 Message 0");
        let report = BuildReport {
            task_timings: vec![BuildTaskTiming {
                task: "CompileArkTS".into(),
                elapsed_ms: 84,
                ..Default::default()
            }],
            elapsed_ms: 120,
            diagnostics: vec![Diagnostic {
                severity: DiagnosticSeverity::Error,
                file: "active.ets".into(),
                line: 1,
                column: 3,
                message: "Message 0".into(),
                range: None,
                code: Some("arkts-1234".into()),
            }],
            logs: vec!["ERROR active.ets:1:3 Message 0".into()],
            ..Default::default()
        };
        s.output.finish(false, false, Some(&report));
        s.analysis.record(&report);
    });
    view()
        .flex_col()
        .w_full()
        .h_full()
        .child(crate::panels::logs_panel())
        .child(crate::controls::floating_context_menu_layer())
}

fn start_fix_menu() -> Headless {
    let mut cfg = EngineConfig::new(nsh_testing::windowed_root::<FixMenuHarness>());
    cfg.environment.os = nsh_core::platform::Os::MacOs;
    cfg.viewport = Size::new(px(990.), px(360.));
    Headless::start(cfg).unwrap()
}

#[test]
fn build_issue_context_menu_offers_ai_fix_and_error_code_search() -> Result<(), String> {
    let mut app = start_fix_menu();
    app.wait_for("id:build-issue-0")?;
    app.right_click("id:build-issue-0")?;
    app.wait_for("AI Fix")?;
    app.wait_for("Search Error Code")?;
    Ok(())
}

#[test]
fn build_console_error_line_context_menu_offers_ai_fix_and_error_code_search() -> Result<(), String>
{
    let mut app = start_fix_menu();
    app.wait_for("id:build-log-text")?;
    app.right_click("id:build-output-list >> ERROR active.ets:1:3 Message 0 >> nth=0")?;
    app.wait_for("AI Fix")?;
    app.wait_for("Search Error Code")?;
    Ok(())
}

#[component]
fn SyncHarness() -> impl IntoElement {
    crate::theme::apply_ide_theme();
    crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
    seed_plugin_editor();
    use open_deveco_core::{
        BuildSyncAction, BuildSyncFailure, BuildSyncLocation, BuildSyncPhase, BuildSyncPhaseKind,
        BuildSyncRepair, BuildSyncReport, BuildSyncStatus,
    };
    state().update(|s| {
        begin(s, Some(Rerun::Sync), OutputActivation::Show);
        let profile = BuildSyncLocation {
            file: "build-profile.json5".into(),
            line: 12,
            column: 4,
        };
        let module_profile = BuildSyncLocation {
            file: "entry/build-profile.json5".into(),
            line: 3,
            column: 1,
        };
        let report = BuildReport {
            success: false,
            elapsed_ms: 120,
            logs: vec!["ERROR: signingConfig 'debug' is missing profile".into()],
            diagnostics: vec![Diagnostic {
                severity: DiagnosticSeverity::Error,
                file: "entry/src/Main.ets".into(),
                line: 4,
                column: 1,
                message: "signingConfig 'debug' is missing profile".into(),
                range: None,
                code: None,
            }],
            sync: Some(BuildSyncReport {
                message: "signingConfig 'debug' is missing profile".into(),
                phases: vec![
                    BuildSyncPhase {
                        id: "ohpm-install".into(),
                        kind: BuildSyncPhaseKind::OhpmInstall,
                        status: BuildSyncStatus::Success,
                        elapsed_ms: 20,
                        ..Default::default()
                    },
                    BuildSyncPhase {
                        id: "hvigor-init".into(),
                        kind: BuildSyncPhaseKind::HvigorCheck,
                        status: BuildSyncStatus::Failed,
                        elapsed_ms: 100,
                        detail: "signingConfig 'debug' is missing profile".into(),
                        failure: Some(BuildSyncFailure::SigningMissing),
                        location: Some(profile.clone()),
                        repairs: vec![
                            BuildSyncAction {
                                kind: BuildSyncRepair::ConfigureSigning,
                                module: String::new(),
                                location: None,
                            },
                            BuildSyncAction {
                                kind: BuildSyncRepair::OpenBuildProfile,
                                module: String::new(),
                                location: Some(profile),
                            },
                        ],
                        children: vec![BuildSyncPhase {
                            id: "module-entry".into(),
                            kind: BuildSyncPhaseKind::ModuleSync,
                            module: "entry".into(),
                            status: BuildSyncStatus::Failed,
                            elapsed_ms: 80,
                            detail: "missing signing profile".into(),
                            failure: Some(BuildSyncFailure::SigningMissing),
                            location: Some(module_profile.clone()),
                            repairs: vec![BuildSyncAction {
                                kind: BuildSyncRepair::OpenModuleBuildProfile,
                                module: "entry".into(),
                                location: Some(module_profile),
                            }],
                            ..Default::default()
                        }],
                        ..Default::default()
                    },
                ],
            }),
            ..Default::default()
        };
        s.output.finish(false, false, Some(&report));
    });
    view()
        .flex_col()
        .w_full()
        .h_full()
        .child(crate::panels::logs_panel())
        .child(crate::controls::floating_context_menu_layer())
}

#[test]
fn sync_tree_shows_real_phase_status_repairs_and_filters() -> Result<(), String> {
    let mut cfg = EngineConfig::new(nsh_testing::windowed_root::<SyncHarness>());
    cfg.environment.os = nsh_core::platform::Os::MacOs;
    cfg.viewport = Size::new(px(1080.), px(420.));
    let mut app = Headless::start(cfg).unwrap();
    app.wait_for("id:build-sync-toolbar")?;
    app.wait_for("id:build-sync-0")?;
    app.wait_for("id:build-sync-1")?;
    app.wait_for("id:build-sync-2")?;
    app.wait_for("id:build-sync-module")?;
    app.wait_for("id:build-sync-repair-configure-signing")?;
    app.wait_for("id:build-sync-location")?;
    app.wait_for("id:build-repair-configure-signing")?;
    app.wait_for("id:build-location")?;
    app.wait_for("Signing configuration is incomplete")?;
    app.press("id:build-issues-only")?;
    app.wait_for_gone("id:build-sync-0", Duration::from_secs(1))?;
    app.wait_for("id:build-sync-1")?;
    app.press("id:build-sync-2")?;
    app.wait_for("id:build-repair-open-module-build-profile")?;
    app.wait_for("id:build-sync-detail")?;
    Ok(())
}

#[component]
fn GroupedHarness() -> impl IntoElement {
    crate::projects::test_scope();
    crate::theme::apply_ide_theme();
    crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
    crate::plugins::initialize();
    seed_plugin_editor();
    state().update(|s| {
        begin(s, Some(Rerun::Sync), OutputActivation::Show);
        push_log(s, "Synced packages");
        s.output.finish(true, false, None);
        begin(s, None, OutputActivation::Show);
        s.output.finish(false, false, None);
    });
    crate::store::dock::Tool::Bottom(crate::store::BottomTab::BuildOutput)
        .set_mode(crate::store::dock::Mode::Dock);
    let mut keys = open_deveco_core::KeymapSettings::default();
    keys.overrides
        .entry(keys.preset)
        .or_default()
        .insert("window.group_tabs".into(), "ctrl+alt+g".into());
    crate::workbench::apply_keymap(keys);
    crate::workbench::bind(false);
    view()
        .flex_col()
        .w_full()
        .h_full()
        .child(
            text(move || {
                format!(
                    "grouped={} selected={:?} tabs={} terminal={}",
                    crate::store::dock::tabs_grouped(crate::store::dock::Tool::Bottom(
                        crate::store::BottomTab::BuildOutput
                    )),
                    super::selected(),
                    super::tab_count(),
                    crate::store::dock::tabs_grouped(crate::store::dock::Tool::Bottom(
                        crate::store::BottomTab::Terminal
                    )),
                )
            })
            .test_id("build-group-state"),
        )
        .child(crate::panels::logs_panel())
}

#[test]
fn grouped_build_tabs_keep_selection_switch_escape_and_close_without_touching_other_tools()
-> Result<(), String> {
    let mut cfg = EngineConfig::new(nsh_testing::windowed_root::<GroupedHarness>());
    cfg.environment.os = nsh_core::platform::Os::MacOs;
    cfg.viewport = Size::new(px(1080.), px(420.));
    let mut app = Headless::start(cfg).unwrap();
    app.wait_for("id:build-group-state")?;
    app.wait_for("grouped=false selected=Build tabs=2 terminal=false")?;
    app.wait_for("id:build-tab-toolbar.sync")?;
    app.wait_for("id:build-tab-analysis.output")?;

    app.press_key("ctrl+alt+g")?;
    app.wait_for("id:build.tabs.group")?;
    app.wait_for_gone("id:build-tab-toolbar.sync", Duration::from_secs(1))?;
    app.wait_for("grouped=true selected=Build tabs=2 terminal=false")?;

    app.press("id:build.tabs.group")?;
    app.wait_for("id:build.tabs.group.item-sync")?;
    app.wait_for("id:build.tabs.group.item-build")?;
    app.press_key("escape")?;
    app.wait_for_gone("id:build.tabs.group.item-sync", Duration::from_secs(1))?;
    app.wait_for("grouped=true selected=Build tabs=2 terminal=false")?;

    app.press_key("enter")?;
    app.wait_for("id:build.tabs.group.item-sync")?;
    app.press_key("enter")?;
    app.wait_for("grouped=true selected=Sync tabs=2 terminal=false")?;
    app.wait_for_gone("id:build.tabs.group.item-sync", Duration::from_secs(1))?;

    app.press_key("enter")?;
    app.wait_for("id:build.tabs.group.item-sync")?;
    app.press_key("down")?;
    app.press_key("enter")?;
    app.wait_for("grouped=true selected=Build tabs=2 terminal=false")?;

    app.press("id:build.tabs.group")?;
    app.wait_for("id:build.tabs.group.close-sync")?;
    app.press("id:build.tabs.group.close-sync")?;
    app.wait_for("grouped=true selected=Build tabs=1 terminal=false")?;
    app.wait_for_gone("id:build.tabs.group.close-sync", Duration::from_secs(1))?;
    app.wait_for("id:build.tabs.group")?;
    Ok(())
}

#[component]
fn SelectTabHarness() -> impl IntoElement {
    crate::projects::test_scope();
    crate::theme::apply_ide_theme();
    crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
    crate::plugins::initialize();
    seed_plugin_editor();
    state().update(|s| {
        begin(s, Some(Rerun::Sync), OutputActivation::Show);
        s.output.finish(true, false, None);
        begin(s, None, OutputActivation::Show);
        s.output.finish(false, false, None);
    });
    crate::store::dock::Tool::Bottom(crate::store::BottomTab::BuildOutput)
        .set_mode(crate::store::dock::Mode::Dock);
    crate::workbench::apply_keymap(Default::default());
    crate::workbench::bind(false);
    view()
        .flex_col()
        .w_full()
        .h_full()
        .child(
            text(move || {
                format!(
                    "selected={:?} tabs={} can={} editor={:?} file={:?} tool={}",
                    super::selected(),
                    super::tab_count(),
                    crate::store::dock::menu_state().can_select_tabs,
                    crate::store::open_tabs(),
                    crate::store::active_file_index(),
                    crate::store::dock::active_tool().map_or("none", |tool| tool.key()),
                )
            })
            .test_id("build-select-state"),
        )
        .child(crate::panels::logs_panel())
}

#[test]
fn active_tool_tab_shortcuts_cycle_visible_build_tabs_and_disable_for_one_tab() -> Result<(), String>
{
    let mut cfg = EngineConfig::new(nsh_testing::windowed_root::<SelectTabHarness>());
    cfg.environment.os = nsh_core::platform::Os::MacOs;
    cfg.environment.idiom = nsh_core::platform::Idiom::Desktop;
    cfg.viewport = Size::new(px(1080.), px(420.));
    let mut app = Headless::start(cfg).unwrap();
    app.wait_for("selected=Build tabs=2 can=true editor=[0, 1] file=Some(0) tool=tabs.build")?;
    app.press_key("cmd+shift+]")?;
    app.wait_for("selected=Sync tabs=2 can=true editor=[0, 1] file=Some(0) tool=tabs.build")?;
    app.press_key("cmd+shift+]")?;
    app.wait_for("selected=Build tabs=2 can=true editor=[0, 1] file=Some(0) tool=tabs.build")?;
    app.press_key("cmd+shift+[")?;
    app.wait_for("selected=Sync tabs=2 can=true editor=[0, 1] file=Some(0) tool=tabs.build")?;

    app.press("id:close-toolbar.sync")?;
    app.wait_for("selected=Build tabs=1 can=false editor=[0, 1] file=Some(0) tool=tabs.build")?;
    app.press_key("cmd+shift+]")?;
    app.press_key("cmd+shift+[")?;
    app.wait_for("selected=Build tabs=1 can=false editor=[0, 1] file=Some(0) tool=tabs.build")?;
    Ok(())
}
