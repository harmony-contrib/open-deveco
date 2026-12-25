//! Find in Files and the dock use separate selections. Editing either preview
//! goes through the same dirty buffer and undo path as editing a regular tab.
use super::*;
use crate::controls::{button, config_menu, icon_menu, menu_action, option_checkbox};
use crate::editor::CodeViewTypography;
use nsh_base::editor::{Editor, EditorApi, EditorPosition, EditorSelection};
use nsh_core::file_dialog::OpenDialog;
use std::{sync::Arc, time::Duration};

type Hit = WorkspaceSearchMatch;
const ROWS: usize = 80;
#[derive(Default, Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Mode {
    #[default]
    Project,
    Module,
    Directory,
    Named,
}

#[derive(Default, Clone)]
struct Dialog {
    visible: bool,
    new_tab: bool,
    index: usize,
    history: Vec<String>,
}
fn dialog() -> Signal<Dialog> {
    crate::projects::local()
}
pub(super) fn visible() -> bool {
    dialog().with(|s| s.visible)
}
fn close() {
    if locked() {
        return;
    }
    state().update(|s| {
        s.job += 1;
        s.busy = false;
        s.preview = None;
    });
    dialog().update(|d| d.visible = false);
}
pub(crate) fn show_window() {
    let root = store::current_project_root();
    let history = store::preferences()
        .find_history
        .get(&root)
        .cloned()
        .unwrap_or_default();
    dialog().update(|d| {
        d.history = history;
        d.visible = true;
        d.index = 0;
    });
    schedule();
}
pub(super) fn schedule() {
    if !visible() || state().with_untracked(|s| s.writing || s.options.query.is_empty()) {
        return;
    }
    let id = state().with_untracked(|s| s.job);
    // A later edit, explicit search, project switch or close supersedes this timer.
    crate::plugins::app_owner().run(|| {
        let _timer = set_timeout(Duration::from_millis(180), move || {
            if visible()
                && state().with_untracked(|s| s.job == id && !s.busy && s.preview.is_none())
            {
                search();
            }
        });
    });
}
pub(super) fn reset_workspace() {
    let serial = tabs().with_untracked(|t| t.serial.wrapping_add(1));
    tabs().set(Tabs {
        serial,
        ..Default::default()
    });
    dialog().set(Dialog::default());
    load(true, None, 0);
    load(false, None, 0);
}
pub(super) fn remember() {
    let query = state().with_untracked(|s| s.options.query.clone());
    if query.is_empty()
        || query.len() > 2048
        || dialog().with_untracked(|d| d.history.first() == Some(&query))
    {
        return;
    }
    let root = store::current_project_root();
    store::quick_preference(|prefs| {
        let history = prefs.find_history.entry(root.clone()).or_default();
        history.retain(|v| v != &query);
        history.insert(0, query.clone());
        history.truncate(30);
    });
    dialog().update(|d| {
        d.history = store::preferences()
            .find_history
            .get(&root)
            .cloned()
            .unwrap_or_default()
    });
}
pub(super) fn history_button() -> impl IntoElement {
    dynamic(|| {
        let mut menu = icon_menu(Lucide::Clock, "find_window.history", 26.);
        let history = dialog().with(|d| d.history.clone());
        if history.is_empty() {
            menu = menu.child(menu_action(tr("find_window.no_history"), || {}).disabled(true));
        }
        for item in history {
            menu = menu.child(menu_action(SharedString::from(item.clone()), move || {
                edit(|s| s.options.query = item.clone())
            }));
        }
        menu
    })
}
pub(super) fn found(next: usize) {
    if visible() {
        let at = state().with_untracked(|s| next.min(s.hits.len().saturating_sub(1)));
        select(false, at);
    }
}
pub(super) fn more() {
    if blocked() {
        return;
    }
    state().update(|s| s.options.limit = s.options.limit.saturating_add(PAGE));
    search();
}
fn pick_directory() {
    let root = store::current_project_root();
    spawn(async move {
        let result =
            pick_paths(OpenDialog::folders().title(nsh_core::t!("find_window.choose"))).await;
        if root != store::current_project_root() || !visible() {
            return;
        }
        match result {
            Ok(Some(paths)) => {
                if let Some(dir) = paths.into_iter().next() {
                    if store::workspace_folders()
                        .iter()
                        .any(|p| dir.starts_with(p))
                        || dir.starts_with(&root)
                    {
                        edit(|s| {
                            s.directory = Some(dir);
                            s.mode = Mode::Directory;
                        })
                    } else {
                        state().update(|s| s.error = nsh_core::t!("failures.workspace_root"))
                    }
                }
            }
            Ok(None) => {}
            Err(e) => state().update(|s| s.error = e.to_string()),
        }
    });
}
fn scopes_bar() -> View {
    let mut bar = row().px_2().border_b_1().border_color(|| theme().border);
    for (mode, id, label) in [
        (Mode::Project, "search.project", "find_window.project"),
        (Mode::Module, "search.module", "find_window.module"),
        (Mode::Directory, "search.folder", "find_window.directory"),
        (Mode::Named, "search.scope", "find_window.scope"),
    ] {
        let current = move || state().with(|s| s.mode == mode);
        bar = bar.child(
            button()
                .test_id(id)
                .h(px(30.))
                .px_2()
                .selected(current)
                .disabled(move || {
                    locked() || mode == Mode::Module && store::search_modules().is_empty()
                })
                .border_b(px(2.))
                .border_color(move || {
                    if current() {
                        theme().primary
                    } else {
                        theme().background
                    }
                })
                .on_press(move || {
                    if current() {
                        return;
                    }
                    let dir = match mode {
                        Mode::Project | Mode::Named => None,
                        Mode::Directory => Some(store::current_project_root()),
                        Mode::Module => store::search_modules().into_iter().next().map(|v| v.1),
                    };
                    edit(|s| {
                        s.mode = mode;
                        s.directory = dir;
                        s.scope = Scope::All
                    });
                })
                .child(text(tr(label)).text_size(px(12.))),
        );
    }
    bar.child(view().flex_1())
        .child(when(
            || state().with(|s| s.mode == Mode::Directory),
            || {
                view()
                    .flex_row()
                    .gap_1()
                    .items_center()
                    .child(option_checkbox(
                        "find_window.recursive",
                        || state().with(|s| !s.shallow),
                        |v| edit(|s| s.shallow = !v),
                    ))
                    .child(
                        icon_button(
                            Lucide::FolderOpen,
                            tr("find_window.choose"),
                            || false,
                            pick_directory,
                        )
                        .test_id("search.choose"),
                    )
            },
        ))
        .child(when(
            || state().with(|s| s.mode == Mode::Module),
            || {
                config_menu(
                    Lucide::Folder,
                    || {
                        let path = state().with(|s| s.directory.clone());
                        store::search_modules()
                            .into_iter()
                            .find(|(_, p)| Some(p) == path.as_ref())
                            .map(|m| m.0.into())
                            .unwrap_or_default()
                    },
                    || px(160.),
                    store::search_modules()
                        .into_iter()
                        .map(|(name, dir)| {
                            menu_action(SharedString::from(name), move || {
                                edit(|s| s.directory = Some(dir.clone()))
                            })
                            .into_element()
                        })
                        .collect(),
                )
            },
        ))
        .child(when(
            || state().with(|s| s.mode == Mode::Named),
            || {
                view().max_w(px(300.)).child(scope_selector(
                    || state().with(|s| s.scope.clone()),
                    |v| edit(|s| s.scope = v),
                ))
            },
        ))
}

