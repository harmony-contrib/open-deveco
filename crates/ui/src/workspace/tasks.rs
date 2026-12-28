//! Per-window background processes and the status-bar progress indicator.
use super::*;
use store::tasks::{Task, pending};

#[derive(Clone, Default)]
struct Open(bool);

pub(crate) fn show() {
    crate::projects::local::<Open>().set(Open(true));
}

fn meter(value: f32) -> View {
    view()
        .h(px(4.))
        .w_full()
        .rounded(px(2.))
        .bg(|| theme().border)
        .overflow_hidden()
        .child(
            view()
                .h_full()
                .w(relative(value.clamp(0., 1.)))
                .bg(|| theme().ring),
        )
}

fn task_row(task: Task) -> View {
    let cancel = task.id;
    view()
        .w_full()
        .flex_col()
        .gap_1()
        .p_2p5()
        .child(
            view()
                .w_full()
                .flex_row()
                .items_center()
                .gap_2()
                .child(
                    text(task.name)
                        .flex_1()
                        .min_w(px(0.))
                        .truncate()
                        .text_size(px(13.))
                        .font_weight(FontWeight::MEDIUM),
                )
                .when(task.cancellable, move |v| {
                    v.child(
                        crate::controls::button()
                            .accessibility_label(tr("tasks.cancel"))
                            .cursor_pointer()
                            .tooltip(hint_tooltip(tr("tasks.cancel")))
                            .on_press(move || store::tasks::cancel(cancel.clone()))
                            .w(px(22.))
                            .h(px(22.))
                            .items_center()
                            .justify_center()
                            .rounded(px(3.))
                            .hover(|s| s.bg(|| theme().accent))
                            .child(lucide_icon(Lucide::X, 14., || color(theme().foreground))),
                    )
                }),
        )
        .child(
            view()
                .flex_row()
                .items_center()
                .gap_2()
                .w_full()
                .when(task.progress.is_none(), |v| {
                    v.child(spinner_icon(13., || color(theme().ring)))
                })
                .child(
                    text(task.detail)
                        .flex_1()
                        .min_w(px(0.))
                        .truncate()
                        .text_size(px(11.5))
                        .text_color(|| theme().muted_foreground),
                )
                .when_some(task.progress, |v, pct| {
                    v.child(text(format!("{:.0}%", pct * 100.)).text_size(px(11.5)))
                }),
        )
        .when_some(task.progress, |v, n| v.child(meter(n)))
}

fn content(open: Signal<Open>, tasks: Memo<Vec<Task>>) -> View {
    view()
        .test_id("tasks.panel")
        .w(px(300.))
        .min_h(px(142.))
        .flex_col()
        .child(
            view()
                .w_full()
                .h(px(42.))
                .px_2()
                .flex_row()
                .items_center()
                .bg(|| theme().sidebar)
                .child(view().w(px(24.)))
                .child(
                    view().flex_1().items_center().justify_center().child(
                        text(tr("tasks.title"))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_size(px(13.)),
                    ),
                )
                .child(
                    crate::controls::button()
                        .accessibility_label(tr("tasks.hide"))
                        .cursor_pointer()
                        .tooltip(hint_tooltip(tr("tasks.hide")))
                        .w(px(24.))
                        .h(px(24.))
                        .items_center()
                        .justify_center()
                        .hover(|s| s.bg(|| theme().accent))
                        .on_press(move || open.set(Open(false)))
                        .child(lucide_icon(Lucide::Minus, 15., || {
                            color(theme().foreground)
                        })),
                ),
        )
        .child(
            when(
                move || tasks.with(Vec::is_empty),
                || {
                    view()
                        .h(px(100.))
                        .w_full()
                        .flex_row()
                        .items_center()
                        .justify_center()
                        .gap_2()
                        .child(
                            view()
                                .w(px(16.))
                                .h(px(16.))
                                .rounded_full()
                                .bg(crate::theme::success)
                                .items_center()
                                .justify_center()
                                .child(lucide_icon(Lucide::Check, 12., || {
                                    color(crate::theme::success()).readable_text()
                                })),
                        )
                        .child(
                            text(tr("tasks.done"))
                                .text_size(px(12.))
                                .text_color(|| theme().muted_foreground),
                        )
                },
            )
            .otherwise(move || {
                scroll()
                    .max_h(px(330.))
                    .w_full()
                    .child(view().w_full().flex_col().child(each(
                        move || tasks.get(),
                        |task| task.id.clone(),
                        |row, _| dynamic(move || task_row(row.get())),
                    )))
            }),
        )
}

