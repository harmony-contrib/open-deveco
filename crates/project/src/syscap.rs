//! Turn the product's SysCap overrides into RPCID input before a module build.
//! The SDK codec consumes a flat array, not a Stage syscap.json document.
use open_deveco_core::{BuildRequest, BuildTask, CoreError, CoreResult};
use serde_json::{Value, json};
use std::{
    collections::BTreeSet,
    fs,
    io::{Read, Seek},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};

fn failed(e: impl std::fmt::Display) -> CoreError {
    CoreError::ProcessFailed(format!("syscap_tool: {e}"))
}
fn invalid(e: impl std::fmt::Display) -> CoreError {
    CoreError::InvalidInput(format!("syscap.json: {e}"))
}

fn capabilities(value: &Value) -> CoreResult<Vec<String>> {
    let mut result = BTreeSet::new();
    if !value["devices"].is_object() {
        return Err(invalid("missing devices object"));
    }
    for (group, key) in [
        ("production", "addedSysCaps"),
        ("production", "removedSysCaps"),
    ] {
        if let Some(section) = value.get(group)
            && !section.is_object()
        {
            return Err(invalid(group));
        }
        let Some(entries) = value[group].get(key) else {
            continue;
        };
        for item in entries.as_array().ok_or_else(|| invalid(key))? {
            let cap = item
                .as_str()
                .filter(|v| {
                    v.starts_with("SystemCapability.")
                        && v.split('.')
                            .all(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_alphanumeric()))
                })
                .ok_or_else(|| invalid(key))?;
            if key == "removedSysCaps" {
                result.remove(cap);
            } else {
                result.insert(cap.to_string());
            }
        }
    }
    Ok(result.into_iter().collect())
}

fn execute(
    tool: &Path,
    mode: &str,
    input: &Path,
    output: &Path,
    cancel: &AtomicBool,
) -> CoreResult<()> {
    if cancel.load(Ordering::Acquire) {
        return Err(failed("cancelled"));
    }
    let mut log = tempfile::tempfile().map_err(failed)?;
    let mut child = Command::new(tool)
        .args(["-R", mode, "-i"])
        .arg(input)
        .arg("-o")
        .arg(output)
        .current_dir(output)
        .stdin(Stdio::null())
        .stdout(log.try_clone().map_err(failed)?)
        .stderr(log.try_clone().map_err(failed)?)
        .spawn()
        .map_err(failed)?;
    let start = Instant::now();
    loop {
        if let Some(status) = child.try_wait().map_err(failed)? {
            if status.success() {
                return Ok(());
            }
            log.rewind().map_err(failed)?;
            let mut bytes = Vec::new();
            log.take(4096).read_to_end(&mut bytes).map_err(failed)?;
            return Err(failed(format!(
                "{status} {}",
                String::from_utf8_lossy(&bytes).trim()
            )));
        }
        let cancelled = cancel.load(Ordering::Acquire);
        if cancelled || start.elapsed() >= Duration::from_secs(10) {
            if let Err(err) = child.kill() {
                log::warn!("Stopping syscap_tool: {err}")
            }
            child.wait().map_err(failed)?;
            return Err(failed(if cancelled { "cancelled" } else { "timeout" }));
        }
        std::thread::sleep(Duration::from_millis(15));
    }
}

fn api(v: &Value) -> Option<u32> {
    let s = v
        .as_str()
        .map(str::to_owned)
        .unwrap_or_else(|| v.to_string());
    s.rsplit_once('(')
        .map_or(s.as_str(), |(_, v)| v.trim_end_matches(')'))
        .parse()
        .ok()
}
fn sdk_tool(root: &Path, api: Option<u32>) -> Option<PathBuf> {
    let name = if cfg!(windows) {
        "syscap_tool.exe"
    } else {
        "syscap_tool"
    };
    let bases = [
        root.to_owned(),
        root.join("default/openharmony"),
        root.join("openharmony"),
        root.join("default/hms"),
    ];
    let mut dirs = Vec::new();
    if let Some(v) = api {
        for base in &bases {
            dirs.push(base.join(v.to_string()));
            dirs.push(base.join(format!("API{v}")));
        }
    }
    dirs.extend(bases);
    dirs.into_iter()
        .map(|d| d.join("toolchains").join(name))
        .find(|p| p.is_file())
}

