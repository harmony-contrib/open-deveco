use serde_json::{Value, json};
use std::{collections::BTreeMap, path::PathBuf, sync::Mutex, time::Duration};

use nsh_base::{
    button, editor,
    editor::{EditorApi, EditorCommand, EditorPosition, EditorSelection},
};
use nsh_core::platform::Os;
use nsh_engine::{EngineConfig, Root, Size};
use nsh_testing::Headless;
use open_deveco_core::plugin::marketplace::*;
use open_deveco_core::plugin::{Command, PluginInfo, Request, Response, Theme};

use crate::{
    App,
    i18n::{self, LanguageOption},
    plugins::{self, EditorTarget, Target, commands::dispatch},
};

use super::*;

struct FakeHost(Mutex<Catalog>);

static CALLS: Mutex<Vec<String>> = Mutex::new(Vec::new());
static SOURCE_STATUS_OVERRIDE: Mutex<Option<open_deveco_core::plugin::PluginSourceStatus>> =
    Mutex::new(None);

fn record_call(call: impl Into<String>) {
    CALLS.lock().unwrap().push(call.into());
}

fn calls() -> Vec<String> {
    CALLS.lock().unwrap().clone()
}

impl PluginService for FakeHost {
    fn source_status(&self) -> open_deveco_core::plugin::PluginSourceStatus {
        SOURCE_STATUS_OVERRIDE
            .lock()
            .unwrap()
            .clone()
            .unwrap_or_else(|| open_deveco_core::plugin::PluginSourceStatus {
                available: true,
                ..Default::default()
            })
    }

    fn catalog(&self) -> Arc<Catalog> {
        Arc::new(self.0.lock().unwrap().clone())
    }

    fn uninstall(&self, id: &str) -> Result<(), String> {
        record_call("uninstall");
        let mut catalog = self.0.lock().unwrap();
        assert_eq!(id, "example.tools");
        assert_eq!(catalog.plugins.len(), 1);
        catalog.plugins.clear();
        catalog.generation += 1;
        Ok(())
    }

    fn marketplace_image(
        &self,
        entry: &MarketplaceEntry,
        index: usize,
        _: Option<&str>,
    ) -> Result<Vec<u8>, String> {
        use base64::{Engine, engine::general_purpose::STANDARD};
        assert_eq!(entry.release.id, "demo.aqua");
        if index != 0 {
            return Err("Image unavailable".into());
        }
        STANDARD.decode("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==")
            .map_err(|e|e.to_string())
    }

    fn set_enabled(&self, _: &str, enabled: bool) -> Result<(), String> {
        record_call(format!("set_enabled:{enabled}"));
        let mut catalog = self.0.lock().unwrap();
        catalog.generation += 1;
        let plugin = &mut catalog.plugins[0];
        plugin.enabled = enabled;
        plugin.authorized = enabled;
        plugin.global_authorized = enabled;
        plugin.workspace_authorized = false;
        plugin.workspace_grants = 0;
        plugin.workspace_only = false;
        catalog.commands.clear();
        catalog.themes.clear();
        catalog.active_theme = None;
        if enabled {
            catalog.themes.push(Theme {
                id: "ocean".into(),
                name: "Ocean".into(),
                colors: [("background".into(), "#112233".into())].into(),
                ..Theme::default()
            });
        }
        Ok(())
    }

    fn enable_in_workspace(&self, id: &str, generation: u64) -> Result<(), String> {
        record_call("enable_in_workspace");
        assert_eq!(generation, self.catalog().generation);
        let mut snapshot = self.0.lock().unwrap();
        snapshot.generation += 1;
        let plugin = &mut snapshot.plugins[0];
        plugin.global_authorized = false;
        if !plugin.workspace_authorized {
            plugin.workspace_grants += 1;
        }
        plugin.workspace_authorized = true;
        plugin.workspace_grants = plugin.workspace_grants.max(1);
        plugin.workspace_only = plugin.workspace_grants == 1;
        plugin.authorized = true;
        plugin.enabled = true;
        if !snapshot
            .commands
            .iter()
            .any(|c| c.id == "example.tools.inspect")
        {
            snapshot.commands.push(Command {
                id: "example.tools.inspect".into(),
                plugin_id: id.into(),
                title: "Inspect".into(),
                keybinding: "ctrl+shift+j".into(),
                ..Command::default()
            });
        }
        if !snapshot.themes.iter().any(|t| t.id == "ocean") {
            snapshot.themes.push(Theme {
                id: "ocean".into(),
                name: "Ocean".into(),
                colors: [("background".into(), "#112233".into())].into(),
                ..Theme::default()
            });
        }
        Ok(())
    }

    fn disable_in_workspace(&self, _: &str, generation: u64) -> Result<(), String> {
        record_call("disable_in_workspace");
        assert_eq!(generation, self.catalog().generation);
        let mut snapshot = self.0.lock().unwrap();
        snapshot.generation += 1;
        let active = {
            let plugin = &mut snapshot.plugins[0];
            if plugin.global_authorized {
                return Err("Plugin is authorized in all projects; disable it everywhere".into());
            }
            plugin.workspace_authorized = false;
            plugin.workspace_grants = plugin.workspace_grants.saturating_sub(1);
            plugin.workspace_only = false;
            plugin.authorized = plugin.global_authorized;
            plugin.enabled = plugin.authorized;
            plugin.enabled
        };
        if !active {
            snapshot.commands.clear();
            snapshot.themes.clear();
            snapshot.active_theme = None;
        }
        Ok(())
    }

    fn set_settings(
        &self,
        id: &str,
        generation: u64,
        values: BTreeMap<String, Value>,
    ) -> Result<(), String> {
        let mut catalog = self.0.lock().unwrap();
        assert_eq!(generation, catalog.generation);
        let plugin = &mut catalog.plugins[0];
        assert_eq!(plugin.id, id);
        plugin.values = plugin
            .settings
            .iter()
            .map(|setting| {
                let current = values.get(&setting.key).unwrap_or(&setting.default);
                setting.validate(current).unwrap();
                (setting.key.clone(), current.clone())
            })
            .collect();
        plugin.global_values = plugin.values.clone();
        plugin.workspace_values.clear();
        catalog.generation += 1;
        Ok(())
    }

    fn set_workspace_settings(
        &self,
        id: &str,
        generation: u64,
        values: BTreeMap<String, Value>,
    ) -> Result<(), String> {
        let mut catalog = self.0.lock().unwrap();
        assert_eq!(generation, catalog.generation);
        let plugin = &mut catalog.plugins[0];
        assert_eq!(plugin.id, id);
        if plugin.global_values.is_empty() {
            plugin.global_values = plugin
                .settings
                .iter()
                .map(|setting| (setting.key.clone(), setting.default.clone()))
                .collect();
        }
        let global = plugin.global_values.clone();
        let overrides = values
            .into_iter()
            .filter(|(key, value)| global.get(key) != Some(value))
            .collect::<BTreeMap<_, _>>();
        plugin.values = plugin
            .settings
            .iter()
            .map(|setting| {
                let current = overrides
                    .get(&setting.key)
                    .or_else(|| global.get(&setting.key))
                    .unwrap_or(&setting.default);
                setting.validate(current).unwrap();
                (setting.key.clone(), current.clone())
            })
            .collect();
        plugin.workspace_values = overrides;
        catalog.generation += 1;
        Ok(())
    }

    fn marketplace(&self, query: &MarketplaceQuery) -> MarketplaceCatalog {
        let entry = MarketplaceEntry {
            source: "studio".into(),
            release: MarketplaceRelease {
                name: "Aqua".into(),
                id: "demo.aqua".into(),
                publisher: "Design".into(),
                category: "Themes".into(),
                version: "1.0.0".into(),
                license: "MIT".into(),
                permissions: vec!["storage.private".into()],
                screenshots: vec![MarketplaceImage::default(); 2],
                ..Default::default()
            },
            compatible: true,
            installable: true,
            conflict: true,
            ..Default::default()
        };
        MarketplaceCatalog {
            entries: "aqua"
                .contains(&query.text.to_lowercase())
                .then_some(entry)
                .into_iter()
                .collect(),
            categories: vec!["Themes".into()],
            available: true,
            ..Default::default()
        }
    }

    fn available_updates(&self) -> Result<Vec<open_deveco_core::plugin::Release>, String> {
        Ok(vec![open_deveco_core::plugin::Release {
            id: "example.signed".into(),
            name: "Signed Demo".into(),
            version: "2.0.0".into(),
            digest: "verified".into(),
            ..Default::default()
        }])
    }

    fn install_release(&self, release: &open_deveco_core::plugin::Release) -> Result<(), String> {
        assert_eq!(release.digest, "verified");
        let mut catalog = self.0.lock().unwrap();
        catalog.generation += 1;
        catalog.plugins.push(PluginInfo {
            id: release.id.clone(),
            name: release.name.clone(),
            version: release.version.clone(),
            signed: true,
            ..Default::default()
        });
        Ok(())
    }

    fn set_theme(&self, theme: Option<&str>) -> Result<(), String> {
        let mut catalog = self.0.lock().unwrap();
        catalog.generation += 1;
        catalog.active_theme = theme.map(str::to_owned);
        Ok(())
    }

    fn invoke(&self, request: Request) -> Result<Response, String> {
        if request.kind == "extension" && request.data["point"] == "ui.projectViewDecorator" {
            let nodes = request.data["nodes"]
                .as_array()
                .cloned()
                .unwrap_or_default();
            let decorations: Vec<Value> = nodes
                .iter()
                .filter_map(|node| {
                    let id = node["id"].as_str()?;
                    (id == "entry/src/main/ets" || id.starts_with("entry/src/main/ets/")).then(
                        || {
                            json!({
                                "node": id,
                                "suffix": "1.2.0",
                                "badge": "EA",
                                "color": "#336699",
                                "tooltip": "Entry version 1.2.0"
                            })
                        },
                    )
                })
                .collect();
            return Ok(Response {
                data: json!({"decorations": decorations}),
                ..Default::default()
            });
        }
        if request.kind == "extension" && request.data["point"] == "ui.treeProvider" {
            if request.data["mode"] == "virtual" {
                let parents = request.data["parents"]
                    .as_array()
                    .cloned()
                    .unwrap_or_default();
                let has_ets = parents
                    .iter()
                    .any(|parent| parent["id"].as_str() == Some("entry/src/main/ets"));
                let nodes = if has_ets {
                    json!([
                        {"id":"usage","name":"Widget Widgets","parent":"entry/src/main/ets","is_dir":false,"path":"entry/src/main/ets/pages/Index.ets","tooltip":"Widget usage"},
                        {"id":"generated","name":"Generated","parent":"entry/src/main/ets","is_dir":true},
                        {"id":"generated/item","name":"Nested Item","parent":"generated","is_dir":false,"path":"README.md"}
                    ])
                } else {
                    json!([])
                };
                return Ok(Response {
                    data: json!({"nodes": nodes}),
                    ..Default::default()
                });
            }
            return Ok(Response {
                data: json!({"nodes":[
                    {"id":"root","name":"Atlas Root","parent":"","is_dir":true,"suffix":"v1","tooltip":"Custom view root"},
                    {"id":"root/child","name":"API Endpoints","parent":"root","command":"example.tools.inspect"}
                ]}),
                ..Default::default()
            });
        }
        if request.kind == "extension" && request.data["point"] == "ui.searchEverywhere" {
            let query = request.data["query"]
                .as_str()
                .unwrap_or_default()
                .to_lowercase();
            let results = if query.contains("plugin") {
                if request.command == "example.tools.search.tab" {
                    json!([
                        {"title":"Plugin Guide","subtitle":"Docs / guide","path":"README.md","line":1,"column":1},
                        {"title":"Inspect via Search","subtitle":"Command result","command":"example.tools.inspect"}
                    ])
                } else {
                    json!([
                        {"title":"Atlas Setting","subtitle":"Config","path":"README.md","line":1,"column":1}
                    ])
                }
            } else {
                json!([])
            };
            return Ok(Response {
                data: json!({"results": results}),
                ..Default::default()
            });
        }
        if request.command == "example.tools.chord" {
            record_call("chord");
            return Ok(Response {
                message: Some("chord".into()),
                ..Default::default()
            });
        }
        if request.command.starts_with("example.tools.status.") {
            record_call(&request.command);
            return Ok(Response {
                message: Some(request.command),
                ..Default::default()
            });
        }
        if request.command == "example.tools.overlay" {
            assert_eq!(request.kind, "extension");
            assert_eq!(request.data["point"], "ui.editorAnnotations");
            assert_eq!(request.target, "active.ets");
            assert_eq!(request.text, "abc");
            return Ok(Response {
                data: json!({"annotations":[
                    {"kind":"lens","line":0,"column":2,"title":"Review expression","command":"example.tools.inspect"},
                    {"kind":"gutter","line":0,"column":0,"color":"#116699"},
                    {"kind":"decoration","line":0,"column":0,"end_line":0,"end_column":1,"color":"#ff00ff"}
                ]}),
                ..Default::default()
            });
        }
        if request.kind == "editor" {
            let event = request.data["event"].as_str().unwrap();
            assert_eq!(request.target, "active.ets");
            if event == "close" {
                assert!(request.text.is_empty());
                return Ok(Response::default());
            }
            if event == "submit" {
                assert_eq!(request.data["action"], "example.tools.upper");
                assert_eq!(request.data["panel"]["id"], request.command);
                let value = request.data["panel"]["values"]["title"].as_str().unwrap();
                return Ok(Response {
                    data: json!({"editor":{"text":value.to_uppercase()}}),
                    ..Default::default()
                });
            }
            assert!(matches!(event, "open" | "refresh"));
            return Ok(Response {
                data: json!({"panel":{
                    "title":format!("Preview {}",request.text),
                    "fields":[{"id":"title","label":"Title","kind":"text","value":request.text}],
                    "actions":["example.tools.upper"]
                }}),
                ..Default::default()
            });
        }
        if request.command == "example.tools.submit"
            && request.data["panel"]["id"] == "example.tools.tabs"
        {
            assert_eq!(
                request.data["panel"],
                json!({"id":"example.tools.tabs","tab":"compose","values":{"phrase":"draft"}})
            );
            return Ok(Response {
                data: json!({"panel":{"title":"Notebook","tabs":[
                    {"id":"compose","title":"Compose","text":"Draft submitted"},
                    {"id":"notes","title":"Notes","text":"Notes text"}
                ]}}),
                ..Default::default()
            });
        }
        if request.command == "example.tools.submit" {
            assert_eq!(
                request.data["panel"],
                json!({"id":"example.tools.form","values":{
                    "phrase":"hello","enabled":true,"mode":"dash"
                }})
            );
            return Ok(Response {
                data: json!({"panel":{"title":"Updated preview","text":"HELLO"}}),
                ..Default::default()
            });
        }
        if request.command == "example.tools.inspect" {
            if request.data.get("name").is_some() {
                assert_eq!(request.data["name"], "Review expression");
                assert_eq!((request.line, request.column), (0, 2));
                assert_eq!(request.data["location"], "commandPalette");
            }
            return Ok(Response {
                data: serde_json::json!({
                    "panel": {"title": "Inspection", "rows": [{"label": "Source", "value": "Wasm"}]}
                }),
                ..Response::default()
            });
        }
        assert_eq!(request.selection, "abc");
        assert_eq!(request.target, "active.ets");
        assert_eq!(request.language, "arkts");
        assert!(request.text.is_empty());
        Ok(Response {
            replace_selection: Some(request.selection.to_uppercase()),
            ..Response::default()
        })
    }
}