fn task_popup(anchor: View, tasks: Memo<Vec<Task>>) -> impl IntoElement {
    let open = crate::projects::local::<Open>();
    popup(Placement::Top)
        .align(Align::Start)
        .open(move || Some(open.get().0))
        .on_open_change(move |event: &nsh_base::PopoverEvent| {
            if let nsh_base::PopoverEvent::OpenChange(value, _) = event {
                open.set(Open(*value));
            }
        })
        .trigger(anchor)
        .child(when(move || open.get().0, move || content(open, tasks)))
}

/// The Processes menu remains available when the status bar is hidden.
/// Keep the popup attached to the bottom edge without a visible button.
pub(super) fn without_status_bar() -> impl IntoElement {
    view()
        .absolute()
        .left(px(8.))
        .bottom(px(0.))
        .child(task_popup(view().size(px(1.)), computed(pending)))
}

pub(super) fn trigger() -> impl IntoElement {
    let tasks = computed(pending);
    let anchor = view()
        .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
        .test_id("tasks.trigger")
        .accessible(true)
        .focusable(true)
        .label(tr("tasks.title"))
        .tooltip(hint_tooltip(tr("tasks.title")))
        .cursor_pointer()
        .min_h(px(24.))
        .py_0p5()
        .px_1()
        .flex_row()
        .items_center()
        .gap_1p5()
        .rounded(px(4.))
        .hover(|s| s.bg(|| theme().accent))
        .child(dynamic(move || {
            let all = tasks.get();
            let Some(task) = all
                .iter()
                .find(|t| t.progress.is_some())
                .or_else(|| all.first())
            else {
                return lucide_icon(Lucide::Activity, 14., || color(theme().muted_foreground))
                    .into_element();
            };
            view()
                .flex_row()
                .items_center()
                .gap_1p5()
                .child(
                    text(task.name.clone())
                        .max_w(px(118.))
                        .truncate()
                        .text_size(px(11.5)),
                )
                .child(text(format!("({})", all.len())).text_size(px(11.5)))
                .when_some(task.progress, |v, n| {
                    v.child(view().w(px(72.)).child(meter(n)))
                })
                .when(task.progress.is_none(), |v| {
                    v.child(spinner_icon(13., || color(theme().ring)))
                })
                .into_element()
        }));
    task_popup(anchor, tasks)
}

#[cfg(test)]
mod tests {
    use super::*;
    use nsh_core::platform::Os;
    use nsh_engine::{EngineConfig, Size};
    use nsh_testing::Headless;

    #[component]
    fn HiddenStatusBar() -> impl IntoElement {
        crate::projects::test_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(LanguageOption::En);
        view()
            .relative()
            .size_full()
            .child(crate::controls::secondary_button("Show processes", show))
            .child(without_status_bar())
    }

