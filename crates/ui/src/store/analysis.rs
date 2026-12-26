use super::*;
use nsh_core::file_dialog::{FileFilter, OpenDialog};
use open_deveco_core::{BuildAnalysis, BuildOutcome};
use std::{borrow::Cow, path::Path, sync::Arc};

#[derive(Clone, Default)]
pub(super) struct History {
    live: Vec<Arc<BuildAnalysis>>,
    selected: bool,
    open: bool,
}

impl History {
    pub(super) fn select_output(&mut self) {
        self.selected = false;
    }

    pub(super) fn record(&mut self, report: &BuildReport) {
        let artifact = report.artifact.as_ref().map(|a| a.output_path.clone());
        let name = artifact
            .as_ref()
            .and_then(|p| p.file_name())
            .map(|n| n.to_string_lossy().into_owned())
            .or_else(|| report.task_timings.last().map(|t| t.task.clone()))
            .unwrap_or_else(|| nsh_core::t!("tabs.build").to_string());
        self.live.insert(
            0,
            Arc::new(BuildAnalysis {
                name,
                artifact,
                elapsed_ms: report.elapsed_ms,
                outcome: BuildOutcome::from_success(report.success),
                tasks: report.task_timings.clone(),
                logs: report
                    .logs
                    .iter()
                    .take(5000)
                    .map(|line| {
                        (
                            classify_log_level(line).into(),
                            line.chars().take(1024).collect(),
                        )
                    })
                    .collect(),
                ..Default::default()
            }),
        );
        self.live.truncate(20);
    }
}
pub(crate) fn history() -> Vec<Arc<BuildAnalysis>> {
    state().with(|s| s.analysis.live.clone())
}
pub(crate) fn artifact() -> Option<PathBuf> {
    state().with(|s| s.analysis.live.first().and_then(|a| a.artifact.clone()))
}
pub(crate) fn visible() -> bool {
    state().with(|s| s.analysis.selected)
}
pub(crate) fn opened() -> bool {
    state().with(|s| s.analysis.open)
}
pub(crate) fn hide(close: bool) {
    state().update(|s| {
        s.analysis.selected = false;
        if close {
            s.analysis.open = false;
        }
    })
}
pub(crate) fn show() {
    state().update(|s| {
        s.analysis.selected = true;
        s.analysis.open = true;
        s.open_tool(BottomTab::BuildOutput);
    });
}

pub(crate) fn is_package(path: &Path) -> bool {
    path.extension().and_then(|e| e.to_str()).is_some_and(|e| {
        ["hap", "hsp", "har", "app", "hqf"]
            .iter()
            .any(|x| e.eq_ignore_ascii_case(x))
    })
}

pub(crate) fn artifact_supported(path: Option<&Path>) -> bool {
    path.is_some_and(is_package)
}

pub(crate) fn unsupported_artifact_reason(path: &Path) -> Option<String> {
    if is_package(path) {
        return None;
    }
    Some(
        match path
            .extension()
            .and_then(|e| e.to_str())
            .filter(|e| !e.is_empty())
        {
            Some(ext) => {
                let format = format!(".{ext}");
                nsh_core::t!("analysis.unsupported_format", format = format)
            }
            None => nsh_core::t!("analysis.unsupported_artifact"),
        },
    )
}

pub(crate) fn effective_log_level(kind: &str, line: &str) -> &'static str {
    let trimmed = kind.trim();
    if trimmed.eq_ignore_ascii_case("error")
        || trimmed.eq_ignore_ascii_case("err")
        || trimmed.eq_ignore_ascii_case("fatal")
    {
        return "error";
    }
    if trimmed.eq_ignore_ascii_case("warn") || trimmed.eq_ignore_ascii_case("warning") {
        return "warn";
    }
    if trimmed.eq_ignore_ascii_case("debug") || trimmed.eq_ignore_ascii_case("trace") {
        return "debug";
    }
    if trimmed.eq_ignore_ascii_case("info") {
        return "info";
    }
    classify_log_level(line)
}

