//! Native Git tool-window commands, reviewed through the same provider as
//! the change tree. Dialogs are bound to the selected repository.
mod commit;
mod dialogs;
mod saved;
use super::*;
use crate::{
    controls::{icon_button, option_checkbox, primary_button, tab_list},
    icons::Lucide,
};
pub(super) use commit::{CommitIntent, check_sources, committing, review, submit_commit};
use nsh_base::theme;
use open_deveco_core::{
    PullStrategy,
    plugin::vcs::{
        PatchSource, Progress, Query, ReplayAction, ReplayStep, ResetMode, Restore, Resume,
        SavedChange, Snapshot, Workflow,
    },
};

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum Dialog {
    #[default]
    Operations,
    Update,
    Remotes,
    PushTag,
    Push,
    RenameBranch,
    Submodules,
    DefineRemote,
    NewWorktree,
    Worktrees,
    Reset,
    Rebase,
    Interactive,
    Tag,
    Checkout,
    Stash,
    Shelve,
    Export,
    UnstashAs,
    Apply,
    Compare,
    CompareBranches,
    NewBranch,
    Reword,
    ExportCommit,
    PushUpTo,
    BrowseRevision,
    Messages,
    Checks,
}

impl Dialog {
    pub(crate) fn key(self) -> &'static str {
        match self {
            Self::Operations => "vcs.operations",
            Self::Update => "vcs.update",
            Self::Remotes => "vcs.manage_remotes",
            Self::Push => "vcs.push",
            Self::RenameBranch => "vcs.rename_branch",
            Self::Submodules => "vcs.submodules",
            Self::PushTag => "vcs.push_tag",
            Self::DefineRemote => "vcs.define_remote",
            Self::NewWorktree => "vcs.new_worktree",
            Self::Worktrees => "vcs.worktrees",
            Self::Reset => "vcs.reset_head",
            Self::Rebase => "vcs.rebase",
            Self::Interactive => "vcs.interactive",
            Self::Tag => "vcs.new_tag",
            Self::Checkout => "vcs.checkout",
            Self::Stash => "vcs.stash",
            Self::Shelve => "vcs.shelve",
            Self::Export => "vcs.create_patch",
            Self::UnstashAs => "vcs.unstash_as_branch",
            Self::Apply => "vcs.apply_patch",
            Self::Compare => "vcs.compare_ref",
            Self::CompareBranches => "vcs.compare_branches",
            Self::NewBranch => "vcs.new_branch",
            Self::Reword => "vcs.edit_commit_message",
            Self::ExportCommit => "vcs.create_patch_commit",
            Self::PushUpTo => "vcs.push_up_to_here",
            Self::BrowseRevision => "vcs.browse_revision",
            Self::Messages => "vcs.messages",
            Self::Checks => "vcs.options",
        }
    }
}

