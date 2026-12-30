use std::collections::HashSet;
use std::fs;
use std::io::Write;
use std::path::Path;

use open_deveco_core::{CoreResult, ProductSigning, SigningConfig, SigningSettings};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tempfile::NamedTempFile;

use super::{
    configs, invalid, io_error,
    vault::{self, Vault},
};

fn unique<'a>(items: impl Iterator<Item = &'a str>) -> CoreResult<()> {
    let mut names = HashSet::new();
    for name in items {
        if name.trim().is_empty() || !names.insert(name) {
            return Err(invalid("Empty or duplicate product / signing config name"));
        }
    }
    Ok(())
}

pub(crate) const MISSING_SIGNING_CONFIG: &str = "Product refers to a missing signing config";

pub(super) fn selected(settings: &SigningSettings, product: &str) -> CoreResult<SigningConfig> {
    let binding = settings
        .products
        .iter()
        .find(|p| p.name == product)
        .ok_or_else(|| invalid("Unknown signing product"))?;
    let name = binding
        .config
        .as_ref()
        .ok_or_else(|| invalid("Assign a signing config to this product in Project Structure"))?;
    settings
        .configs
        .iter()
        .find(|c| c.name == *name)
        .cloned()
        .ok_or_else(|| invalid(MISSING_SIGNING_CONFIG))
}

/// Detect root Hvigor scripts that dynamically inject `signingConfigs` at configuration time.
pub(crate) fn has_dynamic_signing_script(root: &Path) -> bool {
    const MAX_SCRIPT_BYTES: u64 = 1024 * 1024;
    for name in [
        "hvigorfile.ts",
        "hvigorfile.js",
        "hvigorconfig.ts",
        "hvigorconfig.js",
    ] {
        let path = root.join(name);
        if fs::metadata(&path).is_ok_and(|meta| meta.is_file() && meta.len() <= MAX_SCRIPT_BYTES)
            && let Ok(src) = fs::read_to_string(&path)
            && src.contains("signingConfigs")
            && (src.contains("setBuildProfileOpt")
                || src.contains("afterNodeEvaluate")
                || src.contains("beforeNodeEvaluate"))
        {
            return true;
        }
    }
    false
}

fn profile(raw: &str) -> CoreResult<Value> {
    let doc: Value = json5::from_str(raw).map_err(|_| invalid("Invalid build-profile.json5"))?;
    let app = &doc["app"];
    if !app.is_object()
        || ["products", "signingConfigs"]
            .iter()
            .any(|k| app.get(*k).is_some_and(|v| !v.is_array()))
    {
        return Err(invalid("Invalid app.products or app.signingConfigs"));
    }
    Ok(doc)
}

/// Hvigor outputs are scoped by product, then by the target that applies to it.
pub(crate) fn module_target(root: &Path, module: &str, product: &str) -> CoreResult<String> {
    let raw = match fs::read_to_string(root.join("build-profile.json5")) {
        Ok(raw) => raw,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok("default".into()),
        Err(e) => return Err(io_error(e)),
    };
    let doc = profile(&raw)?;
    let targets = doc["modules"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|m| m["name"] == module)
        .and_then(|m| m["targets"].as_array())
        .map(Vec::as_slice)
        .unwrap_or_default();
    let target = targets.iter().find(|t| {
        t["applyToProducts"]
            .as_array()
            .is_some_and(|list| list.iter().any(|p| p == product))
    });
    Ok(target
        .and_then(|t| t["name"].as_str())
        .unwrap_or("default")
        .to_owned())
}

fn decode(root: &Path, raw: &str, private: &Value) -> CoreResult<SigningSettings> {
    let doc = profile(raw)?;
    let mut configs = configs(root, &doc)?;
    unique(configs.iter().map(|c| c.name.as_str()))?;
    for c in &mut configs {
        let entry = &private["credentials"][vault::identity(c)];
        if c.store_password.is_none() && c.key_password.is_none() {
            c.store_password = entry[0].as_str().map(String::from);
            c.key_password = entry[1].as_str().map(String::from);
        }
    }
    let app = fs::read_to_string(root.join("AppScope/app.json5"))
        .ok()
        .and_then(|s| json5::from_str::<Value>(&s).ok())
        .unwrap_or_default();
    let mut products = Vec::new();
    for p in doc["app"]["products"].as_array().into_iter().flatten() {
        let name = p["name"]
            .as_str()
            .ok_or_else(|| invalid("Missing product name"))?;
        let bundle = p["bundleName"]
            .as_str()
            .or_else(|| app["app"]["bundleName"].as_str())
            .unwrap_or_default();
        let config = p["signingConfig"]
            .as_str()
            .filter(|s| !s.is_empty())
            .map(String::from);
        products.push(ProductSigning {
            name: name.into(),
            bundle: bundle.into(),
            sign_on_build: config.is_some() && private["auto"][name].as_str() == config.as_deref(),
            config,
        });
    }
    unique(products.iter().map(|p| p.name.as_str()))?;
    let selected_product = private["product"]
        .as_str()
        .filter(|name| products.iter().any(|p| p.name == *name))
        .or_else(|| {
            products
                .iter()
                .find(|p| p.name == "default")
                .or(products.first())
                .map(|p| p.name.as_str())
        })
        .unwrap_or_default()
        .into();
    let revision = format!(
        "{:x}",
        Sha256::new()
            .chain_update(raw)
            .chain_update(private.to_string())
            .finalize()
    );
    Ok(SigningSettings {
        revision,
        configs,
        products,
        selected_product,
    })
}

