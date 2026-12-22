use super::*;
use open_deveco_core::{BuildMode, DiagnosticSeverity};
use std::fs;

fn request(root: &Path, target: Target) -> BuildRequest {
    BuildRequest {
        workspace_root: root.to_owned(),
        target: Some(BuildTarget::ArkUiX(target)),
        ..Default::default()
    }
}

#[test]
fn delegates_to_ace_with_the_selected_platform_and_mode() {
    let mut req = BuildRequest {
        sign: true,
        ..Default::default()
    };
    for (target, expected) in [
        (Target::AndroidApk, "build apk --debug"),
        (Target::AndroidAab, "build aab --debug"),
        (
            Target::IosSimulator,
            "build ios --debug --simulator --nosign",
        ),
        (Target::IosDevice, "build ios --debug"),
        (Target::IosFramework, "build ios-framework --debug"),
    ] {
        assert_eq!(build_args(&req, target).unwrap().join(" "), expected);
    }
    req.sign = false;
    req.build_mode = BuildMode::Release;
    assert_eq!(
        build_args(&req, Target::IosDevice).unwrap(),
        ["build", "ios", "--release", "--nosign"]
    );
    req.extra_args = vec!["--target-platform".into(), "arm64,x86_64".into()];
    assert!(build_args(&req, Target::AndroidApk).is_ok());
    assert!(build_args(&req, Target::IosSimulator).is_err());
    for arg in [
        "--release",
        "--simulator",
        "--device",
        "--nosign",
        "--target-platform",
        "--help",
    ] {
        req.extra_args = vec![arg.into()];
        assert!(build_args(&req, Target::AndroidApk).is_err());
    }
    req.extra_args.clear();
    req.task = BuildTask::HotReload;
    assert!(build_args(&req, Target::AndroidApk).is_err());
}

#[test]
fn android_and_ios_errors_keep_native_and_arkts_source_locations() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let android = bridge(root, Target::AndroidApk);
    let kotlin = android.join("app/src/With Space.kt");
    let uri = open_deveco_core::path::path_to_file_uri(&kotlin);
    let issues = diagnostics::parse(
        root,
        Target::AndroidApk,
        &[
            format!("\x1b[31me: {uri}:12:9 Unresolved reference: value\x1b[0m"),
            "w: app/src/App.kt: (4, 6): Type mismatch".into(),
            "app/src/Main.java:5: error: cannot find symbol".into(),
            "ERROR: app/src/res/layout/main.xml:7: AAPT: error: resource not found".into(),
            "Build file 'app/build.gradle.kts' line: 19".into(),
            "* What went wrong:".into(),
            "Unknown plugin".into(),
            "ERROR: ArkTS:ERROR File: entry/src/App.ets:2:3: empty".into(),
        ],
    );
    assert_eq!(issues.len(), 6, "{issues:?}");
    assert_eq!(issues[0].file, kotlin);
    assert_eq!((issues[0].line, issues[0].column), (12, 9));
    assert_eq!(issues[0].message, "Unresolved reference: value");
    assert_eq!(issues[1].severity, DiagnosticSeverity::Warning);
    assert_eq!((issues[1].line, issues[1].column), (4, 6));
    assert_eq!(issues[2].file, android.join("app/src/Main.java"));
    assert_eq!(issues[2].column, 1);
    assert_eq!(issues[3].message, "resource not found");
    assert_eq!(issues[4].message, "Unknown plugin");
    assert_eq!(issues[5].file, root.join("entry/src/App.ets"));
    let ios = diagnostics::parse(
        root,
        Target::IosSimulator,
        &[
            "Runner/AppDelegate.swift:8:13: error: missing import".into(),
            "Main.mm:9:2: warning: unused".into(),
        ],
    );
    assert_eq!(
        ios[0].file,
        root.join(".arkui-x/ios/Runner/AppDelegate.swift")
    );
    assert_eq!(ios[1].severity, DiagnosticSeverity::Warning);
}

