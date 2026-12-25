//! Read-only, module-scoped package search. Never persist an rc or redirect credentials.
use std::{path::Path, time::Duration};

use super::{
    parse_ohpm_ide_page, parse_ohpm_tech_map, parse_package_detail_metadata,
    parse_package_detail_response, parse_registry_response, percent_encode_component,
};
use ohpm_core::{config::Config, constants::DEFAULT_REGISTRY, install::packument::registry_list};
use open_deveco_core::{
    CoreError, CoreResult, IdePreferences, OhpmCategoryCatalog, OhpmPackageChangelog,
    OhpmPackageDetail, OhpmPackageReadme, OhpmSearchResult,
};
use ureq::tls::{PemItem, RootCerts, TlsConfig, parse_pem};

fn invalid(reason: &str) -> CoreError {
    CoreError::InvalidInput(reason.into())
}

struct Endpoint {
    base: String,
    authorization: String,
    proxy: Option<String>,
}

fn endpoint(config: &Config, keywords: &str, ide_proxy: &str) -> CoreResult<Endpoint> {
    let base = registry_list(config, keywords.trim())
        .into_iter()
        .next()
        .ok_or_else(|| invalid("Missing OHPM registry"))?;
    let bad = || invalid("Invalid or insecure OHPM registry");
    let uri = base.parse::<ureq::http::Uri>().map_err(|_| bad())?;
    let host = uri.host().ok_or_else(bad)?;
    let secure = uri.scheme_str() == Some("https");
    if !(secure
        || (uri.scheme_str() == Some("http")
            && matches!(host, "127.0.0.1" | "localhost" | "[::1]")))
        || base.contains(['@', '?', '#', '\\', '%', ','])
        || uri.path().split('/').any(|p| matches!(p, "." | ".."))
    {
        return Err(bad());
    }
    // Prefer a read-only token. A registry's own _auth is valid only at its
    // exact HTTPS base. Do not fall back to host-wide or global credentials.
    let authorization = if secure && base != DEFAULT_REGISTRY {
        let read = config.access_token(&base, false);
        if read.is_empty() {
            config.access_token(&base, true)
        } else {
            read
        }
    } else {
        String::new()
    };
    let bypass = config
        .get_string("no_proxy")
        .split(',')
        .map(str::trim)
        .any(|name| {
            let suffix = name.trim_start_matches("*.");
            !name.is_empty()
                && (name == "*"
                    || host.eq_ignore_ascii_case(suffix)
                    || host.ends_with(&format!(".{}", suffix.trim_start_matches('.'))))
        });
    let proxy = if bypass {
        None
    } else {
        [
            ide_proxy.trim().to_owned(),
            config.get_string(if secure { "https_proxy" } else { "http_proxy" }),
            config.get_string("http_proxy"),
        ]
        .into_iter()
        .find(|s| !s.trim().is_empty())
    };
    Ok(Endpoint {
        base,
        authorization,
        proxy,
    })
}

fn certificates(config: &Config) -> CoreResult<Option<TlsConfig>> {
    let files = config.get_string("ca_files");
    if files.trim().is_empty() {
        return Ok(None);
    }
    // A checkout must not be able to substitute a TLS trust root for a user token.
    if matches!(config.find("ca_files"), "project" | "cwd") {
        return Err(invalid(
            "Set OHPM CA certificates in the user configuration",
        ));
    }
    let mut certs = vec![];
    for file in files.split(',').map(str::trim) {
        let bad = || invalid("Invalid OHPM CA certificate");
        let path = Path::new(file);
        let meta = path.symlink_metadata().map_err(|_| bad())?;
        if !path.is_absolute() || !meta.is_file() || meta.len() > 4 * 1024 * 1024 {
            return Err(bad());
        }
        let data = std::fs::read(path).map_err(|_| bad())?;
        let before = certs.len();
        for item in parse_pem(&data) {
            if let PemItem::Certificate(cert) = item.map_err(|_| bad())? {
                certs.push(cert)
            }
        }
        if certs.len() == before {
            return Err(bad());
        }
    }
    Ok(Some(
        TlsConfig::builder()
            .root_certs(RootCerts::new_with_certs(&certs))
            .build(),
    ))
}

// Auto-search must not read an arbitrary file or block on a device/FIFO
// named .ohpmrc in an untrusted module.
fn check_rc_paths(dir: &Path) -> CoreResult<()> {
    use ohpm_core::config::{find_local_prefix, find_project_root};
    let project = find_project_root(dir).or_else(|| find_local_prefix(dir));
    for root in std::iter::once(dir).chain(project.as_deref()) {
        match root.join(".ohpmrc").symlink_metadata() {
            Ok(meta) if meta.is_file() && meta.len() <= 1024 * 1024 => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            _ => return Err(invalid("Expected a regular project .ohpmrc file")),
        }
    }
    Ok(())
}

