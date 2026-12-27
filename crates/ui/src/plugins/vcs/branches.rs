//! Branch chooser shared by the project header and the status bar.
//! Writes stay on the same reviewed operation path as the Git tool window.
use super::*;
use crate::{
    controls::{
        command_menu_action, destructive_button, field_frame, hint_tooltip, icon_menu_action,
        inline_input, item_background, lucide_icon, menu_divider, popup, popup_key, popup_menu,
        secondary_button,
    },
    i18n::tr_string,
    icons::{Lucide, Tone},
};
use nsh_base::{HandleEdge, OpenChangeReason, PopoverEvent, resize_handle, theme};
use nsh_core::geometry::{Axis, Point, Points};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};
use vcs::{GitRef, RefKind};

const POPUP_WIDTH: f32 = 375.;
const POPUP_MIN_WIDTH: f32 = 240.;
const POPUP_MIN_HEIGHT: f32 = 140.;
const POPUP_LIST_HEIGHT: f32 = 334.;
const POPUP_SCREEN_MARGIN: f32 = 16.;

#[derive(Clone, Copy, Debug, PartialEq)]
struct PopupSize {
    width: f32,
    height: f32,
}

#[derive(Clone, Copy, Default)]
struct PopupSizeState(Option<PopupSize>);

#[derive(Clone, Default)]
struct PrefixCollapseState(BTreeSet<(RefKind, String)>);

fn popup_size_state() -> Signal<PopupSizeState> {
    crate::projects::local::<PopupSizeState>()
}

fn prefix_collapse_state() -> Signal<PrefixCollapseState> {
    crate::projects::local::<PrefixCollapseState>()
}

fn popup_max_width() -> f32 {
    (nsh_core::element::window().width.0 - POPUP_SCREEN_MARGIN).max(120.)
}

fn popup_max_height() -> f32 {
    (nsh_core::element::window().height.0 - POPUP_SCREEN_MARGIN).max(120.)
}

fn popup_width(custom: Option<PopupSize>) -> f32 {
    let max = popup_max_width();
    custom
        .map_or(POPUP_WIDTH, |size| size.width)
        .clamp(POPUP_MIN_WIDTH.min(max), max)
}

fn popup_height(size: PopupSize) -> f32 {
    let max = popup_max_height();
    size.height.clamp(POPUP_MIN_HEIGHT.min(max), max)
}

fn current_popup_size(state: Signal<PopupSizeState>, measured: Signal<(f32, f32)>) -> PopupSize {
    if let Some(size) = state.with(|s| s.0) {
        return size;
    }
    let (width, height) = measured.get_untracked();
    PopupSize {
        width: if width > 0. { width } else { POPUP_WIDTH },
        height: if height > 0. { height } else { 260. },
    }
}

pub(crate) fn branch_menu(room: Memo<f32>) -> AnyElement {
    let active_repo =
        computed(|| store::git::selected().is_some() || store::git_branch().is_some());
    when(move || active_repo.get(), move || chooser(Some(room)))
        .otherwise(move || vcs_setup_menu(room))
        .into_element()
}
pub(crate) fn status_menu() -> AnyElement {
    chooser(None)
}

