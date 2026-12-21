//! Query syntax, line commands and display options shared by the HiLog tabs.
use super::*;
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ViewFormat {
    pub show_timestamp: bool,
    pub show_level: bool,
    pub show_pid: bool,
    pub show_tid: bool,
    pub show_domain: bool,
    pub show_tag: bool,
}

impl Default for ViewFormat {
    fn default() -> Self {
        Self::standard()
    }
}

impl ViewFormat {
    pub(crate) fn standard() -> Self {
        Self {
            show_timestamp: true,
            show_level: true,
            show_pid: true,
            show_tid: false,
            show_domain: true,
            show_tag: true,
        }
    }

    pub(crate) fn compact() -> Self {
        Self {
            show_timestamp: false,
            show_level: true,
            show_pid: false,
            show_tid: false,
            show_domain: false,
            show_tag: true,
        }
    }

    pub(crate) fn format_entry(&self, entry: &HiLogEntry) -> SharedString {
        if entry.timestamp.is_empty() && *self == Self::standard() {
            return entry.raw.clone().into();
        }
        let mut prefix = String::new();
        if self.show_timestamp && !entry.timestamp.is_empty() {
            prefix.push_str(&entry.timestamp);
            prefix.push(' ');
        }
        if self.show_level {
            prefix.push(entry.level.as_char());
            prefix.push(' ');
        }
        if self.show_pid || self.show_tid {
            prefix.push('[');
            if self.show_pid {
                prefix.push_str(&entry.pid.to_string());
            }
            if self.show_pid && self.show_tid {
                prefix.push(':');
            }
            if self.show_tid {
                prefix.push_str(&entry.tid.to_string());
            }
            prefix.push_str("] ");
        }
        if self.show_domain && !entry.domain.is_empty() {
            prefix.push_str(&entry.domain);
            if self.show_tag && !entry.tag.is_empty() {
                prefix.push('/');
            } else {
                prefix.push_str(": ");
            }
        }
        if self.show_tag && !entry.tag.is_empty() {
            prefix.push_str(&entry.tag);
            prefix.push_str(": ");
        }
        format!("{prefix}{}", entry.message).into()
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct ParsedQuery {
    pub tags: Vec<String>,
    pub exclude_tags: Vec<String>,
    pub domains: Vec<String>,
    pub exclude_domains: Vec<String>,
    pub pids: Vec<u32>,
    pub exclude_pids: Vec<u32>,
    pub min_level: Option<HiLogLevel>,
    pub package_mine: bool,
    pub packages: Vec<String>,
    pub terms: Vec<String>,
    pub exclude_terms: Vec<String>,
}

fn parse_level(value: &str) -> Option<HiLogLevel> {
    match value.trim().to_ascii_lowercase().as_str() {
        "d" | "debug" | "verbose" | "v" => Some(HiLogLevel::Debug),
        "i" | "info" => Some(HiLogLevel::Info),
        "w" | "warn" | "warning" => Some(HiLogLevel::Warn),
        "e" | "error" => Some(HiLogLevel::Error),
        "f" | "fatal" => Some(HiLogLevel::Fatal),
        _ => None,
    }
}

fn norm_domain(value: &str) -> String {
    let trimmed = value.trim();
    trimmed
        .strip_prefix("0x")
        .or_else(|| trimmed.strip_prefix("0X"))
        .unwrap_or(trimmed)
        .to_ascii_lowercase()
}

pub(crate) fn parse_query(input: &str) -> ParsedQuery {
    let mut parsed = ParsedQuery::default();
    for raw in input.split_whitespace() {
        let (negated, token) = raw
            .strip_prefix('-')
            .map_or((false, raw), |rest| (true, rest));
        if let Some((key, val)) = token.split_once(':')
            && !val.is_empty()
        {
            match key.to_ascii_lowercase().as_str() {
                "tag" => {
                    for part in val.split(',').filter(|p| !p.is_empty()) {
                        let target = if negated {
                            &mut parsed.exclude_tags
                        } else {
                            &mut parsed.tags
                        };
                        target.push(part.to_ascii_lowercase());
                    }
                    continue;
                }
                "domain" => {
                    for part in val.split(',').filter(|p| !p.is_empty()) {
                        let target = if negated {
                            &mut parsed.exclude_domains
                        } else {
                            &mut parsed.domains
                        };
                        target.push(norm_domain(part));
                    }
                    continue;
                }
                "pid" => {
                    for part in val.split(',').filter(|p| !p.is_empty()) {
                        if let Ok(pid) = part.parse::<u32>() {
                            let target = if negated {
                                &mut parsed.exclude_pids
                            } else {
                                &mut parsed.pids
                            };
                            target.push(pid);
                        }
                    }
                    continue;
                }
                "level" if !negated => {
                    if let Some(level) = parse_level(val) {
                        parsed.min_level = Some(level);
                        continue;
                    }
                }
                "package" | "pkg" if !negated => {
                    if val.eq_ignore_ascii_case("mine") {
                        parsed.package_mine = true;
                    } else {
                        parsed.packages.push(val.to_ascii_lowercase());
                    }
                    continue;
                }
                _ => {}
            }
        }
        if negated {
            if !token.is_empty() {
                parsed.exclude_terms.push(token.to_ascii_lowercase());
            }
        } else {
            parsed.terms.push(token.to_ascii_lowercase());
        }
    }
    parsed
}

pub(crate) fn extract_json(text: &str) -> Option<serde_json::Value> {
    for (idx, ch) in text.char_indices() {
        if ch != '{' && ch != '[' {
            continue;
        }
        let open = ch;
        let close = if open == '{' { '}' } else { ']' };
        let mut depth = 0usize;
        let mut in_str = false;
        let mut escape = false;
        for (offset, c) in text[idx..].char_indices() {
            if in_str {
                if escape {
                    escape = false;
                } else if c == '\\' {
                    escape = true;
                } else if c == '"' {
                    in_str = false;
                }
                continue;
            }
            if c == '"' {
                in_str = true;
            } else if c == open {
                depth += 1;
            } else if c == close {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    let candidate = &text[idx..idx + offset + c.len_utf8()];
                    if let Ok(value) = serde_json::from_str::<serde_json::Value>(candidate) {
                        return Some(value);
                    }
                    break;
                }
            }
        }
    }
    None
}

pub(crate) fn extract_url(text: &str) -> Option<String> {
    static URL_RE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r#"https?://[^\s"'<>)\]]+"#).expect("valid url regex"));
    URL_RE
        .find(text)
        .map(|m| m.as_str().trim_end_matches(['.', ',', ';']).to_owned())
}

pub(crate) fn extract_error_code(text: &str) -> Option<String> {
    static CODE_RE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"(?i)\b(?:err(?:or)?[_\s-]?code|code)[:=\s]+(-?\d{3,10})\b|\b(\d{7,9})\b"#)
            .expect("valid error code regex")
    });
    let caps = CODE_RE.captures(text)?;
    caps.get(1)
        .or_else(|| caps.get(2))
        .map(|m| m.as_str().to_owned())
}

