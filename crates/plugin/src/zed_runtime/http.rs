//! Bounded HTTPS client, redirect-safe GitHub release fetcher, and mockable transport.

use std::{
    io::{self, Read},
    net::IpAddr,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};
use ureq::{
    Agent, Error, RequestBuilder,
    config::Config,
    http::Uri,
    unversioned::{
        resolver::{DefaultResolver, ResolvedSocketAddrs, Resolver},
        transport::{DefaultConnector, NextTimeout},
    },
};

const MAX_REQUEST_HEADERS: usize = 32;
const MAX_RESPONSE_HEADERS: usize = 64;
const MAX_HEADER_VALUE: usize = 4096;
const MAX_REQUEST_BODY: usize = 1 << 20;
pub(crate) const MAX_FETCH_RESPONSE: usize = 16 << 20;
pub(crate) const MAX_DOWNLOAD_BYTES: u64 = 128 << 20;
const MAX_REQUEST_TIMEOUT: Duration = Duration::from_secs(30);
const MAX_FOLLOW_REDIRECTS: u32 = 8;

/// HTTP verb matching `zed:extension/http-client`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ZedHttpMethod {
    Get,
    Head,
    Post,
    Put,
    Delete,
    Options,
    Patch,
}

/// Redirect handling policy matching `zed:extension/http-client`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ZedRedirectPolicy {
    NoFollow,
    FollowLimit(u32),
    FollowAll,
}

/// Outbound HTTP request supplied to a [`ZedHttpHandler`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ZedHttpRequest {
    pub method: ZedHttpMethod,
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: Option<Vec<u8>>,
    pub redirect_policy: ZedRedirectPolicy,
}

/// Materialized HTTP response returned by `http-client::fetch`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ZedHttpResponseData {
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

/// Streaming HTTP response returned by `http-client::fetch-stream`.
pub struct ZedHttpResponseStreamData {
    pub headers: Vec<(String, String)>,
    pub reader: Box<dyn Read + Send>,
}

/// Pluggable HTTP transport for Zed extension requests (production defaults to
/// public-DNS HTTPS via `ureq`; tests may inject deterministic handlers).
pub trait ZedHttpHandler: Send + Sync {
    fn fetch(
        &self,
        req: &ZedHttpRequest,
        deadline: Instant,
        cancel: &AtomicBool,
    ) -> Result<ZedHttpResponseData, String>;

    fn fetch_stream(
        &self,
        req: &ZedHttpRequest,
        deadline: Instant,
        cancel: &AtomicBool,
    ) -> Result<ZedHttpResponseStreamData, String> {
        let resp = self.fetch(req, deadline, cancel)?;
        Ok(ZedHttpResponseStreamData {
            headers: resp.headers,
            reader: Box::new(io::Cursor::new(resp.body)),
        })
    }
}

/// Parsed GitHub release metadata returned to `zed:extension/github`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ZedGithubRelease {
    pub version: String,
    pub assets: Vec<ZedGithubReleaseAsset>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ZedGithubReleaseAsset {
    pub name: String,
    pub download_url: String,
    pub digest: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ZedGithubReleaseOptions {
    pub require_assets: bool,
    pub pre_release: bool,
}

pub(crate) fn default_http_handler() -> Arc<dyn ZedHttpHandler> {
    Arc::new(PublicHttpsTransport)
}

struct PublicHttpsTransport;

fn is_public_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => !matches!(
            v4.octets(),
            [0 | 10 | 127 | 224..=255, ..]
                | [100, 64..=127, ..]
                | [169, 254, ..]
                | [172, 16..=31, ..]
                | [192, 0, 0 | 2, _]
                | [192, 88, 99, _]
                | [192, 168, ..]
                | [198, 18 | 19, ..]
                | [198, 51, 100, _]
                | [203, 0, 113, _]
        ),
        IpAddr::V6(v6) => {
            matches!(v6.segments()[0], 0x2000..=0x3fff)
                && !matches!(
                    v6.segments(),
                    [0x2001, 0..=0x1ff | 0xdb8, ..] | [0x2002, ..] | [0x3fff, 0..=0xfff, ..]
                )
        }
    }
}

