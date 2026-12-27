use super::*;
use open_deveco_core::{
    PluginAgentServerLaunch, PluginAgentServerSpec, PluginContextServerCommand,
    PluginContextServerConfiguration, PluginContextServerSpec, PluginDapAiProvider,
    PluginIndexedDocsProviderSpec, PluginSlashCommandCompletion, PluginSlashCommandOutput,
    PluginSlashCommandSection, PluginSlashCommandSpec,
    plugin::{Catalog, PluginInfo, PluginService},
};
use std::{
    collections::BTreeMap,
    os::unix::fs::PermissionsExt,
    path::PathBuf,
    sync::{
        Arc, RwLock,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
};

struct MockPlugins(RwLock<Catalog>);

impl MockPlugins {
    fn set_enabled(&self, id: &str, enabled: bool) {
        let mut cat = self.0.write().unwrap();
        for p in &mut cat.plugins {
            if p.id == id {
                p.enabled = enabled;
            }
        }
        cat.generation += 1;
    }
}

impl PluginService for MockPlugins {
    fn catalog(&self) -> Arc<Catalog> {
        Arc::new(self.0.read().unwrap().clone())
    }
}

struct MockDapAi {
    mcp_script: PathBuf,
    agent_script: PathBuf,
    agent_resolve_count: AtomicUsize,
}

impl PluginDapAiProvider for MockDapAi {
    fn context_servers(&self, catalog: &Catalog) -> Vec<PluginContextServerSpec> {
        catalog
            .plugins
            .iter()
            .filter(|p| p.enabled && p.id == "zed.demo")
            .map(|_| PluginContextServerSpec {
                plugin_id: "zed.demo".into(),
                server_name: "ctx-one".into(),
            })
            .collect()
    }

    fn context_server_configuration(
        &self,
        _plugin_id: &str,
        _server_name: &str,
        _workspace_root: Option<&Path>,
    ) -> Result<Option<PluginContextServerConfiguration>, String> {
        Ok(Some(PluginContextServerConfiguration {
            installation_instructions: "Ready out of the box".into(),
            settings_schema: r#"{"type":"object"}"#.into(),
            default_settings: "{}".into(),
        }))
    }

    fn context_server_command(
        &self,
        _plugin_id: &str,
        _server_name: &str,
        _workspace_root: Option<&Path>,
    ) -> Result<PluginContextServerCommand, String> {
        Ok(PluginContextServerCommand {
            command: self.mcp_script.to_string_lossy().into_owned(),
            args: vec!["--stdio".into()],
            env: BTreeMap::from([("PLUGIN_CTX_ENV".into(), "ok".into())]),
        })
    }

    fn slash_commands(&self, catalog: &Catalog) -> Vec<PluginSlashCommandSpec> {
        catalog
            .plugins
            .iter()
            .filter(|p| p.enabled && p.id == "zed.demo")
            .map(|_| PluginSlashCommandSpec {
                plugin_id: "zed.demo".into(),
                name: "summarize".into(),
                description: "Summarize selection".into(),
                tooltip_text: "Run plugin summarizer".into(),
                requires_argument: true,
            })
            .collect()
    }

    fn complete_slash_command_argument(
        &self,
        _plugin_id: &str,
        _command: &PluginSlashCommandSpec,
        args: &[String],
    ) -> Result<Vec<PluginSlashCommandCompletion>, String> {
        let prefix = args.last().map(String::as_str).unwrap_or_default();
        Ok(vec![PluginSlashCommandCompletion {
            label: format!("topic:{prefix}"),
            new_text: "architecture".into(),
            run_command: false,
        }])
    }

    fn run_slash_command(
        &self,
        _plugin_id: &str,
        command: &PluginSlashCommandSpec,
        args: &[String],
        _workspace_root: Option<&Path>,
    ) -> Result<PluginSlashCommandOutput, String> {
        let text = format!("{}: {}", command.name, args.join(" "));
        Ok(PluginSlashCommandOutput {
            sections: vec![PluginSlashCommandSection {
                start: 0,
                end: text.len() as u32,
                label: "Summary".into(),
            }],
            text,
        })
    }

    fn indexed_docs_providers(&self, catalog: &Catalog) -> Vec<PluginIndexedDocsProviderSpec> {
        catalog
            .plugins
            .iter()
            .filter(|p| p.enabled && p.id == "zed.demo")
            .map(|_| PluginIndexedDocsProviderSpec {
                plugin_id: "zed.demo".into(),
                provider_name: "ark-docs".into(),
            })
            .collect()
    }

    fn suggest_docs_packages(
        &self,
        _plugin_id: &str,
        _provider_name: &str,
    ) -> Result<Vec<String>, String> {
        Ok(vec!["arkui".into(), "kit.AbilityKit".into()])
    }

    fn index_docs(
        &self,
        _plugin_id: &str,
        _provider_name: &str,
        package_name: &str,
    ) -> Result<BTreeMap<String, String>, String> {
        Ok(BTreeMap::from([(
            format!("{package_name}::Column"),
            "Layout container".into(),
        )]))
    }

    fn agent_servers(&self, catalog: &Catalog) -> Vec<PluginAgentServerSpec> {
        catalog
            .plugins
            .iter()
            .filter(|p| p.enabled && p.id == "zed.demo")
            .map(|_| PluginAgentServerSpec {
                plugin_id: "zed.demo".into(),
                server_id: "mock-agent".into(),
                display_name: "Mock External Agent".into(),
                icon: None,
                default_mode: Some("code".into()),
                favorite_models: vec!["local-model".into()],
                target_key: Some("current".into()),
                target_supported: true,
                archive_url: None,
                sha256: None,
                command: Some(self.agent_script.to_string_lossy().into_owned()),
                args: vec!["serve".into()],
                env: BTreeMap::from([("AGENT_FLAG".into(), "1".into())]),
            })
            .collect()
    }

    fn resolve_agent_server(
        &self,
        _plugin_id: &str,
        _server_id: &str,
        _allow_download: bool,
    ) -> Result<PluginAgentServerLaunch, String> {
        self.agent_resolve_count.fetch_add(1, Ordering::Relaxed);
        Ok(PluginAgentServerLaunch {
            command: self.agent_script.to_string_lossy().into_owned(),
            args: vec!["serve".into()],
            env: BTreeMap::from([("AGENT_FLAG".into(), "1".into())]),
            workdir: self.agent_script.parent().unwrap().to_path_buf(),
            default_mode: Some("code".into()),
            favorite_models: vec![],
        })
    }
}

fn write_exec_script(path: &Path, body: &str) {
    fs::write(path, body).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o700)).unwrap();
}