/// Classifies a raw build log line by explicit severity headers or diagnostic markers
/// so normal file paths (`build/debug/...`, `warning_dialog.ets`) and zero-count summaries
/// (`0 errors, 0 warnings`) remain `"info"`.
pub(crate) fn classify_log_level(line: &str) -> &'static str {
    let clean = strip_ansi(line);
    if let Some(level) = leading_severity(&clean) {
        return level;
    }
    structured_marker(&clean).unwrap_or("info")
}

fn strip_ansi(line: &str) -> Cow<'_, str> {
    if !line.contains('\x1b') {
        return Cow::Borrowed(line);
    }
    let mut out = String::with_capacity(line.len());
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\x1b' && chars.peek() == Some(&'[') {
            chars.next();
            for next in chars.by_ref() {
                if next.is_ascii_alphabetic() {
                    break;
                }
            }
        } else if c != '\x1b' {
            out.push(c);
        }
    }
    Cow::Owned(out)
}

fn strip_prefix_ascii_ci<'a>(s: &'a str, prefix: &str) -> Option<&'a str> {
    debug_assert!(prefix.is_ascii());
    s.get(..prefix.len())
        .filter(|head| head.eq_ignore_ascii_case(prefix))
        .map(|_| &s[prefix.len()..])
}

fn find_ascii_ci(haystack: &str, needle: &str) -> Option<usize> {
    debug_assert!(needle.is_ascii());
    let bytes = needle.as_bytes();
    if bytes.is_empty() {
        return Some(0);
    }
    let limit = haystack.len().checked_sub(bytes.len())?;
    (0..=limit).find(|&i| {
        haystack.is_char_boundary(i)
            && haystack.as_bytes()[i..i + bytes.len()].eq_ignore_ascii_case(bytes)
    })
}

fn contains_ascii_ci(haystack: &str, needle: &str) -> bool {
    find_ascii_ci(haystack, needle).is_some()
}

fn is_token_delimiter(byte: u8) -> bool {
    !(byte.is_ascii_alphanumeric() || byte == b'_')
}

fn has_delimited_cs_token(haystack: &str, token: &str) -> bool {
    debug_assert!(token.is_ascii());
    let mut start = 0;
    while let Some(rel) = haystack[start..].find(token) {
        let idx = start + rel;
        let end = idx + token.len();
        let before_ok = idx == 0 || is_token_delimiter(haystack.as_bytes()[idx - 1]);
        let after_ok = end == haystack.len() || is_token_delimiter(haystack.as_bytes()[end]);
        if before_ok && after_ok {
            return true;
        }
        start = idx + 1;
    }
    false
}

fn has_keyword_colon_cs(haystack: &str, token_with_delim: &str) -> bool {
    debug_assert!(token_with_delim.is_ascii());
    let mut start = 0;
    while let Some(rel) = haystack[start..].find(token_with_delim) {
        let idx = start + rel;
        let end = idx + token_with_delim.len();
        let before_ok = idx == 0
            || matches!(
                haystack.as_bytes()[idx - 1],
                b' ' | b'\t' | b'\r' | b'\n' | b']' | b':'
            );
        let after_ok = end == haystack.len() || !haystack.as_bytes()[end].is_ascii_alphanumeric();
        if before_ok && after_ok {
            return true;
        }
        start = idx + 1;
    }
    false
}

fn starts_with_ts_diagnostic(s: &str, prefix: &str) -> bool {
    strip_prefix_ascii_ci(s, prefix)
        .is_some_and(|rest| rest.as_bytes().first().is_some_and(u8::is_ascii_digit))
}

fn has_ts_diagnostic(haystack: &str, prefix_with_ts: &str) -> bool {
    debug_assert!(prefix_with_ts.is_ascii());
    let mut start = 0;
    while let Some(rel) = find_ascii_ci(&haystack[start..], prefix_with_ts) {
        let idx = start + rel;
        let after = idx + prefix_with_ts.len();
        if haystack
            .as_bytes()
            .get(after)
            .is_some_and(u8::is_ascii_digit)
        {
            return true;
        }
        start = idx + 1;
    }
    false
}