fn validate_public_https_uri(url: &str) -> Result<Uri, String> {
    if url.len() > 4096 || url.contains(['#', '\\']) || !url.starts_with("https://") {
        return Err(format!("Expected a bounded HTTPS URL, got '{url}'"));
    }
    let uri: Uri = url.parse().map_err(|_| "Invalid HTTPS URL".to_owned())?;
    let authority = uri.authority().ok_or("Missing HTTPS authority")?.as_str();
    let host = authority
        .split_once('@')
        .map_or(authority, |(_, right)| right);
    let host = host.strip_suffix(":443").unwrap_or(host);
    if host.is_empty()
        || host.len() > 253
        || !host.contains('.')
        || host.contains([':', '[', ']'])
        || host.split('.').any(|label| {
            label.is_empty()
                || label.len() > 63
                || label.starts_with('-')
                || label.ends_with('-')
                || !label
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        })
        || host.rsplit('.').next().is_none_or(|tld| {
            let lower = tld.to_ascii_lowercase();
            !lower.as_bytes()[0].is_ascii_alphabetic()
                || matches!(
                    lower.as_str(),
                    "localhost" | "local" | "internal" | "home" | "lan" | "arpa" | "onion"
                )
        })
    {
        return Err(format!(
            "Refusing non-public or invalid HTTPS host '{host}'"
        ));
    }
    Ok(uri)
}

#[derive(Debug)]
struct PublicDns;

impl Resolver for PublicDns {
    fn resolve(
        &self,
        uri: &Uri,
        config: &Config,
        timeout: NextTimeout,
    ) -> Result<ResolvedSocketAddrs, Error> {
        let addrs = DefaultResolver::default().resolve(uri, config, timeout)?;
        if addrs
            .iter()
            .any(|addr| addr.port() != 443 || !is_public_ip(addr.ip()))
        {
            return Err(Error::HostNotFound);
        }
        Ok(addrs)
    }
}

fn validate_headers(headers: &[(String, String)]) -> Result<Vec<(String, String)>, String> {
    if headers.len() > MAX_REQUEST_HEADERS {
        return Err("Too many HTTP request headers".into());
    }
    let mut normalized = Vec::with_capacity(headers.len());
    for (name, value) in headers {
        let lower = name.to_ascii_lowercase();
        if lower.is_empty()
            || lower.len() > 128
            || !lower
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
            || matches!(
                lower.as_str(),
                "host" | "connection" | "content-length" | "transfer-encoding" | "cookie"
            )
        {
            return Err(format!("Disallowed HTTP header name: '{name}'"));
        }
        if value.len() > MAX_HEADER_VALUE || value.chars().any(char::is_control) {
            return Err(format!("Invalid HTTP header value for '{name}'"));
        }
        normalized.push((lower, value.clone()));
    }
    Ok(normalized)
}

fn apply_headers<B>(
    mut builder: RequestBuilder<B>,
    headers: &[(String, String)],
) -> RequestBuilder<B> {
    let mut has_ua = false;
    for (name, value) in headers {
        if name == "user-agent" {
            has_ua = true;
        }
        builder = builder.header(name.as_str(), value.as_str());
    }
    if !has_ua {
        builder = builder.header("User-Agent", "open-deveco-zed-host");
    }
    builder
}

fn send_single_hop(
    agent: &Agent,
    uri: Uri,
    method: ZedHttpMethod,
    headers: &[(String, String)],
    body: Option<&[u8]>,
) -> Result<ureq::http::Response<ureq::Body>, String> {
    if let Some(bytes) = body
        && bytes.len() > MAX_REQUEST_BODY
    {
        return Err("HTTP request body exceeds 1 MiB".into());
    }
    let send_body = |builder: RequestBuilder<ureq::typestate::WithBody>| -> Result<_, Error> {
        match body {
            Some(b) if !b.is_empty() => builder.send(b),
            _ => builder.send_empty(),
        }
    };
    let res = match method {
        ZedHttpMethod::Get => apply_headers(agent.get(uri), headers).call(),
        ZedHttpMethod::Head => apply_headers(agent.head(uri), headers).call(),
        ZedHttpMethod::Delete => apply_headers(agent.delete(uri), headers).call(),
        ZedHttpMethod::Post => send_body(apply_headers(agent.post(uri), headers)),
        ZedHttpMethod::Put => send_body(apply_headers(agent.put(uri), headers)),
        ZedHttpMethod::Patch => send_body(apply_headers(agent.patch(uri), headers)),
        ZedHttpMethod::Options => apply_headers(agent.options(uri), headers).call(),
    };
    res.map_err(|e| format!("HTTPS request failed: {e}"))
}

