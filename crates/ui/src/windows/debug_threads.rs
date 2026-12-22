//! Export Threads dialog: every paused thread with source-jumpable frames.
use super::{tool_window, window_title_bar};
use crate::{
    controls::{icon_button, primary_button, secondary_button, spinner_icon},
    i18n::{tr, tr_string},
    icons::Lucide,
    store,
};
use nsh_base::theme;
use nsh_core::{desktop::WindowKind, prelude::*};

pub(crate) fn is_open() -> bool {
    store::thread_dump_open()
}

fn close() {
    store::close_thread_dump();
}

fn content() -> AnyElement {
    view()
        .size_full()
        .flex_col()
        .bg(|| theme().sidebar)
        .text_color(|| theme().foreground)
        .child(window_title_bar(
            Lucide::ListTree,
            tr("debugger.thread_dump_title"),
            None,
        ))
        .child(
            view()
                .w_full()
                .flex_row()
                .items_center()
                .gap_2()
                .px_3()
                .py_2()
                .child(view().flex_1())
                .child(
                    secondary_button(tr("context.copy"), store::copy_thread_dump)
                        .test_id("debugger.thread_dump_copy")
                        .disabled(|| {
                            store::thread_dump().is_some_and(|d| d.text.trim().is_empty())
                        }),
                )
                .child(
                    secondary_button(tr("debugger.open_stack_trace"), store::analyze_thread_dump)
                        .test_id("debugger.thread_dump_analyze")
                        .disabled(|| {
                            store::thread_dump().is_some_and(|d| d.text.trim().is_empty())
                        }),
                )
                .child(icon_button(Lucide::X, tr("modals.close"), || false, close)),
        )
        .child(dynamic(|| {
            let Some(mut dump) = store::thread_dump() else {
                return view().into_element();
            };
            let threads = std::mem::take(&mut dump.threads);
            let mut body = view().w_full().flex_col().px_3().pb_3();
            if !dump.error.is_empty() {
                body = body.child(
                    text(dump.error)
                        .test_id("debugger.thread_dump_error")
                        .text_size(px(12.))
                        .text_color(|| theme().destructive),
                );
            }
            if dump.busy {
                body = body.child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .py_1()
                        .child(spinner_icon(13., || color(theme().muted_foreground)))
                        .child(
                            text(tr("debugger.thread_dump_busy"))
                                .text_size(px(12.))
                                .text_color(|| theme().muted_foreground),
                        ),
                );
            }
            let mut list = view().w_full().flex_col().gap_1();
            if threads.is_empty() {
                list = list.child(
                    text(tr("debugger.thread_dump_empty"))
                        .text_size(px(12.))
                        .text_color(|| theme().muted_foreground),
                );
            }
            for (thread_index, entry) in threads.into_iter().enumerate() {
                let thread_id = entry.thread.id;
                let thread_label = format!("{} · {}", entry.thread.name, entry.thread.id);
                let mut frame_list = view().w_full().flex_col();
                if entry.frames.is_empty() {
                    frame_list = frame_list.child(
                        view().pl(px(12.)).child(
                            text(tr("debugger.thread_dump_no_frames"))
                                .text_size(px(11.5))
                                .text_color(|| theme().muted_foreground),
                        ),
                    );
                } else {
                    for (frame_index, frame) in entry.frames.into_iter().enumerate() {
                        let frame_id = frame.id;
                        let file = frame
                            .file
                            .as_ref()
                            .map(|p| p.display().to_string())
                            .unwrap_or_else(|| "<unknown>".into());
                        let link = frame.file.is_some() && frame.line > 0;
                        let label = format!(
                            "at {}  ({}:{}:{})",
                            frame.name, file, frame.line, frame.column
                        );
                        frame_list = frame_list.child(
                            crate::controls::button()
                                .test_id(&format!(
                                    "debugger.thread_dump_frame-{thread_index}-{frame_index}"
                                ))
                                .w_full()
                                .min_w(px(0.))
                                .h(px(24.))
                                .pl(px(12.))
                                .pr(px(2.))
                                .justify_start()
                                .rounded(px(4.))
                                .hover(|s| s.bg(|| theme().accent))
                                .on_press(move || {
                                    store::jump_to_thread_dump_frame(thread_id, frame_id);
                                })
                                .child(
                                    text(label)
                                        .w_full()
                                        .truncate()
                                        .font_family("monospace")
                                        .text_size(px(12.))
                                        .text_color(move || {
                                            if link {
                                                crate::theme::link()
                                            } else {
                                                theme().muted_foreground
                                            }
                                        }),
                                ),
                        );
                    }
                }
                list = list.child(
                    view()
                        .w_full()
                        .flex_col()
                        .py_1()
                        .child(
                            text(thread_label)
                                .test_id(&format!("debugger.thread_dump_thread-{thread_index}"))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_size(px(12.))
                                .text_color(|| theme().foreground),
                        )
                        .child(frame_list),
                );
            }
            body = body.child(scroll().flex_1().min_h(px(0.)).w_full().child(list));
            body.into_element()
        }))
        .child(
            view()
                .w_full()
                .px_3()
                .py_2()
                .flex_row()
                .justify_end()
                .border_t_1()
                .border_color(|| theme().border)
                .child(primary_button(tr("modals.close"), close)),
        )
        .into_element()
}

pub(crate) fn dialog() -> impl IntoElement {
    tool_window(
        "debug-thread-dump",
        WindowKind::Dialog,
        (760., 560.),
        tr_string("debugger.thread_dump_title"),
        is_open,
        |show| {
            if !show {
                close();
            }
        },
        || {
            crate::modals::dismiss_on_escape(close);
            content()
        },
    )
}
