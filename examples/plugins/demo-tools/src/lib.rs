//! A Rust-only guest: command actions, a panel, and language providers.

mod coverage;
mod refactor;
mod report;
mod symbols;

use open_deveco_plugin_sdk::{
    Annotation, Completion, Diagnostic, DocumentSymbol, Extension, Location, Panel, Position,
    Range, Request, Response, SemanticToken, Severity, Storage, TestCase, TestRequest, TestStatus,
    TextEdit, ToolReport, WorkspaceDocument, WorkspaceEdit, handle_provider, json,
    register_extension, tool_report, vcs,
};

struct DemoTools;

impl Extension for DemoTools {
    fn invoke_with_storage(request: Request, storage: &mut Storage) -> Result<Response, String> {
        if request.command == "example.demo-tools.events"
            && request.data["event"] == "document.saved"
        {
            let saved = storage.get::<u64>("saves")?.unwrap_or_default();
            storage.set("saves", saved.saturating_add(1))?;
        }
        let preview = request.kind == "command" && request.command == "example.demo-tools.preview";
        let mut result = Self::invoke(request)?;
        if preview {
            // Persist a counter only. Form contents and source texts remain transient.
            let count = storage
                .get::<u64>("previews")?
                .unwrap_or_default()
                .saturating_add(1);
            storage.set("previews", count)?;
            let rows = result.data["panel"]["rows"]
                .as_array_mut()
                .ok_or("Missing preview rows")?;
            rows.push(json!({"label":"Previews","value":count.to_string()}));
            rows.push(json!({"label":"Saved documents","value":storage.get::<u64>("saves")?.unwrap_or_default().to_string()}));
        }
        Ok(result)
    }

    fn refactor(
        request: Request,
        input: open_deveco_plugin_sdk::refactor::Input,
    ) -> Result<open_deveco_plugin_sdk::refactor::Plan, String> {
        refactor::plan(request, input)
    }

    fn vcs(_: Request, input: vcs::Request) -> Result<vcs::Response, String> {
        match input.git {
            Some(vcs::Response::Status { branch, changes }) => Ok(vcs::Response::Status {
                branch: format!("Demo · {branch}"),
                changes,
            }),
            _ => Ok(vcs::Response::DelegateGit),
        }
    }

    fn command(request: Request) -> Result<Response, String> {
        let heading = request
            .settings
            .get("heading")
            .and_then(|s| s.as_str())
            .filter(|s| !s.trim().is_empty())
            .unwrap_or("Demo Tools");
        match request.command.as_str() {
            "example.demo-tools.report" => report::generate(),
            "example.demo-tools.functions" => {
                use open_deveco_plugin_sdk::host;
                let tree = host::syntax_tree("plugin:demots")?;
                let mut panel = Panel::new(heading, "TypeScript");
                for (index, _) in tree
                    .iter()
                    .enumerate()
                    .filter(|(_, n)| n.kind == "function_declaration")
                    .take(32)
                {
                    if let Some(name) = host::children(&tree, index)
                        .find(|(_, n)| n.field.as_deref() == Some("name"))
                        .and_then(|(_, n)| n.text(&request.text))
                    {
                        panel = panel.row("Function", name);
                    }
                }
                Ok(panel.into())
            }
            "example.demo-tools.uppercase" => Ok(Response {
                replace_selection: Some(request.selection.to_uppercase()),
                ..Response::default()
            }),
            "example.demo-tools.inspect" => {
                let mut response: Response = Panel::new(heading, "Selected item")
                    .row("File", &request.target)
                    .into();
                response.message = Some(request.target);
                Ok(response)
            }
            "example.demo-tools.preview" => {
                let values = &request.data["panel"]["values"];
                let phrase = values["phrase"].as_str().unwrap_or("Hello World");
                let uppercase = values["uppercase"].as_bool().unwrap_or(true);
                let delimiter = values["delimiter"].as_str().unwrap_or("dash");
                let separator = if delimiter == "dash" { "-" } else { " " };
                let output = phrase
                    .split_whitespace()
                    .collect::<Vec<_>>()
                    .join(separator);
                let result = if uppercase {
                    output.to_uppercase()
                } else {
                    output
                };
                Ok(Panel::new(heading, "Text preview")
                    .row("Result", result)
                    .input("phrase", "Text", phrase)
                    .checkbox("uppercase", "Uppercase", uppercase)
                    .select("delimiter", "Separator", delimiter, &["space", "dash"])
                    .action("example.demo-tools.preview")
                    .into())
            }
            _ => Err("Unknown Demo Tools command".into()),
        }
    }

