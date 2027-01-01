//! A review is immutable. Closing it or cancelling the native save dialog
//! does not restore files, create another revision or change the selection.
use super::*;
use crate::controls::{modal_layer, state_checkbox};
use nsh_core::{
    element::list,
    file_dialog::{FileFilter, SaveDialog},
};
use timeline::{differences, message, row};

impl History {
    fn check(self, plan: &Review) -> bool {
        let paths = plan
            .files
            .iter()
            .map(|item| plan.root.join(&item.revision.path))
            .collect::<std::collections::HashSet<_>>();
        let result = if plan.mode == ReviewMode::Rollback {
            store::check_history_targets(&paths, false)
        } else if store::has_dirty_path(|p| paths.contains(p)) {
            Err(nsh_core::t!("history_tools.unsaved"))
        } else {
            Ok(())
        };
        if let Err(message) = result {
            self.error.set(message);
            return false;
        }
        true
    }

    pub(super) fn review(self, mode: ReviewMode) {
        let Some(id) = self.selected.get_untracked() else {
            return;
        };
        if self.dialog.get_untracked() != Dialog::Browse || self.loading.get_untracked() {
            return;
        }
        self.request(
            false,
            move |p, t| p.review_local_history(&t.root, &t.path, t.directory, id, mode),
            move |plan| {
                if self.dialog.get_untracked() != Dialog::Browse {
                    return;
                }
                if plan.files.is_empty() {
                    self.error.set(nsh_core::t!("history_tools.equal"));
                } else if self.check(&plan) {
                    self.plan.set(Some(Arc::new(plan)));
                    self.prompt(Dialog::Review);
                }
            },
        );
    }
    fn confirm(self, reverse: bool) {
        let Some(plan) = self.plan.get_untracked() else {
            return;
        };
        if self.writing.get_untracked() || !self.check(&plan) {
            return;
        }
        if plan.mode == ReviewMode::Rollback {
            let encodings = plan
                .files
                .iter()
                .map(|item| (plan.root.join(&item.revision.path), item.revision.encoding))
                .collect::<Vec<_>>();
            self.request(
                true,
                move |p, t| p.apply_history_review(&t.root, &plan),
                move |paths| {
                    store::history_restored_encoded(&paths, None, &encodings);
                    store::close_local_history_modal();
                },
            );
            return;
        }
        let picker = SaveDialog::new()
            .title(nsh_core::t!("history_tools.patch"))
            .file_name("changes.patch")
            .filter(FileFilter::new("*.patch / *.diff", ["patch", "diff"]));
        self.error.set(String::new());
        self.writing.set(true);
        self.owner.run(|| {
            spawn(async move {
                let result = pick_save_path(picker).await;
                if !self.owner.is_live()
                    || store::local_history_modal().as_ref() != Some(&self.target.get())
                {
                    return;
                }
                self.writing.set(false);
                match result {
                    Ok(Some(path)) => {
                        if store::workspace_folders()
                            .iter()
                            .any(|root| path.starts_with(root))
                        {
                            self.error.set(nsh_core::t!("history_tools.outside"));
                            return;
                        }
                        if !self.check(&plan) {
                            return;
                        }
                        self.request(
                            true,
                            move |p, t| p.export_history_patch(&t.root, &plan, &path, reverse),
                            move |()| {
                                self.cancel();
                                store::set_status_custom(nsh_core::t!("history_tools.saved"));
                            },
                        );
                    }
                    Ok(None) => {}
                    Err(error) => self.error.set(error.to_string()),
                }
            })
        });
    }
}

