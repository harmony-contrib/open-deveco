//! Background worktree and editor snapshots. Every lane coalesces requests
//! and drops late answers after a document or project switch.
use super::{requests::Query, *};
use nsh_base::editor::{
    EditorDecoration, EditorOverviewRulerLane, EditorOverviewRulerMark, EditorPosition, EditorRange,
};
use open_deveco_core::plugin::{
    ChangeKind, VcsChange,
    vcs::{
        GitEditorInfo, GitRef, Operation, Progress, Query as GitQuery, RefKind, Request, Response,
        Snapshot,
    },
};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

#[derive(Default, Clone)]
struct Tree {
    colors: BTreeMap<PathBuf, ChangeKind>,
    refs: Vec<open_deveco_core::plugin::vcs::GitRef>,
    progress: Option<Progress>,
}
#[derive(Default, Clone)]
struct Refresh(u64);

#[derive(Default, Clone)]
struct Overlay {
    annotated: bool,
    primary: Arc<GitEditorInfo>,
    split: Arc<GitEditorInfo>,
}

const MAX_RECENT_BRANCHES: usize = 5;

#[derive(Default, Clone)]
struct RecentBranches(BTreeMap<PathBuf, Vec<String>>);

#[derive(Default, Clone)]
struct FavoriteBranches(BTreeMap<PathBuf, BTreeSet<String>>);

#[derive(Default, Clone)]
struct FavoriteRevision(u64);

fn favorite_repo_key(root: &std::path::Path) -> PathBuf {
    if root.as_os_str().is_empty() {
        PathBuf::new()
    } else {
        open_deveco_core::path::normalize_workspace_path(root)
    }
}

fn valid_recent_branch_name(name: &str) -> bool {
    !name.is_empty() && name != "HEAD" && !name.starts_with("HEAD (")
}

pub(crate) fn show() {
    state().update(|s| s.open_tool(LeftToolTab::Git));
}

pub(crate) fn refresh() {
    crate::projects::local::<Refresh>().update(|r| r.0 += 1);
}

pub(crate) fn show_log() {
    state().update(|s| s.open_tool(BottomTab::Git));
}

/// Branch and staged count from the existing per-root status sweep.
/// A missing record means the repository could not be read.
#[derive(Clone, Default)]
struct RepositoryStatus(BTreeMap<PathBuf, (String, usize)>);

pub(crate) fn repository_status() -> BTreeMap<PathBuf, (String, usize)> {
    crate::projects::local::<RepositoryStatus>().with(|s| s.0.clone())
}

// Keep the repository picker independent of file color updates. Rebuilding
// the whole Commit panel on every poll would drop the message field focus.
fn publish_status(next: BTreeMap<PathBuf, (String, usize)>) {
    let status = crate::projects::local::<RepositoryStatus>();
    if status.with_untracked(|s| s.0 != next) {
        status.set(RepositoryStatus(next));
    }
}

pub(crate) fn merging() -> bool {
    progress() == Some(Progress::Merging)
}

pub(crate) fn progress() -> Option<Progress> {
    crate::projects::local::<Tree>().with(|t| t.progress)
}

pub(crate) fn branches() -> Vec<String> {
    references()
        .into_iter()
        .filter(|r| r.kind == open_deveco_core::plugin::vcs::RefKind::Local)
        .map(|r| r.name)
        .collect()
}

pub(crate) fn references() -> Vec<open_deveco_core::plugin::vcs::GitRef> {
    crate::projects::local::<Tree>().with(|t| t.refs.clone())
}

#[derive(Default, Clone, PartialEq, Eq)]
pub(crate) struct Roots {
    pub repos: Vec<PathBuf>,
    pub plain: Vec<PathBuf>,
    pub selected: PathBuf,
    pub error: Option<String>,
    pub ready: bool,
}

fn owning(roots: &[PathBuf], file: &std::path::Path) -> Option<PathBuf> {
    roots
        .iter()
        .filter(|r| file.starts_with(r))
        .max_by_key(|r| r.components().count())
        .cloned()
}