pub(super) fn preflight(req: &BuildRequest, cancel: &AtomicBool) -> CoreResult<()> {
    if matches!(req.task, BuildTask::Clean) {
        return Ok(());
    }
    let module = req
        .module_root
        .clone()
        .unwrap_or_else(|| req.workspace_root.join(&req.module_name));
    let module = if module.is_absolute() {
        module
    } else {
        req.workspace_root.join(module)
    };
    let dirs = [module.join("src/main"), module];
    let configs = dirs
        .iter()
        .flat_map(|dir| ["syscap.json", "rpcid.sc", "rpcid.json"].map(|file| dir.join(file)))
        .filter(|p| p.is_file())
        .collect::<Vec<_>>();
    if configs.is_empty() {
        return Ok(());
    }
    let build = fs::read_to_string(req.workspace_root.join("build-profile.json5"))
        .ok()
        .and_then(|s| json5::from_str::<Value>(&s).ok())
        .unwrap_or_default();
    let product = build["app"]["products"]
        .as_array()
        .and_then(|p| {
            p.iter()
                .find(|v| v["name"] == req.product_name)
                .or_else(|| p.first())
        })
        .unwrap_or(&Value::Null);
    let compile =
        api(&product["compileSdkVersion"]).or_else(|| api(&build["app"]["compileSdkVersion"]));
    let level = api(&product["compatibleSdkVersion"])
        .or_else(|| api(&build["app"]["compatibleSdkVersion"]))
        .or(compile);
    let tool = req
        .toolchain
        .sdk_path
        .as_deref()
        .map(Path::new)
        .filter(|p| p.is_absolute())
        .and_then(|p| sdk_tool(p, compile));
    for path in configs {
        if cancel.load(Ordering::Acquire) {
            return Err(failed("cancelled"));
        }
        let temp = tempfile::tempdir().map_err(failed)?;
        let mut input = path.clone();
        if path.ends_with("syscap.json") {
            let doc: Value =
                json5::from_str(&fs::read_to_string(&path).map_err(invalid)?).map_err(invalid)?;
            let caps = capabilities(&doc)?;
            let Some(level) = level else { continue };
            input = temp.path().join("input.json");
            fs::write(
                &input,
                json!({"api_version":level,"syscap":caps}).to_string(),
            )
            .map_err(failed)?;
        }
        let Some(tool) = tool.as_deref() else {
            log::info!("No installed syscap_tool for {}", path.display());
            continue;
        };
        let encoded = if path.ends_with("rpcid.sc") {
            input
        } else {
            execute(tool, "-e", &input, temp.path(), cancel)?;
            temp.path().join("rpcid.sc")
        };
        execute(tool, "-d", &encoded, temp.path(), cancel)?;
        let decoded: Value =
            serde_json::from_slice(&fs::read(temp.path().join("rpcid.json")).map_err(failed)?)
                .map_err(failed)?;
        if !decoded["syscap"].is_array() {
            return Err(failed("invalid RPCID output"));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rpcid_filters_removed_capabilities_and_rejects_bad_entries() {
        let mut doc = json!({"devices":{"general":["phone"]},"production":{"addedSysCaps":["SystemCapability.Photo.Camera","SystemCapability.Photo.Camera","SystemCapability.Media"],"removedSysCaps":["SystemCapability.Media"]}});
        assert_eq!(
            capabilities(&doc).unwrap(),
            ["SystemCapability.Photo.Camera"]
        );
        doc["production"]["addedSysCaps"] = json!(["SystemCapability..Photo"]);
        assert!(capabilities(&doc).is_err());
        doc["production"]["addedSysCaps"] = json!("SystemCapability.Photo");
        assert!(capabilities(&doc).is_err());
    }
    #[test]
    fn module_path_wins_and_clean_skips_invalid_syscap() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("modules/main/src/main");
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("syscap.json"), "{}").unwrap();
        let mut req = BuildRequest {
            workspace_root: tmp.path().into(),
            module_root: Some("modules/main".into()),
            module_name: "entry".into(),
            ..Default::default()
        };
        let cancel = AtomicBool::new(false);
        assert!(matches!(
            preflight(&req, &cancel),
            Err(CoreError::InvalidInput(_))
        ));
        req.task = BuildTask::Clean;
        preflight(&req, &cancel).unwrap();
        cancel.store(true, Ordering::Release);
        let err = execute(Path::new("absent"), "-e", tmp.path(), tmp.path(), &cancel).unwrap_err();
        assert!(err.to_string().contains("cancelled"));
    }
}
