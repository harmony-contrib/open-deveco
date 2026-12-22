use super::*;
use open_deveco_core::ProfilerService;
use std::fs;
fn file(root: &Path, rel: &str, data: &str) -> PathBuf {
    let path = root.join(rel);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, data).unwrap();
    path
}
fn analyze(root: &Path, raw: &str) -> SymbolicatedFaultLog {
    crate::ArkProfilerService::new()
        .symbolicate_faultlog(raw, root, &Default::default())
        .unwrap()
}

#[test]
fn hvigor_maps_one_based_positions_names_and_does_not_guess_unmapped_lines() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let src = file(root, "entry/src/main/ets/pages/Index.ets", "code")
        .canonicalize()
        .unwrap();
    file(
        root,
        "entry/build/cache/sourceMaps.json",
        r#"{
        "entry|1.0|pages/Index.js":{"version":3,"sources":["entry/src/main/ets/pages/Index.ets"],"names":["render"],"mappings":";EAEIA;AAAA"}
    }"#,
    );
    file(
        root,
        "entry/build/cache/obfuscation/nameCache.json",
        r#"{"IdentifierCache":{"App#submit:5:2":"a"}}"#,
    );
    let report = analyze(
        root,
        "Process name: org.demo\nError message: TypeError\nStacktrace:\n at a (entry|1.0|pages/Index.js:2:8)\n at a (pages/Index.js:3:1)\n at b (Index.js:42:4)\n at native (native)",
    );
    assert_eq!(report.process, "org.demo");
    assert_eq!(report.frames.len(), 4);
    let first = &report.frames[0];
    assert_eq!(first.symbol.as_deref(), Some("render"));
    assert_eq!(first.file.as_ref(), Some(&src));
    assert_eq!(
        (first.line, first.column, first.in_project),
        (Some(3), Some(5), true)
    );
    assert_eq!(report.frames[1].symbol.as_deref(), Some("submit"));
    assert!(report.frames[1].in_project);
    assert!(!report.frames[2].in_project);
    assert_eq!(report.frames[3].raw, "at native (native)");
}
#[test]
fn explicit_cache_overrides_generated_names_without_replacing_the_map() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    file(root, "Index.ets", "code");
    file(
        root,
        "build/sourcemap.json",
        r#"{"version":3,"file":"a.js","sources":["Index.ets"],"names":[],"mappings":"AAAA"}"#,
    );
    file(
        root,
        "build/nameCache.json",
        r#"{"IdentifierCache":{"App#old:5:2":"a"}}"#,
    );
    let cache = file(
        root,
        "chosen.json",
        r#"{"IdentifierCache":{"App#submit:5:2":"a"}}"#,
    );
    let opts = FaultLogOptions {
        name_cache: Some(cache),
        ..Default::default()
    };
    let report = symbolicate("at a (a.js:1:1)", root, &Default::default(), &opts).unwrap();
    assert_eq!(report.frames[0].symbol.as_deref(), Some("submit"));
    assert!(report.frames[0].in_project);
}

