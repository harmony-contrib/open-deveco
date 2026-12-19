use super::{
    BuildRunner, CoreResult, Identity, Path, ReleasePlan, ToolchainSettings, Value, fs, invalid,
    io, staging,
};
use open_deveco_core::BuildTarget;
use std::{
    collections::{BTreeMap, BTreeSet},
    io::{Read, Seek},
};
use zip::ZipArchive;

fn json<R: Read + Seek>(zip: &mut ZipArchive<R>, name: &str) -> CoreResult<Value> {
    let entry = zip
        .by_name(name)
        .map_err(|_| invalid(format!("Missing {name}")))?;
    if entry.size() > 8 * 1024 * 1024 {
        return Err(invalid("Oversized manifest"));
    }
    serde_json::from_reader(entry.take(8 * 1024 * 1024))
        .map_err(|_| invalid(format!("Invalid {name}")))
}

fn permissions(module: &Value, profile: &Value, catalog: &Value) -> CoreResult<BTreeSet<String>> {
    let mut names = BTreeSet::new();
    let Some(requests) = module.get("requestPermissions") else {
        return Ok(names);
    };
    let grants = [
        &profile["permissions"]["restricted-permissions"],
        &profile["acls"]["allowed-acls"],
    ];
    let level = |v: &Value| match v.as_str() {
        Some("system_core") => 2,
        Some("system_basic") => 1,
        _ => 0,
    };
    for item in requests
        .as_array()
        .ok_or_else(|| invalid("Invalid requestPermissions"))?
    {
        let name = item["name"]
            .as_str()
            .filter(|name| {
                name.contains('.')
                    && name.split('.').all(|part| {
                        !part.is_empty() && part.chars().all(|c| c.is_alphanumeric() || c == '_')
                    })
            })
            .ok_or_else(|| invalid("Invalid permission name"))?;
        if !names.insert(name.to_owned()) {
            return Err(invalid(format!("Duplicate permission {name}")));
        }
        if let Some(def) = catalog["definePermissions"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|p| p["name"] == name)
            && level(&def["availableLevel"]) > level(&profile["bundle-info"]["apl"])
            && !grants
                .iter()
                .filter_map(|g| g.as_array())
                .flatten()
                .any(|v| v == name)
        {
            return Err(invalid(format!(
                "Permission not granted by release profile: {name}"
            )));
        }
    }
    Ok(names)
}

fn sign(
    runner: &BuildRunner,
    identity: &Identity,
    path: &Path,
    target: BuildTarget,
) -> CoreResult<()> {
    let result = runner.sign_artifact(identity.config.clone(), path, target)?;
    let (verified, profile) = crate::signing::verify_profile(&result.output_path)?;
    if verified.debug
        || profile != identity.profile
        || verified.certificate.sha256 != identity.fingerprint
    {
        return Err(invalid("Release signer mismatch"));
    }
    fs::remove_file(path).map_err(io)
}

fn inspect<R: Read + Seek>(zip: &mut ZipArchive<R>) -> CoreResult<()> {
    let mut names = BTreeSet::new();
    for i in 0..zip.len() {
        let entry = zip.by_index_raw(i).map_err(io)?;
        if entry.enclosed_name().is_none() || !names.insert(entry.name().map_err(io)?.into_owned())
        {
            return Err(invalid("Invalid or duplicate package entry"));
        }
    }
    Ok(())
}

