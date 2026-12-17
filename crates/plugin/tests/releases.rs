//! End-to-end offline distribution using temporary signing keys only.
use open_deveco_plugin::{PluginHost, api::PluginService, package_digest};
use ring::{
    rand::SystemRandom,
    signature::{Ed25519KeyPair, KeyPair},
};
use std::{fmt::Write, fs, path::Path};

fn keypair() -> Ed25519KeyPair {
    let pkcs8 = Ed25519KeyPair::generate_pkcs8(&SystemRandom::new()).unwrap();
    Ed25519KeyPair::from_pkcs8(pkcs8.as_ref()).unwrap()
}

fn hex(bytes: &[u8]) -> String {
    let mut out = String::new();
    for byte in bytes {
        write!(&mut out, "{byte:02x}").unwrap();
    }
    out
}

fn config(dir: &Path, key: &Ed25519KeyPair) -> String {
    let path = toml::Value::String(dir.to_str().unwrap().into());
    let key = hex(key.public_key().as_ref());
    format!("[[sources]]\nid='example.sample'\ndirectory={path}\npublic_key='{key}'\n")
}

fn publish(dir: &Path, signer: &Ed25519KeyPair, version: &str, permissions: &str) {
    fs::write(dir.join("extension.toml"), format!(
        "id='example.sample'\nname='Sample'\nversion='{version}'\napi_version='1'\nschema_version=1\nthemes=['colors.json']\npermissions=[{permissions}]"
    )).unwrap();
    fs::write(
        dir.join("colors.json"),
        r#"{"id":"example.sample.theme","name":"Colors"}"#,
    )
    .unwrap();
    sign(dir, signer);
}

fn sign(dir: &Path, key: &Ed25519KeyPair) {
    let digest = package_digest(dir).unwrap();
    let signature = key.sign(digest.as_bytes());
    fs::write(dir.join("extension.sig"), hex(signature.as_ref()) + "\n").unwrap();
}

#[test]
fn only_the_inspected_release_can_be_installed_and_new_permissions_require_approval() {
    let source = tempfile::tempdir().unwrap();
    let profile = tempfile::tempdir().unwrap();
    let dir = source.path();
    let key = keypair();
    let config = config(dir, &key);
    let host = PluginHost::open_with_sources(profile.path().into(), config.as_bytes()).unwrap();
    publish(dir, &key, "1.0.0", "");
    assert!(host.install(dir).is_err());
    let first = host.available_updates().unwrap().remove(0);
    assert_eq!(first.installed_version, None);
    assert_eq!(first.digest, package_digest(dir).unwrap());

    fs::write(
        dir.join("colors.json"),
        r#"{"id":"example.sample.theme","name":"Other"}"#,
    )
    .unwrap();
    assert!(host.available_updates().unwrap_err().contains("signature"));
    assert!(host.install_release(&first).is_err());
    sign(dir, &key);
    assert!(host.install_release(&first).is_err());
    assert!(host.catalog().plugins.is_empty());

    let release = host.available_updates().unwrap().remove(0);
    host.install_release(&release).unwrap();
    assert!(host.catalog().plugins[0].signed);
    assert_eq!(host.catalog().themes[0].name, "Other");
    assert!(host.available_updates().unwrap().is_empty());
    assert!(host.install_release(&release).is_err());

    publish(dir, &key, "1.1.0", "'storage.private'");
    let mut update = host.available_updates().unwrap().remove(0);
    assert_eq!(update.installed_version.as_deref(), Some("1.0.0"));
    update.permissions.clear();
    assert!(host.install_release(&update).is_err());
    let release = host.available_updates().unwrap().remove(0);
    host.install_release(&release).unwrap();
    assert!(!host.catalog().plugins[0].enabled);
    assert!(host.catalog().themes.is_empty());
    host.set_enabled(&release.id, true).unwrap();
    assert_eq!(host.catalog().themes[0].name, "Colors");

    drop(host);
    drop(source);
    let offline = PluginHost::open(profile.path().into()).unwrap();
    assert!(offline.available_updates().unwrap().is_empty());
    assert!(offline.reload(&release.id).is_err());
    assert!(offline.catalog().plugins[0].signed);
    assert_eq!(offline.catalog().themes.len(), 1);
}

