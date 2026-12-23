//! Expandable Stashes and Shelves tab. Each saved change lists its files in
//! a directory tree so individual files can be inspected, applied or
//! unshelved without touching the rest of the entry.
use super::*;
use crate::controls::{icon_button, lucide_icon, secondary_button};
use crate::icons::Lucide;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{LazyLock, Mutex};

#[derive(Clone, Default)]
struct UiState {
    expanded: BTreeSet<(bool, String)>,
    collapsed_dirs: BTreeSet<(bool, String, String)>,
    files: BTreeMap<(bool, String), Vec<VcsChange>>,
    loading: BTreeSet<(bool, String)>,
    errors: BTreeMap<(bool, String), String>,
    selected: BTreeSet<(bool, String, String)>,
}

fn ui() -> Signal<UiState> {
    crate::projects::local::<UiState>()
}

pub(super) fn reset() {
    ui().set(UiState::default());
}

fn toggle_expanded(shelf: bool, id: &str) {
    let key = (shelf, id.to_owned());
    let opened = !ui().with(|state| state.expanded.contains(&key));
    ui().update(|state| {
        if state.expanded.remove(&key) {
            state
                .selected
                .retain(|(owner_shelf, owner_id, _)| !(*owner_shelf == shelf && owner_id == id));
        } else {
            state.expanded.insert(key);
        }
    });
    if opened {
        load(
            store::git::selected().unwrap_or_default(),
            shelf,
            id.to_owned(),
        );
    }
}

fn toggle_collapsed(shelf: bool, id: &str, directory: &str) {
    let key = (shelf, id.to_owned(), directory.to_owned());
    ui().update(|state| {
        if !state.collapsed_dirs.remove(&key) {
            state.collapsed_dirs.insert(key);
        }
    });
}

fn toggle_selected(shelf: bool, id: &str, path: &str) {
    let key = (shelf, id.to_owned(), path.to_owned());
    ui().update(|state| {
        if !state.selected.remove(&key) {
            state.selected.insert(key);
        }
    });
}

fn selected_paths(shelf: bool, id: &str) -> Vec<String> {
    ui().with(|state| {
        state
            .selected
            .iter()
            .filter(|(owner_shelf, owner_id, _)| *owner_shelf == shelf && owner_id == id)
            .map(|(_, _, path)| path.clone())
            .collect()
    })
}

static LOADING: LazyLock<Mutex<BTreeSet<(bool, String)>>> =
    LazyLock::new(|| Mutex::new(BTreeSet::new()));

fn load(root: PathBuf, shelf: bool, id: String) {
    let key = (shelf, id.clone());
    let signal = ui();
    let settled = signal.with_untracked(|state| {
        state.loading.contains(&key)
            || state.files.contains_key(&key)
            || state.errors.contains_key(&key)
    });
    if settled {
        return;
    }
    if !LOADING
        .lock()
        .map(|mut loading| loading.insert(key.clone()))
        .unwrap_or(false)
    {
        return;
    }
    let project = app_services().project;
    crate::plugins::app_owner().run(move || {
        spawn(async move {
            signal.update(|state| {
                state.loading.insert(key.clone());
            });
            let answer = blocking(move || {
                project
                    .git_vcs(
                        &root,
                        &Request {
                            provider: String::new(),
                            generation: 0,
                            git: None,
                            confirmation: None,
                            operation: Operation::Query(Query::SavedFiles {
                                shelf,
                                id: id.clone(),
                            }),
                        },
                    )
                    .map_err(|error| error.to_string())
            })
            .await;
            let result = match answer {
                Ok(Ok(Response::CommitFiles { files })) => Ok(files),
                Ok(Ok(_)) => Err(nsh_core::t!("failures.git_expired").to_string()),
                Ok(Err(error)) => Err(error),
                Err(error) => Err(error.to_string()),
            };
            signal.update(|state| {
                state.loading.remove(&key);
                match result {
                    Ok(files) => {
                        state.errors.remove(&key);
                        state.files.insert(key.clone(), files);
                    }
                    Err(error) => {
                        state.files.remove(&key);
                        state.errors.insert(key.clone(), error);
                    }
                }
            });
            if let Ok(mut loading) = LOADING.lock() {
                loading.remove(&key);
            }
        });
    });
}

