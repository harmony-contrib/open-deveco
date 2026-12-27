//! Database Inspector. All remote access and SQL execute on background workers.
mod views;
use crate::{
    controls::{config_menu, icon_button, menu_action, secondary_icon_button, tool_title},
    i18n::tr,
    icons::Lucide,
    plugins::background_task,
    services::app_services,
    store,
};
use nsh_base::{DataTableSelection, h_resizable, resizable_panel, theme};
use nsh_core::prelude::*;
use open_deveco_core::{
    AppInspection, CoreResult, DatabaseChange, PreferenceChange, PreferencesEntry, SandboxCellText,
    SandboxDatabase, SandboxQueryResult,
};
use std::sync::Arc;

const DETAIL_PAGE_BYTES: usize = 65_536;

#[derive(Default, Clone)]
struct Query {
    number: usize,
    sql: String,
    executed: String,
    page: usize,
    page_size: Option<usize>,
    result: Arc<SandboxQueryResult>,
}

impl Query {
    fn limit(&self) -> usize {
        self.page_size.unwrap_or(20)
    }
}
#[derive(Clone)]
enum Pending {
    Database(DatabaseChange),
    Delete(PreferencesEntry),
}
#[derive(Clone)]
struct State {
    pending: Option<Pending>,
    live: bool,
    adding: bool,
    generation: u64,
    target: Option<(std::path::PathBuf, Option<String>, String)>,
    bundle: String,
    apps: Vec<String>,
    busy: bool,
    error: String,
    connection: Option<Arc<dyn AppInspection>>,
    path: String,
    database: Option<Arc<dyn SandboxDatabase>>,
    table: Option<String>,
    prefs: Vec<PreferencesEntry>,
    edit: Option<usize>,
    queries: Vec<Query>,
    active: usize,
    next: usize,

    selected_cell: Option<DataTableSelection>,
    cell_detail: Option<SandboxCellText>,
}
impl Default for State {
    fn default() -> Self {
        Self {
            pending: None,
            adding: false,
            live: false,
            generation: 0,
            target: None,
            bundle: String::new(),
            apps: vec![],
            busy: false,
            error: String::new(),
            connection: None,
            path: String::new(),
            database: None,
            table: None,
            prefs: vec![],
            edit: None,
            queries: vec![Query::default()],
            active: 0,
            next: 1,

            selected_cell: None,
            cell_detail: None,
        }
    }
}

impl State {
    fn disconnect(&mut self) {
        // Device handles and result sets expire with their connection. SQL
        // editors belong to the selected application, including offline tabs.
        self.generation += 1;
        self.busy = false;
        self.error.clear();
        self.connection = None;
        self.database = None;
        self.path.clear();
        self.prefs.clear();
        self.clear_results();
    }

    fn select_app(&mut self, bundle: String) {
        if self.bundle != bundle {
            *self = Self {
                generation: self.generation + 1,
                target: self.target.take(),
                apps: std::mem::take(&mut self.apps),
                bundle,
                ..Default::default()
            };
        }
    }
    fn clear_results(&mut self) {
        self.pending = None;
        self.live = false;
        self.adding = false;
        self.table = None;
        self.edit = None;
        self.selected_cell = None;
        self.cell_detail = None;
        for q in &mut self.queries {
            *q = Query {
                number: q.number,
                sql: std::mem::take(&mut q.sql),
                page_size: q.page_size,
                ..Default::default()
            };
        }
    }
    fn add_query(&mut self) {
        self.queries.push(Query {
            number: self.next,
            ..Default::default()
        });
        self.next += 1;
        self.select(self.queries.len() - 1);
    }
    fn select(&mut self, index: usize) {
        self.adding = false;
        self.live = false;
        self.active = index;
        self.edit = None;
        self.selected_cell = None;
        self.cell_detail = None;
        self.error.clear();
    }
    fn close(&mut self, index: usize) {
        self.queries.remove(index);
        self.select(if self.active >= index {
            self.active - 1
        } else {
            self.active
        });
    }
    fn current(&self) -> &Query {
        &self.queries[self.active]
    }
    fn current_mut(&mut self) -> &mut Query {
        &mut self.queries[self.active]
    }
    fn selected_value(&self) -> Option<&str> {
        let cell = self.selected_cell?;
        let result = &self.current().result;
        let row = match cell.row {
            Some(i) => result.rows.get(i as usize)?,
            None => &result.columns,
        };
        row.get(cell.column? as usize).map(String::as_str)
    }
    fn detail_text(&self) -> String {
        if let Some(detail) = &self.cell_detail {
            detail.text.clone()
        } else {
            self.selected_value().unwrap_or_default().to_owned()
        }
    }
    fn page_count(&self) -> usize {
        self.current().result.total.div_ceil(self.current().limit())
    }
    fn can_paginate(&self) -> bool {
        self.database.is_some() && !self.current().executed.is_empty() && self.error.is_empty()
    }
    fn invalidate_active_query(&mut self, error: String) {
        self.live = false;
        self.selected_cell = None;
        self.cell_detail = None;
        let q = self.current_mut();
        q.page = 0;
        q.executed.clear();
        q.result = Arc::default();
        self.error = error;
    }
}

