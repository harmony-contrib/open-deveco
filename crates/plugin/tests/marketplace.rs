//! Real loopback HTTP, fresh signing keys, and data-only themes.
use open_deveco_plugin::{
    PluginHost,
    api::{PluginService, marketplace::*},
    package_digest,
};
use ring::{
    rand::SystemRandom,
    signature::{Ed25519KeyPair, KeyPair},
};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fmt::Write as _,
    fs,
    io::{BufRead, BufReader, Cursor, Write},
    net::{TcpListener, TcpStream},
    sync::{Arc, Mutex},
    thread,
    time::Duration,
};

fn hex(bytes: &[u8]) -> String {
    bytes.iter().fold(String::new(), |mut s, b| {
        write!(&mut s, "{b:02x}").unwrap();
        s
    })
}

#[derive(Default)]
struct ServerData {
    files: BTreeMap<String, Vec<u8>>,
    requests: usize,
}

struct Repository {
    url: String,
    key: Ed25519KeyPair,
    data: Arc<Mutex<ServerData>>,
    handle: Option<thread::JoinHandle<()>>,
}

impl Repository {
    fn new() -> Self {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let data = Arc::new(Mutex::new(ServerData::default()));
        let files = data.clone();
        let handle = thread::spawn(move || {
            for socket in listener.incoming() {
                let mut socket = socket.unwrap();
                socket
                    .set_read_timeout(Some(Duration::from_secs(3)))
                    .unwrap();
                let mut reader = BufReader::new(&socket);
                let mut line = String::new();
                if reader.read_line(&mut line).unwrap() == 0 {
                    break;
                }
                for header in reader.lines() {
                    if header.unwrap().is_empty() {
                        break;
                    }
                }
                let key = line.split_ascii_whitespace().nth(1).unwrap();
                let mut data = files.lock().unwrap();
                data.requests += 1;
                let Some(bytes) = data.files.get(key) else {
                    socket.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").unwrap();
                    continue;
                };
                write!(
                    socket,
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    bytes.len()
                )
                .unwrap();
                socket.write_all(bytes).unwrap();
            }
        });
        let bytes = Ed25519KeyPair::generate_pkcs8(&SystemRandom::new()).unwrap();
        let key = Ed25519KeyPair::from_pkcs8(bytes.as_ref()).unwrap();
        Self {
            key,
            url,
            data,
            handle: Some(handle),
        }
    }

    fn source(&self, id: &str) -> MarketplaceSource {
        MarketplaceSource {
            id: id.into(),
            index_url: format!("{}/index.json", self.url),
            public_key: hex(self.key.public_key().as_ref()),
        }
    }

    fn entry(&self, version: &str, extra: bool) -> MarketplaceRelease {
        self.archive(version, extra, true)
    }

    fn archive(&self, version: &str, extra: bool, signed: bool) -> MarketplaceRelease {
        let permissions = if extra { "'storage.private'" } else { "" };
        let text = format!(
            "id='demo.theme'\nname='Aqua'\nversion='{version}'\nschema_version=1\napi_version='1'\nthemes=['theme.json']\npermissions=[{permissions}]"
        );
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        fs::write(dir.join("extension.toml"), text).unwrap();
        fs::write(
            dir.join("theme.json"),
            r#"{"id":"demo.theme.aqua","name":"Aqua"}"#,
        )
        .unwrap();
        let digest = package_digest(dir).unwrap();
        fs::write(
            dir.join("extension.sig"),
            hex(self.key.sign(digest.as_bytes()).as_ref()),
        )
        .unwrap();
        let mut zip = zip::ZipWriter::new(Cursor::new(vec![]));
        for file in ["extension.toml", "theme.json", "extension.sig"] {
            if !signed && file == "extension.sig" {
                continue;
            }
            zip.start_file(file, zip::write::SimpleFileOptions::default())
                .unwrap();
            zip.write_all(&fs::read(dir.join(file)).unwrap()).unwrap();
        }
        let archive = zip.finish().unwrap().into_inner();
        let sha256 = hex(&Sha256::digest(&archive));
        let path = format!("/{version}.zip");
        self.data
            .lock()
            .unwrap()
            .files
            .insert(path.clone(), archive);
        MarketplaceRelease {
            id: "demo.theme".into(),
            name: "Aqua".into(),
            publisher: "Studio".into(),
            version: version.into(),
            api_version: "1".into(),
            category: "Themes".into(),
            description: "Dark blue".into(),
            license: "MIT".into(),
            url: format!("{}{path}", self.url),
            sha256,
            key_sha256: hex(&Sha256::digest(self.key.public_key().as_ref())),
            permissions: if extra {
                vec!["storage.private".into()]
            } else {
                vec![]
            },
            ..Default::default()
        }
    }

