//! Compare resource variants within one module/source set at a time.
mod media;
use crate::{
    controls::{
        button, config_menu, config_menu_with_test_id, hint_tooltip, icon_button, menu_action,
        primary_button, secondary_button, semantic_icon, text_field,
    },
    i18n::{tr, tr_string},
    icons::{Lucide, resource_icon},
    services::app_services,
    store,
};
use nsh_base::theme;
use nsh_core::element::ImageSrc;
use nsh_core::prelude::*;
use open_deveco_core::{ResourceCatalog, ResourceEdit, ResourceEntry};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

const KINDS: [&str; 14] = [
    "string", "color", "float", "media", "rawfile", "resfile", "profile", "boolean", "integer",
    "intarray", "strarray", "plural", "pattern", "symbol",
];
fn scalar(kind: &str) -> bool {
    ResourceEdit::KINDS.contains(&kind)
}
fn table_target(m: &Manager) -> Option<(&'static str, PathBuf)> {
    if m.busy {
        return None;
    }
    let kind = KINDS.get(m.kind).copied().filter(|k| scalar(k))?;
    let directory = m.catalog.directories.get(m.directory)?.clone();
    Some((kind, directory))
}
fn kind_display(index: usize) -> SharedString {
    KINDS
        .get(index)
        .map(|k| SharedString::from(*k))
        .unwrap_or_else(tr("lookup.other"))
}
fn table_tooltip() -> SharedString {
    state().with(|m| {
        if table_target(m).is_some() || m.busy {
            SharedString::from(nsh_core::t!("media.table_title"))
        } else if m.catalog.directories.get(m.directory).is_none() {
            SharedString::from(nsh_core::t!("lookup.table_no_directory"))
        } else {
            SharedString::from(nsh_core::t!(
                "lookup.table_unsupported",
                kind = kind_display(m.kind)
            ))
        }
    })
}
fn language(q: &str) -> bool {
    let lang = q.split('_').next().unwrap_or_default();
    (2..=3).contains(&lang.len())
        && lang.bytes().all(|b| b.is_ascii_lowercase())
        && !q.contains('-')
        && !matches!(q, "car" | "tv")
}
#[derive(Default, Clone)]
struct Manager {
    root: Option<PathBuf>,
    catalog: ResourceCatalog,
    directory: usize,
    kind: usize,
    page: usize,
    target: String,
    filter: String,
    selection: Option<(String, String)>,
    missing: bool,
    unused: bool,
    busy: bool,
    message: String,
    generation: u64,
}
fn state() -> Signal<Manager> {
    crate::projects::local::<Manager>()
}
fn draft() -> Signal<Option<ResourceEdit>> {
    crate::projects::local::<Option<ResourceEdit>>()
}
fn editing() -> bool {
    draft().with(Option::is_some)
}
fn busy() -> bool {
    state().with(|m| m.busy)
}
fn load() {
    let root = store::current_project_root();
    let mut reset_draft = false;
    state().update(|m| {
        if m.root.as_ref() != Some(&root) {
            *m = Manager {
                root: Some(root.clone()),
                generation: m.generation,
                ..Default::default()
            };
            reset_draft = true;
        }
        m.generation += 1;
        m.message.clear();
        m.busy = true;
    });
    if reset_draft {
        draft().set(None);
    }
    let id = state().with_untracked(|m| m.generation);
    let project = app_services().project;
    crate::plugins::background_task(
        move |_| project.resource_catalog(&root).map_err(|e| e.to_string()),
        move |result| {
            state().update(|m| {
                if m.generation != id {
                    return;
                }
                m.busy = false;
                match result {
                    Err(e) => m.message = e,
                    Ok(catalog) => {
                        let previous = m.catalog.directories.get(m.directory);
                        m.directory = catalog
                            .directories
                            .iter()
                            .position(|d| Some(d) == previous)
                            .or_else(|| {
                                catalog
                                    .directories
                                    .iter()
                                    .position(|d| d.ends_with("src/main/resources"))
                            })
                            .unwrap_or(0);
                        m.catalog = catalog;
                    }
                }
            })
        },
    );
}

fn can_save() -> bool {
    !busy()
        && draft().with(|draft| {
            draft.as_ref().is_some_and(|edit| {
                !edit.name.trim().is_empty() && !edit.qualifier.trim().is_empty()
            })
        })
}

fn cancel() {
    if !busy() {
        draft().set(None);
        state().update(|m| m.message.clear());
    }
}

