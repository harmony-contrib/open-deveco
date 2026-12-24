use super::super::manager::{heading, note};
use super::*;
use crate::editor::CodeViewTypography;
use crate::{
    controls::{icon_button, lucide_icon, primary_button, tab_list, text_field, with_context_menu},
    i18n::tr_string,
    icons::Lucide,
};
use nsh_base::{DiffLayout, diff_view, theme};
use nsh_core::LineHeight;

pub(super) const PAGE: usize = 40;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
struct ProviderTabsFocus(crate::controls::TabListState);

fn action(key: &'static str, operation: Operation) -> AnyElement {
    secondary_button(tr(key), move || run(operation.clone())).into_element()
}

/// Keep navigation local to the focused list, including repeat keys.
pub(super) fn list_keys(anchor: ElementRef, handle: impl Fn(&str) + 'static) {
    use nsh_core::element::{KeyOptions, on_key_with};
    let focused = signal(false);
    anchor.on_focus_in(move || focused.set(true));
    anchor.on_focus_out(move || focused.set(false));
    let handle = stored(handle);
    effect(move || {
        if !focused.get() {
            return;
        }
        for key in ["up", "down", "home", "end", "enter"] {
            on_key_with(
                key,
                KeyOptions {
                    for_focus: true,
                    repeat: key != "enter",
                    ..Default::default()
                },
                move |_| handle.with(|f| f(key)),
            );
        }
    });
}

pub(super) fn destination(key: &str, current: usize, count: usize) -> Option<usize> {
    let last = count.checked_sub(1)?;
    Some(match key {
        "up" => current.saturating_sub(1),
        "down" => (current + 1).min(last),
        "home" => 0,
        "end" => last,
        _ => return None,
    })
}

fn code(value: &str) -> AnyElement {
    text(SharedString::from(value.to_owned()))
        .w_full()
        .text_size(px(12.0))
        .line_height(LineHeight::Normal)
        .text_color(|| theme().foreground)
        .into_element()
}

pub(super) fn page_controls(page: usize, count: usize) -> AnyElement {
    let mut controls = view().flex_row().gap_2().items_center();
    if page > 0 {
        controls = controls.child(secondary_button(tr("vcs.previous"), || {
            crate::projects::local::<Window>().update(|w| w.page = w.page.saturating_sub(1))
        }));
    }
    if (page + 1) * PAGE < count {
        controls = controls.child(secondary_button(tr("vcs.next"), || {
            crate::projects::local::<Window>().update(|w| w.page += 1)
        }));
    }
    controls.into_element()
}

pub(super) fn branch_form(creating: Option<Signal<bool>>) -> AnyElement {
    let field = crate::projects::local::<Draft>();
    let blocked = move || {
        writing()
            || field.with(|d| {
                d.branch.trim().is_empty()
                    || (creating.is_some()
                        && store::git::branches()
                            .iter()
                            .any(|name| name == d.branch.trim()))
            })
    };
    let form = element_ref();
    let input = if let Some(creating) = creating {
        let focused = signal(false);
        form.on_focus_in(move || focused.set(true));
        form.on_focus_out(move || focused.set(false));
        effect(move || {
            if focused.get() && !crate::modals::is_open() {
                crate::modals::dismiss_on_escape(move || creating.set(false));
            }
        });
        let initial = field.with_untracked(|d| d.branch.clone());
        let end = initial.encode_utf16().count() as u32;
        crate::controls::selected_input(initial, end).1
    } else {
        text_field()
    };
    let create = move || {
        if blocked() {
            return;
        }
        let op = Operation::CreateBranch {
            name: field.get_untracked().branch.trim().to_owned(),
        };
        if let Some(creating) = creating {
            creating.set(false);
            begin(Provider::git(), op);
        } else {
            run(op);
        }
    };
    view()
        .element_ref(&form)
        .flex_row()
        .items_center()
        .gap_1()
        .w_full()
        .child(
            input
                .test_id("git.new-branch")
                .flex_1()
                .min_w(px(0.))
                .h(px(32.))
                .max_length(240)
                .placeholder(tr_string("vcs.branch_name"))
                .value(move || field.with(|d| d.branch.clone()))
                .on_change(move |text: &str| field.update(|d| d.branch = text.into()))
                .on_submit(move |_: &str| create()),
        )
        .child(
            icon_button(Lucide::Plus, tr("vcs.create"), || false, create)
                .test_id("git.create-branch")
                .disabled(blocked),
        )
        .when_some(creating, |v, creating| {
            v.child(icon_button(
                Lucide::X,
                tr("modals.cancel"),
                || false,
                move || creating.set(false),
            ))
        })
        .into_element()
}

