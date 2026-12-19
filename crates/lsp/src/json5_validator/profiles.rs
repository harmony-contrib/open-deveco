use super::{schema::SchemaKind, sdk};
use serde_json::Value;
use std::path::Path;

pub(super) fn field(name: &str) -> Option<SchemaKind> {
    use SchemaKind::*;
    let key = name
        .rsplit('.')
        .next()?
        .replace('_', "")
        .to_ascii_lowercase();
    Some(match key.as_str() {
        "pages" | "mainpages" => MainPages,
        "forms" | "form" | "formconfig" => FormConfig,
        "routermap" => RouterMap,
        "appstartup" => Profile("modulecheck/appStartup"),
        "startwindow" => Profile("modulecheck/startWindow"),
        "shortcuts" => Profile("modulecheck/shortcuts"),
        "sharefiles" => Profile("modulecheck/shareFiles"),
        "filecontextmenu" | "menu" => Profile("modulecheck/menu"),
        "insightintent" | "insightintents" => Profile("modulecheck/insightIntent"),
        "agentcard" | "agentcards" => Profile("modulecheck/agentCard"),
        "arkdataschema" | "dbschema" => Profile("modulecheck/arkDataSchema"),
        "commonevents" | "staticsubscriber" => Profile("modulecheck/commonEvents"),
        "configuration" => Profile("modulecheck/configuration"),
        "crossappsharedconfig" => Profile("modulecheck/crossAppSharedConfig"),
        "customutds" | "utds" => Profile("modulecheck/customUtds"),
        "distrofilter" | "distributionfilter" => Profile("modulecheck/distroFilter"),
        "themeconfig" | "systemtheme" => Profile("modulecheck/themeConfig"),
        "backupconfig" | "backup" => Profile("modulecheck/backup_config"),
        "easygo" => Profile("modulecheck/easy_go"),
        "pac" | "pacconfig" => Profile("paccheck/pacSchema"),
        _ => return None,
    })
}

pub(super) fn by_name(name: &str) -> Option<SchemaKind> {
    field(
        name.strip_suffix(".json")
            .or_else(|| name.strip_suffix(".json5"))?,
    )
}

fn find(value: &Value, target: &str) -> Option<SchemaKind> {
    match value {
        Value::Array(items) => items.iter().find_map(|v| find(v, target)),
        Value::Object(map) => map.iter().find_map(|(key, v)| {
            if v.as_str() == Some(target) {
                if key == "resource" {
                    field(map.get("name")?.as_str()?)
                } else {
                    field(key)
                }
            } else {
                find(v, target)
            }
        }),
        _ => None,
    }
}

pub(super) fn binding(path: &Path) -> Option<SchemaKind> {
    let target = format!("$profile:{}", path.file_stem()?.to_str()?);
    let base = path
        .ancestors()
        .find(|p| p.ends_with("resources"))?
        .parent()?;
    let app = sdk::project(path).map(|root| root.join("AppScope/app.json5"));
    [Some(base.join("module.json5")), app]
        .into_iter()
        .flatten()
        .find_map(|manifest| find(&sdk::json(&manifest)?, &target))
}