pub(crate) fn roots() -> Roots {
    crate::projects::local::<Roots>().get()
}
pub(crate) fn selected() -> Option<PathBuf> {
    crate::projects::local::<Roots>()
        .with(|r| r.repos.contains(&r.selected).then(|| r.selected.clone()))
}
pub(crate) fn root() -> PathBuf {
    selected().unwrap_or_else(current_project_root)
}
pub(crate) fn locate(path: &std::path::Path) -> Option<(PathBuf, String)> {
    let base = crate::projects::local::<Roots>().with(|r| owning(&r.repos, path))?;
    let relative = open_deveco_core::path::to_posix_rel_path(&base, path)?;
    Some((base, relative))
}

pub(crate) fn status(index: usize) -> Option<ChangeKind> {
    state().with(|s| path_status(&s.files.get(index)?.full_path))
}

pub(crate) fn path_status(path: &std::path::Path) -> Option<ChangeKind> {
    crate::projects::local::<Tree>().with(|t| t.colors.get(path).copied())
}

// Do this once on the status worker, never scan all changes for a visible row.
fn record_change(
    colors: &mut BTreeMap<PathBuf, ChangeKind>,
    root: &std::path::Path,
    change: &VcsChange,
) {
    let mut record = |relative: &str, kind: ChangeKind| {
        if !open_deveco_core::plugin::vcs::valid_path(relative) {
            return;
        }
        let path = root.join(relative);
        for ancestor in path.ancestors() {
            colors
                .entry(ancestor.to_owned())
                .and_modify(|old| {
                    if kind == ChangeKind::Conflicted {
                        *old = kind;
                    } else if *old != kind && *old != ChangeKind::Conflicted {
                        *old = ChangeKind::Modified;
                    }
                })
                .or_insert(kind);
            if ancestor == root {
                break;
            }
        }
    };
    record(&change.path, change.status);
    if change.status == ChangeKind::Renamed
        && let Some(old) = &change.previous
    {
        record(old, ChangeKind::Deleted);
    }
}

pub(crate) fn reset() {
    Query::GitRoots.cancel();
    Query::GitStatus.cancel();
    crate::projects::local::<Roots>().set(Default::default());
    crate::projects::local::<Tree>().set(Default::default());
    crate::projects::local::<RecentBranches>().set(Default::default());
    crate::projects::local::<FavoriteBranches>().set(Default::default());
    crate::projects::local::<FavoriteRevision>().set(Default::default());
    publish_status(BTreeMap::new());
    crate::projects::local::<Overlay>().set(Default::default());
}

pub(crate) fn select(path: PathBuf) -> bool {
    let mut r = roots();
    if !r.repos.contains(&path) && !r.plain.contains(&path) {
        return false;
    }
    if path == r.selected {
        return true;
    }
    if crate::plugins::vcs::writing() {
        return false;
    }
    r.selected = path;
    install(r);
    true
}

fn install(next: Roots) {
    let changed = crate::projects::local::<Roots>().with_untracked(|p| {
        p.selected != next.selected
            || p.repos.contains(&p.selected) != next.repos.contains(&next.selected)
    });
    if changed {
        Query::GitStatus.cancel();
        crate::projects::local::<Tree>().set(Default::default());
        publish_status(BTreeMap::new());
        state().update(|s| s.git_branch = None);
        crate::plugins::vcs::reset_repository(Some(&next.selected));
    }
    if next.ready && next.error.is_none() && !next.repos.is_empty() {
        let should_prune = crate::projects::local::<RecentBranches>()
            .with_untracked(|state| state.0.keys().any(|root| !next.repos.contains(root)));
        if should_prune {
            crate::projects::local::<RecentBranches>()
                .update(|state| state.0.retain(|root, _| next.repos.contains(root)));
        }
        let valid_fav_keys: BTreeSet<PathBuf> =
            next.repos.iter().map(|r| favorite_repo_key(r)).collect();
        let should_prune_favs = crate::projects::local::<FavoriteBranches>()
            .with_untracked(|state| state.0.keys().any(|root| !valid_fav_keys.contains(root)));
        if should_prune_favs {
            crate::projects::local::<FavoriteBranches>()
                .update(|state| state.0.retain(|root, _| valid_fav_keys.contains(root)));
        }
    }
    if crate::projects::local::<Roots>().with_untracked(|r| *r != next) {
        crate::projects::local::<Roots>().set(next);
    }
    if changed && selected().is_some() {
        if LeftToolTab::Git.visible() {
            crate::plugins::vcs::open();
        }
        if crate::plugins::vcs::graph::visible() {
            crate::plugins::vcs::graph::open(None);
        }
    }
    refresh();
}