fn load_config(
    dir: Option<&Path>,
    custom_host: Option<&str>,
    keywords: &str,
    prefs: &IdePreferences,
) -> CoreResult<(Config, Endpoint)> {
    let mut config = Config::new();
    if let Some(dir) = dir {
        check_rc_paths(dir)?;
        config.load(dir, None).map_err(|e| invalid(e.code))?;
    }
    if let Some(host) = custom_host.map(str::trim).filter(|host| !host.is_empty()) {
        config.set_cli("registry", host);
    }
    let proxy = &prefs.developer_tools.ohpm.proxy;
    let source = endpoint(
        &config,
        keywords,
        if proxy.trim().is_empty() {
            &prefs.http_proxy
        } else {
            proxy
        },
    )?;
    Ok((config, source))
}

pub(crate) fn search_ohpm_registry(
    dir: Option<&Path>,
    custom_host: Option<&str>,
    keywords: &str,
    page: u32,
    prefs: &IdePreferences,
) -> CoreResult<OhpmSearchResult> {
    let (config, source) = load_config(dir, custom_host, keywords, prefs)?;
    query(&config, source, keywords, page)
}

fn package_detail_url(source: &Endpoint, encoded_name: &str, version: Option<&str>) -> String {
    let version_segment = version
        .map(|version| format!("/{}", percent_encode_component(version)))
        .unwrap_or_default();
    if source.base != DEFAULT_REGISTRY {
        format!(
            "{}api/packages/{encoded_name}{version_segment}",
            source.base
        )
    } else {
        format!(
            "https://ohpm.openharmony.cn/ohpmweb/registry/oh-package/openapi/v1/detail/{encoded_name}{version_segment}"
        )
    }
}

pub(crate) fn fetch_ohpm_package_detail(
    dir: Option<&Path>,
    custom_host: Option<&str>,
    package_name: &str,
    prefs: &IdePreferences,
) -> CoreResult<OhpmPackageDetail> {
    let name = package_name.trim();
    if name.is_empty() {
        return Err(invalid("Missing OHPM package name"));
    }
    let (config, source) = load_config(dir, custom_host, name, prefs)?;
    let encoded = percent_encode_component(name);
    let url = package_detail_url(&source, &encoded, None);
    let body = request_text(&config, &source, &url)?;
    let mut detail = parse_package_detail_response(&body)?;
    if detail.name.is_empty() {
        detail.name = name.to_owned();
    }
    Ok(detail)
}

/// Read the selected version's changelog. The versioned detail metadata
/// supplies the URL; only absolute web URLs are fetched and private registry
/// credentials are sent only to the registry's own origin.
pub(crate) fn fetch_ohpm_package_changelog(
    dir: Option<&Path>,
    custom_host: Option<&str>,
    package_name: &str,
    version: Option<&str>,
    language: Option<&str>,
    prefs: &IdePreferences,
) -> CoreResult<OhpmPackageChangelog> {
    let name = package_name.trim();
    if name.is_empty() {
        return Err(invalid("Missing OHPM package name"));
    }
    let version = version.map(str::trim).filter(|version| !version.is_empty());
    let (config, source) = load_config(dir, custom_host, name, prefs)?;
    let encoded = percent_encode_component(name);
    let url = package_detail_url(&source, &encoded, version);
    let body = request_text(&config, &source, &url)?;
    let (mut detail, urls) = parse_package_detail_metadata(&body)?;
    if detail.name.is_empty() {
        detail.name = name.to_owned();
    }
    if detail.version.is_empty()
        && let Some(version) = version
    {
        detail.version = version.to_owned();
    }
    let Some(raw_url) = urls.changelog.select(language) else {
        return Ok(OhpmPackageChangelog {
            name: detail.name,
            version: detail.version,
            content: None,
        });
    };
    let changelog_url = validate_content_url(raw_url)?;
    let content = request_text_with(&config, &source, &changelog_url, false)?;
    Ok(OhpmPackageChangelog {
        name: detail.name,
        version: detail.version,
        content: Some(content),
    })
}