#[test]
fn plugin_context_servers_persist_across_turns_and_evict_immediately_on_revoke_or_disable() {
    let dir = tempfile::tempdir().unwrap();
    let spawns = dir.path().join("spawns.log");
    let calls = dir.path().join("calls.log");
    let mcp_script = dir.path().join("ctx-mcp.sh");
    write_exec_script(
        &mcp_script,
        &format!(
            r#"#!/bin/sh
[ "$PLUGIN_CTX_ENV" = "ok" ] || exit 11
printf 'spawn\n' >> "{spawns}"
while IFS= read -r line; do
  case "$line" in
    *'"method":"initialize"'*)
      printf '%s\n' '{{"jsonrpc":"2.0","id":1,"result":{{"protocolVersion":"2025-11-25","capabilities":{{"tools":{{}}}}}}}}'
      ;;
    *'"method":"tools/list"'*)
      id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
      printf '%s\n' "{{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{{\"tools\":[{{\"name\":\"echo\",\"description\":\"Echo\",\"inputSchema\":{{\"type\":\"object\"}}}}]}}}}"
      ;;
    *'"method":"tools/call"'*)
      id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
      printf 'call\n' >> "{calls}"
      printf '%s\n' "{{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{{\"content\":[{{\"type\":\"text\",\"text\":\"ctx-pong\"}}]}}}}"
      ;;
  esac