    fn publish(&self, revision: u64, entries: &[MarketplaceRelease]) {
        let bytes = serde_json::to_vec(
            &serde_json::json!({"schema_version":1,"revision":revision,"releases":entries}),
        )
        .unwrap();
        let sig = hex(self.key.sign(&bytes).as_ref());
        let mut data = self.data.lock().unwrap();
        data.files.insert("/index.json".into(), bytes);
        data.files
            .insert("/index.json.sig".into(), sig.into_bytes());
    }

    fn host(&self, tmp: &tempfile::TempDir) -> PluginHost {
        let host = PluginHost::open(tmp.path().into()).unwrap();
        host.configure_marketplace(MarketplaceSettings {
            sources: vec![self.source("demo")],
            ..Default::default()
        })
        .unwrap();
        host
    }
}

impl Drop for Repository {
    fn drop(&mut self) {
        let _ = TcpStream::connect(self.url.trim_start_matches("http://"));
        self.handle.take().unwrap().join().unwrap();
    }
}

fn list(host: &PluginHost) -> MarketplaceCatalog {
    host.refresh_marketplace(None).unwrap();
    host.marketplace(&MarketplaceQuery::default())
}

#[test]
fn signed_marketplace_updates_require_new_grants_and_can_roll_back_offline() {
    let repo = Repository::new();
    let tmp = tempfile::tempdir().unwrap();
    let host = repo.host(&tmp);
    let v1 = repo.entry("1.0.0", false);
    repo.publish(1, std::slice::from_ref(&v1));
    let entry = list(&host).entries.remove(0);
    let query = MarketplaceQuery {
        text: "BLue".into(),
        category: "Themes".into(),
        ..Default::default()
    };
    assert_eq!(
        host.marketplace(&query).entries,
        std::slice::from_ref(&entry)
    );
    host.install_marketplace(&entry, None).unwrap();
    assert_eq!(host.catalog().themes.len(), 1);
    let v2 = repo.entry("2.0.0", true);
    repo.publish(2, &[v1, v2]);
    let mut catalog = list(&host);
    assert!(catalog.updates[0].needs_approval);
    let entry = catalog.entries.remove(0);
    assert_eq!(entry.history.len(), 2);
    host.install_marketplace(&entry, None).unwrap();
    assert!(!host.catalog().plugins[0].authorized);
    assert!(host.catalog().themes.is_empty());
    let mut settings = host.marketplace_settings();
    settings.offline = true;
    host.configure_marketplace(settings).unwrap();
    let before = repo.data.lock().unwrap().requests;
    let offline = PluginHost::open(tmp.path().into()).unwrap();
    assert!(offline.refresh_marketplace(None).is_err());
    assert_eq!(
        offline
            .marketplace_installation("demo.theme")
            .unwrap()
            .rollback
            .as_deref(),
        Some("1.0.0")
    );
    offline.rollback_marketplace("demo.theme", "2.0.0").unwrap();
    assert_eq!(offline.catalog().plugins[0].version, "1.0.0");
    assert_eq!(repo.data.lock().unwrap().requests, before);
    offline.uninstall("demo.theme").unwrap();
    assert_eq!(
        fs::read_dir(tmp.path().join("packages")).unwrap().count(),
        0
    );
}

#[test]
fn withdrawal_revokes_active_permissions_and_rejects_replayed_indexes() {
    let repo = Repository::new();
    let tmp = tempfile::tempdir().unwrap();
    let host = repo.host(&tmp);
    let mut release = repo.entry("1.0.0", false);
    repo.publish(1, std::slice::from_ref(&release));
    let entry = list(&host).entries.remove(0);
    host.install_marketplace(&entry, None).unwrap();
    release.yanked = true;
    repo.publish(2, std::slice::from_ref(&release));
    assert!(!list(&host).entries[0].installable);
    assert!(host.catalog().themes.is_empty());
    assert!(host.set_enabled("demo.theme", true).is_err());
    let reopened = PluginHost::open(tmp.path().into()).unwrap();
    assert!(
        reopened
            .marketplace_installation("demo.theme")
            .unwrap()
            .yanked
    );
    release.yanked = false;
    repo.publish(1, &[release]);
    assert!(!list(&reopened).available);
    assert!(reopened.set_enabled("demo.theme", true).is_err());
}