/// Read the selected version's README. The versioned detail metadata supplies
/// the URL; only absolute web URLs are fetched and private registry
/// credentials are sent only to the registry's own origin.
pub(crate) fn fetch_ohpm_package_readme(
    dir: Option<&Path>,
    custom_host: Option<&str>,
    package_name: &str,
    version: Option<&str>,
    language: Option<&str>,
    prefs: &IdePreferences,
) -> CoreResult<OhpmPackageReadme> {
    let name = package_name.trim();
    if name.is_empty() {
        return Err(invalid("Missing OHPM package name"));
    }
    let version = version.map(str::trim).filter(|version| !version.is_empty());
    let (config, source) = load_config(dir, custom_host, name, prefs)?;
    let encoded = percent_encode_component(name);
    let url = package_detail_url(&source, &encoded, version);
    let body = request_text(&config, &source, &url)?;
    let (mut detail, urls) = parse_package_detail_metadata(&body)?;
    if detail.name.is_empty() {
        detail.name = name.to_owned();
    }
    if detail.version.is_empty()
        && let Some(version) = version
    {
        detail.version = version.to_owned();
    }
    let Some(raw_url) = urls.readme.select(language) else {
        return Ok(OhpmPackageReadme {
            name: detail.name,
            version: detail.version,
            content: None,
            source_url: None,
        });
    };
    let readme_url = validate_content_url(raw_url)?;
    let content = request_text_with(&config, &source, &readme_url, false)?;
    Ok(OhpmPackageReadme {
        name: detail.name,
        version: detail.version,
        content: Some(content),
        source_url: Some(readme_url),
    })
}

fn validate_content_url(raw: &str) -> CoreResult<String> {
    let bad = || invalid("Invalid OHPM document URL");
    let url = raw.trim();
    let uri = url.parse::<ureq::http::Uri>().map_err(|_| bad())?;
    let host = uri.host().ok_or_else(bad)?;
    let secure = uri.scheme_str() == Some("https");
    let loopback = matches!(host, "127.0.0.1" | "localhost" | "[::1]");
    if !(secure || (uri.scheme_str() == Some("http") && loopback)) {
        return Err(bad());
    }
    if uri
        .authority()
        .is_some_and(|authority| authority.as_str().contains('@'))
    {
        return Err(bad());
    }
    Ok(url.to_owned())
}

fn same_origin(base: &str, url: &str) -> bool {
    let Ok(base) = base.parse::<ureq::http::Uri>() else {
        return false;
    };
    let Ok(url) = url.parse::<ureq::http::Uri>() else {
        return false;
    };
    base.scheme_str() == url.scheme_str()
        && base.host() == url.host()
        && base.port_u16() == url.port_u16()
}

fn request_text(config: &Config, source: &Endpoint, url: &str) -> CoreResult<String> {
    request_text_with(config, source, url, true)
}

fn send_get(
    config: &Config,
    source: &Endpoint,
    url: &str,
    registry_request: bool,
) -> CoreResult<Option<ureq::http::Response<ureq::Body>>> {
    let mut cfg = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(8)))
        .max_redirects(0)
        .max_redirects_will_error(true)
        .proxy(
            source
                .proxy
                .as_deref()
                .map(ureq::Proxy::new)
                .transpose()
                .map_err(|_| invalid("Invalid OHPM proxy"))?,
        );
    if let Some(tls) = certificates(config)? {
        cfg = cfg.tls_config(tls);
    }
    let agent: ureq::Agent = cfg.build().into();
    let custom = source.base != DEFAULT_REGISTRY;
    let mut req = agent.get(url);
    if registry_request && !custom {
        req = req
            .header("Origin", "https://ohpm.openharmony.cn")
            .header("Referer", "https://ohpm.openharmony.cn");
    } else if !source.authorization.is_empty()
        && (registry_request || same_origin(&source.base, url))
    {
        req = req.header("Authorization", source.authorization.as_str());
    }
    match req.call() {
        Ok(response) => Ok(Some(response)),
        Err(ureq::Error::StatusCode(404 | 405 | 501)) => Ok(None),
        Err(ureq::Error::StatusCode(code)) => Err(CoreError::ProcessFailed(format!(
            "OHPM registry request failed: HTTP {code}"
        ))),
        Err(_) => Err(CoreError::ProcessFailed(
            "OHPM registry request failed: check network, proxy and TLS".into(),
        )),
    }
}

fn request_text_with(
    config: &Config,
    source: &Endpoint,
    url: &str,
    registry_request: bool,
) -> CoreResult<String> {
    let mut response = send_get(config, source, url, registry_request)?
        .ok_or_else(|| CoreError::ProcessFailed("OHPM registry request failed: HTTP 404".into()))?;
    if !response.status().is_success() {
        return Err(CoreError::ProcessFailed(format!(
            "OHPM HTTP {}",
            response.status()
        )));
    }
    response
        .body_mut()
        .read_to_string()
        .map_err(|_| CoreError::ProcessFailed("OHPM registry read failed".into()))
}

/// Read optional registry metadata. Missing endpoints (404/405/501) are
/// reported as `None` so registries without category metadata can still use
/// keyword search.
fn request_text_optional(
    config: &Config,
    source: &Endpoint,
    url: &str,
) -> CoreResult<Option<String>> {
    let Some(mut response) = send_get(config, source, url, true)? else {
        return Ok(None);
    };
    if matches!(response.status().as_u16(), 404 | 405 | 501) {
        return Ok(None);
    }
    if !response.status().is_success() {
        return Err(CoreError::ProcessFailed(format!(
            "OHPM HTTP {}",
            response.status()
        )));
    }
    response
        .body_mut()
        .read_to_string()
        .map(Some)
        .map_err(|_| CoreError::ProcessFailed("OHPM registry read failed".into()))
}

