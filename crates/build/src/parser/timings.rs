use open_deveco_core::{
    BuildAnalysis, BuildOutcome, BuildTaskStatus, BuildTaskTiming, CoreError, CoreResult,
};
use regex::Regex;
use serde_json::Value;
use std::{
    collections::HashMap,
    fs,
    io::{ErrorKind, Read},
    path::Path,
    sync::LazyLock,
};

fn task(name: &str) -> BuildTaskTiming {
    let name = name.trim_start_matches(':');
    let (module, task) = name.split_once(':').unwrap_or(("", name));
    BuildTaskTiming {
        module: module.into(),
        task: task.into(),
        ..Default::default()
    }
}

pub(crate) fn task_timings(lines: &[String], module: &str) -> Vec<BuildTaskTiming> {
    static ANSI: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\x1b\[[0-9;]*m").unwrap());
    static TASK: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)\b(Finished|UP-TO-DATE|FROM-CACHE|CACHED|EXECUTED|FAILED|SKIPPED)\s+(:[^\s]+?)(?:\.{3})?(?:\s+after\s+(.+))?\s*$").unwrap()
    });
    static STAGE_START: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^\[(\d+/\d+)\]\s+(.+?)(?:\.\.\.|…)?\s*$").unwrap());
    static STAGE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^✓ \[(\d+/\d+)\] (.+) \((\d+(?:\.\d+)?)(ms|s)\)$").unwrap());
    static TIME: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^(\d+(?:\.\d+)?)\s*(ms|min|h|m|s)\b").unwrap());
    let clean_lines: Vec<String> = lines
        .iter()
        .map(|line| ANSI.replace_all(line, "").trim().to_owned())
        .collect();
    let mut tasks = Vec::new();
    let mut claimed = vec![false; clean_lines.len()];
    let mut active_stage: Option<(String, String, usize)> = None;
    for (idx, line) in clean_lines.iter().enumerate() {
        if let Some(stage) = STAGE.captures(line) {
            let Ok(value) = stage[3].parse::<f64>() else {
                continue;
            };
            let scale = if &stage[4] == "s" { 1000. } else { 1. };
            let step = &stage[1];
            let task_name = stage[2].trim();
            let mut log_indices = Vec::new();
            if let Some((ref start_step, ref start_task, start_idx)) = active_stage
                && start_step == step
                && start_task == task_name
            {
                for (i, is_claimed) in claimed.iter().enumerate().take(idx + 1).skip(start_idx) {
                    if !*is_claimed {
                        log_indices.push(i);
                    }
                }
            } else {
                log_indices.push(idx);
            }
            active_stage = None;
            claimed[idx] = true;
            tasks.push(BuildTaskTiming {
                module: module.to_owned(),
                task: task_name.to_owned(),
                elapsed_ms: (value * scale).round() as u64,
                log_indices,
                ..Default::default()
            });
            continue;
        }
        if let Some(captures) = TASK.captures(line) {
            let mut item = task(&captures[2]);
            item.state = match captures[1].to_ascii_uppercase().as_str() {
                "UP-TO-DATE" => BuildTaskStatus::UpToDate,
                "FROM-CACHE" | "CACHED" => BuildTaskStatus::FromCache,
                "FAILED" => BuildTaskStatus::Failed,
                "SKIPPED" => BuildTaskStatus::Skipped,
                _ => BuildTaskStatus::Executed,
            };
            item.cached = item.state.is_cached();
            let mut rest = captures.get(3).map(|m| m.as_str()).unwrap_or("").trim();
            if rest.is_empty() && !item.cached && item.state != BuildTaskStatus::Failed {
                continue;
            }
            let mut ms = 0.;
            let mut valid_time = true;
            while !rest.is_empty() {
                let Some(t) = TIME.captures(rest) else {
                    valid_time = false;
                    break;
                };
                let Ok(value) = t[1].parse::<f64>() else {
                    valid_time = false;
                    break;
                };
                ms += value
                    * match &t[2] {
                        "h" => 3600000.,
                        "m" | "min" => 60000.,
                        "s" => 1000.,
                        _ => 1.,
                    };
                rest = rest[t[0].len()..].trim();
            }
            if !valid_time {
                continue;
            }
            item.elapsed_ms = ms.round() as u64;
            item.log_indices = vec![idx];
            claimed[idx] = true;
            active_stage = None;
            tasks.push(item);
            continue;
        }
        if let Some(start) = STAGE_START.captures(line) {
            active_stage = Some((start[1].to_owned(), start[2].trim().to_owned(), idx));
        }
    }
    for (idx, line) in clean_lines.iter().enumerate() {
        if claimed[idx] {
            continue;
        }
        for item in &mut tasks {
            if item.matches_qualified_log(line) {
                item.log_indices.push(idx);
            }
        }
    }
    for item in &mut tasks {
        item.log_indices.sort_unstable();
        item.log_indices.dedup();
    }
    tasks
}