fn has_cmake_marker(haystack: &str, prefix: &str) -> bool {
    let Some(idx) = find_ascii_ci(haystack, prefix) else {
        return false;
    };
    let after = idx + prefix.len();
    let before_ok = idx == 0 || is_token_delimiter(haystack.as_bytes()[idx - 1]);
    let after_ok = haystack
        .as_bytes()
        .get(after)
        .is_none_or(|b| is_token_delimiter(*b));
    before_ok && after_ok
}

fn looks_like_timestamp_token(tok: &str) -> bool {
    let b = tok.as_bytes();
    let is_date = b.len() >= 10
        && b[0..4].iter().all(u8::is_ascii_digit)
        && b[4] == b'-'
        && b[5..7].iter().all(u8::is_ascii_digit)
        && b[7] == b'-'
        && b[8..10].iter().all(u8::is_ascii_digit)
        && b[10..]
            .iter()
            .all(|c| c.is_ascii_digit() || matches!(c, b'T' | b':' | b'.' | b'Z' | b'+' | b'-'));
    let is_time = b.len() >= 8
        && b[0..2].iter().all(u8::is_ascii_digit)
        && b[2] == b':'
        && b[3..5].iter().all(u8::is_ascii_digit)
        && b[5] == b':'
        && b[6..8].iter().all(u8::is_ascii_digit)
        && b[8..]
            .iter()
            .all(|c| c.is_ascii_digit() || matches!(c, b'.' | b'Z' | b'+' | b'-'));
    is_date || is_time
}

fn strip_timestamp_prefix(s: &str) -> Option<&str> {
    if s.starts_with('[')
        && let Some(end) = s.find(']')
        && end > 1
        && end <= 40
    {
        let inside = s[1..end].trim();
        let all_time_chars = !inside.is_empty()
            && inside.bytes().all(|c| {
                c.is_ascii_digit() || matches!(c, b'-' | b':' | b'.' | b'T' | b'Z' | b'+' | b' ')
            });
        let has_sep = inside.contains(':') || inside.contains('-');
        let has_digit = inside.as_bytes().iter().any(u8::is_ascii_digit);
        if all_time_chars && has_sep && has_digit {
            let rest = &s[end + 1..];
            if rest.is_empty() || rest.starts_with(char::is_whitespace) {
                return Some(rest);
            }
        }
    }
    let tok = s.split_whitespace().next()?;
    if looks_like_timestamp_token(tok) {
        return Some(&s[tok.len()..]);
    }
    None
}

fn strip_log_preamble(mut s: &str) -> &str {
    for _ in 0..6 {
        s = s.trim_start();
        if let Some(rest) = s.strip_prefix('>')
            && (rest.is_empty() || rest.starts_with(char::is_whitespace))
        {
            s = rest;
            continue;
        }
        if let Some(rest) = strip_prefix_ascii_ci(s, "hvigor")
            .filter(|r| r.is_empty() || r.starts_with(char::is_whitespace))
        {
            s = rest;
            continue;
        }
        if let Some(rest) = strip_timestamp_prefix(s) {
            s = rest;
            continue;
        }
        break;
    }
    s.trim_start()
}

fn parse_bracket_level(s: &str) -> Option<&'static str> {
    if !s.starts_with('[') {
        return None;
    }
    let end = s.find(']').filter(|&e| e <= 32)?;
    let tag = s[1..end].trim();
    if ["error", "err", "fatal", "arkdown:error", "arkdown:fatal"]
        .iter()
        .any(|k| tag.eq_ignore_ascii_case(k))
    {
        return Some("error");
    }
    if ["warn", "warning", "arkdown:warn", "arkdown:warning"]
        .iter()
        .any(|k| tag.eq_ignore_ascii_case(k))
    {
        return Some("warn");
    }
    if ["debug", "trace", "arkdown:debug"]
        .iter()
        .any(|k| tag.eq_ignore_ascii_case(k))
    {
        return Some("debug");
    }
    if ["info", "arkdown:info"]
        .iter()
        .any(|k| tag.eq_ignore_ascii_case(k))
    {
        return Some("info");
    }
    None
}

