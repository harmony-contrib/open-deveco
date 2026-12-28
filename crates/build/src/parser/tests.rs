use super::*;

#[test]
fn hvigor_mixed_compilers_preserve_source_order_codes_and_severity() {
    let root = Path::new("workspace");
    let lines = [
        "> hvigor ERROR: native/start.cpp:4:9: \x1b[31merror:\x1b[0m unknown type",
        "> hvigor ERROR: native/start.cpp:5:3: warning: unused variable",
        "\x1b[31merror[E0425]\x1b[0m: missing value: size",
        "  --> src/lib.rs:12:7",
        "> hvigor ERROR: error: expected identifier",
        "> hvigor ERROR:   ==> src/仓颉 示例/main.cj:2:8:",
        "entry/src/Index.ets(10,3): error TS2304: Cannot find name",
        "native/start.cpp:4:9: error: unknown type",
        "error[E0425]: missing value: size",
        "  --> src/lib.rs:12:7",
    ]
    .map(String::from);
    let results = parse_diagnostics(root, &lines);
    assert_eq!(results.len(), 5);
    assert_eq!(results[0].file, root.join("native/start.cpp"));
    assert_eq!((results[0].line, results[0].column), (4, 9));
    assert_eq!(results[0].message, "unknown type");
    assert_eq!(results[1].severity, DiagnosticSeverity::Warning);
    assert_eq!(results[2].file, root.join("src/lib.rs"));
    assert_eq!((results[2].line, results[2].column), (12, 7));
    assert_eq!(results[2].code.as_deref(), Some("E0425"));
    assert_eq!(results[2].message, "missing value: size");
    assert_eq!(results[3].file, root.join("src/仓颉 示例/main.cj"));
    assert_eq!((results[3].line, results[3].column), (2, 8));
    assert_eq!(results[3].message, "expected identifier");
    assert_eq!(results[4].code.as_deref(), Some("TS2304"));
}

#[test]
fn source_arrows_only_apply_to_the_preceding_compiler_header() {
    let lines = [
        "error: earlier task",
        "> hvigor Finished :entry:default@CompileArkTS",
        "  --> src/old.rs:1:1",
        "note: secondary location",
        "  --> src/note.rs:2:2",
        "error: missing column",
        "  ==> main.cj:1:",
        "warning: unused variable",
        "  --> src/actual.rs:3:1",
        "  --> src/another.rs:4:2",
    ]
    .map(String::from);
    let results = parse_diagnostics(Path::new("workspace"), &lines);
    assert_eq!(results.len(), 1);
    assert_eq!(results[0].severity, DiagnosticSeverity::Warning);
    assert_eq!(results[0].message, "unused variable");
    assert_eq!(results[0].file, Path::new("workspace/src/actual.rs"));
}

#[test]
fn discover_artifact_strips_signing_status_suffixes() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let out_dir = root.join("entry/build/default/outputs/default");
    fs::create_dir_all(&out_dir).unwrap();
    let hap = out_dir.join("entry-default-unsigned.hap");
    fs::write(&hap, b"hap").unwrap();
    let req = BuildRequest {
        workspace_root: root.to_path_buf(),
        module_name: "entry".into(),
        product_name: "default".into(),
        target_name: "default".into(),
        target: Some(BuildTarget::Hap),
        ..Default::default()
    };
    for suffix in [" [unsigned]", " [signed]", ""] {
        let lines = vec![
            "Build outputs (2):".to_owned(),
            format!("  {}{}", hap.display(), suffix),
            format!("  {}", out_dir.join("pack.info").display()),
        ];
        assert_eq!(
            discover_artifact(&req, &lines, std::time::SystemTime::UNIX_EPOCH),
            Some(hap.clone()),
            "failed for suffix {suffix:?}"
        );
    }
}
