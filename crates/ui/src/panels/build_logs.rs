//! The Build tool window shares the live job with the main toolbar.
mod console;
mod tree;

use crate::{
    controls::{button, icon_button, icon_menu, icon_menu_action, lucide_icon, spinner_icon},
    i18n::tr,
    icons::Lucide,
    store::{
        self, analysis,
        build_output::{self as output, Page, Status, Summary},
    },
};
use nsh_base::{h_resizable, resizable_panel, theme};
use nsh_core::prelude::*;
use std::sync::Arc;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Selection {
    #[default]
    Root,
    File(usize),
    Issue(usize),
    Task(usize),
}

#[derive(Clone, Copy)]
struct Model {
    page: Page,
    summary: Memo<Arc<Summary>>,
    selection: Signal<Selection>,
    tree: Signal<bool>,
    expanded: Signal<bool>,
    folded: Signal<std::collections::HashSet<std::path::PathBuf>>,
    warnings: Signal<bool>,
}

fn phase(page: Page, task: &open_deveco_core::BuildTaskTiming) -> String {
    if page == Page::Sync {
        let label = match task.task.as_str() {
            "ohpm-core install" => Some("build_view.install_phase"),
            "init" | "check" => Some("build_view.init_phase"),
            _ => None,
        };
        if let Some(key) = label {
            return format!("{} [{}]", store::project_name(), tr(key)());
        }
    }
    super::analyzer::task_name(task)
}

fn tab(
    key: &'static str,
    selected: impl Fn() -> bool + Copy + 'static,
    select: impl Fn() + 'static,
    closable: impl Fn() -> bool + 'static,
    close: impl Fn() + Copy + 'static,
) -> View {
    view()
        .flex_row()
        .items_center()
        .h(px(39.))
        .px_1()
        .border_b(px(2.))
        .border_color(move || {
            if selected() {
                theme().ring
            } else {
                AdaptiveColor::TRANSPARENT
            }
        })
        .hover(|s| s.bg(|| theme().foreground.opacity(0.04)))
        .child(
            button()
                .test_id(&format!("build-tab-{key}"))
                .selected(selected)
                .h_full()
                .px_1p5()
                .justify_center()
                .on_press(select)
                .child(
                    text(tr(key))
                        .text_size(px(13.))
                        .text_color(|| theme().foreground),
                ),
        )
        .child(when(closable, move || {
            icon_button(Lucide::X, tr("tab_menu.close"), || false, close)
                .test_id(&format!("close-{key}"))
                .w(px(19.))
                .h(px(19.))
        }))
}

fn output_tab(page: Page, key: &'static str) -> impl IntoElement {
    when(
        move || output::opened(page),
        move || {
            tab(
                key,
                move || !analysis::visible() && output::selected() == page,
                move || output::select(page),
                move || {
                    output::summary(page).status != Status::Running
                        && (page != Page::Build || output::opened(Page::Sync))
                },
                move || output::close(page),
            )
        },
    )
}

