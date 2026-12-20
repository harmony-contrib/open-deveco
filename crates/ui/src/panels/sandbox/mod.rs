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
    AppInspection, CoreResult, PreferencesEntry, SandboxDatabase, SandboxQueryResult,
};
use std::sync::Arc;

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
struct State {
    generation: u64,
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
}
impl Default for State {
    fn default() -> Self {
        Self {
            generation: 0,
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
        }
    }
}

impl State {
    fn reset(&mut self, bundle: String) {
        *self = Self {
            generation: self.generation + 1,
            bundle,
            ..Default::default()
        };
    }
    fn clear_results(&mut self) {
        self.table = None;
        self.edit = None;
        self.selected_cell = None;
        for q in &mut self.queries {
            *q = Query {
                number: q.number,
                sql: std::mem::take(&mut q.sql),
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
        self.active = index;
        self.edit = None;
        self.selected_cell = None;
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
    fn page_count(&self) -> usize {
        self.current().result.total.div_ceil(self.current().limit())
    }
}

fn state() -> Signal<State> {
    crate::projects::local::<State>()
}
fn busy() -> bool {
    state().with(|s| s.busy)
}
fn connected() -> bool {
    state().with(|s| s.connection.is_some())
}
fn job<T: Send + 'static>(
    task: impl FnOnce() -> CoreResult<T> + Send + 'static,
    done: impl FnOnce(&mut State, T) + 'static,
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
                    Err(error) => s.error = error,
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
                    Some(db.query(&last.executed, 0, limit)?)
                } else {
                    None
                };
                Ok((path, db, page))
            },
            |s, (path, db, page)| {
                if let Some(result) = page {
                    let previous = (
                        s.table.clone(),
                        s.current().executed.clone(),
                        s.current().page_size,
                    );
                    s.clear_results();
                    if s.active == 0 {
                        s.table = previous.0;
                    }
                    let q = s.current_mut();
                    q.executed = previous.1;
                    q.page_size = previous.2;
                    q.result = Arc::new(result);
                } else {
                    s.clear_results()
                }
                s.path = path;
                s.database = Some(db);
                s.prefs.clear();
            },
        );
    }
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
    job(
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
            let q = s.current_mut();
            q.page = page;
            q.executed = sql;
            q.result = Arc::new(result);
        },
    );
}
fn navigate(page: usize) {
    let sql = state().with_untracked(|s| s.current().executed.clone());
    if !sql.is_empty() {
        execute(sql, page, None)
    }
}

fn row() -> View {
    view().flex_row().items_center().gap_1().flex_shrink_0()
}
fn targets() -> impl IntoElement {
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
        .child(dynamic(|| {
            let apps = state().with(|s| s.apps.clone());
            let items = apps
                .into_iter()
                .map(|name| {
                    menu_action(name.clone(), move || {
                        state().update(|s| {
                            let apps = std::mem::take(&mut s.apps);
                            s.reset(name.clone());
                            s.apps = apps;
                        })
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
                        state().update(|s| s.reset(s.bundle.clone()))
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

pub(crate) fn panel() -> impl IntoElement {
    let previous = signal(None);
    effect(move || {
        let key = (
            store::current_project_root(),
            store::selected_device_id(),
            store::hilog::active_bundle(),
        );
        untracked(|| {
            if previous.get_untracked().as_ref() != Some(&key) {
                state().update(|s| s.reset(key.2.clone()));
                if key.1.is_some() {
                    applications()
                }
                previous.set(Some(key));
            }
        });
    });
    cleanup(|| state().update(|s| s.reset(String::new())));
    view()
        .test_id("sandbox.panel")
        .w_full()
        .h_full()
        .min_w(px(0.))
        .min_h(px(0.))
        .flex_col()
        .bg(|| theme().card)
        .child(
            row()
                .h(px(40.))
                .w_full()
                .px_2()
                .bg(|| theme().sidebar)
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
                            .child(views::workspace()),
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
}
