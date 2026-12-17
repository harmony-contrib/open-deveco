//! Exercises the real Rust guest across the component ABI and the desktop LSP boundary.
//! See scripts/test-plugin.sh. Ordinary workspace tests require no wasm32 target.
use open_deveco_core::plugin::{PluginService, Request};
use open_deveco_core::{LanguageId, LspService, SyntaxService, TextPosition};
use open_deveco_lsp::LspManager;
use open_deveco_plugin::PluginHost;
use serde_json::json;
use std::path::Path;
use std::sync::Arc;

#[test]
#[ignore = "run scripts/test-plugin.sh to build the wasm32-wasip2 guest first"]
fn rust_guest_to_desktop() {
    let profile = tempfile::tempdir().unwrap();
    let root = profile.path().to_owned();
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/plugins/demo-tools");
    let host = PluginHost::open(root.clone()).unwrap();
    let id = host.install(&source).unwrap();
    assert_eq!(id, "example.demo-tools");
    assert!(host.catalog().commands.is_empty());
    let mut request = Request {
        kind: "command".into(),
        command: format!("{id}.uppercase"),
        language: "demo".into(),
        target: "sample.demo".into(),
        selection: "abcß".into(),
        data: json!({"location":"editor.context"}),
        ..Default::default()
    };
    assert!(host.invoke(request.clone()).is_err());
    host.set_enabled(&id, true).unwrap();
    assert_eq!(
        host.invoke(request.clone())
            .unwrap()
            .replace_selection
            .as_deref(),
        Some("ABCSS")
    );
    let stale = host.catalog().generation;
    host.reload(&id).unwrap();
    request.generation = stale;
    assert!(host.invoke(request.clone()).is_err());
    request.generation = 0;
    request.data["read_only"] = true.into();
    assert!(host.invoke(request.clone()).is_err());
    request.selection.clear();
    request.data["read_only"] = false.into();
    assert!(host.invoke(request.clone()).is_err());
    for location in [
        "editorTab.context",
        "projectTree.context",
        "toolbar",
        "statusBar",
    ] {
        let result = host
            .invoke(Request {
                kind: "command".into(),
                command: format!("{id}.inspect"),
                target: "Other.demo".into(),
                data: json!({"location":location}),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(result.data["panel"]["rows"][0]["value"], "Other.demo");
    }
    let catalog = host.catalog();
    let metric = catalog
        .contributions("example.text-metrics", 1)
        .next()
        .unwrap();
    let result = host
        .invoke(Request {
            kind: "extension".into(),
            command: metric.id.clone(),
            data: json!("two words"),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(result.data, 2);
    let report = host
        .invoke(Request {
            kind: "extension".into(),
            command: format!("{id}.tests"),
            data: json!({"action":"run"}),
            ..Default::default()
        })
        .unwrap();
    let report = open_deveco_plugin::tools::validate_report(
        "test.runner",
        serde_json::from_value(report.data).unwrap(),
    )
    .unwrap();
    let open_deveco_core::plugin::ToolReport::Tests { cases } = report else {
        panic!("wrong report")
    };
    assert_eq!(cases.len(), 3);
    assert!(
        cases
            .iter()
            .all(|c| c.status == open_deveco_core::plugin::TestStatus::Passed)
    );
    for (operation, count, status) in [
        (json!({"action":"discover"}), 3, "discovered"),
        (
            json!({"action":"runCase","suite":"Demo syntax","name":"Comment"}),
            1,
            "passed",
        ),
    ] {
        let response = host
            .invoke(Request {
                kind: "extension".into(),
                command: format!("{id}.tests"),
                data: operation.clone(),
                ..Default::default()
            })
            .unwrap();
        let cases = response.data["cases"].as_array().unwrap();
        assert_eq!(cases.len(), count);
        assert!(cases.iter().all(|c| c["status"] == status));
        if count == 1 {
            assert_eq!(cases[0]["name"], "Comment");
        }
        open_deveco_plugin::tools::validate_cases(
            &serde_json::from_value(operation).unwrap(),
            &serde_json::from_value(response.data).unwrap(),
        )
        .unwrap();
    }
    let mut editor = Request {
        kind: "editor".into(),
        command: format!("{id}.editor"),
        target: "sample.demo".into(),
        text: "fn greet() {\r\n}\r\n".into(),
        data: json!({"event":"open","read_only":false}),
        ..Default::default()
    };
    assert!(
        !host
            .catalog()
            .actions("commandPalette", &Default::default())
            .iter()
            .any(|a| a.command.id == format!("{id}.apply"))
    );
    let opened = host.invoke(editor.clone()).unwrap();
    assert_eq!(opened.data["panel"]["fields"][0]["value"], "fn greet() {");
    editor.data = json!({"event":"submit","read_only":false,"action":format!("{id}.apply"),
        "panel":{"id":editor.command,"values":{"header":"fn hello() {"}}});
    assert_eq!(
        host.invoke(editor.clone()).unwrap().data["editor"]["text"],
        "fn hello() {\r\n}\r\n"
    );
    editor.data["read_only"] = true.into();
    assert!(host.invoke(editor).is_err());
    host.set_workspace(Some(profile.path()));
    exercise_host_api(&host, profile.path(), &id);
    let response = host
        .invoke(Request {
            kind: "extension".into(),
            command: format!("{id}.tests"),
            data: json!({"action":"coverage"}),
            ..Default::default()
        })
        .unwrap();
    let coverage = open_deveco_plugin::tools::validate_report(
        "test.runner",
        serde_json::from_value(response.data).unwrap(),
    )
    .unwrap();
    let open_deveco_core::plugin::ToolReport::Coverage { files } = coverage else {
        panic!("expected test coverage")
    };
    assert_eq!(files.len(), 1);
    assert_eq!(files[0].path, "demo-tools/input/sample.demo");
    assert_eq!(
        files[0]
            .lines
            .iter()
            .map(|l| (l.line, l.hits))
            .collect::<Vec<_>>(),
        [(2, 1)]
    );
    assert_eq!(
        files[0]
            .functions
            .iter()
            .map(|f| (f.line, f.name.as_str(), f.hits))
            .collect::<Vec<_>>(),
        [(1, "greet", 1)]
    );
    exercise_annotations(&host, &id);
    host.invoke(Request {
        kind: "extension".into(),
        command: format!("{id}.events"),
        data: json!({"point":"ide.events","event":"document.saved","file":"sample.demo"}),
        ..Default::default()
    })
    .unwrap();
    let preview = || Request {
        kind: "command".into(),
        command: format!("{id}.preview"),
        settings: [("heading".into(), json!("forged"))].into(),
        data: json!({"location":"menu.code","panel":{"id":"example.demo-tools.window","values":{"phrase":"example test","uppercase":true,"delimiter":"dash"}}}),
        ..Default::default()
    };
    let generation = host.catalog().generation;
    let reply = host.invoke(preview()).unwrap();
    assert_eq!(reply.data["panel"]["title"], "Demo Tools");
    assert_eq!(reply.data["panel"]["rows"][0]["value"], "EXAMPLE-TEST");
    assert_eq!(reply.data["panel"]["rows"][1]["value"], "1");
    assert_eq!(reply.data["panel"]["rows"][2]["value"], "1");
    assert_eq!(generation, host.catalog().generation);
    host.set_settings(
        &id,
        generation,
        [("heading".into(), json!("Preview"))].into(),
    )
    .unwrap();
    assert!(
        host.set_settings(&id, generation, Default::default())
            .is_err()
    );
    host.set_theme(Some("example.demo-tools.ocean")).unwrap();
    drop(host);

    let host = Arc::new(
        PluginHost::open(root)
            .unwrap()
            .with_builtin_languages(&[
                include_str!("../../../plugins/arkts/extension.toml"),
                include_str!("../../../plugins/cpp/extension.toml"),
            ])
            .unwrap(),
    );
    assert_eq!(
        host.catalog().active_theme.as_deref(),
        Some("example.demo-tools.ocean")
    );
    let reply = host.invoke(preview()).unwrap();
    assert_eq!(reply.data["panel"]["title"], "Preview");
    assert_eq!(reply.data["panel"]["rows"][1]["value"], "2");
    let lsp = LspManager::with_plugins(host.clone());
    let arkts = profile.path().join("Index.ets");
    assert_eq!(
        LanguageId::from_path(&arkts, &host.catalog()),
        LanguageId::ArkTs
    );
    let arkts_source = "demo";
    lsp.open_document(&arkts, LanguageId::ArkTs, arkts_source)
        .unwrap();
    let arkts_items = || {
        lsp.complete(&arkts, arkts_source, TextPosition { line: 0, column: 4 })
            .unwrap()
    };
    assert!(
        arkts_items()
            .iter()
            .any(|item| item.label == "demoGreeting")
    );
    assert!(
        host.catalog()
            .providers_for_path(&arkts)
            .iter()
            .any(|l| l.adapter == "arkts-lsp")
    );
    host.set_enabled("open-deveco.arkts", false).unwrap();
    lsp.refresh_plugins();
    assert!(
        arkts_items()
            .iter()
            .any(|item| item.label == "demoGreeting")
    );
    assert!(
        !host
            .catalog()
            .providers_for_path(&arkts)
            .iter()
            .any(|l| l.adapter == "arkts-lsp")
    );
    host.set_enabled("open-deveco.arkts", true).unwrap();
    lsp.refresh_plugins();
    let path = profile.path().join("sample.demo");
    let syntax = Arc::new(open_deveco_syntax::SyntaxManager::new(host.clone()));
    let reader = Arc::downgrade(&syntax);
    host.set_syntax_reader(Arc::new(move |language, text| {
        reader
            .upgrade()
            .unwrap()
            .syntax_tree(language, text)
            .map_err(|e| e.to_string())
    }))
    .unwrap();
    let code = "// 🌍\nfunction 你好(): number { return 5; }";
    let tree = syntax
        .structure("plugin:demots", Path::new("hello.demots"), code)
        .unwrap();
    let runnable = tree.runnables.first().expect("expected function command");
    assert_eq!(runnable.name, "你好");
    let result = host
        .invoke(Request {
            kind: "command".into(),
            language: "demots".into(),
            target: "hello.demots".into(),
            command: runnable.kind.clone(),
            text: code.into(),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(result.data["panel"]["rows"][0]["value"], "你好");
    let tokens = syntax
        .highlight("plugin:demolite", "fn main() { return 42 }")
        .unwrap();
    assert_eq!(tokens.first().unwrap().scope, "keyword.control.demo");
    assert!(tokens.iter().any(|t| t.scope == "constant.numeric"));
    let lite = profile.path().join("example.demolite");
    lsp.open_document(&lite, LanguageId::Plugin, "").unwrap();
    assert!(
        lsp.complete(&lite, "", TextPosition::default())
            .unwrap()
            .iter()
            .any(|c| c.label == "say")
    );
    let text = "hello TODO   ";
    let pos = TextPosition::default();
    let language = LanguageId::from_path(&path, &host.catalog());
    assert_eq!(language, LanguageId::Plugin);
    lsp.open_document(&path, language, text).unwrap();
    assert!(
        lsp.complete(&path, text, pos)
            .unwrap()
            .iter()
            .any(|item| item.label == "hello")
    );
    assert_eq!(
        lsp.hover(&path, text, pos).unwrap().unwrap().contents,
        "Demo language"
    );
    let diagnostics = lsp.lint_document(&path, text).unwrap();
    assert_eq!(diagnostics.len(), 1);
    assert_eq!(diagnostics[0].file, path);
    assert_eq!(lsp.format_document(&path, text).unwrap(), "hello TODO\n");
    let declaration = "fn greet() {}";
    lsp.change_document(&path, language, declaration).unwrap();
    assert!(
        syntax
            .highlight("plugin:demo", declaration)
            .unwrap()
            .iter()
            .any(|t| t.scope == "function" && &declaration[t.range.clone()] == "greet")
    );
    assert_eq!(
        lsp.document_symbols(&path, declaration).unwrap()[0].name,
        "greet"
    );
    assert!(
        lsp.workspace_symbols("gree")
            .unwrap()
            .iter()
            .any(|s| s.name == "greet" && s.file == path)
    );
    // Include a caller that has never been opened in the editor.
    let call = profile.path().join("call.demo");
    let usage = "greet() // greet()";
    std::fs::write(&path, declaration).unwrap();
    std::fs::write(&call, usage).unwrap();
    host.set_workspace(Some(profile.path()));
    lsp.configure_workspace(profile.path(), &Default::default());
    lsp.open_document(&path, language, declaration).unwrap();
    lsp.open_document(&call, language, usage).unwrap();
    let unopened = profile.path().join("unopened.demo");
    std::fs::write(&unopened, "fn hidden() { greet() }").unwrap();
    lsp.set_workspace_files(
        profile.path(),
        vec![path.clone(), call.clone(), unopened.clone()],
    );
    assert!(lsp.index_workspace().unwrap() >= 1);
    assert!(
        lsp.workspace_symbols("hidden")
            .unwrap()
            .iter()
            .any(|entry| entry.file == unopened)
    );
    assert_eq!(
        lsp.goto_definition(&call, usage, pos)
            .unwrap()
            .unwrap()
            .file,
        path
    );
    assert_eq!(lsp.references(&call, usage, pos, false).unwrap().len(), 2);
    let proposed = lsp.rename(&call, usage, pos, "salute").unwrap().unwrap();
    assert_eq!(proposed.file_edits.len(), 3);
    assert!(
        proposed
            .file_edits
            .iter()
            .all(|file| file.edits.len() == 1 && file.edits[0].new_text == "salute")
    );
    lsp.validate_workspace_edit(&proposed).unwrap();
    lsp.change_document(&path, language, "fn changed() {}")
        .unwrap();
    assert!(lsp.validate_workspace_edit(&proposed).is_err());
    assert_eq!(std::fs::read_to_string(&call).unwrap(), usage);
    exercise_refactors(&host, syntax, profile.path());
    host.set_enabled(&id, false).unwrap();
    assert!(
        arkts_items()
            .iter()
            .all(|item| item.label != "demoGreeting")
    );
    let catalog = host.catalog();
    assert!(
        catalog
            .languages
            .iter()
            .all(|l| !l.adapter.is_empty() && l.plugin_id != id)
            && catalog.commands.is_empty()
            && catalog.extensions.is_empty()
    );
    assert!(
        catalog.themes.is_empty() && catalog.active_theme.is_none() && catalog.menus.is_empty()
    );
    assert_eq!(
        LanguageId::from_path(&path, &catalog),
        LanguageId::PlainText
    );
    assert_eq!(
        LanguageId::from_path(Path::new("Index.ets"), &catalog),
        LanguageId::ArkTs
    );
    host.uninstall(&id).unwrap();
    assert_eq!(host.catalog().plugins.len(), 2);
    assert!(host.catalog().plugins.iter().all(|p| p.builtin));
    host.install(&source).unwrap();
    host.set_enabled(&id, true).unwrap();
    assert_eq!(
        host.invoke(preview()).unwrap().data["panel"]["rows"][1]["value"],
        "1"
    );
}

fn exercise_host_api(host: &PluginHost, root: &Path, id: &str) {
    use open_deveco_core::plugin::host::{HostEvent, Project, ProjectModule};
    use std::fs;
    use std::sync::mpsc::sync_channel;

    let command = || Request {
        kind: "command".into(),
        command: format!("{id}.report"),
        ..Default::default()
    };
    let (sender, receiver) = sync_channel(1);
    host.set_event_sender(sender).unwrap();
    assert!(
        host.invoke(command())
            .unwrap_err()
            .contains("No active project")
    );
    host.set_project(
        root,
        Some(Project {
            name: "Demo project".into(),
            modules: vec![ProjectModule {
                name: "entry".into(),
                kind: "entry".into(),
                targets: vec!["default".into()],
                ..Default::default()
            }],
            ..Default::default()
        }),
    );
    let input = root.join("demo-tools/input");
    let output = root.join("demo-tools/output");
    fs::create_dir_all(&input).unwrap();
    fs::create_dir_all(&output).unwrap();
    fs::write(
        input.join("sample.demo"),
        "fn greet() {\n  hello(\"你好\")\n}\n",
    )
    .unwrap();
    let generation = host.catalog().generation;
    let reply = host.invoke(command()).unwrap();
    assert_eq!(reply.data["panel"]["rows"][0]["value"], "Demo project");
    assert_eq!(reply.data["panel"]["rows"][2]["value"], "3");
    assert_eq!(
        receiver.try_recv().unwrap(),
        HostEvent {
            plugin_id: id.into(),
            generation,
            topic: "report.created".into(),
            data: json!({"lines":3,"modules":1})
        }
    );
    let report = output.join("report.txt");
    assert_eq!(
        fs::read_to_string(&report).unwrap(),
        format!("Project: Demo project\nModules: 1\nSample lines: 3\nGenerated by: {id}\n")
    );
    fs::write(&report, "user edits").unwrap();
    assert!(host.invoke(command()).is_err());
    assert_eq!(fs::read_to_string(&report).unwrap(), "user edits");
    assert!(receiver.try_recv().is_err());
    assert_eq!(host.catalog().generation, generation);
}

fn exercise_annotations(host: &PluginHost, id: &str) {
    let request = Request {
        kind: "extension".into(),
        command: format!("{id}.annotations"),
        target: "example.demo".into(),
        text: "fn main() {\n😀 TODO\n}".into(),
        ..Default::default()
    };
    let response = host.invoke(request.clone()).unwrap();
    let annotations = response.data["annotations"].as_array().unwrap();
    assert_eq!(annotations.len(), 3);
    assert_eq!(annotations[0]["kind"], "lens");
    assert_eq!(annotations[0]["command"], format!("{id}.inspect"));
    assert_eq!(annotations[1]["kind"], "gutter");
    assert_eq!(annotations[2]["kind"], "decoration");
    assert_eq!(annotations[2]["line"], 1);
    assert_eq!(annotations[2]["column"], 3);
    assert_eq!(annotations[2]["end_column"], 7);
    assert!(
        host.invoke(Request {
            target: "other.ets".into(),
            ..request
        })
        .is_err()
    );
}

fn exercise_refactors(
    host: &Arc<PluginHost>,
    syntax: Arc<open_deveco_syntax::SyntaxManager>,
    root: &Path,
) {
    use open_deveco_core::{TextEdit, TextRange, WorkspaceEdit};
    let lsp = LspManager::with_plugins(host.clone()).with_syntax(syntax);
    let file = root.join("price.demots");
    let caller = root.join("cart.demots");
    let code = "function price(n: number, tax: number) {\r\n  return n * tax;\r\n}\r\n";
    let usage = "/* 🦀 */ price(3, 2); // price\nconst label = \"price\";";
    std::fs::write(&file, code).unwrap();
    std::fs::write(&caller, usage).unwrap();
    lsp.configure_workspace(root, &Default::default());
    lsp.open_document(&file, LanguageId::Plugin, code).unwrap();
    lsp.set_workspace_files(root, vec![file.clone(), caller.clone()]);
    let propose = |op: &str, source: &str, line: u32, start, end, name: &str| {
        lsp.refactor(
            &file,
            source,
            &format!("example.demo-tools.{op}"),
            TextRange {
                start: TextPosition {
                    line,
                    column: start,
                },
                end: TextPosition { line, column: end },
            },
            name,
        )
    };
    let apply = |proposal: &WorkspaceEdit, file: &Path, source: &str| {
        let change = proposal.file_edits.iter().find(|c| c.file == file).unwrap();
        TextEdit::apply_all(source, &change.edits).unwrap()
    };
    for (id, expected) in [
        ("extract", "const cost = n * tax;\r\n  return cost;"),
        (
            "extractFunction",
            "const cost = () => (n * tax);\r\n  return cost();",
        ),
    ] {
        let plan = propose(id, code, 1, 9, 16, "cost").unwrap();
        assert_eq!(plan.file_edits.len(), 1);
        assert_eq!(
            apply(&plan, &file, code),
            code.replace("return n * tax;", expected)
        );
        lsp.validate_workspace_edit(&plan).unwrap();
    }
    assert!(propose("extract", code, 1, 9, 11, "cost").is_err());
    assert!(propose("extract", code, 1, 9, 16, "n").is_err());
    assert!(propose("extract", code, 1, 9, 16, "return").is_err());
    let swap = propose("swapParameters", code, 0, 10, 10, "").unwrap();
    assert_eq!(
        apply(&swap, &file, code),
        code.replace("n: number, tax: number", "tax: number, n: number")
    );
    assert_eq!(apply(&swap, &caller, usage), usage.replace("3, 2", "2, 3"));
    let rename = propose("renameFunction", code, 0, 10, 10, "total").unwrap();
    assert_eq!(rename.file_edits.len(), 2);
    assert_eq!(
        apply(&rename, &caller, usage),
        usage.replacen("price", "total", 1)
    );
    assert_eq!(apply(&rename, &file, code), code.replace("price", "total"));
    lsp.validate_workspace_edit(&rename).unwrap();
    assert_eq!(std::fs::read_to_string(&caller).unwrap(), usage);
    std::fs::write(&caller, "const price = 0;").unwrap();
    assert!(lsp.validate_workspace_edit(&rename).is_err());
    assert!(propose("renameFunction", code, 0, 10, 10, "total").is_err());
    let body = "function square(){\n  const rate = 3;\n  return rate * rate;\n}";
    lsp.change_document(&file, LanguageId::Plugin, body)
        .unwrap();
    let plan = propose("inline", body, 1, 9, 9, "").unwrap();
    assert_eq!(
        apply(&plan, &file, body),
        "function square(){\n  \n  return 3 * 3;\n}"
    );
    assert_eq!(std::fs::read_to_string(file).unwrap(), code);
    for (ext, kind) in [
        ("ts", LanguageId::TypeScript),
        ("ets", LanguageId::ArkTs),
        ("js", LanguageId::TypeScript),
    ] {
        let current = root.join(format!("tax.{ext}"));
        let body = "function tax() {\n  return 3 * 2;\n}";
        std::fs::write(&current, body).unwrap();
        lsp.open_document(&current, kind, body).unwrap();
        let plan = lsp
            .refactor(
                &current,
                body,
                "example.demo-tools.extract",
                TextRange {
                    start: TextPosition { line: 1, column: 9 },
                    end: TextPosition {
                        line: 1,
                        column: 14,
                    },
                },
                "total",
            )
            .unwrap();
        assert_eq!(
            apply(&plan, &current, body),
            body.replace("return 3 * 2;", "const total = 3 * 2;\n  return total;")
        );
        lsp.close_document(&current).unwrap();
        assert!(lsp.validate_workspace_edit(&plan).is_err());
    }
}
