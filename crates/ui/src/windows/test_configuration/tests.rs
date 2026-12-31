use super::*;
use nsh_engine::{EngineConfig, Size};
use nsh_testing::Headless;
use open_deveco_core::{TestCase, TestSuite};
use std::time::Duration;

fn suite(file: &str, name: &str) -> TestSuite {
    TestSuite {
        module: "entry".into(),
        kind: TestKind::LocalTest,
        file: file.into(),
        name: name.into(),
        line: 1,
        parents: vec![],
        skipped: false,
        cases: vec![TestCase {
            name: "render: day (1)".into(),
            line: 2,
            ..Default::default()
        }],
    }
}
const FILE: &str = "entry/src/test/cards/Card.test.ets";

#[test]
fn restrict_targets_by_module_kind_package_file_and_qualified_name() {
    let parent = suite(FILE, "outer");
    let mut child = suite(FILE, "inner");
    child.parents = vec!["outer".into()];
    let mut device = parent.clone();
    device.kind = TestKind::OhosInstrumentTest;
    let mut library = parent.clone();
    library.module = "library".into();
    let suites = [
        parent,
        child,
        device,
        library,
        suite("entry/src/test/cards2/Card.test.ets", "unrelated"),
    ];
    let mut p = Profile::new(TestKind::LocalTest, "entry".into(), TestOptions::default());
    assert!(p.targets(&suites).is_err());
    p.set(Scope::Package, "entry/src/test/cards");
    assert_eq!(p.targets(&suites).unwrap(), [suites[0].id(None)]);
    p.scope = Scope::File;
    p.set(Scope::File, FILE);
    assert_eq!(p.targets(&suites).unwrap(), [suites[0].id(None)]);
    assert_eq!(p.choices(Scope::Suite, &suites), ["outer", "outer.inner"]);
    p.scope = Scope::Suite;
    p.set(Scope::Suite, "outer.inner");
    assert_eq!(p.targets(&suites).unwrap(), [suites[1].id(None)]);
    p.scope = Scope::Method;
    assert!(p.targets(&suites).is_err());
    p.set(Scope::Method, "render: day (1)");
    assert_eq!(
        p.targets(&suites).unwrap(),
        [suites[1].id(Some(&suites[1].cases[0]))]
    );
    let mut skipped = suites[1].clone();
    skipped.cases[0].skipped = true;
    assert!(
        p.choices(Scope::Method, std::slice::from_ref(&skipped))
            .is_empty()
    );
    assert!(p.targets(&[skipped]).is_err());
    p.set(Scope::File, "entry/src/test/gone.ets");
    assert!(p.suite.is_empty() && p.method.is_empty());
    p.scope = Scope::File;
    assert!(p.targets(&suites).is_err());
    p.select_module("library");
    assert!(p.file.is_empty() && p.package.is_empty());
}

#[test]
fn duplicate_suite_names_do_not_broaden_file_scope() {
    let suites = [
        suite(FILE, "A"),
        suite("entry/src/test/other/File.test.ets", "A"),
    ];
    let mut p = Profile::new(TestKind::LocalTest, "entry".into(), TestOptions::default());
    p.scope = Scope::File;
    p.set(Scope::File, FILE);
    assert_eq!(p.targets(&suites), Err("test_configuration.ambiguous"));
}

#[test]
fn convert_seconds_to_exact_integer_milliseconds_and_reject_invalid_values() {
    let mut p = Profile::new(
        TestKind::OhosInstrumentTest,
        "entry".into(),
        TestOptions::default(),
    );
    assert_eq!(p.options().unwrap().timeout_ms, Some(15_000));
    for (text, ms) in [("1.2", 1200), ("0.001", 1), ("2147483.647", 2147483647)] {
        p.timeout = text.into();
        assert_eq!(p.options().unwrap().timeout_ms, Some(ms));
    }
    for v in ["", "0", "-1", "1.2311", "2147483.648", "NaN", "1e2"] {
        p.timeout = v.into();
        assert!(p.options().is_err());
    }
    p.timeout = "5".into();
    p.stress = "0".into();
    assert!(p.options().is_err());
    p.stress = "9".into();
    p.options.skip_dependencies = true;
    p.options.only_test_package = true;
    p.options.capture_failures = true;
    p.options.random = true;
    let options = p.options().unwrap();
    assert!(
        options.random
            && options.skip_dependencies
            && options.only_test_package
            && options.capture_failures
    );
    assert_eq!(options.stress, Some(9));
    let options = Profile::new(TestKind::LocalTest, "entry".into(), options)
        .options()
        .unwrap();
    assert!(!options.skip_dependencies && !options.only_test_package && !options.capture_failures);
    assert!(!options.random && options.stress.is_none() && options.timeout_ms.is_none());
}

