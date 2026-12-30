use open_deveco_core::{
    DiagnosticSeverity, LanguageId, LspService, TextEdit, TextPosition, TextRange,
};
use open_deveco_lsp::LspManager;
use std::{fs, path::Path};

fn codes(d: &[open_deveco_core::Diagnostic]) -> Vec<&str> {
    d.iter().filter_map(|d| d.code.as_deref()).collect()
}

#[test]
fn live_policy_scopes_project_and_uses_dirty_buffers() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let config = root.join("code-linter.json5");
    let file = root.join("entry/src/Main.ets");
    for name in [
        "entry/src/Main.ets",
        "entry/src/Other.ts",
        "entry/src/ignored/X.ets",
        "entry/src/build/G.ets",
        "entry/src/oh_modules/X.ets",
        "abc/X.ets",
        "entry/test/X.ets",
    ] {
        let path = root.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, "var x = 3;").unwrap();
    }
    let m = LspManager::new();
    m.configure_workspace(root, &Default::default());
    let source = "var x = 1; if (x != 1) {}";
    m.open_document(&file, LanguageId::ArkTs, source).unwrap();
    fs::write(
        &config,
        r#"{// custom
        files:["entry/src/**/*.{ets,ts}"],ignore:["**/ignored/**"],ruleSet:["recommended"],
        rules:{"@arkts/no-var":"off","eqeqeq":["error","always"]},}"#,
    )
    .unwrap();
    let doc = m.lint_document(&file, source).unwrap();
    assert_eq!(codes(&doc), ["eqeqeq"]);
    assert_eq!(doc[0].severity, DiagnosticSeverity::Error);
    assert_eq!(m.lint_workspace(root).unwrap(), doc);
    assert_eq!(m.fix_document(&file, source).unwrap().len(), 1);
    fs::write(
        &config,
        r#"{
            files: ["entry/src/**/*.ets"],
            ignore: ["**/ignored"],
            rules: {"arkts-no-var": "warn", eqeqeq: "off"}
        }"#,
    )
    .unwrap();
    let next = m.lint_workspace(root).unwrap();
    assert_eq!(codes(&next), ["arkts-no-var"]);
    assert_eq!(next[0].severity, DiagnosticSeverity::Warning);
    assert_eq!(m.lint_document(&file, source).unwrap(), next);
    assert!(
        m.lint_document(&root.join("abc/X.ets"), source)
            .unwrap()
            .is_empty()
    );
    assert!(
        m.fix_document(&root.join("abc/X.ets"), source)
            .unwrap()
            .is_empty()
    );
    fs::write(&config, "{rules:{'no-var':'oops'}}").unwrap();
    assert!(m.lint_workspace(root).is_err());
    fs::remove_file(config).unwrap();
    assert_eq!(m.lint_document(&file, source).unwrap().len(), 2);
}

#[test]
fn precise_operators_and_edits_skip_comments_literals_and_hoisting() {
    let m = LspManager::new();
    let file = Path::new("Example.ets");
    let src = "const s = '云🌟 var =='; var x = 1; var y = 2;\r\nif (x /* == */ == y && y != 2) {} // !=\r\n";
    let diags = m.lint_document(file, src).unwrap();
    assert_eq!(diags.len(), 4, "{diags:?}");
    let fixes = m.fix_document(file, src).unwrap();
    assert_eq!(fixes.len(), 4);
    assert_eq!(
        fixes[0].range.start.column,
        "const s = '云🌟 var =='; ".encode_utf16().count() as u32
    );
    let result = TextEdit::apply_all(src, &fixes).unwrap();
    assert_eq!(
        result,
        "const s = '云🌟 var =='; let x = 1; let y = 2;\r\nif (x /* == */ === y && y !== 2) {} // !=\r\n"
    );
    assert!(m.fix_document(file, &result).unwrap().is_empty());
    assert!(
        m.fix_document(file, "function f(){print(x); var x = 1;}")
            .unwrap()
            .is_empty()
    );
    assert!(m.fix_document(file, "var x = ;").unwrap().is_empty());
    let range = TextRange {
        start: TextPosition { line: 1, column: 0 },
        end: TextPosition {
            line: 1,
            column: 36,
        },
    };
    let actions = m.code_actions(file, src, range).unwrap();
    assert_eq!(
        actions
            .iter()
            .filter(|a| a.title.contains("strict equality"))
            .count(),
        2
    );
}

