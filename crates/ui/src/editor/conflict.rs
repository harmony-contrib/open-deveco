//! Non-destructive resolution dialog when saving a file whose on-disk contents
//! changed outside the IDE after being loaded or last saved.
use crate::{
    controls::{modal_layer, modal_shell, popup_tabs, primary_button, secondary_button},
    i18n::tr,
    plugins::EditorTarget,
    store,
};
use nsh_base::theme;
use nsh_core::prelude::*;

pub(crate) fn is_open() -> bool {
    store::disk_conflict_open()
}

fn cancel() {
    store::close_disk_conflict();
    crate::projects::after_render(|| EditorTarget::active().focus_source());
}

pub(crate) fn dialog() -> impl IntoElement {
    let compare_button = element_ref();
    let reload_button = element_ref();
    let keep_button = element_ref();
    let cancel_button = element_ref();
    popup_tabs(vec![
        compare_button,
        reload_button,
        cancel_button,
        keep_button,
    ]);
    crate::modals::dismiss_on_escape(cancel);
    // Focus Compare by default so accidental Return never discards or overwrites edits.
    crate::projects::after_render(move || compare_button.focus());

    let message = move || {
        let file = store::disk_conflict().map(|c| c.label).unwrap_or_default();
        SharedString::from(nsh_core::t!("editor.conflict.message", file = file).to_string())
    };

    modal_layer(
        tr("editor.conflict.title"),
        150,
        modal_shell(560.)
            .test_id("disk-conflict-dialog")
            .child(
                text(tr("editor.conflict.title"))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(|| theme().foreground),
            )
            .child(
                text(message)
                    .text_size(px(13.))
                    .text_color(|| theme().muted_foreground),
            )
            .child(when(
                || store::disk_conflict().is_some_and(|c| c.notice.is_some()),
                || {
                    text(|| {
                        store::disk_conflict()
                            .and_then(|c| c.notice)
                            .unwrap_or_default()
                    })
                    .test_id("conflict-notice")
                    .text_size(px(12.5))
                    .text_color(|| crate::theme::role("warning"))
                },
            ))
            .child(when(
                || store::disk_conflict().is_some_and(|c| c.error.is_some()),
                || {
                    text(|| {
                        store::disk_conflict()
                            .and_then(|c| c.error)
                            .unwrap_or_default()
                    })
                    .test_id("conflict-error")
                    .text_size(px(12.5))
                    .text_color(|| theme().destructive)
                },
            ))
            .child(
                view()
                    .w_full()
                    .items_center()
                    .flex_row()
                    .flex_wrap()
                    .gap_2()
                    .child(
                        secondary_button(tr("editor.conflict.compare"), || {
                            if let Some(conflict) = store::disk_conflict() {
                                store::open_disk_conflict_compare(&conflict.path);
                            }
                        })
                        .element_ref(&compare_button)
                        .test_id("conflict-compare"),
                    )
                    .child(
                        secondary_button(tr("editor.conflict.load_disk"), || {
                            if let Some(conflict) = store::disk_conflict() {
                                store::resolve_disk_conflict_reload(&conflict.path);
                            }
                        })
                        .element_ref(&reload_button)
                        .test_id("conflict-reload"),
                    )
                    .child(view().flex_1())
                    .child(
                        secondary_button(tr("modals.cancel"), cancel)
                            .element_ref(&cancel_button)
                            .test_id("conflict-cancel"),
                    )
                    .child(
                        primary_button(tr("editor.conflict.keep_memory"), || {
                            if let Some(conflict) = store::disk_conflict() {
                                store::resolve_disk_conflict_overwrite(&conflict.path);
                            }
                        })
                        .element_ref(&keep_button)
                        .test_id("conflict-overwrite"),
                    ),
            ),
    )
}