pub(super) fn read(root: &Path, base: &Path) -> CoreResult<SigningSettings> {
    let raw = fs::read_to_string(root.join("build-profile.json5")).map_err(io_error)?;
    decode(root, &raw, &Vault::new(base, root)?.read()?)
}

fn update_material(root: &Path, item: &mut Value, c: &SigningConfig) -> CoreResult<()> {
    let relative = |v: &Option<std::path::PathBuf>| {
        v.as_ref()
            .map(|p| {
                p.strip_prefix(root)
                    .unwrap_or(p)
                    .to_string_lossy()
                    .into_owned()
            })
            .unwrap_or_default()
    };
    let fields = json!({
        "storeFile":relative(&c.store_file),"certpath":relative(&c.certpath),"profile":relative(&c.profile),
        "keyAlias":c.key_alias,"signAlg":c.sign_alg.as_deref().unwrap_or("SHA256withECDSA"),
        "storePassword":"","keyPassword":""
    });
    if fields["keyAlias"]
        .as_str()
        .is_none_or(|v| v.trim().is_empty())
        || fields["certpath"] == ""
        || fields["profile"] == ""
        || (fields["storeFile"] == ""
            && !c
                .key_alias
                .as_deref()
                .unwrap_or_default()
                .starts_with("agc:"))
    {
        return Err(invalid("Specify store, key alias, profile and certificate"));
    }
    if !item["material"].is_null() && !item["material"].is_object() {
        return Err(invalid("Invalid signing material"));
    }
    if let Some(kind) = &c.material_type {
        item["type"] = json!(kind)
    }
    for (key, value) in fields.as_object().unwrap() {
        item["material"][key] = value.clone()
    }
    Ok(())
}

