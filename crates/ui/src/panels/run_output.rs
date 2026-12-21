//! Application deployment and the launched process have their own console.
use super::console;
use crate::{
    controls::{button, hint_tooltip, icon_button, spinner_icon},
    i18n::tr,
    icons::Lucide,
    store::{self, BottomTab, run_output as run},
};
use nsh_base::theme;
use nsh_core::prelude::*;

fn empty() -> View {
    let hint = |key| {
        text(tr(key))
            .text_size(px(14.))
            .text_color(|| theme().muted_foreground)
    };
    view()
        .flex_1()
        .size_full()
        .min_h(px(0.))
        .items_center()
        .justify_center()
        .child(
            view()
                .flex_col()
                .gap_2()
                .child(hint("run_output.empty"))
                .child(hint("run_output.context"))
                .child(
                    button()
                        .test_id("run-configuration-link")
                        .on_press(store::configurations::open)
                        .child(
                            text(tr("run_output.launch"))
                                .text_size(px(14.))
                                .text_color(crate::theme::link),
                        ),
                ),
        )
}

fn stop() -> impl IntoElement {
    button()
        .test_id("run-stop")
        .accessibility_label(tr("run_output.stop"))
        .tooltip(hint_tooltip(tr("run_output.stop")))
        .on_press(run::stop)
        .disabled(|| !run::can_stop())
        .disabled_style(|s| s.opacity(0.4))
        .w(px(26.))
        .h(px(26.))
        .items_center()
        .justify_center()
        .rounded(px(4.))
        .hover(|s| s.bg(|| theme().accent))
        .child(
            view()
                .w(px(11.))
                .h(px(11.))
                .rounded(px(2.))
                .bg(|| theme().destructive),
        )
}

fn session() -> View {
    let controls = console::Controls::new();
    let lines = computed(run::lines);
    view()
        .flex_1()
        .min_w(px(0.))
        .min_h(px(0.))
        .flex_col()
        .child(
            view()
                .w_full()
                .h(px(32.))
                .px_1()
                .flex_shrink_0()
                .flex_row()
                .items_center()
                .border_b_1()
                .border_color(|| theme().border)
                .child(
                    icon_button(
                        Lucide::RotateCw,
                        tr("build_view.rerun"),
                        || false,
                        run::rerun,
                    )
                    .test_id("run-rerun")
                    .disabled(|| !run::can_rerun()),
                )
                .child(stop())
                .child(view().w(px(1.)).h(px(18.)).mx_1().bg(|| theme().border))
                .child(console::toolbar(controls))
                .child(
                    icon_button(Lucide::Eraser, tr("run_output.clear"), || false, run::clear)
                        .test_id("run-clear")
                        .disabled(move || lines.with(Vec::is_empty)),
                ),
        )
        .child(console::output(lines, controls))
}

pub(crate) fn panel() -> impl IntoElement {
    let title = computed(run::profile);
    let active = computed(move || title.with(|s| !s.is_empty()));
    view()
        .size_full()
        .min_w(px(0.))
        .min_h(px(0.))
        .flex_col()
        .child(
            super::tool_header()
                .border_b_1()
                .border_color(|| theme().border)
                .child(super::panel_title(BottomTab::Run))
                .child(when(
                    move || active.get(),
                    move || {
                        view()
                            .ml_2()
                            .px_2()
                            .min_w(px(0.))
                            .h(px(39.))
                            .justify_center()
                            .border_b(px(2.))
                            .border_color(|| theme().ring)
                            .child(
                                text(move || title.get())
                                    .truncate()
                                    .text_size(px(13.))
                                    .text_color(|| theme().foreground),
                            )
                    },
                ))
                .child(view().flex_1())
                .child(when(
                    || run::stopping() || store::activity() == Some(store::Activity::Run),
                    || {
                        view()
                            .test_id("run-progress")
                            .flex_row()
                            .items_center()
                            .gap_1p5()
                            .child(spinner_icon(14., || color(theme().ring)))
                            .child(
                                text(|| {
                                    if run::stopping() {
                                        tr("status.build_cancelling")()
                                    } else {
                                        store::progress_label()
                                    }
                                })
                                .text_size(px(12.))
                                .truncate()
                                .text_color(|| theme().muted_foreground),
                            )
                    },
                ))
                .child(super::hide_tool()),
        )
        .child(when(move || !active.get(), empty))
        .child(when(move || active.get(), session))
}
