//! Archive review runs on bounded, private snapshots. Never pass the checkout
//! directly to pack (the embedded packer follows links).
use super::*;
use ohpm_core::{
    publish::PublishRequest,
    registry::{RegistryClient, auth},
};
use std::{collections::BTreeSet, path::Component};

const LIMIT: u64 = 256 << 20;
const ENTRIES: usize = 20_000;

fn excluded(part: &str) -> bool {
    let part = part.to_ascii_lowercase();
    (part.starts_with('.') && part != ".ohpmignore")
        || matches!(
            part.as_str(),
            "build"
                | "target"
                | "oh_modules"
                | "node_modules"
                | "local.properties"
                | "signing-config.json"
                | "signing-config.json5"
                | "build-profile.json5"
                | "oh-package-lock.json5"
                | "id_rsa"
                | "id_ed25519"
                | "credentials"
                | "credentials.json"
        )
        || [
            "har", "key", "pem", "p12", "pfx", "cer", "p7b", "jks", "keystore", "hsp", "hap", "app",
        ]
        .iter()
        .any(|suffix| part.ends_with(&format!(".{suffix}")))
}
fn safe_part(part: &str) -> bool {
    !part.is_empty()
        && !part.contains(['\\', ':'])
        && !part.chars().any(char::is_control)
        && !excluded(part)
}
fn budget_error() -> CoreError {
    invalid("Too many files or archive exceeds the OHPM size limit")
}
fn stage(source: &Path, stage: &Path, hash: &mut Sha256) -> CoreResult<()> {
    let mut pending = vec![PathBuf::new()];
    let mut bytes = 0;
    let mut count = 0;
    while let Some(rel) = pending.pop() {
        fs::create_dir(stage.join(&rel)).map_err(io_error)?;
        let mut entries = vec![];
        for child in fs::read_dir(source.join(&rel)).map_err(io_error)? {
            count += 1;
            if count > ENTRIES {
                return Err(budget_error());
            }
            let path = child.map_err(io_error)?.path();
            let name = path
                .file_name()
                .and_then(|s| s.to_str())
                .ok_or_else(changed)?;
            if excluded(name) {
                continue;
            }
            if !safe_part(name) {
                return Err(invalid("Invalid OHPM archive path"));
            }
            entries.push(rel.join(name));
        }
        entries.sort();
        for child in entries {
            let path = source.join(&child);
            let meta = fs::symlink_metadata(&path).map_err(io_error)?;
            if meta.is_dir() {
                if child.components().count() > 64 {
                    return Err(budget_error());
                }
                pending.push(child);
            } else if meta.is_file() {
                let out = stage.join(&child);
                let mut file = checked_file(&path, LIMIT - bytes)?.take(LIMIT - bytes + 1);
                bytes += io::copy(&mut file, &mut fs::File::create(&out).map_err(io_error)?)
                    .map_err(io_error)?;
                if bytes > LIMIT {
                    return Err(budget_error());
                }
                hash.update(path_string(&child)?.as_bytes());
                let mut digest = Sha256::new();
                io::copy(&mut fs::File::open(out).map_err(io_error)?, &mut digest)
                    .map_err(io_error)?;
                hash.update(digest.finalize());
            } else {
                return Err(invalid("OHPM cannot pack links or special files"));
            }
        }
    }
    Ok(())
}

fn identity(data: &str, publish: bool) -> CoreResult<(String, String)> {
    let doc: serde_json::Value =
        json5::from_str(data).map_err(|_| invalid("Invalid oh-package.json5"))?;
    if publish && (doc["publish"] == false || doc["private"] == true) {
        return Err(invalid(
            "This package is marked private or publication is disabled",
        ));
    }
    let name = doc["name"].as_str().unwrap_or("");
    let version = doc["version"].as_str().unwrap_or("");
    if name.len() > 214
        || version.len() > 128
        || !regex::Regex::new(r"^(?:@[A-Za-z0-9_-][A-Za-z0-9._-]*/)?[A-Za-z0-9_-][A-Za-z0-9._-]*$")
            .unwrap()
            .is_match(name)
        || !regex::Regex::new(r"^[0-9][A-Za-z0-9.+-]*$")
            .unwrap()
            .is_match(version)
    {
        return Err(invalid("Invalid package name or version"));
    }
    Ok((name.to_owned(), version.to_owned()))
}

