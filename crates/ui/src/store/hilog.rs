//! One independent HiLog buffer and capture handle per tab per project.
//! Only hosts that expose no session API use the single-stream adapter.
use super::*;
use crate::plugins::background_task;
use nsh_core::file_dialog::{FileFilter, SaveDialog};
use open_deveco_core::{
    DeviceFileEntry,
    hilog::{HiLogOptions, HiLogPreset, HiLogRecord, MAX_CAPACITY, MIN_CAPACITY},
    services::HiLogSession,
};
use regex::Regex;
use std::{
    path::{Path, PathBuf},
    sync::{
        Arc, LazyLock,
        atomic::{AtomicBool, Ordering},
    },
};
mod capture;
mod query;
pub(crate) use query::{
    ViewFormat, append_filter_token, close_diff, close_json, explain_with_ai, extract_error_code,
    extract_json, extract_url, kill_app, open_compare_clipboard, open_json,
};
mod rows;
pub(super) use capture::{
    append, drain, poll_streams, reset_workspace, set_running, source, started,
};
pub(crate) use capture::{
    cancel_archive, clear_device, configure, list_archives, open_archive, options, poll,
    refresh_processes,
};
use rows::Rows;
pub(crate) use rows::{Filters, Process, Row};

pub(crate) struct Tab {
    pub id: u64,
    pub filters: Filters,
    pub format: Option<ViewFormat>,
    pub json_modal: Option<query::JsonModal>,
    pub diff_modal: Option<query::DiffModal>,
    pub device: Option<String>,
    pub busy: bool,
    pub paused: bool,
    pub running: bool,
    pub options: HiLogOptions,
    pub archive: Option<String>,
    pub archives: Vec<DeviceFileEntry>,
    pub resolving: bool,
    pub error: Option<String>,
    rows: Rows,
    auto: bool,
    generation: u64,
    stream: Option<Box<dyn HiLogSession>>,
    transfer: Option<Arc<AtomicBool>>,
}

impl Tab {
    fn new(id: u64) -> Self {
        Self {
            id,
            filters: Filters::default(),
            format: None,
            json_modal: None,
            diff_modal: None,
            device: None,
            busy: false,
            paused: false,
            running: false,
            options: HiLogOptions::default(),
            archive: None,
            archives: Vec::new(),
            resolving: false,
            error: None,
            rows: Rows::default(),
            auto: false,
            generation: 0,
            stream: None,
            transfer: None,
        }
    }
    fn release(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        self.resolving = false;
        self.running = false;
        self.busy = false;
        self.paused = false;
        self.json_modal = None;
        self.diff_modal = None;
        self.auto = false;
        if let Some(flag) = self.transfer.take() {
            flag.store(true, Ordering::Release);
        }
        if let Some(stream) = self.stream.take() {
            // Reaping the HDC process may block.
            std::thread::spawn(move || drop(stream));
        }
    }
    fn select_device(&mut self, id: &str) {
        if self.device.as_deref() != Some(id) {
            self.release();
            self.rows = Rows::default();
            self.archives.clear();
            if matches!(self.filters.process, Process::Pid(..)) {
                self.filters.process = Process::All;
            }
            self.error = None;
            self.device = Some(id.to_owned());
        }
    }
    pub(crate) fn transfer(&self) -> bool {
        self.transfer.is_some()
    }
}
impl Drop for Tab {
    fn drop(&mut self) {
        self.release();
    }
}

struct Hub {
    tabs: Vec<Tab>,
    active: usize,
    serial: u64,
}

impl Default for Hub {
    fn default() -> Self {
        Self {
            tabs: vec![Tab::new(1)],
            active: 0,
            serial: 1,
        }
    }
}

impl Hub {
    fn current(&self) -> &Tab {
        &self.tabs[self.active]
    }
    fn current_mut(&mut self) -> &mut Tab {
        &mut self.tabs[self.active]
    }
    fn find(&mut self, id: u64, generation: u64) -> Option<&mut Tab> {
        self.tabs
            .iter_mut()
            .find(|s| s.id == id && s.generation == generation)
    }
    fn add(&mut self, options: HiLogOptions) -> &mut Tab {
        self.serial += 1;
        let mut tab = Tab::new(self.serial);
        tab.options = options;
        self.active = self.tabs.len();
        self.tabs.push(tab);
        self.current_mut()
    }
    fn remove(&mut self, id: u64) {
        if let Some(i) = self.tabs.iter().position(|t| t.id == id) {
            self.tabs.remove(i);
            if self.tabs.is_empty() {
                self.add(HiLogOptions::default());
            } else if self.active > i || self.active >= self.tabs.len() {
                self.active -= 1;
            }
        }
    }
}

