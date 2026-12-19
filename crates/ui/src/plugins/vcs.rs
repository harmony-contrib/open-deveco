//! Shared workbench for native Git, project context actions and plugin providers.
//! A write always opens a host-owned confirmation before it can be applied.
mod menus;
mod panel;
mod repositories;
pub(crate) use menus::{branch_menu, compare, file_menu};
pub(crate) use panel::{change_color, toolbar};
pub(crate) mod graph;
pub(crate) mod merge;
mod tree;
pub(crate) mod workflows;

use super::controller::{background_task, catalog, generation_is_current};
use crate::{controls::secondary_button, i18n::tr, services::app_services, store};
use nsh_core::prelude::*;
use open_deveco_core::plugin::{
    ChangeKind, ToolAction, VcsChange,
    vcs::{self, HunkAction, Operation, Provider, Request, Response},
};
use std::{path::PathBuf, sync::Arc};

#[derive(Clone, Default)]
struct Window {
    root: Option<PathBuf>,
    generation: u64,
    provider: Option<Provider>,
    result: Option<Arc<Response>>,
    operation: Option<Operation>,
    busy: bool,
    serial: u64,
    error: Option<String>,
    notice: Option<String>,
    page: usize,
    hunk: Option<usize>,
    unified: bool,
    only: Option<String>,
    collapsed: std::collections::BTreeSet<String>,
    sidebar: Option<Arc<Response>>,
    saved_shelf: bool,
    commit: workflows::CommitIntent,
    warnings: Vec<String>,
    reviewed: bool,
    changes: Arc<Vec<VcsChange>>,
}

#[derive(Clone, Default)]
struct Draft {
    branch: String,
    message: String,
    amend: bool,
    analyze: bool,
    reformat: bool,
}

#[derive(Clone, Default)]
struct Messages(std::collections::BTreeMap<PathBuf, String>);

pub(crate) fn reset_workspace() {
    global::<Messages>().set(Messages::default());
    reset_repository(None);
}

// Draft messages belong to one repository. Never restore an old amend flag,
// single-file selection or pending write when switching back to it.
pub(crate) fn reset_repository(next: Option<&std::path::Path>) {
    let cache = global::<Messages>();
    let draft = global::<Draft>();
    if next.is_some() {
        let previous = global::<Window>().get_untracked();
        if let Some(root) = previous.root
            && previous.provider.is_some_and(|p| p.id.is_empty())
        {
            let message = draft.get_untracked().message;
            cache.update(|c| {
                if message.is_empty() {
                    c.0.remove(&root);
                } else {
                    c.0.insert(root, message);
                }
            });
        }
    }
    let message =
        cache.with_untracked(|c| next.and_then(|r| c.0.get(r)).cloned().unwrap_or_default());
    draft.set(Draft {
        message,
        ..Default::default()
    });
    global::<Window>().update(|w| {
        *w = Window {
            serial: w.serial + 1,
            ..Window::default()
        }
    });
    graph::reset();
    merge::reset();
    workflows::close();
}

pub(crate) fn open() {
    begin(Provider::git(), Operation::Status);
}

pub(crate) fn commit_available() -> bool {
    store::git::selected().is_some()
        || global::<Window>()
            .with(|w| current(w) && w.provider.as_ref().is_some_and(|p| !p.id.is_empty()))
}

pub(crate) fn toggle() {
    if store::show_left_sidebar() && store::active_left_tab() == store::LeftToolTab::Git {
        store::toggle_left_sidebar();
    } else {
        open();
    }
}

pub(crate) fn writing() -> bool {
    global::<Window>()
        .with_untracked(|w| w.busy && w.operation.as_ref().is_some_and(Operation::writes))
}

fn target(provider: &Provider) -> Option<PathBuf> {
    if provider.id.is_empty() {
        store::git::selected()
    } else {
        Some(store::current_project_root())
    }
}

fn current(window: &Window) -> bool {
    window.root.is_some()
        && window.root == window.provider.as_ref().and_then(target)
        && window.generation == catalog().generation
}