fn inventory(path: &Path, publish: bool) -> CoreResult<Vec<String>> {
    let mut details = Vec::new();
    let mut files = BTreeSet::new();
    let file = checked_file(path, LIMIT)?;
    let mut tar =
        tar::Archive::new(flate2::read::GzDecoder::new(file).take(LIMIT + 32 * 1024 * 1024));
    let mut bytes = 0;
    let mut manifest = None;
    for item in tar.entries().map_err(io_error)? {
        let item = item.map_err(io_error)?;
        let path = item.path().map_err(io_error)?.into_owned();
        let rel = path
            .strip_prefix("package")
            .map_err(|_| invalid("Unexpected HAR root"))?;
        let size = item.size();
        if size > LIMIT - bytes || files.len() >= ENTRIES {
            return Err(budget_error());
        }
        bytes += size;
        if !rel
            .components()
            .all(|c| matches!(c,Component::Normal(s) if s.to_str().is_some_and(safe_part)))
            || !files.insert(path_string(rel)?.to_lowercase())
        {
            return Err(invalid("Unsafe, sensitive or duplicate HAR entry"));
        }
        if item.header().entry_type().is_dir() {
            continue;
        }
        if !item.header().entry_type().is_file() {
            return Err(invalid("HAR contains links or special files"));
        }
        if rel == Path::new("oh-package.json5") {
            if size > 4 << 20 {
                return Err(budget_error());
            }
            let mut data = String::new();
            item.take(size)
                .read_to_string(&mut data)
                .map_err(io_error)?;
            let (name, version) = identity(&data, publish)?;
            manifest = Some(format!("{name}@{version}"));
        }
        details.push(format!("{}  ({size} B)", rel.display()));
    }
    let package = manifest.ok_or_else(|| invalid("No package manifest in HAR"))?;
    details.insert(0, format!("{package} · {bytes} B"));
    Ok(details)
}
pub(super) fn pack(
    source: &Path,
    dir: Option<&Path>,
    temp: &Path,
    hash: &mut Sha256,
) -> CoreResult<(PathBuf, Vec<String>)> {
    let out = canonical(dir.unwrap_or(source))?;
    if !out.is_dir() {
        return Err(invalid("Expected HAR output directory"));
    }
    if canonical(temp)?.starts_with(source) {
        return Err(invalid(
            "OHPM staging directory must be outside the source module",
        ));
    }
    let snapshot = temp.join("source");
    stage(source, &snapshot, hash)?;
    identity(
        &fs::read_to_string(snapshot.join("oh-package.json5")).map_err(io_error)?,
        false,
    )?;
    let packed = ohpm_core::pack::pack(&snapshot, temp).map_err(ohpm_error)?;
    let target = out.join(packed.har_path.file_name().ok_or_else(changed)?);
    if target.try_exists().map_err(io_error)? {
        return Err(invalid(
            "HAR already exists. Choose a different destination.",
        ));
    }
    let details = inventory(&packed.har_path, false)?;
    fs::rename(packed.har_path, temp.join("package.har")).map_err(io_error)?;
    Ok((target, details))
}

