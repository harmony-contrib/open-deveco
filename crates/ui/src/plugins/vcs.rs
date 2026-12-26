//! Shared workbench for native Git, project context actions and plugin providers.
//! Native index checkboxes apply an exact reviewed selection in one step.
//! Guest writes and destructive actions still require host confirmation.
pub(crate) mod annotate;
mod branches;
pub(crate) mod diff_tabs;
use diff_tabs::{edit_change, preview_change};
mod lists;

pub(crate) fn active_search_list() -> (String, std::collections::BTreeSet<PathBuf>) {
    let snapshot = lists::search_snapshot();
    let changes = store::git::selected().unwrap_or_else(store::current_project_root);
    let name = snapshot
        .lists
        .iter()
        .find(|l| l.id == snapshot.active)
        .map(lists::title)
        .unwrap_or_else(|| nsh_core::t!("vcs.changes"));
    let files = snapshot
        .files
        .iter()
        .filter(|(_, assignment)| {
            assignment.list == snapshot.active
                || assignment.blocks.values().any(|id| *id == snapshot.active)
        })
        .map(|(path, _)| changes.join(path))
        .collect();
    (name, files)
}
mod menus;
mod panel;
mod preview;
mod repositories;
mod sync;
pub(crate) use branches::{branch_menu, status_menu};
pub(crate) use menus::{compare, directory_menu, file_floating_menu, file_menu};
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
    joint: Option<Arc<open_deveco_core::git_sync::Plan>>,
    operation: Option<Operation>,
    busy: bool,
    serial: u64,
    error: Option<String>,
    notice: Option<String>,
    page: usize,
    hunk: Option<usize>,
    unified: bool,
    only: Option<String>,
    directory: Option<String>,
    sidebar: Option<Arc<Response>>,
    saved_shelf: bool,
    commit: workflows::CommitIntent,
    warnings: Vec<String>,
    reviewed: bool,
    changes: Arc<Vec<VcsChange>>,
}

impl Window {
    fn update_changes(&mut self, changes: &[VcsChange]) {
        self.changes = match (self.directory.as_deref(), self.root.as_deref()) {
            (Some(directory), Some(root)) => Arc::new(menus::directory_changes(
                root,
                directory,
                &store::git::roots().repos,
                changes,
            )),
            (None, _) => Arc::new(changes.to_vec()),
            (Some(_), None) => Arc::default(),
        };
        self.page = self
            .page
            .min(self.changes.len().saturating_sub(1) / panel::PAGE);
    }
}

#[derive(Clone, Default)]
struct Draft {
    branch: String,
    message: String,
    amend: bool,
    analyze: bool,
    reformat: bool,
    optimize: bool,
    linter: bool,
    todo: bool,
    options: vcs::CommitOptions,
}

#[derive(Clone, Default)]
struct Messages(std::collections::BTreeMap<PathBuf, String>);

pub(crate) fn reset_workspace() {
    diff_tabs::reset();
    repositories::reset_sync();
    crate::projects::local::<Messages>().set(Messages::default());
    reset_repository(None);
}