    fn editor(request: Request) -> Result<Response, String> {
        if request.data["event"] == "close" {
            return Ok(Response::default());
        }
        let (line, rest) = request.text.split_once('\n').unwrap_or((&request.text, ""));
        let initial = line.trim_end_matches('\r');
        let submit = request.data["event"] == "submit";
        let value = if submit {
            request.data["panel"]["values"]["header"]
                .as_str()
                .ok_or("Missing header")?
        } else {
            initial
        };
        if value.contains(['\r', '\n']) || value.len() > 4096 {
            return Err("Expected one source line".into());
        }
        let panel = Panel::new(
            "Demo Designer",
            "Edit the first line without changing the function body.",
        )
        .row("Lines", request.text.lines().count().to_string())
        .input("header", "First line", value)
        .action("example.demo-tools.apply");
        if submit {
            let ending = &line[initial.len()..];
            let separator = if request.text.contains('\n') {
                "\n"
            } else {
                ""
            };
            Ok(panel.replace_document(format!("{value}{ending}{separator}{rest}")))
        } else {
            Ok(panel.into())
        }
    }

    fn provider(request: Request) -> Result<Response, String> {
        match request.command.as_str() {
            "example.demo-tools.tests" => {
                let operation: TestRequest = open_deveco_plugin_sdk::test_request(&request)?;
                if operation == TestRequest::Coverage {
                    return coverage::run();
                }
                let suite = "Demo syntax";
                let cases = [
                    ("Function", "fn greet() {}", true),
                    ("Comment", "// fn hidden() {}", false),
                    ("Call", "greet()", true),
                ]
                .into_iter()
                .filter(|(name, _, _)| match &operation {
                    TestRequest::RunCase {
                        suite: group,
                        name: selected,
                    } => group == suite && selected == name,
                    _ => true,
                })
                .map(|(name, source, expected)| {
                    let mut case = TestCase {
                        suite: suite.into(),
                        name: name.into(),
                        status: TestStatus::Discovered,
                        file: None,
                        line: None,
                        duration_ms: None,
                        message: String::new(),
                    };
                    if operation == TestRequest::Discover {
                        return Ok::<_, String>(case);
                    }
                    let tokens = Self::semantic_tokens(Request {
                        text: source.to_owned(),
                        ..Default::default()
                    })?;
                    let found = tokens.iter().any(|t| t.scope == "function");
                    if found == expected {
                        case.status = TestStatus::Passed;
                    } else {
                        case.status = TestStatus::Failed;
                        case.message = format!("Unexpected function token in {source}");
                    }
                    Ok(case)
                })
                .collect::<Result<Vec<_>, _>>()?;
                tool_report(ToolReport::Tests { cases })
            }
            "example.demo-tools.word-count" => {
                handle_provider(request, |text: String| Ok(text.split_whitespace().count()))
            }
            _ => Err("Unknown Demo Tools contribution".into()),
        }
    }

    fn annotations(request: Request) -> Result<Vec<Annotation>, String> {
        let mut items = Vec::new();
        for (line, text) in request.text.lines().enumerate() {
            let line = line as u32;
            if text.trim_start().starts_with("fn ") {
                items.push(Annotation {
                    kind: "lens".into(),
                    line,
                    title: "Inspect demo function".into(),
                    command: "example.demo-tools.inspect".into(),
                    ..Default::default()
                });
            }
            if let Some(index) = text.find("TODO") {
                let column = text[..index].encode_utf16().count() as u32;
                items.push(Annotation {
                    kind: "gutter".into(),
                    line,
                    column,
                    title: "TODO".into(),
                    color: "#e19225".into(),
                    ..Default::default()
                });
                items.push(Annotation {
                    kind: "decoration".into(),
                    line,
                    column,
                    end_line: Some(line),
                    end_column: Some(column + 4),
                    color: "#e19225".into(),
                    ..Default::default()
                });
            }
            if items.len() >= 256 {
                items.truncate(256);
                break;
            }
        }
        Ok(items)
    }

    fn completion(request: Request) -> Result<Vec<Completion>, String> {
        if request.language == "demoarkts" {
            return Ok(vec![Completion::new(
                "demoGreeting",
                "console.info('Hello from Demo Tools')",
            )]);
        }
        Ok(vec![Completion {
            kind: Some(3),
            ..Completion::new("hello", "hello")
        }])
    }