fn perform_with_redirects(
    req: &ZedHttpRequest,
    deadline: Instant,
    cancel: &AtomicBool,
) -> Result<ureq::http::Response<ureq::Body>, String> {
    let headers = validate_headers(&req.headers)?;
    let max_hops = match req.redirect_policy {
        ZedRedirectPolicy::NoFollow => 0,
        ZedRedirectPolicy::FollowLimit(n) => n.min(MAX_FOLLOW_REDIRECTS),
        ZedRedirectPolicy::FollowAll => MAX_FOLLOW_REDIRECTS,
    };

    let mut current_uri = validate_public_https_uri(&req.url)?;
    let mut method = req.method;
    let mut body = req.body.as_deref();

    for hop in 0..=max_hops {
        if cancel.load(Ordering::Acquire) {
            return Err("HTTPS request cancelled".into());
        }
        let remaining = deadline
            .checked_duration_since(Instant::now())
            .ok_or("HTTPS request deadline elapsed")?;
        if remaining.is_zero() {
            return Err("HTTPS request deadline elapsed".into());
        }
        let config = Agent::config_builder()
            .https_only(true)
            .proxy(None)
            .max_redirects(0)
            .http_status_as_error(false)
            .max_response_header_size(32 << 10)
            .timeout_global(Some(remaining.min(MAX_REQUEST_TIMEOUT)))
            .timeout_resolve(Some(remaining.min(Duration::from_secs(2))))
            .timeout_connect(Some(remaining.min(Duration::from_secs(10))))
            .build();
        let agent = Agent::with_parts(config, DefaultConnector::new(), PublicDns);

        let response = send_single_hop(&agent, current_uri.clone(), method, &headers, body)?;
        let status = response.status().as_u16();
        if (300..400).contains(&status) {
            if hop == max_hops {
                return Err("HTTPS redirect limit exceeded".into());
            }
            let location = response
                .headers()
                .get("location")
                .and_then(|v| v.to_str().ok())
                .ok_or("HTTPS redirect missing Location header")?;
            let resolved = if location.starts_with("https://") || location.starts_with("http://") {
                location.to_owned()
            } else if location.starts_with('/') {
                let auth = current_uri
                    .authority()
                    .ok_or("Missing URI authority on redirect")?;
                format!("https://{auth}{location}")
            } else {
                return Err("Unsupported relative redirect URL".into());
            };
            current_uri = validate_public_https_uri(&resolved)?;
            if matches!(status, 301..=303) {
                method = ZedHttpMethod::Get;
                body = None;
            }
            continue;
        }
        if status >= 400 {
            return Err(format!("HTTPS request returned HTTP {status}"));
        }
        return Ok(response);
    }
    Err("HTTPS redirect limit exceeded".into())
}

fn extract_headers(response: &ureq::http::Response<ureq::Body>) -> Vec<(String, String)> {
    response
        .headers()
        .iter()
        .take(MAX_RESPONSE_HEADERS)
        .filter_map(|(k, v)| {
            v.to_str()
                .ok()
                .filter(|s| s.len() <= MAX_HEADER_VALUE)
                .map(|s| (k.as_str().to_ascii_lowercase(), s.to_owned()))
        })
        .collect()
}

pub(crate) fn read_bounded_bytes(
    mut reader: impl Read,
    limit: usize,
    deadline: Instant,
    cancel: &AtomicBool,
) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    let mut buf = [0u8; 16 << 10];
    loop {
        if cancel.load(Ordering::Acquire) {
            return Err("HTTPS response read cancelled".into());
        }
        if Instant::now() >= deadline {
            return Err("HTTPS response read timed out".into());
        }
        let n = reader
            .read(&mut buf)
            .map_err(|e| format!("Failed reading HTTPS body: {e}"))?;
        if n == 0 {
            break;
        }
        if out.len() + n > limit {
            return Err(format!("HTTPS response exceeds {limit} bytes"));
        }
        out.extend_from_slice(&buf[..n]);
    }
    Ok(out)
}

impl ZedHttpHandler for PublicHttpsTransport {
    fn fetch(
        &self,
        req: &ZedHttpRequest,
        deadline: Instant,
        cancel: &AtomicBool,
    ) -> Result<ZedHttpResponseData, String> {
        let mut response = perform_with_redirects(req, deadline, cancel)?;
        let headers = extract_headers(&response);
        let reader = response.body_mut().as_reader();
        let body = read_bounded_bytes(reader, MAX_FETCH_RESPONSE, deadline, cancel)?;
        Ok(ZedHttpResponseData { headers, body })
    }

    fn fetch_stream(
        &self,
        req: &ZedHttpRequest,
        deadline: Instant,
        cancel: &AtomicBool,
    ) -> Result<ZedHttpResponseStreamData, String> {
        let response = perform_with_redirects(req, deadline, cancel)?;
        let headers = extract_headers(&response);
        let reader = Box::new(response.into_body().into_reader().take(MAX_DOWNLOAD_BYTES));
        Ok(ZedHttpResponseStreamData { headers, reader })
    }
}

