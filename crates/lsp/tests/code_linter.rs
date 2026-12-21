use open_deveco_core::{Diagnostic, DiagnosticSeverity, LintChange, LintFormat, LspService};
use open_deveco_lsp::{LspManager, json5_validator::lint_json5};
use std::{fs, path::Path};

fn by_code<'a>(rows: &'a [Diagnostic], code: &str) -> Vec<&'a Diagnostic> {
    rows.iter()
        .filter(|d| d.code.as_deref() == Some(code))
        .collect()
}

#[test]
fn default_file_is_created_once_and_presets_are_accepted() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let lsp = LspManager::new();
    let config = lsp.generate_lint_config(root).unwrap();
    assert_eq!(config, root.join("code-linter.json5"));
    assert!(lint_json5(&config, &fs::read_to_string(&config).unwrap()).is_empty());
    let text = r#"{ruleSet:["plugin:@correctness/all","plugin:@cross-device-app-dev/recommended","plugin:@hw-stylistic/all","plugin:@typescript-eslint/strict","plugin:@previewer/recommended","plugin:@private/all","plugin:@compatibility/recommended","plugin:@performance/all","plugin:@security/recommended","plugin:@cppaudit/all"]}"#;
    fs::write(&config, text).unwrap();
    assert!(lsp.generate_lint_config(root).is_err());
    assert_eq!(fs::read_to_string(&config).unwrap(), text);
    assert!(lint_json5(&config, text).is_empty());
    assert!(lsp.lint_workspace(root).unwrap().is_empty());
    assert!(!lint_json5(&config, "{ruleSet:['plugin:@typo/oops']}").is_empty());
}

#[test]
fn arkui_checks_are_scoped_to_the_owning_component_and_callback() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let lsp = LspManager::new();
    lsp.generate_lint_config(root).unwrap();
    let file = root.join("Main.ets");
    let source = r#"@Reusable
@Component
struct Item {
  @State count: number = 0
  build() {
    this.count = 1
    Column() {
      Text('Tap').onClick(() => { this.count++ })
      Web({src: 'about:blank',controller:this.controller})
        .fileAccess(true)
        .fileFromUrlAccess(true)
      Web({src:'about:blank',controller:this.controller}).fileAccess(true)
    }.width(720)
  }
}
@ComponentV2
struct Other {
  @Local count: number = 0
  build() {
    this.count++
  }
}
const token = Math.random()
const scale = Math.random()
"#;
    fs::write(&file, source).unwrap();
    let rows = lsp.lint_workspace(root).unwrap();
    for (code, lines) in [
        ("@correctness/no-state-write-in-build", vec![6, 20]),
        ("@correctness/reusable-lifecycle", vec![3]),
        ("@cross-device-app-dev/no-fixed-screen-size", vec![13]),
        ("@security/restrict-web-file-access", vec![10]),
        ("@security/no-insecure-random", vec![23]),
    ] {
        let hits = by_code(&rows, code);
        assert_eq!(
            hits.iter().map(|d| d.line).collect::<Vec<_>>(),
            lines,
            "{code} {rows:?}"
        );
        for d in hits {
            assert!(d.range.is_some());
            assert!(!d.message.is_empty());
        }
    }
    assert_eq!(
        by_code(&rows, "@correctness/no-state-write-in-build")[0].column,
        5
    );
    assert_eq!(
        by_code(&rows, "@security/restrict-web-file-access")[0].column,
        10
    );
}

