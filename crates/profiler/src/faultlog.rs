//! 设备侧 `/data/log/faultlog/` 崩溃与冻屏日志摘要解析。

mod native;
mod script;
use open_deveco_core::{
    CoreError, CoreResult, CrashStackFrame, FaultLogOptions, FaultLogSummary, SymbolicatedFaultLog,
    ToolchainSettings,
};
use regex::Regex;
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::{LazyLock, atomic::Ordering},
};

/// 解析单份 OpenHarmony FaultLog 文本（兼容 `jscrash` / `cppcrash` / `appfreeze`）。
pub fn parse_faultlog_text(name: &str, raw: &str) -> FaultLogSummary {
    details(name, raw).0
}

fn details(name: &str, raw: &str) -> (FaultLogSummary, String, String) {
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
        (false, true) => process.clone(),
        (true, false) => reason.clone(),
        (true, true) => raw
            .lines()
            .map(str::trim)
            .find(|l| !l.is_empty())
            .unwrap_or("empty faultlog")
            .to_owned(),
    };

    let raw_excerpt: String = raw.lines().take(24).collect::<Vec<_>>().join("\n");

    (
        FaultLogSummary {
            name: name.to_owned(),
            kind,
            timestamp,
            summary,
            raw_excerpt,
        },
        process,
        reason,
    )
}

fn infer_fault_kind(name: &str, raw: &str) -> String {
    let lower_name = name.to_ascii_lowercase();
    // A freeze can include both a JS Stacktrace and native PCs. Prefer the
    // explicit FaultLog kind, then the cause, before inferring from frames.
    for kind in ["appfreeze", "cppcrash", "jscrash"] {
        if lower_name.contains(kind) {
            return kind.into();
        }
    }
    if raw.contains("THREAD_BLOCK") || raw.contains("APP_INPUT_BLOCK") {
        "appfreeze".into()
    } else if raw.contains("Signal:") || raw.contains("SIGSEGV") {
        "cppcrash".into()
    } else if raw.contains("Error name:") || raw.contains("Stacktrace:") {
        "jscrash".into()
    } else if raw.lines().any(|line| NATIVE.is_match(line.trim())) {
        "cppcrash".into()
    } else {
        "faultlog".into()
    }
}

fn strip_kv<'a>(line: &'a str, key: &str) -> Option<&'a str> {
    let rest = line.strip_prefix(key)?;
    let rest = rest.trim_start();
    let val = rest.strip_prefix(':')?.trim();
    (!val.is_empty()).then_some(val)
}

fn invalid(message: impl ToString) -> CoreError {
    CoreError::InvalidInput(message.to_string())
}
fn check(options: &FaultLogOptions) -> CoreResult<()> {
    if options.cancel.load(Ordering::Relaxed) {
        return Err(CoreError::ProcessFailed(
            "FaultLog analysis cancelled".into(),
        ));
    }
    Ok(())
}

