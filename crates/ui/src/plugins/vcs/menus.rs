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
    if let Some((root, path)) = path(index)
        && store::git::select(root)
    {
        begin(Provider::git(), Operation::Compare { path, id: None });
    }
}

pub(crate) fn file_menu(index: usize) -> AnyElement {
    // Git discovery finishes after the tree rows and editor tabs mount.
    dynamic(move || file_menu_items(index)).into_element()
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
    if !store::git::select(root) {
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

pub(crate) fn file_floating_menu(index: usize) -> Option<FloatingMenuItem> {
    let (root, path) = path(index)?;
    let items = build_file_entries(path.clone())
        .into_iter()
        .map(|(key, op)| {
            let file = path.clone();
            let root = root.clone();
            FloatingMenuItem::action(None, tr(key)(), None, false, move || {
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
            context_menu_action(
                None,
                tr(key),
                None,
                || false,
                move || {
                    dispatch_file_op(root.clone(), file.clone(), op.clone());
                },
            )
            .into_element()
        }),
    )
    .into_element()
}
