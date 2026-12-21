use super::*;
use crate::{
    controls::{FloatingMenuItem, context_menu_action, context_submenu},
    icons::Lucide,
};

fn path(index: usize) -> Option<(PathBuf, String)> {
    let (root, path) = store::git::locate(&store::plugin_file(index)?.full_path)?;
    vcs::valid_path(&path).then_some((root, path))
}

pub(crate) fn compare(index: usize) {
    if !writing()
        && let Some((root, path)) = path(index)
        && store::git::select(root)
    {
        begin(Provider::git(), Operation::Compare { path, id: None });
    }
}

pub(crate) fn file_menu(index: usize) -> AnyElement {
    // Git discovery finishes after the tree rows and editor tabs mount.
    dynamic(move || file_menu_items(index)).into_element()
}

// The Git service accepts file-sized writes only. Show the selected directory's
// change list, preserving per-file review and confirmation for every write.
pub(crate) fn directory_menu(path: &std::path::Path) -> AnyElement {
    let folder = path.to_owned();
    dynamic(move || {
        let Some((root, relative)) = store::git::locate(&folder)
            .filter(|(_, path)| path.is_empty() || vcs::valid_path(path))
        else {
            return view().into_element();
        };
        let history_root = root.clone();
        let history_path = relative.clone();
        context_submenu(
            Some(Lucide::GitBranch),
            tr("tab_menu.git"),
            [
                context_menu_action(
                    Some(Lucide::GitCompare),
                    tr("vcs.changes"),
                    None,
                    writing,
                    move || {
                        if select_directory(&root, &relative) {
                            begin_in(Provider::git(), Operation::Status, Some(relative.clone()));
                        }
                    },
                )
                .into_element(),
                context_menu_action(
                    Some(Lucide::GitCommitHorizontal),
                    tr("tab_menu.git_history"),
                    None,
                    writing,
                    move || {
                        if select_directory(&history_root, &history_path) {
                            graph::open_directory(&history_path);
                        }
                    },
                )
                .into_element(),
            ],
        )
        .into_element()
    })
    .into_element()
}

fn select_directory(root: &std::path::Path, relative: &str) -> bool {
    !writing()
        && store::git::locate(&root.join(relative)).is_some_and(|(owner, path)| {
            owner == root && path == relative && store::git::select(owner)
        })
}

pub(super) fn directory_changes(
    root: &std::path::Path,
    directory: &str,
    repos: &[PathBuf],
    changes: &[VcsChange],
) -> Vec<VcsChange> {
    let nested: Vec<_> = repos
        .iter()
        .filter(|path| *path != root && path.starts_with(root))
        .filter_map(|path| open_deveco_core::path::to_posix_rel_path(root, path))
        .collect();
    let contains = |path: &str| {
        vcs::valid_path(path)
            && (directory.is_empty()
                || path
                    .strip_prefix(directory)
                    .is_some_and(|p| p.starts_with('/')))
            && !nested
                .iter()
                .any(|repo| std::path::Path::new(path).starts_with(repo))
    };
    // Git can stage both sides of a rename in one operation.
    changes
        .iter()
        .filter(|change| contains(&change.path) && change.previous.as_deref().is_none_or(contains))
        .cloned()
        .collect()
}

