use super::*;
use std::{
    io::{BufRead, BufReader},
    net::TcpListener,
    thread,
};

fn mock(
    replies: Vec<(&'static str, &'static str)>,
) -> (String, thread::JoinHandle<Vec<(String, Value)>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    (
        url,
        thread::spawn(move || {
            let mut received = vec![];
            for (kind, body) in replies {
                let (mut s, _) = listener.accept().unwrap();
                s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
                let mut reader = BufReader::new(&s);
                let mut head = String::new();
                while !head.ends_with("\r\n\r\n") {
                    assert_ne!(reader.read_line(&mut head).unwrap(), 0)
                }
                let n = head
                    .to_lowercase()
                    .lines()
                    .find_map(|l| l.strip_prefix("content-length: "))
                    .unwrap()
                    .parse()
                    .unwrap();
                let mut bytes = vec![0; n];
                reader.read_exact(&mut bytes).unwrap();
                received.push((head, serde_json::from_slice(&bytes).unwrap()));
                write!(s,"HTTP/1.1 200 OK\r\nContent-Type: {kind}\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}",body.len()).unwrap();
            }
            received
        }),
    )
}
fn settings(endpoint: String) -> AiSettings {
    AiSettings {
        endpoint,
        enabled: true,
        model: "local".into(),
        ..Default::default()
    }
}
#[test]
fn openai_streams_context_and_never_persists_a_secret() {
    let (url, server) = mock(vec![(
        "text/event-stream",
        ": ping\r\n\r\ndata: {\"choices\":[{\"delta\":{\"content\":\"你\"}}]}\r\n\r\ndata: {\"choices\":[{\"delta\":{\"content\":\"好\"}}]}\n\ndata: [DONE]\n\n",
    )]);
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("settings.json");
    let ai = Assistant::open(path.clone()).unwrap();
    let req = AiRequest {
        task: Task::Fix,
        context: AiContext {
            code: "const a".into(),
            diagnostic: "bad".into(),
            ..Default::default()
        },
        ..Default::default()
    };
    let cancel = AtomicBool::new(false);
    assert!(ai.provider().is_err());
    ai.configure(settings(format!("{url}/v1")), "test-secret".into())
        .unwrap();
    let mut chunks = vec![];
    let provider = ai.provider().unwrap();
    // An already queued request must not move to a newly configured server.
    ai.configure(settings("http://127.0.0.1:1".into()), String::new())
        .unwrap();
    provider
        .stream(&req, &cancel, &mut |s| chunks.push(s.to_owned()))
        .unwrap();
    assert_eq!(chunks, ["你", "好"]);
    let (head, body) = server.join().unwrap().pop().unwrap();
    assert!(head.starts_with("POST /v1/chat/completions "));
    assert!(head.contains("Bearer test-secret"));
    assert!(
        body["messages"][1]["content"]
            .as_str()
            .unwrap()
            .contains("bad")
    );
    assert!(!fs::read_to_string(&path).unwrap().contains("test-secret"));
    assert_eq!(Assistant::open(path).unwrap().settings(), ai.settings());
    ai.configure(settings("https://example.org/v1".into()), String::new())
        .unwrap();
    assert!(ai.session.read().unwrap().key.is_empty());
}
#[test]
fn ollama_handles_partial_output_and_cancellation() {
    let stream = "{\"message\":{\"content\":\"A\"},\"done\":false}\n{\"message\":{\"content\":\"B\"},\"done\":true}\n";
    let (url, server) = mock(vec![("application/x-ndjson", stream)]);
    let ai = Assistant::default();
    ai.configure(
        AiSettings {
            provider: Provider::Ollama,
            ..settings(url)
        },
        String::new(),
    )
    .unwrap();
    let cancel = AtomicBool::new(false);
    let mut text = String::new();
    ai.provider()
        .unwrap()
        .stream(&AiRequest::default(), &cancel, &mut |s| text.push_str(s))
        .unwrap();
    assert_eq!(text, "AB");
    assert!(server.join().unwrap()[0].0.starts_with("POST /api/chat "));
    let mut first = String::new();
    assert!(
        stream::read(stream.as_bytes(), Provider::Ollama, &cancel, &mut |s| {
            first.push_str(s);
            cancel.store(true, Ordering::Release);
        })
        .is_err()
    );
    assert_eq!(first, "A");
    cancel.store(false, Ordering::Release);
    assert!(
        stream::read(
            stream.lines().next().unwrap().as_bytes(),
            Provider::Ollama,
            &cancel,
            &mut |_| {}
        )
        .is_err()
    );
}
#[test]
fn rejects_insecure_or_ambiguous_remote_endpoints() {
    for url in [
        "file:///tmp/example",
        "http://localhost.example",
        "http://localhost@remote.test",
        "http://127.0.0.1.evil",
        "https://example.org/?token=a",
    ] {
        assert!(local(url).is_err(), "{url}");
    }
}
#[test]
fn tools_require_explicit_calls_and_do_not_receive_model_keys() {
    let init = (
        "application/json",
        r#"{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":"2025-06-18","capabilities":{"tools":{}}}}"#,
    );
    let ready = ("application/json", "");
    let (url, server) = mock(vec![
        init,
        ready,
        (
            "application/json",
            r#"{"jsonrpc":"2.0","id":2,"result":{"tools":[{"name":"count","inputSchema":{}}]}}"#,
        ),
        (
            "application/json",
            r#"{"jsonrpc":"2.0","id":3,"result":{"content":[{"type":"text","text":"42"}]}}"#,
        ),
    ]);
    let ai = Assistant::default();
    ai.configure(
        AiSettings {
            mcp_endpoint: url,
            ..settings("https://example.org/v1".into())
        },
        "model-secret".into(),
    )
    .unwrap();
    let cancel = AtomicBool::new(false);
    let ai = ai.provider().unwrap();
    assert_eq!(ai.tools(&cancel).unwrap()[0].name, "count");
    assert!(ai.call_tool("count", "{}", &cancel).unwrap().contains("42"));
    let requests = server.join().unwrap();
    assert_eq!(requests[2].1["method"], "tools/list");
    assert_eq!(requests[3].1["method"], "tools/call");
    assert!(requests.iter().all(|(h, _)| !h.contains("model-secret")));
}