fn setup(enabled: bool, workspace_active: bool) {
    setup_with(enabled, workspace_active, |_| {});
}

fn setup_with(enabled: bool, workspace_active: bool, configure: impl FnOnce(&mut Catalog)) {
    CALLS.lock().unwrap().clear();
    *SOURCE_STATUS_OVERRIDE.lock().unwrap() = None;
    let mut catalog = Catalog {
        workspace_active,
        plugins: vec![PluginInfo {
            id: "example.tools".into(),
            enabled,
            authorized: enabled,
            global_authorized: enabled,
            name: "Tools Demo".into(),
            version: "1.2.0".into(),
            permissions: vec![
                "editor.read-selection".into(),
                "editor.replace-selection".into(),
            ],
            ..PluginInfo::default()
        }],
        commands: if enabled {
            vec![Command {
                id: "example.tools.upper".into(),
                plugin_id: "example.tools".into(),
                title: "Uppercase".into(),
                keybinding: "mod+shift+u".into(),
                ..Command::default()
            }]
        } else {
            vec![]
        },
        ..Catalog::default()
    };
    configure(&mut catalog);
    let workbench = Arc::new(Workbench::collect(&catalog));
    let service = Arc::new(FakeHost(Mutex::new(catalog)));
    global::<Host>().set(Host {
        owner: Owner::current(),
        catalog: service.catalog(),
        workbench,
        service,
    });
    theme::apply_ide_theme();
    i18n::init_i18n(LanguageOption::En);
}

#[test]
fn welcome_embeds_plugins_and_keeps_settings_accessible() -> Result<(), String> {
    let mut config = EngineConfig::new(Root::of::<App>());
    config.environment.os = Os::MacOs;
    let mut ui = Headless::start(config).expect("start App");
    ui.wait_for("插件")?;
    ui.press("id:welcome.plugins")?;
    ui.wait_for("插件市场")?;
    assert_eq!(ui.window_ids()?, ["main"]);
    ui.wait_for("已安装的插件")?;
    ui.wait_for("从目录安装")?;
    ui.wait_for("暂未安装插件")?;
    ui.press_key("mod+,")?;
    ui.wait_for("id:settings-search")?;
    ui.press("外观与行为")?;
    ui.wait_for("主题配色")?;
    ui.press("取消")
}

#[component]
fn PluginManager() -> impl IntoElement {
    setup(false, false);
    view()
        .w_full()
        .h_full()
        .flex_col()
        .child(text(|| {
            let active = catalog();
            let ocean =
                tokens().color("background") == Some(AdaptiveColor::rgb(0x112233, 0x112233));
            format!("theme {} {}", active.generation, ocean)
        }))
        .child(plugins::settings_plugins())
        .child(plugins::settings_themes())
        .child(crate::controls::primary_button("Apply", || {
            let draft = crate::store::draft_theme();
            mutate(move |service| service.set_theme(draft.as_deref()));
        }))
}

#[test]
fn enabling_theme_and_revoking_permissions_activates_then_restores_tokens() -> Result<(), String> {
    let mut ui = Headless::start(EngineConfig {
        viewport: Size::new(px(980.0), px(720.0)),
        ..EngineConfig::new(nsh_testing::windowed_root::<PluginManager>())
    })
    .expect("start manager");
    ui.wait_for("Tools Demo")?;
    ui.type_text("id:plugin-search", "OTHER")?;
    ui.wait_for("No matching plugins")?;
    ui.clear("id:plugin-search")?;
    ui.type_text("id:plugin-search", "EXAMPLE")?;
    ui.wait_for("Read selected text")?;
    ui.press("Allow and Enable in All Projects")?;
    ui.wait_for("Ocean")?;
    ui.press("Ocean")?;
    ui.wait_for("theme 1 false")?;
    ui.press("Apply")?;
    ui.wait_for("theme 2 true")?;
    CALLS.lock().unwrap().clear();
    ui.press("Disable in All Projects")?;
    ui.wait_for("Disable this plugin in all projects?")?;
    ui.wait_for("This removes the plugin's authorization in every project.")?;
    assert!(calls().is_empty());
    ui.press("id:plugin-disable-all-cancel")?;
    ui.wait_for_gone("id:plugin-disable-all-dialog", Duration::from_secs(1))?;
    assert!(calls().is_empty());
    ui.press("Disable in All Projects")?;
    ui.wait_for("id:plugin-disable-all-confirm")?;
    ui.press("id:plugin-disable-all-confirm")?;
    ui.wait_for("theme 3 false")
}

#[test]
fn uninstall_prompt_cancels_on_escape_and_only_removes_the_confirmed_plugin() -> Result<(), String>
{
    let mut ui = Headless::start(EngineConfig {
        viewport: Size::new(px(980.), px(820.)),
        ..EngineConfig::new(nsh_testing::windowed_root::<PluginManager>())
    })
    .unwrap();
    ui.wait_for("id:plugin-uninstall")?;
    for escape in [true, false] {
        ui.press("id:plugin-uninstall")?;
        ui.wait_for("Tools Demo · 1.2.0")?;
        if escape {
            ui.press_key("escape")?;
        } else {
            ui.press("id:plugin-uninstall-cancel")?;
        }
        ui.wait_for_gone("id:plugin-uninstall-dialog", Duration::from_secs(1))?;
        ui.wait_for("theme 0 false")?;
    }
    ui.press("id:plugin-uninstall")?;
    ui.press("id:plugin-uninstall-confirm")?;
    ui.wait_for("theme 1 false")?;
    ui.wait_for("No plugins installed")
}

#[component]
fn WorkspaceManager() -> impl IntoElement {
    setup(false, true);
    plugins::bind_shortcuts();
    store::set_status_custom("Ready");
    view()
        .w_full()
        .h_full()
        .flex_col()
        .child(text(store::status_message))
        .child(plugins::settings_plugins())
        .child(plugins::plugin_window())
}

#[test]
fn a_scoped_grant_adds_a_panel_command_and_revocation_releases_its_shortcut() -> Result<(), String>
{
    let mut config = EngineConfig::new(nsh_testing::windowed_root::<WorkspaceManager>());
    config.environment.os = Os::MacOs;
    let mut ui = Headless::start(config).expect("start workspace");
    ui.wait_for("Enable in This Project")?;
    ui.press("Enable in This Project")?;
    ui.wait_for("This project only")?;
    ui.press_key("ctrl+shift+j")?;
    ui.wait_for("Inspection")?;
    ui.wait_for("Wasm")?;
    ui.press("Done")?;
    ui.press("Disable in This Project")?;
    ui.wait_for("Enable in This Project")?;
    ui.press_key("mod+shift+u")?;
    // A leaked handler would dispatch against the revoked catalog and
    // synchronously set an unavailable-command error on the status bar.
    ui.wait_for("Ready")
}

static SCOPE_SETUP: Mutex<Option<fn(&mut Catalog)>> = Mutex::new(None);

#[component]
fn ScopeManager() -> impl IntoElement {
    setup_with(false, true, |catalog| {
        if let Some(configure) = SCOPE_SETUP.lock().unwrap().take() {
            configure(catalog);
        }
    });
    view()
        .w_full()
        .h_full()
        .flex_col()
        .child(plugins::settings_plugins())
}

fn configure_multi_project(catalog: &mut Catalog) {
    let plugin = &mut catalog.plugins[0];
    plugin.enabled = true;
    plugin.authorized = true;
    plugin.workspace_authorized = true;
    plugin.workspace_grants = 2;
}

fn configure_single_project(catalog: &mut Catalog) {
    let plugin = &mut catalog.plugins[0];
    plugin.enabled = true;
    plugin.authorized = true;
    plugin.workspace_authorized = true;
    plugin.workspace_grants = 1;
    plugin.workspace_only = true;
}

fn configure_global_project(catalog: &mut Catalog) {
    let plugin = &mut catalog.plugins[0];
    plugin.enabled = true;
    plugin.authorized = true;
    plugin.global_authorized = true;
    plugin.workspace_grants = 0;
}

fn configure_other_project(catalog: &mut Catalog) {
    // The plugin is authorized only in a project other than the active one.
    catalog.plugins[0].workspace_grants = 1;
}

#[test]
fn multi_project_grant_distinguishes_scope_and_disables_only_current_project() -> Result<(), String>
{
    *SCOPE_SETUP.lock().unwrap() = Some(configure_multi_project);
    let mut ui = Headless::start(EngineConfig {
        viewport: Size::new(px(980.), px(900.)),
        ..EngineConfig::new(nsh_testing::windowed_root::<ScopeManager>())
    })
    .expect("scope");
    ui.wait_for("This and other projects")?;
    ui.wait_for("Authorized in 2 projects")?;
    ui.wait_for("Disable in This Project")?;
    ui.wait_for("Disable in All Projects")?;
    assert!(
        !ui.screen()
            .texts()
            .iter()
            .any(|text| text.contains("This project only")),
        "a multi-project grant must not render as this project only"
    );
    ui.press("id:plugin-disable-all")?;
    ui.wait_for("id:plugin-disable-all-dialog")?;
    assert!(calls().is_empty());
    ui.press("id:plugin-disable-all-cancel")?;
    ui.wait_for_gone("id:plugin-disable-all-dialog", Duration::from_secs(1))?;
    ui.press("id:plugin-disable-project")?;
    ui.wait_for("Authorized in other projects: 1")?;
    ui.wait_for("Enable in This Project")?;
    assert_eq!(calls().join(","), "disable_in_workspace");
    assert!(
        !ui.screen()
            .texts()
            .iter()
            .any(|text| text.contains("This project only")),
        "revoking the current project must not relabel the remaining grant"
    );
    Ok(())
}

