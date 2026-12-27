//! Offline integration tests for Zed registry discovery, bounded .tar.gz unpacking,
//! GitHub URL normalization/installation, and in-place local dev extensions.
use open_deveco_core::plugin::PluginService;
use open_deveco_core::plugin::marketplace::{
    ArchiveFormat, GITHUB_SOURCE_ID, MarketplaceEntry, MarketplaceQuery, MarketplaceRelease,
    MarketplaceSettings, MarketplaceSort, MarketplaceSourceKind, MarketplaceTrustTier,
    ZED_OFFICIAL_REGISTRY_ID, ZedRegistrySource,
};
use open_deveco_plugin::PluginHost;
use std::collections::BTreeMap;
use std::fs;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};
use std::thread;

#[derive(Default)]
struct ServerData {
    routes: BTreeMap<String, MockResponse>,
    seen_targets: Vec<String>,
}

#[derive(Clone)]
enum MockResponse {
    Json(Vec<u8>),
    Bytes(Vec<u8>),
    Redirect { status: u16, location: String },
}

struct MockHttpServer {
    base_url: String,
    data: Arc<Mutex<ServerData>>,
    handle: Option<thread::JoinHandle<()>>,
}

impl MockHttpServer {
    fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let data = Arc::new(Mutex::new(ServerData::default()));
        let shared = Arc::clone(&data);
        let handle = thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let mut stream = stream;
                let mut buf = [0u8; 4096];
                let n = stream.read(&mut buf).unwrap_or(0);
                if n == 0 {
                    continue;
                }
                let req = String::from_utf8_lossy(&buf[..n]);
                let target = req
                    .lines()
                    .next()
                    .and_then(|line| line.split_whitespace().nth(1))
                    .unwrap_or("/")
                    .to_owned();
                if target == "/__shutdown" {
                    let _ = stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n");
                    break;
                }
                let mut guard = shared.lock().unwrap();
                guard.seen_targets.push(target.clone());
                let resp = guard.routes.get(&target).cloned();
                drop(guard);
                match resp {
                    Some(MockResponse::Json(body)) => {
                        let head = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            body.len()
                        );
                        let _ = stream.write_all(head.as_bytes());
                        let _ = stream.write_all(&body);
                    }
                    Some(MockResponse::Bytes(body)) => {
                        let head = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            body.len()
                        );
                        let _ = stream.write_all(head.as_bytes());
                        let _ = stream.write_all(&body);
                    }
                    Some(MockResponse::Redirect { status, location }) => {
                        let reason = if status == 307 {
                            "Temporary Redirect"
                        } else {
                            "Found"
                        };
                        let head = format!(
                            "HTTP/1.1 {status} {reason}\r\nLocation: {location}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                        );
                        let _ = stream.write_all(head.as_bytes());
                    }
                    None => {
                        let _ = stream.write_all(
                            b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                        );
                    }
                }
            }
        });
        Self {
            base_url: format!("http://{addr}"),
            data,
            handle: Some(handle),
        }
    }

    fn set_route(&self, path: &str, response: MockResponse) {
        self.data
            .lock()
            .unwrap()
            .routes
            .insert(path.to_owned(), response);
    }

    fn seen_targets(&self) -> Vec<String> {
        self.data.lock().unwrap().seen_targets.clone()
    }
}