#[derive(Default)]
struct Files {
    sources: BTreeMap<String, Vec<PathBuf>>,
    libraries: BTreeMap<String, Vec<PathBuf>>,
    maps: Vec<PathBuf>,
    names: Vec<PathBuf>,
}
impl Files {
    fn collect(
        root: &Path,
        options: &FaultLogOptions,
        scripts: bool,
        native: bool,
        warnings: &mut Vec<String>,
    ) -> CoreResult<Self> {
        let mut files = Self::default();
        if let Some(cache) = &options.name_cache {
            if !cache.is_file() {
                return Err(invalid(format!("Name cache: {}", cache.display())));
            }
            files.names.push(cache.clone());
        }
        if let Some(p) = &options.source_map {
            if !p.is_file() {
                return Err(invalid(format!("Source Map: {}", p.display())));
            }
            files.maps.push(p.clone());
            if let Some(parent) = p.parent().filter(|_| options.name_cache.is_none()) {
                for name in ["nameCache.json", "obfuscation/nameCache.json"] {
                    let cache = parent.join(name);
                    if cache.is_file() {
                        files.names.push(cache);
                    }
                }
            }
        }
        let mut dirs = vec![(root, false)];
        if let Some(dir) = &options.symbol_dir {
            if !dir.is_dir() {
                return Err(invalid(format!("Symbols: {}", dir.display())));
            }
            dirs.push((dir, true))
        }
        for (base, external) in dirs {
            for entry in walkdir::WalkDir::new(base)
                .sort_by_file_name()
                .into_iter()
                .filter_entry(|e| {
                    !e.file_type().is_dir()
                        || !matches!(
                            e.file_name().to_str(),
                            Some(
                                ".git"
                                    | ".idea"
                                    | "node_modules"
                                    | "oh_modules"
                                    | ".fingerprint"
                                    | "incremental"
                            )
                        )
                })
            {
                check(options)?;
                let entry = match entry {
                    Ok(e) => e,
                    Err(e) => {
                        if warnings.len() < 8 {
                            warnings.push(e.to_string())
                        }
                        continue;
                    }
                };
                if !entry.file_type().is_file() {
                    continue;
                }
                let path = entry.path();
                let name = entry.file_name().to_string_lossy();
                if native
                    && external == options.symbol_dir.is_some()
                    && (name.ends_with(".so") || name.ends_with(".so.debug"))
                {
                    files
                        .libraries
                        .entry(name.trim_end_matches(".debug").into())
                        .or_default()
                        .push(path.to_owned());
                }
                if external {
                    continue;
                }
                let output = path.strip_prefix(root).unwrap_or(path).iter().any(|part| {
                    matches!(part.to_str(), Some("build" | "target" | ".cxx" | "dist"))
                });
                if output && scripts && options.source_map.is_none() {
                    match name.to_ascii_lowercase().as_str() {
                        "sourcemap.json" | "sourcemaps.json" | "sourcemaps.map"
                        | "sourcemap.map" => files.maps.push(path.into()),
                        "namecache.json" if options.name_cache.is_none() => {
                            files.names.push(path.into())
                        }
                        _ => {}
                    }
                }
                if !output
                    && matches!(
                        path.extension().and_then(|s| s.to_str()),
                        Some(
                            "ets"
                                | "ts"
                                | "js"
                                | "cpp"
                                | "h"
                                | "c"
                                | "cc"
                                | "cxx"
                                | "hpp"
                                | "rs"
                                | "cj"
                        )
                    )
                {
                    files
                        .sources
                        .entry(name.into_owned())
                        .or_default()
                        .push(path.into())
                }
            }
        }
        Ok(files)
    }
    // Old build machines can have a different absolute checkout path. Accept a
    // unique matching path suffix, never follow links or open a path from a dump.
    fn locate(&self, root: &Path, raw: &Path) -> Option<PathBuf> {
        let candidates = self.sources.get(raw.file_name()?.to_str()?)?;
        let mut best = None;
        let mut score = 0;
        for path in candidates {
            let matched = raw
                .iter()
                .rev()
                .zip(path.iter().rev())
                .take_while(|(a, b)| a == b)
                .count();
            if matched > score {
                best = Some(path);
                score = matched;
            } else if matched == score {
                best = None;
            }
        }
        if score == 1 && raw.components().count() > 1 {
            return None;
        }
        best?.canonicalize().ok().filter(|p| p.starts_with(root))
    }
}

static NATIVE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)^#\d+\s+pc\s+(?:0x)?([a-f0-9]{1,16})\s+([^\s(]+)").unwrap());
static SCRIPT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?:at\s+)?(?:(.*?)\s*\()?([^()\s]+?)(?::|\|)(\d+):(\d+)\)?\s*$").unwrap()
});

pub(super) fn symbolicate(
    raw: &str,
    root: &Path,
    tc: &ToolchainSettings,
    options: &FaultLogOptions,
) -> CoreResult<SymbolicatedFaultLog> {
    check(options)?;
    if raw.trim().is_empty() {
        return Err(invalid("Empty FaultLog"));
    }
    let root = root.canonicalize().map_err(invalid)?;
    let (summary, process, reason) = details(&options.file_name, raw);
    let mut report = SymbolicatedFaultLog {
        summary,
        process,
        reason,
        ..Default::default()
    };
    let mut addresses: BTreeMap<String, Vec<(usize, u64)>> = BTreeMap::new();
    let mut scripts = Vec::new();
    let mut in_stack = false;
    for raw_line in raw.lines() {
        let line = raw_line.trim();
        if line.is_empty() {
            continue;
        }
        if line.to_ascii_lowercase().starts_with("stacktrace:") {
            in_stack = true;
            continue;
        }
        let index = report.frames.len();
        let mut frame = CrashStackFrame {
            raw: line.to_owned(),
            ..Default::default()
        };
        if let Some(parts) = NATIVE.captures(line) {
            frame.module = parts[2].rsplit('/').next().unwrap_or_default().into();
            if let Ok(pc) = u64::from_str_radix(&parts[1], 16) {
                addresses
                    .entry(frame.module.clone())
                    .or_default()
                    .push((index, pc));
            }
        } else if let Some(parts) = SCRIPT.captures(line)
            && (line.starts_with("at ")
                || in_stack
                || line.contains(".ets:")
                || line.contains(".js:"))
        {
            let (Ok(row), Ok(col)) = (parts[3].parse::<u32>(), parts[4].parse::<u32>()) else {
                continue;
            };
            frame.symbol = parts
                .get(1)
                .map(|s| s.as_str().trim().to_owned())
                .filter(|s| !s.is_empty());
            frame.module = parts[2].to_string();
            frame.file = Some(frame.module.clone().into());
            frame.line = Some(row);
            frame.column = Some(col);
            scripts.push(index);
        } else if !(line.starts_with("at ") || line.starts_with('#')) {
            continue;
        }
        report.frames.push(frame);
    }
    if scripts.is_empty() && addresses.is_empty() {
        return Ok(report);
    }
    let files = Files::collect(
        &root,
        options,
        !scripts.is_empty(),
        !addresses.is_empty(),
        &mut report.warnings,
    )?;
    if !scripts.is_empty() {
        script::resolve(&files, options, &scripts, &mut report)?;
    }
    if !addresses.is_empty() {
        native::resolve(&files, tc, options, addresses, &mut report)?;
    }
    for frame in &mut report.frames {
        if frame.line.is_some_and(|n| n > 0)
            && let Some(file) = &frame.file
            && let Some(path) = files.locate(&root, file)
        {
            frame.file = Some(path);
            frame.in_project = true;
        }
    }
    Ok(report)
}

