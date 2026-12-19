//! Keep the HDC subscription device-wide. Resolve package processes again
//! while visible so restarting an app does not leave a dead PID subscription.
use super::*;
use crate::plugins::background_task;
use nsh_core::file_dialog::{FileFilter, SaveDialog};
use regex::{Regex, RegexBuilder};
use std::{path::Path, sync::LazyLock};

#[derive(Clone, Default)]
pub(crate) struct Filters {
    pub domain: String,
    pub tag: String,
    pub current: bool,
    pub regex: bool,
    pub busy: bool,
    pub error: Option<String>,
    pattern: Option<Result<Regex, String>>,
    resolving: bool,
    target: Option<(String, String)>,
    pids: Vec<u32>,
    source: Option<String>,
}

pub(crate) fn filters() -> Signal<Filters> {
    crate::projects::local::<Filters>()
}

pub(crate) fn active_bundle() -> String {
    state().with(configurations::active_bundle)
}

pub(super) fn started(id: &str, current: bool) {
    filters().update(|f| {
        f.source = Some(id.into());
        f.current = current;
        f.target = None;
        f.pids.clear();
        f.error = None;
    });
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
    let device = selected_device_id().unwrap_or_default();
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
            let active =
                selected_device_id().as_ref() == Some(&target.0) && active_bundle() == target.1;
            filters().update(|f| {
                f.resolving = false;
                if !active || !f.current {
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

pub(super) fn set_running(run: bool) {
    if filters().with_untracked(|f| f.busy) {
        return;
    }
    let target = selected_device_id().unwrap_or_default();
    let id = target.clone();
    let toolchain = current_toolchain();
    let device = app_services().device;
    let current = filters().with_untracked(|f| f.current);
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
            filters().update(|f| f.busy = false);
            match answer {
                Ok(()) => {
                    if run {
                        let changed =
                            filters().with_untracked(|f| f.source.as_ref() != Some(&target));
                        if changed {
                            clear_hilog();
                        }
                        started(&target, current);
                    }
                    state().update(|s| {
                        s.hilog_running = run;
                        if run {
                            s.show_bottom_panel = true;
                            s.active_bottom_tab = BottomTab::HiLog;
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
pub(crate) fn message() -> String {
    filters().with(|f| {
        if let Some(Err(_)) = &f.pattern {
            return nsh_core::t!("device_tools.regex_error");
        }
        if let Some(e) = &f.error {
            return e.clone();
        }
        if f.current && f.pids.is_empty() {
            return nsh_core::t!("device_tools.waiting_pid");
        }
        String::new()
    })
}

fn matches_field(input: &str, value: &str) -> bool {
    input.trim().is_empty()
        || input
            .split(',')
            .any(|part| !part.trim().is_empty() && value.eq_ignore_ascii_case(part.trim()))
}

fn accepts(f: &Filters, entry: &HiLogEntry, query: &str) -> bool {
    (!f.current || f.pids.contains(&entry.pid))
        && matches_field(&f.domain, &entry.domain)
        && matches_field(&f.tag, &entry.tag)
        && match &f.pattern {
            Some(Ok(re)) => re.is_match(&entry.raw),
            Some(Err(_)) => false,
            None => query.is_empty() || entry.raw.to_lowercase().contains(query),
        }
}
pub(super) fn filtered() -> Vec<HiLogEntry> {
    filters().with(|f| {
        state().with(|s| {
            if f.current
                && (f.target.as_ref().is_none_or(|(device, bundle)| {
                    s.selected_device_id.as_ref() != Some(device)
                        || configurations::active_bundle(s) != *bundle
                }) || f.source.as_ref() != s.selected_device_id.as_ref())
            {
                return vec![];
            }
            let query = s.hilog_filter.trim().to_lowercase();
            s.hilog_entries
                .iter()
                .filter(|entry| entry.level >= s.hilog_min_level && accepts(f, entry, &query))
                .cloned()
                .collect()
        })
    })
}

pub(crate) fn export() {
    let lines = filtered();
    let project = app_services().project;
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
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Link(String, u32, u32);
pub(crate) fn location(text: &str) -> Option<Link> {
    static RE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r"(?i)([\p{L}\p{N}_@.\\/\-]+\.(?:ets|ts|js|c|cc|cpp|h|hpp|rs|cj)):(\d+)(?::(\d+))?",
        )
        .unwrap()
    });
    let m = RE.captures(text)?;
    let line = m[2].parse().ok()?;
    let column = m.get(3).map_or(Some(1), |v| v.as_str().parse().ok())?;
    (line > 0).then(|| Link(m[1].replace('\\', "/"), line, column.max(1)))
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
        assert!(accepts(&f, &log, ""));
        f.pids = vec![10];
        assert!(!accepts(&f, &log, ""));
        f.pids.push(9);
        f.pattern = Some(Err("invalid".into()));
        assert!(!accepts(&f, &log, ""));
    }
}