pub(crate) fn rescan() {
    let folders = workspace_folders();
    let project = app_services().project;
    let source = folders.clone();
    Query::GitRoots.schedule(
        move |_, _| project.git_roots(&source).map_err(|e| e.to_string()),
        move |answer| {
            if folders != workspace_folders() || current_screen() != AppScreen::Workspace {
                return;
            }
            let repos = match answer {
                Ok(roots) => roots,
                Err(error) => {
                    install(Roots {
                        error: Some(error),
                        ready: true,
                        ..Default::default()
                    });
                    return;
                }
            };
            let plain = folders
                .iter()
                .filter(|f| owning(&repos, f).is_none() && !repos.iter().any(|r| r.starts_with(f)))
                .cloned()
                .collect::<Vec<_>>();
            let previous = roots().selected;
            let selected = if repos.contains(&previous) || plain.contains(&previous) {
                previous
            } else {
                active_file_index()
                    .and_then(plugin_file)
                    .and_then(|f| owning(&repos, &f.full_path))
                    .or_else(|| folders.iter().find(|r| repos.contains(r)).cloned())
                    .or_else(|| repos.first().or_else(|| plain.first()).cloned())
                    .unwrap_or_default()
            };
            install(Roots {
                repos,
                plain,
                selected,
                error: None,
                ready: true,
            });
        },
    );
}

pub(crate) fn watch() {
    let folders = computed(workspace_folders);
    effect(move || {
        let _ = folders.get();
        untracked(rescan);
    });
    effect(move || {
        crate::projects::local::<Refresh>().with(|_| ());
        let Some(root) = selected() else {
            return;
        };
        let repos = roots().repos;
        let project = app_services().project;
        let source = root.clone();
        let (changed, invalid) = untracked(|| {
            (
                nsh_core::t!("failures.workspace_changed"),
                nsh_core::t!("failures.git_progress"),
            )
        });
        let favorite_revision =
            crate::projects::local::<FavoriteRevision>().with_untracked(|r| r.0);
        Query::GitStatus.schedule(
            move |_, ticket| {
                let read = |source: &std::path::Path, operation| {
                    project
                        .git_vcs(
                            source,
                            &Request {
                                provider: String::new(),
                                generation: 0,
                                operation,
                                git: None,
                                confirmation: None,
                            },
                        )
                        .map_err(|e| e.to_string())
                };
                let status = read(&source, Operation::Status)?;
                if ticket.cancelled() {
                    return Err(changed);
                }
                let branches = read(&source, Operation::References)?;
                let Response::Snapshot(Snapshot::Progress(progress)) =
                    read(&source, Operation::Query(GitQuery::Progress))?
                else {
                    return Err(invalid);
                };
                let mut favorites = BTreeMap::new();
                for base in std::iter::once(&source).chain(repos.iter()) {
                    if ticket.cancelled() {
                        return Err(changed);
                    }
                    let key = favorite_repo_key(base);
                    if favorites.contains_key(&key) {
                        continue;
                    }
                    if let Ok(loaded) = project.load_git_favorite_branches(base) {
                        let parsed: BTreeSet<String> = loaded
                            .into_iter()
                            .filter_map(|raw| {
                                GitRef::branch_from_canonical_name(&raw).map(|r| r.canonical_name())
                            })
                            .collect();
                        if !parsed.is_empty() {
                            favorites.insert(key, parsed);
                        }
                    }
                }
                let mut colors = BTreeMap::new();
                let mut repositories = BTreeMap::new();
                for base in &repos {
                    if ticket.cancelled() {
                        return Err(changed);
                    }
                    let other;
                    let response = if base == &source {
                        &status
                    } else {
                        other = match read(base, Operation::Status) {
                            Ok(data) => data,
                            Err(err) => {
                                log::warn!("Git status {}: {err}", base.display());
                                continue;
                            }
                        };
                        &other
                    };
                    if let Response::Status { changes, branch } = response {
                        repositories.insert(
                            base.clone(),
                            (branch.clone(), changes.iter().filter(|c| c.staged).count()),
                        );
                        for change in changes {
                            record_change(&mut colors, base, change);
                        }
                    }
                }
                Ok((status, branches, progress, colors, repositories, favorites))
            },
            move |answer| {
                if selected().as_ref() != Some(&root) || current_screen() != AppScreen::Workspace {
                    return;
                }
                match answer {
                    Ok((
                        status @ Response::Status { .. },
                        Response::References { items },
                        progress,
                        colors,
                        repositories,
                        favorites,
                    )) => {
                        let Response::Status { branch, .. } = &status else {
                            unreachable!()
                        };
                        if git_branch().as_ref() != Some(branch) {
                            state().update(|s| s.git_branch = Some(branch.clone()));
                        }
                        if crate::projects::local::<FavoriteRevision>().with_untracked(|r| r.0)
                            == favorite_revision
                        {
                            install_favorite_branches(favorites);
                        }
                        prune_recent_branches(&root, &items);
                        prune_favorite_branches(&root, &items);
                        crate::projects::local::<Tree>().set(Tree {
                            refs: items,
                            progress,
                            colors,
                        });
                        publish_status(repositories);
                        crate::plugins::vcs::live_status(Ok(status));
                        crate::plugins::vcs::graph::refresh_if_open();
                    }
                    Err(e) => {
                        crate::projects::local::<Tree>().set(Tree::default());
                        publish_status(BTreeMap::new());
                        crate::plugins::vcs::live_status(Err(e));
                    }
                    _ => log::warn!("Unexpected Git worktree response"),
                }
            },
        );
    });
    watch_editor(false);
    watch_editor(true);
}

