//! Lazy, per-device tree and preview. The address bar can jump into a
//! sandbox even on systems that disallow listing one of its ancestors.
mod dialogs;
#[cfg(test)]
mod sandbox_tests;
mod scoped;
use super::*;
use crate::controls::{
    button, context_menu_action, context_submenu, hint_tooltip, lucide_icon, rows::Rows,
    with_context_menu,
};
use nsh_core::{
    PressEvent,
    element::{FileDragEvent, FileDropEvent, ImageSrc},
    file_dialog::OpenDialog,
};
use open_deveco_core::{
    DeviceDownload, DeviceFileEntry as Entry, DeviceFilePreview as Preview, DownloadChoice,
};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FileKind {
    Database,
    Preferences,
    Package,
    FaultLog,
    Code,
    Other,
}

fn classify_device_file(path: &str) -> FileKind {
    let lower = path.to_ascii_lowercase();
    let name = lower.rsplit('/').next().unwrap_or(&lower);
    if name.ends_with(".db")
        || name.ends_with(".rdb")
        || name.ends_with(".sqlite")
        || name.ends_with(".sqlite3")
    {
        FileKind::Database
    } else if name.ends_with(".xml") && (lower.contains("/preferences/") || name.contains("pref")) {
        FileKind::Preferences
    } else if name.ends_with(".hap") || name.ends_with(".hsp") || name.ends_with(".app") {
        FileKind::Package
    } else if name.contains("cppcrash")
        || name.contains("jscrash")
        || name.contains("appfreeze")
        || lower.contains("/faultlog/")
    {
        FileKind::FaultLog
    } else if matches!(
        name.rsplit('.').next(),
        Some(
            "ets"
                | "ts"
                | "js"
                | "json"
                | "json5"
                | "cpp"
                | "cc"
                | "h"
                | "hpp"
                | "c"
                | "rs"
                | "cj"
                | "toml"
                | "yaml"
                | "yml"
                | "md"
                | "txt"
                | "log"
                | "cfg"
                | "ini"
                | "xml"
        )
    ) {
        FileKind::Code
    } else {
        FileKind::Other
    }
}

fn bundle_from_sandbox_path(path: &str) -> Option<String> {
    let rest = path
        .strip_prefix("/data/app/el2/")
        .or_else(|| path.strip_prefix("/data/app/el1/"))?;
    let (_, after_user) = rest.split_once('/')?;
    let after_base = after_user.strip_prefix("base/")?;
    let bundle = after_base.split('/').next()?;
    (bundle.contains('.') && !bundle.contains([':', '\\'])).then(|| bundle.to_string())
}