fn normalized(mut edit: ResourceEdit) -> ResourceEdit {
    edit.name = edit.name.trim().to_owned();
    edit.qualifier = edit.qualifier.trim().to_owned();
    // Whitespace can be meaningful in a localized string.
    if edit.kind != "string" {
        edit.value = edit.value.trim().to_owned();
    }
    edit
}

fn save() {
    if !can_save() {
        return;
    }
    let Some(edit) = draft().get_untracked().map(normalized) else {
        return;
    };
    let folder = edit.directory.join(&edit.qualifier).join("element");
    if store::has_dirty_path(|path| path.starts_with(&folder)) {
        state().update(|m| m.message = nsh_core::t!("lookup.dirty"));
        return;
    }
    let root = store::current_project_root();
    let project = app_services().project;
    let dir = root.clone();
    let key = (edit.kind.clone(), edit.name.clone());
    state().update(|m| {
        m.busy = true;
        m.message.clear()
    });
    let id = state().with_untracked(|m| m.generation);
    crate::plugins::background_task(
        move |_| {
            project
                .upsert_resource(&dir, &edit)
                .map_err(|e| e.to_string())
        },
        move |result| {
            if store::current_project_root() != root {
                return;
            }
            if let Ok(path) = &result {
                store::files_written(std::slice::from_ref(path))
            }
            if state().with_untracked(|m| m.generation != id) {
                return;
            }
            match result {
                Ok(_) => {
                    draft().set(None);
                    state().update(|m| m.selection = Some(key));
                    load()
                }
                Err(e) => state().update(|m| {
                    m.busy = false;
                    m.message = e
                }),
            }
        },
    );
}
fn edit(qualifier: &str, existing: Option<&ResourceEntry>) {
    let next = state().with_untracked(|m| {
        let directory = m.catalog.directories.get(m.directory)?.clone();
        let (kind, name) = m
            .selection
            .clone()
            .unwrap_or_else(|| (KINDS[m.kind].into(), String::new()));
        let expected = existing.map(|e| e.value.clone());
        Some(ResourceEdit {
            directory,
            kind,
            name,
            qualifier: qualifier.into(),
            value: expected.clone().unwrap_or_default(),
            expected,
        })
    });
    draft().set(next)
}
fn row() -> View {
    view()
        .w_full()
        .min_w(px(0.))
        .flex_row()
        .items_center()
        .gap_1()
}
fn note(label: impl IntoReactive<SharedString>) -> impl IntoElement {
    text(label)
        .text_size(px(11.))
        .text_color(|| theme().muted_foreground)
}
fn form() -> View {
    let fixed_name = draft().with_untracked(|e| e.as_ref().is_some_and(|e| !e.name.is_empty()));
    let fixed_variant =
        draft().with_untracked(|e| e.as_ref().is_some_and(|e| e.expected.is_some()));
    view()
        .flex_col()
        .w_full()
        .gap_1()
        .child(note(tr("lookup.name")))
        .child(
            super::escape_field(cancel)
                .test_id("resource.name")
                .auto_focus(!fixed_name)
                .on_submit(|_: &str| save())
                .w_full()
                .disabled(move || fixed_name || busy())
                .value(|| draft().with(|e| e.as_ref().map(|e| e.name.clone()).unwrap_or_default()))
                .on_change(|v: &str| {
                    draft().update(|e| {
                        if let Some(e) = e {
                            e.name = v.into()
                        }
                    })
                }),
        )
        .child(note(tr("lookup.qualifier")))
        .child(
            super::escape_field(cancel)
                .test_id("resource.qualifier")
                .auto_focus(fixed_name && !fixed_variant)
                .on_submit(|_: &str| save())
                .w_full()
                .disabled(move || fixed_variant || busy())
                .placeholder("base, zh_CN, en_US, dark, tablet")
                .value(|| {
                    draft().with(|e| e.as_ref().map(|e| e.qualifier.clone()).unwrap_or_default())
                })
                .on_change(|v: &str| {
                    draft().update(|e| {
                        if let Some(e) = e {
                            e.qualifier = v.into()
                        }
                    })
                }),
        )
        .child(note(tr("lookup.value")))
        .child(
            super::escape_field(cancel)
                .test_id("resource.value")
                .auto_focus(fixed_variant)
                .on_submit(|_: &str| save())
                .w_full()
                .disabled(busy)
                .value(|| draft().with(|e| e.as_ref().map(|e| e.value.clone()).unwrap_or_default()))
                .on_change(|v: &str| {
                    draft().update(|e| {
                        if let Some(e) = e {
                            e.value = v.into()
                        }
                    })
                }),
        )
        .child(
            row()
                .flex_wrap()
                .mt_2()
                .child(
                    primary_button(tr("lookup.save"), save)
                        .test_id("resource.save")
                        .disabled(|| !can_save()),
                )
                .child(
                    secondary_button(tr("modals.cancel"), cancel)
                        .disabled(busy)
                        .test_id("resource.cancel"),
                ),
        )
}

