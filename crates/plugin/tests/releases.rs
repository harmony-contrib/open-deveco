//! End-to-end offline distribution using temporary signing keys only.
use open_deveco_plugin::{
    PluginHost,
    api::{
        PluginService,
        marketplace::{MarketplaceSettings, MarketplaceSource},
    },
    package_digest,
};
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

fn local_package(dir: &Path, id: &str) {
    fs::write(
        dir.join("extension.toml"),
        format!(
            "id='{id}'\nname='Local'\nversion='1.0.0'\napi_version='1'\nschema_version=1\nthemes=['colors.json']"
        ),
    )
    .unwrap();
    fs::write(
        dir.join("colors.json"),
        format!(r#"{{"id":"{id}.theme","name":"Colors"}}"#),
    )
    .unwrap();
}

fn source_config(dir: &Path, id: &str, key: &Ed25519KeyPair) -> String {
    let path = toml::Value::String(dir.to_str().unwrap().into());
    let key = hex(key.public_key().as_ref());
    format!("[[sources]]\nid='{id}'\ndirectory={path}\npublic_key='{key}'\n")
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
    let relative = open(config(Path::new("relative"), &key)).unwrap();
    let status = relative.source_status();
    assert_eq!(status.valid_sources, 0);
    assert!(status.issues[0].message.contains("absolute path"));
    let duplicate = open(valid.repeat(2)).unwrap();
    let status = duplicate.source_status();
    assert_eq!(status.valid_sources, 1);
    assert!(status.issues[0].message.contains("Duplicate"));
    let short_key = open(valid.replace("public_key='", "public_key='00")).unwrap();
    assert_eq!(short_key.source_status().valid_sources, 0);
    assert!(
        short_key.source_status().issues[0]
            .message
            .contains("public_key")
    );
    let bad_id = open(valid.replace("example.sample", "example.*")).unwrap();
    assert_eq!(bad_id.source_status().valid_sources, 0);
    assert!(
        bad_id.source_status().issues[0]
            .message
            .contains("source ID")
    );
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

#[test]
fn invalid_source_entries_are_isolated_and_host_state_stays_available() {
    let profile = tempfile::tempdir().unwrap();
    let source = tempfile::tempdir().unwrap();
    let local = tempfile::tempdir().unwrap();
    let other_local = tempfile::tempdir().unwrap();
    let reserved_local = tempfile::tempdir().unwrap();
    let key = keypair();
    publish(source.path(), &key, "1.0.0", "");
    local_package(local.path(), "example.local");
    local_package(other_local.path(), "example.other");
    local_package(reserved_local.path(), "example.reserved");
    let builtin = include_str!("../../../plugins/arkts/extension.toml");
    let community = MarketplaceSource {
        id: "community".into(),
        index_url: "https://plugins.example.org/index.json".into(),
        public_key: hex(key.public_key().as_ref()),
    };

    let base = PluginHost::open(profile.path().into())
        .unwrap()
        .with_builtin_languages(&[builtin])
        .unwrap();
    base.install(local.path()).unwrap();
    base.configure_marketplace(MarketplaceSettings {
        sources: vec![community.clone()],
        automatic: true,
        offline: true,
        ..Default::default()
    })
    .unwrap();
    drop(base);

    let config_dir = tempfile::tempdir().unwrap();
    let config_path = config_dir.path().join("plugin-sources.toml");
    let valid = source_config(source.path(), "example.sample", &key);
    let missing_dir = toml::Value::String(source.path().to_str().unwrap().into());
    fs::write(
        &config_path,
        format!(
            "{valid}\n\
             [[sources]]\nid='example.missing'\ndirectory={missing_dir}\n\n\
             {valid}\n\
             [[sources]]\nid='example.reserved'\ndirectory={missing_dir}\npublic_key='zz'\n",
        ),
    )
    .unwrap();

    let host = PluginHost::open_with_source_file(profile.path().into(), &config_path)
        .unwrap()
        .with_builtin_languages(&[builtin])
        .unwrap();
    let status = host.source_status();
    assert!(status.available);
    assert!(status.configured);
    assert_eq!(status.config_path.as_deref(), Some(config_path.as_path()));
    assert!(status.file_error.is_none());
    assert_eq!(status.valid_sources, 1);
    assert_eq!(status.issues.len(), 3);
    assert!(
        status
            .issues
            .iter()
            .any(|issue| issue.source.as_deref() == Some("example.missing")
                && issue.message.contains("missing field `public_key`"))
    );
    assert!(
        status
            .issues
            .iter()
            .any(|issue| issue.source.as_deref() == Some("example.sample")
                && issue.message.contains("Duplicate"))
    );
    assert!(
        status
            .issues
            .iter()
            .any(|issue| issue.source.as_deref() == Some("example.reserved")
                && issue.message.contains("public_key"))
    );

    let catalog = host.catalog();
    let ids = catalog
        .plugins
        .iter()
        .map(|plugin| plugin.id.as_str())
        .collect::<Vec<_>>();
    assert!(ids.contains(&"open-deveco.arkts"));
    assert!(ids.contains(&"example.local"));
    let settings = host.marketplace_settings();
    assert!(settings.sources.iter().any(|item| item == &community));
    assert!(settings.automatic && settings.offline);

    let release = host.available_updates().unwrap().remove(0);
    assert_eq!(release.id, "example.sample");
    assert!(
        host.install(reserved_local.path())
            .unwrap_err()
            .contains("requires a signed release")
    );
    host.install(other_local.path()).unwrap();
    assert!(
        host.catalog()
            .plugins
            .iter()
            .any(|plugin| plugin.id == "example.other")
    );

    fs::write(
        &config_path,
        source_config(source.path(), "example.sample", &key),
    )
    .unwrap();
    let fixed = PluginHost::open_with_source_file(profile.path().into(), &config_path)
        .unwrap()
        .with_builtin_languages(&[builtin])
        .unwrap();
    let status = fixed.source_status();
    assert_eq!(status.valid_sources, 1);
    assert!(!status.has_errors());
    assert_eq!(fixed.available_updates().unwrap()[0].id, "example.sample");
    assert!(
        fixed
            .catalog()
            .plugins
            .iter()
            .any(|plugin| plugin.id == "example.other")
    );
}

#[test]
fn malformed_source_file_reports_path_without_disabling_management() {
    let profile = tempfile::tempdir().unwrap();
    let local = tempfile::tempdir().unwrap();
    let other_local = tempfile::tempdir().unwrap();
    local_package(local.path(), "example.local");
    local_package(other_local.path(), "example.other");
    let builtin = include_str!("../../../plugins/arkts/extension.toml");
    let base = PluginHost::open(profile.path().into())
        .unwrap()
        .with_builtin_languages(&[builtin])
        .unwrap();
    base.install(local.path()).unwrap();
    drop(base);

    let config_dir = tempfile::tempdir().unwrap();
    let config_path = config_dir.path().join("plugin-sources.toml");
    fs::write(&config_path, "[[sources]]\nid = \"broken\"\ndirectory = ").unwrap();
    let host = PluginHost::open_with_source_file(profile.path().into(), &config_path)
        .unwrap()
        .with_builtin_languages(&[builtin])
        .unwrap();
    let status = host.source_status();
    assert!(status.available && status.configured);
    assert_eq!(status.config_path.as_deref(), Some(config_path.as_path()));
    assert_eq!(status.valid_sources, 0);
    assert!(status.issues.is_empty());
    assert!(
        status
            .file_error
            .as_deref()
            .unwrap()
            .contains("Invalid TOML")
    );
    assert!(
        host.catalog()
            .plugins
            .iter()
            .any(|plugin| plugin.id == "open-deveco.arkts")
    );
    assert!(
        host.catalog()
            .plugins
            .iter()
            .any(|plugin| plugin.id == "example.local")
    );
    assert!(host.available_updates().unwrap().is_empty());
    host.install(other_local.path()).unwrap();
    assert!(
        host.catalog()
            .plugins
            .iter()
            .any(|plugin| plugin.id == "example.other")
    );

    let missing_path = config_dir.path().join("absent.toml");
    let unconfigured = PluginHost::open_with_source_file(profile.path().into(), &missing_path)
        .unwrap()
        .with_builtin_languages(&[builtin])
        .unwrap();
    let status = unconfigured.source_status();
    assert!(status.available && !status.configured);
    assert_eq!(status.config_path.as_deref(), Some(missing_path.as_path()));
    assert!(!status.has_errors());
    assert_eq!(status.valid_sources, 0);
}
