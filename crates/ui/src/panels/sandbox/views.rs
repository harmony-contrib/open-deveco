use super::*;
use crate::{
    controls::{lucide_icon, primary_button, scope_chip, secondary_button, text_field},
    i18n::tr_string,
};
use nsh_base::{DataTableClasses, DataTableColumn, DataTableRows, button, data_table};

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
        .child(scroll().flex_1().w_full().min_h(px(0.)).child(dynamic(|| {
            let s = state().get();
            let mut tree = view().w_full().flex_col().px_1();
            let Some(session) = s.connection else {
                return tree;
            };
            if session.files().is_empty() {
                return tree.child(text(tr("sandbox.empty")).text_size(px(12.)));
            }
            let mut section = false;
            for file in session.files() {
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
                let active = s.path == path;
                let icon = if prefs {
                    Lucide::ListTree
                } else {
                    Lucide::Database
                };
                let label = if session
                    .files()
                    .iter()
                    .any(|other| other.path != path && basename(&other.path) == basename(&path))
                {
                    path.trim_start_matches("data/storage/").to_string()
                } else {
                    basename(&path)
                };
                tree = tree.child(node(label, icon, 3., active, move || {
                    open(path.clone(), prefs, false)
                }));
                if active && let Some(db) = &s.database {
                    for t in db.tables() {
                        let name = t.name.clone();
                        let selected = s.table.as_ref() == Some(&name);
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
        })))
}

fn tabs() -> impl IntoElement {
    scroll()
        .horizontal()
        .h(px(35.))
        .w_full()
        .flex_shrink_0()
        .border_b_1()
        .border_color(|| theme().border)
        .child(dynamic(|| {
            let mut tabs = row().px_1().h_full();
            for (i, q) in state().get().queries.iter().enumerate() {
                let label = if i == 0 {
                    tr("sandbox.data")()
                } else {
                    format!("{} {}", tr("sandbox.editor")(), q.number).into()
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
                .child(dynamic(|| {
                    let mut options = Vec::new();
                    if let Some(session) = state().get().connection {
                        for file in session.files().iter().filter(|f| !f.preferences) {
                            let path = file.path.clone();
                            options.push(
                                menu_action(basename(&path), move || {
                                    open(path.clone(), false, false)
                                })
                                .into_element(),
                            );
                        }
                    }
                    config_menu(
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
                    )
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
                .child(
                    primary_button(tr("sandbox.run"), || {
                        execute(state().get_untracked().current().sql.clone(), 0, None)
                    })
                    .disabled(|| {
                        busy()
                            || state()
                                .with(|s| s.database.is_none() || s.current().sql.trim().is_empty())
                    }),
                )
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

fn pager() -> impl IntoElement {
    let sizes: Vec<AnyElement> = [20, 50, 100]
        .into_iter()
        .map(|n| {
            menu_action(n.to_string(), move || {
                if busy() {
                    return;
                }
                state().update(|s| s.current_mut().page_size = Some(n));
                navigate(0);
            })
            .into_element()
        })
        .collect();
    let back = || busy() || state().with(|s| s.current().page == 0);
    let next = || busy() || state().with(|s| s.current().page + 1 >= s.page_count());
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
                    state().update(|s| s.selected_cell = *selection);
                }),
        )
        .child(when(
            || state().with(|s| s.selected_cell.is_some()),
            || {
                row()
                    .px_1()
                    .child(
                        scroll().max_h(px(80.)).flex_1().child(
                            text(|| {
                                state().with(|s| s.selected_value().unwrap_or_default().to_owned())
                            })
                            .test_id("sandbox.value")
                            .text_size(px(12.)),
                        ),
                    )
                    .child(icon_button(
                        Lucide::X,
                        tr("sandbox.close"),
                        || false,
                        || state().update(|s| s.selected_cell = None),
                    ))
            },
        ))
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

fn prefs() -> impl IntoElement {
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
                        Lucide::RefreshCw,
                        tr("sandbox.refresh"),
                        || false,
                        || open(state().get_untracked().path, true, false),
                    )
                    .disabled(busy),
                ),
        )
        .child(scroll().flex_1().min_h(px(0.)).w_full().child(dynamic(|| {
            let mut list = view().w_full().flex_col();
            for (i, item) in state().get().prefs.into_iter().enumerate() {
                list = list.child(
                    button()
                        .w_full()
                        .flex_col()
                        .px_2()
                        .py_1()
                        .border_b_1()
                        .border_color(|| theme().border)
                        .hover(|s| s.bg(|| theme().accent))
                        .on_press(move || state().update(|s| s.edit = Some(i)))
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
        })))
        .child(dynamic(|| {
            let mut form = view().w_full().flex_col().gap_1();
            if let Some(entry) = state().with(|s| s.prefs.get(s.edit?).cloned()) {
                let editable = entry.editable;
                let draft = signal(entry.value);
                form = form
                    .child(text(entry.key).text_size(px(12.)))
                    .child(
                        text_field()
                            .test_id("sandbox.pref")
                            .w_full()
                            .value(move || draft.get())
                            .on_change(move |v: &str| draft.set(v.to_owned()))
                            .disabled(move || !editable || busy()),
                    )
                    .child(
                        row()
                            .child(
                                primary_button(tr("sandbox.save"), move || {
                                    save(draft.get_untracked())
                                })
                                .disabled(move || !editable || busy()),
                            )
                            .child(secondary_button(tr("sandbox.cancel"), || {
                                state().update(|s| s.edit = None)
                            })),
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