pub(super) fn title(flow: &Workflow) -> &'static str {
    match flow {
        Workflow::Update { .. } => "vcs.update",
        Workflow::Commit { options, .. } => {
            if options.amend {
                "vcs.amend"
            } else {
                "vcs.commit_tab"
            }
        }
        Workflow::Push(_) => "vcs.push",
        Workflow::FetchAll => "vcs.fetch_all",
        Workflow::CreateBranchFrom { .. } => "vcs.new_branch",
        Workflow::RenameBranch { .. } => "vcs.rename_branch",
        Workflow::ForceDeleteBranch { .. } => "vcs.force_delete",
        Workflow::DeleteRemoteBranch { .. } => "vcs.delete_remote",
        Workflow::CheckoutRebase { .. } => "vcs.checkout_rebase",
        Workflow::MergeRef { .. } => "vcs.merge_into",
        Workflow::UpdateBranch { .. } => "vcs.update_action",
        Workflow::FetchRemote { .. } => "vcs.fetch",
        Workflow::Revert { .. } => "vcs.revert_commit",
        Workflow::RewordCommit { .. } => "vcs.edit_commit_message",
        Workflow::UndoCommit { .. } => "vcs.undo_commit",
        Workflow::FixupCommit { squash, .. } => {
            if *squash {
                "vcs.squash_into"
            } else {
                "vcs.fixup_commit"
            }
        }
        Workflow::DropCommit { .. } => "vcs.drop_commit",
        Workflow::PushUpTo { .. } => "vcs.push_up_to_commit",
        Workflow::ExportCommit { .. } => "vcs.create_patch_commit",
        Workflow::UpdateSubmodules => "vcs.update_submodules",
        Workflow::SetRemote { .. } => "vcs.define_remote",
        Workflow::RemoveRemote { .. } => "vcs.remove_remote",
        Workflow::CherryPick { .. } => "vcs.cherry_pick",
        Workflow::Rebase { .. } => "vcs.rebase",
        Workflow::Resume { action, .. } => resume_title(*action),
        Workflow::Reset { .. } => "vcs.reset_head",
        Workflow::Checkout { .. } => "vcs.checkout",
        Workflow::Tag { .. } => "vcs.new_tag",
        Workflow::DeleteTag { .. } => "vcs.delete_tag",
        Workflow::PushTag { .. } => "vcs.push_tag",
        Workflow::AddWorktree { .. } => "vcs.new_worktree",
        Workflow::RemoveWorktree { .. } => "vcs.remove_worktree",
        Workflow::Stash { .. } => "vcs.stash",
        Workflow::StashFiles { .. } => "vcs.stash_selected",
        Workflow::Restore { shelf, action, .. } => restore_title(*shelf, *action),
        Workflow::RestoreSelected { shelf, action, .. } => match action {
            Restore::Apply => "vcs.apply_selected",
            Restore::Pop if *shelf => "vcs.unshelve_selected",
            Restore::Pop => "vcs.pop",
            Restore::Drop => "vcs.drop",
        },
        Workflow::UnstashBranch { .. } => "vcs.unstash_as_branch",
        Workflow::ClearStashes => "vcs.clear_stashes",
        Workflow::Shelve { .. } => "vcs.shelve",
        Workflow::Export { .. } => "vcs.create_patch",
        Workflow::Ignore { .. } => "vcs.add_to_gitignore",
        Workflow::DeleteUntracked { .. } => "vcs.delete_untracked",
        Workflow::Discard { .. } => "vcs.rollback",
        Workflow::ResolveNonConflicting => "merge_view.apply_non_conflicting",
        Workflow::Apply(_) => "vcs.apply_patch",
        Workflow::Reformat { .. } => "vcs.reformat",
    }
}

#[derive(Default, Clone)]
struct Route {
    root: Option<PathBuf>,
    page: Dialog,
}

#[derive(Default, Clone)]
struct Fields {
    previous: Option<String>,
    id: String,
    shelf: bool,
    reference: String,
    name: String,
    location: String,
    branch: String,
    reset: ResetMode,
    flag: bool,
    lease: bool,
    excluded: std::collections::BTreeSet<String>,
    steps: Vec<ReplayStep>,
    loaded: bool,
}

#[derive(Default, Clone)]
struct CheckoutFlow {
    serial: u64,
    busy: bool,
    error: Option<String>,
    preview: Option<vcs::Preview>,
}

fn reset_checkout_flow() {
    crate::projects::local::<CheckoutFlow>().update(|c| {
        *c = CheckoutFlow {
            serial: c.serial.wrapping_add(1),
            ..Default::default()
        };
    });
}

pub(crate) fn visible() -> bool {
    lists::visible()
        || crate::projects::local::<Route>()
            .with(|r| r.root.is_some() && r.root == store::git::selected())
}

pub(crate) fn dialog() -> AnyElement {
    if lists::visible() {
        lists::dialog()
    } else {
        dialogs::dialog()
    }
}