fn group(
    m: &Manager,
    entries: Vec<ResourceEntry>,
) -> BTreeMap<(String, String), Vec<ResourceEntry>> {
    let mut groups = BTreeMap::<_, Vec<_>>::new();
    let Some(dir) = m.catalog.directories.get(m.directory) else {
        return groups;
    };
    for e in entries {
        if e.file_path.starts_with(dir)
            && KINDS
                .iter()
                .position(|&k| k == e.kind)
                .unwrap_or(KINDS.len())
                == m.kind
        {
            groups
                .entry((e.kind.clone(), e.name.clone()))
                .or_default()
                .push(e);
        }
    }
    groups
}
fn missing<'a>(catalog: &'a ResourceCatalog, entries: &[ResourceEntry]) -> Vec<&'a str> {
    if !entries.first().is_some_and(|e| e.kind == "string") {
        return vec![];
    }
    catalog
        .qualifiers
        .iter()
        .map(String::as_str)
        .filter(|q| language(q) && !entries.iter().any(|e| e.qualifier == *q))
        .collect()
}
fn thumbnail(path: PathBuf) -> impl IntoElement {
    let root = store::current_project_root();
    let project = app_services().project;
    let src = signal(None::<ImageSrc>);
    let message = signal(String::new());
    spawn(async move {
        match blocking(move || {
            project
                .resource_thumbnail(&root, &path)
                .map_err(|e| e.to_string())
        })
        .await
        {
            Ok(Ok(t)) => src.set(Some(ImageSrc::rgba(t.width, t.height, t.rgba))),
            Ok(Err(e)) => message.set(e),
            Err(e) => message.set(e.to_string()),
        }
    });
    dynamic(move || match src.get() {
        Some(img) => image(img)
            .w(px(160.))
            .h(px(100.))
            .object_fit(nsh_core::ResizeMode::Contain)
            .into_element(),
        None => note(message.get()).into_element(),
    })
}