    #[test]
    fn menu_opens_processes_without_a_visible_status_trigger() -> Result<(), String> {
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<HiddenStatusBar>());
        config.environment.os = Os::MacOs;
        config.viewport = Size::new(px(1040.), px(360.));
        let mut app = Headless::start(config).unwrap();
        app.wait_for("Show processes")?;
        for action in ["escape", "Hide"] {
            app.press("Show processes")?;
            app.wait_for("All background tasks completed")?;
            assert!(app.screen().layout("id:tasks.trigger")?.is_none());
            let bounds = app.screen().layout("id:tasks.panel")?.unwrap().bounds;
            assert!(
                bounds.top() >= px(0.) && bounds.bottom() <= px(360.),
                "{bounds:?}"
            );
            if action == "escape" {
                app.press_key("escape")?;
            } else {
                app.press(action)?;
            }
            app.wait_for_gone("id:tasks.panel", Duration::from_secs(1))?;
        }
        Ok(())
    }

    #[component]
    fn PluginTaskHarness() -> impl IntoElement {
        crate::projects::test_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(LanguageOption::En);
        crate::plugins::initialize();
        store::tasks::plugin_update(open_deveco_core::plugin::host::PluginTaskUpdate {
            plugin_id: "demo.tools".into(),
            generation: 1,
            task_id: "sync".into(),
            fraction: 0.4,
            message: "Fetching artifacts".into(),
            cancellable: true,
            active: true,
        });
        view()
            .size_full()
            .flex_col()
            .child(text(move || {
                let count = pending()
                    .iter()
                    .filter(|task| matches!(&task.id, store::tasks::Id::Plugin(..)))
                    .count();
                format!("{count} plugin jobs")
            }))
            .child(
                nsh_base::button()
                    .test_id("finish-plugin-task")
                    .on_press(move || {
                        store::tasks::plugin_update(
                            open_deveco_core::plugin::host::PluginTaskUpdate {
                                plugin_id: "demo.tools".into(),
                                generation: 1,
                                task_id: "sync".into(),
                                fraction: 0.0,
                                message: String::new(),
                                cancellable: false,
                                active: false,
                            },
                        );
                    })
                    .child(text("Finish plugin task")),
            )
            .child(view().flex_1())
            .child(trigger())
    }

    #[test]
    fn plugin_progress_reaches_status_bar_and_finishing_removes_it() -> Result<(), String> {
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<PluginTaskHarness>());
        config.environment.os = Os::MacOs;
        config.viewport = Size::new(px(1040.), px(720.));
        let mut app = Headless::start(config).expect("plugin task list");
        app.wait_for("1 plugin jobs")?;
        app.press("id:tasks.trigger")?;
        app.wait_for("Fetching artifacts")?;
        app.wait_for("40%")?;
        app.press("Cancel Task")?;
        app.press("Finish plugin task")?;
        app.wait_for("0 plugin jobs")?;
        Ok(())
    }

    #[component]
    fn Background() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(LanguageOption::En);
        crate::plugins::initialize();
        let transfer = std::rc::Rc::new(std::cell::RefCell::new(
            None::<(store::tasks::Id, open_deveco_core::TaskContext)>,
        ));
        let create = transfer.clone();
        view()
            .size_full()
            .flex_col()
            .child(
                nsh_base::button()
                    .on_press(move || {
                        *create.borrow_mut() = Some(store::tasks::start_remote(
                            "vcs.fetch",
                            std::path::Path::new("/example"),
                        ))
                    })
                    .child(text("Start example")),
            )
            .child(text(move || {
                format!("Cancelled {}", {
                    let _ = pending();
                    transfer
                        .borrow()
                        .as_ref()
                        .is_some_and(|(_, task)| task.cancelled())
                })
            }))
            .child(view().flex_1())
            .child(trigger())
    }

    #[test]
    fn process_list_opens_idle_and_cancels_the_displayed_transfer() -> Result<(), String> {
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<Background>());
        config.environment.os = Os::Windows;
        config.viewport = Size::new(px(1040.), px(720.));
        let mut app = Headless::start(config).expect("status tasks");
        app.wait_for("id:tasks.trigger")?;
        app.press("id:tasks.trigger")?;
        app.wait_for("All background tasks completed")?;
        app.press("Hide")?;
        app.wait_for_gone("id:tasks.panel", Duration::from_secs(1))?;
        app.press("Start example")?;
        app.wait_for("(1)")?;
        app.press("id:tasks.trigger")?;
        app.press("Cancel Task")?;
        app.wait_for("Cancelled true")
    }
}
