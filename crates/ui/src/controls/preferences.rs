use super::scope_chip;
use crate::{
    i18n::{LanguageOption, tr},
    store,
};
use nsh_core::prelude::*;
use open_deveco_core::LogRecordLevel;

pub(crate) fn language_choices() -> impl IntoElement {
    let mut lang_buttons = view().flex_row().flex_wrap().items_center().gap_2();
    for lang in LanguageOption::ALL {
        let selected = move || store::draft_language() == lang;
        lang_buttons = lang_buttons.child(
            scope_chip(lang.native_name(), selected, move || {
                store::choose_language(lang)
            })
            .min_h(px(30.0))
            .px_3(),
        );
    }

    lang_buttons
}

pub(crate) fn log_choices() -> impl IntoElement {
    let mut log_buttons = view().flex_row().flex_wrap().items_center().gap_2();
    for (lvl, label_key) in [
        (LogRecordLevel::Error, "welcome.log_error"),
        (LogRecordLevel::Warning, "welcome.log_warning"),
        (LogRecordLevel::Info, "welcome.log_info"),
    ] {
        let selected = move || store::draft_log() == lvl;
        log_buttons = log_buttons.child(
            scope_chip(tr(label_key), selected, move || store::choose_log(lvl))
                .min_h(px(30.0))
                .px_3(),
        );
    }

    log_buttons
}