// Draft messages belong to one repository. Never restore an old amend flag,
// single-file selection or pending write when switching back to it.
pub(crate) fn reset_repository(next: Option<&std::path::Path>) {
    let cache = crate::projects::local::<Messages>();
    let draft = crate::projects::local::<Draft>();
    if next.is_some() {
        let previous = crate::projects::local::<Window>().get_untracked();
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
    crate::projects::local::<Window>().update(|w| {
        *w = Window {
            serial: w.serial + 1,
            ..Window::default()
        }
    });
    preview::clear::<false>(true);
    diff_tabs::repository_changed(next);
    graph::reset();
    lists::reset();
    merge::reset();
    workflows::reset_saved();
    workflows::close();
}

pub(crate) fn open() {
    begin(Provider::git(), Operation::Status);
}

pub(crate) fn commit_available() -> bool {
    store::git::selected().is_some()
        || crate::projects::local::<Window>()
            .with(|w| current(w) && w.provider.as_ref().is_some_and(|p| !p.id.is_empty()))
}

pub(crate) fn toggle() {
    if store::LeftToolTab::Git.visible() {
        store::select_left_stripe_tab(store::LeftToolTab::Git);
    } else {
        open();
    }
}

pub(crate) fn writing() -> bool {
    index_busy()
        || crate::projects::local::<Window>()
            .with(|w| w.busy && w.operation.as_ref().is_some_and(Operation::writes))
}

// Keep index activity independent of the panel's preview, selection, and
// draft. A gutter action also works without opening the Commit tool window.
#[derive(Clone, Default)]
struct IndexWrite(bool);

fn index_busy() -> bool {
    crate::projects::local::<IndexWrite>().with(|write| write.0)
}

fn owned_file(root: &std::path::Path, path: &str) -> bool {
    vcs::valid_path(path)
        && store::git::locate(&root.join(path))
            .is_some_and(|(owner, relative)| owner == root && relative == path)
}

pub(crate) fn review_hunk(root: &std::path::Path, operation: Operation) -> bool {
    if !matches!(&operation, Operation::Hunk { path, action: HunkAction::Discard, .. } if owned_file(root, path))
        || writing()
        || !store::git::select(root.to_owned())
    {
        return false;
    }
    begin(Provider::git(), operation);
    true
}

pub(crate) fn stage_hunk(root: &std::path::Path, operation: Operation) -> bool {
    if !matches!(&operation, Operation::Hunk { path, action: HunkAction::Stage | HunkAction::Unstage, .. } if owned_file(root, path))
    {
        return false;
    }
    apply_index(root, operation)
}

fn stage_selection(root: &std::path::Path, changes: Vec<VcsChange>) {
    let window = crate::projects::local::<Window>().get_untracked();
    if !current(&window)
        || window.busy
        || window.root.as_deref() != Some(root)
        || window.provider.is_none_or(|p| !p.id.is_empty())
        || changes.is_empty()
    {
        return;
    }
    // Only accept rows still present in this exact (possibly directory-
    // scoped) view, including both paths of a rename.
    let visible = window
        .changes
        .iter()
        .map(|c| ((c.path.as_str(), c.staged), c))
        .collect::<std::collections::BTreeMap<_, _>>();
    if changes.iter().any(|c| {
        c.status == ChangeKind::Conflicted
            || visible.get(&(c.path.as_str(), c.staged)).copied() != Some(c)
            || !owned_file(root, &c.path)
            || c.previous
                .as_deref()
                .is_some_and(|old| !owned_file(root, old))
    }) {
        return;
    }
    apply_index(root, Operation::StageGroup { changes });
}

fn apply_index(root: &std::path::Path, operation: Operation) -> bool {
    super::app_owner().run(|| apply_index_in_project(root, operation))
}

fn apply_index_in_project(root: &std::path::Path, operation: Operation) -> bool {
    if writing() {
        return false;
    }
    let touches = |path: &std::path::Path| match &operation {
        Operation::StageGroup { changes } => changes.iter().any(|c| {
            path == root.join(&c.path)
                || c.previous
                    .as_deref()
                    .is_some_and(|old| path == root.join(old))
        }),
        Operation::Hunk { path: name, .. } => path == root.join(name),
        _ => false,
    };
    if store::open_tabs().into_iter().any(|index| {
        store::plugin_file(index).is_some_and(|file| file.dirty && touches(&file.full_path))
    }) {
        store::notices::post(
            store::notices::Level::Error,
            nsh_core::t!("vcs.save_first"),
            Some(store::notices::Action::Git),
        );
        return false;
    }
    let generation = catalog().generation;
    let project = app_services().project;
    let root = root.to_owned();
    let callback_root = root.clone();
    let refresh_path = operation.path().map(str::to_owned);
    let pending = crate::projects::local::<IndexWrite>();
    pending.set(IndexWrite(true));
    background_task(
        move |_| {
            let call =
                |request: &Request| project.git_vcs(&root, request).map_err(|e| e.to_string());
            Ok(apply_index_snapshot(operation, generation, call))
        },
        move |result| {
            pending.set(IndexWrite(false));
            store::git::refresh();
            let outcome = result.unwrap_or_else(|detail| Err(IndexFailure::Backend(detail)));
            if outcome.is_ok() {
                if let Some(path) = refresh_path.as_deref() {
                    diff_tabs::refresh_path(&callback_root, path);
                } else {
                    diff_tabs::refresh_for_status(&callback_root, &[]);
                }
            }
            if let Err(error) = outcome {
                let message = match error {
                    IndexFailure::State(key) => nsh_core::t!(key),
                    IndexFailure::Backend(detail) => detail,
                };
                store::notices::post(
                    store::notices::Level::Error,
                    message,
                    Some(store::notices::Action::Git),
                );
            }
        },
    );
    true
}

// The backend rechecks the entire plan under its write lock. Do not accept
// a provider-supplied preview or a replacement operation here.
#[derive(Debug)]
enum IndexFailure {
    State(&'static str),
    Backend(String),
}

fn apply_index_snapshot(
    operation: Operation,
    generation: u64,
    call: impl Fn(&Request) -> Result<Response, String>,
) -> Result<(), IndexFailure> {
    if !matches!(
        operation,
        Operation::StageGroup { .. }
            | Operation::Hunk {
                action: HunkAction::Stage | HunkAction::Unstage,
                ..
            }
    ) {
        return Err(IndexFailure::State("failures.git_selection"));
    }
    let mut request = Request {
        operation,
        provider: String::new(),
        generation,
        confirmation: None,
        git: None,
    };
    let Response::Preview(plan) = call(&request).map_err(IndexFailure::Backend)? else {
        return Err(IndexFailure::State("failures.git_snapshot"));
    };
    if !plan.provider.is_empty()
        || plan.generation != generation
        || plan.operation != request.operation
    {
        return Err(IndexFailure::State("failures.git_changed"));
    }
    request.confirmation = Some(plan);
    match call(&request).map_err(IndexFailure::Backend)? {
        Response::Applied { .. } => Ok(()),
        _ => Err(IndexFailure::State("failures.git_update")),
    }
}

fn target(provider: &Provider) -> Option<PathBuf> {
    if provider.id.is_empty() {
        store::git::selected()
    } else {
        Some(store::current_project_root())
    }
}

fn current(window: &Window) -> bool {
    let Some(provider) = &window.provider else {
        return false;
    };
    // Native Git belongs to the selected repository. Only plugin providers
    // expire when the extension catalog is replaced.
    window.root.is_some()
        && window.root == target(provider)
        && (provider.id.is_empty() || window.generation == catalog().generation)
}

pub(crate) fn live_status(answer: Result<Response, String>) {
    let selected_root = store::git::selected();
    match &answer {
        Ok(Response::Status { changes, .. }) => {
            lists::refresh_search(changes);
            if let Some(root) = &selected_root {
                diff_tabs::refresh_for_status(root, changes);
            }
        }
        Err(_) => {
            if let Some(root) = &selected_root {
                diff_tabs::mark_stale(root);
            }
        }
        _ => {}
    }
    let signal = crate::projects::local::<Window>();
    if !signal.with_untracked(|w| {
        current(w) && !w.busy && w.provider.as_ref().is_some_and(|p| p.id.is_empty())
    }) {
        return;
    }
    // A periodic status poll must not remount a focused message field or
    // jump a scrolled tree back to the first row when nothing changed.
    if signal.with_untracked(|w| {
        w.error.is_none()
            && matches!(w.operation, Some(Operation::Status))
            && matches!(&answer, Ok(status) if w.result.as_deref() == Some(status))
    }) {
        return;
    }
    signal.update(|w| match answer {
        Ok(status @ Response::Status { .. }) => {
            if let Response::Status { changes, .. } = &status {
                w.update_changes(changes);
            }
            if matches!(w.operation, Some(Operation::Status)) {
                w.result = Some(Arc::new(status));
                w.sidebar = w.result.clone();
                w.error = None;
            }
        }
        Err(e) if matches!(w.operation, Some(Operation::Status)) => w.error = Some(e),
        _ => (),
    });
}

fn begin(provider: Provider, operation: Operation) {
    if provider.id.is_empty() && matches!(operation, Operation::Push) && !repositories::enabled() {
        workflows::show(workflows::Dialog::Push);
        return;
    }
    begin_in(provider, operation, None);
}

fn begin_in(provider: Provider, operation: Operation, directory: Option<String>) {
    super::app_owner().run(|| begin_in_project(provider, operation, directory))
}

fn begin_in_project(provider: Provider, operation: Operation, directory: Option<String>) {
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
    let window = crate::projects::local::<Window>().get_untracked();
    if index_busy()
        || (current(&window)
            && window.busy
            && window.operation.as_ref().is_some_and(Operation::writes))
    {
        return;
    }
    let same = current(&window)
        && window
            .provider
            .as_ref()
            .is_some_and(|p| p.id == provider.id);
    if !same && (window.provider.is_some() || !provider.id.is_empty()) {
        crate::projects::local::<Draft>().set(Draft::default());
    }
    crate::projects::local::<Window>().set(Window {
        changes: if same && directory == window.directory {
            window.changes
        } else {
            Arc::default()
        },
        directory,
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
    if matches!(
        operation,
        Operation::Workflow(
            vcs::Workflow::Commit { .. }
                | vcs::Workflow::Push(_)
                | vcs::Workflow::FetchAll
                | vcs::Workflow::DeleteRemoteBranch { .. }
                | vcs::Workflow::CreateBranchFrom {
                    checkout: false,
                    ..
                }
                | vcs::Workflow::RenameBranch { .. }
                | vcs::Workflow::ForceDeleteBranch { .. }
                | vcs::Workflow::UpdateBranch { .. }
                | vcs::Workflow::FetchRemote { .. }
                | vcs::Workflow::PushUpTo { .. }
                | vcs::Workflow::ExportCommit { .. }
        )
    ) {
        return false;
    }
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
    SinglePush,
    JointPush(Vec<PathBuf>),
    Accept(merge::FileSide),
}

fn run(operation: Operation) {
    submit(operation, Intent::Review);
}

fn back() {
    if crate::projects::local::<Window>()
        .with_untracked(|w| matches!(w.operation, Some(Operation::SaveResolution { .. })))
    {
        close_detail();
    } else {
        run(Operation::Status);
    }
}

fn confirm() {
    let Some(result) = crate::projects::local::<Window>().with_untracked(|w| w.result.clone())
    else {
        return;
    };
    if crate::projects::local::<Window>().with_untracked(|w| !w.warnings.is_empty() && !w.reviewed)
    {
        crate::projects::local::<Window>().update(|w| w.reviewed = true);
        return;
    }
    if let Response::Preview(preview) = result.as_ref() {
        submit(preview.operation.clone(), Intent::Confirm);
    }
}

// Pull/Update also contact the upstream during review (ls-remote).
// Other native transfers only start after host confirmation.
fn transfer_title(request: &Request) -> Option<&'static str> {
    if !request.provider.is_empty() {
        return None;
    }
    match &request.operation {
        Operation::Pull => Some("vcs.pull"),
        Operation::Workflow(vcs::Workflow::Update { .. }) => Some("vcs.update"),
        _ if request.confirmation.is_none() => None,
        Operation::Fetch
        | Operation::Workflow(
            vcs::Workflow::SetRemote { fetch: true, .. }
            | vcs::Workflow::FetchAll
            | vcs::Workflow::UpdateSubmodules,
        ) => Some("vcs.fetch"),
        Operation::Push
        | Operation::Workflow(
            vcs::Workflow::PushTag { .. }
            | vcs::Workflow::Push(_)
            | vcs::Workflow::DeleteRemoteBranch { .. },
        ) => Some("vcs.push"),
        _ => None,
    }
}

pub(super) fn dirty_editor_buffers(
    root: &std::path::Path,
    joint: Option<&[PathBuf]>,
    provider: &Provider,
    operation: &Operation,
) -> bool {
    operation.writes()
        && store::open_tabs().into_iter().any(|index| {
            store::plugin_file(index).is_some_and(|file| {
                file.dirty
                    && (if provider.id.is_empty() {
                        store::git::locate(&file.full_path).is_some_and(|(base, _)| {
                            joint.map_or(base == root, |roots| roots.contains(&base))
                        })
                    } else {
                        file.full_path.starts_with(root)
                    })
                    && ((changes_worktree(operation) && operation.path().is_none())
                        || (joint.is_some() && matches!(operation, Operation::CreateBranch { .. }))
                        || operation
                            .path()
                            .is_some_and(|path| file.full_path == root.join(path)))
            })
        })
}

fn submit(operation: Operation, intent: Intent) {
    // Marking the window busy can unmount the initiating row, confirmation
    // form or merge dialog. Keep the entire dispatch, including nested
    // review and refresh requests, on the originating project's owner.
    super::app_owner().run(|| submit_in_project(operation, intent))
}

fn submit_in_project(operation: Operation, intent: Intent) {
    let window = crate::projects::local::<Window>().get_untracked();
    let Some(root) = window.root else {
        return;
    };
    let Some(provider) = window.provider else {
        return;
    };
    if window.busy
        || (index_busy() && operation.writes())
        || !provider.supports(operation.name())
        || (!provider.id.is_empty() && !generation_is_current(window.generation))
        || Some(&root) != target(&provider).as_ref()
        || (window.directory.is_some()
            && operation.writes()
            && operation.path().is_none_or(|path| {
                !window.changes.iter().any(|c| c.path == path)
                    || store::git::locate(&root.join(path)).is_none_or(|(owner, _)| owner != root)
            }))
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
    let joint = if provider.id.is_empty()
        && window.directory.is_none()
        && open_deveco_core::git_sync::supported(&operation)
    {
        match sync::scope(
            &intent,
            window.joint.as_deref(),
            &store::git::roots().repos,
            repositories::enabled(),
        ) {
            Ok(roots) => roots,
            Err(()) => {
                crate::projects::local::<Window>().update(|w| {
                    w.error = Some(nsh_core::t!("failures.git_expired"));
                    w.joint = None;
                    w.result = None;
                });
                return;
            }
        }
    } else {
        None
    };
    if dirty_editor_buffers(&root, joint.as_deref(), &provider, &operation) {
        crate::projects::local::<Window>()
            .update(|w| w.error = Some(nsh_core::t!("vcs.save_first")));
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
    crate::projects::local::<Window>().update(|w| {
        w.serial = serial;
        w.joint = None;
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
    if let Some(roots) = joint {
        let approved = window.joint.filter(|_| request.confirmation.is_some());
        return sync::submit(root, request, roots, approved, serial, window.commit.push);
    }
    let transfer = transfer_title(&request).map(|name| store::tasks::start_remote(name, &root));
    let job = transfer.clone();
    let worker_root = root.clone();
    let services = app_services();
    let draft = crate::projects::local::<Draft>().get_untracked();
    let source_error = nsh_core::t!("failures.git_sources");
    let expired = nsh_core::t!("failures.git_expired");
    let previous_branch = provider
        .id
        .is_empty()
        .then(|| store::git::current_branch_for(&root))
        .flatten();
    background_task(
        move |_| {
            if request.provider.is_empty() {
                workflows::review(
                    &services,
                    &worker_root,
                    &request,
                    &draft,
                    transfer.as_ref().map(|(_, task)| task),
                    source_error,
                    expired,
                )
            } else {
                services
                    .plugin_tools
                    .vcs(&worker_root, request)
                    .map(|r| (r, vec![]))
            }
        },
        move |outcome| {
            let cancelled = job.is_some_and(|(id, task)| {
                store::tasks::finish(id);
                task.cancelled()
            });
            let (result, warnings) = match outcome {
                Ok((r, w)) => (Ok(r), w),
                Err(error) => (Err(error), vec![]),
            };
            if Some(&root) != target(&provider).as_ref()
                || (!provider.id.is_empty() && !generation_is_current(window.generation))
            {
                return;
            }
            let applied = matches!(result, Ok(Response::Applied { .. }));
            if matches!(operation, Operation::Workflow(_) | Operation::Pull) && result.is_err() {
                store::git::refresh();
            }
            if applied {
                if provider.id.is_empty() {
                    store::git::apply_branch_operation(
                        &root,
                        &operation,
                        previous_branch.as_deref(),
                    );
                }
                if changes_worktree(&operation) {
                    store::refresh_after_branch_switch();
                } else {
                    store::git::refresh();
                }
                if provider.id.is_empty() {
                    if let Some(path) = operation.path() {
                        diff_tabs::refresh_path(&root, path);
                    } else {
                        diff_tabs::refresh_for_status(&root, &[]);
                    }
                }
            }
            if !crate::projects::local::<Window>().with_untracked(|w| w.serial == serial) {
                return;
            }
            if let Ok(Response::Snapshot(vcs::Snapshot::PushTarget { target, .. })) = &result {
                workflows::seed_push(target);
            }
            let remaining_conflicts = if matches!(operation, Operation::Status) {
                match &result {
                    Ok(Response::Status { changes, .. }) => Some(
                        changes
                            .iter()
                            .filter(|change| change.status == ChangeKind::Conflicted)
                            .count(),
                    ),
                    _ => None,
                }
            } else {
                None
            };
            // Fetch the exact stages before offering a whole-file choice.
            // As with the editor, this only requests a preview.
            if let (
                Intent::Accept(side),
                Operation::MergeEditor { path },
                Ok(Response::MergeEditor(doc)),
            ) = (intent, &operation, &result)
            {
                crate::projects::local::<Window>().update(|w| w.busy = false);
                merge::load(doc);
                run(side.resolution(path.clone(), doc.clone()));
                return;
            }
            if matches!(operation, Operation::Query(vcs::Query::Details { .. }))
                && let Ok(Response::Snapshot(vcs::Snapshot::Details { message, .. })) = &result
            {
                workflows::seed_reword(message);
            }
            let refreshed = if provider.id.is_empty() {
                match &result {
                    Ok(Response::Status { changes, .. }) => Ok(Some(changes.clone())),
                    Err(_) if matches!(operation, Operation::Status) && !cancelled => Err(()),
                    _ => Ok(None),
                }
            } else {
                Ok(None)
            };
            crate::projects::local::<Window>().update(|w| {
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
                            w.update_changes(changes);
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
                    Err(message) if cancelled => {
                        log::debug!("Git transfer after cancellation: {message}");
                        w.notice = Some(nsh_core::t!("tasks.cancelled"));
                    }
                    Err(message) => {
                        store::notices::post(
                            store::notices::Level::Error,
                            message.clone(),
                            Some(store::notices::Action::Git),
                        );
                        w.error = Some(message);
                    }
                }
            });
            match refreshed {
                Ok(Some(changes)) => diff_tabs::refresh_for_status(&root, &changes),
                Err(()) => diff_tabs::mark_stale(&root),
                Ok(None) => {}
            }
            if let Some(remaining) = remaining_conflicts
                && merge::take_resolution_pending()
            {
                merge::after_status(remaining);
            }
            if applied {
                store::notices::post(
                    store::notices::Level::Success,
                    nsh_core::t!("vcs.applied"),
                    Some(store::notices::Action::Git),
                );
                if matches!(
                    operation,
                    Operation::Workflow(vcs::Workflow::Reformat { .. })
                ) && let Some(next) = window.commit.after_format
                {
                    run(next);
                    return;
                }
                let push = window.commit.push && workflows::committing(&operation);
                crate::projects::local::<Draft>().update(|d| match operation {
                    Operation::Commit { .. }
                    | Operation::Workflow(vcs::Workflow::Commit { .. })
                    | Operation::CommitFile { .. }
                    | Operation::Amend { .. } => {
                        d.message.clear();
                        d.amend = false;
                        d.options = Default::default();
                    }
                    Operation::CreateBranch { .. } => d.branch.clear(),
                    _ => (),
                });
                crate::projects::local::<Window>().update(|w| w.only = None);
                if matches!(
                    operation,
                    Operation::SaveResolution { .. }
                        | Operation::Workflow(vcs::Workflow::ResolveNonConflicting)
                ) {
                    merge::resolution_applied();
                }
                if push {
                    if repositories::enabled() {
                        submit(Operation::Push, Intent::SinglePush);
                    } else {
                        workflows::show(workflows::Dialog::Push);
                    }
                } else {
                    run(Operation::Status);
                }
                crate::projects::local::<Window>()
                    .update(|w| w.notice = Some(nsh_core::t!("vcs.applied")));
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
    store::LeftToolTab::Git.visible()
        && crate::projects::local::<Window>().with(|w| {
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
    crate::projects::local::<Window>().update(|w| {
        if let Some(Operation::SaveResolution { path, original, .. }) = &w.operation {
            w.result = Some(Arc::new(Response::MergeEditor(original.clone())));
            w.operation = Some(Operation::MergeEditor { path: path.clone() });
            w.error = None;
            return;
        }
        w.joint = None;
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
            Some(Response::Snapshot(vcs::Snapshot::Changes(_))) => {
                Operation::Query(if w.saved_shelf {
                    vcs::Query::Shelves
                } else {
                    vcs::Query::Stashes
                })
            }
            _ => Operation::Status,
        });
        w.error = None;
    });
}

pub(crate) fn detail() -> AnyElement {
    dynamic(|| panel::detail(&crate::projects::local::<Window>().get())).into_element()
}

pub(crate) fn sidebar() -> AnyElement {
    let cursor = tree::Cursor::new();
    let list_mode = computed(lists::enabled);
    effect(lists::observe);
    dynamic(move || {
        let w = crate::projects::local::<Window>().get();
        if w.provider.as_ref().is_none_or(|p| p.id.is_empty()) && store::git::selected().is_none() {
            return repositories::empty();
        }
        if !current(&w) {
            return secondary_button(tr("vcs.open"), open).into_element();
        }
        panel::render(w, cursor, list_mode.get())
    })
    .into_element()
}

#[cfg(test)]
mod tests;
