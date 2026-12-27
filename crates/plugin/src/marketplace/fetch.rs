//! Bounded HTTPS / loopback HTTP fetcher with explicit host allowlisting and manual redirects.
use std::io::Read;
use std::time::{Duration, Instant};
use ureq::http::Uri;

pub(super) const MAX_REDIRECTS: usize = 5;
pub(super) const MAX_JSON_BYTES: u64 = 16 << 20;
pub(super) const MAX_ARCHIVE_BYTES: u64 = 34 << 20;
pub(super) const MAX_ICON_BYTES: u64 = 1 << 20;

#[derive(Clone, Debug)]
pub(super) enum RedirectPolicy {
    ZedRegistry { registry_host: String },
    GitHubArchive,
}

impl RedirectPolicy {
    fn allows_redirect_host(&self, host: &str) -> bool {
        match self {
            Self::ZedRegistry { registry_host } => {
                host_matches(host, registry_host) || is_allowed_zed_cdn_host(host)
            }
            Self::GitHubArchive => is_allowed_github_host(host),
        }
    }
}

pub(super) fn is_loopback_host(host: &str) -> bool {
    let trimmed = host.trim_end_matches('.');
    trimmed == "127.0.0.1" || trimmed == "[::1]" || trimmed == "::1"
}

pub(super) fn host_matches(host: &str, domain: &str) -> bool {
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    let domain = domain.trim_end_matches('.').to_ascii_lowercase();
    !domain.is_empty() && (host == domain || host.ends_with(&format!(".{domain}")))
}

pub(super) fn is_allowed_zed_cdn_host(host: &str) -> bool {
    [
        "zed.dev",
        "cloudfront.net",
        "r2.cloudflarestorage.com",
        "storage.googleapis.com",
        "github.com",
        "githubusercontent.com",
        "s3.amazonaws.com",
    ]
    .iter()
    .any(|domain| host_matches(host, domain))
}

pub(super) fn is_allowed_github_host(host: &str) -> bool {
    [
        "github.com",
        "githubusercontent.com",
        "s3.amazonaws.com",
        "r2.cloudflarestorage.com",
        "cloudfront.net",
        "storage.googleapis.com",
    ]
    .iter()
    .any(|domain| host_matches(host, domain))
}

pub(super) fn parse_safe_uri(raw: &str) -> Result<Uri, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.contains('#') {
        return Err("Invalid marketplace URL".into());
    }
    let uri: Uri = trimmed
        .parse()
        .map_err(|_| "Invalid marketplace URL syntax".to_owned())?;
    let authority = uri
        .authority()
        .ok_or_else(|| "Marketplace URL is missing host".to_owned())?;
    if authority.as_str().contains('@') || uri.host().unwrap_or_default().is_empty() {
        return Err("Marketplace URL cannot contain userinfo".into());
    }
    Ok(uri)
}

fn resolve_location(current: &Uri, location: &str) -> Result<Uri, String> {
    let location = location.trim();
    if location.is_empty() {
        return Err("Redirect header was empty".into());
    }
    if location.starts_with('/') {
        let scheme = current
            .scheme_str()
            .ok_or_else(|| "Missing URI scheme".to_owned())?;
        let authority = current
            .authority()
            .ok_or_else(|| "Missing URI authority".to_owned())?;
        return parse_safe_uri(&format!("{scheme}://{authority}{location}"));
    }
    parse_safe_uri(location)
}

fn build_agent(proxy: Option<&str>, deadline: Instant) -> Result<ureq::Agent, String> {
    let remaining = deadline
        .checked_duration_since(Instant::now())
        .filter(|d| !d.is_zero())
        .unwrap_or(Duration::from_millis(1));
    let mut builder = ureq::Agent::config_builder()
        .max_redirects(0)
        .http_status_as_error(false)
        .timeout_global(Some(remaining));
    if let Some(proxy_raw) = proxy.map(str::trim).filter(|p| !p.is_empty()) {
        let proxy_cfg = ureq::Proxy::new(proxy_raw)
            .map_err(|err| format!("Invalid HTTP proxy `{proxy_raw}`: {err}"))?;
        builder = builder.proxy(Some(proxy_cfg));
    } else {
        builder = builder.proxy(None);
    }
    Ok(ureq::Agent::new_with_config(builder.build()))
}

/// Fetch bounded bytes from an HTTPS or loopback-mock URL while enforcing redirect host allowlists.
pub(super) fn fetch_bytes(
    initial_url: &str,
    proxy: Option<&str>,
    deadline: Instant,
    limit: u64,
    policy: &RedirectPolicy,
    accept: &str,
) -> Result<Vec<u8>, String> {
    let mut current = parse_safe_uri(initial_url)?;
    let initial_host = current
        .host()
        .ok_or_else(|| "Missing URL host".to_owned())?
        .to_owned();
    let initial_loopback = current.scheme_str() == Some("http") && is_loopback_host(&initial_host);
    if !initial_loopback && current.scheme_str() != Some("https") {
        return Err("Marketplace URL must use HTTPS (or loopback HTTP for tests)".into());
    }
    if matches!(policy, RedirectPolicy::GitHubArchive)
        && !initial_loopback
        && !is_allowed_github_host(&initial_host)
    {
        return Err(format!("Disallowed GitHub download host `{initial_host}`"));
    }

    let agent = build_agent(proxy, deadline)?;
    for hop in 0..=MAX_REDIRECTS {
        let uri_str = current.to_string();
        let mut response = agent
            .get(&uri_str)
            .header("Accept", accept)
            .header(
                "User-Agent",
                concat!("open-deveco-marketplace/", env!("CARGO_PKG_VERSION")),
            )
            .call()
            .map_err(|err| format!("Marketplace request failed: {err}"))?;

        let status = response.status().as_u16();
        if matches!(status, 301 | 302 | 303 | 307 | 308) {
            if hop == MAX_REDIRECTS {
                return Err("Too many marketplace redirects".into());
            }
            let location = response
                .headers()
                .get("location")
                .and_then(|value| value.to_str().ok())
                .ok_or_else(|| "Redirect response missing Location header".to_owned())?
                .to_owned();
            let next = resolve_location(&current, &location)?;
            let next_host = next
                .host()
                .ok_or_else(|| "Redirect URL missing host".to_owned())?;
            let next_scheme = next.scheme_str();
            if initial_loopback {
                if !matches!(next_scheme, Some("http" | "https")) || !is_loopback_host(next_host) {
                    return Err(format!(
                        "Disallowed redirect target `{next_host}` from loopback origin"
                    ));
                }
            } else {
                if next_scheme != Some("https") {
                    return Err("Refusing redirect downgrade from HTTPS".into());
                }
                if !policy.allows_redirect_host(next_host) {
                    return Err(format!("Disallowed CDN redirect host `{next_host}`"));
                }
            }
            current = next;
            continue;
        }

        if status != 200 {
            return Err(format!("Marketplace HTTP {status} for {uri_str}"));
        }

        let mut bytes = Vec::new();
        response
            .body_mut()
            .as_reader()
            .take(limit + 1)
            .read_to_end(&mut bytes)
            .map_err(|err| format!("Failed reading marketplace response: {err}"))?;
        if bytes.len() as u64 > limit {
            return Err("Marketplace response exceeded download size limit".into());
        }
        return Ok(bytes);
    }
    Err("Too many marketplace redirects".into())
}
