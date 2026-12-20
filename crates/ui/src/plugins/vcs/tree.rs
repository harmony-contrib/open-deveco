//! Git change groups use the same collapsible folders and file icons as Project.
use super::*;
use crate::{
    controls::{
        context_menu_action, icon_button, item_background, lucide_icon, primary_button, text_field,
        with_context_menu,
    },
    i18n::tr_string,
    icons::Lucide,
};
use nsh_base::theme;
use std::collections::BTreeMap;

#[derive(Default)]
struct Folder<'a> {
    dirs: BTreeMap<&'a str, Folder<'a>>,
    files: Vec<&'a VcsChange>,
}

fn group(c: &VcsChange) -> &'static str {
    match c.status {
        ChangeKind::Conflicted => "plugin_tools.conflicted",
        ChangeKind::Untracked => "plugin_tools.untracked",
        _ if c.staged => "plugin_tools.staged",
        _ => "vcs.status",
    }
}

fn directory(
    id: String,
    title: SharedString,
    depth: usize,
    collapsed: bool,
    count: Option<usize>,
) -> AnyElement {
    let mut row = nsh_base::button()
        .w_full()
        .min_w(px(0.))
        .h(px(27.))
        .flex_row()
        .items_center()
        .gap_1p5()
        .pl(px(6. + depth.min(6) as f32 * 14.))
        .pr_2()
        .rounded(px(4.))
        .hover(|s| s.bg(|| theme().accent))
        .on_press(move || {
            crate::projects::local::<Window>().update(|w| {
                if !w.collapsed.remove(&id) {
                    w.collapsed.insert(id.clone());
                }
            })
        })
        .child(lucide_icon(
            if collapsed {
                Lucide::ChevronRight
            } else {
                Lucide::ChevronDown
            },
            12.,
            || color(theme().muted_foreground),
        ));
    if count.is_none() {
        row = row.child(lucide_icon(
            if collapsed {
                Lucide::Folder
            } else {
                Lucide::FolderOpen
            },
            14.,
            || color(theme().ring),
        ));
    }
    row = row.child(
        text(title)
            .flex_1()
            .min_w(px(0.))
            .truncate()
            .text_left()
            .text_size(px(12.5))
            .font_weight(if count.is_some() {
                FontWeight::SEMIBOLD
            } else {
                FontWeight::NORMAL
            })
            .text_color(|| theme().sidebar_foreground),
    );
    if let Some(n) = count {
        row = row.child(
            text(SharedString::from(n.to_string()))
                .text_size(px(11.5))
                .text_color(|| theme().muted_foreground),
        );
    }
    row.into_element()
}

impl<'a> Folder<'a> {
    fn insert(&mut self, change: &'a VcsChange) {
        let mut node = self;
        let mut parts = change.path.split('/').peekable();
        while let Some(name) = parts.next() {
            if parts.peek().is_none() {
                node.files.push(change);
                break;
            }
            node = node.dirs.entry(name).or_default();
        }
    }

    fn rows(
        &self,
        rows: &mut Vec<AnyElement>,
        parent: &str,
        depth: usize,
        w: &Window,
        p: &Provider,
    ) {
        for (name, folder) in &self.dirs {
            let mut label = name.to_string();
            let mut node = folder;
            while node.dirs.len() == 1 && node.files.is_empty() {
                let (child, nested) = node.dirs.first_key_value().unwrap();
                label.push('/');
                label.push_str(child);
                node = nested;
            }
            let id = format!("{parent}/{label}");
            let collapsed = w.collapsed.contains(&id);
            rows.push(directory(id.clone(), label.into(), depth, collapsed, None));
            if !collapsed {
                node.rows(rows, &id, depth + 1, w, p);
            }
        }
        for c in &self.files {
            rows.push(file_row(p, c, depth, w));
        }
    }
}

