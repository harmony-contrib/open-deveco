//! Named, repository-local views of changes. The index tree remains available
//! alongside list mode for staging and for multi-repository operations.
mod dialog;
use super::*;
use crate::{
    controls::{context_menu_action, icon_button, primary_button, with_context_menu},
    icons::Lucide,
};
pub(super) use dialog::{dialog, move_to, new_list};
use open_deveco_core::change_lists::{Action, Item, List, Request as ListRequest, Snapshot};

#[derive(Clone)]
enum Page {
    New,
    Edit(u64),
    Delete(u64),
    LoadingMove(String),
    Move(Item, u64),
    Blocks(String),
    Review,
}

#[derive(Clone, Default)]
struct Model {
    root: Option<PathBuf>,
    changes: Option<Arc<Vec<VcsChange>>>,
    data: Arc<Snapshot>,
    serial: u64,
    busy: bool,
    refreshing: bool,
    page: Option<Page>,
    mode: Option<bool>,
    checked: Option<u64>,
    push: bool,
    warnings: Vec<String>,
}
fn model() -> Signal<Model> {
    crate::projects::local::<Model>()
}

pub(super) fn reset() {
    let ticket = search().with_untracked(|s| s.ticket.wrapping_add(1));
    search().set(SearchLists {
        ticket,
        ..Default::default()
    });
    let serial = model().with_untracked(|m| m.serial + 1);
    model().set(Model {
        serial,
        ..Default::default()
    });
}

pub(super) fn visible() -> bool {
    model().with(|m| m.page.is_some() && m.root.is_some() && m.root == store::git::selected())
}
pub(super) fn close() {
    if model().with_untracked(|m| m.page.is_some()) {
        model().update(|m| m.page = None);
    }
}
pub(super) fn title(list: &List) -> String {
    if list.name.is_empty() {
        nsh_core::t!("vcs.changes")
    } else {
        list.name.clone()
    }
}

pub(super) fn enabled() -> bool {
    model().with(|m| !m.data.lists.is_empty() && m.mode.unwrap_or(m.data.lists.len() > 1))
}

// TODO and the search dialog can be opened before Commit. Load the same
// repository metadata without displacing the currently selected VCS tool.
#[derive(Clone, Default)]
struct SearchLists {
    requested: bool,

    ticket: u64,
    changes: Vec<VcsChange>,
    data: Arc<Snapshot>,
}
fn search() -> Signal<SearchLists> {
    crate::projects::local()
}
pub(super) fn search_snapshot() -> Arc<Snapshot> {
    if store::git::selected().is_none() {
        return Arc::default();
    }
    if !search().with(|s| s.requested) {
        crate::projects::after_render(|| {
            if !search().with_untracked(|s| s.requested) {
                search().update(|s| s.requested = true);
                load_search();
            }
        });
    }
    let fallback = search().with(|s| s.data.clone());
    let latest = snapshot();
    if !latest.lists.is_empty()
        && model().with(|m| m.changes.as_deref() == Some(&search().with(|s| s.changes.clone())))
    {
        latest
    } else {
        fallback
    }
}
pub(super) fn refresh_search(changes: &[VcsChange]) {
    if search().with_untracked(|s| s.changes == changes) {
        return;
    }
    let requested = search().with_untracked(|s| s.requested);
    search().update(|s| s.changes = changes.to_vec());
    if requested {
        load_search();
    }
}
fn load_search() {
    let Some(root) = store::git::selected() else {
        return;
    };
    let ticket = search().with_untracked(|s| s.ticket.wrapping_add(1));
    search().update(|s| {
        s.ticket = ticket;
    });
    let project = crate::services::app_services().project;
    let work = root.clone();
    background_task(
        move |_| {
            project
                .git_change_lists(&work, &ListRequest::Refresh)
                .map_err(|e| e.to_string())
        },
        move |result| {
            if store::git::selected().as_ref() != Some(&root) {
                return;
            }
            search().update(|s| {
                if ticket != s.ticket {
                    return;
                }

                match result {
                    Ok(snapshot) => s.data = Arc::new(snapshot),
                    Err(error) => {
                        s.data = Arc::default();
                        log::warn!("Cannot load active changelist: {error}");
                    }
                }
            });
        },
    );
}
pub(super) fn snapshot() -> Arc<Snapshot> {
    model().with(|m| m.data.clone())
}
pub(super) fn checked() -> Option<u64> {
    model().with(|m| m.checked)
}
pub(super) fn check(id: u64) {
    model().update(|m| m.checked = (m.checked != Some(id)).then_some(id))
}
#[cfg(test)]
pub(super) fn seed_unchecked_lists_for_test(
    root: PathBuf,
    changes: Vec<VcsChange>,
    data: Snapshot,
) {
    model().set(Model {
        root: Some(root),
        changes: Some(Arc::new(changes)),
        data: Arc::new(data),
        mode: Some(true),
        checked: None,
        ..Model::default()
    });
}

