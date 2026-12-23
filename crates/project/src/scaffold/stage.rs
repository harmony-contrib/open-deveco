//! Stage source generators. Publish all resources and registrations through
//! one Plan so invalid or conflicting metadata leaves the project intact.
use super::{Plan, identifier, invalid, list, manifest, scanner};
use open_deveco_core::{
    CoreResult, ExtensionAbilityTemplateKind as Extension, InsightIntentMode, ModuleKind,
    NewInsightIntentConfig, NewStartupTaskConfig, NewWorkerConfig, ScaffoldResult,
};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

fn context(root: &Path, module: &str, application: bool) -> CoreResult<(Plan, PathBuf)> {
    let project = scanner::detect_project(root)?;
    let selected = project
        .modules
        .iter()
        .find(|m| m.name == module)
        .ok_or_else(|| invalid("Unknown module"))?;
    if application && !matches!(selected.kind, ModuleKind::Entry | ModuleKind::Feature) {
        return Err(invalid("Select an entry or feature module"));
    }
    Ok((Plan::new(&project.root), selected.root.clone()))
}

fn object<'a>(doc: &'a mut Value, key: &str) -> CoreResult<&'a mut Value> {
    let field = doc
        .as_object_mut()
        .ok_or_else(|| invalid("Expected an object"))?
        .entry(key)
        .or_insert_with(|| json!({}));
    if !field.is_object() {
        return Err(invalid(format!("Expected an object at {key}")));
    }
    Ok(field)
}