#[test]
fn xcode_products_are_bundles_and_do_not_cross_platforms() {
    let dir = tempfile::tempdir().unwrap();
    let req = request(dir.path(), Target::IosSimulator);
    let build = dir.path().join(".arkui-x/ios/build");
    for (target, output) in [
        (Target::IosDevice, "Debug-iphoneos/Demo.app"),
        (Target::IosSimulator, "Debug-iphonesimulator/Demo.app"),
        (Target::IosFramework, "outputs/ios-framework/Kit.framework"),
    ] {
        let path = build.join(output);
        fs::create_dir_all(&path).unwrap();
        assert!(artifacts::outputs(&req, target).unwrap().is_empty());
        fs::write(path.join("Info.plist"), b"bundle").unwrap();
        assert_eq!(
            artifacts::select(&req, target, &Default::default(), &[]).unwrap(),
            path
        );
        let old = artifacts::outputs(&req, target).unwrap();
        assert!(artifacts::select(&req, target, &old, &[]).is_err());
    }
}

#[cfg(unix)]
mod process {
    use super::*;
    use open_deveco_core::BuildService;
    use std::os::unix::fs::PermissionsExt;

    fn setup(root: &Path, script: &str) -> BuildRequest {
        let mut req = request(root, Target::AndroidApk);
        let tools = &mut req.toolchain.arkui_x;
        let sdk = root.join("ArkUI-X SDK");
        let android = root.join("Android SDK");
        fs::create_dir_all(sdk.join("engine")).unwrap();
        fs::create_dir_all(sdk.join("toolchains/bin")).unwrap();
        fs::create_dir_all(android.join("platforms")).unwrap();
        fs::create_dir_all(android.join("build-tools")).unwrap();
        fs::create_dir_all(root.join(".arkui-x/android/app")).unwrap();
        let ace = sdk.join("toolchains/bin/ace");
        fs::write(&ace, format!("#!/bin/sh\nset -eu\n{script}\n")).unwrap();
        fs::set_permissions(&ace, fs::Permissions::from_mode(0o755)).unwrap();
        tools.ace_path = Some(ace.display().to_string());
        tools.sdk_path = Some(sdk.display().to_string());
        tools.android_sdk_path = Some(android.display().to_string());
        req
    }

    #[test]
    fn rebuild_orders_steps_and_never_invokes_harmonyos_tools_or_a_stale_package() {
        let dir = tempfile::tempdir().unwrap();
        let mut req = setup(
            dir.path(),
            r#"
test -d "$ARKUIX_SDK_HOME/engine"
test -d "$ANDROID_HOME/platforms"
test "$ANDROID_HOME" = "$ANDROID_SDK_ROOT"
test "$CUSTOM" = "my value"
echo "$*" >> calls
case "$1" in
  clean) exit 0 ;;
  build)
    kind=apk
    if [ "$2" = aab ]; then kind=bundle; fi
    out=".arkui-x/android/app/build/outputs/$kind"
    mkdir -p "$out/release" "$out/debug"
    echo old > "$out/release/app-release.$2"
    if [ ! -f stale ]; then echo current > "$out/debug/app-debug.$2"; fi
    echo "File path: $out"
    ;;
  *) exit 4 ;;