#[test]
fn global_grant_requires_confirmation_before_revoking_all_projects() -> Result<(), String> {
    *SCOPE_SETUP.lock().unwrap() = Some(configure_global_project);
    let mut ui = Headless::start(EngineConfig {
        viewport: Size::new(px(980.), px(900.)),
        ..EngineConfig::new(nsh_testing::windowed_root::<ScopeManager>())
    })
    .expect("scope");
    ui.wait_for("Enabled in all projects")?;
    ui.wait_for("Disable in All Projects")?;
    assert!(
        !ui.screen()
            .texts()
            .iter()
            .any(|text| text.contains("Disable in This Project"))
    );
    ui.press("id:plugin-disable-all")?;
    ui.wait_for("Disable this plugin in all projects?")?;
    ui.wait_for("This removes the plugin's authorization in every project.")?;
    assert!(calls().is_empty());
    ui.press("id:plugin-disable-all-cancel")?;
    ui.wait_for_gone("id:plugin-disable-all-dialog", Duration::from_secs(1))?;
    assert!(calls().is_empty());
    assert!(
        ui.screen()
            .texts()
            .iter()
            .any(|text| text.contains("Enabled in all projects"))
    );
    ui.press("id:plugin-disable-all")?;
    ui.wait_for("id:plugin-disable-all-confirm")?;
    ui.press("id:plugin-disable-all-confirm")?;
    ui.wait_for_gone("id:plugin-disable-all-dialog", Duration::from_secs(1))?;
    ui.wait_for("Enable in This Project")?;
    ui.wait_for("Enable in All Projects")?;
    assert_eq!(calls().join(","), "set_enabled:false");
    assert!(
        !ui.screen()
            .texts()
            .iter()
            .any(|text| text.contains("Enabled in all projects"))
    );
    Ok(())
}

#[test]
fn single_project_grant_offers_local_revoke_only() -> Result<(), String> {
    *SCOPE_SETUP.lock().unwrap() = Some(configure_single_project);
    let mut ui = Headless::start(EngineConfig {
        viewport: Size::new(px(980.), px(900.)),
        ..EngineConfig::new(nsh_testing::windowed_root::<ScopeManager>())
    })
    .expect("scope");
    ui.wait_for("This project only")?;
    ui.wait_for("Disable in This Project")?;
    ui.wait_for_gone("Disable in All Projects", Duration::from_secs(1))?;
    ui.press("id:plugin-disable-project")?;
    ui.wait_for("Enable in This Project")?;
    ui.wait_for("Enable in All Projects")?;
    ui.wait_for_gone("This project only", Duration::from_secs(1))?;
    assert_eq!(calls().join(","), "disable_in_workspace");
    Ok(())
}

#[test]
fn other_project_grant_does_not_authorize_current_project() -> Result<(), String> {
    *SCOPE_SETUP.lock().unwrap() = Some(configure_other_project);
    let mut ui = Headless::start(EngineConfig {
        viewport: Size::new(px(980.), px(900.)),
        ..EngineConfig::new(nsh_testing::windowed_root::<ScopeManager>())
    })
    .expect("scope");
    ui.wait_for("Authorized in other projects: 1")?;
    ui.wait_for("Disable in All Projects")?;
    assert!(
        !ui.screen()
            .texts()
            .iter()
            .any(|text| text.contains("This project only")
                || text.contains("Enabled in all projects"))
    );
    ui.wait_for("Enable in This Project")?;
    ui.wait_for("Enable in All Projects")?;
    assert!(calls().is_empty());
    ui.press("id:plugin-enable-project")?;
    ui.wait_for("This and other projects")?;
    ui.wait_for("Authorized in 2 projects")?;
    ui.wait_for_gone("Authorized in other projects: 1", Duration::from_secs(1))?;
    assert_eq!(calls().join(","), "enable_in_workspace");
    Ok(())
}

#[component]
fn PluginEditor() -> impl IntoElement {
    setup(true, true);
    store::seed_plugin_editor();
    let handle = EditorTarget::Primary.mount();
    let tab = Target::Tab(1).context();
    assert_eq!(tab.filename, "inactive.rs");
    assert!(tab.read_only);
    assert_eq!(
        Target::Tree {
            name: "src".into(),
            is_dir: true
        }
        .context()
        .filename,
        "src"
    );
    let active = EditorTarget::Primary;
    plugins::bind_shortcuts();
    view()
        .w_full()
        .h_full()
        .flex_col()
        .child(
            button()
                .on_press(move || {
                    let api = handle.api::<EditorApi>().unwrap();
                    api.set_selections(vec![EditorSelection::new(
                        EditorPosition::default(),
                        EditorPosition::new(0, 3),
                    )]);
                })
                .child(text("Select all")),
        )
        .child(
            button()
                .on_press(move || {
                    dispatch(
                        "commandPalette",
                        &Target::Editor(active),
                        "example.tools.upper",
                    );
                })
                .child(text("Run")),
        )
        .child(
            button()
                .on_press(move || {
                    handle.api::<EditorApi>().unwrap().run(EditorCommand::Undo);
                })
                .child(text("Undo")),
        )
        .child(
            button()
                .on_press(move || {
                    let guard = Target::Editor(active)
                        .capture(&mut Request::default(), false)
                        .unwrap();
                    handle
                        .api::<EditorApi>()
                        .unwrap()
                        .set_selections(vec![EditorSelection::default()]);
                    assert!(guard.apply("overwritten".into()).is_none());
                })
                .child(text("Change selection")),
        )
        .child(text(|| format!("buffer {}", store::active_content())))
        .child(
            editor()
                .component_ref(&handle)
                .w_full()
                .h(px(250.0))
                .value(|| Some(store::active_content()))
                .on_change(move |value: &SharedString| {
                    active.changed(None);
                    store::update_active_content(value.clone());
                })
                .on_selection_change(move |selections: &Vec<EditorSelection>| {
                    active.changed(Some(selections))
                }),
        )
        .child(plugins::plugin_window())
}

#[component]
fn EncodedSelection() -> impl IntoElement {
    setup(true, true);
    store::seed_plugin_editor_arkts("\u{feff}a\r\nb😀c\r\n");
    let target = Target::Editor(EditorTarget::Primary);
    view()
        .size_full()
        .flex_col()
        .child(
            button()
                .on_press(move || {
                    let (_, api) = EditorTarget::Primary.api().unwrap();
                    api.set_selections(vec![EditorSelection::new(
                        EditorPosition::new(1, 1),
                        EditorPosition::new(1, 3),
                    )]);
                    let mut request = Request::default();
                    let guard = target.capture(&mut request, true).unwrap();
                    assert_eq!(request.text, "a\nb😀c\n");
                    assert_eq!(request.selection, "😀");
                    store::format::toggle_lock();
                    assert!(target.context().read_only);
                    assert!(guard.apply("bad".into()).is_none());
                    store::format::toggle_lock();
                    assert!(!target.context().read_only);
                    let guard = target.capture(&mut request, true).unwrap();
                    guard.apply("ok".into()).unwrap();
                })
                .child(text("Replace emoji")),
        )
        .child(text(|| {
            format!(
                "Encoded {}",
                store::active_content().as_str() == "\u{feff}a\r\nbokc\r\n"
            )
        }))
        .child(crate::editor::editor_pane())
}

#[test]
fn plugin_edits_use_display_utf16_positions_and_preserve_the_raw_encoding() -> Result<(), String> {
    let mut ui = Headless::start(EngineConfig::new(nsh_testing::windowed_root::<
        EncodedSelection,
    >()))
    .unwrap();
    ui.wait_for("id:workspace-editor")?;
    ui.press("Replace emoji")?;
    ui.wait_for("Encoded true")
}

#[test]
fn command_result_is_a_single_undoable_selection_edit() -> Result<(), String> {
    let mut config = EngineConfig::new(nsh_testing::windowed_root::<PluginEditor>());
    config.environment.os = Os::MacOs;
    let mut ui = Headless::start(config).expect("start editor");
    ui.wait_for("buffer abc")?;
    ui.press("Select all")?;
    ui.press("Change selection")?;
    ui.wait_for("buffer abc")?;
    for source in ["run", "key", "palette"] {
        ui.press("Select all")?;
        match source {
            "key" => ui.press_key("mod+shift+u")?,
            "palette" => {
                ui.press_key("mod+shift+p")?;
                ui.wait_for("Uppercase")?;
                ui.press("Uppercase")?;
            }
            _ => ui.press("Run")?,
        }
        ui.wait_for("buffer ABC")?;
        ui.press("Undo")?;
        ui.wait_for("buffer abc")?;
    }
    Ok(())
}

#[component]
fn TypedSettings() -> impl IntoElement {
    setup_with(false, false, |catalog| {
        catalog.plugins[0].settings = serde_json::from_value(json!([
            {"key":"count","title":"Count","default":2,"min":1,"max":5},
            {"key":"prefix","title":"Prefix","default":""},
            {"key":"enabled","title":"Preview","default":false},
            {"key":"mode","title":"Mode","default":"space","choices":["space","dash"]}
        ]))
        .unwrap();
    });
    view()
        .w_full()
        .h_full()
        .flex_col()
        .child(
            button()
                .test_id("toggle-busy")
                .on_press(|| ui_state().update(|s| s.busy = !s.busy))
                .child(text("busy")),
        )
        .child(text(|| {
            let snapshot = catalog();
            let values = &snapshot.plugins[0].values;
            format!(
                "saved {} {} {} {} {}",
                snapshot.generation,
                values
                    .get("count")
                    .and_then(Value::as_i64)
                    .unwrap_or_default(),
                values
                    .get("prefix")
                    .and_then(Value::as_str)
                    .unwrap_or_default(),
                values
                    .get("enabled")
                    .and_then(Value::as_bool)
                    .unwrap_or_default(),
                values
                    .get("mode")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
            )
        }))
        .child(plugins::settings_plugins())
}

#[test]
fn settings_validate_save_reload_and_reset_while_disabled() -> Result<(), String> {
    let mut ui = Headless::start(EngineConfig {
        viewport: Size::new(px(1040.0), px(1260.0)),
        ..EngineConfig::new(nsh_testing::windowed_root::<TypedSettings>())
    })
    .expect("settings");
    ui.wait_for("Plugin settings")?;
    ui.press("Plugin settings")?;
    ui.wait_for("Count")?;
    let count = "id:plugin-field-example.tools-count";
    ui.press("id:toggle-busy")?;
    for field in [count, "id:plugin-field-example.tools-prefix"] {
        assert!(ui.screen().accessibility(Some(field))?.unwrap().disabled);
    }
    ui.press("id:toggle-busy")?;
    assert!(!ui.screen().accessibility(Some(count))?.unwrap().disabled);
    ui.clear(count)?;
    ui.type_text(count, "6")?;
    ui.wait_for("Maximum value 5")?;
    let search = "id:plugin-search";
    ui.type_text(search, "t")?;
    ui.wait_for("Maximum value 5")?;
    assert_eq!(ui.screen().input_text(count)?, Some("6"));
    ui.clear(search)?;
    ui.clear(count)?;
    ui.type_text(count, "4")?;
    ui.type_text("id:plugin-field-example.tools-prefix", "Demo")?;
    ui.press("Yes")?;
    ui.press("dash")?;
    ui.type_text(search, "missing")?;
    ui.wait_for_gone(count, std::time::Duration::from_secs(2))?;
    ui.clear(search)?;
    ui.wait_for(count)?;
    assert_eq!(ui.screen().input_text(count)?, Some("4"));
    assert_eq!(
        ui.screen()
            .input_text("id:plugin-field-example.tools-prefix")?,
        Some("Demo")
    );
    ui.press("Save configuration")?;
    ui.wait_for("saved 1 4 Demo true dash")?;
    ui.press("Plugin settings")?;
    ui.press("Plugin settings")?;
    ui.type_text("id:plugin-field-example.tools-prefix", "X")?;
    ui.press("Save configuration")?;
    ui.wait_for("saved 2 4 DemoX true dash")?;
    ui.press("Restore defaults")?;
    ui.wait_for("saved 3 2  false space")
}

