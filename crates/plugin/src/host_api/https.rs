//! Restricted HTTPS transport shared by legacy downloads and multi-method
//! requests. Requests use only allowlisted headers and an exact host scope.
//! The resolver filters addresses passed directly to the connector, avoiding a
//! second DNS lookup after validation.

use open_deveco_core::plugin::host::{HttpMethod, HttpResponse};
use std::{
    collections::BTreeMap,
    io::Read,
    net::IpAddr,
    sync::atomic::{AtomicBool, Ordering},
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

const MAX_HEADERS: usize = 16;
const MAX_HEADER_NAME: usize = 64;
const MAX_HEADER_VALUE: usize = 1024;
const MAX_REQUEST_BODY: usize = 256 << 10;
const MAX_RESPONSE: usize = 1 << 20;
const MAX_RESPONSE_HEADERS: usize = 64;
const MAX_REQUEST_TIMEOUT: Duration = Duration::from_secs(20);

/// Request headers a plugin may set. Anything else (notably Host, Cookie,
/// Proxy-Authorization and hop-by-hop headers) is rejected.
const ALLOWED_HEADERS: &[&str] = &[
    "accept",
    "accept-language",
    "authorization",
    "cache-control",
    "content-type",
    "if-match",
    "if-modified-since",
    "if-none-match",
    "user-agent",
    "x-api-key",
    "x-auth-token",
    "x-client-version",
    "x-correlation-id",
    "x-request-id",
];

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

pub(super) struct Prepared {
    pub(super) method: HttpMethod,
    pub(super) uri: Uri,
    pub(super) headers: Vec<(String, String)>,
    pub(super) body: Option<String>,
}

fn validate_header(name: &str, value: &str) -> Result<(String, String), String> {
    let lower = name.to_ascii_lowercase();
    if lower.is_empty()
        || lower.len() > MAX_HEADER_NAME
        || !lower
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
    {
        return Err("Invalid HTTPS request header name".into());
    }
    if !ALLOWED_HEADERS.contains(&lower.as_str()) {
        return Err(format!("HTTPS request header not allowed: {lower}"));
    }
    if value.is_empty() || value.len() > MAX_HEADER_VALUE || value.chars().any(char::is_control) {
        return Err("Invalid HTTPS request header value".into());
    }
    Ok((lower, value.to_owned()))
}

pub(super) fn prepare(
    hosts: &[String],
    method: HttpMethod,
    url: &str,
    headers: &BTreeMap<String, String>,
    body: Option<&str>,
) -> Result<Prepared, String> {
    let uri = endpoint(hosts, url)?;
    if headers.len() > MAX_HEADERS {
        return Err("Too many HTTPS request headers".into());
    }
    let mut normalized = BTreeMap::new();
    for (name, value) in headers {
        let (name, value) = validate_header(name, value)?;
        if normalized.insert(name.clone(), value).is_some() {
            return Err(format!("Duplicate HTTPS request header: {name}"));
        }
    }
    let body = body.filter(|value| !value.is_empty());
    if let Some(body) = body {
        if !matches!(method, HttpMethod::Post | HttpMethod::Put) {
            return Err("Only POST and PUT requests may send a body".into());
        }
        if body.len() > MAX_REQUEST_BODY {
            return Err("HTTPS request body exceeds 256 KiB".into());
        }
    }
    Ok(Prepared {
        method,
        uri,
        headers: normalized.into_iter().collect(),
        body: body.map(str::to_owned),
    })
}

fn agent(deadline: Instant) -> Result<Agent, String> {
    let budget = deadline
        .checked_duration_since(Instant::now())
        .ok_or("HTTPS request deadline elapsed")?;
    if budget.is_zero() {
        return Err("HTTPS request deadline elapsed".into());
    }
    let config = Agent::config_builder()
        .https_only(true)
        .proxy(None)
        .max_redirects(0)
        .http_status_as_error(false)
        .max_response_header_size(16 << 10)
        .timeout_global(Some(budget.min(MAX_REQUEST_TIMEOUT)))
        .timeout_resolve(Some(budget.min(Duration::from_millis(500))))
        .timeout_connect(Some(budget.min(Duration::from_secs(5))))
        .build();
    Ok(Agent::with_parts(
        config,
        DefaultConnector::new(),
        PublicDns,
    ))
}

fn apply_headers<B>(
    mut builder: RequestBuilder<B>,
    headers: &[(String, String)],
) -> RequestBuilder<B> {
    for (name, value) in headers {
        builder = builder.header(name.as_str(), value.as_str());
    }
    builder.header("Accept-Encoding", "identity")
}

fn send_once(agent: &Agent, request: &Prepared) -> Result<ureq::http::Response<ureq::Body>, Error> {
    let uri = request.uri.clone();
    match request.method {
        HttpMethod::Get => apply_headers(agent.get(uri), &request.headers).call(),
        HttpMethod::Delete => apply_headers(agent.delete(uri), &request.headers).call(),
        HttpMethod::Post => {
            let builder = apply_headers(agent.post(uri), &request.headers);
            match request.body.as_deref() {
                Some(body) => builder.send(body),
                None => builder.send_empty(),
            }
        }
        HttpMethod::Put => {
            let builder = apply_headers(agent.put(uri), &request.headers);
            match request.body.as_deref() {
                Some(body) => builder.send(body),
                None => builder.send_empty(),
            }
        }
    }
}

fn retryable(error: &Error, method: HttpMethod) -> bool {
    matches!(
        method,
        HttpMethod::Get | HttpMethod::Put | HttpMethod::Delete
    ) && matches!(
        error,
        Error::Io(io)
            if matches!(
                io.kind(),
                std::io::ErrorKind::ConnectionRefused
                    | std::io::ErrorKind::ConnectionReset
                    | std::io::ErrorKind::ConnectionAborted
                    | std::io::ErrorKind::Interrupted
            )
    )
}

fn send(
    request: &Prepared,
    deadline: Instant,
    cancel: &AtomicBool,
) -> Result<ureq::http::Response<ureq::Body>, String> {
    let attempts = if request.method == HttpMethod::Post {
        1
    } else {
        2
    };
    let mut last_error = false;
    for attempt in 0..attempts {
        if cancel.load(Ordering::Acquire) {
            return Err("Task cancelled".into());
        }
        if Instant::now() >= deadline {
            return Err("HTTPS request failed or timed out".into());
        }
        let agent = agent(deadline)?;
        match send_once(&agent, request) {
            Ok(response) => return Ok(response),
            Err(error) => {
                last_error = true;
                let remaining = deadline
                    .checked_duration_since(Instant::now())
                    .unwrap_or_default();
                if attempt + 1 < attempts
                    && retryable(&error, request.method)
                    && remaining > Duration::from_millis(500)
                {
                    std::thread::sleep(Duration::from_millis(100));
                    continue;
                }
                break;
            }
        }
    }
    if last_error {
        Err("HTTPS request failed or timed out".into())
    } else {
        Err("HTTPS request failed".into())
    }
}

fn read_bounded(
    reader: &mut impl Read,
    limit: usize,
    deadline: Instant,
    cancel: &AtomicBool,
) -> Result<Vec<u8>, String> {
    let mut bytes = Vec::new();
    let mut chunk = [0u8; 16 << 10];
    loop {
        if cancel.load(Ordering::Acquire) {
            return Err("Task cancelled".into());
        }
        if Instant::now() >= deadline {
            return Err("HTTPS response timed out".into());
        }
        let read = reader
            .read(&mut chunk)
            .map_err(|_| "Failed to read HTTPS response")?;
        if read == 0 {
            break;
        }
        if bytes.len() + read > limit {
            let label = if limit == MAX_RESPONSE {
                "1 MiB".to_owned()
            } else {
                format!("{limit} bytes")
            };
            return Err(format!("HTTPS response exceeds {label}"));
        }
        bytes.extend_from_slice(&chunk[..read]);
    }
    Ok(bytes)
}

fn response_headers(
    response: &ureq::http::Response<ureq::Body>,
) -> Result<BTreeMap<String, String>, String> {
    if response.headers().contains_key("content-encoding") {
        return Err("Expected an uncompressed HTTPS response".into());
    }
    if let Some(length) = response
        .headers()
        .get("content-length")
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.parse::<usize>().ok())
        && length > MAX_RESPONSE
    {
        return Err("HTTPS response exceeds 1 MiB".into());
    }
    let mut headers = BTreeMap::new();
    for (name, value) in response.headers().iter().take(MAX_RESPONSE_HEADERS) {
        if let Ok(value) = value.to_str()
            && value.len() <= MAX_HEADER_VALUE
        {
            headers.insert(name.as_str().to_ascii_lowercase(), value.to_owned());
        }
    }
    Ok(headers)
}

