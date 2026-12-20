//! The assistant is a docked tool window with a fixed composer.
mod settings;
use crate::{
    controls::{
        icon_button, icon_menu_action, icon_menu_check_action, inline_input, lucide_icon,
        popup_menu, primary_button, scope_chip, secondary_button, text_field,
    },
    i18n::{tr, tr_string},
    icons::Lucide,
    services::app_services,
    store::{
        self,
        ai::{self, Context, Page, Turn, chat},
    },
};
use nsh_base::{button, theme};
use nsh_core::prelude::*;
use open_deveco_core::ai::Task;
pub(crate) use settings::settings;

fn col() -> View {
    view().flex_col().min_w(px(0.)).min_h(px(0.)).w_full()
}
fn row() -> View {
    view().flex_row().items_center().min_w(px(0.)).gap_1()
}
fn label(s: impl IntoReactive<SharedString>) -> impl IntoElement {
    text(s)
        .text_size(px(12.5))
        .text_color(|| theme().foreground)
}
fn muted(s: impl IntoReactive<SharedString>) -> impl IntoElement {
    text(s)
        .text_size(px(11.5))
        .text_color(|| theme().muted_foreground)
}
fn header() -> View {
    let mut head = row()
        .w_full()
        .flex_wrap()
        .px_2()
        .min_h(px(40.))
        .border_b_1()
        .border_color(|| theme().border)
        .child(
            text(tr("ai.title"))
                .font_weight(FontWeight::MEDIUM)
                .text_size(px(13.))
                .text_color(|| theme().foreground),
        )
        .child(view().flex_1())
        .child(icon_button(
            Lucide::Plus,
            tr("ai.new"),
            || false,
            || ai::new_chat(None),
        ));
    for (icon, key, page) in [
        (Lucide::Clock, "ai.history", Page::History),
        (Lucide::Bot, "ai.agent", Page::Agents),
        (Lucide::Plug, "ai.mcp", Page::Tools),
        (Lucide::Box, "ai.model", Page::Model),
        (Lucide::BookOpen, "ai.rules", Page::Rules),
    ] {
        let active = move || chat().with(|s| s.page == page);
        head = head.child(icon_button(icon, tr(key), active, move || {
            ai::page(if active() { Page::Chat } else { page })
        }));
    }
    head.child(icon_button(
        Lucide::Settings,
        tr("ai.configure"),
        || false,
        || store::select_settings_page(store::SettingsPage::Assistant),
    ))
    .child(icon_button(
        Lucide::Minus,
        tr("ai.hide"),
        || false,
        store::toggle_right_panel,
    ))
}