fn vcs_setup_menu(room: Memo<f32>) -> AnyElement {
    popup_menu()
        .trigger(
            view()
                .test_id("toolbar.vcs")
                .accessible(true)
                .focusable(true)
                .cursor_pointer()
                .label(tr("vcs.toolbar_label"))
                .min_w(px(0.))
                .overflow_hidden()
                .max_w(move || px(((room.get() - 640.) * 0.45).clamp(64., 168.)))
                .h(px(30.))
                .px_2()
                .flex_row()
                .items_center()
                .gap_1p5()
                .rounded(|| theme().radius)
                .hover(|s| s.bg(|| theme().accent))
                .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
                .tooltip(hint_tooltip(tr("vcs.enable_hint")))
                .child(lucide_icon(Lucide::GitBranch, 15., || {
                    color(theme().muted_foreground)
                }))
                .child(
                    text(tr("vcs.toolbar_label"))
                        .min_w(px(0.))
                        .flex_shrink(1.)
                        .truncate()
                        .text_size(px(13.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(|| theme().foreground),
                )
                .child(lucide_icon(Lucide::ChevronDown, 11., || {
                    color(theme().muted_foreground)
                })),
        )
        .child(icon_menu_action(
            Some(Lucide::FolderGit2),
            tr("vcs.init"),
            None,
            crate::plugins::vcs::open,
        ))
        .child(command_menu_action(
            Some(Lucide::GitGraph),
            "vcs.open",
            || crate::plugins::vcs::graph::open(None),
        ))
        .child(icon_menu_action(
            Some(Lucide::FolderPlus),
            tr("vcs.attach"),
            None,
            store::attach_folders,
        ))
        .child(icon_menu_action(
            Some(Lucide::RefreshCw),
            tr("vcs.refresh_roots"),
            None,
            store::git::rescan,
        ))
        .child(menu_divider())
        .child(command_menu_action(
            Some(Lucide::Settings),
            "menu.settings",
            store::open_preferences,
        ))
        .into_element()
}

fn chooser(room: Option<Memo<f32>>) -> AnyElement {
    let shown = signal(false);
    let trigger = element_ref();
    let top = room.is_some();
    let label = move || store::git_branch().unwrap_or_else(|| "HEAD".into());
    popup(if top {
        Placement::Bottom
    } else {
        Placement::Top
    })
    .open(move || Some(shown.get()))
    .on_open_change(move |event: &PopoverEvent| {
        if let PopoverEvent::OpenChange(v, reason) = event {
            if *v {
                store::hide_signature();
                store::git::refresh()
            } else if *reason == OpenChangeReason::Cancel {
                crate::projects::after_render(move || trigger.focus());
            }
            shown.set(*v);
        }
    })
    .trigger(
        view()
            .element_ref(&trigger)
            .test_id(if top {
                "toolbar.branch"
            } else {
                "status-branch"
            })
            .accessible(true)
            .focusable(true)
            .cursor_pointer()
            .flex_row()
            .items_center()
            .gap_1p5()
            .px(px(if top { 8. } else { 6. }))
            .h(px(if top { 30. } else { 20. }))
            .rounded(move || if top { theme().radius } else { px(4.) })
            .hover(|s| s.bg(|| theme().accent))
            .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
            .tooltip(hint_tooltip(move || {
                let branch = label();
                if let Some(root) = store::git::selected() {
                    SharedString::from(format!(
                        "{branch}  ·  {}",
                        open_deveco_core::path::display_path(&root)
                    ))
                } else {
                    SharedString::from(branch)
                }
            }))
            .child(lucide_icon(
                Lucide::GitBranch,
                if top { 15. } else { 13.5 },
                || {
                    color(if store::git::merging() {
                        crate::theme::warning()
                    } else {
                        theme().muted_foreground
                    })
                },
            ))
            .child(
                text(label)
                    .max_w(move || {
                        px(room.map_or(86., |m| ((m.get() - 640.) * 0.45).clamp(64., 160.)))
                    })
                    .truncate()
                    .text_size(px(if top { 13.5 } else { 12. }))
                    .font_weight(if top {
                        FontWeight::MEDIUM
                    } else {
                        FontWeight::NORMAL
                    })
                    .text_color(|| theme().foreground),
            )
            .child(lucide_icon(
                if top {
                    Lucide::ChevronDown
                } else {
                    Lucide::ChevronUp
                },
                11.,
                || color(theme().muted_foreground),
            )),
    )
    .child(when(
        move || shown.get(),
        move || {
            list(shown, store::git::references, |op| {
                begin(Provider::git(), op)
            })
        },
    ))
    .into_element()
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct PrefixGroup {
    kind: RefKind,
    path: String,
    segment: String,
    depth: usize,
    collapsed: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Choice {
    Recent(GitRef),
    Branch(GitRef),
    Group(PrefixGroup),
    Action(&'static str),
}
impl Choice {
    fn branch_ref(&self) -> Option<&GitRef> {
        match self {
            Self::Recent(branch) | Self::Branch(branch) => Some(branch),
            Self::Group(_) | Self::Action(_) => None,
        }
    }
    fn icon(&self) -> (Lucide, Tone) {
        match self {
            Self::Branch(r) if r.kind == RefKind::Remote => (Lucide::Globe, Tone::Neutral),
            Self::Branch(r) if r.kind == RefKind::Tag => (Lucide::Tag, Tone::Neutral),
            Self::Recent(_) | Self::Branch(_) => (Lucide::GitBranch, Tone::Accent),
            Self::Group(g) => (
                if g.collapsed {
                    Lucide::Folder
                } else {
                    Lucide::FolderOpen
                },
                Tone::Neutral,
            ),
            Self::Action("vcs.conflict_list") => (Lucide::GitMerge, Tone::Warning),
            Self::Action("vcs.abort") => (Lucide::OctagonX, Tone::Error),
            Self::Action("vcs.pull") => (Lucide::ArrowDownToLine, Tone::Neutral),
            Self::Action("vcs.fetch") => (Lucide::Download, Tone::Neutral),
            Self::Action("vcs.push") => (Lucide::ArrowUpFromLine, Tone::Neutral),
            Self::Action("vcs.create") => (Lucide::Plus, Tone::Accent),
            Self::Action("vcs.checkout_tag_or_revision") => (Lucide::Tag, Tone::Neutral),
            Self::Action("vcs.update") => (Lucide::RefreshCw, Tone::Neutral),
            Self::Action("vcs.manage_remotes") => (Lucide::Globe, Tone::Neutral),
            Self::Action("vcs.operations") => (Lucide::SlidersHorizontal, Tone::Neutral),
            Self::Action("vcs.annotate" | "vcs.hide_annotations") => (Lucide::Eye, Tone::Neutral),
            Self::Action("vcs.status") => (Lucide::GitCommitHorizontal, Tone::Neutral),
            Self::Action(_) => (Lucide::GitGraph, Tone::Neutral),
        }
    }
    fn title(&self) -> SharedString {
        match self {
            Self::Action("vcs.status") => tr("vcs.commit_tab")(),
            Self::Action(k) => tr(k)(),
            Self::Group(g) => g.segment.clone().into(),
            Self::Recent(r) | Self::Branch(r) => r.name.clone().into(),
        }
    }
    fn section(&self) -> Option<&'static str> {
        match self {
            Self::Recent(_) => Some("vcs.recent"),
            Self::Branch(r) if r.kind == RefKind::Local => Some("vcs.local"),
            Self::Group(g) if g.kind == RefKind::Local => Some("vcs.local"),
            Self::Branch(r) if r.kind == RefKind::Remote => Some("vcs.remotes"),
            Self::Group(g) if g.kind == RefKind::Remote => Some("vcs.remotes"),
            Self::Branch(_) | Self::Group(_) => Some("vcs.tags"),
            _ => None,
        }
    }
    fn run(&self, dispatch: impl Fn(Operation)) {
        let op = match self {
            Self::Group(_) => return,
            Self::Branch(r) if r.kind == RefKind::Remote => Operation::Track {
                name: r.name.clone(),
            },
            Self::Branch(r) if r.kind == RefKind::Tag => {
                Operation::Workflow(vcs::Workflow::Checkout {
                    id: format!("refs/tags/{}", r.name),
                })
            }
            Self::Recent(r) | Self::Branch(r) => Operation::SwitchBranch {
                name: r.name.clone(),
            },
            Self::Action(
                "vcs.update"
                | "vcs.checkout_tag_or_revision"
                | "vcs.manage_remotes"
                | "vcs.operations",
            ) => {
                let page = match self {
                    Self::Action("vcs.update") => workflows::Dialog::Update,
                    Self::Action("vcs.checkout_tag_or_revision") => workflows::Dialog::Checkout,
                    Self::Action("vcs.manage_remotes") => workflows::Dialog::Remotes,
                    _ => workflows::Dialog::Operations,
                };
                workflows::show(page);
                return;
            }
            Self::Action("vcs.fetch") => Operation::Fetch,
            Self::Action("vcs.pull") => Operation::Pull,
            Self::Action("vcs.push") => Operation::Push,
            Self::Action("vcs.abort") => Operation::AbortMerge,
            Self::Action("vcs.conflict_list") => {
                open();
                merge::show_conflicts();
                return;
            }
            Self::Action("vcs.branches") => Operation::Branches,
            Self::Action("vcs.status") => Operation::Status,
            Self::Action(_) => {
                store::git::toggle_annotation();
                return;
            }
        };
        dispatch(op);
    }
}

fn search_placeholder_key(creating: bool, show_actions: bool) -> &'static str {
    if creating {
        "vcs.branch_name"
    } else if show_actions {
        "inline.branches_and_actions"
    } else {
        "inline.branches"
    }
}

fn empty_results_key(show_actions: bool) -> &'static str {
    if show_actions {
        "inline.empty_with_actions"
    } else {
        "inline.empty"
    }
}

fn matches_action(key: &'static str, query: &str) -> bool {
    Choice::Action(key).title().to_lowercase().contains(query)
}

#[derive(Clone)]
struct RepoScope {
    multi_roots: bool,
    sync_all: bool,
    selected_root: Option<PathBuf>,
    selected_branch: Option<String>,
    roots: Vec<PathBuf>,
    status: BTreeMap<PathBuf, (String, usize)>,
}

impl RepoScope {
    fn from_store() -> Self {
        let roots = store::git::roots();
        Self {
            multi_roots: repositories::multi_roots(),
            sync_all: repositories::enabled(),
            selected_root: store::git::selected(),
            selected_branch: store::git_branch(),
            roots: roots.repos,
            status: store::git::repository_status(),
        }
    }

    fn effective_branch(&self, root: &Path) -> Option<&str> {
        if let Some((branch, _)) = self.status.get(root)
            && !branch.is_empty()
        {
            return Some(branch.as_str());
        }
        if self.selected_root.as_deref() == Some(root) {
            return self.selected_branch.as_deref().filter(|s| !s.is_empty());
        }
        None
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct CurrentScope {
    is_current_target: bool,
    fully_checked_out: bool,
    blocks_delete: bool,
    repo_badges: Vec<String>,
}

impl CurrentScope {
    fn non_local() -> Self {
        Self {
            is_current_target: false,
            fully_checked_out: false,
            blocks_delete: true,
            repo_badges: Vec::new(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct RowEntry {
    choice: Choice,
    scope: Option<CurrentScope>,
    depth: usize,
}

#[derive(Clone)]
struct OpenSubmenu {
    branch: GitRef,
    scope: CurrentScope,
    anchor: ElementRef,
}

impl PartialEq for OpenSubmenu {
    fn eq(&self, other: &Self) -> bool {
        self.branch == other.branch && self.scope == other.scope
    }
}

#[derive(Clone)]
struct PendingDelete {
    branch: GitRef,
    remote_parts: Option<(String, String)>,
    anchor: ElementRef,
}

impl PartialEq for PendingDelete {
    fn eq(&self, other: &Self) -> bool {
        self.branch == other.branch && self.remote_parts == other.remote_parts
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CurrentBranchUnavailable {
    DetachedHead,
    DivergedRepos,
    NoCurrentBranch,
}

impl CurrentBranchUnavailable {
    fn locale_key(self) -> &'static str {
        match self {
            Self::DetachedHead => "vcs.detached_head_reason",
            Self::DivergedRepos => "vcs.diverged_repos_reason",
            Self::NoCurrentBranch => "vcs.no_current_branch_reason",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct SubmenuContext {
    current_branch: Result<String, CurrentBranchUnavailable>,
    has_repo: bool,
    dirty_worktree: bool,
    write_locked: bool,
}

impl SubmenuContext {
    fn from_store(repo_scope: &RepoScope) -> Self {
        Self {
            current_branch: resolve_current_branch(repo_scope),
            has_repo: store::git::selected().is_some(),
            dirty_worktree: has_dirty_target_buffers(repo_scope),
            write_locked: writing(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SubmenuActionKind {
    Checkout,
    NewBranchFrom,
    CheckoutAndRebase,
    CompareWithCurrent,
    ShowDiffWithWorkingTree,
    RebaseCurrentOnto,
    MergeIntoCurrent,
    Update,
    NewWorktreeFrom,
    Push,
    Rename,
    Delete,
    DeleteRemote,
    PushTag,
    DeleteTag,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct SubmenuItem {
    kind: SubmenuActionKind,
    icon: Lucide,
    label: SharedString,
    disabled_reason: Option<SharedString>,
    separator_before: bool,
}

fn is_detached_name(branch: &str) -> bool {
    branch == "HEAD" || branch.starts_with("HEAD (")
}

fn resolve_current_branch(ctx: &RepoScope) -> Result<String, CurrentBranchUnavailable> {
    if ctx.sync_all && ctx.multi_roots {
        let mut common: Option<&str> = None;
        for root in &ctx.roots {
            let Some(branch) = ctx.effective_branch(root) else {
                return Err(CurrentBranchUnavailable::NoCurrentBranch);
            };
            if is_detached_name(branch) {
                return Err(CurrentBranchUnavailable::DetachedHead);
            }
            match common {
                None => common = Some(branch),
                Some(existing) if existing != branch => {
                    return Err(CurrentBranchUnavailable::DivergedRepos);
                }
                _ => (),
            }
        }
        return common
            .map(str::to_owned)
            .ok_or(CurrentBranchUnavailable::NoCurrentBranch);
    }
    let current = if let Some(selected) = ctx.selected_root.as_deref() {
        ctx.effective_branch(selected)
            .or(ctx.selected_branch.as_deref().filter(|s| !s.is_empty()))
    } else {
        ctx.roots
            .first()
            .and_then(|root| ctx.effective_branch(root))
            .or(ctx.selected_branch.as_deref().filter(|s| !s.is_empty()))
    };
    let Some(branch) = current else {
        return Err(CurrentBranchUnavailable::NoCurrentBranch);
    };
    if is_detached_name(branch) {
        return Err(CurrentBranchUnavailable::DetachedHead);
    }
    Ok(branch.to_owned())
}

fn has_dirty_target_buffers(ctx: &RepoScope) -> bool {
    store::open_tabs().into_iter().any(|index| {
        store::plugin_file(index).is_some_and(|file| {
            file.dirty
                && store::git::locate(&file.full_path).is_some_and(|(base, _)| {
                    if ctx.sync_all && ctx.multi_roots {
                        ctx.roots.contains(&base)
                    } else {
                        ctx.selected_root.as_deref() == Some(base.as_path())
                    }
                })
        })
    })
}

fn repo_label(repo: &Path, all: &[PathBuf]) -> String {
    let name = repo.file_name().unwrap_or_default();
    let duplicates = all.iter().filter(|p| p.file_name() == Some(name)).count() > 1;
    if duplicates || name.is_empty() {
        open_deveco_core::path::display_path(repo)
    } else {
        name.to_string_lossy().into_owned()
    }
}

fn branch_scope(branch: &GitRef, ctx: &RepoScope) -> CurrentScope {
    if branch.kind != RefKind::Local {
        return CurrentScope::non_local();
    }
    if !ctx.multi_roots {
        let current = ctx
            .roots
            .first()
            .and_then(|root| ctx.effective_branch(root))
            .or(ctx.selected_branch.as_deref().filter(|s| !s.is_empty()));
        let matched = current == Some(branch.name.as_str());
        return CurrentScope {
            is_current_target: matched,
            fully_checked_out: matched,
            blocks_delete: matched,
            repo_badges: Vec::new(),
        };
    }
    let matching_roots: Vec<&PathBuf> = ctx
        .roots
        .iter()
        .filter(|root| ctx.effective_branch(root) == Some(branch.name.as_str()))
        .collect();
    let repo_badges: Vec<String> = matching_roots
        .iter()
        .map(|root| repo_label(root, &ctx.roots))
        .collect();
    let in_selected = ctx
        .selected_root
        .as_ref()
        .is_some_and(|selected| matching_roots.contains(&selected))
        || (ctx
            .roots
            .iter()
            .all(|root| ctx.selected_root.as_ref() != Some(root))
            && ctx.selected_branch.as_deref() == Some(branch.name.as_str()));
    if ctx.sync_all {
        let all_match = !ctx.roots.is_empty() && matching_roots.len() == ctx.roots.len();
        return CurrentScope {
            is_current_target: all_match,
            fully_checked_out: all_match,
            blocks_delete: !matching_roots.is_empty(),
            repo_badges: if all_match { Vec::new() } else { repo_badges },
        };
    }
    CurrentScope {
        is_current_target: in_selected,
        fully_checked_out: in_selected,
        blocks_delete: in_selected,
        repo_badges,
    }
}

fn submenu_kinds(branch: &GitRef, scope: &CurrentScope) -> Vec<SubmenuActionKind> {
    if branch.kind == RefKind::Local && scope.is_current_target {
        return vec![
            SubmenuActionKind::NewBranchFrom,
            SubmenuActionKind::ShowDiffWithWorkingTree,
            SubmenuActionKind::NewWorktreeFrom,
            SubmenuActionKind::Push,
            SubmenuActionKind::Rename,
        ];
    }
    if branch.kind == RefKind::Tag {
        return vec![
            SubmenuActionKind::Checkout,
            SubmenuActionKind::NewBranchFrom,
            SubmenuActionKind::CompareWithCurrent,
            SubmenuActionKind::ShowDiffWithWorkingTree,
            SubmenuActionKind::RebaseCurrentOnto,
            SubmenuActionKind::MergeIntoCurrent,
            SubmenuActionKind::NewWorktreeFrom,
            SubmenuActionKind::PushTag,
            SubmenuActionKind::DeleteTag,
        ];
    }
    let mut kinds = Vec::new();
    if !scope.fully_checked_out {
        kinds.push(SubmenuActionKind::Checkout);
    }
    kinds.push(SubmenuActionKind::NewBranchFrom);
    kinds.push(SubmenuActionKind::CheckoutAndRebase);
    kinds.push(SubmenuActionKind::CompareWithCurrent);
    kinds.push(SubmenuActionKind::ShowDiffWithWorkingTree);
    kinds.push(SubmenuActionKind::RebaseCurrentOnto);
    kinds.push(SubmenuActionKind::MergeIntoCurrent);
    kinds.push(SubmenuActionKind::Update);
    kinds.push(SubmenuActionKind::NewWorktreeFrom);
    if branch.kind == RefKind::Local {
        kinds.push(SubmenuActionKind::Push);
        kinds.push(SubmenuActionKind::Rename);
        kinds.push(SubmenuActionKind::Delete);
    } else if branch.kind == RefKind::Remote {
        kinds.push(SubmenuActionKind::DeleteRemote);
    }
    kinds
}

fn build_submenu_items(
    branch: &GitRef,
    scope: &CurrentScope,
    ctx: &SubmenuContext,
) -> Vec<SubmenuItem> {
    let busy_guard = || {
        if ctx.write_locked {
            Some(tr("vcs.action_busy")())
        } else {
            None
        }
    };
    let repo_guard = || {
        busy_guard().or_else(|| {
            if !ctx.has_repo {
                Some(tr("vcs.action_no_repository")())
            } else {
                None
            }
        })
    };
    let worktree_guard = || {
        busy_guard().or_else(|| {
            if ctx.dirty_worktree {
                Some(tr("vcs.save_first")())
            } else {
                None
            }
        })
    };
    let missing_remote = branch.kind == RefKind::Remote && branch.name.split_once('/').is_none();

    submenu_kinds(branch, scope)
        .into_iter()
        .map(|kind| match kind {
            SubmenuActionKind::Checkout => SubmenuItem {
                kind,
                icon: Lucide::ArrowRight,
                label: tr(if branch.kind == RefKind::Tag {
                    "vcs.checkout"
                } else {
                    "vcs.checkout_branch"
                })(),
                disabled_reason: worktree_guard(),
                separator_before: false,
            },
            SubmenuActionKind::NewBranchFrom => SubmenuItem {
                kind,
                icon: Lucide::GitBranch,
                label: SharedString::from(nsh_core::t!(
                    "vcs.new_branch_from",
                    branch = branch.name.clone()
                )),
                disabled_reason: repo_guard(),
                separator_before: false,
            },
            SubmenuActionKind::CheckoutAndRebase => match &ctx.current_branch {
                Ok(onto) => SubmenuItem {
                    kind,
                    icon: Lucide::GitBranch,
                    label: SharedString::from(nsh_core::t!(
                        "vcs.checkout_rebase_onto",
                        onto = onto.clone()
                    )),
                    disabled_reason: worktree_guard(),
                    separator_before: false,
                },
                Err(reason) => SubmenuItem {
                    kind,
                    icon: Lucide::GitBranch,
                    label: tr("vcs.checkout_rebase")(),
                    disabled_reason: worktree_guard().or_else(|| Some(tr(reason.locale_key())())),
                    separator_before: false,
                },
            },
            SubmenuActionKind::CompareWithCurrent => match &ctx.current_branch {
                Ok(current) => SubmenuItem {
                    kind,
                    icon: Lucide::GitCompare,
                    label: SharedString::from(nsh_core::t!(
                        "vcs.compare_branch_with",
                        branch = branch.name.clone(),
                        current = current.clone()
                    )),
                    disabled_reason: repo_guard(),
                    separator_before: false,
                },
                Err(reason) => SubmenuItem {
                    kind,
                    icon: Lucide::GitCompare,
                    label: tr("vcs.compare_branches")(),
                    disabled_reason: repo_guard().or_else(|| Some(tr(reason.locale_key())())),
                    separator_before: false,
                },
            },
            SubmenuActionKind::ShowDiffWithWorkingTree => SubmenuItem {
                kind,
                icon: Lucide::GitCompare,
                label: tr("vcs.show_diff_with_working_tree")(),
                disabled_reason: repo_guard(),
                separator_before: false,
            },
            SubmenuActionKind::RebaseCurrentOnto => match &ctx.current_branch {
                Ok(current) => SubmenuItem {
                    kind,
                    icon: Lucide::GitBranch,
                    label: SharedString::from(nsh_core::t!(
                        "vcs.rebase_onto",
                        branch = current.clone(),
                        onto = branch.name.clone()
                    )),
                    disabled_reason: worktree_guard(),
                    separator_before: false,
                },
                Err(reason) => SubmenuItem {
                    kind,
                    icon: Lucide::GitBranch,
                    label: SharedString::from(nsh_core::t!(
                        "vcs.rebase_current_unavailable",
                        onto = branch.name.clone()
                    )),
                    disabled_reason: worktree_guard().or_else(|| Some(tr(reason.locale_key())())),
                    separator_before: false,
                },
            },
            SubmenuActionKind::MergeIntoCurrent => match &ctx.current_branch {
                Ok(into) => SubmenuItem {
                    kind,
                    icon: Lucide::GitMerge,
                    label: SharedString::from(nsh_core::t!(
                        "vcs.merge_branch_into",
                        branch = branch.name.clone(),
                        into = into.clone()
                    )),
                    disabled_reason: worktree_guard(),
                    separator_before: false,
                },
                Err(reason) => SubmenuItem {
                    kind,
                    icon: Lucide::GitMerge,
                    label: tr("vcs.merge_into")(),
                    disabled_reason: worktree_guard().or_else(|| Some(tr(reason.locale_key())())),
                    separator_before: false,
                },
            },
            SubmenuActionKind::Update => SubmenuItem {
                kind,
                icon: if branch.kind == RefKind::Remote {
                    Lucide::CloudDownload
                } else {
                    Lucide::ArrowDownToLine
                },
                label: tr("vcs.update_action")(),
                disabled_reason: if missing_remote {
                    busy_guard().or_else(|| Some(tr("vcs.remote_missing_reason")()))
                } else {
                    busy_guard()
                },
                separator_before: false,
            },
            SubmenuActionKind::NewWorktreeFrom => SubmenuItem {
                kind,
                icon: Lucide::FolderPlus,
                label: SharedString::from(nsh_core::t!(
                    "vcs.new_worktree_from",
                    branch = branch.name.clone()
                )),
                disabled_reason: repo_guard(),
                separator_before: false,
            },
            SubmenuActionKind::Push => SubmenuItem {
                kind,
                icon: Lucide::ArrowUpFromLine,
                label: tr("vcs.push_branch")(),
                disabled_reason: repo_guard(),
                separator_before: true,
            },
            SubmenuActionKind::Rename => SubmenuItem {
                kind,
                icon: Lucide::Pencil,
                label: tr("vcs.rename_branch_action")(),
                disabled_reason: repo_guard(),
                separator_before: false,
            },
            SubmenuActionKind::Delete => SubmenuItem {
                kind,
                icon: Lucide::Trash,
                label: tr("vcs.delete_branch_action")(),
                disabled_reason: if scope.blocks_delete {
                    let reason = if scope.repo_badges.is_empty() {
                        tr("vcs.checked_out_delete_generic")()
                    } else {
                        SharedString::from(nsh_core::t!(
                            "vcs.checked_out_delete_reason",
                            repos = scope.repo_badges.join(", ")
                        ))
                    };
                    Some(reason)
                } else {
                    busy_guard()
                },
                separator_before: false,
            },
            SubmenuActionKind::DeleteRemote => SubmenuItem {
                kind,
                icon: Lucide::Trash,
                label: tr("vcs.delete_remote")(),
                disabled_reason: if missing_remote {
                    busy_guard().or_else(|| Some(tr("vcs.remote_missing_reason")()))
                } else {
                    busy_guard()
                },
                separator_before: true,
            },
            SubmenuActionKind::PushTag => SubmenuItem {
                kind,
                icon: Lucide::ArrowUpFromLine,
                label: tr("vcs.push_tag")(),
                disabled_reason: repo_guard(),
                separator_before: true,
            },
            SubmenuActionKind::DeleteTag => SubmenuItem {
                kind,
                icon: Lucide::Trash,
                label: tr("vcs.delete_tag")(),
                disabled_reason: busy_guard(),
                separator_before: false,
            },
        })
        .collect()
}

fn run_submenu_item(
    kind: SubmenuActionKind,
    branch: &GitRef,
    current_branch: Option<String>,
    dispatch: impl Fn(Operation),
) {
    let source_ref = match branch.kind {
        RefKind::Local => branch.name.clone(),
        RefKind::Remote => format!("refs/remotes/{}", branch.name),
        RefKind::Tag => format!("refs/tags/{}", branch.name),
    };
    match kind {
        SubmenuActionKind::Checkout => {
            if writing() {
                return;
            }
            let op = match branch.kind {
                RefKind::Local => Operation::SwitchBranch {
                    name: branch.name.clone(),
                },
                RefKind::Remote => Operation::Track {
                    name: branch.name.clone(),
                },
                RefKind::Tag => Operation::Workflow(vcs::Workflow::Checkout { id: source_ref }),
            };
            dispatch(op);
        }
        SubmenuActionKind::NewBranchFrom => {
            workflows::at(workflows::Dialog::NewBranch, source_ref);
        }
        SubmenuActionKind::CheckoutAndRebase => {
            let Some(onto) = current_branch else {
                return;
            };
            if writing() {
                return;
            }
            dispatch(Operation::Workflow(vcs::Workflow::CheckoutRebase {
                branch: branch.name.clone(),
                onto,
            }));
        }
        SubmenuActionKind::CompareWithCurrent => {
            let Some(current) = current_branch else {
                return;
            };
            workflows::compare_branches(
                branch.clone(),
                GitRef {
                    kind: RefKind::Local,
                    name: current,
                },
            );
        }
        SubmenuActionKind::ShowDiffWithWorkingTree => {
            if writing() {
                return;
            }
            if let Some(root) = store::git::selected() {
                super::diff_tabs::history_detail(
                    root,
                    Operation::CompareWorkingTree {
                        reference: source_ref,
                    },
                    false,
                );
            }
        }
        SubmenuActionKind::RebaseCurrentOnto => {
            if current_branch.is_none() || writing() {
                return;
            }
            dispatch(Operation::Workflow(vcs::Workflow::Rebase {
                base: if branch.kind == RefKind::Tag {
                    source_ref
                } else {
                    branch.name.clone()
                },
                steps: None,
            }));
        }
        SubmenuActionKind::MergeIntoCurrent => {
            let Some(current) = current_branch else {
                return;
            };
            if writing() {
                return;
            }
            let op = match branch.kind {
                RefKind::Remote => Operation::Workflow(vcs::Workflow::MergeRef {
                    source: branch.name.clone(),
                    target: current,
                }),
                RefKind::Tag => Operation::Workflow(vcs::Workflow::MergeRef {
                    source: source_ref,
                    target: current,
                }),
                RefKind::Local => Operation::Merge {
                    name: branch.name.clone(),
                },
            };
            dispatch(op);
        }
        SubmenuActionKind::Update => {
            if writing() {
                return;
            }
            if branch.kind == RefKind::Remote {
                if let Some((remote, _)) = branch.name.split_once('/') {
                    dispatch(Operation::Workflow(vcs::Workflow::FetchRemote {
                        remote: remote.to_owned(),
                    }));
                }
            } else {
                dispatch(Operation::Workflow(vcs::Workflow::UpdateBranch {
                    branch: branch.name.clone(),
                }));
            }
        }
        SubmenuActionKind::NewWorktreeFrom => {
            workflows::at(workflows::Dialog::NewWorktree, source_ref);
        }
        SubmenuActionKind::Push => {
            workflows::at(workflows::Dialog::Push, branch.name.clone());
        }
        SubmenuActionKind::Rename => {
            workflows::at(workflows::Dialog::RenameBranch, branch.name.clone());
        }
        SubmenuActionKind::Delete => {
            if writing() {
                return;
            }
            dispatch(Operation::DeleteBranch {
                name: branch.name.clone(),
            });
        }
        SubmenuActionKind::DeleteRemote => {
            if writing() {
                return;
            }
            if let Some((remote, target_branch)) = branch.name.split_once('/') {
                dispatch(Operation::Workflow(vcs::Workflow::DeleteRemoteBranch {
                    remote: remote.to_owned(),
                    branch: target_branch.to_owned(),
                }));
            }
        }
        SubmenuActionKind::PushTag => {
            workflows::at(workflows::Dialog::PushTag, branch.name.clone());
        }
        SubmenuActionKind::DeleteTag => {
            if writing() {
                return;
            }
            dispatch(Operation::Workflow(vcs::Workflow::DeleteTag {
                name: branch.name.clone(),
            }));
        }
    }
}

const FILLED_STAR_SVG: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" width="24" height="24" fill="currentColor" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M11.525 2.295a.53.53 0 0 1 .95 0l2.31 4.679a2.123 2.123 0 0 0 1.595 1.16l5.166.756a.53.53 0 0 1 .294.904l-3.736 3.638a2.123 2.123 0 0 0-.611 1.878l.882 5.14a.53.53 0 0 1-.771.56l-4.618-2.428a2.122 2.122 0 0 0-1.973 0L6.396 21.01a.53.53 0 0 1-.77-.56l.881-5.139a2.122 2.122 0 0 0-.611-1.879L2.16 9.795a.53.53 0 0 1 .294-.906l5.165-.755a2.122 2.122 0 0 0 1.597-1.16z"/></svg>"#;

fn branch_star_icon(favorited: bool, row_selected: bool) -> AnyElement {
    if favorited {
        svg(nsh_core::element::ImageSrc::svg_markup(FILLED_STAR_SVG))
            .w(px(12.5))
            .h(px(12.5))
            .flex_shrink_0()
            .text_color(|| color(crate::theme::role("icon-warning")))
            .into_element()
    } else {
        lucide_icon(Lucide::Star, 12.5, move || {
            color(if row_selected {
                theme().sidebar_primary_foreground.opacity(0.75)
            } else {
                theme().muted_foreground.opacity(0.6)
            })
        })
        .into_element()
    }
}

fn is_favorite_branch(branch: &GitRef, favorites: &BTreeSet<String>) -> bool {
    branch
        .branch_canonical_name()
        .is_some_and(|canonical| favorites.contains(&canonical))
}

fn branch_row_background(selected: bool, hovered: bool, is_current: bool) -> AdaptiveColor {
    if selected || hovered {
        item_background(selected, hovered)
    } else if is_current {
        theme().card
    } else {
        AdaptiveColor::TRANSPARENT
    }
}

struct BranchListOptions<'a> {
    merging: bool,
    annotated: bool,
    show_actions: bool,
    show_recent: bool,
    show_tags: bool,
    group_by_prefix: bool,
    recent: &'a [String],
    collapsed: &'a BTreeSet<(RefKind, String)>,
    favorites: &'a BTreeSet<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct GroupSortKey {
    lower: String,
    exact: String,
}

#[derive(Default)]
struct PrefixTreeNode {
    folders: BTreeMap<GroupSortKey, PrefixTreeNode>,
    branches: Vec<(GitRef, CurrentScope)>,
}

fn append_grouped_section(
    rows: &mut Vec<RowEntry>,
    kind: RefKind,
    items: Vec<(GitRef, CurrentScope)>,
    collapsed: &BTreeSet<(RefKind, String)>,
    favorites: &BTreeSet<String>,
) {
    let mut favorite_items = Vec::new();
    let mut remaining_items = Vec::new();
    for (branch, scope) in items {
        if is_favorite_branch(&branch, favorites) {
            favorite_items.push((branch, scope));
        } else {
            remaining_items.push((branch, scope));
        }
    }
    favorite_items.sort_by(|(a, a_scope), (b, b_scope)| {
        b_scope
            .is_current_target
            .cmp(&a_scope.is_current_target)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
            .then_with(|| a.name.cmp(&b.name))
    });
    for (branch, scope) in favorite_items {
        rows.push(RowEntry {
            choice: Choice::Branch(branch),
            scope: Some(scope),
            depth: 0,
        });
    }

    let mut root = PrefixTreeNode::default();
    for (branch, scope) in remaining_items {
        let parts: Vec<&str> = branch.name.split('/').collect();
        if parts.len() > 1 && !parts[..parts.len() - 1].iter().any(|s| s.is_empty()) {
            let mut cursor = &mut root;
            for &segment in &parts[..parts.len() - 1] {
                let key = GroupSortKey {
                    lower: segment.to_lowercase(),
                    exact: segment.to_owned(),
                };
                cursor = cursor.folders.entry(key).or_default();
            }
            cursor.branches.push((branch, scope));
        } else {
            root.branches.push((branch, scope));
        }
    }
    flatten_prefix_tree(root, kind, "", 0, collapsed, rows);
}

fn flatten_prefix_tree(
    node: PrefixTreeNode,
    kind: RefKind,
    prefix: &str,
    depth: usize,
    collapsed: &BTreeSet<(RefKind, String)>,
    rows: &mut Vec<RowEntry>,
) {
    for (key, child) in node.folders {
        let path = if prefix.is_empty() {
            key.exact.clone()
        } else {
            format!("{prefix}/{}", key.exact)
        };
        let is_collapsed = collapsed.contains(&(kind, path.clone()));
        rows.push(RowEntry {
            choice: Choice::Group(PrefixGroup {
                kind,
                path: path.clone(),
                segment: key.exact,
                depth,
                collapsed: is_collapsed,
            }),
            scope: None,
            depth,
        });
        if !is_collapsed {
            flatten_prefix_tree(child, kind, &path, depth + 1, collapsed, rows);
        }
    }
    let mut branches = node.branches;
    branches.sort_by(|(a, a_scope), (b, b_scope)| {
        b_scope
            .is_current_target
            .cmp(&a_scope.is_current_target)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
            .then_with(|| a.name.cmp(&b.name))
    });
    for (branch, scope) in branches {
        rows.push(RowEntry {
            choice: Choice::Branch(branch),
            scope: Some(scope),
            depth,
        });
    }
}

fn resolve_local_branch_fallback(rows: &[RowEntry], branch: &GitRef) -> Option<usize> {
    if let Some(pos) = rows
        .iter()
        .position(|entry| matches!(&entry.choice, Choice::Branch(b) if b == branch))
    {
        return Some(pos);
    }
    let mut prefix: &str = &branch.name;
    while let Some((parent, _)) = prefix.rsplit_once('/') {
        if let Some(pos) = rows.iter().position(|entry| {
            matches!(
                &entry.choice,
                Choice::Group(group) if group.kind == branch.kind && group.path == parent
            )
        }) {
            return Some(pos);
        }
        prefix = parent;
    }
    None
}

fn resolve_preserved_index(rows: &[RowEntry], target: &Choice) -> Option<usize> {
    match target {
        Choice::Action(key) => rows
            .iter()
            .position(|entry| entry.choice == Choice::Action(key)),
        Choice::Group(group) => rows
            .iter()
            .position(|entry| {
                matches!(
                    &entry.choice,
                    Choice::Group(other) if other.kind == group.kind && other.path == group.path
                )
            })
            .or_else(|| {
                let prefix = format!("{}/", group.path);
                rows.iter().position(|entry| {
                    matches!(
                        &entry.choice,
                        Choice::Branch(branch)
                            if branch.kind == group.kind && branch.name.starts_with(&prefix)
                    )
                })
            }),
        Choice::Recent(branch) => rows
            .iter()
            .position(|entry| matches!(&entry.choice, Choice::Recent(b) if b == branch))
            .or_else(|| resolve_local_branch_fallback(rows, branch)),
        Choice::Branch(branch) => resolve_local_branch_fallback(rows, branch),
    }
}

fn row_indent_px(depth: usize) -> f32 {
    8. + 14. * depth.min(6) as f32
}

fn build_rows(
    query: &str,
    ctx: &RepoScope,
    refs: Vec<GitRef>,
    options: &BranchListOptions<'_>,
) -> Vec<RowEntry> {
    let q = query.trim().to_lowercase();
    let include_action =
        |key: &'static str| q.is_empty() || (options.show_actions && matches_action(key, &q));
    let mut rows = Vec::new();
    if options.merging {
        for key in ["vcs.conflict_list", "vcs.abort"] {
            if include_action(key) {
                rows.push(RowEntry {
                    choice: Choice::Action(key),
                    scope: None,
                    depth: 0,
                });
            }
        }
    }
    for key in [
        "vcs.update",
        "vcs.status",
        "vcs.push",
        "vcs.create",
        "vcs.checkout_tag_or_revision",
        "vcs.pull",
        "vcs.fetch",
        "vcs.manage_remotes",
        "vcs.operations",
    ] {
        if include_action(key) {
            rows.push(RowEntry {
                choice: Choice::Action(key),
                scope: None,
                depth: 0,
            });
        }
    }
    let locals: Vec<(GitRef, CurrentScope)> = refs
        .iter()
        .filter(|r| r.kind == RefKind::Local && r.name.to_lowercase().contains(&q))
        .map(|r| (r.clone(), branch_scope(r, ctx)))
        .collect();
    if options.show_recent && !options.recent.is_empty() {
        let mut seen = BTreeSet::new();
        let mut favorite_recent = Vec::new();
        let mut other_recent = Vec::new();
        for recent_name in options.recent {
            if !seen.insert(recent_name.as_str()) {
                continue;
            }
            if let Some((branch, scope)) = locals
                .iter()
                .find(|(r, scope)| r.name == *recent_name && !scope.fully_checked_out)
            {
                let entry = RowEntry {
                    choice: Choice::Recent(branch.clone()),
                    scope: Some(scope.clone()),
                    depth: 0,
                };
                if is_favorite_branch(branch, options.favorites) {
                    favorite_recent.push(entry);
                } else {
                    other_recent.push(entry);
                }
            }
        }
        rows.extend(favorite_recent);
        rows.extend(other_recent);
    }
    let remotes: Vec<(GitRef, CurrentScope)> = refs
        .iter()
        .filter(|r| r.kind == RefKind::Remote && r.name.to_lowercase().contains(&q))
        .map(|r| (r.clone(), branch_scope(r, ctx)))
        .collect();
    let tags: Vec<(GitRef, CurrentScope)> = if options.show_tags {
        refs.iter()
            .filter(|r| r.kind == RefKind::Tag && r.name.to_lowercase().contains(&q))
            .map(|r| (r.clone(), branch_scope(r, ctx)))
            .collect()
    } else {
        Vec::new()
    };
    if options.group_by_prefix {
        append_grouped_section(
            &mut rows,
            RefKind::Local,
            locals,
            options.collapsed,
            options.favorites,
        );
        append_grouped_section(
            &mut rows,
            RefKind::Remote,
            remotes,
            options.collapsed,
            options.favorites,
        );
        if options.show_tags {
            append_grouped_section(
                &mut rows,
                RefKind::Tag,
                tags,
                options.collapsed,
                options.favorites,
            );
        }
    } else {
        let mut favorite_current_locals = Vec::new();
        let mut favorite_other_locals = Vec::new();
        let mut current_locals = Vec::new();
        let mut other_locals = Vec::new();
        for (r, scope) in locals {
            let fav = is_favorite_branch(&r, options.favorites);
            let is_current = scope.is_current_target;
            let entry = RowEntry {
                choice: Choice::Branch(r),
                scope: Some(scope),
                depth: 0,
            };
            match (fav, is_current) {
                (true, true) => favorite_current_locals.push(entry),
                (true, false) => favorite_other_locals.push(entry),
                (false, true) => current_locals.push(entry),
                (false, false) => other_locals.push(entry),
            }
        }
        rows.extend(favorite_current_locals);
        rows.extend(favorite_other_locals);
        rows.extend(current_locals);
        rows.extend(other_locals);
        let mut favorite_remotes = Vec::new();
        let mut other_remotes = Vec::new();
        for (r, scope) in remotes {
            let fav = is_favorite_branch(&r, options.favorites);
            let entry = RowEntry {
                choice: Choice::Branch(r),
                scope: Some(scope),
                depth: 0,
            };
            if fav {
                favorite_remotes.push(entry);
            } else {
                other_remotes.push(entry);
            }
        }
        rows.extend(favorite_remotes);
        rows.extend(other_remotes);
        rows.extend(tags.into_iter().map(|(r, scope)| RowEntry {
            choice: Choice::Branch(r),
            scope: Some(scope),
            depth: 0,
        }));
    }
    let annotation = if options.annotated {
        "vcs.hide_annotations"
    } else {
        "vcs.annotate"
    };
    for key in [annotation, "vcs.branches"] {
        if include_action(key) {
            rows.push(RowEntry {
                choice: Choice::Action(key),
                scope: None,
                depth: 0,
            });
        }
    }
    rows
}

#[cfg(test)]
fn choices(
    query: &str,
    current: &str,
    refs: Vec<GitRef>,
    merging: bool,
    annotated: bool,
    show_actions: bool,
) -> Vec<Choice> {
    let empty = BTreeSet::new();
    let empty_favs = BTreeSet::new();
    choices_grouped(
        query,
        current,
        refs,
        &BranchListOptions {
            merging,
            annotated,
            show_actions,
            show_recent: false,
            show_tags: false,
            group_by_prefix: false,
            recent: &[],
            collapsed: &empty,
            favorites: &empty_favs,
        },
    )
}

#[cfg(test)]
fn choices_grouped(
    query: &str,
    current: &str,
    refs: Vec<GitRef>,
    options: &BranchListOptions<'_>,
) -> Vec<Choice> {
    let ctx = RepoScope {
        multi_roots: false,
        sync_all: false,
        selected_root: None,
        selected_branch: (!current.is_empty()).then(|| current.to_owned()),
        roots: Vec::new(),
        status: BTreeMap::new(),
    };
    build_rows(query, &ctx, refs, options)
        .into_iter()
        .map(|entry| entry.choice)
        .collect()
}

fn can_fetch_from_refs(has_repo: bool, writing: bool, refs: &[GitRef]) -> bool {
    has_repo && !writing && refs.iter().any(|r| r.kind == RefKind::Remote)
}

fn list(
    shown: Signal<bool>,
    refs: impl Fn() -> Vec<GitRef> + Copy + 'static,
    dispatch: impl Fn(Operation) + Copy + 'static,
) -> impl IntoElement {
    let query = signal(String::new());
    let creating = signal(false);
    let collapsed_state = prefix_collapse_state();
    let search_collapsed: Signal<BTreeSet<(RefKind, String)>> = signal(BTreeSet::new());
    let toggle_group = move |kind: RefKind, path: String| {
        let key = (kind, path);
        if query.with_untracked(|q| !q.trim().is_empty()) {
            search_collapsed.update(|set| {
                if !set.remove(&key) {
                    set.insert(key);
                }
            });
        } else {
            collapsed_state.update(|state| {
                if !state.0.remove(&key) {
                    state.0.insert(key);
                }
            });
        }
    };
    let rows = computed(move || {
        let scope_ctx = RepoScope::from_store();
        let current_query = query.get();
        let collapsed = if current_query.trim().is_empty() {
            collapsed_state.with(|c| c.0.clone())
        } else {
            search_collapsed.get()
        };
        let recent = store::git::recent_branches();
        let favorite_refs = store::git::favorite_branches();
        let options = BranchListOptions {
            merging: store::git::merging(),
            annotated: store::git::annotated(),
            show_actions: store::git::show_search_actions(),
            show_recent: store::git::show_recent_branches(),
            show_tags: store::git::show_tags(),
            group_by_prefix: store::git::group_by_prefix(),
            recent: &recent,
            collapsed: &collapsed,
            favorites: &favorite_refs,
        };
        build_rows(&current_query, &scope_ctx, refs(), &options)
    });
    let selected = signal(0usize);
    let submenu: Signal<Option<OpenSubmenu>> = signal(None);
    let pending_delete: Signal<Option<PendingDelete>> = signal(None);
    let submenu_index = signal(0usize);
    let row_targets: Stored<Vec<Option<OpenSubmenu>>> = stored(Vec::new());
    let submenu_items = computed(move || {
        let Some(open) = submenu.get() else {
            return Vec::new();
        };
        let repo_scope = RepoScope::from_store();
        let ctx = SubmenuContext::from_store(&repo_scope);
        build_submenu_items(&open.branch, &open.scope, &ctx)
    });
    let prev_rows: Stored<Vec<RowEntry>> = stored(Vec::new());
    let prev_query: Stored<String> = stored(String::new());
    let prev_grouped: Stored<bool> = stored(store::git::group_by_prefix());
    effect(move || {
        let current_rows = rows.get();
        let current_query = query.get();
        let current_grouped = store::git::group_by_prefix();
        let query_changed = prev_query.with(|q| *q != current_query);
        let grouped_changed = prev_grouped.get() != current_grouped;
        let old_idx = selected.get_untracked();
        let old_choice = prev_rows.with(|r| r.get(old_idx).map(|entry| entry.choice.clone()));
        let len = current_rows.len();
        let next_selected = if len == 0 {
            0
        } else if query_changed {
            if current_query.trim().is_empty() {
                old_choice
                    .as_ref()
                    .and_then(|choice| resolve_preserved_index(&current_rows, choice))
                    .unwrap_or(0)
            } else {
                current_rows
                    .iter()
                    .position(|entry| !matches!(entry.choice, Choice::Group(_)))
                    .unwrap_or(0)
            }
        } else if grouped_changed || prev_rows.with(|r| *r != current_rows) {
            old_choice
                .as_ref()
                .and_then(|choice| resolve_preserved_index(&current_rows, choice))
                .unwrap_or_else(|| old_idx.min(len - 1))
        } else {
            old_idx.min(len - 1)
        };
        if old_idx != next_selected {
            selected.set(next_selected);
        }
        prev_query.replace(current_query);
        prev_grouped.replace(current_grouped);
        prev_rows.replace(current_rows.clone());
        if let Some(open) = submenu.get_untracked()
            && !current_rows
                .iter()
                .any(|entry| entry.choice.branch_ref() == Some(&open.branch))
        {
            submenu.set(None);
        }
        if let Some(pending) = pending_delete.get_untracked()
            && !current_rows
                .iter()
                .any(|entry| entry.choice.branch_ref() == Some(&pending.branch))
        {
            pending_delete.set(None);
        }
    });
    effect(move || {
        let len = submenu_items.with(Vec::len);
        let current = submenu_index.get_untracked();
        if len == 0 {
            if current != 0 {
                submenu_index.set(0);
            }
        } else if current >= len {
            submenu_index.set(len - 1);
        }
    });
    let size = popup_size_state();
    let measured = signal((0.0_f32, 0.0_f32));
    let resized_from = stored(PopupSize {
        width: POPUP_WIDTH,
        height: 0.,
    });
    let field = element_ref();
    crate::controls::viewport::reveal_field(field);
    let field_focused = signal(true);
    field.on_focus_in(move || field_focused.set(true));
    field.on_focus_out(move || field_focused.set(false));
    let (folder, sync, settings) = (element_ref(), element_ref(), element_ref());
    let (delete_cancel, delete_confirm) = (element_ref(), element_ref());
    let delete_cancel_focused = signal(true);
    let tab_order = if repositories::multi_roots() {
        vec![field, folder, sync, settings]
    } else {
        vec![field, settings]
    };
    let tab_index = signal(0usize);
    let toolbar_focused = signal(false);
    let star_focused = signal(false);
    for (i, target) in tab_order.iter().enumerate() {
        target.on_focus_in(move || {
            tab_index.set(i);
            toolbar_focused.set(i > 0);
        });
        if i > 0 {
            target.on_focus_out(move || toolbar_focused.set(false));
        }
    }
    delete_cancel.on_focus_in(move || delete_cancel_focused.set(true));
    delete_confirm.on_focus_in(move || delete_cancel_focused.set(false));
    for (key, forward) in [("tab", true), ("shift+tab", false)] {
        let tab_order = tab_order.clone();
        popup_key(key, move || {
            if pending_delete.with_untracked(Option::is_some) {
                let next_cancel = !delete_cancel_focused.get_untracked();
                delete_cancel_focused.set(next_cancel);
                if next_cancel {
                    delete_cancel.focus();
                } else {
                    delete_confirm.focus();
                }
                return;
            }
            let len = tab_order.len();
            tab_index.update(|i| *i = (*i + if forward { 1 } else { len - 1 }) % len);
            tab_order[tab_index.get_untracked()].focus();
        });
    }
    let open_submenu = move |target: OpenSubmenu| {
        pending_delete.set(None);
        submenu_index.set(0);
        submenu.set(Some(target));
        field.focus();
    };
    let activate_submenu = move |index: usize| {
        let Some(open) = submenu.get_untracked() else {
            return;
        };
        let Some(item) = submenu_items.with_untracked(|items| items.get(index).cloned()) else {
            return;
        };
        if item.disabled_reason.is_some() {
            return;
        }
        match item.kind {
            SubmenuActionKind::Delete | SubmenuActionKind::DeleteTag => {
                submenu.set(None);
                pending_delete.set(Some(PendingDelete {
                    branch: open.branch,
                    remote_parts: None,
                    anchor: open.anchor,
                }));
            }
            SubmenuActionKind::DeleteRemote => {
                let Some((remote, target_branch)) = open.branch.name.split_once('/') else {
                    return;
                };
                submenu.set(None);
                pending_delete.set(Some(PendingDelete {
                    branch: open.branch.clone(),
                    remote_parts: Some((remote.to_owned(), target_branch.to_owned())),
                    anchor: open.anchor,
                }));
            }
            other => {
                let current_branch = resolve_current_branch(&RepoScope::from_store()).ok();
                submenu.set(None);
                shown.set(false);
                run_submenu_item(other, &open.branch, current_branch, dispatch);
            }
        }
    };
    for (key, forward) in [("up", false), ("down", true)] {
        popup_key(key, move || {
            if creating.get_untracked() || pending_delete.with_untracked(Option::is_some) {
                return;
            }
            if submenu.with_untracked(Option::is_some) {
                let len = submenu_items.with_untracked(Vec::len);
                if len == 0 {
                    return;
                }
                submenu_index.update(|i| *i = (*i + if forward { 1 } else { len - 1 }) % len);
            } else {
                let len = rows.with_untracked(Vec::len);
                if len == 0 {
                    return;
                }
                selected.update(|i| *i = (*i + if forward { 1 } else { len - 1 }) % len);
            }
        });
    }
    popup_key("right", move || {
        if creating.get_untracked()
            || pending_delete.with_untracked(Option::is_some)
            || submenu.with_untracked(Option::is_some)
        {
            return;
        }
        let index = selected.get_untracked();
        if let Some(Choice::Group(group)) =
            rows.with_untracked(|v| v.get(index).map(|entry| entry.choice.clone()))
        {
            if group.collapsed {
                toggle_group(group.kind, group.path);
            } else if rows.with_untracked(|v| {
                v.get(index + 1)
                    .is_some_and(|next| next.depth > group.depth)
            }) {
                selected.set(index + 1);
            }
            return;
        }
        if let Some(target) = row_targets.with(|targets| targets.get(index).and_then(Clone::clone))
        {
            open_submenu(target);
        }
    });
    popup_key("left", move || {
        if creating.get_untracked() || pending_delete.with_untracked(Option::is_some) {
            return;
        }
        if submenu.with_untracked(Option::is_some) {
            submenu.set(None);
            field.focus();
            return;
        }
        let index = selected.get_untracked();
        let Some(entry) = rows.with_untracked(|v| v.get(index).cloned()) else {
            return;
        };
        match entry.choice {
            Choice::Group(group) if !group.collapsed => {
                toggle_group(group.kind, group.path);
            }
            _ if entry.depth > 0 => {
                let parent = rows.with_untracked(|v| {
                    v[..index].iter().rposition(|candidate| {
                        matches!(candidate.choice, Choice::Group(_))
                            && candidate.depth + 1 == entry.depth
                    })
                });
                if let Some(parent_idx) = parent {
                    selected.set(parent_idx);
                }
            }
            _ => {}
        }
    });
    let toggle_favorite = move |branch: &GitRef| {
        if matches!(branch.kind, RefKind::Local | RefKind::Remote) {
            let target_root = store::git::selected().unwrap_or_default();
            store::git::toggle_favorite_branch(&target_root, branch);
        }
    };
    let space_can_toggle = move || {
        !creating.get_untracked()
            && pending_delete.with_untracked(Option::is_none)
            && submenu.with_untracked(Option::is_none)
            && !toolbar_focused.get_untracked()
            && !star_focused.get_untracked()
            && (query.with_untracked(|q| q.trim().is_empty()) || !field_focused.get_untracked())
            && rows.with_untracked(|v| {
                v.get(selected.get_untracked()).is_some_and(|entry| {
                    matches!(entry.choice, Choice::Group(_))
                        || entry
                            .choice
                            .branch_ref()
                            .is_some_and(|r| matches!(r.kind, RefKind::Local | RefKind::Remote))
                })
            })
    };
    let space_handle = nsh_core::element::on_key_with_handle(
        "space",
        nsh_core::element::KeyOptions {
            when: nsh_core::keymap::When::Always,
            ..Default::default()
        },
        move |_| {
            if !space_can_toggle() {
                return;
            }
            let index = selected.get_untracked();
            let Some(entry) = rows.with_untracked(|v| v.get(index).cloned()) else {
                return;
            };
            match entry.choice {
                Choice::Group(group) => toggle_group(group.kind, group.path),
                Choice::Recent(branch) | Choice::Branch(branch) => toggle_favorite(&branch),
                Choice::Action(_) => {}
            }
        },
    );
    effect(move || {
        let active = !creating.get()
            && pending_delete.with(Option::is_none)
            && submenu.with(Option::is_none)
            && !toolbar_focused.get()
            && !star_focused.get()
            && (query.with(|q| q.trim().is_empty()) || !field_focused.get())
            && rows.with(|v| {
                v.get(selected.get()).is_some_and(|entry| {
                    matches!(entry.choice, Choice::Group(_))
                        || entry
                            .choice
                            .branch_ref()
                            .is_some_and(|r| matches!(r.kind, RefKind::Local | RefKind::Remote))
                })
            });
        space_handle.set_pass_through(!active);
    });
    let shift_space_can_toggle = move || {
        !creating.get_untracked()
            && pending_delete.with_untracked(Option::is_none)
            && submenu.with_untracked(Option::is_none)
            && !toolbar_focused.get_untracked()
            && !star_focused.get_untracked()
            && rows.with_untracked(|v| {
                v.get(selected.get_untracked()).is_some_and(|entry| {
                    entry
                        .choice
                        .branch_ref()
                        .is_some_and(|r| matches!(r.kind, RefKind::Local | RefKind::Remote))
                })
            })
    };
    let shift_space_handle = nsh_core::element::on_key_with_handle(
        "shift+space",
        nsh_core::element::KeyOptions {
            when: nsh_core::keymap::When::Always,
            ..Default::default()
        },
        move |_| {
            if !shift_space_can_toggle() {
                return;
            }
            let index = selected.get_untracked();
            if let Some(branch) =
                rows.with_untracked(|v| v.get(index).and_then(|e| e.choice.branch_ref().cloned()))
            {
                toggle_favorite(&branch);
            }
        },
    );
    effect(move || {
        let active = !creating.get()
            && pending_delete.with(Option::is_none)
            && submenu.with(Option::is_none)
            && !toolbar_focused.get()
            && !star_focused.get()
            && rows.with(|v| {
                v.get(selected.get()).is_some_and(|entry| {
                    entry
                        .choice
                        .branch_ref()
                        .is_some_and(|r| matches!(r.kind, RefKind::Local | RefKind::Remote))
                })
            });
        shift_space_handle.set_pass_through(!active);
    });
    let choose = move |index: usize| {
        let Some(entry) = rows.with(|v| v.get(index).cloned()) else {
            return;
        };
        if entry.choice == Choice::Action("vcs.create") {
            creating.set(true);
            submenu.set(None);
            pending_delete.set(None);
            field.focus();
        } else if let Choice::Group(group) = entry.choice {
            submenu.set(None);
            pending_delete.set(None);
            toggle_group(group.kind, group.path);
            field.focus();
        } else if entry.choice.branch_ref().is_some()
            && entry.scope.as_ref().is_some_and(|s| s.fully_checked_out)
        {
            if let Some(target) =
                row_targets.with(|targets| targets.get(index).and_then(Clone::clone))
            {
                open_submenu(target);
            }
        } else {
            submenu.set(None);
            pending_delete.set(None);
            shown.set(false);
            entry.choice.run(dispatch);
        }
    };
    let branch_card = move || !repositories::multi_roots() && store::git_branch().is_some();
    let settings_menu = popup_menu()
        .trigger(
            view()
                .element_ref(&settings)
                .test_id("branch.settings")
                .accessible(true)
                .label(tr("vcs.branch_settings"))
                .focusable(true)
                .cursor_pointer()
                .w(px(24.))
                .h(px(24.))
                .flex_row()
                .items_center()
                .justify_center()
                .rounded(px(4.))
                .hover(|s| s.bg(|| theme().accent))
                .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
                .tooltip(hint_tooltip(tr("vcs.branch_settings")))
                .child(lucide_icon(Lucide::Settings, 14., || {
                    color(theme().muted_foreground)
                })),
        )
        .child(
            icon_menu_action(
                Some(Lucide::Scan),
                tr("vcs.restore_popup_size"),
                None,
                move || size.set(PopupSizeState(None)),
            )
            .test_id("branch.restore_popup_size")
            .disabled(move || size.with(|s| s.0.is_none())),
        )
        .child(menu_divider())
        .child(
            crate::controls::context_menu_check_action(
                store::git::show_recent_branches,
                tr("vcs.show_recent_branches"),
                None,
                || false,
                || store::git::set_show_recent_branches(!store::git::show_recent_branches()),
            )
            .test_id("branch.show_recent"),
        )
        .child(
            crate::controls::context_menu_check_action(
                store::git::show_tags,
                tr("vcs.show_tags"),
                None,
                || false,
                || store::git::set_show_tags(!store::git::show_tags()),
            )
            .test_id("branch.show_tags"),
        )
        .child(
            crate::controls::context_menu_check_action(
                store::git::show_search_actions,
                tr("vcs.show_actions_in_search"),
                None,
                || false,
                || store::git::set_show_search_actions(!store::git::show_search_actions()),
            )
            .test_id("branch.show_actions_in_search"),
        )
        .child(
            crate::controls::context_menu_check_action(
                store::git::group_by_prefix,
                tr("vcs.group_by_prefix"),
                None,
                || false,
                || store::git::set_group_by_prefix(!store::git::group_by_prefix()),
            )
            .test_id("branch.group_by_prefix"),
        );
    let width_handle = resize_handle()
        .axis(Axis::Horizontal)
        .edge(HandleEdge::Trailing)
        .accessibility_label(tr("vcs.resize_popup_width"))
        .on_drag_start(move || {
            resized_from.replace(current_popup_size(size, measured));
        })
        .on_drag_move(move |offset: &Points| {
            let from = resized_from.get();
            let max = popup_max_width();
            let width = (from.width + offset.0).clamp(POPUP_MIN_WIDTH.min(max), max);
            let height = popup_height(PopupSize {
                width: from.width,
                height: from.height,
            });
            size.set(PopupSizeState(Some(PopupSize { width, height })));
        })
        .child(
            view()
                .w(px(1.))
                .h_full()
                .app_class("bg-transparent group-hover:bg-border group-active:bg-primary"),
        );
    let height_handle = resize_handle()
        .axis(Axis::Vertical)
        .edge(HandleEdge::Trailing)
        .accessibility_label(tr("vcs.resize_popup_height"))
        .on_drag_start(move || {
            resized_from.replace(current_popup_size(size, measured));
        })
        .on_drag_move(move |offset: &Points| {
            let from = resized_from.get();
            let max = popup_max_height();
            let height = (from.height + offset.0).clamp(POPUP_MIN_HEIGHT.min(max), max);
            let width = popup_width(Some(PopupSize {
                width: from.width,
                height: from.height,
            }));
            size.set(PopupSizeState(Some(PopupSize { width, height })));
        })
        .child(
            view()
                .w_full()
                .h(px(1.))
                .app_class("bg-transparent group-hover:bg-border group-active:bg-primary"),
        );
    view()
        .relative()
        .test_id("branch.popup")
        .w(move || px(popup_width(size.with(|s| s.0))))
        .h(move || match size.with(|s| s.0) {
            Some(size) => Length::from(px(popup_height(size))),
            None => Length::Auto,
        })
        .max_h(move || Length::from(px(popup_max_height())))
        .on_layout(move |bounds: &Bounds<Points>| {
            let next = (bounds.size.width.0, bounds.size.height.0);
            if measured.get_untracked() != next {
                measured.set(next);
            }
        })
        .flex_col()
        .p_1p5()
        .gap_1()
        .overflow_hidden()
        .child(
            view()
                .w_full()
                .flex_row()
                .items_center()
                .gap_1()
                .child(when(branch_card, || {
                    let repo_name = store::git::selected()
                        .and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
                        .unwrap_or_default();
                    let has_repo = !repo_name.is_empty();
                    view()
                        .flex_1()
                        .min_w(px(0.))
                        .px_2()
                        .py_1()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .rounded(px(4.))
                        .bg(|| theme().card)
                        .child(
                            view()
                                .flex_1()
                                .min_w(px(0.))
                                .flex_row()
                                .items_center()
                                .gap_1p5()
                                .child(lucide_icon(Lucide::GitBranch, 13.5, || color(theme().ring)))
                                .child(
                                    text(|| store::git_branch().unwrap_or_default())
                                        .min_w(px(0.))
                                        .truncate()
                                        .text_size(px(12.5))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(|| theme().foreground),
                                ),
                        )
                        .child(when(
                            move || has_repo,
                            move || {
                                text(SharedString::from(repo_name.clone()))
                                    .max_w(px(110.))
                                    .truncate()
                                    .text_size(px(11.))
                                    .text_color(|| theme().muted_foreground)
                            },
                        ))
                }))
                .child(when(move || !branch_card(), || view().flex_1()))
                .child(settings_menu),
        )
        .child(when(repositories::multi_roots, move || {
            repositories::controls(folder, sync)
        }))
        .child(when(
            move || creating.get() && repositories::enabled(),
            || {
                text(tr("sync_repos.create"))
                    .px_2()
                    .text_size(px(12.))
                    .text_color(|| theme().muted_foreground)
            },
        ))
        .child(
            field_frame()
                .h(px(28.))
                .child(lucide_icon(Lucide::Search, 13.5, || {
                    color(theme().muted_foreground)
                }))
                .child(
                    inline_input()
                        .element_ref(&field)
                        .test_id("branch-search")
                        .flex_1()
                        .h_full()
                        .auto_focus(true)
                        .placeholder(move || {
                            tr_string(search_placeholder_key(
                                creating.get(),
                                store::git::show_search_actions(),
                            ))()
                        })
                        .on_change(move |s: &str| {
                            if query.get_untracked() != s {
                                submenu.set(None);
                                pending_delete.set(None);
                                search_collapsed.set(BTreeSet::new());
                            }
                            query.set(s.to_owned());
                        })
                        .on_submit(move |value: &str| {
                            if creating.get_untracked() {
                                if !value.trim().is_empty() {
                                    shown.set(false);
                                    dispatch(Operation::CreateBranch {
                                        name: value.trim().to_owned(),
                                    })
                                }
                            } else if pending_delete.with_untracked(Option::is_some) {
                            } else if submenu.with_untracked(Option::is_some) {
                                activate_submenu(submenu_index.get_untracked())
                            } else {
                                choose(selected.get_untracked())
                            }
                        }),
                )
                .child(when(
                    move || !creating.get(),
                    move || {
                        let can_fetch = move || {
                            can_fetch_from_refs(store::git::selected().is_some(), writing(), &refs())
                        };
                        crate::controls::icon_button(
                            Lucide::Download,
                            tr("vcs.fetch"),
                            || false,
                            move || {
                                if can_fetch() {
                                    dispatch(Operation::Fetch);
                                }
                            },
                        )
                        .test_id("branch-fetch")
                        .w(px(22.))
                        .h(px(22.))
                        .disabled(move || !can_fetch())
                    },
                )),
        )
        .child(when(
            move || !creating.get(),
            move || {
                scroll()
                    .test_id("branch.list-scroll")
                    .style_when(
                        move || size.with(|s| s.0.is_some()),
                        |s| s.flex_1().min_h(px(0.)),
                    )
                    .max_h(move || {
                        let max = popup_max_height();
                        let height = match size.with(|s| s.0) {
                            Some(size) => popup_height(size),
                            None => POPUP_LIST_HEIGHT.min((max - 110.).max(60.)),
                        };
                        px(height)
                    })
                    .w_full()
                    .child(
                        view()
                            .flex_col()
                            .w_full()
                            .child(when(
                                move || rows.with(Vec::is_empty),
                                || {
                                    text(|| {
                                        tr(empty_results_key(store::git::show_search_actions()))()
                                    })
                                    .p_2()
                                    .text_size(px(12.))
                                    .text_color(|| theme().muted_foreground)
                                },
                            ))
                            .child(dynamic(move || {
                                star_focused.set(false);
                                let mut prev = None;
                                let mut result = vec![];
                                let mut targets = Vec::new();
                                let favorite_refs = store::git::favorite_branches();
                                for (i, entry) in rows.get().into_iter().enumerate() {
                                    let row = entry.choice;
                                    if row.section() != prev {
                                        if i > 0 {
                                            result.push(
                                                view()
                                                    .h(px(1.))
                                                    .my_1()
                                                    .bg(|| theme().border)
                                                    .into_element(),
                                            );
                                        }
                                        prev = row.section();
                                        if let Some(key) = prev {
                                            result.push(
                                                text(tr(key))
                                                    .px_2()
                                                    .py_1()
                                                    .text_size(px(11.5))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(|| theme().muted_foreground)
                                                    .into_element(),
                                            )
                                        }
                                    }
                                    let (icon, tone) = row.icon();
                                    let anchor = element_ref();
                                    effect(move || {
                                        if selected.get() == i {
                                            nsh_core::element::after_render(move || {
                                                anchor.reveal(Default::default());
                                            });
                                        }
                                    });
                                    match row {
                                        Choice::Group(group) => {
                                            targets.push(None);
                                            let group_kind = group.kind;
                                            let group_path = group.path;
                                            let toggle_path = group_path.clone();
                                            let is_collapsed = group.collapsed;
                                            let chevron = if is_collapsed {
                                                Lucide::ChevronRight
                                            } else {
                                                Lucide::ChevronDown
                                            };
                                            let state_label = tr(if is_collapsed {
                                                "vcs.expand_group"
                                            } else {
                                                "vcs.collapse_group"
                                            })();
                                            result.push(
                                                crate::controls::button()
                                                    .element_ref(&anchor)
                                                    .test_id(&format!("branch-item-{i}"))
                                                    .expanded(Some(!is_collapsed))
                                                    .selected(move || selected.get() == i)
                                                    .accessibility_label(SharedString::from(
                                                        format!("{group_path} ({state_label})"),
                                                    ))
                                                    .tooltip(hint_tooltip(SharedString::from(
                                                        group_path,
                                                    )))
                                                    .h(px(27.))
                                                    .w_full()
                                                    .pl(px(row_indent_px(entry.depth)))
                                                    .pr_2()
                                                    .flex_row()
                                                    .items_center()
                                                    .gap_1p5()
                                                    .rounded(px(4.))
                                                    .cursor_pointer()
                                                    .justify_start()
                                                    .bg(move || {
                                                        item_background(selected.get() == i, false)
                                                    })
                                                    .hover(move |s| {
                                                        s.bg(move || {
                                                            item_background(
                                                                selected.get() == i,
                                                                true,
                                                            )
                                                        })
                                                    })
                                                    .on_press(move || {
                                                        selected.set(i);
                                                        submenu.set(None);
                                                        pending_delete.set(None);
                                                        toggle_group(
                                                            group_kind,
                                                            toggle_path.clone(),
                                                        );
                                                        field.focus();
                                                    })
                                                    .child(lucide_icon(chevron, 11.5, move || {
                                                        color(if selected.get() == i {
                                                            theme().sidebar_primary_foreground
                                                        } else {
                                                            theme().muted_foreground
                                                        })
                                                    }))
                                                    .child(lucide_icon(icon, 13.5, move || {
                                                        color(if selected.get() == i {
                                                            theme().sidebar_primary_foreground
                                                        } else {
                                                            theme().ring
                                                        })
                                                    }))
                                                    .child(
                                                        text(SharedString::from(group.segment))
                                                            .min_w(px(0.))
                                                            .flex_1()
                                                            .truncate()
                                                            .text_size(px(12.5))
                                                            .font_weight(FontWeight::MEDIUM)
                                                            .text_color(move || {
                                                                if selected.get() == i {
                                                                    theme()
                                                                        .sidebar_primary_foreground
                                                                } else {
                                                                    theme().popover_foreground
                                                                }
                                                            }),
                                                    )
                                                    .into_element(),
                                            );
                                        }
                                        Choice::Action(_) => {
                                            targets.push(None);
                                            result.push(
                                                crate::controls::button()
                                                    .element_ref(&anchor)
                                                    .test_id(&format!("branch-item-{i}"))
                                                    .h(px(27.))
                                                    .w_full()
                                                    .px_2()
                                                    .flex_row()
                                                    .items_center()
                                                    .gap_2()
                                                    .rounded(px(4.))
                                                    .cursor_pointer()
                                                    .justify_start()
                                                    .bg(move || {
                                                        item_background(selected.get() == i, false)
                                                    })
                                                    .hover(move |s| {
                                                        s.bg(move || {
                                                            item_background(
                                                                selected.get() == i,
                                                                true,
                                                            )
                                                        })
                                                    })
                                                    .focus_visible(|s| {
                                                        s.outline(px(2.))
                                                            .outline_color(|| theme().ring)
                                                    })
                                                    .on_press(move || choose(i))
                                                    .child(lucide_icon(icon, 13.5, move || {
                                                        color(if selected.get() == i {
                                                            theme().sidebar_primary_foreground
                                                        } else {
                                                            tone.color()
                                                        })
                                                    }))
                                                    .child(
                                                        text(row.title())
                                                            .min_w(px(0.))
                                                            .flex_1()
                                                            .truncate()
                                                            .text_size(px(12.5))
                                                            .text_color(move || {
                                                                if selected.get() == i {
                                                                    theme()
                                                                        .sidebar_primary_foreground
                                                                } else {
                                                                    theme().popover_foreground
                                                                }
                                                            }),
                                                    )
                                                    .into_element(),
                                            );
                                        }
                                        Choice::Recent(branch) | Choice::Branch(branch) => {
                                            let scope = entry
                                                .scope
                                                .unwrap_or_else(CurrentScope::non_local);
                                            let target = OpenSubmenu {
                                                branch: branch.clone(),
                                                scope: scope.clone(),
                                                anchor,
                                            };
                                            targets.push(Some(target.clone()));
                                            let is_current = scope.is_current_target;
                                            let branch_title = branch.name.clone();
                                            let row_icon = if is_current {
                                                Lucide::Check
                                            } else {
                                                icon
                                            };
                                            let badge_text = if !scope.repo_badges.is_empty() {
                                                Some(SharedString::from(
                                                    scope.repo_badges.join(", "),
                                                ))
                                            } else if is_current {
                                                Some(tr("vcs.current_branch")())
                                            } else {
                                                None
                                            };
                                            let row_id = format!("branch-item-{i}");
                                            let badge_id = format!("branch-badge-{i}");
                                            let star_id = format!("branch-star-{i}");
                                            let submenu_id = format!("branch-submenu-{i}");
                                            let can_favorite = matches!(
                                                branch.kind,
                                                RefKind::Local | RefKind::Remote
                                            );
                                            let is_favorite = can_favorite
                                                && is_favorite_branch(&branch, &favorite_refs);
                                            let star_label_key = if is_favorite {
                                                "vcs.unfavorite_branch"
                                            } else {
                                                "vcs.favorite_branch"
                                            };
                                            let star_button = can_favorite.then(|| {
                                                let branch_for_star = branch.clone();
                                                let star_ref = element_ref();
                                                star_ref.on_focus_in(move || star_focused.set(true));
                                                star_ref
                                                    .on_focus_out(move || star_focused.set(false));
                                                crate::controls::button()
                                                    .element_ref(&star_ref)
                                                    .test_id(&star_id)
                                                    .selected(move || is_favorite)
                                                    .accessibility_label(tr(star_label_key))
                                                    .tooltip(hint_tooltip(tr(star_label_key)))
                                                    .flex_shrink_0()
                                                    .w(px(24.))
                                                    .h_full()
                                                    .flex_row()
                                                    .items_center()
                                                    .justify_center()
                                                    .rounded(px(4.))
                                                    .cursor_pointer()
                                                    .bg(move || {
                                                        branch_row_background(
                                                            selected.get() == i,
                                                            false,
                                                            is_current,
                                                        )
                                                    })
                                                    .hover(move |s| {
                                                        s.bg(move || {
                                                            if selected.get() == i {
                                                                theme().sidebar_primary
                                                            } else {
                                                                theme().accent
                                                            }
                                                        })
                                                    })
                                                    .focus_visible(|s| {
                                                        s.border_1()
                                                            .border_color(|| theme().ring)
                                                            .outline(px(2.))
                                                            .outline_color(|| theme().ring)
                                                    })
                                                    .on_press(move || {
                                                        star_focused.set(false);
                                                        selected.set(i);
                                                        toggle_favorite(&branch_for_star);
                                                        field.focus();
                                                    })
                                                    .child(branch_star_icon(
                                                        is_favorite,
                                                        selected.get() == i,
                                                    ))
                                                    .into_element()
                                            });
                                            result.push(
                                                view()
                                                    .element_ref(&anchor)
                                                    .h(px(27.))
                                                    .w_full()
                                                    .flex_row()
                                                    .items_center()
                                                    .gap_0()
                                                    .rounded(px(4.))
                                                    .overflow_hidden()
                                                    .child(
                                                        crate::controls::button()
                                                            .test_id(&row_id)
                                                            .tooltip(hint_tooltip(
                                                                SharedString::from(
                                                                    branch_title.clone(),
                                                                ),
                                                            ))
                                                            .flex_1()
                                                            .min_w(px(0.))
                                                            .h_full()
                                                            .pl(px(row_indent_px(entry.depth)))
                                                            .pr_2()
                                                            .flex_row()
                                                            .items_center()
                                                            .justify_start()
                                                            .gap_1p5()
                                                            .cursor_pointer()
                                                            .bg(move || {
                                                                branch_row_background(
                                                                    selected.get() == i,
                                                                    false,
                                                                    is_current,
                                                                )
                                                            })
                                                            .hover(move |s| {
                                                                s.bg(move || {
                                                                    branch_row_background(
                                                                        selected.get() == i,
                                                                        true,
                                                                        is_current,
                                                                    )
                                                                })
                                                            })
                                                            .accessibility_label(SharedString::from(
                                                                if let Some(ref badge) = badge_text
                                                                {
                                                                    format!(
                                                                        "{branch_title} ({badge})"
                                                                    )
                                                                } else {
                                                                    branch_title.clone()
                                                                },
                                                            ))
                                                            .on_press({
                                                                let target = target.clone();
                                                                move || {
                                                                    selected.set(i);
                                                                    open_submenu(target.clone());
                                                                }
                                                            })
                                                            .child(lucide_icon(
                                                                row_icon,
                                                                13.5,
                                                                move || {
                                                                    color(if selected.get() == i {
                                                                        theme()
                                                                            .sidebar_primary_foreground
                                                                    } else if is_current {
                                                                        theme().ring
                                                                    } else {
                                                                        tone.color()
                                                                    })
                                                                },
                                                            ))
                                                            .child(
                                                                text(SharedString::from(
                                                                    branch_title.clone(),
                                                                ))
                                                                .min_w(px(0.))
                                                                .flex_1()
                                                                .truncate()
                                                                .text_size(px(12.5))
                                                                .font_weight(if is_current {
                                                                    FontWeight::SEMIBOLD
                                                                } else {
                                                                    FontWeight::NORMAL
                                                                })
                                                                .text_color(move || {
                                                                    if selected.get() == i {
                                                                        theme()
                                                                            .sidebar_primary_foreground
                                                                    } else {
                                                                        theme().popover_foreground
                                                                    }
                                                                }),
                                                            )
                                                            .child({
                                                                let has_badge = badge_text.is_some();
                                                                let badge_value = badge_text
                                                                    .unwrap_or_default();
                                                                when(move || has_badge, move || {
                                                                    view()
                                                                        .test_id(&badge_id)
                                                                        .max_w(px(136.))
                                                                        .flex_shrink_0()
                                                                        .px_1p5()
                                                                        .py(px(1.))
                                                                        .rounded(px(3.))
                                                                        .bg(move || {
                                                                            if is_current {
                                                                                theme().secondary
                                                                            } else {
                                                                                theme().muted
                                                                            }
                                                                        })
                                                                        .child(
                                                                            text(
                                                                                badge_value.clone(),
                                                                            )
                                                                            .truncate()
                                                                            .text_size(px(10.5))
                                                                            .font_weight(
                                                                                FontWeight::MEDIUM,
                                                                            )
                                                                            .text_color(move || {
                                                                                if is_current {
                                                                                    theme().secondary_foreground
                                                                                } else {
                                                                                    theme().muted_foreground
                                                                                }
                                                                            }),
                                                                        )
                                                                })
                                                            }),
                                                    )
                                                    .children(star_button)
                                                    .child(
                                                        crate::controls::button()
                                                            .test_id(&submenu_id)
                                                            .accessibility_label(tr(
                                                                "vcs.branch_actions",
                                                            ))
                                                            .tooltip(hint_tooltip(tr(
                                                                "vcs.branch_actions",
                                                            )))
                                                            .flex_shrink_0()
                                                            .w(px(26.))
                                                            .h_full()
                                                            .flex_row()
                                                            .items_center()
                                                            .justify_center()
                                                            .cursor_pointer()
                                                            .bg(move || {
                                                                branch_row_background(
                                                                    selected.get() == i,
                                                                    false,
                                                                    is_current,
                                                                )
                                                            })
                                                            .hover(move |s| {
                                                                s.bg(move || {
                                                                    if selected.get() == i {
                                                                        theme().sidebar_primary
                                                                    } else {
                                                                        theme().accent
                                                                    }
                                                                })
                                                            })
                                                            .on_press(move || {
                                                                selected.set(i);
                                                                open_submenu(target.clone())
                                                            })
                                                            .child(lucide_icon(
                                                                Lucide::ChevronRight,
                                                                12.5,
                                                                move || {
                                                                    color(if selected.get() == i {
                                                                        theme()
                                                                            .sidebar_primary_foreground
                                                                    } else {
                                                                        theme().muted_foreground
                                                                    })
                                                                },
                                                            )),
                                                    )
                                                    .into_element(),
                                            );
                                        }
                                    }
                                }
                                row_targets.replace(targets);
                                result
                            })),
                    )
            },
        ))
        .child(
            view()
                .w_full()
                .pt_1()
                .border_t_1()
                .border_color(|| theme().border)
                .child(
                    crate::controls::button()
                        .h(px(27.))
                        .w_full()
                        .flex_row()
                        .items_center()
                        .justify_start()
                        .gap_2()
                        .px_2()
                        .rounded(px(4.))
                        .cursor_pointer()
                        .hover(|s| s.bg(|| theme().accent))
                        .on_press(move || {
                            shown.set(false);
                            crate::plugins::vcs::graph::open(None);
                        })
                        .child(lucide_icon(Lucide::GitGraph, 13.5, || color(theme().ring)))
                        .child(
                            text(tr("inline.open_git"))
                                .text_size(px(12.5))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(|| theme().ring),
                        ),
                ),
        )
        .child(dynamic(move || {
            let Some(open) = submenu.get() else {
                return Vec::new();
            };
            let menu = nsh_core::element::overlay()
                .anchor(&open.anchor)
                .placement(Placement::Right)
                .align(Align::Start)
                .offset(px(2.))
                .margin(px(6.))
                .on_cancel(move || {
                    submenu.set(None);
                    field.focus();
                })
                .on_press_outside(move |_: &Point<Points>| submenu.set(None))
                .child(
                    view()
                        .test_id("branch-submenu")
                        .min_w(px(240.))
                        .max_w(px(340.))
                        .flex_col()
                        .p_1()
                        .rounded(|| theme().radius)
                        .border_1()
                        .border_color(|| theme().border)
                        .shadow_md()
                        .bg(|| theme().popover)
                        .child(dynamic(move || {
                            let items = submenu_items.get();
                            let mut children = Vec::new();
                            for (j, item) in items.into_iter().enumerate() {
                                if item.separator_before {
                                    children.push(
                                        view()
                                            .h(px(1.))
                                            .my_1()
                                            .bg(|| theme().border)
                                            .into_element(),
                                    );
                                }
                                let kind = item.kind;
                                let label = item.label;
                                let reason = item.disabled_reason;
                                let disabled = reason.is_some();
                                let accessible_label = if let Some(ref why) = reason {
                                    SharedString::from(format!("{label} ({why})"))
                                } else {
                                    label.clone()
                                };
                                let destructive = matches!(
                                    kind,
                                    SubmenuActionKind::Delete
                                        | SubmenuActionKind::DeleteRemote
                                        | SubmenuActionKind::DeleteTag
                                );
                                let text_col = if let Some(why) = reason.clone() {
                                    view()
                                        .flex_1()
                                        .min_w(px(0.))
                                        .flex_col()
                                        .gap(px(1.))
                                        .child(
                                            text(label)
                                                .w_full()
                                                .truncate()
                                                .text_size(px(12.5))
                                                .text_color(|| theme().muted_foreground),
                                        )
                                        .child(
                                            text(why)
                                                .test_id(&format!("branch-submenu-reason-{j}"))
                                                .w_full()
                                                .truncate()
                                                .text_size(px(10.5))
                                                .text_color(|| theme().muted_foreground),
                                        )
                                } else {
                                    view().flex_1().min_w(px(0.)).child(
                                        text(label)
                                            .w_full()
                                            .truncate()
                                            .text_size(px(12.5))
                                            .text_color(move || {
                                                if submenu_index.get() == j {
                                                    theme().sidebar_primary_foreground
                                                } else if destructive {
                                                    theme().destructive
                                                } else {
                                                    theme().popover_foreground
                                                }
                                            }),
                                    )
                                };
                                let button_row = crate::controls::button()
                                    .test_id(&format!("branch-submenu-item-{j}"))
                                    .accessibility_label(accessible_label)
                                    .disabled(move || disabled)
                                    .min_h(px(27.))
                                    .w_full()
                                    .px_2()
                                    .py(px(if disabled { 4. } else { 0. }))
                                    .flex_row()
                                    .items_center()
                                    .justify_start()
                                    .gap_2()
                                    .rounded(px(4.))
                                    .cursor_pointer()
                                    .bg(move || {
                                        if disabled {
                                            if submenu_index.get() == j {
                                                theme().muted
                                            } else {
                                                AdaptiveColor::TRANSPARENT
                                            }
                                        } else {
                                            item_background(submenu_index.get() == j, false)
                                        }
                                    })
                                    .hover(move |s| {
                                        s.bg(move || {
                                            if disabled {
                                                theme().muted
                                            } else {
                                                item_background(submenu_index.get() == j, true)
                                            }
                                        })
                                    })
                                    .on_press(move || activate_submenu(j))
                                    .child(lucide_icon(item.icon, 13.5, move || {
                                        color(if disabled {
                                            theme().muted_foreground
                                        } else if submenu_index.get() == j {
                                            theme().sidebar_primary_foreground
                                        } else if destructive {
                                            theme().destructive
                                        } else {
                                            theme().popover_foreground
                                        })
                                    }))
                                    .child(text_col);
                                if let Some(why) = reason {
                                    children.push(
                                        view()
                                            .w_full()
                                            .tooltip(hint_tooltip(why))
                                            .child(button_row)
                                            .into_element(),
                                    );
                                } else {
                                    children.push(button_row.into_element());
                                }
                            }
                            children
                        })),
                );
            vec![menu.into_element()]
        }))
        .child(dynamic(move || {
            let Some(pending) = pending_delete.get() else {
                return Vec::new();
            };
            let (prompt, delete_op) = match (&pending.branch.kind, pending.remote_parts) {
                (_, Some((remote, target_branch))) => (
                    SharedString::from(nsh_core::t!(
                        "vcs.confirm_delete_remote_branch",
                        branch = pending.branch.name.clone()
                    )),
                    Operation::Workflow(vcs::Workflow::DeleteRemoteBranch {
                        remote,
                        branch: target_branch,
                    }),
                ),
                (RefKind::Tag, None) => (
                    SharedString::from(nsh_core::t!(
                        "vcs.confirm_delete_tag",
                        tag = pending.branch.name.clone()
                    )),
                    Operation::Workflow(vcs::Workflow::DeleteTag {
                        name: pending.branch.name,
                    }),
                ),
                (_, None) => (
                    SharedString::from(nsh_core::t!(
                        "vcs.confirm_delete_branch",
                        branch = pending.branch.name.clone()
                    )),
                    Operation::DeleteBranch {
                        name: pending.branch.name,
                    },
                ),
            };
            let cancel = move || {
                pending_delete.set(None);
                field.focus();
            };
            let confirm = move || {
                if writing() {
                    return;
                }
                pending_delete.set(None);
                shown.set(false);
                dispatch(delete_op.clone());
            };
            delete_cancel_focused.set(true);
            nsh_core::element::after_render(move || delete_cancel.focus());
            let body = view()
                .test_id("branch-delete-confirm")
                .w(px(308.))
                .flex_col()
                .p_3()
                .gap_2()
                .rounded_md()
                .shadow_md()
                .bg(|| theme().popover)
                .border_1()
                .border_color(|| theme().border)
                .child(
                    text(tr("modals.delete_title"))
                        .text_size(px(14.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(|| theme().popover_foreground),
                )
                .child(
                    text(prompt)
                        .w_full()
                        .text_size(px(13.))
                        .text_color(|| theme().muted_foreground),
                )
                .child(
                    view()
                        .w_full()
                        .flex_row()
                        .justify_end()
                        .gap_2()
                        .child(
                            secondary_button(tr("modals.cancel"), cancel)
                                .element_ref(&delete_cancel)
                                .test_id("branch-delete-cancel"),
                        )
                        .child(
                            destructive_button(tr("modals.delete"), confirm)
                                .element_ref(&delete_confirm)
                                .test_id("branch-delete-confirm-btn"),
                        ),
                );
            let confirm_overlay = nsh_core::element::overlay()
                .anchor(&pending.anchor)
                .placement(Placement::Right)
                .align(Align::Start)
                .offset(px(2.))
                .margin(px(6.))
                .on_cancel(cancel)
                .on_press_outside(move |_: &Point<Points>| cancel())
                .child(body);
            vec![confirm_overlay.into_element()]
        }))
        .child(width_handle)
        .child(height_handle)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[component]
    fn Picker() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        let op = signal(String::new());
        let shown = signal(true);
        view()
            .child(list(
                shown,
                || {
                    vec![
                        GitRef {
                            kind: RefKind::Local,
                            name: "review/ui".into(),
                        },
                        GitRef {
                            kind: RefKind::Remote,
                            name: "origin/review/ui".into(),
                        },
                    ]
                },
                move |operation| {
                    op.set(match operation {
                        Operation::SwitchBranch { name } => format!("Local {name}"),
                        Operation::Track { name } => format!("Track {name}"),
                        _ => "Unexpected action".to_owned(),
                    })
                },
            ))
            .child(text(move || op.get()))
    }

    #[test]
    fn keyboard_selects_the_matching_branch_and_operation() -> Result<(), String> {
        for (key, result) in [
            ("down", "Track origin/review/ui"),
            ("up", "Local review/ui"),
        ] {
            let mut app = nsh_testing::Headless::start(nsh_engine::EngineConfig::new(
                nsh_testing::windowed_root::<Picker>(),
            ))
            .unwrap();
            app.wait_for("id:branch-search")?;
            app.type_text("id:branch-search", "REVIEW")?;
            app.wait_for("origin/review/ui")?;
            for _ in 0..3 {
                app.press_key("down")?;
            }
            if key == "up" {
                for _ in 0..3 {
                    app.press_key("up")?;
                }
            }
            app.press_key("enter")?;
            app.wait_for(result)?;
        }
        Ok(())
    }

    #[test]
    fn search_separates_local_and_tracking_refs() {
        let make = |name: &str, kind| GitRef {
            name: name.into(),
            kind,
        };
        let local = make("topic/Upper", RefKind::Local);
        let remote = make("origin/topic/Upper", RefKind::Remote);
        let found = choices(
            "UPPER",
            "upper",
            vec![
                remote.clone(),
                make("upper", RefKind::Local),
                make("upper", RefKind::Tag),
                local.clone(),
            ],
            false,
            false,
            false,
        );
        assert_eq!(
            found,
            vec![
                Choice::Branch(make("upper", RefKind::Local)),
                Choice::Branch(local),
                Choice::Branch(remote),
            ]
        );
    }

    use nsh_core::geometry::point;
    use std::time::Duration;

    fn popup_test() -> nsh_testing::Headless {
        let mut config = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<Picker>());
        config.environment.os = nsh_core::platform::Os::MacOs;
        config.environment.idiom = nsh_core::platform::Idiom::Desktop;
        config.viewport = nsh_engine::Size::new(px(1000.), px(700.));
        nsh_testing::Headless::start(config).expect("branch popup")
    }

    fn popup_bounds(app: &nsh_testing::Headless) -> Result<Bounds<Points>, String> {
        app.screen()
            .layout("id:branch.popup")?
            .map(|view| view.bounds)
            .ok_or_else(|| "branch popup is not laid out".to_owned())
    }

    fn open_settings(app: &mut nsh_testing::Headless) -> Result<(), String> {
        app.press("Settings")?;
        app.wait_for("Restore Popup Size")?;
        Ok(())
    }

    #[test]
    fn resize_restores_default_size_without_losing_search_or_selection() -> Result<(), String> {
        let mut app = popup_test();
        app.wait_for("id:branch.popup")?;
        let initial = popup_bounds(&app)?;
        assert_eq!(initial.size.width, px(375.));

        app.type_text("id:branch-search", "REVIEW")?;
        app.wait_for("origin/review/ui")?;
        for _ in 0..3 {
            app.press_key("down")?;
        }
        let baseline = popup_bounds(&app)?;

        open_settings(&mut app)?;
        assert!(!app.screen().enabled("branch.restore_popup_size")?);
        app.press_key("escape")?;
        app.wait_for_gone("Restore Popup Size", Duration::from_secs(1))?;

        app.drag(
            "label:Resize Branch Popup Width",
            point(px(64.), px(0.)),
            Default::default(),
        )?;
        app.drag(
            "label:Resize Branch Popup Height",
            point(px(0.), px(48.)),
            Default::default(),
        )?;
        let resized = popup_bounds(&app)?;
        assert!(resized.size.width > baseline.size.width + px(50.));
        assert!(resized.size.height > baseline.size.height + px(30.));

        open_settings(&mut app)?;
        assert!(app.screen().enabled("branch.restore_popup_size")?);
        app.press("branch.restore_popup_size")?;
        app.wait_for_gone("Restore Popup Size", Duration::from_secs(1))?;
        let restored = popup_bounds(&app)?;
        assert_eq!(restored.size.width, baseline.size.width);
        assert_eq!(restored.size.height, baseline.size.height);
        assert_eq!(app.screen().input_text("id:branch-search")?, Some("REVIEW"));

        app.type_text("id:branch-search", "")?;
        app.press_key("enter")?;
        app.wait_for("Track origin/review/ui")?;
        Ok(())
    }

    #[test]
    fn settings_restore_is_keyboard_accessible_and_escape_keeps_the_popup() -> Result<(), String> {
        let mut app = popup_test();
        app.wait_for("id:branch.popup")?;
        let initial = popup_bounds(&app)?;
        app.type_text("id:branch-search", "REVIEW")?;
        app.press_key("shift+tab")?;
        app.press_key("enter")?;
        app.wait_for("Restore Popup Size")?;
        assert!(!app.screen().enabled("branch.restore_popup_size")?);
        app.press_key("escape")?;
        app.wait_for_gone("Restore Popup Size", Duration::from_secs(1))?;
        assert!(app.screen().layout("id:branch.popup")?.is_some());

        app.drag(
            "label:Resize Branch Popup Width",
            point(px(40.), px(0.)),
            Default::default(),
        )?;
        assert!(popup_bounds(&app)?.size.width > initial.size.width);
        app.press_key("enter")?;
        app.wait_for("Restore Popup Size")?;
        assert!(app.screen().enabled("branch.restore_popup_size")?);
        app.press_key("enter")?;
        app.wait_for_gone("Restore Popup Size", Duration::from_secs(1))?;
        assert_eq!(popup_bounds(&app)?.size.width, initial.size.width);
        assert_eq!(app.screen().input_text("id:branch-search")?, Some("REVIEW"));
        Ok(())
    }

    #[test]
    fn resized_popup_stays_reachable_when_the_window_shrinks() -> Result<(), String> {
        let mut app = popup_test();
        app.wait_for("id:branch.popup")?;
        app.drag(
            "label:Resize Branch Popup Width",
            point(px(500.), px(0.)),
            Default::default(),
        )?;
        app.drag(
            "label:Resize Branch Popup Height",
            point(px(0.), px(400.)),
            Default::default(),
        )?;
        let viewport = (480_f32, 360_f32);
        app.set_viewport(nsh_engine::Size::new(px(viewport.0), px(viewport.1)))?;
        let fitted = popup_bounds(&app)?;
        assert!(fitted.size.width <= px(viewport.0 - POPUP_SCREEN_MARGIN));
        assert!(fitted.size.height <= px(viewport.1 - POPUP_SCREEN_MARGIN));
        assert!(fitted.origin.x.0 + fitted.size.width.0 <= viewport.0);
        assert!(fitted.origin.y.0 + fitted.size.height.0 <= viewport.1);

        open_settings(&mut app)?;
        assert!(app.screen().enabled("branch.restore_popup_size")?);
        app.press("branch.restore_popup_size")?;
        app.wait_for_gone("Restore Popup Size", Duration::from_secs(1))?;
        let restored = popup_bounds(&app)?;
        assert_eq!(restored.size.width, px(375.));
        assert!(restored.origin.x.0 + restored.size.width.0 <= viewport.0);
        assert!(restored.origin.y.0 + restored.size.height.0 <= viewport.1);
        Ok(())
    }

    #[component]
    fn BranchActionFilterProbe() -> impl IntoElement {
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        let refs = vec![
            GitRef {
                kind: RefKind::Local,
                name: "feature/push-ui".into(),
            },
            GitRef {
                kind: RefKind::Remote,
                name: "origin/feature/push-ui".into(),
            },
        ];

        // Non-empty query with Show Actions enabled matches Push action + matching refs.
        let with_actions = choices("push", "main", refs.clone(), false, false, true);
        assert_eq!(
            with_actions,
            vec![
                Choice::Action("vcs.push"),
                Choice::Branch(refs[0].clone()),
                Choice::Branch(refs[1].clone()),
            ]
        );

        // Localized Commit action (mapped from vcs.commit_tab) also matches.
        let commit_match = choices("COMMIT", "main", refs.clone(), false, false, true);
        assert_eq!(commit_match, vec![Choice::Action("vcs.status")]);

        // Unmatched query drops everything cleanly.
        assert!(choices("zzz-missing", "main", refs.clone(), false, false, true).is_empty());

        // With Show Actions disabled, non-empty query omits actions and returns only refs.
        let refs_only = choices("push", "main", refs.clone(), false, false, false);
        assert_eq!(
            refs_only,
            vec![
                Choice::Branch(refs[0].clone()),
                Choice::Branch(refs[1].clone()),
            ]
        );

        // Empty query still lists actions when Show Actions in Search Results is disabled.
        let unfiltered = choices("", "main", refs, false, false, false);
        assert!(unfiltered.contains(&Choice::Action("vcs.push")));
        assert!(unfiltered.contains(&Choice::Action("vcs.update")));

        assert_eq!(
            search_placeholder_key(false, true),
            "inline.branches_and_actions"
        );
        assert_eq!(search_placeholder_key(false, false), "inline.branches");
        assert_eq!(empty_results_key(true), "inline.empty_with_actions");
        assert_eq!(empty_results_key(false), "inline.empty");
        text("branch-filter-ok")
    }

    #[test]
    fn search_filters_localized_actions_and_respects_show_actions_toggle() -> Result<(), String> {
        let config =
            nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<BranchActionFilterProbe>());
        let mut app = nsh_testing::Headless::start(config).expect("branch filter probe");
        app.wait_for("branch-filter-ok")
    }

    #[derive(Default)]
    struct MockPrefsProject {
        prefs: std::sync::Arc<std::sync::Mutex<open_deveco_core::IdePreferences>>,
        branches_by_root: BTreeMap<PathBuf, String>,
        refs: Vec<GitRef>,
        vcs_ops: std::sync::Arc<std::sync::Mutex<Vec<String>>>,
        favorites: std::sync::Arc<std::sync::Mutex<BTreeMap<PathBuf, Vec<String>>>>,
    }

    impl open_deveco_core::ProjectService for MockPrefsProject {
        fn name(&self) -> &'static str {
            "mock-branch-prefs"
        }
        fn detect_project(
            &self,
            root: &std::path::Path,
        ) -> open_deveco_core::CoreResult<open_deveco_core::ProjectInfo> {
            Ok(open_deveco_core::ProjectInfo {
                arkui_x: None,
                name: "demo".into(),
                root: root.to_path_buf(),
                bundle_name: Some("com.example.demo".into()),
                modules: Vec::new(),
                products: Vec::new(),
                build_modes: Vec::new(),
            })
        }
        fn list_recent_projects(
            &self,
        ) -> open_deveco_core::CoreResult<Vec<open_deveco_core::RecentProjectRecord>> {
            Ok(Vec::new())
        }
        fn save_recent_project(
            &self,
            _: &open_deveco_core::ProjectInfo,
        ) -> open_deveco_core::CoreResult<()> {
            Ok(())
        }
        fn load_watches(&self, _: &std::path::Path) -> open_deveco_core::CoreResult<Vec<String>> {
            Ok(Vec::new())
        }
        fn save_watches(
            &self,
            _: &std::path::Path,
            _: &[String],
        ) -> open_deveco_core::CoreResult<()> {
            Ok(())
        }
        fn list_project_files(
            &self,
            _: &std::path::Path,
        ) -> open_deveco_core::CoreResult<Vec<open_deveco_core::ProjectTreeItem>> {
            Ok(Vec::new())
        }
        fn read_project_file(&self, _: &std::path::Path) -> open_deveco_core::CoreResult<String> {
            Ok(String::new())
        }
        fn write_project_file(
            &self,
            _: &std::path::Path,
            _: &str,
        ) -> open_deveco_core::CoreResult<()> {
            Ok(())
        }
        fn rename_project_file(
            &self,
            _: &std::path::Path,
            _: &std::path::Path,
        ) -> open_deveco_core::CoreResult<()> {
            Ok(())
        }
        fn create_project_entry(
            &self,
            _: &std::path::Path,
            _: &std::path::Path,
            _: bool,
        ) -> open_deveco_core::CoreResult<()> {
            Ok(())
        }
        fn delete_project_entry(
            &self,
            _: &std::path::Path,
            _: &std::path::Path,
        ) -> open_deveco_core::CoreResult<()> {
            Ok(())
        }
        fn index_resources(
            &self,
            _: &std::path::Path,
        ) -> open_deveco_core::CoreResult<Vec<open_deveco_core::ResourceEntry>> {
            Ok(Vec::new())
        }
        fn extract_outline(
            &self,
            _: &std::path::Path,
            _: &str,
        ) -> open_deveco_core::CoreResult<Vec<open_deveco_core::OutlineSymbol>> {
            Ok(Vec::new())
        }
        fn load_toolchain_settings(
            &self,
        ) -> open_deveco_core::CoreResult<open_deveco_core::ToolchainSettings> {
            Ok(Default::default())
        }
        fn save_toolchain_settings(
            &self,
            _: &open_deveco_core::ToolchainSettings,
        ) -> open_deveco_core::CoreResult<()> {
            Ok(())
        }
        fn load_preferences(
            &self,
        ) -> open_deveco_core::CoreResult<open_deveco_core::IdePreferences> {
            Ok(self.prefs.lock().unwrap().clone())
        }
        fn save_preferences(
            &self,
            prefs: &open_deveco_core::IdePreferences,
        ) -> open_deveco_core::CoreResult<()> {
            *self.prefs.lock().unwrap() = prefs.clone();
            Ok(())
        }
        fn load_ui_locale(&self) -> open_deveco_core::CoreResult<Option<String>> {
            Ok(None)
        }
        fn save_ui_locale(&self, _: Option<&str>) -> open_deveco_core::CoreResult<()> {
            Ok(())
        }
        fn load_log_level(&self) -> open_deveco_core::CoreResult<Option<String>> {
            Ok(None)
        }
        fn save_log_level(
            &self,
            _: open_deveco_core::LogRecordLevel,
        ) -> open_deveco_core::CoreResult<()> {
            Ok(())
        }
        fn detect_toolchain_settings(
            &self,
        ) -> open_deveco_core::CoreResult<open_deveco_core::ToolchainSettings> {
            Ok(Default::default())
        }
        fn watch_workspace(&self, _: &std::path::Path) -> open_deveco_core::CoreResult<()> {
            Ok(())
        }
        fn watch_folders(&self, _: &[std::path::PathBuf]) -> open_deveco_core::CoreResult<()> {
            Ok(())
        }
        fn take_workspace_changed(&self) -> bool {
            false
        }
        fn resolve_resource(
            &self,
            _: &std::path::Path,
            _: &str,
        ) -> open_deveco_core::CoreResult<Option<String>> {
            Ok(None)
        }
        fn load_git_favorite_branches(
            &self,
            repo_root: &std::path::Path,
        ) -> open_deveco_core::CoreResult<Vec<String>> {
            let key = open_deveco_core::path::normalize_workspace_path(repo_root);
            Ok(self
                .favorites
                .lock()
                .unwrap()
                .get(&key)
                .cloned()
                .unwrap_or_default())
        }
        fn save_git_favorite_branches(
            &self,
            repo_root: &std::path::Path,
            refs: &[String],
        ) -> open_deveco_core::CoreResult<()> {
            let key = open_deveco_core::path::normalize_workspace_path(repo_root);
            let mut map = self.favorites.lock().unwrap();
            if refs.is_empty() {
                map.remove(&key);
            } else {
                map.insert(key, refs.to_vec());
            }
            Ok(())
        }
        fn git_branch(
            &self,
            workspace_root: &std::path::Path,
        ) -> open_deveco_core::CoreResult<Option<String>> {
            Ok(self.branches_by_root.get(workspace_root).cloned())
        }
        fn git_roots(
            &self,
            folders: &[std::path::PathBuf],
        ) -> open_deveco_core::CoreResult<Vec<std::path::PathBuf>> {
            if self.branches_by_root.is_empty() {
                return Ok(Vec::new());
            }
            if folders.is_empty() {
                return Ok(self.branches_by_root.keys().cloned().collect());
            }
            Ok(folders
                .iter()
                .filter(|folder| self.branches_by_root.contains_key(*folder))
                .cloned()
                .collect())
        }
        fn git_vcs(
            &self,
            workspace_root: &std::path::Path,
            request: &vcs::Request,
        ) -> open_deveco_core::CoreResult<vcs::Response> {
            match &request.operation {
                Operation::Status => Ok(vcs::Response::Status {
                    branch: self
                        .branches_by_root
                        .get(workspace_root)
                        .cloned()
                        .unwrap_or_default(),
                    changes: Vec::new(),
                }),
                Operation::References => Ok(vcs::Response::References {
                    items: self.refs.clone(),
                }),
                Operation::Query(vcs::Query::Progress) => {
                    Ok(vcs::Response::Snapshot(vcs::Snapshot::Progress(None)))
                }
                Operation::Query(vcs::Query::PushTarget { source }) => {
                    let target = source.clone().unwrap_or_default();
                    self.vcs_ops
                        .lock()
                        .unwrap()
                        .push(format!("PushTarget:{target}"));
                    Ok(vcs::Response::Snapshot(vcs::Snapshot::PushTarget {
                        target: vcs::PushTarget {
                            source: target.clone(),
                            remote: "origin".into(),
                            branch: target,
                            set_upstream: false,
                            force_with_lease: false,
                        },
                        remotes: Vec::new(),
                        branches: Vec::new(),
                    }))
                }
                Operation::CompareWorkingTree { reference } => {
                    self.vcs_ops
                        .lock()
                        .unwrap()
                        .push(format!("CompareWorkingTree:{reference}"));
                    Ok(vcs::Response::Diff {
                        patch: String::new(),
                    })
                }
                other => {
                    self.vcs_ops.lock().unwrap().push(format!("{other:?}"));
                    Ok(vcs::Response::Applied {
                        summary: String::new(),
                    })
                }
            }
        }
    }

    struct RestoreBranchServices(open_deveco_core::AppServices);
    impl Drop for RestoreBranchServices {
        fn drop(&mut self) {
            crate::services::set_app_services(self.0.clone());
        }
    }

    #[component]
    fn ActionSearchPicker() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        let op = signal(String::new());
        let shown = signal(false);
        view()
            .child(
                popup(Placement::Bottom)
                    .open(move || Some(shown.get()))
                    .on_open_change(move |event: &PopoverEvent| {
                        if let PopoverEvent::OpenChange(v, _) = event {
                            shown.set(*v);
                        }
                    })
                    .trigger(
                        crate::controls::secondary_button("Open Branches", move || shown.set(true))
                            .test_id("branch.open_harness"),
                    )
                    .child(when(
                        move || shown.get(),
                        move || {
                            list(
                                shown,
                                || {
                                    vec![
                                        GitRef {
                                            kind: RefKind::Local,
                                            name: "feature/push-ui".into(),
                                        },
                                        GitRef {
                                            kind: RefKind::Remote,
                                            name: "origin/feature/push-ui".into(),
                                        },
                                    ]
                                },
                                move |operation| {
                                    op.set(match operation {
                                        Operation::Push => "Push".to_owned(),
                                        Operation::SwitchBranch { name } => format!("Local {name}"),
                                        Operation::Track { name } => format!("Track {name}"),
                                        _ => "Other action".to_owned(),
                                    })
                                },
                            )
                        },
                    )),
            )
            .child(text(move || {
                format!("op={} show={}", op.get(), store::git::show_search_actions())
            }))
    }

    #[test]
    fn search_push_hits_action_respects_settings_toggle_and_executes_highlighted_target()
    -> Result<(), String> {
        use nsh_core::platform::{ColorScheme, Idiom, Os};

        for scheme in [ColorScheme::Light, ColorScheme::Dark] {
            let prefs = std::sync::Arc::new(std::sync::Mutex::new(
                open_deveco_core::IdePreferences::default(),
            ));
            let original = crate::services::app_services();
            let _restore = RestoreBranchServices(original.clone());
            crate::services::set_app_services(open_deveco_core::AppServices {
                project: std::sync::Arc::new(MockPrefsProject {
                    prefs: prefs.clone(),
                    ..Default::default()
                }),
                ..original
            });

            let mut config =
                nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<ActionSearchPicker>());
            config.environment.os = Os::MacOs;
            config.environment.idiom = Idiom::Desktop;
            config.environment.color_scheme = scheme;
            config.viewport = nsh_engine::Size::new(px(900.), px(700.));
            let mut app = nsh_testing::Headless::start(config).expect("action search picker");

            app.wait_for("id:branch.open_harness")?;
            app.press("id:branch.open_harness")?;
            app.wait_for("id:branch-search")?;

            // Search "Push": Push action (index 0) and matching branches (indices 1, 2) appear.
            app.type_text("id:branch-search", "Push")?;
            app.wait_for("Push")?;
            app.wait_for("feature/push-ui")?;
            app.wait_for("origin/feature/push-ui")?;
            let row0_selected = app
                .screen()
                .view_style("id:branch-item-0")?
                .unwrap()
                .background_color;
            let row1_idle = app
                .screen()
                .view_style("id:branch-item-1")?
                .unwrap()
                .background_color;
            assert_ne!(row0_selected, row1_idle);

            // Down moves highlight to branch-item-1; Up returns to branch-item-0 (Push); Enter executes Push.
            app.press_key("down")?;
            app.press_key("up")?;
            app.press_key("enter")?;
            app.wait_for_gone("id:branch.popup", Duration::from_secs(1))?;
            app.wait_for("op=Push show=true")?;

            // Reopen and verify Escape cancels without overwriting op.
            app.press("id:branch.open_harness")?;
            app.wait_for("id:branch-search")?;
            app.type_text("id:branch-search", "nomatch-xyz")?;
            app.wait_for("No matching branches or actions")?;
            app.press_key("escape")?;
            app.wait_for_gone("id:branch.popup", Duration::from_secs(1))?;
            app.wait_for("op=Push show=true")?;

            // Toggle "Show Actions in Search Results" OFF in Settings -> persists preference & hides actions during search.
            app.press("id:branch.open_harness")?;
            app.wait_for("id:branch.settings")?;
            app.press("id:branch.settings")?;
            app.wait_for("id:branch.show_actions_in_search")?;
            app.press("id:branch.show_actions_in_search")?;
            app.wait_for("op=Push show=false")?;
            assert!(!prefs.lock().unwrap().branch_search_actions);

            app.type_text("id:branch-search", "Push")?;
            app.wait_for("feature/push-ui")?;
            app.wait_for("origin/feature/push-ui")?;
            assert!(!app.screen().texts().contains(&"Push"));

            // Step down past remote prefix groups to origin/feature/push-ui and Enter tracks it cleanly.
            for _ in 0..3 {
                app.press_key("down")?;
            }
            app.press_key("enter")?;
            app.wait_for_gone("id:branch.popup", Duration::from_secs(1))?;
            app.wait_for("op=Track origin/feature/push-ui show=false")?;

            // Reopen with toggle OFF and verify empty search prompt reflects branches-only mode.
            app.press("id:branch.open_harness")?;
            app.wait_for("id:branch-search")?;
            app.type_text("id:branch-search", "nomatch-xyz")?;
            app.wait_for("No matching branches")?;
            app.press_key("escape")?;
            app.wait_for_gone("id:branch.popup", Duration::from_secs(1))?;
        }
        Ok(())
    }

    #[test]
    fn multi_repo_scope_distinguishes_targeted_aligned_and_diverged_branches() {
        let base = std::env::temp_dir().join("open-deveco-branch-scope-unit");
        let app_root = base.join("app");
        let lib_root = base.join("lib");
        let main_ref = GitRef {
            name: "main".into(),
            kind: RefKind::Local,
        };
        let dev_ref = GitRef {
            name: "dev".into(),
            kind: RefKind::Local,
        };
        let remote_ref = GitRef {
            name: "origin/main".into(),
            kind: RefKind::Remote,
        };

        // Single repository: current local branch is current and omits Checkout/Delete.
        let single_ctx = RepoScope {
            multi_roots: false,
            sync_all: false,
            selected_root: Some(app_root.clone()),
            selected_branch: Some("main".into()),
            roots: vec![app_root.clone()],
            status: BTreeMap::from([(app_root.clone(), ("main".into(), 0))]),
        };
        let single_main = branch_scope(&main_ref, &single_ctx);
        assert!(single_main.is_current_target);
        assert!(single_main.fully_checked_out);
        assert!(single_main.blocks_delete);
        assert!(single_main.repo_badges.is_empty());
        let main_kinds = submenu_kinds(&main_ref, &single_main);
        assert_eq!(
            main_kinds,
            vec![
                SubmenuActionKind::NewBranchFrom,
                SubmenuActionKind::ShowDiffWithWorkingTree,
                SubmenuActionKind::NewWorktreeFrom,
                SubmenuActionKind::Push,
                SubmenuActionKind::Rename,
            ]
        );

        let single_dev = branch_scope(&dev_ref, &single_ctx);
        assert!(!single_dev.is_current_target);
        assert!(!single_dev.fully_checked_out);
        assert!(!single_dev.blocks_delete);
        let dev_kinds = submenu_kinds(&dev_ref, &single_dev);
        assert_eq!(
            dev_kinds,
            vec![
                SubmenuActionKind::Checkout,
                SubmenuActionKind::NewBranchFrom,
                SubmenuActionKind::CheckoutAndRebase,
                SubmenuActionKind::CompareWithCurrent,
                SubmenuActionKind::ShowDiffWithWorkingTree,
                SubmenuActionKind::RebaseCurrentOnto,
                SubmenuActionKind::MergeIntoCurrent,
                SubmenuActionKind::Update,
                SubmenuActionKind::NewWorktreeFrom,
                SubmenuActionKind::Push,
                SubmenuActionKind::Rename,
                SubmenuActionKind::Delete,
            ]
        );

        let remote_scope = branch_scope(&remote_ref, &single_ctx);
        let remote_kinds = submenu_kinds(&remote_ref, &remote_scope);
        assert_eq!(
            remote_kinds,
            vec![
                SubmenuActionKind::Checkout,
                SubmenuActionKind::NewBranchFrom,
                SubmenuActionKind::CheckoutAndRebase,
                SubmenuActionKind::CompareWithCurrent,
                SubmenuActionKind::ShowDiffWithWorkingTree,
                SubmenuActionKind::RebaseCurrentOnto,
                SubmenuActionKind::MergeIntoCurrent,
                SubmenuActionKind::Update,
                SubmenuActionKind::NewWorktreeFrom,
                SubmenuActionKind::DeleteRemote,
            ]
        );

        assert_eq!(resolve_current_branch(&single_ctx), Ok("main".to_owned()));
        let detached_ctx = RepoScope {
            selected_branch: Some("HEAD (1234567)".into()),
            status: BTreeMap::from([(app_root.clone(), ("HEAD (1234567)".into(), 0))]),
            ..single_ctx.clone()
        };
        assert_eq!(
            resolve_current_branch(&detached_ctx),
            Err(CurrentBranchUnavailable::DetachedHead)
        );

        // Multi-repo sync OFF: current marker & Checkout omission apply only to selected repo.
        let nonsync_ctx = RepoScope {
            multi_roots: true,
            sync_all: false,
            selected_root: Some(app_root.clone()),
            selected_branch: Some("main".into()),
            roots: vec![app_root.clone(), lib_root.clone()],
            status: BTreeMap::from([
                (app_root.clone(), ("main".into(), 0)),
                (lib_root.clone(), ("dev".into(), 0)),
            ]),
        };
        let nonsync_main = branch_scope(&main_ref, &nonsync_ctx);
        assert!(nonsync_main.is_current_target);
        assert!(nonsync_main.fully_checked_out);
        assert_eq!(nonsync_main.repo_badges, vec!["app".to_owned()]);
        let nonsync_dev = branch_scope(&dev_ref, &nonsync_ctx);
        assert!(!nonsync_dev.is_current_target);
        assert!(!nonsync_dev.fully_checked_out);
        assert_eq!(nonsync_dev.repo_badges, vec!["lib".to_owned()]);
        assert!(submenu_kinds(&dev_ref, &nonsync_dev).contains(&SubmenuActionKind::Checkout));

        // Multi-repo sync ON & diverged: neither branch claims global Current or hides Checkout.
        let diverged_ctx = RepoScope {
            multi_roots: true,
            sync_all: true,
            selected_root: Some(app_root.clone()),
            selected_branch: Some("main".into()),
            roots: vec![app_root.clone(), lib_root.clone()],
            status: BTreeMap::from([
                (app_root.clone(), ("main".into(), 0)),
                (lib_root.clone(), ("dev".into(), 0)),
            ]),
        };
        let diverged_main = branch_scope(&main_ref, &diverged_ctx);
        assert!(!diverged_main.is_current_target);
        assert!(!diverged_main.fully_checked_out);
        assert!(diverged_main.blocks_delete);
        assert_eq!(diverged_main.repo_badges, vec!["app".to_owned()]);
        assert!(submenu_kinds(&main_ref, &diverged_main).contains(&SubmenuActionKind::Checkout));

        // Multi-repo sync ON & aligned: globally current, omits Checkout.
        let aligned_ctx = RepoScope {
            multi_roots: true,
            sync_all: true,
            selected_root: Some(app_root.clone()),
            selected_branch: Some("main".into()),
            roots: vec![app_root.clone(), lib_root.clone()],
            status: BTreeMap::from([
                (app_root.clone(), ("main".into(), 0)),
                (lib_root.clone(), ("main".into(), 0)),
            ]),
        };
        let aligned_main = branch_scope(&main_ref, &aligned_ctx);
        assert!(aligned_main.is_current_target);
        assert!(aligned_main.fully_checked_out);
        assert!(aligned_main.repo_badges.is_empty());

        // Duplicate leaf folder names disambiguate cleanly.
        let dup_a = base.join("team-a").join("pkg");
        let dup_b = base.join("team-b").join("pkg");
        let dup_ctx = RepoScope {
            multi_roots: true,
            sync_all: true,
            selected_root: Some(dup_a.clone()),
            selected_branch: Some("main".into()),
            roots: vec![dup_a.clone(), dup_b.clone()],
            status: BTreeMap::from([
                (dup_a.clone(), ("main".into(), 0)),
                (dup_b.clone(), ("dev".into(), 0)),
            ]),
        };
        let dup_scope = branch_scope(&main_ref, &dup_ctx);
        assert_eq!(
            dup_scope.repo_badges,
            vec![open_deveco_core::path::display_path(&dup_a)]
        );
    }

    #[component]
    fn BranchMenuWorkspaceHarness() -> impl IntoElement {
        branch_menu_workspace_body()
    }

    fn branch_menu_workspace_body() -> impl IntoElement {
        untracked(|| {
            crate::projects::test_scope();
            crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
            crate::theme::apply_ide_theme();
            crate::plugins::initialize();
            let folders = crate::services::app_services()
                .project
                .git_roots(&[])
                .unwrap_or_default();
            crate::store::open_here(folders);
            store::git::watch();
            store::git::refresh();
        });
        let room = computed(|| 1000.0_f32);
        view()
            .size_full()
            .flex_col()
            .child(
                view()
                    .w_full()
                    .flex_row()
                    .items_center()
                    .child(branch_menu(room)),
            )
            .child(super::diff_tabs::strip(false))
            .child(when(workflows::visible, || {
                crate::modals::dismiss_on_escape(workflows::close);
                dynamic(workflows::dialog)
            }))
    }

    #[test]
    fn current_branch_appears_in_local_submenu_and_handles_keyboard_and_escape_across_themes()
    -> Result<(), String> {
        use nsh_core::platform::{ColorScheme, Idiom, Os};

        for scheme in [ColorScheme::Light, ColorScheme::Dark] {
            let root = std::env::temp_dir().join(format!(
                "open-deveco-branch-303-single-{}-{scheme:?}",
                std::process::id()
            ));
            let ops = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
            let prefs = std::sync::Arc::new(std::sync::Mutex::new(
                open_deveco_core::IdePreferences::default(),
            ));
            let mut branches_by_root = BTreeMap::new();
            branches_by_root.insert(root.clone(), "main".to_owned());
            let original = crate::services::app_services();
            let _restore = RestoreBranchServices(original.clone());
            crate::services::set_app_services(open_deveco_core::AppServices {
                project: std::sync::Arc::new(MockPrefsProject {
                    prefs,
                    branches_by_root,
                    refs: vec![
                        GitRef {
                            name: "dev".into(),
                            kind: RefKind::Local,
                        },
                        GitRef {
                            name: "main".into(),
                            kind: RefKind::Local,
                        },
                        GitRef {
                            name: "origin/main".into(),
                            kind: RefKind::Remote,
                        },
                    ],
                    vcs_ops: ops.clone(),
                    ..Default::default()
                }),
                ..original
            });

            let mut config = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<
                BranchMenuWorkspaceHarness,
            >());
            config.environment.os = Os::MacOs;
            config.environment.idiom = Idiom::Desktop;
            config.environment.color_scheme = scheme;
            config.viewport = nsh_engine::Size::new(px(900.), px(700.));
            let mut app = nsh_testing::Headless::start(config).expect("branch menu single repo");

            app.wait_for("id:toolbar.branch")?;
            app.press("id:toolbar.branch")?;
            app.wait_for("id:branch-search")?;
            app.wait_for("Current")?;

            // Search current branch name "main": current Local branch stays visible above origin/main.
            app.type_text("id:branch-search", "main")?;
            app.wait_for("origin/main")?;
            let current_bg = app
                .screen()
                .view_style("id:branch-item-0")?
                .unwrap()
                .background_color;
            let remote_bg = app
                .screen()
                .view_style("id:branch-item-2")?
                .unwrap()
                .background_color;
            assert_ne!(current_bg, remote_bg);

            // Right arrow opens the current branch submenu without Checkout or Delete.
            app.press_key("right")?;
            app.wait_for("id:branch-submenu")?;
            app.wait_for("New Branch from 'main'…")?;
            app.wait_for("Show Diff with Working Tree")?;
            app.wait_for("New Worktree from 'main'…")?;
            app.wait_for("Push…")?;
            app.wait_for("Rename…")?;
            let submenu_texts = app.screen().texts();
            assert!(!submenu_texts.contains(&"Checkout"));
            assert!(!submenu_texts.contains(&"Delete"));

            // Down moves submenu selection highlight to item 1; Up returns to item 0.
            let item0_active = app
                .screen()
                .view_style("id:branch-submenu-item-0")?
                .unwrap()
                .background_color;
            let item1_idle = app
                .screen()
                .view_style("id:branch-submenu-item-1")?
                .unwrap()
                .background_color;
            assert_ne!(item0_active, item1_idle);
            app.press_key("down")?;
            let item1_active = app
                .screen()
                .view_style("id:branch-submenu-item-1")?
                .unwrap()
                .background_color;
            assert_eq!(item1_active, item0_active);
            app.press_key("up")?;

            // Escape closes ONLY the submenu while keeping the outer branch popup and query intact.
            app.press_key("escape")?;
            app.wait_for_gone("id:branch-submenu", Duration::from_secs(1))?;
            assert!(app.screen().layout("id:branch.popup")?.is_some());
            assert_eq!(app.screen().input_text("id:branch-search")?, Some("main"));

            // Right reopens submenu and Left cancels back to the branch popup.
            app.press_key("right")?;
            app.wait_for("id:branch-submenu")?;
            app.press_key("left")?;
            app.wait_for_gone("id:branch-submenu", Duration::from_secs(1))?;
            assert!(app.screen().layout("id:branch.popup")?.is_some());

            // Click the submenu trigger, move to Show Diff with Working Tree, and invoke via Enter.
            app.press("id:branch-submenu-0")?;
            app.wait_for("id:branch-submenu")?;
            app.press_key("down")?;
            app.press_key("enter")?;
            app.wait_for_gone("id:branch.popup", Duration::from_secs(1))?;
            app.wait_for("Compare with Local")?;
            assert!(
                ops.lock()
                    .unwrap()
                    .contains(&"CompareWorkingTree:main".to_owned())
            );

            // Reopen popup, filter "main", click current row directly to open submenu, and invoke Rename…
            app.press("id:toolbar.branch")?;
            app.wait_for("id:branch-search")?;
            app.type_text("id:branch-search", "main")?;
            app.wait_for("Current")?;
            app.press("id:branch-item-0")?;
            app.wait_for("id:branch-submenu")?;
            app.press("id:branch-submenu-item-4")?;
            app.wait_for_gone("id:branch.popup", Duration::from_secs(1))?;
            app.wait_for("Rename Branch…")?;
        }
        Ok(())
    }

    #[test]
    fn multi_repo_diverged_branches_scope_current_badges_and_checkout() -> Result<(), String> {
        let base = std::env::temp_dir().join(format!(
            "open-deveco-branch-303-multi-{}",
            std::process::id()
        ));
        let app_root = base.join("app");
        let lib_root = base.join("lib");
        let ops = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let prefs = std::sync::Arc::new(std::sync::Mutex::new(
            open_deveco_core::IdePreferences::default(),
        ));
        let mut branches_by_root = BTreeMap::new();
        branches_by_root.insert(app_root.clone(), "main".to_owned());
        branches_by_root.insert(lib_root.clone(), "dev".to_owned());
        let original = crate::services::app_services();
        let _restore = RestoreBranchServices(original.clone());
        crate::services::set_app_services(open_deveco_core::AppServices {
            project: std::sync::Arc::new(MockPrefsProject {
                prefs,
                branches_by_root,
                refs: vec![
                    GitRef {
                        name: "main".into(),
                        kind: RefKind::Local,
                    },
                    GitRef {
                        name: "dev".into(),
                        kind: RefKind::Local,
                    },
                ],
                vcs_ops: ops,
                ..Default::default()
            }),
            ..original
        });

        let mut config = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<
            BranchMenuWorkspaceHarness,
        >());
        config.viewport = nsh_engine::Size::new(px(900.), px(700.));
        let mut app = nsh_testing::Headless::start(config).expect("branch menu multi repo");

        app.wait_for("id:toolbar.branch")?;
        app.press("id:toolbar.branch")?;
        app.wait_for("id:branch-search")?;
        app.wait_for("id:sync-repositories")?;

        // Sync OFF (selected = app on main): main scopes to "app" (omits Checkout); dev badges "lib" (keeps Checkout).
        app.type_text("id:branch-search", "dev")?;
        app.wait_for("lib")?;
        assert!(app.screen().layout("id:branch-badge-0")?.is_some());
        assert!(!app.screen().texts().contains(&"Current"));
        app.press_key("right")?;
        app.wait_for("id:branch-submenu")?;
        app.wait_for("Checkout")?;
        app.press_key("escape")?;
        app.wait_for_gone("id:branch-submenu", Duration::from_secs(1))?;

        // Replace query with "main": scoped to "app" as target current, omits Checkout.
        app.type_text("id:branch-search", "")?;
        for _ in 0..3 {
            app.press_key("backspace")?;
        }
        app.type_text("id:branch-search", "main")?;
        app.wait_for("id:branch-badge-0")?;
        assert!(app.screen().texts().iter().filter(|t| **t == "app").count() >= 2);
        assert!(!app.screen().texts().contains(&"lib"));
        app.press_key("right")?;
        app.wait_for("id:branch-submenu")?;
        assert!(!app.screen().texts().contains(&"Checkout"));
        app.press_key("left")?;
        app.wait_for_gone("id:branch-submenu", Duration::from_secs(1))?;

        // Toggle Sync ON while diverged: main badges ONLY "app", must NOT show "Current", and keeps Checkout.
        app.press("id:sync-repositories")?;
        app.wait_for("id:branch-badge-0")?;
        assert!(!app.screen().texts().contains(&"Current"));
        assert!(!app.screen().texts().contains(&"lib"));
        app.press("id:branch-submenu-0")?;
        app.wait_for("id:branch-submenu")?;
        app.wait_for("Checkout")?;
        app.press_key("escape")?;
        app.wait_for_gone("id:branch-submenu", Duration::from_secs(1))?;
        assert!(app.screen().layout("id:branch.popup")?.is_some());
        Ok(())
    }

    #[component]
    fn DirtyBranchWorkspaceHarness() -> impl IntoElement {
        untracked(|| {
            crate::projects::test_scope();
            crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
            crate::theme::apply_ide_theme();
            crate::plugins::initialize();
            let folders = crate::services::app_services()
                .project
                .git_roots(&[])
                .unwrap_or_default();
            crate::store::open_here(folders);
            store::git::watch();
            store::git::refresh();
            crate::store::seed_dirty_project_file("entry/src/main/ets/Index.ets");
        });
        let room = computed(|| 1000.0_f32);
        view().size_full().flex_col().child(
            view()
                .w_full()
                .flex_row()
                .items_center()
                .child(branch_menu(room)),
        )
    }

    #[test]
    fn non_current_branch_submenu_browse_directional_actions_delete_cancel_and_escape_preserve_head()
    -> Result<(), String> {
        use nsh_core::platform::{ColorScheme, Idiom, Os};

        for scheme in [ColorScheme::Light, ColorScheme::Dark] {
            let root = std::env::temp_dir().join(format!(
                "open-deveco-branch-304-noncurrent-{}-{scheme:?}",
                std::process::id()
            ));
            let ops = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
            let prefs = std::sync::Arc::new(std::sync::Mutex::new(
                open_deveco_core::IdePreferences::default(),
            ));
            let mut branches_by_root = BTreeMap::new();
            branches_by_root.insert(root.clone(), "main".to_owned());
            let original = crate::services::app_services();
            let _restore = RestoreBranchServices(original.clone());
            crate::services::set_app_services(open_deveco_core::AppServices {
                project: std::sync::Arc::new(MockPrefsProject {
                    prefs,
                    branches_by_root,
                    refs: vec![
                        GitRef {
                            name: "main".into(),
                            kind: RefKind::Local,
                        },
                        GitRef {
                            name: "feature/ui".into(),
                            kind: RefKind::Local,
                        },
                        GitRef {
                            name: "origin/feature/ui".into(),
                            kind: RefKind::Remote,
                        },
                    ],
                    vcs_ops: ops.clone(),
                    ..Default::default()
                }),
                ..original
            });

            let mut config = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<
                BranchMenuWorkspaceHarness,
            >());
            config.environment.os = Os::MacOs;
            config.environment.idiom = Idiom::Desktop;
            config.environment.color_scheme = scheme;
            config.viewport = nsh_engine::Size::new(px(900.), px(700.));
            let mut app = nsh_testing::Headless::start(config).expect("non-current branch submenu");

            app.wait_for("id:toolbar.branch")?;
            app.press("id:toolbar.branch")?;
            app.wait_for("id:branch-search")?;

            // Filter non-current local branch and expand its submenu via Right without touching HEAD.
            app.type_text("id:branch-search", "feature/ui")?;
            app.wait_for("origin/feature/ui")?;
            assert!(ops.lock().unwrap().is_empty());

            app.press_key("right")?;
            app.wait_for("id:branch-submenu")?;
            app.wait_for("Checkout")?;
            app.wait_for("New Branch from 'feature/ui'…")?;
            app.wait_for("Checkout and Rebase onto 'main'")?;
            app.wait_for("Compare 'feature/ui' with 'main'")?;
            app.wait_for("Show Diff with Working Tree")?;
            app.wait_for("Rebase 'main' onto 'feature/ui'")?;
            app.wait_for("Merge 'feature/ui' into 'main'")?;
            app.wait_for("Update")?;
            app.wait_for("New Worktree from 'feature/ui'…")?;
            app.wait_for("Push…")?;
            app.wait_for("Rename…")?;
            app.wait_for("Delete")?;
            assert!(app.screen().enabled("id:branch-submenu-item-0")?);
            assert!(app.screen().enabled("id:branch-submenu-item-3")?);
            assert!(ops.lock().unwrap().is_empty());

            // Browse submenu and press Escape: closes only submenu, leaving popup & HEAD intact.
            app.press_key("down")?;
            app.press_key("escape")?;
            app.wait_for_gone("id:branch-submenu", Duration::from_secs(1))?;
            assert!(app.screen().layout("id:branch.popup")?.is_some());
            assert!(ops.lock().unwrap().is_empty());

            // Mouse-clicking the non-current local row opens submenu instead of immediate Checkout.
            app.press("id:branch-item-1")?;
            app.wait_for("id:branch-submenu")?;
            assert!(ops.lock().unwrap().is_empty());

            // Delete opens explicit confirmation; Escape cancels without deleting.
            app.press_key("up")?;
            app.press_key("enter")?;
            app.wait_for("id:branch-delete-confirm")?;
            app.wait_for("Delete local branch 'feature/ui'? Unmerged commits will no longer be reachable by name.")?;
            app.press_key("escape")?;
            app.wait_for_gone("id:branch-delete-confirm", Duration::from_secs(1))?;
            assert!(app.screen().layout("id:branch.popup")?.is_some());
            assert!(ops.lock().unwrap().is_empty());

            // Reopen submenu, open Delete again, cancel via Cancel button without deleting.
            app.press("id:branch-item-1")?;
            app.wait_for("id:branch-submenu")?;
            app.press("id:branch-submenu-item-11")?;
            app.wait_for("id:branch-delete-confirm")?;
            app.press("id:branch-delete-cancel")?;
            app.wait_for_gone("id:branch-delete-confirm", Duration::from_secs(1))?;
            assert!(app.screen().layout("id:branch.popup")?.is_some());
            assert!(ops.lock().unwrap().is_empty());

            // Directional Compare dispatches CompareBranches without modifying HEAD.
            app.press("id:branch-item-1")?;
            app.wait_for("id:branch-submenu")?;
            app.press("id:branch-submenu-item-3")?;
            app.wait_for_gone("id:branch.popup", Duration::from_secs(1))?;
            app.wait_for("Compare Branches")?;
            assert!(
                ops.lock()
                    .unwrap()
                    .iter()
                    .any(|op| op.contains("CompareBranches"))
            );
            assert!(
                !ops.lock()
                    .unwrap()
                    .iter()
                    .any(|op| op.contains("SwitchBranch"))
            );
            app.press_key("escape")?;
            app.wait_for_gone("Compare Branches", Duration::from_secs(1))?;
            ops.lock().unwrap().clear();

            // Reopen, open Delete confirmation, Tab to destructive Delete button, and confirm.
            app.press("id:toolbar.branch")?;
            app.wait_for("id:branch-search")?;
            app.type_text("id:branch-search", "feature/ui")?;
            app.wait_for("origin/feature/ui")?;
            app.press("id:branch-item-1")?;
            app.wait_for("id:branch-submenu")?;
            app.press("id:branch-submenu-item-11")?;
            app.wait_for("id:branch-delete-confirm")?;
            app.press_key("tab")?;
            app.press_key("enter")?;
            app.wait_for_gone("id:branch.popup", Duration::from_secs(1))?;
            assert!(
                ops.lock()
                    .unwrap()
                    .iter()
                    .any(|op| op.contains("DeleteBranch"))
            );
        }
        Ok(())
    }

    #[test]
    fn non_current_branch_submenu_shows_disabled_reasons_for_detached_dirty_and_diverged_states()
    -> Result<(), String> {
        use nsh_core::platform::{ColorScheme, Idiom, Os};

        // 1. Detached HEAD disables current-branch-dependent actions with localized explanation.
        {
            let root = std::env::temp_dir().join(format!(
                "open-deveco-branch-304-detached-{}",
                std::process::id()
            ));
            let ops = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
            let prefs = std::sync::Arc::new(std::sync::Mutex::new(
                open_deveco_core::IdePreferences::default(),
            ));
            let mut branches_by_root = BTreeMap::new();
            branches_by_root.insert(root.clone(), "HEAD (abc1234)".to_owned());
            let original = crate::services::app_services();
            let _restore = RestoreBranchServices(original.clone());
            crate::services::set_app_services(open_deveco_core::AppServices {
                project: std::sync::Arc::new(MockPrefsProject {
                    prefs,
                    branches_by_root,
                    refs: vec![GitRef {
                        name: "main".into(),
                        kind: RefKind::Local,
                    }],
                    vcs_ops: ops.clone(),
                    ..Default::default()
                }),
                ..original
            });

            let mut config = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<
                BranchMenuWorkspaceHarness,
            >());
            config.environment.os = Os::MacOs;
            config.environment.idiom = Idiom::Desktop;
            config.environment.color_scheme = ColorScheme::Dark;
            config.viewport = nsh_engine::Size::new(px(900.), px(700.));
            let mut app = nsh_testing::Headless::start(config).expect("detached branch submenu");

            app.wait_for("id:toolbar.branch")?;
            app.press("id:toolbar.branch")?;
            app.wait_for("id:branch-search")?;
            app.type_text("id:branch-search", "main")?;
            app.wait_for("id:branch-item-0")?;
            app.press_key("right")?;
            app.wait_for("id:branch-submenu")?;
            app.wait_for("Compare Branches")?;
            app.wait_for("Unavailable while HEAD is detached. Check out a branch first.")?;
            assert!(app.screen().enabled("id:branch-submenu-item-0")?);
            assert!(!app.screen().enabled("id:branch-submenu-item-2")?);
            assert!(!app.screen().enabled("id:branch-submenu-item-3")?);
            assert!(!app.screen().enabled("id:branch-submenu-item-5")?);
            assert!(!app.screen().enabled("id:branch-submenu-item-6")?);

            // Pressing Enter on disabled CompareBranches does not close or dispatch.
            for _ in 0..3 {
                app.press_key("down")?;
            }
            app.press_key("enter")?;
            assert!(app.screen().layout("id:branch-submenu")?.is_some());
            assert!(ops.lock().unwrap().is_empty());
        }

        // 2. Unsaved dirty open editor buffer disables worktree-modifying actions cleanly.
        {
            let root = std::env::temp_dir().join(format!(
                "open-deveco-branch-304-dirty-{}",
                std::process::id()
            ));
            let ops = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
            let prefs = std::sync::Arc::new(std::sync::Mutex::new(
                open_deveco_core::IdePreferences::default(),
            ));
            let mut branches_by_root = BTreeMap::new();
            branches_by_root.insert(root.clone(), "main".to_owned());
            let original = crate::services::app_services();
            let _restore = RestoreBranchServices(original.clone());
            crate::services::set_app_services(open_deveco_core::AppServices {
                project: std::sync::Arc::new(MockPrefsProject {
                    prefs,
                    branches_by_root,
                    refs: vec![
                        GitRef {
                            name: "main".into(),
                            kind: RefKind::Local,
                        },
                        GitRef {
                            name: "dev".into(),
                            kind: RefKind::Local,
                        },
                    ],
                    vcs_ops: ops,
                    ..Default::default()
                }),
                ..original
            });

            let mut config = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<
                DirtyBranchWorkspaceHarness,
            >());
            config.environment.os = Os::MacOs;
            config.environment.idiom = Idiom::Desktop;
            config.environment.color_scheme = ColorScheme::Light;
            config.viewport = nsh_engine::Size::new(px(900.), px(700.));
            let mut app = nsh_testing::Headless::start(config).expect("dirty branch submenu");

            app.wait_for("id:toolbar.branch")?;
            app.press("id:toolbar.branch")?;
            app.wait_for("id:branch-search")?;
            app.type_text("id:branch-search", "dev")?;
            app.wait_for("id:branch-item-0")?;
            app.press_key("right")?;
            app.wait_for("id:branch-submenu")?;
            app.wait_for("Save the affected files before continuing.")?;
            assert!(!app.screen().enabled("id:branch-submenu-item-0")?);
            assert!(!app.screen().enabled("id:branch-submenu-item-6")?);
            assert!(app.screen().enabled("id:branch-submenu-item-3")?);
        }

        // 3. Multi-repo diverged sync disables global Compare/Merge/Rebase and Delete on lib's checked-out branch.
        {
            let base = std::env::temp_dir().join(format!(
                "open-deveco-branch-304-diverged-{}",
                std::process::id()
            ));
            let app_root = base.join("app");
            let lib_root = base.join("lib");
            let ops = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
            let prefs = std::sync::Arc::new(std::sync::Mutex::new(
                open_deveco_core::IdePreferences::default(),
            ));
            let mut branches_by_root = BTreeMap::new();
            branches_by_root.insert(app_root.clone(), "main".to_owned());
            branches_by_root.insert(lib_root.clone(), "dev".to_owned());
            let original = crate::services::app_services();
            let _restore = RestoreBranchServices(original.clone());
            crate::services::set_app_services(open_deveco_core::AppServices {
                project: std::sync::Arc::new(MockPrefsProject {
                    prefs,
                    branches_by_root,
                    refs: vec![
                        GitRef {
                            name: "main".into(),
                            kind: RefKind::Local,
                        },
                        GitRef {
                            name: "dev".into(),
                            kind: RefKind::Local,
                        },
                    ],
                    vcs_ops: ops,
                    ..Default::default()
                }),
                ..original
            });

            let mut config = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<
                BranchMenuWorkspaceHarness,
            >());
            config.viewport = nsh_engine::Size::new(px(900.), px(700.));
            let mut app = nsh_testing::Headless::start(config).expect("diverged submenu");

            app.wait_for("id:toolbar.branch")?;
            app.press("id:toolbar.branch")?;
            app.wait_for("id:sync-repositories")?;
            app.press("id:sync-repositories")?;
            app.type_text("id:branch-search", "dev")?;
            app.wait_for("id:branch-item-0")?;
            app.press("id:branch-item-0")?;
            app.wait_for("id:branch-submenu")?;
            app.wait_for("Unavailable while synced repositories are on different branches.")?;
            app.wait_for("Cannot delete while checked out in lib.")?;
            assert!(app.screen().enabled("id:branch-submenu-item-0")?);
            assert!(!app.screen().enabled("id:branch-submenu-item-3")?);
            assert!(!app.screen().enabled("id:branch-submenu-item-11")?);
        }

        Ok(())
    }

    #[test]
    fn prefix_grouping_nests_slashed_branches_preserves_canonical_leaves_and_resolves_selection() {
        let make = |name: &str, kind| GitRef {
            name: name.into(),
            kind,
        };
        let refs = vec![
            make("main", RefKind::Local),
            make("feature/b", RefKind::Local),
            make("feature/a", RefKind::Local),
            make("feature/ui/login", RefKind::Local),
            make("bugfix/a", RefKind::Local),
            make("origin/main", RefKind::Remote),
            make("origin/feature/a", RefKind::Remote),
            make("origin/bugfix/a", RefKind::Remote),
        ];
        let ctx = RepoScope {
            multi_roots: false,
            sync_all: false,
            selected_root: None,
            selected_branch: Some("main".to_owned()),
            roots: Vec::new(),
            status: BTreeMap::new(),
        };
        let empty = BTreeSet::new();
        let empty_favs = BTreeSet::new();
        let grouped = build_rows(
            "/a",
            &ctx,
            refs.clone(),
            &BranchListOptions {
                merging: false,
                annotated: false,
                show_actions: false,
                show_recent: false,
                show_tags: false,
                group_by_prefix: true,
                recent: &[],
                collapsed: &empty,
                favorites: &empty_favs,
            },
        );
        let group_item = |kind, path: &str, segment: &str, depth, collapsed| {
            Choice::Group(PrefixGroup {
                kind,
                path: path.to_owned(),
                segment: segment.to_owned(),
                depth,
                collapsed,
            })
        };
        assert_eq!(
            grouped
                .iter()
                .map(|entry| (entry.choice.clone(), entry.depth))
                .collect::<Vec<_>>(),
            vec![
                (group_item(RefKind::Local, "bugfix", "bugfix", 0, false), 0),
                (Choice::Branch(make("bugfix/a", RefKind::Local)), 1),
                (
                    group_item(RefKind::Local, "feature", "feature", 0, false),
                    0
                ),
                (Choice::Branch(make("feature/a", RefKind::Local)), 1),
                (group_item(RefKind::Remote, "origin", "origin", 0, false), 0),
                (
                    group_item(RefKind::Remote, "origin/bugfix", "bugfix", 1, false),
                    1
                ),
                (Choice::Branch(make("origin/bugfix/a", RefKind::Remote)), 2),
                (
                    group_item(RefKind::Remote, "origin/feature", "feature", 1, false),
                    1
                ),
                (Choice::Branch(make("origin/feature/a", RefKind::Remote)), 2),
            ]
        );

        let full_grouped = build_rows(
            "",
            &ctx,
            refs.clone(),
            &BranchListOptions {
                merging: false,
                annotated: false,
                show_actions: false,
                show_recent: false,
                show_tags: false,
                group_by_prefix: true,
                recent: &[],
                collapsed: &empty,
                favorites: &empty_favs,
            },
        );
        assert!(full_grouped.iter().any(|e| {
            e.choice == Choice::Branch(make("feature/ui/login", RefKind::Local)) && e.depth == 2
        }));
        assert!(
            full_grouped.iter().any(|e| {
                e.choice == Choice::Branch(make("main", RefKind::Local)) && e.depth == 0
            })
        );

        let mut folded = BTreeSet::new();
        folded.insert((RefKind::Local, "feature".to_owned()));
        let with_folded = build_rows(
            "",
            &ctx,
            refs.clone(),
            &BranchListOptions {
                merging: false,
                annotated: false,
                show_actions: false,
                show_recent: false,
                show_tags: false,
                group_by_prefix: true,
                recent: &[],
                collapsed: &folded,
                favorites: &empty_favs,
            },
        );
        assert!(
            with_folded
                .iter()
                .any(|e| { e.choice == group_item(RefKind::Local, "feature", "feature", 0, true) })
        );
        assert!(!with_folded.iter().any(|e| {
            matches!(&e.choice, Choice::Branch(b) if b.kind == RefKind::Local && b.name.starts_with("feature/"))
        }));
        assert!(
            with_folded
                .iter()
                .any(|e| { e.choice == Choice::Branch(make("bugfix/a", RefKind::Local)) })
        );
        assert!(
            with_folded
                .iter()
                .any(|e| { e.choice == Choice::Branch(make("main", RefKind::Local)) })
        );

        let flat = build_rows(
            "",
            &ctx,
            refs,
            &BranchListOptions {
                merging: false,
                annotated: false,
                show_actions: false,
                show_recent: false,
                show_tags: false,
                group_by_prefix: false,
                recent: &[],
                collapsed: &empty,
                favorites: &empty_favs,
            },
        );
        let preserved_branch =
            resolve_preserved_index(&flat, &Choice::Branch(make("feature/b", RefKind::Local)));
        assert_eq!(
            preserved_branch.map(|i| &flat[i].choice),
            Some(&Choice::Branch(make("feature/b", RefKind::Local)))
        );
        let preserved_from_folder = resolve_preserved_index(
            &flat,
            &group_item(RefKind::Local, "feature", "feature", 0, false),
        );
        assert_eq!(
            preserved_from_folder.map(|i| &flat[i].choice),
            Some(&Choice::Branch(make("feature/b", RefKind::Local)))
        );
        let preserved_into_folded = resolve_preserved_index(
            &with_folded,
            &Choice::Branch(make("feature/ui/login", RefKind::Local)),
        );
        assert_eq!(
            preserved_into_folded.map(|i| &with_folded[i].choice),
            Some(&group_item(RefKind::Local, "feature", "feature", 0, true))
        );
    }

    #[test]
    fn prefix_grouping_folds_navigates_distinguishes_leaves_and_expands_on_search_across_themes()
    -> Result<(), String> {
        use nsh_core::Checked;
        use nsh_core::platform::{ColorScheme, Idiom, Os};

        for scheme in [ColorScheme::Light, ColorScheme::Dark] {
            let root = std::env::temp_dir().join(format!(
                "open-deveco-branch-305-groups-{}",
                std::process::id()
            ));
            let ops = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
            let prefs = std::sync::Arc::new(std::sync::Mutex::new(
                open_deveco_core::IdePreferences::default(),
            ));
            let mut branches_by_root = BTreeMap::new();
            branches_by_root.insert(root.clone(), "main".to_owned());
            let original = crate::services::app_services();
            let _restore = RestoreBranchServices(original.clone());
            crate::services::set_app_services(open_deveco_core::AppServices {
                project: std::sync::Arc::new(MockPrefsProject {
                    prefs: prefs.clone(),
                    branches_by_root,
                    refs: vec![
                        GitRef {
                            name: "main".into(),
                            kind: RefKind::Local,
                        },
                        GitRef {
                            name: "feature/a".into(),
                            kind: RefKind::Local,
                        },
                        GitRef {
                            name: "feature/b".into(),
                            kind: RefKind::Local,
                        },
                        GitRef {
                            name: "feature/ui/login".into(),
                            kind: RefKind::Local,
                        },
                        GitRef {
                            name: "bugfix/a".into(),
                            kind: RefKind::Local,
                        },
                        GitRef {
                            name: "origin/feature/a".into(),
                            kind: RefKind::Remote,
                        },
                        GitRef {
                            name: "origin/main".into(),
                            kind: RefKind::Remote,
                        },
                    ],
                    vcs_ops: ops.clone(),
                    ..Default::default()
                }),
                ..original
            });

            let mut config = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<
                BranchMenuWorkspaceHarness,
            >());
            config.environment.os = Os::MacOs;
            config.environment.idiom = Idiom::Desktop;
            config.environment.color_scheme = scheme;
            config.viewport = nsh_engine::Size::new(px(960.), px(720.));
            let mut app = nsh_testing::Headless::start(config).expect("branch prefix tree");

            app.wait_for("id:toolbar.branch")?;
            app.press("id:toolbar.branch")?;
            app.wait_for("id:branch-search")?;
            app.wait_for("feature/a")?;
            app.wait_for("feature/ui/login")?;
            app.wait_for("bugfix/a")?;
            app.wait_for("origin/feature/a")?;

            // Settings -> Group by Prefix is checked by default; Escape closes menu keeping popup.
            app.press("id:branch.settings")?;
            app.wait_for("id:branch.group_by_prefix")?;
            assert_eq!(
                app.screen()
                    .accessibility_state("id:branch.group_by_prefix")?
                    .checked,
                Some(Checked::True)
            );
            app.press_key("escape")?;
            app.wait_for_gone("id:branch.group_by_prefix", Duration::from_secs(1))?;
            assert!(app.screen().layout("id:branch.popup")?.is_some());

            // Indentation hierarchy: Local items start after 9 actions (9: bugfix, 10: bugfix/a, 11: feature, 12: feature/ui, 13: feature/ui/login).
            let folder_x = app
                .screen()
                .layout("id:branch-item-11 >> text:feature")?
                .ok_or_else(|| "missing feature folder label".to_owned())?
                .bounds
                .origin
                .x;
            let nested_folder_x = app
                .screen()
                .layout("id:branch-item-12 >> text:ui")?
                .ok_or_else(|| "missing nested ui folder label".to_owned())?
                .bounds
                .origin
                .x;
            let leaf_x = app
                .screen()
                .layout("id:branch-item-10 >> text:bugfix/a")?
                .ok_or_else(|| "missing bugfix/a leaf label".to_owned())?
                .bounds
                .origin
                .x;
            let nested_leaf_x = app
                .screen()
                .layout("id:branch-item-13 >> text:feature/ui/login")?
                .ok_or_else(|| "missing nested login leaf label".to_owned())?
                .bounds
                .origin
                .x;
            assert!(nested_folder_x > folder_x);
            assert!(nested_leaf_x > leaf_x);

            // Clicking prefix folder collapses it without checking out or closing popup.
            assert_eq!(
                app.screen()
                    .accessibility_state("id:branch-item-11")?
                    .expanded,
                Some(true)
            );
            app.press("id:branch-item-11")?;
            app.wait_for_gone("feature/a", Duration::from_secs(1))?;
            assert!(!app.screen().texts().contains(&"feature/b"));
            assert!(!app.screen().texts().contains(&"feature/ui/login"));
            assert!(app.screen().texts().contains(&"bugfix/a"));
            assert!(app.screen().texts().contains(&"main"));
            assert_eq!(
                app.screen()
                    .accessibility_state("id:branch-item-11")?
                    .expanded,
                Some(false)
            );
            assert!(app.screen().layout("id:branch.popup")?.is_some());
            assert!(ops.lock().unwrap().is_empty());

            // Keyboard Enter, Space, Right, Left expand/collapse folder row without checkout.
            app.press_key("enter")?;
            app.wait_for("feature/a")?;
            app.wait_for("feature/ui/login")?;
            assert!(ops.lock().unwrap().is_empty());

            app.press_key("space")?;
            app.wait_for_gone("feature/a", Duration::from_secs(1))?;
            assert!(ops.lock().unwrap().is_empty());

            app.press_key("right")?;
            app.wait_for("feature/a")?;
            app.press_key("left")?;
            app.wait_for_gone("feature/a", Duration::from_secs(1))?;
            assert!(ops.lock().unwrap().is_empty());

            // Searching auto-expands matching parent prefix groups and distinguishes identical leaf names.
            app.type_text("id:branch-search", "/a")?;
            app.wait_for("feature/a")?;
            app.wait_for("bugfix/a")?;
            app.wait_for("origin/feature/a")?;
            assert!(!app.screen().texts().contains(&"feature/b"));
            assert!(!app.screen().texts().contains(&"feature/ui/login"));
            assert!(ops.lock().unwrap().is_empty());

            // Highlighted leaf vs sibling identical leaf open their respective canonical submenus.
            app.press("bugfix/a")?;
            app.wait_for("New Branch from 'bugfix/a'…")?;
            app.press_key("escape")?;
            app.wait_for_gone("id:branch-submenu", Duration::from_secs(1))?;

            app.press("feature/a")?;
            app.wait_for("New Branch from 'feature/a'…")?;
            app.press_key("escape")?;
            app.wait_for_gone("id:branch-submenu", Duration::from_secs(1))?;
            assert!(app.screen().layout("id:branch.popup")?.is_some());
            assert!(ops.lock().unwrap().is_empty());

            // Clearing search restores the user's pre-search collapsed state for `feature`.
            app.clear("id:branch-search")?;
            app.wait_for_gone("feature/a", Duration::from_secs(1))?;
            assert!(app.screen().texts().contains(&"bugfix/a"));
        }
        Ok(())
    }

    #[test]
    fn disabling_group_by_prefix_persists_preference_and_keeps_selection_and_scroll_across_themes()
    -> Result<(), String> {
        use nsh_core::Checked;
        use nsh_core::platform::{ColorScheme, Idiom, Os};

        for scheme in [ColorScheme::Light, ColorScheme::Dark] {
            let root = std::env::temp_dir().join(format!(
                "open-deveco-branch-305-scroll-{}",
                std::process::id()
            ));
            let ops = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
            let prefs = std::sync::Arc::new(std::sync::Mutex::new(
                open_deveco_core::IdePreferences::default(),
            ));
            let mut branches_by_root = BTreeMap::new();
            branches_by_root.insert(root.clone(), "main".to_owned());
            let mut refs = vec![GitRef {
                name: "main".into(),
                kind: RefKind::Local,
            }];
            for i in 1..=8 {
                refs.push(GitRef {
                    name: format!("alpha/{i:02}"),
                    kind: RefKind::Local,
                });
                refs.push(GitRef {
                    name: format!("beta/{i:02}"),
                    kind: RefKind::Local,
                });
            }
            refs.push(GitRef {
                name: "feature/target".into(),
                kind: RefKind::Local,
            });
            for i in 1..=8 {
                refs.push(GitRef {
                    name: format!("gamma/{i:02}"),
                    kind: RefKind::Local,
                });
            }

            let original = crate::services::app_services();
            let _restore = RestoreBranchServices(original.clone());
            crate::services::set_app_services(open_deveco_core::AppServices {
                project: std::sync::Arc::new(MockPrefsProject {
                    prefs: prefs.clone(),
                    branches_by_root,
                    refs,
                    vcs_ops: ops,
                    ..Default::default()
                }),
                ..original
            });

            let mut config = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<
                BranchMenuWorkspaceHarness,
            >());
            config.environment.os = Os::MacOs;
            config.environment.idiom = Idiom::Desktop;
            config.environment.color_scheme = scheme;
            config.viewport = nsh_engine::Size::new(px(960.), px(720.));
            let mut app =
                nsh_testing::Headless::start(config).expect("branch prefix toggle scroll");

            app.wait_for("id:toolbar.branch")?;
            app.press("id:toolbar.branch")?;
            app.wait_for("id:branch-search")?;
            app.wait_for("feature/target")?;

            // Grouped row layout: 9 actions + (alpha + 8) + (beta + 8) + feature = index 27, so feature/target is row 28.
            let idle_bg = app
                .screen()
                .view_style("id:branch-item-28")?
                .ok_or_else(|| "missing grouped feature/target row".to_owned())?
                .background_color;
            for _ in 0..28 {
                app.press_key("down")?;
            }
            let selected_bg = app
                .screen()
                .view_style("id:branch-item-28")?
                .unwrap()
                .background_color;
            assert_ne!(selected_bg, idle_bg);

            // Disable Settings -> Group by Prefix: persists preference, keeps feature/target selected and scrolled into view.
            app.press("id:branch.settings")?;
            app.wait_for("id:branch.group_by_prefix")?;
            app.press("id:branch.group_by_prefix")?;
            app.wait_for_gone("id:branch.group_by_prefix", Duration::from_secs(1))?;
            assert!(!prefs.lock().unwrap().branch_group_by_prefix);
            assert!(!app.screen().texts().contains(&"alpha"));

            // Flat layout: 9 actions + main(9) + alpha/01..08(10..18) + beta/01..08(18..26) => feature/target is row 26.
            let preserved_bg = app
                .screen()
                .view_style("id:branch-item-26")?
                .ok_or_else(|| "missing flat feature/target row".to_owned())?
                .background_color;
            let neighbor_bg = app
                .screen()
                .view_style("id:branch-item-25")?
                .unwrap()
                .background_color;
            assert_eq!(preserved_bg, selected_bg);
            assert_ne!(preserved_bg, neighbor_bg);

            let scroll_bounds = app
                .screen()
                .layout("id:branch.list-scroll")?
                .ok_or_else(|| "missing branch list scroll".to_owned())?
                .bounds;
            let target_bounds = app
                .screen()
                .layout("id:branch-item-26")?
                .ok_or_else(|| "missing flat target bounds".to_owned())?
                .bounds;
            assert!(target_bounds.origin.y >= scroll_bounds.origin.y);
            assert!(
                target_bounds.origin.y + target_bounds.size.height
                    <= scroll_bounds.origin.y + scroll_bounds.size.height
            );

            // Right arrow immediately acts on preserved `feature/target` without re-selecting.
            app.press_key("right")?;
            app.wait_for("New Branch from 'feature/target'…")?;
            app.press_key("escape")?;
            app.wait_for_gone("id:branch-submenu", Duration::from_secs(1))?;

            // Re-enable Settings -> Group by Prefix: restores grouped view and keeps feature/target selected.
            app.press("id:branch.settings")?;
            app.wait_for("id:branch.group_by_prefix")?;
            assert_eq!(
                app.screen()
                    .accessibility_state("id:branch.group_by_prefix")?
                    .checked,
                Some(Checked::False)
            );
            app.press("id:branch.group_by_prefix")?;
            app.wait_for_gone("id:branch.group_by_prefix", Duration::from_secs(1))?;
            assert!(prefs.lock().unwrap().branch_group_by_prefix);
            let regrouped_bg = app
                .screen()
                .view_style("id:branch-item-28")?
                .ok_or_else(|| "missing regrouped feature/target row".to_owned())?
                .background_color;
            assert_eq!(regrouped_bg, selected_bg);
        }
        Ok(())
    }

    struct LiveRepoState {
        branch: String,
        refs: Vec<GitRef>,
    }

    #[derive(Default)]
    struct StatefulVcsData {
        repos: BTreeMap<PathBuf, LiveRepoState>,
        fail_switches_for: BTreeSet<String>,
        ops: Vec<(PathBuf, String)>,
        favorites: BTreeMap<PathBuf, Vec<String>>,
        two_phase_checkout: bool,
        dirty_worktree: bool,
        revisions: BTreeMap<String, (String, String)>,
    }

    struct StatefulBranchProject {
        prefs: std::sync::Arc<std::sync::Mutex<open_deveco_core::IdePreferences>>,
        state: std::sync::Arc<std::sync::Mutex<StatefulVcsData>>,
        fallback: MockPrefsProject,
    }

    impl StatefulBranchProject {
        fn new(
            prefs: std::sync::Arc<std::sync::Mutex<open_deveco_core::IdePreferences>>,
            state: std::sync::Arc<std::sync::Mutex<StatefulVcsData>>,
        ) -> Self {
            Self {
                fallback: MockPrefsProject {
                    prefs: prefs.clone(),
                    ..Default::default()
                },
                prefs,
                state,
            }
        }
    }

    impl open_deveco_core::ProjectService for StatefulBranchProject {
        fn name(&self) -> &'static str {
            "stateful-branch-mock"
        }
        fn detect_project(
            &self,
            root: &std::path::Path,
        ) -> open_deveco_core::CoreResult<open_deveco_core::ProjectInfo> {
            self.fallback.detect_project(root)
        }
        fn list_recent_projects(
            &self,
        ) -> open_deveco_core::CoreResult<Vec<open_deveco_core::RecentProjectRecord>> {
            self.fallback.list_recent_projects()
        }
        fn save_recent_project(
            &self,
            project: &open_deveco_core::ProjectInfo,
        ) -> open_deveco_core::CoreResult<()> {
            self.fallback.save_recent_project(project)
        }
        fn list_project_files(
            &self,
            root: &std::path::Path,
        ) -> open_deveco_core::CoreResult<Vec<open_deveco_core::ProjectTreeItem>> {
            self.fallback.list_project_files(root)
        }
        fn read_project_file(
            &self,
            path: &std::path::Path,
        ) -> open_deveco_core::CoreResult<String> {
            self.fallback.read_project_file(path)
        }
        fn write_project_file(
            &self,
            path: &std::path::Path,
            content: &str,
        ) -> open_deveco_core::CoreResult<()> {
            self.fallback.write_project_file(path, content)
        }
        fn rename_project_file(
            &self,
            from: &std::path::Path,
            to: &std::path::Path,
        ) -> open_deveco_core::CoreResult<()> {
            self.fallback.rename_project_file(from, to)
        }
        fn create_project_entry(
            &self,
            root: &std::path::Path,
            path: &std::path::Path,
            dir: bool,
        ) -> open_deveco_core::CoreResult<()> {
            self.fallback.create_project_entry(root, path, dir)
        }
        fn delete_project_entry(
            &self,
            root: &std::path::Path,
            path: &std::path::Path,
        ) -> open_deveco_core::CoreResult<()> {
            self.fallback.delete_project_entry(root, path)
        }
        fn index_resources(
            &self,
            root: &std::path::Path,
        ) -> open_deveco_core::CoreResult<Vec<open_deveco_core::ResourceEntry>> {
            self.fallback.index_resources(root)
        }
        fn extract_outline(
            &self,
            path: &std::path::Path,
            source: &str,
        ) -> open_deveco_core::CoreResult<Vec<open_deveco_core::OutlineSymbol>> {
            self.fallback.extract_outline(path, source)
        }
        fn load_toolchain_settings(
            &self,
        ) -> open_deveco_core::CoreResult<open_deveco_core::ToolchainSettings> {
            self.fallback.load_toolchain_settings()
        }
        fn save_toolchain_settings(
            &self,
            settings: &open_deveco_core::ToolchainSettings,
        ) -> open_deveco_core::CoreResult<()> {
            self.fallback.save_toolchain_settings(settings)
        }
        fn load_preferences(
            &self,
        ) -> open_deveco_core::CoreResult<open_deveco_core::IdePreferences> {
            Ok(self.prefs.lock().unwrap().clone())
        }
        fn save_preferences(
            &self,
            prefs: &open_deveco_core::IdePreferences,
        ) -> open_deveco_core::CoreResult<()> {
            *self.prefs.lock().unwrap() = prefs.clone();
            Ok(())
        }
        fn load_ui_locale(&self) -> open_deveco_core::CoreResult<Option<String>> {
            self.fallback.load_ui_locale()
        }
        fn save_ui_locale(&self, locale: Option<&str>) -> open_deveco_core::CoreResult<()> {
            self.fallback.save_ui_locale(locale)
        }
        fn load_log_level(&self) -> open_deveco_core::CoreResult<Option<String>> {
            self.fallback.load_log_level()
        }
        fn save_log_level(
            &self,
            level: open_deveco_core::LogRecordLevel,
        ) -> open_deveco_core::CoreResult<()> {
            self.fallback.save_log_level(level)
        }
        fn detect_toolchain_settings(
            &self,
        ) -> open_deveco_core::CoreResult<open_deveco_core::ToolchainSettings> {
            self.fallback.detect_toolchain_settings()
        }
        fn watch_workspace(&self, root: &std::path::Path) -> open_deveco_core::CoreResult<()> {
            self.fallback.watch_workspace(root)
        }
        fn watch_folders(&self, folders: &[PathBuf]) -> open_deveco_core::CoreResult<()> {
            self.fallback.watch_folders(folders)
        }
        fn take_workspace_changed(&self) -> bool {
            self.fallback.take_workspace_changed()
        }
        fn resolve_resource(
            &self,
            root: &std::path::Path,
            token: &str,
        ) -> open_deveco_core::CoreResult<Option<String>> {
            self.fallback.resolve_resource(root, token)
        }
        fn git_branch(
            &self,
            workspace_root: &std::path::Path,
        ) -> open_deveco_core::CoreResult<Option<String>> {
            Ok(self
                .state
                .lock()
                .unwrap()
                .repos
                .get(workspace_root)
                .map(|r| r.branch.clone()))
        }
        fn load_git_favorite_branches(
            &self,
            repo_root: &std::path::Path,
        ) -> open_deveco_core::CoreResult<Vec<String>> {
            let key = open_deveco_core::path::normalize_workspace_path(repo_root);
            Ok(self
                .state
                .lock()
                .unwrap()
                .favorites
                .get(&key)
                .cloned()
                .unwrap_or_default())
        }
        fn save_git_favorite_branches(
            &self,
            repo_root: &std::path::Path,
            refs: &[String],
        ) -> open_deveco_core::CoreResult<()> {
            let key = open_deveco_core::path::normalize_workspace_path(repo_root);
            let mut state = self.state.lock().unwrap();
            if refs.is_empty() {
                state.favorites.remove(&key);
            } else {
                state.favorites.insert(key, refs.to_vec());
            }
            Ok(())
        }
        fn git_roots(&self, folders: &[PathBuf]) -> open_deveco_core::CoreResult<Vec<PathBuf>> {
            let state = self.state.lock().unwrap();
            if state.repos.is_empty() {
                return Ok(Vec::new());
            }
            if folders.is_empty() {
                return Ok(state.repos.keys().cloned().collect());
            }
            Ok(folders
                .iter()
                .filter(|folder| state.repos.contains_key(*folder))
                .cloned()
                .collect())
        }
        fn git_vcs(
            &self,
            workspace_root: &std::path::Path,
            request: &vcs::Request,
        ) -> open_deveco_core::CoreResult<vcs::Response> {
            let mut state = self.state.lock().unwrap();
            match &request.operation {
                Operation::Status => {
                    let branch = state
                        .repos
                        .get(workspace_root)
                        .map(|r| r.branch.clone())
                        .unwrap_or_default();
                    Ok(vcs::Response::Status {
                        branch,
                        changes: Vec::new(),
                    })
                }
                Operation::References => {
                    let items = state
                        .repos
                        .get(workspace_root)
                        .map(|r| r.refs.clone())
                        .unwrap_or_default();
                    Ok(vcs::Response::References { items })
                }
                Operation::Query(vcs::Query::Progress) => {
                    Ok(vcs::Response::Snapshot(vcs::Snapshot::Progress(None)))
                }
                Operation::SwitchBranch { name } => {
                    state
                        .ops
                        .push((workspace_root.to_path_buf(), format!("Switch:{name}")));
                    if state.fail_switches_for.contains(name) {
                        return Err(open_deveco_core::CoreError::ProcessFailed(
                            "checkout conflict".into(),
                        ));
                    }
                    if let Some(repo) = state.repos.get_mut(workspace_root) {
                        repo.branch.clone_from(name);
                    }
                    Ok(vcs::Response::Applied {
                        summary: String::new(),
                    })
                }
                Operation::Track { name } => {
                    state
                        .ops
                        .push((workspace_root.to_path_buf(), format!("Track:{name}")));
                    if let Some((_, local)) = name.split_once('/')
                        && let Some(repo) = state.repos.get_mut(workspace_root)
                    {
                        if !repo
                            .refs
                            .iter()
                            .any(|r| r.kind == RefKind::Local && r.name == local)
                        {
                            repo.refs.push(GitRef {
                                kind: RefKind::Local,
                                name: local.to_owned(),
                            });
                        }
                        repo.branch = local.to_owned();
                    }
                    Ok(vcs::Response::Applied {
                        summary: String::new(),
                    })
                }
                Operation::DeleteBranch { name } => {
                    state
                        .ops
                        .push((workspace_root.to_path_buf(), format!("Delete:{name}")));
                    if let Some(repo) = state.repos.get_mut(workspace_root) {
                        repo.refs
                            .retain(|r| !(r.kind == RefKind::Local && r.name == *name));
                    }
                    Ok(vcs::Response::Applied {
                        summary: String::new(),
                    })
                }
                Operation::Workflow(vcs::Workflow::Checkout { id }) => {
                    if state.two_phase_checkout {
                        let branch_label = state
                            .repos
                            .get(workspace_root)
                            .map(|r| r.branch.clone())
                            .unwrap_or_default();
                        if request.confirmation.is_none() {
                            if state.dirty_worktree {
                                return Err(open_deveco_core::CoreError::InvalidInput(
                                    "Commit or stash local changes first".into(),
                                ));
                            }
                            let tag_key = id.strip_prefix("refs/tags/");
                            let resolved = state
                                .revisions
                                .get(id)
                                .or_else(|| tag_key.and_then(|name| state.revisions.get(name)))
                                .or_else(|| {
                                    let is_tag = state.repos.get(workspace_root).is_some_and(|r| {
                                        r.refs.iter().any(|item| {
                                            item.kind == RefKind::Tag
                                                && item.name == tag_key.unwrap_or(id)
                                        })
                                    });
                                    is_tag
                                        .then(|| tag_key.and_then(|k| state.revisions.get(k)))
                                        .flatten()
                                })
                                .cloned();
                            let Some((short, full)) = resolved else {
                                return Err(open_deveco_core::CoreError::InvalidInput(
                                    "fatal: Needed a single revision".into(),
                                ));
                            };
                            state.ops.push((
                                workspace_root.to_path_buf(),
                                format!("ReviewCheckout:{id}"),
                            ));
                            return Ok(vcs::Response::Preview(vcs::Preview {
                                provider: request.provider.clone(),
                                generation: request.generation,
                                operation: request.operation.clone(),
                                detail: format!(
                                    "{branch_label} · 0000000\ngit checkout --detach · {id}\n{full}"
                                ),
                                patch: None,
                                revision: format!("clean:{short}"),
                                target_revision: Some(full),
                            }));
                        }
                        if state.dirty_worktree {
                            return Err(open_deveco_core::CoreError::InvalidInput(
                                "Commit or stash local changes first".into(),
                            ));
                        }
                        let Some(expected) = &request.confirmation else {
                            return Err(open_deveco_core::CoreError::InvalidInput(
                                "Missing confirmation".into(),
                            ));
                        };
                        if expected.operation != request.operation {
                            return Err(open_deveco_core::CoreError::InvalidInput(
                                "Review expired".into(),
                            ));
                        }
                        let short = expected
                            .revision
                            .strip_prefix("clean:")
                            .unwrap_or(&id[..id.len().min(7)]);
                        state
                            .ops
                            .push((workspace_root.to_path_buf(), format!("Checkout:{id}")));
                        if let Some(repo) = state.repos.get_mut(workspace_root) {
                            repo.branch = format!("HEAD ({short})");
                        }
                        return Ok(vcs::Response::Applied {
                            summary: String::new(),
                        });
                    }
                    state
                        .ops
                        .push((workspace_root.to_path_buf(), format!("Checkout:{id}")));
                    if let Some(repo) = state.repos.get_mut(workspace_root) {
                        repo.branch = "HEAD (detached)".to_owned();
                    }
                    Ok(vcs::Response::Applied {
                        summary: String::new(),
                    })
                }
                Operation::Workflow(vcs::Workflow::DeleteTag { name }) => {
                    state
                        .ops
                        .push((workspace_root.to_path_buf(), format!("DeleteTag:{name}")));
                    if let Some(repo) = state.repos.get_mut(workspace_root) {
                        repo.refs
                            .retain(|r| !(r.kind == RefKind::Tag && r.name == *name));
                    }
                    Ok(vcs::Response::Applied {
                        summary: String::new(),
                    })
                }
                Operation::Workflow(vcs::Workflow::DeleteRemoteBranch { remote, branch }) => {
                    let full = format!("{remote}/{branch}");
                    state
                        .ops
                        .push((workspace_root.to_path_buf(), format!("DeleteRemote:{full}")));
                    if let Some(repo) = state.repos.get_mut(workspace_root) {
                        repo.refs
                            .retain(|r| !(r.kind == RefKind::Remote && r.name == full));
                    }
                    Ok(vcs::Response::Applied {
                        summary: String::new(),
                    })
                }
                Operation::Workflow(vcs::Workflow::RenameBranch { name, new_name }) => {
                    state.ops.push((
                        workspace_root.to_path_buf(),
                        format!("Rename:{name}->{new_name}"),
                    ));
                    if let Some(repo) = state.repos.get_mut(workspace_root) {
                        for r in &mut repo.refs {
                            if r.kind == RefKind::Local && r.name == *name {
                                r.name.clone_from(new_name);
                            }
                        }
                        if repo.branch == *name {
                            repo.branch.clone_from(new_name);
                        }
                    }
                    Ok(vcs::Response::Applied {
                        summary: String::new(),
                    })
                }
                other => {
                    state
                        .ops
                        .push((workspace_root.to_path_buf(), format!("{other:?}")));
                    Ok(vcs::Response::Applied {
                        summary: String::new(),
                    })
                }
            }
        }
    }

    #[test]
    fn recent_section_builds_above_local_respects_toggle_search_and_preserves_selection() {
        let local = |name: &str| GitRef {
            kind: RefKind::Local,
            name: name.to_owned(),
        };
        let remote = |name: &str| GitRef {
            kind: RefKind::Remote,
            name: name.to_owned(),
        };
        let refs = vec![
            local("main"),
            local("feature/a"),
            local("bugfix/b"),
            remote("origin/main"),
        ];
        let ctx = RepoScope {
            multi_roots: false,
            sync_all: false,
            selected_root: None,
            selected_branch: Some("main".to_owned()),
            roots: Vec::new(),
            status: BTreeMap::new(),
        };
        let recent = vec![
            "feature/a".to_owned(),
            "deleted-gone".to_owned(),
            "main".to_owned(),
            "bugfix/b".to_owned(),
        ];
        let empty = BTreeSet::new();
        let empty_favs = BTreeSet::new();

        let with_recent = build_rows(
            "",
            &ctx,
            refs.clone(),
            &BranchListOptions {
                merging: false,
                annotated: false,
                show_actions: true,
                show_recent: true,
                show_tags: false,
                group_by_prefix: true,
                recent: &recent,
                collapsed: &empty,
                favorites: &empty_favs,
            },
        );
        let recent_entries: Vec<&RowEntry> = with_recent
            .iter()
            .filter(|entry| matches!(entry.choice, Choice::Recent(_)))
            .collect();
        assert_eq!(recent_entries.len(), 2);
        assert_eq!(recent_entries[0].choice, Choice::Recent(local("feature/a")));
        assert_eq!(recent_entries[0].depth, 0);
        assert_eq!(recent_entries[0].choice.section(), Some("vcs.recent"));
        assert_eq!(recent_entries[1].choice, Choice::Recent(local("bugfix/b")));

        let first_recent_idx = with_recent
            .iter()
            .position(|e| matches!(e.choice, Choice::Recent(_)))
            .unwrap();
        let first_local_idx = with_recent
            .iter()
            .position(|e| e.choice.section() == Some("vcs.local"))
            .unwrap();
        assert!(first_recent_idx < first_local_idx);

        // Selection in Local must remain on Local even when Recent also lists feature/a.
        let local_idx = resolve_preserved_index(&with_recent, &Choice::Branch(local("feature/a")))
            .expect("local feature/a preserved");
        assert_eq!(
            with_recent[local_idx].choice,
            Choice::Branch(local("feature/a"))
        );
        assert!(local_idx > first_local_idx);

        // Search query filters Recent cleanly alongside Local.
        let filtered = build_rows(
            "bug",
            &ctx,
            refs.clone(),
            &BranchListOptions {
                merging: false,
                annotated: false,
                show_actions: false,
                show_recent: true,
                show_tags: false,
                group_by_prefix: false,
                recent: &recent,
                collapsed: &empty,
                favorites: &empty_favs,
            },
        );
        assert_eq!(
            filtered.iter().map(|e| &e.choice).collect::<Vec<_>>(),
            vec![
                &Choice::Recent(local("bugfix/b")),
                &Choice::Branch(local("bugfix/b")),
            ]
        );

        // Disabling Show Recent omits Recent and falls back Recent selection to Local (or its group).
        let mut folded = BTreeSet::new();
        folded.insert((RefKind::Local, "feature".to_owned()));
        let without_recent = build_rows(
            "",
            &ctx,
            refs,
            &BranchListOptions {
                merging: false,
                annotated: false,
                show_actions: true,
                show_recent: false,
                show_tags: false,
                group_by_prefix: true,
                recent: &recent,
                collapsed: &folded,
                favorites: &empty_favs,
            },
        );
        assert!(
            !without_recent
                .iter()
                .any(|entry| matches!(entry.choice, Choice::Recent(_)))
        );
        let fallback_idx =
            resolve_preserved_index(&without_recent, &Choice::Recent(local("feature/a")))
                .expect("Recent selection falls back to Local prefix group");
        assert_eq!(
            without_recent[fallback_idx].choice,
            Choice::Group(PrefixGroup {
                kind: RefKind::Local,
                path: "feature".to_owned(),
                segment: "feature".to_owned(),
                depth: 0,
                collapsed: true,
            })
        );
    }

    #[component]
    fn RecentBranchHarness() -> impl IntoElement {
        view()
            .size_full()
            .flex_col()
            .child(
                view()
                    .w_full()
                    .flex_1()
                    .min_h(px(0.))
                    .child(branch_menu_workspace_body()),
            )
            .child(view().w_full().h(px(18.)).child(text(|| {
                crate::store::notices::history()
                    .first()
                    .map(|notice| notice.message.clone())
                    .unwrap_or_default()
            })))
    }

    #[test]
    fn recent_branches_update_only_on_success_navigate_and_toggle_across_themes()
    -> Result<(), String> {
        use nsh_core::Checked;
        use nsh_core::platform::{ColorScheme, Idiom, Os};

        for scheme in [ColorScheme::Light, ColorScheme::Dark] {
            let root = std::env::temp_dir().join(format!(
                "open-deveco-branch-306-single-{}-{scheme:?}",
                std::process::id()
            ));
            let prefs = std::sync::Arc::new(std::sync::Mutex::new(
                open_deveco_core::IdePreferences::default(),
            ));
            let mut repos = BTreeMap::new();
            repos.insert(
                root.clone(),
                LiveRepoState {
                    branch: "main".to_owned(),
                    refs: vec![
                        GitRef {
                            name: "main".into(),
                            kind: RefKind::Local,
                        },
                        GitRef {
                            name: "alpha".into(),
                            kind: RefKind::Local,
                        },
                        GitRef {
                            name: "beta".into(),
                            kind: RefKind::Local,
                        },
                        GitRef {
                            name: "origin/release".into(),
                            kind: RefKind::Remote,
                        },
                    ],
                },
            );
            let mut fail_switches_for = BTreeSet::new();
            fail_switches_for.insert("beta".to_owned());
            let vcs_state = std::sync::Arc::new(std::sync::Mutex::new(StatefulVcsData {
                repos,
                fail_switches_for,
                ops: Vec::new(),
                ..Default::default()
            }));

            let original = crate::services::app_services();
            let _restore = RestoreBranchServices(original.clone());
            crate::services::set_app_services(open_deveco_core::AppServices {
                project: std::sync::Arc::new(StatefulBranchProject::new(
                    prefs.clone(),
                    vcs_state.clone(),
                )),
                ..original
            });

            let mut config =
                nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<RecentBranchHarness>());
            config.environment.os = Os::MacOs;
            config.environment.idiom = Idiom::Desktop;
            config.environment.color_scheme = scheme;
            config.viewport = nsh_engine::Size::new(px(960.), px(720.));
            let mut app = nsh_testing::Headless::start(config).expect("recent single repo");

            app.wait_for("id:toolbar.branch")?;
            app.press("id:toolbar.branch")?;
            app.wait_for("id:branch-search")?;
            app.wait_for("Current")?;
            assert!(!app.screen().texts().contains(&"Recent"));

            // Failed checkout must NOT mutate HEAD or populate Recent.
            app.type_text("id:branch-search", "beta")?;
            app.wait_for_gone("id:branch-item-1", Duration::from_secs(1))?;
            app.press_key("return")?;
            app.wait_for_gone("id:branch.popup", Duration::from_secs(1))?;
            app.wait_for("process failed: checkout conflict")?;
            assert_eq!(vcs_state.lock().unwrap().repos[&root].branch, "main");
            app.press("id:toolbar.branch")?;
            app.wait_for("id:branch-search")?;
            app.wait_for("Current")?;
            assert!(!app.screen().texts().contains(&"Recent"));

            // Switch main -> alpha via keyboard Enter: records `main` in Recent.
            app.type_text("id:branch-search", "alpha")?;
            app.wait_for_gone("id:branch-item-1", Duration::from_secs(1))?;
            app.press_key("return")?;
            app.wait_for_gone("id:branch.popup", Duration::from_secs(1))?;
            app.wait_for("alpha")?;

            // Track origin/release from alpha: records `alpha` ahead of `main` in Recent.
            app.press("id:toolbar.branch")?;
            app.wait_for("id:branch-search")?;
            app.wait_for("Recent")?;
            app.type_text("id:branch-search", "origin/release")?;
            app.wait_for("origin")?;
            app.wait_for("origin/release")?;
            app.wait_for_gone("id:branch-item-2", Duration::from_secs(1))?;
            app.press_key("return")?;
            app.wait_for_gone("id:branch.popup", Duration::from_secs(1))?;
            app.wait_for("release")?;

            // Reopen popup cleanly: Recent shows `alpha` above `main` (indices 9 and 10, before Local row 11+).
            vcs_state.lock().unwrap().fail_switches_for.clear();
            app.press("id:toolbar.branch")?;
            app.wait_for("id:branch-search")?;
            app.wait_for("Recent")?;
            let alpha_recent_bounds = app
                .screen()
                .layout("id:branch-item-9")?
                .ok_or_else(|| "missing first recent row".to_owned())?
                .bounds;
            let main_recent_bounds = app
                .screen()
                .layout("id:branch-item-10")?
                .ok_or_else(|| "missing second recent row".to_owned())?
                .bounds;
            let local_first_bounds = app
                .screen()
                .layout("id:branch-item-11")?
                .ok_or_else(|| "missing first local row".to_owned())?
                .bounds;
            assert!(alpha_recent_bounds.origin.y < main_recent_bounds.origin.y);
            assert!(main_recent_bounds.origin.y < local_first_bounds.origin.y);

            // Selecting Recent item 9 highlights ONLY item 9, leaving item 10 and Local items idle.
            let idle_bg = app
                .screen()
                .view_style("id:branch-item-10")?
                .unwrap()
                .background_color;
            for _ in 0..9 {
                app.press_key("down")?;
            }
            let recent_selected_bg = app
                .screen()
                .view_style("id:branch-item-9")?
                .unwrap()
                .background_color;
            let other_recent_bg = app
                .screen()
                .view_style("id:branch-item-10")?
                .unwrap()
                .background_color;
            assert_ne!(recent_selected_bg, idle_bg);
            assert_eq!(other_recent_bg, idle_bg);

            // Open Recent row submenu via Right -> verify submenu actions, Escape cancels without switching.
            app.press_key("right")?;
            app.wait_for("id:branch-submenu")?;
            app.wait_for("New Branch from 'alpha'…")?;
            app.wait_for("Compare 'alpha' with 'release'")?;
            app.press_key("escape")?;
            app.wait_for_gone("id:branch-submenu", Duration::from_secs(1))?;
            assert_eq!(vcs_state.lock().unwrap().repos[&root].branch, "release");

            // Delete `alpha` from its Recent submenu and confirm: deleted branch disappears from Recent.
            app.press_key("right")?;
            app.wait_for("id:branch-submenu")?;
            app.press_key("up")?;
            app.press_key("enter")?;
            app.wait_for("id:branch-delete-confirm")?;
            app.press("id:branch-delete-confirm-btn")?;
            app.wait_for_gone("id:branch.popup", Duration::from_secs(1))?;

            // Reopen popup: `alpha` is pruned from Recent and only `main` remains under Recent.
            app.press("id:toolbar.branch")?;
            app.wait_for("id:branch-search")?;
            app.wait_for_gone("alpha", Duration::from_secs(2))?;
            app.wait_for("Recent")?;
            assert!(
                !vcs_state.lock().unwrap().repos[&root]
                    .refs
                    .iter()
                    .any(|r| r.name == "alpha")
            );

            // Select Local `beta` (row 11) so toggling Show Recent preserves selection & scroll visibility.
            let beta_before_bg = app
                .screen()
                .view_style("id:branch-item-11")?
                .unwrap()
                .background_color;
            for _ in 0..11 {
                app.press_key("down")?;
            }
            let selected_beta_bg = app
                .screen()
                .view_style("id:branch-item-11")?
                .unwrap()
                .background_color;
            assert_ne!(selected_beta_bg, beta_before_bg);

            // Disable Settings -> Show Recent Branches: hides Recent, persists preference, preserves `beta` selection.
            app.press("id:branch.settings")?;
            app.wait_for("id:branch.show_recent")?;
            assert_eq!(
                app.screen()
                    .accessibility_state("id:branch.show_recent")?
                    .checked,
                Some(Checked::True)
            );
            app.press("id:branch.show_recent")?;
            app.wait_for_gone("id:branch.show_recent", Duration::from_secs(1))?;
            assert!(!prefs.lock().unwrap().branch_show_recent);
            assert!(!app.screen().texts().contains(&"Recent"));
            let preserved_beta_bg = app
                .screen()
                .view_style("id:branch-item-10")?
                .unwrap()
                .background_color;
            assert_eq!(preserved_beta_bg, selected_beta_bg);
            let scroll_bounds = app
                .screen()
                .layout("id:branch.list-scroll")?
                .ok_or_else(|| "missing branch list scroll".to_owned())?
                .bounds;
            let beta_bounds = app
                .screen()
                .layout("id:branch-item-10")?
                .ok_or_else(|| "missing preserved beta bounds".to_owned())?
                .bounds;
            assert!(beta_bounds.origin.y >= scroll_bounds.origin.y);
            assert!(
                beta_bounds.origin.y + beta_bounds.size.height
                    <= scroll_bounds.origin.y + scroll_bounds.size.height
            );
            app.press_key("right")?;
            app.wait_for("New Branch from 'beta'…")?;
            app.press_key("escape")?;
            app.wait_for_gone("id:branch-submenu", Duration::from_secs(1))?;

            // Re-enable Settings -> Show Recent Branches: restores Recent and keeps `beta` selected.
            app.press("id:branch.settings")?;
            app.wait_for("id:branch.show_recent")?;
            assert_eq!(
                app.screen()
                    .accessibility_state("id:branch.show_recent")?
                    .checked,
                Some(Checked::False)
            );
            app.press("id:branch.show_recent")?;
            app.wait_for_gone("id:branch.show_recent", Duration::from_secs(1))?;
            assert!(prefs.lock().unwrap().branch_show_recent);
            app.wait_for("Recent")?;

            // Escape closes without mutating HEAD, then reopening and pressing Enter on Recent `main` switches back.
            app.press_key("escape")?;
            app.wait_for_gone("id:branch.popup", Duration::from_secs(1))?;
            assert_eq!(vcs_state.lock().unwrap().repos[&root].branch, "release");

            app.press("id:toolbar.branch")?;
            app.wait_for("id:branch-search")?;
            app.wait_for("Recent")?;
            for _ in 0..9 {
                app.press_key("down")?;
            }
            app.press_key("return")?;
            app.wait_for_gone("id:branch.popup", Duration::from_secs(1))?;
            app.wait_for("main")?;
            assert_eq!(vcs_state.lock().unwrap().repos[&root].branch, "main");
        }
        Ok(())
    }

    #[test]
    fn recent_branches_stay_isolated_per_repository_across_themes() -> Result<(), String> {
        use nsh_core::platform::{ColorScheme, Idiom, Os};

        for scheme in [ColorScheme::Light, ColorScheme::Dark] {
            let base = std::env::temp_dir().join(format!(
                "open-deveco-branch-306-multi-{}-{scheme:?}",
                std::process::id()
            ));
            let repo_a = base.join("app");
            let repo_b = base.join("lib");
            let prefs = std::sync::Arc::new(std::sync::Mutex::new(
                open_deveco_core::IdePreferences::default(),
            ));
            let mut repos = BTreeMap::new();
            repos.insert(
                repo_a.clone(),
                LiveRepoState {
                    branch: "main".to_owned(),
                    refs: vec![
                        GitRef {
                            name: "main".into(),
                            kind: RefKind::Local,
                        },
                        GitRef {
                            name: "shared".into(),
                            kind: RefKind::Local,
                        },
                        GitRef {
                            name: "only-a".into(),
                            kind: RefKind::Local,
                        },
                    ],
                },
            );
            repos.insert(
                repo_b.clone(),
                LiveRepoState {
                    branch: "main".to_owned(),
                    refs: vec![
                        GitRef {
                            name: "main".into(),
                            kind: RefKind::Local,
                        },
                        GitRef {
                            name: "shared".into(),
                            kind: RefKind::Local,
                        },
                        GitRef {
                            name: "only-b".into(),
                            kind: RefKind::Local,
                        },
                    ],
                },
            );
            let vcs_state = std::sync::Arc::new(std::sync::Mutex::new(StatefulVcsData {
                repos,
                fail_switches_for: BTreeSet::new(),
                ops: Vec::new(),
                ..Default::default()
            }));

            let original = crate::services::app_services();
            let _restore = RestoreBranchServices(original.clone());
            crate::services::set_app_services(open_deveco_core::AppServices {
                project: std::sync::Arc::new(StatefulBranchProject::new(prefs, vcs_state.clone())),
                ..original
            });

            let mut config =
                nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<RecentBranchHarness>());
            config.environment.os = Os::MacOs;
            config.environment.idiom = Idiom::Desktop;
            config.environment.color_scheme = scheme;
            config.viewport = nsh_engine::Size::new(px(960.), px(720.));
            let mut app = nsh_testing::Headless::start(config).expect("recent multi repo");

            // Switch branches inside `app`: main -> only-a -> shared.
            app.wait_for("id:toolbar.branch")?;
            app.press("id:toolbar.branch")?;
            app.wait_for("id:branch-search")?;
            app.type_text("id:branch-search", "only-a")?;
            app.wait_for_gone("id:branch-item-1", Duration::from_secs(1))?;
            app.press_key("return")?;
            app.wait_for_gone("id:branch.popup", Duration::from_secs(1))?;
            app.wait_for("only-a")?;

            app.press("id:toolbar.branch")?;
            app.wait_for("id:branch-search")?;
            app.type_text("id:branch-search", "shared")?;
            app.wait_for_gone("id:branch-item-1", Duration::from_secs(1))?;
            app.press_key("return")?;
            app.wait_for_gone("id:branch.popup", Duration::from_secs(1))?;
            app.wait_for("shared")?;

            app.press("id:toolbar.branch")?;
            app.wait_for("id:branch-search")?;
            app.wait_for("Recent")?;
            let only_a_recent_y = app
                .screen()
                .layout("id:branch-item-9")?
                .ok_or_else(|| "missing app first recent row".to_owned())?
                .bounds
                .origin
                .y;
            let main_recent_y = app
                .screen()
                .layout("id:branch-item-10")?
                .ok_or_else(|| "missing app second recent row".to_owned())?
                .bounds
                .origin
                .y;
            assert!(only_a_recent_y < main_recent_y);

            // Hide list badges temporarily via search query so `app` uniquely targets the repository picker trigger.
            app.type_text("id:branch-search", "zzz-none")?;
            app.wait_for_gone("id:branch-item-0", Duration::from_secs(1))?;
            let lib_entry = format!("{} · main · Staged 0", repo_b.display());
            app.press("app")?;
            app.wait_for(&lib_entry)?;
            app.press(&lib_entry)?;
            app.type_text("id:branch-search", "")?;
            for _ in 0..8 {
                app.press_key("backspace")?;
            }
            app.wait_for("only-b")?;
            assert!(!app.screen().texts().contains(&"Recent"));
            assert!(!app.screen().texts().contains(&"only-a"));

            // Switch `lib` main -> only-b, reopen popup on `lib`: `main` appears in `lib`'s Recent without `only-a`.
            app.type_text("id:branch-search", "only-b")?;
            app.wait_for_gone("id:branch-item-1", Duration::from_secs(1))?;
            app.press_key("return")?;
            app.wait_for_gone("id:branch.popup", Duration::from_secs(1))?;
            app.wait_for("only-b")?;

            app.press("id:toolbar.branch")?;
            app.wait_for("id:branch-search")?;
            app.wait_for("Recent")?;
            assert!(!app.screen().texts().contains(&"only-a"));
            assert!(app.screen().layout("id:branch-item-10")?.is_some());

            // Switch back to `app` via repo picker: `app`'s Recent (`only-a`, `main`) remains intact.
            app.type_text("id:branch-search", "zzz-none")?;
            app.wait_for_gone("id:branch-item-0", Duration::from_secs(1))?;
            let app_entry = format!("{} · shared · Staged 0", repo_a.display());
            app.press("lib")?;
            app.wait_for(&app_entry)?;
            app.press(&app_entry)?;
            app.type_text("id:branch-search", "")?;
            for _ in 0..8 {
                app.press_key("backspace")?;
            }
            app.wait_for("only-a")?;
            app.wait_for("Recent")?;
        }
        Ok(())
    }

    #[component]
    fn TagRowsProbe() -> impl IntoElement {
        crate::projects::test_scope();
        let make = |name: &str, kind| GitRef {
            kind,
            name: name.to_owned(),
        };
        let refs = vec![
            make("main", RefKind::Local),
            make("v1.0", RefKind::Local),
            make("origin/main", RefKind::Remote),
            make("v1.0", RefKind::Tag),
            make("release/v2.0", RefKind::Tag),
            make("release/v2.1", RefKind::Tag),
        ];
        let ctx = RepoScope {
            multi_roots: false,
            sync_all: false,
            selected_root: None,
            selected_branch: Some("main".to_owned()),
            roots: Vec::new(),
            status: BTreeMap::new(),
        };
        let empty = BTreeSet::new();
        let empty_favs = BTreeSet::new();

        // When Show Tags is off, tags are hidden and excluded from exact search.
        let hidden = build_rows(
            "release/v2.0",
            &ctx,
            refs.clone(),
            &BranchListOptions {
                merging: false,
                annotated: false,
                show_actions: false,
                show_recent: false,
                show_tags: false,
                group_by_prefix: true,
                recent: &[],
                collapsed: &empty,
                favorites: &empty_favs,
            },
        );
        assert!(hidden.is_empty());

        // When Show Tags is on with Group by Prefix, Tags renders below Remote and groups slashed tags.
        let grouped = build_rows(
            "",
            &ctx,
            refs.clone(),
            &BranchListOptions {
                merging: false,
                annotated: false,
                show_actions: false,
                show_recent: false,
                show_tags: true,
                group_by_prefix: true,
                recent: &[],
                collapsed: &empty,
                favorites: &empty_favs,
            },
        );
        let last_remote_idx = grouped
            .iter()
            .rposition(|e| e.choice.section() == Some("vcs.remotes"))
            .unwrap();
        let first_tag_idx = grouped
            .iter()
            .position(|e| e.choice.section() == Some("vcs.tags"))
            .unwrap();
        assert!(first_tag_idx > last_remote_idx);
        assert!(grouped.iter().any(|e| {
            e.choice
                == Choice::Group(PrefixGroup {
                    kind: RefKind::Tag,
                    path: "release".to_owned(),
                    segment: "release".to_owned(),
                    depth: 0,
                    collapsed: false,
                })
        }));
        assert!(grouped.iter().any(|e| {
            e.choice == Choice::Branch(make("release/v2.0", RefKind::Tag)) && e.depth == 1
        }));

        // Same short name `v1.0` keeps distinct Local and Tag rows, icons, selection preservation, and actions.
        let tag_ref = make("v1.0", RefKind::Tag);
        let local_ref = make("v1.0", RefKind::Local);
        assert_eq!(
            Choice::Branch(tag_ref.clone()).icon(),
            (Lucide::Tag, Tone::Neutral)
        );
        assert_eq!(Choice::Branch(tag_ref.clone()).section(), Some("vcs.tags"));
        assert_ne!(
            resolve_preserved_index(&grouped, &Choice::Branch(tag_ref.clone())),
            resolve_preserved_index(&grouped, &Choice::Branch(local_ref.clone()))
        );

        let dispatched_tag = std::cell::RefCell::new(Vec::new());
        Choice::Branch(tag_ref.clone()).run(|op| dispatched_tag.borrow_mut().push(op));
        assert_eq!(
            *dispatched_tag.borrow(),
            vec![Operation::Workflow(vcs::Workflow::Checkout {
                id: "refs/tags/v1.0".to_owned(),
            })]
        );

        let dispatched_local = std::cell::RefCell::new(Vec::new());
        Choice::Branch(local_ref.clone()).run(|op| dispatched_local.borrow_mut().push(op));
        assert_eq!(
            *dispatched_local.borrow(),
            vec![Operation::SwitchBranch {
                name: "v1.0".to_owned(),
            }]
        );

        // Tag submenu excludes branch-only CheckoutAndRebase/Update/Rename and uses Tag checkout/delete/push.
        let scope = branch_scope(&tag_ref, &ctx);
        let kinds = submenu_kinds(&tag_ref, &scope);
        assert!(!kinds.contains(&SubmenuActionKind::CheckoutAndRebase));
        assert!(!kinds.contains(&SubmenuActionKind::Update));
        assert!(!kinds.contains(&SubmenuActionKind::Rename));
        assert!(kinds.contains(&SubmenuActionKind::Checkout));
        assert!(kinds.contains(&SubmenuActionKind::PushTag));
        assert!(kinds.contains(&SubmenuActionKind::DeleteTag));

        let tag_sub_ops = std::cell::RefCell::new(Vec::new());
        run_submenu_item(
            SubmenuActionKind::Checkout,
            &tag_ref,
            Some("main".to_owned()),
            |op| tag_sub_ops.borrow_mut().push(op),
        );
        run_submenu_item(
            SubmenuActionKind::RebaseCurrentOnto,
            &tag_ref,
            Some("main".to_owned()),
            |op| tag_sub_ops.borrow_mut().push(op),
        );
        run_submenu_item(
            SubmenuActionKind::MergeIntoCurrent,
            &tag_ref,
            Some("main".to_owned()),
            |op| tag_sub_ops.borrow_mut().push(op),
        );
        run_submenu_item(
            SubmenuActionKind::DeleteTag,
            &tag_ref,
            Some("main".to_owned()),
            |op| tag_sub_ops.borrow_mut().push(op),
        );
        assert_eq!(
            *tag_sub_ops.borrow(),
            vec![
                Operation::Workflow(vcs::Workflow::Checkout {
                    id: "refs/tags/v1.0".to_owned(),
                }),
                Operation::Workflow(vcs::Workflow::Rebase {
                    base: "refs/tags/v1.0".to_owned(),
                    steps: None,
                }),
                Operation::Workflow(vcs::Workflow::MergeRef {
                    source: "refs/tags/v1.0".to_owned(),
                    target: "main".to_owned(),
                }),
                Operation::Workflow(vcs::Workflow::DeleteTag {
                    name: "v1.0".to_owned(),
                }),
            ]
        );

        // Unfiltered flat layout places Tags below Remote as flat rows cleanly.
        let flat = build_rows(
            "",
            &ctx,
            refs,
            &BranchListOptions {
                merging: false,
                annotated: false,
                show_actions: false,
                show_recent: false,
                show_tags: true,
                group_by_prefix: false,
                recent: &[],
                collapsed: &empty,
                favorites: &empty_favs,
            },
        );
        assert!(flat.iter().any(|e| {
            e.choice == Choice::Branch(make("release/v2.0", RefKind::Tag)) && e.depth == 0
        }));
        text("tag-rows-ok")
    }

    #[test]
    fn tags_section_builds_below_remote_groups_by_prefix_and_disambiguates_same_named_branch()
    -> Result<(), String> {
        let config = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<TagRowsProbe>());
        let mut app = nsh_testing::Headless::start(config).expect("tag rows probe");
        app.wait_for("tag-rows-ok")
    }

    #[test]
    fn show_tags_toggle_filters_navigates_and_disambiguates_same_named_branch_across_themes()
    -> Result<(), String> {
        use nsh_core::Checked;
        use nsh_core::platform::{ColorScheme, Idiom, Os};

        for scheme in [ColorScheme::Light, ColorScheme::Dark] {
            let root = std::env::temp_dir().join(format!(
                "open-deveco-branch-307-tags-{}-{scheme:?}",
                std::process::id()
            ));
            let prefs = std::sync::Arc::new(std::sync::Mutex::new(
                open_deveco_core::IdePreferences::default(),
            ));
            let mut repos = BTreeMap::new();
            repos.insert(
                root.clone(),
                LiveRepoState {
                    branch: "main".to_owned(),
                    refs: vec![
                        GitRef {
                            name: "main".into(),
                            kind: RefKind::Local,
                        },
                        GitRef {
                            name: "v1.0".into(),
                            kind: RefKind::Local,
                        },
                        GitRef {
                            name: "origin/main".into(),
                            kind: RefKind::Remote,
                        },
                        GitRef {
                            name: "v1.0".into(),
                            kind: RefKind::Tag,
                        },
                        GitRef {
                            name: "release/v2.0".into(),
                            kind: RefKind::Tag,
                        },
                    ],
                },
            );
            let vcs_state = std::sync::Arc::new(std::sync::Mutex::new(StatefulVcsData {
                repos,
                fail_switches_for: BTreeSet::new(),
                ops: Vec::new(),
                ..Default::default()
            }));

            let original = crate::services::app_services();
            let _restore = RestoreBranchServices(original.clone());
            crate::services::set_app_services(open_deveco_core::AppServices {
                project: std::sync::Arc::new(StatefulBranchProject::new(
                    prefs.clone(),
                    vcs_state.clone(),
                )),
                ..original
            });

            let mut config =
                nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<RecentBranchHarness>());
            config.environment.os = Os::MacOs;
            config.environment.idiom = Idiom::Desktop;
            config.environment.color_scheme = scheme;
            config.viewport = nsh_engine::Size::new(px(960.), px(720.));
            let mut app = nsh_testing::Headless::start(config).expect("show tags menu");

            // Show Tags defaults to false: Tags section is hidden and tag-only query finds nothing.
            assert!(!prefs.lock().unwrap().branch_show_tags);
            app.wait_for("id:toolbar.branch")?;
            app.press("id:toolbar.branch")?;
            app.wait_for("id:branch-search")?;
            app.wait_for("Current")?;
            assert!(!app.screen().texts().contains(&"Tags"));

            app.type_text("id:branch-search", "release/v2.0")?;
            app.wait_for("No matching branches or actions")?;
            for _ in 0..12 {
                app.press_key("backspace")?;
            }
            app.wait_for("origin/main")?;

            // Select Local branch `v1.0` (row 10), then enable Settings -> Show Tags: persists and preserves selection.
            let local_idle_bg = app
                .screen()
                .view_style("id:branch-item-10")?
                .unwrap()
                .background_color;
            for _ in 0..10 {
                app.press_key("down")?;
            }
            let local_selected_bg = app
                .screen()
                .view_style("id:branch-item-10")?
                .unwrap()
                .background_color;
            assert_ne!(local_selected_bg, local_idle_bg);

            app.press("id:branch.settings")?;
            app.wait_for("id:branch.show_tags")?;
            assert_eq!(
                app.screen()
                    .accessibility_state("id:branch.show_tags")?
                    .checked,
                Some(Checked::False)
            );
            app.press("id:branch.show_tags")?;
            app.wait_for_gone("id:branch.show_tags", Duration::from_secs(1))?;
            assert!(prefs.lock().unwrap().branch_show_tags);
            app.wait_for("Tags")?;
            app.wait_for("release")?;
            assert_eq!(
                app.screen()
                    .view_style("id:branch-item-10")?
                    .unwrap()
                    .background_color,
                local_selected_bg
            );

            // Search `v1.0`: shows distinct Local (item 0) and Tags (item 1) rows.
            app.type_text("id:branch-search", "v1.0")?;
            app.wait_for("Tags")?;
            app.wait_for_gone("id:branch-item-2", Duration::from_secs(1))?;
            let local_v1_y = app
                .screen()
                .layout("id:branch-item-0")?
                .ok_or_else(|| "missing local v1.0 row".to_owned())?
                .bounds
                .origin
                .y;
            let tag_v1_y = app
                .screen()
                .layout("id:branch-item-1")?
                .ok_or_else(|| "missing tag v1.0 row".to_owned())?
                .bounds
                .origin
                .y;
            assert!(local_v1_y < tag_v1_y);

            // Move selection from Local `v1.0` (0) to Tag `v1.0` (1): highlights ONLY Tag row.
            let tag_idle_bg = app
                .screen()
                .view_style("id:branch-item-1")?
                .unwrap()
                .background_color;
            app.press_key("down")?;
            let tag_selected_bg = app
                .screen()
                .view_style("id:branch-item-1")?
                .unwrap()
                .background_color;
            assert_ne!(tag_selected_bg, tag_idle_bg);
            assert_eq!(
                app.screen()
                    .view_style("id:branch-item-0")?
                    .unwrap()
                    .background_color,
                tag_idle_bg
            );

            // Open Tag `v1.0` submenu via Right and cancel Escape without mutating HEAD; then verify Delete Tag confirmation + Esc cancel.
            app.press_key("right")?;
            app.wait_for("id:branch-submenu")?;
            app.wait_for("Checkout Revision…")?;
            app.wait_for("New Branch from 'v1.0'…")?;
            app.wait_for("Push Tag")?;
            app.wait_for("Delete Tag")?;
            app.press_key("escape")?;
            app.wait_for_gone("id:branch-submenu", Duration::from_secs(1))?;
            assert!(vcs_state.lock().unwrap().ops.is_empty());

            app.press_key("right")?;
            app.wait_for("id:branch-submenu")?;
            app.press_key("up")?;
            app.press_key("enter")?;
            app.wait_for("id:branch-delete-confirm")?;
            app.wait_for(
                "Delete tag 'v1.0'? This removes the tag reference from the local repository.",
            )?;
            app.press_key("escape")?;
            app.wait_for_gone("id:branch-delete-confirm", Duration::from_secs(1))?;
            assert!(
                vcs_state.lock().unwrap().repos[&root]
                    .refs
                    .iter()
                    .any(|r| r.kind == RefKind::Tag && r.name == "v1.0")
            );

            // Press Enter on Tag `v1.0`: dispatches detached tag checkout, never SwitchBranch/Track, and never pollutes Recent.
            app.press_key("return")?;
            app.wait_for_gone("id:branch.popup", Duration::from_secs(1))?;
            app.wait_for("HEAD (detached)")?;
            {
                let ops = &vcs_state.lock().unwrap().ops;
                assert!(ops.iter().any(|(_, op)| op == "Checkout:refs/tags/v1.0"));
                assert!(
                    !ops.iter()
                        .any(|(_, op)| op.starts_with("Switch:") || op.starts_with("Track:"))
                );
            }

            // Reopen popup: Recent is still absent, prefixed tag `release/v2.0` is searchable, and disabling Show Tags hides it again.
            app.press("id:toolbar.branch")?;
            app.wait_for("id:branch-search")?;
            app.wait_for("Tags")?;
            assert!(!app.screen().texts().contains(&"Recent"));
            app.type_text("id:branch-search", "release/v2.0")?;
            app.wait_for("release/v2.0")?;

            app.press("id:branch.settings")?;
            app.wait_for("id:branch.show_tags")?;
            assert_eq!(
                app.screen()
                    .accessibility_state("id:branch.show_tags")?
                    .checked,
                Some(Checked::True)
            );
            app.press("id:branch.show_tags")?;
            app.wait_for_gone("id:branch.show_tags", Duration::from_secs(1))?;
            assert!(!prefs.lock().unwrap().branch_show_tags);
            app.wait_for("No matching branches or actions")?;
            assert!(!app.screen().texts().contains(&"Tags"));

            // Escape closes cleanly without altering detached HEAD.
            app.press_key("escape")?;
            app.wait_for_gone("id:branch.popup", Duration::from_secs(1))?;
            assert_eq!(
                vcs_state.lock().unwrap().repos[&root].branch,
                "HEAD (detached)"
            );
        }
        Ok(())
    }

    #[component]
    fn FavoriteRowsProbe() -> impl IntoElement {
        use nsh_core::canvas::ViewPaint;

        crate::projects::test_scope();
        let drawing = nsh_core::svg::drawing(FILLED_STAR_SVG).expect("valid filled star svg");
        assert!(
            drawing
                .view_paints
                .iter()
                .any(|(_, paint)| matches!(paint, ViewPaint::FillCurrentColor))
        );

        let make = |name: &str, kind| GitRef {
            kind,
            name: name.to_owned(),
        };
        let refs = vec![
            make("main", RefKind::Local),
            make("alpha", RefKind::Local),
            make("feature/a", RefKind::Local),
            make("feature/b", RefKind::Local),
            make("origin/main", RefKind::Local),
            make("origin/main", RefKind::Remote),
            make("origin/release/v2", RefKind::Remote),
            make("v1.0", RefKind::Tag),
        ];
        let ctx = RepoScope {
            multi_roots: false,
            sync_all: false,
            selected_root: None,
            selected_branch: Some("main".to_owned()),
            roots: Vec::new(),
            status: BTreeMap::new(),
        };
        let recent = vec!["alpha".to_owned(), "feature/b".to_owned()];
        let empty = BTreeSet::new();
        let mut favorites = BTreeSet::from([
            "refs/heads/feature/b".to_owned(),
            "refs/heads/origin/main".to_owned(),
        ]);

        // Grouped mode: starred Recent and Local branches sort first cleanly; Remote origin/main stays unstarred!
        let grouped = build_rows(
            "",
            &ctx,
            refs.clone(),
            &BranchListOptions {
                merging: false,
                annotated: false,
                show_actions: false,
                show_recent: true,
                show_tags: true,
                group_by_prefix: true,
                recent: &recent,
                collapsed: &empty,
                favorites: &favorites,
            },
        );
        let choices_only: Vec<&Choice> = grouped.iter().map(|e| &e.choice).collect();
        let recent_rows: Vec<&GitRef> = grouped
            .iter()
            .filter_map(|e| match &e.choice {
                Choice::Recent(r) => Some(r),
                _ => None,
            })
            .collect();
        assert_eq!(
            recent_rows,
            vec![
                &make("feature/b", RefKind::Local),
                &make("alpha", RefKind::Local)
            ]
        );
        let first_local_idx = grouped
            .iter()
            .position(|e| e.choice.section() == Some("vcs.local"))
            .unwrap();
        assert_eq!(
            choices_only[first_local_idx..first_local_idx + 4],
            [
                &Choice::Branch(make("feature/b", RefKind::Local)),
                &Choice::Branch(make("origin/main", RefKind::Local)),
                &Choice::Group(PrefixGroup {
                    kind: RefKind::Local,
                    path: "feature".into(),
                    segment: "feature".into(),
                    depth: 0,
                    collapsed: false,
                }),
                &Choice::Branch(make("feature/a", RefKind::Local)),
            ]
        );
        let first_remote_idx = grouped
            .iter()
            .position(|e| e.choice.section() == Some("vcs.remotes"))
            .unwrap();
        assert_eq!(
            choices_only[first_remote_idx],
            &Choice::Group(PrefixGroup {
                kind: RefKind::Remote,
                path: "origin".into(),
                segment: "origin".into(),
                depth: 0,
                collapsed: false,
            })
        );

        // Starring Remote origin/release/v2 floats ONLY that remote ref above Remote prefix groups; Tags never star.
        favorites.insert("refs/remotes/origin/release/v2".to_owned());
        favorites.insert("refs/tags/v1.0".to_owned());
        let remote_fav_grouped = build_rows(
            "",
            &ctx,
            refs.clone(),
            &BranchListOptions {
                merging: false,
                annotated: false,
                show_actions: false,
                show_recent: false,
                show_tags: true,
                group_by_prefix: true,
                recent: &[],
                collapsed: &empty,
                favorites: &favorites,
            },
        );
        let remote_first = remote_fav_grouped
            .iter()
            .position(|e| e.choice.section() == Some("vcs.remotes"))
            .unwrap();
        assert_eq!(
            remote_fav_grouped[remote_first].choice,
            Choice::Branch(make("origin/release/v2", RefKind::Remote))
        );
        assert_eq!(remote_fav_grouped[remote_first].depth, 0);

        // Flat mode: favorited Local and Remote branches sort first within each section.
        let flat = build_rows(
            "",
            &ctx,
            refs,
            &BranchListOptions {
                merging: false,
                annotated: false,
                show_actions: false,
                show_recent: true,
                show_tags: true,
                group_by_prefix: false,
                recent: &recent,
                collapsed: &empty,
                favorites: &favorites,
            },
        );
        let local_flat: Vec<&GitRef> = flat
            .iter()
            .filter_map(|e| match &e.choice {
                Choice::Branch(r) if r.kind == RefKind::Local => Some(r),
                _ => None,
            })
            .collect();
        assert_eq!(
            local_flat,
            vec![
                &make("feature/b", RefKind::Local),
                &make("origin/main", RefKind::Local),
                &make("main", RefKind::Local),
                &make("alpha", RefKind::Local),
                &make("feature/a", RefKind::Local),
            ]
        );
        let remote_flat: Vec<&GitRef> = flat
            .iter()
            .filter_map(|e| match &e.choice {
                Choice::Branch(r) if r.kind == RefKind::Remote => Some(r),
                _ => None,
            })
            .collect();
        assert_eq!(
            remote_flat,
            vec![
                &make("origin/release/v2", RefKind::Remote),
                &make("origin/main", RefKind::Remote),
            ]
        );
        text("favorite-rows-ok")
    }

    #[test]
    fn favorite_branches_sort_first_within_section_isolate_local_remote_and_render_filled_star_svg()
    -> Result<(), String> {
        let config =
            nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<FavoriteRowsProbe>());
        let mut app = nsh_testing::Headless::start(config).expect("favorite rows probe");
        app.wait_for("favorite-rows-ok")
    }

    #[test]
    fn branch_star_toggles_favorites_without_checkout_persists_per_repo_and_handles_keyboard_across_themes()
    -> Result<(), String> {
        use nsh_core::platform::{ColorScheme, Idiom, Os};

        for scheme in [ColorScheme::Light, ColorScheme::Dark] {
            let base = std::env::temp_dir().join(format!(
                "open-deveco-branch-308-{}-{scheme:?}",
                std::process::id()
            ));
            let repo_a = base.join("app");
            let repo_b = base.join("lib");
            let prefs =
                std::sync::Arc::new(std::sync::Mutex::new(open_deveco_core::IdePreferences {
                    branch_show_tags: true,
                    ..Default::default()
                }));
            let mut repos = BTreeMap::new();
            repos.insert(
                repo_a.clone(),
                LiveRepoState {
                    branch: "main".to_owned(),
                    refs: vec![
                        GitRef {
                            name: "main".into(),
                            kind: RefKind::Local,
                        },
                        GitRef {
                            name: "alpha".into(),
                            kind: RefKind::Local,
                        },
                        GitRef {
                            name: "origin/main".into(),
                            kind: RefKind::Local,
                        },
                        GitRef {
                            name: "zeta/star-me".into(),
                            kind: RefKind::Local,
                        },
                        GitRef {
                            name: "zeta/other".into(),
                            kind: RefKind::Local,
                        },
                        GitRef {
                            name: "origin/main".into(),
                            kind: RefKind::Remote,
                        },
                        GitRef {
                            name: "v1.0".into(),
                            kind: RefKind::Tag,
                        },
                    ],
                },
            );
            repos.insert(
                repo_b.clone(),
                LiveRepoState {
                    branch: "main".to_owned(),
                    refs: vec![
                        GitRef {
                            name: "main".into(),
                            kind: RefKind::Local,
                        },
                        GitRef {
                            name: "only-b".into(),
                            kind: RefKind::Local,
                        },
                        GitRef {
                            name: "origin/main".into(),
                            kind: RefKind::Remote,
                        },
                    ],
                },
            );
            let vcs_state = std::sync::Arc::new(std::sync::Mutex::new(StatefulVcsData {
                repos,
                ..Default::default()
            }));

            let original = crate::services::app_services();
            let _restore = RestoreBranchServices(original.clone());
            crate::services::set_app_services(open_deveco_core::AppServices {
                project: std::sync::Arc::new(StatefulBranchProject::new(
                    prefs.clone(),
                    vcs_state.clone(),
                )),
                ..original.clone()
            });

            let mut config =
                nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<RecentBranchHarness>());
            config.environment.os = Os::MacOs;
            config.environment.idiom = Idiom::Desktop;
            config.environment.color_scheme = scheme;
            config.viewport = nsh_engine::Size::new(px(960.), px(720.));
            let mut app = nsh_testing::Headless::start(config).expect("branch star workspace");

            app.wait_for("id:toolbar.branch")?;
            app.press("id:toolbar.branch")?;
            app.wait_for("id:branch-search")?;
            app.wait_for("zeta/star-me")?;
            app.wait_for("v1.0")?;

            // Prefix folders (`origin` at 9, `zeta` at 11) and Tags (`v1.0` at 18) have NO star hotzone.
            assert!(app.screen().layout("id:branch-star-9")?.is_none());
            assert!(app.screen().layout("id:branch-star-10")?.is_some());
            assert!(app.screen().layout("id:branch-star-11")?.is_none());
            assert!(app.screen().layout("id:branch-star-13")?.is_some());
            assert!(app.screen().layout("id:branch-star-17")?.is_some());
            assert!(app.screen().layout("id:branch-star-18")?.is_none());
            assert!(!app.screen().selected("id:branch-star-13")?);

            // Click star hotzone on non-current `zeta/star-me`: stars without checkout/closing popup, moves first in Local!
            let row0_bg = app
                .screen()
                .view_style("id:branch-item-0")?
                .unwrap()
                .background_color;
            let row1_bg = app
                .screen()
                .view_style("id:branch-item-1")?
                .unwrap()
                .background_color;
            app.press("id:branch-star-13")?;
            assert!(app.screen().layout("id:branch.popup")?.is_some());
            assert!(app.screen().layout("id:branch-submenu")?.is_none());
            assert!(vcs_state.lock().unwrap().ops.is_empty());
            assert_eq!(vcs_state.lock().unwrap().repos[&repo_a].branch, "main");
            assert!(app.screen().selected("id:branch-star-9")?);
            assert!(
                app.screen()
                    .layout("label:Remove from Favorites")?
                    .is_some()
            );
            assert_eq!(
                app.screen()
                    .view_style("id:branch-item-9")?
                    .unwrap()
                    .background_color,
                row0_bg
            );
            assert_ne!(
                app.screen()
                    .view_style("id:branch-item-10")?
                    .unwrap()
                    .background_color,
                row0_bg
            );
            assert_eq!(
                app.screen()
                    .view_style("id:branch-item-10")?
                    .unwrap()
                    .background_color,
                row1_bg
            );
            let scroll_bounds = app
                .screen()
                .layout("id:branch.list-scroll")?
                .ok_or_else(|| "missing branch list scroll".to_owned())?
                .bounds;
            let starred_bounds = app
                .screen()
                .layout("id:branch-item-9")?
                .ok_or_else(|| "missing promoted starred row".to_owned())?
                .bounds;
            assert!(starred_bounds.origin.y >= scroll_bounds.origin.y);
            assert!(
                starred_bounds.origin.y + starred_bounds.size.height
                    <= scroll_bounds.origin.y + scroll_bounds.size.height
            );

            // Starring Local `origin/main` (row 11) keeps Remote `origin/main` (row 16 after folder 15) unstarred.
            app.press("id:branch-star-11")?;
            assert!(app.screen().selected("id:branch-star-9")?);
            assert!(!app.screen().selected("id:branch-star-16")?);
            app.press("id:branch-star-16")?;
            assert!(app.screen().selected("id:branch-star-15")?);

            // Keyboard `space` on empty query steps `up` to `alpha` (row 14 -> moves to 9), without checkout or closing!
            app.press_key("up")?;
            app.press_key("space")?;
            assert!(app.screen().layout("id:branch.popup")?.is_some());
            assert!(vcs_state.lock().unwrap().ops.is_empty());
            assert!(app.screen().selected("id:branch-star-9")?);

            // Keyboard `shift+space` while filtering unstars `zeta/star-me` without closing or checking out!
            app.type_text("id:branch-search", "zeta/star-me")?;
            app.wait_for_gone("id:branch-item-1", Duration::from_secs(1))?;
            assert!(app.screen().selected("id:branch-star-0")?);
            app.press_key("shift+space")?;
            app.wait_for("zeta")?;
            assert!(app.screen().layout("id:branch-star-0")?.is_none());
            assert!(!app.screen().selected("id:branch-star-1")?);
            assert!(app.screen().layout("id:branch.popup")?.is_some());
            assert!(vcs_state.lock().unwrap().ops.is_empty());
            app.clear("id:branch-search")?;
            app.wait_for("alpha")?;

            // Escape closes cleanly without checkout AND returns keyboard focus to `id:toolbar.branch` (Enter reopens!).
            app.press_key("escape")?;
            app.wait_for_gone("id:branch.popup", Duration::from_secs(1))?;
            assert_eq!(vcs_state.lock().unwrap().repos[&repo_a].branch, "main");
            app.press_key("return")?;
            app.wait_for("id:branch-search")?;
            app.wait_for("alpha")?;
            assert!(app.screen().selected("id:branch-star-9")?);
            assert!(app.screen().selected("id:branch-star-10")?);
            assert!(app.screen().selected("id:branch-star-15")?);

            // Simulate full workspace reload (new Headless window + reset store) against persisted favorites!
            drop(app);
            let mut reload_cfg =
                nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<RecentBranchHarness>());
            reload_cfg.environment.os = Os::MacOs;
            reload_cfg.environment.idiom = Idiom::Desktop;
            reload_cfg.environment.color_scheme = scheme;
            reload_cfg.viewport = nsh_engine::Size::new(px(960.), px(720.));
            let mut app =
                nsh_testing::Headless::start(reload_cfg).expect("reloaded branch star workspace");
            app.wait_for("id:toolbar.branch")?;
            app.press("id:toolbar.branch")?;
            app.wait_for("id:branch-search")?;
            app.wait_for("alpha")?;
            assert!(app.screen().selected("id:branch-star-9")?);
            assert!(app.screen().selected("id:branch-star-10")?);
            assert!(app.screen().selected("id:branch-star-15")?);

            // Multi-repo isolation: switch to `lib` -> no stars leaked from `app`; star `only-b` in `lib` (row 10 -> moves to 9).
            app.type_text("id:branch-search", "zzz-none")?;
            app.wait_for_gone("id:branch-item-0", Duration::from_secs(1))?;
            let lib_entry = format!("{} · main · Staged 0", repo_b.display());
            app.press("app")?;
            app.wait_for(&lib_entry)?;
            app.press(&lib_entry)?;
            app.clear("id:branch-search")?;
            app.wait_for("only-b")?;
            assert!(!app.screen().selected("id:branch-star-9")?);
            assert!(!app.screen().selected("id:branch-star-10")?);
            assert!(app.screen().layout("id:branch-star-11")?.is_none());
            assert!(!app.screen().selected("id:branch-star-12")?);
            app.press("id:branch-star-10")?;
            assert!(app.screen().selected("id:branch-star-9")?);

            // Switch back to `app`: `app`'s stars (`alpha`, `origin/main` local, `origin/main` remote) remain untouched.
            app.type_text("id:branch-search", "zzz-none")?;
            app.wait_for_gone("id:branch-item-0", Duration::from_secs(1))?;
            let app_entry = format!("{} · main · Staged 0", repo_a.display());
            app.press("lib")?;
            app.wait_for(&app_entry)?;
            app.press(&app_entry)?;
            app.clear("id:branch-search")?;
            app.wait_for("alpha")?;
            assert!(app.screen().selected("id:branch-star-9")?);
            assert!(app.screen().selected("id:branch-star-10")?);
            assert!(app.screen().selected("id:branch-star-15")?);

            // Deleting starred `alpha` (`branch-item-9`) cleans up its persisted favorite entry.
            app.press("id:branch-submenu-9")?;
            app.wait_for("id:branch-submenu")?;
            app.press_key("up")?;
            app.press_key("enter")?;
            app.wait_for("id:branch-delete-confirm")?;
            app.press("id:branch-delete-confirm-btn")?;
            app.wait_for_gone("id:branch.popup", Duration::from_secs(1))?;

            let norm_a = open_deveco_core::path::normalize_workspace_path(&repo_a);
            let norm_b = open_deveco_core::path::normalize_workspace_path(&repo_b);
            let guard = vcs_state.lock().unwrap();
            assert_eq!(
                guard.favorites.get(&norm_a),
                Some(&vec![
                    "refs/heads/origin/main".to_owned(),
                    "refs/remotes/origin/main".to_owned(),
                ])
            );
            assert_eq!(
                guard.favorites.get(&norm_b),
                Some(&vec!["refs/heads/only-b".to_owned()])
            );
        }
        Ok(())
    }

    #[component]
    fn DirtyCheckoutWorkspaceHarness() -> impl IntoElement {
        untracked(|| {
            crate::projects::test_scope();
            crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
            crate::theme::apply_ide_theme();
            crate::plugins::initialize();
            let folders = crate::services::app_services()
                .project
                .git_roots(&[])
                .unwrap_or_default();
            crate::store::open_here(folders);
            store::git::watch();
            store::git::refresh();
            crate::store::seed_dirty_project_file("entry/src/main/ets/Index.ets");
        });
        let room = computed(|| 1000.0_f32);
        view()
            .size_full()
            .flex_col()
            .child(
                view()
                    .w_full()
                    .flex_row()
                    .items_center()
                    .child(branch_menu(room)),
            )
            .child(when(workflows::visible, || {
                crate::modals::dismiss_on_escape(workflows::close);
                dynamic(workflows::dialog)
            }))
    }

    #[test]
    fn checkout_tag_or_revision_menu_validation_retry_cancel_tag_commit_and_dirty_guard_across_themes()
    -> Result<(), String> {
        use nsh_core::platform::{ColorScheme, Idiom, Os};

        for scheme in [ColorScheme::Light, ColorScheme::Dark] {
            let root = std::env::temp_dir().join(format!(
                "open-deveco-branch-309-checkout-{}-{scheme:?}",
                std::process::id()
            ));
            let prefs = std::sync::Arc::new(std::sync::Mutex::new(
                open_deveco_core::IdePreferences::default(),
            ));
            let mut repos = BTreeMap::new();
            repos.insert(
                root.clone(),
                LiveRepoState {
                    branch: "main".to_owned(),
                    refs: vec![
                        GitRef {
                            name: "main".into(),
                            kind: RefKind::Local,
                        },
                        GitRef {
                            name: "v1.0".into(),
                            kind: RefKind::Local,
                        },
                        GitRef {
                            name: "v1.0".into(),
                            kind: RefKind::Tag,
                        },
                    ],
                },
            );
            let mut revisions = BTreeMap::new();
            revisions.insert(
                "a1b2c3d".to_owned(),
                (
                    "a1b2c3d".to_owned(),
                    "a1b2c3d4e5f60718293a4b5c6d7e8f9012345678".to_owned(),
                ),
            );
            revisions.insert(
                "v1.0".to_owned(),
                (
                    "tag1111".to_owned(),
                    "tag1111222233334444555566667777888899990000".to_owned(),
                ),
            );
            let vcs_state = std::sync::Arc::new(std::sync::Mutex::new(StatefulVcsData {
                repos,
                two_phase_checkout: true,
                revisions,
                ..Default::default()
            }));
            let original = crate::services::app_services();
            let _restore = RestoreBranchServices(original.clone());
            crate::services::set_app_services(open_deveco_core::AppServices {
                project: std::sync::Arc::new(StatefulBranchProject::new(prefs, vcs_state.clone())),
                ..original
            });

            let mut config =
                nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<RecentBranchHarness>());
            config.environment.os = Os::MacOs;
            config.environment.idiom = Idiom::Desktop;
            config.environment.color_scheme = scheme;
            config.viewport = nsh_engine::Size::new(px(960.), px(720.));
            let mut app =
                nsh_testing::Headless::start(config).expect("checkout tag or revision workspace");

            // 1. Entry sits immediately below Create branch (`vcs.create`) and opens via keyboard + Escape cancels cleanly.
            app.wait_for("id:toolbar.branch")?;
            app.press("id:toolbar.branch")?;
            app.wait_for("id:branch-search")?;
            app.wait_for("Create branch")?;
            app.wait_for("Checkout Tag or Revision…")?;
            let create_y = app
                .screen()
                .layout("id:branch-item-3 >> text:Create branch")?
                .ok_or_else(|| "missing Create branch action".to_owned())?
                .bounds
                .origin
                .y;
            let checkout_y = app
                .screen()
                .layout("id:branch-item-4 >> text:Checkout Tag or Revision…")?
                .ok_or_else(|| "missing Checkout Tag or Revision… action".to_owned())?
                .bounds
                .origin
                .y;
            let pull_y = app
                .screen()
                .layout("id:branch-item-5")?
                .ok_or_else(|| "missing action row below checkout".to_owned())?
                .bounds
                .origin
                .y;
            assert!(create_y < checkout_y);
            assert!(checkout_y < pull_y);

            for _ in 0..4 {
                app.press_key("down")?;
            }
            app.press_key("return")?;
            app.wait_for_gone("id:branch.popup", Duration::from_secs(1))?;
            app.wait_for("id:git.form.vcs.revision")?;
            app.wait_for("id:git.checkout.detached_warning")?;
            app.wait_for("Detached HEAD state")?;
            assert_eq!(
                app.screen().input_text("id:git.form.vcs.revision")?,
                Some("")
            );
            assert!(!app.screen().enabled("id:git.form.submit")?);

            app.type_text("id:git.form.vcs.revision", "draft-rev")?;
            assert!(app.screen().enabled("id:git.form.submit")?);
            app.press_key("escape")?;
            app.wait_for_gone("id:git.form.vcs.revision", Duration::from_secs(1))?;
            assert!(vcs_state.lock().unwrap().ops.is_empty());
            assert_eq!(vcs_state.lock().unwrap().repos[&root].branch, "main");

            // 2. Search action -> invalid revision keeps dialog open with inline error, edit & retry, Back & Cancel preserve HEAD.
            app.press("id:toolbar.branch")?;
            app.wait_for("id:branch-search")?;
            app.type_text("id:branch-search", "checkout")?;
            app.wait_for("Checkout Tag or Revision…")?;
            app.press_key("return")?;
            app.wait_for("id:git.form.vcs.revision")?;

            app.type_text("id:git.form.vcs.revision", "no-such-rev")?;
            app.press_key("return")?;
            app.wait_for("id:git.form.error")?;
            app.wait_for("text:invalid input: fatal: Needed a single revision")?;
            assert_eq!(
                app.screen().input_text("id:git.form.vcs.revision")?,
                Some("no-such-rev")
            );
            assert_eq!(vcs_state.lock().unwrap().repos[&root].branch, "main");

            app.clear("id:git.form.vcs.revision")?;
            app.wait_for_gone("id:git.form.error", Duration::from_secs(1))?;
            app.type_text("id:git.form.vcs.revision", "a1b2c3d")?;
            app.press_key("return")?;
            app.wait_for("id:git.checkout.preview_detail")?;
            app.wait_for("Detached HEAD state")?;
            app.wait_for("Confirm operation")?;

            app.press("id:git.form.back")?;
            app.wait_for("id:git.form.vcs.revision")?;
            assert_eq!(
                app.screen().input_text("id:git.form.vcs.revision")?,
                Some("a1b2c3d")
            );
            app.press("id:git.form.submit")?;
            app.wait_for("id:git.form.confirm")?;
            app.press("id:git.form.cancel")?;
            app.wait_for_gone("id:git.form.confirm", Duration::from_secs(1))?;
            assert_eq!(vcs_state.lock().unwrap().repos[&root].branch, "main");
            assert!(
                !vcs_state
                    .lock()
                    .unwrap()
                    .ops
                    .iter()
                    .any(|(_, op)| op.starts_with("Checkout:"))
            );

            // 3. Valid commit SHA checkout -> keyboard confirm detaches HEAD and refreshes toolbar branch label.
            app.press("id:toolbar.branch")?;
            app.wait_for("id:branch-search")?;
            app.type_text("id:branch-search", "checkout")?;
            app.press_key("return")?;
            app.wait_for("id:git.form.vcs.revision")?;
            app.type_text("id:git.form.vcs.revision", "a1b2c3d")?;
            app.press_key("return")?;
            app.wait_for("id:git.form.confirm")?;
            app.press_key("return")?;
            app.wait_for_gone("id:git.form.confirm", Duration::from_secs(1))?;
            app.wait_for("HEAD (a1b2c3d)")?;
            assert_eq!(
                vcs_state.lock().unwrap().repos[&root].branch,
                "HEAD (a1b2c3d)"
            );
            assert!(
                vcs_state
                    .lock()
                    .unwrap()
                    .ops
                    .iter()
                    .any(|(_, op)| op == "Checkout:a1b2c3d")
            );

            // 4. Valid tag checkout disambiguates refs/tags/v1.0 from local branch v1.0 cleanly.
            app.press("id:toolbar.branch")?;
            app.wait_for("id:branch-search")?;
            app.type_text("id:branch-search", "checkout")?;
            app.press_key("return")?;
            app.wait_for("Enter Branch or Tag")?;
            app.press("Enter Branch or Tag")?;
            app.wait_for("refs/tags/v1.0")?;
            app.press("refs/tags/v1.0")?;
            assert_eq!(
                app.screen().input_text("id:git.form.vcs.revision")?,
                Some("refs/tags/v1.0")
            );
            app.press("id:git.form.submit")?;
            app.wait_for("id:git.checkout.preview_detail")?;
            app.press("id:git.form.confirm")?;
            app.wait_for_gone("id:git.form.confirm", Duration::from_secs(1))?;
            app.wait_for("HEAD (tag1111)")?;
            assert_eq!(
                vcs_state.lock().unwrap().repos[&root].branch,
                "HEAD (tag1111)"
            );
            assert!(
                vcs_state
                    .lock()
                    .unwrap()
                    .ops
                    .iter()
                    .any(|(_, op)| op == "Checkout:refs/tags/v1.0")
            );

            // 5. Dirty working tree keeps dialog open with actionable error without changing HEAD.
            vcs_state.lock().unwrap().dirty_worktree = true;
            app.press("id:toolbar.branch")?;
            app.wait_for("id:branch-search")?;
            app.type_text("id:branch-search", "checkout")?;
            app.press_key("return")?;
            app.wait_for("id:git.form.vcs.revision")?;
            app.type_text("id:git.form.vcs.revision", "v1.0")?;
            app.press_key("return")?;
            app.wait_for("id:git.form.error")?;
            app.wait_for("text:invalid input: Commit or stash local changes first")?;
            assert_eq!(
                app.screen().input_text("id:git.form.vcs.revision")?,
                Some("v1.0")
            );
            app.press_key("escape")?;
            app.wait_for_gone("id:git.form.vcs.revision", Duration::from_secs(1))?;
            assert_eq!(
                vcs_state.lock().unwrap().repos[&root].branch,
                "HEAD (tag1111)"
            );

            // 6. Unsaved dirty editor buffer blocks checkout before invoking git_vcs and keeps draft & HEAD intact.
            drop(app);
            vcs_state.lock().unwrap().dirty_worktree = false;
            vcs_state.lock().unwrap().ops.clear();
            let mut dirty_cfg = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<
                DirtyCheckoutWorkspaceHarness,
            >());
            dirty_cfg.environment.os = Os::MacOs;
            dirty_cfg.environment.idiom = Idiom::Desktop;
            dirty_cfg.environment.color_scheme = scheme;
            dirty_cfg.viewport = nsh_engine::Size::new(px(960.), px(720.));
            let mut dirty_app =
                nsh_testing::Headless::start(dirty_cfg).expect("dirty checkout buffer guard");
            dirty_app.wait_for("id:toolbar.branch")?;
            dirty_app.press("id:toolbar.branch")?;
            dirty_app.wait_for("id:branch-search")?;
            dirty_app.type_text("id:branch-search", "checkout")?;
            dirty_app.press_key("return")?;
            dirty_app.wait_for("id:git.form.vcs.revision")?;
            dirty_app.type_text("id:git.form.vcs.revision", "a1b2c3d")?;
            dirty_app.press_key("return")?;
            dirty_app.wait_for("id:git.form.error")?;
            dirty_app.wait_for("Save the affected files before continuing.")?;
            assert_eq!(
                dirty_app.screen().input_text("id:git.form.vcs.revision")?,
                Some("a1b2c3d")
            );
            assert!(
                !vcs_state
                    .lock()
                    .unwrap()
                    .ops
                    .iter()
                    .any(|(_, op)| op.contains("Checkout"))
            );
            dirty_app.press_key("escape")?;
            dirty_app.wait_for_gone("id:git.form.vcs.revision", Duration::from_secs(1))?;
            assert_eq!(
                vcs_state.lock().unwrap().repos[&root].branch,
                "HEAD (tag1111)"
            );
        }
        Ok(())
    }

    #[test]
    fn search_bar_fetch_button_tracks_remote_state_and_preserves_query() -> Result<(), String> {
        let local_only = [GitRef {
            kind: RefKind::Local,
            name: "main".into(),
        }];
        let with_remote = [
            GitRef {
                kind: RefKind::Local,
                name: "main".into(),
            },
            GitRef {
                kind: RefKind::Remote,
                name: "origin/main".into(),
            },
        ];
        assert!(!can_fetch_from_refs(false, false, &with_remote));
        assert!(!can_fetch_from_refs(true, false, &local_only));
        assert!(!can_fetch_from_refs(true, true, &with_remote));
        assert!(can_fetch_from_refs(true, false, &with_remote));

        #[component]
        fn FetchButtonHarness() -> impl IntoElement {
            let shown = signal(true);
            untracked(|| {
                crate::projects::test_scope();
                crate::theme::apply_ide_theme();
                crate::i18n::init_i18n(crate::LanguageOption::En);
            });
            list(
                shown,
                || {
                    vec![GitRef {
                        kind: RefKind::Local,
                        name: "main".into(),
                    }]
                },
                |_| {},
            )
        }

        let mut app = nsh_testing::Headless::start(nsh_engine::EngineConfig::new(
            nsh_testing::windowed_root::<FetchButtonHarness>(),
        ))
        .unwrap();
        app.wait_for("id:branch-search")?;
        app.wait_for("id:branch-fetch")?;
        assert!(!app.screen().enabled("id:branch-fetch")?);
        app.type_text("id:branch-search", "main")?;
        app.wait_for("id:branch-fetch")?;
        assert!(!app.screen().enabled("id:branch-fetch")?);
        assert_eq!(app.screen().input_text("id:branch-search")?, Some("main"));
        Ok(())
    }
}
