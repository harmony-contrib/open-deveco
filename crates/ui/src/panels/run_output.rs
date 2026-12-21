//! Application deployment and the launched process have their own console.
pub(crate) mod tabs;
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

fn session(id: u64, controls: console::Controls) -> View {
    let revision = computed(move || run::revision(id));
    let lines = computed(move || {
        let _ = revision.get();
        run::lines(id)
    });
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
        .child(when(
            move || run::confirming(id),
            move || {
                tabs::confirm(
                    "run",
                    move || run::label(id),
                    run::cancel_close,
                    move || run::stop_and_close(id),
                    run::can_stop,
                    Some((id, run::detach, run::can_detach)),
                )
            },
        ))
        .child(console::output(lines, controls))
}

pub(crate) fn panel() -> impl IntoElement {
    let ids = computed(run::tabs);
    let active = computed(run::selected);
    let tabs = tabs::Tabs {
        prefix: "run",
        tabs: run::tabs,
        selected: run::selected,
        live: run::live,
        label: run::label,
        pinned: run::pinned,
        toggle_pin: run::toggle_pin,
        select: run::select,
        close: run::ask_close,
    };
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
                .child(tabs.strip())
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
        .child(when(move || active.get().is_none(), empty))
        .child(each(
            move || ids.get(),
            |id| *id,
            move |item, _| {
                let id = item.get_untracked();
                let controls = console::Controls::new();
                when(
                    move || active.get() == Some(id),
                    move || session(id, controls),
                )
            },
        ))
}