#[derive(Default, Clone)]
struct Source {
    ticket: u64,
    hit: Option<Hit>,
    value: Option<SharedString>,
    error: String,
    wrap: bool,
    length: usize,
}
#[derive(Default, Clone)]
struct Buffers {
    popup: Source,
    dock: Source,
}
fn source<T>(dock: bool, read: impl FnOnce(&Source) -> T) -> T {
    crate::projects::local::<Buffers>().with(|s| read(if dock { &s.dock } else { &s.popup }))
}
fn update_source(dock: bool, write: impl FnOnce(&mut Source)) {
    crate::projects::local::<Buffers>()
        .update(|s| write(if dock { &mut s.dock } else { &mut s.popup }))
}
fn load(dock: bool, hit: Option<Hit>, length: usize) {
    let next = source(dock, |s| s.ticket.wrapping_add(1));
    let ready = hit
        .as_ref()
        .and_then(|h| store::search_content(&h.full_path))
        .map(store::format::display);
    let needs_read = ready.is_none();
    update_source(dock, |s| {
        *s = Source {
            ticket: next,
            hit: hit.clone(),
            value: ready,
            wrap: s.wrap,
            length,
            ..Default::default()
        }
    });
    if let Some(hit) = hit
        && needs_read
    {
        let project = app_services().project;
        crate::plugins::background_task(
            move |_| {
                project
                    .read_project_file(&hit.full_path)
                    .map_err(|e| e.to_string())
            },
            move |result| {
                update_source(dock, |s| {
                    if s.ticket != next {
                        return;
                    }
                    match result {
                        Ok(v) => s.value = Some(store::format::display(v.into())),
                        Err(e) => s.error = e,
                    }
                })
            },
        );
    }
}
fn update_buffer(dock: bool, next: &SharedString) {
    let Some((path, before)) = source(dock, |s| {
        Some((s.hit.as_ref()?.full_path.clone(), s.value.clone()?))
    }) else {
        return;
    };
    if before == *next {
        return;
    }
    if store::search_file_index(&path).is_none_or(|i| !store::open_tabs().contains(&i)) {
        store::open_tab_by_path(&path);
    }
    if let Some(i) = store::search_file_index(&path)
        && store::open_tabs().contains(&i)
        && store::search_content(&path)
            .map(store::format::display)
            .as_ref()
            == Some(&before)
    {
        store::update_file_content(i, next.clone());
        if store::search_content(&path)
            .map(store::format::display)
            .as_ref()
            == Some(next)
        {
            update_source(dock, |s| {
                s.error.clear();
                s.value = Some(next.clone());
            });
            refresh_lines(&path, next);
            return;
        }
    }
    // The file changed or became read-only. Keep the editor buffer untouched.
    update_source(dock, |s| s.error = nsh_core::t!("find_window.stale"));
}
// Keep the visible and pinned snippets current as typing changes a shared
// editor buffer. Do not remount the editor or move the caret while editing.
// New queries and Rerun recalculate match positions against the dirty buffers.
fn refresh_lines(path: &std::path::Path, text: &str) {
    let mut lines = std::collections::BTreeMap::new();
    let mut include = |hits: &[Hit]| {
        for hit in hits.iter().filter(|h| h.full_path == path) {
            lines.entry(hit.line).or_insert_with(String::new);
        }
    };
    state().with_untracked(|s| include(&s.hits));
    tabs().with_untracked(|t| {
        for tab in &t.entries {
            include(&tab.hits)
        }
    });
    let mut source = text.lines();
    let mut previous = 0;
    for (&line, row) in &mut lines {
        if let Some(content) = source.nth(line.saturating_sub(previous + 1) as usize) {
            *row = content.trim().chars().take(160).collect();
        }
        previous = line;
    }
    let update = |hits: &mut [Hit]| {
        for h in hits.iter_mut().filter(|h| h.full_path == path) {
            if let Some(value) = lines.get(&h.line) {
                h.preview.clone_from(value)
            }
        }
    };
    state().update(|s| update(&mut s.hits));
    tabs().update(|t| {
        for tab in &mut t.entries {
            if tab.hits.iter().any(|h| h.full_path == path) {
                update(Arc::make_mut(&mut tab.hits).as_mut_slice());
            }
        }
    });
}

