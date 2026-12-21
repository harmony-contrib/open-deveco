//! Multi-qualifier element matrix editor window.
pub(super) mod strings;
pub(crate) mod tabs;
mod tools;

use std::path::PathBuf;

use nsh_base::theme;
use nsh_core::prelude::*;
use open_deveco_core::{ResourceDelete, ResourceEdit, ResourceTable, ResourceTableCell};

use crate::controls::{badge_pill, button, icon_button, section_header, text_field};
use crate::i18n::{tr, tr_string};
use crate::icons::Lucide;
use crate::services::app_services;
use crate::store;

use super::shell;

#[derive(Clone, Default)]
struct MatrixState {
    open: bool,
    root: Option<PathBuf>,
    directory: Option<PathBuf>,
    directories: Vec<PathBuf>,
    kind: String,
    table: Option<ResourceTable>,
    strings: Option<strings::Options>,
    filter: String,
    busy: bool,
    message: String,
    generation: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct EditCell {
    directory: PathBuf,
    name: String,
    qualifier: String,
    value: String,
    expected: Option<String>,
}

fn state() -> Signal<MatrixState> {
    tabs::session()
        .map(|t| t.state)
        .unwrap_or_else(crate::projects::local)
}

fn editing_signal() -> Signal<Option<EditCell>> {
    tabs::session()
        .map(|t| t.edit)
        .unwrap_or_else(crate::projects::local)
}

#[derive(Clone)]
struct PendingDelete {
    anchor: ElementRef,
    generation: u64,
    request: ResourceDelete,
}

fn pending_delete() -> Signal<Option<PendingDelete>> {
    tabs::session()
        .map(|t| t.delete)
        .unwrap_or_else(crate::projects::local)
}

fn busy() -> bool {
    state().with(|s| s.busy)
}

fn locked() -> bool {
    busy()
        || tools::creating()
        || editing_signal().with(Option::is_some)
        || pending_delete().with(Option::is_some)
}

pub(super) fn reset_workspace() {
    strings::clear_selection();
    tools::clear();
    pending_delete().set(None);
    state().update(|s| {
        *s = MatrixState {
            generation: s.generation + 1,
            ..Default::default()
        }
    });
    editing_signal().set(None);
}

#[cfg(test)]
pub(super) fn check_window_isolation(visit: &mut impl FnMut(&mut dyn FnMut(u64))) {
    visit(&mut |id| {
        state().update(|s| s.filter = format!("filter-{id}"));
        start_edit(PathBuf::new(), &format!("title_{id}"), "en_US", None);
    });
    visit(&mut |id| {
        let before = state().get_untracked();
        assert_eq!(before.filter, format!("filter-{id}"));
        assert_eq!(
            editing_signal().get_untracked().unwrap().name,
            format!("title_{id}")
        );
        reset_workspace();
        assert_ne!(state().with_untracked(|s| s.generation), before.generation);
        assert!(editing_signal().get_untracked().is_none());
    });
}

pub(crate) fn is_open() -> bool {
    crate::projects::local::<MatrixState>().with(|s| s.open)
}

pub(crate) fn open(directory: Option<PathBuf>, kind: &str) {
    crate::plugins::app_owner().run(|| open_mode(directory, kind, false));
}

fn open_mode(directory: Option<PathBuf>, kind: &str, strings: bool) {
    if is_open() && locked() {
        return;
    }
    let root = store::current_project_root();
    let kind = if ResourceEdit::KINDS.contains(&kind) {
        kind.to_owned()
    } else {
        "string".to_owned()
    };
    tools::clear();
    state().update(|s| {
        let generation = s.generation + 1;
        *s = MatrixState {
            open: true,
            root: Some(root),
            directory,
            kind: kind.clone(),
            strings: strings.then(strings::Options::default),
            generation,
            ..Default::default()
        };
    });
    editing_signal().set(None);
    pending_delete().set(None);
    reload();
}

fn reload() {
    if locked() {
        return;
    }
    strings::clear_selection();
    let (Some(root), directory, dirs, kind, generation, strings) = state().with_untracked(|s| {
        (
            s.root.clone(),
            s.directory.clone(),
            s.directories.clone(),
            s.kind.clone(),
            s.generation,
            s.strings.is_some(),
        )
    }) else {
        return;
    };
    state().update(|s| {
        s.busy = true;
        s.message.clear();
    });
    let project = app_services().project;
    let empty = nsh_core::t!("explorer.no_resources");
    tabs::owner().run(|| {
        tabs::background(
            move |_| {
                let dirs = if dirs.is_empty() {
                    project
                        .resource_catalog(&root)
                        .map_err(|e| e.to_string())?
                        .directories
                } else {
                    dirs
                };
                // A notification targets one specific module. If it was deleted
                // during refresh, never redirect edits to a different module.
                if strings && directory.as_ref().is_none_or(|d| !dirs.contains(d)) {
                    return Err(empty);
                }
                let selected = directory.filter(|d| dirs.contains(d)).or_else(|| {
                    dirs.iter()
                        .find(|d| d.ends_with("src/main/resources"))
                        .or_else(|| dirs.first())
                        .cloned()
                });
                let Some(directory) = selected else {
                    return Err(empty);
                };
                let tables = project
                    .resource_table(&root, &directory, &kind)
                    .and_then(|main| {
                        let mut siblings = Vec::new();
                        if strings {
                            for other in &dirs {
                                if other != &directory
                                    && strings::module(other) == strings::module(&directory)
                                {
                                    siblings.push(project.resource_table(&root, other, "string")?);
                                }
                            }
                        }
                        Ok((main, siblings))
                    })
                    .map_err(|err| err.to_string());
                Ok((dirs, directory, tables))
            },
            move |result| {
                if state().with_untracked(|s| s.generation) != generation {
                    return;
                }
                state().update(|s| {
                    s.busy = false;
                    match result {
                        Ok((dirs, directory, table)) => {
                            s.directories = dirs;
                            s.directory = Some(directory);
                            match table {
                                Ok((table, siblings)) => {
                                    if let Some(options) = &mut s.strings {
                                        options.loaded(&table, siblings);
                                    }
                                    s.table = Some(table);
                                }
                                Err(err) => {
                                    s.table = None;
                                    s.message = err;
                                }
                            }
                        }
                        Err(err) => {
                            s.table = None;
                            s.message = err;
                        }
                    }
                })
            },
        )
    });
}

fn dirty(directory: &std::path::Path, qualifier: &str) -> bool {
    let path = directory.join(qualifier).join("element");
    if store::has_dirty_path(|p| p.starts_with(&path)) {
        state().update(|s| s.message = nsh_core::t!("lookup.dirty"));
        return true;
    }
    false
}

fn start_edit(directory: PathBuf, row: &str, qualifier: &str, cell: Option<&ResourceTableCell>) {
    if locked() {
        return;
    }
    editing_signal().set(Some(EditCell {
        directory,
        name: row.to_owned(),
        qualifier: qualifier.to_owned(),
        value: cell.and_then(|c| c.value.clone()).unwrap_or_default(),
        expected: cell.and_then(|c| c.value.clone()),
    }));
}

fn save_edit() {
    let Some(edit) = editing_signal().with_untracked(Clone::clone) else {
        return;
    };
    let (root, kind) = state().with_untracked(|s| (s.root.clone(), s.kind.clone()));
    let Some(root) = root else {
        return;
    };
    let request = ResourceEdit {
        directory: edit.directory.clone(),
        qualifier: edit.qualifier.clone(),
        kind: kind.clone(),
        name: edit.name.clone(),
        expected: edit.expected.clone(),
        value: edit.value.clone(),
    };
    let project = app_services().project;
    if dirty(&request.directory, &request.qualifier) {
        return;
    }
    write_cell(Some(edit), false, move || {
        project.upsert_resource(&root, &request)
    });
}

fn ask_delete(
    anchor: ElementRef,
    directory: PathBuf,
    name: &str,
    qualifier: &str,
    cell: &ResourceTableCell,
) {
    if locked() {
        return;
    }
    let pending = state().with_untracked(|s| PendingDelete {
        anchor,
        generation: s.generation,
        request: ResourceDelete {
            directory,
            qualifier: qualifier.to_owned(),
            kind: s.kind.clone(),
            name: name.to_owned(),
            expected: cell.value.clone(),
        },
    });
    pending_delete().set(Some(pending));
}

fn cancel_delete() {
    let pending = pending_delete().get_untracked();
    pending_delete().set(None);
    if let Some(p) = pending {
        crate::projects::after_render(move || p.anchor.focus());
    }
}

fn delete_cell() {
    let pending = pending_delete();
    let Some(PendingDelete {
        generation,
        request,
        ..
    }) = pending.get_untracked()
    else {
        return;
    };
    let Some(root) = state().with_untracked(|s| {
        s.root
            .clone()
            .filter(|_| s.open && s.generation == generation)
    }) else {
        return;
    };
    let project = app_services().project;
    pending.set(None);
    if dirty(&request.directory, &request.qualifier) {
        return;
    }
    write_cell(None, false, move || {
        project.delete_resource(&root, &request)
    });
}

fn confirmation(p: PendingDelete) -> impl IntoElement {
    // Keep callbacks bound to the originating tab or table window,
    // even after the transient confirmation controls have gone away.
    let owner = tabs::owner();
    let cancel = move || owner.run(cancel_delete);
    crate::modals::dismiss_on_escape(cancel);
    let prompt = nsh_core::t!(
        "media.table_delete",
        name = p.request.name,
        qualifier = p.request.qualifier
    );
    crate::controls::modal_backdrop(
        tr("modals.delete_title"),
        crate::controls::modal_shell(360.)
            .text_color(|| theme().foreground)
            .child(text(tr("modals.delete_title")).font_weight(FontWeight::SEMIBOLD))
            .child(text(prompt).w_full().text_size(px(13.)))
            .child(
                view()
                    .flex_row()
                    .justify_end()
                    .gap_2()
                    .child(crate::controls::secondary_button(
                        tr("modals.cancel"),
                        cancel,
                    ))
                    .child(
                        crate::controls::primary_button(tr("modals.delete"), move || {
                            owner.run(delete_cell)
                        })
                        .test_id("resource-table.confirm-delete")
                        .bg(|| theme().destructive),
                    ),
            ),
    )
}

fn write_cell(
    saved: Option<EditCell>,
    add_column: bool,
    write: impl FnOnce() -> open_deveco_core::CoreResult<PathBuf> + Send + 'static,
) {
    // Setting busy rebuilds every row, including the button's owner. Start
    // the write on the originating project, so its completion sees the same
    // table generation even after the row has been disposed.
    tabs::owner().run(|| {
        let (busy, generation) = state().with_untracked(|s| (s.busy, s.generation));
        if busy {
            return;
        }
        state().update(|s| {
            s.busy = true;
            s.message.clear();
        });
        tabs::background(
            move |_| write().map_err(|e| e.to_string()),
            move |result| {
                if state().with_untracked(|s| s.generation) != generation {
                    return;
                }
                match result {
                    Ok(path) => {
                        if add_column {
                            store::refresh_workspace_tree();
                        } else {
                            store::files_written(std::slice::from_ref(&path));
                        }
                        if tools::creating() {
                            tools::clear();
                            state().update(|s| {
                                s.filter.clear();
                                if let Some(options) = &mut s.strings {
                                    options.clear_filters();
                                }
                            });
                        }
                        if saved.is_some()
                            && editing_signal().with_untracked(|draft| *draft == saved)
                        {
                            editing_signal().set(None);
                        }
                        state().update(|s| s.busy = false);
                        reload();
                    }
                    Err(err) => state().update(|s| {
                        s.busy = false;
                        s.message = err;
                    }),
                }
            },
        );
    });
}

pub(crate) fn window() -> impl IntoElement {
    shell(
        "open-deveco-resource-table",
        strings::title,
        Lucide::Table2,
        (980.0, 620.0),
        is_open,
        |open| {
            if !open {
                reset_workspace();
            }
        },
        content,
    )
}

fn color_swatch(value: &str) -> impl IntoElement {
    let color = parse_color(value);
    view()
        .w(px(14.0))
        .h(px(14.0))
        .rounded(px(3.0))
        .border_1()
        .border_color(|| theme().border)
        .bg(move || color)
}

fn parse_color(raw: &str) -> AdaptiveColor {
    let raw = raw.trim();
    let hex = raw.strip_prefix('#').unwrap_or(raw);
    if !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return AdaptiveColor::TRANSPARENT;
    }
    // HarmonyOS stores alpha first. NSH expects #RRGGBBAA.
    let normalized;
    let digits = if matches!(hex.len(), 4 | 8) {
        let (alpha, channels) = hex.split_at(hex.len() / 4);
        normalized = format!("{channels}{alpha}");
        normalized.as_str()
    } else {
        hex
    };
    match Hsla::parse_hex(digits) {
        Ok(value) => AdaptiveColor::new(value, value),
        Err(_) => AdaptiveColor::TRANSPARENT,
    }
}