fn build_file_entries(path: String) -> [(&'static str, Operation); 8] {
    [
        ("vcs.stage", Operation::Stage { path: path.clone() }),
        ("vcs.unstage", Operation::Unstage { path: path.clone() }),
        ("vcs.commit_file", Operation::Status),
        (
            "tab_menu.git_history",
            Operation::History {
                path: Some(path.clone()),
            },
        ),
        (
            "tab_menu.git_compare",
            Operation::Compare {
                path: path.clone(),
                id: None,
            },
        ),
        ("vcs.compare_ref", Operation::References),
        ("vcs.blame", Operation::Blame { path: path.clone() }),
        ("vcs.discard", Operation::Discard { path }),
    ]
}

fn dispatch_file_op(root: PathBuf, file: String, op: Operation) {
    if writing() || !owned_file(&root, &file) || !store::git::select(root) {
        return;
    }
    if matches!(op, Operation::References) {
        workflows::at(workflows::Dialog::Compare, file);
        return;
    }
    begin(Provider::git(), op.clone());
    if matches!(op, Operation::Status) {
        crate::projects::local::<Window>().update(|w| w.only = Some(file));
    }
}

pub(super) fn active_operation(key: &'static str) {
    if let Some((root, file)) = store::active_file_index().and_then(path)
        && let Some((_, op)) = build_file_entries(file.clone())
            .into_iter()
            .find(|(name, _)| *name == key)
    {
        dispatch_file_op(root, file, op);
    }
}

pub(super) fn active_file_available() -> bool {
    store::active_file_index().and_then(path).is_some()
}

pub(crate) fn file_floating_menu(index: usize) -> Option<FloatingMenuItem> {
    let (root, path) = path(index)?;
    let items = build_file_entries(path.clone())
        .into_iter()
        .map(|(key, op)| {
            let file = path.clone();
            let root = root.clone();
            FloatingMenuItem::action(None, tr(key)(), None, writing(), move || {
                dispatch_file_op(root.clone(), file.clone(), op.clone());
            })
        })
        .collect();
    Some(FloatingMenuItem::submenu(
        Some(Lucide::GitBranch),
        tr("tab_menu.git")(),
        items,
    ))
}

fn file_menu_items(index: usize) -> AnyElement {
    let Some((root, path)) = path(index) else {
        return view().into_element();
    };
    let entries = build_file_entries(path.clone());
    context_submenu(
        Some(Lucide::GitBranch),
        tr("tab_menu.git"),
        entries.into_iter().map(|(key, op)| {
            let file = path.clone();
            let root = root.clone();
            context_menu_action(None, tr(key), None, writing, move || {
                dispatch_file_op(root.clone(), file.clone(), op.clone());
            })
            .into_element()
        }),
    )
    .into_element()
}

#[test]
fn scoped_changes_keep_path_boundaries_and_skip_nested_repositories_and_cross_scope_renames() {
    let root = PathBuf::from("workspace");
    let repos = vec![root.clone(), root.join("src/lib")];
    let change = |path: &str, previous: Option<&str>| VcsChange {
        path: path.to_owned(),
        status: if previous.is_some() {
            ChangeKind::Renamed
        } else {
            ChangeKind::Modified
        },
        previous: previous.map(str::to_owned),
        message: String::new(),
        staged: false,
    };
    let data = [
        change("src/main/a.ts", None),
        change("src/libs/b.ets", Some("src/main/b.ets")),
        change("src-ext/main.ts", None),
        change("src/new.ts", Some("outside/old.ts")),
        change("src/lib", None),
        change("src/lib/other.ets", None),
        change("src/../outside", None),
    ];
    assert_eq!(directory_changes(&root, "src", &repos, &data), data[..2]);
    assert_eq!(directory_changes(&root, "", &repos, &data), data[..4]);
    assert!(directory_changes(&root, "src/missing", &repos, &data).is_empty());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[component]
    fn BusyFileMenu() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        crate::plugins::initialize();
        let root = PathBuf::from("/workspace");
        crate::projects::local::<store::git::Roots>().set(store::git::Roots {
            selected: root.clone(),
            repos: vec![root.clone()],
            ready: true,
            ..Default::default()
        });
        let state = crate::projects::local::<Window>();
        state.set(Window {
            root: Some(root.clone()),
            provider: Some(Provider::git()),
            operation: Some(Operation::Commit {
                message: "write".into(),
            }),
            only: Some("original.ets".into()),
            busy: true,
            ..Default::default()
        });
        view()
            .flex_col()
            .child(secondary_button("Stale command", move || {
                assert!(owned_file(&root, "unrelated.ets"));
                assert!(writing());
                dispatch_file_op(root.clone(), "unrelated.ets".into(), Operation::Status);
                state.with_untracked(|s| {
                    assert_eq!(s.only.as_deref(), Some("original.ets"));
                    assert!(s.busy);
                });
            }))
    }

    #[test]
    fn stale_commit_file_command_cannot_change_the_current_write_target() -> Result<(), String> {
        let mut app = nsh_testing::Headless::start(nsh_engine::EngineConfig::new(
            nsh_testing::windowed_root::<BusyFileMenu>(),
        ))
        .unwrap();
        app.wait_for("Stale command")?;
        app.press("Stale command")
    }
}