#[test]
fn marketplace_rejects_bad_signatures_packages_and_stale_previews() {
    let repo = Repository::new();
    let tmp = tempfile::tempdir().unwrap();
    let host = repo.host(&tmp);
    let mut entry = repo.entry("1.0.0", false);
    repo.publish(1, std::slice::from_ref(&entry));
    let old = list(&host).entries.remove(0);
    repo.data
        .lock()
        .unwrap()
        .files
        .get_mut("/1.0.0.zip")
        .unwrap()
        .push(0);
    assert!(
        host.install_marketplace(&old, None)
            .unwrap_err()
            .contains("SHA-256")
    );
    repo.data
        .lock()
        .unwrap()
        .files
        .insert("/index.json.sig".into(), vec![b'0'; 128]);
    assert!(!list(&host).available);
    entry.permissions.push("storage.private".into());
    repo.publish(2, &[entry]);
    assert!(list(&host).available);
    assert!(host.install_marketplace(&old, None).is_err());
    assert!(host.catalog().plugins.is_empty());
}

#[test]
fn a_trusted_index_cannot_install_an_unsigned_zip() {
    let repo = Repository::new();
    let tmp = tempfile::tempdir().unwrap();
    let host = repo.host(&tmp);
    repo.publish(1, &[repo.archive("1.0.0", false, false)]);
    let item = list(&host).entries.remove(0);
    assert!(host.install_marketplace(&item, None).is_err());
    assert!(host.catalog().plugins.is_empty());
}

#[test]
fn linked_windows_apply_a_withdrawal_without_losing_their_workspace() {
    let repo = Repository::new();
    let tmp = tempfile::tempdir().unwrap();
    let a = Arc::new(repo.host(&tmp));
    let b = Arc::new(PluginHost::open(tmp.path().into()).unwrap());
    a.link_windows();
    b.link_windows();
    let project = tempfile::tempdir().unwrap();
    b.set_workspace(Some(project.path()));
    let mut row = repo.entry("1.0.0", false);
    repo.publish(1, std::slice::from_ref(&row));
    let entry = list(&a).entries.remove(0);
    a.install_marketplace(&entry, None).unwrap();
    assert!(b.catalog().plugins[0].enabled);
    row.yanked = true;
    repo.publish(2, &[row]);
    list(&a);
    assert!(!b.catalog().plugins[0].enabled);
    assert!(b.catalog().workspace_active);
    assert!(!a.catalog().workspace_active);
    assert!(b.set_enabled("demo.theme", true).is_err());
}

#[test]
fn competing_repositories_cannot_replace_pinned_plugins_and_incompatible_versions_are_filtered() {
    let a = Repository::new();
    let b = Repository::new();
    let tmp = tempfile::tempdir().unwrap();
    let host = a.host(&tmp);
    let mut incompatible = a.entry("2.0.0", false);
    incompatible.api_version = ">99".into();
    a.publish(1, &[incompatible]);
    b.publish(1, &[b.entry("1.0.0", false)]);
    let mut settings = host.marketplace_settings();
    settings.sources.push(b.source("second"));
    host.configure_marketplace(settings).unwrap();
    let catalog = list(&host);
    assert_eq!(catalog.entries.len(), 2);
    assert!(catalog.entries.iter().all(|e| e.conflict));
    let query = MarketplaceQuery {
        compatible_only: true,
        ..Default::default()
    };
    let entry = host.marketplace(&query).entries.remove(0);
    assert_eq!(entry.source, "second");
    host.install_marketplace(&entry, None).unwrap();
    a.publish(2, &[a.entry("1.0.0", false)]);
    let catalog = list(&host);
    let owner = catalog
        .entries
        .iter()
        .find(|e| e.source == "second")
        .unwrap();
    assert_eq!(owner.installed.as_deref(), Some("1.0.0"));
    assert!(owner.conflicting_source.is_none());
    let other = catalog.entries.iter().find(|e| e.source == "demo").unwrap();
    assert!(other.conflict && !other.installable);
    assert_eq!(other.installed, None);
    assert_eq!(other.conflicting_source.as_deref(), Some("second"));

    a.publish(3, &[a.entry("3.0.0", false)]);
    assert!(list(&host).updates.is_empty());
    let filtered = host.marketplace(&MarketplaceQuery {
        source: "demo".into(),
        ..Default::default()
    });
    assert_eq!(filtered.entries.len(), 1);
    let other = &filtered.entries[0];
    assert!(other.conflict && !other.installable);
    assert_eq!(other.installed, None);
    assert_eq!(other.conflicting_source.as_deref(), Some("second"));
}