fn state() -> Signal<State> {
    crate::projects::local::<State>()
}
fn busy() -> bool {
    state().with(|s| s.busy || s.pending.is_some())
}
fn connected() -> bool {
    state().with(|s| s.connection.is_some())
}
fn job<T: Send + 'static>(
    task: impl FnOnce() -> CoreResult<T> + Send + 'static,
    done: impl FnOnce(&mut State, T) + 'static,
) {
    job_or_error(task, done, |s, error| {
        s.live = false;
        s.error = error;
    });
}
fn job_or_error<T: Send + 'static>(
    task: impl FnOnce() -> CoreResult<T> + Send + 'static,
    done: impl FnOnce(&mut State, T) + 'static,
    failed: impl FnOnce(&mut State, String) + 'static,
) {
    if busy() {
        return;
    }
    let generation = state().with_untracked(|s| s.generation);
    state().update(|s| {
        s.busy = true;
        s.error.clear();
    });
    background_task(
        move |_| task().map_err(|e| e.to_string()),
        move |result| {
            state().update(|s| {
                if generation != s.generation {
                    return;
                }
                s.busy = false;
                match result {
                    Ok(data) => done(s, data),
                    Err(error) => failed(s, error),
                }
            });
        },
    );
}

fn connect() {
    let device = app_services().device;
    let settings = store::current_toolchain();
    let id = store::selected_device_id().unwrap_or_default();
    let bundle = state().with_untracked(|s| s.bundle.clone());
    job(
        move || {
            device.configure_toolchain(&settings);
            device.inspect_app(&id, &bundle)
        },
        |s, access| {
            s.clear_results();
            s.database = None;
            s.prefs.clear();
            s.path.clear();
            s.connection = Some(access);
        },
    );
}

fn select_cell(selection: Option<DataTableSelection>) {
    let fetch = state().with_untracked(|s| {
        let cell = selection?;
        let row = cell.row? as usize;
        let col = cell.column? as usize;
        let db = s.database.clone()?;
        let q = s.current();
        if q.executed.is_empty() {
            return None;
        }
        let preview = q.result.rows.get(row)?.get(col)?;
        if !preview.ends_with('…') {
            return None;
        }
        Some((
            s.generation,
            cell,
            db,
            q.executed.clone(),
            q.page * q.limit() + row,
            col,
        ))
    });
    state().update(|s| {
        s.selected_cell = selection;
        s.cell_detail = None;
        if selection.is_some() {
            s.live = false;
        }
    });
    if let Some((generation, cell, db, sql, abs_row, col)) = fetch {
        load_cell_detail(generation, cell, db, sql, abs_row, col, 0);
    }
}

fn page_cell_detail(next: bool) {
    let fetch = state().with_untracked(|s| {
        let cell = s.selected_cell?;
        let detail = s.cell_detail.as_ref()?;
        let row = cell.row? as usize;
        let col = cell.column? as usize;
        let db = s.database.clone()?;
        let q = s.current();
        if q.executed.is_empty() {
            return None;
        }
        let offset = if next {
            if !detail.truncated {
                return None;
            }
            detail.offset.saturating_add(detail.text.len())
        } else {
            if detail.offset == 0 {
                return None;
            }
            detail.offset.saturating_sub(DETAIL_PAGE_BYTES)
        };
        Some((
            s.generation,
            cell,
            db,
            q.executed.clone(),
            q.page * q.limit() + row,
            col,
            offset,
        ))
    });
    if let Some((generation, cell, db, sql, abs_row, col, offset)) = fetch {
        load_cell_detail(generation, cell, db, sql, abs_row, col, offset);
    }
}