#[derive(Default)]
struct Folder {
    dirs: BTreeMap<String, Folder>,
    files: Vec<(usize, String)>,
}

impl Folder {
    fn insert(&mut self, index: usize, path: &str) {
        let mut node = self;
        let mut parts = path.split('/').peekable();
        while let Some(name) = parts.next() {
            if parts.peek().is_none() {
                node.files.push((index, name.to_owned()));
                break;
            }
            node = node.dirs.entry(name.to_owned()).or_default();
        }
    }

    fn rows(
        &self,
        rows: &mut Vec<(String, String, usize, bool, Option<usize>)>,
        prefix: &str,
        depth: usize,
        collapsed: &BTreeSet<String>,
    ) {
        for (name, folder) in &self.dirs {
            let path = if prefix.is_empty() {
                name.clone()
            } else {
                format!("{prefix}/{name}")
            };
            rows.push((path.clone(), name.clone(), depth, true, None));
            if !collapsed.contains(&path) {
                folder.rows(rows, &path, depth + 1, collapsed);
            }
        }
        for (index, name) in &self.files {
            let path = if prefix.is_empty() {
                name.clone()
            } else {
                format!("{prefix}/{name}")
            };
            rows.push((path, name.clone(), depth, false, Some(*index)));
        }
    }
}