fn body(provider: &Provider, result: &Response, page: usize, path: &str) -> AnyElement {
    let mut content = view().w_full().flex_col().gap_2().min_w(px(0.));
    let start = page * PAGE;
    match result {
        Response::Blame { lines } => {
            for line in lines.iter().skip(start).take(PAGE) {
                let id = if annotate::is_uncommitted(&line.commit) {
                    nsh_core::t!("vcs.uncommitted").to_string()
                } else {
                    line.commit.chars().take(10).collect::<String>()
                };
                let date = annotate::line_date(line);
                let root = store::git::root();
                let display_path = if path.is_empty() {
                    line.filename.clone()
                } else {
                    path.to_owned()
                };
                let action_path = if line.filename.is_empty() {
                    display_path.clone()
                } else {
                    line.filename.clone()
                };
                let press_root = root.clone();
                let press_path = action_path.clone();
                let press_commit = line.commit.clone();
                let tip_root = root.clone();
                let tip_line = (*line).clone();
                let previous_root = root.clone();
                let previous_display = display_path.clone();
                let previous_path = line.previous_path.clone().unwrap_or(display_path);
                let previous_line = (*line).clone();
                let previous = move || {
                    crate::editor::annotate::open_previous(
                        store::focused_group(),
                        previous_root.clone(),
                        previous_display.clone(),
                        previous_path.clone(),
                        &previous_line,
                    );
                };
                let items = annotate::menu_items(root, action_path, (*line).clone(), previous);
                let header = if date.is_empty() {
                    format!(
                        "{}  ·  {id}  ·  {}   {}",
                        line.line, line.author, line.summary
                    )
                } else {
                    format!(
                        "{}  ·  {id}  ·  {} · {date}   {}",
                        line.line, line.author, line.summary
                    )
                };
                let row = view()
                    .flex_col()
                    .w_full()
                    .gap_1()
                    .cursor_pointer()
                    .hover(|style| style.bg(|| theme().accent))
                    .on_press(move |_: &PressEvent| {
                        annotate::open_diff(
                            press_root.clone(),
                            press_path.clone(),
                            press_commit.clone(),
                        );
                    })
                    .tooltip(annotate::tooltip(tip_root, tip_line))
                    .child(note(SharedString::from(header)))
                    .child(code(&line.text));
                content = content.child(with_context_menu(row, items));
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
                content = content.child(branch_form(None));
            }
            for name in names.iter().skip(start).take(PAGE) {
                let mut line = view()
                    .w_full()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .child(heading(SharedString::from(name.clone())))
                    .child(view().flex_1());
                if name != current && provider.supports("deleteBranch") {
                    line = line.child(tool(
                        Lucide::Trash,
                        "vcs.delete_branch",
                        Operation::DeleteBranch { name: name.clone() },
                    ));
                }
                if name != current && provider.supports("mergeBranch") {
                    line = line.child(tool(
                        Lucide::GitMerge,
                        "vcs.merge",
                        Operation::MergeBranch { name: name.clone() },
                    ));
                }
                if name != current && !provider.id.is_empty() && provider.supports("merge") {
                    line = line.child(tool(
                        Lucide::GitMerge,
                        "vcs.merge_into",
                        Operation::Merge { name: name.clone() },
                    ));
                }
                if name != current && provider.supports("switchBranch") {
                    line = line.child(tool(
                        Lucide::ArrowRight,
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
                            .classes(crate::theme::diff_classes())
                            .w_full()
                            .min_w(px(0.))
                            .h(px(280.))
                            .layout(DiffLayout::Split)
                            .fixed_code_typography(13., 20.)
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
        _ => {}
    }
    content.into_element()
}

fn tool(icon: Lucide, key: &'static str, operation: Operation) -> AnyElement {
    icon_button(
        icon,
        tr(key),
        || false,
        move || {
            if writing() {
                return;
            }
            let transfer = matches!(
                operation,
                Operation::Fetch | Operation::Pull | Operation::Push
            );
            if transfer
                && crate::projects::local::<Window>().with_untracked(|w| {
                    w.provider
                        .as_ref()
                        .is_none_or(|provider| provider.id.is_empty())
                })
            {
                begin(Provider::git(), operation.clone());
            } else {
                run(operation.clone());
            }
        },
    )
    .disabled(writing)
    .into_element()
}

pub(crate) fn change_color(kind: ChangeKind) -> AdaptiveColor {
    match kind {
        ChangeKind::Modified | ChangeKind::Renamed => theme().ring,
        ChangeKind::Added | ChangeKind::Copied => crate::theme::role("diff-added"),
        ChangeKind::Deleted | ChangeKind::Conflicted => crate::theme::role("diff-removed"),
        ChangeKind::Untracked => crate::theme::warning(),
        ChangeKind::Ignored => theme().muted_foreground,
    }
}

// Keep one exact reviewed patch. Very large diffs use bounded text pages
// instead of building a full side-by-side document in every open pane.
pub(super) const RICH_PATCH: usize = 1024 * 1024;

fn patch_pages(patch: &str) -> Vec<std::ops::Range<usize>> {
    let mut start = 0;
    let mut pages = Vec::new();
    while start < patch.len() {
        let mut end = patch.floor_char_boundary((start + 64 * 1024).min(patch.len()));
        if end < patch.len()
            && let Some(line) = patch[start..end].rfind('\n')
        {
            end = start + line + 1;
        }
        pages.push(start..end);
        start = end;
    }
    pages
}

fn large_diff(patch: &str) -> AnyElement {
    let ranges = stored(patch_pages(patch));
    let total = ranges.with(|r| r.len());
    let data = stored(patch.to_owned());
    let page = signal(0usize);
    view()
        .size_full()
        .min_h(px(0.))
        .flex_col()
        .child(
            view()
                .w_full()
                .flex_row()
                .items_center()
                .gap_1()
                .child(
                    secondary_button(tr("vcs.previous"), move || {
                        page.update(|n| *n = n.saturating_sub(1))
                    })
                    .disabled(move || page.get() == 0),
                )
                .child(text(move || format!("{} / {total}", page.get() + 1)).text_size(px(12.)))
                .child(
                    secondary_button(tr("vcs.next"), move || {
                        page.update(|n| *n = (*n + 1).min(total - 1))
                    })
                    .disabled(move || page.get() + 1 == total),
                ),
        )
        .child(
            view()
                .w_full()
                .flex_1()
                .min_h(px(0.))
                .child(dynamic(move || {
                    let range = ranges.with(|r| r[page.get()].clone());
                    scroll().size_full().child(data.with(|s| code(&s[range])))
                })),
        )
        .into_element()
}

pub(super) fn diff(patch: &str) -> AnyElement {
    if patch.len() > RICH_PATCH {
        return large_diff(patch);
    }
    if patch.is_empty() {
        return note(tr("vcs.no_diff")).into_element();
    }
    if !patch.contains("\n@@ ") {
        return scroll().size_full().child(code(patch)).into_element();
    }
    let value = SharedString::from(patch.to_owned());
    diff_view()
        .classes(crate::theme::diff_classes())
        .soft_wrap(true)
        .size_full()
        .min_w(px(0.))
        .min_h(px(0.))
        .layout(
            if crate::projects::local::<Window>().with_untracked(|w| w.unified) {
                DiffLayout::Unified
            } else {
                DiffLayout::Split
            },
        )
        .fixed_code_typography(13., 20.)
        .patch(move || Some(value.clone()))
        .into_element()
}

fn inspect(w: &Window, patch: &Arc<str>, hunks: &[vcs::GitHunk]) -> AnyElement {
    let Some(Operation::Inspect { path, staged }) = &w.operation else {
        return diff(patch);
    };
    if hunks.is_empty() {
        return diff(patch);
    }
    if hunks.len() > 1 && w.hunk.is_none() {
        return view()
            .size_full()
            .flex_col()
            .min_h(px(0.))
            .child(
                view()
                    .flex_row()
                    .px_2()
                    .h(px(32.))
                    .items_center()
                    .child(secondary_button(tr("vcs.review_hunks"), || {
                        crate::projects::local::<Window>().update(|w| w.hunk = Some(0))
                    })),
            )
            .child(view().flex_1().w_full().min_h(px(0.)).child(diff(patch)))
            .into_element();
    }
    let index = w.hunk.unwrap_or(0).min(hunks.len() - 1);
    let selected = |action| Operation::Hunk {
        path: path.clone(),
        index,
        snapshot: patch.clone(),
        action,
    };
    let mut strip = view()
        .w_full()
        .h(px(32.))
        .px_2()
        .flex_row()
        .items_center()
        .gap_1()
        .child(
            icon_button(
                Lucide::ChevronLeft,
                tr("vcs.prev_hunk"),
                || false,
                move || {
                    crate::projects::local::<Window>()
                        .update(|w| w.hunk = Some(index.saturating_sub(1)))
                },
            )
            .disabled(index == 0),
        )
        .child(note(SharedString::from(format!(
            "{} / {}",
            index + 1,
            hunks.len()
        ))))
        .child(
            icon_button(
                Lucide::ChevronRight,
                tr("vcs.next_hunk"),
                || false,
                move || crate::projects::local::<Window>().update(|w| w.hunk = Some(index + 1)),
            )
            .disabled(index + 1 == hunks.len()),
        )
        .child(
            text(SharedString::from(hunks[index].header.clone()))
                .flex_1()
                .min_w(px(0.))
                .truncate()
                .text_size(px(11.5))
                .text_color(|| theme().muted_foreground),
        );
    if hunks.len() > 1 {
        strip = strip.child(icon_button(
            Lucide::List,
            tr("vcs.all_hunks"),
            || false,
            || crate::projects::local::<Window>().update(|w| w.hunk = None),
        ));
    }
    strip = if *staged {
        strip.child(action("vcs.unstage_hunk", selected(HunkAction::Unstage)))
    } else {
        strip
            .child(action("vcs.stage_hunk", selected(HunkAction::Stage)))
            .child(action("vcs.discard_hunk", selected(HunkAction::Discard)))
    };
    let displayed = format!(
        "{}{}",
        &patch[..hunks[0].range.start],
        &patch[hunks[index].range.clone()]
    );
    view()
        .flex_col()
        .size_full()
        .min_h(px(0.))
        .child(strip)
        .child(
            view()
                .flex_1()
                .w_full()
                .min_h(px(0.))
                .child(diff(&displayed)),
        )
        .into_element()
}

fn back_label(operation: Option<&Operation>) -> &'static str {
    if matches!(operation, Some(Operation::SaveResolution { .. })) {
        "vcs.back_merge"
    } else {
        "vcs.back"
    }
}

pub(super) fn review(plan: &vcs::Preview, error: Option<String>) -> AnyElement {
    let title = match plan.operation {
        Operation::Stage { .. } => "vcs.stage",
        Operation::Unstage { .. } => "vcs.unstage",
        Operation::Resolve { .. } => "vcs.resolve",
        Operation::Commit { .. } => "vcs.commit",
        Operation::CreateBranch { .. } => "vcs.create",
        Operation::SwitchBranch { .. } => "vcs.switch",
        Operation::MergeBranch { .. } => "vcs.merge",
        Operation::Amend { .. } => "vcs.amend",
        Operation::Track { .. } => "vcs.track",
        Operation::Merge { .. } => "vcs.merge_into",
        Operation::SaveResolution { .. } => "vcs.save_resolution",
        Operation::AbortMerge => "vcs.abort",
        Operation::CommitFile { .. } => "vcs.commit_only",
        Operation::Discard { .. } => "vcs.discard",
        Operation::Hunk {
            action: HunkAction::Discard,
            ..
        } => "vcs.discard_hunk",
        Operation::Hunk {
            action: HunkAction::Stage,
            ..
        } => "vcs.stage_hunk",
        Operation::Hunk {
            action: HunkAction::Unstage,
            ..
        } => "vcs.unstage_hunk",
        Operation::DeleteBranch { .. } => "vcs.delete_branch",
        Operation::Fetch => "vcs.fetch",
        Operation::Push => "vcs.push",
        Operation::Pull => "vcs.pull",
        Operation::Workflow(ref flow) => workflows::title(flow),
        _ => "vcs.status",
    };
    let summary = &plan.detail;
    let mut form = view()
        .flex_col()
        .size_full()
        .min_h(px(0.))
        .p_2()
        .gap_2()
        .child(heading(tr(title)))
        .child(note(tr("vcs.review")))
        .child(
            matches!(plan.operation, Operation::Merge { .. })
                .then(|| note(tr("merge_provider.review"))),
        )
        .child(
            scroll()
                .flex_1()
                .min_h(px(0.))
                .w_full()
                .child(code(summary)),
        );
    if let Some(message) = error {
        form = form.child(note(SharedString::from(message)));
    }
    let (warnings, reviewed) =
        crate::projects::local::<Window>().with(|w| (w.warnings.clone(), w.reviewed));
    let label = if warnings.is_empty() {
        "vcs.confirm"
    } else {
        form = form
            .child(
                text(tr("vcs.check_errors"))
                    .text_color(|| theme().destructive)
                    .text_size(px(12.)),
            )
            .child(
                scroll()
                    .w_full()
                    .max_h(px(130.))
                    .child(code(&warnings.join("\n"))),
            );
        if reviewed {
            "vcs.commit_anyway"
        } else {
            "vcs.review_errors"
        }
    };
    form.child(primary_button(tr(label), confirm))
        .child(secondary_button(
            tr(back_label(Some(&plan.operation))),
            back,
        ))
        .into_element()
}

pub(crate) fn toolbar() -> AnyElement {
    dynamic(|| {
        let mut bar = view().flex_row().items_center();
        let providers = vcs::providers(&catalog());
        if !providers.is_empty() {
            let selected = crate::projects::local::<Window>()
                .with(|w| w.provider.as_ref().map(|p| p.title.clone()))
                .unwrap_or_else(|| "Git".into());
            let options = std::iter::once(Provider::git())
                .chain(providers)
                .map(|p| {
                    crate::controls::menu_action(SharedString::from(p.title.clone()), move || {
                        begin(p.clone(), Operation::Status)
                    })
                    .into_element()
                })
                .collect();
            bar = bar.child(crate::controls::top_menu(
                SharedString::from(selected),
                options,
            ));
        }
        if store::git::selected().is_some()
            && crate::projects::local::<Window>().with(|w| {
                w.directory.is_none() && w.provider.as_ref().is_none_or(|p| p.id.is_empty())
            })
        {
            bar = bar
                .child(preview::toggle::<false>())
                .child(tool(Lucide::CloudDownload, "vcs.fetch", Operation::Fetch))
                .child(tool(Lucide::ArrowDownToLine, "vcs.pull", Operation::Pull))
                .child(tool(Lucide::ArrowUpFromLine, "vcs.push", Operation::Push));
        }
        bar.child(
            crate::controls::command_button(
                Lucide::RefreshCw,
                "explorer.refresh",
                || false,
                || {
                    // Native status is already delivered by the rescan's GitStatus
                    // request. A second submit marks the window busy and prevents
                    // live_status from publishing that snapshot (including errors).
                    if crate::projects::local::<Window>().with_untracked(|w| {
                        current(w) && w.provider.as_ref().is_some_and(|p| !p.id.is_empty())
                    }) {
                        run(Operation::Status);
                    } else {
                        store::git::rescan();
                    }
                },
            )
            .test_id("vcs-reload"),
        )
        .into_element()
    })
    .into_element()
}

pub(super) fn render(w: Window, cursor: tree::Cursor, list_mode: bool) -> AnyElement {
    let Some(provider) = w.provider.as_ref() else {
        return view().into_element();
    };
    let native = provider.id.is_empty();
    let tabs = (!native).then(|| {
        let focus = crate::projects::local::<ProviderTabsFocus>();
        let mut tabs = tab_list(
            move || focus.with(|state| state.0),
            move |state| focus.set(ProviderTabsFocus(state)),
        );
        for (key, op) in [
            ("vcs.changes", Operation::Status),
            ("vcs.log", Operation::History { path: None }),
            ("vcs.branches", Operation::Branches),
        ] {
            if provider.supports(op.name()) {
                let active = matches!(
                    (&op, w.sidebar.as_deref()),
                    (Operation::Status, None | Some(Response::Status { .. }))
                        | (
                            Operation::Graph | Operation::History { .. },
                            Some(Response::Graph { .. } | Response::History { .. })
                        )
                        | (Operation::Branches, Some(Response::Branches { .. }))
                );
                let operation = op.clone();
                tabs = tabs.tab(tr(key), move || active, move || run(operation.clone()));
            }
        }
        tabs.into_element()
            .test_id("vcs-provider-tabs")
            .gap_1()
            .h(px(32.))
            .px_1()
    });
    let mut shell = view()
        .flex_1()
        .w_full()
        .min_w(px(0.))
        .min_h(px(0.))
        .flex_col();
    if native && repositories::multiple() {
        shell = shell.child(repositories::picker());
    }
    if let Some(tabs) = tabs {
        shell = shell.child(tabs);
    } else if w.directory.is_none() && !matches!(w.result.as_deref(), Some(Response::Preview(_))) {
        shell = shell.child(
            view()
                .w_full()
                .h(px(35.))
                .flex_shrink_0()
                .justify_center()
                .border_b_1()
                .border_color(|| theme().sidebar_border)
                .child(workflows::tabs(&w)),
        );
        if let Some(state) = store::git::progress() {
            shell = shell.child(workflows::banner(state));
        }
    }
    if native
        && w.directory.is_none()
        && w.changes.iter().any(|c| c.status == ChangeKind::Conflicted)
        && !matches!(w.result.as_deref(), Some(Response::Preview(_)))
    {
        shell = shell.child(view().w_full().px_2().py_1().child(secondary_button(
            tr("vcs.conflict_list"),
            merge::show_conflicts,
        )));
    }
    if w.busy {
        shell = shell.child(note(tr("vcs.busy")));
    }
    let content = if let Some(Response::Preview(plan)) = w.result.as_deref() {
        review(plan, w.error.clone())
    } else if let Some(error) = &w.error {
        view()
            .size_full()
            .min_h(px(0.))
            .p_2()
            .gap_2()
            .flex_col()
            .child(
                scroll().flex_1().w_full().child(
                    text(SharedString::from(error.clone()))
                        .text_size(px(12.))
                        .text_color(|| theme().destructive),
                ),
            )
            .child(secondary_button(tr(back_label(w.operation.as_ref())), back))
            .into_element()
    } else {
        match w.sidebar.as_deref() {
            Some(data @ (Response::History { .. } | Response::Branches { .. })) => scroll()
                .size_full()
                .child(view().w_full().p_2().child(body(
                    provider,
                    data,
                    w.page,
                    w.operation.as_ref().and_then(Operation::path).unwrap_or(""),
                )))
                .into_element(),
            Some(Response::Snapshot(vcs::Snapshot::Changes(items))) => {
                workflows::saved(w.saved_shelf, items)
            }
            _ => tree::changes(&w, provider, cursor, list_mode),
        }
    };
    shell = shell.child(
        view()
            .flex_1()
            .w_full()
            .min_h(px(0.))
            .min_w(px(0.))
            .child(content),
    );
    if let Some(message) = w.notice {
        shell = shell.child(note(SharedString::from(message)));
    }
    shell.into_element()
}

pub(super) fn detail(w: &Window) -> AnyElement {
    let (Some(provider), Some(data)) = (&w.provider, &w.result) else {
        return view().into_element();
    };
    let path = w.operation.as_ref().and_then(Operation::path).unwrap_or("");
    let label = if path.is_empty() {
        provider.title.clone()
    } else {
        path.to_owned()
    };
    let mut header = view()
        .flex_row()
        .w_full()
        .px_2()
        .h(px(36.))
        .gap_2()
        .items_center()
        .bg(|| theme().card)
        .border_b_1()
        .border_color(|| theme().border)
        .child(lucide_icon(Lucide::GitCompare, 15., || color(theme().ring)))
        .child(
            text(SharedString::from(label))
                .flex_1()
                .min_w(px(0.))
                .truncate()
                .text_size(px(12.5))
                .text_color(|| theme().foreground),
        );
    let patch = match data.as_ref() {
        Response::Diff { patch } => Some(patch.as_str()),
        Response::Patch { patch, .. } => Some(patch.as_ref()),
        Response::Preview(plan) => plan.patch.as_deref(),
        _ => None,
    };
    if patch.is_some_and(|text| text.contains("\n@@ ")) {
        let unified = w.unified;
        header = header.child(icon_button(
            if unified {
                Lucide::Columns2
            } else {
                Lucide::Rows2
            },
            tr(if unified { "vcs.split" } else { "vcs.unified" }),
            || false,
            || crate::projects::local::<Window>().update(|w| w.unified = !w.unified),
        ));
    }
    if !path.is_empty()
        && provider.supports("blame")
        && !matches!(data.as_ref(), Response::Preview(_))
    {
        header = header.child(tool(
            Lucide::UserRound,
            "vcs.blame",
            Operation::Blame {
                path: path.to_owned(),
            },
        ));
    }
    header = header.child(icon_button(
        Lucide::X,
        tr("modals.close"),
        || false,
        close_detail,
    ));
    let content = match data.as_ref() {
        Response::Diff { patch } => diff(patch),
        Response::Patch { patch, hunks } => inspect(w, patch, hunks),
        Response::Preview(plan) => match &plan.patch {
            Some(patch) => diff(patch),
            None => scroll()
                .size_full()
                .child(code(&plan.detail))
                .into_element(),
        },
        _ => scroll()
            .size_full()
            .child(
                view()
                    .w_full()
                    .p_2()
                    .child(body(provider, data, w.page, path)),
            )
            .into_element(),
    };
    view()
        .size_full()
        .min_w(px(0.))
        .min_h(px(0.))
        .flex_col()
        .child(header)
        .child(view().w_full().flex_1().min_h(px(0.)).child(content))
        .into_element()
}

#[test]
fn large_diff_pages_preserve_utf8_and_unbroken_lines() {
    let patch = format!(
        "diff --git a/x b/x\n@@ -0,0 +1 @@\n+{}\n tail\n",
        "字".repeat(400_001)
    );
    let pages = patch_pages(&patch);
    assert!(pages.len() > 2);
    assert!(pages.iter().all(|page| page.len() <= 64 * 1024));
    assert_eq!(
        pages.into_iter().map(|r| &patch[r]).collect::<String>(),
        patch
    );
}