pub(crate) fn close() {
    lists::close();
    crate::projects::local::<Route>().set(Route::default());
    crate::projects::local::<Fields>().set(Fields::default());
    reset_checkout_flow();
}

fn select_page(page: Dialog) {
    crate::projects::local::<Route>().set(Route {
        root: store::git::selected(),
        page,
    });
}

pub(crate) fn show(page: Dialog) {
    at(
        page,
        if matches!(page, Dialog::Rebase | Dialog::Checkout) {
            String::new()
        } else {
            "HEAD".into()
        },
    );
}

/// Open a selection-backed dialog with exactly the rows chosen in the change
/// tree. Other eligible rows stay visible but unchecked.
pub(crate) fn show_paths(page: Dialog, paths: Vec<String>) {
    let eligible = crate::projects::local::<Window>()
        .with_untracked(|window| dialogs::path_list(&window.changes, page, false));
    let wanted = paths
        .into_iter()
        .filter(|path| eligible.contains(path))
        .collect::<std::collections::BTreeSet<_>>();
    let excluded = eligible.difference(&wanted).cloned().collect();
    show(page);
    if matches!(page, Dialog::Stash | Dialog::Shelve | Dialog::Export) {
        crate::projects::local::<Fields>().update(|fields| {
            fields.excluded = excluded;
        });
    }
}

pub(super) fn show_unstash_as(shelf: bool, id: String) {
    crate::projects::local::<Fields>().set(Fields {
        id,
        shelf,
        ..Default::default()
    });
    select_page(Dialog::UnstashAs);
}

pub(super) fn at(page: Dialog, reference: String) {
    let Some(root) = store::git::selected() else {
        return;
    };
    if writing() {
        return;
    }
    reset_checkout_flow();
    let mut fields = Fields {
        reference,
        ..Default::default()
    };
    if page == Dialog::NewWorktree {
        fields.location = root.parent().unwrap_or(&root).display().to_string();
        // Worktree creation needs an explicit source branch. Picking a
        // different local branch by sort order can target an unrelated ref.
        if fields.reference.is_empty() || fields.reference == "HEAD" {
            fields.reference.clear();
        } else if fields.reference.starts_with("refs/remotes/") {
            fields.flag = true;
            fields.branch = fields
                .reference
                .split('/')
                .skip(3)
                .collect::<Vec<_>>()
                .join("/");
        }
    }
    if page == Dialog::NewBranch {
        fields.flag = true;
    }
    if page == Dialog::ExportCommit {
        let short = fields.reference.chars().take(8).collect::<String>();
        fields.name = format!("{short}.patch");
    }
    if page == Dialog::Export {
        fields.name = "changes.patch".into();
    }
    if page == Dialog::Update {
        fields.flag = store::preferences().pull == PullStrategy::Rebase;
    }
    // Only selection-backed forms need a fresh status. Opening the local
    // forms must not replace an in-progress review or remount their fields.
    let op = match page {
        Dialog::Remotes | Dialog::PushTag => Operation::Query(Query::Remotes),
        Dialog::Push => Operation::Query(Query::PushTarget {
            source: (fields.reference != "HEAD").then(|| fields.reference.clone()),
        }),
        Dialog::PushUpTo => Operation::Query(Query::PushUpTo {
            id: fields.reference.clone(),
        }),
        Dialog::Reword => Operation::Query(Query::Details {
            id: fields.reference.clone(),
        }),
        Dialog::BrowseRevision => Operation::Query(Query::BrowseRevision {
            id: fields.reference.clone(),
        }),
        Dialog::Submodules => Operation::Query(Query::Submodules),
        Dialog::Worktrees => Operation::Query(Query::Worktrees),
        Dialog::Messages => Operation::Query(Query::Messages),
        Dialog::Interactive => Operation::Query(Query::Replay {
            base: fields.reference.clone(),
        }),
        Dialog::Stash | Dialog::Shelve | Dialog::Export => Operation::Status,
        Dialog::UnstashAs => {
            crate::projects::local::<Fields>().set(fields);
            return select_page(Dialog::UnstashAs);
        }
        _ => {
            crate::projects::local::<Fields>().set(fields);
            return select_page(page);
        }
    };
    if crate::projects::local::<Window>().with_untracked(|w| {
        current(w)
            && w.provider.as_ref().is_some_and(|p| p.id.is_empty())
            && !w.busy
            && w.directory.is_none()
    }) {
        run(op);
    } else {
        begin(Provider::git(), op);
    }
    crate::projects::local::<Fields>().set(fields);
    select_page(page);
}