    fn diagnostics(request: Request) -> Result<Vec<Diagnostic>, String> {
        if request.settings.get("warnTodo").and_then(|v| v.as_bool()) == Some(false) {
            return Ok(Vec::new());
        }
        let max = request
            .settings
            .get("maxWarnings")
            .and_then(|v| v.as_u64())
            .unwrap_or(100) as usize;
        let mut diagnostics = Vec::new();
        for (index, text) in request.text.lines().enumerate() {
            if let Some(start) = text.to_ascii_lowercase().find("todo") {
                let line = index as u32;
                let character = text[..start].encode_utf16().count() as u32;
                diagnostics.push(Diagnostic {
                    range: Range {
                        start: Position { line, character },
                        end: Position {
                            line,
                            character: character + 4,
                        },
                    },
                    severity: Severity::Warning,
                    message: "Unresolved TODO".into(),
                });
                if diagnostics.len() >= max {
                    break;
                }
            }
        }
        Ok(diagnostics)
    }

    fn semantic_tokens(request: Request) -> Result<Vec<SemanticToken>, String> {
        let mut tokens = Vec::new();
        let mut offset = 0;
        for line in request.text.split_inclusive('\n') {
            let source = line.trim_end_matches(['\r', '\n']);
            let mut chars = source.char_indices().peekable();
            while let Some((start, c)) = chars.next() {
                let scope = match c {
                    '/' if source[start..].starts_with("//") => {
                        tokens.push(SemanticToken {
                            start: offset + start,
                            end: offset + source.len(),
                            scope: "comment".into(),
                        });
                        break;
                    }
                    '"' => {
                        while let Some((_, c)) = chars.next() {
                            if c == '\\' {
                                chars.next();
                            } else if c == '"' {
                                break;
                            }
                        }
                        "string"
                    }
                    c if c == '_' || c.is_alphabetic() => {
                        while chars
                            .next_if(|(_, next)| *next == '_' || next.is_alphanumeric())
                            .is_some()
                        {}
                        let end = chars.peek().map(|(n, _)| *n).unwrap_or(source.len());
                        match &source[start..end] {
                            "fn" | "let" | "return" => "keyword",
                            _ if source[end..].starts_with('(') => "function",
                            _ => "variable",
                        }
                    }
                    _ => continue,
                };
                let end = chars.peek().map(|(n, _)| *n).unwrap_or(source.len());
                tokens.push(SemanticToken {
                    start: offset + start,
                    end: offset + end,
                    scope: scope.into(),
                });
                if tokens.len() >= 20_000 {
                    return Ok(tokens);
                }
            }
            offset += line.len();
        }
        Ok(tokens)
    }

    fn document_symbols(request: Request) -> Result<Vec<DocumentSymbol>, String> {
        let mut symbols = Vec::new();
        for (line, source) in request.text.lines().enumerate() {
            let Some(rest) = source.trim_start().strip_prefix("fn ") else {
                continue;
            };
            let rest = rest.trim_start();
            let name = rest
                .split(|c: char| c != '_' && !c.is_alphanumeric())
                .next()
                .unwrap_or_default();
            if name.is_empty() {
                continue;
            }
            let line = line as u32;
            let character = source[..source.len() - rest.len()].encode_utf16().count() as u32;
            symbols.push(DocumentSymbol {
                name: name.into(),
                kind: 12,
                range: Range {
                    start: Position { line, character: 0 },
                    end: Position {
                        line,
                        character: source.encode_utf16().count() as u32,
                    },
                },
                selection_range: Range {
                    start: Position { line, character },
                    end: Position {
                        line,
                        character: character + name.encode_utf16().count() as u32,
                    },
                },
                detail: None,
                children: Vec::new(),
            });
        }
        Ok(symbols)
    }

    fn workspace_definition(
        request: Request,
        docs: Vec<WorkspaceDocument>,
    ) -> Result<Option<Location>, String> {
        Ok(symbols::find(request, docs)?
            .into_iter()
            .find(|entry| entry.definition)
            .map(|entry| entry.location))
    }

    fn workspace_references(
        request: Request,
        include: bool,
        docs: Vec<WorkspaceDocument>,
    ) -> Result<Vec<Location>, String> {
        Ok(symbols::find(request, docs)?
            .into_iter()
            .filter(|entry| include || !entry.definition)
            .map(|entry| entry.location)
            .collect())
    }