#[test]
fn truncated_generations_cannot_be_applied() {
    for (provider, body) in [
        (
            Provider::OpenAi,
            "data: {\"choices\":[{\"delta\":{\"content\":\"A\"},\"finish_reason\":\"length\"}]}\n\ndata: [DONE]\n\n",
        ),
        (
            Provider::Ollama,
            "{\"message\":{\"content\":\"A\"},\"done\":true,\"done_reason\":\"length\"}\n",
        ),
    ] {
        assert!(
            stream::read(
                body.as_bytes(),
                provider,
                &AtomicBool::new(false),
                &mut |_| {}
            )
            .is_err()
        );
    }
}

mod providers;
#[cfg(unix)]
mod zed_plugin;

#[test]
fn ui_generation_request_carries_explicit_knowledge_and_prompt_templates_round_trip() {
    let request = AiRequest {
        task: Task::UiGeneration,
        prompt: "Build a login page".into(),
        context: AiContext {
            knowledge: "ArkUI LazyForEach notes".into(),
            ..Default::default()
        },
        ..Default::default()
    };
    let body = messages(&request, &AiSettings::default())
        .unwrap()
        .to_string();
    assert!(body.contains("Build a login page"));
    assert!(body.contains("ArkUI LazyForEach notes"));
    assert!(body.contains("fenced code block"));

    let settings = AiSettings {
        prompt_templates: vec![open_deveco_core::ai::PromptTemplate {
            name: "Review".into(),
            prompt: "Review this code".into(),
        }],
        ..Default::default()
    };
    let json = serde_json::to_string(&settings).unwrap();
    assert_eq!(
        serde_json::from_str::<AiSettings>(&json)
            .unwrap()
            .prompt_templates,
        settings.prompt_templates
    );

    let ai = Assistant::default();
    let mut invalid = settings.clone();
    invalid
        .prompt_templates
        .push(open_deveco_core::ai::PromptTemplate {
            name: "review".into(),
            prompt: "Duplicate".into(),
        });
    assert!(ai.configure(invalid, String::new()).is_err());
    assert!(ai.configure(settings, String::new()).is_ok());
}

