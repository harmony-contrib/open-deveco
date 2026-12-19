use super::*;
use crate::{
    controls::{context_menu_action, context_submenu},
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

fn file_menu_items(index: usize) -> AnyElement {
    let Some((root, path)) = path(index) else {
        return view().into_element();
    };
    let file = path.clone();
    let entries = [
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
    ];
    context_submenu(
        Some(Lucide::GitBranch),
        tr("tab_menu.git"),
        entries.into_iter().map(|(key, op)| {
            let file = file.clone();
            let root = root.clone();
            context_menu_action(
                None,
                tr(key),
                None,
                || false,
                move || {
                    if !store::git::select(root.clone()) {
                        return;
                    }
                    if matches!(op, Operation::References) {
                        workflows::at(workflows::Dialog::Compare, file.clone());
                        return;
                    }
                    begin(Provider::git(), op.clone());
                    if matches!(op, Operation::Status) {
                        crate::projects::local::<Window>().update(|w| w.only = Some(file.clone()));
                    }
                },
            )
            .into_element()
        }),
    )
    .into_element()
}