pub(super) fn extension(
    plan: &mut Plan,
    module: &Path,
    kind: Extension,
    name: &str,
    entry: &mut Value,
    route: &str,
    har: bool,
) -> CoreResult<String> {
    let class = kind.class_name();
    if class == name
        || matches!(
            name,
            "Want" | "UIExtensionContentSession" | "workScheduler" | "LocalStorage" | "common"
        )
    {
        return Err(invalid("Class conflicts with a template import"));
    }
    let (tag, imports, methods) = match kind {
        Extension::EmbeddedUi | Extension::Ui => {
            let body = if kind == Extension::Ui {
                "onSessionCreate(want: Want, session: UIExtensionContentSession): void {\n  }\n\n  onSessionDestroy(session: UIExtensionContentSession): void {\n  }"
                    .to_owned()
            } else if har || module_kind_har(module) {
                format!(
                    "onSessionCreate(want: Want, session: UIExtensionContentSession): void {{\n    const storage: LocalStorage = new LocalStorage();\n    storage.setOrCreate('session', session);\n    try {{\n      session.loadContentByName('{name}Page', storage);\n    }} catch (error) {{\n      console.error(JSON.stringify(error));\n    }}\n  }}\n\n  onSessionDestroy(session: UIExtensionContentSession): void {{\n    session.terminateSelf().catch(() => {{\n    }});\n  }}"
                )
            } else {
                format!(
                    "onSessionCreate(want: Want, session: UIExtensionContentSession): void {{\n    const storage: LocalStorage = new LocalStorage();\n    storage.setOrCreate('session', session);\n    try {{\n      session.loadContent('{route}', storage);\n    }} catch (error) {{\n      console.error(JSON.stringify(error));\n    }}\n  }}\n\n  onSessionDestroy(session: UIExtensionContentSession): void {{\n    session.terminateSelf().catch(() => {{\n    }});\n  }}"
                )
            };
            (
                if kind == Extension::Ui { "sys/commonUI" } else { "embeddedUI" },
                format!("import {{ {class}, UIExtensionContentSession, Want }} from '@kit.AbilityKit';"),
                body,
            )
        }
        Extension::Agent => {
            let profile = agent_profile(module);
            entry["metadata"] = json!([{
                "name": "ohos.extension.agent",
                "resource": format!("$profile:{profile}")
            }]);
            plan.json(
                module.join(format!("src/main/resources/base/profile/{profile}.json")),
                json!({
                    "$comment": "Agent-to-Agent communication protocol",
                    "agentCards": [{
                        "agentId": name,
                        "name": name,
                        "description": "Provides an intelligent assistant.",
                        "version": "1.0.0",
                        "defaultInputModes": ["text/plain"],
                        "defaultOutputModes": ["text/plain"],
                        "skills": [{
                            "id": format!("{}_skill", name.to_ascii_lowercase()),
                            "name": name,
                            "description": "Answer user requests.",
                            "tags": ["agent"],
                            "examples": ["Hello"]
                        }],
                        "category": "15000005",
                        "iconUrl": "www.example.com"
                    }]
                }),
            )?;
            (
                "agent",
                "import { AgentExtensionAbility, Want, common } from '@kit.AbilityKit';"
                    .to_owned(),
                "onCreate(want: Want): void {\n  }\n\n  onConnect(want: Want, proxy: common.AgentHostProxy): void {\n  }\n\n  onData(proxy: common.AgentHostProxy, data: string): void {\n  }\n\n  onDisconnect(want: Want, proxy: common.AgentHostProxy): void {\n  }\n\n  onDestroy(): void {\n  }"
                    .to_owned(),
            )
        }
        Extension::AgentUi => (
            "agentUI",
            format!("import {{ {class}, UIExtensionContentSession, Want }} from '@kit.AbilityKit';"),
            format!(
                "onCreate(): void {{\n  }}\n\n  onForeground(): void {{\n  }}\n\n  onBackground(): void {{\n  }}\n\n  onDestroy(): void {{\n  }}\n\n  onSessionCreate(want: Want, session: UIExtensionContentSession): void {{\n    const storage: LocalStorage = new LocalStorage();\n    storage.setOrCreate('session', session);\n    try {{\n      session.loadContent('{route}', storage);\n    }} catch (error) {{\n      console.error(JSON.stringify(error));\n    }}\n  }}\n\n  onSessionDestroy(session: UIExtensionContentSession): void {{\n  }}"
            ),
        ),
        Extension::Backup => {
            entry["metadata"] = json!([{
                "name":"ohos.extension.backup", "resource":"$profile:backup_config"
            }]);
            let profile = module.join("src/main/resources/base/profile/backup_config.json");
            plan.edit(profile, Some(json!({"allowToBackupRestore": true})), |doc| {
                if doc.get("allowToBackupRestore").is_none_or(|v| !v.is_boolean()) {
                    return Err(invalid("Invalid backup policy"));
                }
                Ok(())
            })?;
            (
                "backup",
                "import { BackupExtensionAbility, BundleVersion } from '@kit.CoreFileKit';".into(),
                "onBackup(): void {\n  }\n\n  onRestore(version: BundleVersion): void {\n  }".into(),
            )
        }
        Extension::WorkScheduler => (
            "workScheduler",
            "import { WorkSchedulerExtensionAbility, workScheduler } from '@kit.BackgroundTasksKit';".into(),
            "onWorkStart(work: workScheduler.WorkInfo): void {\n  }\n\n  onWorkStop(work: workScheduler.WorkInfo): void {\n  }".into(),
        ),
        Extension::Driver => (
            "driver",
            "import { DriverExtensionAbility } from '@kit.DriverDevelopmentKit';\nimport { Want } from '@kit.AbilityKit';".into(),
            "onInit(want: Want): void {\n  }\n\n  onRelease(): void {\n  }".into(),
        ),
        Extension::Service => (
            "service",
            "import ServiceExtensionAbility from '@ohos.app.ability.ServiceExtensionAbility';\nimport { Want } from '@kit.AbilityKit';".into(),
            "onCreate(want: Want): void {\n  }\n\n  onDestroy(): void {\n  }".into(),
        ),
        Extension::DataShare => {
            entry["uri"] = json!(format!("datashare://{name}"));
            (
                "dataShare",
                "import DataShareExtensionAbility from '@ohos.application.DataShareExtensionAbility';".into(),
                "onDestroy(): void {\n  }".into(),
            )
        }
        Extension::RemoteNotification => (
            "remoteNotification",
            "import { RemoteNotificationExtensionAbility } from '@kit.PushKit';".into(),
            "onDestroy(): void {\n  }".into(),
        ),
    };
    entry["type"] = json!(tag);
    Ok(format!(
        "{imports}\n\nexport default class {name} extends {class} {{\n  {methods}\n}}\n"
    ))
}

fn module_kind_har(module: &Path) -> bool {
    let manifest = module.join("src/main/module.json5");
    let Ok(text) = std::fs::read_to_string(&manifest) else {
        return false;
    };
    let Ok(doc) = json5::from_str::<Value>(&text) else {
        return false;
    };
    doc["module"]["type"] == "har"
}

fn agent_profile(module: &Path) -> String {
    let base = module.join("src/main/resources/base/profile");
    if !base.join("agent_config.json").exists() {
        return "agent_config".into();
    }
    (1..=64)
        .map(|index| format!("agent_config{index}"))
        .find(|name| !base.join(format!("{name}.json")).exists())
        .unwrap_or_else(|| "agent_config".into())
}

