//! Event timestamps and ResourceTiming.requestTime use monotonic seconds.
//! Remaining ResourceTiming fields are millisecond offsets, -1 if unavailable.
use super::{Entry, Kind, Phase, Value, number};

pub(super) fn millis(v: &Value) -> Option<u64> {
    let ms = v.as_f64().or_else(|| v.as_str()?.parse().ok())? * 1000.;
    (0.0..u64::MAX as f64)
        .contains(&ms)
        .then(|| ms.round() as u64)
}

pub(super) fn push(phases: &mut Vec<Phase>, kind: Kind, start: u64, end: u64) {
    if end > start {
        phases.push(Phase {
            kind,
            offset_ms: start,
            duration_ms: end - start,
        });
    }
}

pub(super) fn response(entry: &mut Entry, timing: &Value) -> u64 {
    let origin = millis(&timing["requestTime"]).unwrap_or(entry.start_ms);
    let offset = |key: &str| {
        let value = number(&timing[key])?;
        Some(
            origin
                .saturating_add(value)
                .saturating_sub(entry.start_ms)
                .min(entry.duration_ms),
        )
    };
    let headers = offset("receiveHeadersEnd")
        .or_else(|| offset("receiveHeadersStart"))
        .unwrap_or(entry.duration_ms);
    let mut cursor = 0;
    let phases = &mut entry.phases;
    phases.clear();
    let mut phase = |kind, start: Option<u64>, end: Option<u64>| {
        let (Some(a), Some(b)) = (start, end) else {
            return;
        };
        let a = a.max(cursor).min(headers);
        let b = b.min(headers);
        if b <= a {
            return;
        }
        push(phases, Kind::Queue, cursor, a);
        push(phases, kind, a, b);
        cursor = b;
    };
    phase(Kind::Dns, offset("dnsStart"), offset("dnsEnd"));
    let (connect, connected) = (offset("connectStart"), offset("connectEnd"));
    match (offset("sslStart"), offset("sslEnd")) {
        (Some(start), Some(end)) if end > start => {
            // TLS is nested in connectTime. Never count it twice.
            phase(Kind::Connect, connect, Some(start));
            phase(Kind::Tls, Some(start), Some(end));
            phase(Kind::Connect, Some(end), connected);
        }
        _ => phase(Kind::Connect, connect, connected),
    }
    phase(Kind::Send, offset("sendStart"), offset("sendEnd"));
    push(phases, Kind::Wait, cursor, headers);
    headers
}