/// An APM record supplies only text. Mapping paths come solely from the
/// release archive selected in this workspace.
pub(super) fn cloud(
    fault: &open_deveco_core::cloud::Fault,
    root: &Path,
    archive: Option<&Path>,
    tools: &ToolchainSettings,
    cancel: std::sync::Arc<std::sync::atomic::AtomicBool>,
) -> CoreResult<SymbolicatedFaultLog> {
    let root = root.canonicalize().map_err(invalid)?;
    let mut options = FaultLogOptions {
        file_name: fault.kind.to_ascii_lowercase(),
        cancel,
        ..Default::default()
    };
    if let Some(folder) = archive {
        let base = root.join("build/releases");
        if !folder.starts_with(base) || folder.canonicalize().map_err(invalid)? != folder {
            return Err(invalid("Choose a release archive in this workspace"));
        }
        for (file, slot) in [
            ("sourceMaps.map", &mut options.source_map),
            ("nameCache.json", &mut options.name_cache),
        ] {
            let file = folder.join(file);
            if !file.exists() && file.ends_with("nameCache.json") {
                continue;
            }
            if file.canonicalize().map_err(invalid)? != file || !file.is_file() {
                return Err(invalid("Invalid release mapping"));
            }
            *slot = Some(file);
        }
    }
    if fault.stack.len() > 2 * 1024 * 1024 {
        return Err(invalid("APM stack exceeds 2 MiB"));
    }
    let mut report = symbolicate(&fault.stack, &root, tools, &options)?;
    report.summary.timestamp = fault.timestamp.clone();
    report.summary.kind = fault.kind.clone();
    if !fault.title.is_empty() {
        report.summary.summary = fault.title.clone();
    }
    Ok(report)
}

// Resolve typed frames without re-encoding user-provided module names as log lines.
pub(super) fn profile(
    report: &mut open_deveco_core::ProfileReport,
    root: &Path,
    tc: &ToolchainSettings,
    options: &FaultLogOptions,
) -> CoreResult<()> {
    let root = root.canonicalize().map_err(invalid)?;
    let mut decoded = SymbolicatedFaultLog::default();
    let mut scripts = Vec::new();
    let mut addresses: BTreeMap<String, Vec<(usize, u64)>> = BTreeMap::new();
    for (i, node) in report.flame_nodes.iter().enumerate() {
        let module = &node.module_name;
        if let Some(pc) = node.virtual_address {
            addresses
                .entry(module.rsplit('/').next().unwrap_or_default().into())
                .or_default()
                .push((i, pc));
        } else if node.line.is_some() && !module.is_empty() {
            scripts.push(i)
        }
        decoded.frames.push(CrashStackFrame {
            module: module.clone(),
            symbol: Some(node.symbol.clone()),
            line: node.line,
            column: node.column,
            file: Some(module.into()),
            ..Default::default()
        });
    }
    if scripts.is_empty() && addresses.is_empty() {
        return Err(invalid(
            "No source locations or module-relative addresses in this profile",
        ));
    }
    let files = Files::collect(
        &root,
        options,
        !scripts.is_empty(),
        !addresses.is_empty(),
        &mut decoded.warnings,
    )?;
    if !scripts.is_empty() {
        script::resolve(&files, options, &scripts, &mut decoded)?;
    }
    if !addresses.is_empty() {
        native::resolve(&files, tc, options, addresses, &mut decoded)?;
    }
    let mut nodes = report.flame_nodes.clone();
    for (node, frame) in nodes.iter_mut().zip(decoded.frames) {
        if let Some(name) = frame.symbol {
            node.symbol = name;
        }
        if let Some(file) = frame.file {
            node.module_name = file.display().to_string();
        }
        node.line = frame.line;
        node.column = frame.column;
    }
    if nodes == report.flame_nodes {
        return Err(invalid(
            decoded
                .warnings
                .first()
                .map(String::as_str)
                .unwrap_or("No matching source maps or native symbols"),
        ));
    }
    let mapped = crate::cpuprofile::aggregate(
        nodes,
        report.flame_roots.clone(),
        report.duration_ms as f64,
        0,
        report
            .kind
            .unwrap_or(open_deveco_core::ProfileSampleKind::Cpu),
    )?;
    report.flame_nodes = mapped.flame_nodes;
    report.hotspots = mapped.hotspots;
    Ok(())
}

#[cfg(test)]
mod tests;