fn header() -> View {
    super::tool_header()
        .flex_wrap()
        .border_b_1()
        .border_color(|| theme().border)
        .child(
            text(tr("tabs.build"))
                .text_size(px(13.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(|| theme().foreground)
                .mr_2(),
        )
        .child(output_tab(Page::Sync, "toolbar.sync"))
        .child(output_tab(Page::Build, "analysis.output"))
        .child(output_tab(
            Page::Tools,
            "settings_categories.external_tools",
        ))
        .child(when(analysis::opened, || {
            tab(
                "analysis.build",
                analysis::visible,
                analysis::show,
                || true,
                || analysis::hide(true),
            )
        }))
        .child(view().flex_1())
        .child(when(store::build_busy, || {
            view()
                .flex_row()
                .items_center()
                .gap_1p5()
                .child(spinner_icon(14., || color(theme().ring)))
                .child(
                    text(store::progress_label)
                        .test_id("build-panel-progress")
                        .text_size(px(12.))
                        .text_color(|| theme().muted_foreground),
                )
                .child(when(analysis::visible, stop))
        }))
        .child(super::analyzer::actions())
        .child(when(
            || !output::history().is_empty(),
            || {
                crate::controls::icon_menu(Lucide::Clock, "build_view.history", 26.)
                    .test_id("build-history")
                    .child(dynamic(|| {
                        output::history()
                            .into_iter()
                            .map(|(i, label, _, elapsed)| {
                                let text = match elapsed {
                                    Some(ms) => format!("{label} ({ms} ms)"),
                                    None => label,
                                };
                                icon_menu_action(Some(Lucide::Clock), text, None, move || {
                                    output::restore_history(i)
                                })
                                .into_element()
                            })
                            .collect::<Vec<_>>()
                    }))
            },
        ))
        .child(
            icon_menu(Lucide::EllipsisVertical, "build_view.options", 26.)
                .child(icon_menu_action(
                    Some(Lucide::ChartNoAxesColumn),
                    tr("analysis.build"),
                    None,
                    analysis::show,
                ))
                .child(icon_menu_action(
                    Some(Lucide::Package),
                    tr("analysis.package"),
                    None,
                    analysis::choose_package,
                ))
                .child(icon_menu_action(
                    Some(Lucide::Maximize),
                    || {
                        tr(if store::bottom_panel_maximized() {
                            "terminal.restore"
                        } else {
                            "terminal.maximize"
                        })()
                    },
                    None,
                    store::toggle_bottom_maximize,
                ))
                .child(icon_menu_action(
                    Some(Lucide::Minus),
                    tr("explorer.hide_tool"),
                    None,
                    store::toggle_bottom_panel,
                )),
        )
        .child(super::hide_tool())
}

fn stop() -> impl IntoElement {
    button()
        .test_id("build-stop")
        .accessibility_label(tr("panels.build_cancel"))
        .tooltip(crate::controls::hint_tooltip(tr("panels.build_cancel")))
        .on_press(store::cancel_active_build)
        .disabled(store::cancelling)
        .disabled_style(|s| s.opacity(0.45))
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

fn rail() -> View {
    view()
        .w(px(34.))
        .flex_shrink_0()
        .min_h(px(0.))
        .flex_col()
        .items_center()
        .py_1()
        .gap_0p5()
}

fn actions(m: Model) -> impl IntoElement {
    let empty =
        move || !m.tree.get() || (m.summary.with(|s| s.tasks.is_empty()) && !tree::has_issues(m));
    scroll()
        .w(px(35.))
        .flex_shrink_0()
        .h_full()
        .border_r_1()
        .border_color(|| theme().border)
        .child(
            rail()
                .child(
                    icon_button(
                        Lucide::RotateCw,
                        tr("build_view.rerun"),
                        || false,
                        output::rerun,
                    )
                    .test_id("build-rerun")
                    .disabled(|| !output::can_rerun()),
                )
                .child(when(store::build_busy, stop))
                .child(when(
                    || !store::build_busy(),
                    || {
                        icon_button(Lucide::Square, tr("panels.build_cancel"), || false, || {})
                            .disabled(true)
                    },
                ))
                .child(
                    icon_button(
                        Lucide::ListTree,
                        tr("build_view.toggle"),
                        move || m.tree.get(),
                        move || m.tree.update(|v| *v = !*v),
                    )
                    .test_id("build-toggle-tree"),
                )
                .child(view().h(px(1.)).w(px(22.)).my_1().bg(|| theme().border))
                .child(
                    icon_button(
                        Lucide::ArrowUp,
                        tr("build_view.previous"),
                        || false,
                        move || tree::navigate(m, false),
                    )
                    .test_id("build-previous")
                    .disabled(move || !tree::has_issues(m)),
                )
                .child(
                    icon_button(
                        Lucide::ArrowDown,
                        tr("build_view.next"),
                        || false,
                        move || tree::navigate(m, true),
                    )
                    .test_id("build-next")
                    .disabled(move || !tree::has_issues(m)),
                )
                .child(
                    icon_button(
                        Lucide::ChevronsUpDown,
                        tr("explorer.expand_all"),
                        || false,
                        move || {
                            m.expanded.set(true);
                            m.folded.update(|f| f.clear());
                        },
                    )
                    .test_id("build-expand")
                    .disabled(move || {
                        empty() || (m.expanded.get() && m.folded.with(|f| f.is_empty()))
                    }),
                )
                .child(
                    icon_button(
                        Lucide::ChevronsDownUp,
                        tr("explorer.collapse_all"),
                        || false,
                        move || m.expanded.set(false),
                    )
                    .test_id("build-collapse")
                    .disabled(move || empty() || !m.expanded.get()),
                )
                .child(
                    icon_button(
                        Lucide::TriangleExclamationPoint,
                        tr("build_view.warnings"),
                        move || m.warnings.get(),
                        move || {
                            m.warnings.update(|v| *v = !*v);
                            if let Selection::Issue(i) = m.selection.get_untracked()
                                && !tree::visible(m, i)
                            {
                                m.selection.set(Selection::Root);
                            }
                        },
                    )
                    .test_id("build-warnings")
                    .disabled(move || {
                        !m.tree.get()
                            || !m.summary.with(|s| {
                                s.diagnostics.iter().any(|d| {
                                    d.severity == open_deveco_core::DiagnosticSeverity::Warning
                                })
                            })
                    }),
                ),
        )
}

fn content(page: Page, tree: Signal<bool>, warnings: Signal<bool>, wrap: Signal<bool>) -> View {
    let m = Model {
        page,
        summary: computed(move || output::summary(page)),
        selection: signal(Selection::Root),
        tree,
        expanded: signal(true),
        folded: signal(Default::default()),
        warnings,
    };
    if page == Page::Tools {
        return console::panel(m, wrap);
    }
    let narrow = signal(false);
    view()
        .test_id("build-content")
        .flex_1()
        .min_h(px(0.))
        .w_full()
        .flex_row()
        .on_layout(move |bounds: &Bounds<Points>| narrow.set(bounds.size.width < px(590.)))
        .child(actions(m))
        .child(
            view().flex_1().min_w(px(0.)).h_full().child(
                h_resizable()
                    .handle_class("bg-border group-hover:bg-primary group-active:bg-primary")
                    .child(
                        resizable_panel()
                            .visible(move || tree.get())
                            .min_size(px(142.))
                            .size(Some(px(322.)))
                            .child(tree::panel(m)),
                    )
                    .child(
                        resizable_panel()
                            .visible(move || !narrow.get() || !tree.get())
                            .min_size(px(180.))
                            .child(console::panel(m, wrap)),
                    ),
            ),
        )
}

pub fn logs_panel() -> impl IntoElement {
    let tree = signal(true);
    let warnings = signal(true);
    let wrap = signal(false);
    let page = computed(|| (output::selected(), output::revision()));
    view()
        .flex_1()
        .w_full()
        .min_w(px(0.))
        .min_h(px(0.))
        .flex_col()
        .bg(|| theme().background)
        .child(header())
        .child(when(analysis::visible, super::analyzer::panel))
        .child(when(
            || !analysis::visible(),
            move || dynamic(move || content(page.get().0, tree, warnings, wrap).into_element()),
        ))
}