fn empty_table(loading: bool, filtered: bool) -> AnyElement {
    let key = if loading {
        "media.table_loading"
    } else if filtered {
        "media.table_filtered"
    } else {
        "media.table_empty"
    };
    view()
        .test_id("resource-table.empty")
        .flex_1()
        .w_full()
        .items_center()
        .justify_center()
        .child(text(tr(key)).text_color(|| theme().muted_foreground))
        .into_element()
}

fn search_field() -> impl IntoElement {
    text_field()
        .test_id("resource-table.filter")
        .disabled(locked)
        .min_w(px(112.))
        .flex_1()
        .placeholder(tr_string("media.table_search"))
        .value(|| state().with(|s| s.filter.clone()))
        .on_change(|v: &str| state().update(|s| s.filter = v.to_owned()))
}

fn refresh_button() -> impl IntoElement {
    icon_button(
        Lucide::RefreshCw,
        tr("lookup.refresh"),
        || false,
        || {
            if !locked() {
                state().update(|s| s.directories.clear());
                reload()
            }
        },
    )
    .test_id("resource-table.refresh")
    .disabled(locked)
}

fn generic_controls() -> View {
    view()
        .w_full()
        .flex_col()
        .child(
            view()
                .w_full()
                .px_3()
                .py_2()
                .flex_row()
                .items_center()
                .gap_2()
                .border_b_1()
                .border_color(|| theme().border)
                .child(search_field())
                .child(refresh_button())
                .child(when(
                    || state().with(|s| s.busy),
                    || crate::controls::spinner_icon(15.0, || color(theme().ring)),
                )),
        )
        .child(tools::controls())
        .child(section_header(
            move || {
                let kind = state().with(|s| s.kind.clone());
                let title = format!("{} — {}", tr("media.table_title")(), kind);
                SharedString::from(title)
            },
            Some(
                badge_pill(
                    || {
                        let rows =
                            state().with(|s| s.table.as_ref().map(|t| t.rows.len()).unwrap_or(0));
                        SharedString::from(format!("{rows}"))
                    },
                    || theme().ring,
                )
                .into_element(),
            ),
        ))
}