pub(crate) fn add_worker(root: &Path, config: &NewWorkerConfig) -> CoreResult<ScaffoldResult> {
    let name = &config.name;
    if name.len() > 31
        || !name.starts_with(|c: char| c.is_ascii_alphabetic())
        || !name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
    {
        return Err(invalid("Invalid Worker name"));
    }
    let (mut plan, module) = context(root, &config.module, false)?;
    let relative = format!("src/main/ets/workers/{name}.ets");
    let file = module.join(&relative);
    plan.create(
        file.clone(),
        r#"import { MessageEvents, ThreadWorkerGlobalScope, worker } from '@kit.ArkTS';

const port: ThreadWorkerGlobalScope = worker.workerPort;

port.onmessage = (event: MessageEvents): void => {
  port.postMessage(event.data);
};
"#,
    )?;
    plan.edit(
        module.join("build-profile.json5"),
        Some(json!({"apiType":"stageMode"})),
        |doc| {
            let options = object(object(doc, "buildOption")?, "sourceOption")?;
            let workers = list(options, "workers")?;
            if workers.iter().any(|w| {
                w.as_str().is_none_or(|s| {
                    s.replace('\\', "/")
                        .trim_start_matches("./")
                        .eq_ignore_ascii_case(&relative)
                })
            }) {
                return Err(invalid("Invalid or duplicate worker registration"));
            }
            workers.push(json!(format!("./{relative}")));
            Ok(())
        },
    )?;
    plan.commit(file)
}