#[test]
fn approval_only_matches_the_update_from_the_installed_source() {
    let primary = Repository::new();
    let other = Repository::new();
    let tmp = tempfile::tempdir().unwrap();
    let host = primary.host(&tmp);
    primary.publish(1, &[primary.entry("1.0.0", false)]);
    host.install_marketplace(&list(&host).entries.remove(0), None)
        .unwrap();
    let mut settings = host.marketplace_settings();
    settings.sources.push(other.source("community"));
    host.configure_marketplace(settings).unwrap();
    primary.publish(2, &[primary.entry("2.0.0", true)]);
    other.publish(1, &[other.entry("2.0.0", false)]);
    let catalog = list(&host);
    let [update] = catalog.updates.as_slice() else {
        panic!("one upgrade expected")
    };
    assert!(update.needs_approval);
    assert_eq!(update.source, "demo");
    let mut candidate = catalog
        .entries
        .iter()
        .find(|e| e.source == "demo")
        .unwrap()
        .clone();
    assert!(update.applies_to(&candidate));
    candidate.release.version = "3.0.0".into();
    assert!(!update.applies_to(&candidate));
    candidate.release.version = "2.0.0".into();
    candidate.source = "community".into();
    assert!(!update.applies_to(&candidate));
    let result = host.marketplace(&MarketplaceQuery {
        source: "community".into(),
        ..Default::default()
    });
    assert_eq!(result.entries.len(), 1);
    assert!(
        !result
            .updates
            .iter()
            .any(|u| u.applies_to(&result.entries[0]))
    );
}

#[test]
fn checking_a_repository_is_offline_and_saving_rechecks_the_input() {
    use MarketplaceSourceError::*;
    let tmp = tempfile::tempdir().unwrap();
    let host = PluginHost::open(tmp.path().into()).unwrap();
    let repo = Repository::new();
    let source = repo.source("team.tools");
    let before = host.marketplace_settings();
    assert_eq!(host.validate_marketplace_source(&source), Ok(()));
    let mut bad_url = source.clone();
    bad_url.index_url.push_str("?token=secret");
    let mut bad_key = source.clone();
    bad_key.public_key.replace_range(..1, "g");
    for (bad, error) in [
        (repo.source("team..tools"), InvalidId),
        (repo.source("official"), DuplicateId),
        (bad_url, InvalidUrl),
        (bad_key, InvalidKey),
    ] {
        assert_eq!(host.validate_marketplace_source(&bad), Err(error));
        let mut settings = before.clone();
        settings.sources.push(bad);
        assert!(host.configure_marketplace(settings).is_err());
        assert_eq!(host.marketplace_settings(), before);
    }
    let mut settings = before;
    settings.sources.push(source.clone());
    host.configure_marketplace(settings).unwrap();
    assert_eq!(host.validate_marketplace_source(&source), Err(DuplicateId));
    assert_eq!(repo.data.lock().unwrap().requests, 0);
}

#[test]
fn a_removed_repository_can_only_be_readded_with_its_pinned_identity() {
    let repo = Repository::new();
    let tmp = tempfile::tempdir().unwrap();
    let host = repo.host(&tmp);
    repo.publish(1, &[repo.entry("1.0.0", false)]);
    let entry = list(&host).entries.remove(0);
    host.install_marketplace(&entry, None).unwrap();
    host.configure_marketplace(MarketplaceSettings::default())
        .unwrap();
    let mut source = repo.source("demo");
    assert_eq!(host.validate_marketplace_source(&source), Ok(()));
    source.index_url = "https://plugins.example.org/index.json".into();
    assert_eq!(
        host.validate_marketplace_source(&source),
        Err(MarketplaceSourceError::Pinned)
    );
    assert!(
        host.configure_marketplace(MarketplaceSettings {
            sources: vec![source],
            ..Default::default()
        })
        .is_err()
    );
}