fn leading_severity(raw: &str) -> Option<&'static str> {
    const PREFIX_RULES: &[(&str, &str)] = &[
        ("fatal error:", "error"),
        ("error:", "error"),
        ("error[", "error"),
        ("fatal:", "error"),
        ("fatal[", "error"),
        ("err!", "error"),
        ("warning:", "warn"),
        ("warning[", "warn"),
        ("warn:", "warn"),
        ("warn[", "warn"),
        ("debug:", "debug"),
        ("debug[", "debug"),
        ("trace:", "debug"),
        ("trace[", "debug"),
        ("info:", "info"),
        ("info[", "info"),
    ];
    const HEADER_WORDS: &[(&str, &str)] = &[
        ("ERROR ", "error"),
        ("FATAL ", "error"),
        ("ERR! ", "error"),
        ("WARNING ", "warn"),
        ("WARN ", "warn"),
        ("DEBUG ", "debug"),
        ("TRACE ", "debug"),
        ("INFO ", "info"),
    ];

    let mut s = strip_log_preamble(raw);
    for step in 0..2 {
        if let Some(level) = parse_bracket_level(s) {
            return Some(level);
        }
        for &(prefix, level) in PREFIX_RULES {
            if strip_prefix_ascii_ci(s, prefix).is_some() {
                return Some(level);
            }
        }
        for &(prefix, level) in HEADER_WORDS {
            if s.starts_with(prefix) {
                return Some(level);
            }
        }
        if starts_with_ts_diagnostic(s, "error ts") {
            return Some("error");
        }
        if starts_with_ts_diagnostic(s, "warning ts") {
            return Some("warn");
        }
        if step == 0
            && s.starts_with('[')
            && let Some(end) = s.find(']')
            && end <= 32
        {
            let tag = &s[1..end];
            if !tag.is_empty() && !tag.contains(['/', '\\', ' ']) {
                s = strip_log_preamble(&s[end + 1..]);
                continue;
            }
        }
        break;
    }
    None
}

fn structured_marker(clean: &str) -> Option<&'static str> {
    let is_error = [
        "[error]",
        "[fatal]",
        "[arkdown:error]",
        "[arkdown:fatal]",
        "arkts:error",
        ": fatal error:",
        ": error:",
        ": error[",
        " - error:",
    ]
    .iter()
    .any(|m| contains_ascii_ci(clean, m))
        || has_ts_diagnostic(clean, ": error ts")
        || has_ts_diagnostic(clean, " - error ts")
        || has_cmake_marker(clean, "cmake error")
        || has_delimited_cs_token(clean, "TS ERROR")
        || ["ERROR:", "FATAL:", "ERR!"]
            .iter()
            .any(|m| has_keyword_colon_cs(clean, m));
    if is_error {
        return Some("error");
    }

    let is_warn = [
        "[warn]",
        "[warning]",
        "[arkdown:warn]",
        "[arkdown:warning]",
        "arkts:warn",
        ": warning:",
        ": warning[",
        ": warn:",
        " - warning:",
    ]
    .iter()
    .any(|m| contains_ascii_ci(clean, m))
        || has_ts_diagnostic(clean, ": warning ts")
        || has_ts_diagnostic(clean, " - warning ts")
        || has_cmake_marker(clean, "cmake warning")
        || has_cmake_marker(clean, "cmake deprecation warning")
        || ["WARN:", "WARNING:"]
            .iter()
            .any(|m| has_keyword_colon_cs(clean, m));
    if is_warn {
        return Some("warn");
    }

    let is_debug = [
        "[debug]",
        "[trace]",
        "[arkdown:debug]",
        ": debug:",
        ": trace:",
    ]
    .iter()
    .any(|m| contains_ascii_ci(clean, m))
        || ["DEBUG:", "TRACE:"]
            .iter()
            .any(|m| has_keyword_colon_cs(clean, m));
    if is_debug {
        return Some("debug");
    }

    None
}