#[test]
fn arkui_structure_callbacks_and_semantic_rules() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    fs::write(
        root.join("code-linter.json5"),
        "{ruleSet:['strict','performance','security']}",
    )
    .unwrap();
    let m = LspManager::new();
    m.configure_workspace(root, &Default::default());
    let file = root.join("Card.ets");
    let src = r#"@Entry
@Component
struct Broken { }
@Component
struct Card {
  items: number[] = [1,2]
  build() {
    Column() {
      Text(new Date().toString()).onClick(() => { new Date() })
      ForEach(this.items, (x: number) => { Text(x.toString()) })
    }
  }
}
function demo(evalLocal: Function) {
  let changed = 0
  changed++
  let stable = changed
  const token = "sample"
  cryptoFramework.createMd("MD5")
  console.info(stable)
  evalLocal("value")
}
"#;
    let d = m.lint_document(&file, src).unwrap();
    let ids = codes(&d);
    for id in [
        "arkui-entry-build",
        "@performance/no-new-in-build",
        "@performance/prefer-lazy-foreach",
        "@arkui/foreach-key",
        "@security/no-hardcoded-credentials",
        "@security/no-weak-crypto",
        "prefer-const",
        "@typescript-eslint/no-unused-vars",
    ] {
        assert_eq!(ids.iter().filter(|&&k| k == id).count(), 1, "{id} {d:?}");
    }
    assert_eq!(ids.len(), 8, "{d:?}");
    assert!(d.iter().all(|d| !d.message.contains("sample")));
}

#[test]
fn configured_formatter_preserves_arkui_comments_and_is_idempotent() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let file = root.join("Main.ets");
    let m = LspManager::new();
    m.configure_workspace(root, &Default::default());
    fs::write(
        root.join("code-linter.json5"),
        "{formatter: {indentWidth:4, quoteStyle:'double', trailingComma:'none', semi:false, lineWidth:48}}",
    ).unwrap();
    let src = "@Entry\n@Component\nstruct Home { build(){Column(){// 标签\nText('hello').fontSize(15).fontColor(Color.Red).padding({left:2,right:4,})\n}.width('100%') /* end */\n}}";
    let result = m.format_document(&file, src).unwrap();
    for token in [
        "\n    build()",
        "// 标签",
        "/* end */",
        r#""hello""#,
        ".width(",
        ".fontColor(",
    ] {
        assert!(result.contains(token), "{token} {result}");
    }
    assert!(!result.contains("right: 4,"));
    assert!(m.lint_document(&file, &result).unwrap().is_empty());
    assert_eq!(m.format_document(&file, &result).unwrap(), result);
}

#[test]
fn script_rules_respect_scope_and_preserve_intentional_null_checks() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let file = root.join("Scanner.ets");
    fs::write(
        root.join("code-linter.json5"),
        "{ruleSet:['strict','security','performance']}",
    )
    .unwrap();
    let lsp = LspManager::new();
    let source = r#"type Pair = A & B
type Options = { enabled: boolean }
type Key = symbol
type Copy<T> = { [P in keyof T]: T[P] }
function locally(setTimeout: Function) { setTimeout("value", 20) }
function simple() {
  setTimeout("value", 20)
  setTimeout(() => {}, 20)
  new Function("return 1")
  console.info("MD5")
  cryptoFramework.createMd('SHA256')
}
@Component
struct ListView {
  build() {
    Text(fs.readTextSync("file")).onClick(() => { fs.readTextSync("file") })
  }
}
"#;
    let diags = lsp.lint_document(&file, source).unwrap();
    assert_eq!(
        codes(&diags),
        [
            "@arkts/no-intersection-types",
            "@arkts/no-obj-literals-as-types",
            "@arkts/no-symbol",
            "@arkts/no-mapped-types",
            "@security/no-implied-eval",
            "@security/no-new-func",
            "@performance/no-sync-in-build"
        ],
        "{diags:?}"
    );
    assert!(
        lsp.fix_document(&file, "if (x == (null) || (void 0) != y) {}")
            .unwrap()
            .is_empty()
    );
    let text = "if (x == null || y != undefined) { debugger /* keep */; }";
    let fixes = lsp.fix_document(&file, text).unwrap();
    assert_eq!(
        TextEdit::apply_all(text, &fixes).unwrap(),
        "if (x == null || y != undefined) {  /* keep */; }"
    );
}

