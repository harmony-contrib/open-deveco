//! Lossless Stage config editing. The caller owns the source buffer and its undo stack.
mod profiles;
use open_deveco_core::{CoreError, CoreResult, ManifestCatalog, ManifestKind as Kind};
use serde_json::Value;
use std::{collections::BTreeSet, path::Path};

fn invalid(msg: impl Into<String>) -> CoreError {
    CoreError::InvalidInput(msg.into())
}

pub(crate) fn read(kind: Kind, source: &str) -> CoreResult<Value> {
    let text = source.strip_prefix('\u{feff}').unwrap_or(source);
    let value: Value = match kind {
        Kind::App | Kind::Module | Kind::BuildOption | Kind::Hvigor => {
            json5::from_str(text).map_err(|e| invalid(e.to_string()))?
        }
        _ => serde_json::from_str(text).map_err(|e| invalid(e.to_string()))?,
    };
    let valid = match kind {
        Kind::Module => value["module"].is_object(),
        Kind::App => value["app"].is_object(),
        Kind::Form => value["forms"].is_array(),
        Kind::Router => value["routerMap"].is_array(),
        Kind::MainPages => value["src"].is_array(),
        Kind::Startup => value["startupTasks"].is_array(),
        Kind::InsightIntent => value["insightIntents"].is_array(),
        Kind::Hvigor => value.is_object(),
        Kind::BuildOption => {
            value.is_object() && value.get("app").is_none() && value.get("modules").is_none()
        }
        Kind::SysCap => value["devices"].is_object(),
    };
    if !valid {
        return Err(invalid(format!("Expected {kind:?} configuration")));
    }
    Ok(value)
}

fn strings<'a>(data: &'a Value, key: &str) -> CoreResult<BTreeSet<&'a str>> {
    let mut result = BTreeSet::new();
    if let Some(list) = data.pointer(key) {
        for item in list
            .as_array()
            .ok_or_else(|| invalid(format!("Expected list at {key}")))?
        {
            let text = item
                .as_str()
                .filter(|s| !s.trim().is_empty())
                .ok_or_else(|| invalid(format!("Invalid value at {key}")))?;
            if !result.insert(text) {
                return Err(invalid(format!("Duplicate {key}: {text}")));
            }
        }
    }
    Ok(result)
}

pub(crate) fn validate(kind: Kind, data: &Value) -> CoreResult<()> {
    profiles::validate(kind, data)?;
    if kind == Kind::App
        && let Some(code) = data.pointer("/app/versionCode")
        && !matches!(code.as_u64(), Some(1..=2147483647))
    {
        return Err(invalid("Expected a positive integer app.versionCode"));
    }
    if kind == Kind::Module {
        strings(data, "/module/deviceTypes")?;
    }
    let paths: &[&str] = match kind {
        Kind::Module => &[
            "/module/requestPermissions",
            "/module/abilities",
            "/module/extensionAbilities",
        ],
        Kind::Form => &["/forms"],
        Kind::Router => &["/routerMap"],
        _ => &[],
    };
    for &path in paths {
        let Some(entries) = data.pointer(path) else {
            continue;
        };
        let mut names = BTreeSet::new();
        for row in entries
            .as_array()
            .ok_or_else(|| invalid(format!("Expected list at {path}")))?
        {
            let name = row["name"]
                .as_str()
                .filter(|s| !s.trim().is_empty())
                .ok_or_else(|| invalid(format!("Missing name in {path}")))?;
            if !names.insert(name) {
                return Err(invalid(format!("Duplicate {path}: {name}")));
            }
            match kind {
                Kind::Router => {
                    for key in ["buildFunction", "pageSourceFile"] {
                        if row[key].as_str().is_none_or(|s| s.trim().is_empty()) {
                            return Err(invalid(format!("Missing {key} in {name}")));
                        }
                    }
                }
                Kind::Form => {
                    if !strings(row, "/supportDimensions")?
                        .contains(row["defaultDimension"].as_str().unwrap_or(""))
                    {
                        return Err(invalid(format!("Unsupported defaultDimension in {name}")));
                    }
                    if row["uiSyntax"] == "hml" && row["isDynamic"] == false {
                        return Err(invalid("HML requires a dynamic widget"));
                    }
                }
                Kind::Module => {
                    strings(row, "/usedScene/abilities")?;
                    if let Some(when) = row.pointer("/usedScene/when")
                        && !matches!(when.as_str(), Some("always" | "inuse"))
                    {
                        return Err(invalid("Invalid usedScene.when"));
                    }
                    if let Some(skills) = row.get("skills") {
                        for skill in skills
                            .as_array()
                            .ok_or_else(|| invalid("Expected skills array"))?
                        {
                            strings(skill, "/actions")?;
                            strings(skill, "/entities")?;
                            if let Some(uris) = skill.get("uris")
                                && !uris.is_array()
                            {
                                return Err(invalid("Expected uris array"));
                            }
                        }
                    }
                }
                _ => {}
            }
        }
    }
    if kind == Kind::SysCap {
        strings(data, "/devices/general")?;
        let added = strings(data, "/production/addedSysCaps")?;
        let removed = strings(data, "/production/removedSysCaps")?;
        let development = strings(data, "/development/addedSysCaps")?;
        if !added.is_disjoint(&removed) {
            return Err(invalid(
                "Cannot add and remove the same production capability",
            ));
        }
        for cap in added.iter().chain(&removed).chain(&development) {
            if !cap.strip_prefix("SystemCapability.").is_some_and(|tail| {
                tail.split('.').all(|p| {
                    !p.is_empty() && p.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
                })
            }) {
                return Err(invalid(format!("Invalid system capability: {cap}")));
            }
        }
    }
    Ok(())
}