#[component]
fn Harness() -> impl IntoElement {
    crate::theme::apply_ide_theme();
    crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
    untracked(|| {
        tree().update(|t| {
            let mut device = suite("entry/src/ohosTest/cards/Card.test.ets", "outer");
            device.kind = TestKind::OhosInstrumentTest;
            t.suites = vec![device, suite(FILE, "outer")];
        })
    });
    view()
        .flex_col()
        .child(primary_button("Open", open))
        .child(window())
        .child(text(|| {
            tree().with(|t| format!("stress={:?}", t.options.stress))
        }))
}

#[test]
fn edits_are_isolated_until_apply_and_cancel_discards_later_changes() -> Result<(), String> {
    let mut config = EngineConfig::new(nsh_testing::windowed_root::<Harness>());
    config.viewport = Size::new(px(1024.), px(770.));
    let mut app = Headless::start(config).unwrap();
    app.wait_for("Open")?;
    app.press("Open")?;
    app.wait_for("id:test-configuration-error")?;
    app.type_text(
        "id:value-test_configuration.package",
        "entry/src/ohosTest/cards",
    )?;
    app.type_text("id:test-stress", "2")?;
    app.press("id:test-apply")?;
    app.wait_for("stress=Some(2)")?;
    app.clear("id:test-stress")?;
    app.type_text("id:test-stress", "3")?;
    app.press("id:test-cancel")?;
    app.wait_for_gone("id:test-name", Duration::from_secs(1))?;
    app.wait_for("stress=Some(2)")?;
    app.press("Open")?;
    app.wait_for("id:test-name")?;
    assert!(!app.screen().enabled("id:test-apply")?);
    app.press("id:testing.local")?;
    app.wait_for_gone("id:test-stress", Duration::from_secs(1))?;
    app.wait_for_gone("id:test-timeout", Duration::from_secs(1))?;
    app.wait_for("id:test-args")?;
    app.press_key("escape")?;
    app.wait_for_gone("id:test-name", Duration::from_secs(1))
}

fn start_app() -> Headless {
    let mut config = EngineConfig::new(nsh_testing::windowed_root::<Harness>());
    config.viewport = Size::new(px(1024.), px(770.));
    Headless::start(config).unwrap()
}

fn open_window(app: &mut Headless) -> Result<(), String> {
    app.wait_for("Open")?;
    app.press("Open")?;
    app.wait_for("id:test-name")
}

fn wait_title(app: &mut Headless, title: &str) -> Result<(), String> {
    let selector = format!("text:{title}");
    app.wait_until(
        &format!("configuration title {title:?} in list and name placeholder"),
        Duration::from_secs(2),
        |screen| screen.count(&selector) == Ok(2),
    )
}

fn assert_no_title(app: &Headless, title: &str) -> Result<(), String> {
    let selector = format!("text:{title}");
    if app.screen().matches(&selector)? {
        return Err(format!("unexpected configuration title {title:?}"));
    }
    Ok(())
}

#[test]
fn untitled_configuration_names_kind_and_module_without_empty_quotes() -> Result<(), String> {
    let mut app = start_app();
    open_window(&mut app)?;
    wait_title(&mut app, "entry · Instrument Test")?;
    assert_no_title(&app, "Tests in ''")?;
    assert!(
        !app.screen()
            .texts()
            .iter()
            .any(|text| text.contains("Tests in ''"))
    );

    app.press("id:testing.local")?;
    wait_title(&mut app, "entry · Local Test")?;
    assert_no_title(&app, "Tests in ''")?;
    assert!(
        !app.screen()
            .texts()
            .iter()
            .any(|text| text.contains("Tests in ''"))
    );
    app.press_key("escape")?;
    app.wait_for_gone("id:test-name", Duration::from_secs(1))
}

