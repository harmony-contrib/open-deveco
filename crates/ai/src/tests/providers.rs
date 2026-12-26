use super::*;

fn tool(name: &str) -> McpTool {
    McpTool {
        name: name.into(),
        description: "Read fixture data".into(),
        input_schema: r#"{"type":"object","properties":{"line":{"type":"integer"}}}"#.into(),
    }
}

fn client(provider: Provider, endpoint: String) -> Session {
    Session {
        settings: AiSettings {
            provider,
            ..settings(endpoint)
        },
        key: "model-only".into(),
        mcp_key: "tool-only".into(),
        ..Default::default()
    }
}

const OPENAI_BATCH: &str = r#"data: {"choices":[{"delta":{"content":"Checking","tool_calls":[{"index":0,"id":"first","function":{"name":"prob","arguments":"{\"line\":"}},{"index":1,"id":"second","function":{"name":"docs","arguments":"{"}}]}}]}

data: {"choices":[{"delta":{"tool_calls":[{"index":1,"function":{"arguments":"}"}},{"index":0,"function":{"name":"lems","arguments":"4}"}}]},"finish_reason":"tool_calls"}]}

"#;

const ANSWER: &str = r#"data: {"choices":[{"delta":{"content":"Done"},"finish_reason":"stop"}]}

"#;

#[test]
fn openai_interleaved_deltas_return_approved_results_to_the_same_model() {
    let (url, server) = mock(vec![
        ("text/event-stream", OPENAI_BATCH),
        ("text/event-stream", ANSWER),
    ]);
    let mut output = String::new();
    let mut observed = Vec::new();
    client(Provider::OpenAi, url)
        .agent(
            &AiRequest::default(),
            &AtomicBool::new(false),
            &[tool("problems"), tool("docs")],
            &mut |text| output.push_str(text),
            &mut |name, args| {
                observed.push((
                    name.to_string(),
                    serde_json::from_str::<Value>(args).unwrap(),
                ));
                Ok(format!("result:{name}"))
            },
        )
        .unwrap();
    assert_eq!(output, "CheckingDone");
    assert_eq!(
        observed,
        [
            ("problems".into(), json!({"line":4})),
            ("docs".into(), json!({}))
        ]
    );
    let requests = server.join().unwrap();
    assert!(
        requests
            .iter()
            .all(|(head, _)| head.contains("Bearer model-only") && !head.contains("tool-only"))
    );
    let body = &requests[1].1;
    assert_eq!(body["tools"][0]["function"]["parameters"]["type"], "object");
    assert_eq!(
        body["messages"][2]["tool_calls"][0]["function"]["arguments"],
        r#"{"line":4}"#
    );
    assert_eq!(
        body["messages"][3],
        json!({"role":"tool","tool_call_id":"first","content":"result:problems"})
    );
    assert_eq!(body["messages"][4]["tool_call_id"], "second");
}

#[test]
fn invalid_batch_denial_and_cancellation_do_not_run_followup_tools() {
    for mode in ["undeclared", "denied", "cancelled"] {
        let (url, server) = mock(vec![("text/event-stream", OPENAI_BATCH)]);
        let mut tools = vec![tool("problems")];
        if mode != "undeclared" {
            tools.push(tool("docs"));
        }
        let cancel = AtomicBool::new(false);
        let mut calls = 0;
        let result = client(Provider::OpenAi, url).agent(
            &AiRequest::default(),
            &cancel,
            &tools,
            &mut |_| {},
            &mut |_, _| {
                calls += 1;
                if mode == "denied" {
                    return Err(failed("Denied"));
                }
                cancel.store(true, Ordering::Release);
                Ok(String::new())
            },
        );
        assert!(result.is_err());
        assert_eq!(calls, usize::from(mode != "undeclared"));
        assert_eq!(server.join().unwrap().len(), 1);
    }
}

const OLLAMA_CALL: &str = r#"{"message":{"tool_calls":[{"function":{"name":"docs","arguments":{"line":7}}}]},"done":false}
{"done":true,"done_reason":"stop"}
"#;