#[component]
fn TwoSettings() -> impl IntoElement {
    setup_with(false, false, |catalog| {
        catalog.plugins[0].settings = serde_json::from_value(json!([
            {"key":"prefix","title":"Prefix","default":""}
        ]))
        .unwrap();
        let mut other = catalog.plugins[0].clone();
        other.id = "second.tools".into();
        other.name = "Second plugin".into();
        catalog.plugins.push(other);
    });
    plugins::settings_plugins()
}

#[test]
fn installed_plugins_keep_separate_drafts_during_filtering() -> Result<(), String> {
    let mut ui = Headless::start(EngineConfig {
        viewport: Size::new(px(1040.), px(1260.)),
        ..EngineConfig::new(nsh_testing::windowed_root::<TwoSettings>())
    })
    .expect("settings");
    let first = "id:plugin-field-example.tools-prefix";
    let second = "id:plugin-field-second.tools-prefix";
    let search = "id:plugin-search";
    ui.wait_for("Plugin settings")?;
    ui.press("Plugin settings")?;
    ui.type_text(first, "A")?;
    ui.type_text(search, "second")?;
    ui.wait_for_gone(first, Duration::from_secs(2))?;
    ui.press("Plugin settings")?;
    ui.type_text(second, "B")?;
    ui.clear(search)?;
    ui.wait_for_gone(second, Duration::from_secs(2))?;
    ui.press("Plugin settings")?;
    ui.wait_for(first)?;
    assert_eq!(ui.screen().input_text(first)?, Some("A"));
    ui.press("Restore defaults")?;
    ui.wait_until("first settings restored", Duration::from_secs(2), |s| {
        s.input_text(first).is_ok_and(|t| t == Some(""))
    })?;
    ui.type_text(search, "second")?;
    ui.press("Plugin settings")?;
    assert_eq!(ui.screen().input_text(second)?, Some("B"));
    Ok(())
}

#[component]
fn FormPanel() -> impl IntoElement {
    setup_with(true, true, |catalog| {
        catalog.commands.push(Command {
            plugin_id: "example.tools".into(),
            id: "example.tools.selection".into(),
            title: "Requires selection".into(),
            enable_when: "editor.hasSelection".to_string().try_into().unwrap(),
            keybinding: "invalid+shortcut".into(),
            ..Default::default()
        });
        for (provider, id, title) in [
            ("example.tools", "example.tools.inspect", "Inspect current"),
            ("example.tools", "example.tools.submit", "Submit preview"),
            ("foreign", "foreign.action", "Foreign command"),
        ] {
            catalog.commands.push(Command {
                plugin_id: provider.into(),
                id: id.into(),
                title: title.into(),
                ..Default::default()
            });
        }
        for (id, point, config) in [
            (
                "example.tools.form",
                "ui.toolWindow",
                json!({
                    "title":"Composer","fields":[
                        {"id":"phrase","label":"Phrase","kind":"text"},
                        {"id":"enabled","label":"Uppercase","kind":"boolean","value":false},
                        {"id":"mode","label":"Delimiter","kind":"enum","options":["space","dash"]}
                    ],"actions":["example.tools.submit","foreign.action"]
                }),
            ),
            (
                "example.tools.tabs",
                "ui.toolWindow",
                json!({"title":"Notebook","tabs":[
                    {"id":"notes","title":"Notes","text":"Notes text"},
                    {"id":"compose","title":"Compose","fields":[{"id":"phrase","label":"Draft","kind":"text"}],"actions":["example.tools.submit"]}
                ]}),
            ),
            (
                "example.tools.picker",
                "ui.quickPick",
                json!({"title":"Pick a tool","actions":["example.tools.upper","example.tools.selection","example.tools.inspect","foreign.action"]}),
            ),
        ] {
            catalog
                .extensions
                .push(open_deveco_core::plugin::Extension {
                    plugin_id: "example.tools".into(),
                    id: id.into(),
                    point: point.into(),
                    version: 1,
                    config,
                    ..Default::default()
                });
        }
    });
    view()
        .w_full()
        .h_full()
        .flex_col()
        .child(crate::controls::top_menu(
            "Tools",
            plugins::tool_windows()
                .into_iter()
                .map(crate::app_menu::Item::custom)
                .collect(),
        ))
        .child(plugins::plugin_window())
}

#[test]
fn workbench_filters_foreign_actions_and_updates_a_form_in_place() -> Result<(), String> {
    let mut ui = Headless::start(EngineConfig {
        viewport: Size::new(px(1040.0), px(880.0)),
        ..EngineConfig::new(nsh_testing::windowed_root::<FormPanel>())
    })
    .expect("form");
    ui.wait_for("Tools")?;
    ui.press("Tools")?;
    ui.wait_for("Pick a tool · example.tools")?;
    ui.press("Pick a tool · example.tools")?;
    ui.wait_for("Uppercase")?;
    ui.wait_for_gone("Foreign command", Duration::from_secs(1))?;
    ui.press("Done")?;
    ui.press("Tools")?;
    ui.press("Composer · example.tools")?;
    ui.wait_for("Phrase")?;
    ui.wait_for_gone("Foreign command", Duration::from_secs(1))?;
    ui.type_text("id:plugin-field-example.tools.form-phrase", "hello")?;
    ui.press("Yes")?;
    ui.press("dash")?;
    ui.press("Submit preview")?;
    ui.wait_for("Updated preview")?;
    ui.wait_for("HELLO")
}

#[test]
fn quick_pick_skips_disabled_rows_and_uses_the_highlighted_command() -> Result<(), String> {
    let mut config = EngineConfig::new(nsh_testing::windowed_root::<FormPanel>());
    config.environment.os = Os::MacOs;
    let mut ui = Headless::start(config).unwrap();
    ui.wait_for("Tools")?;
    ui.press("Tools")?;
    ui.press("Pick a tool · example.tools")?;
    ui.wait_for("id:plugin-picker-query")?;
    assert!(ui.screen().selected("id:plugin-picker-row-0")?);
    assert!(!ui.screen().matches("mod+shift+u")?);
    assert!(!ui.screen().matches("invalid+shortcut")?);
    assert!(
        ui.screen()
            .texts()
            .iter()
            .any(|s| s.contains('⇧') && s.contains('U'))
    );
    ui.press_key("up")?;
    assert!(ui.screen().selected("id:plugin-picker-row-2")?);
    ui.press_key("down")?;
    assert!(ui.screen().selected("id:plugin-picker-row-0")?);
    ui.press_key("down")?;
    assert!(ui.screen().selected("id:plugin-picker-row-2")?);
    ui.type_text("id:plugin-picker-query", "inspect")?;
    assert!(ui.screen().selected("id:plugin-picker-row-0")?);
    ui.clear("id:plugin-picker-query")?;
    ui.press_key("down")?;
    ui.press_key("return")?;
    ui.wait_for("Inspection")
}

#[component]
fn LocalePickerHarness() -> impl IntoElement {
    setup_with(true, true, |catalog| {
        catalog
            .extensions
            .push(open_deveco_core::plugin::Extension {
                plugin_id: "example.tools".into(),
                id: "example.tools.picker".into(),
                point: "ui.quickPick".into(),
                version: 1,
                config: json!({"title":"Pick a tool","actions":["example.tools.upper"]}),
                ..Default::default()
            });
    });
    view()
        .w_full()
        .h_full()
        .flex_col()
        .child(
            view()
                .flex_row()
                .gap_1()
                .child(crate::controls::secondary_button("Lang En", || {
                    crate::store::set_ui_language(LanguageOption::En)
                }))
                .child(crate::controls::secondary_button("Lang ZhCn", || {
                    crate::store::set_ui_language(LanguageOption::ZhCn)
                }))
                .child(crate::controls::secondary_button("Lang ZhTw", || {
                    crate::store::set_ui_language(LanguageOption::ZhTw)
                }))
                .child(crate::controls::secondary_button("Lang Ru", || {
                    crate::store::set_ui_language(LanguageOption::Ru)
                })),
        )
        .child(crate::controls::top_menu(
            "Tools",
            plugins::tool_windows()
                .into_iter()
                .map(crate::app_menu::Item::custom)
                .collect(),
        ))
        .child(plugins::plugin_window())
}

#[test]
fn plugin_picker_keeps_its_empty_message_across_locales() -> Result<(), String> {
    let expected = [
        (LanguageOption::En, "Lang En", "No matching plugin commands"),
        (LanguageOption::ZhCn, "Lang ZhCn", "当前没有匹配的插件命令"),
        (LanguageOption::ZhTw, "Lang ZhTw", "目前沒有符合的外掛指令"),
        (LanguageOption::Ru, "Lang Ru", "Подходящих команд нет"),
    ];
    let mut config = EngineConfig::new(nsh_testing::windowed_root::<LocalePickerHarness>());
    config.environment.os = Os::MacOs;
    config.viewport = Size::new(px(1040.0), px(880.0));
    let mut ui = Headless::start(config).unwrap();
    ui.wait_for("Lang En")?;
    for (lang, button, text) in expected {
        ui.press(button)?;
        ui.wait_for("Tools")?;
        ui.press("Tools")?;
        ui.wait_for("Pick a tool · example.tools")?;
        ui.press("Pick a tool · example.tools")?;
        ui.wait_for("id:plugin-picker-query")?;
        ui.type_text("id:plugin-picker-query", "ZQQZ")?;
        ui.wait_for(text)?;
        let keymap_text = crate::i18n::startup_message(lang, "workbench.no_matches");
        assert_ne!(text, keymap_text);
        assert!(
            !ui.screen()
                .texts()
                .iter()
                .any(|shown| shown.contains(&keymap_text)),
            "{} plugin commands must keep their own empty state",
            lang.tag()
        );
        let done = crate::i18n::startup_message(lang, "plugins.done");
        ui.press(&done)?;
        ui.wait_for_gone("id:plugin-picker-query", Duration::from_secs(1))?;
    }
    Ok(())
}

#[test]
fn signed_releases_share_search_and_install_into_the_active_catalog() -> Result<(), String> {
    let mut ui = Headless::start(EngineConfig {
        viewport: Size::new(px(1040.0), px(1080.0)),
        ..EngineConfig::new(nsh_testing::windowed_root::<PluginManager>())
    })
    .expect("plugin manager");
    ui.wait_for("Check sources")?;
    ui.press("Check sources")?;
    ui.wait_for("Available plugins and updates")?;
    ui.type_text("id:plugin-search", "signed")?;
    ui.wait_for("Install")?;
    ui.press("Install")?;
    ui.wait_for_gone("Available plugins and updates", Duration::from_secs(1))?;
    ui.wait_for("Signed Demo")?;
    ui.wait_for("Verified publisher signature")
}

#[test]
fn marketplace_search_keeps_repository_conflicts_and_permissions_visible() -> Result<(), String> {
    let mut ui = Headless::start(EngineConfig {
        viewport: Size::new(px(980.), px(760.)),
        ..EngineConfig::new(nsh_testing::windowed_root::<PluginManager>())
    })
    .expect("plugin manager");
    ui.wait_for("Marketplace")?;
    ui.press("Marketplace")?;
    ui.wait_for("Select a plugin to preview details")?;
    ui.type_text("id:market-search", "missing")?;
    ui.wait_for("No matching plugins")?;
    ui.clear("id:market-search")?;
    ui.type_text("id:market-search", "AQUA")?;
    ui.press("Aqua · studio")?;
    ui.wait_for("Other repositories use this ID. Verify the repository before installing.")?;
    ui.wait_for("Version history")?;
    ui.wait_for("Save private plugin data on this device")?;
    ui.press("id:market-screenshot-0")?;
    ui.wait_for("id:market-screenshot-preview")?;
    assert!(ui.screen().selected("id:market-screenshot-0")?);
    ui.press("id:market-screenshot-1")?;
    ui.wait_for("Image unavailable")?;
    assert!(ui.screen().selected("id:market-screenshot-0")?);
    assert!(!ui.screen().selected("id:market-screenshot-1")?);
    ui.press("Installed")?;
    ui.wait_for("Tools Demo")
}