    fn workspace_rename(
        request: Request,
        name: String,
        docs: Vec<WorkspaceDocument>,
    ) -> Result<WorkspaceEdit, String> {
        if !name.starts_with(|c: char| c == '_' || c.is_alphabetic())
            || !name.chars().all(|c| c == '_' || c.is_alphanumeric())
            || matches!(name.as_str(), "fn" | "let" | "return")
        {
            return Err("Invalid function name".into());
        }
        let mut edit = WorkspaceEdit::default();
        let matches = symbols::find(request, docs)?;
        if matches.iter().filter(|m| m.definition).count() != 1 {
            return Err("Expected one function declaration".into());
        }
        for occurrence in matches {
            let Location { uri, range } = occurrence.location;
            edit.changes.entry(uri).or_default().push(TextEdit {
                range,
                new_text: name.clone(),
            });
        }
        Ok(edit)
    }

    fn hover(_request: Request) -> Result<String, String> {
        Ok("Demo language".into())
    }

    fn format(request: Request) -> Result<String, String> {
        let newline = match request.settings.get("lineEnding").and_then(|v| v.as_str()) {
            Some("CRLF") => "\r\n",
            Some("LF") => "\n",
            _ if request.text.contains("\r\n") => "\r\n",
            _ => "\n",
        };
        let mut output = String::with_capacity(request.text.len());
        for line in request.text.lines() {
            output.push_str(line.trim_end());
            output.push_str(newline);
        }
        Ok(output)
    }
}

register_extension!(DemoTools);

#[cfg(test)]
mod tests {
    use super::*;
    use open_deveco_plugin_sdk::json;

    #[test]
    fn plugin_preferences_and_form_values_drive_outputs() {
        let request = Request {
            kind: "command".into(),
            command: "example.demo-tools.preview".into(),
            settings: [
                ("heading".into(), json!("Preview")),
                ("warnTodo".into(), json!(false)),
                ("lineEnding".into(), json!("LF")),
            ]
            .into(),
            text: "// TODO\r\n".into(),
            data: json!({"panel":{"values":{"phrase":"Hello world","uppercase":true,"delimiter":"dash"}}}),
            ..Default::default()
        };
        let response = DemoTools::invoke(request.clone()).unwrap();
        assert_eq!(response.data["panel"]["title"], "Preview");
        assert_eq!(response.data["panel"]["rows"][0]["value"], "HELLO-WORLD");
        assert_eq!(response.data["panel"]["fields"][0]["value"], "Hello world");
        assert!(DemoTools::diagnostics(request.clone()).unwrap().is_empty());
        assert_eq!(DemoTools::format(request).unwrap(), "// TODO\n");
    }

    #[test]
    fn semantic_tokens_use_bytes_and_outline_uses_utf16() {
        let request = Request {
            kind: "semanticTokens".into(),
            text: "// 😀\r\nfn 你好() {}".into(),
            ..Default::default()
        };
        let output = DemoTools::invoke(request.clone()).unwrap();
        assert_eq!(
            output.data[2],
            json!({"start":12,"end":18,"scope":"function"})
        );
        let outline = DemoTools::invoke(Request {
            kind: "documentSymbol".into(),
            ..request
        })
        .unwrap();
        assert_eq!(outline.data[0]["name"], "你好");
        assert_eq!(outline.data[0]["selectionRange"]["end"]["character"], 5);
    }

    #[test]
    fn commands_and_language_callbacks_use_utf16_ranges() {
        let command = Request {
            kind: "command".into(),
            command: "example.demo-tools.uppercase".into(),
            selection: "abc".into(),
            ..Request::default()
        };
        assert_eq!(
            DemoTools::invoke(command)
                .unwrap()
                .replace_selection
                .as_deref(),
            Some("ABC")
        );
        let document = Request {
            kind: "diagnostics".into(),
            text: "first\r\n😀 TODO   ".into(),
            ..Request::default()
        };
        let output = DemoTools::invoke(document.clone()).unwrap();
        assert_eq!(
            output.data[0]["range"]["start"],
            json!({"line":1,"character":3})
        );
        assert_eq!(output.data[0]["severity"], 2);
        assert_eq!(DemoTools::format(document).unwrap(), "first\r\n😀 TODO\r\n");
    }
}
