//! Inspector and optional app-provided diagnostics share one redaction boundary.
use open_deveco_core::{CoreResult, HiLogEntry, NetworkCapture, NetworkCaptureEntry, NetworkLog};
use serde_json::Value;
use std::sync::Arc;

pub(super) mod inspector;

pub(super) struct Capture(pub Arc<dyn NetworkLog>);

impl NetworkCapture for Capture {
    fn drain(&self) -> CoreResult<Vec<NetworkCaptureEntry>> {
        Ok(self.0.drain()?.iter().filter_map(parse).collect())
    }
}

fn sensitive(key: &str) -> bool {
    // An encoded query key can disguise an otherwise recognizable secret.
    if key.contains('%') {
        return true;
    }
    let key = key.to_ascii_lowercase().replace('_', "-");
    if matches!(
        key.as_str(),
        "key" | "code" | "sig" | "auth" | "pwd" | "passwd" | "pin"
    ) {
        return true;
    }
    [
        "authorization",
        "cookie",
        "password",
        "token",
        "secret",
        "api-key",
        "apikey",
        "session",
        "signature",
        "credential",
        "csrf",
        "xsrf",
    ]
    .iter()
    .any(|s| key.contains(s))
}

fn redact(value: &mut Value) {
    match value {
        Value::Object(fields) => {
            for (key, v) in fields {
                if sensitive(key) {
                    *v = Value::String("•••".to_owned())
                } else {
                    redact(v)
                }
            }
        }
        Value::Array(items) => items.iter_mut().for_each(redact),
        Value::String(s) => *s = plain(s),
        _ => (),
    }
}

fn plain(s: &str) -> String {
    if let Some(url) = url(s) {
        return url;
    }
    let lower = s.to_ascii_lowercase();
    if lower.starts_with("bearer ")
        || lower.starts_with("basic ")
        || s.contains("://") && s.contains('@')
        || s.split(['&', ';', '\n']).any(|part| {
            part.split_once(['=', ':'])
                .is_some_and(|(key, _)| sensitive(key.trim()))
        })
        || lower.contains("content-disposition: form-data")
    {
        return "•••".into();
    }
    s.to_owned()
}

fn preview(value: &Value, headers: bool) -> String {
    let mut text = rendered(value, headers);
    const MAX: usize = 16 * 1024;
    if text.len() > MAX {
        text.truncate(text.floor_char_boundary(MAX));
        text.push('…');
        text.shrink_to_fit();
    }
    text
}

fn rendered(value: &Value, headers: bool) -> String {
    if value.is_null() {
        return String::new();
    }
    let mut item = if let Some(s) = value.as_str() {
        if let Ok(v) = serde_json::from_str::<Value>(s) {
            v
        } else if headers {
            return s
                .lines()
                .map(|row| match row.split_once(':') {
                    Some((key, _)) if sensitive(key) => format!("{key}: •••"),
                    Some((key, value)) => format!("{key}: {}", plain(value.trim())),
                    None => "•••".to_owned(),
                })
                .collect::<Vec<_>>()
                .join("\n");
        } else {
            return plain(s);
        }
    } else {
        value.clone()
    };
    redact(&mut item);
    if headers && let Some(fields) = item.as_object() {
        return fields
            .iter()
            .map(|(key, v)| {
                format!(
                    "{key}: {}",
                    v.as_str()
                        .map(str::to_owned)
                        .unwrap_or_else(|| v.to_string())
                )
            })
            .collect::<Vec<_>>()
            .join("\n");
    }
    format!("{item:#}")
}

fn url(raw: &str) -> Option<String> {
    let (scheme, body) = raw.split_once("://")?;
    if !matches!(scheme, "http" | "https")
        || raw.contains(char::is_whitespace)
        || raw.contains(char::is_control)
    {
        return None;
    }
    let body = body.split('#').next()?;
    let host_end = body.find(['/', '?']).unwrap_or(body.len());
    let host = body[..host_end]
        .rsplit('@')
        .next()
        .filter(|s| !s.is_empty())?;
    let suffix = &body[host_end..];
    let mut out = format!("{scheme}://{host}{}", suffix.split('?').next()?);
    if let Some((_, query)) = suffix.split_once('?') {
        out.push('?');
        out.push_str(
            &query
                .split('&')
                .map(|pair| match pair.split_once('=') {
                    Some((key, _)) if sensitive(key) => format!("{key}=•••"),
                    _ => pair.to_owned(),
                })
                .collect::<Vec<_>>()
                .join("&"),
        );
    }
    Some(out)
}