#[test]
fn ollama_uses_json_arguments_and_tool_names_across_multiple_turns() {
    let (url, server) = mock(vec![
        ("application/x-ndjson", OLLAMA_CALL),
        ("application/x-ndjson", OLLAMA_CALL),
        (
            "application/x-ndjson",
            r#"{"message":{"content":"Done"},"done":true}"#,
        ),
    ]);
    let mut calls = 0;
    let mut out = String::new();
    client(Provider::Ollama, url)
        .agent(
            &AiRequest::default(),
            &AtomicBool::new(false),
            &[tool("docs")],
            &mut |v| out.push_str(v),
            &mut |_, args| {
                calls += 1;
                assert_eq!(args, r#"{"line":7}"#);
                Ok(calls.to_string())
            },
        )
        .unwrap();
    assert_eq!(out, "Done");
    assert_eq!(calls, 2);
    let requests = server.join().unwrap();
    let messages = &requests[2].1["messages"];
    assert_eq!(
        messages[2]["tool_calls"][0]["function"]["arguments"]["line"],
        7
    );
    assert_eq!(
        messages[5],
        json!({"role":"tool","tool_name":"docs","content":"2"})
    );
}

#[test]
fn round_limit_rejects_the_last_call_instead_of_executing_it() {
    let (url, server) = mock(vec![("application/x-ndjson", OLLAMA_CALL); 8]);
    let mut calls = 0;
    let result = client(Provider::Ollama, url).agent(
        &AiRequest::default(),
        &AtomicBool::new(false),
        &[tool("docs")],
        &mut |_| {},
        &mut |_, _| {
            calls += 1;
            Ok(String::new())
        },
    );
    assert!(result.unwrap_err().to_string().contains("limit"));
    assert_eq!(calls, 7);
    assert_eq!(server.join().unwrap().len(), 8);
}

#[test]
fn anthropic_preserves_signed_blocks_and_follows_tool_use_with_user_results() {
    let (url, server) = mock(vec![
        (
            "text/event-stream",
            r#"event: content_block_start
data: {"type":"content_block_start","index":0,"content_block":{"type":"thinking","thinking":""}}

data: {"type":"content_block_delta","index":0,"delta":{"type":"signature_delta","signature":"proof"}}

data: {"type":"content_block_start","index":1,"content_block":{"type":"tool_use","name":"docs","input":{},"id":"t1"}}

data: {"type":"content_block_delta","index":1,"delta":{"type":"input_json_delta","partial_json":"{\"line\":"}}

data: {"type":"content_block_delta","index":1,"delta":{"type":"input_json_delta","partial_json":"3}"}}

data: {"type":"message_delta","delta":{"stop_reason":"tool_use"}}

data: {"type":"message_stop"}

"#,
        ),
        (
            "text/event-stream",
            r#"data: {"type":"content_block_start","index":0,"content_block":{"type":"text","text":""}}

data: {"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"Done"}}

data: {"type":"message_stop"}

"#,
        ),
    ]);
    let mut text = String::new();
    client(Provider::Anthropic, format!("{url}/v1"))
        .agent(
            &AiRequest {
                thinking: true,
                ..Default::default()
            },
            &AtomicBool::new(false),
            &[tool("docs")],
            &mut |delta| text.push_str(delta),
            &mut |_, args| {
                assert_eq!(args, r#"{"line":3}"#);
                Ok("value".into())
            },
        )
        .unwrap();
    assert_eq!(text, "Done");
    let requests = server.join().unwrap();
    let (headers, body) = &requests[1];
    assert!(headers.starts_with("POST /v1/messages "));
    assert!(headers.to_lowercase().contains("x-api-key: model-only"));
    assert!(!headers.contains("tool-only"));
    assert!(body["system"].is_string());
    assert_eq!(body["tools"][0]["input_schema"]["type"], "object");
    let messages = &body["messages"];
    assert_eq!(messages[1]["content"][0]["signature"], "proof");
    assert_eq!(messages[1]["content"][1]["input"]["line"], 3);
    assert_eq!(
        messages[2]["content"][0],
        json!({"type":"tool_result","tool_use_id":"t1","content":"value"})
    );
}

#[test]
fn authenticated_mcp_http_uses_its_own_header_including_initialize() {
    for (header, expected) in [
        ("", "authorization: bearer tool-only"),
        ("X-Test-Access", "x-test-access: tool-only"),
    ] {
        let (url, server) = mock(vec![
            (
                "application/json",
                r#"{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":"2025-06-18"}}"#,
            ),
            ("application/json", ""),
            (
                "text/event-stream",
                "data: {\"jsonrpc\":\"2.0\",\"id\":2,\"result\":{\"tools\":[],\"nextCursor\":\"more\"}}\n\n",
            ),
            (
                "application/json",
                r#"{"jsonrpc":"2.0","id":3,"result":{"tools":[{"name":"docs","inputSchema":{}}]}}"#,
            ),
        ]);
        let mut session = client(Provider::OpenAi, String::new());
        session.settings.mcp_endpoint = url;
        session.settings.mcp_header = header.into();
        assert_eq!(
            session.tools(&AtomicBool::new(false)).unwrap()[0].name,
            "docs"
        );
        let requests = server.join().unwrap();
        assert!(requests.iter().all(
            |(head, _)| head.to_lowercase().contains(expected) && !head.contains("model-only")
        ));
        assert_eq!(requests[3].1["params"]["cursor"], "more");
    }
}

#[test]
fn mcp_rejects_invalid_headers_and_mixed_transports() {
    let mut settings = AiSettings {
        mcp_endpoint: "https://example.org".into(),
        ..Default::default()
    };
    for header in [
        "HOST",
        "Content-Length",
        "MCP-Session-Id",
        "custom\r\ninvalid",
    ] {
        settings.mcp_header = header.into();
        assert!(mcp::validate(&settings, "secret").is_err());
    }
    settings.mcp_header.clear();
    assert!(mcp::validate(&settings, "bad\nkey").is_err());
    settings.mcp_command = std::env::current_exe()
        .unwrap()
        .to_string_lossy()
        .into_owned();
    assert!(mcp::validate(&settings, "").is_err());
    settings.mcp_endpoint.clear();
    assert!(mcp::validate(&settings, "secret").is_err());
}

#[cfg(unix)]
#[test]
fn stdio_handshake_and_call_keep_arguments_separate() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("MCP fixture");
    fs::write(&path,r#"#!/bin/sh
[ "$#" -eq 1 ] && [ "$1" = 'literal text ; *' ] || exit 1
IFS= read -r init || exit 2
printf '%s\n' '{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":"2025-06-18"}}'
IFS= read -r ready || exit 3
IFS= read -r call || exit 4
case "$call" in
 *tools/call*) printf '%s\n' '{"jsonrpc":"2.0","id":2,"result":{"content":[{"type":"text","text":"fixture result"}]}}';;
 *) exit 5;;
esac
"#).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o700)).unwrap();
    let mut session = client(Provider::OpenAi, String::new());
    session.settings.mcp_command = path.to_string_lossy().into_owned();
    session.settings.mcp_args = vec!["literal text ; *".into()];
    session.mcp_key.clear();
    let value = session
        .call_tool("docs", "{}", &AtomicBool::new(false))
        .unwrap();
    assert!(value.contains("fixture result"));
}

#[test]
fn cancellation_interrupts_an_http_exchange_waiting_for_the_first_chunk() {
    use std::sync::{Arc, mpsc};
    let cancel = Arc::new(AtomicBool::new(false));
    let interrupt = cancel.clone();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let (release, wait) = mpsc::channel();
    let server = thread::spawn(move || {
        let (_socket, _) = listener.accept().unwrap();
        interrupt.store(true, Ordering::Release);
        wait.recv_timeout(Duration::from_secs(5)).unwrap();
    });
    let error = client(Provider::OpenAi, url)
        .stream(&AiRequest::default(), &cancel, &mut |_| {})
        .unwrap_err();
    assert!(error.to_string().contains("Cancelled"));
    release.send(()).unwrap();
    server.join().unwrap();
}

#[test]
fn malformed_tool_batches_fail_before_approval() {
    for data in [
        OPENAI_BATCH.replace(
            "\"finish_reason\":\"tool_calls\"",
            "\"finish_reason\":\"stop\"",
        ),
        OPENAI_BATCH.replace("\"first\"", "\"second\""),
        OPENAI_BATCH.replace("\"index\":1", "\"index\":1,\"type\":\"custom\""),
        OPENAI_BATCH.replace("4}", "4"),
    ] {
        assert!(
            stream::read(
                data.as_bytes(),
                Provider::OpenAi,
                &AtomicBool::new(false),
                &mut |_| {}
            )
            .is_err()
        );
    }
}

#[cfg(unix)]
#[test]
fn stdio_cancellation_interrupts_a_stalled_handshake() {
    use std::sync::Arc;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("waiting");
    let mut session = client(Provider::OpenAi, String::new());
    session.settings.mcp_command = "/bin/sh".into();
    session.settings.mcp_args = vec![
        "-c".into(),
        r#"IFS= read -r request && : > "$1" && IFS= read -r wait"#.into(),
        "fixture".into(),
        path.to_string_lossy().into_owned(),
    ];
    session.mcp_key.clear();
    let cancel = Arc::new(AtomicBool::new(false));
    let interrupt = cancel.clone();
    let ready = path.clone();
    let helper = thread::spawn(move || {
        let start = std::time::Instant::now();
        while !ready.exists() && start.elapsed() < Duration::from_secs(5) {
            thread::sleep(Duration::from_millis(20));
        }
        interrupt.store(true, Ordering::Release);
    });
    let error = session.tools(&cancel).unwrap_err();
    helper.join().unwrap();
    assert!(path.exists());
    assert!(error.to_string().contains("Cancelled"));
}

#[test]
fn requests_do_not_replay_their_credentials_or_context_on_redirect() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let target = format!("{url}/redirected");
    let server = thread::spawn(move || {
        let (mut socket, _) = listener.accept().unwrap();
        drop(listener);
        let mut reader = BufReader::new(&socket);
        let mut head = String::new();
        while !head.ends_with("\r\n\r\n") {
            assert_ne!(reader.read_line(&mut head).unwrap(), 0)
        }
        let n: usize = head
            .to_lowercase()
            .lines()
            .find_map(|v| v.strip_prefix("content-length: "))
            .unwrap()
            .parse()
            .unwrap();
        reader.read_exact(&mut vec![0; n]).unwrap();
        write!(socket, "HTTP/1.1 307 Temporary Redirect\r\nLocation: {target}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").unwrap();
    });
    let error = client(Provider::OpenAi, url)
        .stream(&AiRequest::default(), &AtomicBool::new(false), &mut |_| {})
        .unwrap_err();
    server.join().unwrap();
    assert!(error.to_string().contains("307"));
}