fn watch_editor(split: bool) {
    let query = if split {
        Query::GitSplit
    } else {
        Query::GitPrimary
    };
    let doc = computed(move || {
        let index = pane_file_index(split)?;
        let file = plugin_file(index)?;
        let text = file.content.filter(|text| text.len() <= 1024 * 1024)?;
        let annotate = annotated();
        let options = crate::plugins::vcs::annotate::prefs().backend();
        let revision = crate::projects::local::<Refresh>().with(|r| r.0);
        let (root, path) = locate(&file.full_path)?;
        Some((root, path, text, annotate, options, revision))
    });
    effect(move || {
        let value = doc.get();
        untracked(|| {
            query.cancel();
            let publish = move |data| {
                crate::projects::local::<Overlay>().update(|o| {
                    if split {
                        o.split = Arc::new(data)
                    } else {
                        o.primary = Arc::new(data)
                    }
                })
            };
            publish(GitEditorInfo::default());
            let Some((root, path, text, annotate, options, _)) = value else {
                return;
            };
            let project = app_services().project;
            query.schedule(
                move |_, _| {
                    project
                        .git_editor_info(
                            &root,
                            &path.replace('\\', "/"),
                            &text,
                            annotate.then_some(&options),
                        )
                        .map_err(|e| e.to_string())
                },
                move |result| match result {
                    Ok(data) => publish(data),
                    Err(error) if annotate => set_status_custom(error),
                    Err(error) => log::debug!("Git gutter: {error}"),
                },
            );
        });
    });
}

pub(crate) fn annotated() -> bool {
    crate::projects::local::<Overlay>().with(|o| o.annotated)
}

pub(crate) fn show_search_actions() -> bool {
    super::settings::editor_pref(|prefs| prefs.branch_search_actions)
}

pub(crate) fn set_show_search_actions(show: bool) {
    super::settings::quick_preference(|prefs| prefs.branch_search_actions = show);
}

pub(crate) fn show_recent_branches() -> bool {
    super::settings::editor_pref(|prefs| prefs.branch_show_recent)
}

pub(crate) fn set_show_recent_branches(show: bool) {
    super::settings::quick_preference(|prefs| prefs.branch_show_recent = show);
}

