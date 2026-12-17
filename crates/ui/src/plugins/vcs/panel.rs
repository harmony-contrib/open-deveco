use super::super::manager::{heading, note};
use super::*;
use crate::{
    controls::{modal_layer, modal_shell, primary_button, text_field},
    i18n::tr_string,
};
use nsh_base::{DiffLayout, diff_view, theme};
use nsh_core::LineHeight;

const PAGE: usize = 40;

fn action(key: &'static str, operation: Operation) -> AnyElement {
    secondary_button(tr(key), move || run(operation.clone())).into_element()
}

fn code(value: &str) -> AnyElement {
    text(SharedString::from(value.to_owned()))
        .w_full()
        .text_size(px(12.0))
        .line_height(LineHeight::Normal)
        .text_color(|| theme().foreground)
        .into_element()
}

fn change_row(provider: &Provider, c: &VcsChange) -> AnyElement {
    let label = match c.status {
        ChangeKind::Modified => "plugin_tools.modified",
        ChangeKind::Added => "plugin_tools.added",
        ChangeKind::Deleted => "plugin_tools.deleted",
        ChangeKind::Renamed => "plugin_tools.renamed",
        ChangeKind::Copied => "plugin_tools.copied",
        ChangeKind::Untracked => "plugin_tools.untracked",
        ChangeKind::Conflicted => "plugin_tools.conflicted",
    };
    let mut item = view()
        .w_full()
        .flex_row()
        .gap_2()
        .items_center()
        .child(note(tr(label)))
        .child(
            view()
                .flex_1()
                .min_w(px(0.))
                .child(heading(SharedString::from(c.path.clone()))),
        );
    if c.status == ChangeKind::Conflicted {
        if provider.supports("conflict") {
            item = item.child(action(
                "vcs.conflict",
                Operation::Conflict {
                    path: c.path.clone(),
                },
            ));
        }
        if provider.supports("resolve") {
            item = item.child(action(
                "vcs.resolve",
                Operation::Resolve {
                    path: c.path.clone(),
                },
            ));
        }
    } else {
        if provider.supports("history") {
            item = item.child(action(
                "vcs.history",
                Operation::History {
                    path: Some(c.path.clone()),
                },
            ));
        }
        if provider.supports("diff") {
            item = item.child(action(
                "vcs.diff",
                Operation::Diff {
                    path: c.path.clone(),
                    staged: c.staged,
                },
            ));
        }
        if c.staged && provider.supports("unstage") {
            item = item.child(action(
                "vcs.unstage",
                Operation::Unstage {
                    path: c.path.clone(),
                },
            ));
        }
        if !c.staged && provider.supports("stage") {
            item = item.child(action(
                "vcs.stage",
                Operation::Stage {
                    path: c.path.clone(),
                },
            ));
        }
    }
    item.into_element()
}

fn page_controls(page: usize, count: usize) -> AnyElement {
    let mut controls = view().flex_row().gap_2().items_center();
    if page > 0 {
        controls = controls.child(secondary_button(tr("vcs.previous"), || {
            global::<Window>().update(|w| w.page = w.page.saturating_sub(1))
        }));
    }
    if (page + 1) * PAGE < count {
        controls = controls.child(secondary_button(tr("vcs.next"), || {
            global::<Window>().update(|w| w.page += 1)
        }));
    }
    controls.into_element()
}

fn form(branch: bool) -> AnyElement {
    let field = global::<Draft>();
    view()
        .flex_row()
        .items_center()
        .gap_2()
        .w_full()
        .child(
            text_field()
                .flex_1()
                .min_w(px(0.))
                .h(px(32.))
                .max_length(if branch { 240 } else { 8192 })
                .placeholder(tr_string(if branch {
                    "vcs.branch_name"
                } else {
                    "vcs.message"
                }))
                .value(move || {
                    field.with(|v| {
                        if branch {
                            v.branch.clone()
                        } else {
                            v.message.clone()
                        }
                    })
                })
                .on_change(move |input: &str| {
                    field.update(|v| {
                        if branch {
                            v.branch = input.into();
                        } else {
                            v.message = input.into();
                        }
                    })
                }),
        )
        .child(secondary_button(
            tr(if branch { "vcs.create" } else { "vcs.commit" }),
            move || {
                let draft = field.get_untracked();
                run(if branch {
                    Operation::CreateBranch { name: draft.branch }
                } else {
                    Operation::Commit {
                        message: draft.message,
                    }
                });
            },
        ))
        .into_element()
}