#[test]
fn locked_credentials_do_not_fall_back_to_anonymous_requests() {
    let mut session = client(Provider::OpenAi, String::new());
    session.key.clear();
    session.mcp_key.clear();
    session.credentials.state.mcp = CredentialStatus::Unavailable;
    session.credentials.state.api = CredentialStatus::Unavailable;
    let cancel = AtomicBool::new(false);
    let error = session.tools(&cancel).unwrap_err();
    assert!(error.to_string().contains("Unlock the MCP"));
    let error = session
        .stream(&AiRequest::default(), &cancel, &mut |_| {})
        .unwrap_err();
    assert!(error.to_string().contains("Unlock the API"));
}

#[test]
fn infill_routes_context_and_reports_only_public_metadata() {
    for (provider, suffix, data) in [
        (
            Provider::OpenAi,
            "/v1/completions",
            r#"data: {"choices":[{"text":"body","delta":{"reasoning_content":"private","reasoning_summary":"brief"},"finish_reason":"stop"}]}

data: {"choices":[],"usage":{"prompt_tokens":11,"completion_tokens":3}}

data: [DONE]

"#,
        ),
        (
            Provider::Ollama,
            "/v1/api/generate",
            r#"{"message":{"thinking":"private","thinking_summary":"brief"},"response":"body","done":true,"prompt_eval_count":11,"eval_count":3}
"#,
        ),
    ] {
        let (url, server) = mock(vec![("text/event-stream", data)]);
        let mut session = client(provider, format!("{url}/v1"));
        session.settings.completion_model = "fast".into();
        let mut reply = String::new();
        let mut metadata = Vec::new();
        session
            .agent_with_usage(
                &AiRequest {
                    task: Task::Complete,
                    context: AiContext {
                        code: "function f() {".into(),
                        suffix: "}".into(),
                        ..Default::default()
                    },
                    ..Default::default()
                },
                &AtomicBool::new(false),
                &[],
                &mut |s| reply.push_str(s),
                &mut |_, _| unreachable!(),
                &mut |m| metadata.push(m),
            )
            .unwrap();
        assert_eq!(reply, "body");
        assert_eq!(
            metadata,
            [AiUsage {
                input: Some(11),
                output: Some(3),
                summary: "brief".into()
            }]
        );
        let (header, body) = server.join().unwrap().pop().unwrap();
        assert!(header.starts_with(&format!("POST {suffix} ")));
        assert_eq!(body["model"], "fast");
        assert_eq!(body["prompt"], "function f() {");
        assert_eq!(body["suffix"], "}");
        assert!(body["messages"].is_null());
        assert!(body["stop"].is_array() || body["options"]["stop"].is_array());
    }
}