pub(crate) fn live_status(answer: Result<Response, String>) {
    let signal = global::<Window>();
    if !signal.with_untracked(|w| {
        current(w) && !w.busy && w.provider.as_ref().is_some_and(|p| p.id.is_empty())
    }) {
        return;
    }
    signal.update(|w| match answer {
        Ok(status @ Response::Status { .. }) => {
            if let Response::Status { changes, .. } = &status {
                w.changes = Arc::new(changes.clone());
            }
            if matches!(w.operation, Some(Operation::Status)) {
                w.result = Some(Arc::new(status));
                w.sidebar = w.result.clone();
                w.error = None;
                w.page = w.page.min(w.changes.len().saturating_sub(1) / panel::PAGE);
            }
        }
        Err(e) if matches!(w.operation, Some(Operation::Status)) => w.error = Some(e),
        _ => (),
    });
}

fn begin(provider: Provider, operation: Operation) {
    if provider.id.is_empty() && store::git::selected().is_none() {
        graph::open(None);
        return;
    }
    if provider.id.is_empty()
        && let Operation::History { path } = &operation
    {
        graph::open(path.clone());
        return;
    }
    if provider.id.is_empty() && matches!(operation, Operation::Branches | Operation::Graph) {
        graph::open(None);
        return;
    }
    store::git::show();
    let Some(root) = target(&provider) else {
        return;
    };
    let window = global::<Window>().get_untracked();
    if current(&window) && window.busy && window.operation.as_ref().is_some_and(Operation::writes) {
        return;
    }
    let same = current(&window)
        && window
            .provider
            .as_ref()
            .is_some_and(|p| p.id == provider.id);
    if !same && (window.provider.is_some() || !provider.id.is_empty()) {
        global::<Draft>().set(Draft::default());
    }
    global::<Window>().set(Window {
        changes: if same { window.changes } else { Arc::default() },
        collapsed: if same {
            window.collapsed
        } else {
            Default::default()
        },
        unified: window.unified,
        root: Some(root),
        generation: catalog().generation,
        provider: Some(provider),
        serial: window.serial + 1,
        ..Default::default()
    });
    if !same && !matches!(operation, Operation::Status) {
        store::git::refresh();
    }
    run(operation);
}

fn changes_worktree(operation: &Operation) -> bool {
    matches!(
        operation,
        Operation::Workflow(_)
            | Operation::Merge { .. }
            | Operation::Track { .. }
            | Operation::AbortMerge
            | Operation::SaveResolution { .. }
            | Operation::SwitchBranch { .. }
            | Operation::MergeBranch { .. }
            | Operation::Pull
            | Operation::Discard { .. }
            | Operation::Hunk {
                action: HunkAction::Discard,
                ..
            }
    )
}

enum Intent {
    Review,
    Confirm,
    Accept(merge::FileSide),
}

fn run(operation: Operation) {
    submit(operation, Intent::Review);
}

fn back() {
    if global::<Window>()
        .with_untracked(|w| matches!(w.operation, Some(Operation::SaveResolution { .. })))
    {
        close_detail();
    } else {
        run(Operation::Status);
    }
}

fn confirm() {
    let Some(result) = global::<Window>().with_untracked(|w| w.result.clone()) else {
        return;
    };
    if global::<Window>().with_untracked(|w| !w.warnings.is_empty() && !w.reviewed) {
        global::<Window>().update(|w| w.reviewed = true);
        return;
    }
    if let Response::Preview(preview) = result.as_ref() {
        submit(preview.operation.clone(), Intent::Confirm);
    }
}

