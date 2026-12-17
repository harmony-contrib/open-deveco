//! Uses this executable as an isolated child. Does not depend on a shell or a real MCP server.
use open_deveco_plugin::{
    PluginHost,
    api::{PluginService, TestRequest},
    tools::{Output, Profiles},
};
use serde_json::{Value, json};
use std::{
    env, fs, io,
    time::{Duration, Instant},
};

fn mcp_fixture() {
    let mut lines = io::stdin()
        .lines()
        .map(|s| serde_json::from_str::<Value>(&s.unwrap()).unwrap());
    let init = lines.next().unwrap();
    assert_eq!(init["method"], "initialize");
    println!(
        "{}",
        json!({"jsonrpc":"2.0","id":1,"result":{"protocolVersion":init["params"]["protocolVersion"],"capabilities":{"tools":{}}}})
    );
    assert_eq!(lines.next().unwrap()["method"], "notifications/initialized");
    let call = lines.next().unwrap();
    assert_eq!(call["method"], "tools/call");
    assert_eq!(call["params"]["name"], "describe");
    assert_eq!(call["params"]["arguments"]["format"], "short");
    println!("{}", json!({"jsonrpc":"2.0","id":"ping","method":"ping"}));
    assert_eq!(lines.next().unwrap()["id"], "ping");
    println!(
        "{}",
        json!({"jsonrpc":"2.0","id":2,"result":{"content":[{"type":"text","text":"sample"}]}})
    );
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    match env::args().nth(1).as_deref() {
        Some("mcp") => {
            mcp_fixture();
            return Ok(());
        }
        Some("wait") => {
            std::thread::sleep(Duration::from_secs(12));
            return Ok(());
        }
        Some("lcov") => {
            let source = env::current_dir()?.join("sample.rs");
            println!(
                "SF:{}\nFN:1,run\nFNDA:2,run\nDA:1,2\nDA:2,0\nBRDA:1,0,0,1\nBRDA:1,0,1,-\nend_of_record",
                source.display()
            );
            return Ok(());
        }
        Some("json-coverage") => {
            let operation: TestRequest =
                serde_json::from_str(&env::var("OPEN_DEVECO_TEST_REQUEST")?)?;
            assert_eq!(operation, TestRequest::Coverage);
            println!(
                "{}",
                json!({"kind":"coverage","files":[{"path":"sample.rs","lines":[{"line":1,"hits":2},{"line":2,"hits":0}],"branches":[{"line":1,"covered":1,"total":2}],"functions":[{"line":1,"name":"run","hits":2}]}]})
            );
            return Ok(());
        }
        Some("cases") => {
            let operation: TestRequest =
                serde_json::from_str(&env::var("OPEN_DEVECO_TEST_REQUEST")?)?;
            if operation == TestRequest::Discover {
                println!(
                    "{}",
                    json!({"kind":"tests","cases":[{"suite":"UI","name":"menu","status":"discovered"}]})
                );
                return Ok(());
            }
            println!(
                "{}",
                json!({"kind":"tests","cases":[{"suite":"UI","name":"menu","status":"failed","file":"demo.rs","line":3}]})
            );
            std::process::exit(1);
        }
        Some("task") => {
            assert_eq!(env::args().nth(2).as_deref(), Some("one argument"));
            println!("native task output");
            eprintln!("test diagnostic");
            return Ok(());
        }
        _ => (),
    }
    let dir = tempfile::tempdir()?;
    let canonical_root = dir.path().canonicalize()?;
    let root = canonical_root.as_path();
    let host = PluginHost::open(root.join("profile"))?;
    fs::write(
        root.join("extension.toml"),
        r#"
id="sample"
name="Tools"
version="1.0.0"
schema_version=1
api_version="1"
permissions=["extension.mcp.server","extension.run.task","extension.test.runner"]
[[extensions]]
id="sample.mcp"
point="mcp.server"
version=1
[[extensions]]
id="sample.task"
point="run.task"
version=1
config={args=["must not reach the child"]}
[[extensions]]
id="sample.cases"
point="test.runner"
version=1
[[extensions]]
id="sample.vcs"
point="vcs.action"
version=1
"#,
    )?;
    let mut text = String::new();
    for (id, point, contribution, args) in [
        ("list", "mcp.server", "mcp", r#"["mcp"]"#),
        ("demo", "run.task", "task", r#"["task","one argument"]"#),
        ("cancel", "run.task", "task", r#"["wait"]"#),
        ("denied", "vcs.action", "vcs", r#"["task"]"#),
    ] {
        text += &format!(
            r#"
[[tools]]
id="{id}"
title="{id}"
plugin="sample"
point="{point}"
contribution="sample.{contribution}"
executable={}
workspace={}
args={args}
timeout_secs=1
"#,
            serde_json::to_string(&env::current_exe()?)?,
            serde_json::to_string(root)?
        );
        if point == "mcp.server" {
            text += "method='tools/call'\nparams={name='describe', arguments={format='short'}}\n";
        }
    }
    let profiles = Profiles::parse(text.as_bytes())?;
    assert!(Profiles::parse(text.replace("tools/call", "invalid").as_bytes()).is_err());
    assert!(Profiles::parse(text.repeat(2).as_bytes()).is_err());
    let test_runner = Profiles::parse(
        text.replace(
            "contribution=\"sample.task\"",
            "contribution=\"sample.cases\"",
        )
        .replace(
            "point=\"run.task\"",
            "point=\"test.runner\"\nformat=\"json\"\ntest_cases=true",
        )
        .replace("[\"task\",\"one argument\"]", "[\"cases\"]")
        .as_bytes(),
    )?;
    let id = host.install(root)?;
    host.set_workspace(Some(root));
    assert_eq!(profiles.available(&host.catalog(), root).count(), 0);
    host.enable_in_workspace(&id, host.catalog().generation)?;
    let catalog = host.catalog();
    let mut coverage_profiles = String::new();
    for (id, format, options) in [
        ("lcov", "lcov", ""),
        ("json-coverage", "json", "test_coverage=true"),
    ] {
        coverage_profiles += &format!(
            r#"
[[tools]]
id="{id}"
title="{id}"
plugin="sample"
point="test.runner"
contribution="sample.cases"
executable={}
workspace={}
args=["{id}"]
format="{format}"
{options}
"#,
            serde_json::to_string(&env::current_exe()?)?,
            serde_json::to_string(root)?
        );
    }
    assert!(
        Profiles::parse(
            coverage_profiles
                .replace("test.runner", "run.task")
                .as_bytes()
        )
        .is_err()
    );
    let coverage_profiles = Profiles::parse(coverage_profiles.as_bytes())?;
    let mut reports = Vec::new();
    for profile in coverage_profiles.available(&catalog, root) {
        let Output::Report(open_deveco_plugin::api::ToolReport::Coverage { files }) =
            profile.run_operation(&TestRequest::Coverage, || false)?
        else {
            panic!("expected coverage")
        };
        assert_eq!(files[0].path, "sample.rs");
        assert_eq!(files[0].summary().branches.covered, 1);
        assert_eq!(files[0].summary().lines.total, 2);
        assert!(
            profile
                .run_operation(&TestRequest::Discover, || false)
                .is_err()
        );
        reports.push(files);
    }
    assert_eq!(reports.len(), 2);
    assert_eq!(reports[0], reports[1]);
    let runner = test_runner
        .available(&catalog, root)
        .find(|tool| tool.id == "demo")
        .unwrap();
    let Output::Report(open_deveco_plugin::api::ToolReport::Tests { cases }) =
        runner.run(|| false)?
    else {
        panic!()
    };
    assert_eq!(cases[0].line, Some(3));
    let case = |name: &str| TestRequest::RunCase {
        suite: "UI".into(),
        name: name.into(),
    };
    runner.run_operation(&TestRequest::Discover, || false)?;
    runner.run_operation(&case("menu"), || false)?;
    assert!(runner.run_operation(&case("other"), || false).is_err());
    assert!(
        runner
            .run_operation(&case("invalid\nname"), || false)
            .is_err()
    );
    assert!(
        profiles
            .available(&catalog, root)
            .next()
            .unwrap()
            .run_operation(&case("menu"), || false)
            .is_err()
    );
    let tools = profiles.available(&catalog, root).collect::<Vec<_>>();
    assert_eq!(tools.len(), 3);
    assert_eq!(profiles.available(&catalog, &root.join("other")).count(), 0);
    assert!(host.tool_available(&profiles, "list", catalog.generation));
    let Output::Text(result) = tools[0].run(|| false)? else {
        panic!()
    };
    assert_eq!(
        serde_json::from_str::<Value>(&result)?["content"][0]["text"],
        "sample"
    );
    let Output::Text(output) = tools[1].run(|| false)? else {
        panic!()
    };
    assert!(output.contains("native task output") && output.contains("test diagnostic"));
    let start = Instant::now();
    assert!(
        tools[2]
            .run(|| start.elapsed() > Duration::from_millis(60))
            .unwrap_err()
            .contains("cancelled")
    );
    assert!(tools[2].run(|| false).unwrap_err().contains("timed out"));
    host.set_workspace(None);
    assert!(!host.tool_available(&profiles, "demo", catalog.generation));
    println!("Plugin tool process, scope, cancellation and MCP checks passed");
    Ok(())
}
