//! A refactoring can only be applied after a successful, current preview.
use crate::controls::{
    modal_layer, modal_shell, primary_button, secondary_button, state_checkbox, text_field,
};
use crate::i18n::{tr, tr_string};
use crate::icons::Lucide;
use crate::store::{self, refactor as model};
use nsh_base::theme;
use nsh_core::prelude::*;
use open_deveco_core::RefactorConflictKind;
use std::collections::BTreeSet;

pub fn refactor_dialog() -> impl IntoElement {
    super::dismiss_on_escape(model::close);
    let title = || {
        let title = model::title();
        if title.is_empty() {
            tr("refactor.open")()
        } else {
            title
        }
    };
    modal_layer(
        title,
        125,
        modal_shell(600.0)
            .child(
                text(title)
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_size(px(14.))
                    .text_color(|| theme().popover_foreground),
            )
            .child(when(
                || model::title().is_empty(),
                || {
                    scroll().w_full().max_h(px(300.)).child(dynamic(|| {
                        let choices = model::options();
                        let mut actions = view().flex_col().gap_2().w_full();
                        if choices.iter().any(|item| item.3) {
                            actions = actions.child(
                                text(tr("refactor.select"))
                                    .text_size(px(12.))
                                    .text_color(|| theme().muted_foreground),
                            );
                        }
                        for (index, title, _, disabled) in choices {
                            actions = actions.child(
                                secondary_button(SharedString::from(title), move || {
                                    model::choose(index)
                                })
                                .disabled(disabled),
                            );
                        }
                        actions.into_element()
                    }))
                },
            ))
            .child(when(model::needs_parameter, || {
                text_field()
                    .w_full()
                    .h(px(32.))
                    .auto_focus(true)
                    .value(model::parameter)
                    .on_change(model::set_parameter)
                    .submit_behavior(SubmitBehavior::Submit)
                    .on_submit(|_: &str| {
                        if !model::pending() && !model::parameter().trim().is_empty() {
                            model::submit()
                        }
                    })
                    .placeholder(tr_string("refactor.parameter"))
            }))
            .child(when(model::pending, || {
                text(tr("refactor.pending"))
                    .text_size(px(12.))
                    .text_color(|| theme().muted_foreground)
            }))
            .child(when(
                || model::error().is_some(),
                || {
                    text(|| model::error().unwrap_or_default())
                        .text_size(px(12.))
                        .text_color(|| theme().destructive)
                },
            ))
            .child(
                view()
                    .flex_row()
                    .items_center()
                    .justify_end()
                    .gap_2()
                    .child(secondary_button(tr("modals.cancel"), model::close))
                    .child(when(
                        || model::needs_parameter() || model::error().is_some(),
                        || {
                            primary_button(tr("modals.plugin_rename_preview"), model::submit)
                                .disabled(|| {
                                    model::pending()
                                        || (model::needs_parameter()
                                            && model::parameter().trim().is_empty())
                                })
                        },
                    )),
            ),
    )
}

fn conflict_key(kind: RefactorConflictKind) -> &'static str {
    match kind {
        RefactorConflictKind::ReadOnlyFile => "refactor.conflict_readonly",
        RefactorConflictKind::DuplicateName => "refactor.conflict_duplicate",
        RefactorConflictKind::BreaksExport => "refactor.conflict_export",
        RefactorConflictKind::StaleFile => "refactor.conflict_stale",
        RefactorConflictKind::InvalidEdit => "refactor.conflict_invalid",
    }
}

