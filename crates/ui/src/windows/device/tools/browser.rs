//! Lazy, per-device tree and preview. The address bar can jump into a
//! sandbox even on systems that disallow listing one of its ancestors.
use super::*;
use crate::controls::{context_menu_action, lucide_icon, with_context_menu};
use nsh_core::{PressEvent, element::ImageSrc, file_dialog::OpenDialog};
use open_deveco_core::{DeviceFileEntry as Entry, DeviceFilePreview as Preview};
use std::collections::BTreeMap;

#[derive(Clone, Default)]
pub(super) struct Browser {
    root: String,
    address: String,
    expanded: BTreeMap<String, Vec<Entry>>,
    selected: Option<Entry>,
    preview: Option<(String, Preview)>,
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
    }
    fn rows(&self) -> Vec<(Entry, usize)> {
        fn append(tree: &Browser, path: &str, depth: usize, output: &mut Vec<(Entry, usize)>) {
            if let Some(rows) = tree.expanded.get(path) {
                for row in rows {
                    output.push((row.clone(), depth));
                    if row.is_dir {
                        append(tree, &row.path, depth + 1, output);
                    }
                }
            }
        }
        let mut rows = Vec::new();
        append(self, &self.root, 0, &mut rows);
        rows
    }
}

fn current() -> String {
    state().with(|s| s.browser.current())
}
fn selected() -> Option<Entry> {
    state().with(|s| s.browser.selected.clone())
}
fn set(item: Entry) {
    state().update(|s| s.browser.selected = Some(item));
}
fn select_dir(item: Entry) {
    let path = item.path.clone();
    set(item);
    if state().with_untracked(|s| s.browser.expanded.contains_key(&path)) {
        state().update(|s| s.browser.collapse(&path));
    } else {
        load(path);
    }
}
fn load(dir: String) {
    if unavailable() {
        return;
    }
    run(
        move |d, id| d.list_device_files(id, &dir).map(|entries| (dir, entries)),
        |(dir, entries)| {
            state().update(|s| {
                s.browser.collapse(&dir);
                s.browser.expanded.insert(dir, entries);
            });
        },
    );
}
pub(super) fn root(path: String) {
    if busy() {
        return;
    }
    let path = match path.trim_end_matches('/') {
        "" => "/".to_owned(),
        p => p.to_owned(),
    };
    state().update(|s| {
        s.browser = Browser {
            root: path.clone(),
            address: path.clone(),
            ..Default::default()
        }
    });
    load(path);
}
fn go() {
    root(state().with_untracked(|s| s.browser.address.clone()))
}
fn sandbox() {
    let bundle = store::hilog::active_bundle();
    if !bundle.is_empty() {
        root(child("/data/app/el2/100/base", &bundle))
    }
}

fn upload() {
    let epoch = state().with_untracked(|s| s.epoch);
    let target = id();
    let dir = current();
    spawn(async move {
        let dialog = OpenDialog::files().title(nsh_core::t!("device_tools.upload"));
        match pick_paths(dialog).await {
            Ok(Some(paths)) if id() == target && state().with_untracked(|s| s.epoch) == epoch => {
                let Some(file) = paths.into_iter().next() else {
                    return;
                };
                let Some(name) = file
                    .file_name()
                    .and_then(|v| v.to_str())
                    .filter(|s| valid_name(s))
                else {
                    message(nsh_core::t!("device_tools.invalid"));
                    return;
                };
                let dest = child(&dir, name);
                run(
                    move |d, id| d.push_device_file(id, &file, &dest),
                    move |_| load(dir),
                );
            }
            Err(e) => message(e),
            _ => {}
        }
    });
}
fn download() {
    if let Some(item) = selected().filter(|e| !e.is_dir) {
        save_as(item.name, move |path| {
            run(
                move |d, id| d.pull_device_file(id, &item.path, &path).map(|_| path),
                saved,
            )
        });
    }
}