fn submit(operation: Operation, intent: Intent) {
    let window = global::<Window>().get_untracked();
    let Some(root) = window.root else {
        return;
    };
    let Some(provider) = window.provider else {
        return;
    };
    if window.busy
        || !provider.supports(operation.name())
        || !generation_is_current(window.generation)
        || Some(&root) != target(&provider).as_ref()
    {
        return;
    }
    let confirmation = if matches!(intent, Intent::Confirm) {
        let Some(Response::Preview(preview)) = window.result.as_deref() else {
            return;
        };
        if preview.operation != operation {
            return;
        }
        Some(preview.clone())
    } else {
        None
    };
    if operation.writes()
        && store::open_tabs().into_iter().any(|index| {
            store::plugin_file(index).is_some_and(|file| {
                file.dirty
                    && (if provider.id.is_empty() {
                        store::git::locate(&file.full_path).is_some_and(|(base, _)| base == root)
                    } else {
                        file.full_path.starts_with(&root)
                    })
                    && ((changes_worktree(&operation) && operation.path().is_none())
                        || operation
                            .path()
                            .is_some_and(|path| file.full_path == root.join(path)))
            })
        })
    {
        global::<Window>().update(|w| w.error = Some(nsh_core::t!("vcs.save_first")));
        return;
    }
    let serial = window.serial + 1;
    let request = Request {
        provider: provider.id.clone(),
        generation: window.generation,
        operation: operation.clone(),
        git: None,
        confirmation,
    };
    global::<Window>().update(|w| {
        w.serial = serial;
        w.warnings.clear();
        w.reviewed = false;
        if !workflows::committing(&operation)
            && !matches!(
                operation,
                Operation::Workflow(vcs::Workflow::Reformat { .. })
            )
        {
            w.commit = Default::default();
        }
        if !matches!(
            operation,
            Operation::CommitDiff { .. }
                | Operation::Compare { .. }
                | Operation::Inspect { .. }
                | Operation::Diff { .. }
        ) {
            w.page = 0;
        }
        w.hunk = None;
        w.busy = true;
        w.error = None;
        w.notice = None;
        w.operation = Some(operation.clone());
        w.result = None;
    });
    let worker_root = root.clone();
    let services = app_services();
    let draft = global::<Draft>().get_untracked();
    background_task(
        move |_| {
            if request.provider.is_empty() {
                workflows::review(&services, &worker_root, &request, &draft)
            } else {
                services
                    .plugin_tools
                    .vcs(&worker_root, request)
                    .map(|r| (r, vec![]))
            }
        },
        move |outcome| {
            let (result, warnings) = match outcome {
                Ok((r, w)) => (Ok(r), w),
                Err(error) => (Err(error), vec![]),
            };
            if Some(&root) != target(&provider).as_ref()
                || !generation_is_current(window.generation)
            {
                return;
            }
            let applied = matches!(result, Ok(Response::Applied { .. }));
            if matches!(operation, Operation::Workflow(_) | Operation::Pull) && result.is_err() {
                store::git::refresh();
            }
            if applied {
                if changes_worktree(&operation) {
                    store::refresh_after_branch_switch();
                } else {
                    store::git::refresh();
                }
            }
            if !global::<Window>().with_untracked(|w| w.serial == serial) {
                return;
            }
            // Fetch the exact stages before offering a whole-file choice.
            // As with the editor, this only requests a preview.
            if let (
                Intent::Accept(side),
                Operation::MergeEditor { path },
                Ok(Response::MergeEditor(doc)),
            ) = (intent, &operation, &result)
            {
                global::<Window>().update(|w| w.busy = false);
                merge::load(doc);
                run(side.resolution(path.clone(), doc.clone()));
                return;
            }
            global::<Window>().update(|w| {
                w.busy = false;
                w.warnings = warnings;
                match result {
                    Ok(Response::Applied { .. }) => {}
                    Ok(data) => {
                        if let Response::Preview(plan) = &data
                            && matches!(
                                plan.operation,
                                Operation::Workflow(vcs::Workflow::Reformat { .. })
                            )
                        {
                            w.commit.after_format = Some(operation.clone());
                            w.operation = Some(plan.operation.clone());
                        }
                        if let Response::Snapshot(vcs::Snapshot::Changes(_)) = &data {
                            w.saved_shelf =
                                matches!(operation, Operation::Query(vcs::Query::Shelves));
                        }
                        if let Response::MergeEditor(source) = &data {
                            merge::load(source);
                        }
                        if let Response::Status { changes, .. } = &data {
                            w.changes = Arc::new(changes.clone());
                        }
                        w.result = Some(Arc::new(data));
                        if matches!(
                            w.result.as_deref(),
                            Some(
                                Response::Status { .. }
                                    | Response::History { .. }
                                    | Response::Branches { .. }
                                    | Response::Graph { .. }
                                    | Response::Snapshot(vcs::Snapshot::Changes(_))
                            )
                        ) {
                            w.sidebar = w.result.clone();
                        }
                    }
                    Err(message) => w.error = Some(message),
                }
            });
            if applied {
                if matches!(
                    operation,
                    Operation::Workflow(vcs::Workflow::Reformat { .. })
                ) && let Some(next) = window.commit.after_format
                {
                    run(next);
                    return;
                }
                let push = window.commit.push && workflows::committing(&operation);
                global::<Draft>().update(|d| match operation {
                    Operation::Commit { .. }
                    | Operation::CommitFile { .. }
                    | Operation::Amend { .. } => {
                        d.message.clear();
                        d.amend = false;
                    }
                    Operation::CreateBranch { .. } => d.branch.clear(),
                    _ => (),
                });
                global::<Window>().update(|w| w.only = None);
                run(if push {
                    Operation::Push
                } else {
                    Operation::Status
                });
                global::<Window>().update(|w| w.notice = Some(nsh_core::t!("vcs.applied")));
            }
        },
    );
}