pub(crate) fn clipboard() {
    let Some(root) = store::git::selected() else {
        return;
    };
    // Closing the initiating menu or patch dialog disposes its owner.
    crate::plugins::app_owner().run(|| {
        spawn(async move {
            let text = clipboard_text().await;
            if store::git::selected().as_ref() == Some(&root) && !writing() {
                begin(
                    Provider::git(),
                    Operation::Workflow(Workflow::Apply(PatchSource::Clipboard(text))),
                );
            }
        });
    });
}

fn resume_title(action: Resume) -> &'static str {
    match action {
        Resume::Continue => "vcs.continue_op",
        Resume::Abort => "vcs.abort_op",
        Resume::Skip => "vcs.skip_op",
    }
}

pub(super) fn banner(progress: Progress) -> AnyElement {
    let title = match progress {
        Progress::Reverting => "vcs.reverting",
        Progress::Rebasing => "vcs.rebasing",
        Progress::Merging => "vcs.merging",
        Progress::CherryPicking => "vcs.picking",
    };
    let mut row = view().flex_row().items_center().w_full().gap_1();
    for action in [Resume::Continue, Resume::Skip, Resume::Abort] {
        if progress == Progress::Merging && action == Resume::Skip {
            continue;
        }
        row = row.child(secondary_button(tr(resume_title(action)), move || {
            run(Operation::Workflow(Workflow::Resume { progress, action }))
        }));
    }
    view()
        .w_full()
        .flex_col()
        .gap_1()
        .p_2()
        .bg(|| theme().accent)
        .child(
            text(tr(title))
                .text_size(px(13.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(|| theme().foreground),
        )
        .child(row)
        .into_element()
}

pub(crate) fn saved_list(shelf: bool) {
    begin(
        Provider::git(),
        Operation::Query(if shelf {
            Query::Shelves
        } else {
            Query::Stashes
        }),
    );
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
struct TabsFocus(crate::controls::TabListState);

pub(super) fn tabs(w: &Window) -> AnyElement {
    let showing = matches!(
        w.sidebar.as_deref(),
        Some(Response::Snapshot(Snapshot::Changes(_)))
    );
    let shelf = w.saved_shelf;
    let focus = crate::projects::local::<TabsFocus>();
    let tabs = tab_list(
        move || focus.with(|state| state.0),
        move |state| focus.set(TabsFocus(state)),
    )
    .tab(tr("vcs.changes"), move || !showing, open)
    .tab(
        tr("vcs.shelf"),
        move || showing && shelf,
        || saved_list(true),
    )
    .tab(
        tr("vcs.stashes"),
        move || showing && !shelf,
        || saved_list(false),
    )
    .into_element()
    .test_id("git-tabs")
    .h_full()
    .flex_shrink_0();
    view()
        .w_full()
        .h(px(32.))
        .flex_row()
        .items_center()
        .px_1()
        .child(
            scroll()
                .horizontal()
                .flex_1()
                .min_w(px(0.))
                .h_full()
                .child(tabs),
        )
        .child(when(move || !showing, lists::toolbar))
        .child(icon_button(
            Lucide::Ellipsis,
            tr("vcs.operations"),
            || false,
            || show(Dialog::Operations),
        ))
        .into_element()
}

fn restore_title(shelf: bool, action: Restore) -> &'static str {
    match action {
        Restore::Pop if shelf => "vcs.unshelve",
        Restore::Pop => "vcs.pop",
        Restore::Drop => "vcs.drop",
        Restore::Apply => "vcs.apply_filter",
    }
}

pub(super) fn saved(shelf: bool, items: &[SavedChange]) -> AnyElement {
    saved::saved_view(shelf, items)
}

pub(super) fn reset_saved() {
    saved::reset();
}

pub(super) fn seed_reword(message: &str) {
    if crate::projects::local::<Route>().with_untracked(|r| r.page == Dialog::Reword) {
        let fields = crate::projects::local::<Fields>();
        if !fields.with_untracked(|f| f.loaded) {
            fields.update(|f| {
                f.name = message.to_owned();
                f.loaded = true;
            });
        }
    }
}

pub(super) fn seed_push(target: &vcs::PushTarget) {
    if crate::projects::local::<Route>()
        .with_untracked(|r| matches!(r.page, Dialog::Push | Dialog::PushUpTo))
    {
        crate::projects::local::<Fields>().update(|f| {
            f.branch = target.source.clone();
            f.name = target.branch.clone();
            f.location = target.remote.clone();
            f.flag = target.set_upstream;
        });
    }
}

pub(crate) fn push() {
    begin(Provider::git(), Operation::Push);
}
pub(crate) fn pull() {
    begin(Provider::git(), Operation::Pull);
}
pub(crate) fn fetch() {
    begin(Provider::git(), Operation::Fetch);
}

pub(super) fn compare_branches(from: vcs::GitRef, to: vcs::GitRef) {
    if writing() || store::git::selected().is_none() {
        return;
    }
    crate::projects::local::<Fields>().set(Fields::default());
    crate::projects::local::<Route>().set(Route {
        root: store::git::selected(),
        page: Dialog::CompareBranches,
    });
    begin(
        Provider::git(),
        Operation::Query(Query::CompareBranches { from, to }),
    );
}

fn log_action(
    icon: Option<Lucide>,
    key: &'static str,
    root: &std::path::Path,
    run: impl Fn(&std::path::Path) + 'static,
) -> AnyElement {
    let root = root.to_owned();
    crate::controls::context_menu_action(icon, tr(key), None, writing, move || {
        if writing() || !store::git::select(root.clone()) {
            return;
        }
        run(&root);
    })
    .into_element()
}

pub(super) fn log_menu(root: &std::path::Path, id: &str) -> Vec<AnyElement> {
    let short = id.chars().take(8).collect::<String>();
    let mut items = Vec::new();
    {
        let value = id.to_owned();
        items.push(log_action(
            Some(Lucide::Copy),
            "vcs.copy_revision_number",
            root,
            move |_| {
                store::copy_text_to_clipboard(
                    &nsh_core::t!("vcs.copy_revision_number"),
                    value.clone(),
                );
            },
        ));
    }
    {
        let value = short.clone();
        items.push(log_action(
            Some(Lucide::Copy),
            "vcs.copy_revision_number_short",
            root,
            move |_| {
                store::copy_text_to_clipboard(
                    &nsh_core::t!("vcs.copy_revision_number_short"),
                    value.clone(),
                );
            },
        ));
    }
    {
        let value = id.to_owned();
        items.push(log_action(
            Some(Lucide::GitBranch),
            "vcs.new_branch_from_commit",
            root,
            move |_| at(Dialog::NewBranch, value.clone()),
        ));
    }
    {
        let value = id.to_owned();
        items.push(log_action(
            Some(Lucide::GitCompare),
            "vcs.compare_with_local",
            root,
            move |root| {
                super::diff_tabs::history_detail(
                    root.to_owned(),
                    Operation::CompareWorkingTree {
                        reference: value.clone(),
                    },
                    false,
                );
            },
        ));
    }
    {
        let value = id.to_owned();
        items.push(log_action(
            Some(Lucide::FolderTree),
            "vcs.browse_repository_at_revision",
            root,
            move |_| at(Dialog::BrowseRevision, value.clone()),
        ));
    }
    items.push(crate::controls::menu_divider().into_element());
    {
        let value = id.to_owned();
        items.push(log_action(
            Some(Lucide::Undo2),
            "vcs.undo_commit",
            root,
            move |_| {
                begin(
                    Provider::git(),
                    Operation::Workflow(Workflow::UndoCommit { id: value.clone() }),
                );
            },
        ));
    }
    {
        let value = id.to_owned();
        items.push(log_action(
            Some(Lucide::Pencil),
            "vcs.edit_commit_message",
            root,
            move |_| at(Dialog::Reword, value.clone()),
        ));
    }
    {
        let value = id.to_owned();
        items.push(log_action(
            Some(Lucide::GitCommitHorizontal),
            "vcs.fixup_commit",
            root,
            move |_| {
                begin(
                    Provider::git(),
                    Operation::Workflow(Workflow::FixupCommit {
                        id: value.clone(),
                        squash: false,
                    }),
                );
            },
        ));
    }
    {
        let value = id.to_owned();
        items.push(log_action(
            Some(Lucide::GitMerge),
            "vcs.squash_into",
            root,
            move |_| {
                begin(
                    Provider::git(),
                    Operation::Workflow(Workflow::FixupCommit {
                        id: value.clone(),
                        squash: true,
                    }),
                );
            },
        ));
    }
    {
        let value = id.to_owned();
        items.push(log_action(
            Some(Lucide::Trash),
            "vcs.drop_commit",
            root,
            move |_| {
                begin(
                    Provider::git(),
                    Operation::Workflow(Workflow::DropCommit { id: value.clone() }),
                );
            },
        ));
    }
    items.push(crate::controls::menu_divider().into_element());
    for (key, action) in [
        ("vcs.cherry_pick", 0u8),
        ("vcs.revert_commit", 1),
        ("vcs.rebase", 2),
        ("vcs.interactive", 3),
        ("vcs.reset_to", 4),
        ("vcs.new_tag", 5),
        ("vcs.checkout", 6),
    ] {
        let value = id.to_owned();
        items.push(log_action(None, key, root, move |_| match action {
            0 => begin(
                Provider::git(),
                Operation::Workflow(Workflow::CherryPick { id: value.clone() }),
            ),
            1 => begin(
                Provider::git(),
                Operation::Workflow(Workflow::Revert { id: value.clone() }),
            ),
            2 => at(Dialog::Rebase, value.clone()),
            3 => at(Dialog::Interactive, value.clone()),
            4 => at(Dialog::Reset, value.clone()),
            5 => at(Dialog::Tag, value.clone()),
            _ => at(Dialog::Checkout, value.clone()),
        }));
    }
    items.push(crate::controls::menu_divider().into_element());
    {
        let value = id.to_owned();
        items.push(log_action(
            Some(Lucide::ArrowUpFromLine),
            "vcs.push_up_to_here",
            root,
            move |_| at(Dialog::PushUpTo, value.clone()),
        ));
    }
    {
        let value = id.to_owned();
        items.push(log_action(
            Some(Lucide::FileText),
            "vcs.create_patch_commit",
            root,
            move |_| at(Dialog::ExportCommit, value.clone()),
        ));
    }
    items
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::{LanguageOption, init_i18n};
    use nsh_testing::Headless;

    #[component]
    fn WorkflowHarness() -> impl IntoElement {
        init_i18n(LanguageOption::En);
        crate::theme::apply_ide_theme();
        crate::plugins::initialize();
        nsh_core::element::on_key_with("f5", Default::default(), |_| {
            store::set_status_custom("Workspace updated");
        });
        let root = PathBuf::from("/work/test");
        crate::projects::local::<store::git::Roots>().set(store::git::Roots {
            selected: root.clone(),
            repos: vec![root.clone()],
            ready: true,
            ..Default::default()
        });
        crate::projects::local::<Window>().set(Window {
            root: Some(root),
            provider: Some(Provider::git()),
            generation: catalog().generation,
            operation: Some(Operation::Status),
            ..Window::default()
        });
        view()
            .size_full()
            .child(
                view()
                    .size_full()
                    .flex_col()
                    .child(secondary_button("Actions", || show(Dialog::Operations)))
                    .child(secondary_button("Worktree", || show(Dialog::NewWorktree)))
                    .child(secondary_button("Options", || select_page(Dialog::Checks)))
                    .child(secondary_button("Remote", || select_page(Dialog::Remotes)))
                    .child(secondary_button("Shelve", || select_page(Dialog::Shelve)))
                    .child(secondary_button("Errors", || {
                        let op = Operation::Commit {
                            message: "Test".into(),
                        };
                        crate::projects::local::<Window>().update(|w| {
                            w.operation = Some(op.clone());
                            w.result = Some(Arc::new(Response::Preview(vcs::Preview {
                                provider: String::new(),
                                generation: w.generation,
                                operation: op,
                                detail: "Commit".into(),
                                patch: None,
                                revision: "head".into(),
                                target_revision: None,
                            })));
                            w.warnings = vec!["index.ets:3 · missing type".into()];
                        });
                    }))
                    .child(banner(Progress::Rebasing))
                    .child(sidebar()),
            )
            .child(when(visible, || {
                crate::modals::dismiss_on_escape(close);
                dynamic(dialog)
            }))
    }

    #[component]
    fn LogMenuHarness() -> impl IntoElement {
        init_i18n(LanguageOption::En);
        crate::theme::apply_ide_theme();
        crate::plugins::initialize();
        let root = PathBuf::from("/work/test");
        crate::projects::local::<store::git::Roots>().set(store::git::Roots {
            selected: root.clone(),
            repos: vec![root.clone()],
            ready: true,
            ..Default::default()
        });
        crate::controls::with_context_menu(
            view().size_full().child(text("commit row")),
            log_menu(
                std::path::Path::new("/work/test"),
                "0123456789abcdef0123456789abcdef01234567",
            ),
        )
        .into_element()
    }

    #[test]
    fn commit_context_menu_exposes_history_actions() -> Result<(), String> {
        let mut cfg = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<LogMenuHarness>());
        cfg.environment.os = nsh_core::platform::Os::MacOs;
        cfg.viewport = nsh_engine::Size::new(px(1200.), px(940.));
        let mut app = Headless::start(cfg).unwrap();
        app.wait_for("commit row")?;
        app.right_click("commit row")?;
        for label in [
            "Copy Revision Number",
            "New Branch from Commit…",
            "Compare with Local",
            "Browse Repository at Revision",
            "Undo Commit…",
            "Edit Commit Message…",
            "Fixup…",
            "Squash Into…",
            "Drop Commit",
            "Push All up to Here…",
            "Create Patch…",
        ] {
            app.wait_for(label)?;
        }
        Ok(())
    }

    #[test]
    fn worktree_requires_a_source_and_checks_the_optional_branch() -> Result<(), String> {
        let mut cfg =
            nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<WorkflowHarness>());
        cfg.viewport = nsh_engine::Size::new(px(960.), px(740.));
        let mut app = Headless::start(cfg).unwrap();
        app.wait_for("Worktree")?;
        app.press("Worktree")?;
        let source = "id:git.form.vcs.revision";
        let branch = "id:git.form.vcs.branch_name";
        let submit = "id:git.form.submit";
        app.wait_for(source)?;
        assert_eq!(app.screen().input_text(source)?, Some(""));
        assert!(!app.screen().matches(branch)?);
        app.type_text("id:git.form.vcs.tree_name", "example")?;
        assert!(!app.screen().enabled(submit)?);
        app.type_text(source, "feature")?;
        assert!(app.screen().enabled(submit)?);
        app.press("New branch")?;
        app.wait_for(branch)?;
        assert!(!app.screen().enabled(submit)?);
        app.type_text(branch, "another")?;
        assert!(app.screen().enabled(submit)?);
        app.press("New branch")?;
        assert!(!app.screen().matches(branch)?);
        assert!(app.screen().enabled(submit)?);
        Ok(())
    }

    #[test]
    fn operations_keyboard_selects_an_action_and_focus_moves_to_the_form() -> Result<(), String> {
        let mut cfg =
            nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<WorkflowHarness>());
        cfg.environment.os = nsh_core::platform::Os::MacOs;
        cfg.environment.idiom = nsh_core::platform::Idiom::Desktop;
        cfg.viewport = nsh_engine::Size::new(px(950.), px(610.));
        let mut app = Headless::start(cfg).unwrap();
        app.wait_for("Actions")?;
        app.press("Actions")?;
        let first = "id:git.operation.vcs.commit_tab";
        app.wait_for(first)?;
        let mounted = app.screen().id(first)?;
        assert!(app.screen().selected(first)?);
        app.press_key("down")?;
        assert!(app.screen().selected("id:git.operation.vcs.branches")?);
        app.press_key("f5")?;
        assert_eq!(app.screen().id(first)?, mounted);
        app.press_key("down")?;
        assert!(app.screen().selected("id:git.operation.vcs.push")?);
        assert!(!app.screen().selected(first)?);
        app.press_key("home")?;
        assert!(app.screen().selected(first)?);
        app.press_key("end")?;
        app.press_key("up")?;
        assert!(app.screen().selected("id:git.operation.vcs.apply_patch")?);
        app.press_key("return")?;
        let input = "id:git.form.vcs.patch_file";
        app.wait_for(input)?;
        assert!(!app.screen().enabled("id:git.form.submit")?);
        app.press_key("return")?;
        app.press_key("x")?;
        assert_eq!(app.screen().input_text(input)?, Some("x"));
        assert!(app.screen().enabled("id:git.form.submit")?);
        app.press_key("escape")?;
        assert!(!app.screen().matches(first)?);
        assert!(!app.screen().matches(input)?);
        Ok(())
    }

    #[test]
    fn workflow_dialogs_close_before_commit_and_analysis_requires_confirmation()
    -> Result<(), String> {
        let mut app = Headless::start(nsh_engine::EngineConfig {
            viewport: nsh_engine::Size::new(px(1080.), px(780.)),
            ..nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<WorkflowHarness>())
        })
        .expect("workflow harness");
        app.wait_for("Commit and Push…")?;
        app.wait_for("Continue")?;
        app.wait_for("Skip")?;
        app.wait_for("Abort")?;
        app.press("Options")?;
        app.wait_for("Reformat code")?;
        app.wait_for("Analyze code")?;
        app.wait_for("Optimize imports")?;
        app.wait_for("Check TODO")?;
        app.wait_for("Code Linter")?;
        app.wait_for("Run Git hooks")?;
        app.wait_for("Sign-off commit")?;
        app.wait_for("id:git.commit.author")?;
        app.press_key("escape")?;
        app.press("Remote")?;
        app.wait_for("Manage Remotes…")?;
        app.press("Add")?;
        app.wait_for("Define Remote")?;
        app.wait_for("id:git.form.vcs.remote_url")?;
        assert!(!app.screen().enabled("id:git.form.submit")?);
        app.press_key("escape")?;
        app.wait_for("Manage Remotes…")?;
        app.press("Cancel")?;
        app.press("Shelve")?;
        app.wait_for("Shelve Changes…")?;
        app.press("Cancel")?;
        app.press("Errors")?;
        app.wait_for("index.ets:3 · missing type")?;
        app.press("Review Errors")?;
        app.wait_for("Commit Anyway")?;
        Ok(())
    }
}