fn number(v: &Value) -> Option<u64> {
    v.as_u64().or_else(|| v.as_str()?.parse().ok()).or_else(|| {
        v.as_f64()
            .filter(|v| *v >= 0. && *v <= u64::MAX as f64)
            .map(|v| v.round() as u64)
    })
}

fn time(timestamp: &str) -> Option<u64> {
    let (_, clock) = timestamp.split_once(' ')?;
    let mut parts = clock.split([':', '.']);
    let mut next = || parts.next()?.parse::<u64>().ok();
    let (h, m, s, ms) = (next()?, next()?, next()?, next()?);
    if h > 23 || m > 59 || s > 59 || ms > 999 {
        return None;
    }
    Some(((h * 60 + m) * 60 + s) * 1000 + ms)
}

fn parse(log: &HiLogEntry) -> Option<NetworkCaptureEntry> {
    let start = log.message.find('{')?;
    let v: Value = serde_json::from_str(log.message.get(start..)?).ok()?;
    let value = |key: &str, part: &str, field: &str| v.get(key).unwrap_or(&v[part][field]);
    let method = value("method", "request", "method")
        .as_str()?
        .to_ascii_uppercase();
    if method.is_empty()
        || method.len() > 24
        || !method.bytes().all(|c| c.is_ascii_uppercase() || c == b'-')
    {
        return None;
    }
    let url = url(value("url", "request", "url").as_str()?)?;
    let status = u16::try_from(
        number(value("status", "response", "status"))
            .or_else(|| number(&v["statusCode"]))
            .or_else(|| number(&v["responseCode"]))
            .or_else(|| number(&v["response"]["statusCode"]))?,
    )
    .ok()?;
    if status != 0 && !(100..600).contains(&status) {
        return None;
    }
    let start_ms = number(&v["startTime"]).or_else(|| number(&v["startMs"]));
    let duration_ms = number(&v["duration"])
        .or_else(|| number(&v["durationMs"]))
        .or_else(|| number(&v["endTime"])?.checked_sub(start_ms?))?;
    let start_ms = start_ms.or_else(|| Some(time(&log.timestamp)?.saturating_sub(duration_ms)))?;
    Some(NetworkCaptureEntry {
        method,
        url,
        status,
        start_ms,
        duration_ms,
        request_headers: preview(value("requestHeaders", "request", "headers"), true),
        response_headers: preview(value("responseHeaders", "response", "headers"), true),
        request_body: preview(value("requestBody", "request", "body"), false),
        response_body: preview(value("responseBody", "response", "body"), false),
        complete: true,
        ..Default::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    fn event(message: &str) -> Option<NetworkCaptureEntry> {
        parse(&HiLogEntry {
            timestamp: "12-19 10:05:12.330".into(),
            pid: 3,
            tid: 3,
            level: open_deveco_core::HiLogLevel::Info,
            domain: "A".into(),
            tag: "Network".into(),
            message: message.into(),
            raw: String::new(),
        })
    }

    #[test]
    fn extracts_json_timing_and_removes_credentials_before_publishing() {
        let item=event(r#"http {"request":{"method":"post","url":"https://user:private@example.test/a?id=3&access_token=private","headers":{"Authorization":"private"},"body":{"password":"private"}},"response":{"statusCode":201,"headers":"Set-Cookie: private","body":"{\"ok\":true}"},"startTime":100,"endTime":123}"#).unwrap();
        assert_eq!((item.status, item.duration_ms), (201, 23));
        assert!(item.url.contains("id=3"));
        assert!(item.response_body.contains("\"ok\": true"));
        assert!(!format!("{item:?}").contains("private"));
    }

    #[test]
    fn accepts_flat_hilog_records_and_ignores_unrelated_diagnostics() {
        let item=event(r#"{"method":"GET","url":"http://example.test","durationMs":42,"responseCode":200,"responseBody":"welcome"}"#).unwrap();
        assert_eq!(item.start_ms, 36_312_288);
        assert_eq!(item.response_body, "welcome");
        assert!(event("HTTP 200").is_none());
        assert!(
            event(r#"{"method":"GET","url":"file:///tmp","duration":1,"status":200}"#).is_none()
        );
    }
}