fn detail(m: &Manager, kind: &str, name: &str, entries: &[ResourceEntry]) -> View {
    let mut body = view().w_full().flex_col().gap_1().child(
        row()
            .child(
                icon_button(
                    Lucide::ArrowLeft,
                    tr("panels.preview_back"),
                    || false,
                    || state().update(|m| m.selection = None),
                )
                .test_id("resource.back"),
            )
            .child(
                text(format!("{kind}.{name}"))
                    .flex_1()
                    .truncate()
                    .font_weight(FontWeight::SEMIBOLD),
            ),
    );
    if let Some(first) = entries.first() {
        body = body.child(note(first.resource_expr.clone()));
        if !m.catalog.references.contains(&first.resource_expr) {
            body = body.child(note(tr("lookup.unused")))
        }
    }
    let mut qualifiers = if scalar(kind) {
        m.catalog.qualifiers.clone()
    } else {
        Vec::new()
    };
    for entry in entries {
        if !qualifiers.contains(&entry.qualifier) {
            qualifiers.push(entry.qualifier.clone())
        }
    }
    qualifiers.sort_by_key(|q| q != "base");
    for q in qualifiers {
        let is_language = language(&q);
        let found = entries.iter().find(|e| e.qualifier == q);
        let mut title = row().child(
            text(q.clone())
                .flex_1()
                .truncate()
                .font_weight(FontWeight::SEMIBOLD),
        );
        if let Some(e) = found
            && !matches!(kind, "rawfile" | "resfile")
        {
            let entry = e.clone();
            title = title.child(
                icon_button(
                    Lucide::FileCode,
                    tr("lookup.open"),
                    || false,
                    move || store::open_resource_entry(entry.clone()),
                )
                .disabled(busy),
            );
        }
        if scalar(kind) {
            let old = found.cloned();
            let (icon, label) = if found.is_some() {
                (Lucide::Pencil, "menu.edit")
            } else {
                (Lucide::Plus, "lookup.add_variant")
            };
            title = title.child(
                icon_button(icon, tr(label), || false, move || edit(&q, old.as_ref()))
                    .disabled(busy),
            );
        }
        body = body.child(
            title
                .mt_1()
                .border_t_1()
                .border_color(|| theme().sidebar_border),
        );
        if let Some(entry) = found {
            if kind == "media" {
                let path = entry.file_path.clone();
                body = body.child(thumbnail(path.clone())).child(
                    secondary_button(tr("resource_tools.export"), move || {
                        media::choose(Some(path.clone()))
                    })
                    .disabled(busy)
                    .test_id(&format!("resource.export:{}", entry.qualifier)),
                );
            }
            body = body.child(text(entry.value.clone()).text_size(px(12.)));
        } else if kind == "string" && is_language {
            body = body.child(note(tr("lookup.missing")));
        } else {
            body = body.child(note("—"))
        }
    }
    if scalar(kind) {
        body = body.child(
            secondary_button(tr("lookup.add_variant"), || edit("", None))
                .test_id("resource.variant")
                .disabled(busy)
                .mt_2(),
        );
    }
    body
}
fn list(m: &Manager, entries: Vec<ResourceEntry>) -> View {
    let mut body = view().flex_col().w_full().gap_1();
    let groups = group(m, entries);
    if let Some(key) = &m.selection {
        return detail(
            m,
            &key.0,
            &key.1,
            groups.get(key).map(Vec::as_slice).unwrap_or_default(),
        );
    }
    let filter = m.filter.trim().to_lowercase();
    let mut images = Vec::new();
    let mut count = 0;
    for (key, entries) in groups {
        let first = &entries[0];
        let unused = !m.catalog.references.contains(&first.resource_expr);
        let absent = missing(&m.catalog, &entries);
        if (m.unused && !unused)
            || (m.missing && absent.is_empty())
            || !(filter.is_empty()
                || first.resource_expr.to_lowercase().contains(&filter)
                || entries
                    .iter()
                    .any(|e| e.value.to_lowercase().contains(&filter)))
        {
            continue;
        }
        if first.kind == "media" {
            let sample = entries
                .iter()
                .find(|e| e.qualifier == "base")
                .unwrap_or(first);
            images.push((sample.clone(), entries.len()));
            continue;
        }
        let label = first.name.clone();
        let mut item = button()
            .accessibility_label(SharedString::from(label.clone()))
            .w_full()
            .min_w(px(0.))
            .flex_col()
            .items_start()
            .px_1()
            .py_1()
            .rounded(px(4.))
            .cursor_pointer()
            .hover(|s| s.bg(|| theme().sidebar_accent))
            .on_press(move || state().update(|m| m.selection = Some(key.clone())))
            .child(
                row()
                    .child(semantic_icon(resource_icon(&first.kind), 14.))
                    .child(
                        text(label)
                            .flex_1()
                            .truncate()
                            .font_weight(FontWeight::MEDIUM),
                    )
                    .child(note(entries.len().to_string())),
            )
            .child(
                text(first.value.clone())
                    .text_size(px(11.))
                    .w_full()
                    .truncate()
                    .text_color(|| theme().muted_foreground),
            );
        if !absent.is_empty() {
            item = item.child(
                text(format!(
                    "{} · {}",
                    nsh_core::t!("lookup.missing"),
                    absent.join(", ")
                ))
                .text_size(px(11.))
                .text_color(|| theme().destructive),
            )
        }
        if unused {
            item = item.child(note(tr("lookup.unused")))
        }
        count += 1;
        body = body.child(item)
    }
    if KINDS.get(m.kind) == Some(&"media") {
        return media::grid(m, &images);
    }
    if count == 0 && !m.busy {
        body = body.child(note(tr("explorer.no_resources")))
    }
    body
}