fn hub() -> Signal<std::rc::Rc<std::cell::RefCell<Hub>>> {
    crate::projects::local()
}
fn observe<T>(read: impl FnOnce(&Hub) -> T) -> T {
    hub().with(|v| read(&v.borrow()))
}
fn peek<T>(read: impl FnOnce(&Hub) -> T) -> T {
    hub().with_untracked(|v| read(&v.borrow()))
}
fn update(f: impl FnOnce(&mut Hub)) {
    let h = hub();
    let value = h.get_untracked();
    f(&mut value.borrow_mut());
    h.set(value);
}
pub(crate) fn with<T>(read: impl FnOnce(&Tab) -> T) -> T {
    observe(|h| read(h.current()))
}
fn change(f: impl FnOnce(&mut Tab)) {
    update(|h| f(h.current_mut()));
}
pub(crate) fn edit(f: impl FnOnce(&mut Filters)) {
    change(|tab| {
        f(&mut tab.filters);
        tab.filters.compile();
        if tab.filters.parsed.package_mine {
            tab.filters.mine = active_bundle();
        }
        tab.rows.refresh(&tab.filters);
    });
}
pub(crate) fn active_bundle() -> String {
    state().with(configurations::active_bundle)
}
pub(crate) fn selected() -> u64 {
    with(|t| t.id)
}
pub(crate) fn tabs() -> Vec<(u64, Option<String>, bool)> {
    observe(|h| {
        h.tabs
            .iter()
            .map(|t| {
                (
                    t.id,
                    t.archive.clone().or_else(|| {
                        t.device.as_ref().map(|device| match &t.filters.process {
                            Process::Current(name) | Process::Package(name) => {
                                format!("{device} · {name}")
                            }
                            Process::Pid(pid, _) => format!("{device} · {pid}"),
                            Process::All => device.clone(),
                        })
                    }),
                    t.running,
                )
            })
            .collect()
    })
}
pub(crate) fn select(id: u64) {
    update(|h| {
        if let Some(i) = h.tabs.iter().position(|t| t.id == id) {
            h.active = i;
        }
    });
}
fn defaults() -> HiLogOptions {
    HiLogOptions {
        capacity: editor_pref(|p| p.hilog.capacity.clamp(MIN_CAPACITY, MAX_CAPACITY)),
        ..Default::default()
    }
}
pub(crate) fn add() {
    let options = defaults();
    let device = hilog_device();
    update(|h| h.add(options).device = device);
}
pub(crate) fn close(id: u64) {
    let is_legacy = peek(|h| {
        h.tabs
            .iter()
            .any(|t| t.id == id && t.running && t.stream.is_none())
    });
    if is_legacy {
        let service = app_services().device;
        if peek(|h| h.tabs.iter().any(|t| t.id == id && t.busy)) {
            return;
        }
        update(|h| {
            if let Some(t) = h.tabs.iter_mut().find(|t| t.id == id) {
                t.busy = true;
            }
        });
        background_task(
            move |_| service.stop_hilog().map_err(|e| e.to_string()),
            move |res| {
                update(|h| match res {
                    Ok(()) => h.remove(id),
                    Err(error) => {
                        if let Some(t) = h.tabs.iter_mut().find(|t| t.id == id) {
                            t.error = Some(error);
                            t.busy = false;
                        }
                    }
                })
            },
        );
        return;
    }
    if !app_services().device.supports_hilog_sessions()
        && peek(|h| h.tabs.iter().any(|t| t.id == id && t.busy))
    {
        return;
    }
    update(|h| h.remove(id));
}
pub(super) fn select_device(id: String) {
    if with(|t| t.busy || t.archive.is_some()) {
        return;
    }
    let restart = hilog_running();
    if with(|t| t.device.as_deref() == Some(id.as_str())) {
        return;
    }
    change(|t| t.select_device(&id));
    if restart {
        set_running(true);
    }
}
pub(crate) fn clear() {
    change(|t| t.rows.clear());
}
pub(crate) fn pause() {
    change(|t| t.paused = !t.paused);
}
pub(crate) fn choices() -> Vec<(Process, bool)> {
    with(|t| t.rows.choices())
}
pub(crate) fn choose(p: Process) {
    edit(|f| f.process = p);
    if with(|t| t.archive.is_none() && t.running && t.filters.process != Process::All) {
        refresh_processes();
    }
}
pub(crate) fn json(tab: u64, seq: u64) {
    change(|t| {
        if t.id == tab {
            t.rows.json(seq);
        }
    });
}
pub(crate) fn bookmark(tab: u64, seq: u64) {
    change(|t| {
        if t.id == tab {
            t.rows.bookmark(seq, &t.filters);
        }
    });
}
pub(crate) fn stack(tab: u64, seq: u64) -> String {
    with(|t| {
        if t.id == tab {
            t.rows.stack(seq)
        } else {
            String::new()
        }
    })
}

