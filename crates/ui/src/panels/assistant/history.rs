use super::*;
use crate::controls::{hint_tooltip, secondary_icon_button};
use ai::history as archive;

pub(super) fn panel() -> View {
    let query = signal(String::new());
    let editing = signal(None::<i64>);
    let title = signal(String::new());
    let rows = computed(move || {
        chat().with(|c| {
            let history = &c.history;
            (
                history.search(&query.get()),
                history.loading,
                history.error.clone(),
                history.failed_rename.clone(),
            )
        })
    });
    col()
        .gap_2()
        .p_3()
        .child(label(tr("ai.history")))
        .child(
            text_field()
                .test_id("assistant-history-search")
                .w_full()
                .placeholder(tr_string("ai.history_search"))
                .value(move || query.get())
                .on_change(move |text: &str| {
                    editing.set(None);
                    query.set(text.to_owned())
                }),
        )
        .child(dynamic(move || {
            let (records, loading, error, failed_rename) = rows.get();
            let edit = editing.get();
            let mut list = col().gap_1();
            if !error.is_empty() {
                let mut banner = col()
                    .test_id("assistant-history-error")
                    .px_2()
                    .py_1p5()
                    .gap_1p5()
                    .rounded(move || theme().radius)
                    .border_1()
                    .border_color(|| theme().destructive.opacity(0.35))
                    .bg(|| theme().destructive.opacity(0.10))
                    .child(
                        row()
                            .w_full()
                            .gap_1p5()
                            .child(lucide_icon(Lucide::CircleX, 13.5, || {
                                color(theme().destructive)
                            }))
                            .child(
                                text(error)
                                    .test_id("assistant-history-error-text")
                                    .flex_1()
                                    .min_w(px(0.))
                                    .whitespace_normal()
                                    .text_size(px(12.))
                                    .text_color(|| theme().foreground),
                            )
                            .child(
                                icon_button(
                                    Lucide::X,
                                    tr("editor.banner.dismiss"),
                                    || false,
                                    archive::clear_error,
                                )
                                .test_id("assistant-history-error-dismiss")
                                .tooltip(hint_tooltip(tr("editor.banner.dismiss"))),
                            ),
                    );
                if failed_rename.is_some() {
                    banner = banner.child(
                        row().w_full().child(
                            secondary_icon_button(
                                Lucide::RefreshCw,
                                tr("ai.history_retry"),
                                archive::retry_failed,
                            )
                            .test_id("assistant-history-retry")
                            .tooltip(hint_tooltip(tr("ai.history_retry"))),
                        ),
                    );
                }
                list = list.child(banner);
            }
            if loading {
                list = list.child(muted(tr("ai.history_loading")));
            } else if records.is_empty() {
                list = list.child(muted(tr(if query.get().trim().is_empty() {
                    "ai.no_history"
                } else {
                    "ai.history_empty"
                })));
            }
            for (id, name) in records {
                if edit == Some(id) {
                    let input = element_ref();
                    let focused = signal(false);
                    input.on_focus_in(move || focused.set(true));
                    input.on_focus_out(move || focused.set(false));
                    effect(move || {
                        if focused.get() {
                            crate::controls::popup_key("escape", move || editing.set(None));
                        }
                    });
                    let submit = move || {
                        let value = title.get_untracked();
                        if archive::valid_title(&value) {
                            archive::rename(id, &value);
                            editing.set(None);
                        }
                    };
                    list = list
                        .child(
                            row()
                                .w_full()
                                .child(
                                    text_field()
                                        .test_id("assistant-history-title")
                                        .element_ref(&input)
                                        .auto_focus(true)
                                        .flex_1()
                                        .value(move || title.get())
                                        .on_change(move |text: &str| title.set(text.to_owned()))
                                        .on_submit(move |_: &str| submit()),
                                )
                                .child(
                                    icon_button(
                                        Lucide::Check,
                                        tr("ai.history_rename"),
                                        || false,
                                        submit,
                                    )
                                    .test_id("assistant-history-save")
                                    .tooltip(hint_tooltip(tr("ai.history_rename")))
                                    .disabled(move || !archive::valid_title(&title.get())),
                                )
                                .child(
                                    icon_button(
                                        Lucide::X,
                                        tr("modals.cancel"),
                                        || false,
                                        move || editing.set(None),
                                    )
                                    .test_id("assistant-history-cancel")
                                    .tooltip(hint_tooltip(tr("modals.cancel"))),
                                ),
                        )
                        .child(when(
                            move || !archive::valid_title(&title.get()),
                            || {
                                text(tr("ai.history_invalid"))
                                    .text_size(px(12.))
                                    .text_color(|| theme().destructive)
                            },
                        ));
                } else {
                    let active = move || ai::active_history_id() == Some(id);
                    list = list.child(
                        row()
                            .w_full()
                            .child(
                                button()
                                    .test_id(&format!("assistant-history-{id}"))
                                    .selected(active)
                                    .style_when(active, |s| s.bg(|| theme().sidebar_accent))
                                    .flex_1()
                                    .min_w(px(0.))
                                    .h(px(28.))
                                    .px_2()
                                    .flex_row()
                                    .items_center()
                                    .gap_1p5()
                                    .rounded(px(4.))
                                    .hover(|s| s.bg(|| theme().accent))
                                    .focus_visible(|s| {
                                        s.outline(px(2.)).outline_color(|| theme().ring)
                                    })
                                    .on_press(move || ai::new_chat(Some(id)))
                                    .child(lucide_icon(Lucide::Clock, 13., || {
                                        color(theme().muted_foreground)
                                    }))
                                    .child(
                                        text(name.clone())
                                            .flex_1()
                                            .min_w(px(0.))
                                            .text_size(px(13.))
                                            .truncate(),
                                    ),
                            )
                            .child(
                                icon_button(
                                    Lucide::Pencil,
                                    tr("ai.history_rename"),
                                    || false,
                                    move || {
                                        title.set(name.clone());
                                        editing.set(Some(id));
                                    },
                                )
                                .test_id(&format!("assistant-history-rename-{id}"))
                                .tooltip(hint_tooltip(tr("ai.history_rename"))),
                            )
                            .child(
                                icon_button(
                                    Lucide::Download,
                                    tr("ai.export_chat"),
                                    || false,
                                    move || archive::export(id),
                                )
                                .tooltip(hint_tooltip(tr("ai.export_chat"))),
                            ),
                    );
                }
            }
            list
        }))
}