impl Drop for MockHttpServer {
    fn drop(&mut self) {
        if let Ok(mut stream) =
            std::net::TcpStream::connect(self.base_url.trim_start_matches("http://"))
        {
            let _ = stream.write_all(b"GET /__shutdown HTTP/1.1\r\nHost: localhost\r\n\r\n");
        }
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

fn build_tar_gz(files: &[(&str, &[u8])]) -> Vec<u8> {
    let mut tar = tar::Builder::new(Vec::new());
    for &(path, bytes) in files {
        let mut header = tar::Header::new_gnu();
        header.set_entry_type(tar::EntryType::Regular);
        header.set_size(bytes.len() as u64);
        header.set_mode(0o644);
        header.set_cksum();
        tar.append_data(&mut header, path, bytes).unwrap();
    }
    let tar_bytes = tar.into_inner().unwrap();
    let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    gz.write_all(&tar_bytes).unwrap();
    gz.finish().unwrap()
}

#[test]
fn fresh_profile_enables_official_zed_registry_by_default() {
    let profile = tempfile::tempdir().unwrap();
    let host = PluginHost::open(profile.path().into()).unwrap();
    let settings = host.marketplace_settings();
    assert_eq!(settings.zed_registries.len(), 1);
    assert_eq!(settings.zed_registries[0].id, ZED_OFFICIAL_REGISTRY_ID);
    assert!(settings.zed_registries[0].enabled);
}

#[test]
fn zed_registry_queries_redirects_across_cdn_installs_tar_gz_and_persists_without_sig() {
    let api = MockHttpServer::start();
    let cdn = MockHttpServer::start();

    let v1_tar = build_tar_gz(&[
        (
            "zed-toml-0.2.0/extension.toml",
            b"id = \"zed.toml\"\nname = \"TOML\"\nversion = \"0.2.0\"\nauthors = [\"Zed Industries\"]\n",
        ),
        (
            "zed-toml-0.2.0/themes/toml.json",
            br#"{"name":"TOML Theme","themes":[{"name":"TOML Dark","appearance":"dark","style":{}}]}"#,
        ),
    ]);
    let v2_tar = build_tar_gz(&[
        (
            "zed-toml-0.3.0/extension.toml",
            b"id = \"zed.toml\"\nname = \"TOML\"\nversion = \"0.3.0\"\nauthors = [\"Zed Industries\"]\n",
        ),
        (
            "zed-toml-0.3.0/themes/toml.json",
            br#"{"name":"TOML Theme","themes":[{"name":"TOML Dark","appearance":"dark","style":{}}]}"#,
        ),
    ]);

    let svg_icon = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><rect width="16" height="16"/></svg>"#.to_vec();
    cdn.set_route("/cdn/zed-toml-0.2.0.tar.gz", MockResponse::Bytes(v1_tar));
    cdn.set_route("/cdn/zed-toml-0.3.0.tar.gz", MockResponse::Bytes(v2_tar));
    cdn.set_route("/icons/toml.svg", MockResponse::Bytes(svg_icon.clone()));

    let index_v1 = serde_json::json!({
        "data": [
            {
                "id": "zed.toml",
                "name": "TOML",
                "version": "0.2.0",
                "schema_version": 1,
                "authors": ["Zed Industries"],
                "description": "TOML support & theme",
                "repository": "https://github.com/zed-extensions/toml",
                "download_count": 42000,
                "provides": ["themes"],
                "published_at": "2025-05-01T10:00:00Z",
                "icon_url": format!("{}/icons/toml.svg", cdn.base_url),
                "readme": "# TOML\nSyntax & theme",
                "dependencies": [{ "id": "zed.core-helper", "version": "1.0.0" }]
            },
            {
                "id": "zed.future",
                "name": "Too New",
                "version": "9.0.0",
                "schema_version": 99
            }
        ]
    });
    api.set_route(
        "/extensions?max_schema_version=1",
        MockResponse::Json(serde_json::to_vec(&index_v1).unwrap()),
    );
    api.set_route(
        "/extensions/zed.toml/0.2.0/download",
        MockResponse::Redirect {
            status: 307,
            location: format!("{}/cdn/zed-toml-0.2.0.tar.gz", cdn.base_url),
        },
    );

    let profile = tempfile::tempdir().unwrap();
    let host = PluginHost::open(profile.path().into()).unwrap();
    host.configure_marketplace(MarketplaceSettings {
        zed_registries: vec![ZedRegistrySource {
            id: ZED_OFFICIAL_REGISTRY_ID.into(),
            api_url: format!("{}/extensions", api.base_url),
            enabled: true,
        }],
        ..Default::default()
    })
    .unwrap();
    host.refresh_marketplace(None).unwrap();

    let catalog = host.marketplace(&MarketplaceQuery {
        sort: MarketplaceSort::Downloads,
        ..Default::default()
    });
    assert!(catalog.available);
    assert_eq!(catalog.entries.len(), 2);
    let toml_entry = catalog
        .entries
        .iter()
        .find(|e| e.release.id == "zed.toml")
        .unwrap()
        .clone();
    assert_eq!(toml_entry.source_kind, MarketplaceSourceKind::ZedRegistry);
    assert_eq!(
        toml_entry.trust_tier,
        MarketplaceTrustTier::ZedCommunityRegistry
    );
    assert_eq!(toml_entry.archive_format, ArchiveFormat::TarGz);
    assert_eq!(toml_entry.downloads, Some(42_000));
    assert_eq!(toml_entry.readme.as_deref(), Some("# TOML\nSyntax & theme"));
    assert_eq!(toml_entry.dependencies.len(), 1);
    assert!(toml_entry.installable);

    let future_entry = catalog
        .entries
        .iter()
        .find(|e| e.release.id == "zed.future")
        .unwrap();
    assert!(!future_entry.compatible);
    assert!(!future_entry.installable);

    let fetched_icon = host.marketplace_icon(&toml_entry, None).unwrap();
    assert_eq!(fetched_icon, svg_icon);

    host.install_marketplace(&toml_entry, None).unwrap();
    let install = host.marketplace_installation("zed.toml").unwrap();
    assert_eq!(install.version, "0.2.0");
    assert_eq!(install.source_kind, MarketplaceSourceKind::ZedRegistry);
    assert_eq!(
        install.trust_tier,
        MarketplaceTrustTier::ZedCommunityRegistry
    );

    // Restart PluginHost cleanly without any extension.sig.
    drop(host);
    let reopened = PluginHost::open(profile.path().into()).unwrap();
    assert!(
        reopened
            .catalog()
            .plugins
            .iter()
            .any(|p| p.id == "zed.toml" && p.version == "0.2.0")
    );
    assert!(
        reopened
            .catalog()
            .themes
            .iter()
            .any(|t| t.plugin_id == "zed.toml")
    );

    // Serve 0.3.0 and check UpdateAvailable + upgrade.
    let index_v2 = serde_json::json!({
        "data": [{
            "id": "zed.toml",
            "name": "TOML",
            "version": "0.3.0",
            "schema_version": 1,
            "authors": ["Zed Industries"],
            "download_count": 43000,
            "provides": ["themes"]
        }]
    });
    api.set_route(
        "/extensions?max_schema_version=1",
        MockResponse::Json(serde_json::to_vec(&index_v2).unwrap()),
    );
    api.set_route(
        "/extensions/zed.toml/0.3.0/download",
        MockResponse::Redirect {
            status: 302,
            location: format!("{}/cdn/zed-toml-0.3.0.tar.gz", cdn.base_url),
        },
    );
    reopened.refresh_marketplace(None).unwrap();
    let refreshed = reopened.marketplace(&MarketplaceQuery::default());
    assert_eq!(refreshed.updates.len(), 1);
    assert_eq!(refreshed.updates[0].version, "0.3.0");
    let updated_entry = refreshed.entries[0].clone();
    assert!(refreshed.updates[0].applies_to(&updated_entry));
    reopened.install_marketplace(&updated_entry, None).unwrap();
    assert_eq!(
        reopened
            .marketplace_installation("zed.toml")
            .unwrap()
            .version,
        "0.3.0"
    );
    assert!(
        api.seen_targets()
            .iter()
            .any(|t| t == "/extensions?max_schema_version=1")
    );
}

#[test]
fn zed_registry_rejects_non_allowlisted_redirect_host() {
    let api = MockHttpServer::start();
    let index = serde_json::json!({
        "data": [{
            "id": "zed.evil",
            "name": "Evil Redirect",
            "version": "0.1.0",
            "schema_version": 1
        }]
    });
    api.set_route(
        "/extensions?max_schema_version=1",
        MockResponse::Json(serde_json::to_vec(&index).unwrap()),
    );
    api.set_route(
        "/extensions/zed.evil/0.1.0/download",
        MockResponse::Redirect {
            status: 302,
            location: "https://untrusted.example.com/evil.tar.gz".into(),
        },
    );

    let profile = tempfile::tempdir().unwrap();
    let host = PluginHost::open(profile.path().into()).unwrap();
    host.configure_marketplace(MarketplaceSettings {
        zed_registries: vec![ZedRegistrySource {
            id: ZED_OFFICIAL_REGISTRY_ID.into(),
            api_url: format!("{}/extensions", api.base_url),
            enabled: true,
        }],
        ..Default::default()
    })
    .unwrap();
    host.refresh_marketplace(None).unwrap();
    let entry = host.marketplace(&MarketplaceQuery::default()).entries[0].clone();
    let err = host.install_marketplace(&entry, None).unwrap_err();
    assert!(
        err.contains("Disallowed Zed registry download/icon host"),
        "unexpected error: {err}"
    );
}

#[test]
fn zed_registry_rejects_foreign_catalog_download_and_icon_urls_and_github_rejects_s3_bucket() {
    let api = MockHttpServer::start();
    let index = serde_json::json!({
        "data": [{
            "id": "zed.foreign",
            "name": "Foreign Host",
            "version": "0.1.0",
            "schema_version": 1,
            "download_url": "https://evil-bucket.s3.amazonaws.com/foreign.tar.gz",
            "icon_url": "https://evil.example.org/icon.png"
        }]
    });
    api.set_route(
        "/extensions?max_schema_version=1",
        MockResponse::Json(serde_json::to_vec(&index).unwrap()),
    );

    let profile = tempfile::tempdir().unwrap();
    let host = PluginHost::open(profile.path().into()).unwrap();
    host.configure_marketplace(MarketplaceSettings {
        zed_registries: vec![ZedRegistrySource {
            id: ZED_OFFICIAL_REGISTRY_ID.into(),
            api_url: format!("{}/extensions", api.base_url),
            enabled: true,
        }],
        ..Default::default()
    })
    .unwrap();
    host.refresh_marketplace(None).unwrap();
    let entry = host.marketplace(&MarketplaceQuery::default()).entries[0].clone();
    assert!(!entry.compatible);
    assert!(!entry.installable);
    assert!(entry.icon_url.is_none());
    assert!(host.install_marketplace(&entry, None).is_err());

    let mut tampered_icon = entry;
    tampered_icon.icon_url = Some("https://evil.example.org/icon.png".into());
    assert!(host.marketplace_icon(&tampered_icon, None).is_err());

    for bad_gh_url in [
        "https://my-bucket.s3.amazonaws.com/ext.tar.gz",
        "https://storage.googleapis.com/my-bucket/ext.tar.gz",
        "https://evil.example.com/owner/repo",
        "http://github.com/owner/repo",
    ] {
        let gh_entry = MarketplaceEntry {
            source: GITHUB_SOURCE_ID.into(),
            source_kind: MarketplaceSourceKind::GitHubArchive,
            trust_tier: MarketplaceTrustTier::GitHubArchive,
            release: MarketplaceRelease {
                url: bad_gh_url.into(),
                ..Default::default()
            },
            ..Default::default()
        };
        assert!(
            host.install_marketplace(&gh_entry, None).is_err(),
            "expected rejection for {bad_gh_url}"
        );
    }
}

#[test]
fn github_archive_and_local_dev_extensions_install_with_proper_trust_and_in_place_reload() {
    let server = MockHttpServer::start();
    let gh_tar = build_tar_gz(&[
        (
            "demo-theme-HEAD/extension.toml",
            b"id = \"gh.demo\"\nname = \"GH Demo\"\nversion = \"1.0.0\"\nauthors = [\"Octocat\"]\n",
        ),
        (
            "demo-theme-HEAD/themes/demo.json",
            br#"{"name":"GH","themes":[{"name":"GH Dark","appearance":"dark","style":{}}]}"#,
        ),
    ]);
    server.set_route(
        "/octocat/demo-theme/archive/HEAD.tar.gz",
        MockResponse::Bytes(gh_tar),
    );

    let profile = tempfile::tempdir().unwrap();
    let host = PluginHost::open(profile.path().into()).unwrap();
    let gh_entry = MarketplaceEntry {
        source: GITHUB_SOURCE_ID.into(),
        source_kind: MarketplaceSourceKind::GitHubArchive,
        trust_tier: MarketplaceTrustTier::GitHubArchive,
        release: MarketplaceRelease {
            url: format!("{}/octocat/demo-theme", server.base_url),
            ..Default::default()
        },
        ..Default::default()
    };
    host.install_marketplace(&gh_entry, None).unwrap();
    let gh_install = host.marketplace_installation("gh.demo").unwrap();
    assert_eq!(gh_install.source_kind, MarketplaceSourceKind::GitHubArchive);
    assert_eq!(gh_install.trust_tier, MarketplaceTrustTier::GitHubArchive);
    assert_eq!(gh_install.version, "1.0.0");

    // Local dev extension: install without copying over source folder & verify reload picks up edits.
    let dev_dir = tempfile::tempdir().unwrap();
    fs::write(
        dev_dir.path().join("extension.toml"),
        "id = \"dev.rust-ext\"\nname = \"Dev Rust\"\nversion = \"0.1.0\"\nauthors = [\"Me\"]\n\n[lib]\nkind = \"Rust\"\n",
    )
    .unwrap();
    fs::write(
        dev_dir.path().join("Cargo.toml"),
        "[package]\nname = \"dev-rust-ext\"\nversion = \"0.1.0\"\n",
    )
    .unwrap();
    let wasm = wat::parse_str(r#"(component (import "zed:extension/platform@0.1.0" (instance)))"#)
        .unwrap();
    let release_dir = dev_dir.path().join("target/wasm32-wasip2/release");
    fs::create_dir_all(&release_dir).unwrap();
    fs::write(release_dir.join("dev_rust_ext.wasm"), &wasm).unwrap();

    host.install_dev_extension(dev_dir.path(), false).unwrap();
    // Local dev installs keep market = None so dev_watch & live reload keep tracking dev_dir.
    assert!(host.marketplace_installation("dev.rust-ext").is_none());
    let catalog = host.catalog();
    assert!(catalog.plugins.iter().any(|p| p.id == "dev.rust-ext"));
    assert!(!dev_dir.path().join("extension.wasm").exists());

    // Edit source in-place and call reload().
    fs::write(
        dev_dir.path().join("extension.toml"),
        "id = \"dev.rust-ext\"\nname = \"Dev Rust Edited\"\nversion = \"0.1.1\"\nauthors = [\"Me\"]\n\n[lib]\nkind = \"Rust\"\n",
    )
    .unwrap();
    host.reload("dev.rust-ext").unwrap();
    assert!(
        host.catalog()
            .plugins
            .iter()
            .any(|p| p.id == "dev.rust-ext" && p.version == "0.1.1")
    );
}