fn load_cell_detail(
    generation: u64,
    cell: DataTableSelection,
    db: Arc<dyn SandboxDatabase>,
    sql: String,
    abs_row: usize,
    col: usize,
    offset: usize,
) {
    background_task(
        move |_| {
            db.cell_text(&sql, abs_row, col, offset, DETAIL_PAGE_BYTES)
                .map_err(|e| e.to_string())
        },
        move |result| {
            state().update(|s| {
                if s.generation != generation || s.selected_cell != Some(cell) {
                    return;
                }
                match result {
                    Ok(Some(detail)) => s.cell_detail = Some(detail),
                    Ok(None) => {}
                    Err(err) => s.error = err,
                }
            });
        },
    );
}

fn applications() {
    let device = app_services().device;
    let settings = store::current_toolchain();
    let id = store::selected_device_id().unwrap_or_default();
    job(
        move || {
            device.configure_toolchain(&settings);
            device.list_processes(&id)
        },
        |s, procs| {
            s.apps = procs
                .into_iter()
                .map(|p| p.bundle_name)
                .filter(|b| b.contains('.') && !b.contains([':', '/']))
                .collect();
            s.apps.sort();
            s.apps.dedup();
            if !s.bundle.is_empty() && !s.apps.contains(&s.bundle) {
                s.apps.insert(0, s.bundle.clone());
            }
        },
    );
}

fn open(path: String, prefs: bool, refresh: bool) {
    let Some(access) = state().with_untracked(|s| s.connection.clone()) else {
        return;
    };
    if prefs {
        job(
            move || access.preferences(&path).map(|entries| (path, entries)),
            |s, (path, entries)| {
                s.clear_results();
                s.select(0);
                s.path = path;
                s.database = None;
                s.prefs = entries;
            },
        );
    } else {
        let (last, limit) = state().with_untracked(|s| (s.current().clone(), s.current().limit()));
        job(
            move || {
                let db = access.database(&path)?;
                let page = if refresh && !last.executed.is_empty() {
                    Some(db.query(&last.executed, last.page * limit, limit)?)
                } else {
                    None
                };
                Ok((path, db, page))
            },
            move |s, (path, db, page)| {
                if !refresh || path != s.path {
                    s.clear_results();
                } else if let Some(result) = page {
                    s.selected_cell = None;
                    s.cell_detail = None;
                    let q = s.current_mut();
                    q.page = last.page;
                    q.result = Arc::new(result);
                }
                s.path = path;
                s.database = Some(db);
                s.prefs.clear();
            },
        );
    }
}

fn change_preference(change: PreferenceChange) {
    let Some((session, path)) =
        state().with_untracked(|s| Some((s.connection.clone()?, s.path.clone())))
    else {
        return;
    };
    job(
        move || session.change_preference(&path, change),
        |s, items| {
            s.prefs = items;
            s.adding = false;
            s.edit = None;
        },
    );
}