fn jump(dock: bool) {
    if let Some(h) = source(dock, |s| s.hit.clone()) {
        if !dock {
            remember();
        }
        store::open_diagnostic_location(h.full_path, h.line, h.column);
        if !dock {
            close()
        }
    }
}
fn preview_editor(dock: bool) -> View {
    let handle = component_ref::<Editor>();
    let selected = computed(move || {
        source(dock, |s| {
            let h = s.hit.as_ref()?;
            s.value.as_ref()?;
            Some((s.ticket, h.line, h.column, s.length))
        })
    });
    effect(move || {
        if let Some((_, line, column, length)) = selected.get() {
            crate::projects::after_render(move || {
                if let Some(api) = handle.api::<EditorApi>() {
                    let line = line.saturating_sub(1);
                    let col = column.saturating_sub(1);
                    api.scroll_to_line(line);
                    api.set_selections(vec![EditorSelection::new(
                        EditorPosition::new(line, col),
                        EditorPosition::new(line, col.saturating_add(length as u32)),
                    )]);
                }
            });
        }
    });
    view()
        .flex_1()
        .min_h(px(0.))
        .min_w(px(0.))
        .flex_col()
        .border_t_1()
        .border_color(|| theme().border)
        .child(
            row()
                .px_2()
                .h(px(29.))
                .child(
                    button()
                        .flex_1()
                        .min_w(px(0.))
                        .justify_start()
                        .on_press(move || jump(dock))
                        .child(
                            text(move || {
                                source(dock, |s| {
                                    SharedString::from(
                                        s.hit
                                            .as_ref()
                                            .map(|h| format!("{}:{}", h.relative_path, h.line))
                                            .unwrap_or_default(),
                                    )
                                })
                            })
                            .text_size(px(12.))
                            .truncate(),
                        ),
                )
                .child(icon_button(
                    Lucide::TextWrap,
                    tr("find_window.wrap"),
                    move || source(dock, |s| s.wrap),
                    move || update_source(dock, |s| s.wrap = !s.wrap),
                )),
        )
        .child(when(
            move || source(dock, |s| !s.error.is_empty()),
            move || {
                text(move || source(dock, |s| s.error.clone())).text_color(|| theme().destructive)
            },
        ))
        .child(when(
            move || source(dock, |s| s.value.is_some()),
            move || {
                nsh_base::editor()
                    .w_full()
                    .flex_1()
                    .min_h(px(0.))
                    .fixed_code_typography(12.5, 20.)
                    .bg(|| crate::theme::role("editor-background"))
                    .text_color(|| crate::theme::role("editor-foreground"))
                    .component_ref(&handle)
                    .classes(crate::theme::editor_classes())
                    .test_id(if dock {
                        "find.preview"
                    } else {
                        "search.preview"
                    })
                    .line_numbers(true)
                    .auto_focus(false)
                    .soft_wrap(move || source(dock, |s| s.wrap))
                    .language(move || {
                        source(dock, |s| {
                            s.hit.as_ref().map(|h| store::search_language(&h.full_path))
                        })
                    })
                    .value(move || source(dock, |s| s.value.clone()))
                    .on_change(move |v: &SharedString| update_buffer(dock, v))
            },
        ))
}

