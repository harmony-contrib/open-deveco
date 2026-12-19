//! Background worktree and editor snapshots. Every lane coalesces requests
//! and drops late answers after a document or project switch.
use super::{requests::Query, *};
use nsh_base::editor::{
    EditorDecoration, EditorGutterMark, EditorGutterPlacement, EditorPosition, EditorRange,
};
use open_deveco_core::plugin::{
    ChangeKind,
    vcs::{GitEditorInfo, Operation, Progress, Query as GitQuery, Request, Response, Snapshot},
};
use std::collections::BTreeMap;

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
    primary: GitEditorInfo,
    split: GitEditorInfo,
}

pub(crate) fn show() {
    state().update(|s| {
        s.active_left_tab = LeftToolTab::Git;
        s.open_left();
    });
}

pub(crate) fn refresh() {
    crate::projects::local::<Refresh>().update(|r| r.0 += 1);
}

pub(crate) fn show_log() {
    state().update(|s| {
        s.active_bottom_tab = BottomTab::Git;
        s.show_bottom_panel = true;
    });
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
    state().with(|s| {
        crate::projects::local::<Tree>()
            .with(|t| t.colors.get(&s.files.get(index)?.full_path).copied())
    })
}

pub(crate) fn reset() {
    Query::GitRoots.cancel();
    Query::GitStatus.cancel();
    crate::projects::local::<Roots>().set(Default::default());
    crate::projects::local::<Tree>().set(Default::default());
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
        state().update(|s| s.git_branch = None);
        crate::plugins::vcs::reset_repository(Some(&next.selected));
    }
    if crate::projects::local::<Roots>().with_untracked(|r| *r != next) {
        crate::projects::local::<Roots>().set(next);
    }
    if changed && selected().is_some() {
        if show_left_sidebar() && active_left_tab() == LeftToolTab::Git {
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
                    return Err("workspace changed".into());
                }
                let branches = read(&source, Operation::References)?;
                let Response::Snapshot(Snapshot::Progress(progress)) =
                    read(&source, Operation::Query(GitQuery::Progress))?
                else {
                    return Err("Unexpected Git operation state".into());
                };
                let mut colors = BTreeMap::new();
                for base in &repos {
                    if ticket.cancelled() {
                        return Err("workspace changed".into());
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
                    if let Response::Status { changes, .. } = response {
                        for change in changes {
                            colors.insert(base.join(&change.path), change.status);
                        }
                    }
                }
                Ok((status, branches, progress, colors))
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
                    )) => {
                        let Response::Status { branch, .. } = &status else {
                            unreachable!()
                        };
                        if git_branch().as_ref() != Some(branch) {
                            state().update(|s| s.git_branch = Some(branch.clone()));
                        }
                        crate::projects::local::<Tree>().set(Tree {
                            refs: items,
                            progress,
                            colors,
                        });
                        crate::plugins::vcs::live_status(Ok(status));
                        crate::plugins::vcs::graph::refresh_if_open();
                    }
                    Err(e) => {
                        crate::projects::local::<Tree>().set(Tree::default());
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
        let index = if split {
            split_file_index()
        } else {
            active_file_index()
        }?;
        let file = plugin_file(index)?;
        let text = file.content.filter(|text| text.len() <= 1024 * 1024)?;
        let annotate = !split && crate::projects::local::<Overlay>().with(|o| o.annotated);
        let revision = crate::projects::local::<Refresh>().with(|r| r.0);
        let (root, path) = locate(&file.full_path)?;
        Some((root, path, text, annotate, revision))
    });
    effect(move || {
        let value = doc.get();
        untracked(|| {
            query.cancel();
            let publish = move |data| {
                crate::projects::local::<Overlay>().update(|o| {
                    if split {
                        o.split = data
                    } else {
                        o.primary = data
                    }
                })
            };
            publish(GitEditorInfo::default());
            let Some((root, path, text, annotate, _)) = value else {
                return;
            };
            let project = app_services().project;
            query.schedule(
                move |_, _| {
                    project
                        .git_line_changes(&root, &path.replace('\\', "/"), &text, annotate)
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

pub(crate) fn toggle_annotation() {
    crate::projects::local::<Overlay>().update(|o| o.annotated = !o.annotated);
}

pub(crate) fn annotation() -> String {
    let (line, _) = cursor_position();
    crate::projects::local::<Overlay>().with(|o| {
        let Some(row) = o.primary.annotations.get(line as usize) else {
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

fn marks(data: &GitEditorInfo) -> Vec<EditorDecoration> {
    data.changes
        .iter()
        .map(|change| {
            let mut gutter = EditorGutterMark::default();
            gutter.class = Some(
                if change.added == 0 {
                    gutter.placement = EditorGutterPlacement::Before;
                    "bg-red-500"
                } else if change.removed == 0 {
                    "bg-green-500"
                } else {
                    "bg-blue-500"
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
            mark.gutter = Some(gutter);
            mark
        })
        .collect()
}

pub(crate) fn decorations(split: bool) -> Vec<EditorDecoration> {
    crate::projects::local::<Overlay>().with(|o| marks(if split { &o.split } else { &o.primary }))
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