fn commit() {
    let pending = state().get_untracked().pending;
    state().update(|s| s.pending = None);
    match pending {
        Some(Pending::Delete(item)) => change_preference(PreferenceChange::Delete(item)),
        Some(Pending::Database(change)) => {
            let Some((db, access, path, query)) = state().with_untracked(|s| {
                Some((
                    s.database.clone()?,
                    s.connection.clone()?,
                    s.path.clone(),
                    s.current().clone(),
                ))
            }) else {
                return;
            };
            job(
                move || {
                    let count = db.write(change)?;
                    let refresh = access.database(&path).and_then(|db| {
                        let page = if query.executed.is_empty() {
                            None
                        } else {
                            Some(db.query(
                                &query.executed,
                                query.page * query.limit(),
                                query.limit(),
                            )?)
                        };
                        Ok((db, page))
                    });
                    Ok((count, refresh))
                },
                |s, (count, refresh)| {
                    store::set_status_custom(format!("{} {count}", tr("sandbox.affected")()));
                    // All tabs belong to the old snapshot. Preserve editor text,
                    // invalidate old results and open a new snapshot before editing.
                    s.database = None;
                    s.selected_cell = None;
                    s.cell_detail = None;
                    let active = s.active;
                    for (index, query) in s.queries.iter_mut().enumerate() {
                        query.result = Arc::default();
                        if index != active {
                            query.executed.clear();
                        }
                    }
                    match refresh {
                        Ok((db, page)) => {
                            s.database = Some(db);
                            if let Some(data) = page {
                                s.current_mut().result = Arc::new(data);
                            }
                        }
                        Err(e) => {
                            s.error = format!("{} · {e}", tr("sandbox.written")());
                            s.path.clear();
                        }
                    }
                },
            );
        }
        None => {}
    }
}

fn run() {
    let sql = state().get_untracked().current().sql.clone();
    if matches!(
        sql.split_whitespace()
            .next()
            .unwrap_or_default()
            .to_ascii_uppercase()
            .as_str(),
        "INSERT" | "DELETE" | "UPDATE"
    ) {
        state().update(|s| {
            s.live = false;
            s.pending = Some(Pending::Database(DatabaseChange::Statement(sql)));
        });
    } else {
        execute(sql, 0, None)
    }
}

fn export(json: bool) {
    let Some((db, sql)) =
        state().with_untracked(|s| Some((s.database.clone()?, s.current().executed.clone())))
    else {
        return;
    };
    let services = app_services();
    let root = store::current_project_root();
    spawn(async move {
        let dialog = nsh_core::file_dialog::SaveDialog::new()
            .directory(root)
            .file_name(if json { "table.json" } else { "table.csv" })
            .title(nsh_core::t!("sandbox.export"));
        match pick_save_path(dialog).await {
            Ok(Some(path)) => background_task(
                move |_| {
                    let text = db.export(&sql, json).map_err(|e| e.to_string())?;
                    services
                        .project
                        .write_project_file(&path, &text)
                        .map_err(|e| e.to_string())?;
                    Ok(path)
                },
                |result| match result {
                    Ok(path) => store::set_status_custom(format!(
                        "{} · {}",
                        tr("inspection.exported")(),
                        path.display()
                    )),
                    Err(e) => store::set_status_custom(e),
                },
            ),
            Err(e) => store::set_status_custom(e.to_string()),
            _ => {}
        }
    });
}

fn save(value: String) {
    let target = state().with_untracked(|s| {
        Some((
            s.connection.clone()?,
            s.path.clone(),
            s.prefs.get(s.edit?)?.clone(),
        ))
    });
    if let Some((session, path, original)) = target {
        job(
            move || session.set_preference(&path, &original, &value),
            |s, items| {
                s.prefs = items;
                s.edit = None;
            },
        );
    }
}

fn table_query(name: &str) -> String {
    format!("SELECT * FROM \"{}\"", name.replace('"', "\"\""))
}
fn execute(sql: String, page: usize, table: Option<String>) {
    let (db, limit) = state().with_untracked(|s| {
        (
            s.database.clone(),
            if table.is_some() {
                s.queries[0].limit()
            } else {
                s.current().limit()
            },
        )
    });
    let Some(db) = db else { return };
    job_or_error(
        move || {
            db.query(&sql, page * limit, limit)
                .map(|result| (sql, result))
        },
        move |s, (sql, result)| {
            if let Some(name) = table {
                s.select(0);
                s.table = Some(name);
            }
            s.selected_cell = None;
            s.cell_detail = None;
            let q = s.current_mut();
            q.page = page;
            q.executed = sql;
            q.result = Arc::new(result);
        },
        |s, error| s.invalidate_active_query(error),
    );
}
fn navigate(page: usize) {
    let sql = state().with_untracked(|s| s.can_paginate().then(|| s.current().executed.clone()));
    if let Some(sql) = sql {
        execute(sql, page, None)
    }
}