esac"#,
        );
        req.environment = vec![("CUSTOM".into(), "my value".into())];
        req.task = BuildTask::Rebuild;
        req.sign = false;
        let wrapper = dir.path().join(".arkui-x/android/gradlew");
        fs::write(&wrapper, "#!/bin/sh\necho \"$*\" > gradle-sync").unwrap();
        fs::set_permissions(&wrapper, fs::Permissions::from_mode(0o755)).unwrap();
        let runner = BuildRunner::new();
        assert!(runner.run_sync_for(&req).unwrap().success);
        assert_eq!(
            fs::read_to_string(wrapper.with_file_name("gradle-sync"))
                .unwrap()
                .trim(),
            "--no-daemon --console=plain dependencies"
        );
        assert!(!dir.path().join("calls").exists());
        for (target, output) in [
            (Target::AndroidApk, "apk/debug/app-debug.apk"),
            (Target::AndroidAab, "bundle/debug/app-debug.aab"),
        ] {
            req.target = Some(BuildTarget::ArkUiX(target));
            let report = runner.run_build(&req).unwrap();
            assert!(report.success, "{:?}", report.logs);
            assert_eq!(report.task_timings.len(), 2);
            let result = report.artifact.unwrap();
            assert_eq!(Some(result.target), req.target);
            assert!(result.output_path.ends_with(output));
        }
        assert_eq!(
            fs::read_to_string(dir.path().join("calls")).unwrap(),
            "clean\nbuild apk --debug\nclean\nbuild aab --debug\n"
        );
        fs::write(dir.path().join("stale"), "").unwrap();
        let report = runner.run_build(&req).unwrap();
        assert!(!report.success && report.artifact.is_none());
        assert!(
            runner
                .drain_output()
                .iter()
                .any(|line| line.contains("no current .aab"))
        );
    }

    #[test]
    fn preserves_failed_diagnostics_and_validates_before_clean() {
        let dir = tempfile::tempdir().unwrap();
        let mut req = setup(
            dir.path(),
            "echo invoked > calls; echo 'e: app/Entry.kt:7:2 missing symbol' >&2; exit 1",
        );
        let runner = BuildRunner::new();
        req.task = BuildTask::Rebuild;
        req.extra_args = vec!["--release".into()];
        assert!(runner.run_build(&req).is_err());
        assert!(!dir.path().join("calls").exists());
        req.extra_args.clear();
        let report = runner.run_build(&req).unwrap();
        assert!(!report.success && report.artifact.is_none());
        assert_eq!(report.task_timings.len(), 1);
        assert_eq!(report.diagnostics[0].line, 7);
        req.toolchain.arkui_x.android_sdk_path =
            Some(dir.path().join("missing").display().to_string());
        assert!(
            runner
                .run_build(&req)
                .unwrap_err()
                .to_string()
                .contains("Android SDK")
        );
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn runs_ace_with_the_configured_developer_directory_for_simulator() {
        let dir = tempfile::tempdir().unwrap();
        let mut req = setup(
            dir.path(),
            r#"
test -f "$DEVELOPER_DIR/usr/bin/xcodebuild"
test "$*" = "build ios --debug --simulator --nosign"
out=".arkui-x/ios/build/outputs/app"
mkdir -p "$out/Demo.app"
echo plist > "$out/Demo.app/Info.plist"
echo "File path: $out"
"#,
        );
        let xcode = dir.path().join("Xcode.app");
        let tools = xcode.join("Contents/Developer/usr/bin");
        fs::create_dir_all(&tools).unwrap();
        fs::write(tools.join("xcodebuild"), "").unwrap();
        fs::create_dir_all(dir.path().join(".arkui-x/ios")).unwrap();
        req.toolchain.arkui_x.xcode_path = Some(xcode.display().to_string());
        req.target = Some(BuildTarget::ArkUiX(Target::IosSimulator));
        let report = BuildRunner::new().run_build(&req).unwrap();
        assert!(report.success, "{:?}", report.logs);
        assert!(
            report
                .artifact
                .unwrap()
                .output_path
                .ends_with("app/Demo.app")
        );
    }

    #[test]
    fn deadline_stops_ace_and_its_child() {
        let dir = tempfile::tempdir().unwrap();
        let req = setup(dir.path(), "sleep 12; echo done");
        let mut spec = command(&req, Target::AndroidApk).unwrap();
        spec.timeout = Duration::from_millis(100);
        spec.args = build_args(&req, Target::AndroidApk).unwrap();
        let runner = BuildRunner::new();
        let output =
            runner::run_streaming_command(&spec, &runner.stream_output, &runner.cancel_flag)
                .unwrap();
        assert!(output.timed_out && !output.success());
        assert!(!output.lines.iter().any(|s| s == "done"));
    }

    #[test]
    fn cancellation_stops_ace_and_its_child() {
        let dir = tempfile::tempdir().unwrap();
        let req = setup(dir.path(), "echo ready; sleep 12; echo done");
        let runner = std::sync::Arc::new(BuildRunner::new());
        let worker = runner.clone();
        let job = std::thread::spawn(move || worker.run_build(&req));
        let start = std::time::Instant::now();
        while !runner.drain_output().iter().any(|line| line == "ready") {
            assert!(start.elapsed() < Duration::from_secs(5));
            std::thread::sleep(Duration::from_millis(10));
        }
        runner.cancel_active().unwrap();
        let report = job.join().unwrap().unwrap();
        assert!(!report.success && report.artifact.is_none());
        assert!(report.logs.iter().any(|line| line.contains("cancelled")));
        assert!(start.elapsed() < Duration::from_secs(8));
    }
}