#[component]
fn MainMenuPlugin() -> impl IntoElement {
    setup_with(true, true, |catalog| {
        catalog.commands.push(Command {
            id: "example.tools.inspect".into(),
            plugin_id: "example.tools".into(),
            title: "View source".into(),
            ..Default::default()
        });
        catalog.menus.push(open_deveco_core::plugin::Menu {
            location: "menu.code".into(),
            command: "example.tools.inspect".into(),
            ..Default::default()
        });
    });
    view()
        .w_full()
        .h_full()
        .child(crate::controls::top_menu(
            "Code",
            plugins::main_menu("menu.code")
                .into_iter()
                .map(|(name, enabled, run)| crate::app_menu::command(name, enabled, run).custom())
                .collect(),
        ))
        .child(plugins::plugin_window())
}

#[test]
fn commands_registered_in_the_main_menu_dispatch_through_the_host() -> Result<(), String> {
    let mut ui = Headless::start(EngineConfig::new(nsh_testing::windowed_root::<
        MainMenuPlugin,
    >()))
    .expect("menu");
    ui.wait_for("Code")?;
    ui.press("Code")?;
    ui.wait_for("View source")?;
    ui.press("View source")?;
    ui.wait_for("Inspection")
}

#[component]
fn CustomEditor() -> impl IntoElement {
    setup_with(true, true, |catalog| {
        catalog.plugins[0].permissions.extend([
            "editor.read-document".to_string(),
            "editor.edit-document".to_string(),
        ]);
        for (id, title, editable) in [
            ("example.tools.card", "Card view", true),
            ("example.tools.read", "Preview only", false),
        ] {
            catalog
                .extensions
                .push(open_deveco_core::plugin::Extension {
                    id: id.into(),
                    plugin_id: "example.tools".into(),
                    point: "ui.editor".into(),
                    version: 1,
                    executable: true,
                    config: json!({"title":title,"editable":editable,"default":editable,"extensions":["ets"]}),
                });
        }
    });
    store::seed_plugin_editor();
    view()
        .w_full()
        .h_full()
        .flex_col()
        .child(text(store::status_message))
        .child(text(|| {
            format!(
                "buffer {} dirty {}",
                store::active_content(),
                store::is_tab_dirty(0)
            )
        }))
        .child(
            button()
                .on_press(|| mutate(|host| host.set_enabled("example.tools", false)))
                .child(text("Revoke")),
        )
        .child(
            button()
                .on_press(|| store::split_tab(1, store::SplitDirection::Right))
                .child(text("Split other file")),
        )
        .child(
            button()
                .on_press(store::format::toggle_bom)
                .child(text("Toggle BOM")),
        )
        .child(
            button()
                .on_press(store::format::toggle_lock)
                .child(text("Toggle lock")),
        )
        .child(text(|| {
            format!(
                "BOM {} display {}",
                store::format::bom(),
                store::format::display(store::active_content())
            )
        }))
        .child(text(|| {
            format!(
                "Group {:?} source {}",
                EditorTarget::active(),
                plugins::source_open()
            )
        }))
        .child(crate::editor::editor_pane())
}

#[test]
fn plugin_editor_keeps_bom_on_apply_and_undo_and_tracks_the_lock() -> Result<(), String> {
    let mut ui = Headless::start(EngineConfig {
        viewport: Size::new(px(1240.), px(850.)),
        ..EngineConfig::new(nsh_testing::windowed_root::<CustomEditor>())
    })
    .unwrap();
    ui.wait_for("Preview abc")?;
    ui.press("Toggle BOM")?;
    ui.wait_for("BOM true display abc")?;
    ui.wait_for("Preview abc")?;
    ui.press("Toggle lock")?;
    ui.wait_for("Read-only preview")?;
    ui.wait_for_gone("Undo edit", Duration::from_secs(1))?;
    ui.press("Toggle lock")?;
    ui.wait_for("Undo edit")?;
    ui.press("Uppercase")?;
    ui.wait_for("Preview ABC")?;
    ui.wait_for("BOM true display ABC")?;
    ui.press("Undo edit")?;
    ui.wait_for("BOM true display abc")
}

#[test]
fn plugin_editor_preserves_its_unsaved_draft_when_the_split_gets_focus() -> Result<(), String> {
    let mut ui = Headless::start(EngineConfig {
        viewport: Size::new(px(1240.), px(850.)),
        ..EngineConfig::new(nsh_testing::windowed_root::<CustomEditor>())
    })
    .expect("split custom editor");
    ui.wait_for("Preview abc")?;
    ui.wait_for("Group Primary source false")?;
    ui.type_text("id:plugin-field-example.tools.card-title", "x")?;
    ui.press("Split other file")?;
    ui.wait_for("Group Split source true")?;
    ui.wait_for("Preview abc")?;
    ui.press("Uppercase")?;
    ui.wait_for("Group Primary source false")?;
    ui.wait_for("Preview ABCX")?;
    ui.press("id:split-editor-tab-1")?;
    ui.wait_for("Group Split source true")?;
    ui.wait_for("buffer abc dirty true")
}

#[test]
fn plugin_editor_updates_the_original_buffer_with_undo_save_and_revocation() -> Result<(), String> {
    let mut ui = Headless::start(EngineConfig {
        viewport: Size::new(px(1024.0), px(800.0)),
        ..EngineConfig::new(nsh_testing::windowed_root::<CustomEditor>())
    })
    .expect("custom editor");
    ui.wait_for("Preview abc")?;
    ui.press("inactive.rs")?;
    ui.wait_for_gone("Card view", Duration::from_secs(1))?;
    ui.wait_for_gone("Preview abc", Duration::from_secs(1))?;
    ui.press("active.ets")?;
    ui.wait_for("Preview abc")?;
    ui.press("Source")?;
    ui.wait_for_gone("Preview abc", Duration::from_secs(1))?;
    ui.press("Card view")?;
    ui.wait_for("Preview abc")?;
    ui.type_text("id:plugin-field-example.tools.card-title", "x")?;
    ui.press("Uppercase")?;
    ui.wait_for("buffer ABCX dirty true")?;
    ui.wait_for("Preview ABCX")?;
    ui.press("Save")?;
    ui.wait_for("buffer ABCX dirty false")?;
    ui.press("Undo edit")?;
    ui.wait_for("Preview abc")?;
    ui.press("Source")?;
    ui.wait_for_gone("Preview abc", Duration::from_secs(1))?;
    ui.press("Preview only")?;
    ui.wait_for("Preview abc")?;
    ui.wait_for("Read-only preview")?;
    ui.press("Uppercase")?;
    ui.wait_for("Plugins · Read-only preview")?;
    ui.wait_for("buffer abc dirty true")?;
    ui.press("Revoke")?;
    ui.wait_for_gone("Preview abc", Duration::from_secs(1))?;
    ui.wait_for_gone("Card view", Duration::from_secs(1))
}

#[test]
fn tool_window_keeps_drafts_and_uses_tab_id_after_reordering() -> Result<(), String> {
    let mut ui = Headless::start(EngineConfig {
        viewport: Size::new(px(1040.), px(880.)),
        ..EngineConfig::new(nsh_testing::windowed_root::<FormPanel>())
    })
    .expect("tabs");
    ui.wait_for("Tools")?;
    ui.press("Tools")?;
    ui.press("Notebook · example.tools")?;
    ui.wait_for("Notes text")?;
    ui.press("Compose")?;
    ui.wait_for("Draft")?;
    ui.type_text("id:plugin-field-example.tools.tabs-compose-phrase", "draft")?;
    ui.press("Notes")?;
    ui.press("Compose")?;
    ui.press("Submit preview")?;
    ui.wait_for("Draft submitted")
}

#[test]
fn closing_plugin_tool_window_with_unsaved_draft_requires_confirmation() -> Result<(), String> {
    let mut ui = Headless::start(EngineConfig {
        viewport: Size::new(px(1040.), px(880.)),
        ..EngineConfig::new(nsh_testing::windowed_root::<FormPanel>())
    })
    .expect("draft guard");
    ui.wait_for("Tools")?;
    ui.press("Tools")?;
    ui.press("Notebook · example.tools")?;
    ui.wait_for("Notes text")?;
    ui.press("Compose")?;
    ui.wait_for("Draft")?;
    let field = "id:plugin-field-example.tools.tabs-compose-phrase";
    ui.type_text(field, "draft")?;
    ui.press("Done")?;
    ui.wait_for("id:plugin-draft-confirm")?;
    ui.press("id:plugin-draft-cancel")?;
    ui.wait_for_gone("id:plugin-draft-confirm", Duration::from_secs(1))?;
    ui.wait_for("Draft")?;
    assert_eq!(ui.screen().input_text(field)?, Some("draft"));
    ui.press("Done")?;
    ui.wait_for("id:plugin-draft-close")?;
    ui.press("id:plugin-draft-close")?;
    ui.wait_for_gone("Draft", Duration::from_secs(1))?;
    Ok(())
}

#[component]
fn BuiltinPlugin() -> impl IntoElement {
    setup_with(false, true, |catalog| {
        let plugin = &mut catalog.plugins[0];
        plugin.builtin = true;
        plugin.permissions = vec![
            "workspace.read".into(),
            "workspace.write".into(),
            "network.https".into(),
        ];
        plugin.host.read = vec!["src/".into()];
        plugin.host.write = vec!["build/".into()];
        plugin.host.hosts = vec!["example.test".into()];
    });
    plugins::settings_plugins()
}

#[test]
fn bundled_plugins_show_exact_scopes_and_only_support_global_toggle() -> Result<(), String> {
    let mut ui = Headless::start(EngineConfig {
        viewport: Size::new(px(1040.), px(1080.)),
        ..EngineConfig::new(nsh_testing::windowed_root::<BuiltinPlugin>())
    })
    .expect("builtin");
    for label in ["Built-in plugin", "src/", "build/", "example.test"] {
        ui.wait_for(label)?;
    }
    for label in ["Enable in This Project", "Reload", "Uninstall"] {
        ui.wait_for_gone(label, Duration::from_secs(1))?;
    }
    ui.press("Allow and Enable in All Projects")?;
    ui.wait_for("Enabled in all projects")?;
    ui.wait_for("Disable in All Projects")
}

#[component]
fn AnnotatedEditor() -> impl IntoElement {
    setup_with(true, true, |catalog| {
        catalog.plugins[0]
            .permissions
            .push("editor.read-document".into());
        catalog
            .extensions
            .push(open_deveco_core::plugin::Extension {
                id: "example.tools.overlay".into(),
                plugin_id: "example.tools".into(),
                point: "ui.editorAnnotations".into(),
                version: 1,
                executable: true,
                config: json!({"extensions":["ets"]}),
            });
        catalog.commands.push(Command {
            id: "example.tools.inspect".into(),
            plugin_id: "example.tools".into(),
            title: "Inspect".into(),
            ..Default::default()
        });
    });
    store::seed_plugin_editor();
    plugins::annotations::watch();
    view()
        .size_full()
        .flex_col()
        .child(
            button()
                .on_press(|| mutate(|host| host.set_enabled("example.tools", false)))
                .child(text("Revoke")),
        )
        .child(text(|| {
            format!("Marks {}", plugins::annotations::decorations().len())
        }))
        .child(crate::editor::editor_pane())
        .child(plugins::plugin_window())
}

#[test]
fn editor_block_invokes_its_owner_and_disappears_on_switch_and_revoke() -> Result<(), String> {
    let mut ui = Headless::start(EngineConfig {
        viewport: Size::new(px(1040.), px(880.)),
        ..EngineConfig::new(nsh_testing::windowed_root::<AnnotatedEditor>())
    })
    .expect("annotated editor");
    ui.wait_for("Marks 2")?;
    ui.wait_for("Review expression")?;
    ui.press("Review expression")?;
    ui.wait_for("Inspection")?;
    ui.press("Done")?;
    ui.press("inactive.rs")?;
    ui.wait_for("Marks 0")?;
    ui.wait_for_gone("Review expression", Duration::from_secs(1))?;
    ui.press("active.ets")?;
    ui.wait_for("Review expression")?;
    ui.press("Revoke")?;
    ui.wait_for("Marks 0")?;
    ui.wait_for_gone("Review expression", Duration::from_secs(1))
}

#[derive(Default)]
struct SetupMarket {
    settings: Mutex<MarketplaceSettings>,
    refreshed: Mutex<bool>,
}

impl PluginService for SetupMarket {
    fn source_status(&self) -> open_deveco_core::plugin::PluginSourceStatus {
        open_deveco_core::plugin::PluginSourceStatus {
            available: true,
            ..Default::default()
        }
    }

    fn marketplace_settings(&self) -> MarketplaceSettings {
        self.settings.lock().unwrap().clone()
    }