/// Download a file payload via `handler` using GET with safe redirect following.
pub(crate) fn download_bytes(
    handler: &dyn ZedHttpHandler,
    url: &str,
    deadline: Instant,
    cancel: &AtomicBool,
) -> Result<Vec<u8>, String> {
    let req = ZedHttpRequest {
        method: ZedHttpMethod::Get,
        url: url.to_owned(),
        headers: Vec::new(),
        body: None,
        redirect_policy: ZedRedirectPolicy::FollowLimit(5),
    };
    let stream = handler.fetch_stream(&req, deadline, cancel)?;
    read_bounded_bytes(stream.reader, MAX_DOWNLOAD_BYTES as usize, deadline, cancel)
}

fn validate_github_repo(repo: &str) -> Result<(&str, &str), String> {
    let (owner, name) = repo
        .split_once('/')
        .ok_or_else(|| format!("Expected GitHub repo '<owner>/<name>', got '{repo}'"))?;
    let valid_part = |s: &str| {
        !s.is_empty()
            && !matches!(s, "." | "..")
            && s.len() <= 128
            && s.bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
    };
    if !valid_part(owner) || !valid_part(name) || name.contains('/') {
        return Err(format!("Invalid GitHub repository identifier '{repo}'"));
    }
    Ok((owner, name))
}

#[derive(serde::Deserialize)]
struct GithubApiRelease {
    tag_name: String,
    #[serde(default)]
    prerelease: bool,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    assets: Vec<GithubApiAsset>,
}

#[derive(serde::Deserialize)]
struct GithubApiAsset {
    name: String,
    browser_download_url: String,
    #[serde(default)]
    digest: Option<String>,
}

fn to_release(r: GithubApiRelease) -> ZedGithubRelease {
    ZedGithubRelease {
        version: r.tag_name,
        assets: r
            .assets
            .into_iter()
            .map(|a| ZedGithubReleaseAsset {
                name: a.name,
                download_url: a.browser_download_url,
                digest: a.digest,
            })
            .collect(),
    }
}

pub(crate) fn latest_github_release(
    handler: &dyn ZedHttpHandler,
    repo: &str,
    options: ZedGithubReleaseOptions,
    deadline: Instant,
    cancel: &AtomicBool,
) -> Result<ZedGithubRelease, String> {
    let (owner, name) = validate_github_repo(repo)?;
    let url = format!("https://api.github.com/repos/{owner}/{name}/releases?per_page=20");
    let req = ZedHttpRequest {
        method: ZedHttpMethod::Get,
        url,
        headers: vec![
            ("accept".into(), "application/vnd.github+json".into()),
            ("user-agent".into(), "open-deveco-zed-host".into()),
        ],
        body: None,
        redirect_policy: ZedRedirectPolicy::FollowLimit(3),
    };
    let resp = handler.fetch(&req, deadline, cancel)?;
    let releases: Vec<GithubApiRelease> = serde_json::from_slice(&resp.body)
        .map_err(|e| format!("Failed parsing GitHub releases for '{repo}': {e}"))?;
    let selected = releases
        .into_iter()
        .find(|r| {
            !r.draft
                && (options.pre_release || !r.prerelease)
                && (!options.require_assets || !r.assets.is_empty())
        })
        .ok_or_else(|| format!("No matching GitHub release found for '{repo}'"))?;
    Ok(to_release(selected))
}

pub(crate) fn github_release_by_tag_name(
    handler: &dyn ZedHttpHandler,
    repo: &str,
    tag: &str,
    deadline: Instant,
    cancel: &AtomicBool,
) -> Result<ZedGithubRelease, String> {
    let (owner, name) = validate_github_repo(repo)?;
    if tag.is_empty()
        || tag.len() > 200
        || tag.contains(['/', '\\', '?', '#', '\0'])
        || tag.chars().any(char::is_control)
    {
        return Err(format!("Invalid GitHub release tag '{tag}'"));
    }
    let url = format!("https://api.github.com/repos/{owner}/{name}/releases/tags/{tag}");
    let req = ZedHttpRequest {
        method: ZedHttpMethod::Get,
        url,
        headers: vec![
            ("accept".into(), "application/vnd.github+json".into()),
            ("user-agent".into(), "open-deveco-zed-host".into()),
        ],
        body: None,
        redirect_policy: ZedRedirectPolicy::FollowLimit(3),
    };
    let resp = handler.fetch(&req, deadline, cancel)?;
    let release: GithubApiRelease = serde_json::from_slice(&resp.body)
        .map_err(|e| format!("Failed parsing GitHub release '{tag}' for '{repo}': {e}"))?;
    Ok(to_release(release))
}