#[test]
fn native_handles_do_not_pair_across_functions_or_comments() {
    let source = r#"static napi_env cached;
void init(napi_env env) {
    napi_handle_scope scope;
    napi_open_handle_scope(env, &scope);
    // napi_close_handle_scope(env, scope);
    const char* text = "napi_close_handle_scope(env, scope);";
}
void valid(napi_env env) {
    napi_handle_scope scope;
    if (napi_open_handle_scope(env, &scope) != napi_ok) return;
    auto status = napi_close_handle_scope(env, scope);
}
"#;
    let rows = LspManager::new()
        .lint_document(Path::new("napi_init.cpp"), source)
        .unwrap();
    let issues = by_code(&rows, "@cppaudit/close-handle-scope");
    assert_eq!(issues.len(), 1, "{rows:?}");
    assert_eq!((issues[0].line, issues[0].column), (4, 5));
    assert_eq!(by_code(&rows, "@cppaudit/no-shared-env").len(), 1);
    assert_eq!(by_code(&rows, "@cppaudit/check-napi-status").len(), 1);
}

#[test]
fn module_permissions_and_net_git_ranges_use_saved_snapshots() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let lsp = LspManager::new();
    let source =
        "{module:{abilities:[\n {exported:true},\n {exported:true,permissions:['required']}\n]}}";
    fs::write(root.join("module.json5"), source).unwrap();
    fs::write(root.join("unrelated.ets"), "var ignored = 0").unwrap();
    let rows = lsp.lint_workspace(root).unwrap();
    let hits = by_code(&rows, "@security/check-exported-ability");
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].line, 2);
    let change = LintChange {
        relative_path: "Page.ets".into(),
        source: "var a = 0\nvar b = 1\nvar c = 2".into(),
        lines: std::iter::once(1..2).collect(),
    };
    let rows = lsp.lint_changes(root, &[change]).unwrap();
    assert_eq!(rows.len(), 1, "{rows:?}");
    assert_eq!(rows[0].line, 2);
    assert_eq!(rows[0].file, root.join("Page.ets"));
    assert!(lsp.lint_changes(root, &[]).unwrap().is_empty());
}

#[test]
fn reports_round_trip_local_locations_and_escape_untrusted_text() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let lsp = LspManager::new();
    let file = root.join("词 #1.ets");
    fs::write(&file, "😀word").unwrap();
    let d = Diagnostic {
        file,
        line: 1,
        column: 2,
        severity: DiagnosticSeverity::Error,
        code: Some("a&b".into()),
        message: "<script> & \"x\"".into(),
        range: None,
    };
    let export = |format| {
        lsp.export_lint(root, std::slice::from_ref(&d), format)
            .unwrap()
    };
    let text = export(LintFormat::Sarif);
    let mut doc: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert_eq!(doc["version"], "2.1.0");
    let loc = "/runs/0/results/0/locations/0/physicalLocation";
    assert_eq!(
        doc.pointer(loc).unwrap()["artifactLocation"]["uri"],
        "%E8%AF%8D%20%231.ets"
    );
    assert_eq!(
        lsp.import_sarif(root, &text).unwrap(),
        std::slice::from_ref(&d)
    );
    doc["runs"][0]["columnKind"] = "utf16CodeUnits".into();
    doc.pointer_mut(loc).unwrap()["region"]["startColumn"] = 3.into();
    assert_eq!(
        lsp.import_sarif(root, &doc.to_string()).unwrap(),
        std::slice::from_ref(&d)
    );
    for uri in [
        "../other.ets",
        "%ab%0a.ets",
        "bad%XX.ets",
        "file://remote/other.ets",
        "%2e%2e/out.ets",
        "https://example.invalid/location",
        "file:///missing",
    ] {
        doc.pointer_mut(loc).unwrap()["artifactLocation"]["uri"] = uri.into();
        assert!(lsp.import_sarif(root, &doc.to_string()).is_err());
    }
    for format in [LintFormat::Html, LintFormat::Junit, LintFormat::Checkstyle] {
        let text = export(format);
        assert!(!text.contains("<script>"));
        assert!(text.contains("&lt;script&gt;"));
        assert!(text.contains("a&amp;b"));
    }
}