#[test]
fn explicit_overrides_work_without_presets_and_do_not_generate_disabled_fixes() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let file = root.join("entry/src/main/Test.ets");
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(root.join("entry/build-profile.json5"), "{}").unwrap();
    fs::write(
        root.join("code-linter.json5"),
        r#"{ruleSet:[],rules:{'@typescript-eslint/no-explicit-any':2, 'no-var':0}}"#,
    )
    .unwrap();
    let m = LspManager::new();
    let source = "function f(x: any) { var n = 1; return x == n; }";
    let diags = m.lint_document(&file, source).unwrap();
    assert_eq!(codes(&diags), ["@typescript-eslint/no-explicit-any"]);
    assert_eq!(diags[0].severity, DiagnosticSeverity::Error);
    assert!(m.fix_document(&file, source).unwrap().is_empty());
    let actions = m.code_actions(&file, source, TextRange::default()).unwrap();
    assert!(
        !actions
            .iter()
            .any(|a| a.title.contains("'var'") || a.title.contains("strict equality"))
    );
}

#[test]
fn file_scope_overrides_change_diagnostics_and_removal_restores_the_default() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let source = "var scoped = 1;\n";
    let src_file = root.join("src/main.ets");
    let tests_file = root.join("tests/main.ets");
    for file in [&src_file, &tests_file] {
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, source).unwrap();
    }
    fs::write(
        root.join("code-linter.json5"),
        "{ruleSet:['recommended'],rules:{'arkts-no-var':'warn'},overrides:[{files:['tests/**'],rules:{'arkts-no-var':'error'}}]}",
    )
    .unwrap();
    let lsp = LspManager::in_process();
    lsp.configure_workspace(root, &Default::default());
    let first = |file: &Path| {
        let rows = lsp.lint_document(file, source).unwrap();
        let row = rows
            .iter()
            .find(|d| d.code.as_deref() == Some("arkts-no-var"))
            .unwrap_or_else(|| panic!("missing diagnostic for {}: {rows:?}", file.display()));
        row.severity
    };
    assert_eq!(first(&src_file), DiagnosticSeverity::Warning);
    assert_eq!(first(&tests_file), DiagnosticSeverity::Error);
    let workspace = lsp.lint_workspace(root).unwrap();
    let severity_at = |file: &Path| {
        workspace
            .iter()
            .find(|d| d.file == file && d.code.as_deref() == Some("arkts-no-var"))
            .map(|d| d.severity)
    };
    assert_eq!(severity_at(&src_file), Some(DiagnosticSeverity::Warning));
    assert_eq!(severity_at(&tests_file), Some(DiagnosticSeverity::Error));

    let mut rules = lsp.load_lint_rules(root).unwrap();
    let rule = rules.iter_mut().find(|r| r.code == "arkts-no-var").unwrap();
    assert_eq!(rule.scopes.len(), 1);
    assert_eq!(rule.scopes[0].files, ["tests/**"]);
    assert_eq!(rule.scopes[0].severity, DiagnosticSeverity::Error);
    rule.scopes.clear();
    lsp.save_lint_rules(root, &rules).unwrap();
    let reloaded = lsp.load_lint_rules(root).unwrap();
    let rule = reloaded.iter().find(|r| r.code == "arkts-no-var").unwrap();
    assert!(rule.scopes.is_empty());
    assert_eq!(rule.severity, DiagnosticSeverity::Warning);
    assert_eq!(first(&src_file), DiagnosticSeverity::Warning);
    assert_eq!(first(&tests_file), DiagnosticSeverity::Warning);
    assert_eq!(
        lsp.lint_document(&tests_file, source)
            .unwrap()
            .into_iter()
            .find(|d| d.code.as_deref() == Some("arkts-no-var"))
            .unwrap()
            .severity,
        DiagnosticSeverity::Warning
    );
}

