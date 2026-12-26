use super::*;
use crate::{
    controls::{button, lucide_icon, primary_button, scope_chip, secondary_button, text_field},
    i18n::tr_string,
};
use nsh_base::{DataTableClasses, DataTableColumn, DataTableRows, data_table};

fn basename(path: &str) -> String {
    path.rsplit('/').next().unwrap_or_default().to_owned()
}
fn node(
    label: String,
    icon: Lucide,
    indent: f32,
    active: bool,
    click: impl Fn() + 'static,
) -> impl IntoElement {
    button()
        .w_full()
        .h(px(25.))
        .pl(px(indent))
        .gap_1()
        .items_center()
        .flex_row()
        .rounded(px(3.))
        .bg(move || if active { theme().accent } else { theme().card })
        .hover(|s| s.bg(|| theme().muted))
        .on_press(click)
        .disabled(busy)
        .child(lucide_icon(icon, 14., || color(theme().muted_foreground)))
        .child(
            text(label)
                .flex_1()
                .min_w(px(0.))
                .truncate()
                .text_size(px(12.))
                .text_color(|| theme().foreground),
        )
}

pub(super) fn tree() -> impl IntoElement {
    let structure = computed(|| {
        state().with(|s| {
            (
                s.connection.as_ref().map(|v| v.files().to_vec()),
                s.path.clone(),
                s.database.as_ref().map(|db| db.tables().to_vec()),
                s.table.clone(),
            )
        })
    });
    view()
        .size_full()
        .test_id("sandbox.tree")
        .min_w(px(0.))
        .flex_col()
        .child(
            row().px_2().h(px(32.)).child(
                text(tr("sandbox.databases"))
                    .text_size(px(13.))
                    .font_weight(FontWeight::SEMIBOLD),
            ),
        )
        .child(
            row()
                .px_1()
                .pb_1()
                .flex_wrap()
                .child(
                    icon_button(Lucide::RefreshCw, tr("sandbox.refresh"), || false, connect)
                        .disabled(|| busy() || !connected()),
                )
                .child(
                    secondary_icon_button(Lucide::FilePlus, tr("sandbox.query"), || {
                        state().update(State::add_query)
                    })
                    .disabled(busy),
                ),
        )
        .child(
            scroll()
                .flex_1()
                .w_full()
                .min_h(px(0.))
                .child(dynamic(move || {
                    let (files, current, schema, table) = structure.get();
                    let mut tree = view().w_full().flex_col().px_1();
                    let Some(files) = files else {
                        return tree;
                    };
                    if files.is_empty() {
                        return tree.child(text(tr("sandbox.empty")).text_size(px(12.)));
                    }
                    let mut section = false;
                    for file in &files {
                        if file.preferences && !section {
                            section = true;
                            tree = tree.child(
                                text(tr("sandbox.preferences"))
                                    .text_size(px(12.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .py_1(),
                            );
                        }
                        let path = file.path.clone();
                        let prefs = file.preferences;
                        let active = current == path;
                        let icon = if prefs {
                            Lucide::ListTree
                        } else {
                            Lucide::Database
                        };
                        let label = if files.iter().any(|other| {
                            other.path != path && basename(&other.path) == basename(&path)
                        }) {
                            path.trim_start_matches("data/storage/").to_string()
                        } else {
                            basename(&path)
                        };
                        tree = tree.child(node(label, icon, 3., active, move || {
                            open(path.clone(), prefs, false)
                        }));
                        if active && let Some(tables) = &schema {
                            for t in tables {
                                let name = t.name.clone();
                                let selected = table.as_ref() == Some(&name);
                                tree = tree.child(node(
                                    name.clone(),
                                    Lucide::Columns2,
                                    14.,
                                    selected,
                                    move || execute(table_query(&name), 0, Some(name.clone())),
                                ));
                                if selected {
                                    for (name, ty) in &t.columns {
                                        tree = tree.child(
                                            text(format!("{name}  {ty}"))
                                                .pl(px(27.))
                                                .h(px(21.))
                                                .truncate()
                                                .text_size(px(11.))
                                                .text_color(|| theme().muted_foreground),
                                        );
                                    }
                                }
                            }
                        }
                    }
                    tree
                })),
        )
}

fn tabs() -> impl IntoElement {
    let numbers =
        computed(|| state().with(|s| s.queries.iter().map(|q| q.number).collect::<Vec<_>>()));
    scroll()
        .horizontal()
        .h(px(35.))
        .w_full()
        .flex_shrink_0()
        .border_b_1()
        .border_color(|| theme().border)
        .child(dynamic(move || {
            let mut tabs = row().px_1().h_full();
            for (i, number) in numbers.get().into_iter().enumerate() {
                let label = if i == 0 {
                    tr("sandbox.data")()
                } else {
                    format!("{} {}", tr("sandbox.editor")(), number).into()
                };
                tabs = tabs.child(
                    scope_chip(
                        label,
                        move || state().with(|s| s.active == i),
                        move || state().update(|s| s.select(i)),
                    )
                    .disabled(busy),
                );
                if i > 0 {
                    tabs = tabs.child(
                        icon_button(
                            Lucide::X,
                            tr("sandbox.close"),
                            || false,
                            move || state().update(|s| s.close(i)),
                        )
                        .disabled(busy),
                    );
                }
            }
            tabs
        }))
}

fn editor() -> impl IntoElement {
    let databases = computed(|| {
        state().with(|s| {
            s.connection.as_ref().map(|session| {
                session
                    .files()
                    .iter()
                    .filter(|f| !f.preferences)
                    .map(|f| f.path.clone())
                    .collect::<Vec<_>>()
            })
        })
    });
    view()
        .w_full()
        .flex_col()
        .flex_shrink_0()
        .p_1()
        .gap_1()
        .border_b_1()
        .border_color(|| theme().border)
        .child(
            row()
                .child(text(tr("sandbox.database")).text_size(px(12.)))
                .child(dynamic(move || {
                    let mut options = Vec::new();
                    if let Some(files) = databases.get() {
                        for path in files {
                            options.push(
                                menu_action(basename(&path), move || {
                                    open(path.clone(), false, false)
                                })
                                .into_element(),
                            );
                        }
                    }
                    let empty = options.is_empty();
                    view()
                        .min_w(px(0.))
                        .test_id("sandbox.database")
                        .disabled(move || empty || busy())
                        .style_when(move || empty || busy(), |s| s.opacity(0.45))
                        .child(config_menu(
                            Lucide::Database,
                            || {
                                state().with(|s| {
                                    if s.database.is_some() {
                                        basename(&s.path).into()
                                    } else {
                                        tr("sandbox.choose")()
                                    }
                                })
                            },
                            || px(140.),
                            options,
                        ))
                })),
        )
        .child(
            text_field()
                .test_id("sandbox.sql")
                .w_full()
                .h(px(94.))
                .multiline(true)
                .max_length(65536)
                .placeholder(tr_string("sandbox.hint"))
                .value(|| state().with(|s| s.current().sql.clone()))
                .on_change(|v: &str| state().update(|s| s.current_mut().sql = v.to_owned())),
        )
        .child(
            row()
                .child(primary_button(tr("sandbox.run"), run).disabled(|| {
                    busy()
                        || state()
                            .with(|s| s.database.is_none() || s.current().sql.trim().is_empty())
                }))
                .child(
                    secondary_button(tr("sandbox.clear"), || {
                        state().update(|s| {
                            let q = s.current_mut();
                            *q = Query {
                                number: q.number,
                                ..Default::default()
                            };
                            s.error.clear();
                            s.selected_cell = None;
                        })
                    })
                    .disabled(busy),
                ),
        )
}

pub(super) fn confirm() -> impl IntoElement {
    let label = state().with_untracked(|s| match &s.pending {
        Some(Pending::Database(DatabaseChange::Statement(sql))) => sql.clone(),
        Some(Pending::Database(DatabaseChange::Cell {
            table,
            row,
            column,
            value,
        })) => format!("{table} [{}, {}] → {value}", row + 1, column + 1),
        Some(Pending::Delete(item)) => format!("{} · {}", tr("sandbox.delete")(), item.key),
        None => String::new(),
    });
    view()
        .w_full()
        .flex_col()
        .p_1()
        .child(text(tr("sandbox.confirm")).text_size(px(12.)))
        .child(
            scroll()
                .max_h(px(75.))
                .child(text(label).text_size(px(12.))),
        )
        .child(
            row()
                .child(primary_button(tr("sandbox.save"), commit).test_id("sandbox.confirm"))
                .child(secondary_button(tr("sandbox.cancel"), || {
                    state().update(|s| s.pending = None)
                })),
        )
}

fn pager() -> impl IntoElement {
    let locked = || busy() || state().with(|s| !s.can_paginate());
    let sizes: Vec<AnyElement> = [20, 50, 100]
        .into_iter()
        .map(|n| {
            menu_action(n.to_string(), move || {
                if locked() {
                    return;
                }
                state().update(|s| s.current_mut().page_size = Some(n));
                navigate(0);
            })
            .into_element()
        })
        .collect();
    let back = move || locked() || state().with(|s| s.current().page == 0);
    let next = move || locked() || state().with(|s| s.current().page + 1 >= s.page_count());
    row()
        .w_full()
        .flex_wrap()
        .p_1()
        .child(
            icon_button(
                Lucide::RefreshCw,
                tr("sandbox.reload"),
                || false,
                || open(state().get_untracked().path, false, true),
            )
            .disabled(|| busy() || state().with(|s| s.database.is_none())),
        )
        .child(
            sizes.into_iter().fold(
                crate::controls::popup_menu().trigger(
                    row()
                        .test_id("sandbox.page_size")
                        .role(AccessibilityRole::Button)
                        .accessible(true)
                        .label(tr("sandbox.perpage"))
                        .focusable(true)
                        .disabled(locked)
                        .style_when(locked, |s| s.opacity(0.45))
                        .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
                        .h(px(25.))
                        .px_1()
                        .rounded(px(3.))
                        .hover(|s| s.bg(|| theme().accent))
                        .child(
                            text(|| state().with(|s| s.current().limit().to_string()))
                                .text_size(px(12.)),
                        )
                        .child(lucide_icon(Lucide::ChevronDown, 12., || {
                            color(theme().muted_foreground)
                        })),
                ),
                |menu, item| menu.child(item),
            ),
        )
        .child(text(tr("sandbox.perpage")).text_size(px(11.)))
        .child(
            icon_button(
                Lucide::ChevronsLeft,
                tr("sandbox.first"),
                || false,
                || navigate(0),
            )
            .disabled(back),
        )
        .child(
            icon_button(
                Lucide::ChevronLeft,
                tr("sandbox.prev"),
                || false,
                || navigate(state().get_untracked().current().page.saturating_sub(1)),
            )
            .disabled(back),
        )
        .child(
            text(|| {
                state().with(|s| {
                    format!(
                        "{} / {}",
                        (s.current().page + 1).min(s.page_count()),
                        s.page_count()
                    )
                })
            })
            .text_size(px(12.)),
        )
        .child(
            icon_button(
                Lucide::ChevronRight,
                tr("sandbox.next"),
                || false,
                || navigate(state().get_untracked().current().page + 1),
            )
            .disabled(next),
        )
        .child(
            icon_button(
                Lucide::ChevronsRight,
                tr("sandbox.last"),
                || false,
                || navigate(state().get_untracked().page_count().saturating_sub(1)),
            )
            .disabled(next),
        )
}

fn table_columns(data: &SandboxQueryResult) -> Vec<DataTableColumn> {
    data.columns
        .iter()
        .enumerate()
        .map(|(i, label)| {
            let len = data
                .rows
                .iter()
                .map(|row| row[i].chars().count())
                .max()
                .unwrap_or_default()
                .max(label.chars().count());
            let mut column = DataTableColumn::default();
            // SQL joins may return the same label for different columns.
            column.key = format!("col-{i}").into();
            column.title = Some(label.clone().into());
            column.width = Some(px((len as f32 * 8. + 24.).clamp(68., 240.)));
            column.min_width = Some(px(48.));
            column
        })
        .collect()
}

fn table_rows(data: &SandboxQueryResult) -> DataTableRows {
    let mut rows = DataTableRows::new(data.rows.len());
    for i in 0..data.columns.len() {
        rows = rows.texts(&format!("col-{i}"), data.rows.iter().map(|row| &row[i]));
    }
    rows
}

fn show_schema() {
    const SQL: &str = "SELECT type, name, tbl_name, sql FROM sqlite_schema \
                       WHERE type IN ('table','index','view') ORDER BY tbl_name, type DESC";
    state().update(|s| {
        s.add_query();
        s.current_mut().sql = SQL.to_owned();
    });
    execute(SQL.to_owned(), 0, None);
}

fn toggle_live() {
    state().update(|s| {
        s.live = !s.live;
        s.selected_cell = None;
    });
}

fn query_actions() -> impl IntoElement {
    let empty = || busy() || state().with(|s| s.current().executed.is_empty());
    row()
        .px_1()
        .flex_wrap()
        .child(
            scope_chip(tr("sandbox.live"), || state().with(|s| s.live), toggle_live)
                .disabled(empty),
        )
        .child(secondary_button(tr("sandbox.ddl"), show_schema).disabled(busy))
        .child(secondary_button("CSV", || export(false)).disabled(empty))
        .child(secondary_button("JSON", || export(true)).disabled(empty))
}

fn grid() -> impl IntoElement {
    let content = computed(|| state().with(|s| s.current().result.clone()));
    let mut classes = DataTableClasses::default();
    classes.header = Some("bg-muted".into());
    classes.header_cell = Some("px-1 border-b border-border text-foreground".into());
    classes.cell = Some("px-1 border-r border-b border-border text-foreground".into());
    classes.cell_selected = Some("bg-accent".into());
    classes.header_cell_selected = Some("bg-accent".into());
    classes.resize_handle = Some("bg-border group-hover:bg-primary group-active:bg-primary".into());
    view()
        .flex_1()
        .w_full()
        .min_h(px(0.))
        .flex_col()
        .child(pager())
        .child(when(
            || state().with(|s| s.database.is_some()),
            query_actions,
        ))
        .child(
            data_table()
                .flex_1()
                .w_full()
                .min_h(px(0.))
                .accessibility_label(tr("sandbox.data"))
                .classes(classes)
                .row_height(px(24.))
                .font_size(px(12.))
                .resizable_columns(true)
                .movable_columns(false)
                .cell_selectable(true)
                .row_selectable(false)
                .row_header(Some(false))
                .columns(move || table_columns(&content.get()))
                .data(move || table_rows(&content.get()))
                .selection(|| state().with(|s| Some(s.selected_cell.unwrap_or_default())))
                .on_selection_change(|selection: &Option<DataTableSelection>| {
                    if !busy() {
                        select_cell(*selection);
                    }
                }),
        )
        .child(when(
            || state().with(|s| s.selected_cell.is_some()),
            || {
                view()
                    .w_full()
                    .flex_col()
                    .child(when(
                        || {
                            state().with(|s| {
                                s.cell_detail
                                    .as_ref()
                                    .is_some_and(|d| d.truncated || d.offset > 0)
                            })
                        },
                        || {
                            row()
                                .px_1()
                                .items_center()
                                .child(
                                    text(|| {
                                        state().with(|s| {
                                            if let Some(d) = &s.cell_detail {
                                                let end = d.offset.saturating_add(d.text.len());
                                                format!(
                                                    "{} {}–{} / {}",
                                                    tr("sandbox.range")(),
                                                    d.offset,
                                                    end,
                                                    d.total_bytes
                                                )
                                            } else {
                                                String::new()
                                            }
                                        })
                                    })
                                    .test_id("sandbox.value.range")
                                    .text_size(px(11.))
                                    .text_color(|| theme().muted_foreground)
                                    .flex_1(),
                                )
                                .child(
                                    icon_button(
                                        Lucide::ChevronLeft,
                                        tr("sandbox.prev"),
                                        || false,
                                        || page_cell_detail(false),
                                    )
                                    .disabled(|| {
                                        state().with(|s| {
                                            s.cell_detail.as_ref().is_none_or(|d| d.offset == 0)
                                        })
                                    }),
                                )
                                .child(
                                    icon_button(
                                        Lucide::ChevronRight,
                                        tr("sandbox.next"),
                                        || false,
                                        || page_cell_detail(true),
                                    )
                                    .disabled(|| {
                                        state().with(|s| {
                                            s.cell_detail.as_ref().is_none_or(|d| !d.truncated)
                                        })
                                    }),
                                )
                        },
                    ))
                    .child(
                        row()
                            .px_1()
                            .child(
                                scroll().max_h(px(160.)).flex_1().child(
                                    text(|| state().with(State::detail_text))
                                        .test_id("sandbox.value")
                                        .text_size(px(12.)),
                                ),
                            )
                            .child(icon_button(
                                Lucide::X,
                                tr("sandbox.close"),
                                || false,
                                || {
                                    state().update(|s| {
                                        s.selected_cell = None;
                                        s.cell_detail = None;
                                    })
                                },
                            )),
                    )
            },
        ))
        .child(cell_editor())
        .child(
            text(|| {
                format!(
                    "{}  {}",
                    tr("sandbox.total")(),
                    state().with(|s| s.current().result.total)
                )
            })
            .text_size(px(12.))
            .p_2(),
        )
}

fn cell_editor() -> impl IntoElement {
    let selected = computed(|| {
        state().with(|s| {
            let table = s.table.clone()?;
            if s.active != 0 || s.current().executed != table_query(&table) {
                return None;
            }
            let cell = s.selected_cell?;
            let row = s.current().page * s.current().limit() + cell.row? as usize;
            let value = s.selected_value()?;
            if value.ends_with('…') || value.starts_with("BLOB (") {
                return None;
            }
            Some((table, row, cell.column? as usize, value.to_owned()))
        })
    });
    dynamic(move || {
        let mut form = row().px_1();
        if let Some((table, row, column, value)) = selected.get() {
            let draft = signal(value.clone());
            form = form
                .child(
                    text_field()
                        .test_id("sandbox.cell")
                        .flex_1()
                        .value(move || draft.get())
                        .on_change(move |v: &str| draft.set(v.to_owned()))
                        .readonly(busy),
                )
                .child(
                    primary_button(tr("sandbox.save"), move || {
                        state().update(|s| {
                            s.pending = Some(Pending::Database(DatabaseChange::Cell {
                                table: table.clone(),
                                row,
                                column,
                                value: draft.get_untracked(),
                            }))
                        });
                    })
                    .disabled(move || busy() || draft.get() == value),
                );
        }
        form
    })
}

fn add_preference() -> impl IntoElement {
    let key = signal(String::new());
    let value = signal(String::new());
    let kind = signal("string");
    let options = [
        "string",
        "int",
        "long",
        "bool",
        "float",
        "double",
        "string-array",
        "bool-array",
        "double-array",
    ]
    .into_iter()
    .map(move |name| menu_action(name, move || kind.set(name)).into_element())
    .collect();
    view()
        .flex_col()
        .w_full()
        .gap_1()
        .child(
            row()
                .child(
                    text_field()
                        .flex_1()
                        .test_id("sandbox.new_key")
                        .placeholder(tr_string("sandbox.key"))
                        .value(move || key.get())
                        .on_change(move |v: &str| key.set(v.to_owned())),
                )
                .child(config_menu(
                    Lucide::List,
                    move || kind.get().into(),
                    || px(118.),
                    options,
                )),
        )
        .child(
            text_field()
                .w_full()
                .test_id("sandbox.new_value")
                .placeholder(tr_string("sandbox.value_hint"))
                .value(move || value.get())
                .on_change(move |v: &str| value.set(v.to_owned())),
        )
        .child(
            row()
                .flex_wrap()
                .child(
                    primary_button(tr("sandbox.save"), move || {
                        change_preference(PreferenceChange::Insert(PreferencesEntry {
                            key: key.get_untracked(),
                            kind: kind.get_untracked().into(),
                            value: value.get_untracked(),
                            editable: true,
                        }))
                    })
                    .disabled(move || busy() || key.get().is_empty()),
                )
                .child(
                    secondary_button(tr("sandbox.cancel"), || {
                        state().update(|s| s.adding = false)
                    })
                    .disabled(busy),
                ),
        )
}

fn prefs() -> impl IntoElement {
    let entries = computed(|| state().with(|s| s.prefs.clone()));
    // Busy and error notifications must not replace the input's owner. The
    // draft lasts until the selected preference changes or saving succeeds.
    let selected = computed(|| state().with(|s| s.prefs.get(s.edit?).cloned()));
    view()
        .flex_1()
        .w_full()
        .min_h(px(0.))
        .flex_col()
        .p_1()
        .gap_1()
        .child(
            row()
                .child(text(tr("sandbox.preferences")).text_size(px(13.)))
                .child(
                    icon_button(
                        Lucide::Plus,
                        tr("sandbox.add"),
                        || false,
                        || {
                            state().update(|s| {
                                s.adding = true;
                                s.edit = None;
                            })
                        },
                    )
                    .disabled(busy),
                )
                .child(
                    icon_button(
                        Lucide::RefreshCw,
                        tr("sandbox.refresh"),
                        || false,
                        || open(state().get_untracked().path, true, false),
                    )
                    .disabled(busy),
                ),
        )
        .child(
            scroll()
                .flex_1()
                .min_h(px(0.))
                .w_full()
                .child(dynamic(move || {
                    let mut list = view().w_full().flex_col();
                    for (i, item) in entries.get().into_iter().enumerate() {
                        list = list.child(
                            button()
                                .w_full()
                                .flex_col()
                                .px_2()
                                .py_1()
                                .border_b_1()
                                .border_color(|| theme().border)
                                .hover(|s| s.bg(|| theme().accent))
                                .disabled(busy)
                                .on_press(move || {
                                    state().update(|s| {
                                        s.adding = false;
                                        s.edit = Some(i);
                                        s.error.clear();
                                    })
                                })
                                .child(
                                    text(format!("{}  ·  {}", item.key, item.kind))
                                        .text_size(px(12.))
                                        .text_color(|| theme().muted_foreground),
                                )
                                .child(
                                    text(item.value)
                                        .w_full()
                                        .truncate()
                                        .text_size(px(13.))
                                        .text_color(|| theme().foreground),
                                ),
                        );
                    }
                    list
                })),
        )
        .child(when(|| state().with(|s| s.adding), add_preference))
        .child(dynamic(move || {
            let mut form = view().w_full().flex_col().gap_1();
            if let Some(entry) = selected.get() {
                let editable = entry.editable;
                let original = entry.clone();
                let draft = signal(entry.value);
                let cancel = || {
                    if !busy() {
                        state().update(|s| {
                            s.edit = None;
                            s.error.clear();
                        });
                    }
                };
                let commit = move || {
                    if editable && !busy() {
                        save(draft.get_untracked());
                    }
                };
                let field = element_ref();
                let focused = signal(false);
                field.on_focus_in(move || focused.set(true));
                field.on_focus_out(move || focused.set(false));
                effect(move || {
                    if focused.get() && !crate::modals::is_open() {
                        // Handle Return before the single-line input can blur.
                        // A rejected write keeps the same draft and focus.
                        let opts = nsh_core::element::KeyOptions {
                            when: nsh_core::keymap::When::Always,
                            over_focused: nsh_core::keymap::OverFocused::Always,
                            ..Default::default()
                        };
                        nsh_core::element::on_key_with("escape", opts, move |_| cancel());
                        nsh_core::element::on_key_with("enter", opts, move |_| commit());
                    }
                });
                form = form.child(text(entry.key).text_size(px(12.))).child(
                    text_field()
                        .test_id("sandbox.pref")
                        .element_ref(&field)
                        .auto_focus(true)
                        .w_full()
                        .value(move || draft.get())
                        .on_change(move |v: &str| draft.set(v.to_owned()))
                        .readonly(move || !editable || busy()),
                );
                if !editable {
                    form = form.child(
                        text(tr("sandbox.readonly"))
                            .text_size(px(12.))
                            .text_color(|| theme().muted_foreground),
                    );
                }
                form = form.child(
                    row()
                        .flex_wrap()
                        .child(
                            primary_button(tr("sandbox.save"), commit)
                                .test_id("sandbox.save")
                                .disabled(move || !editable || busy()),
                        )
                        .child(secondary_button(tr("sandbox.cancel"), cancel).disabled(busy))
                        .child(
                            secondary_button(tr("sandbox.delete"), move || {
                                state()
                                    .update(|s| s.pending = Some(Pending::Delete(original.clone())))
                            })
                            .disabled(move || busy() || !editable),
                        ),
                );
            }
            form
        }))
}

pub(super) fn workspace() -> impl IntoElement {
    view()
        .size_full()
        .min_w(px(0.))
        .flex_col()
        .child(tabs())
        .child(when(|| state().with(|s| s.active > 0), editor))
        .child(
            when(
                || state().with(|s| s.active == 0 && s.database.is_none() && !s.path.is_empty()),
                prefs,
            )
            .otherwise(grid),
        )
}

#[cfg(test)]
mod tests {
    use super::*;
    use nsh_testing::Headless;

    struct RejectWrite;

    impl AppInspection for RejectWrite {
        fn files(&self) -> &[open_deveco_core::SandboxFile] {
            &[]
        }
        fn database(&self, _: &str) -> CoreResult<Arc<dyn SandboxDatabase>> {
            unreachable!()
        }
        fn preferences(&self, _: &str) -> CoreResult<Vec<PreferencesEntry>> {
            unreachable!()
        }
        fn set_preference(
            &self,
            _: &str,
            _: &PreferencesEntry,
            value: &str,
        ) -> CoreResult<Vec<PreferencesEntry>> {
            Err(open_deveco_core::CoreError::InvalidInput(format!(
                "Rejected {value}"
            )))
        }
    }

    #[component]
    fn PreferencesHost() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        state().update(|s| {
            s.connection = Some(Arc::new(RejectWrite));
            s.path = "prefs".into();
            s.prefs = [("Editable", true), ("Locked", false)]
                .into_iter()
                .map(|(key, editable)| PreferencesEntry {
                    key: key.into(),
                    kind: "string".into(),
                    value: "old".into(),
                    editable,
                })
                .collect();
        });
        view()
            .size_full()
            .flex_col()
            .child(text(|| {
                state().with(|s| {
                    if s.error.contains("Rejected new") {
                        "Failed"
                    } else {
                        ""
                    }
                })
            }))
            .child(prefs())
    }

    #[test]
    fn preference_draft_survives_a_failed_save_and_escape_cancels() -> Result<(), String> {
        let mut app = Headless::start(nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<
            PreferencesHost,
        >()))
        .unwrap();
        app.wait_for("Editable  ·  string")?;
        app.press("Editable  ·  string")?;
        app.clear("id:sandbox.pref")?;
        app.type_text("id:sandbox.pref", "new")?;
        app.press_key("enter")?;
        app.wait_for("Failed")?;
        assert_eq!(app.screen().input_text("id:sandbox.pref")?, Some("new"));

        app.press_key("escape")?;
        app.wait_for_gone("id:sandbox.pref", std::time::Duration::from_secs(1))?;
        app.press("Locked  ·  string")?;
        app.wait_for("This preference is read-only.")?;
        assert!(!app.screen().enabled("id:sandbox.save")?);
        Ok(())
    }

    #[component]
    fn ResultGrid() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        state().update(|s| {
            s.current_mut().result = Arc::new(SandboxQueryResult {
                columns: vec!["id".into(), "id".into()],
                rows: vec![vec!["left".into(), "right".into()]],
                total: 1,
            });
        });
        view().size_full().flex_col().child(grid())
    }

    #[test]
    fn duplicate_sql_columns_resize_and_select_independently() -> Result<(), String> {
        let mut app = Headless::start(nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<
            ResultGrid,
        >()))
        .unwrap();
        app.wait_for("text:right")?;
        let divider = "id:resize:col-0";
        app.wait_for(divider)?;
        let initial = app.screen().layout(divider)?.unwrap().bounds.origin.x;
        app.drag(
            divider,
            nsh_core::geometry::point(px(40.), px(0.)),
            Default::default(),
        )?;
        assert!(app.screen().layout(divider)?.unwrap().bounds.origin.x > initial);
        app.press("text:right")?;
        app.wait_for("id:sandbox.value")?;
        assert_eq!(app.screen().count("text:right")?, 2);
        app.press("text:left")?;
        assert_eq!(app.screen().count("text:left")?, 2);
        Ok(())
    }
}