#[test]
fn configured_servers_keep_sessions_and_credentials_separate() {
    let (primary, first) = mock(vec![
        (
            "application/json",
            r#"{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":"2025-03-26","capabilities":{"tools":{}}}}"#,
        ),
        ("application/json", ""),
        (
            "application/json",
            r#"{"jsonrpc":"2.0","id":2,"result":{"tools":[{"name":"lookup","inputSchema":{}}]}}"#,
        ),
        (
            "application/json",
            r#"{"jsonrpc":"2.0","id":3,"result":{"content":[]}}"#,
        ),
    ]);
    let (additional, second) = mock(vec![
        (
            "application/json",
            r#"{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":"2024-11-05","capabilities":{"resources":{},"prompts":{}}}}"#,
        ),
        ("application/json", ""),
        (
            "application/json",
            r#"{"jsonrpc":"2.0","id":2,"result":{"resources":[]}}"#,
        ),
    ]);
    let service = Assistant::default();
    service
        .configure_with_mcp(
            AiSettings {
                mcp_endpoint: primary,
                mcp_servers: vec![McpServer {
                    name: "extra".into(),
                    endpoint: additional,
                    ..Default::default()
                }],
                ..settings("https://example.org/v1".into())
            },
            "model-only".into(),
            "tool-only".into(),
        )
        .unwrap();
    let cancel = AtomicBool::new(false);
    let list = service.provider().unwrap().tools(&cancel).unwrap();
    assert!(list.iter().any(|t| t.name == "extra__mcp__prompts_get"));
    let provider = service.provider().unwrap();
    provider.call_tool("lookup", "{}", &cancel).unwrap();
    provider
        .call_tool("extra__mcp__resources_list", "{}", &cancel)
        .unwrap();
    let a = first.join().unwrap();
    let b = second.join().unwrap();
    assert_eq!(a[3].1["method"], "tools/call");
    assert!(a[3].0.contains("tool-only") && a[3].0.contains("2025-03-26"));
    assert!(
        b.iter()
            .all(|(header, _)| !header.contains("tool-only") && !header.contains("model-only"))
    );
    assert_eq!(b[2].1["method"], "resources/list");
    assert!(b[2].0.contains("2024-11-05"));
}