/// Coalesce status updates while a request or its review dialog is open.
/// Refresh from the latest status on return without discarding the review.
pub(super) fn observe() {
    let w = crate::projects::local::<Window>().get();
    let Some(root) = w.root.clone() else { return };
    if w.busy
        || w.directory.is_some()
        || w.provider.as_ref().is_none_or(|p| !p.id.is_empty())
        || index_busy()
        || !matches!(w.sidebar.as_deref(), Some(Response::Status { .. }))
    {
        return;
    }
    let changes = w.changes.clone();
    if model().with(|m| {
        m.busy
            || m.page.is_some()
            || (m.root.as_ref() == Some(&root) && m.changes.as_ref() == Some(&changes))
    }) {
        return;
    }
    crate::projects::after_render(move || {
        if store::git::selected().as_ref() == Some(&root)
            && !model().with_untracked(|m| m.busy || m.page.is_some())
        {
            submit(ListRequest::Refresh)
        }
    });
}

fn show(page: Page) {
    if !writing()
        && !model()
            .with_untracked(|m| m.busy && !(matches!(page, Page::New) && m.data.lists.is_empty()))
        && let Some(root) = store::git::selected()
    {
        model().update(|m| {
            m.root = Some(root.clone());
            m.page = Some(page.clone());
        })
    }
}

fn error(message: String) {
    store::notices::post(
        store::notices::Level::Error,
        message,
        Some(store::notices::Action::Git),
    );
}

fn submit(request: ListRequest) {
    crate::plugins::app_owner().run(|| submit_in_project(request))
}