#[derive(Clone)]
struct Tab {
    name: String,
    root: PathBuf,
    options: WorkspaceSearchOptions,
    hits: Arc<Vec<Hit>>,
    selected: usize,
    collapsed: BTreeSet<String>,
    more: bool,
    ticket: u64,
    busy: bool,
    error: String,
}
#[derive(Default, Clone)]
struct Tabs {
    entries: Vec<Tab>,
    current: usize,
    serial: u64,
    hide_preview: bool,
    split_lines: bool,
    flat: bool,
}
fn tabs() -> Signal<Tabs> {
    crate::projects::local()
}
fn show_tab(index: usize) {
    let selected = tabs().with_untracked(|t| t.entries.get(index).map(|v| v.selected));
    if let Some(selected) = selected {
        tabs().update(|t| t.current = index);
        select(true, selected);
    } else {
        load(true, None, 0);
    }
}
fn pin() {
    if blocked() || state().with_untracked(|s| s.hits.is_empty() || s.preview.is_some()) {
        return;
    }
    let options = options();
    let root = search_root();
    let (new_tab, selected) = dialog().with_untracked(|d| (d.new_tab, d.index));
    let entry = state().with_untracked(|s| Tab {
        name: options.query.clone(),
        root,
        options,
        hits: Arc::new(s.hits.clone()),
        selected,
        collapsed: Default::default(),
        more: s.has_more,
        ticket: 0,
        busy: false,
        error: String::new(),
    });
    remember();
    tabs().update(|t| {
        if !new_tab && t.current < t.entries.len() {
            t.entries[t.current] = entry;
        } else {
            t.current = t.entries.len();
            t.entries.push(entry);
        }
    });
    show_tab(tabs().with_untracked(|t| t.current));
    store::show_find_results();
    close();
}
fn remove(index: usize) {
    tabs().update(|t| {
        if index < t.entries.len() {
            t.entries.remove(index);
            if index < t.current {
                t.current -= 1;
            }
            t.current = t.current.min(t.entries.len().saturating_sub(1));
        }
    });
    show_tab(tabs().with_untracked(|t| t.current));
}
fn rerun(more: bool) {
    let Some(mut tab) = tabs().with_untracked(|t| t.entries.get(t.current).cloned()) else {
        return;
    };
    if tab.busy {
        return;
    }
    if more {
        tab.options.limit = tab.options.limit.saturating_add(PAGE);
    }
    let ticket = tabs().with_untracked(|t| t.serial.wrapping_add(1));
    tabs().update(|t| {
        t.serial = ticket;
        let entry = &mut t.entries[t.current];
        entry.busy = true;
        entry.ticket = ticket;
        entry.error.clear();
    });
    let project = app_services().project;
    let limit = tab.options.limit;
    let buffers = store::search_buffers(&tab.root);
    crate::plugins::background_task(
        move |_| {
            project
                .search_workspace_buffers(&tab.root, &tab.options, &buffers)
                .map_err(|e| e.to_string())
        },
        move |result| {
            let mut refresh = false;
            tabs().update(|t| {
                let Some((idx, entry)) = t
                    .entries
                    .iter_mut()
                    .enumerate()
                    .find(|(_, e)| e.ticket == ticket)
                else {
                    return;
                };
                entry.busy = false;
                match result {
                    Err(e) => entry.error = e,
                    Ok(mut hits) => {
                        entry.options.limit = limit;
                        entry.more = hits.len() >= limit;
                        hits.truncate(limit - 1);
                        entry.selected = if more {
                            entry.hits.len().min(hits.len().saturating_sub(1))
                        } else {
                            0
                        };
                        entry.hits = Arc::new(hits);
                        entry.collapsed.clear();
                        refresh = idx == t.current;
                    }
                }
            });
            if refresh {
                show_tab(tabs().with_untracked(|t| t.current));
            }
        },
    );
}