fn row() -> View {
    view().flex_row().items_center().gap_1().flex_shrink_0()
}
fn targets() -> impl IntoElement {
    let applications_list = computed(|| state().with(|s| s.apps.clone()));
    row()
        .w_full()
        .flex_wrap()
        .px_2()
        .py_1()
        .border_b_1()
        .border_color(|| theme().border)
        .child(text(tr("sandbox.device")).text_size(px(12.)))
        .child(crate::workspace::device_menu(|| px(160.)))
        .child(text(tr("sandbox.application")).text_size(px(12.)))
        .child(dynamic(move || {
            let items = applications_list
                .get()
                .into_iter()
                .map(|name| {
                    menu_action(name.clone(), move || {
                        state().update(|s| s.select_app(name.clone()))
                    })
                    .into_element()
                })
                .collect();
            config_menu(
                Lucide::Box,
                || {
                    state().with(|s| {
                        if s.bundle.is_empty() {
                            tr("sandbox.choose")()
                        } else {
                            s.bundle.clone().into()
                        }
                    })
                },
                || px(170.),
                items,
            )
        }))
        .child(
            icon_button(
                Lucide::RefreshCw,
                tr("sandbox.processes"),
                || false,
                applications,
            )
            .disabled(busy),
        )
        .child(
            secondary_icon_button(
                Lucide::Plug,
                || {
                    if connected() {
                        tr("sandbox.disconnect")()
                    } else {
                        tr("sandbox.connect")()
                    }
                },
                || {
                    if connected() {
                        state().update(State::disconnect)
                    } else {
                        connect()
                    }
                },
            )
            .disabled(|| {
                busy()
                    || state().with(|s| s.bundle.is_empty())
                    || store::selected_device_id().is_none()
            }),
        )
}

pub(crate) fn open_for_bundle(bundle: String) {
    if !store::RightPanelTab::Database.visible() {
        store::select_right_stripe_tab(store::RightPanelTab::Database);
    }
    let key = (
        store::current_project_root(),
        store::selected_device_id(),
        bundle.clone(),
    );
    state().update(|s| {
        s.target = Some(key);
        s.select_app(bundle);
    });
    if store::selected_device_id().is_some() {
        connect();
    }
}

pub(crate) fn open_for_path(bundle: Option<String>, path: String, prefs: bool) {
    if !store::RightPanelTab::Database.visible() {
        store::select_right_stripe_tab(store::RightPanelTab::Database);
    }
    let chosen = bundle.unwrap_or_else(|| state().with_untracked(|s| s.bundle.clone()));
    if !chosen.is_empty() {
        let key = (
            store::current_project_root(),
            store::selected_device_id(),
            chosen.clone(),
        );
        state().update(|s| {
            s.target = Some(key);
            s.select_app(chosen.clone());
        });
    }
    if state().with_untracked(|s| s.connection.is_some()) {
        open(path, prefs, false);
        return;
    }
    let device = app_services().device;
    let settings = store::current_toolchain();
    let id = store::selected_device_id().unwrap_or_default();
    let active_bundle = state().with_untracked(|s| s.bundle.clone());
    if id.is_empty() || active_bundle.is_empty() {
        state().update(|s| s.path = path);
        return;
    }
    job(
        move || {
            device.configure_toolchain(&settings);
            device.inspect_app(&id, &active_bundle)
        },
        move |s, access| {
            s.clear_results();
            s.database = None;
            s.prefs.clear();
            s.path.clear();
            s.connection = Some(access);
            open(path, prefs, false);
        },
    );
}