fn temp_copy_path(name: &str) -> PathBuf {
    let safe: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_') {
                c
            } else {
                '_'
            }
        })
        .collect();
    let dir = std::env::temp_dir().join("open-deveco-device");
    let _ = std::fs::create_dir_all(&dir);
    dir.join(if safe.is_empty() {
        "device-file".into()
    } else {
        safe
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum TransferDirection {
    Upload,
    Download,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum TransferState {
    Running,
    Done,
    Failed(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Transfer {
    pub id: u64,
    pub name: String,
    pub direction: TransferDirection,
    pub total_bytes: u64,
    pub done_bytes: u64,
    pub state: TransferState,
}

#[derive(Clone, Default)]
pub(super) struct Browser {
    scope: Option<scoped::Scope>,
    task: open_deveco_core::TaskContext,
    prompt: Option<dialogs::Prompt>,
    editor: Option<dialogs::Editor>,
    root: String,
    address: String,
    filter: String,
    expanded: BTreeMap<String, Vec<Entry>>,
    selected: Option<Entry>,
    selection: BTreeMap<String, Entry>,
    preview: Option<(String, Preview)>,
    preview_path: Option<String>,
    preview_query: String,
    preview_editing: bool,
    preview_draft: String,
    drag_over: bool,
    transfers: Vec<Transfer>,
    next_transfer: u64,
}

fn child(dir: &str, name: &str) -> String {
    format!("{}/{name}", dir.trim_end_matches('/'))
}
fn parent(path: &str) -> String {
    path.rsplit_once('/')
        .map(|(s, _)| s)
        .filter(|s| !s.is_empty())
        .unwrap_or("/")
        .into()
}
pub(super) fn valid_name(name: &str) -> bool {
    !matches!(name.trim(), "" | "." | "..")
        && name == name.trim()
        && !name.contains(['/', '\\'])
        && (!cfg!(windows) || !name.contains(':'))
        && !name.contains(char::is_control)
}
impl Browser {
    fn current(&self) -> String {
        match self.selected.as_ref() {
            Some(e) if e.is_dir => e.path.clone(),
            Some(e) => parent(&e.path),
            None => self.root.clone(),
        }
    }
    fn collapse(&mut self, path: &str) {
        let prefix = child(path, "");
        self.expanded
            .retain(|k, _| k != path && !k.starts_with(&prefix));
        if self
            .selected
            .as_ref()
            .is_some_and(|e| e.path.starts_with(&prefix))
        {
            self.selected = None;
        }
        self.selection.retain(|k, _| !k.starts_with(&prefix));
    }
    fn refresh(&mut self, dir: String, entries: Vec<Entry>) {
        // Only invalidate descendants of directories that disappeared. Collapsing
        // the refreshed parent would also discard unrelated keyboard selections.
        let open: BTreeSet<_> = entries
            .iter()
            .filter(|e| e.is_dir)
            .map(|e| e.path.as_str())
            .collect();
        for old in self.expanded.remove(&dir).unwrap_or_default() {
            if old.is_dir && !open.contains(old.path.as_str()) {
                self.collapse(&old.path);
            }
        }
        let anchor = self.selected.as_ref().map(|e| e.path.clone());
        self.selection.retain(|path, old| {
            if parent(path) != dir {
                return true;
            }
            if let Some(current) = entries
                .iter()
                .find(|e| e.path == *path && e.is_dir == old.is_dir)
            {
                old.clone_from(current);
                true
            } else {
                false
            }
        });
        self.selected = anchor
            .and_then(|key| self.selection.get(&key))
            .or_else(|| self.selection.values().next_back())
            .cloned();
        self.expanded.insert(dir, entries);
    }

    fn rows(&self) -> Vec<(Entry, usize)> {
        fn append(
            tree: &Browser,
            path: &str,
            depth: usize,
            query: &str,
            output: &mut Vec<(Entry, usize)>,
        ) {
            if let Some(rows) = tree.expanded.get(path) {
                for row in rows {
                    if query.is_empty() || row.name.to_lowercase().contains(query) {
                        output.push((row.clone(), depth));
                    }
                    if row.is_dir {
                        append(tree, &row.path, depth + 1, query, output);
                    }
                }
            }
        }
        let query = self.filter.trim().to_lowercase();
        let mut rows = Vec::new();
        append(self, &self.root, 0, &query, &mut rows);
        rows
    }
    fn selected_entries(&self) -> Vec<Entry> {
        if !self.selection.is_empty() {
            self.selection.values().cloned().collect()
        } else {
            self.selected.iter().cloned().collect()
        }
    }
    fn enqueue(
        &mut self,
        entries: impl IntoIterator<Item = (String, u64)>,
        direction: TransferDirection,
    ) -> Vec<u64> {
        let mut ids = Vec::new();
        for (name, total_bytes) in entries {
            let id = self.next_transfer;
            self.next_transfer = self.next_transfer.wrapping_add(1);
            self.transfers.push(Transfer {
                id,
                name,
                direction,
                total_bytes,
                done_bytes: 0,
                state: TransferState::Running,
            });
            ids.push(id);
        }
        ids
    }
    fn finish_direction(&mut self, direction: TransferDirection, error: Option<String>) {
        for transfer in &mut self.transfers {
            if transfer.direction == direction && matches!(transfer.state, TransferState::Running) {
                if let Some(message) = &error {
                    transfer.state = TransferState::Failed(message.clone());
                } else {
                    transfer.done_bytes = transfer.total_bytes;
                    transfer.state = TransferState::Done;
                }
            }
        }
    }
    fn target_context(&mut self, entry: Entry) {
        // Preserve the set for batch actions, but use the clicked row as
        // the primary entry for Open, Copy Path and directory operations.
        if !self.selection.contains_key(&entry.path) {
            self.selection.clear();
            self.selection.insert(entry.path.clone(), entry.clone());
        }
        self.selected = Some(entry);
    }
}

fn current() -> String {
    Files::state().with(|s| s.page.current())
}
fn selected() -> Option<Entry> {
    Files::state().with(|s| s.page.selected.clone())
}
fn selected_entries() -> Vec<Entry> {
    Files::state().with(|s| s.page.selected_entries())
}
fn set(item: Entry) {
    Files::state().update(|s| {
        s.page.selection.clear();
        s.page.selection.insert(item.path.clone(), item.clone());
        s.page.selected = Some(item);
    });
}
fn toggle_select(item: Entry) {
    Files::state().update(|s| {
        if s.page.selection.remove(&item.path).is_some() {
            if s.page
                .selected
                .as_ref()
                .is_some_and(|e| e.path == item.path)
            {
                s.page.selected = s.page.selection.values().next_back().cloned();
            }
        } else {
            s.page.selection.insert(item.path.clone(), item.clone());
            s.page.selected = Some(item);
        }
    });
}
fn select_dir(item: Entry) {
    let path = item.path.clone();
    set(item);
    if Files::state().with_untracked(|s| s.page.expanded.contains_key(&path)) {
        Files::state().update(|s| s.page.collapse(&path));
    } else {
        load(path);
    }
}
fn load(dir: String) {
    if Files::unavailable() {
        return;
    }
    scoped::run(
        move |route| route.list(&dir).map(|entries| (dir, entries)),
        |(dir, entries)| {
            Files::state().update(|s| {
                s.page.refresh(dir, entries);
            });
        },
    );
}
pub(super) fn mount() {
    scoped::mount()
}

pub(super) fn queue_uploads(entries: Vec<(String, u64)>) {
    Files::state().update(|s| {
        s.page.enqueue(entries, TransferDirection::Upload);
    });
}

pub(super) fn finish_uploads(error: Option<String>) {
    Files::state().update(|s| s.page.finish_direction(TransferDirection::Upload, error));
}

pub(super) fn queue_downloads(entries: &[Entry]) {
    let items = entries
        .iter()
        .map(|entry| {
            (
                entry.name.clone(),
                if entry.is_dir { 0 } else { entry.size },
            )
        })
        .collect::<Vec<_>>();
    Files::state().update(move |s| {
        s.page.enqueue(items, TransferDirection::Download);
    });
}

pub(super) fn finish_downloads(error: Option<String>) {
    Files::state().update(|s| s.page.finish_direction(TransferDirection::Download, error));
}
pub(super) fn open_bundle(bundle: String) {
    let device = id();
    if device.is_empty() || preview_open() || Files::confirming() {
        return;
    }
    if Files::state().with_untracked(|s| s.device != device) {
        Files::state().with_untracked(|s| s.page.task.cancel());
        Files::close();
        Files::state().update(|s| s.device = device);
    }
    if !bundle.is_empty() && bundle == store::hilog::active_bundle() {
        scoped::sandbox();
    } else {
        // Only the active product can provide the scoped debug mount.
        scoped::navigate(format!("/data/app/el2/100/base/{bundle}"), None);
    }
}
pub(super) fn root(path: String) {
    let scope = Files::state().with_untracked(|s| s.page.scope.clone());
    scoped::navigate(path, scope)
}
fn go() {
    root(Files::state().with_untracked(|s| s.page.address.clone()))
}

fn decode_percent(input: &str) -> Option<String> {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            if i + 2 >= bytes.len() {
                return None;
            }
            let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).ok()?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

pub(super) fn decode_file_uri(uri: &str) -> Option<PathBuf> {
    let rest = uri.strip_prefix("file://")?;
    let path_part = rest.strip_prefix("localhost").unwrap_or(rest);
    if !path_part.starts_with('/') {
        return None;
    }
    let decoded = decode_percent(path_part)?;
    // The leading slash belongs to the path unless the URI wraps a drive
    // letter. Removing it from /tmp/... would make the drop relative to cwd.
    let path = if cfg!(windows)
        && matches!(decoded.as_bytes(), [b'/', drive, b':', b'/' | b'\\', ..] if drive.is_ascii_alphabetic())
    {
        &decoded[1..]
    } else {
        &decoded
    };
    Some(PathBuf::from(path))
}

fn validate_upload_targets(
    paths: Vec<PathBuf>,
    dir: &str,
) -> Result<Vec<(PathBuf, String, bool)>, String> {
    let mut targets = Vec::new();
    for path in paths {
        let Some(name) = path
            .file_name()
            .and_then(|v| v.to_str())
            .filter(|s| valid_name(s))
        else {
            return Err(nsh_core::t!("device_tools.invalid"));
        };
        let is_dir = path.is_dir();
        let dest = child(dir, name);
        targets.push((path, dest, is_dir));
    }
    Ok(targets)
}

fn upload_paths(paths: Vec<PathBuf>) {
    if paths.is_empty() || Files::unavailable() || preview_open() || Files::confirming() {
        return;
    }
    let dir = current();
    let targets = match validate_upload_targets(paths, &dir) {
        Ok(list) => list,
        Err(msg) => {
            Files::message(msg);
            return;
        }
    };
    if scoped::active() {
        scoped::upload(targets, dir);
        return;
    }
    let entries = targets
        .iter()
        .map(|(local, dest, is_dir)| {
            let size = if *is_dir {
                0
            } else {
                std::fs::metadata(local).map(|m| m.len()).unwrap_or(0)
            };
            (dest.clone(), size)
        })
        .collect::<Vec<_>>();
    queue_uploads(entries);
    Files::run(
        move |d, id| {
            let mut uploaded = 0usize;
            let mut error = None;
            for (local, dest, is_dir) in targets {
                let result = if is_dir {
                    d.push_device_directory(id, &local, &dest)
                } else {
                    d.push_device_file(id, &local, &dest)
                };
                if let Err(err) = result {
                    error = Some(err.to_string());
                    break;
                }
                uploaded += 1;
            }
            Ok((uploaded, error))
        },
        move |(count, error)| {
            finish_uploads(error.clone());
            if let Some(error) = error {
                Files::message(error.clone());
            } else {
                Files::message(format!(
                    "{} · {count}",
                    nsh_core::t!("device_tools.uploaded")
                ));
            }
            load(dir);
        },
    );
}

fn upload() {
    let epoch = Files::state().with_untracked(|s| s.epoch);
    let target = id();
    crate::plugins::app_owner().run(|| {
        spawn(async move {
            let dialog = OpenDialog::files()
                .multiple(true)
                .title(nsh_core::t!("device_tools.upload"));
            match pick_paths(dialog).await {
                Ok(Some(paths))
                    if id() == target && Files::state().with_untracked(|s| s.epoch) == epoch =>
                {
                    upload_paths(paths);
                }
                Err(e) if id() == target && Files::state().with_untracked(|s| s.epoch) == epoch => {
                    Files::message(e)
                }
                _ => {}
            }
        });
    });
}
fn download() {
    let entries = selected_entries();
    if entries.is_empty() {
        return;
    }
    if entries.len() == 1 && !entries[0].is_dir {
        Files::save_as(entries[0].name.clone(), move |path| {
            scoped::prepare_download(entries, path)
        });
        return;
    }
    let epoch = Files::state().with_untracked(|s| s.epoch);
    let target = id();
    crate::plugins::app_owner().run(|| {
        spawn(async move {
            let dialog = OpenDialog::folders().title(nsh_core::t!("device_tools.save"));
            match pick_paths(dialog).await {
                Ok(Some(paths))
                    if id() == target && Files::state().with_untracked(|s| s.epoch) == epoch =>
                {
                    let Some(dest_root) = paths.into_iter().next() else {
                        return;
                    };
                    scoped::prepare_download(entries, dest_root);
                }
                Err(e) if id() == target && Files::state().with_untracked(|s| s.epoch) == epoch => {
                    Files::message(e)
                }
                _ => {}
            }
        });
    });
}

pub(super) fn mkdir(dir: String, name: String) {
    if !valid_name(&name) {
        Files::message(nsh_core::t!("device_tools.invalid"));
        return;
    }
    let path = child(&dir, &name);
    scoped::run(move |route| route.mkdir(&path), move |_| load(dir));
}
#[derive(Default)]
struct Deleted {
    removed: BTreeSet<String>,
    listings: BTreeMap<String, Vec<Entry>>,
    errors: Vec<String>,
}
impl Deleted {
    fn apply(self, tree: &mut Browser) -> Vec<String> {
        // Even a failed re-list must not leave an already deleted file on
        // screen. Preserve open sibling directories and failed selections.
        for path in self.removed {
            tree.collapse(&path);
            if let Some(rows) = tree.expanded.get_mut(&parent(&path)) {
                rows.retain(|e| e.path != path);
            }
            tree.selection.remove(&path);
            if tree.selected.as_ref().is_some_and(|e| e.path == path) {
                tree.selected = None;
            }
        }
        if tree.selected.is_none() {
            tree.selected = tree.selection.values().next_back().cloned();
        }
        for (dir, entries) in self.listings {
            tree.refresh(dir, entries);
        }
        self.errors
    }
}
fn delete_batch(
    route: scoped::Route<'_>,
    mut paths: Vec<String>,
    recursive: &BTreeSet<String>,
) -> Deleted {
    let mut report = Deleted::default();
    let mut parents = BTreeSet::new();
    // An explicitly confirmed parent already owns its selected descendants.
    paths.retain(|path| !recursive.iter().any(|p| path.starts_with(&child(p, ""))));
    paths.sort_by_key(|p| std::cmp::Reverse(p.matches('/').count()));
    for path in paths {
        parents.insert(parent(&path));
        if let Err(e) = route.delete(&path, recursive.contains(&path)) {
            report.errors.push(e.to_string());
            break;
        }
        report.removed.insert(path);
    }
    for dir in parents.difference(&report.removed) {
        match route.list(dir) {
            Ok(rows) => {
                report.listings.insert(dir.clone(), rows);
            }
            Err(e) => report.errors.push(e.to_string()),
        }
    }
    report
}
pub(super) fn delete_many(paths: Vec<String>) {
    delete_selected(paths, BTreeSet::new());
}

fn delete_selected(paths: Vec<String>, recursive: BTreeSet<String>) {
    if paths.is_empty() {
        return;
    }
    scoped::run(
        move |route| Ok(delete_batch(route, paths, &recursive)),
        |report| {
            Files::state().update(|s| {
                s.message = report.apply(&mut s.page).join(" · ");
            });
        },
    );
}
fn remove() {
    let items = selected_entries();
    if scoped::active() && items.iter().any(|item| item.is_dir) {
        dialogs::ask(dialogs::Prompt::Recursive(items), String::new());
    } else if !items.is_empty() {
        Files::ask(Confirm::Delete(items.into_iter().map(|e| e.path).collect()));
    }
}
fn open() {
    if let Some(e) = selected() {
        if e.is_dir {
            select_dir(e);
            return;
        }
        match classify_device_file(&e.path) {
            FileKind::Database => open_database(e),
            FileKind::Preferences => open_preferences(e),
            FileKind::Package => open_package(e),
            FileKind::FaultLog => open_faultlog(e),
            FileKind::Code | FileKind::Other => open_inline(e),
        }
    }
}
fn open_inline(e: Entry) {
    let remote = e.path.clone();
    scoped::run(
        move |route| route.preview(&e.path).map(|data| (e.name, data, remote)),
        |(name, data, remote)| {
            if scoped::active()
                && let Preview::Text(text) = data
            {
                Files::state().update(|s| {
                    s.page.editor = Some(dialogs::Editor::new(remote, text));
                });
                return;
            }
            let draft = match &data {
                Preview::Text(text) => text.clone(),
                Preview::Png(_) => String::new(),
            };
            Files::state().update(|s| {
                s.page.preview = Some((name, data));
                s.page.preview_path = Some(remote);
                s.page.preview_query.clear();
                s.page.preview_editing = false;
                s.page.preview_draft = draft;
            });
        },
    );
}
fn inspect_file(e: Entry, preferences: bool) {
    let (bundle, path) = if scoped::active() {
        (
            Some(scoped::label()),
            e.path.trim_start_matches('/').to_owned(),
        )
    } else {
        (bundle_from_sandbox_path(&e.path), e.path)
    };
    crate::panels::sandbox::open_for_path(bundle, path, preferences);
}
fn open_database(e: Entry) {
    inspect_file(e, false);
}
fn open_preferences(e: Entry) {
    inspect_file(e, true);
}
fn open_copy(e: Entry, finish: impl FnOnce(PathBuf) + 'static) {
    scoped::run(
        move |route| {
            if !valid_name(&e.name) {
                return Err(open_deveco_core::CoreError::InvalidInput(nsh_core::t!(
                    "device_tools.invalid"
                )));
            }
            let temp = tempfile::tempdir()
                .map_err(|e| open_deveco_core::CoreError::Internal(e.to_string()))?;
            let local = temp.path().join(&e.name);
            route.pull(&e, &local)?;
            // The editor may outlive the device browser.
            let _ = temp.keep();
            Ok(local)
        },
        finish,
    );
}
fn open_package(e: Entry) {
    open_copy(e, store::analysis::open_package);
}
fn open_faultlog(e: Entry) {
    open_copy(e, crate::panels::faultlog::open_file);
}
fn open_editor(e: Entry) {
    open_copy(e, |path| store::open_tab_by_path(&path));
}
fn upload_edited_preview() {
    let (name, remote, draft) = Files::state().with_untracked(|s| {
        (
            s.page
                .preview
                .as_ref()
                .map(|(n, _)| n.clone())
                .unwrap_or_default(),
            s.page.preview_path.clone(),
            s.page.preview_draft.clone(),
        )
    });
    let Some(remote) = remote else {
        return;
    };
    let local = temp_copy_path(&name);
    let updated = draft.clone();
    queue_uploads(vec![(remote.clone(), updated.len() as u64)]);
    Files::run(
        move |d, id| {
            if let Err(error) = std::fs::write(&local, draft.as_bytes()) {
                return Ok(Some(error.to_string()));
            }
            match d.push_device_file(id, &local, &remote) {
                Ok(()) => Ok(None),
                Err(error) => Ok(Some(error.to_string())),
            }
        },
        move |error| {
            finish_uploads(error.clone());
            if let Some(error) = error {
                Files::message(error);
                return;
            }
            Files::state().update(|s| {
                s.page.preview = Some((name, Preview::Text(updated)));
                s.page.preview_editing = false;
            });
            Files::message(nsh_core::t!("device_tools.uploaded"));
        },
    );
}
fn copy() {
    if let Some(entry) = selected() {
        store::copy_text_to_clipboard(&entry.name, entry.path);
    }
}
fn new_dir() {
    Files::ask(Confirm::NewFolder(current()));
}
fn sync_dir() {
    load(current());
}
const FAVORITE_PATHS: [(&str, &str); 2] = [
    ("/data/log/faultlog", "faultlog"),
    ("/data/local/tmp", "tmp"),
];

fn breadcrumb_segments(path: &str) -> Vec<(String, String)> {
    let mut prefix = String::new();
    path.split('/')
        .filter(|segment| !segment.is_empty())
        .map(|segment| {
            prefix.push('/');
            prefix.push_str(segment);
            (segment.to_owned(), prefix.clone())
        })
        .collect()
}

fn crumb(label: impl IntoReactive<SharedString>, path: String, id: String) -> impl IntoElement {
    button()
        .test_id(&id)
        .h(px(22.))
        .px_1p5()
        .rounded(px(3.))
        .hover(|s| s.bg(|| theme().accent))
        .focus_visible(|s| s.outline(px(1.)).outline_color(|| theme().ring))
        .on_press(move || root(path.clone()))
        .child(
            text(label)
                .text_size(px(11.5))
                .text_color(|| theme().foreground),
        )
}

fn breadcrumbs() -> impl IntoElement {
    let current = computed(|| Files::state().with(|s| s.page.current()));
    let mut row_view = view()
        .w_full()
        .flex_row()
        .items_center()
        .gap_1()
        .px_1()
        .test_id("files.breadcrumbs")
        .child(crumb(
            SharedString::from("/"),
            "/".into(),
            "files.crumb-root".into(),
        ));
    row_view = row_view.child(dynamic(move || {
        breadcrumb_segments(&current.get())
            .into_iter()
            .map(|(label, path)| {
                view()
                    .flex_row()
                    .items_center()
                    .gap_1()
                    .child(lucide_icon(Lucide::ChevronRight, 10., || {
                        color(theme().muted_foreground)
                    }))
                    .child(crumb(
                        SharedString::from(label),
                        path.clone(),
                        format!("files.crumb-{path}"),
                    ))
                    .into_element()
            })
            .collect::<Vec<_>>()
    }));
    row_view = row_view.child(view().flex_1()).child(
        text(tr("device_tools.favorites"))
            .text_size(px(11.))
            .text_color(|| theme().muted_foreground),
    );
    for (path, slug) in FAVORITE_PATHS {
        let id = format!("files.favorite-{slug}");
        row_view = row_view.child(
            button()
                .test_id(&id)
                .h(px(22.))
                .px_1p5()
                .rounded(px(3.))
                .flex_row()
                .items_center()
                .gap_1()
                .hover(|s| s.bg(|| theme().accent))
                .focus_visible(|s| s.outline(px(1.)).outline_color(|| theme().ring))
                .tooltip(hint_tooltip(SharedString::from(path)))
                .disabled(Files::unavailable)
                .on_press(move || root(path.to_owned()))
                .child(
                    text(path)
                        .text_size(px(11.))
                        .max_w(px(128.))
                        .truncate()
                        .text_color(crate::theme::link),
                ),
        );
    }
    row_view
}

fn transfer_state_key(state: &TransferState) -> &'static str {
    match state {
        TransferState::Running => "device_tools.transfer_running",
        TransferState::Done => "device_tools.transfer_done",
        TransferState::Failed(_) => "device_tools.transfer_failed",
    }
}

fn transfers_panel() -> impl IntoElement {
    let clear = || {
        Files::state().update(|s| {
            s.page
                .transfers
                .retain(|transfer| !matches!(transfer.state, TransferState::Done));
        });
    };
    view()
        .w_full()
        .flex_shrink_0()
        .flex_col()
        .border_t_1()
        .border_color(|| theme().border)
        .bg(|| theme().sidebar)
        .test_id("files.transfers")
        .child(
            row()
                .w_full()
                .px_2()
                .py_1()
                .justify_between()
                .child(
                    text(tr("device_tools.transfers"))
                        .text_size(px(12.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(|| theme().foreground),
                )
                .child(
                    secondary_button(tr("device_tools.transfers_clear"), clear)
                        .test_id("files.transfers-clear"),
                ),
        )
        .child(scroll().max_h(px(104.)).w_full().child(dynamic(move || {
            Files::state()
                .with(|s| s.page.transfers.clone())
                .into_iter()
                .map(|transfer| {
                    let fraction = match transfer.state {
                        TransferState::Done => 1.,
                        TransferState::Running => 0.45,
                        TransferState::Failed(_) => 0.,
                    };
                    let failed = matches!(transfer.state, TransferState::Failed(_));
                    let done = matches!(transfer.state, TransferState::Done);
                    let tint = move || {
                        if failed {
                            theme().destructive
                        } else if done {
                            crate::theme::success()
                        } else {
                            theme().ring
                        }
                    };
                    let direction_icon = match transfer.direction {
                        TransferDirection::Upload => Lucide::Upload,
                        TransferDirection::Download => Lucide::Download,
                    };
                    let title = match &transfer.state {
                        TransferState::Failed(message) => {
                            format!("{} · {message}", tr(transfer_state_key(&transfer.state))())
                        }
                        state => tr(transfer_state_key(state))().to_string(),
                    };
                    let size = if transfer.total_bytes > 0 {
                        file_size(transfer.total_bytes)
                    } else {
                        String::new()
                    };
                    row()
                        .w_full()
                        .px_2()
                        .py_0p5()
                        .gap_2()
                        .items_center()
                        .test_id(&format!("files.transfer-{}", transfer.id))
                        .child(lucide_icon(direction_icon, 12., || {
                            color(theme().muted_foreground)
                        }))
                        .child(
                            text(transfer.name.clone())
                                .flex_1()
                                .min_w(px(0.))
                                .truncate()
                                .text_size(px(11.5))
                                .text_color(|| theme().foreground),
                        )
                        .child(
                            text(size)
                                .w(px(54.))
                                .truncate()
                                .text_size(px(10.5))
                                .text_color(|| theme().muted_foreground),
                        )
                        .child(
                            view()
                                .w(px(88.))
                                .h(px(6.))
                                .flex_shrink_0()
                                .rounded(px(3.))
                                .bg(|| theme().muted)
                                .child(
                                    view()
                                        .h_full()
                                        .w(relative(fraction))
                                        .rounded(px(3.))
                                        .bg(tint)
                                        .test_id(&format!(
                                            "files.transfer-progress-{}",
                                            transfer.id
                                        )),
                                ),
                        )
                        .child(
                            text(title)
                                .w(px(82.))
                                .truncate()
                                .text_size(px(10.5))
                                .text_color(tint),
                        )
                        .into_element()
                })
                .collect::<Vec<_>>()
        })))
}

pub(super) fn toolbar() -> impl IntoElement {
    let mut tools = row().gap_0p5().flex_shrink_0();
    for (icon, key, action) in [
        (Lucide::RefreshCw, "device_tools.sync", sync_dir as fn()),
        (Lucide::FolderPlus, "device_tools.mkdir", new_dir),
        (Lucide::Upload, "device_tools.upload", upload),
        (Lucide::Download, "device_tools.save", download),
        (Lucide::Trash, "device_tools.delete", remove),
    ] {
        tools = tools.child(
            icon_button(icon, tr(key), || false, action)
                .test_id(key)
                .tooltip(hint_tooltip(tr(key)))
                .disabled(move || {
                    Files::unavailable()
                        || current().is_empty()
                        || match key {
                            "device_tools.save" | "device_tools.delete" => {
                                selected_entries().is_empty()
                            }
                            _ => false,
                        }
                }),
        );
    }
    bar()
        .px_2()
        .gap_1()
        .child(
            icon_button(
                Lucide::LayoutGrid,
                tr("device_tools.normal"),
                || !scoped::active(),
                || scoped::navigate("/".into(), None),
            )
            .tooltip(hint_tooltip(tr("device_tools.normal")))
            .test_id("files.normal")
            .disabled(Files::unavailable),
        )
        .child(
            icon_button(
                Lucide::ListTree,
                tr("device_tools.sandbox"),
                scoped::active,
                scoped::sandbox,
            )
            .tooltip(hint_tooltip(tr("device_tools.sandbox")))
            .test_id("files.sandbox")
            .disabled(|| Files::unavailable() || store::hilog::active_bundle().is_empty()),
        )
        .child(target_picker(236.).flex_1())
        .child(
            row()
                .gap_1()
                .w_full()
                .child(
                    icon_button(
                        Lucide::ArrowUp,
                        tr("device_tools.up"),
                        || false,
                        || {
                            root(parent(
                                &Files::state().with_untracked(|s| s.page.root.clone()),
                            ))
                        },
                    )
                    .test_id("files.up")
                    .disabled(scoped::up_disabled),
                )
                .child(
                    text_field()
                        .flex_1()
                        .min_w(px(0.))
                        .test_id("files.address")
                        .value(|| Files::state().with(|s| s.page.address.clone()))
                        .on_change(|s: &str| {
                            Files::state().update(|m| m.page.address = s.to_owned())
                        })
                        .on_submit(|_: &str| go()),
                ),
        )
        .child(breadcrumbs())
        .child(
            row()
                .w_full()
                .gap_1()
                .child(
                    text_field()
                        .flex_1()
                        .min_w(px(0.))
                        .test_id("files.filter")
                        .placeholder(tr_string("device_tools.filter_files"))
                        .value(|| Files::state().with(|s| s.page.filter.clone()))
                        .on_change(|s: &str| {
                            Files::state().update(|m| m.page.filter = s.to_owned())
                        }),
                )
                .child(tools),
        )
        .child(when(scoped::active, dialogs::toolbar))
}
fn file_size(bytes: u64) -> String {
    let mut value = bytes as f64;
    for unit in ["B", "KB", "MB", "GB", "TB", "PB", "EB"] {
        if value < 1024. {
            return if bytes < 1024 || value >= 100. || value.fract() == 0. {
                format!("{value:.0}{unit}")
            } else {
                format!("{value:.1}{unit}")
            };
        }
        value /= 1024.;
    }
    unreachable!("a u64 file size fits in exabytes")
}

fn details(
    name: impl IntoElement,
    permissions: impl IntoReactive<SharedString>,
    date: impl IntoReactive<SharedString>,
    size: impl IntoReactive<SharedString>,
) -> View {
    row()
        .w_full()
        .gap_1()
        .px_2()
        .child(
            view()
                .flex_row()
                .items_center()
                .flex_1()
                .min_w(px(0.))
                .child(name),
        )
        .child(text(permissions).text_size(px(11.)).w(px(78.)).truncate())
        .child(text(date).text_size(px(11.)).w(px(105.)).truncate())
        .child(text(size).text_size(px(11.)).w(px(49.)).truncate())
}
fn file_row(item: Entry, depth: usize, rows: Rows, rank: ReadSignal<usize>) -> impl IntoElement {
    let dir = item.is_dir;
    let path = item.path.clone();
    let path = stored(path);
    let selected = move || {
        path.with(|path| {
            Files::state().with(|s| {
                s.page.selection.contains_key(path)
                    || s.page.selected.as_ref().is_some_and(|e| e.path == *path)
            })
        })
    };
    let anchor = element_ref();
    let expanded = move || {
        dir.then(|| path.with(|p| Files::state().with(|s| s.page.expanded.contains_key(p))))
    };
    let toggle = item.clone();
    rows.bind(
        move || rank.get(),
        depth,
        anchor,
        expanded,
        move || {
            if !Files::unavailable() {
                select_dir(toggle.clone());
            }
        },
    );
    let entry = item.clone();
    let focused = signal(false);
    let activate = item.clone();
    effect(move || {
        if focused.get() && !Files::unavailable() {
            let item = activate.clone();
            nsh_core::element::on_key_with(
                "enter",
                nsh_core::element::KeyOptions {
                    for_focus: true,
                    ..Default::default()
                },
                move |_| {
                    set(item.clone());
                    open();
                },
            );
        }
    });
    let addr = item.path.clone();
    let dir_label = move || {
        if Files::state().with(|s| s.page.expanded.contains_key(&addr)) {
            Lucide::ChevronDown
        } else {
            Lucide::ChevronRight
        }
    };
    let label = row()
        .pl(px(depth.min(20) as f32 * 16.))
        .flex_1()
        .child(view().w(px(14.)).child(when(
            move || dir,
            move || lucide_icon(dir_label.clone(), 13., || color(theme().muted_foreground)),
        )))
        .child(lucide_icon(
            if dir {
                Lucide::Folder
            } else {
                Lucide::FileText
            },
            15.,
            || color(theme().muted_foreground),
        ))
        .child(
            text(item.name.clone())
                .flex_1()
                .truncate()
                .text_size(px(13.))
                .tooltip(hint_tooltip(SharedString::from(item.path.clone()))),
        );
    let button = view()
        .role(AccessibilityRole::TreeItem)
        .focusable(true)
        .element_ref(&anchor)
        .focus_visible(|s| s.outline(px(1.)).outline_color(|| theme().ring))
        .accessibility_state(move || AccessibilityState {
            selected: selected(),
            expanded: expanded(),
            ..Default::default()
        })
        .test_id(&format!("files.item-{}", item.path))
        .label(SharedString::from(item.name.clone()))
        // Retain the keyboard anchor while the asynchronous listing loads.
        .style_when(Files::unavailable, |s| s.opacity(0.55))
        .on_focus(move || focused.set(true))
        .on_blur(move || focused.set(false))
        .on_press(move |event: &PressEvent| {
            if Files::unavailable() {
                return;
            }
            anchor.focus();
            if event.modifiers.ctrl || event.modifiers.cmd {
                toggle_select(entry.clone());
                return;
            }
            if dir {
                select_dir(entry.clone());
            } else {
                set(entry.clone());
                if event.clicks >= 2 || event.clicks == 0 {
                    open();
                }
            }
        })
        .w_full()
        .h(px(28.))
        .justify_center()
        .hover(|s| s.bg(|| theme().sidebar_accent))
        .style_when(selected, |s| s.bg(|| theme().accent))
        .child(details(
            label,
            item.permissions.clone(),
            item.modified.clone(),
            file_size(if dir { 0 } else { item.size }),
        ));
    let mut actions = vec![
        ("device_tools.open", open as fn()),
        ("device_tools.save", download),
        ("device_tools.upload", upload),
        ("device_tools.mkdir", new_dir),
    ];
    if Files::state().with_untracked(|s| s.page.scope.is_some())
        && (dir || item.permissions.starts_with('-'))
    {
        actions.push(("file_tools.rename", dialogs::rename));
        actions.push(("file_tools.chmod", dialogs::chmod));
    }
    actions.extend([
        ("device_tools.copy", copy as fn()),
        ("device_tools.sync", sync_dir),
        ("device_tools.delete", remove),
    ]);
    let mut menu_items = Vec::new();
    for (key, action) in actions {
        let entry = item.clone();
        menu_items.push(
            context_menu_action(None, tr(key), None, Files::unavailable, move || {
                Files::state().update(|s| s.page.target_context(entry.clone()));
                action();
            })
            .into_element(),
        );
    }
    if !dir {
        let open_with_items = [
            ("device_tools.open", open_inline as fn(Entry)),
            ("device_tools.open_db", open_database),
            ("device_tools.open_prefs", open_preferences),
            ("device_tools.open_analyzer", open_package),
            ("device_tools.open_faultlog", open_faultlog),
            ("device_tools.open_editor", open_editor),
        ]
        .into_iter()
        .map(|(key, action)| {
            let entry = item.clone();
            context_menu_action(None, tr(key), None, Files::unavailable, move || {
                Files::state().update(|s| s.page.target_context(entry.clone()));
                action(entry.clone());
            })
            .into_element()
        })
        .collect::<Vec<_>>();
        menu_items.insert(
            1,
            context_submenu(None, tr("device_tools.open_with"), open_with_items).into_element(),
        );
    }
    with_context_menu(
        // ContextMenu attaches its own element ref to its trigger. Keep
        // the keyboard anchor on the inner row.
        view().w_full().child(button),
        menu_items,
    )
}
fn preview_line_color(line: &str) -> AdaptiveColor {
    let trimmed = line.trim_start();
    if trimmed.starts_with("//") || trimmed.starts_with('#') || trimmed.starts_with("<!--") {
        theme().muted_foreground
    } else if line.contains("ERROR") || line.contains("FATAL") || line.contains("SIGSEGV") {
        theme().destructive
    } else if line.contains("WARN") {
        crate::theme::warning()
    } else if trimmed.starts_with('"') && trimmed.contains("\":") {
        crate::theme::link()
    } else {
        theme().foreground
    }
}
fn close_preview() {
    Files::state().update(|s| {
        s.page.preview = None;
        s.page.preview_path = None;
        s.page.preview_query.clear();
        s.page.preview_editing = false;
        s.page.preview_draft.clear();
    });
}
pub(super) fn preview_open() -> bool {
    Files::state()
        .with(|s| s.page.preview.is_some() || s.page.prompt.is_some() || s.page.editor.is_some())
}
fn preview() -> impl IntoElement {
    crate::modals::dismiss_on_escape(close_preview);
    let (name, contents) = Files::state()
        .with_untracked(|s| s.page.preview.clone())
        .expect("opened preview");
    let is_text = matches!(contents, Preview::Text(_));
    let copy_name = name.clone();
    let content = match contents {
        Preview::Png(bytes) => image(ImageSrc::from(screen::uri(&bytes)))
            .w_full()
            .flex_1()
            .min_h(px(0.))
            .object_fit(ResizeMode::Contain)
            .into_element(),
        Preview::Text(contents) => {
            let full_text = std::rc::Rc::new(contents);
            let lines_source = full_text.clone();
            let filtered = computed(move || {
                let needle = Files::state().with(|s| s.page.preview_query.trim().to_lowercase());
                let all: Vec<(usize, String)> = lines_source
                    .lines()
                    .enumerate()
                    .map(|(i, l)| (i + 1, l.to_string()))
                    .collect();
                let total = all.len();
                let shown: Vec<(usize, String)> = if needle.is_empty() {
                    all
                } else {
                    all.into_iter()
                        .filter(|(_, l)| l.to_lowercase().contains(&needle))
                        .collect()
                };
                (total, shown)
            });
            let copy_text = full_text.clone();
            view()
                .w_full()
                .flex_1()
                .min_h(px(0.))
                .flex_col()
                .gap_2()
                .child(
                    row()
                        .w_full()
                        .child(
                            text_field()
                                .flex_1()
                                .test_id("files.preview-search")
                                .placeholder(tr_string("device_tools.preview_search"))
                                .value(|| Files::state().with(|s| s.page.preview_query.clone()))
                                .on_change(|v: &str| {
                                    Files::state().update(|s| s.page.preview_query = v.to_owned())
                                }),
                        )
                        .child(
                            text(move || {
                                let (total, shown) = filtered.get();
                                format!("{}/{total}", shown.len())
                            })
                            .text_size(px(12.))
                            .text_color(|| theme().muted_foreground),
                        )
                        .child(
                            secondary_button(tr("device_tools.preview_copy"), move || {
                                store::copy_text_to_clipboard(&copy_name, copy_text.to_string());
                            })
                            .test_id("files.preview-copy"),
                        )
                        .child(
                            secondary_button(
                                || {
                                    tr(if Files::state().with(|s| s.page.preview_editing) {
                                        "device_tools.preview_read_only"
                                    } else {
                                        "device_tools.preview_edit"
                                    })()
                                },
                                || {
                                    Files::state().update(|s| {
                                        s.page.preview_editing = !s.page.preview_editing
                                    })
                                },
                            )
                            .test_id("files.preview-edit"),
                        )
                        .child(when(
                            || Files::state().with(|s| s.page.preview_editing),
                            || {
                                primary_button(
                                    tr("device_tools.preview_upload"),
                                    upload_edited_preview,
                                )
                                .test_id("files.preview-upload")
                                .disabled(Files::unavailable)
                            },
                        )),
                )
                .child(when(
                    || Files::state().with(|s| s.page.preview_editing),
                    || {
                        text_field()
                            .test_id("files.preview-editor")
                            .w_full()
                            .flex_1()
                            .min_h(px(0.))
                            .value(|| Files::state().with(|s| s.page.preview_draft.clone()))
                            .on_change(|v: &str| {
                                Files::state().update(|s| s.page.preview_draft = v.to_owned())
                            })
                    },
                ))
                .child(when(
                    || Files::state().with(|s| !s.page.preview_editing),
                    move || {
                        scroll().w_full().flex_1().min_h(px(0.)).child(
                            view().w_full().flex_col().gap_0p5().child(dynamic(move || {
                                filtered
                                    .get()
                                    .1
                                    .into_iter()
                                    .map(|(num, line)| {
                                        let tint = preview_line_color(&line);
                                        row()
                                            .w_full()
                                            .gap_2()
                                            .child(
                                                text(format!("{num:>4}"))
                                                    .w(px(38.))
                                                    .text_size(px(12.))
                                                    .text_color(|| theme().muted_foreground),
                                            )
                                            .child(
                                                text(SharedString::from(line))
                                                    .flex_1()
                                                    .text_size(px(12.5))
                                                    .text_color(move || tint),
                                            )
                                            .into_element()
                                    })
                                    .collect::<Vec<_>>()
                            })),
                        )
                    },
                ))
                .into_element()
        }
    };
    modal_backdrop(
        name.clone(),
        modal_shell(if is_text { 760. } else { 720. })
            .test_id("files.preview-modal")
            .h(px(480.))
            .child(
                row()
                    .w_full()
                    .child(
                        text(name)
                            .flex_1()
                            .truncate()
                            .font_weight(FontWeight::MEDIUM),
                    )
                    .child(icon_button(
                        Lucide::X,
                        tr("modals.cancel"),
                        || false,
                        close_preview,
                    )),
            )
            .child(content),
    )
}
pub(super) fn body() -> impl IntoElement {
    let rows = computed(|| Files::state().with(|s| s.page.rows()));
    let navigation = Rows::new();
    // Scroll the header and rows as one table. Keep enough room for the
    // expansion control and file name at the minimum dock width.
    let table = view()
        .w_full()
        .min_w(px(362.))
        .h_full()
        .flex_shrink_0()
        .flex_col()
        .child(
            view().w_full().test_id("files.header").child(
                details(
                    text(tr("device_tools.name")).text_size(px(12.)),
                    tr("device_tools.permissions"),
                    tr("device_tools.modified"),
                    tr("device_tools.size"),
                )
                .h(px(30.))
                .border_b_1()
                .border_color(|| theme().border),
            ),
        )
        .child(
            scroll().w_full().flex_1().min_h(px(0.)).child(
                view()
                    .w_full()
                    .flex_col()
                    .child(when(
                        move || !Files::busy() && rows.with(Vec::is_empty),
                        || {
                            text(|| {
                                if id().is_empty() {
                                    tr("status.no_hdc_device")()
                                } else if Files::state().with(|s| !s.page.filter.trim().is_empty())
                                {
                                    tr("device_tools.no_matches")()
                                } else {
                                    tr("device_tools.empty_directory")()
                                }
                            })
                            .p_3()
                            .text_size(px(13.))
                        },
                    ))
                    .child(each(
                        move || rows.get(),
                        |(e, _)| e.path.clone(),
                        move |entry, rank| {
                            dynamic(move || {
                                let (item, depth) = entry.get();
                                file_row(item, depth, navigation, rank).into_element()
                            })
                        },
                    )),
            ),
        );
    view()
        .w_full()
        .flex_1()
        .min_h(px(0.))
        .flex_col()
        .relative()
        .style_when(
            || Files::state().with(|s| s.page.drag_over),
            |s| {
                s.border_2()
                    .border_dashed()
                    .border_color(|| theme().primary)
            },
        )
        .on_file_drag_enter(|_: &FileDragEvent| {
            if !Files::unavailable() {
                Files::state().update(|s| s.page.drag_over = true);
            }
        })
        .on_file_drag_leave(|| {
            Files::state().update(|s| s.page.drag_over = false);
        })
        .on_file_drop(|e: &FileDropEvent| {
            Files::state().update(|s| s.page.drag_over = false);
            let paths: Vec<PathBuf> = e.uris.iter().filter_map(|u| decode_file_uri(u)).collect();
            if !paths.is_empty() {
                upload_paths(paths);
            }
        })
        .child(
            scroll()
                .horizontal()
                .w_full()
                .flex_1()
                .min_h(px(0.))
                .child(table),
        )
        .child(when(
            || Files::state().with(|s| s.page.drag_over),
            || {
                view()
                    .absolute()
                    .inset_0()
                    .bg(|| theme().primary.opacity(0.08))
                    .items_center()
                    .justify_center()
                    .pointer_events(nsh_core::PointerEvents::None)
                    .child(
                        text(tr("device_tools.drop_upload"))
                            .text_size(px(13.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(crate::theme::link),
                    )
            },
        ))
        .child(when(
            || Files::state().with(|s| !s.page.transfers.is_empty()),
            transfers_panel,
        ))
        .child(when(
            || Files::state().with(|s| s.page.preview.is_some()),
            preview,
        ))
        .child(dialogs::content())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(path: &str) -> Entry {
        Entry {
            name: path.rsplit('/').next().unwrap().into(),
            path: path.into(),
            is_dir: false,
            size: 1,
            modified: String::new(),
            permissions: String::new(),
        }
    }

    #[test]
    fn refresh_keeps_surviving_selections_and_discards_removed_descendants() {
        let mut tree = Browser::default();
        let first = file("/a");
        let mut second = file("/b");
        let mut folder = file("/sub");
        folder.is_dir = true;
        let nested = file("/sub/c");
        tree.refresh(
            "/".into(),
            vec![first.clone(), second.clone(), folder.clone()],
        );
        tree.refresh(folder.path.clone(), vec![nested.clone()]);
        for entry in [first.clone(), second.clone(), nested] {
            tree.selection.insert(entry.path.clone(), entry);
        }
        tree.selected = Some(second.clone());
        second.size = 20;
        tree.refresh(
            "/".into(),
            vec![folder.clone(), second.clone(), first.clone()],
        );
        assert_eq!(tree.selected, Some(second));
        assert_eq!(tree.selected_entries().len(), 3);
        assert_eq!(tree.selection["/b"].size, 20);
        tree.refresh("/".into(), vec![first.clone()]);
        assert_eq!(tree.selected_entries(), std::slice::from_ref(&first));
        assert_eq!(tree.selected, Some(first));
        assert!(!tree.expanded.contains_key(&folder.path));
    }

    #[test]
    fn context_target_tracks_the_clicked_row_without_dropping_batch_selection() {
        let mut b = Browser::default();
        let first = file("/data/one.txt");
        let second = file("/other/two.txt");
        b.target_context(first.clone());
        b.selection.insert(second.path.clone(), second.clone());
        b.target_context(second.clone());
        assert_eq!(b.current(), "/other");
        assert_eq!(b.selected, Some(second));
        assert_eq!(b.selected_entries().len(), 2);
        let third = file("/data/three.txt");
        b.target_context(third.clone());
        assert_eq!(b.selected_entries(), vec![third]);
    }

    #[derive(Default)]
    struct Changes(std::sync::Mutex<Vec<String>>);
    impl DeviceService for Changes {
        fn name(&self) -> &'static str {
            "device-tree"
        }
        fn list_devices(&self) -> CoreResult<Vec<open_deveco_core::DeviceInfo>> {
            unreachable!()
        }
        fn install_package(&self, _: &str, _: &std::path::Path) -> CoreResult<()> {
            unreachable!()
        }
        fn delete_device_file(&self, _: &str, path: &str) -> CoreResult<()> {
            if path == "/data/fail" {
                return Err(open_deveco_core::CoreError::InvalidInput("denied".into()));
            }
            Ok(())
        }
        fn list_device_files(&self, _: &str, path: &str) -> CoreResult<Vec<Entry>> {
            self.0.lock().unwrap().push(path.to_string());
            if path == "/other" {
                return Err(open_deveco_core::CoreError::InvalidInput(
                    "cannot refresh".into(),
                ));
            }
            Ok(vec![file("/data/fail")])
        }
    }
    #[test]
    fn mixed_delete_refreshes_every_parent_even_after_a_partial_failure() {
        let service = Changes::default();
        let mut tree = Browser::default();
        tree.expanded.insert(
            "/data".into(),
            vec![file("/data/one"), file("/data/two"), file("/data/fail")],
        );
        tree.expanded
            .insert("/other".into(), vec![file("/other/three")]);
        tree.target_context(file("/other/three"));
        let report = delete_batch(
            scoped::Route::Normal(&service, "fixture"),
            ["/data/one", "/data/two", "/other/three", "/data/fail"]
                .map(String::from)
                .to_vec(),
            &BTreeSet::new(),
        );
        let errors = report.apply(&mut tree);
        assert_eq!(service.0.lock().unwrap().as_slice(), ["/data", "/other"]);
        assert_eq!(tree.expanded["/data"], [file("/data/fail")]);
        assert!(tree.expanded["/other"].is_empty());
        assert!(tree.selected_entries().is_empty());
        assert_eq!(errors.len(), 2);
    }

    #[test]
    fn decodes_file_uris_and_validates_multiple_upload_targets() {
        assert_eq!(
            decode_file_uri("file:///tmp/my%20file.txt"),
            Some(PathBuf::from("/tmp/my file.txt"))
        );
        assert_eq!(
            decode_file_uri("file://localhost/tmp/my%20file.txt"),
            Some(PathBuf::from("/tmp/my file.txt"))
        );
        let drive_path = if cfg!(windows) {
            "C:/dev/a b.txt"
        } else {
            "/C:/dev/a b.txt"
        };
        assert_eq!(
            decode_file_uri("file:///C:/dev/a%20b.txt"),
            Some(PathBuf::from(drive_path))
        );
        assert_eq!(
            decode_file_uri("file:///C%3A/dev/a%20b.txt"),
            Some(PathBuf::from(drive_path))
        );
        assert_eq!(decode_file_uri("file://remote/tmp/a"), None);
        assert_eq!(decode_file_uri("https://example.com/a"), None);

        let targets = validate_upload_targets(
            vec![PathBuf::from("/tmp/a.txt"), PathBuf::from("/tmp/b.txt")],
            "/data/app",
        )
        .unwrap();
        assert_eq!(targets.len(), 2);
        assert_eq!(targets[0].1, "/data/app/a.txt");
        assert_eq!(targets[1].1, "/data/app/b.txt");
    }

    #[test]
    fn compact_size_keeps_the_unit_in_the_table() {
        assert_eq!(file_size(0), "0B");
        assert_eq!(file_size(1536), "1.5KB");
        assert_eq!(file_size(1 << 20), "1MB");
        assert_eq!(file_size(u64::MAX), "16EB");
    }

    #[test]
    fn classifies_device_files_and_extracts_sandbox_bundles() {
        assert_eq!(
            classify_device_file("/data/app/el2/100/base/com.example.app/rdb/app.rdb"),
            FileKind::Database
        );
        assert_eq!(
            classify_device_file("/data/app/el2/100/base/com.example.app/data.db"),
            FileKind::Database
        );
        assert_eq!(
            classify_device_file("/data/app/el2/100/base/com.example.app/preferences/settings.xml"),
            FileKind::Preferences
        );
        assert_eq!(
            classify_device_file("/data/local/tmp/entry-default-signed.hap"),
            FileKind::Package
        );
        assert_eq!(
            classify_device_file("/data/log/faultlog/faultlogger/cppcrash-com.example-123"),
            FileKind::FaultLog
        );
        assert_eq!(
            classify_device_file("/data/local/tmp/config.json"),
            FileKind::Code
        );
        assert_eq!(
            bundle_from_sandbox_path("/data/app/el2/100/base/com.example.app/rdb/app.rdb"),
            Some("com.example.app".into())
        );
        assert_eq!(bundle_from_sandbox_path("/data/local/tmp/a.db"), None);
    }
    #[test]
    fn breadcrumb_segments_build_clickable_parent_paths() {
        assert_eq!(
            breadcrumb_segments("/data/log/faultlog"),
            vec![
                ("data".to_string(), "/data".to_string()),
                ("log".to_string(), "/data/log".to_string()),
                ("faultlog".to_string(), "/data/log/faultlog".to_string()),
            ]
        );
        assert!(breadcrumb_segments("/").is_empty());
    }

    #[test]
    fn transfer_queue_tracks_running_and_completed_uploads_and_downloads() {
        let mut browser = Browser::default();
        let uploads = browser.enqueue(
            [("/data/local/tmp/a.hap".to_string(), 2048)],
            TransferDirection::Upload,
        );
        let downloads = browser.enqueue(
            [("/data/log/faultlog/cppcrash".to_string(), 512)],
            TransferDirection::Download,
        );
        assert_eq!(browser.transfers[0].state, TransferState::Running);
        browser.finish_direction(TransferDirection::Upload, None);
        assert_eq!(browser.transfers[0].state, TransferState::Done);
        assert_eq!(browser.transfers[0].done_bytes, 2048);
        assert_eq!(browser.transfers[1].state, TransferState::Running);
        browser.finish_direction(TransferDirection::Download, Some("denied".into()));
        assert_eq!(
            browser.transfers[1].state,
            TransferState::Failed("denied".into())
        );
        assert_eq!(uploads.len(), 1);
        assert_eq!(downloads.len(), 1);
    }
}