#[test]
fn manual_map_takes_priority_and_is_bound_to_verified_workspace_sources() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    file(root, "src/Main.ets", "code");
    file(root, "other/Main.ets", "code");
    file(root, "build/sourcemap.json", "broken");
    let path = file(
        root,
        "external.json",
        r#"{"version":3,"file":"a.js","names":[],"sources":["src/Main.ets","../../outside.ets"],"mappings":"AAAA;ACAA"}"#,
    );
    let opts = FaultLogOptions {
        source_map: Some(path),
        ..Default::default()
    };
    let report = symbolicate(
        "Stacktrace:\n at a.js:1:1\n at a.js:2:1\n at Main.ets:5:6",
        root,
        &Default::default(),
        &opts,
    )
    .unwrap();
    assert!(report.frames[0].in_project);
    assert!(!report.frames[1].in_project);
    assert!(!report.frames[2].in_project);
    assert!(report.warnings.is_empty());
    opts.cancel.store(true, Ordering::Relaxed);
    assert!(
        symbolicate(
            "Stacktrace:\n at a.js:1:1",
            root,
            &Default::default(),
            &opts
        )
        .is_err()
    );
}
#[cfg(unix)]
#[test]
fn resolves_relative_pc_with_configured_tool_and_external_symbols() {
    use std::os::unix::fs::PermissionsExt;
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let tool = file(
        root,
        "ndk/llvm/bin/llvm-addr2line",
        r#"#!/bin/sh
test "$1 $2 $3" = "-f -C -e" && test "$5" = 0x1a2b4 && test -f "$4" || exit 7
printf 'demo::render\n/old/src/lib.rs:9:3\n'
"#,
    );
    fs::set_permissions(tool, fs::Permissions::from_mode(0o700)).unwrap();
    file(root, "src/lib.rs", "code");
    let symbols = tempfile::tempdir().unwrap();
    file(symbols.path(), "abi folder/libentry.so", "");
    let tc = ToolchainSettings {
        ndk_path: Some(root.join("ndk").display().to_string()),
        ..Default::default()
    };
    let options = FaultLogOptions {
        symbol_dir: Some(symbols.path().into()),
        ..Default::default()
    };
    let report = symbolicate(
        "Reason:THREAD_BLOCK_6S\nStacktrace:\n#00 pc 000000000001a2b4 /data/libs/libentry.so(add+19)\n#01 pc 1234 /system/lib.so",
        root, &tc, &options
    ).unwrap();
    let f = &report.frames[0];
    assert_eq!(report.summary.kind, "appfreeze");
    assert_eq!(f.module, "libentry.so");
    assert_eq!(f.symbol.as_deref(), Some("demo::render"));
    assert_eq!((f.line, f.column, f.in_project), (Some(9), Some(3), true));
    assert!(!report.frames[1].in_project);
}

#[test]
fn cloud_fault_matches_source_only_in_the_selected_release_archive() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    file(&root, "src/Index.ets", "code");
    let archive = "build/releases/batch/default/entry";
    file(
        &root,
        &format!("{archive}/sourceMaps.map"),
        r#"{"version":3,"file":"api.js","names":[],"sources":["src/Index.ets"],"mappings":"AAAA"}"#,
    );
    let fault = open_deveco_core::cloud::Fault {
        kind: "Crash".into(),
        timestamp: "2026-01-02".into(),
        stack: "Stacktrace:\n at api.js:1:1".into(),
        ..Default::default()
    };
    let report = cloud(
        &fault,
        &root,
        Some(&root.join(archive)),
        &Default::default(),
        Default::default(),
    )
    .unwrap();
    assert_eq!(report.summary.timestamp, fault.timestamp);
    assert!(report.frames[0].in_project);
    assert_eq!(report.frames[0].file, Some(root.join("src/Index.ets")));
    assert!(
        cloud(
            &fault,
            &root,
            Some(&root),
            &Default::default(),
            Default::default()
        )
        .is_err()
    );
}

#[test]
fn profile_symbols_update_flame_frames_and_hotspots_together() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    file(
        root,
        "entry/build/cache/sourceMaps.json",
        r#"{"entry|1.0|pages/Index.js":{"version":3,"sources":["entry/src/main/ets/pages/Index.ets"],"names":["render"],"mappings":";EAEIA;AAAA"}}"#,
    );
    file(
        root,
        "entry/build/cache/obfuscation/nameCache.json",
        r#"{"IdentifierCache":{"App#submit:5:2":"a"}}"#,
    );
    let mut cpu=crate::cpuprofile::parse_cpuprofile_json(r#"{"nodes":[
      {"id":1,"hitCount":2,"callFrame":{"functionName":"a","url":"entry|1.0|pages/Index.js","lineNumber":1,"columnNumber":7}},
      {"id":2,"hitCount":1,"callFrame":{"functionName":"a","url":"pages/Index.js","lineNumber":2,"columnNumber":0}}]}"#).unwrap();
    profile(&mut cpu, root, &Default::default(), &Default::default()).unwrap();
    assert_eq!(cpu.flame_nodes[0].symbol, "render");
    assert_eq!(cpu.flame_nodes[1].symbol, "submit");
    assert_eq!(cpu.hotspots[0].symbol, "render");
    assert_eq!(cpu.flame_nodes[0].line, Some(3));
}