pub(crate) fn panel() -> impl IntoElement {
    let _timer = set_interval(std::time::Duration::from_secs(3), || {
        if let Some(path) = state().with_untracked(|s| {
            (s.live
                && !s.busy
                && s.pending.is_none()
                && s.database.is_some()
                && s.selected_cell.is_none()
                && !s.current().executed.is_empty())
            .then(|| s.path.clone())
        }) {
            open(path, false, true);
        }
    });
    effect(move || {
        let key = (
            store::current_project_root(),
            store::selected_device_id(),
            store::hilog::active_bundle(),
        );
        untracked(|| {
            let changed = state().with_untracked(|s| s.target.as_ref() != Some(&key));
            let connected_device = key.1.is_some();
            if changed {
                state().update(|s| {
                    *s = State {
                        generation: s.generation + 1,
                        bundle: key.2.clone(),
                        target: Some(key),
                        ..Default::default()
                    };
                });
            }
            if connected_device && state().with_untracked(|s| s.apps.is_empty() && !s.busy) {
                applications();
            }
        });
    });
    cleanup(|| state().update(State::disconnect));
    view()
        .test_id("sandbox.panel")
        .w_full()
        .h_full()
        .min_w(px(0.))
        .min_h(px(0.))
        .flex_col()
        .bg(|| theme().card)
        .child(
            super::on_header_double_click(
                row()
                    .h(move || px(crate::theme::display::dock_header_height()))
                    .w_full()
                    .px_2()
                    .bg(|| theme().sidebar),
            )
            .child(tool_title(Lucide::Database, tr("sandbox.title")).flex_1())
            .child(when(busy, || {
                text(tr("sandbox.loading")).text_size(px(12.))
            }))
            .child(icon_button(
                Lucide::Minus,
                tr("explorer.hide_right_panel"),
                || false,
                store::toggle_right_panel,
            )),
        )
        .child(targets())
        .child(when(
            || state().with(|s| s.pending.is_some()),
            views::confirm,
        ))
        .child(when(
            || state().with(|s| !s.error.is_empty()),
            || super::error_banner(|| state().with(|s| s.error.clone().into())),
        ))
        .child(
            view().w_full().flex_1().min_h(px(0.)).child(
                h_resizable()
                    .handle_class("bg-border group-hover:bg-primary group-active:bg-primary")
                    .child(
                        resizable_panel()
                            .size(Some(px(175.)))
                            .min_size(px(128.))
                            .child(views::tree()),
                    )
                    .child(
                        resizable_panel()
                            .size(Some(px(325.)))
                            .min_size(px(196.))
                            .child(crate::controls::viewport::horizontal(
                                478.,
                                views::workspace(),
                            )),
                    ),
            ),
        )
}

#[cfg(test)]
mod tests {
    use super::*;
    use nsh_engine::{EngineConfig, Points, Size};
    use nsh_testing::Headless;