fn invalid(err: impl std::fmt::Display) -> CoreError {
    CoreError::InvalidInput(err.to_string())
}

pub(crate) fn history(root: &Path) -> CoreResult<Vec<BuildAnalysis>> {
    let dir = match fs::read_dir(root.join(".hvigor/report")) {
        Ok(dir) => dir,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(vec![]),
        Err(e) => return Err(invalid(e)),
    };
    let mut files = Vec::new();
    for entry in dir {
        let entry = entry.map_err(invalid)?;
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if name.starts_with("report-")
            && name.ends_with(".json")
            && entry.file_type().map_err(invalid)?.is_file()
        {
            files.push(entry.path());
        }
    }
    files.sort_unstable();
    let mut result = Vec::new();
    let mut error = None;
    for file in files.iter().rev().take(20) {
        match trace(file) {
            Ok(data) => result.push(data),
            Err(e) => {
                log::warn!("{}: {e}", file.display());
                error = Some(e)
            }
        }
    }
    if result.is_empty()
        && let Some(e) = error
    {
        return Err(e);
    }
    Ok(result)
}

pub(crate) fn trace(path: &Path) -> CoreResult<BuildAnalysis> {
    let mut data = Vec::new();
    const MAX: u64 = 32 * 1024 * 1024;
    fs::File::open(path)
        .map_err(invalid)?
        .take(MAX + 1)
        .read_to_end(&mut data)
        .map_err(invalid)?;
    if data.len() as u64 > MAX {
        return Err(invalid("Trace exceeds 32 MiB"));
    }
    let json: Value = serde_json::from_slice(&data).map_err(invalid)?;
    let mut report = BuildAnalysis {
        name: path
            .file_stem()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned(),
        ..Default::default()
    };
    if let Some(events) = json["events"].as_array() {
        hvigor(events, &mut report);
    } else if let Some(events) = json["traceEvents"].as_array().or_else(|| json.as_array()) {
        for e in events.iter().filter(|e| e["ph"] == "X") {
            if let (Some(name), Some(duration), Some(start)) =
                (e["name"].as_str(), e["dur"].as_f64(), e["ts"].as_f64())
            {
                let args = &e["args"];
                let mut t = task(name);
                t.elapsed_ms = (duration / 1000.).round() as u64;
                t.start_ms = Some((start / 1000.).round() as u64);
                t.category = string(&e["cat"]);
                if let Some(status) = status_value(args) {
                    t.state = status;
                } else if args["cached"] == true {
                    t.state = BuildTaskStatus::FromCache;
                }
                t.cached = t.state.is_cached();
                t.plugin = text_value(args, &["plugin", "taskGroup", "group"]);
                if t.plugin.is_empty() {
                    t.plugin = t.category.clone();
                }
                t.dependencies = dependencies_value(args);
                t.cache_miss_reason = text_value(
                    args,
                    &["cacheMissReason", "cacheReason", "missReason", "reason"],
                );
                t.always_run = always_run_value(args);
                t.thread = e["tid"].to_string().trim_matches('"').into();
                report.tasks.push(t);
            }
        }
    }
    if report.tasks.is_empty() && report.finished.is_empty() {
        return Err(invalid("No build tasks in trace"));
    }
    if report.outcome == BuildOutcome::Unknown
        && report
            .tasks
            .iter()
            .any(|t| t.state == BuildTaskStatus::Failed)
    {
        report.outcome = BuildOutcome::Failed;
    }
    let first = report
        .tasks
        .iter()
        .filter_map(|t| t.start_ms)
        .min()
        .unwrap_or_default();
    let mut span = 0;
    for t in &mut report.tasks {
        if let Some(start) = &mut t.start_ms {
            *start -= first;
            span = span.max(start.saturating_add(t.elapsed_ms));
        }
    }
    if report.elapsed_ms == 0 {
        report.elapsed_ms = span;
    }
    Ok(report)
}

