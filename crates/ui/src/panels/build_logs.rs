//! 底部面板：Build 构建输出日志。

use nsh_base::theme;
use nsh_core::LineHeight;
use nsh_core::prelude::*;

use crate::controls::{secondary_icon_button, spinner_icon};
use crate::i18n::tr;
use crate::icons::Lucide;
use crate::store;

pub fn logs_panel() -> impl IntoElement {
    let log = element_ref();
    let following = signal(true);
    let busy = computed(store::build_busy);
    effect(move || {
        if busy.get() {
            following.set(true)
        }
    });
    view()
        .flex_1()
        .w_full()
        .min_w(px(0.0))
        .min_h(px(0.0))
        .flex_col()
        .child(
            super::panel_toolbar()
                .child(super::panel_title(crate::store::BottomTab::BuildOutput))
                .child(super::analyzer::tabs())
                .child(view().flex_1())
                .child(when(store::build_busy, || {
                    view()
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .child(spinner_icon(15., || color(theme().ring)))
                        .child(
                            text(store::progress_label)
                                .test_id("build-panel-progress")
                                .text_size(px(12.))
                                .text_color(|| theme().ring),
                        )
                        .child(
                            secondary_icon_button(
                                Lucide::Square,
                                tr("panels.build_cancel"),
                                store::cancel_active_build,
                            )
                            .disabled(store::cancelling),
                        )
                }))
                .child(when(
                    || !store::analysis::visible(),
                    || {
                        secondary_icon_button(
                            Lucide::Eraser,
                            tr("panels.build_clear"),
                            store::clear_output_logs,
                        )
                    },
                ))
                .child(super::hide_tool()),
        )
        .child(when(store::analysis::visible, super::analyzer::panel))
        .child(when(
            || !store::analysis::visible(),
            move || {
                scroll()
                    .element_ref(&log)
                    .on_scroll(move |event: &nsh_core::element::ScrollEvent| {
                        following.set(
                            event.offset.y + event.size.height + px(4.0)
                                >= event.content_size.height,
                        );
                    })
                    .on_context_menu(move |ev: &ContextMenuEvent| {
                        let empty = store::output_logs().is_empty();
                        crate::controls::show_floating_context_menu(
                            ev.page_position,
                            vec![
                                crate::controls::FloatingMenuItem::action(
                                    Some(Lucide::Copy),
                                    nsh_core::t!("context.copy"),
                                    None,
                                    empty,
                                    || {
                                        let value = store::output_logs()
                                            .into_iter()
                                            .map(|s| s.to_string())
                                            .collect::<Vec<_>>()
                                            .join("\n");
                                        drop(set_clipboard_text(value));
                                    },
                                ),
                                crate::controls::FloatingMenuItem::action(
                                    Some(Lucide::Eraser),
                                    nsh_core::t!("panels.build_clear"),
                                    None,
                                    empty,
                                    store::clear_output_logs,
                                ),
                                crate::controls::FloatingMenuItem::action(
                                    Some(Lucide::Gauge),
                                    nsh_core::t!("analysis.build"),
                                    None,
                                    false,
                                    store::analysis::show,
                                ),
                            ],
                        );
                    })
                    .flex_1()
                    .w_full()
                    .min_h(px(0.0))
                    .child(
                        view()
                            .on_layout(move |_: &Bounds<Points>| {
                                if following.get_untracked() {
                                    log.scroll_to_end(false);
                                }
                            })
                            .w_full()
                            .p_3()
                            .flex_col()
                            .gap_1()
                            .child(each(
                                move || {
                                    store::output_logs()
                                        .into_iter()
                                        .enumerate()
                                        .collect::<Vec<_>>()
                                },
                                |(idx, _)| *idx,
                                |item, _| {
                                    text(move || item.get().1)
                                        .text_size(px(12.5))
                                        .line_height(LineHeight::Normal)
                                        .text_color(move || theme().muted_foreground)
                                },
                            )),
                    )
            },
        ))
}