#[test]
fn pinned_reload_refuses_replacement_downgrade_and_changed_trust_roots() {
    let profile = tempfile::tempdir().unwrap();
    let source = tempfile::tempdir().unwrap();
    let dir = source.path();
    let key = keypair();
    let open = |directory: &Path, signer: &Ed25519KeyPair| {
        PluginHost::open_with_sources(profile.path().into(), config(directory, signer).as_bytes())
            .unwrap()
    };
    publish(dir, &key, "2.0.0", "");
    let host = open(dir, &key);
    let release = host.available_updates().unwrap().remove(0);
    host.install_release(&release).unwrap();
    host.reload(&release.id).unwrap();
    let generation = host.catalog().generation;
    for version in ["1.9.9", "2.0.0-beta.1", "2.0.0", "2.0.0+rebuild"] {
        publish(dir, &key, version, "'storage.private'");
        assert!(host.reload(&release.id).is_err(), "{version}");
        assert!(host.available_updates().is_err());
        assert_eq!(host.catalog().generation, generation);
    }

    let other = tempfile::tempdir().unwrap();
    publish(other.path(), &key, "3.0.0", "");
    let changed = open(other.path(), &key);
    assert!(changed.reload(&release.id).is_err());
    assert!(changed.available_updates().is_err());

    let other_key = keypair();
    publish(dir, &other_key, "3.0.0", "");
    assert!(host.reload(&release.id).is_err());
    let replaced_key = open(dir, &other_key);
    assert!(replaced_key.reload(&release.id).is_err());
    assert!(replaced_key.available_updates().is_err());

    publish(dir, &key, "3.0.0", "");
    host.reload(&release.id).unwrap();
    assert_eq!(host.catalog().plugins[0].version, "3.0.0");
}

#[test]
fn developer_installs_cannot_be_taken_over_by_configuring_a_source() {
    let profile = tempfile::tempdir().unwrap();
    let source = tempfile::tempdir().unwrap();
    let dir = source.path();
    let key = keypair();
    publish(dir, &key, "1.0.0", "");
    let local = PluginHost::open(profile.path().into()).unwrap();
    local.install(dir).unwrap();

    publish(dir, &key, "2.0.0", "");
    let bytes = config(dir, &key);
    let active = PluginHost::open_with_sources(profile.path().into(), bytes.as_bytes()).unwrap();
    let other = tempfile::tempdir().unwrap();
    let remote = PluginHost::open_with_sources(other.path().into(), bytes.as_bytes()).unwrap();
    let release = remote.available_updates().unwrap().remove(0);
    assert!(active.available_updates().unwrap().is_empty());
    assert!(active.install_release(&release).is_err());
    assert!(active.reload(&release.id).is_err());
    assert!(!active.catalog().plugins[0].signed);
    assert_eq!(active.catalog().plugins[0].version, "1.0.0");
}

#[test]
fn configuration_and_signature_must_match_the_exact_identity() {
    let profile = tempfile::tempdir().unwrap();
    let key = keypair();
    let source = tempfile::tempdir().unwrap();
    publish(source.path(), &key, "1.0.0", "");
    let open = |cfg: String| PluginHost::open_with_sources(profile.path().into(), cfg.as_bytes());
    let valid = config(source.path(), &key);
    assert!(open(config(Path::new("relative"), &key)).is_err());
    assert!(open(valid.repeat(2)).is_err());
    assert!(open(valid.replace("public_key='", "public_key='00")).is_err());
    assert!(open(valid.replace("example.sample", "example.*")).is_err());
    let different = open(valid.replace("example.sample", "example.other")).unwrap();
    assert!(different.available_updates().unwrap_err().contains("ID"));
    let host = open(valid).unwrap();
    fs::write(source.path().join("extension.sig"), "00").unwrap();
    assert!(host.available_updates().is_err());
    fs::remove_file(source.path().join("extension.sig")).unwrap();
    assert!(host.available_updates().is_err());
}

#[test]
fn restarting_offline_reverifies_the_persisted_signature() {
    let profile = tempfile::tempdir().unwrap();
    let source = tempfile::tempdir().unwrap();
    let key = keypair();
    publish(source.path(), &key, "1.0.0", "");
    let cfg = config(source.path(), &key);
    let host = PluginHost::open_with_sources(profile.path().into(), cfg.as_bytes()).unwrap();
    let release = host.available_updates().unwrap().remove(0);
    host.install_release(&release).unwrap();
    drop(host);
    drop(source);

    let file = profile.path().join("registry.json");
    let mut index: serde_json::Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    index["records"][&release.id]["pin"]["signature"] = serde_json::json!("00".repeat(64));
    fs::write(file, serde_json::to_vec(&index).unwrap()).unwrap();

    let reopened = PluginHost::open(profile.path().into()).unwrap();
    let catalog = reopened.catalog();
    let invalid = &catalog.plugins[0];
    assert!(invalid.signed && !invalid.enabled);
    assert!(invalid.error.as_deref().unwrap().contains("signature"));
    assert!(catalog.themes.is_empty());
    assert!(reopened.set_enabled(&release.id, true).is_err());
}
