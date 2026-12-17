//! 设备侧 `/data/log/faultlog/` 崩溃与冻屏日志摘要解析。

use open_deveco_core::FaultLogSummary;

/// 解析单份 OpenHarmony FaultLog 文本（兼容 `jscrash` / `cppcrash` / `appfreeze`）。
pub fn parse_faultlog_text(name: &str, raw: &str) -> FaultLogSummary {
    let kind = infer_fault_kind(name, raw);
    let mut timestamp = String::new();
    let mut reason = String::new();
    let mut process = String::new();

    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if timestamp.is_empty()
            && let Some(val) = strip_kv(trimmed, "Timestamp")
        {
            timestamp = val.to_owned();
        }
        if process.is_empty()
            && let Some(val) =
                strip_kv(trimmed, "Process name").or_else(|| strip_kv(trimmed, "Module name"))
        {
            process = val.to_owned();
        }
        if reason.is_empty()
            && let Some(val) = strip_kv(trimmed, "Reason")
                .or_else(|| strip_kv(trimmed, "Error message"))
                .or_else(|| strip_kv(trimmed, "Error name"))
        {
            reason = val.to_owned();
        }
    }

    let summary = match (process.is_empty(), reason.is_empty()) {
        (false, false) => format!("{process}: {reason}"),
        (false, true) => process,
        (true, false) => reason,
        (true, true) => raw
            .lines()
            .map(str::trim)
            .find(|l| !l.is_empty())
            .unwrap_or("empty faultlog")
            .to_owned(),
    };

    let raw_excerpt: String = raw
        .lines()
        .take(24)
        .collect::<Vec<_>>()
        .join("\n");

    FaultLogSummary {
        name: name.to_owned(),
        kind,
        timestamp,
        summary,
        raw_excerpt,
    }
}

fn infer_fault_kind(name: &str, raw: &str) -> String {
    let lower_name = name.to_ascii_lowercase();
    if lower_name.contains("jscrash") || raw.contains("Error name:") {
        "jscrash".to_owned()
    } else if lower_name.contains("cppcrash") || raw.contains("Signal:") {
        "cppcrash".to_owned()
    } else if lower_name.contains("appfreeze") || raw.contains("THREAD_BLOCK") {
        "appfreeze".to_owned()
    } else {
        "faultlog".to_owned()
    }
}

fn strip_kv<'a>(line: &'a str, key: &str) -> Option<&'a str> {
    let rest = line.strip_prefix(key)?;
    let rest = rest.trim_start();
    let val = rest.strip_prefix(':')?.trim();
    (!val.is_empty()).then_some(val)
}