fn content() -> AnyElement {
    if tabs::session().is_none() {
        crate::modals::dismiss_on_escape(|| {
            if pending_delete().with_untracked(Option::is_some) {
                cancel_delete();
            } else if !busy() {
                if tools::creating() {
                    tools::cancel();
                } else if editing_signal().with_untracked(Option::is_some) {
                    editing_signal().set(None);
                } else if strings::name_filter() {
                    strings::close_filter();
                } else {
                    reset_workspace();
                }
            }
        });
    }
    view()
        .w_full()
        .h_full()
        .min_w(px(0.0))
        .min_h(px(0.0))
        .flex_col()
        .bg(|| theme().background)
        .text_color(|| theme().foreground)
        .child(when(|| state().with(|s| s.strings.is_some()), strings::toolbar)
            .otherwise(generic_controls))
        .child(when(
            || state().with(|s| !s.message.is_empty()),
            || {
                text(|| state().with(|s| s.message.clone()))
                    .w_full()
                    .px_3()
                    .py_1()
                    .text_color(|| theme().destructive)
                    .text_size(px(12.0))
            },
        ))
        .child(dynamic(move || {
            let Some(strings::Grid { rows, qualifiers, is_strings, filtered }) = state().with(strings::grid) else {
                return empty_table(busy(), false);
            };
            let kind = state().with_untracked(|s|s.kind.clone());
            const COLUMN: f32 = 222.;
            let table_width = px(140.0 + if is_strings {strings::FOLDER} else {0.} + qualifiers.len() as f32 * COLUMN);
            let mut body = view()
                .flex_1()
                .w_full()
                .min_w(table_width)
                .min_h(px(0.0))
                .flex_col()
                .overflow_hidden();
            // Header row
            let mut header = view()
                .w_full()
                .min_w(table_width)
                .flex_row()
                .bg(|| theme().card)
                .border_b_1()
                .border_color(|| theme().border)
                .flex_shrink_0();
            header = if is_strings {
                header.child(strings::heading(false)).child(strings::heading(true))
            } else {
                header.child(
                    view().w(px(140.0)).flex_shrink_0().px_2().py_1p5().child(
                        text(tr("lookup.name"))
                            .text_size(px(11.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(|| theme().muted_foreground),
                    ),
                )
            };
            for q in &qualifiers {
                header = header.child(
                    view()
                        .flex_1()
                        .min_w(px(COLUMN))
                        .px_2()
                        .py_1p5()
                        .border_l_1()
                        .border_color(|| theme().border)
                        .child(
                            text(SharedString::from(q.clone()))
                                .text_size(px(11.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(|| theme().muted_foreground),
                        ),
                );
            }
            body=body.child(header);
            if rows.is_empty(){
                if is_strings && !busy() {
                    body=body.child(view().test_id("resource-table.empty").flex_1().w_full().items_center().justify_center().gap_2()
                        .child(crate::controls::lucide_icon(Lucide::Table2,26.,||color(theme().muted_foreground)))
                        .child(text(tr("string_editor.no_data")).text_color(||theme().muted_foreground)));
                } else {
                    body=body.child(empty_table(busy(),filtered));
                }
            }
            body = body.child(
                scroll()
                    .flex_1()
                    .w_full()
                    .min_w(table_width)
                    .min_h(px(0.0))
                    .child(view().w_full().min_w(table_width).flex_col().children(
                        rows.into_iter().map(move |(directory,row)| {
                            let name = row.name.clone();
                            let mut line = view()
                                .w_full()
                                .min_w(table_width)
                                .flex_row()
                                .items_center()
                                .border_b_1()
                                .border_color(|| theme().border.opacity(0.5))
                                .child(
                                    view().w(px(140.0)).flex_shrink_0().px_2().py_1().child(
                                        text(SharedString::from(row.name.clone()))
                                            .truncate()
                                            .text_size(px(12.0))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(|| theme().foreground),
                                    ),
                                );
                            if is_strings {
                                line=line.child(strings::folder_cell(&directory));
                            }
                            for q in &qualifiers {
                                let cell = row.cells.iter().find(|c| c.qualifier == *q).cloned();
                                let missing = cell.as_ref().is_none_or(|c| c.value.is_none());
                                let is_editing = {
                                    let name = name.clone();
                                    let q = q.clone();
                                    let editing = editing_signal();
                                    let dir = directory.clone();
                                    move || {
                                        editing.with(|e| {
                                            e.as_ref()
                                                .is_some_and(|e| e.name == name && e.qualifier == q && e.directory == dir)
                                        })
                                    }
                                };
                                let mut cell_view = view()
                                    .flex_1()
                                    .min_w(px(COLUMN))
                                    .px_2()
                                    .py_1()
                                    .border_l_1()
                                    .border_color(|| theme().border.opacity(0.5))
                                    .style_when(
                                        move || missing,
                                        |s| s.bg(|| theme().destructive.opacity(0.08)),
                                    );
                                let edit_name = if is_strings {
                                    format!("{}:{name}",strings::folder(&directory))
                                } else {
                                    name.clone()
                                };
                                let button_id=edit_name.clone();
                                let edit_qualifier = q.clone();
                                let display_cell = cell.clone();
                                let display_name = name.clone();
                                let display_qualifier = q.clone();
                                let display_kind = kind.clone();
                                let edit_view = move || {
                                    view()
                                    .w_full()
                                    .flex_row()
                                    .items_center()
                                    .gap_1()
                                    .child(
                                        text_field()
                                            .test_id(&format!(
                                                "resource-table.edit:{edit_name}:{edit_qualifier}"
                                            ))
                                            .auto_focus(true)
                                            .disabled(busy)
                                            .min_w(px(112.))
                                            .flex_1()
                                            .value(|| {
                                                editing_signal()
                                                    .with(|e| {
                                                        e.as_ref()
                                                            .map(|e| e.value.clone())
                                                            .unwrap_or_default()
                                                    })
                                            })
                                            .on_change(|v: &str| {
                                                editing_signal().update(|e| {
                                                    if let Some(e) = e.as_mut() {
                                                        e.value = v.to_owned();
                                                    }
                                                })
                                            })
                                            .on_submit(|_: &str| save_edit()),
                                    )
                                    .child(
                                        icon_button(Lucide::Check, tr("lookup.save"), || false, save_edit)
                                            .test_id(&format!("resource-table.save:{edit_name}:{edit_qualifier}"))
                                            .disabled(busy),
                                    )
                                    .child(
                                        icon_button(
                                            Lucide::X,
                                            tr("modals.cancel"),
                                            || false,
                                            move || {
                                                editing_signal().set(None);
                                            },
                                        ).disabled(busy),
                                    )
                                };
                                let dir = directory.clone();
                                let display_view = move || {
                                    if let Some(value) =
                                        display_cell.as_ref().and_then(|c| c.value.clone())
                                    {
                                        let color_cell = display_kind == "color";
                                        let anchor = element_ref();
                                        let delete_id = format!("resource-table.delete:{button_id}:{display_qualifier}");
                                        let edit_id = format!("resource-table.change:{button_id}:{display_qualifier}");
                                        let cell_for_edit_action = display_cell.clone();
                                        let cell_for_actions = display_cell.clone();
                                        let qualifier_for_delete = display_qualifier.clone();
                                        let row_for_delete = display_name.clone();
                                        let for_delete = dir.clone();
                                        let for_edit = dir.clone();
                                        let edit_name = display_name.clone();
                                        let edit_qualifier = display_qualifier.clone();
                                        view()
                                            .w_full()
                                            .flex_row()
                                            .items_center()
                                            .gap_1p5()
                                            .when(color_cell, |v| v.child(color_swatch(&value)))
                                            .child(match &display_cell {
                                                Some(cell) if is_strings=> strings::editable_value(dir.clone(),display_name.clone(),cell.clone(),value).into_element(),
                                                _=> text(SharedString::from(value))
                                                    .flex_1()
                                                    .min_w(px(0.0))
                                                    .truncate()
                                                    .text_size(px(12.0))
                                                    .text_color(|| theme().foreground).into_element(),
                                            })
                                            .child(icon_button(
                                                Lucide::Pencil,
                                                tr("menu.edit"),
                                                || false,
                                                move || {
                                                    start_edit(
                                                        for_edit.clone(),
                                                        &edit_name,
                                                        &edit_qualifier,
                                                        cell_for_edit_action.as_ref(),
                                                    )
                                                },
                                            ).test_id(&edit_id).disabled(locked))
                                            .child(icon_button(
                                                Lucide::Trash,
                                                tr("tree_menu.delete"),
                                                || false,
                                                move || {
                                                    if let Some(cell) = cell_for_actions.clone() {
                                                        ask_delete(
                                                            anchor,
                                                            for_delete.clone(),
                                                            &row_for_delete,
                                                            &qualifier_for_delete,
                                                            &cell,
                                                        )
                                                    }
                                                },
                                            ).element_ref(&anchor).test_id(&delete_id).disabled(locked))
                                            .into_element()
                                    } else {
                                        let edit_name = display_name.clone();
                                        let edit_qualifier = display_qualifier.clone();
                                        let cell_for_edit = display_cell.clone();
                                        let for_edit = dir.clone();
                                        button()
                                            .disabled(locked)
                                            .disabled_style(|s|s.opacity(0.45))
                                            .rounded(px(4.))
                                            .px_1()
                                            .hover(|s|s.bg(||theme().accent))
                                            .on_press(move || {
                                                start_edit(
                                                    for_edit.clone(),
                                                    &edit_name,
                                                    &edit_qualifier,
                                                    cell_for_edit.as_ref(),
                                                )
                                            })
                                            .child(
                                                text(tr("lookup.missing"))
                                                    .text_size(px(11.0))
                                                    .text_color(|| theme().destructive),
                                            )
                                            .into_element()
                                    }
                                };
                                cell_view = cell_view
                                    .child(when(is_editing, edit_view).otherwise(display_view));
                                line = line.child(cell_view);
                            }
                            line
                        }),
                    )),
            );
            scroll()
                .horizontal()
                .flex_1()
                .w_full()
                .min_w(px(0.0))
                .min_h(px(0.0))
                .child(body)
                .into_element()
        }))
        .child(when(||tools::creating() && state().with(|s|s.strings.is_some()), tools::string_form))
        .child(dynamic(|| pending_delete().get().map(confirmation)))
        .into_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_color_swatches() {
        assert_eq!(parse_color("#FF007DFF"), parse_color("#007DFF"));
        assert_eq!(parse_color("#FF0000FF"), parse_color("#00F"));
        assert_eq!(
            parse_color("#80007DFF"),
            AdaptiveColor::from(rgba(0x007dff80))
        );
        assert_eq!(parse_color("#8123"), parse_color("#88112233"));
        assert_eq!(parse_color("#12345汉"), AdaptiveColor::TRANSPARENT);
        assert!(parse_color("#ff0000").light != parse_color("#00ff00").light);
        assert_eq!(parse_color("bogus"), AdaptiveColor::TRANSPARENT);
    }
}

#[cfg(test)]
mod headless_tests {
    use std::path::{Path, PathBuf};
    use std::sync::{Arc, Mutex};

    use nsh_engine::{EngineConfig, Points, Size};
    use nsh_testing::Headless;
    use open_deveco_core::{
        AppServices, BuildArtifact, BuildService, BuildTarget, CoreError, CoreResult, DapService,
        DebugSessionConfig, DebugSessionHandle, DeviceInfo, DeviceService, Diagnostic, LanguageId,
        LanguageToolchainReport, LanguageToolchainService, LayeredIconRequest, LayeredIconResult,
        LogRecordLevel, LogService, LspService, MediaPreview, OutlineSymbol, PreviewService,
        PreviewState, ProfileSampleKind, ProfilerService, ProjectInfo, ProjectService,
        ProjectTreeItem, RecentProjectRecord, ResourceCatalog, ResourceDelete, ResourceEdit,
        ResourceEntry, ResourceTable, ResourceTableCell, ResourceTableRow, ResourceThumbnail,
        SdkDownloadProgress, SdkInstalledVersion, SdkPackageInfo, SdkService, TerminalService,
        ToolchainSettings,
    };

    use super::*;
    use crate::i18n::LanguageOption;
    use crate::services::set_app_services;

    static TABLE_TEST_LOCK: Mutex<()> = Mutex::new(());

    struct Restore(AppServices);
    impl Drop for Restore {
        fn drop(&mut self) {
            set_app_services(self.0.clone());
        }
    }

    struct MockProject {
        writes: Arc<Mutex<Vec<ResourceEdit>>>,
        deletes: Arc<Mutex<Vec<ResourceDelete>>>,
        rows: Vec<ResourceTableRow>,
        added: Mutex<Vec<String>>,
        extra_set: bool,
    }

    impl LspService for MockProject {
        fn name(&self) -> &'static str {
            "mock-lsp"
        }
        fn open_document(&self, _: &Path, _: LanguageId, _: &str) -> CoreResult<()> {
            Ok(())
        }
        fn format_document(&self, _: &Path, c: &str) -> CoreResult<String> {
            Ok(c.to_owned())
        }
        fn lint_document(&self, _: &Path, _: &str) -> CoreResult<Vec<Diagnostic>> {
            Ok(Vec::new())
        }
    }

    impl ProjectService for MockProject {
        fn name(&self) -> &'static str {
            "mock-project"
        }
        fn detect_project(&self, root: &Path) -> CoreResult<ProjectInfo> {
            Ok(ProjectInfo {
                name: "TableTest".into(),
                root: root.to_path_buf(),
                bundle_name: None,
                modules: Vec::new(),
                products: Vec::new(),
                build_modes: Vec::new(),
                arkui_x: None,
            })
        }
        fn list_recent_projects(&self) -> CoreResult<Vec<RecentProjectRecord>> {
            Ok(Vec::new())
        }
        fn save_recent_project(&self, _: &ProjectInfo) -> CoreResult<()> {
            Ok(())
        }
        fn list_project_files(&self, _: &Path) -> CoreResult<Vec<ProjectTreeItem>> {
            Ok(Vec::new())
        }
        fn read_project_file(&self, _: &Path) -> CoreResult<String> {
            Ok(String::new())
        }
        fn write_project_file(&self, _: &Path, _: &str) -> CoreResult<()> {
            Ok(())
        }
        fn rename_project_file(&self, _: &Path, _: &Path) -> CoreResult<()> {
            Ok(())
        }
        fn create_project_entry(&self, _: &Path, _: &Path, _: bool) -> CoreResult<()> {
            Ok(())
        }
        fn delete_project_entry(&self, _: &Path, _: &Path) -> CoreResult<()> {
            Ok(())
        }
        fn index_resources(&self, _: &Path) -> CoreResult<Vec<ResourceEntry>> {
            Ok(Vec::new())
        }
        fn extract_outline(&self, _: &Path, _: &str) -> CoreResult<Vec<OutlineSymbol>> {
            Ok(Vec::new())
        }
        fn load_toolchain_settings(&self) -> CoreResult<ToolchainSettings> {
            Ok(ToolchainSettings::default())
        }
        fn save_toolchain_settings(&self, _: &ToolchainSettings) -> CoreResult<()> {
            Ok(())
        }
        fn load_ui_locale(&self) -> CoreResult<Option<String>> {
            Ok(None)
        }
        fn save_ui_locale(&self, _: Option<&str>) -> CoreResult<()> {
            Ok(())
        }
        fn load_log_level(&self) -> CoreResult<Option<String>> {
            Ok(None)
        }
        fn save_log_level(&self, _: LogRecordLevel) -> CoreResult<()> {
            Ok(())
        }
        fn detect_toolchain_settings(&self) -> CoreResult<ToolchainSettings> {
            Ok(ToolchainSettings::default())
        }
        fn watch_workspace(&self, _: &Path) -> CoreResult<()> {
            Ok(())
        }
        fn take_workspace_changed(&self) -> bool {
            false
        }
        fn resolve_resource(&self, _: &Path, _: &str) -> CoreResult<Option<String>> {
            Ok(None)
        }
        fn resource_catalog(&self, _: &Path) -> CoreResult<ResourceCatalog> {
            let mut directories = vec![PathBuf::from("/proj/entry/src/main/resources")];
            if self.extra_set {
                directories.push(PathBuf::from("/proj/entry/src/demo/resources"));
                directories.push(PathBuf::from("/proj/another/src/main/resources"));
            }
            Ok(ResourceCatalog {
                directories,
                qualifiers: vec!["base".into(), "zh_CN".into(), "en_US".into()],
                references: Default::default(),
            })
        }
        fn add_resource_qualifier(&self, _: &Path, dir: &Path, q: &str) -> CoreResult<PathBuf> {
            self.added.lock().unwrap().push(q.to_owned());
            Ok(dir.join(q))
        }
        fn upsert_resource(&self, _: &Path, edit: &ResourceEdit) -> CoreResult<PathBuf> {
            self.writes.lock().unwrap().push(edit.clone());
            Ok(PathBuf::from(format!(
                "/proj/entry/src/main/resources/{}/element/{}.json",
                edit.qualifier, edit.kind
            )))
        }
        fn delete_resource(&self, _: &Path, item: &ResourceDelete) -> CoreResult<PathBuf> {
            self.deletes.lock().unwrap().push(item.clone());
            Ok(PathBuf::from(
                "/proj/entry/src/main/resources/en_US/element/string.json",
            ))
        }
        fn resource_table(&self, root: &Path, dir: &Path, kind: &str) -> CoreResult<ResourceTable> {
            let mut rows = if kind == "string" {
                self.rows.clone()
            } else {
                Vec::new()
            };
            if dir.ends_with("src/demo/resources") {
                rows.truncate(1);
                rows[0].cells[0].value = Some("Demo variant".to_string());
            }
            assert!(!dir.ends_with("another/src/main/resources"));
            let mut columns = vec!["base".to_string(), "zh_CN".into(), "en_US".into()];
            columns.extend(self.added.lock().unwrap().iter().cloned());
            for edit in self
                .writes
                .lock()
                .unwrap()
                .iter()
                .filter(|e| e.directory == dir)
            {
                if let Some(cell) = rows
                    .iter_mut()
                    .find(|row| row.name == edit.name)
                    .and_then(|row| row.cells.iter_mut().find(|c| c.qualifier == edit.qualifier))
                {
                    cell.value = Some(edit.value.clone());
                }
            }
            for item in self
                .deletes
                .lock()
                .unwrap()
                .iter()
                .filter(|e| e.directory == dir)
            {
                if let Some(cell) = rows
                    .iter_mut()
                    .find(|row| row.name == item.name)
                    .and_then(|row| row.cells.iter_mut().find(|c| c.qualifier == item.qualifier))
                {
                    cell.value = None;
                }
            }
            Ok(ResourceTable {
                directory: if dir.as_os_str().is_empty() {
                    root.join("entry/src/main/resources")
                } else {
                    dir.to_path_buf()
                },
                kind: kind.to_owned(),
                qualifiers: columns,
                rows,
            })
        }
        fn read_media_preview(&self, _: &Path, _: &Path) -> CoreResult<MediaPreview> {
            Err(CoreError::NotImplemented("mock media preview"))
        }
        fn resource_thumbnail(&self, _: &Path, _: &Path) -> CoreResult<ResourceThumbnail> {
            Err(CoreError::NotImplemented("mock thumbnail"))
        }
        fn create_layered_icon(
            &self,
            _: &Path,
            req: &LayeredIconRequest,
        ) -> CoreResult<LayeredIconResult> {
            let path = req
                .media_dir
                .join(format!("{}_layered_image.json", req.name));
            Ok(LayeredIconResult {
                config_path: path.clone(),
                files: vec![path],
            })
        }
    }

    impl SdkService for MockProject {
        fn name(&self) -> &'static str {
            "mock-sdk"
        }
        fn scan_installed_versions(&self, _: &Path) -> CoreResult<Vec<SdkInstalledVersion>> {
            Ok(Vec::new())
        }
        fn list_sdk_packages(
            &self,
            _: &Path,
            _: Option<&str>,
            _: Option<&str>,
        ) -> CoreResult<Vec<SdkPackageInfo>> {
            Ok(Vec::new())
        }
        fn install_sdk_packages(
            &self,
            root: &Path,
            _: &[SdkPackageInfo],
            _: Option<&str>,
            _: Option<&str>,
            _: &(dyn Fn(SdkDownloadProgress) + Send + Sync),
            _: &(dyn Fn() -> bool + Send + Sync),
        ) -> CoreResult<Vec<SdkInstalledVersion>> {
            self.scan_installed_versions(root)
        }
        fn uninstall_sdk_package(&self, _: &Path, _: &str, _: Option<&str>) -> CoreResult<()> {
            Ok(())
        }
    }
    impl BuildService for MockProject {
        fn name(&self) -> &'static str {
            "mock-build"
        }
        fn sync_project(&self, _: &Path) -> CoreResult<()> {
            Ok(())
        }
        fn build(&self, _: &Path, _: BuildTarget, _: bool) -> CoreResult<BuildArtifact> {
            Err(CoreError::NotImplemented("build"))
        }
    }
    impl DeviceService for MockProject {
        fn name(&self) -> &'static str {
            "mock-device"
        }
        fn list_devices(&self) -> CoreResult<Vec<DeviceInfo>> {
            Ok(Vec::new())
        }
        fn install_package(&self, _: &str, _: &Path) -> CoreResult<()> {
            Ok(())
        }
    }
    impl DapService for MockProject {
        fn name(&self) -> &'static str {
            "mock-dap"
        }
        fn start_session(&self, _: DebugSessionConfig) -> CoreResult<DebugSessionHandle> {
            Err(CoreError::NotImplemented("dap"))
        }
        fn stop_session(&self, _: &DebugSessionHandle) -> CoreResult<()> {
            Ok(())
        }
    }
    impl PreviewService for MockProject {
        fn name(&self) -> &'static str {
            "mock-preview"
        }
        fn state(&self) -> PreviewState {
            PreviewState::Stopped
        }
        fn start_preview(&self, _: &Path) -> CoreResult<()> {
            Ok(())
        }
        fn stop_preview(&self) -> CoreResult<()> {
            Ok(())
        }
    }
    impl ProfilerService for MockProject {
        fn name(&self) -> &'static str {
            "mock-profiler"
        }
        fn start_capture(&self, _: &str, _: ProfileSampleKind) -> CoreResult<()> {
            Ok(())
        }
        fn stop_capture(&self, _: &str) -> CoreResult<()> {
            Ok(())
        }
    }
    impl TerminalService for MockProject {
        fn name(&self) -> &'static str {
            "mock-terminal"
        }
        fn open_session(&self, _: &Path, _: Option<&Path>, _: u16, _: u16) -> CoreResult<u64> {
            Err(CoreError::NotImplemented("terminal"))
        }
        fn write_input(&self, _: u64, _: &[u8]) -> CoreResult<()> {
            Ok(())
        }
        fn resize_session(&self, _: u64, _: u16, _: u16) -> CoreResult<()> {
            Ok(())
        }
        fn drain_output(&self, _: u64) -> CoreResult<Option<Vec<u8>>> {
            Ok(None)
        }
        fn close_session(&self, _: u64) -> CoreResult<()> {
            Ok(())
        }
    }
    impl LogService for MockProject {
        fn name(&self) -> &'static str {
            "mock-log"
        }
        fn level(&self) -> LogRecordLevel {
            LogRecordLevel::Error
        }
        fn set_level(&self, _: LogRecordLevel) {}
        fn log_dir(&self) -> PathBuf {
            PathBuf::from("/tmp/logs")
        }
        fn current_log_file(&self) -> PathBuf {
            PathBuf::from("/tmp/logs/open-deveco.log")
        }
        fn write(&self, _: LogRecordLevel, _: &str, _: &str) -> CoreResult<bool> {
            Ok(false)
        }
        fn recent_lines(&self, _: usize) -> CoreResult<Vec<String>> {
            Ok(Vec::new())
        }
    }
    struct MockLang(LanguageId, &'static str);
    impl LanguageToolchainService for MockLang {
        fn name(&self) -> &'static str {
            self.1
        }
        fn language(&self) -> LanguageId {
            self.0
        }
        fn detect_toolchain(
            &self,
            _: Option<&Path>,
            _: &ToolchainSettings,
        ) -> LanguageToolchainReport {
            LanguageToolchainReport {
                language: self.0,
                backend_name: self.1.to_owned(),
                available: false,
                sdk_or_root: None,
                compiler_path: None,
                package_manager_path: None,
                lsp_server_path: None,
                project_files: Vec::new(),
                notes: String::new(),
            }
        }
        fn build_command_preview(
            &self,
            _: &Path,
            _: &ToolchainSettings,
        ) -> CoreResult<Vec<String>> {
            Err(CoreError::NotImplemented(self.1))
        }
    }

    #[component]
    fn TableHarness() -> impl IntoElement {
        crate::projects::test_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(LanguageOption::ZhCn);
        crate::plugins::initialize();
        crate::store::seed_plugin_editor();
        view()
            .w(px(900.0))
            .h(px(560.0))
            .flex_col()
            .child(
                button()
                    .on_press(move || {
                        open(
                            Some(PathBuf::from("/proj/entry/src/main/resources")),
                            "string",
                        );
                    })
                    .child("Open"),
            )
            .child(strings::notice(
                Some(Path::new(
                    "/proj/entry/src/main/resources/base/element/string.json",
                )),
                false,
            ))
            .child(
                button()
                    .test_id("source-tab")
                    .on_press(|| tabs::source(false))
                    .child("Source"),
            )
            .child(
                button()
                    .test_id("reset-workspace")
                    .on_press(crate::windows::resources::reset_workspace)
                    .child("Reset"),
            )
            .child(
                button()
                    .test_id("close-command")
                    .on_press(store::close_active_tab)
                    .child("Close"),
            )
            .child(tabs::strip(false))
            .child(tabs::pane(false))
            .child(crate::windows::resources::table_window())
    }

    #[test]
    fn matrix_window_renders_columns_and_edits_and_deletes_cells() -> Result<(), String> {
        exercise_table(false)
    }

    #[test]
    fn string_editor_notice_filters_and_edits_only_the_selected_source_set() -> Result<(), String> {
        exercise_table(true)
    }

    fn exercise_table(strings: bool) -> Result<(), String> {
        let _lock = TABLE_TEST_LOCK.lock().unwrap();
        let prev = app_services();
        let _restore = Restore(prev.clone());
        let writes = Arc::new(Mutex::new(Vec::new()));
        let cells = |values: [Option<&str>; 3]| {
            ["base", "zh_CN", "en_US"]
                .into_iter()
                .zip(values)
                .map(|(q, value)| ResourceTableCell {
                    qualifier: q.to_owned(),
                    value: value.map(str::to_owned),
                    file_path: None,
                    line: 0,
                })
                .collect::<Vec<_>>()
        };
        let deletes = Arc::new(Mutex::new(Vec::new()));
        let mock = Arc::new(MockProject {
            writes: writes.clone(),
            deletes: deletes.clone(),
            added: Mutex::default(),
            extra_set: strings,
            rows: vec![
                ResourceTableRow {
                    name: "title".into(),
                    cells: cells([Some("Title"), Some("标题"), None]),
                },
                ResourceTableRow {
                    name: "app_name".into(),
                    cells: cells([Some("Demo"), Some("演示"), Some("Demo")]),
                },
            ],
        });
        set_app_services(AppServices {
            ai: None,
            tests: prev.tests,
            plugins: Arc::new(open_deveco_core::plugin::NoPlugins),
            plugin_tools: Arc::new(open_deveco_core::plugin::NoTools),
            syntax: Arc::new(open_deveco_core::NoSyntax),
            lsp: mock.clone(),
            project: mock.clone(),
            sdk: mock.clone(),
            build: mock.clone(),
            device: mock.clone(),
            dap: mock.clone(),
            preview: mock.clone(),
            profiler: mock.clone(),
            terminal: mock.clone(),
            log: mock.clone(),
            cj: Arc::new(MockLang(LanguageId::Cangjie, "mock-cj")),
            rs: Arc::new(MockLang(LanguageId::Rust, "mock-rs")),
            cpp: Arc::new(MockLang(LanguageId::Cpp, "mock-cpp")),
        });

        let mut config = EngineConfig::new(nsh_testing::windowed_root::<TableHarness>());
        config.environment.os = nsh_core::platform::Os::MacOs;
        config.viewport = Size::new(Points(900.0), Points(600.0));
        let mut app = Headless::start(config).expect("headless table window should start");

        app.wait_for("Open")?;
        if strings {
            app.press("id:string-editor.open")?;
            app.wait_for("字符串资源编辑器(entry)")?;
            app.wait_for("id:string-editor.page")?;
            let tab = app
                .screen()
                .accessibility(Some("id:string-editor.tab"))?
                .unwrap();
            assert_eq!(tab.role, Some(AccessibilityRole::Tab));
            assert!(tab.selected);
            app.wait_for("资源文件夹")?;
            app.wait_for("src/main/resources")?;
            app.wait_for("src/demo/resources")?;
            app.wait_for("显示所有限定符")?;
            app.wait_for("标题")?;
            app.press("id:string-editor.filter-name")?;
            app.type_text("id:string-editor.name-filter", "APP")?;
            app.wait_for("标题")?;
            app.press_key("enter")?;
            app.wait_for_gone(
                "id:string-editor.name-filter",
                std::time::Duration::from_secs(1),
            )?;
            app.wait_for_gone("标题", std::time::Duration::from_secs(1))?;
            app.wait_for("演示")?;
            app.press("id:source-tab")?;
            app.wait_for_gone("id:string-editor.page", std::time::Duration::from_secs(1))?;
            app.wait_for("id:string-editor.tab")?;
            app.press("id:string-editor.tab")?;
            app.wait_for("演示")?;
            app.wait_for_gone("标题", std::time::Duration::from_secs(1))?;
            app.press("id:string-editor.filter-name")?;
            app.clear("id:string-editor.name-filter")?;
            app.press_key("enter")?;
            app.wait_for("标题")?;
            app.press("id:string-editor.name")?;
            app.press("id:string-editor.folder")?;
            app.press("id:resource-table.change:src/main/resources:title:base")?;
            let editor = "id:resource-table.edit:src/main/resources:title:base";
            app.wait_for(editor)?;
            assert!(!app.screen().enabled("id:resource-table.refresh")?);
            app.clear(editor)?;
            app.type_text(editor, "cancel me")?;
            app.press_key("escape")?;
            app.wait_for_gone(editor, std::time::Duration::from_secs(1))?;
            assert!(writes.lock().unwrap().is_empty());
            app.press("id:resource-table.change:src/demo/resources:title:base")?;
            let demo = "id:resource-table.edit:src/demo/resources:title:base";
            app.wait_for(demo)?;
            app.clear(demo)?;
            app.type_text(demo, "Modified demo")?;
            app.press("id:resource-table.save:src/demo/resources:title:base")?;
            app.wait_for_gone(demo, std::time::Duration::from_secs(3))?;
            app.wait_for("Modified demo")?;
            app.wait_for("Title")?;
            {
                let saved = writes.lock().unwrap();
                assert_eq!(saved.len(), 1);
                assert!(saved[0].directory.ends_with("src/demo/resources"));
                assert_eq!(saved[0].expected.as_deref(), Some("Demo variant"));
                assert_eq!(saved[0].value, "Modified demo");
            }
            app.press_key("escape")?;
            app.wait_for("id:string-editor.page")?;
            app.press("id:string-editor.tab.close")?;
            app.wait_for_gone(
                "id:string-editor.full-value",
                std::time::Duration::from_secs(1),
            )?;
            app.wait_for_gone("id:string-editor.tab", std::time::Duration::from_secs(1))?;
            app.press("id:string-editor.open")?;
            app.wait_for("标题")?;
            app.press("id:close-command")?;
            app.wait_for_gone("id:string-editor.tab", std::time::Duration::from_secs(1))?;
            app.press("id:string-editor.open")?;
            app.wait_for("id:string-editor.page")?;
            app.press("id:reset-workspace")?;
            app.wait_for_gone("id:string-editor.tab", std::time::Duration::from_secs(1))?;
            app.press("id:string-editor.hide")?;
            app.wait_for_gone("id:string-editor.open", std::time::Duration::from_secs(1))?;
            return Ok(());
        }
        app.press("Open")?;
        app.wait_for("资源对照表")?;
        app.wait_for("base")?;
        app.wait_for("zh_CN")?;
        app.wait_for("en_US")?;
        app.wait_for("Title")?;
        app.wait_for("标题")?;
        app.wait_for("缺少翻译")?;

        app.type_text("id:resource-table.filter", "unmatched-query")?;
        app.wait_for("没有匹配的资源。")?;
        app.clear("id:resource-table.filter")?;
        app.wait_for("Title")?;
        // Edit missing en_US cell via button and save.
        app.press("缺少翻译")?;
        let input = "id:resource-table.edit:title:en_US";
        app.wait_for(input)?;
        assert!(app.screen().layout(input)?.unwrap().bounds.size.width >= px(112.));
        assert!(!app.screen().enabled("id:resource-table.refresh")?);
        app.type_text(input, "discard")?;
        app.press_key("escape")?;
        app.wait_for_gone(input, std::time::Duration::from_secs(1))?;
        assert!(writes.lock().unwrap().is_empty());
        app.press("缺少翻译")?;
        app.wait_for(input)?;
        app.type_text(input, "US title")?;
        app.press("id:resource-table.save:title:en_US")?;
        // The base-language Title is visible even before a write completes.
        app.wait_for_gone(
            "id:resource-table.edit:title:en_US",
            std::time::Duration::from_secs(3),
        )?;
        app.wait_for("US title")?;
        {
            let edits = writes.lock().unwrap();
            let last = edits.last().expect("save should call upsert_resource");
            assert_eq!(last.qualifier, "en_US");
            assert_eq!(last.kind, "string");
            assert_eq!(last.name, "title");
            assert_eq!(last.value, "US title");
        }
        let trash = "id:resource-table.delete:title:en_US";
        app.press(trash)?;
        app.wait_for("id:resource-table.confirm-delete")?;
        assert!(deletes.lock().unwrap().is_empty());
        app.press_key("escape")?;
        app.wait_for_gone(
            "id:resource-table.confirm-delete",
            std::time::Duration::from_secs(1),
        )?;
        assert!(deletes.lock().unwrap().is_empty());
        app.press(trash)?;
        app.wait_for("id:resource-table.confirm-delete")?;
        app.press("id:resource-table.confirm-delete")?;
        app.wait_for("缺少翻译")?;
        let removed = deletes.lock().unwrap().clone();
        assert_eq!(removed.len(), 1);
        assert_eq!(removed[0].expected.as_deref(), Some("US title"));
        assert_eq!(removed[0].qualifier, "en_US");
        assert_eq!(removed[0].name, "title");
        app.wait_for("标题")?;
        app.press("id:resource-table.type:integer")?;
        app.wait_for("当前资源目录没有可显示的条目。")?;
        app.press("id:resource-table.new-key")?;
        app.type_text("id:resource-table.new-name", "abandoned")?;
        assert!(!app.screen().enabled("id:resource-table.type:string")?);
        app.press_key("escape")?;
        app.wait_for_gone(
            "id:resource-table.new-name",
            std::time::Duration::from_secs(1),
        )?;
        app.press("id:resource-table.new-column")?;
        app.type_text("id:resource-table.new-name", "dark")?;
        app.press("id:resource-table.create")?;
        app.wait_for("dark")?;
        app.press("id:resource-table.new-key")?;
        app.type_text("id:resource-table.new-name", "count")?;
        app.type_text("id:resource-table.new-value", "17")?;
        app.press("id:resource-table.create")?;
        app.wait_for_gone(
            "id:resource-table.new-value",
            std::time::Duration::from_secs(3),
        )?;
        {
            let edits = writes.lock().unwrap();
            assert_eq!(edits.len(), 2);
            assert_eq!(edits[1].kind, "integer");
            assert_eq!(edits[1].qualifier, "base");
            assert_eq!(edits[1].name, "count");
            assert_eq!(edits[1].value, "17");
            assert_eq!(edits[1].expected, None);
        }
        app.press_key("escape")?;
        app.wait_for_gone(
            "id:resource-table.filter",
            std::time::Duration::from_secs(1),
        )?;
        Ok(())
    }
}