    fn validate_marketplace_source(
        &self,
        source: &MarketplaceSource,
    ) -> Result<(), MarketplaceSourceError> {
        if source.id.is_empty() {
            return Err(MarketplaceSourceError::InvalidId);
        }
        if !source.index_url.starts_with("https://") {
            return Err(MarketplaceSourceError::InvalidUrl);
        }
        if source.public_key != "a2".repeat(32) {
            return Err(MarketplaceSourceError::InvalidKey);
        }
        Ok(())
    }

    fn configure_marketplace(&self, settings: MarketplaceSettings) -> Result<(), String> {
        let source = &settings.sources[0];
        assert_eq!(source.id, "team.plugins");
        assert_eq!(source.index_url, "https://plugins.example.org/new.json");
        self.validate_marketplace_source(source).unwrap();
        *self.settings.lock().unwrap() = settings;
        Ok(())
    }

    fn refresh_marketplace(&self, _: Option<&str>) -> Result<(), String> {
        let mut refreshed = self.refreshed.lock().unwrap();
        assert!(!*refreshed && !self.marketplace_settings().sources.is_empty());
        *refreshed = true;
        Ok(())
    }

    fn marketplace(&self, _: &MarketplaceQuery) -> MarketplaceCatalog {
        MarketplaceCatalog {
            available: *self.refreshed.lock().unwrap(),
            ..MarketplaceCatalog::default()
        }
    }
}

#[component]
fn MarketplaceSetup() -> impl IntoElement {
    setup(false, false);
    global::<Host>().update(|host| host.service = Arc::new(SetupMarket::default()));
    view()
        .size_full()
        .flex_col()
        .child(plugins::settings_plugins())
}

#[test]
fn marketplace_setup_requires_fresh_trust_before_the_first_refresh() -> Result<(), String> {
    let mut ui = Headless::start(EngineConfig {
        viewport: Size::new(px(720.), px(610.)),
        ..EngineConfig::new(nsh_testing::windowed_root::<MarketplaceSetup>())
    })
    .expect("marketplace setup");
    ui.wait_for("Marketplace")?;
    ui.press("Marketplace")?;
    ui.wait_for("Set up Marketplace")?;
    ui.wait_for("id:market-setup-disk")?;
    ui.wait_for("id:market-repo-add")?;
    assert!(ui.screen().layout("id:market-search")?.is_none());
    let disabled = |ui: &Headless| -> Result<bool, String> {
        Ok(ui
            .screen()
            .accessibility(Some("id:market-repo-add"))?
            .unwrap()
            .disabled)
    };
    assert!(disabled(&ui)?);
    ui.type_text("id:market-repo-id", "team.plugins")?;
    ui.type_text(
        "id:market-repo-url",
        "http://plugins.example.org/index.json",
    )?;
    ui.wait_for("Enter a direct HTTPS index URL without credentials, a query or a fragment.")?;
    ui.clear("id:market-repo-url")?;
    ui.type_text(
        "id:market-repo-url",
        "https://plugins.example.org/index.json",
    )?;
    ui.type_text("id:market-repo-key", "bad")?;
    ui.wait_for("Enter the 64 hexadecimal digits of the Ed25519 public key.")?;
    ui.clear("id:market-repo-key")?;
    ui.type_text("id:market-repo-key", &"A2".repeat(32))?;
    assert!(disabled(&ui)?);
    let trust = "I verified this public key and trust its owner.";
    ui.press(trust)?;
    assert!(!disabled(&ui)?);
    ui.clear("id:market-repo-url")?;
    ui.type_text("id:market-repo-url", "https://plugins.example.org/new.json")?;
    assert!(disabled(&ui)?);
    ui.press(trust)?;
    ui.press("id:market-repo-add")?;
    ui.wait_for("id:market-search")?;
    ui.wait_for("No matching plugins")?;
    ui.wait_for_gone("id:market-repo-add", Duration::from_secs(1))
}

#[derive(Default)]
struct UpdateMarket(Mutex<Vec<String>>);

impl PluginService for UpdateMarket {
    fn source_status(&self) -> open_deveco_core::plugin::PluginSourceStatus {
        open_deveco_core::plugin::PluginSourceStatus {
            available: true,
            ..Default::default()
        }
    }

    fn marketplace(&self, _: &MarketplaceQuery) -> MarketplaceCatalog {
        let done = self.0.lock().unwrap();
        let mut result = MarketplaceCatalog {
            available: true,
            ..Default::default()
        };
        for id in ["First", "Second", "Unrelated"] {
            let installed = id != "Unrelated";
            let outdated = installed && !done.iter().any(|value| value == id);
            if outdated {
                result.updates.push(UpdateAvailable {
                    source: "studio".into(),
                    id: id.into(),
                    version: "2.0.0".into(),
                    installed: "1.0.0".into(),
                    needs_approval: false,
                });
            }
            result.entries.push(MarketplaceEntry {
                source: "studio".into(),
                release: MarketplaceRelease {
                    id: id.into(),
                    name: id.into(),
                    version: "2.0.0".into(),
                    description: format!("Details for {id}"),
                    ..Default::default()
                },
                compatible: true,
                installable: outdated || !installed,
                installed: installed.then(|| {
                    if outdated {
                        "1.0.0".into()
                    } else {
                        "2.0.0".into()
                    }
                }),
                ..Default::default()
            });
        }
        result
    }
    fn install_marketplace(&self, entry: &MarketplaceEntry, _: Option<&str>) -> Result<(), String> {
        assert_eq!(entry.installed.as_deref(), Some("1.0.0"));
        let mut done = self.0.lock().unwrap();
        assert!(!done.contains(&entry.release.id));
        done.push(entry.release.id.clone());
        Ok(())
    }
}

#[component]
fn AvailableUpdates() -> impl IntoElement {
    setup(false, false);
    global::<Host>().update(|host| host.service = Arc::new(UpdateMarket::default()));
    view()
        .size_full()
        .flex_col()
        .child(plugins::settings_plugins())
}

#[test]
fn installed_update_count_opens_a_matching_list_and_advances_after_install() -> Result<(), String> {
    let mut ui = Headless::start(EngineConfig {
        viewport: Size::new(px(1080.), px(830.)),
        ..EngineConfig::new(nsh_testing::windowed_root::<AvailableUpdates>())
    })
    .expect("updates");
    let two = "Plugin updates available · 2";
    let one = "Plugin updates available · 1";
    ui.wait_for(two)?;
    ui.press(two)?;
    ui.wait_for("Details for First")?;
    ui.wait_for("Second")?;
    assert!(!ui.screen().texts().iter().any(|s| s.contains("Unrelated")));
    ui.press("id:market-install-selected")?;
    ui.wait_for("Details for Second")?;
    assert!(!ui.screen().texts().iter().any(|s| s.contains("First")));
    ui.press("Update available")?;
    ui.wait_for(one)?;
    ui.press(one)?;
    ui.wait_for("Details for Second")?;
    ui.press("id:market-install-selected")?;
    ui.wait_for("No updates available.")?;
    ui.press("Installed")?;
    ui.wait_for("Tools Demo")?;
    assert!(
        !ui.screen()
            .texts()
            .iter()
            .any(|s| s.contains("Plugin updates available"))
    );
    ui.press("Marketplace")?;
    ui.wait_for("Unrelated")?;
    Ok(())
}

#[test]
fn catalog_refresh_preserves_open_tool_window_and_refreshes_changed_content() {
    let extension = |config: Value| open_deveco_core::plugin::Extension {
        plugin_id: "example.tools".into(),
        id: "example.tools.panel".into(),
        point: "ui.toolWindow".into(),
        version: 1,
        config,
        executable: false,
    };
    let mut snapshot = Catalog {
        plugins: vec![PluginInfo {
            id: "example.tools".into(),
            enabled: true,
            authorized: true,
            ..Default::default()
        }],
        extensions: vec![extension(json!({"title": "First"}))],
        ..Default::default()
    };
    let page = Page::Panel {
        provider: "example.tools".into(),
        id: "example.tools.panel".into(),
        content: json!({"title": "First"}),
    };
    // Identical contributions keep the exact page (and its form drafts).
    assert_eq!(super::refreshed_page(&page, &snapshot), Some(page.clone()));
    snapshot.extensions[0].config = json!({"title": "Second"});
    let refreshed = super::refreshed_page(&page, &snapshot).unwrap();
    assert!(matches!(
        refreshed,
        Page::Panel { content, .. } if content["title"] == "Second"
    ));
    snapshot.plugins[0].enabled = false;
    assert_eq!(super::refreshed_page(&page, &snapshot), None);
    // Command panels not backed by a toolWindow contribution stay open while
    // their plugin remains enabled.
    snapshot.plugins[0].enabled = true;
    snapshot.extensions.clear();
    assert_eq!(super::refreshed_page(&page, &snapshot), Some(page.clone()));
}

#[component]
fn ConfigurableSettings() -> impl IntoElement {
    setup_with(true, true, |catalog| {
        catalog.plugins[0].settings = serde_json::from_value(json!([
            {"key":"count","title":"Count","default":2,"min":1,"max":5,"section":"general","section_titles":{"en":"General"},"order":1},
            {"key":"ratio","title":"Ratio","default":0.5,"min":0.0,"max":1.0,"section":"general","section_titles":{"en":"General"},"subsection":"advanced","subsection_titles":{"en":"Advanced"},"order":2},
            {"key":"tags","title":"Tags","default":["a"],"choices":["a","b","c"],"section":"filters","section_titles":{"en":"Filters"},"order":3},
            {"key":"token","title":"Token","default":"","format":"password","section":"general","section_titles":{"en":"General"},"order":4},
            {"key":"folder","title":"Folder","default":"","format":"folder","section":"general","section_titles":{"en":"General"},"order":5},
            {"key":"extras","title":"Extras","default":[],"items":"string","min_items":0,"max_items":3,"section":"filters","section_titles":{"en":"Filters"},"order":6}
        ]))
        .unwrap();
    });
    crate::store::set_ui_language(crate::i18n::LanguageOption::En);
    store::select_plugin_settings("example.tools", None);
    view()
        .size_full()
        .flex_col()
        .child(text(|| {
            let snapshot = catalog();
            let plugin = &snapshot.plugins[0];
            format!(
                "saved {} {} {}",
                snapshot.generation,
                plugin
                    .values
                    .get("ratio")
                    .and_then(Value::as_f64)
                    .unwrap_or_default(),
                plugin.workspace_values.len()
            )
        }))
        .child(plugins::settings_plugin_page())
}

#[test]
fn plugin_configurable_page_supports_new_field_types_and_workspace_overrides() -> Result<(), String>
{
    let mut ui = Headless::start(EngineConfig {
        viewport: Size::new(px(1040.), px(1320.)),
        ..EngineConfig::new(nsh_testing::windowed_root::<ConfigurableSettings>())
    })
    .expect("configurable settings");
    for label in [
        "General", "Advanced", "Filters", "Count", "Ratio", "Token", "Folder",
    ] {
        ui.wait_for(label)?;
    }
    ui.press("id:plugin-scope-workspace")?;
    ui.wait_for("Workspace values are saved in .open-deveco/plugin-settings.json.")?;
    ui.clear("id:plugin-field-example.tools-ratio")?;
    ui.type_text("id:plugin-field-example.tools-ratio", "1.5")?;
    ui.wait_for("Maximum value 1")?;
    ui.clear("id:plugin-field-example.tools-ratio")?;
    ui.type_text("id:plugin-field-example.tools-ratio", "0.25")?;
    ui.press("b")?;
    ui.press("id:plugin-field-example.tools-extras-add")?;
    ui.wait_for("id:plugin-field-example.tools-extras-0")?;
    ui.type_text("id:plugin-field-example.tools-extras-0", "extra")?;
    ui.press("Save configuration")?;
    ui.wait_for("saved 1 0.25 3")?;
    ui.press("Reset to global")?;
    ui.wait_for("saved 2 0.5 0")?;
    Ok(())
}

