//! Project-scoped filters shared by Find in Files and TODO.
use super::*;
use crate::controls::{
    button, config_menu, icon_menu, icon_menu_check_action, menu_action, option_checkbox,
};
use open_deveco_core::model::SearchScope;
use std::path::Path;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) enum Scope {
    #[default]
    All,
    Open,
    Changed,
    Active,
    Custom(String),
}
#[derive(Clone, Default, PartialEq, Eq)]
struct Draft {
    root: PathBuf,
    local: Vec<SearchScope>,
    shared: Vec<SearchScope>,
    rows: Vec<(bool, SearchScope)>,
    selected: usize,
    error: String,
    visible: bool,
}
fn draft() -> Signal<Draft> {
    crate::projects::local::<Draft>()
}
pub(super) fn reset_workspace() {
    draft().set(Draft::default());
}
fn load() {
    let root = store::current_project_root();
    if root.as_os_str().is_empty() || draft().with_untracked(|d| d.root == root) {
        return;
    }
    let local = store::preferences()
        .local_scopes
        .remove(&root)
        .unwrap_or_default();
    let (shared, error) = match app_services().project.shared_search_scopes(&root) {
        Ok(s) => (s, String::new()),
        Err(e) => (Vec::new(), e.to_string()),
    };
    draft().set(Draft {
        root,
        local,
        shared,
        error,
        ..Default::default()
    });
}
fn rows(d: &Draft) -> Vec<(bool, SearchScope)> {
    d.local
        .iter()
        .map(|s| (false, s.clone()))
        .chain(d.shared.iter().map(|s| (true, s.clone())))
        .collect()
}
fn show() {
    draft().update(|d| d.root.clear());
    load();
    draft().update(|d| {
        d.rows = rows(d);
        d.visible = true;
    });
}
fn close() {
    draft().update(|d| {
        d.visible = false;
        d.rows.clear()
    })
}
fn apply(finish: bool) {
    let d = draft().get_untracked();
    if d.root != store::current_project_root() {
        close();
        return;
    }
    let mut names = BTreeSet::new();
    if d.rows
        .iter()
        .any(|(_, s)| s.name.trim().is_empty() || !names.insert(s.name.to_lowercase()))
    {
        draft().update(|d| d.error = nsh_core::t!("find_window.unique"));
        return;
    }
    let part = |shared| {
        d.rows
            .iter()
            .filter(|v| v.0 == shared)
            .map(|v| v.1.clone())
            .collect::<Vec<_>>()
    };
    let (local, shared) = (part(false), part(true));
    if shared != d.shared {
        if store::has_dirty_path(|p| p == d.root.join(".opendeveco/editor-support.json")) {
            draft().update(|d| d.error = nsh_core::t!("lookup.dirty"));
            return;
        }
        if let Err(e) = app_services()
            .project
            .save_shared_search_scopes(&d.root, &d.shared, &shared)
        {
            draft().update(|d| d.error = e.to_string());
            return;
        }
        store::files_written(&[d.root.join(".opendeveco/editor-support.json")]);
        draft().update(|d| d.shared = shared);
    }
    if d.local != local {
        store::quick_preference(|p| {
            p.local_scopes.insert(d.root.clone(), local.clone());
        });
        if store::preferences().local_scopes.get(&d.root) != Some(&local) {
            draft().update(|d| d.error = nsh_core::t!("find_window.failed"));
            return;
        }
        draft().update(|d| d.local = local);
    }
    draft().update(|d| {
        d.error.clear();
        d.rows = rows(d);
    });
    if dialog::visible() {
        edit(|_| {});
    }
    if finish {
        close();
    }
}
impl Scope {
    pub(crate) fn label(&self) -> SharedString {
        match self {
            Self::All => tr("find_window.all")(),
            Self::Changed => tr("find_window.changed")(),
            Self::Open => tr("find_window.open_files")(),
            Self::Active => crate::plugins::vcs::active_search_list().0.into(),
            Self::Custom(name) => name.clone().into(),
        }
    }
    pub(crate) fn files(&self, root: &Path) -> Option<BTreeSet<PathBuf>> {
        let absolute = match self {
            Self::All => return None,
            Self::Open => store::open_tabs()
                .into_iter()
                .filter_map(store::tab_file_path)
                .collect(),
            Self::Changed => store::search_candidates()
                .into_iter()
                .filter(|path| store::git::path_status(path).is_some())
                .collect(),
            Self::Active => crate::plugins::vcs::active_search_list().1,
            Self::Custom(name) => {
                return Some(draft().with(|d| {
                    d.local
                        .iter()
                        .chain(&d.shared)
                        .find(|s| s.name == *name)
                        .map(|s| s.paths.clone())
                        .unwrap_or_default()
                }));
            }
        };
        Some(
            absolute
                .iter()
                .filter_map(|p| p.strip_prefix(root).ok().map(Path::to_owned))
                .collect(),
        )
    }
}
pub(crate) fn scope_selector(
    get: impl Fn() -> Scope + Copy + 'static,
    set: impl Fn(Scope) + Copy + 'static,
) -> View {
    load();
    nsh_core::element::on_key_with("shift+enter", Default::default(), |_| show());
    let names = computed(|| {
        draft().with(|s| {
            s.local
                .iter()
                .chain(&s.shared)
                .map(|v| v.name.clone())
                .collect::<Vec<_>>()
        })
    });
    row()
        .child(text(tr("find_window.label")).text_size(px(12.)))
        .child(dynamic(move || {
            let items = [Scope::All, Scope::Open, Scope::Changed, Scope::Active]
                .into_iter()
                .chain(names.get().into_iter().map(Scope::Custom))
                .map(move |entry| {
                    let value = entry.clone();
                    let label = entry.clone();
                    icon_menu_check_action(
                        move || get() == value,
                        move || label.label(),
                        move || set(entry.clone()),
                    )
                    .into_element()
                })
                .collect();
            config_menu(
                Lucide::ListFilter,
                move || get().label(),
                || px(185.),
                items,
            )
        }))
        .child(
            icon_button(Lucide::Ellipsis, tr("find_window.scopes"), || false, show)
                .test_id("scope.configure"),
        )
}