fn submit_in_project(request: ListRequest) {
    let window = crate::projects::local::<Window>();
    let w = window.get_untracked();
    let Some(root) = w.root.clone() else { return };
    if !current(&w)
        || w.directory.is_some()
        || w.provider.as_ref().is_none_or(|p| !p.id.is_empty())
        || w.busy
        || writing()
        || model().with_untracked(|m| m.busy)
    {
        return;
    }
    let apply = matches!(request, ListRequest::Apply(_));
    let refresh = matches!(request, ListRequest::Refresh);
    let shelf =
        matches!(&request,ListRequest::Apply(review) if matches!(review.action,Action::Shelve));
    if let ListRequest::Preview { list, .. }
    | ListRequest::Apply(open_deveco_core::change_lists::Review { list, .. }) = &request
    {
        let data = model().with_untracked(|m| m.data.clone());
        if store::open_tabs().into_iter().any(|index| {
            store::plugin_file(index).is_some_and(|file| {
                file.dirty
                    && data.files.iter().any(|(path, assignment)| {
                        (assignment.list == *list
                            || assignment.blocks.values().any(|id| id == list))
                            && file.full_path == root.join(path)
                    })
            })
        }) {
            error(nsh_core::t!("vcs.save_first"));
            return;
        }
    }
    let state = model();
    // The task can outlive a dialog or a transient menu. Capture the
    // originating repository signals, not the focused project at completion.
    let roots = crate::projects::local::<store::git::Roots>();
    let original_page = state.with_untracked(|m| m.page.clone());
    let serial = state.with_untracked(|m| m.serial + 1);
    state.update(|m| {
        if m.root.as_ref() != Some(&root) {
            *m = Model {
                root: Some(root.clone()),
                ..Default::default()
            };
        }
        m.busy = true;
        m.refreshing = refresh;
        m.page = None;
        m.serial = serial;
        m.changes = Some(w.changes.clone());
    });
    let services = app_services();
    let source_error = nsh_core::t!("failures.git_sources");
    let draft = crate::projects::local::<Draft>().get_untracked();
    let work = root.clone();
    let pending = crate::projects::local::<IndexWrite>();
    if apply {
        pending.set(IndexWrite(true));
    }
    let blocks = if let ListRequest::Blocks(path) = &request {
        Some(path.clone())
    } else {
        None
    };
    let preview = matches!(request, ListRequest::Preview { .. });
    let activate = matches!(
        request,
        ListRequest::Activate(_)
            | ListRequest::Create { activate: true, .. }
            | ListRequest::Edit { activate: true, .. }
            | ListRequest::Move { activate: true, .. }
    );
    background_task(
        move |_| {
            let mut request = request;
            let mut warnings = Vec::new();
            if let ListRequest::Preview { list, action } = &mut request
                && matches!(action, Action::CommitWithOptions { .. })
                && draft.has_checks()
            {
                let check = ListRequest::Check {
                    list: *list,
                    action: action.clone(),
                };
                let mut sources = services
                    .project
                    .git_change_lists(&work, &check)
                    .map_err(|e| e.to_string())?
                    .sources
                    .ok_or(source_error)?;
                warnings = workflows::check_sources(&services, &work, &draft, &mut sources.files)?;
                if let Action::CommitWithOptions { prepared, .. } = action {
                    *prepared = Some(sources);
                }
            }
            services
                .project
                .git_change_lists(&work, &request)
                .map(|data| (data, warnings))
                .map_err(|e| e.to_string())
        },
        move |result| {
            if apply {
                pending.set(IndexWrite(false));
            }
            if state.with_untracked(|m| m.serial != serial) {
                return;
            }
            if !roots.with_untracked(|r| r.selected == root && r.repos.contains(&root))
                || !window.with_untracked(|latest| {
                    latest.root.as_ref() == Some(&root)
                        && latest.provider.as_ref().is_some_and(|p| p.id.is_empty())
                })
            {
                state.set(Model {
                    serial: serial + 1,
                    ..Default::default()
                });
                return;
            }
            // Only complete the move if its dialog is still waiting. Esc or
            // a project switch must not reopen a dismissed request.
            let waiting = state.with_untracked(|m| match &m.page {
                Some(Page::LoadingMove(path)) => Some(path.clone()),
                _ => None,
            });
            match result {
                Err(detail) => {
                    state.update(|m| {
                        m.busy = false;
                        m.refreshing = false;
                        if waiting.is_some() {
                            m.page = None;
                        }
                        if !apply && !refresh {
                            m.page = original_page;
                        }
                    });
                    if !refresh
                        || waiting.is_some()
                        || state.with_untracked(|m| m.mode == Some(true) || m.data.lists.len() > 1)
                    {
                        error(detail);
                    }
                    if apply {
                        store::git::refresh();
                    }
                }
                Ok((result, warnings)) => {
                    let data = Arc::new(result);
                    state.update(|m| {
                        m.busy = false;
                        m.refreshing = false;
                        if waiting.is_some() {
                            m.page = None;
                        }
                        if activate
                            || m.data.lists.is_empty()
                            || m.checked
                                .is_some_and(|id| !data.lists.iter().any(|l| l.id == id))
                        {
                            m.checked = Some(data.active);
                        }
                        m.data = data.clone();
                        if !refresh {
                            m.warnings = warnings;
                            m.mode = Some(true);
                            m.page = if let Some(path) = &blocks {
                                Some(Page::Blocks(path.clone()))
                            } else if preview {
                                Some(Page::Review)
                            } else {
                                None
                            };
                        }
                    });
                    if let Some(path) = waiting {
                        if let Some(owner) = data.files.get(&path)
                            && dialog::movable(&path)
                        {
                            dialog::open(Page::Move(Item { path, block: None }, owner.list));
                        } else {
                            error(nsh_core::t!("failures.git_expired"));
                        }
                    }
                    if apply {
                        if shelf {
                            store::refresh_after_branch_switch()
                        } else {
                            crate::projects::local::<Draft>().update(|d| {
                                d.message.clear();
                                d.amend = false;
                                d.options = Default::default();
                            });
                            store::refresh_after_branch_switch();
                            if state.with_untracked(|m| m.push) {
                                workflows::show(workflows::Dialog::Push);
                            }
                        }
                    }
                }
            }
        },
    )
}

pub(super) fn toolbar() -> AnyElement {
    view()
        .flex_row()
        .items_center()
        .child(
            icon_button(Lucide::List, tr("change_lists.title"), enabled, || {
                let next = !enabled();
                model().update(|m| m.mode = Some(next));
                if next {
                    submit(ListRequest::Refresh)
                }
            })
            .test_id("list-toggle"),
        )
        .child(
            icon_button(Lucide::Plus, tr("change_lists.new"), || false, new_list)
                .test_id("list-new"),
        )
        .into_element()
}