fn string(v: &Value) -> String {
    v.as_str().unwrap_or_default().to_owned()
}

fn hvigor(events: &[Value], report: &mut BuildAnalysis) {
    let mut cached = HashMap::new();
    let mut duration_logs: HashMap<String, Vec<usize>> = HashMap::new();
    let mut claimed_logs = std::collections::HashSet::new();
    for e in events {
        let a = &e["additional"];
        let head = &e["head"];
        let name = head["name"].as_str().unwrap_or_default();
        if head["type"] == "log" {
            let status = log_status(name);
            if let (Some(status), Some(id)) = (status, a["durationId"].as_str()) {
                cached.insert(id.to_owned(), status);
            }
            if let Some((used, limit)) = daemon_memory(name) {
                report.daemon_memory_mb = Some(used);
                if limit.is_some() {
                    report.daemon_memory_limit_mb = limit;
                }
            }
            if report.logs.len() < 5000 {
                let log_idx = report.logs.len();
                report
                    .logs
                    .push((string(&a["logType"]), name.chars().take(1024).collect()));
                if let Some(id) = a["durationId"].as_str().filter(|id| !id.is_empty()) {
                    duration_logs
                        .entry(id.to_owned())
                        .or_default()
                        .push(log_idx);
                    claimed_logs.insert(log_idx);
                }
            }
        } else if a["markType"] == "history" {
            if let Some(state) = a["state"]
                .as_str()
                .map(str::trim)
                .filter(|state| !state.is_empty())
            {
                report.outcome = if state.eq_ignore_ascii_case("success") {
                    BuildOutcome::Succeeded
                } else {
                    BuildOutcome::Failed
                };
            }
            report.name = name.to_owned();
            let date = &a["time"];
            let n = |k: &str| date[k].as_u64().unwrap_or_default();
            if date["year"].is_number() {
                report.finished = format!(
                    "{}-{:02}-{:02} | {:02}:{:02}",
                    n("year"),
                    n("month"),
                    n("day"),
                    n("hour"),
                    n("minute")
                );
            }
            report.command = a["completeCommand"]
                .as_str()
                .and_then(|s| s.split_once("};"))
                .map(|(_, c)| c)
                .unwrap_or(name)
                .to_string();
            for (k, key) in [("Hvigor", "hvigorVersion"), ("Node", "nodeVersion")] {
                if let Some(version) = a[key].as_str() {
                    report.versions.push((k.into(), version.into()));
                }
            }
            if let Some((_, duration)) = interval(e) {
                report.elapsed_ms = duration;
            }
        } else if name == "sdkVersion" {
            report
                .versions
                .push(("SDK".into(), string(&head["description"])));
        }
    }
    for e in events.iter().filter(|e| e["head"]["type"] == "duration") {
        let a = &e["additional"];
        let Some((start, elapsed_ms)) = interval(e) else {
            continue;
        };
        let name = string(&e["head"]["name"]);
        let mut t = task(&name);
        t.nested = a["parent"].as_str().is_some_and(|p| !p.is_empty());
        t.thread = string(&e["body"]["tid"]);
        if t.nested && t.thread == "Main Thread" {
            continue;
        }
        t.category = string(&a["category"]);
        let mapped = e["head"]["id"]
            .as_str()
            .and_then(|id| cached.get(id).copied());
        t.state = mapped
            .or_else(|| status_value(a))
            .or_else(|| status_value(&e["body"]))
            .unwrap_or(BuildTaskStatus::Executed);
        t.cached = t.state.is_cached();
        t.plugin = text_value(a, &["plugin", "taskGroup", "group"]);
        if t.plugin.is_empty() {
            t.plugin = t.category.clone();
        }
        t.dependencies = dependencies_value(a);
        if t.dependencies.is_empty() {
            t.dependencies = dependencies_value(&e["body"]);
        }
        t.cache_miss_reason = text_value(
            a,
            &["cacheMissReason", "cacheReason", "missReason", "reason"],
        );
        if t.cache_miss_reason.is_empty() {
            t.cache_miss_reason = text_value(
                &e["body"],
                &["cacheMissReason", "cacheReason", "missReason", "reason"],
            );
        }
        t.always_run = always_run_value(a);
        if let Some(id) = e["head"]["id"].as_str()
            && let Some(indices) = duration_logs.get(id)
        {
            t.log_indices = indices.clone();
        }
        t.start_ms = Some(start);
        t.elapsed_ms = elapsed_ms;
        report.tasks.push(t);
    }
    for (log_idx, (_, line)) in report.logs.iter().enumerate() {
        if claimed_logs.contains(&log_idx) {
            continue;
        }
        for t in &mut report.tasks {
            if !t.nested && t.matches_qualified_log(line) {
                t.log_indices.push(log_idx);
            }
        }
    }
    for t in &mut report.tasks {
        t.log_indices.sort_unstable();
        t.log_indices.dedup();
    }
}