#[test]
fn task_messages_omit_file_and_sdk_when_context_is_empty() {
    for task in [Task::Explain, Task::Fix, Task::Tests] {
        let empty = AiRequest {
            task,
            prompt: "Review this".into(),
            ..Default::default()
        };
        let body = messages(&empty, &AiSettings::default())
            .unwrap()
            .to_string();
        assert!(!body.contains("File:\\n"));
        assert!(!body.contains("Code:\\n"));
        assert!(!body.contains("SDK:\\n"));

        let scoped = AiRequest {
            task,
            prompt: "Review this".into(),
            context: AiContext {
                sdk: "5.0.0(12)".into(),
                file_name: "entry/src/main/ets/Index.ets".into(),
                code: "selectedOnly()".into(),
                ..Default::default()
            },
            ..Default::default()
        };
        let scoped_body = messages(&scoped, &AiSettings::default())
            .unwrap()
            .to_string();
        assert!(scoped_body.contains("SDK:\\n5.0.0(12)"));
        assert!(scoped_body.contains("File:\\nentry/src/main/ets/Index.ets"));
        assert!(scoped_body.contains("Code:\\nselectedOnly()"));
    }
}

#[test]
fn assistant_dispatches_plugin_inline_completion_context_and_tools() {
    use open_deveco_core::{
        PluginDapAiProvider,
        plugin::{
            AiContextProviderInput, AiInlineCompletionInput, Catalog, Extension,
            POINT_AI_CONTEXT_PROVIDER, POINT_AI_INLINE_COMPLETION, POINT_AI_TOOL, PluginInfo,
            PluginService, Request, Response,
        },
    };
    struct NoopDapAi;
    impl PluginDapAiProvider for NoopDapAi {}
    struct MockAiPlugins(Catalog);
    impl PluginService for MockAiPlugins {
        fn catalog(&self) -> std::sync::Arc<Catalog> {
            std::sync::Arc::new(self.0.clone())
        }
        fn invoke(&self, request: Request) -> Result<Response, String> {
            let data = match request.command.as_str() {
                "ai.ext.ghost" => serde_json::json!({"completion": "Text('Hello')"}),
                "ai.ext.ctx" => serde_json::json!({
                    "snippets": [{"title": "Kit", "content": "Router docs", "source": "ai.ext", "relevance": 0.8}]
                }),
                "ai.ext.tool" => serde_json::json!({"content": "Tool OK", "is_error": false}),
                _ => serde_json::json!({}),
            };
            Ok(Response {
                data,
                ..Default::default()
            })
        }
    }
    let assistant = Assistant::default();
    let catalog = Catalog {
        generation: 1,
        plugins: vec![PluginInfo {
            id: "ai.ext".into(),
            enabled: true,
            permissions: vec![
                "extension.ai.inlineCompletion".into(),
                "extension.ai.contextProvider".into(),
                "extension.ai.tool".into(),
                "editor.read-document".into(),
            ],
            ..Default::default()
        }],
        extensions: vec![
            Extension {
                id: "ai.ext.ghost".into(),
                plugin_id: "ai.ext".into(),
                point: POINT_AI_INLINE_COMPLETION.into(),
                version: 1,
                executable: true,
                config: serde_json::json!({"title": "Ghost", "languages": ["arkts"]}),
            },
            Extension {
                id: "ai.ext.ctx".into(),
                plugin_id: "ai.ext".into(),
                point: POINT_AI_CONTEXT_PROVIDER.into(),
                version: 1,
                executable: true,
                config: serde_json::json!({"title": "Docs"}),
            },
            Extension {
                id: "ai.ext.tool".into(),
                plugin_id: "ai.ext".into(),
                point: POINT_AI_TOOL.into(),
                version: 1,
                executable: true,
                config: serde_json::json!({"name": "lookup_kit", "description": "Lookup Kit"}),
            },
        ],
        ..Default::default()
    };
    assistant.attach_plugin_context(
        std::sync::Arc::new(MockAiPlugins(catalog)),
        std::sync::Arc::new(NoopDapAi),
    );
    let ghost = assistant
        .plugin_inline_completion(&AiInlineCompletionInput {
            file_path: "Index.ets".into(),
            language: "arkts".into(),
            prefix: "build() {".into(),
            suffix: String::new(),
            line: 0,
            column: 9,
        })
        .unwrap()
        .unwrap();
    assert_eq!(ghost.completion, "Text('Hello')");

    let snippets = assistant
        .plugin_context_snippets(&AiContextProviderInput {
            prompt: "Router".into(),
            task: "Ask".into(),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(snippets.len(), 1);
    assert_eq!(snippets[0].content, "Router docs");

    assert_eq!(assistant.plugin_ai_tools().len(), 1);
    let tool_res = assistant
        .run_plugin_ai_tool("lookup_kit", serde_json::json!({}), None)
        .unwrap();
    assert_eq!(tool_res.content, "Tool OK");
}