pub fn refactor_preview_dialog() -> impl IntoElement {
    super::dismiss_on_escape(store::close_refactor_preview);
    modal_layer(
        tr("refactor.preview_title"),
        126,
        modal_shell(960.0)
            .h(px(620.))
            .max_h(relative(0.92))
            .child(
                view()
                    .w_full()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        text(tr("refactor.preview_title"))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_size(px(14.))
                            .text_color(|| theme().popover_foreground),
                    ),
            )
            .child(dynamic(|| {
                let Some(session) = store::refactor_preview_session() else {
                    return view().into_element();
                };
                let preview = session.preview.clone();
                let selectable: BTreeSet<_> = preview
                    .files
                    .iter()
                    .filter(|file| !file.is_conflicted())
                    .map(|file| file.path.clone())
                    .collect();
                let selected_count = session
                    .selected
                    .iter()
                    .filter(|path| selectable.contains(*path))
                    .count();
                let all_state = open_deveco_core::tri_state(selectable.len(), selected_count);
                let mut tree = view().w_full().flex_col().gap_0p5();
                for (index, file) in preview.files.iter().enumerate() {
                    let path = file.path.clone();
                    let checkbox_path = path.clone();
                    let select_path = path.clone();
                    let active = index == session.active;
                    let conflicted = file.is_conflicted();
                    let (added, removed) = store::refactor_diff_counts(&file.before, &file.after);
                    let display = path
                        .strip_prefix(store::current_project_root())
                        .unwrap_or(&path)
                        .to_string_lossy()
                        .into_owned();
                    let row = view()
                        .w_full()
                        .flex_row()
                        .items_center()
                        .gap_1()
                        .rounded(px(3.))
                        .style_when(active, |s| s.bg(|| theme().accent))
                        .hover(|s| s.bg(|| theme().accent))
                        .child(
                            state_checkbox(
                                SharedString::default,
                                move || {
                                    if store::refactor_preview_session()
                                        .is_some_and(|s| s.is_selected(&checkbox_path))
                                    {
                                        nsh_core::Checked::True
                                    } else {
                                        nsh_core::Checked::False
                                    }
                                },
                                move || conflicted,
                                move |value| {
                                    store::set_refactor_preview_file_selected(&select_path, value)
                                },
                            )
                            .test_id(&format!("refactor.file.checkbox.{index}")),
                        )
                        .child(
                            crate::controls::button()
                                .test_id(&format!("refactor.file.{index}"))
                                .flex_1()
                                .min_w(px(0.))
                                .h(px(28.))
                                .px_1()
                                .flex_row()
                                .items_center()
                                .justify_start()
                                .gap_1p5()
                                .on_press(move || store::select_refactor_preview_file(index))
                                .child(crate::controls::lucide_icon(
                                    if conflicted {
                                        Lucide::TriangleExclamationPoint
                                    } else {
                                        Lucide::FileCode
                                    },
                                    14.,
                                    move || {
                                        color(if conflicted {
                                            theme().destructive
                                        } else {
                                            theme().muted_foreground
                                        })
                                    },
                                ))
                                .child(
                                    text(SharedString::from(display))
                                        .flex_1()
                                        .min_w(px(0.))
                                        .truncate()
                                        .text_size(px(12.))
                                        .text_color(|| theme().foreground),
                                )
                                .child(
                                    text(SharedString::from(format!("+{added}")))
                                        .text_size(px(10.5))
                                        .text_color(crate::theme::success),
                                )
                                .child(
                                    text(SharedString::from(format!("-{removed}")))
                                        .text_size(px(10.5))
                                        .text_color(|| theme().destructive),
                                ),
                        );
                    tree = tree.child(row);
                }
                let active_file = session.active_file().cloned();
                let mut right = view()
                    .flex_1()
                    .min_w(px(0.))
                    .min_h(px(0.))
                    .h_full()
                    .flex_col()
                    .gap_1();
                if let Some(file) = active_file {
                    let path = file.path.clone();
                    let display = path
                        .strip_prefix(store::current_project_root())
                        .unwrap_or(&path)
                        .to_string_lossy()
                        .into_owned();
                    let mut views = view().flex_row().items_center().gap_1();
                    for (view_mode, key) in [
                        (store::PreviewView::Diff, "refactor.diff"),
                        (store::PreviewView::Before, "refactor.before"),
                        (store::PreviewView::After, "refactor.after"),
                    ] {
                        let selected = session.view == view_mode;
                        views = views.child(
                            crate::controls::button()
                                .test_id(&format!("refactor.view.{key}"))
                                .h(px(26.))
                                .px_2()
                                .selected(move || selected)
                                .style_when(move || selected, |s| s.bg(|| theme().accent))
                                .on_press(move || store::set_refactor_preview_view(view_mode))
                                .child(
                                    text(tr(key))
                                        .text_size(px(12.))
                                        .text_color(|| theme().foreground),
                                ),
                        );
                    }
                    if session.view == store::PreviewView::Diff {
                        views = views.child(
                            crate::controls::button()
                                .test_id("refactor.unified")
                                .h(px(26.))
                                .px_2()
                                .on_press(store::toggle_refactor_preview_unified)
                                .child(
                                    text(if session.unified {
                                        tr("refactor.unified")()
                                    } else {
                                        tr("refactor.split")()
                                    })
                                    .text_size(px(12.))
                                    .text_color(|| theme().muted_foreground),
                                ),
                        );
                    }
                    right = right.child(
                        view()
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .child(
                                text(SharedString::from(display))
                                    .flex_1()
                                    .min_w(px(0.))
                                    .truncate()
                                    .text_size(px(12.5))
                                    .font_weight(FontWeight::SEMIBOLD),
                            )
                            .child(views),
                    );
                    let language = file
                        .path
                        .extension()
                        .and_then(|ext| ext.to_str())
                        .map(|ext| match ext {
                            "ets" => "ets",
                            "ts" => "typescript",
                            "js" => "javascript",
                            "cpp" | "cc" | "cxx" | "h" | "hpp" => "cpp",
                            "rs" => "rust",
                            "json" | "json5" => "json5",
                            _ => "txt",
                        })
                        .unwrap_or("txt");
                    let body = match session.view {
                        store::PreviewView::Diff => crate::controls::code::diff_preview(
                            "refactor-diff",
                            file.before.clone(),
                            file.after.clone(),
                            session.unified,
                            360.0,
                        ),
                        store::PreviewView::Before => crate::controls::code::code_block(
                            "refactor-before",
                            file.before.clone(),
                            language,
                            40,
                        ),
                        store::PreviewView::After => crate::controls::code::code_block(
                            "refactor-after",
                            file.after.clone(),
                            language,
                            40,
                        ),
                    };
                    right = right.child(
                        scroll()
                            .flex_1()
                            .min_h(px(0.))
                            .w_full()
                            .border_1()
                            .border_color(|| theme().border)
                            .rounded(px(4.))
                            .child(body),
                    );
                } else {
                    right = right.child(
                        text(tr("refactor.no_changes"))
                            .text_size(px(12.))
                            .text_color(|| theme().muted_foreground),
                    );
                }
                let conflicts = if preview.conflicts.is_empty() {
                    None
                } else {
                    let mut list = view().flex_col().gap_1();
                    for conflict in &preview.conflicts {
                        let path = conflict
                            .file
                            .as_ref()
                            .map(|path| format!("{}: ", path.display()))
                            .unwrap_or_default();
                        list = list.child(
                            view()
                                .flex_row()
                                .items_start()
                                .gap_1()
                                .child(crate::controls::lucide_icon(
                                    Lucide::TriangleExclamationPoint,
                                    13.,
                                    || color(theme().destructive),
                                ))
                                .child(
                                    text(SharedString::from(format!(
                                        "{}{} — {}",
                                        path,
                                        tr(conflict_key(conflict.kind))(),
                                        conflict.detail
                                    )))
                                    .flex_1()
                                    .min_w(px(0.))
                                    .text_size(px(11.))
                                    .whitespace_normal()
                                    .text_color(|| theme().destructive),
                                ),
                        );
                    }
                    Some(
                        view()
                            .w_full()
                            .p_1()
                            .rounded(px(4.))
                            .bg(|| theme().destructive.opacity(0.08))
                            .flex_col()
                            .gap_0p5()
                            .child(
                                text(tr("refactor.conflicts_title"))
                                    .text_size(px(11.5))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(|| theme().destructive),
                            )
                            .child(scroll().w_full().max_h(px(70.)).child(list)),
                    )
                };
                let mut left = view()
                    .w(px(300.))
                    .flex_shrink_0()
                    .h_full()
                    .flex_col()
                    .gap_1()
                    .pr_2()
                    .border_r_1()
                    .border_color(|| theme().border);
                if let Some(conflicts) = conflicts {
                    left = left.child(conflicts);
                }
                left = left
                    .child(
                        view()
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .child(
                                state_checkbox(
                                    tr("refactor.select_all"),
                                    move || match all_state {
                                        open_deveco_core::CheckState::Checked => {
                                            nsh_core::Checked::True
                                        }
                                        open_deveco_core::CheckState::Mixed => {
                                            nsh_core::Checked::Mixed
                                        }
                                        open_deveco_core::CheckState::Unchecked => {
                                            nsh_core::Checked::False
                                        }
                                    },
                                    || false,
                                    move |value| {
                                        if value {
                                            store::select_all_refactor_preview(true)
                                        } else {
                                            store::select_all_refactor_preview(false)
                                        }
                                    },
                                )
                                .test_id("refactor.select_all"),
                            )
                            .child(
                                text(SharedString::from(nsh_core::t!(
                                    "refactor.files_count",
                                    count = selected_count
                                )))
                                .text_size(px(11.))
                                .text_color(|| theme().muted_foreground),
                            ),
                    )
                    .child(scroll().flex_1().min_h(px(0.)).w_full().child(tree));
                view()
                    .w_full()
                    .flex_1()
                    .min_h(px(0.))
                    .flex_col()
                    .gap_2()
                    .child(
                        view()
                            .w_full()
                            .flex_1()
                            .min_h(px(0.))
                            .flex_row()
                            .gap_2()
                            .child(left)
                            .child(right),
                    )
                    .child(when(
                        || {
                            store::refactor_preview_session()
                                .and_then(|s| s.error)
                                .is_some()
                        },
                        || {
                            text(|| {
                                store::refactor_preview_session()
                                    .and_then(|s| s.error)
                                    .unwrap_or_default()
                            })
                            .text_size(px(12.))
                            .text_color(|| theme().destructive)
                        },
                    ))
                    .child(
                        view()
                            .w_full()
                            .flex_row()
                            .items_center()
                            .justify_end()
                            .gap_2()
                            .child(secondary_button(
                                tr("modals.cancel"),
                                store::close_refactor_preview,
                            ))
                            .child(
                                primary_button(
                                    tr("refactor.do_refactor"),
                                    store::apply_refactor_preview_selected,
                                )
                                .test_id("refactor.do")
                                .disabled(|| !store::refactor_preview_can_apply()),
                            ),
                    )
                    .into_element()
            })),
    )
}

