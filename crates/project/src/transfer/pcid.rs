use super::*;
use crate::{syscap_tool, toolchain};
use open_deveco_core::ToolchainSettings;
use serde_json::json;
use std::fs;

fn decode(tool: &Path, bytes: &[u8], cancel: &AtomicBool) -> CoreResult<Vec<String>> {
    if !(128..=1_048_576).contains(&bytes.len()) {
        return Err(invalid("Invalid PCID length"));
    }
    let temp = tempfile::tempdir().map_err(io)?;
    let input = temp.path().join("pcid.sc");
    fs::write(&input, bytes).map_err(io)?;
    syscap_tool::execute(tool, "-P", "-d", &input, temp.path(), cancel)?;
    let doc: Value = serde_json::from_slice(&fs::read(temp.path().join("pcid.json")).map_err(io)?)
        .map_err(invalid)?;
    if !doc["api_version"].as_u64().is_some_and(|v| v > 0)
        || !doc["manufacturer_id"].is_u64()
        || !doc["system_type"].is_string()
    {
        return Err(invalid("Invalid PCID header"));
    }
    let mut caps = BTreeSet::new();
    for ty in ["os", "private"] {
        if doc["syscap"][ty].is_null() && ty == "private" {
            continue;
        }
        for name in doc["syscap"][ty]
            .as_array()
            .ok_or_else(|| invalid("Missing PCID capability list"))?
        {
            let cap = name
                .as_str()
                .ok_or_else(|| invalid("Invalid PCID capability"))?;
            if !cap.strip_prefix("SystemCapability.").is_some_and(|name| {
                name.split('.')
                    .all(|p| !p.is_empty() && p.bytes().all(|c| c.is_ascii_alphanumeric()))
            }) {
                return Err(invalid(format!("Invalid capability {cap}")));
            }
            caps.insert(cap.to_owned());
        }
    }
    if caps.is_empty() {
        return Err(invalid("PCID contains no system capabilities"));
    }
    Ok(caps.into_iter().collect())
}

fn update(doc: &mut Value, caps: &[(String, Vec<String>)]) -> CoreResult<()> {
    let devices = doc
        .as_object_mut()
        .ok_or_else(|| invalid("Invalid syscap.json"))?
        .entry("devices")
        .or_insert(json!({}));
    let rows = devices
        .as_object_mut()
        .ok_or_else(|| invalid("Invalid syscap.json devices"))?
        .entry("custom")
        .or_insert(json!([]))
        .as_array_mut()
        .ok_or_else(|| invalid("Invalid syscap.json custom devices"))?;
    let mut names = BTreeSet::new();
    for row in rows.iter() {
        let obj = row
            .as_object()
            .filter(|o| o.len() == 1)
            .ok_or_else(|| invalid("Expected one custom device"))?;
        let (name, value) = obj.iter().next().unwrap();
        if !names.insert(name)
            || !value
                .as_array()
                .is_some_and(|l| l.iter().all(Value::is_string))
        {
            return Err(invalid("Invalid custom device"));
        }
    }
    for (device, values) in caps {
        if let Some(existing) = rows.iter_mut().find(|r| r.get(device).is_some()) {
            existing[device] = json!(values);
        } else {
            rows.push(json!({(device):values}));
        }
    }
    Ok(())
}

pub(super) fn import(
    plan: &mut Plan,
    modules: &[String],
    sources: &[PathBuf],
    settings: &ToolchainSettings,
) -> CoreResult<()> {
    if sources.is_empty() || sources.len() > 64 {
        return Err(invalid("Select 1 to 64 PCID files"));
    }
    let sdk = settings
        .sdk_path
        .clone()
        .filter(|s| !s.is_empty())
        .or_else(|| toolchain::detect_toolchain_settings().sdk_path)
        .ok_or_else(|| invalid("Configure the SDK before importing a PCID"))?;
    let api = plan
        .project
        .products
        .first()
        .and_then(|p| p.compile_sdk_version.as_deref())
        .and_then(scanner::parse_sdk_api);
    let tool = syscap_tool::sdk_tool(Path::new(&sdk), api)
        .ok_or_else(|| invalid("syscap_tool is not installed"))?;
    for source in sources {
        check_cancel(plan.cancel)?;
        let name = source
            .file_stem()
            .and_then(|n| n.to_str())
            .filter(|n| !n.trim().is_empty())
            .ok_or_else(|| invalid("Missing PCID name"))?;
        let meta = source.symlink_metadata().map_err(io)?;
        if !meta.is_file()
            || meta.len() > 1 << 20
            || source
                .extension()
                .is_none_or(|e| !e.eq_ignore_ascii_case("sc"))
            || plan.review.capabilities.iter().any(|(id, _)| id == name)
        {
            return Err(invalid("Select unique .sc files"));
        }
        let bytes = fs::read(source).map_err(io)?;
        let caps = decode(&tool, &bytes, plan.cancel)?;
        plan.record(&bytes);
        plan.review.capabilities.push((name.into(), caps));
    }
    for module in modules {
        let m = plan
            .project
            .modules
            .iter()
            .find(|m| &m.name == module)
            .ok_or_else(|| invalid("Unknown PCID module"))?;
        let path = m.root.join("src/main/syscap.json");
        let old = plan.target(&path)?;
        let mut doc = if let Some(data) = &old {
            parse(data)?
        } else {
            json!({"devices":{}})
        };
        update(&mut doc, &plan.review.capabilities)?;
        let next = if let Some(data) = &old {
            patch(data, &doc)?
        } else {
            pretty(&doc)?
        };
        plan.change(path, old, Some(next))?;
    }
    Ok(())
}