#[test]
fn gradle_cache_is_specific_to_app_variant_and_module() {
    let dir = tempfile::tempdir().unwrap();
    let target = Target::AndroidApk;
    let mut req = request(dir.path(), target);
    let output = bridge(dir.path(), target).join("app/build/outputs/apk/debug");
    fs::create_dir_all(&output).unwrap();
    let path = output.join("app-debug.apk");
    fs::write(&path, "cached").unwrap();
    let previous = artifacts::outputs(&req, target).unwrap();
    let select = |req: &BuildRequest, line: &str| {
        artifacts::select(req, target, &previous, &[line.to_owned()])
    };
    assert!(select(&req, "> Task :lib:packageDebug UP-TO-DATE").is_err());
    assert!(select(&req, "> Task :app:packageRelease UP-TO-DATE").is_err());
    assert_eq!(
        select(&req, "> Task :app:packageDebug UP-TO-DATE").unwrap(),
        path
    );
    let bundle = bridge(dir.path(), target).join("app/build/outputs/bundle/debug");
    fs::create_dir_all(&bundle).unwrap();
    let aab = bundle.join("app-debug.aab");
    fs::write(&aab, "bundle").unwrap();
    let old = artifacts::outputs(&req, Target::AndroidAab).unwrap();
    assert_eq!(
        artifacts::select(
            &req,
            Target::AndroidAab,
            &old,
            &["> Task :app:packageDebugBundle UP-TO-DATE".into()]
        )
        .unwrap(),
        aab
    );
    req.toolchain.disable_build_cache = true;
    assert!(select(&req, "> Task :app:packageDebug UP-TO-DATE").is_err());
}

#[test]
fn product_flavors_distinguish_apk_and_bundle_output_layouts() {
    let dir = tempfile::tempdir().unwrap();
    for (target, free, paid) in [
        (
            Target::AndroidApk,
            "apk/free/debug/free.apk",
            "apk/paid/debug/paid.apk",
        ),
        (
            Target::AndroidAab,
            "bundle/freeDebug/free.aab",
            "bundle/paidDebug/paid.aab",
        ),
    ] {
        let mut req = request(dir.path(), target);
        let root = bridge(dir.path(), target).join("app/build/outputs");
        for path in [root.join(free), root.join(paid)] {
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, "package").unwrap();
        }
        assert!(artifacts::select(&req, target, &Default::default(), &[]).is_err());
        req.extra_args = vec!["--flavor".into(), "paid".into()];
        assert!(!build_args(&req, target).unwrap().contains(&"paid".into()));
        assert_eq!(
            artifacts::select(&req, target, &Default::default(), &[]).unwrap(),
            root.join(paid)
        );
        req.extra_args[1] = "../free".into();
        assert!(build_args(&req, target).is_err());
    }
}