fn body(provider: &Provider, result: &Response, page: usize) -> AnyElement {
    let mut content = view().w_full().flex_col().gap_2().min_w(px(0.));
    let start = page * PAGE;
    match result {
        Response::Status { branch, changes } => {
            content = content.child(heading(SharedString::from(format!(
                "{branch} · {}",
                changes.len()
            ))));
            if changes.is_empty() {
                content = content.child(note(tr("vcs.clean")));
            }
            if provider.supports("commit") && changes.iter().any(|c| c.staged) {
                content = content.child(form(false));
            }
            for staged in [true, false] {
                let rows = changes
                    .iter()
                    .skip(start)
                    .take(PAGE)
                    .filter(|c| c.staged == staged);
                if rows.clone().next().is_some() {
                    content = content.child(note(tr(if staged {
                        "plugin_tools.staged"
                    } else {
                        "plugin_tools.unstaged"
                    })));
                    for change in rows {
                        content = content.child(change_row(provider, change));
                    }
                }
            }
            content = content.child(page_controls(page, changes.len()));
        }
        Response::Diff { patch } => {
            if patch.is_empty() {
                content = content.child(note(tr("modals.git_empty")));
            } else if patch.contains("\n@@ ") {
                let patch = SharedString::from(patch.clone());
                content = content.child(
                    diff_view()
                        .w_full()
                        .min_w(px(0.))
                        .h(px(360.))
                        .layout(DiffLayout::Unified)
                        .patch(move || Some(patch.clone())),
                );
            } else {
                content = content.child(code(patch));
            }
        }
        Response::Blame { lines } => {
            for line in lines.iter().skip(start).take(PAGE) {
                let id = if line.commit.chars().all(|c| c == '0') {
                    nsh_core::t!("vcs.uncommitted")
                } else {
                    line.commit.chars().take(10).collect::<String>()
                };
                content = content.child(
                    view()
                        .flex_col()
                        .w_full()
                        .gap_1()
                        .child(note(SharedString::from(format!(
                            "{}  ·  {id}  ·  {}   {}",
                            line.line, line.author, line.summary
                        ))))
                        .child(code(&line.text)),
                );
            }
            content = content.child(page_controls(page, lines.len()));
        }
        Response::History { commits } => {
            if commits.is_empty() {
                content = content.child(note(tr("vcs.no_history")));
            }
            for c in commits.iter().skip(start).take(PAGE) {
                content = content
                    .child(heading(SharedString::from(c.message.clone())))
                    .child(note(SharedString::from(format!(
                        "{}  ·  {}  ·  {}",
                        c.id, c.author, c.date
                    ))));
            }
            content = content.child(page_controls(page, commits.len()));
        }
        Response::Branches { current, names } => {
            content = content.child(heading(SharedString::from(current.clone())));
            if provider.supports("createBranch") {
                content = content.child(form(true));
            }
            for name in names.iter().skip(start).take(PAGE) {
                let mut line = view()
                    .w_full()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .child(heading(SharedString::from(name.clone())))
                    .child(view().flex_1());
                if name != current && provider.supports("mergeBranch") {
                    line = line.child(action(
                        "vcs.merge",
                        Operation::MergeBranch { name: name.clone() },
                    ));
                }
                if name != current && provider.supports("switchBranch") {
                    line = line.child(action(
                        "vcs.switch",
                        Operation::SwitchBranch { name: name.clone() },
                    ));
                }
                content = content.child(line);
            }
            content = content.child(page_controls(page, names.len()));
        }
        Response::Conflict { base, ours, theirs } => {
            content = content.child(note(tr("vcs.conflict_help")));
            let split = if let (Some(left), Some(right)) = (ours, theirs) {
                let left = SharedString::from(left.clone());
                let right = SharedString::from(right.clone());
                content = content
                    .child(
                        view()
                            .w_full()
                            .flex_row()
                            .justify_between()
                            .child(heading(tr("vcs.ours")))
                            .child(heading(tr("vcs.theirs"))),
                    )
                    .child(
                        diff_view()
                            .w_full()
                            .min_w(px(0.))
                            .h(px(280.))
                            .layout(DiffLayout::Split)
                            .old_value(move || Some(left.clone()))
                            .new_value(move || Some(right.clone())),
                    );
                true
            } else {
                false
            };
            for (key, value) in [
                ("vcs.base", base),
                ("vcs.ours", ours),
                ("vcs.theirs", theirs),
            ]
            .into_iter()
            .take(if split { 1 } else { 3 })
            {
                content = content.child(heading(tr(key)));
                if let Some(text) = value {
                    content = content.child(code(text));
                } else {
                    content = content.child(note(tr("vcs.absent")));
                }
            }
        }
        Response::Preview(preview) => {
            let title = match preview.operation {
                Operation::Stage { .. } => "vcs.stage",
                Operation::Unstage { .. } => "vcs.unstage",
                Operation::Resolve { .. } => "vcs.resolve",
                Operation::Commit { .. } => "vcs.commit",
                Operation::CreateBranch { .. } => "vcs.create",
                Operation::SwitchBranch { .. } => "vcs.switch",
                Operation::MergeBranch { .. } => "vcs.merge",
                _ => "vcs.status",
            };
            content = content
                .child(heading(tr(title)))
                .child(note(tr("vcs.review")))
                .child(code(&preview.detail));
        }
        Response::Applied { .. } | Response::DelegateGit => {}
    }
    content.into_element()
}