#[component]
fn DecoratedTree() -> impl IntoElement {
    setup_with(true, true, |catalog| {
        catalog.plugins[0].permissions.extend([
            "extension.ui.projectViewDecorator".into(),
            "extension.ui.treeProvider".into(),
        ]);
        catalog
            .extensions
            .push(open_deveco_core::plugin::Extension {
                id: "example.tools.decorate".into(),
                plugin_id: "example.tools".into(),
                point: "ui.projectViewDecorator".into(),
                version: 1,
                executable: true,
                config: json!({"paths": ["entry/src/main/ets"]}),
            });
        catalog
            .extensions
            .push(open_deveco_core::plugin::Extension {
                id: "example.tools.virtual".into(),
                plugin_id: "example.tools".into(),
                point: "ui.treeProvider".into(),
                version: 1,
                executable: true,
                config: json!({"mode": "virtual"}),
            });
    });
    crate::plugins::project_view::clear();
    crate::store::seed_plugin_workspace_tree();
    view()
        .size_full()
        .w_full()
        .h_full()
        .flex_col()
        .child(text(|| {
            format!("active {:?}", crate::store::active_file_index())
        }))
        .child(crate::panels::left_explorer_panel())
}

#[test]
fn project_tree_applies_decorations_and_virtual_provider_nodes() -> Result<(), String> {
    let mut ui = Headless::start(EngineConfig {
        viewport: Size::new(px(460.), px(720.)),
        ..EngineConfig::new(nsh_testing::windowed_root::<DecoratedTree>())
    })
    .unwrap();
    ui.wait_for("id:project-node:entry/src/main/ets")?;
    ui.wait_for("1.2.0")?;
    ui.wait_for("EA")?;
    ui.wait_for("Widget Widgets")?;
    ui.wait_for("Nested Item")?;
    ui.press("id:project-node:/plugin/example.tools.virtual/v/usage")?;
    ui.press("id:project-node:/plugin/example.tools.virtual/v/generated/item")?;
    ui.wait_for("active Some(1)")
}

#[component]
fn CustomTreeExplorer() -> impl IntoElement {
    setup_with(true, true, |catalog| {
        catalog.plugins[0]
            .permissions
            .push("extension.ui.treeProvider".into());
        catalog.commands.push(Command {
            id: "example.tools.inspect".into(),
            plugin_id: "example.tools".into(),
            title: "Inspect".into(),
            ..Default::default()
        });
        catalog
            .extensions
            .push(open_deveco_core::plugin::Extension {
                id: "example.tools.tree".into(),
                plugin_id: "example.tools".into(),
                point: "ui.treeProvider".into(),
                version: 1,
                executable: true,
                config: json!({"title": "Atlas View", "mode": "view"}),
            });
    });
    crate::plugins::project_view::clear();
    crate::store::seed_plugin_workspace_tree();
    view()
        .size_full()
        .flex_col()
        .child(crate::panels::left_explorer_panel())
        .child(plugins::plugin_window())
}

#[test]
fn custom_tree_view_provider_renders_rows_and_runs_owned_commands() -> Result<(), String> {
    let mut config = EngineConfig::new(nsh_testing::windowed_root::<CustomTreeExplorer>());
    config.environment.os = Os::MacOs;
    config.viewport = Size::new(px(720.), px(720.));
    let mut ui = Headless::start(config).unwrap();
    ui.wait_for("id:project-tree-scroll")?;
    ui.press("id:explorer.view")?;
    ui.wait_for("Atlas View")?;
    ui.press("Atlas View")?;
    ui.wait_for("Atlas Root")?;
    ui.press("id:plugin-tree-row-root")?;
    ui.wait_for("API Endpoints")?;
    ui.press("id:plugin-tree-row-root/child")?;
    ui.wait_for("Inspection")
}

#[component]
fn SearchEverywherePlugin() -> impl IntoElement {
    setup_with(true, true, |catalog| {
        catalog.plugins[0]
            .permissions
            .push("extension.ui.searchEverywhere".into());
        catalog.commands.push(Command {
            id: "example.tools.inspect".into(),
            plugin_id: "example.tools".into(),
            title: "Inspect".into(),
            ..Default::default()
        });
        catalog
            .extensions
            .push(open_deveco_core::plugin::Extension {
                id: "example.tools.search.tab".into(),
                plugin_id: "example.tools".into(),
                point: "ui.searchEverywhere".into(),
                version: 1,
                executable: true,
                config: json!({"title": "Docs", "mode": "tab"}),
            });
        catalog
            .extensions
            .push(open_deveco_core::plugin::Extension {
                id: "example.tools.search.all".into(),
                plugin_id: "example.tools".into(),
                point: "ui.searchEverywhere".into(),
                version: 1,
                executable: true,
                config: json!({"mode": "all"}),
            });
    });
    crate::plugins::project_view::clear();
    crate::store::seed_plugin_workspace_tree();
    view()
        .size_full()
        .flex_col()
        .child(
            button()
                .on_press(crate::plugins::open_everywhere)
                .child(text("Open Search")),
        )
        .child(text(|| {
            format!("Active {:?}", crate::store::active_file_index())
        }))
        .child(plugins::plugin_window())
}

#[test]
fn search_everywhere_mixes_plugin_results_and_previews_on_click() -> Result<(), String> {
    let mut config = EngineConfig::new(nsh_testing::windowed_root::<SearchEverywherePlugin>());
    config.environment.os = Os::MacOs;
    config.viewport = Size::new(px(1100.), px(720.));
    let mut ui = Headless::start(config).unwrap();
    ui.wait_for("Active Some(0)")?;
    ui.press("Open Search")?;
    ui.wait_for("id:workbench.query")?;
    ui.type_text("id:workbench.query", "plugin")?;
    ui.wait_for("Atlas Setting")?;
    ui.wait_for("id:workbench.plugin-tab-0")?;
    ui.press("id:workbench.plugin-tab-0")?;
    ui.wait_for("Plugin Guide")?;
    ui.press("id:workbench.result-0")?;
    ui.wait_for("Active Some(1)")?;
    ui.wait_for("id:workbench.query")?;
    ui.press_key("escape")?;
    ui.wait_for_gone("id:workbench.query", Duration::from_secs(1))?;
    ui.press("Open Search")?;
    ui.wait_for("id:workbench.query")?;
    ui.type_text("id:workbench.query", "plugin")?;
    ui.wait_for("id:workbench.plugin-tab-0")?;
    ui.press("id:workbench.plugin-tab-0")?;
    ui.wait_for("Plugin Guide")?;
    ui.press("id:workbench.result-0")?;
    ui.press("id:workbench.result-0")?;
    ui.wait_for_gone("id:workbench.query", Duration::from_secs(2))
}

#[component]
fn PluginTemplateHarness() -> impl IntoElement {
    setup_with(true, true, |catalog| {
        catalog
            .extensions
            .push(open_deveco_core::plugin::Extension {
                id: "example.tools.module".into(),
                plugin_id: "example.tools".into(),
                point: "project.template".into(),
                version: 2,
                executable: false,
                config: json!({
                    "title": "Feature Scaffold",
                    "description": "Multi-file module",
                    "kind": "module",
                    "files": {"{{module}}/src/{{feature}}.ets": "// {{project}} {{module}} {{feature}}"},
                    "fields": [{"key": "feature", "title": "Feature Name", "default": "Demo"}]
                }),
            });
        catalog
            .extensions
            .push(open_deveco_core::plugin::Extension {
                id: "example.tools.files".into(),
                plugin_id: "example.tools".into(),
                point: "project.fileTemplate".into(),
                version: 1,
                executable: false,
                config: json!({
                    "title": "ArkTS Templates",
                    "templates": [{"name": "Model", "extension": "ets", "text": "export class Model {}"}]
                }),
            });
    });
    crate::plugins::project_view::clear();
    crate::store::seed_plugin_workspace_tree();
    let context = crate::windows::scaffold::NewContext::at(None);
    let entries = crate::windows::scaffold::new_menu_entries(&context);
    let labels = entries
        .iter()
        .map(|entry| entry.title().to_string())
        .collect::<Vec<_>>()
        .join("|");
    let children = entries
        .iter()
        .find(|entry| entry.title().as_str() == "ArkTS Templates")
        .map(|entry| {
            entry
                .children
                .iter()
                .map(|child| child.title().to_string())
                .collect::<Vec<_>>()
                .join(",")
        })
        .unwrap_or_default();
    view()
        .size_full()
        .flex_col()
        .child(text(format!("labels {labels}")))
        .child(text(format!("children {children}")))
        .child(
            button()
                .on_press(|| {
                    crate::plugins::templates::open_module_wizard(
                        "example.tools",
                        "example.tools.module",
                    )
                })
                .child(text("Open Template")),
        )
        .child(crate::plugins::template_wizard::window())
}

#[test]
fn plugin_templates_register_in_new_menu_and_validate_wizard_fields() -> Result<(), String> {
    let mut config = EngineConfig::new(nsh_testing::windowed_root::<PluginTemplateHarness>());
    config.environment.os = Os::MacOs;
    config.viewport = Size::new(px(760.), px(720.));
    let mut ui = Headless::start(config).unwrap();
    ui.wait_for("Open Template")?;
    let texts = ui.screen().texts();
    assert!(
        texts.iter().any(|line| line.contains("Feature Scaffold")),
        "{texts:?}"
    );
    assert!(
        texts.iter().any(|line| line.contains("ArkTS Templates")),
        "{texts:?}"
    );
    assert!(
        texts.iter().any(|line| line.contains("children Model")),
        "{texts:?}"
    );
    ui.press("Open Template")?;
    ui.wait_for("Feature Name")?;
    ui.wait_for("id:plugin-template-module")?;
    ui.clear("id:plugin-template-module")?;
    ui.type_text("id:plugin-template-module", "1bad")?;
    ui.press("id:plugin-template-create")?;
    ui.wait_for("Module names must start with a letter and use only letters, digits, _ or -.")?;
    ui.clear("id:plugin-template-module")?;
    ui.type_text("id:plugin-template-module", "feature")?;
    ui.clear("id:plugin-template-field-feature")?;
    ui.type_text("id:plugin-template-field-feature", "Profile")?;
    assert_eq!(
        ui.screen().input_text("id:plugin-template-field-feature")?,
        Some("Profile")
    );
    Ok(())
}

#[component]
fn PluginKeymapHarness() -> impl IntoElement {
    setup_with(true, true, |catalog| {
        catalog.commands.push(Command {
            id: "example.tools.chord".into(),
            plugin_id: "example.tools".into(),
            title: "Chord Demo".into(),
            keybinding: "ctrl+alt+k ctrl+u".into(),
            ..Default::default()
        });
    });
    crate::workbench::apply_keymap(Default::default());
    view()
        .size_full()
        .flex_col()
        .child(text(|| {
            let prefs = crate::store::draft_keymap();
            let value = prefs
                .overrides
                .get(&prefs.preset)
                .and_then(|map| map.get("plugin:example.tools.chord"))
                .cloned()
                .unwrap_or_default();
            format!("Chord override {value}")
        }))
        .child(crate::workbench::settings_page())
}

#[test]
fn plugin_actions_appear_in_keymap_with_chord_rebinding() -> Result<(), String> {
    let mut config = EngineConfig::new(nsh_testing::windowed_root::<PluginKeymapHarness>());
    config.environment.os = Os::Linux;
    config.viewport = Size::new(px(900.), px(760.));
    let mut ui = Headless::start(config).unwrap();
    ui.wait_for("id:keymap.filter")?;
    ui.clear("id:keymap.filter")?;
    ui.type_text("id:keymap.filter", "Chord Demo")?;
    ui.wait_for("Chord Demo")?;
    ui.press(&format!(
        "id:keymap.row-{}",
        crate::workbench::ACTIONS.len() + 1
    ))?;
    ui.press("id:keymap.chord")?;
    ui.press("id:keymap.shortcut")?;
    ui.press_key("ctrl+alt+k")?;
    ui.press_key("ctrl+u")?;
    ui.press("id:keymap.assign")?;
    ui.wait_for("Keymap changes are pending; use Apply or OK to save")?;
    ui.wait_for("Chord override ctrl+alt+k ctrl+u")
}

#[component]
fn ChordHarness() -> impl IntoElement {
    setup_with(true, true, |catalog| {
        catalog.commands.push(Command {
            id: "example.tools.chord".into(),
            plugin_id: "example.tools".into(),
            title: "Chord Demo".into(),
            keybinding: "ctrl+alt+k ctrl+u".into(),
            ..Default::default()
        });
    });
    crate::workbench::apply_keymap(Default::default());
    crate::plugins::bind_shortcuts();
    view().size_full().child(text(|| {
        format!("Status {}", crate::store::status_message())
    }))
}

