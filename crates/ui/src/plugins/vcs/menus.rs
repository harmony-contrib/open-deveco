use super::*;
use crate::{
    controls::{context_menu_action, context_submenu, lucide_icon, menu_action, menu_divider},
    icons::Lucide,
};
use nsh_base::{menu, theme};

pub(crate) fn branch_menu(room: Memo<f32>) -> AnyElement {
    dynamic(move || {
        let current = store::git_branch().unwrap_or_default();
        let mut list = menu()
            .offset(px(4.))
            .popup_style(|s| {
                s.p_1()
                    .min_w(px(220.))
                    .rounded(px(6.))
                    .bg(|| theme().popover)
                    .border_1()
                    .border_color(|| theme().border)
                    .shadow_md()
            })
            .trigger(
                view()
                    .test_id("toolbar.branch")
                    .flex_row()
                    .items_center()
                    .gap_1()
                    .px_1p5()
                    .h(px(28.))
                    .rounded(px(4.))
                    .hover(|s| s.bg(|| theme().accent))
                    .child(lucide_icon(Lucide::GitBranch, 15., || {
                        color(theme().muted_foreground)
                    }))
                    .child(
                        text(SharedString::from(current.clone()))
                            .max_w(move || px(((room.get() - 640.) * 0.45).clamp(44., 112.)))
                            .tooltip(nsh_base::tooltip().child(text(current.clone())))
                            .truncate()
                            .text_size(px(13.5))
                            .text_color(|| theme().foreground),
                    )
                    .child(lucide_icon(Lucide::ChevronDown, 11., || {
                        color(theme().muted_foreground)
                    })),
            );
        if store::git::merging() {
            list = list
                .child(menu_action(tr("vcs.conflict_list"), || {
                    open();
                    merge::show_conflicts();
                }))
                .child(menu_action(tr("vcs.abort"), || {
                    begin(Provider::git(), Operation::AbortMerge)
                }))
                .child(menu_divider());
        }
        for (key, op) in [
            ("vcs.status", Operation::Status),
            ("vcs.branches", Operation::Branches),
            ("vcs.create", Operation::Branches),
            ("vcs.fetch", Operation::Fetch),
            ("vcs.pull", Operation::Pull),
            ("vcs.push", Operation::Push),
        ] {
            list = list.child(menu_action(tr(key), move || {
                begin(Provider::git(), op.clone())
            }));
        }
        for page in [
            workflows::Dialog::Update,
            workflows::Dialog::Remotes,
            workflows::Dialog::Operations,
        ] {
            list = list.child(menu_action(tr(page.key()), move || workflows::show(page)));
        }
        list = list.child(menu_divider()).child(menu_action(
            tr(if store::git::annotated() {
                "vcs.hide_annotations"
            } else {
                "vcs.annotate"
            }),
            store::git::toggle_annotation,
        ));
        let branches = store::git::branches();
        if branches.iter().any(|name| name != &current) {
            list = list.child(menu_divider());
            for name in branches.into_iter().filter(|name| name != &current).take(7) {
                let label =
                    SharedString::from(format!("{}  ·  {name}", nsh_core::t!("vcs.switch")));
                list = list.child(menu_action(label, move || {
                    begin(
                        Provider::git(),
                        Operation::SwitchBranch { name: name.clone() },
                    )
                }));
            }
        }
        list.into_element()
    })
    .into_element()
}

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
                        global::<Window>().update(|w| w.only = Some(file.clone()));
                    }
                },
            )
            .into_element()
        }),
    )
    .into_element()
}
