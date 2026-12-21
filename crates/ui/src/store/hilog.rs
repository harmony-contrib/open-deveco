//! Keep the HDC subscription device-wide. Resolve package processes again
//! while visible so restarting an app does not leave a dead PID subscription.
use super::*;
use crate::plugins::background_task;
use nsh_core::file_dialog::{FileFilter, SaveDialog};
use regex::{Regex, RegexBuilder};
use std::{path::Path, sync::LazyLock};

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
    URL_RE.find(text).map(|m| m.as_str().to_owned())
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

#[derive(Clone, Default)]
pub(crate) struct Filters {
    pub domain: String,
    pub tag: String,
    pub current: bool,
    pub regex: bool,
    pub paused: bool,
    pub format: ViewFormat,
    pub json_modal: Option<JsonModal>,
    pub diff_modal: Option<DiffModal>,
    frozen: Option<Vec<HiLogEntry>>,
    pub busy: bool,
    pub error: Option<String>,
    pattern: Option<Result<Regex, String>>,
    resolving: bool,
    target: Option<(String, String)>,
    pids: Vec<u32>,
    source: Option<String>,
    // A panel override must never change the devices checked in Run.
    pub(super) device: Option<String>,
    generation: u64,
    revision: u64,
}

pub(crate) fn filters() -> Signal<Filters> {
    crate::projects::local::<Filters>()
}

pub(crate) fn active_bundle() -> String {
    state().with(configurations::active_bundle)
}

fn activate(f: &mut Filters, id: &str) {
    f.source = Some(id.into());
    f.target = None;
    f.pids.clear();
    f.error = None;
    f.generation = f.generation.wrapping_add(1);
}

pub(super) fn started(id: &str, current: bool) {
    // A new Run/Debug session owns the subscription until a manual switch.
    filters().update(|f| {
        f.device = None;
        f.busy = false;
        f.current = current;
        activate(f, id);
    });
}

pub(super) fn source() -> Option<String> {
    filters().with(|f| if f.busy { None } else { f.source.clone() })
}

pub(super) fn drain(device: &dyn open_deveco_core::DeviceService) -> Vec<HiLogEntry> {
    // start_hilog clears the old queue and may already have buffered the first
    // entries from the new target before the UI receives its completion.
    if !hilog_running() || source().is_none() {
        Vec::new()
    } else {
        device.drain_hilog()
    }
}

pub(super) fn append(s: &mut IdeState, entries: Vec<HiLogEntry>) {
    if entries.is_empty() {
        return;
    }
    s.hilog_entries.extend(entries);
    let overflow = s.hilog_entries.len().saturating_sub(2000);
    s.hilog_entries.drain(..overflow);
    // The ring can change even when the length stays constant.
    filters().update(|f| f.revision = f.revision.wrapping_add(1));
}

pub(crate) fn entries() -> Memo<Vec<HiLogEntry>> {
    // Keep cursor moves and unrelated IDE state updates from cloning the ring.
    let inputs = computed(|| {
        filters().with(|f| {
            state().with(|s| {
                let app = f.current.then(|| {
                    (
                        f.device.as_ref().or(s.selected_device_id.as_ref()).cloned(),
                        configurations::active_bundle(s),
                        f.source.clone(),
                        f.target.clone(),
                        f.pids.clone(),
                    )
                });
                (
                    f.revision,
                    f.paused,
                    s.hilog_entries.len(),
                    s.hilog_min_level,
                    s.hilog_filter.clone(),
                    f.tag.clone(),
                    f.domain.clone(),
                    f.regex,
                    app,
                )
            })
        })
    });
    computed(move || {
        inputs.with(|_| ());
        untracked(|| {
            if let Some(frozen) = filters().with_untracked(|f| f.frozen.clone()) {
                return frozen;
            }
            super::filtered_hilog_entries()
        })
    })
}

pub(crate) fn toggle_pause() {
    let was_paused = filters().with_untracked(|f| f.paused);
    if was_paused {
        filters().update(|f| {
            f.paused = false;
            f.frozen = None;
            f.revision = f.revision.wrapping_add(1);
        });
    } else {
        let snapshot = super::filtered_hilog_entries();
        filters().update(|f| {
            f.paused = true;
            f.frozen = Some(snapshot);
            f.revision = f.revision.wrapping_add(1);
        });
    }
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
    filters().update(|f| {
        f.json_modal = Some(JsonModal {
            title,
            value,
            pretty,
        })
    });
}