pub(crate) fn set_format(action: impl FnOnce(&mut ViewFormat)) {
    change(|t| action(t.format.get_or_insert_with(ViewFormat::standard)));
}
pub(crate) fn display(index: usize) -> Option<SharedString> {
    with(|t| t.rows.at(index).map(|r| r.render(t.format.as_ref())))
}
pub(crate) fn count() -> usize {
    with(|t| t.rows.len())
}
pub(crate) fn row<T>(index: usize, f: impl FnOnce(&Row) -> T) -> Option<T> {
    with(|t| t.rows.at(index).map(f))
}
pub(crate) fn highlight(text: &str) -> Option<std::ops::Range<usize>> {
    with(|t| t.filters.hit(text))
}
pub(crate) fn copy_all() -> String {
    with(|t| {
        (0..t.rows.len())
            .filter_map(|i| t.rows.at(i))
            .map(|r| r.render(t.format.as_ref()).to_string())
            .collect::<Vec<_>>()
            .join("\n")
    })
}
pub(super) fn filtered() -> Vec<HiLogEntry> {
    with(|t| {
        (0..t.rows.len())
            .filter_map(|i| t.rows.at(i))
            .map(|r| r.record.entry.clone())
            .collect()
    })
}

pub(crate) fn error_message() -> Option<String> {
    with(|t| {
        if t.filters.invalid() {
            Some(nsh_core::t!("device_tools.regex_error"))
        } else {
            t.error.clone()
        }
    })
}
pub(crate) fn empty_hint() -> &'static str {
    if with(|t| !t.rows.empty()) {
        "panels.hilog_no_matches"
    } else if with(|t| t.archive.is_some()) {
        "hilog_sessions.empty_archive"
    } else if hilog_device().is_none() {
        "panels.hilog_waiting"
    } else if !hilog_running() {
        "panels.hilog_stopped"
    } else if with(|t| t.filters.process != Process::All) {
        "device_tools.waiting_pid"
    } else if with(|t| {
        let p = &t.filters.criteria;
        !p.query.is_empty() || !p.tag.is_empty() || !p.domain.is_empty()
    }) {
        "panels.hilog_no_matches"
    } else {
        "panels.hilog_listening"
    }
}

pub(crate) fn presets() -> Vec<String> {
    editor_pref(|p| p.hilog.presets.keys().cloned().collect())
}
pub(crate) fn save_preset(name: &str) {
    let name = name.trim();
    if name.is_empty()
        || name.contains(char::is_control)
        || name.len() > 128
        || with(|t| t.filters.invalid())
    {
        return;
    }
    let preset = with(|t| t.filters.criteria.clone());
    quick_preference(|p| {
        p.hilog.presets.insert(name.to_owned(), preset.clone());
    });
}
pub(crate) fn apply_preset(name: &str) {
    if let Some(criteria) = editor_pref(|p| p.hilog.presets.get(name).cloned()) {
        edit(|f| f.criteria = criteria);
    }
}
pub(crate) fn delete_preset(name: &str) {
    quick_preference(|p| {
        p.hilog.presets.remove(name);
    });
}

#[cfg(test)]
pub(super) fn seed(row: HiLogEntry) {
    change(|tab| {
        tab.rows
            .push([row.into()], tab.options.capacity, &tab.filters)
    });
}
#[cfg(test)]
pub(super) fn switch_pending() {
    change(|tab| tab.busy = true);
}

#[cfg(test)]
mod tests;
pub(crate) fn export() {
    let lines = super::filtered_hilog_entries();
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
impl Link {
    pub(crate) fn path(&self) -> &str {
        &self.0
    }
    pub(crate) fn line(&self) -> u32 {
        self.1
    }
    pub(crate) fn column(&self) -> u32 {
        self.2
    }
}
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

/// Never open arbitrary host paths supplied in a runtime log. Accept unique
/// workspace suffixes and stop on ambiguous matches.
pub(crate) fn resolve_source(name: &str) -> Option<PathBuf> {
    let normalized = name.replace('\\', "/");
    let path = Path::new(&normalized);
    state().with_untracked(|s| {
        let mut part = path;
        loop {
            let mut hits = s.files.iter().filter(|f| {
                Path::new(&f.full_path.to_string_lossy().replace('\\', "/")).ends_with(part)
            });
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
    })
}

pub(crate) fn jump(Link(name, line, column): &Link) {
    if let Some(path) = resolve_source(name) {
        open_diagnostic_location(path, *line, *column);
    } else {
        set_status_custom(format!(
            "{} · {name}",
            nsh_core::t!("device_tools.no_source")
        ));
    }
}

#[cfg(test)]
mod location_tests {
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
}