#[test]
fn switching_test_kinds_keeps_separate_drafts_and_titles() -> Result<(), String> {
    let mut app = start_app();
    open_window(&mut app)?;
    wait_title(&mut app, "entry · Instrument Test")?;

    app.type_text(
        "id:value-test_configuration.package",
        "entry/src/ohosTest/cards",
    )?;
    wait_title(&mut app, "Tests in 'entry/src/ohosTest/cards'")?;

    app.press("id:testing.local")?;
    wait_title(&mut app, "entry · Local Test")?;
    app.type_text(
        "id:value-test_configuration.package",
        "entry/src/test/cards",
    )?;
    wait_title(&mut app, "Tests in 'entry/src/test/cards'")?;

    app.press("id:testing.instrument")?;
    wait_title(&mut app, "Tests in 'entry/src/ohosTest/cards'")?;
    assert_eq!(
        app.screen()
            .input_text("id:value-test_configuration.package")?,
        Some("entry/src/ohosTest/cards")
    );

    app.press("id:testing.local")?;
    wait_title(&mut app, "Tests in 'entry/src/test/cards'")?;
    assert_eq!(
        app.screen()
            .input_text("id:value-test_configuration.package")?,
        Some("entry/src/test/cards")
    );
    app.press_key("escape")?;
    app.wait_for_gone("id:test-name", Duration::from_secs(1))
}

#[test]
fn generated_title_tracks_each_selected_scope_target() -> Result<(), String> {
    let mut app = start_app();
    open_window(&mut app)?;
    app.press("id:testing.local")?;
    wait_title(&mut app, "entry · Local Test")?;

    app.type_text(
        "id:value-test_configuration.package",
        "entry/src/test/cards",
    )?;
    wait_title(&mut app, "Tests in 'entry/src/test/cards'")?;

    app.press("id:test_configuration.file")?;
    app.wait_for("id:value-test_configuration.file")?;
    app.type_text("id:value-test_configuration.file", FILE)?;
    wait_title(&mut app, &format!("Tests in '{FILE}'"))?;

    app.press("id:test_configuration.suite")?;
    app.wait_for("id:value-test_configuration.suite_name")?;
    app.type_text("id:value-test_configuration.suite_name", "outer")?;
    wait_title(&mut app, "Tests in 'outer'")?;

    app.press("id:test_configuration.method")?;
    app.wait_for("id:value-test_configuration.method_name")?;
    app.type_text("id:value-test_configuration.method_name", "render: day (1)")?;
    wait_title(&mut app, "Tests in 'render: day (1)'")?;

    app.press("id:test_configuration.suite")?;
    wait_title(&mut app, "Tests in 'outer'")?;
    app.press("id:test_configuration.file")?;
    wait_title(&mut app, &format!("Tests in '{FILE}'"))?;
    app.press("id:test_configuration.all")?;
    wait_title(&mut app, "Tests in 'entry/src/test/cards'")?;
    app.press_key("escape")?;
    app.wait_for_gone("id:test-name", Duration::from_secs(1))
}

#[test]
fn custom_name_survives_target_changes_and_kind_switches() -> Result<(), String> {
    let mut app = start_app();
    open_window(&mut app)?;
    app.type_text("id:test-name", "Custom Config")?;
    wait_title(&mut app, "Custom Config")?;

    app.type_text(
        "id:value-test_configuration.package",
        "entry/src/ohosTest/cards",
    )?;
    wait_title(&mut app, "Custom Config")?;
    assert_no_title(&app, "Tests in 'entry/src/ohosTest/cards'")?;
    assert_eq!(
        app.screen().input_text("id:test-name")?,
        Some("Custom Config")
    );

    app.press("id:testing.local")?;
    wait_title(&mut app, "entry · Local Test")?;
    app.type_text(
        "id:value-test_configuration.package",
        "entry/src/test/cards",
    )?;
    wait_title(&mut app, "Tests in 'entry/src/test/cards'")?;

    app.press("id:testing.instrument")?;
    wait_title(&mut app, "Custom Config")?;
    assert_eq!(
        app.screen().input_text("id:test-name")?,
        Some("Custom Config")
    );
    assert_eq!(
        app.screen()
            .input_text("id:value-test_configuration.package")?,
        Some("entry/src/ohosTest/cards")
    );

    app.press("id:testing.local")?;
    wait_title(&mut app, "Tests in 'entry/src/test/cards'")?;
    assert_eq!(app.screen().input_text("id:test-name")?, Some(""));
    app.press_key("escape")?;
    app.wait_for_gone("id:test-name", Duration::from_secs(1))
}