type ResponseParts = (u16, BTreeMap<String, String>, Vec<u8>);

fn read_response(
    response: &mut ureq::http::Response<ureq::Body>,
    deadline: Instant,
    cancel: &AtomicBool,
) -> Result<ResponseParts, String> {
    let status = response.status().as_u16();
    if (300..400).contains(&status) {
        return Err("HTTPS redirects are not allowed".into());
    }
    let headers = response_headers(response)?;
    let mut reader = response.body_mut().as_reader();
    let body = read_bounded(&mut reader, MAX_RESPONSE, deadline, cancel)?;
    Ok((status, headers, body))
}

pub(super) fn request(
    hosts: &[String],
    method: HttpMethod,
    url: &str,
    headers: &BTreeMap<String, String>,
    body: Option<&str>,
    deadline: Instant,
    cancel: &AtomicBool,
) -> Result<HttpResponse, String> {
    let prepared = prepare(hosts, method, url, headers, body)?;
    let mut response = send(&prepared, deadline, cancel)?;
    let (status, headers, bytes) = read_response(&mut response, deadline, cancel)?;
    let body =
        String::from_utf8(bytes).map_err(|_| "Expected a UTF-8 HTTPS response".to_owned())?;
    Ok(HttpResponse {
        status,
        headers,
        body,
    })
}