pub(super) fn menu(row: View, id: u64) -> AnyElement {
    let items = vec![
        context_menu_action(
            Some(Lucide::Plus),
            tr("change_lists.new"),
            Some(if nsh_core::element::apple_keys() {
                "⌘N"
            } else {
                "Ctrl+N"
            }),
            writing,
            new_list,
        )
        .into_element(),
        context_menu_action(
            None,
            tr("change_lists.activate"),
            None,
            move || writing() || model().with(|m| m.data.active == id),
            move || submit(ListRequest::Activate(id)),
        )
        .into_element(),
        context_menu_action(None, tr("change_lists.edit"), None, writing, move || {
            dialog::open(Page::Edit(id))
        })
        .into_element(),
        context_menu_action(None, tr("change_lists.shelve"), None, writing, move || {
            review(id, true)
        })
        .into_element(),
        context_menu_action(
            Some(Lucide::Trash),
            tr("change_lists.delete"),
            None,
            || writing() || model().with(|m| m.data.lists.len() <= 1),
            move || show(Page::Delete(id)),
        )
        .into_element(),
    ];
    let row = row
        .can_drop(move |value: &DragValue| {
            value.downcast_ref::<Drag>().is_some_and(|drag| {
                drag.source != id && store::git::selected().as_ref() == Some(&drag.root)
            })
        })
        .on_drop(move |event: &DragEvent| {
            if let Some(drag) = event.value.downcast_ref::<Drag>()
                && store::git::selected().as_ref() == Some(&drag.root)
            {
                submit(ListRequest::Move {
                    item: Item {
                        path: drag.path.clone(),
                        block: None,
                    },
                    list: id,
                    activate: false,
                });
            }
        });
    with_context_menu(row, items).into_element()
}

struct Drag {
    root: PathBuf,
    path: String,
    source: u64,
}
pub(super) fn draggable(row: View, root: PathBuf, path: String, source: u64) -> View {
    row.drag_value(DragValue::new(Drag { root, path, source }))
}

pub(super) fn file_actions(items: &mut Vec<AnyElement>, change: &VcsChange) {
    let path = change.path.clone();
    items.push(
        context_menu_action(
            None,
            tr("change_lists.move"),
            Some(if nsh_core::element::apple_keys() {
                "⇧⌘M"
            } else {
                "Ctrl+Shift+M"
            }),
            writing,
            move || move_to(path.clone()),
        )
        .into_element(),
    );
    if change.status == ChangeKind::Modified {
        let path = change.path.clone();
        items.push(
            context_menu_action(None, tr("change_lists.blocks"), None, writing, move || {
                submit(ListRequest::Blocks(path.clone()))
            })
            .into_element(),
        );
    }
}

pub(super) fn review(id: u64, shelf: bool) {
    let draft = crate::projects::local::<Draft>().get_untracked();
    let action = if shelf {
        Action::Shelve
    } else {
        let mut options = draft.options;
        options.amend = draft.amend;
        Action::CommitWithOptions {
            message: draft.message,
            options,
            prepared: None,
        }
    };
    submit(ListRequest::Preview { list: id, action })
}

pub(super) fn commit(push: bool) {
    if let Some(id) = checked() {
        model().update(|m| m.push = push);
        review(id, false);
    }
}

pub(super) fn commit_disabled() -> bool {
    if crate::projects::local::<Draft>().with(|d| d.amend) {
        return model().with(|m| m.busy || m.checked.is_none()) || writing();
    }
    disabled()
}

pub(super) fn disabled() -> bool {
    model().with(|m| {
        m.busy
            || m.checked.is_none_or(|id| {
                !m.data
                    .files
                    .values()
                    .any(|a| a.list == id || a.blocks.values().any(|v| *v == id))
            })
    }) || writing()
}

pub(super) fn buttons(disabled: impl Fn() -> bool + Copy + 'static) -> AnyElement {
    view()
        .w_full()
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap_1()
        .child(
            primary_button(tr("change_lists.commit"), || commit(false))
                .disabled(disabled)
                .test_id("list-commit"),
        )
        .child(
            secondary_button(tr("vcs.commit_push"), || commit(true))
                .disabled(disabled)
                .test_id("list-commit-push"),
        )
        .child(
            secondary_button(tr("change_lists.shelve"), || {
                if let Some(id) = checked() {
                    review(id, true)
                }
            })
            .disabled(self::disabled)
            .test_id("list-shelve"),
        )
        .child(view().flex_1())
        .child(tree::commit_options())
        .into_element()
}