pub(crate) fn close_json() {
    filters().update(|f| f.json_modal = None);
}

pub(crate) fn open_compare_clipboard(selection: String) {
    crate::plugins::app_owner().run(move || {
        spawn(async move {
            let clipboard = clipboard_text().await;
            filters().update(|f| {
                f.diff_modal = Some(DiffModal {
                    clipboard,
                    selection,
                })
            });
        });
    });
}

pub(crate) fn close_diff() {
    filters().update(|f| f.diff_modal = None);
}

pub(crate) fn kill_app(pid: Option<u32>) {
    let Some(device) = hilog_device() else {
        return;
    };
    let fallback_bundle = active_bundle();
    let service = app_services().device;
    let toolchain = current_toolchain();
    background_task(
        move |_| {
            service.configure_toolchain(&toolchain);
            let bundle = if let Some(target_pid) = pid {
                service
                    .list_processes(&device)
                    .ok()
                    .and_then(|list| {
                        list.into_iter()
                            .find(|p| p.pid == target_pid)
                            .map(|p| p.bundle_name)
                    })
                    .filter(|n| !n.is_empty())
                    .unwrap_or_else(|| fallback_bundle.clone())
            } else {
                fallback_bundle.clone()
            };
            if bundle.is_empty() {
                return Err(nsh_core::t!("device_tools.waiting_pid"));
            }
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

pub(crate) fn analyze_in_faultlog(index: usize) {
    let lines: Vec<String> = filtered()
        .into_iter()
        .enumerate()
        .filter(|(i, _)| i.abs_diff(index) <= 20)
        .map(|(_, e)| if e.raw.is_empty() { e.message } else { e.raw })
        .collect();
    if lines.is_empty() {
        return;
    }
    let path = std::env::temp_dir().join(format!("open-deveco-hilog-{}.txt", std::process::id()));
    if std::fs::write(&path, lines.join("\n")).is_ok() {
        crate::panels::faultlog::open_file(path);
    }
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

pub(crate) fn switch_app(checked: bool) {
    filters().update(|f| {
        f.current = checked;
        f.error = None;
        f.pids.clear();
        f.target = None;
    });
    poll()
}

pub(crate) fn poll() {
    let device = hilog_device().unwrap_or_default();
    if filters().with_untracked(|f| f.busy) {
        return;
    }
    if hilog_running()
        && filters().with_untracked(|f| f.source.as_ref().is_some_and(|id| *id != device))
    {
        set_running(!device.is_empty());
        return;
    }
    if !hilog_running()
        || device.is_empty()
        || filters().with_untracked(|f| !f.current || f.resolving)
    {
        return;
    }
    let bundle = active_bundle();
    if bundle.is_empty() {
        return;
    }
    filters().update(|f| f.resolving = true);
    let service = app_services().device;
    let target = (device.clone(), bundle.clone());
    let generation = filters().with_untracked(|f| f.generation);
    background_task(
        move |_| {
            service
                .list_processes(&device)
                .map(|rows| {
                    rows.into_iter()
                        .filter(|p| p.bundle_name.split(':').next() == Some(bundle.as_str()))
                        .map(|p| p.pid)
                        .collect::<Vec<_>>()
                })
                .map_err(|e| e.to_string())
        },
        move |answer| {
            let active = hilog_running()
                && hilog_device().as_ref() == Some(&target.0)
                && active_bundle() == target.1;
            filters().update(|f| {
                f.resolving = false;
                if !active || !f.current || generation != f.generation {
                    return;
                }
                f.target = Some(target);
                match answer {
                    Ok(pids) => {
                        f.pids = pids;
                        f.error = None;
                    }
                    Err(e) => {
                        f.error = Some(e);
                        f.pids.clear();
                    }
                }
            });
        },
    );
}

pub(super) fn reset_workspace() {
    let stopping = hilog_running() || filters().with_untracked(|f| f.busy);
    filters().update(|f| {
        *f = Filters {
            generation: f.generation.wrapping_add(1),
            ..Default::default()
        };
    });
    state().update(|s| {
        s.hilog_entries.clear();
        s.hilog_filter.clear();
        s.hilog_running = false;
    });
    if stopping && let Err(e) = app_services().device.stop_hilog() {
        log::warn!("Stopping HiLog for the previous project: {e}");
    }
}

pub(super) fn set_running(run: bool) {
    if filters().with_untracked(|f| f.busy) {
        return;
    }
    let target = hilog_device().unwrap_or_default();
    if run && target.is_empty() {
        set_status_custom(nsh_core::t!("status.no_hdc_device"));
        return;
    }
    let id = target.clone();
    let toolchain = current_toolchain();
    let device = app_services().device;
    let generation = filters().with_untracked(|f| f.generation);
    filters().update(|f| f.busy = true);
    background_task(
        move |_| {
            device.configure_toolchain(&toolchain);
            if run {
                device.start_hilog(&id, None)
            } else {
                device.stop_hilog()
            }
            .map_err(|e| e.to_string())
        },
        move |answer| {
            if filters().with_untracked(|f| f.generation != generation) {
                return;
            }
            filters().update(|f| f.busy = false);
            match answer {
                Ok(()) => {
                    if run {
                        let changed =
                            filters().with_untracked(|f| f.source.as_ref() != Some(&target));
                        if changed {
                            clear_hilog();
                        }
                        filters().update(|f| activate(f, &target));
                    }
                    state().update(|s| {
                        s.hilog_running = run;
                        if run {
                            s.open_tool(BottomTab::HiLog);
                            s.status_message = StatusText::Custom(
                                format!("{}{}", nsh_core::t!("status.hilog_streaming"), target)
                                    .into(),
                            );
                        } else {
                            s.status_message = StatusText::Key("status.hilog_stopped");
                        }
                    });
                    if run {
                        poll();
                    }
                }
                Err(e) => {
                    state().update(|s| {
                        s.hilog_running = false;
                    });
                    let msg = format!("{} · {e}", nsh_core::t!("status.hilog_prefix"));
                    notices::post(
                        notices::Level::Error,
                        msg.clone(),
                        Some(notices::Action::Toolchain),
                    );
                    set_status_custom(msg);
                }
            }
        },
    );
}

pub(crate) fn compile() {
    let text = hilog_filter();
    filters().update(|f| {
        f.pattern = (f.regex && !text.is_empty()).then(|| {
            RegexBuilder::new(&text)
                .size_limit(2 * 1024 * 1024)
                .build()
                .map_err(|e| e.to_string())
        })
    });
}
pub(crate) fn error_message() -> Option<String> {
    filters().with(|f| {
        if let Some(Err(_)) = &f.pattern {
            Some(nsh_core::t!("device_tools.regex_error"))
        } else {
            f.error.clone()
        }
    })
}

pub(crate) fn empty_hint() -> &'static str {
    if state().with(|s| !s.hilog_entries.is_empty()) {
        return "panels.hilog_no_matches";
    }
    if hilog_device().is_none() {
        return "panels.hilog_waiting";
    }
    if !hilog_running() {
        return "panels.hilog_stopped";
    }
    if filters().with(|f| f.current && f.pids.is_empty()) {
        return "device_tools.waiting_pid";
    }
    if !hilog_filter().is_empty() || filters().with(|f| !f.domain.is_empty() || !f.tag.is_empty()) {
        "panels.hilog_no_matches"
    } else {
        "panels.hilog_listening"
    }
}

fn matches_field(input: &str, value: &str) -> bool {
    input.trim().is_empty()
        || input
            .split(',')
            .any(|part| !part.trim().is_empty() && value.eq_ignore_ascii_case(part.trim()))
}

fn accepts_query(f: &Filters, entry: &HiLogEntry, parsed: &ParsedQuery) -> bool {
    if let Some(level) = parsed.min_level
        && entry.level < level
    {
        return false;
    }
    if parsed.package_mine && !f.pids.is_empty() && !f.pids.contains(&entry.pid) {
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
    let domain = norm_domain(&entry.domain);
    if !parsed.domains.is_empty() && !parsed.domains.contains(&domain) {
        return false;
    }
    if parsed.exclude_domains.contains(&domain) {
        return false;
    }
    if !parsed.pids.is_empty() && !parsed.pids.contains(&entry.pid) {
        return false;
    }
    if parsed.exclude_pids.contains(&entry.pid) {
        return false;
    }
    let hay = entry.raw.to_ascii_lowercase();
    if !parsed.packages.is_empty() && !parsed.packages.iter().any(|p| hay.contains(p)) {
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

fn accepts(f: &Filters, entry: &HiLogEntry, query: &str, parsed: &ParsedQuery) -> bool {
    (!f.current || f.pids.contains(&entry.pid))
        && matches_field(&f.domain, &entry.domain)
        && matches_field(&f.tag, &entry.tag)
        && match &f.pattern {
            Some(Ok(re)) => re.is_match(&entry.raw),
            Some(Err(_)) => false,
            None => {
                if query.is_empty() {
                    true
                } else {
                    accepts_query(f, entry, parsed)
                }
            }
        }
}
pub(super) fn filtered() -> Vec<HiLogEntry> {
    filters().with(|f| {
        state().with(|s| {
            let target = f.device.as_ref().or(s.selected_device_id.as_ref());
            if f.current
                && (f.target.as_ref().is_none_or(|(device, bundle)| {
                    target != Some(device) || configurations::active_bundle(s) != *bundle
                }) || f.source.as_ref() != target)
            {
                return vec![];
            }
            let query = s.hilog_filter.trim();
            let parsed = parse_query(query);
            s.hilog_entries
                .iter()
                .filter(|entry| {
                    entry.level >= s.hilog_min_level && accepts(f, entry, query, &parsed)
                })
                .cloned()
                .collect()
        })
    })
}

pub(crate) fn export() {
    let lines = filtered();
    let project = app_services().project;
    crate::plugins::app_owner().run(move || {
        spawn(async move {
            let dialog = SaveDialog::new()
                .file_name("hilog.log")
                .title(nsh_core::t!("device_tools.export"))
                .filter(FileFilter::new("HiLog", ["log", "txt"]));
            match pick_save_path(dialog).await {
                Ok(Some(path)) => background_task(
                    move |_| {
                        let mut content = String::new();
                        for entry in lines {
                            content.push_str(&entry.raw);
                            content.push('\n');
                        }
                        project
                            .write_project_file(&path, &content)
                            .map_err(|e| e.to_string())?;
                        Ok(path)
                    },
                    |r| match r {
                        Ok(p) => set_status_custom(format!(
                            "{} · {}",
                            nsh_core::t!("device_tools.export"),
                            p.display()
                        )),
                        Err(e) => set_status_custom(e),
                    },
                ),
                Err(e) => set_status_custom(e),
                Ok(None) => {}
            }
        });
    });
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Link(String, u32, u32);
/// A UTF-8 byte range for highlighting the original spelling, and the
/// normalized location for navigation. Keep drive letters and source paths
/// with spaces intact. TS emits (line,column) instead of a colon pair.
pub(crate) fn location_range(text: &str) -> Option<(std::ops::Range<usize>, Link)> {
    static RE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(concat!(
            r"(?i)\.(?:ets|tsx?|jsx?|json5?|c|cc|cpp|cxx|h|hpp|hxx|rs|cj)",
            r"(?::([0-9]+)(?::([0-9]+))?|\(([0-9]+),[ \t]*([0-9]+)\))"
        ))
        .unwrap()
    });
    RE.captures_iter(text).find_map(|m| {
        let suffix = m.get(0)?;
        let line = m.get(1).or_else(|| m.get(3))?.as_str().parse().ok()?;
        let column = m
            .get(2)
            .or_else(|| m.get(4))
            .map_or(Some(1), |v| v.as_str().parse().ok())?;
        if line == 0 {
            return None;
        }
        let prefix = &text[..suffix.start()];
        let stem = prefix
            .rsplit([
                '\n', '\r', '\t', '=', '>', '"', '\'', '\u{60}', '[', ']', '|',
            ])
            .next()?
            .trim_start();
        let stem = if let Some((before, tail)) = stem.rsplit_once(':') {
            if tail.starts_with("//") {
                return None;
            }
            if tail.starts_with(['/', '\\'])
                && before
                    .as_bytes()
                    .last()
                    .is_some_and(u8::is_ascii_alphabetic)
                && (before.len() == 1
                    || before[..before.len() - 1]
                        .ends_with(|c: char| c.is_whitespace() || matches!(c, '(' | ':')))
            {
                &stem[before.len() - 1..]
            } else {
                tail.trim_start()
            }
        } else {
            stem
        };
        let stem = stem
            .rsplit_once('(')
            .filter(|(_, tail)| !tail.contains(')'))
            .map_or(stem, |(_, p)| p.trim_start());
        let stem = stem
            .strip_prefix("at ")
            .or_else(|| stem.strip_prefix("from "))
            .unwrap_or(stem);
        let stem = stem
            .rsplit_once(" /")
            .map_or(stem, |(_, tail)| &stem[stem.len() - tail.len() - 1..]);
        if stem.is_empty() || stem.ends_with(['/', '\\']) {
            return None;
        }
        let start = prefix.len() - stem.len();
        let path = &text[start..suffix.start() + suffix.as_str().find([':', '('])?];
        Some((
            start..suffix.end(),
            Link(path.replace('\\', "/"), line, column.max(1)),
        ))
    })
}

#[cfg(test)]
fn location(text: &str) -> Option<Link> {
    location_range(text).map(|(_, link)| link)
}

pub(crate) fn jump(Link(name, line, column): &Link) {
    // Never open arbitrary host paths supplied in a device log. Accept
    // unique workspace suffixes and stop on ambiguous matches.
    let path = state().with_untracked(|s| {
        let mut part = Path::new(name);
        loop {
            let mut hits = s.files.iter().filter(|f| f.full_path.ends_with(part));
            if let Some(hit) = hits.next() {
                return hits.next().is_none().then(|| hit.full_path.clone());
            }
            let mut components = part.components();
            components.next()?;
            part = components.as_path();
            if part.as_os_str().is_empty() {
                return None;
            }
        }
    });
    if let Some(path) = path {
        open_diagnostic_location(path, *line, *column);
    } else {
        set_status_custom(format!(
            "{} · {name}",
            nsh_core::t!("device_tools.no_source")
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn links_paths_with_optional_columns() {
        assert_eq!(
            location("at build (entry/src/main/ets/pages/Index.ets:42:5)"),
            Some(Link("entry/src/main/ets/pages/Index.ets".into(), 42, 5))
        );
        assert_eq!(
            location("Index.ets:42"),
            Some(Link("Index.ets".into(), 42, 1))
        );
        assert_eq!(location("lib.rs:0"), None);
        assert_eq!(location("10:42:23.2"), None);
    }
    #[test]
    fn compiler_ranges_preserve_spaces_drive_letters_and_unicode_offsets() {
        for (head, source, tail, normalized) in [
            (
                "编译 ⚠ ArkTS:ERROR File: ",
                "C:\\My App\\entry\\Foo.d.ets:9:4",
                ": unexpected",
                "C:/My App/entry/Foo.d.ets",
            ),
            ("  --> ", "src/hello world.rs:9:4", "", "src/hello world.rs"),
            (
                "at render (",
                "entry/src/初 始.tsx:9:4",
                ")",
                "entry/src/初 始.tsx",
            ),
            (
                "",
                "/Users/A B/test.jsx(9, 4)",
                ": error TS001",
                "/Users/A B/test.jsx",
            ),
            (
                "[tool] diagnostic=",
                "entry/build-profile.json5:9:4",
                " warning",
                "entry/build-profile.json5",
            ),
            ("", "Test File.cxx:9:4", "", "Test File.cxx"),
            ("File:", "/src/main.cpp:9:4", "", "/src/main.cpp"),
            ("at main (", "D:/src/main.cj:9:4", ")", "D:/src/main.cj"),
        ] {
            let text = format!("{head}{source}{tail}");
            let (range, link) = location_range(&text).unwrap();
            assert_eq!(&text[range], source);
            assert_eq!(link, Link(normalized.into(), 9, 4));
        }
        assert_eq!(location("https://example.org/lib.cxx:10"), None);
        assert_eq!(location("manifest.json:0"), None);
    }
    #[test]
    fn pid_and_advanced_filters_are_conjunctive() {
        let mut f = Filters {
            current: true,
            pids: vec![9],
            tag: "OH, JSApp".into(),
            domain: "A03d00".into(),
            pattern: Some(Regex::new("test[0-9]+").map_err(|e| e.to_string())),
            ..Default::default()
        };
        let log = HiLogEntry {
            raw: "test42".into(),
            pid: 9,
            tid: 0,
            tag: "JSApp".into(),
            domain: "a03D00".into(),
            level: HiLogLevel::Info,
            message: "test42".into(),
            timestamp: String::new(),
        };
        let empty = parse_query("");
        assert!(accepts(&f, &log, "", &empty));
        f.pids = vec![10];
        assert!(!accepts(&f, &log, "", &empty));
        f.pids.push(9);
        f.pattern = Some(Err("invalid".into()));
        assert!(!accepts(&f, &log, "", &empty));
    }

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

        let f = Filters {
            pids: vec![42],
            ..Default::default()
        };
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
        assert!(accepts_query(&f, &err, &parsed));
        let mut thermal = err.clone();
        thermal.tag = "Thermal".into();
        assert!(!accepts_query(&f, &thermal, &parsed));
        let mut info = err.clone();
        info.level = HiLogLevel::Info;
        assert!(!accepts_query(&f, &info, &parsed));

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