fn add(shared: bool, copy: bool) {
    draft().update(|d| {
        let mut item = if copy {
            d.rows.get(d.selected).cloned().unwrap_or_default()
        } else {
            (shared, SearchScope::default())
        };
        item.1.name = if copy {
            format!("{} 2", item.1.name)
        } else {
            String::new()
        };
        d.selected = d.rows.len();
        d.rows.push(item);
    });
}
fn form() -> impl IntoElement {
    crate::modals::dismiss_on_escape(close);
    let none = || draft().with(|d| d.rows.is_empty());
    let selection = computed(|| draft().with(|d| (d.selected, d.rows.len())));
    let paths = store::search_candidates()
        .into_iter()
        .filter_map(|p| {
            p.strip_prefix(store::current_project_root())
                .ok()
                .map(Path::to_owned)
        })
        .collect::<Vec<_>>();
    let filter = signal(String::new());
    let depth = signal(120usize);
    let mut actions = row()
        .child(
            icon_menu(Lucide::Plus, "find_window.add", 25.)
                .child(menu_action(tr("find_window.local"), || add(false, false)))
                .child(menu_action(tr("find_window.shared"), || add(true, false))),
        )
        .child(
            icon_button(
                Lucide::Trash,
                tr("find_window.delete"),
                || false,
                || {
                    draft().update(|d| {
                        if d.selected < d.rows.len() {
                            d.rows.remove(d.selected);
                            d.selected = d.selected.min(d.rows.len().saturating_sub(1));
                        }
                    })
                },
            )
            .disabled(none),
        )
        .child(
            icon_button(
                Lucide::Copy,
                tr("find_window.copy"),
                || false,
                || add(false, true),
            )
            .disabled(none),
        );
    for (up, icon, key) in [
        (true, Lucide::ArrowUp, "find_window.up"),
        (false, Lucide::ArrowDown, "find_window.down"),
    ] {
        actions = actions.child(
            icon_button(
                icon,
                tr(key),
                || false,
                move || {
                    draft().update(|d| {
                        let i = d.selected;
                        let j = if up { i.saturating_sub(1) } else { i + 1 };
                        if j < d.rows.len() {
                            d.rows.swap(i, j);
                            d.selected = j;
                        }
                    })
                },
            )
            .disabled(move || {
                draft().with(|d| {
                    if up {
                        d.selected == 0
                    } else {
                        d.selected + 1 >= d.rows.len()
                    }
                })
            }),
        );
    }
    view()
        .size_full()
        .flex_col()
        .bg(|| theme().background)
        .child(crate::windows::window_title_bar(
            Lucide::ListFilter,
            tr("find_window.scopes"),
            None,
        ))
        .child(
            view()
                .p_3()
                .gap_2()
                .flex_col()
                .flex_1()
                .min_h(px(0.))
                .child(actions)
                .child(
                    row()
                        .flex_1()
                        .min_h(px(0.))
                        .child(scroll().h_full().w(px(210.)).child(dynamic(move || {
                            let mut list = view().flex_col().w_full();
                            for i in 0..selection.get().1 {
                                list = list.child(
                                    button()
                                        .h(px(26.))
                                        .w_full()
                                        .justify_start()
                                        .px_2()
                                        .bg(move || {
                                            crate::controls::item_background(
                                                selection.get().0 == i,
                                                false,
                                            )
                                        })
                                        .on_press(move || draft().update(|d| d.selected = i))
                                        .child(
                                            text(move || {
                                                draft().with(|d| {
                                                    d.rows
                                                        .get(i)
                                                        .map(|x| x.1.name.clone())
                                                        .unwrap_or_default()
                                                })
                                            })
                                            .truncate(),
                                        ),
                                );
                            }
                            list.child(when(none, || text(tr("find_window.empty_scopes"))))
                        })))
                        .child(
                            view()
                                .h_full()
                                .min_w(px(0.))
                                .flex_1()
                                .flex_col()
                                .gap_2()
                                .child(when(none, || text(tr("find_window.select_scope"))))
                                .child(when(
                                    move || !none(),
                                    move || {
                                        let list = paths.clone();
                                        view()
                                            .size_full()
                                            .flex_col()
                                            .gap_2()
                                            .child(
                                                text_field()
                                                    .test_id("scope.name")
                                                    .auto_focus(true)
                                                    .placeholder(tr_string("find_window.name"))
                                                    .value(|| {
                                                        draft().with(|d| {
                                                            d.rows
                                                                .get(d.selected)
                                                                .map(|r| r.1.name.clone())
                                                                .unwrap_or_default()
                                                        })
                                                    })
                                                    .on_change(|v: &str| {
                                                        draft().update(|d| {
                                                            if let Some(s) =
                                                                d.rows.get_mut(d.selected)
                                                            {
                                                                s.1.name = v.trim_start().to_owned()
                                                            }
                                                        })
                                                    }),
                                            )
                                            .child(option_checkbox(
                                                "find_window.shared",
                                                || {
                                                    draft().with(|d| {
                                                        d.rows.get(d.selected).is_some_and(|r| r.0)
                                                    })
                                                },
                                                |v| {
                                                    draft().update(|d| {
                                                        if let Some(s) = d.rows.get_mut(d.selected)
                                                        {
                                                            s.0 = v
                                                        }
                                                    })
                                                },
                                            ))
                                            .child(
                                                text_field()
                                                    .placeholder(tr_string("find_window.filter"))
                                                    .value(move || filter.get())
                                                    .on_change(move |s: &str| {
                                                        filter.set(s.into());
                                                        depth.set(120)
                                                    }),
                                            )
                                            .child(scroll().flex_1().child(dynamic(move || {
                                                let query = filter.get().to_lowercase();
                                                let mut entries = view().flex_col().w_full();
                                                let mut filtered = list.iter().filter(|p| {
                                                    p.to_string_lossy()
                                                        .to_lowercase()
                                                        .contains(&query)
                                                });
                                                for p in filtered.by_ref().take(depth.get()) {
                                                    let (read, write, label) = (
                                                        p.clone(),
                                                        p.clone(),
                                                        p.display().to_string(),
                                                    );
                                                    entries = entries.child(
                                                        crate::controls::labeled_checkbox(
                                                            move || label.clone().into(),
                                                            move || {
                                                                draft().with(|d| {
                                                                    d.rows
                                                                        .get(d.selected)
                                                                        .is_some_and(|r| {
                                                                            r.1.paths
                                                                                .contains(&read)
                                                                        })
                                                                })
                                                            },
                                                            move |v| {
                                                                draft().update(|d| {
                                                                    if let Some(s) =
                                                                        d.rows.get_mut(d.selected)
                                                                    {
                                                                        if v {
                                                                            s.1.paths.insert(
                                                                                write.clone(),
                                                                            );
                                                                        } else {
                                                                            s.1.paths
                                                                                .remove(&write);
                                                                        }
                                                                    }
                                                                })
                                                            },
                                                        ),
                                                    );
                                                }
                                                if filtered.next().is_some() {
                                                    entries = entries.child(secondary_button(
                                                        tr("find_window.more"),
                                                        move || depth.update(|n| *n += 120),
                                                    ));
                                                }
                                                entries
                                            })))
                                    },
                                )),
                        ),
                )
                .child(
                    text(|| draft().with(|d| d.error.clone())).text_color(|| theme().destructive),
                )
                .child(
                    row()
                        .justify_end()
                        .child(secondary_button(tr("modals.cancel"), close))
                        .child(
                            secondary_button(tr("find_window.apply"), || apply(false))
                                .disabled(|| draft().with(|d| rows(d) == d.rows)),
                        )
                        .child(primary_button(tr("modals.ok"), || apply(true))),
                ),
        )
}
pub(crate) fn scope_window() -> impl IntoElement {
    crate::windows::tool_window(
        "find-scopes",
        nsh_core::desktop::WindowKind::Dialog,
        (800., 676.),
        || nsh_core::t!("find_window.scopes"),
        || draft().with(|d| d.visible),
        |open| {
            if !open {
                close()
            }
        },
        form,
    )
}