pub(super) fn save(
    root: &Path,
    base: &Path,
    draft: &SigningSettings,
) -> CoreResult<SigningSettings> {
    vault::directory(base)?;
    let vault = Vault::new(base, root)?;
    let path = root.join("build-profile.json5");
    let meta = path.symlink_metadata().map_err(io_error)?;
    if !meta.is_file() || meta.permissions().readonly() {
        return Err(invalid(
            "A writable, regular build-profile.json5 is required",
        ));
    }
    let lock = fs::File::create(base.join("save.lock")).map_err(io_error)?;
    lock.lock().map_err(io_error)?;
    let raw = fs::read_to_string(&path).map_err(io_error)?;
    let previous = vault.read()?;
    let current = decode(root, &raw, &previous)?;
    if current.revision != draft.revision
        || !current
            .products
            .iter()
            .map(|p| &p.name)
            .eq(draft.products.iter().map(|p| &p.name))
    {
        return Err(invalid(
            "Signing settings changed on disk. Reopen Project Structure",
        ));
    }
    unique(draft.configs.iter().map(|c| c.name.as_str()))?;
    if !draft
        .products
        .iter()
        .any(|p| p.name == draft.selected_product)
    {
        return Err(invalid("Select a product"));
    }
    let old = profile(&raw)?;
    let mut new = old.clone();
    let mut private = json!({"product":draft.selected_product,"auto":{},"credentials":{}});
    for (i, p) in draft.products.iter().enumerate() {
        if p.config.is_some() {
            selected(draft, &p.name)?;
        }
        if p.sign_on_build {
            if p.config.is_none() {
                return Err(invalid("Select a signing config first"));
            }
            private["auto"][&p.name] = json!(p.config);
        }
        if p.config != current.products[i].config {
            let product = &mut new["app"]["products"][i];
            if let Some(name) = &p.config {
                product["signingConfig"] = json!(name)
            } else {
                product.as_object_mut().unwrap().remove("signingConfig");
            }
        }
    }
    if new["app"]["signingConfigs"].is_null() {
        new["app"]["signingConfigs"] = json!([]);
    }
    let items = new["app"]["signingConfigs"].as_array_mut().unwrap();
    items.retain(|item| draft.configs.iter().any(|c| item["name"] == c.name));
    for c in &draft.configs {
        if current.configs.contains(c) {
            let id = vault::identity(c);
            if !previous["credentials"][&id].is_null() {
                private["credentials"][&id] = previous["credentials"][&id].clone()
            }
            continue;
        }
        let item = if let Some(i) = items.iter().position(|i| i["name"] == c.name) {
            &mut items[i]
        } else {
            items.push(json!({"name":c.name}));
            items.last_mut().unwrap()
        };
        update_material(root, item, c)?;
    }
    // Bind secrets to the same absolute paths and algorithm the reader will see,
    // including paths entered relative to the workspace and default algorithms.
    for resolved in configs(root, &new)? {
        if let Some(c) = draft.configs.iter().find(|c| c.name == resolved.name)
            && !current.configs.contains(c)
        {
            private["credentials"][vault::identity(&resolved)] =
                json!([c.store_password, c.key_password]);
        }
    }
    let edited = open_deveco_json5_edit::patch(&raw, &old, &new).map_err(invalid)?;
    let result = decode(root, &edited, &private)?;
    let mut temp = NamedTempFile::new_in(root).map_err(io_error)?;
    temp.write_all(edited.as_bytes()).map_err(io_error)?;
    temp.as_file()
        .set_permissions(meta.permissions())
        .map_err(io_error)?;
    if fs::read_to_string(&path).map_err(io_error)? != raw {
        return Err(invalid("build-profile.json5 changed on disk"));
    }
    vault.write(&private)?;
    if edited != raw
        && let Err(error) = temp.persist(path)
    {
        vault.write(&previous)?;
        return Err(io_error(error.error));
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edited_passwords_stay_local_and_relative_paths_round_trip() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let data = root.join("data");
        let profile = root.join("build-profile.json5");
        fs::write(
            &profile,
            r#"{app:{products:[{name:'dev',signingConfig:'existing'}],
          signingConfigs:[{name:'existing', material:{
            /* stay */ storePassword:'oldPassword',keyPassword:'oldKey',
            keyAlias:'alias', certpath:'app.cer', storeFile:'app.p12', profile:'app.p7b',
            extra: {note:"right brace } in string", more:[1,2,]}, // trailing
          }}]}}"#,
        )
        .unwrap();
        let mut draft = read(root, &data).unwrap();
        let c = &mut draft.configs[0];
        c.store_file = Some("new.p12".into());
        c.store_password = Some("newPassword123".into());
        c.key_password = Some("newKey123".into());
        save(root, &data, &draft).unwrap();
        let actual = read(root, &data).unwrap();
        assert_eq!(
            actual.configs[0].store_password.as_deref(),
            Some("newPassword123")
        );
        assert_eq!(actual.configs[0].key_password.as_deref(), Some("newKey123"));
        let text = fs::read_to_string(&profile).unwrap();
        for keep in [
            "/* stay */",
            "// trailing",
            "extra: {note:\"right brace } in string\", more:[1,2,]}",
        ] {
            assert!(text.contains(keep))
        }
        for file in fs::read_dir(&data)
            .unwrap()
            .map(|e| e.unwrap().path())
            .chain([profile])
        {
            let bytes = fs::read(file).unwrap();
            for secret in ["newPassword123", "newKey123", "oldPassword", "oldKey"] {
                assert!(!bytes.windows(secret.len()).any(|w| w == secret.as_bytes()))
            }
        }
    }

    #[test]
    fn rejects_ambiguous_configurations_and_dangling_references() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let data = root.join("data");
        let path = root.join("build-profile.json5");
        fs::write(&path, "{app:{products:[{name:'x'},{name:'x'}]}}").unwrap();
        assert!(read(root, &data).is_err());
        fs::write(&path, "{app:{signingConfigs:[{name:'x'},{name:'x'}]}}").unwrap();
        assert!(read(root, &data).is_err());
        fs::write(
            &path,
            "{app:{products:[{name:'x',signingConfig:'missing'}],signingConfigs:[{name:'other'}]}}",
        )
        .unwrap();
        assert!(selected(&read(root, &data).unwrap(), "x").is_err());
    }
}