pub fn undo_dialog() -> impl IntoElement {
    super::dismiss_on_escape(store::cancel_undo_prompt);
    modal_layer(
        tr("refactor.undo_title"),
        127,
        modal_shell(520.0).child(dynamic(|| {
            let Some(prompt) = store::undo_prompt() else {
                return view().into_element();
            };
            let mut body = view()
                .w_full()
                .flex_col()
                .gap_2()
                .child(
                    text(SharedString::from(nsh_core::t!(
                        "refactor.undo_confirm",
                        name = prompt.label.clone(),
                        count = prompt.files.len()
                    )))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_size(px(14.))
                    .text_color(|| theme().popover_foreground),
                )
                .child(
                    text(tr("refactor.affected_files"))
                        .text_size(px(12.))
                        .text_color(|| theme().muted_foreground),
                );
            let mut files = view().flex_col().gap_0p5().w_full();
            for file in &prompt.files {
                files = files.child(
                    text(SharedString::from(
                        file.strip_prefix(store::current_project_root())
                            .unwrap_or(file)
                            .display()
                            .to_string(),
                    ))
                    .text_size(px(12.))
                    .text_color(|| theme().foreground),
                );
            }
            body = body.child(scroll().w_full().max_h(px(130.)).child(files));
            if !prompt.conflicts.is_empty() {
                let mut conflicts = view().flex_col().gap_0p5().w_full();
                for file in &prompt.conflicts {
                    conflicts = conflicts.child(
                        text(SharedString::from(file.display().to_string()))
                            .text_size(px(11.5))
                            .text_color(|| theme().destructive),
                    );
                }
                body = body
                    .child(
                        text(tr("refactor.undo_conflicts"))
                            .text_size(px(12.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(|| theme().destructive),
                    )
                    .child(conflicts);
            }
            let finished = prompt.result.is_some();
            body.child(
                view()
                    .w_full()
                    .flex_row()
                    .justify_end()
                    .gap_2()
                    .child(
                        secondary_button(
                            if finished {
                                tr("modals.close")
                            } else {
                                tr("modals.cancel")
                            },
                            store::cancel_undo_prompt,
                        )
                        .test_id("undo.close"),
                    )
                    .child(when(
                        move || !finished,
                        || {
                            primary_button(tr("refactor.undo_button"), store::confirm_undo_prompt)
                                .test_id("undo.confirm")
                        },
                    )),
            )
            .into_element()
        })),
    )
}