#[cfg(test)]
pub(crate) fn record_for_test(report: &BuildReport) {
    state().update(|s| s.analysis.record(report));
}

pub(crate) fn choose_package() {
    let root = current_project_root();
    crate::plugins::app_owner().run(move || {
        spawn(async move {
            let dialog = OpenDialog::files()
                .title(nsh_core::t!("analysis.package"))
                .filter(FileFilter::new(
                    "HAP / HSP / HAR / APP / HQF",
                    ["hap", "hsp", "har", "app", "hqf"],
                ));
            let result = pick_paths(dialog).await;
            if root != current_project_root() {
                return;
            }
            match result {
                Ok(Some(paths)) => {
                    if let Some(path) = paths.into_iter().next() {
                        open_package(path)
                    }
                }
                Ok(None) => {}
                Err(e) => {
                    state().update(|s| s.status_message = StatusText::Custom(e.to_string().into()))
                }
            }
        });
    });
}

pub(crate) fn open_package(path: PathBuf) {
    if let Some(reason) = unsupported_artifact_reason(&path) {
        log::warn!("{reason}");
        set_status_custom(reason);
        return;
    }
    let idx = state()
        .with_untracked(|s| s.files.iter().position(|f| f.full_path == path))
        .unwrap_or_else(|| {
            let idx = state().with_untracked(|s| s.files.len());
            state().update(|s| {
                let display_name = path
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned();
                let rel = path
                    .strip_prefix(&s.project.root)
                    .unwrap_or(&path)
                    .to_string_lossy()
                    .replace('\\', "/");
                s.files.push(FileEntry {
                    full_path: path,
                    path: rel.into(),
                    display_name: display_name.into(),
                    language: LanguageId::PlainText,
                    content: None,
                    dirty: false,
                    pinned: false,
                });
            });
            idx
        });
    select_file(idx);
}

#[cfg(test)]
mod tests {
    use super::*;
    use open_deveco_core::{BuildTaskStatus, BuildTaskTiming};
    #[test]
    fn hqf_routes_to_the_package_editor_only_for_a_complete_extension() {
        assert!(is_package(Path::new("feature.HQF")));
        assert!(!is_package(Path::new("feature.hqf.json")));
    }

    #[test]
    fn recorded_live_builds_preserve_explicit_outcomes() {
        let mut history = History::default();
        history.record(&BuildReport {
            success: true,
            elapsed_ms: 120,
            task_timings: vec![BuildTaskTiming {
                task: "assembleHap".into(),
                elapsed_ms: 120,
                ..Default::default()
            }],
            ..Default::default()
        });
        history.record(&BuildReport {
            success: false,
            elapsed_ms: 45,
            task_timings: vec![BuildTaskTiming {
                task: "assembleHap".into(),
                elapsed_ms: 45,
                state: BuildTaskStatus::Failed,
                ..Default::default()
            }],
            ..Default::default()
        });
        assert_eq!(history.live.len(), 2);
        assert_eq!(history.live[0].outcome, BuildOutcome::Failed);
        assert_eq!(history.live[1].outcome, BuildOutcome::Succeeded);
    }

    #[test]
    fn classify_log_level_keeps_paths_and_zero_summaries_as_info() {
        for line in [
            "output: build/debug/demo.hap",
            "entry/build/default/outputs/default/debug/entry-default-signed.hap",
            "0 errors, 0 warnings",
            "Build succeeded with 0 errors and 0 warnings",
            "warnings: 0, errors: 0",
            "Compiling src/pages/warning_dialog.ets",
            "Updated warning_banner.ets and error_code.ts",
            "Run clang++ -DDEBUG=1 -Wall -Werror=unused -o build/debug/main.o",
            "> hvigor Finished :entry:default@CompileArkTS... after 1 s 20 ms",
            "> hvigor INFO: output: build/debug/demo.hap",
            "[INFO] 0 errors, 0 warnings",
            "Error count: 0",
            "Warning banner loaded",
        ] {
            assert_eq!(classify_log_level(line), "info", "line={line:?}");
        }
    }

