//! A host-owned review dialog. Reports may open a review. Every
//! mutation requires a new preview and an explicit confirmation in this UI.
mod panel;

use super::controller::{background_task, catalog, generation_is_current};
use crate::{controls::secondary_button, i18n::tr, services::app_services, store};
use nsh_core::prelude::*;
use open_deveco_core::plugin::{
    ChangeKind, ToolAction, VcsChange,
    vcs::{self, Operation, Provider, Request, Response},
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
}

#[derive(Clone, Default)]
struct Draft {
    branch: String,
    message: String,
}

fn close() {
    global::<Draft>().set(Draft::default());
    global::<Window>().update(|window| {
        *window = Window {
            serial: window.serial + 1,
            ..Default::default()
        }
    });
}

pub(crate) fn open() {
    begin(Provider::git(), Operation::Status);
}

fn begin(provider: Provider, operation: Operation) {
    global::<Draft>().set(Draft::default());
    global::<Window>().update(|window| {
        *window = Window {
            root: Some(store::current_project_root()),
            generation: catalog().generation,
            provider: Some(provider),
            serial: window.serial + 1,
            ..Default::default()
        };
    });
    run(operation);
}

fn run(operation: Operation) {
    submit(operation, false);
}

fn confirm() {
    let Some(result) = global::<Window>().with_untracked(|w| w.result.clone()) else {
        return;
    };
    if let Response::Preview(preview) = result.as_ref() {
        submit(preview.operation.clone(), true);
    }
}

fn submit(operation: Operation, confirm: bool) {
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
        || root != store::current_project_root()
    {
        return;
    }
    let confirmation = if confirm {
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
                    && (matches!(
                        operation,
                        Operation::SwitchBranch { .. } | Operation::MergeBranch { .. }
                    ) || operation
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
        provider: provider.id,
        generation: window.generation,
        operation: operation.clone(),
        git: None,
        confirmation,
    };
    global::<Window>().update(|w| {
        w.serial = serial;
        w.page = 0;
        w.busy = true;
        w.error = None;
        w.notice = None;
        w.operation = Some(operation.clone());
        w.result = None;
    });
    let worker_root = root.clone();
    let tools = app_services().plugin_tools;
    background_task(
        move |_| tools.vcs(&worker_root, request),
        move |result| {
            if root != store::current_project_root() || !generation_is_current(window.generation) {
                return;
            }
            let applied = matches!(result, Ok(Response::Applied { .. }));
            if applied
                && matches!(
                    operation,
                    Operation::SwitchBranch { .. } | Operation::MergeBranch { .. }
                )
            {
                store::refresh_after_branch_switch();
            }
            if !global::<Window>().with_untracked(|w| w.serial == serial) {
                return;
            }
            global::<Window>().update(|w| {
                w.busy = false;
                match result {
                    Ok(Response::Applied { .. }) => {}
                    Ok(data) => w.result = Some(Arc::new(data)),
                    Err(message) => w.error = Some(message),
                }
            });
            if applied {
                global::<Draft>().set(Draft::default());
                run(Operation::Status);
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
                Operation::Conflict { path: path.clone() }
            } else if staged {
                Operation::Unstage { path: path.clone() }
            } else {
                Operation::Stage { path: path.clone() }
            };
            begin(Provider::git(), operation);
        },
    )
    .into_element()
}

pub(crate) fn dialog() -> AnyElement {
    dynamic(|| {
        let window = global::<Window>().get();
        if window
            .root
            .as_ref()
            .is_none_or(|root| *root != store::current_project_root())
            || window.generation != catalog().generation
        {
            return view().into_element();
        }
        panel::render(window)
    })
    .into_element()
}

#[cfg(test)]
mod tests;
