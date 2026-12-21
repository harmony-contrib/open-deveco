use super::*;
use open_deveco_core::{TaskContext, TextEdit, TextPosition, TextRange};

fn at(line: u32) -> TextRange {
    let point = TextPosition { line, column: 0 };
    TextRange {
        start: point,
        end: point,
    }
}

#[test]
fn next_line_is_a_real_comment_not_a_string_or_block_and_never_enters_fix_all() {
    let root = tempfile::tempdir().unwrap();
    let lsp = LspManager::in_process();
    let file = root.path().join("page.ets");
    let text = concat!(
        "const example = '// codelinter-disable-next-line no-var';\r\n",
        "var a = 1;\r\n",
        "/* // codelinter-disable-next-line no-var */\r\n",
        "var b = 2;\r\n",
        "  // codelinter-disable-next-line @arkts/no-var, no-debugger -- ticket 42\r\n",
        "  var c = 3; debugger; if (c == 3) {}\r\n",
        "// codelinter-disable-next-line\r\n",
        "var d = 4; debugger;\r\n",
        "var e = 5;\r\n",
    );
    fs::write(&file, text).unwrap();
    let rows = lsp.lint_document(&file, text).unwrap();
    assert_eq!(
        by_code(&rows, "arkts-no-var")
            .iter()
            .map(|d| d.line)
            .collect::<Vec<_>>(),
        [2, 4, 9]
    );
    assert!(by_code(&rows, "no-debugger").is_empty());
    assert_eq!(by_code(&rows, "arkts-no-loose-eq").len(), 1);
    let actions = lsp.code_actions(&file, text, at(5)).unwrap();
    let suppression = actions
        .iter()
        .find(|a| a.kind.as_deref() == Some("quickfix.suppress"))
        .unwrap();
    assert!(!suppression.is_preferred);
    let applied = TextEdit::apply_all(
        text,
        &suppression.edit.as_ref().unwrap().file_edits[0].edits,
    )
    .unwrap();
    assert!(applied.contains("no-debugger, arkts-no-loose-eq -- ticket 42\r\n"));
    let fixes = lsp.fix_document(&file, &applied).unwrap();
    assert!(fixes.iter().all(|f| ![5, 7].contains(&f.range.start.line)));
    let rows = lsp.lint_document(&file, &applied).unwrap();
    assert!(by_code(&rows, "arkts-no-loose-eq").is_empty());
    let text = "function f() {\r\n\tdebugger;\r\n}\r\n";
    let actions = lsp.code_actions(&file, text, at(1)).unwrap();
    let suppression = actions
        .iter()
        .find(|a| a.kind.as_deref() == Some("quickfix.suppress"))
        .unwrap();
    let applied = TextEdit::apply_all(
        text,
        &suppression.edit.as_ref().unwrap().file_edits[0].edits,
    )
    .unwrap();
    assert_eq!(
        applied,
        "function f() {\r\n\t// codelinter-disable-next-line no-debugger\r\n\tdebugger;\r\n}\r\n"
    );
    assert!(lsp.fix_document(&file, &applied).unwrap().is_empty());
}

#[test]
fn narrowed_workspace_and_incremental_scans_keep_the_root_policy_and_only_fix_matching_rows() {
    let root = tempfile::tempdir().unwrap();
    let root = root.path();
    let service = LspManager::in_process();
    fs::write(
        root.join("code-linter.json5"),
        "{ruleSet:['recommended','performance','security'],ignore:['src/generated/**']}",
    )
    .unwrap();
    let dir = root.join("src");
    fs::create_dir_all(dir.join("generated")).unwrap();
    let file = dir.join("main.ts");
    let source = "var list = new Array();\nvar options = new Object();\nhttps.request({rejectUnauthorized:false});\n";
    for f in [
        &file,
        &root.join("other.ts"),
        &dir.join("generated/more.ts"),
    ] {
        fs::write(f, source).unwrap();
    }
    let groups = vec!["Performance".to_string()];
    let task = TaskContext::default();
    let rows = service
        .lint_selection(root, Some(&dir), &groups, None, &task)
        .unwrap();
    assert_eq!(rows.len(), 2, "{rows:?}");
    assert!(rows.iter().all(|d| d.file == file));
    let selected = service
        .fix_lint_findings(&file, source, &rows[..1])
        .unwrap();
    assert_eq!(selected.len(), 1);
    assert_eq!(
        TextEdit::apply_all(source, &selected).unwrap(),
        source.replace("new Array()", "[]")
    );
    assert!(
        service
            .fix_lint_findings(&file, &format!("\n{source}"), &rows[..1])
            .unwrap()
            .is_empty()
    );
    let changes = [LintChange {
        relative_path: "src/main.ts".into(),
        source: source.into(),
        lines: std::iter::once(1..2).collect(),
    }];
    let incremental = service
        .lint_selection(root, Some(&file), &groups, Some(&changes), &task)
        .unwrap();
    assert_eq!(incremental, &rows[1..]);
    let security = service
        .lint_selection(root, Some(&file), &["Security".into()], None, &task)
        .unwrap();
    assert_eq!(security.len(), 1);
    let fixed = service.fix_lint_findings(&file, source, &security).unwrap();
    assert_eq!(
        TextEdit::apply_all(source, &fixed).unwrap(),
        source.replace("false", "true")
    );
    assert!(
        service
            .lint_selection(root, Some(&dir.join("../other.ts")), &[], None, &task)
            .is_err()
    );
    task.cancel();
    assert!(
        service
            .lint_selection(root, None, &[], None, &task)
            .is_err()
    );
}