pub(crate) fn patch(kind: Kind, source: &str, edited: &Value) -> CoreResult<String> {
    let before = read(kind, source)?;
    if &before == edited {
        return Ok(source.into());
    }
    validate(kind, edited)?;
    let after = open_deveco_json5_edit::patch(source, &before, edited).map_err(invalid)?;
    if read(kind, &after)? != *edited {
        return Err(invalid("Manifest round trip failed"));
    }
    Ok(after)
}

fn metadata(file: &Path) -> CoreResult<Option<Value>> {
    if !file.try_exists().map_err(|e| invalid(e.to_string()))? {
        return Ok(None);
    }
    let text = crate::scanner::read_project_file(file)?;
    serde_json::from_str(&text)
        .map(Some)
        .map_err(|e| invalid(format!("{}: {e}", file.display())))
}

pub(crate) fn catalog(file: &Path, sdk: &Path) -> CoreResult<ManifestCatalog> {
    let mut out = ManifestCatalog::default();
    let kind = Kind::for_path(file);
    if !matches!(kind, Some(Kind::Module | Kind::SysCap)) {
        return Ok(out);
    }
    if kind == Some(Kind::Module)
        && let Some(main) = file.parent()
        && let Some(strings) = metadata(&main.join("resources/base/element/string.json"))?
    {
        out.reasons = strings["string"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|r| r["name"].as_str().map(|name| format!("$string:{name}")))
            .collect();
    }
    if sdk.as_os_str().is_empty() {
        return Ok(out);
    }
    for root in crate::toolchain::sdk_version_roots(sdk).into_iter().chain([
        sdk.to_owned(),
        sdk.join("default/openharmony"),
        sdk.join("openharmony"),
    ]) {
        if kind == Some(Kind::Module) {
            if let Some(data) = metadata(&root.join("toolchains/lib/PermissionDefinitions.json"))? {
                for p in data["definePermissions"].as_array().into_iter().flatten() {
                    if let (Some(name), Some(mode)) = (p["name"].as_str(), p["grantMode"].as_str())
                        && p["availableType"] != "SYSTEM"
                    {
                        out.permissions.insert(name.to_string(), mode.to_string());
                    }
                }
                if !out.permissions.is_empty() {
                    break;
                }
            }
        } else {
            let dir = root.join("ets/api/device-define");
            if !dir.is_dir() {
                continue;
            }
            if let Some(schema) = metadata(&root.join("toolchains/syscapcheck/sysCapSchema.json"))?
            {
                out.devices = schema
                    .pointer("/properties/devices/properties/general/items/enum")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(|s| s.as_str().map(String::from))
                    .collect();
            }
            for entry in std::fs::read_dir(dir).map_err(|e| invalid(e.to_string()))? {
                let path = entry.map_err(|e| invalid(e.to_string()))?.path();
                if path.extension().is_none_or(|e| e != "json") {
                    continue;
                }
                let Some(name) = path.file_stem().and_then(|s| s.to_str()) else {
                    continue;
                };
                if let Some(data) = metadata(&path)? {
                    for cap in data["SysCaps"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(Value::as_str)
                    {
                        out.capabilities
                            .entry(cap.to_owned())
                            .or_default()
                            .push(name.to_string());
                    }
                }
            }
            for devices in out.capabilities.values_mut() {
                devices.sort();
                devices.dedup();
            }
            if !out.capabilities.is_empty() {
                break;
            }
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn forms_keep_comments_and_unknown_fields_in_the_unsaved_source() {
        let source = "\u{feff}{module:{// keep me\r\nname:'entry',abilities:[{name:'Demo',skills:[{actions:['a']},{actions:['b']}]}],custom:0x1a,}}";
        let mut doc = read(Kind::Module, source).unwrap();
        doc["module"]["abilities"][0]["skills"][1]["uris"] =
            json!([{"scheme":"https","host":"example.org"}]);
        doc["module"]["requestPermissions"] = json!([{"name":"ohos.permission.CAMERA","reason":"$string:why","usedScene":{"when":"inuse","abilities":["Demo"]}}]);
        let output = patch(Kind::Module, source, &doc).unwrap();
        assert!(output.contains("// keep me\r\nname:'entry'") && output.contains("custom:0x1a"));
        assert_eq!(read(Kind::Module, &output).unwrap(), doc);
        assert!(output.starts_with('\u{feff}'));
        assert!(read(Kind::Module, "{module:").is_err());
    }
    #[test]
    fn check_routes_dimensions_and_device_capability_conflicts() {
        let router = json!({"routerMap":[{"name":"details","pageSourceFile":"src/main/ets/Details.ets","buildFunction":"buildDetails"}]});
        let source = patch(Kind::Router, r#"{"routerMap":[]}"#, &router).unwrap();
        assert_eq!(read(Kind::Router, &source).unwrap(), router);
        let mut duplicate = router.clone();
        duplicate["routerMap"]
            .as_array_mut()
            .unwrap()
            .push(router["routerMap"][0].clone());
        assert!(patch(Kind::Router, &source, &duplicate).is_err());
        assert!(patch(Kind::Form,r#"{"forms":[]}"#,&json!({"forms":[{"name":"bad","supportDimensions":["1*2"],"defaultDimension":"2*2"}]})).is_err());
        let cap = "SystemCapability.ArkUI.ArkUI.Full";
        let mut data =
            json!({"devices":{"general":["default","tablet"]},"production":{"addedSysCaps":[cap]}});
        let src = patch(Kind::SysCap, r#"{"devices":{}}"#, &data).unwrap();
        data["production"]["removedSysCaps"] = json!([cap]);
        assert!(patch(Kind::SysCap, &src, &data).is_err());
        let app = "{app:{bundleName:'example', // retained\n versionCode:1}}";
        assert!(
            patch(
                Kind::App,
                app,
                &json!({"app":{"bundleName":"example","versionCode":2}})
            )
            .unwrap()
            .contains("// retained")
        );
    }
    #[test]
    fn grants_and_device_names_come_from_the_selected_sdk() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        for (path, data) in [
            (
                "default/openharmony/toolchains/lib/PermissionDefinitions.json",
                json!({"definePermissions":[{"name":"ohos.permission.CAMERA","grantMode":"user_grant"}]}),
            ),
            (
                "resources/base/element/string.json",
                json!({"string":[{"name":"why","value":"Reason"}]}),
            ),
            (
                "default/openharmony/ets/api/device-define/tablet.json",
                json!({"SysCaps":["SystemCapability.Test"]}),
            ),
        ] {
            let file = root.join(path);
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, data.to_string()).unwrap();
        }
        let permissions = catalog(&root.join("module.json5"), root).unwrap();
        assert_eq!(permissions.reasons, vec!["$string:why"]);
        assert_eq!(
            permissions.permissions["ohos.permission.CAMERA"],
            "user_grant"
        );
        assert_eq!(
            catalog(&root.join("syscap.json"), root)
                .unwrap()
                .capabilities["SystemCapability.Test"],
            vec!["tablet"]
        );
    }
}
