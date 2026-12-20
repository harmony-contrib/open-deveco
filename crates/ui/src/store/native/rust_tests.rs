use super::*;
use crate::services::set_app_services;
use open_deveco_core::{
    AppServices, LanguageToolchainReport, LanguageToolchainService, ToolchainSettings,
};
use std::{path::Path, sync::atomic::AtomicUsize, time::Duration};

#[derive(Default)]
struct RustTool(AtomicUsize);

impl LanguageToolchainService for RustTool {
    fn name(&self) -> &'static str {
        "rust-test"
    }
    fn language(&self) -> LanguageId {
        LanguageId::Rust
    }
    fn detect_toolchain(&self, _: Option<&Path>, _: &ToolchainSettings) -> LanguageToolchainReport {
        unreachable!()
    }
    fn build_command_preview(&self, _: &Path, _: &ToolchainSettings) -> CoreResult<Vec<String>> {
        unreachable!()
    }
    fn run(
        &self,
        action: LanguageBuildAction,
        job: &mut LanguageBuildRequest<'_>,
    ) -> CoreResult<LanguageBuildReport> {
        assert_eq!(action, LanguageBuildAction::Test);
        assert_eq!(job.root, Path::new("demo/native"));
        if self.0.fetch_add(1, Ordering::Relaxed) > 0 {
            (job.output)("test result: ok. 1 passed".into());
            return Ok(LanguageBuildReport {
                success: true,
                ..Default::default()
            });
        }
        (job.output)("test result: FAILED. 1 failed".into());
        Ok(LanguageBuildReport {
            diagnostics: vec![Diagnostic {
                file: job.root.join("src/lib.rs"),
                line: 3,
                column: 5,
                severity: DiagnosticSeverity::Error,
                message: "tests::addition panicked".into(),
                code: Some("rust-test".into()),
                range: None,
            }],
            ..Default::default()
        })
    }
}

struct Restore(AppServices);
impl Drop for Restore {
    fn drop(&mut self) {
        set_app_services(self.0.clone());
    }
}

#[component]
fn RustTestPanel() -> impl IntoElement {
    crate::theme::apply_ide_theme();
    crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
    crate::plugins::initialize();
    seed_plugin_editor();
    state().update(|s| {
        s.project.root = "demo".into();
        for (file, name) in s
            .files
            .iter_mut()
            .zip(["native/Cargo.toml", "native/src/lib.rs"])
        {
            file.full_path = s.project.root.join(name);
            file.path = name.into();
        }
        s.files[1].language = LanguageId::Rust;
        s.files[1].dirty = true;
        s.files[1].content = Some("#[test]\nfn addition() {\n    panic!();\n}".into());
        s.native_projects = index(&s.files);
    });
    let project = projects().remove(0);
    let (action, key) = project
        .actions()
        .find(|(a, _)| *a == LanguageBuildAction::Test)
        .unwrap();
    let _poll = set_interval(Duration::from_millis(20), poll);
    view()
        .size_full()
        .flex_col()
        .child(
            nsh_base::button()
                .on_press(move || start(&project, action))
                .child(text(crate::i18n::tr(key))),
        )
        .child(
            nsh_base::button()
                .on_press(|| state().update(|s| s.files[1].dirty = false))
                .child(text("Mark saved")),
        )
        .child(
            nsh_base::button()
                .on_press(build_output::rerun)
                .disabled(|| !build_output::can_rerun())
                .child(text("Rerun")),
        )
        .child(text(status_message))
        .child(text(|| output_logs().last().cloned().unwrap_or_default()))
        .child(
            view()
                .w_full()
                .flex_1()
                .min_h(px(0.))
                .child(crate::panels::problems_panel()),
        )
}

#[test]
fn a_discovered_cargo_test_streams_and_links_failures_and_reruns_cleanly() -> Result<(), String> {
    let _restore = Restore(app_services());
    let rust = Arc::new(RustTool::default());
    set_app_services(AppServices {
        rs: rust.clone(),
        ..crate::services::test_services()
    });
    let mut config = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<RustTestPanel>());
    config.viewport = nsh_engine::Size::new(px(1120.), px(580.));
    let mut ui = nsh_testing::Headless::start(config).unwrap();
    ui.wait_for("Run Tests on Host")?;
    ui.press("Run Tests on Host")?;
    ui.wait_for("Save your changes before running tests.")?;
    assert_eq!(rust.0.load(Ordering::Relaxed), 0);
    ui.press("Mark saved")?;
    ui.press("Run Tests on Host")?;
    ui.wait_for("test result: FAILED. 1 failed")?;
    ui.wait_for("text:tests::addition panicked")?;
    ui.press("id:inspection.problem")?;
    let location = format!(
        "{}:3:5",
        Path::new("demo")
            .join("native")
            .join("src/lib.rs")
            .display()
    );
    ui.wait_for(&format!("text:{location}"))?;
    ui.press("Rerun")?;
    ui.wait_for("test result: ok. 1 passed")?;
    assert!(!ui.shows("text:tests::addition panicked"));
    assert_eq!(rust.0.load(Ordering::Relaxed), 2);
    Ok(())
}

#[component]
fn ShortWorkspace() -> impl IntoElement {
    crate::projects::test_scope();
    crate::theme::apply_ide_theme();
    crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
    crate::plugins::initialize();
    seed_plugin_editor();
    state().update(|s| {
        s.native_projects = vec![NativeProject {
            language: LanguageId::Rust,
            label: "native/Cargo.toml".into(),
            root: "native".into(),
        }];
    });
    crate::workspace::workspace_shell()
}

#[test]
fn native_test_actions_scroll_into_view_in_a_short_window() -> Result<(), String> {
    let mut config = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<ShortWorkspace>());
    config.environment.os = nsh_core::platform::Os::MacOs;
    config.viewport = nsh_engine::Size::new(px(1160.), px(360.));
    let mut ui = nsh_testing::Headless::start(config).unwrap();
    ui.wait_for("id:toolbar.run_config")?;
    ui.press("id:toolbar.run_config")?;
    let menu = "id:toolbar.run_config.actions";
    ui.wait_for(menu)?;
    ui.scroll(menu, px(900.))?;
    let viewport = ui.screen().layout(menu)?.unwrap().bounds;
    let run = ui.screen().layout("Run Tests on Host")?.unwrap().bounds;
    let last = ui.screen().layout("Clean Subproject")?.unwrap().bounds;
    assert!(
        viewport.top() >= px(0.) && viewport.bottom() <= px(360.),
        "{viewport:?}"
    );
    assert!(
        run.top() >= viewport.top() && last.bottom() <= viewport.bottom(),
        "{run:?}, {last:?} in {viewport:?}"
    );
    ui.press_key("escape")?;
    ui.wait_for_gone(menu, Duration::from_secs(1))
}
