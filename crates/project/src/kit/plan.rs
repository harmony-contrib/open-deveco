use super::*;
use open_deveco_core::{FileEdit, TextEdit, TextPosition, TextRange};
use serde_json::{Value, json};

fn input(target: &KitTarget, file: &Path) -> CoreResult<String> {
    let root = target.project.root.canonicalize().map_err(invalid)?;
    if !file.starts_with(&target.project.root)
        || !file.canonicalize().map_err(invalid)?.starts_with(root)
        || !fs::symlink_metadata(file).map_err(invalid)?.is_file()
    {
        return Err(invalid(
            "Kit input must be a regular file within the project",
        ));
    }
    target
        .open
        .get(file)
        .cloned()
        .map(Ok)
        .unwrap_or_else(|| read(file))
}

fn patch(
    plan: &mut KitPlan,
    path: &Path,
    before: String,
    old: &Value,
    new: &Value,
) -> CoreResult<()> {
    if old == new {
        return Ok(());
    }
    let text = open_deveco_json5_edit::patch(&before, old, new).map_err(invalid)?;
    let end = TextPosition {
        line: before.bytes().filter(|b| *b == b'\n').count() as u32,
        column: before
            .rsplit('\n')
            .next()
            .unwrap_or("")
            .encode_utf16()
            .count() as u32,
    };
    plan.originals.insert(path.to_owned(), before);
    plan.edit.file_edits.push(FileEdit {
        file: path.to_owned(),
        edits: vec![TextEdit {
            range: TextRange {
                start: TextPosition::default(),
                end,
            },
            new_text: text,
        }],
    });
    Ok(())
}

fn permissions(
    target: &KitTarget,
    snippet: &KitSnippet,
    manifest: &Path,
    source: String,
    old: Value,
    plan: &mut KitPlan,
) -> CoreResult<()> {
    let mut updated = old.clone();
    let module = updated
        .get_mut("module")
        .and_then(Value::as_object_mut)
        .ok_or_else(|| invalid("Expected Stage module"))?;
    let ability = module
        .get("mainElement")
        .and_then(Value::as_str)
        .map(String::from);
    let array = module
        .entry("requestPermissions")
        .or_insert(json!([]))
        .as_array_mut()
        .ok_or_else(|| invalid("Invalid requestPermissions"))?;
    let missing = snippet
        .permissions
        .iter()
        .filter(|name| !array.iter().any(|p| p["name"] == **name))
        .collect::<Vec<_>>();
    if missing.is_empty() {
        return Ok(());
    }
    if target.reason.trim().is_empty() {
        return Err(invalid("A permission reason is required"));
    }
    let strings = manifest
        .parent()
        .unwrap()
        .join("resources/base/element/string.json");
    let raw = input(target, &strings)?;
    let resources: Value = json5::from_str(&raw).map_err(invalid)?;
    let mut next = resources.clone();
    let rows = next
        .get_mut("string")
        .and_then(Value::as_array_mut)
        .ok_or_else(|| invalid("Invalid string resources"))?;
    for permission in missing {
        let base = format!(
            "kit_{}_reason",
            permission
                .rsplit('.')
                .next()
                .unwrap_or_default()
                .to_ascii_lowercase()
        );
        let mut key = base.clone();
        let mut n = 1;
        while rows
            .iter()
            .any(|v| v["name"] == key && v["value"] != target.reason)
        {
            n += 1;
            key = format!("{base}_{n}");
        }
        if !rows.iter().any(|v| v["name"] == key) {
            rows.push(json!({"name":key,"value":target.reason}));
        }
        let mut declaration = json!({"name":permission,"reason":format!("$string:{key}")});
        if let Some(name) = &ability {
            declaration["usedScene"] = json!({"abilities":[name],"when":"inuse"});
        }
        array.push(declaration);
    }
    patch(plan, manifest, source, &old, &updated)?;
    patch(plan, &strings, raw, &resources, &next)
}

fn level(value: &str) -> Option<u32> {
    let part = value.rsplit('(').next()?.trim_end_matches(')');
    part.parse().ok()
}