pub(super) fn mkdir(dir: String, name: String) {
    if !valid_name(&name) {
        message(nsh_core::t!("device_tools.invalid"));
        return;
    }
    let path = child(&dir, &name);
    run(
        move |d, id| d.create_device_directory(id, &path),
        move |_| load(dir),
    );
}
pub(super) fn delete(path: String) {
    let dir = parent(&path);
    run(
        move |d, id| d.delete_device_file(id, &path),
        move |_| load(dir),
    );
}
fn remove() {
    if let Some(entry) = selected() {
        ask(Confirm::Delete(entry.path));
    }
}
fn open() {
    if let Some(e) = selected() {
        if e.is_dir {
            select_dir(e);
            return;
        }
        run(
            move |d, id| {
                d.preview_device_file(id, &e.path)
                    .map(|data| (e.name, data))
            },
            |p| state().update(|s| s.browser.preview = Some(p)),
        );
    }
}
fn copy() {
    if let Some(entry) = selected() {
        drop(set_clipboard_text(entry.path));
    }
}
fn new_dir() {
    ask(Confirm::NewFolder(current()));
}
fn sync_dir() {
    load(current());
}
pub(super) fn toolbar() -> impl IntoElement {
    let mut tools = row()
        .flex_wrap()
        .child(
            icon_button(
                Lucide::ArrowUp,
                tr("device_tools.up"),
                || false,
                || root(parent(&state().with_untracked(|s| s.browser.root.clone()))),
            )
            .disabled(unavailable),
        )
        .child(
            text_field()
                .w(px(205.))
                .test_id("files.address")
                .value(|| state().with(|s| s.browser.address.clone()))
                .on_change(|s: &str| state().update(|m| m.browser.address = s.to_owned()))
                .on_submit(|_: &str| go()),
        )
        .child(
            secondary_button(tr("device_tools.normal"), || root("/".into())).disabled(unavailable),
        )
        .child(
            secondary_button(tr("device_tools.sandbox"), sandbox)
                .disabled(|| unavailable() || store::hilog::active_bundle().is_empty()),
        );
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
                .tooltip(nsh_base::tooltip().child(text(tr(key))))
                .disabled(move || {
                    unavailable()
                        || current().is_empty()
                        || match key {
                            "device_tools.save" => selected().is_none_or(|e| e.is_dir),
                            "device_tools.delete" => selected().is_none(),
                            _ => false,
                        }
                }),
        );
    }
    tools
}
fn details(name: impl IntoElement, permissions: String, date: String, size: String) -> View {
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
        .child(text(permissions).text_size(px(12.)).w(px(106.)))
        .child(text(date).text_size(px(12.)).w(px(145.)))
        .child(text(size).text_size(px(12.)).w(px(85.)).truncate())
}
fn file_row(item: Entry, depth: usize) -> impl IntoElement {
    let dir = item.is_dir;
    let path = item.path.clone();
    let selected =
        move || state().with(|s| s.browser.selected.as_ref().is_some_and(|e| e.path == path));
    let entry = item.clone();
    let addr = item.path.clone();
    let dir_label = move || {
        if state().with(|s| s.browser.expanded.contains_key(&addr)) {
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
                .tooltip(nsh_base::tooltip().child(text(item.path.clone()))),
        );
    let button = view()
        .role(AccessibilityRole::Button)
        .test_id(&format!("files.item-{}", item.path))
        .label(SharedString::from(item.name.clone()))
        .disabled(unavailable)
        .on_press(move |event: &PressEvent| {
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
        button,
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
            context_menu_action(
                None,
                tr(key),
                None,
                move || unavailable() || (key == "device_tools.save" && dir),
                move || {
                    set(entry.clone());
                    action();
                },
            )
            .into_element()
        }),
    )
}
fn close_preview() {
    state().update(|s| s.browser.preview = None);
}
fn preview() -> impl IntoElement {
    crate::modals::dismiss_on_escape(close_preview);
    let (name, contents) = state()
        .with_untracked(|s| s.browser.preview.clone())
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
    let rows = computed(|| state().with(|s| s.browser.rows()));
    view()
        .w_full()
        .flex_1()
        .min_h(px(0.))
        .flex_col()
        .child(
            details(
                text(tr("device_tools.name")).text_size(px(12.)),
                nsh_core::t!("device_tools.permissions"),
                nsh_core::t!("device_tools.date"),
                nsh_core::t!("device_tools.size"),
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
                        move || !busy() && rows.with(Vec::is_empty),
                        || {
                            text(tr("device_tools.empty_directory"))
                                .p_3()
                                .text_size(px(13.))
                        },
                    ))
                    .child(each(
                        move || rows.get(),
                        |(e, _)| e.path.clone(),
                        |entry, _| {
                            dynamic(move || {
                                let (item, depth) = entry.get();
                                file_row(item, depth).into_element()
                            })
                        },
                    )),
            ),
        )
        .child(when(
            || state().with(|s| s.browser.preview.is_some()),
            preview,
        ))
}