#[derive(Clone, Debug)]
pub(crate) struct JsonModal {
    pub title: String,
    pub value: serde_json::Value,
    pub pretty: String,
}

#[derive(Clone, Debug)]
pub(crate) struct DiffModal {
    pub clipboard: String,
    pub selection: String,
}

pub(crate) fn append_filter_token(token: &str) {
    let cur = hilog_filter();
    let trimmed = cur.trim();
    if trimmed.split_whitespace().any(|t| t == token) {
        return;
    }
    let next = if trimmed.is_empty() {
        token.to_owned()
    } else {
        format!("{trimmed} {token}")
    };
    set_hilog_filter(next);
}

pub(crate) fn open_json(title: String, value: serde_json::Value) {
    let pretty = serde_json::to_string_pretty(&value).unwrap_or_else(|_| value.to_string());
    change(|f| {
        f.json_modal = Some(JsonModal {
            title,
            value,
            pretty,
        })
    });
}

pub(crate) fn close_json() {
    change(|f| f.json_modal = None);
}

pub(crate) fn open_compare_clipboard(selection: String) {
    let (tab, generation) = with(|t| (t.id, t.generation));
    crate::plugins::app_owner().run(move || {
        spawn(async move {
            let clipboard = clipboard_text().await;
            update(|hub| {
                if let Some(t) = hub.find(tab, generation) {
                    t.diff_modal = Some(DiffModal {
                        clipboard,
                        selection,
                    });
                }
            });
        });
    });
}

pub(crate) fn close_diff() {
    change(|t| t.diff_modal = None);
}

// Historical PIDs can be reused. Never fall back to the current project
// when a selected device log no longer identifies a running bundle.
pub(crate) fn kill_app(pid: u32, expected: &str) {
    let Some(device) = hilog_device() else {
        return;
    };
    if pid == 0 || expected.is_empty() || with(|t| t.archive.is_some()) {
        return;
    }
    let expected = expected.to_owned();
    let service = app_services().device;
    let toolchain = current_toolchain();
    background_task(
        move |_| {
            service.configure_toolchain(&toolchain);
            let processes = service
                .list_hilog_processes(&device)
                .map_err(|e| e.to_string())?;
            if !processes
                .iter()
                .any(|p| p.pid == pid && p.bundle_name.split(':').next() == Some(expected.as_str()))
            {
                return Err(nsh_core::t!("device_tools.waiting_pid"));
            }
            let bundle = expected;
            service
                .force_stop_bundle(&device, &bundle)
                .map(|_| bundle)
                .map_err(|e| e.to_string())
        },
        |res| match res {
            Ok(bundle) => {
                set_status_custom(format!("{}: {bundle}", nsh_core::t!("device_tools.stop")))
            }
            Err(err) => {
                notices::post(notices::Level::Error, err.clone(), None);
                set_status_custom(err);
            }
        },
    );
}