fn log_status(name: &str) -> Option<BuildTaskStatus> {
    let upper = name.trim_start().to_ascii_uppercase();
    if upper.starts_with("UP-TO-DATE ") {
        Some(BuildTaskStatus::UpToDate)
    } else if upper.starts_with("FROM-CACHE ") || upper.starts_with("CACHED ") {
        Some(BuildTaskStatus::FromCache)
    } else if upper.starts_with("FAILED ") {
        Some(BuildTaskStatus::Failed)
    } else if upper.starts_with("EXECUTED ") {
        Some(BuildTaskStatus::Executed)
    } else if upper.starts_with("SKIPPED ") {
        Some(BuildTaskStatus::Skipped)
    } else {
        None
    }
}

fn status_value(value: &Value) -> Option<BuildTaskStatus> {
    let raw = value["state"]
        .as_str()
        .or_else(|| value["status"].as_str())
        .or_else(|| value["cacheStatus"].as_str())
        .or_else(|| value["hvigorStatus"].as_str())?;
    match raw.trim().to_ascii_uppercase().as_str() {
        "UP-TO-DATE" | "UP_TO_DATE" | "UPTODATE" => Some(BuildTaskStatus::UpToDate),
        "FROM-CACHE" | "FROM_CACHE" | "CACHED" | "CACHE" => Some(BuildTaskStatus::FromCache),
        "FAILED" | "FAIL" | "ERROR" => Some(BuildTaskStatus::Failed),
        "SKIPPED" | "SKIP" | "NO-SOURCE" => Some(BuildTaskStatus::Skipped),
        "EXECUTED" | "SUCCESS" | "SUCCEEDED" | "FINISHED" => Some(BuildTaskStatus::Executed),
        _ => None,
    }
}

fn text_value(value: &Value, keys: &[&str]) -> String {
    keys.iter()
        .find_map(|key| value[*key].as_str())
        .unwrap_or_default()
        .trim()
        .to_owned()
}

