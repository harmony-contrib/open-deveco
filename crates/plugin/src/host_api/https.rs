//! One-shot GET only. The resolver filters the addresses passed directly to
//! the connector, avoiding a second DNS lookup after validation.
use std::{
    io::Read,
    net::IpAddr,
    time::{Duration, Instant},
};
use ureq::{
    Agent, Error,
    config::Config,
    http::Uri,
    unversioned::{
        resolver::{DefaultResolver, ResolvedSocketAddrs, Resolver},
        transport::{DefaultConnector, NextTimeout},
    },
};

pub(super) fn validate_host(host: &str) -> Result<(), String> {
    if host.len() > 253
        || !host.contains('.')
        || host.split('.').any(|label| {
            label.is_empty()
                || label.len() > 63
                || label.starts_with('-')
                || label.ends_with('-')
                || !label
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        })
        || host.rsplit('.').next().is_none_or(|tld| {
            !tld.as_bytes()[0].is_ascii_lowercase()
                || matches!(
                    tld,
                    "localhost" | "local" | "internal" | "home" | "lan" | "arpa" | "onion"
                )
        })
    {
        return Err("Expected an exact lowercase public DNS host".into());
    }
    Ok(())
}

fn endpoint(hosts: &[String], url: &str) -> Result<Uri, String> {
    if url.len() > 2048 || url.contains(['#', '\\']) || !url.starts_with("https://") {
        return Err("Expected a bounded HTTPS URL".into());
    }
    let uri: Uri = url.parse().map_err(|_| "Invalid HTTPS URL")?;
    let authority = uri.authority().ok_or("Missing HTTPS authority")?.as_str();
    let host = authority.strip_suffix(":443").unwrap_or(authority);
    validate_host(host)?;
    if !hosts.iter().any(|allowed| allowed == host) {
        return Err("HTTPS host outside approved network scopes".into());
    }
    Ok(uri)
}

fn public(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => !matches!(
            ip.octets(),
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
        // Accept only global unicast, excluding transition and documentation
        // ranges. This also excludes IPv4-mapped, link-local and ULA addresses.
        IpAddr::V6(ip) => {
            matches!(ip.segments()[0], 0x2000..=0x3fff)
                && !matches!(
                    ip.segments(),
                    [0x2001, 0..=0x1ff | 0xdb8, ..] | [0x2002, ..] | [0x3fff, 0..=0xfff, ..]
                )
        }
    }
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
            .any(|addr| addr.port() != 443 || !public(addr.ip()))
        {
            return Err(Error::HostNotFound);
        }
        Ok(addrs)
    }
}

pub(super) fn download(hosts: &[String], url: &str, deadline: Instant) -> Result<Vec<u8>, String> {
    let uri = endpoint(hosts, url)?;
    let budget = deadline
        .checked_duration_since(Instant::now())
        .ok_or("Download deadline elapsed")?;
    let config = Agent::config_builder()
        .https_only(true)
        .proxy(None)
        .max_redirects(0)
        .max_response_header_size(16 << 10)
        .timeout_global(Some(budget.min(Duration::from_millis(1500))))
        .timeout_resolve(Some(Duration::from_millis(500)))
        .build();
    let agent = Agent::with_parts(config, DefaultConnector::new(), PublicDns);
    let mut response = agent
        .get(uri)
        .header("Accept-Encoding", "identity")
        .call()
        .map_err(|_| "HTTPS request failed or timed out")?;
    if !response.status().is_success() || response.headers().contains_key("Content-Encoding") {
        return Err("Expected an uncompressed successful HTTPS response".into());
    }
    const LIMIT: usize = 256 << 10;
    let mut bytes = Vec::new();
    response
        .body_mut()
        .as_reader()
        .take(LIMIT as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| "Failed to read HTTPS response")?;
    if bytes.len() > LIMIT {
        return Err("HTTPS response exceeds 256 KiB".into());
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strict_https_authority_and_public_addresses() {
        let hosts = ["example.org".to_string()];
        for url in ["https://example.org:443/data?q=x", "https://example.org"] {
            assert!(endpoint(&hosts, url).is_ok());
        }
        for url in [
            "http://example.org",
            "https://example.org:80",
            "https://example.org.evil.test/",
            "https://other@example.org/",
            "https://example.org@other.net/",
            "https://example.org\\@other.net",
            "https://127.0.0.1",
            "https://[::1]",
        ] {
            assert!(endpoint(&hosts, url).is_err(), "{url}");
        }
        for ip in [
            "0.0.0.0",
            "127.0.0.1",
            "192.168.1.1",
            "10.0.0.1",
            "172.20.1.1",
            "100.64.1.1",
            "169.254.169.254",
            "::1",
            "::ffff:127.0.0.1",
            "fc00::1",
            "fe80::1",
            "2002:7f00:1::1",
            "2001:db8::1",
        ] {
            assert!(!public(ip.parse().unwrap()), "{ip}");
        }
        assert!(public("1.1.1.1".parse().unwrap()));
        assert!(public("2606:4700:4700::1111".parse().unwrap()));
    }
}