const TASKS: [Task; 6] = [
    Task::Ask,
    Task::Edit,
    Task::Component,
    Task::Explain,
    Task::Fix,
    Task::Tests,
];
fn mode_menu() -> impl IntoElement {
    let mut menu = popup_menu().trigger(
        row()
            .accessible(true)
            .focusable(true)
            .h(px(24.))
            .px_1p5()
            .gap_1()
            .rounded(px(4.))
            .hover(|s| s.bg(|| theme().accent))
            .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
            .child(lucide_icon(Lucide::Sparkles, 12., || {
                color(theme().muted_foreground)
            }))
            .child(label(move || chat().with(|s| tr(ai::task_key(s.task))())))
            .child(lucide_icon(Lucide::ChevronDown, 12., || {
                color(theme().muted_foreground)
            })),
    );
    for task in TASKS {
        menu = menu.child(icon_menu_check_action(
            move || chat().with(|s| s.task == task),
            tr(ai::task_key(task)),
            move || chat().update(|s| s.task = task),
        ))
    }
    menu
}
fn context_key(c: Context) -> &'static str {
    match c {
        Context::None => "ai.context",
        Context::File => "ai.file",
        Context::Selection => "ai.selection",
    }
}
fn composer() -> View {
    let mut context = popup_menu().trigger(
        row()
            .accessible(true)
            .focusable(true)
            .h(px(24.))
            .px_1p5()
            .gap_1()
            .rounded(px(4.))
            .bg(|| theme().muted)
            .hover(|s| s.bg(|| theme().accent))
            .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
            .child(lucide_icon(Lucide::AtSign, 13., || {
                color(theme().foreground)
            }))
            .child(label(move || chat().with(|s| tr(context_key(s.context))())))
            .child(lucide_icon(Lucide::ChevronDown, 11., || {
                color(theme().muted_foreground)
            })),
    );
    for c in [Context::File, Context::Selection, Context::None] {
        let icon = match c {
            Context::File => Lucide::FileCode,
            Context::Selection => Lucide::Code,
            Context::None => Lucide::X,
        };
        context = context.child(icon_menu_action(
            Some(icon),
            tr(if c == Context::None {
                "ai.remove"
            } else {
                context_key(c)
            }),
            None,
            move || {
                chat().update(|s| {
                    s.context = c;
                    if c == Context::None {
                        s.diagnostic = None;
                        s.tool_result.clear()
                    }
                })
            },
        ));
    }
    let model = app_services()
        .ai
        .map(|s| s.settings().model)
        .unwrap_or_default();
    col()
        .p_2()
        .gap_1()
        .child(when(
            || chat().with(|s| !s.error.is_empty()),
            || {
                text(|| chat().with(|s| s.error.clone()))
                    .text_size(px(12.))
                    .text_color(|| theme().destructive)
            },
        ))
        .child(
            col()
                .rounded(px(8.))
                .p_2()
                .gap_1()
                .border_1()
                .border_color(|| theme().input)
                .bg(|| theme().background)
                .child(
                    row()
                        .w_full()
                        .flex_wrap()
                        .child(context)
                        .child(view().flex_1())
                        .child(scope_chip(
                            tr("ai.thinking"),
                            || chat().with(|s| s.thinking),
                            || chat().update(|s| s.thinking = !s.thinking),
                        )),
                )
                .child(when(
                    || chat().with(|s| s.diagnostic.is_some() || !s.tool_result.is_empty()),
                    || {
                        row()
                            .w_full()
                            .child(
                                text(|| {
                                    chat().with(|s| {
                                        s.diagnostic
                                            .as_ref()
                                            .map(|d| d.message.clone())
                                            .unwrap_or_else(|| s.tool_result.clone())
                                    })
                                })
                                .flex_1()
                                .text_size(px(12.))
                                .truncate(),
                            )
                            .child(icon_button(
                                Lucide::X,
                                tr("ai.remove"),
                                || false,
                                || {
                                    chat().update(|c| {
                                        c.diagnostic = None;
                                        c.tool_result.clear();
                                        c.context = Context::None
                                    })
                                },
                            ))
                    },
                ))
                .child(
                    inline_input()
                        .w_full()
                        .h(px(62.))
                        .multiline(true)
                        .test_id("assistant-prompt")
                        .placeholder(tr_string("ai.placeholder"))
                        .value(|| chat().with(|s| s.prompt.clone()))
                        .on_change(|s: &str| chat().update(|c| c.prompt = s.to_owned()))
                        .on_submit(|_: &str| ai::send()),
                )
                .child(
                    row()
                        .w_full()
                        .flex_wrap()
                        .child(mode_menu())
                        .child(
                            button()
                                .min_w(px(48.))
                                .max_w(px(155.))
                                .h(px(24.))
                                .px_1p5()
                                .flex_row()
                                .items_center()
                                .gap_1()
                                .rounded(px(4.))
                                .hover(|s| s.bg(|| theme().accent))
                                .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
                                .cursor_pointer()
                                .tooltip(crate::controls::hint_tooltip(tr("ai.model")))
                                .on_press(|| ai::page(Page::Model))
                                .child(lucide_icon(Lucide::Bot, 12., || {
                                    color(theme().muted_foreground)
                                }))
                                .child(
                                    text(move || {
                                        if model.is_empty() {
                                            nsh_core::t!("ai.model")
                                        } else {
                                            model.clone()
                                        }
                                    })
                                    .flex_1()
                                    .min_w(px(0.))
                                    .text_size(px(12.))
                                    .truncate()
                                    .text_color(|| theme().muted_foreground),
                                )
                                .child(lucide_icon(Lucide::ChevronDown, 11., || {
                                    color(theme().muted_foreground)
                                })),
                        )
                        .child(view().flex_1())
                        .child(
                            when(ai::busy, || {
                                icon_button(Lucide::Square, tr("ai.stop"), || true, ai::stop)
                            })
                            .otherwise(|| {
                                icon_button(Lucide::Send, tr("ai.send"), || false, ai::send)
                                    .test_id("assistant-send")
                            }),
                        ),
                ),
        )
        .child(muted(tr("ai.review")))
}