    #[test]
    fn classify_log_level_detects_explicit_severity_headers_and_diagnostics() {
        for line in [
            "[ERROR] Task failed",
            "ERROR: ArkTS:ERROR File: entry/src/main/ets/pages/Index.ets:12:5",
            "Error: failed to sign HAP archive",
            "> hvigor ERROR: Failed :entry:default@CompileArkTS...",
            "\x1b[31m> hvigor ERROR: Build failed\x1b[0m",
            "2026-12-26 10:15:30 [ERROR] Out of memory",
            "ohpm ERROR: ERESOLVE unable to resolve dependency",
            "npm ERR! code ENOENT",
            "main.cpp:4:9: error: unknown type name 'foo'",
            "main.cpp:4:9: fatal error: 'missing.h' file not found",
            "Index.ets:12:5 - error TS1005: ';' expected.",
            "Index.ets(12,5): error TS2304: Cannot find name 'foo'.",
            "src/lib.rs:8:1: error[E0308]: mismatched types",
            "CMake Error at CMakeLists.txt:12 (find_package):",
            "[arkdown:error] invalid component directive",
            "> hvigor TS ERROR in entry/src/main/ets/Index.ets",
        ] {
            assert_eq!(classify_log_level(line), "error", "line={line:?}");
        }

        for line in [
            "[WARN] Deprecated API usage",
            "[WARNING] Heap threshold exceeded",
            "WARN: ignore error_code.ts fallback",
            "Warning: SDK path deprecated",
            "> hvigor WARN: Deprecated configuration",
            "main.cpp:5:3: warning: unused variable 'x'",
            "Index.ets:12:5 - warning TS6133: 'x' is declared but never read",
            "[arkdown:warn] Deprecated attribute",
            "CMake Warning at CMakeLists.txt:3:",
            "ohpm WARN: peer dependency mismatch",
        ] {
            assert_eq!(classify_log_level(line), "warn", "line={line:?}");
        }

        for line in [
            "[DEBUG] Worker thread pool size = 4",
            "[TRACE] Enter task CompileArkTS",
            "DEBUG: checking error_code.ts and warning_banner.ets",
            "> hvigor DEBUG: Daemon args loaded",
            "TRACE: Cache key computed",
            "[ohpm] DEBUG: registry cache hit",
        ] {
            assert_eq!(classify_log_level(line), "debug", "line={line:?}");
        }
    }

    #[test]
    fn history_record_and_effective_level_classify_logs_without_false_positives() {
        let mut history = History::default();
        history.record(&BuildReport {
            success: true,
            task_timings: vec![open_deveco_core::BuildTaskTiming {
                task: "CompileArkTS".into(),
                elapsed_ms: 42,
                ..Default::default()
            }],
            logs: vec![
                "output: build/debug/demo.hap".into(),
                "0 errors, 0 warnings".into(),
                "src/pages/warning_dialog.ets".into(),
                "[DEBUG] Resolved module graph".into(),
                "[WARN] Deprecated API in Index.ets".into(),
                "> hvigor ERROR: CompileArkTS failed".into(),
            ],
            ..Default::default()
        });
        let stored = &history.live[0].logs;
        let levels = stored
            .iter()
            .map(|(k, l)| (k.as_str(), effective_log_level(k, l)))
            .collect::<Vec<_>>();
        assert_eq!(
            levels,
            vec![
                ("info", "info"),
                ("info", "info"),
                ("info", "info"),
                ("debug", "debug"),
                ("warn", "warn"),
                ("error", "error"),
            ]
        );
        assert_eq!(effective_log_level("WARNING", "slow node detected"), "warn");
        assert_eq!(
            effective_log_level("", "output: build/debug/demo.hap"),
            "info"
        );
        assert_eq!(
            effective_log_level("", "main.cpp:4:9: error: missing return"),
            "error"
        );
    }