fn is_widget(target: &KitTarget, main: &Path, module: &Value) -> CoreResult<bool> {
    let relative = target.file.strip_prefix(main).unwrap();
    if relative.components().any(|c| {
        matches!(
            c.as_os_str().to_str(),
            Some("widget" | "form" | "widgetform")
        )
    }) {
        return Ok(true);
    }
    // Form pages need not live in a directory named widget. Follow the
    // module's named profile, without treating a manifest value as a path.
    for item in module["extensionAbilities"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|a| a["type"] == "form")
        .flat_map(|a| a["metadata"].as_array().into_iter().flatten())
        .filter(|m| m["name"] == "ohos.extension.form")
    {
        let Some(profile) = item["resource"]
            .as_str()
            .and_then(|s| s.strip_prefix("$profile:"))
            .filter(|s| IDENT.is_match(s))
        else {
            continue;
        };
        let path = main
            .join("resources/base/profile")
            .join(format!("{profile}.json"));
        if !path.try_exists().map_err(invalid)? {
            continue;
        }
        let config: Value = json5::from_str(&input(target, &path)?).map_err(invalid)?;
        let page = relative.to_string_lossy().replace('\\', "/");
        if config["forms"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|f| f["src"].as_str())
            .any(|src| {
                src.trim_start_matches("./").trim_end_matches(".ets")
                    == page.trim_end_matches(".ets")
            })
        {
            return Ok(true);
        }
    }
    Ok(false)
}

pub(crate) fn plan(target: &KitTarget, snippet: &KitSnippet) -> CoreResult<KitPlan> {
    use KitApplicability::*;
    let mut plan = KitPlan::default();
    let product = target
        .project
        .products
        .iter()
        .find(|p| p.name == target.product)
        .or_else(|| target.project.products.first());
    if product
        .and_then(|p| p.runtime_os.as_deref())
        .is_some_and(|v| v.eq_ignore_ascii_case("OpenHarmony"))
    {
        plan.issues.push(OpenHarmony);
    }
    let api = product
        .and_then(|p| {
            p.compatible_sdk_version
                .as_deref()
                .or(p.compile_sdk_version.as_deref())
        })
        .and_then(level);
    if api
        .is_none_or(|level| level < snippet.since || snippet.max_api.is_some_and(|max| level > max))
    {
        plan.issues.push(Api(snippet.since, snippet.max_api));
    }
    let module = target
        .project
        .modules
        .iter()
        .filter(|m| target.file.starts_with(&m.root))
        .max_by_key(|m| m.root.components().count());
    let Some(module) = module else {
        plan.issues.push(ArkUi);
        return Ok(plan);
    };
    let main = module.root.join("src/main");
    let manifest = main.join("module.json5");
    if !manifest.try_exists().map_err(invalid)? {
        plan.issues.push(FaModel);
        return Ok(plan);
    }
    let raw = input(target, &manifest)?;
    let data: Value = json5::from_str(&raw).map_err(invalid)?;
    let info = &data["module"];
    if !info.is_object() {
        plan.issues.push(FaModel);
        return Ok(plan);
    }
    if !snippet.atomic {
        let app = target.project.root.join("AppScope/app.json5");
        let atomic = if app.try_exists().map_err(invalid)? {
            let data: Value = json5::from_str(&input(target, &app)?).map_err(invalid)?;
            data["app"]["bundleType"] == "atomicService"
        } else {
            false
        };
        if info["installationFree"] == true || atomic {
            plan.issues.push(Atomic);
        }
    }
    let devices = info
        .get("deviceTypes")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect::<Vec<_>>()
        })
        .unwrap_or_else(|| module.device_types.clone());
    if !snippet.devices.is_empty()
        && (devices.is_empty() || devices.iter().any(|name| !snippet.devices.contains(name)))
    {
        plan.issues.push(Device(snippet.devices.join(", ")));
    }
    if !target.file.starts_with(main.join("ets"))
        || target.file.extension().is_none_or(|s| s != "ets")
    {
        plan.issues.push(ArkUi);
        return Ok(plan);
    }
    let code = input(target, &target.file)?;
    if is_widget(target, &main, info)? {
        plan.issues.push(Widget);
    }
    if !snippet.syscap.is_empty() {
        let primary = main.join("syscap.json");
        let config = if primary.try_exists().map_err(invalid)? {
            primary
        } else {
            module.root.join("syscap.json")
        };
        if config.try_exists().map_err(invalid)? {
            let value: Value = json5::from_str(&input(target, &config)?).map_err(invalid)?;
            if value
                .pointer("/production/removedSysCaps")
                .and_then(Value::as_array)
                .is_some_and(|list| list.iter().any(|s| s == &snippet.syscap))
            {
                plan.issues.push(Capability(snippet.syscap.clone()));
            }
        }
    }
    if plan.issues.is_empty() {
        plan.originals.insert(target.file.clone(), code);
        plan.originals.insert(manifest.clone(), raw.clone());
        if !snippet.permissions.is_empty() {
            permissions(target, snippet, &manifest, raw, data, &mut plan)?;
        }
    }
    Ok(plan)
}