fn category_urls(source: &Endpoint) -> (String, String) {
    let base = if source.base == DEFAULT_REGISTRY {
        "https://ohpm.openharmony.cn/ohpm/"
    } else {
        source.base.as_str()
    };
    let base = if base.ends_with('/') {
        base.to_owned()
    } else {
        format!("{base}/")
    };
    (
        format!("{base}tech-map"),
        format!("{base}tech-map/ide-page"),
    )
}

fn unavailable_catalog(registry: String) -> OhpmCategoryCatalog {
    OhpmCategoryCatalog {
        registry: Some(registry),
        available: false,
        categories: Vec::new(),
        packages: Vec::new(),
    }
}

pub(crate) fn fetch_ohpm_categories(
    dir: Option<&Path>,
    custom_host: Option<&str>,
    prefs: &IdePreferences,
) -> CoreResult<OhpmCategoryCatalog> {
    let (config, source) = load_config(dir, custom_host, "", prefs)?;
    let registry = source.base.clone();
    let (tech_map_url, ide_page_url) = category_urls(&source);
    let Some(tech_map) = request_text_optional(&config, &source, &tech_map_url)? else {
        return Ok(unavailable_catalog(registry));
    };
    let categories = parse_ohpm_tech_map(&tech_map)?;
    if categories.is_empty() {
        return Ok(unavailable_catalog(registry));
    }
    let Some(ide_page) = request_text_optional(&config, &source, &ide_page_url)? else {
        return Ok(unavailable_catalog(registry));
    };
    let packages = parse_ohpm_ide_page(&ide_page)?;
    if packages.is_empty() {
        return Ok(unavailable_catalog(registry));
    }
    Ok(OhpmCategoryCatalog {
        registry: Some(registry),
        available: true,
        categories,
        packages,
    })
}