    #[component]
    fn DbHarness() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::ZhCn);
        panel()
    }

    #[test]
    fn new_query_tabs_open_before_a_database_connection() -> Result<(), String> {
        let mut app = Headless::start(EngineConfig {
            viewport: Size::new(Points(510.0), Points(640.0)),
            ..EngineConfig::new(nsh_testing::windowed_root::<DbHarness>())
        })
        .unwrap();
        app.wait_for("数据库检查器")?;
        app.wait_for("role:adjustable")?;
        let original = app.screen().layout("id:sandbox.tree")?.unwrap().bounds;
        app.drag(
            "role:adjustable",
            nsh_core::geometry::point(px(28.), px(0.)),
            Default::default(),
        )?;
        assert!(
            app.screen()
                .layout("id:sandbox.tree")?
                .unwrap()
                .bounds
                .size
                .width
                > original.size.width
        );
        app.press("新建查询")?;
        app.wait_for("SQL 编辑器 1")?;
        app.wait_for("执行")?;
        app.press("新建查询")?;
        app.wait_for("SQL 编辑器 2")?;
        app.press("text:数据表")?;
        app.wait_for("总条数  0")?;
        Ok(())
    }

    #[component]
    fn RemountHarness() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        let visible = signal(true);
        view()
            .size_full()
            .flex_col()
            .child(crate::controls::primary_button("Change tool", move || {
                visible.update(|v| *v = !*v)
            }))
            .child(when(move || visible.get(), panel))
    }

    #[test]
    fn query_text_survives_a_tool_switch_without_a_connection() -> Result<(), String> {
        let mut ui = Headless::start(EngineConfig {
            viewport: Size::new(px(740.), px(610.)),
            ..EngineConfig::new(nsh_testing::windowed_root::<RemountHarness>())
        })
        .unwrap();
        ui.wait_for("New Query")?;
        ui.press("New Query")?;
        assert!(!ui.screen().enabled("id:sandbox.database")?);
        ui.type_text("id:sandbox.sql", "-- ProbeNote")?;
        ui.press("text:Data Table")?;
        ui.press("text:SQL Editor 1")?;
        assert_eq!(
            ui.screen().input_text("id:sandbox.sql")?,
            Some("-- ProbeNote")
        );
        ui.press("Change tool")?;
        ui.wait_for_gone("id:sandbox.sql", std::time::Duration::from_secs(1))?;
        ui.press("Change tool")?;
        ui.wait_for("id:sandbox.sql")?;
        assert_eq!(
            ui.screen().input_text("id:sandbox.sql")?,
            Some("-- ProbeNote")
        );
        assert!(!ui.screen().enabled("id:sandbox.page_size")?);
        Ok(())
    }

    #[test]
    fn disconnect_drops_device_results_but_keeps_tabs_until_the_app_changes() {
        let mut s = State {
            bundle: "app.one".into(),
            apps: vec!["app.one".into(), "app.two".into()],
            ..Default::default()
        };
        s.add_query();
        s.current_mut().sql = "SELECT 1".into();
        s.current_mut().page_size = Some(50);
        s.current_mut().result = Arc::new(SandboxQueryResult {
            total: 7,
            ..Default::default()
        });
        let generation = s.generation;
        s.disconnect();
        assert_ne!(s.generation, generation);
        assert_eq!(s.apps, ["app.one", "app.two"]);
        assert_eq!(s.current().sql, "SELECT 1");
        assert_eq!(s.current().limit(), 50);
        assert_eq!(s.current().result.total, 0);
        s.select_app("app.one".into());
        assert_eq!(s.active, 1);
        s.select_app("app.two".into());
        assert_eq!(s.active, 0);
        assert_eq!(s.queries.len(), 1);
        assert_eq!(s.apps.len(), 2);
    }

    #[test]
    fn changing_connections_drops_pending_changes_and_stops_live_refresh() {
        let mut state = State {
            live: true,
            adding: true,
            pending: Some(Pending::Database(DatabaseChange::Statement(
                "DELETE FROM x".into(),
            ))),
            ..Default::default()
        };
        state.disconnect();
        assert!(!state.live && !state.adding && state.pending.is_none());
    }

    #[test]
    fn tabs_and_pages_do_not_share_results_or_switch_the_target_on_close() {
        let mut s = State::default();
        s.add_query();
        s.current_mut().sql = "SELECT 1".into();
        s.add_query();
        s.current_mut().result = Arc::new(SandboxQueryResult {
            total: 55,
            ..Default::default()
        });
        assert_eq!(s.page_count(), 3);
        s.close(1);
        assert_eq!(s.current().number, 2);
        s.close(1);
        assert_eq!(s.active, 0);
        assert_eq!(s.page_count(), 0);
        assert_eq!(table_query("a\"b"), "SELECT * FROM \"a\"\"b\"");
    }

    #[test]
    fn failed_query_clears_previous_result_and_blocks_pagination() {
        struct StubDb;
        impl SandboxDatabase for StubDb {
            fn tables(&self) -> &[open_deveco_core::SandboxDbTable] {
                &[]
            }
            fn query(&self, _: &str, _: usize, _: usize) -> CoreResult<SandboxQueryResult> {
                Ok(SandboxQueryResult::default())
            }
        }
        let mut s = State {
            database: Some(Arc::new(StubDb)),
            ..Default::default()
        };
        let q = s.current_mut();
        q.sql = "SELECT * FROM items".into();
        q.executed = "SELECT * FROM items".into();
        q.page = 1;
        q.result = Arc::new(SandboxQueryResult {
            columns: vec!["id".into()],
            rows: vec![vec!["1".into()]],
            total: 45,
        });
        assert!(s.can_paginate());

        // New query B fails -> stale result A is cleared, editor text B stays, pagination is blocked.
        s.current_mut().sql = "SELECT FROM".into();
        s.invalidate_active_query("syntax error near FROM".into());
        assert_eq!(s.current().sql, "SELECT FROM");
        assert!(s.current().executed.is_empty());
        assert_eq!(s.current().page, 0);
        assert_eq!(s.current().result.total, 0);
        assert!(s.current().result.rows.is_empty());
        assert_eq!(s.error, "syntax error near FROM");
        assert!(!s.can_paginate());
        assert_eq!(s.page_count(), 0);
    }
}