pub(super) fn render(window: Window) -> AnyElement {
    let Some(provider) = window.provider else {
        return view().into_element();
    };
    let mut header = view()
        .flex_row()
        .items_center()
        .gap_2()
        .w_full()
        .child(heading(tr("vcs.open")))
        .child(view().flex_1())
        .child(
            secondary_button(tr("modals.cancel"), close)
                .disabled(window.busy && window.operation.as_ref().is_some_and(Operation::writes)),
        );
    if window.busy {
        header = header.child(note(tr("vcs.busy")));
    }
    let mut shell = modal_shell(840.).child(header);
    if !window.busy {
        let mut controls = view()
            .flex_row()
            .flex_wrap()
            .gap_2()
            .items_center()
            .child(action("vcs.status", Operation::Status));
        if provider.supports("history") {
            controls = controls.child(action("vcs.history", Operation::History { path: None }));
        }
        if provider.supports("branches") {
            controls = controls.child(action("vcs.branches", Operation::Branches));
        }
        if provider.supports("blame") {
            let file = window
                .operation
                .as_ref()
                .and_then(Operation::path)
                .map(str::to_owned)
                .or_else(|| {
                    store::active_file_index()
                        .and_then(store::plugin_file)
                        .map(|file| file.path.to_string().replace('\\', "/"))
                });
            if let Some(path) = file.filter(|p| vcs::valid_path(p)) {
                controls = controls.child(action("vcs.blame", Operation::Blame { path }));
            }
        }
        let mut choices = view()
            .flex_row()
            .flex_wrap()
            .gap_2()
            .items_center()
            .child(note(tr("vcs.provider")));
        for option in std::iter::once(Provider::git()).chain(vcs::providers(&catalog())) {
            let title = if option.id.is_empty() {
                option.title.clone()
            } else {
                format!("{} · {}", option.title, option.id)
            };
            let active = option.id == provider.id;
            choices = choices.child(
                secondary_button(SharedString::from(title), move || {
                    begin(option.clone(), Operation::Status)
                })
                .disabled(active),
            );
        }
        shell = shell.child(choices).child(controls);
    }
    if let Some(message) = window.notice {
        shell = shell.child(note(SharedString::from(message)));
    }
    if let Some(error) = window.error {
        shell = shell.child(
            text(SharedString::from(error))
                .text_size(px(12.))
                .text_color(|| theme().destructive),
        );
    }
    if let Some(result) = window.result {
        if let Some(path) = window.operation.as_ref().and_then(Operation::path) {
            shell = shell.child(note(SharedString::from(path.to_owned())));
        }
        shell = shell.child(scroll().min_h(px(0.)).max_h(px(400.)).w_full().child(body(
            &provider,
            &result,
            window.page,
        )));
        if matches!(result.as_ref(), Response::Preview(_)) {
            shell = shell.child(
                view()
                    .flex_row()
                    .justify_end()
                    .gap_2()
                    .child(action("vcs.back", Operation::Status))
                    .child(primary_button(tr("vcs.confirm"), confirm)),
            );
        }
    }
    modal_layer(155).child(shell).into_element()
}