#[test]
fn thread_capture_is_distinct_from_a_local_callback() {
    let source = r#"void visit(napi_env env) {
  auto local = [env]() { use(env); };
  std::thread worker([env]() { run(env); });
}
void other(int env) {
  std::thread worker([env]() { consume(env); });
}
"#;
    let rows = LspManager::new()
        .lint_document(Path::new("worker.cpp"), source)
        .unwrap();
    let issues = by_code(&rows, "@cppaudit/no-shared-env");
    assert_eq!(issues.len(), 1, "{rows:?}");
    assert_eq!(issues[0].line, 3);
}

#[test]
fn list_reuse_layout_and_nested_state_are_independent() {
    let source = r#"@Component
struct rowItem {
  build() { Text('item') }
}
@Component
struct ListPage {
  @State data: Model = new Model()
  change() { this.data.user.name = 'test' }
  build() {
    List() {
      ForEach(this.rows, (row: number) => {
        ListItem() { rowItem() }
      })
    }
    Column() { Row() { Stack() { Column() { Row() { Column() { Text('nested') } } } } } }
  }
}
"#;
    let rows = LspManager::new()
        .lint_document(Path::new("ListPage.ets"), source)
        .unwrap();
    for code in [
        "@correctness/observe-nested-state",
        "@performance/avoid-deep-layout",
        "@performance/reuse-list-item",
        "@hw-stylistic/component-name",
    ] {
        assert_eq!(by_code(&rows, code).len(), 1, "{code} {rows:?}");
    }
}

#[test]
fn nested_sarif_paths_round_trip_without_treating_the_first_directory_as_a_host() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let lsp = LspManager::new();
    let file = root.join("entry/src main/页面 %.ets");
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(&file, "Text('Hello')").unwrap();
    let row = Diagnostic {
        file: file.clone(),
        line: 1,
        column: 1,
        severity: DiagnosticSeverity::Warning,
        code: Some("example".into()),
        message: "Example".into(),
        range: None,
    };
    let rows = std::slice::from_ref(&row);
    let report = lsp.export_lint(root, rows, LintFormat::Sarif).unwrap();
    let relative = "entry/src%20main/%E9%A1%B5%E9%9D%A2%20%25.ets";
    assert!(report.contains(relative));
    assert_eq!(lsp.import_sarif(root, &report).unwrap(), rows);
    let absolute = open_deveco_core::path::path_to_file_uri(&file);
    let local = report.replace(relative, &absolute);
    assert_eq!(lsp.import_sarif(root, &local).unwrap(), rows);
    for bad in ["entry%2Fsrc", "entry%5Csrc", "entry/../entry/src"] {
        let invalid = report.replace("entry/src", bad);
        assert!(lsp.import_sarif(root, &invalid).is_err());
    }
}

#[test]
fn indexed_sarif_artifacts_stay_within_the_open_project() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("main");
    fs::create_dir(&root).unwrap();
    fs::write(root.join("page.ets"), "Text('Hello')").unwrap();
    fs::write(temp.path().join("other.ets"), "Text('Other')").unwrap();
    let lsp = LspManager::new();
    let report = |uri: &str| {
        serde_json::json!({
        "version":"2.1.0","runs":[{
            "tool":{"driver":{"name":"Analyzer","rules":[{"id":"example/report"}]}},
            "artifacts":[{"location":{"uri":uri}}],
            "results":[{"ruleIndex":0,"message":{"text":"Example"},"locations":[{"physicalLocation":{
                "artifactLocation":{"index":0}
            }}]}]
        }]
    }).to_string()
    };
    let rows = lsp.import_sarif(&root, &report("page.ets")).unwrap();
    assert_eq!(rows[0].code.as_deref(), Some("example/report"));
    assert_eq!(rows[0].file, root.join("page.ets"));
    assert!(lsp.import_sarif(&root, &report("../other.ets")).is_err());
    assert!(
        lsp.import_sarif(&root, &report("%2e%2e%2Fother.ets"))
            .is_err()
    );
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(temp.path().join("other.ets"), root.join("outside.ets"))
            .unwrap();
        assert!(lsp.import_sarif(&root, &report("outside.ets")).is_err());
    }
}

#[path = "code_linter/selection.rs"]
mod selection;