fn landing() -> View {
    let config = app_services().ai.map(|s| s.settings()).unwrap_or_default();
    let mut body = col()
        .flex_1()
        .items_center()
        .justify_center()
        .p_3()
        .gap_3()
        .child(lucide_icon(Lucide::Sparkles, 48., || color(theme().ring)))
        .child(
            text(tr("ai.welcome"))
                .text_size(px(22.))
                .font_weight(FontWeight::BOLD)
                .text_color(|| theme().foreground),
        )
        .child(label(tr("ai.caption")));
    if !config.enabled {
        body = body
            .child(primary_button(tr("ai.configure"), || ai::page(Page::Model)))
            .child(muted(tr("ai.off")));
    }
    body
}
fn history() -> View {
    let mut list = col().gap_2().p_3().child(label(tr("ai.history")));
    let sessions = chat().with_untracked(|s| {
        s.history
            .iter()
            .map(|v| v[0].prompt.clone())
            .collect::<Vec<_>>()
    });
    if sessions.is_empty() {
        list = list.child(muted(tr("ai.no_history")))
    }
    for (index, title) in sessions.into_iter().enumerate() {
        list = list.child(
            button()
                .w_full()
                .h(px(28.))
                .px_2()
                .flex_row()
                .items_center()
                .gap_1p5()
                .rounded(px(4.))
                .hover(|s| s.bg(|| theme().accent))
                .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
                .on_press(move || ai::new_chat(Some(index)))
                .child(lucide_icon(Lucide::Clock, 13., || {
                    color(theme().muted_foreground)
                }))
                .child(
                    text(title)
                        .flex_1()
                        .min_w(px(0.))
                        .text_size(px(13.))
                        .truncate(),
                ),
        );
    }
    list
}
fn agents() -> View {
    let mut list = col().p_3().gap_2().child(label(tr("ai.agent")));
    for task in TASKS {
        list = list.child(secondary_button(tr(ai::task_key(task)), move || {
            chat().update(|s| {
                s.task = task;
                s.page = Page::Chat
            })
        }));
    }
    list
}
fn code(value: String) -> impl IntoElement {
    nsh_base::editor()
        .w_full()
        .h(px(
            (value.lines().count() as f32 * 19. + 14.).clamp(40., 180.)
        ))
        .line_numbers(false)
        .read_only(true)
        .value(Some(value.into()))
        .font_size(px(12.5))
}
fn turn(turn: Turn) -> View {
    let mut body = col().gap_2().p_2().child(
        col()
            .rounded(px(6.))
            .p_2()
            .bg(|| theme().accent)
            .child(label(turn.prompt)),
    );
    if !turn.complete {
        return body.child(label(turn.reply));
    }
    for part in ai::parts(&turn.reply) {
        let block = match part {
            ai::Part::Text(text) => {
                body = body.child(label(text.to_owned()));
                continue;
            }
            ai::Part::Code(value) => value.to_owned(),
        };
        body = body.child(code(block.clone()));
        if let Some(target) = &turn.snapshot {
            let preview = signal(false);
            let snapshot = target.clone();
            let old = if turn.whole {
                snapshot.original.to_string()
            } else {
                snapshot.selection.clone()
            };
            let proposed = block.clone();
            let apply = snapshot.clone();
            let value = block.clone();
            body = body
                .child(
                    row()
                        .flex_wrap()
                        .child(secondary_button(tr("ai.insert"), move || {
                            if !snapshot.apply(&block, false) {
                                ai::error(nsh_core::t!("ai.stale"))
                            }
                        }))
                        .child(secondary_button(tr("ai.compare"), move || {
                            preview.update(|s| *s = !*s)
                        })),
                )
                .child(when(
                    move || preview.get(),
                    move || {
                        col()
                            .gap_1()
                            .child(
                                row()
                                    .child(muted(tr("ai.original")))
                                    .child(label("→"))
                                    .child(muted(tr("ai.proposed"))),
                            )
                            .child(
                                nsh_base::diff_view()
                                    .classes(crate::theme::diff_classes())
                                    .layout(nsh_base::DiffLayout::Unified)
                                    .old_value(Some(SharedString::from(old.clone())))
                                    .new_value(Some(SharedString::from(proposed.clone())))
                                    .w_full()
                                    .min_w(px(0.))
                                    .h(px(170.)),
                            )
                            .child(primary_button(tr("ai.apply"), {
                                let apply = apply.clone();
                                let value = value.clone();
                                move || {
                                    if apply.apply(&value, turn.whole) {
                                        preview.set(false)
                                    } else {
                                        ai::error(nsh_core::t!("ai.stale"))
                                    }
                                }
                            }))
                    },
                ));
        }
    }
    body
}

