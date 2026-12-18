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
    Files::state().with(|s| s.page.current())
}
fn selected() -> Option<Entry> {
    Files::state().with(|s| s.page.selected.clone())
}
fn set(item: Entry) {
    Files::state().update(|s| s.page.selected = Some(item));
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
                s.page.collapse(&dir);
                s.page.expanded.insert(dir, entries);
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

fn upload() {
    let epoch = Files::state().with_untracked(|s| s.epoch);
    let target = id();
    let dir = current();
    spawn(async move {
        let dialog = OpenDialog::files().title(nsh_core::t!("device_tools.upload"));
        match pick_paths(dialog).await {
            Ok(Some(paths))
                if id() == target && Files::state().with_untracked(|s| s.epoch) == epoch =>
            {
                let Some(file) = paths.into_iter().next() else {
                    return;
                };
                let Some(name) = file
                    .file_name()
                    .and_then(|v| v.to_str())
                    .filter(|s| valid_name(s))
                else {
                    Files::message(nsh_core::t!("device_tools.invalid"));
                    return;
                };
                let dest = child(&dir, name);
                Files::run(
                    move |d, id| d.push_device_file(id, &file, &dest),
                    move |_| load(dir),
                );
            }
            Err(e) => Files::message(e),
            _ => {}
        }
    });
}
fn download() {
    if let Some(item) = selected().filter(|e| !e.is_dir) {
        Files::save_as(item.name, move |path| {
            Files::run(
                move |d, id| d.pull_device_file(id, &item.path, &path).map(|_| path),
                Files::saved,
            )
        });
    }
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
pub(super) fn delete(path: String) {
    let dir = parent(&path);
    Files::run(
        move |d, id| d.delete_device_file(id, &path),
        move |_| load(dir),
    );
}
fn remove() {
    if let Some(entry) = selected() {
        Files::ask(Confirm::Delete(entry.path));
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
        drop(set_clipboard_text(entry.path));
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
                .tooltip(nsh_base::tooltip().child(text(tr(key))))
                .disabled(move || {
                    Files::unavailable()
                        || current().is_empty()
                        || match key {
                            "device_tools.save" => selected().is_none_or(|e| e.is_dir),
                            "device_tools.delete" => selected().is_none(),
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
                ),
        )
        .child(tools)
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
        .child(text(permissions).text_size(px(12.)).w(px(92.)).truncate())
        .child(text(date).text_size(px(12.)).w(px(123.)).truncate())
        .child(text(size).text_size(px(12.)).w(px(68.)).truncate())
}
fn file_row(item: Entry, depth: usize) -> impl IntoElement {
    let dir = item.is_dir;
    let path = item.path.clone();
    let selected =
        move || Files::state().with(|s| s.page.selected.as_ref().is_some_and(|e| e.path == path));
    let entry = item.clone();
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
                .tooltip(nsh_base::tooltip().child(text(item.path.clone()))),
        );
    let button = view()
        .role(AccessibilityRole::Button)
        .test_id(&format!("files.item-{}", item.path))
        .label(SharedString::from(item.name.clone()))
        .disabled(Files::unavailable)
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
                move || Files::unavailable() || (key == "device_tools.save" && dir),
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
    Files::state().update(|s| s.page.preview = None);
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
                        move || !Files::busy() && rows.with(Vec::is_empty),
                        || {
                            text(|| {
                                if id().is_empty() {
                                    tr("status.no_hdc_device")()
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
                        |entry, _| {
                            dynamic(move || {
                                let (item, depth) = entry.get();
                                file_row(item, depth).into_element()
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
        .child(
            scroll()
                .horizontal()
                .w_full()
                .flex_1()
                .min_h(px(0.))
                .child(table),
        )
        .child(when(
            || Files::state().with(|s| s.page.preview.is_some()),
            preview,
        ))
}