pub(crate) fn report_actions(action: &ToolAction, _changes: &[VcsChange]) -> AnyElement {
    let generation = action.generation;
    secondary_button(tr("vcs.open"), move || {
        if generation_is_current(generation) {
            open();
        }
    })
    .into_element()
}

pub(crate) fn file_actions(action: &ToolAction, change: &VcsChange) -> AnyElement {
    let generation = action.generation;
    let path = change.path.clone();
    let conflict = change.status == ChangeKind::Conflicted;
    let staged = change.staged;
    secondary_button(
        tr(if conflict {
            "vcs.conflict"
        } else if staged {
            "vcs.unstage"
        } else {
            "vcs.stage"
        }),
        move || {
            if !generation_is_current(generation) || !vcs::valid_path(&path) {
                return;
            }
            let operation = if conflict {
                Operation::MergeEditor { path: path.clone() }
            } else if staged {
                Operation::Unstage { path: path.clone() }
            } else {
                Operation::Stage { path: path.clone() }
            };
            let Some((root, relative)) =
                store::git::locate(&store::current_project_root().join(&path))
            else {
                return;
            };
            if relative == path && root == store::current_project_root() && store::git::select(root)
            {
                begin(Provider::git(), operation);
            }
        },
    )
    .into_element()
}

pub(crate) fn has_detail() -> bool {
    store::show_left_sidebar()
        && store::active_left_tab() == store::LeftToolTab::Git
        && global::<Window>().with(|w| {
            current(w)
                && matches!(
                    w.result.as_deref(),
                    Some(
                        Response::Diff { .. }
                            | Response::Patch { .. }
                            | Response::Conflict { .. }
                            | Response::Blame { .. }
                            | Response::Preview(_)
                    )
                )
        })
}

fn close_detail() {
    global::<Window>().update(|w| {
        if let Some(Operation::SaveResolution { path, original, .. }) = &w.operation {
            w.result = Some(Arc::new(Response::MergeEditor(original.clone())));
            w.operation = Some(Operation::MergeEditor { path: path.clone() });
            w.error = None;
            return;
        }
        w.result = w.sidebar.clone();
        w.operation = Some(match w.sidebar.as_deref() {
            Some(Response::History { .. }) => Operation::History {
                path: w
                    .operation
                    .as_ref()
                    .and_then(Operation::path)
                    .map(str::to_owned),
            },
            Some(Response::Graph { .. }) => Operation::Graph,
            Some(Response::Branches { .. }) => Operation::Branches,
            _ => Operation::Status,
        });
        w.error = None;
    });
}

pub(crate) fn detail() -> AnyElement {
    dynamic(|| panel::detail(&global::<Window>().get())).into_element()
}

pub(crate) fn sidebar() -> AnyElement {
    dynamic(|| {
        let w = global::<Window>().get();
        if w.provider.as_ref().is_none_or(|p| p.id.is_empty()) && store::git::selected().is_none() {
            return repositories::empty();
        }
        if !current(&w) {
            return secondary_button(tr("vcs.open"), open).into_element();
        }
        panel::render(w)
    })
    .into_element()
}

#[cfg(test)]
mod tests;
