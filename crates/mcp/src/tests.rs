use super::*;
use crate::protocol::{Backend, VERSION};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::{
    io::Cursor,
    time::{Duration, Instant},
};

#[derive(Default)]
struct Mock(AtomicUsize);
impl Backend for Mock {
    fn invoke(&self, name: &str, _: &Value, _: &AtomicBool) -> Result<Value, String> {
        self.0.fetch_add(1, Ordering::SeqCst);
        match name {
            "get_project_modules" => {
                Ok(json!({"modules":[{"name":"entry"}],"products":["default"]}))
            }
            "build_project" => Ok(json!({"success":true,"logs":["built"]})),
            _ => Err("unexpected tool".into()),
        }
    }
}

fn server(settings: Settings, interactive: bool) -> Server {
    Server {
        settings,
        backend: Arc::new(Mock::default()),
        bridge: Arc::new(if interactive {
            Bridge::interactive()
        } else {
            Bridge::default()
        }),
        action: Mutex::default(),
    }
}
fn init() -> Value {
    json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-11-25","clientInfo":{"name":"test","version":"1"},"capabilities":{}}})
}
fn ready() -> Value {
    json!({"jsonrpc":"2.0","method":"notifications/initialized"})
}
fn call(name: &str, arguments: Value) -> Value {
    json!({"jsonrpc":"2.0","id":"request","method":"tools/call","params":{"name":name,"arguments":arguments}})
}
fn connected(s: &Server) -> Client {
    let c = Client::default();
    assert_eq!(
        c.dispatch(s, &init()).unwrap()["result"]["protocolVersion"],
        VERSION
    );
    assert!(c.dispatch(s, &ready()).is_none());
    c
}
#[test]
fn stdio_negotiates_before_discovery_and_keeps_notifications_silent() {
    let s = server(Settings::default(), false);
    let list = json!({"jsonrpc":"2.0","id":3,"method":"tools/list"});
    let input = [
        list.clone(),
        init(),
        list.clone(),
        ready(),
        list,
        call("get_project_modules", json!({})),
        call("build_project", json!({})),
    ]
    .map(|v| v.to_string())
    .join("\n");
    let mut output = Vec::new();
    serve_stdio(&s, Cursor::new(input), &mut output).unwrap();
    let rows = String::from_utf8(output)
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str::<Value>(l).unwrap())
        .collect::<Vec<_>>();
    assert_eq!(rows.len(), 6);
    assert!(rows[0]["error"].is_object() && rows[2]["error"].is_object());
    assert_eq!(rows[1]["result"]["protocolVersion"], VERSION);
    let tools = rows[3]["result"]["tools"].as_array().unwrap();
    assert_eq!(tools.len(), catalog::TOOLS.len());
    for tool in tools {
        assert_eq!(tool["inputSchema"]["additionalProperties"], false);
        assert_eq!(tool["outputSchema"]["type"], "object");
        assert!(
            !tool["outputSchema"]["required"]
                .as_array()
                .unwrap()
                .is_empty()
        );
    }
    assert_eq!(
        rows[4]["result"]["structuredContent"]["modules"][0]["name"],
        "entry"
    );
    assert_eq!(rows[5]["result"]["isError"], true);
}
#[test]
fn filtered_tools_are_unavailable_as_resources_and_cannot_be_invoked() {
    let mut settings = Settings::default();
    catalog::filter(&mut settings, "-*,+AnalysisToolset.*,-get_project_modules").unwrap();
    assert!(catalog::filter(&mut settings, "+unknown").is_err());
    let s = server(settings, false);
    let client = connected(&s);
    for request in [
        call("get_project_modules", json!({})),
        json!({"jsonrpc":"2.0","id":2,"method":"resources/read","params":{"uri":"deveco://project/modules"}}),
        call("get_file_problems", json!({"path":"a.ets","extra":true})),
        call("get_file_problems", json!({})),
    ] {
        assert_eq!(
            client.dispatch(&s, &request).unwrap()["error"]["code"],
            -32602
        )
    }
    assert!(
        client
            .dispatch(&s, &call("build_project", json!({})))
            .unwrap()["result"]["isError"]
            == true
    );
}
#[test]
fn grants_are_explicit_tool_specific_and_do_not_bypass_schemas() {
    let mut settings = Settings::default();
    settings.allow.insert("build_project".into());
    catalog::validate(&settings).unwrap();
    let s = server(settings.clone(), false);
    let c = connected(&s);
    assert_eq!(
        c.dispatch(&s, &call("build_project", json!({}))).unwrap()["result"]["structuredContent"]["success"],
        true
    );
    assert_eq!(
        c.dispatch(&s, &call("build_project", json!({"command":"anything"})))
            .unwrap()["error"]["code"],
        -32602
    );
    assert_eq!(
        c.dispatch(
            &s,
            &call("execute_terminal_command", json!({"command":"echo safe"}))
        )
        .unwrap()["result"]["isError"],
        true
    );
    settings.hidden.insert("build_project".into());
    assert!(catalog::validate(&settings).is_err());
}
#[test]
fn approval_is_single_use_and_audit_does_not_keep_arguments() {
    let s = server(Settings::default(), true);
    let c = connected(&s);
    std::thread::scope(|scope| {
        for allow in [true, false] {
            let worker = scope.spawn(|| {
                c.dispatch(
                    &s,
                    &call("build_project", json!({"configuration":"private"})),
                )
                .unwrap()
            });
            let start = Instant::now();
            let pending = loop {
                if let Some(p) = s.bridge.poll(View::default).0 {
                    break p;
                }
                assert!(start.elapsed() < Duration::from_secs(3));
                std::thread::yield_now();
            };
            assert!(pending.details.contains("private"));
            s.bridge.decide(pending.id + 1, true);
            assert!(!worker.is_finished());
            s.bridge.decide(pending.id, allow);
            assert_eq!(worker.join().unwrap()["result"]["isError"], !allow);
            let (pending, events) = s.bridge.poll(View::default);
            assert!(pending.is_none());
            assert_eq!(events.len(), 1);
            assert!(!events[0].arguments.contains("private"));
            assert_eq!(
                events[0].outcome,
                if allow {
                    Outcome::Succeeded
                } else {
                    Outcome::Denied
                }
            );
        }
    })
}
#[test]
fn restarting_the_listener_invalidates_old_approval_buttons() {
    let mut previous = None;
    for _ in 0..2 {
        let bridge = Bridge::interactive();
        std::thread::scope(|scope| {
            let work =
                scope.spawn(|| bridge.ask("build_project", &json!({}), &AtomicBool::new(false)));
            let start = Instant::now();
            let pending = loop {
                if let Some(p) = bridge.poll(View::default).0 {
                    break p;
                }
                assert!(start.elapsed() < Duration::from_secs(3));
                std::thread::yield_now();
            };
            if let Some(old) = previous {
                bridge.decide(old, true);
            }
            previous = Some(pending.id);
            bridge.stop();
            assert!(!work.join().unwrap());
        });
    }
}
#[test]
fn cancellation_withdraws_an_unanswered_dialog() {
    let s = server(Settings::default(), true);
    let c = connected(&s);
    std::thread::scope(|scope| {
        let worker = scope.spawn(|| c.dispatch(&s, &call("build_project", json!({}))));
        let start = Instant::now();
        while s.bridge.poll(View::default).0.is_none() {
            assert!(start.elapsed() < Duration::from_secs(3));
            std::thread::yield_now();
        }
        c.dispatch(&s,&json!({"jsonrpc":"2.0","method":"notifications/cancelled","params":{"requestId":"request"}}));
        assert!(worker.join().unwrap().is_none());
        assert!(s.bridge.poll(View::default).0.is_none());
    });
}
#[test]
fn paths_cannot_escape_the_directory_or_read_secret_and_linked_files() {
    let temp = tempfile::tempdir().unwrap();
    let p = temp.path();
    let root = files::open(p).unwrap();
    std::fs::write(p.join("ok.ets"), "hello").unwrap();
    assert_eq!(files::read(&root, "ok.ets").unwrap(), "hello");
    for bad in [
        "../ok.ets",
        "dir/../ok.ets",
        "a\\b",
        "/absolute",
        "C:/docs",
        "foo:stream",
        "nul.ets",
        ".git/config",
        ".env",
        "build-profile.json5",
        "local.properties",
        "release.p12",
    ] {
        assert!(!files::allowed(bad), "{bad}");
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;
        symlink("ok.ets", p.join("linked.ets")).unwrap();
        symlink(".", p.join("loop")).unwrap();
        assert!(files::read(&root, "linked.ets").is_err());
        assert!(files::read(&root, "loop/ok.ets").is_err());
    }
    std::fs::hard_link(p.join("ok.ets"), p.join("copy.ets")).unwrap();
    assert!(files::read(&root, "ok.ets").is_err());
}