#[test]
fn images_only_travel_with_the_explicit_chat_request() {
    for provider in [Provider::OpenAi, Provider::Ollama, Provider::Anthropic] {
        let settings = AiSettings {
            provider,
            ..Default::default()
        };
        let mut request = AiRequest::default();
        assert!(
            !messages(&request, &settings)
                .unwrap()
                .to_string()
                .contains("iVBORw0KGgo")
        );
        request.context.screenshot = Some("iVBORw0KGgo=".into());
        assert!(
            messages(&request, &settings)
                .unwrap()
                .to_string()
                .contains("iVBORw0KGgo")
        );
        request.context.screenshot = Some("not-a-png".into());
        assert!(messages(&request, &settings).is_err());
    }
}

#[test]
fn mixed_dotted_colon_and_long_mcp_tool_names_preserve_original_names_on_list_and_call() {
    let long_name = format!("{}_end", "very_long_mcp_tool_name_segment".repeat(3));
    assert!(long_name.len() > 64 && long_name.len() <= 128);
    let list_body = serde_json::json!({
        "jsonrpc": "2.0",
        "id": 2,
        "result": {
            "tools": [
                {"name": "search_docs", "inputSchema": {}},
                {"name": "docs.search", "inputSchema": {}},
                {"name": "docs_search", "inputSchema": {}},
                {"name": "ns:find", "inputSchema": {}},
                {"name": long_name, "inputSchema": {}}
            ]
        }
    })
    .to_string();
    let (url, server) = mock(vec![
        (
            "application/json",
            r#"{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":"2025-06-18","capabilities":{"tools":{}}}}"#,
        ),
        ("application/json", ""),
        ("application/json", Box::leak(list_body.into_boxed_str())),
        (
            "application/json",
            r#"{"jsonrpc":"2.0","id":3,"result":{"content":[{"type":"text","text":"dotted"}]}}"#,
        ),
        (
            "application/json",
            r#"{"jsonrpc":"2.0","id":4,"result":{"content":[{"type":"text","text":"colon"}]}}"#,
        ),
        (
            "application/json",
            r#"{"jsonrpc":"2.0","id":5,"result":{"content":[{"type":"text","text":"long"}]}}"#,
        ),
    ]);
    let ai = Assistant::default();
    ai.configure(
        AiSettings {
            mcp_endpoint: url,
            ..settings("https://example.org/v1".into())
        },
        String::new(),
    )
    .unwrap();
    let cancel = AtomicBool::new(false);
    let provider = ai.provider().unwrap();
    let listed: Vec<_> = provider
        .tools(&cancel)
        .unwrap()
        .into_iter()
        .map(|t| t.name)
        .collect();
    assert_eq!(
        listed,
        vec![
            "search_docs".to_owned(),
            "docs.search".to_owned(),
            "docs_search".to_owned(),
            "ns:find".to_owned(),
            long_name.clone(),
        ]
    );
    assert!(
        provider
            .call_tool("docs.search", "{}", &cancel)
            .unwrap()
            .contains("dotted")
    );
    assert!(
        provider
            .call_tool("ns:find", "{}", &cancel)
            .unwrap()
            .contains("colon")
    );
    assert!(
        provider
            .call_tool(&long_name, "{}", &cancel)
            .unwrap()
            .contains("long")
    );
    let requests = server.join().unwrap();
    assert_eq!(requests[3].1["params"]["name"], "docs.search");
    assert_eq!(requests[4].1["params"]["name"], "ns:find");
    assert_eq!(requests[5].1["params"]["name"], long_name);
}

