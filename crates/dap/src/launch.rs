//! Import data only. Never pass VS Code tasks, adapter settings or commands to LLDB.
use crate::{
    DapManager,
    adapter::Startup,
    dap_client::{DapClient, resolve_dap_adapter},
    inspection::pending,
};
use open_deveco_core::path::{canonicalize_clean, from_posix_rel_path, to_posix_rel_path};
use open_deveco_core::{
    CoreError, CoreResult, DebugBackendKind, DebugSessionConfig, DebugSessionHandle,
    DebugSessionSnapshot, DebugSessionStatus, DebuggerType, LaunchJsonImport, RunConfiguration,
};
use serde_json::{Value, json};
use std::{
    fs,
    io::Read,
    path::{Path, PathBuf},
    sync::atomic::Ordering,
};

fn invalid(msg: impl ToString) -> CoreError {
    CoreError::InvalidInput(format!("launch.json: {}", msg.to_string()))
}

fn string(root: &Path, v: &Value) -> CoreResult<String> {
    let s = v
        .as_str()
        .ok_or_else(|| invalid("expected a string"))?
        .replace("${workspaceFolder}", &root.to_string_lossy());
    if s.contains("${") || s.contains('\0') {
        return Err(invalid("unsupported variable or NUL"));
    }
    Ok(s)
}

fn location(root: &Path, v: &Value) -> CoreResult<PathBuf> {
    let path = root.join(string(root, v)?);
    if path
        .components()
        .any(|c| c == std::path::Component::ParentDir)
    {
        return Err(invalid("path must stay inside the project"));
    }
    if path.starts_with(root) {
        return Ok(path);
    }
    // A literal Windows path may use the other spelling of the workspace
    // drive or UNC prefix. Resolve the alias without probing the executable.
    to_posix_rel_path(root, &path)
        .and_then(|relative| from_posix_rel_path(root, &relative))
        .ok_or_else(|| invalid("path must stay inside the project"))
}

fn parse(root: &Path, src: &str) -> CoreResult<Vec<LaunchJsonImport>> {
    let doc: Value = json5::from_str(src).map_err(invalid)?;
    let mut imports = Vec::new();
    for v in doc["configurations"]
        .as_array()
        .ok_or_else(|| invalid("missing configurations"))?
    {
        if !matches!(v["type"].as_str(), Some("lldb" | "cppdbg")) || v["request"] != "launch" {
            continue;
        }
        let mut config = RunConfiguration {
            name: v["name"].as_str().unwrap_or("C++").into(),
            debugger: DebuggerType::Native,
            ..Default::default()
        };
        if let Some(args) = v.get("args") {
            config.launch_args = args
                .as_array()
                .ok_or_else(|| invalid("args must be an array"))?
                .iter()
                .map(|a| string(root, a))
                .collect::<CoreResult<_>>()?;
        }
        if let Some(env) = v.get("environment") {
            for pair in env
                .as_array()
                .ok_or_else(|| invalid("expected environment array"))?
            {
                config
                    .environment
                    .push((string(root, &pair["name"])?, string(root, &pair["value"])?));
            }
        }
        if let Some(env) = v.get("env") {
            for (key, value) in env
                .as_object()
                .ok_or_else(|| invalid("expected env object"))?
            {
                config.environment.push((key.clone(), string(root, value)?));
            }
        }
        if config
            .environment
            .iter()
            .any(|(k, _)| k.is_empty() || k.contains(['=', '\0']))
        {
            return Err(invalid("invalid environment key"));
        }
        let mut ignored = Vec::new();
        for key in v.as_object().unwrap().keys() {
            if !matches!(
                key.as_str(),
                "name"
                    | "type"
                    | "request"
                    | "program"
                    | "args"
                    | "cwd"
                    | "environment"
                    | "env"
                    | "stopAtEntry"
                    | "stopOnEntry"
            ) {
                ignored.push(key.clone());
            }
        }
        imports.push(LaunchJsonImport {
            configuration: config,
            program: location(root, &v["program"])?,
            cwd: v
                .get("cwd")
                .map(|v| location(root, v))
                .transpose()?
                .unwrap_or_else(|| root.to_owned()),
            stop_on_entry: v["stopAtEntry"] == true || v["stopOnEntry"] == true,
            ignored,
        });
    }
    if imports.is_empty() {
        return Err(invalid("no lldb or cppdbg launch configuration"));
    }
    Ok(imports)
}