#[test]
fn permission_and_capability_checks_do_not_leak_between_siblings_functions_or_callbacks() {
    let service = LspManager::in_process();
    let source = r#"// canIUse("SystemCapability.Sensors.MiscDevice")
const s = 'verifyAccessToken';
function ok() {
  if (canIUse('SystemCapability.Sensors.MiscDevice')) {
    vibrator.startVibration(1);
    later(() => {vibrator.startVibration(2);});
  } else { vibrator.startVibration(3); }
  vibrator.startVibration(4);
  atManager.checkAccessToken(id,'ohos.permission.READ_PASTEBOARD');
  pasteboard.getData();
  camera.getCameraManager(context);
  JSON.parse('want.parameters');
}
function other() {
  pasteboard.getData();
  if (!canIUse('SystemCapability.Sensors.MiscDevice')) return;
  vibrator.startVibration(5);
}
function unrelated(){
  if(canIUse('SystemCapability.Other')){vibrator.startVibration(6);}
  if(deviceInfo.sdkApiVersion>=12){vibrator.startVibration(7);}
}"#;
    let rows = service
        .lint_document(Path::new("guard.ets"), source)
        .unwrap();
    let lines = |code: &str| {
        by_code(&rows, code)
            .into_iter()
            .map(|d| d.line)
            .collect::<Vec<_>>()
    };
    assert_eq!(
        lines("@compatibility/check-device-api"),
        [6, 7, 8, 20],
        "{rows:?}"
    );
    assert_eq!(lines("@security/check-privacy-permission"), [11, 15]);
    assert!(lines("@security/validate-want-parameters").is_empty());
}

#[test]
fn save_updates_existing_alias_in_place_without_losing_unknown_rules_comments_or_options() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("code-linter.json5");
    let text = "{\r\n  // owner\r\n  ruleSet: [],\r\n  rules: {'no-var': ['warn', /* keep */ {allow:['foo']}], 'extension/custom': 'error',},\r\n  vendor: 'retain',\r\n}\r\n";
    fs::write(&file, text).unwrap();
    let service = LspManager::in_process();
    let mut rules = service.load_lint_rules(dir.path()).unwrap();
    let rule = rules.iter_mut().find(|r| r.code == "arkts-no-var").unwrap();
    rule.severity = DiagnosticSeverity::Hint;
    service.save_lint_rules(dir.path(), &rules).unwrap();
    assert_eq!(
        fs::read_to_string(&file).unwrap(),
        text.replace("'warn'", "\"hint\"")
    );
    let persisted = service.load_lint_rules(dir.path()).unwrap();
    assert_eq!(
        persisted
            .iter()
            .find(|r| r.code == "arkts-no-var")
            .unwrap()
            .severity,
        DiagnosticSeverity::Hint
    );
    fs::write(&file, "{rules: []}").unwrap();
    assert!(service.save_lint_rules(dir.path(), &rules).is_err());
    assert_eq!(fs::read_to_string(&file).unwrap(), "{rules: []}");
}

#[test]
fn scoped_arkts_repairs_use_sibling_rtl_resources_and_ignore_user_options() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let service = LspManager::in_process();
    fs::create_dir_all(root.join("src/main/resources/ar/element")).unwrap();
    let directory = root.join("src/main/ets");
    fs::create_dir_all(&directory).unwrap();
    let file = directory.join("Page.ets");
    let text = "function display() { view.textAlign(TextAlign.Left); }\nconst config = {rejectUnauthorized: false};\n";
    fs::write(&file, text).unwrap();
    let rows = service
        .lint_selection(root, Some(&directory), &[], None, &TaskContext::default())
        .unwrap();
    assert_eq!(
        by_code(&rows, "@i18n/left-right-attribute").len(),
        1,
        "{rows:?}"
    );
    assert!(by_code(&rows, "@security/no-tls-verification-bypass").is_empty());
    let edits = service.fix_lint_findings(&file, text, &rows).unwrap();
    assert_eq!(
        TextEdit::apply_all(text, &edits).unwrap(),
        text.replace("TextAlign.Left", "TextAlign.Start")
    );
}