pub(super) fn collect(
    runner: &BuildRunner,
    source: &Path,
    archive: &Path,
    plan: &ReleasePlan,
    identity: &Identity,
    tools: &ToolchainSettings,
) -> CoreResult<Vec<String>> {
    let output = source.join("build/outputs").join(&plan.product);
    let mut apps = vec![];
    for file in fs::read_dir(&output).map_err(io)? {
        let file = file.map_err(io)?.path();
        if file.extension().is_some_and(|v| v == "app") {
            apps.push(staging::checked(source, &file)?)
        }
    }
    let [app] = apps.as_slice() else {
        return Err(invalid("Expected one APP for this product"));
    };
    let copy = archive.join(format!("{}-unsigned.app", plan.product));
    fs::copy(app, &copy).map_err(io)?;
    runner.release_active()?;
    crate::paccheck::archive(&copy, Some(&identity.config))?;
    runner.release_active()?;
    let mut zip = ZipArchive::new(fs::File::open(&copy).map_err(io)?).map_err(io)?;
    inspect(&mut zip)?;
    let pack = json(&mut zip, "pack.info")?;
    if pack["summary"]["app"]["bundleName"] != identity.bundle {
        return Err(invalid("APP bundle mismatch"));
    }
    let packages = pack["packages"]
        .as_array()
        .ok_or_else(|| invalid("Missing APP packages"))?;
    let mut entries = BTreeMap::new();
    for p in packages {
        let name = p["name"]
            .as_str()
            .ok_or_else(|| invalid("Missing package name"))?;
        super::identifier(name)?;
        if entries.insert(name, p).is_some() {
            return Err(invalid("Duplicate package name"));
        }
    }
    let mut remaining: BTreeSet<_> = plan.modules.iter().map(|m| m.name.as_str()).collect();
    let mut requested = BTreeSet::new();
    let catalog = tools
        .sdk_path
        .as_deref()
        .and_then(|sdk| {
            ["default/openharmony/toolchains/lib", "toolchains/lib"]
                .iter()
                .map(|folder| {
                    Path::new(sdk)
                        .join(folder)
                        .join("PermissionDefinitions.json")
                })
                .find(|p| p.is_file())
        })
        .map(|path| serde_json::from_slice::<Value>(&fs::read(path).map_err(io)?).map_err(io))
        .transpose()?
        .unwrap_or_default();
    let mut has_entry = false;
    for i in 0..zip.len() {
        runner.release_active()?;
        let mut entry = zip.by_index(i).map_err(io)?;
        let name = entry.name().map_err(io)?.into_owned();
        let Some((base, ext)) = name.rsplit_once('.') else {
            continue;
        };
        let target = match ext {
            "hap" => BuildTarget::Hap,
            "hsp" => BuildTarget::Hsp,
            _ => continue,
        };
        let package = entries
            .remove(base)
            .ok_or_else(|| invalid("Unlisted APP module"))?;
        let file = archive.join(format!("{base}-unsigned.{ext}"));
        if entry.size() > 2 * 1024 * 1024 * 1024 {
            return Err(invalid("Oversized APP module"));
        }
        std::io::copy(&mut entry, &mut fs::File::create_new(&file).map_err(io)?).map_err(io)?;
        let mut hap = ZipArchive::new(fs::File::open(&file).map_err(io)?).map_err(io)?;
        inspect(&mut hap)?;
        let manifest = json(&mut hap, "module.json")?;
        let app = &manifest["app"];
        let module = &manifest["module"];
        let module_name = module["name"]
            .as_str()
            .ok_or_else(|| invalid("Missing module name"))?;
        if !remaining.remove(module_name)
            || module["type"] != package["moduleType"]
            || app["bundleName"] != identity.bundle
            || app["debug"] == true
            || app["buildMode"] != "release"
            || app["versionCode"].as_u64().is_none()
            || app["versionCode"] != pack["summary"]["app"]["version"]["code"]
        {
            return Err(invalid(format!(
                "Unexpected release manifest: {module_name}"
            )));
        }
        has_entry |= module["type"] == "entry" && target == BuildTarget::Hap;
        requested.extend(permissions(module, &identity.profile, &catalog)?);
        drop(hap);
        // Derive the separately installable packages from this exact APP.
        sign(runner, identity, &file, target)?;
    }
    if !has_entry || !entries.is_empty() || !remaining.is_empty() {
        return Err(invalid("Incomplete release package"));
    }
    drop(zip);
    sign(runner, identity, &copy, BuildTarget::App)?;
    Ok(requested.into_iter().collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn privileged_permissions_require_an_acl_or_sufficient_apl() {
        let module = json!({"requestPermissions":[{"name":"ohos.permission.TEST"}]});
        let sdk = json!({"definePermissions":[{"name":"ohos.permission.TEST","availableLevel":"system_basic"}]});
        assert!(permissions(&module, &Value::Null, &sdk).is_err());
        assert!(
            permissions(
                &module,
                &json!({"acls":{"allowed-acls":["ohos.permission.TEST"]}}),
                &sdk
            )
            .is_ok()
        );
        assert!(permissions(&module, &json!({"bundle-info":{"apl":"system_core"}}), &sdk).is_ok());
        assert!(
            permissions(
                &json!({"requestPermissions":[{"name":"bad path"}]}),
                &Value::Null,
                &sdk
            )
            .is_err()
        );
    }
}
