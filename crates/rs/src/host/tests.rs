use super::*;
use crate::RustOhosManager;
use open_deveco_core::{
    LanguageBuildAction, LanguageBuildRequest, LanguageToolchainService, ToolchainSettings,
};
use std::{fs, sync::atomic::AtomicBool};

#[test]
fn current_and_legacy_panics_preserve_the_test_name_and_location() {
    let root = Path::new("/module");
    let mut failures = Failures::default();
    for line in [
        "thread 'tests::it_works' (4283) panicked at src/my library.rs:42:9:",
        "assertion `left == right` failed",
        "  left: 1",
        " right: 2",
        "thread 'older' panicked at 'expected a value', tests/check.rs:8:2",
        "note: run with RUST_BACKTRACE=1",
        "thread 'truncated' panicked at nowhere:",
        "test tests::ignored ... ignored",
    ] {
        failures.observe(root, line);
    }
    let mut report = LanguageBuildReport::default();
    failures.finish(root, &mut report);
    let rows = report.diagnostics;
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].file, root.join("src/my library.rs"));
    assert_eq!((rows[0].line, rows[0].column), (42, 9));
    assert_eq!(rows[0].severity, DiagnosticSeverity::Error);
    assert!(rows[0].message.contains("tests::it_works"));
    assert!(rows[0].message.contains("assertion `left == right` failed"));
    assert_eq!(rows[1].file, root.join("tests/check.rs"));
    assert_eq!(rows[1].message, "older: expected a value");
    assert_eq!((rows[1].line, rows[1].column), (8, 2));
}

#[cfg(unix)]
#[test]
fn cargo_tests_use_the_chosen_member_and_report_compiler_and_runtime_failures() {
    use std::os::unix::fs::PermissionsExt;
    let temp = tempfile::tempdir().unwrap();
    let workspace = temp.path();
    let root = workspace.join("native module");
    let home = workspace.join("cargo home");
    fs::create_dir_all(home.join("bin")).unwrap();
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(workspace.join("Cargo.toml"), "[workspace]").unwrap();
    fs::write(root.join("Cargo.toml"), "[package]").unwrap();
    let source = root.join("src/lib.rs");
    fs::write(&source, "").unwrap();
    let cargo = home.join("bin/cargo");
    fs::write(
        &cargo,
        r#"#!/bin/sh
set -eu
test "$*" = 'test --manifest-path Cargo.toml --target host-tuple --no-fail-fast --color never'
test -f "$CARGO_HOME/bin/cargo"
test -e src/lib.rs
echo invocation >> calls
if test -e pass; then
    echo "thread 'expected' panicked at src/lib.rs:1:2:"
    echo 'test result: ok. 1 passed; 0 failed;'
    exit 0
fi
echo 'warning: unused import'
echo ' --> native module/src/lib.rs:2:1'
echo 'test tests::addition ... FAILED'
echo "thread 'tests::addition' (345) panicked at native module/src/lib.rs:5:7:"
echo 'assertion failed: x > 0'
echo 'test result: FAILED. 1 passed; 1 failed;'
exit 101
"#,
    )
    .unwrap();
    fs::set_permissions(&cargo, fs::Permissions::from_mode(0o755)).unwrap();
    let settings = ToolchainSettings {
        cargo_home: Some(home.display().to_string()),
        ohpm_path: Some(home.join("missing/ohpm-rs").display().to_string()),
        ..Default::default()
    };
    let run = |cancelled, lines: &mut Vec<String>| {
        RustOhosManager.run(
            LanguageBuildAction::Test,
            &mut LanguageBuildRequest {
                root: &root,
                toolchain: &settings,
                cancel: &AtomicBool::new(cancelled),
                output: &mut |line| lines.push(line),
            },
        )
    };
    let mut lines = vec![];
    assert!(run(true, &mut lines).is_err());
    assert!(!root.join("calls").exists());
    let failed = run(false, &mut lines).unwrap();
    assert!(!failed.success);
    assert!(failed.artifacts.is_empty());
    assert!(
        lines
            .iter()
            .any(|line| line.contains("test result: FAILED"))
    );
    assert_eq!(failed.diagnostics.len(), 2);
    assert_eq!(failed.diagnostics[0].severity, DiagnosticSeverity::Warning);
    assert_eq!(failed.diagnostics[0].file, source);
    let failure = &failed.diagnostics[1];
    assert_eq!(failure.file, source);
    assert_eq!((failure.line, failure.column), (5, 7));
    assert!(failure.message.contains("tests::addition"));
    assert!(failure.message.contains("assertion failed"));
    fs::write(root.join("pass"), "").unwrap();
    let success = run(false, &mut lines).unwrap();
    assert!(success.success && success.diagnostics.is_empty());
}

#[test]
#[ignore = "requires Cargo and a native Rust toolchain"]
fn host_test_smoke_overrides_cross_target() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    fs::create_dir(root.join("src")).unwrap();
    fs::create_dir(root.join(".cargo")).unwrap();
    fs::write(
        root.join(".cargo/config.toml"),
        "[build]\ntarget='aarch64-unknown-linux-ohos'",
    )
    .unwrap();
    fs::write(
        root.join("Cargo.toml"),
        "[package]\nname='demo_native_tests'\nversion='0.1.0'\nedition='2021'",
    )
    .unwrap();
    let source = root.join("src/lib.rs");
    fs::write(
        &source,
        "#[test]\nfn failure() {\n    assert_eq!(1, 2);\n}\n",
    )
    .unwrap();
    let report = RustOhosManager
        .run(
            LanguageBuildAction::Test,
            &mut LanguageBuildRequest {
                root,
                toolchain: &ToolchainSettings::default(),
                cancel: &AtomicBool::new(false),
                output: &mut |line| eprintln!("{line}"),
            },
        )
        .unwrap();
    assert!(!report.success);
    assert!(
        report
            .diagnostics
            .iter()
            .any(|d| d.file == source && d.line == 3 && d.message.contains("failure"))
    );
}