pub(crate) fn show_tags() -> bool {
    super::settings::editor_pref(|prefs| prefs.branch_show_tags)
}

pub(crate) fn set_show_tags(show: bool) {
    super::settings::quick_preference(|prefs| prefs.branch_show_tags = show);
}

pub(crate) fn group_by_prefix() -> bool {
    super::settings::editor_pref(|prefs| prefs.branch_group_by_prefix)
}

pub(crate) fn set_group_by_prefix(grouped: bool) {
    super::settings::quick_preference(|prefs| prefs.branch_group_by_prefix = grouped);
}

pub(crate) fn current_branch_for(root: &std::path::Path) -> Option<String> {
    crate::projects::local::<RepositoryStatus>()
        .with_untracked(|status| status.0.get(root).map(|(branch, _)| branch.clone()))
        .filter(|branch| !branch.is_empty())
        .or_else(|| {
            (selected().as_deref() == Some(root))
                .then(git_branch)
                .flatten()
                .filter(|branch| !branch.is_empty())
        })
}

pub(crate) fn recent_branches() -> Vec<String> {
    selected()
        .map(|root| recent_branches_for(&root))
        .unwrap_or_default()
}

pub(crate) fn recent_branches_for(root: &std::path::Path) -> Vec<String> {
    let current = current_branch_for(root);
    crate::projects::local::<RecentBranches>().with(|recent| {
        recent
            .0
            .get(root)
            .map(|items| {
                items
                    .iter()
                    .filter(|name| current.as_deref() != Some(name.as_str()))
                    .take(MAX_RECENT_BRANCHES)
                    .cloned()
                    .collect()
            })
            .unwrap_or_default()
    })
}

pub(crate) fn record_branch_switch(
    root: &std::path::Path,
    previous: Option<&str>,
    target: Option<&str>,
) {
    let target = target
        .map(str::trim)
        .filter(|name| valid_recent_branch_name(name));
    let previous = previous
        .map(str::trim)
        .filter(|name| valid_recent_branch_name(name) && target != Some(*name));
    if target.is_none() && previous.is_none() {
        return;
    }
    crate::projects::local::<RecentBranches>().update(|recent| {
        let list = recent.0.entry(root.to_owned()).or_default();
        if let Some(next) = target {
            list.retain(|item| item != next);
        }
        if let Some(prev) = previous {
            list.retain(|item| item != prev);
            list.insert(0, prev.to_owned());
        }
        list.truncate(MAX_RECENT_BRANCHES);
        if list.is_empty() {
            recent.0.remove(root);
        }
    });
}

pub(crate) fn remove_recent_branch(root: &std::path::Path, name: &str) {
    crate::projects::local::<RecentBranches>().update(|recent| {
        if let Some(list) = recent.0.get_mut(root) {
            list.retain(|item| item != name);
            if list.is_empty() {
                recent.0.remove(root);
            }
        }
    });
}

pub(crate) fn rename_recent_branch(root: &std::path::Path, old_name: &str, new_name: &str) {
    if !valid_recent_branch_name(new_name) {
        remove_recent_branch(root, old_name);
        return;
    }
    crate::projects::local::<RecentBranches>().update(|recent| {
        if let Some(list) = recent.0.get_mut(root) {
            for item in list.iter_mut() {
                if item == old_name {
                    *item = new_name.to_owned();
                }
            }
            let mut seen = std::collections::BTreeSet::new();
            list.retain(|item| seen.insert(item.clone()));
        }
    });
}

pub(crate) fn prune_recent_branches(
    root: &std::path::Path,
    refs: &[open_deveco_core::plugin::vcs::GitRef],
) {
    let locals: std::collections::BTreeSet<&str> = refs
        .iter()
        .filter(|r| r.kind == open_deveco_core::plugin::vcs::RefKind::Local)
        .map(|r| r.name.as_str())
        .collect();
    let changed = crate::projects::local::<RecentBranches>().with_untracked(|recent| {
        recent
            .0
            .get(root)
            .is_some_and(|items| items.iter().any(|name| !locals.contains(name.as_str())))
    });
    if !changed {
        return;
    }
    crate::projects::local::<RecentBranches>().update(|recent| {
        if let Some(list) = recent.0.get_mut(root) {
            list.retain(|name| locals.contains(name.as_str()));
            if list.is_empty() {
                recent.0.remove(root);
            }
        }
    });
}