#[test]
fn mcp_tool_and_rpc_errors_preserve_session_while_invalid_protocol_resets_it() {
    let (url, server) = mock(vec![
        (
            "application/json",
            r#"{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":"2025-11-25","capabilities":{"tools":{}}}}"#,
        ),
        ("application/json", ""),
        (
            "application/json",
            r#"{"jsonrpc":"2.0","id":2,"result":{"tools":[{"name":"lookup","inputSchema":{}}]}}"#,
        ),
        (
            "application/json",
            r#"{"jsonrpc":"2.0","id":3,"result":{"structuredContent":{"code":"EACCES"},"content":[{"type":"text","text":"Permission denied"},{"type":"text","text":"for secret-mcp-tok"}],"isError":true}}"#,
        ),
        (
            "application/json",
            r#"{"jsonrpc":"2.0","id":4,"error":{"code":-32602,"message":"Missing param 'path' from https://alice:secret@host/mcp"}}"#,
        ),
        (
            "application/json",
            r#"{"jsonrpc":"2.0","id":999,"result":{"content":[]}}"#,
        ),
        (
            "application/json",
            r#"{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":"2025-11-25","capabilities":{"tools":{}}}}"#,
        ),
        ("application/json", ""),
        (
            "application/json",
            r#"{"jsonrpc":"2.0","id":2,"result":{"content":[{"type":"text","text":"recovered"}]}}"#,
        ),
    ]);
    let service = Assistant::default();
    service
        .configure_with_mcp(
            AiSettings {
                mcp_endpoint: url,
                ..settings("https://example.org/v1".into())
            },
            "model-only".into(),
            "secret-mcp-tok".into(),
        )
        .unwrap();
    let cancel = AtomicBool::new(false);
    let provider = service.provider().unwrap();
    assert_eq!(provider.tools(&cancel).unwrap()[0].name, "lookup");

    let tool_err = provider.call_tool("lookup", "{}", &cancel).unwrap_err();
    match &tool_err {
        CoreError::ProcessFailed(msg) => {
            assert!(msg.starts_with("MCP tool error: "), "{msg}");
            assert!(msg.contains("Permission denied for •••"), "{msg}");
            assert!(!msg.contains("secret-mcp-tok"), "{msg}");
        }
        other => panic!("expected ProcessFailed tool error, got {other:?}"),
    }

    let rpc_err = provider.call_tool("lookup", "{}", &cancel).unwrap_err();
    match &rpc_err {
        CoreError::ProcessFailed(msg) => {
            assert!(
                msg.starts_with("MCP server error (-32602): Missing param 'path'"),
                "{msg}"
            );
            assert!(msg.contains("https://•••@host/mcp"), "{msg}");
            assert!(!msg.contains("alice:secret"), "{msg}");
        }
        other => panic!("expected ProcessFailed rpc error, got {other:?}"),
    }

    let proto_err = provider.call_tool("lookup", "{}", &cancel).unwrap_err();
    match &proto_err {
        CoreError::InvalidInput(msg) => {
            assert!(
                msg.contains("Invalid MCP protocol response: mismatched response id"),
                "{msg}"
            );
        }
        other => panic!("expected InvalidInput protocol error, got {other:?}"),
    }

    let ok = provider.call_tool("lookup", "{}", &cancel).unwrap();
    assert!(ok.contains("recovered"), "{ok}");

    let requests = server.join().unwrap();
    let methods: Vec<_> = requests
        .iter()
        .map(|(_, body)| body["method"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(
        methods,
        vec![
            "initialize",
            "notifications/initialized",
            "tools/list",
            "tools/call",
            "tools/call",
            "tools/call",
            "initialize",
            "notifications/initialized",
            "tools/call",
        ]
    );
}

#[test]
fn mcp_protocol_malformed_shapes_and_oversized_messages_are_handled() {
    let huge = format!("overflow: {}", "x".repeat(4096));
    let rpc_huge: &'static str = Box::leak(
        json!({
            "jsonrpc": "2.0",
            "id": 2,
            "error": {"code": -32000, "message": huge}
        })
        .to_string()
        .into_boxed_str(),
    );
    let (url, server) = mock(vec![
        (
            "application/json",
            r#"{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":"2025-11-25","capabilities":{"tools":{}}}}"#,
        ),
        ("application/json", ""),
        ("application/json", rpc_huge),
        (
            "application/json",
            r#"{"jsonrpc":"2.0","id":3,"result":{"content":[],"isError":"yes"}}"#,
        ),
        (
            "application/json",
            r#"{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":"2025-11-25","capabilities":{"tools":{}}}}"#,
        ),
        ("application/json", ""),
        (
            "application/json",
            r#"{"jsonrpc":"2.0","id":2,"error":{"code":-32001,"message":"dup"},"result":{"content":[]}}"#,
        ),
        (
            "application/json",
            r#"{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":"2025-11-25","capabilities":{"tools":{}}}}"#,
        ),
        ("application/json", ""),
        ("text/html", "<!DOCTYPE html><html>not json</html>"),
    ]);
    let service = Assistant::default();
    service
        .configure_with_mcp(
            AiSettings {
                mcp_endpoint: url,
                ..settings("https://example.org/v1".into())
            },
            "model-only".into(),
            String::new(),
        )
        .unwrap();
    let cancel = AtomicBool::new(false);
    let provider = service.provider().unwrap();

    let huge_err = provider.call_tool("lookup", "{}", &cancel).unwrap_err();
    let CoreError::ProcessFailed(msg) = huge_err else {
        panic!("expected ProcessFailed, got {huge_err:?}");
    };
    assert!(msg.starts_with("MCP server error (-32000): "), "{msg}");
    assert!(msg.ends_with('…'), "{msg}");
    assert!(msg.chars().count() <= 270, "len={}", msg.chars().count());

    let bad_flag = provider.call_tool("lookup", "{}", &cancel).unwrap_err();
    assert!(matches!(bad_flag, CoreError::InvalidInput(ref s) if s.contains("isError")));

    let both_fields = provider.call_tool("lookup", "{}", &cancel).unwrap_err();
    assert!(matches!(
        both_fields,
        CoreError::InvalidInput(ref s) if s.contains("cannot contain both result and error")
    ));

    let html_err = provider.tools(&cancel).unwrap_err();
    assert!(matches!(
        html_err,
        CoreError::InvalidInput(ref s) if s.contains("Invalid MCP protocol response: malformed JSON")
    ));

    let _ = server.join().unwrap();
}