#[test]
fn scope_overrides_resolve_conflicts_first_match_and_inherit_defaults() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let files = [
        ("tests/unit.ets", "tests/**"),
        ("src/unit.ets", "src/**"),
        ("tests/generated/unit.ets", "tests/generated/**"),
    ];
    for (relative, _) in files {
        let file = root.join(relative);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, "var x = 1;\n").unwrap();
    }
    fs::write(
        root.join("code-linter.json5"),
        r#"{
            ruleSet: ['recommended'],
            rules: {'arkts-no-var': 'warn'},
            overrides: [
                {files: ['tests/**'], rules: {'arkts-no-var': 'error'}},
                {files: ['tests/generated/**'], rules: {'arkts-no-var': 'hint'}},
            ],
        }"#,
    )
    .unwrap();
    let lsp = LspManager::in_process();
    lsp.configure_workspace(root, &Default::default());
    let severity = |name: &str| {
        lsp.lint_document(&root.join(name), "var x = 1;\n")
            .unwrap()
            .into_iter()
            .find(|d| d.code.as_deref() == Some("arkts-no-var"))
            .unwrap()
            .severity
    };
    // `tests/generated` matches both scopes; the first scope in the list wins.
    assert_eq!(
        severity("tests/generated/unit.ets"),
        DiagnosticSeverity::Error
    );
    assert_eq!(severity("tests/unit.ets"), DiagnosticSeverity::Error);
    assert_eq!(severity("src/unit.ets"), DiagnosticSeverity::Warning);

    let mut rules = lsp.load_lint_rules(root).unwrap();
    let rule = rules.iter_mut().find(|r| r.code == "arkts-no-var").unwrap();
    assert_eq!(rule.scopes.len(), 2);
    assert_eq!(rule.scopes[0].files, ["tests/**"]);
    assert_eq!(rule.scopes[1].files, ["tests/generated/**"]);
    let config = fs::read_to_string(root.join("code-linter.json5")).unwrap();
    assert!(config.contains("tests/**"));
    // Add a new scope override and update an existing one; unrelated entries survive.
    rule.scopes[0].severity = DiagnosticSeverity::Information;
    rule.scopes.push(open_deveco_core::LintRuleScope {
        files: vec!["src/**".into()],
        enabled: true,
        severity: DiagnosticSeverity::Hint,
    });
    lsp.save_lint_rules(root, &rules).unwrap();
    let reloaded = lsp.load_lint_rules(root).unwrap();
    let rule = reloaded.iter().find(|r| r.code == "arkts-no-var").unwrap();
    assert_eq!(rule.scopes.len(), 3);
    assert_eq!(severity("tests/unit.ets"), DiagnosticSeverity::Information);
    assert_eq!(severity("src/unit.ets"), DiagnosticSeverity::Hint);
}

#[test]
fn combined_arkts_type_rule_respects_more_specific_overrides() {
    let temp = tempfile::tempdir().unwrap();
    let file = temp.path().join("Types.ets");
    let config = temp.path().join("code-linter.json5");
    let lsp = LspManager::new();
    let text = "function f(x: unknown, y: any) {}";
    fs::write(
        &config,
        "{ruleSet: [], rules: {'@arkts/no-any-unknown': 'warn'}}",
    )
    .unwrap();
    assert_eq!(
        codes(&lsp.lint_document(&file, text).unwrap()),
        ["@arkts/no-any-unknown", "@arkts/no-any-unknown"]
    );
    fs::write(
        &config,
        "{ruleSet: ['strict'], rules: {'@arkts/no-unknown':'warn', 'arkts-no-any-unknown':'off'}}",
    )
    .unwrap();
    assert_eq!(
        codes(&lsp.lint_document(&file, text).unwrap()),
        ["@arkts/no-unknown"]
    );
}
