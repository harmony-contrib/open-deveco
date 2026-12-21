//! Lazy, per-device tree and preview. The address bar can jump into a
//! sandbox even on systems that disallow listing one of its ancestors.
use super::*;
use crate::controls::{
    context_menu_action, hint_tooltip, lucide_icon, rows::Rows, with_context_menu,
};
use nsh_core::{
    PressEvent,
    element::{FileDragEvent, FileDropEvent, ImageSrc},
    file_dialog::OpenDialog,
};
use open_deveco_core::{DeviceFileEntry as Entry, DeviceFilePreview as Preview};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Default)]
pub(super) struct Browser {
    root: String,
    address: String,
    filter: String,
    expanded: BTreeMap<String, Vec<Entry>>,
    selected: Option<Entry>,
    selection: BTreeMap<String, Entry>,
    preview: Option<(String, Preview)>,
    drag_over: bool,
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
        && !name.contains('/')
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
    Files::run(
        move |d, id| d.list_device_files(id, &dir).map(|entries| (dir, entries)),
        |(dir, entries)| {
            Files::state().update(|s| {
                s.page.refresh(dir, entries);
            });
        },
    );
}
pub(super) fn root(path: String) {
    if Files::busy() {
        return;
    }
    let path = match path.trim_end_matches('/') {
        "" => "/".to_owned(),
        p => p.to_owned(),
    };
    Files::state().update(|s| {
        s.page = Browser {
            root: path.clone(),
            address: path.clone(),
            ..Default::default()
        }
    });
    load(path);
}
fn go() {
    root(Files::state().with_untracked(|s| s.page.address.clone()))
}
fn sandbox() {
    let bundle = store::hilog::active_bundle();
    if !bundle.is_empty() {
        root(child("/data/app/el2/100/base", &bundle))
    }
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

fn decode_file_uri(uri: &str) -> Option<PathBuf> {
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
    if paths.is_empty() || Files::unavailable() {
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
    Files::run(
        move |d, id| {
            let mut uploaded = 0usize;
            for (local, dest, is_dir) in targets {
                if is_dir {
                    d.push_device_directory(id, &local, &dest)?;
                } else {
                    d.push_device_file(id, &local, &dest)?;
                }
                uploaded += 1;
            }
            Ok(uploaded)
        },
        move |count| {
            Files::message(format!(
                "{} · {count}",
                nsh_core::t!("device_tools.uploaded")
            ));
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
        let item = entries[0].clone();
        Files::save_as(item.name, move |path| {
            Files::run(
                move |d, id| d.pull_device_file(id, &item.path, &path).map(|_| path),
                Files::saved,
            )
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
                    let invalid = nsh_core::t!("device_tools.invalid");
                    Files::run(
                        move |d, id| {
                            for entry in entries {
                                if !valid_name(&entry.name) {
                                    return Err(open_deveco_core::CoreError::InvalidInput(invalid));
                                }
                                let target_path = dest_root.join(&entry.name);
                                if entry.is_dir {
                                    d.pull_device_directory(id, &entry.path, &target_path)?;
                                } else {
                                    d.pull_device_file(id, &entry.path, &target_path)?;
                                }
                            }
                            Ok(dest_root)
                        },
                        Files::saved,
                    );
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
    Files::run(
        move |d, id| d.create_device_directory(id, &path),
        move |_| load(dir),
    );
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
fn delete_batch(service: &dyn DeviceService, id: &str, mut paths: Vec<String>) -> Deleted {
    let mut report = Deleted::default();
    let mut parents = BTreeSet::new();
    // Device directories can only be deleted once empty.
    paths.sort_by_key(|p| std::cmp::Reverse(p.matches('/').count()));
    for path in paths {
        parents.insert(parent(&path));
        if let Err(e) = service.delete_device_file(id, &path) {
            report.errors.push(e.to_string());
            break;
        }
        report.removed.insert(path);
    }
    for dir in parents.difference(&report.removed) {
        match service.list_device_files(id, dir) {
            Ok(rows) => {
                report.listings.insert(dir.clone(), rows);
            }
            Err(e) => report.errors.push(e.to_string()),
        }
    }
    report
}
pub(super) fn delete_many(paths: Vec<String>) {
    if paths.is_empty() {
        return;
    }
    Files::run(
        move |d, id| Ok(delete_batch(d, id, paths)),
        |report| {
            Files::state().update(|s| {
                s.message = report.apply(&mut s.page).join(" · ");
            });
        },
    );
}
fn remove() {
    let paths: Vec<String> = selected_entries().into_iter().map(|e| e.path).collect();
    if !paths.is_empty() {
        Files::ask(Confirm::Delete(paths));
    }
}
fn open() {
    if let Some(e) = selected() {
        if e.is_dir {
            select_dir(e);
            return;
        }
        Files::run(
            move |d, id| {
                d.preview_device_file(id, &e.path)
                    .map(|data| (e.name, data))
            },
            |p| Files::state().update(|s| s.page.preview = Some(p)),
        );
    }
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
        .child(target_picker(158.))
        .child(
            secondary_button(tr("device_tools.normal"), || root("/".into()))
                .disabled(Files::unavailable),
        )
        .child(
            secondary_button(tr("device_tools.sandbox"), sandbox)
                .disabled(|| Files::unavailable() || store::hilog::active_bundle().is_empty()),
        )
        .child(
            row()
                .gap_1()
                .flex_1()
                .min_w(px(154.))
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
                    .disabled(Files::unavailable),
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
                )
                .child(
                    text_field()
                        .w(px(120.))
                        .test_id("files.filter")
                        .placeholder(tr_string("device_tools.filter_files"))
                        .value(|| Files::state().with(|s| s.page.filter.clone()))
                        .on_change(|s: &str| {
                            Files::state().update(|m| m.page.filter = s.to_owned())
                        }),
                ),
        )
        .child(tools)
}
fn details(
    name: impl IntoElement,
    permissions: impl IntoReactive<SharedString>,
    date: impl IntoReactive<SharedString>,
    size: impl IntoReactive<SharedString>,
) -> View {
    row()
        .w_full()
        .px_2()
        .child(
            view()
                .flex_row()
                .items_center()
                .flex_1()
                .min_w(px(0.))
                .child(name),
        )
        .child(text(permissions).text_size(px(12.)).w(px(92.)).truncate())
        .child(text(date).text_size(px(12.)).w(px(123.)).truncate())
        .child(text(size).text_size(px(12.)).w(px(68.)).truncate())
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
            if dir {
                String::new()
            } else {
                item.size.to_string()
            },
        ));
    with_context_menu(
        // ContextMenu attaches its own element ref to its trigger. Keep
        // the keyboard anchor on the inner row.
        view().w_full().child(button),
        [
            ("device_tools.open", open as fn()),
            ("device_tools.save", download),
            ("device_tools.upload", upload),
            ("device_tools.mkdir", new_dir),
            ("device_tools.copy", copy),
            ("device_tools.sync", sync_dir),
            ("device_tools.delete", remove),
        ]
        .map(|(key, action)| {
            let entry = item.clone();
            context_menu_action(None, tr(key), None, Files::unavailable, move || {
                Files::state().update(|s| s.page.target_context(entry.clone()));
                action();
            })
            .into_element()
        }),
    )
}
fn close_preview() {
    Files::state().update(|s| s.page.preview = None);
}
pub(super) fn preview_open() -> bool {
    Files::state().with(|s| s.page.preview.is_some())
}
fn preview() -> impl IntoElement {
    crate::modals::dismiss_on_escape(close_preview);
    let (name, contents) = Files::state()
        .with_untracked(|s| s.page.preview.clone())
        .expect("opened preview");
    let content = match contents {
        Preview::Png(bytes) => image(ImageSrc::from(screen::uri(&bytes)))
            .w_full()
            .flex_1()
            .min_h(px(0.))
            .object_fit(ResizeMode::Contain)
            .into_element(),
        Preview::Text(contents) => scroll()
            .w_full()
            .flex_1()
            .min_h(px(0.))
            .child(text(contents).w_full().text_size(px(13.)))
            .into_element(),
    };
    modal_backdrop(
        name.clone(),
        modal_shell(720.)
            .h(px(460.))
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
        .min_w(px(478.))
        .h_full()
        .flex_shrink_0()
        .flex_col()
        .child(
            details(
                text(tr("device_tools.name")).text_size(px(12.)),
                tr("device_tools.permissions"),
                tr("device_tools.date"),
                tr("device_tools.size"),
            )
            .h(px(30.))
            .border_b_1()
            .border_color(|| theme().border),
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
        .child(when(preview_open, preview))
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
            &service,
            "fixture",
            ["/data/one", "/data/two", "/other/three", "/data/fail"]
                .map(String::from)
                .to_vec(),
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
}