fn file_list(
    shelf: bool,
    id: String,
    files: &[VcsChange],
    collapsed: BTreeSet<String>,
) -> AnyElement {
    let mut folder = Folder::default();
    for (index, file) in files.iter().enumerate() {
        folder.insert(index, &file.path);
    }
    let mut rows = Vec::new();
    folder.rows(&mut rows, "", 0, &collapsed);
    let selected = selected_paths(shelf, &id);
    let mut list = view().w_full().flex_col();
    for (path, name, depth, is_dir, index) in rows {
        if is_dir {
            let dir_path = path.clone();
            let owner = id.clone();
            let folded = collapsed.contains(&path);
            list = list.child(
                view()
                    .test_id(&format!("saved-dir-{owner}-{path}"))
                    .w_full()
                    .h(px(22.))
                    .pl(px(18. + depth.min(8) as f32 * 12.))
                    .pr_1()
                    .flex_row()
                    .items_center()
                    .gap_1()
                    .rounded(px(4.))
                    .hover(|style| style.bg(|| theme().accent))
                    .on_press(move |_: &PressEvent| {
                        toggle_collapsed(shelf, &owner, &dir_path);
                    })
                    .child(lucide_icon(
                        if folded {
                            Lucide::ChevronRight
                        } else {
                            Lucide::ChevronDown
                        },
                        12.,
                        || color(theme().muted_foreground),
                    ))
                    .child(lucide_icon(
                        if folded {
                            Lucide::Folder
                        } else {
                            Lucide::FolderOpen
                        },
                        13.,
                        || color(theme().muted_foreground),
                    ))
                    .child(
                        text(SharedString::from(name))
                            .truncate()
                            .min_w(px(0.))
                            .text_size(px(12.))
                            .text_color(|| color(theme().foreground)),
                    ),
            );
            continue;
        }
        let Some(index) = index else {
            continue;
        };
        let Some(file) = files.get(index) else {
            continue;
        };
        let path = file.path.clone();
        let checked = selected.iter().any(|chosen| chosen == &path);
        let check_id = id.clone();
        let check_path = path.clone();
        let diff_id = id.clone();
        let diff_path = path.clone();
        let checkbox = view()
            .role(AccessibilityRole::Checkbox)
            .label(tr("vcs.select_file"))
            .focusable(false)
            .test_id(&format!("saved-select-{id}-{path}"))
            .accessibility_state(move || AccessibilityState {
                checked: Some(if checked {
                    nsh_core::Checked::True
                } else {
                    nsh_core::Checked::False
                }),
                ..Default::default()
            })
            .w(px(18.))
            .h(px(18.))
            .flex_shrink_0()
            .items_center()
            .justify_center()
            .on_press(move |_: &PressEvent| {
                toggle_selected(shelf, &check_id, &check_path);
            })
            .child(lucide_icon(
                if checked {
                    Lucide::SquareCheck
                } else {
                    Lucide::Square
                },
                13.,
                move || {
                    color(if checked {
                        theme().ring
                    } else {
                        theme().muted_foreground
                    })
                },
            ));
        let diff_button = icon_button(
            Lucide::GitCompare,
            tr("vcs.show_diff"),
            || false,
            move || {
                run(Operation::Query(Query::SavedFileDiff {
                    shelf,
                    id: diff_id.clone(),
                    path: diff_path.clone(),
                }));
            },
        )
        .test_id(&format!("saved-diff-{id}-{path}"))
        .tooltip(crate::controls::hint_tooltip(tr("vcs.show_diff")));
        let icon_name = name.clone();
        list = list.child(
            view()
                .test_id(&format!("saved-file-{id}-{path}"))
                .w_full()
                .h(px(22.))
                .pl(px(18. + depth.min(8) as f32 * 12.))
                .pr_1()
                .flex_row()
                .items_center()
                .gap_1()
                .rounded(px(4.))
                .hover(|style| style.bg(|| theme().accent))
                .child(checkbox)
                .child(crate::plugins::file_icon(
                    move || SharedString::from(icon_name.clone()),
                    None,
                    None,
                ))
                .child(
                    text(SharedString::from(name))
                        .flex_1()
                        .min_w(px(0.))
                        .truncate()
                        .text_size(px(12.))
                        .text_color(|| color(theme().foreground)),
                )
                .child(diff_button),
        );
    }
    let selected = selected_paths(shelf, &id);
    if selected.is_empty() {
        return list.into_element();
    }
    let mut actions = view().w_full().flex_row().flex_wrap().gap_1().pt_1();
    if shelf {
        let apply_paths = selected.clone();
        let apply_id = id.clone();
        actions = actions.child(
            secondary_button(tr("vcs.apply_selected"), move || {
                run(Operation::Workflow(Workflow::RestoreSelected {
                    shelf: true,
                    id: apply_id.clone(),
                    paths: apply_paths.clone(),
                    action: Restore::Apply,
                }))
            })
            .test_id(&format!("saved-apply-selected-{id}")),
        );
        let unshelve_paths = selected;
        let unshelve_id = id.clone();
        actions = actions.child(
            secondary_button(tr("vcs.unshelve_selected"), move || {
                run(Operation::Workflow(Workflow::RestoreSelected {
                    shelf: true,
                    id: unshelve_id.clone(),
                    paths: unshelve_paths.clone(),
                    action: Restore::Pop,
                }))
            })
            .test_id(&format!("saved-unshelve-selected-{id}")),
        );
    } else {
        let apply_paths = selected;
        let apply_id = id.clone();
        actions = actions.child(
            secondary_button(tr("vcs.apply_selected"), move || {
                run(Operation::Workflow(Workflow::RestoreSelected {
                    shelf: false,
                    id: apply_id.clone(),
                    paths: apply_paths.clone(),
                    action: Restore::Apply,
                }))
            })
            .test_id(&format!("saved-apply-selected-{id}")),
        );
    }
    view()
        .w_full()
        .flex_col()
        .child(list)
        .child(actions)
        .into_element()
}