#[test]
fn chord_keybindings_dispatch_plugin_actions() -> Result<(), String> {
    let mut config = EngineConfig::new(nsh_testing::windowed_root::<ChordHarness>());
    config.environment.os = Os::Linux;
    let mut ui = Headless::start(config).unwrap();
    ui.wait_for("text:/^Status /")?;
    ui.press_key("ctrl+alt+k")?;
    ui.press_key("ctrl+u")?;
    ui.wait_for("Status example.tools · chord")
}

#[component]
fn SourceDiagnosticsHarness() -> impl IntoElement {
    setup_with(false, true, |_| {
        *SOURCE_STATUS_OVERRIDE.lock().unwrap() =
            Some(open_deveco_core::plugin::PluginSourceStatus {
                available: true,
                config_path: Some(PathBuf::from("/tmp/plugin-sources.toml")),
                configured: true,
                valid_sources: 0,
                issues: vec![open_deveco_core::plugin::PluginSourceIssue {
                    entry: 1,
                    source: Some("team".into()),
                    message: "missing field `public_key`".into(),
                }],
                ..Default::default()
            });
    });
    view()
        .size_full()
        .flex_col()
        .child(plugins::settings_plugins())
}

#[test]
fn invalid_offline_source_config_shows_diagnostics_and_keeps_management_actions()
-> Result<(), String> {
    let mut ui = Headless::start(EngineConfig {
        viewport: Size::new(px(1040.0), px(760.0)),
        ..EngineConfig::new(nsh_testing::windowed_root::<SourceDiagnosticsHarness>())
    })
    .unwrap();
    ui.wait_for("id:plugin-source-diagnostics")?;
    ui.wait_for("text:/Configuration file: .*plugin-sources\\.toml/")?;
    ui.wait_for("text:/team: missing field/")?;
    ui.wait_for("Install from Folder")?;
    Ok(())
}

#[component]
fn PluginKeybindingsHarness() -> impl IntoElement {
    use open_deveco_core::{KeymapPreset, KeymapSettings, plugin::Menu};

    setup_with(true, true, |catalog| {
        catalog.commands.clear();
        for (id, title, keybinding) in [
            (
                "example.tools.status.conflict",
                "Conflict Find Action",
                "mod+shift+f",
            ),
            (
                "example.tools.status.reserved",
                "Reserved Paste Action",
                "mod+v",
            ),
            (
                "example.tools.status.invalid",
                "Invalid Key Action",
                "bogus+key",
            ),
            (
                "example.tools.status.valid",
                "Valid Shortcut Action",
                "mod+shift+u",
            ),
            (
                "example.tools.status.chord1",
                "Primary Chord Action",
                "ctrl+alt+k ctrl+u",
            ),
            (
                "example.tools.status.chord2",
                "Duplicate Chord Action",
                "ctrl+alt+k ctrl+u",
            ),
        ] {
            catalog.commands.push(Command {
                id: id.into(),
                plugin_id: "example.tools".into(),
                title: title.into(),
                keybinding: keybinding.into(),
                ..Default::default()
            });
        }
        for cmd in [
            "example.tools.status.conflict",
            "example.tools.status.valid",
        ] {
            catalog.menus.push(Menu {
                command: cmd.into(),
                location: "editorTab.context".into(),
                ..Default::default()
            });
        }
    });
    crate::store::seed_plugin_editor();
    crate::workbench::apply_keymap(KeymapSettings::default());
    crate::plugins::bind_shortcuts();
    crate::store::set_status_custom("Ready");
    view()
        .size_full()
        .flex_col()
        .child(text(|| {
            format!("Status {}", crate::store::status_message())
        }))
        .child(
            view()
                .flex_row()
                .gap_2()
                .child(crate::controls::top_menu(
                    "PluginMenu",
                    vec![plugins::menu_items(
                        "editorTab.context",
                        Target::Editor(EditorTarget::Primary),
                    )],
                ))
                .child(
                    crate::controls::secondary_button("Open Palette", plugins::open_palette)
                        .test_id("test.open-palette"),
                )
                .child(
                    crate::controls::secondary_button("Open Search", plugins::open_everywhere)
                        .test_id("test.open-everywhere"),
                )
                .child(
                    crate::controls::secondary_button("Eclipse", || {
                        crate::workbench::apply_keymap(KeymapSettings {
                            preset: KeymapPreset::Eclipse,
                            ..Default::default()
                        });
                    })
                    .test_id("test.preset-eclipse"),
                )
                .child(
                    crate::controls::secondary_button("DevEco", || {
                        crate::workbench::apply_keymap(KeymapSettings::default());
                    })
                    .test_id("test.preset-deveco"),
                )
                .child(
                    crate::controls::secondary_button("Rebind Find", || {
                        let mut prefs = KeymapSettings::default();
                        prefs
                            .overrides
                            .entry(KeymapPreset::DevEco)
                            .or_default()
                            .insert("menu.find_in_files".into(), "ctrl+alt+9".into());
                        crate::store::set_status_custom("Ready");
                        crate::workbench::apply_keymap(prefs);
                    })
                    .test_id("test.override-find-off"),
                ),
        )
        .child(plugins::plugin_window())
}

#[test]
fn rejected_plugin_shortcuts_hide_across_palette_everywhere_and_menus_and_recompute_on_keymap_change()
-> Result<(), String> {
    use nsh_core::{keymap::Keystroke, platform::ColorScheme};

    for scheme in [ColorScheme::Light, ColorScheme::Dark] {
        let mut config =
            EngineConfig::new(nsh_testing::windowed_root::<PluginKeybindingsHarness>());
        config.environment.os = Os::MacOs;
        config.environment.idiom = nsh_core::platform::Idiom::Desktop;
        config.environment.color_scheme = scheme;
        config.viewport = Size::new(px(1100.0), px(740.0));
        let mut ui = Headless::start(config).unwrap();
        ui.wait_for("Status Ready")?;

        let mac_find_owned = Keystroke::parse_with("mod+shift+f", true)
            .unwrap()
            .label(Os::MacOs, true);
        let mac_valid_owned = Keystroke::parse_with("mod+shift+u", true)
            .unwrap()
            .label(Os::MacOs, true);
        let mac_find_label = mac_find_owned.as_str();
        let mac_valid_label = mac_valid_owned.as_str();

        // 1. In Command Palette (DevEco): rejected shortcuts hide, commands still run, valid displays.
        ui.press("id:test.open-palette")?;
        ui.wait_for("id:workbench.query")?;
        for (query, title) in [
            ("Reserved Paste", "Reserved Paste Action"),
            ("Invalid Key", "Invalid Key Action"),
            ("Duplicate Chord", "Duplicate Chord Action"),
            ("Conflict Find", "Conflict Find Action"),
        ] {
            ui.clear("id:workbench.query")?;
            ui.type_text("id:workbench.query", query)?;
            ui.wait_for(title)?;
            assert_eq!(ui.screen().count("id:workbench.result-shortcut-0")?, 0);
        }
        ui.clear("id:workbench.query")?;
        ui.type_text("id:workbench.query", "Primary Chord")?;
        ui.wait_for("Primary Chord Action")?;
        assert_eq!(ui.screen().count("id:workbench.result-shortcut-0")?, 1);

        ui.clear("id:workbench.query")?;
        ui.type_text("id:workbench.query", "Valid Shortcut")?;
        ui.wait_for("Valid Shortcut Action")?;
        assert_eq!(ui.screen().count("id:workbench.result-shortcut-0")?, 1);
        assert!(ui.screen().texts().contains(&mac_valid_label));
        assert!(
            !ui.screen()
                .layout("id:workbench.result-0")?
                .unwrap()
                .clipped
        );

        // Activating the conflicting command from Command Palette still executes cleanly.
        ui.clear("id:workbench.query")?;
        ui.type_text("id:workbench.query", "Conflict Find")?;
        ui.wait_for("Conflict Find Action")?;
        assert_eq!(ui.screen().count("id:workbench.result-shortcut-0")?, 0);
        ui.press_key("enter")?;
        ui.wait_for("Status example.tools · example.tools.status.conflict")?;
        ui.wait_for_gone("id:workbench.query", Duration::from_secs(1))?;

        // 2. Search Everywhere: both All and Actions tabs match Command Palette rules.
        ui.press("id:test.open-everywhere")?;
        ui.wait_for("id:workbench.query")?;
        for check_actions_tab in [false, true] {
            if check_actions_tab {
                ui.press("id:workbench.actions")?;
                assert!(ui.screen().selected("id:workbench.actions")?);
            }
            ui.clear("id:workbench.query")?;
            ui.type_text("id:workbench.query", "Valid Shortcut")?;
            ui.wait_for("Valid Shortcut Action")?;
            assert_eq!(ui.screen().count("id:workbench.result-shortcut-0")?, 1);
            assert!(ui.screen().texts().contains(&mac_valid_label));

            ui.clear("id:workbench.query")?;
            ui.type_text("id:workbench.query", "Conflict Find")?;
            ui.wait_for("Conflict Find Action")?;
            assert_eq!(ui.screen().count("id:workbench.result-shortcut-0")?, 0);
            assert!(!ui.screen().texts().contains(&mac_find_label));
        }
        ui.press("id:workbench.result-0")?;
        ui.wait_for("Status example.tools · example.tools.status.conflict")?;
        ui.wait_for_gone("id:workbench.query", Duration::from_secs(1))?;

        // 3. Plugin menu hides rejected mod+shift+f while displaying effective mod+shift+u.
        ui.press("PluginMenu")?;
        ui.wait_for("Conflict Find Action")?;
        ui.wait_for("Valid Shortcut Action")?;
        assert!(ui.screen().texts().contains(&mac_valid_label));
        assert!(!ui.screen().texts().contains(&mac_find_label));
        ui.press_key("escape")?;
        ui.wait_for_gone("Conflict Find Action", Duration::from_secs(1))?;

        // 4. Switching preset to Eclipse releases mod+shift+f and updates all views & dispatch.
        ui.press("id:test.preset-eclipse")?;
        ui.press("id:test.open-palette")?;
        ui.wait_for("id:workbench.query")?;
        ui.type_text("id:workbench.query", "Conflict Find")?;
        ui.wait_for("Conflict Find Action")?;
        assert_eq!(ui.screen().count("id:workbench.result-shortcut-0")?, 1);
        assert!(ui.screen().texts().contains(&mac_find_label));
        ui.press_key("escape")?;
        ui.wait_for_gone("id:workbench.query", Duration::from_secs(1))?;

        ui.press("id:test.open-everywhere")?;
        ui.wait_for("id:workbench.query")?;
        ui.type_text("id:workbench.query", "Conflict Find")?;
        ui.wait_for("Conflict Find Action")?;
        assert_eq!(ui.screen().count("id:workbench.result-shortcut-0")?, 1);
        assert!(ui.screen().texts().contains(&mac_find_label));
        ui.press_key("escape")?;
        ui.wait_for_gone("id:workbench.query", Duration::from_secs(1))?;

        ui.press("id:test.preset-deveco")?;
        ui.press("id:test.open-palette")?;
        ui.wait_for("id:workbench.query")?;
        ui.type_text("id:workbench.query", "Conflict Find")?;
        ui.wait_for("Conflict Find Action")?;
        assert_eq!(ui.screen().count("id:workbench.result-shortcut-0")?, 0);
        ui.press_key("escape")?;
        ui.wait_for_gone("id:workbench.query", Duration::from_secs(1))?;

        // 5. Custom override freeing menu.find_in_files recomputes conflict reactively & binds shortcut.
        ui.press("id:test.override-find-off")?;
        ui.press("id:test.open-everywhere")?;
        ui.wait_for("id:workbench.query")?;
        ui.type_text("id:workbench.query", "Conflict Find")?;
        ui.wait_for("Conflict Find Action")?;
        assert_eq!(ui.screen().count("id:workbench.result-shortcut-0")?, 1);
        assert!(ui.screen().texts().contains(&mac_find_label));
        ui.press_key("escape")?;
        ui.wait_for_gone("id:workbench.query", Duration::from_secs(1))?;

        // Pressing mod+shift+f directly now invokes the newly unbound plugin command.
        ui.wait_for("Status Ready")?;
        let before = calls().len();
        ui.press_key("mod+shift+f")?;
        ui.wait_for("Status example.tools · example.tools.status.conflict")?;
        assert!(calls().len() > before);
        assert_eq!(
            calls().last().map(String::as_str),
            Some("example.tools.status.conflict")
        );
    }
    Ok(())
}