pub(crate) fn apply_branch_operation(
    root: &std::path::Path,
    operation: &Operation,
    previous: Option<&str>,
) {
    use open_deveco_core::plugin::vcs::{RefKind, Workflow};

    match operation {
        Operation::SwitchBranch { name } => {
            record_branch_switch(root, previous, Some(name));
        }
        Operation::Track { name } => {
            if let Some((_, local)) = name.split_once('/') {
                record_branch_switch(root, previous, Some(local));
            }
        }
        Operation::Workflow(Workflow::CreateBranchFrom {
            name,
            checkout: true,
            ..
        }) => {
            record_branch_switch(root, previous, Some(name));
        }
        Operation::Workflow(Workflow::CheckoutRebase { branch, .. }) => {
            let target = if selected().as_deref() == Some(root) {
                let refs = references();
                if refs
                    .iter()
                    .any(|r| r.kind == RefKind::Local && r.name == *branch)
                {
                    Some(branch.as_str())
                } else if refs
                    .iter()
                    .any(|r| r.kind == RefKind::Remote && r.name == *branch)
                {
                    branch.split_once('/').map(|(_, local)| local)
                } else {
                    Some(branch.as_str())
                }
            } else {
                Some(branch.as_str())
            };
            record_branch_switch(root, previous, target);
        }
        Operation::Workflow(Workflow::Checkout { id }) => {
            if !id.starts_with("refs/tags/") {
                record_branch_switch(root, previous, None);
            }
        }
        Operation::DeleteBranch { name }
        | Operation::Workflow(Workflow::ForceDeleteBranch { name }) => {
            remove_recent_branch(root, name);
            remove_favorite_branch(root, RefKind::Local, name);
        }
        Operation::Workflow(Workflow::DeleteRemoteBranch { remote, branch }) => {
            remove_favorite_branch(root, RefKind::Remote, &format!("{remote}/{branch}"));
        }
        Operation::Workflow(Workflow::RenameBranch { name, new_name }) => {
            rename_recent_branch(root, name, new_name);
            rename_favorite_branch(root, name, new_name);
        }
        _ => {}
    }
}

fn install_favorite_branches(next: BTreeMap<PathBuf, BTreeSet<String>>) {
    let signal = crate::projects::local::<FavoriteBranches>();
    if signal.with_untracked(|existing| existing.0 != next) {
        signal.set(FavoriteBranches(next));
    }
}

fn persist_favorite_branches(key: &std::path::Path, refs: &BTreeSet<String>) -> bool {
    if key.as_os_str().is_empty() {
        return true;
    }
    let items: Vec<String> = refs.iter().cloned().collect();
    match app_services()
        .project
        .save_git_favorite_branches(key, &items)
    {
        Ok(()) | Err(open_deveco_core::CoreError::NotImplemented(_)) => true,
        Err(err) => {
            log::warn!("Could not save favorite branches: {err}");
            super::notices::post(
                super::notices::Level::Error,
                err.to_string(),
                Some(super::notices::Action::Git),
            );
            false
        }
    }
}

fn commit_favorite_set(key: PathBuf, next: BTreeSet<String>) {
    crate::projects::local::<FavoriteBranches>().update(|favs| {
        if next.is_empty() {
            favs.0.remove(&key);
        } else {
            favs.0.insert(key, next);
        }
    });
    crate::projects::local::<FavoriteRevision>().update(|rev| rev.0 = rev.0.wrapping_add(1));
}

pub(crate) fn favorite_branches() -> BTreeSet<String> {
    favorite_branches_for(&selected().unwrap_or_default())
}

pub(crate) fn favorite_branches_for(root: &std::path::Path) -> BTreeSet<String> {
    let key = favorite_repo_key(root);
    crate::projects::local::<FavoriteBranches>()
        .with(|favs| favs.0.get(&key).cloned().unwrap_or_default())
}

