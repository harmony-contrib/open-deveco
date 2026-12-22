use super::*;
use nsh_core::prelude::*;
use nsh_engine::{EngineConfig, Points, Root, Size};
use open_deveco_core::{BuildTarget, NewProjectConfig, ProjectTemplateKind, ToolchainSettings};
use std::{path::PathBuf, sync::OnceLock};

static FILES: OnceLock<PathBuf> = OnceLock::new();

#[component]
fn Surface() -> impl IntoElement {
    open_deveco_ui::embedded_app(assemble_services(FILES.get().unwrap()))
}

#[test]
fn embedded_surface_opens_a_sandbox_project_and_uses_local_services() -> Result<(), String> {
    let temp = tempfile::tempdir().unwrap();
    let files = temp.path().canonicalize().unwrap();
    FILES.set(files.clone()).unwrap();
    assert!(assemble_services(Path::new("relative")).is_err());
    let services = assemble_services(&files).unwrap();
    let home = services.project.project_directory().unwrap().to_path_buf();
    assert!(home.starts_with(&files));
    assert!(
        services
            .project
            .child_directories(Path::new("relative"))
            .is_err()
    );
    let project = services
        .project
        .create_project(&NewProjectConfig {
            parent_dir: home.clone(),
            project_name: "Atlas".into(),
            bundle_name: "org.example.atlas".into(),
            template: ProjectTemplateKind::EmptyAbility,
            options: Default::default(),
        })
        .unwrap();
    assert_eq!(
        services.project.child_directories(&home).unwrap(),
        vec![project.root.clone()]
    );
    assert!(services.log.log_dir().starts_with(&files));
    let page = project.root.join("entry/src/main/ets/pages/Index.ets");
    let source = "@Entry\n@Component\nstruct Index {\n build() { Column() { Text('Atlas') } }\n}\n";
    services.project.write_project_file(&page, source).unwrap();
    assert_eq!(services.project.read_project_file(&page).unwrap(), source);
    let sdk = files.join("sdk");
    let previewers = sdk.join("tools/previewer");
    std::fs::create_dir_all(&previewers).unwrap();
    std::fs::write(previewers.join("rich_previewer"), b"unavailable").unwrap();
    let settings = ToolchainSettings {
        sdk_path: Some(sdk.to_string_lossy().into_owned()),
        ..Default::default()
    };
    services.lsp.configure_workspace(&project.root, &settings);
    services
        .lsp
        .open_document(&page, LanguageId::ArkTs, source)
        .unwrap();
    assert!(
        !services
            .syntax
            .highlight("arkts", source)
            .unwrap()
            .is_empty()
    );
    assert!(
        !services
            .lsp
            .lint_document(&page, "const broken = ;")
            .unwrap()
            .is_empty()
    );
    let snapshot = services
        .preview
        .render_snapshot(&page, Some(source), &settings)
        .unwrap();
    assert!(snapshot.rich_previewer_path.is_none());
    assert_eq!(snapshot.component_name, "Index");
    assert!(!snapshot.nodes.is_empty());
    assert!(matches!(
        services.build.build(&project.root, BuildTarget::Hap, false),
        Err(CoreError::ProcessFailed(_))
    ));
    assert!(matches!(
        services.sdk.scan_installed_versions(&sdk),
        Err(CoreError::NotImplemented(_))
    ));
    assert!(services.device.list_devices().unwrap().is_empty());
    assert!(matches!(
        services.terminal.open_session(&project.root, None, 80, 24),
        Err(CoreError::ProcessFailed(_))
    ));
    assert!(matches!(
        services.dap.start_session(Default::default()),
        Err(CoreError::ProcessFailed(_))
    ));

    let mut config = EngineConfig::new(Root::of::<Surface>());
    config.viewport = Size::new(Points(1280.), Points(800.));
    let mut ui = nsh_testing::Headless::start(config).unwrap();
    ui.wait_for("新建项目")?;
    ui.press("新建项目")?;
    ui.wait_for("空白 Ability (ArkTS)")?;
    ui.press("取消")?;
    ui.wait_for("打开项目")?;
    ui.press("打开项目")?;
    ui.wait_for("id:folder-select:Atlas")?;
    ui.press("id:folder-select:Atlas")?;
    ui.press("id:folder-confirm")?;
    ui.wait_for("id:project-node:")?;
    ui.wait_for("Index.ets")?;
    ui.press("终端")?;
    ui.wait_for("id:companion-guide")?;
    ui.press("id:companion-guide")?;
    ui.wait_for("id:node-endpoint")?;
    ui.type_text("id:node-endpoint", "http://example.invalid")?;
    ui.type_text("id:node-key", "not-a-real-code")?;
    ui.press("id:node-connect")?;
    ui.wait_for("id:node-failed")?;
    ui.press("取消")?;
    ui.wait_for("id:companion-guide")?;
    ui.press("终端")?;
    ui.press("id:toolbar.project")?;
    ui.press("远程开发节点")?;
    ui.wait_for("id:node-key")?;
    ui.press("取消")?;
    assert_eq!(
        services.project.list_recent_projects().unwrap()[0].root,
        project.root
    );
    // All paths, including the process-global logger, belong to the same
    // temporary ability profile throughout this host integration test.
    sandboxed_assistant(&services, &files);
    wasm_command_and_theme(&services, &project.root)?;
    Ok(())
}