fn conversation() -> View {
    let turns = computed(|| chat().with(|s| s.turns.len()));
    col()
        .flex_1()
        .child(when(move || turns.get() == 0, landing).otherwise(move || {
            scroll()
                .w_full()
                .min_h(px(0.))
                .flex_1()
                .child(col().child(each(
                    move || (0..turns.get()).collect::<Vec<_>>(),
                    |i| *i,
                    |i, _| {
                        let index = i.get_untracked();
                        let text = computed(move || {
                            chat()
                                .with(|s| s.turns.get(index).map(|v| (v.reply.clone(), v.complete)))
                        });
                        dynamic(move || {
                            let _ = text.get();
                            let item = chat()
                                .with_untracked(|s| s.turns.get(index).cloned())
                                .unwrap_or_default();
                            turn(item).into_element()
                        })
                    },
                )))
        }))
        .child(composer())
}

fn secondary(page: Page) -> View {
    let mut tabs = row().w_full().flex_wrap().p_1();
    for (id, key) in [
        (Page::Agents, "ai.agent"),
        (Page::Tools, "ai.mcp"),
        (Page::Model, "ai.model"),
        (Page::Rules, "ai.rules"),
    ] {
        tabs = tabs.child(scope_chip(
            tr(key),
            move || page == id,
            move || ai::page(id),
        ))
    }
    let body = match page {
        Page::Agents => agents().into_element(),
        Page::History => history().into_element(),
        Page::Tools => settings::tools().into_element(),
        Page::Rules => settings::form(true).into_element(),
        Page::Model => settings::form(false).into_element(),
        Page::Chat => unreachable!("chat has its own composer"),
    };
    col()
        .flex_1()
        .child(tabs.child(view().flex_1()).child(icon_button(
            Lucide::X,
            tr("ai.close"),
            || false,
            || ai::page(Page::Chat),
        )))
        .child(scroll().w_full().flex_1().min_h(px(0.)).child(body))
}

pub(crate) fn panel() -> impl IntoElement {
    let page = computed(|| chat().with(|s| (s.page, s.generation)));
    col()
        .h_full()
        .bg(|| theme().card)
        .test_id("assistant-panel")
        .child(header())
        .child(dynamic(move || match page.get().0 {
            Page::Chat => conversation().into_element(),
            p => secondary(p).into_element(),
        }))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[component]
    fn AssistantHarness() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        panel()
    }
    #[test]
    fn switches_between_chat_and_provider_configuration_without_network() -> Result<(), String> {
        let mut cfg =
            nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<AssistantHarness>());
        cfg.viewport = nsh_engine::Size::new(px(460.), px(780.));
        let mut ui = nsh_testing::Headless::start(cfg).unwrap();
        ui.wait_for("Work with AI Assistant")?;
        ui.press("Model")?;
        ui.wait_for("API base URL")?;
        ui.press("Ollama")?;
        assert_eq!(
            ui.screen().input_text("id:ai.endpoint")?,
            Some("http://127.0.0.1:11434")
        );
        ui.press("Back to chat")?;
        ui.wait_for("Work with AI Assistant")?;
        Ok(())
    }
}
