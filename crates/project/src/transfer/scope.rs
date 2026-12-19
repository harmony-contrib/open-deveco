//! AppScope merges properties and named Harmony resource entries independently.
use super::*;

fn summary(text: String) -> String {
    if text.len() <= 8192 {
        return text;
    }
    let end = text.floor_char_boundary(8192);
    format!("{}… ({} bytes)", &text[..end], text.len())
}
fn bytes_preview(data: &[u8]) -> String {
    match std::str::from_utf8(data) {
        Ok(text) if !text.contains('\0') => summary(text.to_owned()),
        _ => format!("{} bytes · SHA-256 {:x}", data.len(), Sha256::digest(data)),
    }
}

fn choose(
    plan: &mut Plan,
    file: &Path,
    key: &str,
    current: String,
    incoming: String,
) -> CoreResult<bool> {
    let index = plan.review.conflicts.len();
    if index >= 2048 {
        return Err(invalid("Too many conflicts to review at once"));
    }
    plan.review.conflicts.push(TransferConflict {
        file: file.into(),
        key: key.into(),
        current,
        incoming,
    });
    Ok(plan.choices.get(index) == Some(&TransferChoice::Incoming))
}

fn merge(plan: &mut Plan, file: &Path, key: &str, old: &mut Value, new: Value) -> CoreResult<()> {
    if *old == new {
        return Ok(());
    }
    match (&mut *old, new) {
        (Value::Object(a), Value::Object(b)) => {
            for (name, value) in b {
                if let Some(previous) = a.get_mut(&name) {
                    merge(
                        plan,
                        file,
                        &format!("{key}/{}", name.replace('~', "~0").replace('/', "~1")),
                        previous,
                        value,
                    )?;
                } else {
                    a.insert(name, value);
                }
            }
        }
        (Value::Array(a), Value::Array(b)) if !a.is_empty() || !b.is_empty() => {
            if a.iter().chain(&b).all(|v| v["name"].is_string()) {
                let mut names = std::collections::BTreeMap::new();
                for (pos, item) in a.iter().enumerate() {
                    let name = item["name"].as_str().unwrap();
                    if names.insert(name.to_owned(), pos).is_some() {
                        return Err(invalid(format!("Duplicate resource {name}")));
                    }
                }
                let mut imported = BTreeSet::new();
                for incoming in b {
                    let name = incoming["name"].as_str().unwrap();
                    if !imported.insert(name.to_owned()) {
                        return Err(invalid(format!("Duplicate resource {name}")));
                    }
                    if let Some(pos) = names.get(name) {
                        merge(plan, file, &format!("{key}/{name}"), &mut a[*pos], incoming)?;
                    } else {
                        a.push(incoming);
                    }
                }
            } else if choose(
                plan,
                file,
                key,
                summary(serde_json::to_string_pretty(a).map_err(invalid)?),
                summary(serde_json::to_string_pretty(&b).map_err(invalid)?),
            )? {
                *a = b;
            }
        }
        (before, incoming) => {
            if choose(
                plan,
                file,
                key,
                summary(before.to_string()),
                summary(incoming.to_string()),
            )? {
                *before = incoming;
            }
        }
    }
    Ok(())
}

pub(super) fn import(plan: &mut Plan, source: &Path) -> CoreResult<()> {
    let files = plan.package(source, &["app.json5"])?;
    if !parse(&files["app.json5"])?["app"].is_object() {
        return Err(invalid("Missing app in app.json5"));
    }
    for (file, data) in files {
        check_cancel(plan.cancel)?;
        if file != "app.json5" && !file.starts_with("resources/") {
            return Err(invalid(format!("Unexpected AppScope file: {file}")));
        }
        let path = plan.root.join("AppScope").join(&file);
        let old = plan.target(&path)?;
        let next = if file.ends_with(".json5") || file.ends_with(".json") {
            let doc = parse(&data)?;
            if let Some(bytes) = &old {
                let mut out = parse(bytes)?;
                merge(plan, &path, "", &mut out, doc)?;
                patch(bytes, &out)?
            } else {
                data
            }
        } else if let Some(bytes) = &old
            && bytes != &data
            && !choose(plan, &path, "", bytes_preview(bytes), bytes_preview(&data))?
        {
            bytes.clone()
        } else {
            data
        };
        plan.change(path, old, Some(next))?;
    }
    Ok(())
}
