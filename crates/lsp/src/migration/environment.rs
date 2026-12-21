use crate::json5_validator::sdk;
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

type Names = BTreeSet<String>;
fn names(value: &Value) -> Names {
    value
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_owned)
        .collect()
}

enum Fallback {
    None,
    Unversioned,
    Any,
}

fn dirs(root: &Path, level: Option<u32>, policy: Fallback) -> Vec<PathBuf> {
    let mut selected = Vec::new();
    let mut fallback = Vec::new();
    let mut versioned = false;
    for hms in [false, true] {
        for dir in sdk::roots_for(root, level, hms) {
            if !dir.join("ets").is_dir()
                && (matches!(policy, Fallback::Unversioned) || !dir.join("native").is_dir())
            {
                continue;
            }
            let actual = sdk::json(&dir.join("ets/oh-uni-package.json"))
                .and_then(|v| sdk::api(&v["apiVersion"]))
                .or_else(|| {
                    [dir.as_path(), dir.parent().unwrap_or(&dir)]
                        .into_iter()
                        .find_map(|p| {
                            p.file_name()?
                                .to_str()?
                                .trim_start_matches("API")
                                .parse()
                                .ok()
                        })
                });
            versioned |= actual.is_some();
            let bucket = if level.is_none() || actual == level {
                &mut selected
            } else {
                &mut fallback
            };
            if !bucket.contains(&dir) {
                bucket.push(dir)
            }
        }
    }
    // Migration can infer past APIs from annotations. Reference searches must
    // never present a known different SDK as the requested one.
    let allow_fallback = match policy {
        Fallback::None => false,
        Fallback::Unversioned => !versioned,
        Fallback::Any => true,
    };
    if selected.is_empty() && allow_fallback {
        fallback
    } else {
        selected
    }
}

pub(crate) fn reference_dirs(root: &Path, level: Option<u32>) -> Vec<PathBuf> {
    let root = if root.ends_with("ets") {
        root.parent().unwrap_or(root)
    } else {
        root
    };
    dirs(root, level, Fallback::Unversioned)
        .into_iter()
        .map(|dir| dir.join("ets"))
        .collect()
}

pub(crate) fn versions(root: &Path) -> Vec<(u32, String)> {
    let mut levels = BTreeMap::new();
    let mut visited = BTreeSet::new();
    for hms in [false, true] {
        for base in sdk::roots_for(root, None, hms) {
            if !visited.insert(base.clone()) {
                continue;
            }
            let devices = base.join("ets/api/device-define/syscap-version.json");
            if let Some(Value::Array(rows)) = sdk::json(&devices) {
                for item in rows
                    .iter()
                    .flat_map(|r| r["deviceTypes"].as_array())
                    .flatten()
                {
                    let raw = &item["apiLevel"];
                    if let Some(label) = raw.as_str().filter(|s| s.contains('('))
                        && let Some(n) = sdk::api(raw)
                    {
                        levels
                            .entry(n)
                            .or_insert_with(|| format!("{label} Release"));
                    }
                }
            }
            let children = std::fs::read_dir(&base)
                .into_iter()
                .flatten()
                .flatten()
                .filter(|e| {
                    e.file_name()
                        .to_string_lossy()
                        .trim_start_matches("API")
                        .parse::<u32>()
                        .is_ok()
                })
                .map(|e| e.path());
            for path in std::iter::once(base.clone()).chain(children) {
                if let Some(doc) = sdk::json(&path.join("ets/oh-uni-package.json"))
                    && let Some(n) = sdk::api(&doc["apiVersion"])
                {
                    let name = doc["platformVersion"].as_str().unwrap_or("API ");
                    let release = doc["releaseType"].as_str().unwrap_or_default();
                    levels.insert(n, format!("{name}({n}) {release}").trim().into());
                }
            }
        }
    }
    levels.into_iter().collect()
}

pub(super) struct Environment {
    pub dirs: Vec<PathBuf>,
    pub previous: Vec<PathBuf>,
    pub exact: bool,
    pub from: u32,
    pub to: u32,
    pub min: u32,
    pub atomic: bool,
    pub cross: bool,
    pub permissions: Names,
    pub devices: BTreeMap<String, Names>,
}