pub(super) fn download(
    hosts: &[String],
    url: &str,
    deadline: Instant,
    cancel: &AtomicBool,
) -> Result<Vec<u8>, String> {
    let prepared = prepare(hosts, HttpMethod::Get, url, &BTreeMap::new(), None)?;
    let mut response = send(&prepared, deadline, cancel)?;
    let (status, _, bytes) = read_response(&mut response, deadline, cancel)?;
    if !(200..300).contains(&status) {
        return Err("Expected an uncompressed successful HTTPS response".into());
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

    #[test]
    fn requests_allow_only_safe_headers_methods_and_bodies() {
        let hosts = ["api.example.org".to_string()];
        let mut headers = BTreeMap::from([
            ("Authorization".to_string(), "Bearer token".to_string()),
            ("Content-Type".to_string(), "application/json".to_string()),
        ]);
        let prepared = prepare(
            &hosts,
            HttpMethod::Post,
            "https://api.example.org/v1/jobs",
            &headers,
            Some(r#"{"name":"demo"}"#),
        )
        .unwrap();
        assert_eq!(prepared.method, HttpMethod::Post);
        assert_eq!(prepared.body.as_deref(), Some(r#"{"name":"demo"}"#));
        assert!(
            prepared
                .headers
                .iter()
                .any(|(k, v)| k == "authorization" && v == "Bearer token")
        );
        assert!(
            prepare(
                &hosts,
                HttpMethod::Get,
                "https://api.example.org/",
                &headers,
                None
            )
            .is_ok()
        );
        assert!(
            prepare(
                &hosts,
                HttpMethod::Get,
                "https://api.example.org/",
                &headers,
                Some("x")
            )
            .is_err()
        );
        assert!(
            prepare(
                &hosts,
                HttpMethod::Delete,
                "https://api.example.org/v1/jobs",
                &headers,
                Some("")
            )
            .is_ok()
        );
        for forged in [
            ("Host", "internal.example.org"),
            ("Cookie", "session=secret"),
            ("Proxy-Authorization", "Basic x"),
            ("X-Forwarded-For", "127.0.0.1"),
            ("X-Custom", "value"),
            ("Authorization", "Bearer\r\nInjected: 1"),
        ] {
            headers = BTreeMap::from([(forged.0.to_string(), forged.1.to_string())]);
            assert!(
                prepare(
                    &hosts,
                    HttpMethod::Get,
                    "https://api.example.org/",
                    &headers,
                    None
                )
                .is_err(),
                "{forged:?}"
            );
        }
        headers = BTreeMap::new();
        assert!(
            prepare(
                &hosts,
                HttpMethod::Get,
                "https://other.example.org/",
                &headers,
                None
            )
            .is_err()
        );
        assert!(
            prepare(
                &hosts,
                HttpMethod::Post,
                "https://api.example.org/",
                &headers,
                Some(&"x".repeat(MAX_REQUEST_BODY + 1))
            )
            .is_err()
        );
        for method in [
            HttpMethod::Get,
            HttpMethod::Post,
            HttpMethod::Put,
            HttpMethod::Delete,
        ] {
            assert_eq!(method.to_string().parse::<HttpMethod>().unwrap(), method);
        }
        assert!("PATCH".parse::<HttpMethod>().is_err());
    }

    #[test]
    fn streaming_reader_enforces_size_deadline_and_cancellation() {
        let deadline = Instant::now() + Duration::from_secs(1);
        let cancel = AtomicBool::new(false);
        let mut data = std::io::Cursor::new(vec![b'a'; 32]);
        assert_eq!(
            read_bounded(&mut data, 32, deadline, &cancel)
                .unwrap()
                .len(),
            32
        );
        let mut data = std::io::Cursor::new(vec![b'a'; 33]);
        assert!(
            read_bounded(&mut data, 32, deadline, &cancel)
                .unwrap_err()
                .contains("exceeds")
        );
        let mut data = std::io::Cursor::new(vec![b'a'; 8]);
        cancel.store(true, Ordering::Release);
        assert_eq!(
            read_bounded(&mut data, 32, deadline, &cancel).unwrap_err(),
            "Task cancelled"
        );
        cancel.store(false, Ordering::Release);
        let mut data = std::io::Cursor::new(vec![b'a'; 8]);
        assert!(
            read_bounded(&mut data, 32, Instant::now(), &cancel)
                .unwrap_err()
                .contains("timed out")
        );
    }
}
