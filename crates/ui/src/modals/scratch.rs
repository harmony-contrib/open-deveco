//! Modal workflow for creating, renaming and deleting scratch files.
use nsh_base::theme;
use nsh_core::prelude::*;

use crate::controls::{
    modal_backdrop, modal_shell, primary_button, secondary_button, text_field, tool_title,
};
use crate::i18n::tr;
use crate::icons::Lucide;
use crate::store::scratch::{self, Action};

pub(crate) fn dialog() -> impl IntoElement {
    when(scratch::dialog_open, || {
        crate::modals::dismiss_on_escape(scratch::close);
        let action = scratch::action();
        let title_key = match &action {
            Some(Action::Create) => "scratch.new_title",
            Some(Action::Rename { .. }) => "scratch.rename_title",
            Some(Action::Delete { .. }) => "scratch.delete_title",
            None => "scratch.new_title",
        };
        let icon = match &action {
            Some(Action::Delete { .. }) => Lucide::Trash,
            Some(Action::Rename { .. }) => Lucide::Pencil,
            _ => Lucide::FilePlus,
        };
        let mut shell = modal_shell(440.)
            .test_id("scratch-dialog")
            .child(tool_title(icon, tr(title_key)));
        match action {
            Some(Action::Delete { name, .. }) => {
                shell = shell
                    .child(
                        text(move || format!("{} {name}", nsh_core::t!("scratch.delete_hint")))
                            .w_full()
                            .text_size(px(13.))
                            .text_color(|| theme().foreground),
                    )
                    .child(
                        view()
                            .w_full()
                            .flex_row()
                            .justify_end()
                            .gap_2()
                            .child(secondary_button(tr("modals.cancel"), scratch::close))
                            .child(primary_button(tr("scratch.delete_confirm"), || {
                                scratch::confirm();
                            })),
                    );
            }
            _ => {
                shell = shell
                    .child(
                        text(tr("scratch.name_hint"))
                            .w_full()
                            .text_size(px(12.))
                            .text_color(|| theme().muted_foreground),
                    )
                    .child(
                        text_field()
                            .test_id("scratch-name-input")
                            .w_full()
                            .value(scratch::draft)
                            .on_change(|value: &str| scratch::set_draft(value.to_owned()))
                            .on_submit(|_: &str| {
                                scratch::confirm();
                            }),
                    );
                shell = shell.child(when(
                    || scratch::error().is_some(),
                    || {
                        text(scratch::error().unwrap_or_default())
                            .test_id("scratch-error")
                            .w_full()
                            .text_size(px(12.))
                            .text_color(|| theme().destructive)
                    },
                ));
                shell = shell.child(
                    view()
                        .w_full()
                        .flex_row()
                        .justify_end()
                        .gap_2()
                        .child(secondary_button(tr("modals.cancel"), scratch::close))
                        .child(primary_button(tr("modals.ok"), || {
                            scratch::confirm();
                        })),
                );
            }
        }
        modal_backdrop(tr(title_key), shell)
    })
}