impl Environment {
    pub fn load(
        sdk_root: &Path,
        root: &Path,
        module: &Path,
        product_name: &str,
        levels: Option<(u32, u32)>,
    ) -> Self {
        let config = module.join("src/main/module.json5");
        let manifest = sdk::json(&config).unwrap_or_default();
        let build = sdk::json(&root.join("build-profile.json5")).unwrap_or_default();
        let product = build["app"]["products"]
            .as_array()
            .and_then(|items| items.iter().find(|v| v["name"] == product_name))
            .or_else(|| sdk::product(&build))
            .unwrap_or(&Value::Null);
        let min = sdk::api(&product["compatibleSdkVersion"])
            .or_else(|| sdk::api(&build["app"]["compatibleSdkVersion"]));
        let compile = sdk::api(&product["compileSdkVersion"])
            .or_else(|| sdk::api(&build["app"]["compileSdkVersion"]));
        let (from, to) = levels.unwrap_or((0, compile.unwrap_or(u32::MAX)));
        let min = min.unwrap_or(if from == 0 { to } else { from });
        let target = levels.map(|v| v.1).or(compile);
        let exact_dirs = dirs(sdk_root, target, Fallback::None);
        let exact = !exact_dirs.is_empty();
        let dirs = if exact {
            exact_dirs
        } else {
            dirs(sdk_root, target, Fallback::Any)
        };
        let previous = if from == 0 {
            vec![]
        } else {
            self::dirs(sdk_root, Some(from), Fallback::None)
        };
        let overrides = sdk::json(&module.join("src/main/syscap.json"))
            .or_else(|| sdk::json(&module.join("syscap.json")))
            .unwrap_or_default();
        let mut devices = BTreeMap::new();
        let general = names(&overrides["devices"]["general"]);
        let selected = if general.is_empty() {
            names(&manifest["module"]["deviceTypes"])
        } else {
            general
        };
        for device in selected {
            if !device.bytes().all(|b| b.is_ascii_alphanumeric()) {
                continue;
            }
            let mut sets = Vec::new();
            for base in &dirs {
                let folder = base.join("ets/api/device-define");
                if let Some(doc) = sdk::json(&folder.join(format!("{device}.json")))
                    .or_else(|| sdk::json(&folder.join(format!("{device}-hmos.json"))))
                    && let Some(caps) = doc
                        .get("SysCaps")
                        .or_else(|| doc.get("syscaps"))
                        .or_else(|| doc.as_array().map(|_| &doc))
                {
                    sets.push(names(caps));
                }
            }
            if sets.is_empty()
                && device == "phone"
                && let Some(doc) = dirs
                    .iter()
                    .find_map(|base| sdk::json(&base.join("ets/api/device-define/default.json")))
            {
                sets.push(names(&doc["SysCaps"]));
            }
            if !sets.is_empty() {
                devices.insert(device, sets.into_iter().flatten().collect::<Names>());
            }
        }
        for row in overrides["devices"]["custom"]
            .as_array()
            .into_iter()
            .flatten()
        {
            for (name, caps) in row.as_object().into_iter().flatten() {
                devices.insert(name.clone(), names(caps));
            }
        }
        for set in devices.values_mut() {
            set.extend(names(&overrides["development"]["addedSysCaps"]));
            set.extend(names(&overrides["production"]["addedSysCaps"]));
            for cap in names(&overrides["production"]["removedSysCaps"]) {
                set.remove(&cap);
            }
        }
        let permissions = manifest["module"]["requestPermissions"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|p| p["name"].as_str().map(str::to_owned))
            .collect();
        let atomic = sdk::json(&root.join("AppScope/app.json5"))
            .is_some_and(|v| v["app"]["bundleType"] == "atomicService");
        let cross = root.join(".arkui-x").is_dir();
        Self {
            dirs,
            previous,
            exact,
            from,
            to,
            min,
            devices,
            atomic,
            cross,
            permissions,
        }
    }

    pub fn missing(&self, cap: &str) -> Vec<&str> {
        self.devices
            .iter()
            .filter_map(|(name, caps)| (!caps.contains(cap)).then_some(name.as_str()))
            .collect()
    }
}
