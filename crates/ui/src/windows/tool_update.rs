//! Explicit-consent prompt for global tool updates detected at startup.
//!
//! The prompt only displays the detected/required versions, the command and
//! the target directory. Starting the installer is reserved for the explicit
//! confirm action; opening or trusting a project never approves it.
use nsh_base::theme;
use nsh_core::LineHeight;
use nsh_core::prelude::*;

use crate::controls::{modal_backdrop, modal_shell, primary_button, secondary_button, tool_title};
use crate::i18n::tr;
use crate::icons::Lucide;
use crate::store;

fn detail_row(
    label_key: &'static str,
    value_id: &'static str,
    value: impl Fn() -> SharedString + 'static,
) -> View {
    view()
        .w_full()
        .min_w(px(0.))
        .flex_col()
        .gap_1()
        .child(
            text(tr(label_key))
                .text_size(px(11.5))
                .text_color(|| theme().muted_foreground),
        )
        .child(
            text(value)
                .test_id(value_id)
                .w_full()
                .whitespace_normal()
                .line_height(LineHeight::Normal)
                .font_weight(FontWeight::MEDIUM)
                .text_size(px(12.5)),
        )
}

pub(crate) fn prompt() -> impl IntoElement {
    when(store::arkdown_update_prompt_open, || {
        crate::modals::dismiss_on_escape(store::cancel_arkdown_update);
        modal_backdrop(
            tr("build_sync.arkdown_update_title"),
            modal_shell(560.)
                .test_id("arkdown-update-prompt")
                .text_color(|| theme().foreground)
                .child(tool_title(
                    Lucide::Download,
                    tr("build_sync.arkdown_update_title"),
                ))
                .child(
                    text(move || {
                        let current = store::arkdown_update_current_version();
                        let required = store::arkdown_update_required_version();
                        nsh_core::t!(
                            "build_sync.arkdown_update_message",
                            current = current,
                            min = required
                        )
                    })
                    .test_id("arkdown-update-message")
                    .w_full()
                    .whitespace_normal()
                    .line_height(LineHeight::Normal)
                    .text_size(px(13.)),
                )
                .child(detail_row(
                    "build_sync.arkdown_update_current",
                    "arkdown-update-current",
                    store::arkdown_update_current_version,
                ))
                .child(detail_row(
                    "build_sync.arkdown_update_required",
                    "arkdown-update-required",
                    store::arkdown_update_required_version,
                ))
                .child(detail_row(
                    "build_sync.arkdown_update_command",
                    "arkdown-update-command",
                    store::arkdown_update_command,
                ))
                .child(detail_row(
                    "build_sync.arkdown_update_target",
                    "arkdown-update-target",
                    store::arkdown_update_target_dir,
                ))
                .child(
                    text(tr("build_sync.arkdown_update_consent"))
                        .test_id("arkdown-update-consent")
                        .w_full()
                        .whitespace_normal()
                        .line_height(LineHeight::Normal)
                        .text_size(px(11.5))
                        .text_color(|| theme().muted_foreground),
                )
                .child(
                    view()
                        .w_full()
                        .flex_row()
                        .flex_wrap()
                        .justify_end()
                        .gap_2()
                        .child(
                            secondary_button(
                                tr("build_sync.arkdown_update_cancel"),
                                store::cancel_arkdown_update,
                            )
                            .test_id("arkdown-update-cancel"),
                        )
                        .child(
                            secondary_button(
                                tr("build_sync.arkdown_update_defer"),
                                store::defer_arkdown_update,
                            )
                            .test_id("arkdown-update-defer"),
                        )
                        .child(
                            primary_button(
                                tr("build_sync.arkdown_update_confirm"),
                                store::confirm_arkdown_update,
                            )
                            .test_id("arkdown-update-confirm"),
                        ),
                ),
        )
    })
}