fn dependencies_value(value: &Value) -> Vec<String> {
    let Some(raw) = ["dependencies", "dependsOn", "deps", "upstream"]
        .iter()
        .find_map(|key| value.get(*key).filter(|v| !v.is_null()))
    else {
        return Vec::new();
    };
    if let Some(text) = raw.as_str() {
        return text
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .collect();
    }
    raw.as_array()
        .map(|items| {
            items
                .iter()
                .filter_map(|item| item.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default()
}

fn always_run_value(value: &Value) -> bool {
    value["alwaysRun"] == true
        || value["cacheable"] == false
        || value["always_run"] == true
        || value["skipCache"] == true
}

fn bytes_from(value: f64, unit: &str) -> u64 {
    let scale = if unit.eq_ignore_ascii_case("gb") {
        1024.
    } else {
        1.
    };
    (value * scale).round() as u64
}

/// Parse Hvigor daemon heap lines such as
/// `Hvigor daemon memory usage 1536 MB / 2048 MB`.
pub(crate) fn daemon_memory(line: &str) -> Option<(u64, Option<u64>)> {
    let lower = line.to_ascii_lowercase();
    if !lower.contains("daemon") {
        return None;
    }
    if !(lower.contains("memory") || lower.contains("heap")) {
        return None;
    }
    static SIZE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)(\d+(?:\.\d+)?)\s*(mb|gb)\b").unwrap());
    let mut sizes = SIZE.captures_iter(line).filter_map(|c| {
        let value = c[1].parse::<f64>().ok()?;
        Some(bytes_from(value, &c[2]))
    });
    let used = sizes.next()?;
    let limit = sizes.next();
    Some((used, limit))
}

fn interval(e: &Value) -> Option<(u64, u64)> {
    let body = &e["body"];
    let start = body["startTime"].as_u64()?;
    let duration = body["endTime"].as_u64()?.checked_sub(start)?;
    Some((start / 1_000_000, duration / 1_000_000))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn parses_compound_times_and_cache_without_inventing_spans() {
        let tasks = task_timings(
            &[
                "\x1b[32m> hvigor Finished :entry:default@CompileArkTS... after 1 s 234 ms\x1b[0m"
                    .into(),
                "UP-TO-DATE :lib:PackageHap".into(),
                "Finished :entry:SignHap after 1 min 0.5 s".into(),
                "Finished :entry:SignHap after -4 ms".into(),
                "Finished :entry:SignHap after 3 weeks".into(),
            ],
            "entry",
        );
        assert_eq!(tasks.len(), 3);
        assert_eq!(tasks[0].task, "default@CompileArkTS");
        assert_eq!(tasks[0].module, "entry");
        assert_eq!(tasks[0].elapsed_ms, 1234);
        assert!(tasks[1].cached);
        assert_eq!(tasks[2].elapsed_ms, 60500);
        assert_eq!(tasks[2].start_ms, None);
    }
    #[test]
    fn arkdown_tracks_only_completed_steps_including_zero_time() {
        let times = task_timings(
            &[
                "[1/3] Preparing project...".into(),
                "✓ [1/3] Preparing project (370ms)".into(),
                "✓ [2/3] Bundling (1.15s)".into(),
                "✓ [3/3] Packaging (0ms)".into(),
                "✓ built in 1.52s".into(),
            ],
            "demo",
        );
        assert_eq!(
            times.iter().map(|t| t.elapsed_ms).collect::<Vec<_>>(),
            [370, 1150, 0]
        );
        assert_eq!(times[1].task, "Bundling");
        assert_eq!(times[1].module, "demo");
        assert_eq!(times[0].log_indices, vec![0, 1]);
        assert_eq!(times[1].log_indices, vec![2]);
        assert_eq!(times[2].log_indices, vec![3]);
        assert!(times.iter().all(|t| t.start_ms.is_none()));
    }

    #[test]
    fn arkdown_multi_line_and_multi_module_hvigor_logs_attribute_without_leaking() {
        let arkdown_lines = vec![
            "[1/3] Preparing project...".into(),
            "✓ [1/3] Preparing project (370ms)".into(),
            "[2/3] Bundling...".into(),
            "[arkdown:warn] Deprecated asset reference".into(),
            "✓ [2/3] Bundling (1.15s)".into(),
            "✓ built in 1.52s".into(),
        ];
        let arkdown_tasks = task_timings(&arkdown_lines, "demo");
        assert_eq!(arkdown_tasks[0].log_indices, vec![0, 1]);
        assert_eq!(arkdown_tasks[1].log_indices, vec![2, 3, 4]);

        let hvigor_lines = vec![
            "> hvigor Starting :entry:default@CompileArkTS...".into(),
            "> hvigor WARN: :entry:default@CompileArkTS deprecated hook".into(),
            "> hvigor Finished :entry:default@CompileArkTS... after 1 s 200 ms".into(),
            "> hvigor Starting :feature:default@CompileArkTS...".into(),
            "> hvigor ERROR: :feature:default@CompileArkTS failed".into(),
            "> hvigor FAILED :feature:default@CompileArkTS after 300 ms".into(),
        ];
        let hvigor_tasks = task_timings(&hvigor_lines, "");
        assert_eq!(hvigor_tasks.len(), 2);
        assert_eq!(hvigor_tasks[0].module, "entry");
        assert_eq!(hvigor_tasks[0].log_indices, vec![0, 1, 2]);
        assert_eq!(hvigor_tasks[1].module, "feature");
        assert_eq!(hvigor_tasks[1].log_indices, vec![3, 4, 5]);
    }
    #[test]
    fn history_links_cache_logs_and_separates_worker_spans() {
        let dir = tempfile::tempdir().unwrap();
        let logs = dir.path().join(".hvigor/report");
        fs::create_dir_all(&logs).unwrap();
        fs::write(logs.join("report-01.json"),r#"{"events":[
            {"head":{"name":"entry:assembleHap","type":"duration","id":"A"},"body":{"startTime":1000000,"endTime":5000000,"tid":"Main Thread"}},
            {"head":{"type":"duration","name":"entry:assembleHap"},"body":{"startTime":2000000,"endTime":3000000,"tid":"Worker1"},"additional":{"parent":"A"}},
            {"head":{"type":"log","name":"UP-TO-DATE :entry:assembleHap"},"additional":{"durationId":"A"}},
            {"head":{"type":"mark","name":"assembleHap"},"body":{"startTime":1000000,"endTime":9000000},"additional":{"state":"success","markType":"history"}}
        ]}"#).unwrap();
        let h = history(dir.path()).unwrap();
        assert_eq!(h[0].outcome, BuildOutcome::Succeeded);
        assert_eq!(h[0].elapsed_ms, 8);
        assert_eq!(h[0].tasks[0].elapsed_ms, 4);
        assert!(h[0].tasks[0].cached);
        assert_eq!(h[0].tasks[0].log_indices, vec![0]);
        assert!(h[0].tasks[1].nested);
        assert_eq!(h[0].tasks[1].start_ms, Some(1));
    }

    #[test]
    fn profile_trace_keeps_cache_state_dependencies_plugins_and_memory() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("report-02.json");
        fs::write(
            &path,
            r#"{"events":[
                {"head":{"name":"entry:assembleHap","type":"duration","id":"A"},"body":{"startTime":1000000,"endTime":9000000,"tid":"Main Thread"},"additional":{"category":"Build","plugin":"Hvigor","dependencies":[]}},
                {"head":{"name":"entry:CompileArkTS","type":"duration","id":"B"},"body":{"startTime":2000000,"endTime":7000000,"tid":"Main Thread"},"additional":{"category":"ArkTS","plugin":"ArkTS","dependencies":["entry:assembleHap"],"cacheMissReason":"source changed","alwaysRun":true}},
                {"head":{"name":"UP-TO-DATE :entry:PreBuild","type":"log"},"additional":{"durationId":"C","logType":"info"}},
                {"head":{"type":"duration","name":"entry:PreBuild","id":"C"},"body":{"startTime":1000000,"endTime":2000000,"tid":"Main Thread"}},
                {"head":{"name":"FROM-CACHE :entry:PackageHap","type":"log"},"additional":{"durationId":"D","logType":"info"}},
                {"head":{"type":"duration","name":"entry:PackageHap","id":"D"},"body":{"startTime":8500000,"endTime":8900000,"tid":"Main Thread"}},
                {"head":{"name":"Hvigor daemon heap usage 1536 MB / 2048 MB","type":"log"},"additional":{"logType":"info"}},
                {"head":{"type":"mark","name":"assembleHap"},"body":{"startTime":1000000,"endTime":9000000},"additional":{"state":"success","markType":"history"}}
            ]}"#,
        )
        .unwrap();
        let report = trace(&path).unwrap();
        assert_eq!(report.outcome, BuildOutcome::Succeeded);
        assert_eq!(report.daemon_memory_mb, Some(1536));
        assert_eq!(report.daemon_memory_limit_mb, Some(2048));
        let arkts = report
            .tasks
            .iter()
            .find(|t| t.task == "CompileArkTS")
            .unwrap();
        assert_eq!(arkts.state, BuildTaskStatus::Executed);
        assert_eq!(arkts.dependencies, vec!["entry:assembleHap".to_owned()]);
        assert_eq!(arkts.cache_miss_reason, "source changed");
        assert!(arkts.always_run);
        assert_eq!(arkts.plugin, "ArkTS");
        let prebuild = report.tasks.iter().find(|t| t.task == "PreBuild").unwrap();
        assert_eq!(prebuild.state, BuildTaskStatus::UpToDate);
        assert!(prebuild.cached);
        let package = report
            .tasks
            .iter()
            .find(|t| t.task == "PackageHap")
            .unwrap();
        assert_eq!(package.state, BuildTaskStatus::FromCache);
        assert!(package.cached);
    }

    #[test]
    fn logs_map_executed_failed_and_skipped_states() {
        let tasks = task_timings(
            &[
                "EXECUTED :entry:CompileArkTS after 2 s".into(),
                "SKIPPED :entry:Test after 0 ms".into(),
                "FAILED :entry:SignHap after 10 ms".into(),
                "FROM-CACHE :entry:PreBuild".into(),
            ],
            "entry",
        );
        assert_eq!(tasks.len(), 4);
        assert_eq!(tasks[0].state, BuildTaskStatus::Executed);
        assert_eq!(tasks[1].state, BuildTaskStatus::Skipped);
        assert_eq!(tasks[2].state, BuildTaskStatus::Failed);
        assert_eq!(tasks[3].state, BuildTaskStatus::FromCache);
    }

    #[test]
    fn timing_only_trace_events_keep_unknown_outcome() {
        let dir = tempfile::tempdir().unwrap();
        let chrome_trace = dir.path().join("chrome-timing-only.json");
        fs::write(
            &chrome_trace,
            r#"{"traceEvents":[{"ph":"X","name":"compile","dur":1000,"ts":0}]}"#,
        )
        .unwrap();
        let report = trace(&chrome_trace).unwrap();
        assert_eq!(report.outcome, BuildOutcome::Unknown);
        assert_eq!(report.tasks.len(), 1);
        assert_eq!(report.tasks[0].task, "compile");

        let array_trace = dir.path().join("array-timing-only.json");
        fs::write(
            &array_trace,
            r#"[{"ph":"X","name":"compile","dur":1000,"ts":0,"args":{"state":"EXECUTED","cached":true}}]"#,
        )
        .unwrap();
        assert_eq!(trace(&array_trace).unwrap().outcome, BuildOutcome::Unknown);

        let hvigor_without_history = dir.path().join("hvigor-no-history.json");
        fs::write(
            &hvigor_without_history,
            r#"{"events":[
                {"head":{"name":"entry:CompileArkTS","type":"duration","id":"A"},"body":{"startTime":1000000,"endTime":3000000,"tid":"Main Thread"}}
            ]}"#,
        )
        .unwrap();
        assert_eq!(
            trace(&hvigor_without_history).unwrap().outcome,
            BuildOutcome::Unknown
        );
    }

    #[test]
    fn explicit_failure_evidence_marks_failed_outcome() {
        let dir = tempfile::tempdir().unwrap();
        let failed_history = dir.path().join("hvigor-failed.json");
        fs::write(
            &failed_history,
            r#"{"events":[
                {"head":{"name":"entry:CompileArkTS","type":"duration","id":"A"},"body":{"startTime":1000000,"endTime":3000000,"tid":"Main Thread"}},
                {"head":{"type":"mark","name":"assembleHap"},"body":{"startTime":1000000,"endTime":3000000},"additional":{"state":"fail","markType":"history"}}
            ]}"#,
        )
        .unwrap();
        assert_eq!(
            trace(&failed_history).unwrap().outcome,
            BuildOutcome::Failed
        );

        let failed_trace = dir.path().join("trace-failed-task.json");
        fs::write(
            &failed_trace,
            r#"{"traceEvents":[{"ph":"X","name":"compile","dur":1000,"ts":0,"args":{"state":"FAILED"}}]}"#,
        )
        .unwrap();
        assert_eq!(trace(&failed_trace).unwrap().outcome, BuildOutcome::Failed);
    }
}
