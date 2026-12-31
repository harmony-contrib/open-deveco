//! Blocking dialog shown when the selected file encoding cannot represent the
//! edited text. Cancelling keeps both the disk file and the dirty buffer.
use crate::{
    controls::{modal_layer, modal_shell, popup_tabs, primary_button, secondary_button},
    i18n::tr,
    plugins::EditorTarget,
    store,
};
use nsh_base::theme;
use nsh_core::prelude::*;

pub(crate) fn is_open() -> bool {
    store::encoding_conflict_open()
}

fn cancel() {
    store::cancel_encoding_conflict();
    crate::projects::after_render(|| EditorTarget::active().focus_source());
}

pub(crate) fn dialog() -> impl IntoElement {
    let cancel_button = element_ref();
    let save_button = element_ref();
    popup_tabs(vec![cancel_button, save_button]);
    crate::modals::dismiss_on_escape(cancel);
    // Focus Cancel by default so Return never changes the file's encoding.
    crate::projects::after_render(move || cancel_button.focus());

    let message = move || {
        let (file, encoding, count) = store::encoding_conflict()
            .map(|c| (c.label, c.encoding.label(), c.problem.total))
            .unwrap_or_default();
        SharedString::from(
            nsh_core::t!(
                "editor.encoding_conflict.message",
                file = file,
                encoding = encoding,
                count = count
            )
            .to_string(),
        )
    };
    let characters = move || {
        store::encoding_conflict()
            .map(|c| SharedString::from(c.characters_display()))
            .unwrap_or_default()
    };

    modal_layer(
        tr("editor.encoding_conflict.title"),
        160,
        modal_shell(560.)
            .test_id("encoding-conflict-dialog")
            .child(
                text(tr("editor.encoding_conflict.title"))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(|| theme().foreground),
            )
            .child(
                text(message)
                    .text_size(px(13.))
                    .text_color(|| theme().muted_foreground),
            )
            .child(
                text(tr("editor.encoding_conflict.characters"))
                    .text_size(px(12.5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(|| theme().foreground),
            )
            .child(
                scroll().w_full().max_h(px(120.)).child(
                    text(characters)
                        .test_id("encoding-conflict-characters")
                        .text_size(px(12.5))
                        .text_color(|| theme().foreground),
                ),
            )
            .child(
                text(tr("editor.encoding_conflict.hint"))
                    .text_size(px(12.5))
                    .text_color(|| theme().muted_foreground),
            )
            .child(
                view()
                    .w_full()
                    .items_center()
                    .flex_row()
                    .flex_wrap()
                    .gap_2()
                    .child(view().flex_1())
                    .child(
                        secondary_button(tr("modals.cancel"), cancel)
                            .element_ref(&cancel_button)
                            .test_id("encoding-conflict-cancel"),
                    )
                    .child(
                        primary_button(tr("editor.encoding_conflict.save_utf8"), || {
                            if let Some(conflict) = store::encoding_conflict() {
                                store::save_encoding_conflict_as_utf8(&conflict.path);
                                crate::projects::after_render(|| {
                                    EditorTarget::active().focus_source()
                                });
                            }
                        })
                        .element_ref(&save_button)
                        .test_id("encoding-conflict-save-utf8"),
                    ),
            ),
    )
}