fn sandboxed_assistant(services: &AppServices, files: &Path) {
    use open_deveco_core::ai::{AiContext, AiRequest, AiSettings, Task};
    use serde_json::{Value, json};
    use std::{
        io::{BufRead, BufReader, Read, Write},
        net::TcpListener,
        sync::atomic::AtomicBool,
        time::Duration,
    };
    let ai = services.ai.as_ref().expect("Sandboxed assistant");
    assert!(ai.provider().is_err());
    // Model the two supported client paths on loopback. Never send
    // requests to an external model or consult a system keychain.
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let endpoint = format!("http://{}/v1", listener.local_addr().unwrap());
    let server = std::thread::spawn(move || {
        for task in [Task::Ask, Task::Complete] {
            let (mut socket, _) = listener.accept().unwrap();
            socket
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let mut reader = BufReader::new(&socket);
            let mut header = String::new();
            while !header.ends_with("\r\n\r\n") {
                assert_ne!(reader.read_line(&mut header).unwrap(), 0);
            }
            let len = header
                .to_lowercase()
                .lines()
                .find_map(|s| s.strip_prefix("content-length: "))
                .unwrap()
                .parse::<usize>()
                .unwrap();
            let mut bytes = vec![0; len];
            reader.read_exact(&mut bytes).unwrap();
            let request: Value = serde_json::from_slice(&bytes).unwrap();
            assert_eq!(request["stream"], true);
            let response = if task == Task::Complete {
                assert!(header.starts_with("POST /v1/completions "));
                assert_eq!(request["model"], "local-infill");
                assert_eq!(request["prompt"], "Text(");
                assert_eq!(request["suffix"], ")");
                assert!(request.get("messages").is_none());
                assert!(request.get("tools").is_none());
                json!({"choices":[{"text":"'Atlas'"}]})
            } else {
                assert!(header.starts_with("POST /v1/chat/completions "));
                assert_eq!(request["model"], "local-model");
                let user = request["messages"].as_array().unwrap().last().unwrap();
                assert_eq!(user, &json!({"role":"user", "content":"Example"}));
                assert!(request.get("suffix").is_none());
                json!({"choices":[{"delta":{"content":"answer"}}]})
            };
            let body = format!("data: {response}\n\ndata: [DONE]\n\n");
            write!(socket,"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",body.len()).unwrap();
        }
    });
    let profile = AiSettings {
        enabled: true,
        endpoint,
        model: "local-model".into(),
        completion_model: "local-infill".into(),
        ..Default::default()
    };
    assert!(
        ai.configure(
            AiSettings {
                mcp_command: "not-permitted".into(),
                ..profile.clone()
            },
            String::new()
        )
        .is_err()
    );
    ai.configure(profile, "dummy-session-secret".into())
        .unwrap();
    let provider = ai.provider().unwrap();
    let ask = AiRequest {
        task: Task::Ask,
        prompt: "Example".into(),
        ..Default::default()
    };
    let infill = AiRequest {
        task: Task::Complete,
        context: AiContext {
            code: "Text(".into(),
            suffix: ")".into(),
            ..Default::default()
        },
        ..Default::default()
    };
    for (request, expected) in [(ask, "answer"), (infill, "'Atlas'")] {
        let mut response = String::new();
        provider
            .stream(&request, &AtomicBool::new(false), &mut |delta| {
                response.push_str(delta)
            })
            .unwrap();
        assert_eq!(response, expected);
    }
    server.join().unwrap();
    let profile = open_deveco_core::AppPaths::harmonyos(files)
        .config_dir
        .join("assistant.json");
    assert!(
        !std::fs::read_to_string(profile)
            .unwrap()
            .contains("dummy-session-secret")
    );
}

fn wasm_command_and_theme(services: &AppServices, workspace: &Path) -> Result<(), String> {
    use open_deveco_core::plugin::Request;
    let package = tempfile::tempdir().unwrap();
    std::fs::write(
        package.path().join("extension.toml"),
        r#"
id = "sample"
name = "Sandbox"
version = "1.0.0"
api_version = "1"
schema_version = 1
themes = ["theme.json"]
component = "status.wasm"
[[commands]]
id = "sample.status"
title = "Sandbox Status"
"#,
    )
    .unwrap();
    std::fs::write(
        package.path().join("theme.json"),
        r##"{"name":"Aqua","id":"sample.aqua","colors":{"primary":"#105588"}}"##,
    )
    .unwrap();
    // Canonical ABI for Ok({"message":"sandbox"}). The component has no
    // imports, filesystem access or platform process dependencies.
    let wasm=wat::parse_str(r#"(component
        (core module $m
            (memory (export "mem") 1)
            (data (i32.const 0) "\00\00\00\00\10\00\00\00\15\00\00\00")
            (data (i32.const 16) "{\22message\22:\22sandbox\22}")
            (func (export "alloc") (param i32 i32 i32 i32) (result i32) i32.const 256)
            (func (export "run") (param i32 i32) (result i32) i32.const 0))
        (core instance $i (instantiate $m))
        (func (export "invoke-v1") (param "request" string)
            (result (result string (error string)))
            (canon lift (core func $i "run") (memory (core memory $i "mem")) (realloc (core func $i "alloc")))))"#).unwrap();
    std::fs::write(package.path().join("status.wasm"), wasm).unwrap();
    let host = &services.plugins;
    host.set_workspace(Some(workspace));
    let id = host.install(package.path())?;
    host.set_theme(Some("sample.aqua"))?;
    let catalog = host.catalog();
    assert_eq!(catalog.active_theme.as_deref(), Some("sample.aqua"));
    assert_eq!(catalog.themes[0].colors["primary"], "#105588");
    let invoke = || {
        host.invoke(Request {
            kind: "command".into(),
            command: "sample.status".into(),
            ..Default::default()
        })
    };
    assert_eq!(invoke()?.message.as_deref(), Some("sandbox"));
    assert!(services.plugin_tools.actions(workspace).is_empty());
    host.set_enabled(&id, false)?;
    assert!(host.catalog().active_theme.is_none());
    assert!(invoke().is_err());
    Ok(())
}