// 0.7.0 reserves "latest" for the default, represented by no explicit tag.
fn explicit_tag(value: &str) -> Option<&str> {
    (value != ohpm_core::constants::LATEST).then_some(value)
}
fn destination(req: &ToolRequest) -> CoreResult<String> {
    let base = req.registry.as_deref().unwrap_or("").trim_end_matches('/');
    let host = base.strip_prefix("https://").unwrap_or("");
    if !regex::Regex::new(r"^[A-Za-z0-9][A-Za-z0-9.-]*(?::[0-9]{1,5})?(?:/[A-Za-z0-9_.~-]+)*$")
        .unwrap()
        .is_match(host)
        || host.split('/').any(|p| matches!(p, "." | ".."))
        || ohpm_core::package::validate::validate_tag(explicit_tag(&req.tag)).is_err()
    {
        return Err(invalid("Enter an explicit HTTPS publish registry and tag"));
    }
    Ok(format!("{base}/"))
}
pub(super) fn review(
    req: &ToolRequest,
    temp: &Path,
    hash: &mut Sha256,
) -> CoreResult<(PathBuf, Vec<String>)> {
    let registry = destination(req)?;
    let path = canonical(
        req.file
            .as_deref()
            .ok_or_else(|| invalid("Select a HAR to publish"))?,
    )?;
    if !path.extension().is_some_and(|s| s == "har") {
        return Err(invalid("Only a reviewed HAR may be published"));
    }
    let snapshot = temp.join("package.har");
    let mut file = checked_file(&path, LIMIT)?.take(LIMIT + 1);
    io::copy(
        &mut file,
        &mut fs::File::create(&snapshot).map_err(io_error)?,
    )
    .map_err(io_error)?;
    let mut details = inventory(&snapshot, true)?;
    let mut digest = Sha256::new();
    io::copy(
        &mut fs::File::open(snapshot).map_err(io_error)?,
        &mut digest,
    )
    .map_err(io_error)?;
    let digest = digest.finalize();
    hash.update(digest);
    details.insert(0, format!("{registry} · {}", req.tag));
    details.insert(2, format!("SHA-256 {digest:x}"));
    Ok((path, details))
}

pub(super) fn publish(runner: &BuildRunner, req: &ToolRequest, temp: &Path) -> CoreResult<String> {
    let registry = destination(req)?;
    let mut config = Config::new();
    // Never load publish destination, signing key, cache, or proxy from the checkout.
    config.load(temp, None).map_err(ohpm_error)?;
    config.set_cli("cache", path_string(temp)?);
    super::super::configure(&mut config, req.proxy.as_deref());
    let scoped = config.access_token(&registry, true);
    let key = format!("{}:_auth", ohpm_core::config::strip_protocol(&registry));
    if config.find(&key) != "user"
        || scoped.is_empty()
        || scoped != auth::configured_write_token(&config, &registry)
    {
        return Err(invalid(
            "Configure a write token for this exact registry in the user .ohpmrc",
        ));
    }
    let request = PublishRequest {
        file: path_string(&temp.join("package.har"))?.into(),
        tag: explicit_tag(&req.tag).map(str::to_owned),
        publish_registry: Some(registry),
        package_root: Some(temp.into()),
        timeout: Some(60_000),
        ..Default::default()
    };
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(io_error)?;
    let outcome = runtime.block_on(async {
        let client = RegistryClient::from_config(&config).map_err(ohpm_error)?;
        ohpm_core::publish::prepublish(&config, &request)
            .await
            .map_err(ohpm_error)?;
        check(runner)?;
        push_stream_line(&runner.stream_output, "[OHPM] publishing validated HAR");
        ohpm_core::publish::publish(&client, &config, &request)
            .await
            .map_err(ohpm_error)
    })?;
    if outcome.skipped || outcome.dry_run {
        return Err(invalid("No upload: publication skipped or already present"));
    }
    Ok(format!(
        "{}@{} · {} B",
        outcome.name, outcome.version, outcome.pkg_size
    ))
}

#[test]
fn latest_is_the_implicit_publish_tag_and_named_tags_are_checked_before_review() {
    use ohpm_core::package::validate::validate_tag;
    assert_eq!(explicit_tag("latest"), None);
    assert_eq!(explicit_tag("preview"), Some("preview"));
    for input in ["latest", "preview"] {
        validate_tag(explicit_tag(input)).unwrap();
    }
    for input in ["", "two words", "../tag"] {
        assert!(validate_tag(explicit_tag(input)).is_err());
    }
}