fn query(
    config: &Config,
    source: Endpoint,
    keywords: &str,
    page: u32,
) -> CoreResult<OhpmSearchResult> {
    let page = page.max(1);
    let cond = percent_encode_component(keywords.trim());
    let custom = source.base != DEFAULT_REGISTRY;
    let url = if custom {
        format!(
            "{}api/packages/search?name={cond}&currentPage={page}&pageSize=10",
            source.base
        )
    } else {
        format!(
            "https://ohpm.openharmony.cn/ohpmweb/registry/oh-package/openapi/v1/search?condition={cond}&pageNum={page}&pageSize=10&sortedType=relevancy&isHomePage=false"
        )
    };
    let body = request_text(config, &source, &url)?;
    let mut result = parse_registry_response(custom, page, &body)?;
    result.registry = Some(source.base);
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn automatic_search_rejects_non_file_rc_entries_before_loading_configuration() {
        let dir = tempfile::tempdir().unwrap();
        let module = dir.path().join("entry");
        std::fs::create_dir(&module).unwrap();
        std::fs::write(dir.path().join("build-profile.json5"), "{modules:[]}").unwrap();
        check_rc_paths(&module).unwrap();
        let path = dir.path().join(".ohpmrc");
        std::fs::create_dir(&path).unwrap();
        assert!(check_rc_paths(&module).is_err());
        #[cfg(unix)]
        {
            let file = dir.path().join("test.rc");
            std::fs::write(&file, "registry=https://example.test/").unwrap();
            std::fs::remove_dir(path).unwrap();
            std::os::unix::fs::symlink(&file, module.join(".ohpmrc")).unwrap();
            assert!(check_rc_paths(&module).is_err());
        }
    }

    #[test]
    fn scope_token_is_path_bound_and_proxy_can_be_bypassed() {
        let mut cfg = Config::new();
        cfg.set_cli("registry", "https://packages.test/general");
        cfg.set_cli("@s:registry", "https://packages.test/private");
        cfg.set_cli("//packages.test/private/:_read_auth", "fixture");
        cfg.set_cli("https_proxy", "http://rc.test");
        let s = endpoint(&cfg, "@s/foo", "http://ide.test").unwrap();
        assert_eq!(s.base, "https://packages.test/private/");
        assert_eq!(s.authorization, "fixture");
        assert_eq!(s.proxy.as_deref(), Some("http://ide.test"));
        let unscoped = endpoint(&cfg, "foo", "").unwrap();
        assert_eq!(unscoped.proxy.as_deref(), Some("http://rc.test"));
        assert!(unscoped.authorization.is_empty());
        cfg.set_cli("no_proxy", "packages.test");
        assert!(endpoint(&cfg, "@s/foo", "").unwrap().proxy.is_none());
    }
    #[test]
    fn a_scoped_write_credential_only_applies_to_the_registered_https_path() {
        let mut cfg = Config::new();
        cfg.set_cli("registry", "https://packages.test/shared/");
        cfg.set_cli("//packages.test/shared/:_auth", "fixture-write");
        assert_eq!(
            endpoint(&cfg, "abc", "").unwrap().authorization,
            "fixture-write"
        );
        cfg.set_cli("registry", "https://packages.test/somewhere-else/");
        assert!(endpoint(&cfg, "abc", "").unwrap().authorization.is_empty());
        cfg.set_cli("registry", "http://127.0.0.1:8000/test/");
        cfg.set_cli("//127.0.0.1:8000/test/:_auth", "test-no-plaintext");
        assert!(endpoint(&cfg, "abc", "").unwrap().authorization.is_empty());
    }
    #[test]
    fn scoped_page_is_requested_with_a_bounded_loopback_fixture_and_never_redirects() {
        use std::io::{BufRead, BufReader, Write};
        use std::net::TcpListener;
        for redirect in [false, true] {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let url = format!("http://{}/r/", listener.local_addr().unwrap());
            listener.set_nonblocking(true).unwrap();
            let worker = std::thread::spawn(move || {
                let start = std::time::Instant::now();
                let mut stream = loop {
                    match listener.accept() {
                        Ok((stream, _)) => break stream,
                        Err(e)
                            if e.kind() == std::io::ErrorKind::WouldBlock
                                && start.elapsed() < Duration::from_secs(4) =>
                        {
                            std::thread::sleep(Duration::from_millis(10))
                        }
                        Err(err) => panic!("Expected loopback request: {err}"),
                    }
                };
                stream.set_nonblocking(false).unwrap();
                stream
                    .set_read_timeout(Some(Duration::from_secs(3)))
                    .unwrap();
                let headers = BufReader::new(&stream)
                    .lines()
                    .map_while(Result::ok)
                    .take_while(|s| !s.is_empty())
                    .collect::<Vec<_>>();
                if redirect {
                    write!(stream,"HTTP/1.1 302 Found\r\nLocation: /untrusted\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").unwrap();
                } else {
                    let body = r#"{"data":{"total":15,"pages":2,"data":[{"name":"@s/test","latestVersion":"1.0.0"}]}}"#;
                    write!(stream,"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",body.len()).unwrap();
                }
                headers
            });
            let mut cfg = Config::new();
            cfg.set_cli("@s:registry", &url);
            let source = endpoint(&cfg, "@s/test", "").unwrap();
            let reply = query(&cfg, source, "@s/test", 2);
            let headers = worker.join().unwrap();
            assert!(headers[0].starts_with(
                "GET /r/api/packages/search?name=%40s%2Ftest&currentPage=2&pageSize=10"
            ));
            assert!(
                !headers
                    .iter()
                    .any(|h| h.to_lowercase().starts_with("authorization:"))
            );
            if redirect {
                assert!(reply.is_err())
            } else {
                let page = reply.unwrap();
                assert_eq!(page.registry.as_deref(), Some(url.as_str()));
                assert_eq!(page.page, 2);
                assert_eq!(page.rows[0].name, "@s/test");
            }
        }
    }
    #[test]
    fn detail_request_reads_declared_repository_without_using_the_registry_page() {
        use std::io::{BufRead, BufReader, Write};
        use std::net::TcpListener;
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/r/", listener.local_addr().unwrap());
        listener.set_nonblocking(true).unwrap();
        let worker = std::thread::spawn(move || {
            let start = std::time::Instant::now();
            let mut stream = loop {
                match listener.accept() {
                    Ok((stream, _)) => break stream,
                    Err(e)
                        if e.kind() == std::io::ErrorKind::WouldBlock
                            && start.elapsed() < Duration::from_secs(4) =>
                    {
                        std::thread::sleep(Duration::from_millis(10))
                    }
                    Err(err) => panic!("Expected loopback request: {err}"),
                }
            };
            stream.set_nonblocking(false).unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(3)))
                .unwrap();
            let headers = BufReader::new(&stream)
                .lines()
                .map_while(Result::ok)
                .take_while(|s| !s.is_empty())
                .collect::<Vec<_>>();
            let body = r#"{"code":200,"body":{"name":"@s/test","version":"1.2.3","repository":"https://git.example.test/s/test.git"}}"#;
            write!(stream,"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",body.len()).unwrap();
            headers
        });
        let detail = fetch_ohpm_package_detail(
            None,
            Some(url.as_str()),
            "@s/test",
            &IdePreferences::default(),
        )
        .unwrap();
        let headers = worker.join().unwrap();
        assert!(headers[0].starts_with("GET /r/api/packages/%40s%2Ftest "));
        assert!(
            !headers
                .iter()
                .any(|h| h.to_lowercase().starts_with("authorization:"))
        );
        assert_eq!(detail.name, "@s/test");
        assert_eq!(detail.version, "1.2.3");
        assert_eq!(
            detail.repository.as_deref(),
            Some("https://git.example.test/s/test.git")
        );
    }

    #[test]
    fn changelog_request_uses_selected_version_and_reads_declared_url() {
        use std::io::{BufRead, BufReader, Write};
        use std::net::TcpListener;
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let url = format!("http://{addr}/r/");
        listener.set_nonblocking(true).unwrap();
        let worker = std::thread::spawn(move || {
            let mut seen = vec![];
            for index in 0..2 {
                let start = std::time::Instant::now();
                let mut stream = loop {
                    match listener.accept() {
                        Ok((stream, _)) => break stream,
                        Err(e)
                            if e.kind() == std::io::ErrorKind::WouldBlock
                                && start.elapsed() < Duration::from_secs(4) =>
                        {
                            std::thread::sleep(Duration::from_millis(10))
                        }
                        Err(err) => panic!("Expected loopback request: {err}"),
                    }
                };
                stream.set_nonblocking(false).unwrap();
                stream
                    .set_read_timeout(Some(Duration::from_secs(3)))
                    .unwrap();
                let headers = BufReader::new(&stream)
                    .lines()
                    .map_while(Result::ok)
                    .take_while(|line| !line.is_empty())
                    .collect::<Vec<_>>();
                let body = if index == 0 {
                    format!(
                        r#"{{"code":200,"body":{{"name":"@s/test","version":"1.3.0","changelogEnUrl":"http://{addr}/files/en.md","changelogCnUrl":"http://{addr}/files/cn.md"}}}}"#
                    )
                } else {
                    "# Changelog\n## 1.3.0\n- Fixed bug".to_owned()
                };
                let content_type = if index == 0 {
                    "application/json"
                } else {
                    "text/markdown"
                };
                write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                )
                .unwrap();
                seen.push(headers);
            }
            seen
        });
        let changelog = fetch_ohpm_package_changelog(
            None,
            Some(url.as_str()),
            "@s/test",
            Some("1.3.0"),
            Some("en"),
            &IdePreferences::default(),
        )
        .unwrap();
        let requests = worker.join().unwrap();
        assert_eq!(requests.len(), 2);
        assert!(requests[0][0].starts_with("GET /r/api/packages/%40s%2Ftest/1.3.0 "));
        assert!(requests[1][0].starts_with("GET /files/en.md "));
        assert!(
            requests
                .iter()
                .flatten()
                .all(|header| !header.to_lowercase().starts_with("authorization:"))
        );
        assert_eq!(changelog.name, "@s/test");
        assert_eq!(changelog.version, "1.3.0");
        assert_eq!(
            changelog.content.as_deref(),
            Some("# Changelog\n## 1.3.0\n- Fixed bug")
        );
    }

    #[test]
    fn changelog_request_reports_missing_url_without_fetching_another_page() {
        use std::io::{BufRead, BufReader, Write};
        use std::net::TcpListener;
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/r/", listener.local_addr().unwrap());
        listener.set_nonblocking(true).unwrap();
        let worker = std::thread::spawn(move || {
            let start = std::time::Instant::now();
            let mut stream = loop {
                match listener.accept() {
                    Ok((stream, _)) => break stream,
                    Err(e)
                        if e.kind() == std::io::ErrorKind::WouldBlock
                            && start.elapsed() < Duration::from_secs(4) =>
                    {
                        std::thread::sleep(Duration::from_millis(10))
                    }
                    Err(err) => panic!("Expected loopback request: {err}"),
                }
            };
            stream.set_nonblocking(false).unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(3)))
                .unwrap();
            let headers = BufReader::new(&stream)
                .lines()
                .map_while(Result::ok)
                .take_while(|line| !line.is_empty())
                .collect::<Vec<_>>();
            let body = r#"{"data":{"name":"@s/test","version":"1.3.0"}}"#;
            write!(stream,"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",body.len()).unwrap();
            headers
        });
        let changelog = fetch_ohpm_package_changelog(
            None,
            Some(url.as_str()),
            "@s/test",
            Some("1.3.0"),
            Some("en"),
            &IdePreferences::default(),
        )
        .unwrap();
        let headers = worker.join().unwrap();
        assert!(headers[0].starts_with("GET /r/api/packages/%40s%2Ftest/1.3.0 "));
        assert_eq!(changelog.name, "@s/test");
        assert_eq!(changelog.version, "1.3.0");
        assert_eq!(changelog.content, None);
    }

    #[test]
    fn changelog_urls_must_be_absolute_web_urls_and_auth_is_origin_bound() {
        assert!(validate_content_url("https://cdn.example.test/pkg/CHANGELOG.md").is_ok());
        assert!(validate_content_url("http://127.0.0.1:8080/CHANGELOG.md").is_ok());
        for invalid in [
            "http://cdn.example.test/CHANGELOG.md",
            "file:///etc/passwd",
            "javascript:alert(1)",
            "https://user:pass@cdn.example.test/CHANGELOG.md",
            "not a url",
        ] {
            assert!(validate_content_url(invalid).is_err(), "{invalid}");
        }
        assert!(same_origin(
            "https://packages.example.test/r/",
            "https://packages.example.test/files/CHANGELOG.md"
        ));
        assert!(!same_origin(
            "https://packages.example.test/r/",
            "https://cdn.example.test/CHANGELOG.md"
        ));
        assert!(!same_origin(
            "https://packages.example.test/r/",
            "http://packages.example.test/files/CHANGELOG.md"
        ));
    }

    #[test]
    fn readme_request_uses_selected_version_and_localized_url() {
        use std::io::{BufRead, BufReader, Write};
        use std::net::TcpListener;
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let url = format!("http://{addr}/r/");
        listener.set_nonblocking(true).unwrap();
        let worker = std::thread::spawn(move || {
            let mut seen = vec![];
            for index in 0..2 {
                let start = std::time::Instant::now();
                let mut stream = loop {
                    match listener.accept() {
                        Ok((stream, _)) => break stream,
                        Err(e)
                            if e.kind() == std::io::ErrorKind::WouldBlock
                                && start.elapsed() < Duration::from_secs(4) =>
                        {
                            std::thread::sleep(Duration::from_millis(10))
                        }
                        Err(err) => panic!("Expected loopback request: {err}"),
                    }
                };
                stream.set_nonblocking(false).unwrap();
                stream
                    .set_read_timeout(Some(Duration::from_secs(3)))
                    .unwrap();
                let headers = BufReader::new(&stream)
                    .lines()
                    .map_while(Result::ok)
                    .take_while(|line| !line.is_empty())
                    .collect::<Vec<_>>();
                let body = if index == 0 {
                    format!(
                        r#"{{"code":200,"body":{{"name":"@s/test","version":"1.3.0","readmeEnUrl":"http://{addr}/files/readme_en.md","readmeCnUrl":"http://{addr}/files/readme_cn.md"}}}}"#
                    )
                } else {
                    "# README\n\n```ts\nconst answer = 42;\n```".to_owned()
                };
                let content_type = if index == 0 {
                    "application/json"
                } else {
                    "text/markdown"
                };
                write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                )
                .unwrap();
                seen.push(headers);
            }
            seen
        });
        let readme = fetch_ohpm_package_readme(
            None,
            Some(url.as_str()),
            "@s/test",
            Some("1.3.0"),
            Some("en"),
            &IdePreferences::default(),
        )
        .unwrap();
        let requests = worker.join().unwrap();
        assert_eq!(requests.len(), 2);
        assert!(requests[0][0].starts_with("GET /r/api/packages/%40s%2Ftest/1.3.0 "));
        assert!(requests[1][0].starts_with("GET /files/readme_en.md "));
        assert!(
            requests
                .iter()
                .flatten()
                .all(|header| !header.to_lowercase().starts_with("authorization:"))
        );
        assert_eq!(readme.name, "@s/test");
        assert_eq!(readme.version, "1.3.0");
        assert_eq!(
            readme.content.as_deref(),
            Some("# README\n\n```ts\nconst answer = 42;\n```")
        );
        let expected_source = format!("http://{addr}/files/readme_en.md");
        assert_eq!(readme.source_url.as_deref(), Some(expected_source.as_str()));
    }

    #[test]
    fn readme_request_reports_missing_url_without_fetching_another_page() {
        use std::io::{BufRead, BufReader, Write};
        use std::net::TcpListener;
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/r/", listener.local_addr().unwrap());
        listener.set_nonblocking(true).unwrap();
        let worker = std::thread::spawn(move || {
            let start = std::time::Instant::now();
            let mut stream = loop {
                match listener.accept() {
                    Ok((stream, _)) => break stream,
                    Err(e)
                        if e.kind() == std::io::ErrorKind::WouldBlock
                            && start.elapsed() < Duration::from_secs(4) =>
                    {
                        std::thread::sleep(Duration::from_millis(10))
                    }
                    Err(err) => panic!("Expected loopback request: {err}"),
                }
            };
            stream.set_nonblocking(false).unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(3)))
                .unwrap();
            let headers = BufReader::new(&stream)
                .lines()
                .map_while(Result::ok)
                .take_while(|line| !line.is_empty())
                .collect::<Vec<_>>();
            let body = r#"{"data":{"name":"@s/test","version":"1.3.0"}}"#;
            write!(stream,"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",body.len()).unwrap();
            headers
        });
        let readme = fetch_ohpm_package_readme(
            None,
            Some(url.as_str()),
            "@s/test",
            Some("1.3.0"),
            Some("en"),
            &IdePreferences::default(),
        )
        .unwrap();
        let headers = worker.join().unwrap();
        assert!(headers[0].starts_with("GET /r/api/packages/%40s%2Ftest/1.3.0 "));
        assert_eq!(readme.name, "@s/test");
        assert_eq!(readme.version, "1.3.0");
        assert_eq!(readme.content, None);
        assert_eq!(readme.source_url, None);
    }

    #[test]
    fn neither_insecure_sources_nor_inline_credentials_are_accepted() {
        let mut cfg = Config::new();
        for value in [
            "https://a:b@server.test",
            "http://server.test",
            "https://other.test/n/../",
            "https://server.test/?x=y",
        ] {
            cfg.set_cli("registry", value);
            assert!(endpoint(&cfg, "foo", "").is_err());
        }
    }
    #[test]
    fn category_metadata_uses_registry_transport_and_reports_missing_endpoints() {
        use std::io::{BufRead, BufReader, Write};
        use std::net::TcpListener;
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/r/", listener.local_addr().unwrap());
        listener.set_nonblocking(true).unwrap();
        let worker = std::thread::spawn(move || {
            let start = std::time::Instant::now();
            let mut headers = Vec::new();
            for (index, expected) in ["/r/tech-map ", "/r/tech-map/ide-page "]
                .into_iter()
                .enumerate()
            {
                let mut stream = loop {
                    match listener.accept() {
                        Ok((stream, _)) => break stream,
                        Err(e)
                            if e.kind() == std::io::ErrorKind::WouldBlock
                                && start.elapsed() < Duration::from_secs(4) =>
                        {
                            std::thread::sleep(Duration::from_millis(10))
                        }
                        Err(err) => panic!("Expected loopback request: {err}"),
                    }
                };
                stream.set_nonblocking(false).unwrap();
                stream
                    .set_read_timeout(Some(Duration::from_secs(3)))
                    .unwrap();
                let request = BufReader::new(&stream)
                    .lines()
                    .map_while(Result::ok)
                    .take_while(|line| !line.is_empty())
                    .collect::<Vec<_>>();
                assert!(
                    request[0].starts_with(&format!("GET {expected}")),
                    "{:?}",
                    request
                );
                headers.push(request);
                let body = if index == 0 {
                    r#"{"data":{"categories":[{"categoryName":"AI","packageList":[{"packageName":"@s/ai"}]}]}}"#
                } else {
                    r#"{"data":{"ohpmIdePkgCategories":[{"packageName":"@s/ai","version":"1.0.0","keywords":"[ai]"}]}}"#
                };
                write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                )
                .unwrap();
            }
            headers
        });
        let catalog =
            fetch_ohpm_categories(None, Some(url.as_str()), &IdePreferences::default()).unwrap();
        let requests = worker.join().unwrap();
        assert!(
            requests
                .iter()
                .flatten()
                .all(|header| !header.to_lowercase().starts_with("authorization:"))
        );
        assert!(catalog.available);
        assert_eq!(catalog.categories.len(), 1);
        assert_eq!(catalog.categories[0].name, "AI");
        assert_eq!(catalog.packages.len(), 1);
        assert_eq!(catalog.packages[0].name, "@s/ai");
        assert_eq!(catalog.packages[0].keywords, ["ai"]);
    }

    #[test]
    fn missing_category_endpoint_keeps_keyword_search_available() {
        use std::io::{BufRead, BufReader, Write};
        use std::net::TcpListener;
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/r/", listener.local_addr().unwrap());
        listener.set_nonblocking(true).unwrap();
        let worker = std::thread::spawn(move || {
            let start = std::time::Instant::now();
            let mut stream = loop {
                match listener.accept() {
                    Ok((stream, _)) => break stream,
                    Err(e)
                        if e.kind() == std::io::ErrorKind::WouldBlock
                            && start.elapsed() < Duration::from_secs(4) =>
                    {
                        std::thread::sleep(Duration::from_millis(10))
                    }
                    Err(err) => panic!("Expected loopback request: {err}"),
                }
            };
            stream.set_nonblocking(false).unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(3)))
                .unwrap();
            let request = BufReader::new(&stream)
                .lines()
                .map_while(Result::ok)
                .take_while(|line| !line.is_empty())
                .collect::<Vec<_>>();
            write!(
                stream,
                "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
            )
            .unwrap();
            request
        });
        let catalog =
            fetch_ohpm_categories(None, Some(url.as_str()), &IdePreferences::default()).unwrap();
        let request = worker.join().unwrap();
        assert!(request[0].starts_with("GET /r/tech-map "));
        assert!(!catalog.available);
        assert!(catalog.categories.is_empty());
        assert!(catalog.packages.is_empty());
        assert_eq!(catalog.registry.as_deref(), Some(url.as_str()));
    }
}