pub(super) fn panel(h: History, plan: Arc<Review>) -> impl IntoElement {
    let patch = plan.mode == ReviewMode::Patch;
    let (title, description, submit) = if patch {
        (
            "history_tools.patch",
            "history_tools.outside",
            "history_tools.export",
        )
    } else {
        (
            "history_tools.rollback",
            "history_tools.review",
            "history_tools.revert",
        )
    };
    let count = plan.files.len();
    let selected = signal(0usize);
    let reverse = signal(false);
    let files = plan.clone();
    let names = plan.clone();
    let focus = crate::controls::rows::Rows::new();
    let list = list(
        move || count,
        move |pos| {
            let index = pos.index();
            let path = files.files[index].revision.path.clone();
            let active = move || selected.get() == index;
            let anchor = element_ref();
            anchor.on_focus_in(move || {
                if !h.writing.get_untracked() && selected.get_untracked() != index {
                    selected.set(index);
                }
            });
            focus
                .node(move || index, 0, anchor, || None, || {})
                .test_id(&format!("history-review-{index}"))
                .accessibility_label(SharedString::from(path.clone()))
                .w_full()
                .h(px(31.))
                .px_2()
                .justify_start()
                .selected(active)
                .disabled(move || h.writing.get())
                .bg(move || crate::controls::item_background(active(), false))
                .hover(move |s| s.bg(move || crate::controls::item_background(active(), true)))
                .on_press(move || selected.set(index))
                .child(
                    text(SharedString::from(path))
                        .text_size(px(12.))
                        .truncate()
                        .text_color(move || {
                            if active() {
                                theme().sidebar_primary_foreground
                            } else {
                                theme().foreground
                            }
                        }),
                )
        },
    )
    .estimated_item_size(px(31.))
    .flex_1()
    .min_h(px(0.))
    .w_full();
    let content = view()
        .flex_1()
        .flex_col()
        .min_h(px(0.))
        .min_w(px(0.))
        .child(diff_layout_toggle_bar(
            move || {
                let item = &names.files[selected.get()];
                if item.exists {
                    return SharedString::from(item.revision.path.clone());
                }
                let verb = if patch && !reverse.get() {
                    nsh_core::t!("history_tools.delete_path")
                } else {
                    nsh_core::t!("history_tools.new_path")
                };
                SharedString::from(format!("{} · {verb}", item.revision.path))
            },
            move || h.layout.get(),
            move |mode| h.layout.set(mode),
        ))
        .child(dynamic(move || {
            let item = &plan.files[selected.get()];
            let Some(old) = item.text.clone() else {
                let key = if item.revision.kind == Kind::Directory {
                    "history_tools.directory"
                } else {
                    "history_tools.binary"
                };
                return text(tr(key)).text_size(px(13.)).into_element();
            };
            let current = item.current.clone().unwrap_or_default();
            let (before, after) = if patch && !reverse.get() {
                (old, current)
            } else {
                (current, old)
            };
            differences(h, Path::new(&item.revision.path), before, after, true).into_element()
        }));
    let mut footer = row();
    if patch {
        footer = footer.child(state_checkbox(
            tr("history_tools.reverse"),
            move || {
                if reverse.get() {
                    nsh_core::Checked::True
                } else {
                    nsh_core::Checked::False
                }
            },
            move || h.writing.get(),
            move |v| reverse.set(v),
        ));
    }
    let panel = modal_shell(904.)
        .h(px(560.))
        .child(
            text(tr(title))
                .text_size(px(15.))
                .font_weight(FontWeight::SEMIBOLD),
        )
        .child(text(tr(description)).text_size(px(13.)))
        .child(
            view()
                .flex_row()
                .flex_1()
                .min_h(px(0.))
                .w_full()
                .gap_2()
                .child(
                    view()
                        .w(px(238.))
                        .flex_col()
                        .min_h(px(0.))
                        .border_r_1()
                        .border_color(|| theme().border)
                        .child(
                            text(move || {
                                SharedString::from(format!(
                                    "{} ({count})",
                                    nsh_core::t!("history_tools.changes")
                                ))
                            })
                            .text_size(px(12.)),
                        )
                        .child(list),
                )
                .child(content),
        )
        .child(when(move || !h.error.get().is_empty(), move || message(h)))
        .child(
            footer
                .child(view().flex_1())
                .child(
                    secondary_button(tr("modals.cancel"), move || h.cancel())
                        .test_id("history-review-cancel")
                        .disabled(move || h.writing.get()),
                )
                .child(
                    primary_button(tr(submit), move || h.confirm(reverse.get_untracked()))
                        .test_id("history-review-commit")
                        .disabled(move || h.writing.get()),
                ),
        );
    modal_layer(tr(title), 135, panel)
}