pub(super) fn profile_path(module: &Path, resource: &Value) -> CoreResult<PathBuf> {
    let key = resource
        .as_str()
        .and_then(|s| s.strip_prefix("$profile:"))
        .filter(|s| !s.is_empty() && s.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_'))
        .ok_or_else(|| invalid("Invalid profile resource"))?;
    Ok(module.join(format!("src/main/resources/base/profile/{key}.json")))
}

pub(crate) fn add_startup_task(
    root: &Path,
    config: &NewStartupTaskConfig,
) -> CoreResult<ScaffoldResult> {
    let name = &config.name;
    identifier(name)?;
    let src = format!("./ets/startup/{name}.ets");
    if src.len() > 127
        || name.len() < 2
        || matches!(
            name.as_str(),
            "StartupTask"
                | "StartupConfigEntry"
                | "AppStartupConfig"
                | "common"
                | "Promise"
                | "Object"
        )
    {
        return Err(invalid("Invalid startup task name"));
    }
    let (mut plan, module) = context(root, &config.module, true)?;
    let main = module.join("src/main");
    let file = main.join(&src);
    plan.create(
        file.clone(),
        format!(
            r#"import {{ common, StartupTask }} from '@kit.AbilityKit';

@Sendable
export default class {name} extends StartupTask {{
  async init(context: common.AbilityStageContext): Promise<Object | void> {{
  }}
}}
"#
        ),
    )?;
    let mut profile = Value::Null;
    plan.edit(main.join("module.json5"), None, |doc| {
        profile = manifest(doc)?
            .entry("appStartup")
            .or_insert_with(|| json!("$profile:startup_config"))
            .clone();
        Ok(())
    })?;
    let mut create_config = false;
    let config_entry = "./ets/startup/AppStartupConfig.ets";
    let thread = if config.run_on_task_pool {
        "taskPool"
    } else {
        "mainThread"
    };
    plan.edit(profile_path(&module, &profile)?, Some(json!({})), |doc| {
        if doc.get("configEntry").is_none() {
            doc["configEntry"] = json!(config_entry);
            create_config = true;
        }
        list(doc, "startupTasks")?.push(json!({
            "name":name,
            "srcEntry":src,
            "dependencies":config.dependencies,
            "runOnThread":thread,
            "waitOnMainThread":config.wait_on_main_thread,
            "excludeFromAutoStart":config.exclude_from_auto_start
        }));
        crate::manifest::validate(open_deveco_core::ManifestKind::Startup, doc)
    })?;
    if create_config {
        plan.create(
            main.join(config_entry),
            r#"import { StartupConfig, StartupConfigEntry } from '@kit.AbilityKit';

export default class AppStartupConfig extends StartupConfigEntry {
  onConfig(): StartupConfig {
    return {};
  }
}
"#,
        )?;
    }
    plan.commit(file)
}

pub(crate) fn add_insight_intent(
    root: &Path,
    config: &NewInsightIntentConfig,
) -> CoreResult<ScaffoldResult> {
    let name = &config.name;
    let mut version = config.version.split('.');
    if !name.starts_with(|c: char| c.is_ascii_uppercase())
        || name.len() < 2
        || !name.bytes().all(|b| b.is_ascii_alphanumeric())
        || config.domain.trim().is_empty()
        || !config
            .input_params
            .iter()
            .chain(&config.output_params)
            .all(Value::is_object)
        || !(0..3).all(|_| {
            version
                .next()
                .is_some_and(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()))
        })
        || version.next().is_some()
    {
        return Err(invalid(
            "Invalid InsightIntent name, domain, version or parameters",
        ));
    }
    let (mut plan, module) = context(root, &config.module, true)?;
    let main = module.join("src/main");
    let src = format!("./ets/insightintent/{name}/IntentExecutorImpl.ets");
    if src.len() > 127 {
        return Err(invalid("InsightIntent source path is too long"));
    }
    let file = main.join(&src);
    let mut profile = Value::Null;
    let mut item = json!({"intentName":name,"intentVersion":config.version,"domain":config.domain,"srcEntry":src,"inputParams":config.input_params,"outputParams":config.output_params});
    let (group, template, method) = match config.mode {
        InsightIntentMode::Foreground | InsightIntentMode::Background => {
            let foreground = config.mode == InsightIntentMode::Foreground;
            item["uiAbility"] = json!({"ability":config.ability,"executeMode":[if foreground{"foreground"}else{"background"}]});
            (
                "abilities",
                None,
                if foreground {
                    "onExecuteInUIAbilityForegroundMode"
                } else {
                    "onExecuteInUIAbilityBackgroundMode"
                },
            )
        }
        InsightIntentMode::UiExtension => {
            item["uiExtension"] = json!({"ability":config.ability});
            (
                "extensionAbilities",
                Some("sys/commonUI"),
                "onExecuteInUIExtensionAbility",
            )
        }
        InsightIntentMode::ServiceExtension => {
            item["serviceExtension"] = json!({"ability":config.ability});
            (
                "extensionAbilities",
                Some("service"),
                "onExecuteInServiceExtensionAbility",
            )
        }
    };
    plan.edit(main.join("module.json5"), None, |doc| {
        let fields = manifest(doc)?;
        if !fields
            .get(group)
            .and_then(Value::as_array)
            .is_some_and(|items| {
                items.iter().any(|a| {
                    a["name"] == config.ability
                        && template.is_none_or(|kind| {
                            a["type"] == kind
                                || (kind == "sys/commonUI" && a["type"] == "insightIntentUI")
                        })
                })
            })
        {
            return Err(invalid("Select an ability matching the InsightIntent mode"));
        }
        let metadata = list(&mut doc["module"], "metadata")?;
        let key = "ohos.insightIntent";
        if let Some(entry) = metadata.iter().find(|m| m["name"] == key) {
            profile = entry["resource"].clone();
        } else {
            profile = json!("$profile:insight_intent");
            metadata.push(json!({"name":key,"resource":profile}));
        }
        Ok(())
    })?;
    plan.edit(profile_path(&module, &profile)?, Some(json!({})), |doc| {
        let intents = list(doc, "insightIntents")?;
        if intents.iter().any(|v| {
            v["intentName"] == *name || v["srcEntry"] == src || !v["intentName"].is_string()
        }) {
            return Err(invalid("Invalid or duplicate InsightIntent"));
        }
        intents.push(item);
        Ok(())
    })?;
    let (loader_import, loader) = match config.mode {
        InsightIntentMode::Foreground => (
            "import { window } from '@kit.ArkUI';\n",
            ", pageLoader: window.WindowStage",
        ),
        InsightIntentMode::UiExtension => (
            "import { UIExtensionContentSession } from '@kit.AbilityKit';\n",
            ", pageLoader: UIExtensionContentSession",
        ),
        _ => ("", ""),
    };
    plan.create(
        file.clone(),
        format!(
            r#"{loader_import}import {{ insightIntent, InsightIntentExecutor }} from '@kit.AbilityKit';

export default class IntentExecutorImpl extends InsightIntentExecutor {{
  {method}(name: string, params: Record<string, Object>{loader}): insightIntent.ExecuteResult {{
    return {{ code: 0 }};
  }}
}}
"#
        ),
    )?;
    plan.commit(file)
}