fn file_row(provider: &Provider, c: &VcsChange, depth: usize, w: &Window) -> AnyElement {
    let kind = c.status;
    let path = c.path.clone();
    let staged = c.staged;
    let selected = matches!(&w.operation,Some(Operation::Inspect{path:p,staged:s}|Operation::Diff{path:p,staged:s}) if p==&path && *s==staged);
    let mut row = view()
        .w_full()
        .min_w(px(0.))
        .h(px(27.))
        .items_center()
        .flex_row()
        .pl(px(2. + depth.min(6) as f32 * 14.))
        .rounded(px(4.))
        .bg(move || item_background(selected, false))
        .hover(move |s| s.bg(move || item_background(selected, true)));
    let (icon, key, op) = match (kind, staged) {
        (ChangeKind::Conflicted, _) if provider.id.is_empty() => (
            Lucide::GitMerge,
            "vcs.conflict",
            Operation::MergeEditor { path: path.clone() },
        ),
        (ChangeKind::Conflicted, _) => (
            Lucide::CircleCheckBig,
            "vcs.resolve",
            Operation::Resolve { path: path.clone() },
        ),
        (_, true) => (
            Lucide::SquareCheck,
            "vcs.unstage",
            Operation::Unstage { path: path.clone() },
        ),
        _ => (
            Lucide::Square,
            "vcs.stage",
            Operation::Stage { path: path.clone() },
        ),
    };
    if provider.supports(op.name()) {
        row = row.child(icon_button(
            icon,
            tr(key),
            move || staged,
            move || run(op.clone()),
        ));
    }
    let op = if kind == ChangeKind::Conflicted && provider.id.is_empty() {
        Operation::MergeEditor { path: path.clone() }
    } else if kind == ChangeKind::Conflicted {
        Operation::Conflict { path: path.clone() }
    } else if provider.id.is_empty() {
        Operation::Inspect {
            path: path.clone(),
            staged,
        }
    } else {
        Operation::Diff {
            path: path.clone(),
            staged,
        }
    };
    let name = SharedString::from(path.rsplit('/').next().unwrap_or(&path).to_owned());
    let label = match kind {
        ChangeKind::Modified => "plugin_tools.modified",
        ChangeKind::Added => "plugin_tools.added",
        ChangeKind::Deleted => "plugin_tools.deleted",
        ChangeKind::Renamed => "plugin_tools.renamed",
        ChangeKind::Copied => "plugin_tools.copied",
        ChangeKind::Untracked => "plugin_tools.untracked",
        ChangeKind::Conflicted => "plugin_tools.conflicted",
    };
    let hint = SharedString::from(format!(
        "{} · {}",
        nsh_core::t!(label),
        c.previous
            .as_ref()
            .map(|old| format!("{old} → {path}"))
            .unwrap_or_else(|| path.clone())
    ));
    let filename = name.clone();
    row = row.child(
        nsh_base::button()
            .flex_1()
            .min_w(px(0.))
            .h_full()
            .flex_row()
            .items_center()
            .gap_1p5()
            .tooltip(crate::controls::hint_tooltip(hint))
            .disabled(!provider.supports(op.name()))
            .on_press(move || run(op.clone()))
            .child(crate::plugins::file_icon(
                move || filename.clone(),
                None,
                None,
            ))
            .child(
                text(name)
                    .flex_1()
                    .min_w(px(0.))
                    .truncate()
                    .text_left()
                    .text_size(px(12.5))
                    .text_color(move || change_color(kind)),
            ),
    );
    if !staged
        && matches!(kind, ChangeKind::Modified | ChangeKind::Deleted)
        && provider.supports("discard")
    {
        let file = path.clone();
        row = row.child(icon_button(
            Lucide::RotateCcw,
            tr("vcs.discard"),
            || false,
            move || run(Operation::Discard { path: file.clone() }),
        ));
    }
    let native = provider.id.is_empty();
    let mut items = vec![];
    for (label, op) in [
        (
            "vcs.history",
            Operation::History {
                path: Some(path.clone()),
            },
        ),
        ("vcs.blame", Operation::Blame { path: path.clone() }),
        (
            "tab_menu.git_compare",
            Operation::Compare { path, id: None },
        ),
    ] {
        if provider.supports(op.name()) {
            items.push(
                context_menu_action(
                    None,
                    tr(label),
                    None,
                    || false,
                    move || {
                        if native && let Operation::History { path } = &op {
                            graph::open(path.clone())
                        } else {
                            run(op.clone())
                        }
                    },
                )
                .into_element(),
            );
        }
    }
    if items.is_empty() {
        row.into_element()
    } else {
        with_context_menu(row, items).into_element()
    }
}

