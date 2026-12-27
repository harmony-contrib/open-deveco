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
    ZedRegistry {
        registry_host: String,
        registry_is_loopback: bool,
    },
    GitHubArchive {
        allow_loopback: bool,
    },
}

pub(super) fn is_loopback_host(host: &str) -> bool {
    let trimmed = host.trim_end_matches('.');
    trimmed == "127.0.0.1" || trimmed == "[::1]" || trimmed == "::1"
}

fn normalized_host(host: &str) -> String {
    host.trim_end_matches('.').to_ascii_lowercase()
}

pub(super) fn is_allowed_zed_cdn_host(host: &str) -> bool {
    let h = normalized_host(host);
    h == "zed.dev"
        || h.ends_with(".zed.dev")
        || matches!(
            h.as_str(),
            "github.com"
                | "codeload.github.com"
                | "objects.githubusercontent.com"
                | "release-assets.githubusercontent.com"
                | "github-releases.githubusercontent.com"
                | "raw.githubusercontent.com"
        )
}

pub(super) fn is_allowed_github_host(host: &str) -> bool {
    let h = normalized_host(host);
    matches!(
        h.as_str(),
        "github.com"
            | "www.github.com"
            | "codeload.github.com"
            | "objects.githubusercontent.com"
            | "release-assets.githubusercontent.com"
            | "github-releases.githubusercontent.com"
            | "raw.githubusercontent.com"
    )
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

/// Strictly enforce host + TLS / loopback rules on starting URLs and every redirect hop.
pub(super) fn validate_target_url(raw: &str, policy: &RedirectPolicy) -> Result<Uri, String> {
    let uri = parse_safe_uri(raw)?;
    validate_uri(&uri, policy)?;
    Ok(uri)
}

fn validate_uri(uri: &Uri, policy: &RedirectPolicy) -> Result<(), String> {
    let host = uri
        .host()
        .ok_or_else(|| "Marketplace URL is missing host".to_owned())?;
    let scheme = uri.scheme_str();
    let host_is_loopback = is_loopback_host(host);

    match policy {
        RedirectPolicy::ZedRegistry {
            registry_host,
            registry_is_loopback,
        } => {
            if host_is_loopback {
                if !*registry_is_loopback {
                    return Err(format!(
                        "Disallowed loopback host `{host}` for HTTPS registry `{registry_host}`"
                    ));
                }
                if !matches!(scheme, Some("http" | "https")) {
                    return Err("Loopback test registry requires HTTP or HTTPS".into());
                }
                return Ok(());
            }
            if scheme != Some("https") {
                return Err(format!("Registry target `{host}` must use HTTPS"));
            }
            let target_norm = normalized_host(host);
            let reg_norm = normalized_host(registry_host);
            if (!*registry_is_loopback && target_norm == reg_norm) || is_allowed_zed_cdn_host(host)
            {
                Ok(())
            } else {
                Err(format!(
                    "Disallowed Zed registry download/icon host `{host}`"
                ))
            }
        }
        RedirectPolicy::GitHubArchive { allow_loopback } => {
            if host_is_loopback {
                if !*allow_loopback {
                    return Err(format!(
                        "Disallowed loopback redirect target `{host}` for GitHub archive"
                    ));
                }
                if !matches!(scheme, Some("http" | "https")) {
                    return Err("Loopback test archive requires HTTP or HTTPS".into());
                }
                return Ok(());
            }
            if scheme != Some("https") {
                return Err(format!("GitHub archive target `{host}` must use HTTPS"));
            }
            if is_allowed_github_host(host) {
                Ok(())
            } else {
                Err(format!("Disallowed GitHub download host `{host}`"))
            }
        }
    }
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

/// Fetch bounded bytes from an HTTPS or loopback-mock URL while enforcing policy on starting URL and every redirect hop.
pub(super) fn fetch_bytes(
    initial_url: &str,
    proxy: Option<&str>,
    deadline: Instant,
    limit: u64,
    policy: &RedirectPolicy,
    accept: &str,
) -> Result<Vec<u8>, String> {
    let mut current = validate_target_url(initial_url, policy)?;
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
            validate_uri(&next, policy)?;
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
