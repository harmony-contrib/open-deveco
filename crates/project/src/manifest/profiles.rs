//! Shared checks for generated and user-edited Stage profiles.
use super::{BTreeSet, CoreResult, Kind, Value, invalid, strings};
use std::collections::BTreeMap;

fn required<'a>(obj: &'a Value, key: &str) -> CoreResult<&'a str> {
    obj.get(key)
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| invalid(format!("Missing {key}")))
}
fn array<'a>(obj: &'a Value, key: &str) -> CoreResult<&'a [Value]> {
    obj[key]
        .as_array()
        .map(Vec::as_slice)
        .ok_or_else(|| invalid(format!("Missing {key} array")))
}
fn source(path: &str) -> CoreResult<()> {
    if path.contains(['\\', ':'])
        || path.chars().any(char::is_control)
        || path
            .trim_start_matches("./")
            .split('/')
            .any(|part| matches!(part, "" | "." | ".."))
    {
        return Err(invalid(format!("Expected a project-relative path: {path}")));
    }
    Ok(())
}
fn flags(obj: &Value, keys: &[&str]) -> CoreResult<()> {
    for key in keys {
        if obj.get(*key).is_some_and(|v| !v.is_boolean()) {
            return Err(invalid(format!("Expected a boolean: {key}")));
        }
    }
    Ok(())
}
fn startup(data: &Value) -> CoreResult<()> {
    source(required(data, "configEntry")?)?;
    let mut tasks = BTreeMap::new();
    let mut dependents = BTreeMap::<&str, Vec<&str>>::new();
    let mut files = BTreeSet::new();
    for row in array(data, "startupTasks")? {
        let name = required(row, "name")?;
        let src = required(row, "srcEntry")?;
        source(src)?;
        let deps = strings(row, "/dependencies")?;
        if tasks.insert(name, deps.len()).is_some() || !files.insert(src) {
            return Err(invalid(format!("Duplicate startup task: {name}")));
        }
        if row
            .get("runOnThread")
            .is_some_and(|v| !matches!(v.as_str(), Some("mainThread" | "taskPool")))
        {
            return Err(invalid(format!("Invalid runOnThread in {name}")));
        }
        flags(row, &["waitOnMainThread", "excludeFromAutoStart"])?;
        for dependency in deps {
            dependents.entry(dependency).or_default().push(name);
        }
    }
    if let Some(dep) = dependents.keys().find(|d| !tasks.contains_key(**d)) {
        return Err(invalid(format!("Unknown startup dependency: {dep}")));
    }
    // Use a work list rather than recursively walking an untrusted task graph.
    let mut ready: Vec<_> = tasks
        .iter()
        .filter_map(|(&name, &count)| (count == 0).then_some(name))
        .collect();
    while let Some(task) = ready.pop() {
        for &dependent in dependents.get(task).into_iter().flatten() {
            let count = tasks.get_mut(dependent).expect("registered task");
            *count -= 1;
            if *count == 0 {
                ready.push(dependent);
            }
        }
    }
    if let Some((task, _)) = tasks.iter().find(|(_, count)| **count != 0) {
        return Err(invalid(format!("Cyclic startup dependency: {task}")));
    }
    Ok(())
}
fn intents(data: &Value) -> CoreResult<()> {
    let mut names = BTreeSet::new();
    for row in array(data, "insightIntents")? {
        let name = required(row, "intentName")?;
        if !names.insert(name) {
            return Err(invalid(format!("Duplicate intent: {name}")));
        }
        source(required(row, "srcEntry")?)?;
        required(row, "domain")?;
        let version = required(row, "intentVersion")?;
        if version.split('.').count() != 3
            || !open_deveco_core::ProjectSdkVersion::valid_version(version)
        {
            return Err(invalid(format!("Invalid intentVersion: {version}")));
        }
        for key in ["inputParams", "outputParams"] {
            if row.get(key).is_some() && array(row, key)?.iter().any(|v| !v.is_object()) {
                return Err(invalid(format!("Invalid {key} schema: {name}")));
            }
        }
        let mut bound = false;
        for key in ["uiAbility", "uiExtension", "serviceExtension", "form"] {
            if let Some(binding) = row.get(key) {
                if key != "form" {
                    required(binding, "ability")?;
                }
                if key == "uiAbility"
                    && strings(binding, "/executeMode")?
                        .iter()
                        .any(|mode| !matches!(*mode, "foreground" | "background"))
                {
                    return Err(invalid("Invalid uiAbility.executeMode"));
                }
                bound = true;
            }
        }
        if !bound {
            return Err(invalid(format!("Missing ability: {name}")));
        }
    }
    Ok(())
}
fn build(data: &Value) -> CoreResult<()> {
    for path in [
        "/buildOption",
        "/buildOption/arkOptions",
        "/buildOption/externalNativeOptions",
        "/buildOption/sourceOption",
        "/buildOption/arkOptions/obfuscation",
        "/buildOption/arkOptions/obfuscation/ruleOptions",
    ] {
        if data.pointer(path).is_some_and(|v| !v.is_object()) {
            return Err(invalid(format!("Expected object: {path}")));
        }
    }
    for key in [
        "/buildOption/sourceOption/workers",
        "/buildOption/arkOptions/obfuscation/ruleOptions/files",
        "/buildOption/arkOptions/obfuscation/consumerFiles",
    ] {
        for path in strings(data, key)? {
            source(path)?;
        }
    }
    if let Some(path) = data.pointer("/buildOption/externalNativeOptions/path") {
        source(path.as_str().ok_or_else(|| invalid("Invalid CMake path"))?)?;
    }
    flags(
        &data["buildOption"]["arkOptions"]["obfuscation"]["ruleOptions"],
        &["enable"],
    )?;
    Ok(())
}
pub(super) fn validate(kind: Kind, data: &Value) -> CoreResult<()> {
    match kind {
        Kind::Startup => startup(data)?,
        Kind::InsightIntent => intents(data)?,
        Kind::MainPages => {
            array(data, "src")?;
            for page in strings(data, "/src")? {
                source(page)?;
            }
        }
        Kind::Router => {
            for route in array(data, "routerMap")? {
                source(required(route, "pageSourceFile")?)?;
            }
        }
        Kind::BuildOption => build(data)?,
        Kind::Hvigor => {
            let model = required(data, "modelVersion")?;
            if !open_deveco_core::ProjectSdkVersion::valid_version(model)
                || model.split('.').count() != 3
            {
                return Err(invalid("Invalid modelVersion"));
            }
            if let Some(deps) = data.get("dependencies") {
                for (key, value) in deps
                    .as_object()
                    .ok_or_else(|| invalid("Expected dependencies object"))?
                {
                    if key.trim().is_empty() || value.as_str().is_none_or(|s| s.trim().is_empty()) {
                        return Err(invalid("Invalid Hvigor dependency"));
                    }
                }
            }
            if let Some(exec) = data.get("execution") {
                if !exec.is_object() {
                    return Err(invalid("Expected execution object"));
                }
                flags(exec, &["daemon", "incremental", "parallel", "typeCheck"])?;
            }
        }
        _ => (),
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::manifest::{patch, read};
    use serde_json::json;
    #[test]
    fn build_and_hvigor_preserve_unknown_fields_and_comments() {
        for (kind, path, source, edit) in [
            (
                Kind::Hvigor,
                "hvigor-config.json5",
                "{modelVersion:'5.0.0',//keep\nextra:1}",
                json!({"modelVersion":"6.0.0","extra":1,"execution":{"incremental":true},"dependencies":{"@demo/plugin":"1.0.1"}}),
            ),
            (
                Kind::BuildOption,
                "entry/build-profile.json5",
                "{apiType:'stageMode',//keep\nextra:1}",
                json!({"apiType":"stageMode","extra":1,"buildOption":{"sourceOption":{"workers":["./src/main/ets/workers/Job.ets"]},"arkOptions":{"obfuscation":{"ruleOptions":{"enable":true}}}}}),
            ),
        ] {
            assert_eq!(Kind::for_path(std::path::Path::new(path)), Some(kind));
            let edited = patch(kind, source, &edit).unwrap();
            assert!(edited.contains("//keep"));
            assert_eq!(read(kind, &edited).unwrap(), edit);
        }
        assert!(read(Kind::BuildOption, "{app:{},modules:[]}").is_err());
        assert!(
            patch(
                Kind::Hvigor,
                "{modelVersion:'5.0.0'}",
                &json!({"modelVersion":"abc"})
            )
            .is_err()
        );
        assert!(
            patch(
                Kind::BuildOption,
                "{}",
                &json!({"buildOption":{"sourceOption":{"workers":["../escape"]}}})
            )
            .is_err()
        );
    }
    #[test]
    fn strict_pages_intents_and_startup_graphs_reject_broken_edits() {
        let initial = r#"{"src":[]}"#;
        let pages = json!({"src":["pages/Index","pages/Shop"]});
        assert!(patch(Kind::MainPages, initial, &pages).is_ok());
        for invalid in [json!(["a", "a"]), json!(["../escape"]), json!([false])] {
            assert!(patch(Kind::MainPages, initial, &json!({"src":invalid})).is_err());
        }
        let mut startup = json!({"configEntry":"./ets/Stage.ets","startupTasks":[
            {"name":"A","srcEntry":"./ets/A.ets","dependencies":["B"]},
            {"name":"B","srcEntry":"./ets/B.ets","dependencies":["A"]}]});
        assert!(validate(Kind::Startup, &startup).is_err());
        startup["startupTasks"][0]["dependencies"] = json!([]);
        assert!(validate(Kind::Startup, &startup).is_ok());
        let mut intent = json!({"insightIntents":[{"intentName":"Show","intentVersion":"1.0.0","srcEntry":"./ets/Show.ets","domain":"app","uiAbility":{"ability":"Main","executeMode":["foreground"]}}]});
        let source = patch(Kind::InsightIntent, r#"{"insightIntents":[]}"#, &intent).unwrap();
        intent["insightIntents"][0]["uiAbility"]["executeMode"] = json!(["invalid"]);
        assert!(patch(Kind::InsightIntent, &source, &intent).is_err());
    }
}