fn directory_label(root: &Path, dir: &Path) -> SharedString {
    dir.strip_prefix(root)
        .unwrap_or(dir)
        .display()
        .to_string()
        .into()
}
fn select_kind(idx: usize) {
    if !busy() {
        state().update(|m| {
            m.kind = idx;
            m.missing = false;
            m.page = 0;
            m.selection = None;
            m.message.clear();
        })
    }
}
fn header() -> View {
    let menu_width = signal(px(150.));
    let mut tabs = row().flex_wrap();
    for (idx, name) in KINDS.iter().take(5).enumerate() {
        let label = KINDS
            .get(idx)
            .map_or_else(|| tr("lookup.other")(), |s| SharedString::from(*s));
        tabs = tabs.child(
            button()
                .selected(move || state().with(|m| m.kind == idx))
                .rounded(px(4.))
                .px_2()
                .h(px(24.))
                .items_center()
                .justify_center()
                .cursor_pointer()
                .border_1()
                .border_color(move || {
                    if state().with(|m| m.kind == idx) {
                        theme().ring
                    } else {
                        AdaptiveColor::TRANSPARENT
                    }
                })
                .bg(move || {
                    if state().with(|m| m.kind == idx) {
                        theme().sidebar_primary
                    } else {
                        theme().sidebar
                    }
                })
                .hover(move |s| {
                    s.bg(move || {
                        if state().with(|m| m.kind == idx) {
                            crate::theme::action_fill(
                                theme().sidebar_primary,
                                theme().sidebar_primary_foreground,
                                0.06,
                            )
                        } else {
                            theme().sidebar_accent
                        }
                    })
                })
                .active(|s| s.opacity(0.84))
                .disabled_style(|s| s.opacity(0.45))
                .test_id(&format!("resource.kind:{name}"))
                .disabled(busy)
                .on_press(move || select_kind(idx))
                .child(text(label).text_size(px(12.)).text_color(move || {
                    if state().with(|m| m.kind == idx) {
                        theme().sidebar_primary_foreground
                    } else {
                        theme().sidebar_foreground
                    }
                })),
        );
    }
    view()
        .w_full()
        .min_w(px(0.))
        .flex_col()
        .gap_1()
        .child(dynamic(move || {
            state().with(|m| {
                let root = m.root.as_deref().unwrap_or(Path::new(""));
                let dirs = m
                    .catalog
                    .directories
                    .iter()
                    .enumerate()
                    .map(|(idx, dir)| {
                        menu_action(directory_label(root, dir), move || {
                            state().update(|m| {
                                m.directory = idx;
                                m.page = 0;
                                m.target.clear();
                                m.message.clear()
                            })
                        })
                        .into_element()
                    })
                    .collect();
                row()
                    .on_layout(move |bounds: &Bounds<Points>| {
                        // Reserve the refresh icon and its gap in the measured sidebar.
                        menu_width.set(px((bounds.size.width.0 - 30.).clamp(55., 320.)));
                    })
                    .child(config_menu(
                        Lucide::Folder,
                        || {
                            state().with(|m| {
                                m.catalog
                                    .directories
                                    .get(m.directory)
                                    .map(|dir| {
                                        directory_label(
                                            m.root.as_deref().unwrap_or(Path::new("")),
                                            dir,
                                        )
                                    })
                                    .unwrap_or_else(tr("lookup.target"))
                            })
                        },
                        move || menu_width.get(),
                        dirs,
                    ))
                    .child(
                        icon_button(
                            Lucide::RefreshCw,
                            tr("lookup.refresh"),
                            || false,
                            || {
                                store::refresh_workspace_tree();
                                load()
                            },
                        )
                        .flex_shrink_0()
                        .test_id("resource.refresh")
                        .tooltip(crate::controls::hint_tooltip(tr("lookup.refresh")))
                        .disabled(busy),
                    )
            })
        }))
        .child(
            tabs.child(config_menu_with_test_id(
                Lucide::Folder,
                || {
                    state().with(|m| {
                        KINDS
                            .get(m.kind)
                            .filter(|_| m.kind >= 5)
                            .map_or_else(tr("lookup.other"), |k| SharedString::from(*k))
                    })
                },
                || px(116.),
                Some("resource.kind:more"),
                (5..=KINDS.len())
                    .map(|idx| {
                        let label = KINDS
                            .get(idx)
                            .map_or_else(tr("lookup.other"), |k| SharedString::from(*k));
                        let test_id = format!(
                            "resource.kind:{}",
                            KINDS.get(idx).copied().unwrap_or("other")
                        );
                        menu_action(label, move || select_kind(idx))
                            .test_id(&test_id)
                            .disabled(busy)
                            .into_element()
                    })
                    .collect(),
            )),
        )
        .child(
            row()
                .child(
                    text_field()
                        .flex_1()
                        .min_w(px(0.))
                        .placeholder(tr_string("lookup.resource_search"))
                        .test_id("resource.filter")
                        .value(|| state().with(|m| m.filter.clone()))
                        .on_change(|v: &str| {
                            state().update(|m| {
                                m.filter = v.into();
                                m.page = 0
                            })
                        }),
                )
                .child(
                    icon_button(
                        Lucide::Table2,
                        tr("media.table_title"),
                        || false,
                        || {
                            if let Some((kind, dir)) = state().with_untracked(table_target) {
                                store::open_resource_table(kind, Some(dir));
                            }
                        },
                    )
                    .test_id("resource.table")
                    .tooltip(hint_tooltip(table_tooltip))
                    .disabled(|| state().with(|m| table_target(m).is_none())),
                )
                .child(
                    icon_button(
                        Lucide::Languages,
                        tr("lookup.missing"),
                        || state().with(|m| m.missing),
                        || state().update(|m| m.missing = !m.missing),
                    )
                    .test_id("resource.missing")
                    .disabled(|| state().with(|m| m.kind != 0)),
                )
                .child(
                    icon_button(
                        Lucide::EyeOff,
                        tr("lookup.unused"),
                        || state().with(|m| m.unused),
                        || state().update(|m| m.unused = !m.unused),
                    )
                    .test_id("resource.unused"),
                )
                .child(
                    icon_button(
                        Lucide::Plus,
                        tr("lookup.new_resource"),
                        || false,
                        || edit("base", None),
                    )
                    .test_id("resource.new")
                    .disabled(|| state().with(|m| table_target(m).is_none())),
                ),
        )
}
fn panel(entries: Memo<Vec<ResourceEntry>>) -> View {
    view()
        .w_full()
        .flex_1()
        .min_h(px(0.))
        .min_w(px(0.))
        .flex_col()
        .p_2()
        .gap_1()
        .text_color(|| theme().sidebar_foreground)
        .text_size(px(12.))
        .child(
            text(store::project_modules_summary)
                .truncate()
                .text_color(|| theme().muted_foreground)
                .text_size(px(11.)),
        )
        .child(when(
            || !editing() && state().with(|m| m.selection.is_none()),
            header,
        ))
        .child(when(busy, || {
            crate::controls::spinner_icon(16., || color(theme().ring))
        }))
        .child(when(
            || state().with(|m| !m.message.is_empty()),
            || {
                text(|| state().with(|m| m.message.clone()))
                    .test_id("resource.error")
                    .text_color(|| theme().destructive)
            },
        ))
        .child(
            scroll()
                .flex_1()
                .w_full()
                .min_h(px(0.))
                .child(when(editing, form))
                .child(when(
                    || !editing(),
                    move || dynamic(move || state().with(|m| list(m, entries.get()))),
                )),
        )
}
pub fn resource_index_body() -> impl IntoElement {
    let root = computed(store::current_project_root);
    effect(move || {
        let current = root.get();
        if state().with_untracked(|m| m.root.as_ref() != Some(&current) || !m.busy) {
            load()
        }
    });
    panel(computed(store::indexed_resources))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[component]
    fn Resources() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        crate::plugins::initialize();
        state().set(Manager {
            root: Some("/root".into()),
            catalog: ResourceCatalog {
                directories: vec![
                    "/root/entry/resources".into(),
                    "/root/other/resources".into(),
                ],
                qualifiers: ["base", "zh_CN", "en_US", "dark", "tablet"]
                    .map(String::from)
                    .into(),
                references: ["$r('app.string.title')".into()].into(),
            },
            ..Default::default()
        });
        let entries = computed(|| {
            [
                ("entry", "title", "base"),
                ("entry", "title", "zh_CN"),
                ("other", "title", "en_US"),
                ("entry", "unused", "base"),
            ]
            .into_iter()
            .map(|(module, name, q)| ResourceEntry {
                module_name: module.into(),
                name: name.into(),
                kind: "string".into(),
                qualifier: q.into(),
                file_path: format!("/root/{module}/resources/{q}/element/string.json").into(),
                line: 1,
                resource_expr: format!("$r('app.string.{name}')"),
                value: format!("{name} in {q}"),
            })
            .chain((0..9).map(|i| ResourceEntry {
                module_name: "entry".into(),
                name: format!("icon{i}"),
                kind: "media".into(),
                qualifier: "base".into(),
                file_path: format!("/root/entry/resources/base/media/icon{i}.svg").into(),
                line: 1,
                resource_expr: format!("$r('app.media.icon{i}')"),
                value: format!("icon{i}.svg"),
            }))
            .collect::<Vec<_>>()
        });
        view()
            .w_full()
            .max_w(px(252.))
            .h(px(650.))
            .flex_col()
            .child(panel(entries))
    }

    #[test]
    fn media_grid_pages_preserve_selection_and_show_export_for_the_actual_variant()
    -> Result<(), String> {
        let config = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<Resources>());
        let mut app = nsh_testing::Headless::start(config).unwrap();
        app.wait_for("id:resource.kind:media")?;
        app.press("id:resource.kind:media")?;
        app.wait_for("id:resource.media.grid")?;
        app.wait_for("id:resource.import")?;
        assert!(!app.screen().enabled("id:resource.table")?);
        assert_eq!(app.screen().count("id:resource.tile:icon8")?, 0);
        app.press("id:resource.media.next")?;
        app.press("id:resource.tile:icon8")?;
        app.wait_for("id:resource.export:base")?;
        app.press("id:resource.back")?;
        app.wait_for("id:resource.tile:icon8")?;
        app.press("id:resource.media.previous")?;
        app.wait_for("id:resource.tile:icon0")
    }

    #[test]
    fn trims_identifiers_and_scalar_values_but_preserves_translation_spacing() {
        let mut input = ResourceEdit {
            directory: "entry/resources".into(),
            name: "  greeting ".into(),
            qualifier: " base  ".into(),
            kind: "string".into(),
            value: " Welcome ".into(),
            expected: None,
        };
        let edit = normalized(input.clone());
        assert_eq!(edit.name, "greeting");
        assert_eq!(edit.qualifier, "base");
        assert_eq!(edit.value, " Welcome ");
        input.kind = "color".into();
        input.value = " #010203  ".into();
        assert_eq!(normalized(input).value, "#010203");
    }

    #[test]
    fn narrow_resource_index_keeps_refresh_and_handles_submit_and_escape() -> Result<(), String> {
        let mut config = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<Resources>());
        config.viewport = nsh_engine::Size::new(px(210.), px(680.));
        let mut app = nsh_testing::Headless::start(config).unwrap();
        app.wait_for("id:resource.refresh")?;
        let refresh = app.screen().layout("id:resource.refresh")?.unwrap();
        assert!(!refresh.clipped && refresh.bounds.right() <= px(210.));
        app.press("id:resource.new")?;
        app.type_text("id:resource.name", "   ")?;
        assert!(!app.screen().enabled("id:resource.save")?);
        app.press_key("enter")?;
        assert_eq!(app.screen().count("id:resource.error")?, 0);
        app.type_text("id:resource.name", "greeting")?;
        assert!(app.screen().enabled("id:resource.save")?);
        app.type_text("id:resource.value", "Hi")?;
        app.press_key("enter")?;
        // The fallback service rejects edits. Enter must reach it and keep
        // the draft available for correction or cancellation.
        app.wait_for("id:resource.error")?;
        app.type_text("id:resource.value", "Corrected")?;
        app.press_key("escape")?;
        app.wait_for("id:resource.new")?;
        assert_eq!(app.screen().count("id:resource.error")?, 0);
        Ok(())
    }

    #[test]
    fn compare_only_within_source_set_filter_and_cancel_edits() -> Result<(), String> {
        let mut config = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<Resources>());
        config.viewport = nsh_engine::Size::new(px(400.), px(680.));
        let mut app = nsh_testing::Headless::start(config).unwrap();
        app.wait_for("Missing translation · en_US")?;
        app.press("id:resource.unused")?;
        app.wait_for_gone("title in base", std::time::Duration::from_secs(1))?;
        app.wait_for("unused in base")?;
        app.press("id:resource.unused")?;
        app.press("title")?;
        app.wait_for("title in zh_CN")?;
        app.wait_for("tablet")?;
        app.press("id:resource.variant")?;
        app.type_text("id:resource.qualifier", "en_US")?;
        app.type_text("id:resource.value", "Example")?;
        app.press("id:resource.cancel")?;
        app.press("id:resource.back")?;
        app.press("id:resource.new")?;
        app.type_text("id:resource.name", "another")?;
        app.press("id:resource.cancel")?;
        app.wait_for("Missing translation · en_US")
    }

    #[component]
    fn MatrixGateHarness() -> impl IntoElement {
        crate::projects::test_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        crate::plugins::initialize();
        state().set(Manager {
            root: Some("/root".into()),
            catalog: ResourceCatalog {
                directories: vec!["/root/entry/resources".into()],
                qualifiers: vec!["base".into()],
                references: Default::default(),
            },
            ..Default::default()
        });
        let entries = computed(Vec::<ResourceEntry>::new);
        view()
            .w(px(980.))
            .h(px(640.))
            .flex_col()
            .child(
                row()
                    .child(
                        button()
                            .test_id("gate.clear-dirs")
                            .on_press(|| {
                                state().update(|m| {
                                    m.catalog.directories.clear();
                                    m.directory = 0;
                                })
                            })
                            .child("Clear Dirs"),
                    )
                    .child(
                        button()
                            .test_id("gate.restore-dirs")
                            .on_press(|| {
                                state().update(|m| {
                                    m.catalog.directories = vec!["/root/entry/resources".into()];
                                    m.directory = 0;
                                })
                            })
                            .child("Restore Dirs"),
                    ),
            )
            .child(
                text(move || format!("TableHint: {}", table_tooltip())).test_id("gate.table-hint"),
            )
            .child(panel(entries))
            .child(crate::windows::resources::table_window())
    }

    #[test]
    fn table_button_opens_supported_categories_and_blocks_unsupported_or_missing_dirs()
    -> Result<(), String> {
        let mut config =
            nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<MatrixGateHarness>());
        config.environment.os = nsh_core::platform::Os::MacOs;
        config.viewport = nsh_engine::Size::new(px(980.), px(640.));
        let mut app = nsh_testing::Headless::start(config).unwrap();
        app.wait_for("id:resource.kind:string")?;

        for kind in ["string", "color", "float"] {
            app.press(&format!("id:resource.kind:{kind}"))?;
            assert!(app.screen().enabled("id:resource.table")?);
            assert!(app.screen().enabled("id:resource.new")?);
            app.wait_for("TableHint: Resource Matrix")?;
            app.press("id:resource.table")?;
            app.wait_for(&format!("Resource Matrix — {kind}"))?;
            app.press_key("escape")?;
            app.wait_for_gone(
                &format!("Resource Matrix — {kind}"),
                std::time::Duration::from_secs(1),
            )?;
        }

        app.press("id:resource.kind:more")?;
        app.wait_for("id:resource.kind:plural")?;
        app.press("id:resource.kind:plural")?;
        assert!(app.screen().enabled("id:resource.table")?);
        app.wait_for("TableHint: Resource Matrix")?;
        app.press("id:resource.table")?;
        app.wait_for("Resource Matrix — plural")?;
        assert_eq!(app.screen().count("Resource Matrix — string")?, 0);
        app.press_key("escape")?;
        app.wait_for_gone(
            "Resource Matrix — plural",
            std::time::Duration::from_secs(1),
        )?;

        for unsupported in ["media", "rawfile"] {
            app.press(&format!("id:resource.kind:{unsupported}"))?;
            assert!(!app.screen().enabled("id:resource.table")?);
            assert!(!app.screen().enabled("id:resource.new")?);
            app.wait_for(&format!(
                "TableHint: Resource Matrix does not support {unsupported} resources."
            ))?;
            assert_eq!(app.screen().count("id:resource-table.filter")?, 0);
            assert_eq!(app.screen().count("Resource Matrix — string")?, 0);
        }

        for (extra, label) in [
            ("resfile", "resfile"),
            ("profile", "profile"),
            ("other", "Other"),
        ] {
            app.press("id:resource.kind:more")?;
            let id = format!("id:resource.kind:{extra}");
            app.wait_for(&id)?;
            app.press(&id)?;
            assert!(!app.screen().enabled("id:resource.table")?);
            assert!(!app.screen().enabled("id:resource.new")?);
            app.wait_for(&format!(
                "TableHint: Resource Matrix does not support {label} resources."
            ))?;
            assert_eq!(app.screen().count("id:resource-table.filter")?, 0);
        }

        app.press("id:gate.clear-dirs")?;
        for kind in ["string", "color", "float"] {
            app.press(&format!("id:resource.kind:{kind}"))?;
            assert!(!app.screen().enabled("id:resource.table")?);
            assert!(!app.screen().enabled("id:resource.new")?);
            app.wait_for("TableHint: No resource directory available.")?;
            assert_eq!(app.screen().count("id:resource-table.filter")?, 0);
        }
        Ok(())
    }

    #[test]
    fn category_tabs_show_distinct_active_and_hover_states_in_light_and_dark() -> Result<(), String>
    {
        for scheme in [
            nsh_core::platform::ColorScheme::Light,
            nsh_core::platform::ColorScheme::Dark,
        ] {
            let mut config =
                nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<MatrixGateHarness>());
            config.environment.os = nsh_core::platform::Os::MacOs;
            config.environment.color_scheme = scheme;
            config.viewport = nsh_engine::Size::new(px(980.), px(640.));
            let mut app = nsh_testing::Headless::start(config).unwrap();

            let string_tab = "id:resource.kind:string";
            let color_tab = "id:resource.kind:color";
            app.wait_for(string_tab)?;

            let style_bg = |app: &nsh_testing::Headless, id: &str| {
                app.screen()
                    .view_style(id)
                    .unwrap()
                    .unwrap()
                    .background_color
            };
            assert!(app.screen().selected(string_tab)?);
            assert!(!app.screen().selected(color_tab)?);
            let selected_bg = style_bg(&app, string_tab);
            let idle_bg = style_bg(&app, color_tab);
            assert_ne!(selected_bg, idle_bg);

            app.hover(color_tab)?;
            let hovered_bg = style_bg(&app, color_tab);
            assert_ne!(idle_bg, hovered_bg);
            assert_ne!(selected_bg, hovered_bg);

            app.press(color_tab)?;
            assert!(app.screen().selected(color_tab)?);
            assert!(!app.screen().selected(string_tab)?);
        }
        Ok(())
    }
}