fn width(options: &WorkspaceSearchOptions) -> usize {
    if options.use_regex || options.query.contains('\n') {
        0
    } else {
        options.query.chars().count()
    }
}
fn select(dock: bool, index: usize) {
    let (hit, length) = if dock {
        tabs().update(|t| {
            if let Some(tab) = t.entries.get_mut(t.current) {
                tab.selected = index;
            }
        });
        tabs().with_untracked(|t| {
            t.entries
                .get(t.current)
                .map(|tab| (tab.hits.get(index).cloned(), width(&tab.options)))
                .unwrap_or_default()
        })
    } else {
        dialog().update(|d| d.index = index);
        state().with_untracked(|s| (s.hits.get(index).cloned(), width(&s.options)))
    };
    load(dock, hit, length);
}
fn index(dock: bool) -> usize {
    if dock {
        tabs().with(|t| t.entries.get(t.current).map_or(0, |v| v.selected))
    } else {
        dialog().with(|d| d.index)
    }
}
fn move_selection(dock: bool, forward: bool, page: bool) {
    let at = index(dock);
    let n = if page { ROWS } else { 1 };
    let count = if dock {
        tabs().with_untracked(|t| t.entries.get(t.current).map_or(0, |v| v.hits.len()))
    } else {
        state().with_untracked(|s| s.hits.len())
    };
    if count == 0 {
        return;
    }
    let target = if forward {
        (at + n).min(count - 1)
    } else {
        at.saturating_sub(n)
    };
    select(dock, target);
}
fn pager(dock: bool, total: usize, has_more: bool) -> View {
    let mut bar = row()
        .px_2()
        .h(px(28.))
        .flex_shrink_0()
        .child(
            icon_button(
                Lucide::ChevronUp,
                tr("find_window.previous"),
                || false,
                move || move_selection(dock, false, false),
            )
            .disabled(move || index(dock) == 0),
        )
        .child(
            icon_button(
                Lucide::ChevronDown,
                tr("find_window.next"),
                || false,
                move || move_selection(dock, true, false),
            )
            .disabled(move || index(dock) + 1 >= total),
        )
        .child(
            text(move || {
                SharedString::from(format!(
                    "{}/{}{}",
                    (index(dock) + 1).min(total),
                    total,
                    if has_more { "+" } else { "" }
                ))
            })
            .text_size(px(12.)),
        )
        .child(view().flex_1());
    if total > ROWS {
        bar = bar
            .child(
                icon_button(
                    Lucide::ArrowLeft,
                    tr("find_window.prev_page"),
                    || false,
                    move || move_selection(dock, false, true),
                )
                .disabled(move || index(dock) < ROWS),
            )
            .child(
                icon_button(
                    Lucide::ArrowRight,
                    tr("find_window.next_page"),
                    || false,
                    move || move_selection(dock, true, true),
                )
                .disabled(move || (index(dock) / ROWS + 1) * ROWS >= total),
            );
    }
    if has_more {
        bar = bar.child(
            secondary_button(tr("find_window.more"), move || {
                if dock { rerun(true) } else { more() }
            })
            .test_id("find.more"),
        );
    }
    bar
}
fn result(dock: bool, i: usize, hit: &Hit) -> View {
    let active = move || index(dock) == i;
    let label = if dock {
        hit.line.to_string()
    } else {
        format!("{}:{}", hit.relative_path, hit.line)
    };
    let line = SharedString::from(hit.preview.trim().to_owned());
    let target = element_ref();
    effect(move || {
        if active() {
            nsh_core::element::after_render(move || target.reveal(Default::default()));
        }
    });
    let mut item = row().h(px(25.)).flex_shrink_0().child(
        button()
            .element_ref(&target)
            .test_id(&format!("find.match.{i}"))
            .flex_row()
            .justify_start()
            .h_full()
            .flex_1()
            .min_w(px(0.))
            .px_2()
            .gap_2()
            .bg(move || crate::controls::item_background(active(), false))
            .hover(|s| s.bg(|| theme().accent))
            .on_press(move || select(dock, i))
            .child(
                text(line)
                    .flex_1()
                    .min_w(px(0.))
                    .truncate()
                    .text_size(px(12.5)),
            )
            .child(
                text(SharedString::from(label))
                    .max_w(px(300.))
                    .truncate()
                    .text_size(px(11.5))
                    .text_color(|| theme().muted_foreground),
            ),
    );
    if !dock && replacing() {
        let hit = hit.clone();
        item = item.child(
            icon_button(
                Lucide::Replace,
                tr("lookup.preview"),
                || false,
                move || preview(Some(hit.clone())),
            )
            .disabled(blocked),
        );
    }
    item
}
fn matches_view() -> View {
    let rows = crate::controls::rows::Rows::new();
    let start = computed(|| index(false) / ROWS * ROWS);
    view()
        .flex_1()
        .min_h(px(0.))
        .w_full()
        .flex_col()
        .child(
            scroll()
                .flex_1()
                .min_h(px(0.))
                .w_full()
                .child(dynamic(move || {
                    state().with(|s| {
                        if s.busy || s.preview.is_some() || s.hits.is_empty() || !s.error.is_empty()
                        {
                            return results(s, rows);
                        }
                        let mut list = view().w_full().flex_col();
                        for (i, h) in s.hits.iter().enumerate().skip(start.get()).take(ROWS) {
                            list = list.child(result(false, i, h));
                        }
                        list
                    })
                })),
        )
        .child(dynamic(|| {
            state().with(|s| pager(false, s.hits.len(), s.has_more))
        }))
}
fn title() -> String {
    if replacing() {
        nsh_core::t!("find_window.replace")
    } else {
        nsh_core::t!("find_window.find")
    }
}
fn content() -> impl IntoElement {
    let shortcut = if nsh_core::element::os() == nsh_core::platform::Os::MacOs {
        "cmd+enter"
    } else {
        "ctrl+enter"
    };
    nsh_core::element::on_key_with(
        shortcut,
        nsh_core::element::KeyOptions {
            when: nsh_core::keymap::When::Always,
            ..Default::default()
        },
        |_| pin(),
    );
    // The source set can change while the scope manager or VCS tool is open.
    let scope = computed(|| {
        let value = state().with(|s| (s.mode == Mode::Named).then(|| s.scope.clone()));
        value.and_then(|v| v.files(&store::current_project_root()))
    });
    let previous = std::cell::RefCell::new(scope.get_untracked());
    effect(move || {
        let current = scope.get();
        if previous.replace(current.clone()) != current
            && state().with_untracked(|s| s.mode == Mode::Named)
        {
            crate::projects::after_render(|| {
                if visible() {
                    edit(|_| {});
                }
            });
        }
    });
    crate::modals::dismiss_on_escape(|| {
        if state().with_untracked(|s| s.preview.is_some()) {
            state().update(|s| s.preview = None);
        } else {
            close()
        }
    });
    effect(|| {
        let root = store::current_project_root();
        if state().with_untracked(|s| s.root.as_ref() != Some(&root)) {
            reset(root);
            close();
        }
    });
    view()
        .size_full()
        .flex_col()
        .bg(|| theme().background)
        .text_color(|| theme().foreground)
        .child(crate::windows::window_title_bar(
            Lucide::Search,
            move || SharedString::from(title()),
            Some(Box::new(|| {
                state().with(|s| {
                    if !s.searched {
                        return SharedString::default();
                    }
                    let files = s
                        .hits
                        .iter()
                        .map(|h| &h.relative_path)
                        .collect::<BTreeSet<_>>()
                        .len();
                    let counts = summary(s.hits.len(), files);
                    if s.has_more {
                        format!("{counts}+").into()
                    } else {
                        counts
                    }
                })
            })),
        ))
        .child(header())
        .child(scopes_bar())
        .child(matches_view())
        .child(when(
            || state().with(|s| s.preview.is_none() && !s.hits.is_empty()),
            || preview_editor(false),
        ))
        .child(
            row()
                .p_2()
                .border_t_1()
                .border_color(|| theme().border)
                .child(option_checkbox(
                    "find_window.new_tab",
                    || dialog().with(|d| d.new_tab),
                    |v| dialog().update(|d| d.new_tab = v),
                ))
                .child(view().flex_1())
                .child(secondary_button(tr("modals.close"), close).disabled(locked))
                .child(
                    primary_button(tr("find_window.pin"), pin)
                        .test_id("search.pin")
                        .disabled(|| {
                            state().with(|s| s.hits.is_empty() || s.busy || s.preview.is_some())
                        }),
                ),
        )
}
pub(crate) fn window() -> impl IntoElement {
    crate::windows::tool_window(
        "find-files",
        nsh_core::desktop::WindowKind::Dialog,
        (832., 760.),
        title,
        visible,
        |v| {
            if !v {
                close()
            }
        },
        content,
    )
}
fn fold(all: bool) {
    tabs().update(|t| {
        if let Some(tab) = t.entries.get_mut(t.current) {
            tab.collapsed.clear();
            if all {
                tab.collapsed
                    .extend(tab.hits.iter().map(|h| h.relative_path.clone()));
            }
        }
    })
}
fn dock_tree(tab: &Tab, flat: bool, split: bool) -> View {
    let start = tab.selected / ROWS * ROWS;
    let mut list = view().flex_col().w_full().min_w(px(0.));
    if !tab.error.is_empty() {
        return list.child(text(tab.error.clone()).text_color(|| theme().destructive));
    }
    if tab.hits.is_empty() {
        return list.child(text(tr("panels.search_no_matches")));
    }
    let mut previous = None;
    for (i, h) in tab.hits.iter().enumerate().skip(start).take(ROWS) {
        let first = previous.is_none_or(|p: &Hit| p.relative_path != h.relative_path);
        if !flat && first {
            let key = h.relative_path.clone();
            let folded = tab.collapsed.contains(&key);
            list = list.child(
                button()
                    .w_full()
                    .h(px(25.))
                    .justify_start()
                    .flex_row()
                    .gap_1()
                    .child(lucide_icon(
                        if folded {
                            Lucide::ChevronRight
                        } else {
                            Lucide::ChevronDown
                        },
                        14.,
                        || color(theme().muted_foreground),
                    ))
                    .child(text(key.clone()).flex_1().truncate().text_size(px(12.)))
                    .on_press(move || {
                        tabs().update(|t| {
                            if let Some(tab) = t.entries.get_mut(t.current)
                                && !tab.collapsed.remove(&key)
                            {
                                tab.collapsed.insert(key.clone());
                            }
                        })
                    }),
            );
        }
        let merged = !split && !first && previous.is_some_and(|p| p.line == h.line);
        previous = Some(h);
        if (!merged || i == tab.selected) && (flat || !tab.collapsed.contains(&h.relative_path)) {
            list = list.child(result(true, i, h));
        }
    }
    list
}
fn tab_bar() -> impl IntoElement {
    let titles =
        computed(|| tabs().with(|t| t.entries.iter().map(|v| v.name.clone()).collect::<Vec<_>>()));
    scroll()
        .w_full()
        .h(px(32.))
        .flex_shrink_0()
        .child(dynamic(move || {
            let mut bar = crate::panels::on_header_double_click(
                view().w_full().h(px(30.)).flex_row().items_center(),
            );
            for (idx, name) in titles.get().into_iter().enumerate() {
                let active = move || tabs().with(|t| t.current == idx);
                bar = bar.child(
                    view()
                        .flex_row()
                        .items_center()
                        .border_b(px(2.))
                        .border_color(move || {
                            if active() {
                                theme().primary
                            } else {
                                theme().background
                            }
                        })
                        .child(
                            button()
                                .test_id(&format!("find.tab.{idx}"))
                                .on_press(move || show_tab(idx))
                                .selected(active)
                                .child(
                                    text(SharedString::from(format!(
                                        "{} ‘{}’",
                                        nsh_core::t!("find_window.occurrences"),
                                        name
                                    )))
                                    .max_w(px(265.))
                                    .truncate()
                                    .text_size(px(12.)),
                                ),
                        )
                        .child(
                            icon_button(
                                Lucide::X,
                                tr("modals.close"),
                                || false,
                                move || remove(idx),
                            )
                            .test_id(&format!("find.close.{idx}")),
                        ),
                );
            }
            bar
        }))
}
pub(crate) fn pinned() -> impl IntoElement {
    let current = computed(|| tabs().with(|t| t.current));
    view()
        .size_full()
        .min_h(px(0.))
        .min_w(px(0.))
        .flex_col()
        .child(tab_bar())
        .child(
            row()
                .flex_1()
                .min_h(px(0.))
                .child(
                    view()
                        .h_full()
                        .flex_col()
                        .gap_1()
                        .w(px(30.))
                        .child(
                            icon_button(
                                Lucide::RefreshCw,
                                tr("find_window.rerun"),
                                || false,
                                || rerun(false),
                            )
                            .test_id("find.rerun")
                            .disabled(|| {
                                tabs().with(|t| t.entries.get(t.current).is_none_or(|v| v.busy))
                            }),
                        )
                        .child(icon_button(
                            Lucide::ListTree,
                            tr("find_window.group"),
                            || tabs().with(|t| !t.flat),
                            || tabs().update(|t| t.flat = !t.flat),
                        ))
                        .child(icon_button(
                            Lucide::ListOrdered,
                            tr("find_window.merge"),
                            || tabs().with(|t| !t.split_lines),
                            || tabs().update(|t| t.split_lines = !t.split_lines),
                        ))
                        .child(icon_button(
                            Lucide::ChevronsUpDown,
                            tr("explorer.expand_all"),
                            || false,
                            || fold(false),
                        ))
                        .child(icon_button(
                            Lucide::ChevronsDownUp,
                            tr("explorer.collapse_all"),
                            || false,
                            || fold(true),
                        ))
                        .child(icon_button(
                            Lucide::Eye,
                            tr("find_window.preview"),
                            || tabs().with(|t| !t.hide_preview),
                            || tabs().update(|t| t.hide_preview = !t.hide_preview),
                        )),
                )
                .child(
                    view()
                        .flex_1()
                        .min_w(px(0.))
                        .h_full()
                        .flex_col()
                        .child(dynamic(move || {
                            tabs().with(|t| {
                                let Some(tab) = t.entries.get(current.get()) else {
                                    return view().child(text(tr("panels.search_empty")));
                                };
                                view()
                                    .size_full()
                                    .flex_col()
                                    .child(pager(true, tab.hits.len(), tab.more))
                                    .child(
                                        scroll().w_full().flex_1().min_h(px(0.)).child(dock_tree(
                                            tab,
                                            t.flat,
                                            t.split_lines,
                                        )),
                                    )
                            })
                        })),
                )
                .child(when(
                    || tabs().with(|t| !t.hide_preview && !t.entries.is_empty()),
                    || {
                        view()
                            .h_full()
                            .flex_1()
                            .min_w(px(0.))
                            .flex_col()
                            .child(preview_editor(true))
                    },
                )),
        )
}