pub(super) fn changes(w: &Window, provider: &Provider) -> AnyElement {
    let changes = w.changes.as_ref();
    let mut list = view().flex_col().w_full().min_w(px(0.)).p_1p5().gap_0p5();
    if changes.is_empty() && !w.busy {
        list = list.child(super::super::manager::note(tr("vcs.clean")));
    }
    let mut start = 0;
    for key in [
        "plugin_tools.conflicted",
        "plugin_tools.staged",
        "vcs.status",
        "plugin_tools.untracked",
    ] {
        let files = changes
            .iter()
            .filter(|c| group(c) == key)
            .collect::<Vec<_>>();
        let end = start + files.len();
        let page = w.page * panel::PAGE;
        if !files.is_empty() && end > page && start < page + panel::PAGE {
            let collapsed = w.collapsed.contains(key);
            list = list.child(directory(
                key.into(),
                tr(key)(),
                0,
                collapsed,
                Some(files.len()),
            ));
            if !collapsed {
                let mut root = Folder::default();
                for file in files
                    .iter()
                    .skip(page.saturating_sub(start))
                    .take(page + panel::PAGE - start)
                {
                    root.insert(file);
                }
                let mut rows = vec![];
                root.rows(&mut rows, key, 1, w, provider);
                for row in rows {
                    list = list.child(row);
                }
            }
        }
        start = end;
    }
    if changes.len() > panel::PAGE {
        list = list.child(panel::page_controls(w.page, changes.len()));
    }
    let mut area = view().flex_col().size_full().min_h(px(0.)).min_w(px(0.));
    if let Some(directory) = &w.directory {
        let label = if directory.is_empty() {
            store::git::root().display().to_string()
        } else {
            directory.clone()
        };
        area = area.child(
            view()
                .w_full()
                .flex_row()
                .items_center()
                .px_2()
                .gap_1()
                .child(lucide_icon(Lucide::FolderOpen, 14., || color(theme().ring)))
                .child(
                    text(SharedString::from(label))
                        .flex_1()
                        .truncate()
                        .text_size(px(12.))
                        .text_color(|| theme().sidebar_foreground),
                )
                .child(icon_button(Lucide::X, tr("modals.cancel"), || false, open)),
        );
    }
    area = area.child(scroll().flex_1().min_h(px(0.)).w_full().child(list));
    // A repository-wide commit can include staged files outside this view.
    if provider.supports("commit") && w.directory.is_none() {
        let draft = crate::projects::local::<Draft>();
        let only = w.only.clone();
        let merging = provider.id.is_empty() && store::git::merging();
        let amend = provider.supports("amend") && only.is_none() && !merging;
        let mut form = view()
            .flex_col()
            .p_2()
            .w_full()
            .gap_2()
            .border_t_1()
            .border_color(|| theme().sidebar_border);
        let mut options = view().flex_row().items_center().gap_1().w_full();
        if amend {
            options = options.child(
                nsh_base::button()
                    .h(px(24.))
                    .px_1p5()
                    .rounded(px(4.))
                    .flex_row()
                    .gap_1p5()
                    .items_center()
                    .hover(|s| s.bg(|| theme().sidebar_accent))
                    .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
                    .on_press(move || draft.update(|d| d.amend = !d.amend))
                    .child(lucide_icon(
                        move || {
                            if draft.with(|d| d.amend) {
                                Lucide::SquareCheck
                            } else {
                                Lucide::Square
                            }
                        },
                        14.,
                        || color(theme().muted_foreground),
                    ))
                    .child(
                        text(tr("vcs.amend"))
                            .text_size(px(12.))
                            .text_color(|| theme().sidebar_foreground),
                    ),
            );
        }
        if provider.id.is_empty() {
            options = options.child(icon_button(
                Lucide::Clock,
                tr("vcs.messages"),
                || false,
                || workflows::show(workflows::Dialog::Messages),
            ));
        }
        if amend || provider.id.is_empty() {
            form = form.child(options);
        }
        form = form.child(
            text_field()
                .w_full()
                .h(px(92.))
                .multiline(true)
                .max_length(8192)
                .placeholder(tr_string("vcs.message"))
                .value(move || draft.with(|d| d.message.clone()))
                .on_change(move |v: &str| draft.update(|d| d.message = v.into())),
        );
        if let Some(file) = &only {
            form = form.child(
                view()
                    .w_full()
                    .flex_row()
                    .items_center()
                    .child(
                        text(SharedString::from(file.clone()))
                            .flex_1()
                            .truncate()
                            .text_size(px(11.5))
                            .text_color(|| theme().ring),
                    )
                    .child(icon_button(
                        Lucide::X,
                        tr("modals.cancel"),
                        || false,
                        move || crate::projects::local::<Window>().update(|w| w.only = None),
                    )),
            );
        }
        let staged = changes.iter().any(|c| c.staged);
        let conflicts = changes.iter().any(|c| c.status == ChangeKind::Conflicted);
        let single = only.is_some();
        let disabled = move || {
            conflicts
                || draft.with(|d| {
                    d.message.trim().is_empty()
                        || !(single || staged || merging || (amend && d.amend))
                })
        };
        let native = provider.id.is_empty();
        let mut buttons = view().w_full().flex_row().items_center().gap_1().child(
            primary_button(
                move || {
                    tr(if single {
                        "vcs.commit_only"
                    } else if merging {
                        "vcs.finish_merge"
                    } else if amend && draft.with(|d| d.amend) {
                        "vcs.amend"
                    } else if native {
                        "vcs.commit_tab"
                    } else {
                        "vcs.commit"
                    })()
                },
                move || workflows::submit_commit(false, amend),
            )
            .disabled(disabled),
        );
        if native {
            buttons = buttons
                .child(
                    secondary_button(tr("vcs.commit_push"), move || {
                        workflows::submit_commit(true, amend)
                    })
                    .disabled(disabled),
                )
                .child(view().flex_1())
                .child(icon_button(
                    Lucide::Settings,
                    tr("vcs.options"),
                    || false,
                    || workflows::show(workflows::Dialog::Checks),
                ));
        }
        form = form.child(buttons);
        area = area.child(form);
    }
    area.into_element()
}