    #[nsh_core::prelude::component]
    fn VerifyArtifactSupportAndFeedback() -> impl nsh_core::prelude::IntoElement {
        use nsh_core::prelude::*;
        use open_deveco_core::{BuildArtifact, BuildTarget, arkui_x::ArkUiXTarget};

        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::LanguageOption::En);
        let root = std::env::temp_dir().join("open-deveco-analysis-test");

        for (name, target) in [
            ("entry.hap", BuildTarget::Hap),
            ("shared.HSP", BuildTarget::Hsp),
            ("lib.har", BuildTarget::Har),
            ("release.app", BuildTarget::App),
            ("patch.hqf", BuildTarget::Hap),
        ] {
            let path = root.join(name);
            assert!(is_package(&path), "{name}");
            assert!(artifact_supported(Some(&path)), "{name}");
            assert_eq!(unsupported_artifact_reason(&path), None, "{name}");

            record_for_test(&BuildReport {
                success: true,
                artifact: Some(BuildArtifact {
                    target,
                    output_path: path.clone(),
                    signed: false,
                }),
                ..Default::default()
            });
            assert_eq!(artifact().as_deref(), Some(path.as_path()));
            assert!(artifact_supported(artifact().as_deref()));

            open_package(path.clone());
            let active = state()
                .with_untracked(|s| s.active_file_index.and_then(|i| s.files.get(i).cloned()));
            assert_eq!(
                active.as_ref().map(|f| f.full_path.as_path()),
                Some(path.as_path())
            );
        }

        assert!(!artifact_supported(None));
        let before_files = state().with_untracked(|s| s.files.len());
        for (name, target) in [
            (
                "app-debug.apk",
                BuildTarget::ArkUiX(ArkUiXTarget::AndroidApk),
            ),
            (
                "app-release.aab",
                BuildTarget::ArkUiX(ArkUiXTarget::AndroidAab),
            ),
            (
                "ArkUI.framework",
                BuildTarget::ArkUiX(ArkUiXTarget::IosFramework),
            ),
        ] {
            let path = root.join(name);
            assert!(!is_package(&path), "{name}");
            assert!(!artifact_supported(Some(&path)), "{name}");
            let reason = unsupported_artifact_reason(&path).expect("unsupported reason");
            assert!(
                reason.contains(path.extension().unwrap().to_str().unwrap()),
                "{reason}"
            );

            record_for_test(&BuildReport {
                success: true,
                artifact: Some(BuildArtifact {
                    target,
                    output_path: path.clone(),
                    signed: false,
                }),
                ..Default::default()
            });
            assert_eq!(artifact().as_deref(), Some(path.as_path()));
            assert!(!artifact_supported(artifact().as_deref()));

            open_package(path);
            assert_eq!(state().with_untracked(|s| s.files.len()), before_files);
            let msg = status_message();
            assert!(msg.contains("unsupported"), "status={msg}");
        }

        let no_ext = root.join("artifact");
        let reason = unsupported_artifact_reason(&no_ext).expect("no-ext reason");
        assert!(reason.contains(".hap"), "{reason}");

        nsh_core::prelude::view()
            .size_full()
            .child(nsh_core::prelude::text("analysis-support-ok"))
    }

    #[test]
    fn unsupported_arkui_x_artifacts_are_rejected_with_feedback_while_packages_open()
    -> Result<(), String> {
        let mut cfg = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<
            VerifyArtifactSupportAndFeedback,
        >());
        cfg.viewport =
            nsh_engine::Size::new(nsh_core::prelude::px(600.), nsh_core::prelude::px(400.));
        let mut ui = nsh_testing::Headless::start(cfg).unwrap();
        ui.wait_for("analysis-support-ok")
    }
}