#[cfg(test)]
pub(crate) fn is_favorite_branch(root: &std::path::Path, reference: &GitRef) -> bool {
    let Some(canonical) = reference.branch_canonical_name() else {
        return false;
    };
    let key = favorite_repo_key(root);
    crate::projects::local::<FavoriteBranches>()
        .with(|favs| favs.0.get(&key).is_some_and(|set| set.contains(&canonical)))
}

pub(crate) fn toggle_favorite_branch(root: &std::path::Path, reference: &GitRef) -> bool {
    let Some(canonical) = reference.branch_canonical_name() else {
        return false;
    };
    let key = favorite_repo_key(root);
    let mut next = crate::projects::local::<FavoriteBranches>()
        .with_untracked(|favs| favs.0.get(&key).cloned().unwrap_or_default());
    let favorited = if next.remove(&canonical) {
        false
    } else {
        next.insert(canonical);
        true
    };
    if !persist_favorite_branches(&key, &next) {
        return !favorited;
    }
    commit_favorite_set(key, next);
    favorited
}

pub(crate) fn remove_favorite_branch(root: &std::path::Path, kind: RefKind, name: &str) {
    let Some(canonical) = (GitRef {
        kind,
        name: name.to_owned(),
    })
    .branch_canonical_name() else {
        return;
    };
    let key = favorite_repo_key(root);
    let Some(mut next) = crate::projects::local::<FavoriteBranches>()
        .with_untracked(|favs| favs.0.get(&key).filter(|s| s.contains(&canonical)).cloned())
    else {
        return;
    };
    next.remove(&canonical);
    if persist_favorite_branches(&key, &next) {
        commit_favorite_set(key, next);
    }
}

pub(crate) fn rename_favorite_branch(root: &std::path::Path, old_name: &str, new_name: &str) {
    let old_canonical = format!("refs/heads/{old_name}");
    let key = favorite_repo_key(root);
    let Some(mut next) = crate::projects::local::<FavoriteBranches>().with_untracked(|favs| {
        favs.0
            .get(&key)
            .filter(|s| s.contains(&old_canonical))
            .cloned()
    }) else {
        return;
    };
    next.remove(&old_canonical);
    let new_canonical = format!("refs/heads/{new_name}");
    if let Some(valid) = GitRef::branch_from_canonical_name(&new_canonical) {
        next.insert(valid.canonical_name());
    }
    if persist_favorite_branches(&key, &next) {
        commit_favorite_set(key, next);
    }
}

pub(crate) fn prune_favorite_branches(root: &std::path::Path, refs: &[GitRef]) {
    let live: BTreeSet<String> = refs
        .iter()
        .filter_map(GitRef::branch_canonical_name)
        .collect();
    let key = favorite_repo_key(root);
    let Some(existing) = crate::projects::local::<FavoriteBranches>()
        .with_untracked(|favs| favs.0.get(&key).cloned())
    else {
        return;
    };
    let next: BTreeSet<String> = existing.intersection(&live).cloned().collect();
    if next.len() == existing.len() {
        return;
    }
    if persist_favorite_branches(&key, &next) {
        commit_favorite_set(key, next);
    }
}

pub(crate) fn toggle_annotation() {
    crate::projects::local::<Overlay>().update(|o| o.annotated = !o.annotated);
}

pub(crate) fn annotation() -> String {
    let (line, _) = cursor_position();
    crate::projects::local::<Overlay>().with(|o| {
        let pane = if split_focused() {
            &o.split
        } else {
            &o.primary
        };
        let Some(row) = pane.annotations.get(line as usize) else {
            return String::new();
        };
        if row.commit.bytes().all(|c| c == b'0') {
            return nsh_core::t!("vcs.uncommitted");
        }
        format!(
            "{} · {} · {}",
            row.author,
            row.commit.chars().take(8).collect::<String>(),
            row.summary
        )
    })
}

pub(crate) fn editor_info(split: impl Into<GroupId>) -> Arc<GitEditorInfo> {
    let split = !split.into().is_primary();
    crate::projects::local::<Overlay>().with(|o| {
        if split {
            o.split.clone()
        } else {
            o.primary.clone()
        }
    })
}