pub(super) fn read(root: &Path) -> CoreResult<Vec<LaunchJsonImport>> {
    let root = canonicalize_clean(root).map_err(invalid)?;
    let path = canonicalize_clean(&root.join(".vscode/launch.json")).map_err(invalid)?;
    if !path.starts_with(&root) || !path.is_file() {
        return Err(invalid("expected a project file"));
    }
    let mut src = String::new();
    fs::File::open(path)
        .map_err(invalid)?
        .take(1024 * 1024 + 1)
        .read_to_string(&mut src)
        .map_err(invalid)?;
    if src.len() > 1024 * 1024 {
        return Err(invalid("file exceeds 1 MiB"));
    }
    parse(&root, &src)
}

impl DapManager {
    pub(super) fn launch_reviewed(
        &self,
        entry: &LaunchJsonImport,
        config: DebugSessionConfig,
    ) -> CoreResult<DebugSessionHandle> {
        let root = config
            .workspace_root
            .as_deref()
            .ok_or_else(|| invalid("no project"))?;
        if !read(root)?.contains(entry) {
            return Err(invalid("configuration changed, review it again"));
        }
        let root = fs::canonicalize(root).map_err(invalid)?;
        if !entry.program.is_file()
            || !entry.cwd.is_dir()
            || [&entry.program, &entry.cwd]
                .iter()
                .any(|p| !p.canonicalize().is_ok_and(|p| p.starts_with(&root)))
        {
            return Err(invalid("program or cwd unavailable in project"));
        }
        let adapter = resolve_dap_adapter(&config.toolchain.clone().unwrap_or_default(), true)
            .ok_or_else(|| invalid("lldb-dap unavailable"))?;
        let (client, events) = DapClient::spawn_process(&adapter, &[], Some(&root), true)?;
        let caps = client.initialize("lldb")?;
        let run = &entry.configuration;
        let env = run
            .environment
            .iter()
            .map(|(k, v)| format!("{k}={v}"))
            .collect::<Vec<_>>();
        let params = json!({"program":entry.program,"cwd":entry.cwd,"args":run.launch_args,"env":env,"stopOnEntry":entry.stop_on_entry});
        let (buffered, breakpoints, exception_mode) = Startup::attach().configure(
            &client,
            &events,
            "launch",
            params,
            caps["supportsConfigurationDoneRequest"] == true,
            &config,
        )?;
        let id = self.next_id.fetch_add(1, Ordering::Relaxed) + 1;
        self.publish_dap(
            client,
            events,
            buffered,
            DebugSessionSnapshot {
                session_id: format!("dap-{id}"),
                backend: DebugBackendKind::LldbDap,
                status: DebugSessionStatus::Running,
                active_thread_id: Some(1),
                breakpoints,
                exception_mode,
                watches: pending(&config.watches),
                console_lines: vec![format!("[lldb] {}", run.name)],
                ..Default::default()
            },
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn native_and_editor_launch_paths_stay_within_the_same_workspace() {
        let native = std::env::current_dir().unwrap().canonicalize().unwrap();
        let workspace = canonicalize_clean(&native).unwrap();
        let config = json!({"configurations": [{
            "type": "lldb",
            "request": "launch",
            "program": native.join("bin/main"),
            "cwd": workspace.join("bin")
        }]});
        let entry = parse(&workspace, &config.to_string()).unwrap().remove(0);
        assert_eq!(entry.program, workspace.join("bin/main"));
        assert_eq!(entry.cwd, workspace.join("bin"));
        assert!(location(&workspace, &json!(native.with_file_name("other"))).is_err());
        assert!(location(&workspace, &json!("bin/../main")).is_err());
    }

    #[test]
    fn imports_native_configurations_without_tasks() {
        // read() always canonicalizes the project before expanding workspaceFolder.
        let project = std::env::current_dir().unwrap().join("demo");
        let root = project.as_path();
        let list=parse(root,r#"{configurations:[
            // enabled on this machine
            {type:"cppdbg",name:"Demo",request:"launch",program:"${workspaceFolder}/bin/main",args:["hello world"],environment:[{name:"N",value:"1"}],stopAtEntry:true,preLaunchTask:"build"},
            {type:"node",request:"launch"},
            {type:"lldb",request:"launch",program:"build/app",cwd:"build",env:{MODE:"test"},initCommands:["process launch"]},
        ]}"#).unwrap();
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].program, root.join("bin/main"));
        assert_eq!(list[0].configuration.debugger, DebuggerType::Native);
        assert_eq!(list[0].configuration.launch_args, ["hello world"]);
        assert!(list[0].stop_on_entry);
        assert_eq!(list[0].ignored, ["preLaunchTask"]);
        assert_eq!(list[1].program, root.join("build/app"));
        assert_eq!(list[1].cwd, root.join("build"));
        assert_eq!(
            list[1].configuration.environment,
            [("MODE".into(), "test".into())]
        );
        assert_eq!(list[1].ignored, ["initCommands"]);
        assert!(location(root, &json!("../bin")).is_err());
        assert!(location(root, &json!("${command:go}")).is_err());
    }
}