#[tokio::test]
async fn loopback_checks_origin_bearer_and_session_and_serves_sse() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let s = Arc::new(server(Settings::default(), false));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let key = token().unwrap();
    let router = http::router(s, &key, addr.port());
    let task = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    let request = |headers: String, msg: Value| async move {
        let mut stream = tokio::net::TcpStream::connect(addr).await.unwrap();
        let body = msg.to_string();
        let wire = format!(
            "POST /mcp HTTP/1.1\r\nHost: {addr}\r\nContent-Type: application/json\r\n{headers}Connection: close\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        );
        stream.write_all(wire.as_bytes()).await.unwrap();
        let mut response = String::new();
        stream.read_to_string(&mut response).await.unwrap();
        response
    };
    let auth = format!("Authorization: Bearer {key}\r\n");
    assert!(
        request(String::new(), init())
            .await
            .starts_with("HTTP/1.1 401")
    );
    assert!(
        request(format!("{auth}Origin: https://example.invalid\r\n"), init())
            .await
            .starts_with("HTTP/1.1 403")
    );
    let hello = request(auth.clone(), init()).await;
    assert!(hello.starts_with("HTTP/1.1 200"));
    let session = hello
        .lines()
        .find_map(|l| l.strip_prefix("mcp-session-id: "))
        .unwrap();
    assert!(
        request(format!("{auth}Mcp-Session-Id: unknown\r\n"), ready())
            .await
            .starts_with("HTTP/1.1 404")
    );
    let headers = format!("{auth}Mcp-Session-Id: {session}\r\nMCP-Protocol-Version: {VERSION}\r\n");
    assert!(
        request(headers.clone(), ready())
            .await
            .starts_with("HTTP/1.1 202")
    );
    let response = request(
        format!("{headers}Accept: text/event-stream\r\n"),
        call("get_project_modules", json!({})),
    )
    .await;
    assert!(
        response.contains("text/event-stream")
            && response.contains("data: {")
            && response.contains("structuredContent")
    );
    task.abort();
}