pub(crate) fn decorations(split: impl Into<GroupId>) -> Vec<EditorDecoration> {
    // Interactive bars are drawn by the pane, separately from breakpoints.
    // Use the editor's ruler for folding, wrapping and scroll geometry.
    editor_info(split)
        .changes
        .iter()
        .map(|change| {
            let mut ruler = EditorOverviewRulerMark::default();
            ruler.lane = EditorOverviewRulerLane::Left;
            ruler.class = Some(
                match (change.added, change.removed) {
                    (0, _) => "bg-red-500",
                    (_, 0) => "bg-green-500",
                    _ => "bg-blue-500",
                }
                .into(),
            );
            let start = change.start;
            let end = start + change.added.saturating_sub(1);
            let mut mark = EditorDecoration::default();
            mark.range = EditorRange::new(
                EditorPosition::new(start, 0),
                EditorPosition::new(end, u32::from(start != end)),
            );
            mark.overview_ruler = Some(ruler);
            mark
        })
        .collect()
}

#[test]
fn innermost_repo_owns_each_file() {
    let roots = vec![
        PathBuf::from("one"),
        PathBuf::from("two"),
        PathBuf::from("one/sub"),
    ];
    assert_eq!(
        owning(&roots, std::path::Path::new("one/sub/a")),
        Some(roots[2].clone())
    );
    assert_eq!(
        owning(&roots, std::path::Path::new("two/a")),
        Some(roots[1].clone())
    );
    assert_eq!(
        owning(&roots, std::path::Path::new("one/submarine/a")),
        Some(roots[0].clone())
    );
    assert_eq!(owning(&roots, std::path::Path::new("plain/a")), None);
}

#[test]
fn changes_bubble_to_the_repo_root_with_conflicts_first_and_rename_sources_included() {
    let root = std::path::Path::new("workspace/repo");
    let mut colors = BTreeMap::new();
    let renamed = VcsChange {
        path: "src/main/entry.ets".into(),
        status: ChangeKind::Renamed,
        previous: Some("old/entry.ets".into()),
        staged: true,
        message: String::new(),
    };
    let add = |colors: &mut BTreeMap<_, _>, path: &str, status| {
        record_change(
            colors,
            root,
            &VcsChange {
                path: path.to_owned(),
                status,
                ..renamed.clone()
            },
        );
    };
    record_change(&mut colors, root, &renamed);
    assert_eq!(colors[&root.join("src/main")], ChangeKind::Renamed);
    assert_eq!(colors[&root.join("old")], ChangeKind::Deleted);
    assert_eq!(colors[root], ChangeKind::Modified);
    add(&mut colors, "src/other.cpp", ChangeKind::Conflicted);
    add(&mut colors, "src/test/new.rs", ChangeKind::Untracked);
    add(&mut colors, "../outside", ChangeKind::Added);
    assert_eq!(colors[&root.join("src")], ChangeKind::Conflicted);
    assert_eq!(colors[&root.join("src/test")], ChangeKind::Untracked);
    assert_eq!(colors[root], ChangeKind::Conflicted);
    assert!(colors.keys().all(|path| path.starts_with(root)));
    assert!(!colors.contains_key(&root.join("../outside")));
}

#[cfg(test)]
pub(crate) fn seed_editor_info(split: impl Into<GroupId>, info: GitEditorInfo) {
    let split = !split.into().is_primary();
    crate::projects::local::<Overlay>().update(|overlay| {
        if split {
            overlay.split = Arc::new(info);
        } else {
            overlay.primary = Arc::new(info);
        }
    });
}

#[cfg(test)]
pub(crate) fn seed_status(path: impl Into<PathBuf>, kind: ChangeKind) {
    crate::projects::local::<Tree>().update(|tree| {
        tree.colors.insert(path.into(), kind);
    });
}

#[cfg(test)]
pub(crate) fn seed_annotated(on: bool) {
    crate::projects::local::<Overlay>().update(|overlay| overlay.annotated = on);
}

#[cfg(test)]
mod tests;