pub(crate) fn explain_with_ai(entry: &HiLogEntry) {
    let prompt = format!(
        "Explain this HarmonyOS HiLog entry and suggest how to fix any error:\n[{}] {}/{}: {}",
        entry.level.as_char(),
        entry.domain,
        entry.tag,
        entry.message
    );
    select_right_stripe_tab(RightPanelTab::Assistant);
    ai::chat().update(|c| c.prompt = prompt);
    if ai::can_send() {
        ai::send();
    }
}

pub(super) fn accepts_query(
    entry: &HiLogEntry,
    parsed: &ParsedQuery,
    package: Option<&str>,
    mine: &str,
) -> bool {
    if let Some(level) = parsed.min_level
        && entry.level < level
    {
        return false;
    }
    if parsed.package_mine && (mine.is_empty() || package != Some(mine)) {
        return false;
    }
    if !parsed.tags.is_empty()
        && !parsed
            .tags
            .iter()
            .any(|t| entry.tag.eq_ignore_ascii_case(t))
    {
        return false;
    }
    if parsed
        .exclude_tags
        .iter()
        .any(|t| entry.tag.eq_ignore_ascii_case(t))
    {
        return false;
    }
    if !parsed.domains.is_empty() || !parsed.exclude_domains.is_empty() {
        let domain = norm_domain(&entry.domain);
        if !parsed.domains.is_empty() && !parsed.domains.contains(&domain) {
            return false;
        }
        if parsed.exclude_domains.contains(&domain) {
            return false;
        }
    }
    if !parsed.pids.is_empty() && !parsed.pids.contains(&entry.pid) {
        return false;
    }
    if parsed.exclude_pids.contains(&entry.pid) {
        return false;
    }
    if parsed.terms.is_empty() && parsed.exclude_terms.is_empty() && parsed.packages.is_empty() {
        return true;
    }
    let hay = entry.raw.to_ascii_lowercase();
    if !parsed.packages.is_empty()
        && !parsed
            .packages
            .iter()
            .any(|p| package.is_some_and(|name| name.eq_ignore_ascii_case(p)) || hay.contains(p))
    {
        return false;
    }
    if parsed.terms.iter().any(|t| !hay.contains(t)) {
        return false;
    }
    if parsed.exclude_terms.iter().any(|t| hay.contains(t)) {
        return false;
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn parses_structured_hilog_dsl_and_extracts_diagnostics() {
        let parsed =
            parse_query("package:mine level:error -tag:Thermal domain:0xA03D00 pid:42 fail");
        assert!(parsed.package_mine);
        assert_eq!(parsed.min_level, Some(HiLogLevel::Error));
        assert_eq!(parsed.exclude_tags, vec!["thermal"]);
        assert_eq!(parsed.domains, vec!["a03d00"]);
        assert_eq!(parsed.pids, vec![42]);
        assert_eq!(parsed.terms, vec!["fail"]);

        let err = HiLogEntry {
            timestamp: "12-21 10:00:00.000".into(),
            pid: 42,
            tid: 7,
            level: HiLogLevel::Error,
            domain: "A03D00".into(),
            tag: "Net".into(),
            message: r#"fail code: 16000001 url=https://example.com/api payload={"ok":false,"items":[1,2]}"#.into(),
            raw: "fail code: 16000001".into(),
        };
        assert!(accepts_query(&err, &parsed, Some("com.demo"), "com.demo"));
        assert!(!accepts_query(&err, &parsed, Some("com.other"), "com.demo"));
        assert!(!accepts_query(&err, &parsed, None, "com.demo"));
        let mut thermal = err.clone();
        thermal.tag = "Thermal".into();
        assert!(!accepts_query(
            &thermal,
            &parsed,
            Some("com.demo"),
            "com.demo"
        ));
        let mut info = err.clone();
        info.level = HiLogLevel::Info;
        assert!(!accepts_query(&info, &parsed, Some("com.demo"), "com.demo"));

        assert_eq!(
            extract_json(&err.message).expect("json")["ok"],
            serde_json::json!(false)
        );
        assert_eq!(
            extract_url(&err.message).as_deref(),
            Some("https://example.com/api")
        );
        assert_eq!(
            extract_error_code(&err.message).as_deref(),
            Some("16000001")
        );

        let std_line = ViewFormat::standard().format_entry(&err);
        let cmp_line = ViewFormat::compact().format_entry(&err);
        assert!(std_line.contains("A03D00"));
        assert!(!cmp_line.contains("A03D00"));
        assert!(cmp_line.contains("Net"));
    }
}