#[test]
fn assistant_agent_honors_hidden_tools_and_requires_a_new_grant_for_each_write() {
    let mut settings = Settings::default();
    settings.hidden.insert("get_all_open_file_paths".into());
    let agent = Arc::new(crate::agent::Local(Arc::new(server(settings, true))));
    let cancel = AtomicBool::new(false);
    assert!(
        !agent
            .tools()
            .iter()
            .any(|t| t.name == "get_all_open_file_paths")
    );
    let hidden_err = agent
        .call("get_all_open_file_paths", "{}", &cancel)
        .unwrap_err();
    assert!(hidden_err.to_string().contains("get_all_open_file_paths"));
    assert!(
        agent
            .call("build_project", r#"{"extra":1}"#, &cancel)
            .is_err()
    );
    let modules = agent.call("get_project_modules", "{}", &cancel).unwrap();
    assert!(modules.contains("entry"));
    let mut before = None;
    for permit in [false, true] {
        let worker = agent.clone();
        let task =
            std::thread::spawn(move || worker.call("build_project", "{}", &AtomicBool::new(false)));
        let deadline = Instant::now() + Duration::from_secs(3);
        let pending = loop {
            if let Some(request) = agent.poll(&mut View::default) {
                break request;
            }
            assert!(Instant::now() < deadline);
            std::thread::yield_now();
        };
        assert_eq!(pending.tool, "build_project");
        if let Some(stale) = before {
            agent.decide(stale, true);
            assert_eq!(agent.poll(&mut View::default), Some(pending.clone()));
        }
        before = Some(pending.id);
        agent.decide(pending.id, permit);
        assert_eq!(task.join().unwrap().is_ok(), permit);
    }
    agent.stop();
    assert!(agent.call("get_project_modules", "{}", &cancel).is_err());
}

#[test]
fn prompts_and_templates_obey_tool_visibility() {
    let request = |method: &str, params: Value| json!({"jsonrpc":"2.0","id":4,"method":method,"params":params});
    for hidden in [true, false] {
        let mut settings = Settings::default();
        if hidden {
            catalog::filter(&mut settings, "-read_file,-get_project_problems").unwrap();
        }
        let server = server(settings, false);
        let client = connected(&server);
        let invoke = |method: &str, params: Value| {
            client.dispatch(&server, &request(method, params)).unwrap()
        };
        assert_eq!(
            invoke("resources/templates/list", json!({}))["result"]["resourceTemplates"]
                .as_array()
                .unwrap()
                .is_empty(),
            hidden
        );
        assert_eq!(
            invoke("prompts/get", json!({"name":"explain_diagnostics"}))["error"].is_object(),
            hidden
        );
        assert!(
            invoke(
                "resources/read",
                json!({"uri":"deveco://project/file/../.env"})
            )["error"]
                .is_object()
        );
        if hidden {
            assert_eq!(
                invoke(
                    "resources/read",
                    json!({"uri":"deveco://project/file/entry/Index.ets"})
                )["error"]["code"],
                -32602
            );
        }
    }
}

#[test]
fn only_live_approved_editor_requests_can_reach_the_ui() {
    let bridge = Arc::new(Bridge::interactive());
    let request = EditorRequest {
        root: "project".into(),
        path: "project/Index.ets".into(),
        replacement: Some(("dirty".into(), "updated".into())),
    };
    assert!(
        bridge
            .editor(request.clone(), &AtomicBool::new(true))
            .is_err()
    );
    let worker = bridge.clone();
    let incoming = request.clone();
    let task = std::thread::spawn(move || worker.editor(incoming, &AtomicBool::new(false)));
    let deadline = Instant::now() + Duration::from_secs(3);
    let mut count = 0;
    while !task.is_finished() {
        bridge.poll_editor(&mut |actual| {
            assert_eq!(actual.replacement, request.replacement);
            count += 1;
            Ok("updated".into())
        });
        assert!(Instant::now() < deadline);
        std::thread::yield_now();
    }
    assert_eq!(task.join().unwrap().unwrap(), "updated");
    assert_eq!(count, 1);
    bridge.stop();
    assert!(bridge.editor(request, &AtomicBool::new(false)).is_err());
}

#[test]
fn editor_payloads_and_device_filters_are_bounded() {
    let replace = catalog::find("replace_text_in_file").unwrap();
    let make = |n| json!({"path":"Index.ets","oldText":"Text","newText":"x".repeat(n)});
    assert!(replace.valid(&make(65536)));
    assert!(!replace.valid(&make(65537)));
    let logs = catalog::find("get_hilog").unwrap();
    assert!(logs.valid(&json!({"device":"sim","pid":5,"limit":1000,"level":"W"})));
    for args in [
        json!({"device":"sim","limit":1001}),
        json!({"device":"sim","pid":"5; sh"}),
        json!({"device":"sim","level":"Z"}),
    ] {
        assert!(!logs.valid(&args));
    }
}

#[test]
fn get_all_open_file_paths_deduplicates_split_panes_and_tracks_focused_active() {
    struct SnapshotBackend {
        root: PathBuf,
        bridge: Arc<Bridge>,
    }

    impl Backend for SnapshotBackend {
        fn invoke(&self, name: &str, _: &Value, cancel: &AtomicBool) -> Result<Value, String> {
            if cancel.load(Ordering::Acquire) {
                return Err("Request cancelled".into());
            }
            match name {
                "get_all_open_file_paths" => Ok(crate::workspace::open_file_paths(
                    &self.root,
                    self.bridge.snapshot()?,
                )),
                _ => Err("unexpected tool".into()),
            }
        }
    }

    let root = PathBuf::from("/samples/SplitApp");
    let a = root.join("entry/src/main/ets/A.ets");
    let b = root.join("entry/src/main/ets/B.ets");
    let c = root.join("entry/src/main/ets/C.ets");
    let bridge = Arc::new(Bridge::interactive());
    let server = Server {
        settings: Settings::default(),
        backend: Arc::new(SnapshotBackend {
            root: root.clone(),
            bridge: bridge.clone(),
        }),
        bridge: bridge.clone(),
        action: Mutex::default(),
    };
    let client = connected(&server);

    let cases = vec![
        // Same document displayed in split panes must only appear once.
        (
            vec![a.clone(), a.clone()],
            Some(a.clone()),
            json!(["entry/src/main/ets/A.ets"]),
            json!("entry/src/main/ets/A.ets"),
        ),
        // Different documents duplicated in snapshot keep stable first-seen order and exact active.
        (
            vec![a.clone(), b.clone(), b.clone(), a.clone()],
            Some(a.clone()),
            json!(["entry/src/main/ets/A.ets", "entry/src/main/ets/B.ets"]),
            json!("entry/src/main/ets/A.ets"),
        ),
        // Swapping focus to B updates active without adding or reordering files.
        (
            vec![a.clone(), b.clone(), a.clone()],
            Some(b.clone()),
            json!(["entry/src/main/ets/A.ets", "entry/src/main/ets/B.ets"]),
            json!("entry/src/main/ets/B.ets"),
        ),
        // Secondary-pane active document omitted from editors is included once without hiding others.
        (
            vec![a.clone(), b.clone()],
            Some(c.clone()),
            json!([
                "entry/src/main/ets/A.ets",
                "entry/src/main/ets/B.ets",
                "entry/src/main/ets/C.ets"
            ]),
            json!("entry/src/main/ets/C.ets"),
        ),
        // Blocked or external paths are stripped safely from both files and active.
        (
            vec![
                a.clone(),
                root.join(".env"),
                PathBuf::from("/outside/X.ets"),
            ],
            Some(root.join("../escape.ets")),
            json!(["entry/src/main/ets/A.ets"]),
            Value::Null,
        ),
    ];

    for (editors, active, expected_files, expected_active) in cases {
        let view = View {
            editors,
            active,
            ..View::default()
        };
        std::thread::scope(|scope| {
            let reply = scope
                .spawn(|| client.dispatch(&server, &call("get_all_open_file_paths", json!({}))));
            let deadline = Instant::now() + Duration::from_secs(3);
            let mut served = false;
            while !reply.is_finished() {
                if !served {
                    bridge.poll(|| {
                        served = true;
                        View {
                            editors: view.editors.clone(),
                            active: view.active.clone(),
                            ..View::default()
                        }
                    });
                }
                assert!(Instant::now() < deadline);
                std::thread::yield_now();
            }
            let payload = &reply.join().unwrap().unwrap()["result"]["structuredContent"];
            assert_eq!(payload["files"], expected_files);
            assert_eq!(payload["active"], expected_active);
        });
    }
}