pub(super) fn saved_view(shelf: bool, items: &[SavedChange]) -> AnyElement {
    let page = if shelf { Dialog::Shelve } else { Dialog::Stash };
    let mut list = view().w_full().flex_col().gap_2().p_2();
    let mut top = view()
        .w_full()
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap_1();
    top = top.child(secondary_button(tr(page.key()), move || show(page)));
    if !shelf && !items.is_empty() {
        top = top.child(
            secondary_button(tr("vcs.clear_stashes"), || {
                run(Operation::Workflow(Workflow::ClearStashes))
            })
            .test_id("saved-clear-stashes"),
        );
    }
    list = list.child(top);
    if items.is_empty() {
        list = list.child(
            text(tr("vcs.no_saved"))
                .text_color(|| color(theme().muted_foreground))
                .text_size(px(12.)),
        );
    }
    for item in items {
        let id = item.id.clone();
        let expanded = ui().with(|state| state.expanded.contains(&(shelf, id.clone())));
        let mut header = view().w_full().flex_row().items_center().gap_1();
        let toggle_id = id.clone();
        header = header.child(
            icon_button(
                if expanded {
                    Lucide::ChevronDown
                } else {
                    Lucide::ChevronRight
                },
                tr(if expanded {
                    "vcs.collapse"
                } else {
                    "vcs.expand"
                }),
                || false,
                move || toggle_expanded(shelf, &toggle_id),
            )
            .test_id(&format!("saved-toggle-{id}")),
        );
        let title_id = id.clone();
        let title = item.title.clone();
        header = header.child(
            nsh_base::button()
                .test_id(&format!("saved-title-{id}"))
                .flex_1()
                .min_w(px(0.))
                .h(px(26.))
                .px_1()
                .rounded(px(4.))
                .hover(|style| style.bg(|| theme().accent))
                .focus_visible(|style| style.outline(px(2.)).outline_color(|| theme().ring))
                .on_press(move || {
                    run(Operation::Query(Query::SavedDiff {
                        shelf,
                        id: title_id.clone(),
                    }));
                })
                .child(
                    text(SharedString::from(title))
                        .w_full()
                        .truncate()
                        .text_left()
                        .text_size(px(13.))
                        .text_color(|| color(theme().ring)),
                ),
        );
        let mut actions = view()
            .w_full()
            .flex_row()
            .flex_wrap()
            .gap_1()
            .items_center();
        for action in [Restore::Apply, Restore::Pop, Restore::Drop] {
            let restore_id = id.clone();
            actions = actions.child(
                secondary_button(tr(super::restore_title(shelf, action)), move || {
                    run(Operation::Workflow(Workflow::Restore {
                        shelf,
                        id: restore_id.clone(),
                        action,
                    }))
                })
                .test_id(&format!(
                    "saved-restore-{id}-{}",
                    match action {
                        Restore::Apply => "apply",
                        Restore::Pop => "pop",
                        Restore::Drop => "drop",
                    }
                )),
            );
        }
        let branch_id = id.clone();
        actions = actions.child(
            secondary_button(tr("vcs.unstash_as_branch"), move || {
                show_unstash_as(shelf, branch_id.clone())
            })
            .test_id(&format!("saved-unstash-branch-{id}")),
        );
        let mut body = view()
            .test_id(&format!("saved-item-{id}"))
            .flex_col()
            .w_full()
            .gap_1()
            .py_1()
            .border_b_1()
            .border_color(|| color(theme().border))
            .child(header)
            .child(actions);
        if expanded {
            let (files, loading, error, collapsed) = ui().with(|state| {
                let key = (shelf, id.clone());
                let collapsed = state
                    .collapsed_dirs
                    .iter()
                    .filter(|(owner_shelf, owner_id, _)| *owner_shelf == shelf && owner_id == &id)
                    .map(|(_, _, path)| path.clone())
                    .collect::<BTreeSet<_>>();
                (
                    state.files.get(&key).cloned(),
                    state.loading.contains(&key),
                    state.errors.get(&key).cloned(),
                    collapsed,
                )
            });
            let content = if loading && files.is_none() {
                text(tr("vcs.busy"))
                    .text_size(px(11.5))
                    .text_color(|| color(theme().muted_foreground))
                    .into_element()
            } else if let Some(error) = error {
                text(SharedString::from(error))
                    .text_size(px(11.5))
                    .text_color(|| color(theme().destructive))
                    .into_element()
            } else if let Some(files) = files {
                if files.is_empty() {
                    text(tr("vcs.no_saved"))
                        .text_size(px(11.5))
                        .text_color(|| color(theme().muted_foreground))
                        .into_element()
                } else {
                    file_list(shelf, id.clone(), &files, collapsed)
                }
            } else {
                text(tr("vcs.busy"))
                    .text_size(px(11.5))
                    .text_color(|| color(theme().muted_foreground))
                    .into_element()
            };
            body = body.child(content);
        }
        list = list.child(body);
    }
    scroll().size_full().child(list).into_element()
}