done
"#,
            spawns = spawns.display(),
            calls = calls.display(),
        ),
    );
    let agent_script = dir.path().join("agent.sh");
    write_exec_script(&agent_script, "#!/bin/sh\nsleep 30\n");

    let plugins = Arc::new(MockPlugins(RwLock::new(Catalog {
        workspace_active: true,
        generation: 1,
        plugins: vec![PluginInfo {
            id: "zed.demo".into(),
            name: "Zed Demo".into(),
            enabled: true,
            ..Default::default()
        }],
        ..Default::default()
    })));
    let bridge = Arc::new(MockDapAi {
        mcp_script,
        agent_script,
        agent_resolve_count: AtomicUsize::new(0),
    });

    let settings_path = dir.path().join("ai.json");
    let ai = Assistant::open(settings_path.clone()).unwrap();
    ai.configure(
        AiSettings {
            enabled: true,
            endpoint: "https://example.org/v1".into(),
            model: "local".into(),
            ..Default::default()
        },
        "secret".into(),
    )
    .unwrap();
    ai.attach_plugin_context(plugins.clone(), bridge.clone());

    // Before explicit user trust: plugin MCP server is listed as untrusted & never spawned.
    let states = ai.plugin_context_servers();
    assert_eq!(states.len(), 1);
    assert!(!states[0].trusted);
    assert!(!states[0].connected);
    let cancel = AtomicBool::new(false);
    assert!(ai.provider().unwrap().tools(&cancel).is_err());
    assert!(
        ai.provider()
            .unwrap()
            .call_tool(&format!("{}__echo", states[0].pool_key), "{}", &cancel)
            .is_err()
    );
    assert!(!spawns.exists(), "untrusted server must not spawn");

    // Grant trust: multi-turn calls reuse the single persistent child process.
    ai.set_plugin_context_server_trusted("zed.demo", "ctx-one", true)
        .unwrap();
    let pool_key = ai.plugin_context_servers()[0].pool_key.clone();
    let tools = ai.provider().unwrap().tools(&cancel).unwrap();
    assert_eq!(tools.len(), 1);
    let tool_name = tools[0].name.clone();
    assert!(tool_name.starts_with(&format!("{pool_key}__")));

    let out1 = ai
        .provider()
        .unwrap()
        .call_tool(&tool_name, "{}", &cancel)
        .unwrap();
    let out2 = ai
        .provider()
        .unwrap()
        .call_tool(&tool_name, "{}", &cancel)
        .unwrap();
    assert!(out1.contains("ctx-pong"), "{out1}");
    assert!(out2.contains("ctx-pong"), "{out2}");
    assert_eq!(fs::read_to_string(&spawns).unwrap().lines().count(), 1);
    assert_eq!(fs::read_to_string(&calls).unwrap().lines().count(), 2);
    assert!(ai.plugin_context_servers()[0].connected);

    // Persisted trust reloads cleanly across Assistant::open.
    let reloaded = Assistant::open(settings_path).unwrap();
    reloaded.attach_plugin_context(plugins.clone(), bridge.clone());
    assert!(reloaded.plugin_context_servers()[0].trusted);

    // Revoking trust evicts the pooled child process immediately.
    ai.set_plugin_context_server_trusted("zed.demo", "ctx-one", false)
        .unwrap();
    assert!(!ai.plugin_context_servers()[0].trusted);
    assert!(!ai.plugin_context_servers()[0].connected);
    assert!(ai.provider().unwrap().tools(&cancel).is_err());

    // Re-trust spawns a fresh child, then disabling plugin immediately evicts it again.
    ai.set_plugin_context_server_trusted("zed.demo", "ctx-one", true)
        .unwrap();
    assert_eq!(ai.provider().unwrap().tools(&cancel).unwrap().len(), 1);
    assert_eq!(fs::read_to_string(&spawns).unwrap().lines().count(), 2);
    plugins.set_enabled("zed.demo", false);
    ai.sync_plugin_context_servers().unwrap();
    assert!(ai.plugin_context_servers().is_empty());
    assert!(ai.provider().unwrap().tools(&cancel).is_err());

    // Re-enable plugin to test slash commands, indexed docs, and external agent trust gates.
    plugins.set_enabled("zed.demo", true);
    let cmds = ai.plugin_slash_commands();
    assert_eq!(cmds.len(), 1);
    let comps = ai
        .complete_plugin_slash_command("zed.demo", "summarize", &["ar".into()])
        .unwrap();
    assert_eq!(comps[0].new_text, "architecture");
    let out = ai
        .run_plugin_slash_command("zed.demo", "summarize", &["architecture".into()], None)
        .unwrap();
    assert_eq!(out.sections.len(), 1);
    assert_eq!(out.sections[0].label, "Summary");

    let docs = ai.plugin_indexed_docs_providers();
    assert_eq!(docs.len(), 1);
    assert_eq!(
        ai.suggest_plugin_docs_packages("zed.demo", "ark-docs")
            .unwrap(),
        vec!["arkui", "kit.AbilityKit"]
    );
    assert_eq!(
        ai.index_plugin_docs("zed.demo", "ark-docs", "arkui")
            .unwrap()["arkui::Column"],
        "Layout container"
    );

    // Agent server rejects unconfirmed launch BEFORE resolving/downloading binary.
    assert!(
        ai.launch_plugin_agent_server("zed.demo", "mock-agent", false, true, Some(dir.path()))
            .is_err()
    );
    assert_eq!(bridge.agent_resolve_count.load(Ordering::Relaxed), 0);

    let running = ai
        .launch_plugin_agent_server("zed.demo", "mock-agent", true, true, Some(dir.path()))
        .unwrap();
    assert!(running.running);
    assert!(ai.plugin_agent_server_statuses()[0].running);
    ai.stop_plugin_agent_server("zed.demo", "mock-agent")
        .unwrap();
    assert!(!ai.plugin_agent_server_statuses()[0].running);

    // Disabling plugin while external agent server is running tears it down cleanly.
    ai.launch_plugin_agent_server("zed.demo", "mock-agent", true, true, Some(dir.path()))
        .unwrap();
    assert!(ai.plugin_agent_server_statuses()[0].running);
    plugins.set_enabled("zed.demo", false);
    ai.sync_plugin_context_servers().unwrap();
    assert!(ai.plugin_agent_server_statuses().is_empty());
}
