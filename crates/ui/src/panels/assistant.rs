//! The assistant is a docked tool window with a fixed composer.
mod agent;
mod context;
mod history;
mod knowledge;
mod mentions;
mod prompts;
mod settings;
mod skills;
use super::console::{at_end, copy, selection::Selection};
use crate::controls::button;
use crate::editor::CodeViewTypography;
use crate::{
    controls::{
        icon_button, icon_menu_radio_action, inline_input, lucide_icon, popup_menu, primary_button,
        scope_chip, secondary_button, text_field,
    },
    i18n::{tr, tr_string},
    icons::Lucide,
    services::app_services,
    store::{
        self,
        ai::{self, Context, Page, Turn, chat},
    },
};
use nsh_base::theme;
use nsh_core::{
    element::{ScrollEvent, list},
    prelude::*,
};
use open_deveco_core::ai::Task;
pub(crate) use settings::settings;

pub(crate) fn agent_consent() -> impl IntoElement {
    agent::consent()
}

pub(crate) fn agent_calls(index: usize) -> impl IntoElement {
    agent::calls(index)
}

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
    let mut head = super::on_header_double_click(
        row()
            .w_full()
            .flex_wrap()
            .px_2()
            .min_h(px(40.))
            .border_b_1()
            .border_color(|| theme().border),
    )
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
        (Lucide::Blocks, "ai.skills", Page::Skills),
        (Lucide::Box, "ai.model", Page::Model),
        (Lucide::BookOpen, "ai.rules", Page::Rules),
        (Lucide::BookPlus, "ai.prompts", Page::Prompts),
        (Lucide::LibraryBig, "ai.knowledge", Page::Knowledge),
    ] {
        let active = move || chat().with(|s| s.page == page);
        let button = icon_button(icon, tr(key), active, move || {
            ai::page(if active() { Page::Chat } else { page })
        });
        let button = if key == "ai.skills" {
            button
                .test_id("assistant-skills")
                .tooltip(crate::controls::hint_tooltip_with_shortcut("ai.skills"))
        } else {
            button
        };
        head = head.child(button);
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
            .test_id("assistant-mode")
            .accessible(true)
            .label(move || chat().with(|s| tr(ai::task_key(s.task))()))
            .focusable(true)
            .cursor_pointer()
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
        menu = menu.child(icon_menu_radio_action(
            move || chat().with(|s| s.task == task),
            tr(ai::task_key(task)),
            move || {
                chat().update(|s| {
                    s.task = task;
                    s.error.clear();
                })
            },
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
fn composer(log: ElementRef, follow: Signal<bool>) -> View {
    let input = element_ref();
    let context_open = signal(false);
    let model = computed(|| ai::settings().model);
    col()
        .p_2()
        .gap_1()
        .child(when(
            || chat().with(|s| !s.error.is_empty()),
            || {
                text(|| chat().with(|s| s.error.clone()))
                    .test_id("assistant-error")
                    .min_w(px(0.))
                    .whitespace_normal()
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
                        .child(context::menu(context_open, input))
                        .child(
                            scope_chip(
                                tr("ai.agent"),
                                || chat().with(|s| s.agent),
                                || chat().update(|s| s.agent = !s.agent),
                            )
                            .test_id("assistant-agent")
                            .disabled(ai::busy),
                        )
                        .child(view().flex_1())
                        .child(
                            scope_chip(
                                tr("ai.thinking"),
                                || chat().with(|s| s.thinking),
                                || chat().update(|s| s.thinking = !s.thinking),
                            )
                            .test_id("assistant-thinking"),
                        ),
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
                                        c.context = Context::None;
                                        c.error.clear();
                                    })
                                },
                            ))
                    },
                ))
                .child(when(
                    || {
                        chat().with(|s| {
                            ai::requires_source(ai::effective_task(s))
                                && !ai::has_explicit_context(s)
                        })
                    },
                    || {
                        row()
                            .test_id("assistant-context-hint")
                            .w_full()
                            .items_start()
                            .gap_1p5()
                            .px_1p5()
                            .py_1()
                            .rounded(px(4.))
                            .bg(|| theme().muted.opacity(0.65))
                            .child(lucide_icon(Lucide::Info, 12., || {
                                color(theme().muted_foreground)
                            }))
                            .child(
                                text(tr("ai.context_required"))
                                    .flex_1()
                                    .min_w(px(0.))
                                    .whitespace_normal()
                                    .text_size(px(11.5))
                                    .text_color(|| theme().muted_foreground),
                            )
                    },
                ))
                .child(when(
                    || chat().with(|s| s.agent),
                    || muted(tr("agent.notice")),
                ))
                .child(mentions::attachments())
                .child(mentions::picker(input, context_open))
                .child(
                    inline_input()
                        .element_ref(&input)
                        .w_full()
                        .h(px(62.))
                        .multiline(true)
                        .submit_behavior(SubmitBehavior::Submit)
                        .test_id("assistant-prompt")
                        .placeholder(tr_string("ai.placeholder"))
                        .value(|| chat().with(|s| s.prompt.clone()))
                        .on_change(|s: &str| {
                            chat().update(|c| {
                                c.prompt = s.to_owned();
                                c.error.clear();
                            })
                        })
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
                                        let model = model.get();
                                        if model.is_empty() {
                                            nsh_core::t!("ai.model")
                                        } else {
                                            model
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
                        .child(when(
                            || chat().with(|s| !s.turns.is_empty()),
                            move || {
                                icon_button(
                                    Lucide::ChevronsDown,
                                    tr("profiles.end"),
                                    move || follow.get(),
                                    move || {
                                        follow.set(true);
                                        log.scroll_to_end(true);
                                    },
                                )
                                .test_id("assistant-end")
                            },
                        ))
                        .child(
                            when(ai::busy, || {
                                icon_button(Lucide::Square, tr("ai.stop"), || true, ai::stop)
                            })
                            .otherwise(|| {
                                icon_button(Lucide::Send, tr("ai.send"), || false, ai::send)
                                    .test_id("assistant-send")
                                    .disabled(|| !ai::can_send())
                            }),
                        ),
                ),
        )
        .child(muted(tr("ai.review")))
}

fn landing() -> View {
    col()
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
        .child(label(tr("ai.caption")))
        .child(when(
            || !ai::settings().enabled,
            || {
                col()
                    .items_center()
                    .gap_3()
                    .child(primary_button(tr("ai.configure"), || ai::page(Page::Model)))
                    .child(muted(tr("ai.off")))
            },
        ))
}
fn history() -> View {
    history::panel()
}
fn agents() -> View {
    let mut list = col().p_3().gap_2().child(label(tr("ai.agent")));
    for task in TASKS {
        list = list.child(secondary_button(tr(ai::task_key(task)), move || {
            chat().update(|s| {
                s.task = task;
                s.page = Page::Chat;
                s.error.clear();
            })
        }));
    }
    list
}
fn language(hint: &str) -> Option<SharedString> {
    if hint.is_empty() {
        return None;
    }
    let name = hint.to_ascii_lowercase();
    let path = std::path::PathBuf::from(format!("snippet.{name}"));
    Some(
        match name.as_str() {
            "c++" => "cpp",
            "shell" => "bash",
            _ => app_services()
                .syntax
                .language_for_path(&path)
                .unwrap_or(&name),
        }
        .to_owned()
        .into(),
    )
}

fn code(value: String, hint: &str) -> impl IntoElement {
    nsh_base::editor()
        .classes(crate::theme::editor_classes())
        .w_full()
        .h(px(
            (value.lines().count() as f32 * 19. + 14.).clamp(40., 180.)
        ))
        .line_numbers(false)
        .language(language(hint))
        .read_only(true)
        .value(Some(value.into()))
        .fixed_code_typography(12.5, 20.)
}
fn reply(index: usize) -> String {
    chat().with(|s| {
        s.turns
            .get(index)
            .map(|t| t.reply.clone())
            .unwrap_or_default()
    })
}

fn turn(turn: Turn, index: usize, selection: Selection) -> View {
    let prompt = SharedString::from(turn.prompt);
    let body = col().gap_2().p_2().child(
        col()
            .rounded(px(6.))
            .p_2()
            .bg(|| theme().accent)
            .child(label(prompt.clone()))
            .on_context_menu(selection.menu("context.copy_message", move || prompt.to_string())),
    );
    let mut answer = col()
        .gap_2()
        .children(turn.attached.into_iter().map(muted))
        .child(agent::calls(index))
        .on_context_menu(selection.menu("ai.copy_reply", move || reply(index)))
        .child(
            row().w_full().justify_end().child(
                icon_button(
                    Lucide::Copy,
                    tr("ai.copy_reply"),
                    || false,
                    move || copy(reply(index)),
                )
                .test_id(&format!("assistant-copy-reply-{index}"))
                .disabled(move || {
                    chat().with(|s| s.turns.get(index).is_none_or(|t| t.reply.is_empty()))
                }),
            ),
        );
    if !turn.usage.summary.is_empty() {
        answer = answer.child(muted(turn.usage.summary));
    }
    for (label, count) in [
        ("ai.input_tokens", turn.usage.input),
        ("ai.output_tokens", turn.usage.output),
    ] {
        if let Some(count) = count {
            answer = answer.child(muted(format!("{} {count}", nsh_core::t!(label))));
        }
    }
    if !turn.complete {
        return body.child(answer.child(label(move || SharedString::from(reply(index)))));
    }
    for (part_index, part) in ai::parts(&turn.reply).into_iter().enumerate() {
        let (hint, block) = match part {
            ai::Part::Text(text) => {
                answer = answer.child(label(text.to_owned()));
                continue;
            }
            ai::Part::Code { language, value } => (language, value.to_owned()),
        };
        let snippet = SharedString::from(block);
        let to_copy = snippet.clone();
        let insert = snippet.clone();
        let create = signal(false);
        let source = snippet.clone();
        let body = code(snippet.to_string(), hint);
        let mut actions = row().w_full().child(
            text(hint.to_owned())
                .min_w(px(0.))
                .flex_1()
                .truncate()
                .text_size(px(11.5))
                .text_color(|| theme().muted_foreground),
        );
        if let Some(target) = &turn.snapshot {
            let snapshot = target.clone();
            let value = snippet.clone();
            actions = actions.child(
                icon_button(
                    Lucide::GitCompare,
                    tr("ai.review_editor"),
                    || false,
                    move || {
                        snapshot.preview(&value, turn.whole);
                    },
                )
                .test_id(&format!("assistant-review-{index}-{part_index}")),
            );
        }
        answer = answer.child(
            col()
                .gap_1()
                .on_context_menu(selection.menu("ai.copy_code", move || snippet.to_string()))
                .child(
                    actions
                        .child(
                            icon_button(
                                Lucide::ArrowDownToLine,
                                tr("ai.insert_cursor"),
                                || false,
                                move || ai::edit::insert(&insert),
                            )
                            .test_id(&format!("assistant-insert-{index}-{part_index}")),
                        )
                        .child(
                            icon_button(
                                Lucide::FilePlus,
                                tr("ai.new_file"),
                                move || create.get(),
                                move || create.update(|show| *show = !*show),
                            )
                            .test_id(&format!("assistant-create-{index}-{part_index}")),
                        )
                        .child(
                            icon_button(
                                Lucide::Copy,
                                tr("ai.copy_code"),
                                || false,
                                move || copy(to_copy.to_string()),
                            )
                            .test_id(&format!("assistant-copy-code-{index}-{part_index}")),
                        ),
                )
                .child(body)
                .child(when(
                    move || create.get(),
                    move || {
                        let root = nsh_core::element::untracked(store::current_project_root);
                        let name = signal(String::new());
                        let error = signal(String::new());
                        let source = source.clone();
                        let submit =
                            move || match ai::edit::create(&root, &name.get_untracked(), &source) {
                                Ok(()) => create.set(false),
                                Err(e) => error.set(e),
                            };
                        col()
                            .gap_1()
                            .child(
                                text_field()
                                    .auto_focus(true)
                                    .label(tr("ai.file_path"))
                                    .placeholder(tr_string("ai.file_path"))
                                    .test_id(&format!("assistant-path-{index}-{part_index}"))
                                    .on_change(move |value: &str| {
                                        name.set(value.to_owned());
                                        error.set(String::new());
                                    })
                                    .on_submit({
                                        let submit = submit.clone();
                                        move |_: &str| submit()
                                    }),
                            )
                            .child(when(
                                move || !error.get().is_empty(),
                                move || {
                                    text(move || error.get()).text_color(|| theme().destructive)
                                },
                            ))
                            .child(
                                row()
                                    .justify_end()
                                    .child(secondary_button(tr("modals.cancel"), move || {
                                        create.set(false)
                                    }))
                                    .child(
                                        primary_button(tr("ai.new_file"), submit)
                                            .disabled(move || name.with(|v| v.trim().is_empty())),
                                    ),
                            )
                    },
                )),
        );
    }
    body.child(answer)
}

fn conversation() -> View {
    let turns = computed(|| chat().with(|s| s.turns.len()));
    let log = element_ref();
    let follow = signal(true);
    col()
        .flex_1()
        .child(when(move || turns.get() == 0, landing).otherwise(move || {
            let selection = Selection::new();
            let conversation = list(
                move || turns.get(),
                move |at| {
                    // Keep the text node mounted through streaming and only create
                    // fenced editors for a completed reply.
                    let entry = computed(move || {
                        let index = at.index();
                        chat().with(|s| s.turns.get(index).map(|t| (index, t.complete)))
                    });
                    dynamic(move || {
                        let (index, _) = entry.get()?;
                        let item = chat().with_untracked(|s| s.turns.get(index).cloned())?;
                        Some(turn(item, index, selection))
                    })
                },
            )
            .test_id("assistant-transcript")
            .element_ref(&log)
            .estimated_item_size(px(132.))
            .initial_scroll_at_end()
            .follow_end(px(4.))
            .follow_end_animated(true)
            .on_scroll(move |event: &ScrollEvent| follow.set(at_end(event)))
            .w_full()
            .min_h(px(0.))
            .flex_1();
            selection.area(col().flex_1()).child(conversation)
        }))
        .child(agent::consent())
        .child(composer(log, follow))
}

fn secondary(page: Page) -> View {
    let mut tabs = row().w_full().flex_wrap().p_1();
    for (id, key) in [
        (Page::Agents, "ai.agent"),
        (Page::Tools, "ai.mcp"),
        (Page::Skills, "ai.skills"),
        (Page::Model, "ai.model"),
        (Page::Rules, "ai.rules"),
        (Page::Prompts, "ai.prompts"),
        (Page::Knowledge, "ai.knowledge"),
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
        Page::Skills => skills::panel().into_element(),
        Page::Rules => settings::form(true).into_element(),
        Page::Model => settings::form(false).into_element(),
        Page::Prompts => prompts::panel().into_element(),
        Page::Knowledge => knowledge::panel().into_element(),
        Page::Chat => unreachable!("chat has its own composer"),
    };
    col()
        .flex_1()
        .child(
            tabs.child(view().flex_1()).child(
                icon_button(Lucide::X, tr("ai.close"), || false, || ai::page(Page::Chat))
                    .test_id("assistant-close"),
            ),
        )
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
    use crate::plugins::EditorTarget;
    use std::time::Duration;
    #[component]
    fn AssistantHarness() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        panel()
    }
    const REPLY: &str = "Intro\n```ets\n  build() {}\n```";
    #[component]
    fn StreamHarness() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        chat().update(|s| {
            s.turns = vec![Turn {
                prompt: "Show an example".into(),
                reply: "Streaming".into(),
                ..Default::default()
            }];
        });
        col()
            .h_full()
            .child(
                button()
                    .on_press(|| {
                        chat().update(|s| {
                            s.turns[0].reply = REPLY.into();
                            s.turns[0].complete = true;
                        })
                    })
                    .child(text("Finish")),
            )
            .child(conversation())
    }
    #[test]
    fn copies_streaming_and_complete_replies_and_only_the_code() -> Result<(), String> {
        let mut cfg = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<StreamHarness>());
        cfg.viewport = nsh_engine::Size::new(px(520.), px(780.));
        let mut ui = nsh_testing::Headless::start(cfg).unwrap();
        ui.wait_for("Streaming")?;
        ui.press("id:assistant-copy-reply-0")?;
        assert_eq!(ui.screen().clipboard(), Some("Streaming"));
        ui.press("Finish")?;
        ui.wait_for("id:assistant-copy-code-0-1")?;
        ui.press("id:assistant-copy-code-0-1")?;
        assert_eq!(ui.screen().clipboard(), Some("  build() {}"));
        ui.press("id:assistant-copy-reply-0")?;
        assert_eq!(ui.screen().clipboard(), Some(REPLY));
        ui.press("id:assistant-end")?;
        assert_eq!(language("C++").as_deref(), Some("cpp"));
        assert_eq!(language("ArkTS").as_deref(), Some("arkts"));
        assert_eq!(language(""), None);
        Ok(())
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

    #[component]
    fn WorkspaceChat() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        crate::store::seed_plugin_editor();
        crate::workbench::bind(false);
        panel()
    }

    #[test]
    fn enter_submits_multiline_chat_and_reports_an_unavailable_service() -> Result<(), String> {
        let mut cfg = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<WorkspaceChat>());
        cfg.environment.os = nsh_core::platform::Os::MacOs;
        cfg.viewport = nsh_engine::Size::new(px(520.), px(820.));
        let mut ui = nsh_testing::Headless::start(cfg).unwrap();
        let field = "id:assistant-prompt";
        ui.wait_for(field)?;
        assert!(!ui.screen().enabled("id:assistant-send")?);
        ui.type_text(field, "Question")?;
        ui.press_key("shift+enter")?;
        ui.press_key("alt+enter")?;
        assert_eq!(
            ui.screen().input_text(field)?,
            Some(
                "Question

"
            )
        );
        assert!(ui.screen().enabled("id:assistant-send")?);
        ui.press_key("enter")?;
        ui.wait_for("AI service unavailable")?;
        assert_eq!(
            ui.screen().input_text(field)?,
            Some(
                "Question

"
            )
        );
        Ok(())
    }

    #[test]
    fn prompt_templates_and_knowledge_pages_expose_local_controls() -> Result<(), String> {
        let mut cfg =
            nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<AssistantHarness>());
        cfg.viewport = nsh_engine::Size::new(px(520.), px(820.));
        let mut ui = nsh_testing::Headless::start(cfg).unwrap();
        ui.wait_for("Work with AI Assistant")?;
        ui.press("Prompt Templates")?;
        ui.wait_for("id:prompt-name")?;
        ui.wait_for("id:prompt-create")?;
        ui.type_text("id:prompt-name", "Review")?;
        ui.type_text("id:prompt-text", "Review this change")?;
        ui.press("id:prompt-create")?;
        ui.wait_for("AI service unavailable")?;
        ui.press("Knowledge Index")?;
        ui.wait_for("id:knowledge-update")?;
        ui.wait_for("id:knowledge-status")?;
        ui.press("Knowledge Index")?;
        ui.wait_for("id:assistant-prompt")?;
        Ok(())
    }

    #[test]
    fn chat_picker_keeps_the_question_and_allows_removing_context() -> Result<(), String> {
        let mut cfg =
            nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<AssistantHarness>());
        cfg.viewport = nsh_engine::Size::new(px(520.), px(820.));
        cfg.environment.os = nsh_core::platform::Os::MacOs;
        let mut ui = nsh_testing::Headless::start(cfg).unwrap();
        let field = "id:assistant-prompt";
        ui.wait_for(field)?;
        ui.type_text(field, "@")?;
        ui.wait_for("id:assistant-choices")?;
        for category in ["@file", "@build-log", "@docs"] {
            assert!(
                !ui.screen().layout(category)?.unwrap().clipped,
                "{category}"
            );
        }
        ui.clear(field)?;
        ui.type_text(field, "Explain @prob")?;
        ui.wait_for("id:assistant-choices")?;
        ui.press_key("tab")?;
        ui.wait_for("@problems")?;
        assert_eq!(ui.screen().input_text(field)?, Some("Explain "));
        ui.press("@problems")?;
        ui.wait_for_gone("@problems", std::time::Duration::from_secs(1))?;
        ui.type_text(field, "@file")?;
        ui.wait_for("id:assistant-choices")?;
        ui.press_key("escape")?;
        ui.wait_for_gone("id:assistant-choices", std::time::Duration::from_secs(1))?;
        assert!(
            ui.screen()
                .input_text(field)?
                .is_some_and(|t| t.ends_with("@file"))
        );
        ui.press_key("backspace")?;
        ui.press_key("e")?;
        ui.wait_for("id:assistant-choices")?;
        // Shift+Tab leaves the field. Clicking a macOS button can keep
        // keyboard focus in the composer.
        ui.press_key("shift+tab")?;
        ui.wait_for_gone("id:assistant-choices", std::time::Duration::from_secs(1))?;
        ui.clear(field)?;
        ui.type_text(field, "@bogus")?;
        ui.wait_for("No matching context")?;
        ui.press_key("escape")?;
        ui.wait_for_gone("No matching context", std::time::Duration::from_secs(1))?;
        ui.clear(field)?;
        ui.type_text(field, "/ex")?;
        ui.press("/explain")?;
        assert_eq!(ui.screen().input_text(field)?, Some(""));
        ui.type_text(field, "@prob")?;
        ui.press_key("enter")?;
        ui.wait_for("@problems")?;
        ui.wait_for_gone("id:assistant-error", std::time::Duration::from_secs(1))?;
        Ok(())
    }

    #[derive(Default)]
    struct CapturingProvider {
        requests: std::sync::Mutex<Vec<open_deveco_core::ai::AiRequest>>,
    }

    impl open_deveco_core::ai::AiProvider for CapturingProvider {
        fn stream(
            &self,
            request: &open_deveco_core::ai::AiRequest,
            _: &std::sync::atomic::AtomicBool,
            emit: &mut dyn FnMut(&str),
        ) -> open_deveco_core::CoreResult<()> {
            self.requests.lock().unwrap().push(request.clone());
            emit("OK");
            Ok(())
        }
        fn tools(
            &self,
            _: &std::sync::atomic::AtomicBool,
        ) -> open_deveco_core::CoreResult<Vec<open_deveco_core::ai::McpTool>> {
            Ok(Vec::new())
        }
        fn call_tool(
            &self,
            _: &str,
            _: &str,
            _: &std::sync::atomic::AtomicBool,
        ) -> open_deveco_core::CoreResult<String> {
            Err(open_deveco_core::CoreError::NotImplemented("mock"))
        }
    }

    struct MockAiService {
        provider: std::sync::Arc<CapturingProvider>,
        settings: open_deveco_core::ai::AiSettings,
    }

    impl open_deveco_core::ai::AiService for MockAiService {
        fn provider(
            &self,
        ) -> open_deveco_core::CoreResult<std::sync::Arc<dyn open_deveco_core::ai::AiProvider>>
        {
            Ok(self.provider.clone())
        }
        fn settings(&self) -> open_deveco_core::ai::AiSettings {
            self.settings.clone()
        }
        fn configure(
            &self,
            _: open_deveco_core::ai::AiSettings,
            _: String,
        ) -> open_deveco_core::CoreResult<()> {
            Ok(())
        }
    }

    struct RestoreServices(open_deveco_core::AppServices);
    impl Drop for RestoreServices {
        fn drop(&mut self) {
            crate::services::set_app_services(self.0.clone());
        }
    }

    #[component]
    fn ScopedChatHarness() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        crate::plugins::initialize();
        crate::store::seed_plugin_editor_arkts(
            "SECRET_FILE_HEADER\nSELECTED_SNIPPET_ONLY\nSECRET_FILE_FOOTER",
        );
        ai::seed_scoped_chat_context("5.0.0(12)", "PROBLEM_ONLY_MARKER");
        crate::workbench::bind(false);
        let _poll = set_interval(Duration::from_millis(10), ai::poll);
        view()
            .size_full()
            .flex_row()
            .child(
                view()
                    .w(px(420.))
                    .h_full()
                    .flex_col()
                    .child(secondary_button("Select Middle Line", || {
                        if let Some((_, api)) = EditorTarget::active().api() {
                            api.set_selections(vec![nsh_base::editor::EditorSelection::new(
                                nsh_base::editor::EditorPosition::new(1, 0),
                                nsh_base::editor::EditorPosition::new(1, 21),
                            )]);
                        }
                    }))
                    .child(crate::editor::editor_pane()),
            )
            .child(view().flex_1().h_full().child(panel()))
    }

    fn setup_mock_provider() -> (RestoreServices, std::sync::Arc<CapturingProvider>) {
        let old = crate::services::default_services();
        let restore = RestoreServices(old.clone());
        let provider = std::sync::Arc::new(CapturingProvider::default());
        let service = std::sync::Arc::new(MockAiService {
            provider: provider.clone(),
            settings: open_deveco_core::ai::AiSettings {
                enabled: true,
                model: "mock".into(),
                ..Default::default()
            },
        });
        crate::services::set_app_services(open_deveco_core::AppServices {
            ai: Some(service),
            ..old
        });
        (restore, provider)
    }

    #[test]
    fn explicit_context_removal_blocks_all_source_modes_and_slash_commands() -> Result<(), String> {
        let (_restore, provider) = setup_mock_provider();
        let mut cfg =
            nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<ScopedChatHarness>());
        cfg.environment.os = nsh_core::platform::Os::MacOs;
        cfg.viewport = nsh_engine::Size::new(px(980.), px(820.));
        let mut ui = nsh_testing::Headless::start(cfg).unwrap();
        let timeout = Duration::from_secs(1);
        let field = "id:assistant-prompt";
        let context = "id:assistant-context";
        ui.wait_for(field)?;
        ui.wait_for("SECRET_FILE_HEADER")?;

        // All three source modes fail fast without attaching unseen file after explicit removal.
        for mode_label in [
            "Explain selected code",
            "Suggest a fix",
            "Generate Hypium tests",
        ] {
            ui.press("id:assistant-mode")?;
            ui.press(mode_label)?;
            ui.press(context)?;
            ui.press("id:ai.file")?;
            ui.wait_for_gone("id:assistant-context-menu", timeout)?;
            ui.wait_for("Current file")?;
            ui.wait_for_gone("id:assistant-context-hint", timeout)?;

            ui.press(context)?;
            ui.press("id:ai.remove")?;
            ui.wait_for_gone("id:assistant-context-menu", timeout)?;
            ui.wait_for("Add Context")?;
            ui.wait_for("id:assistant-context-hint")?;

            ui.clear(field)?;
            ui.type_text(field, "check cleanly")?;
            ui.press("id:assistant-send")?;
            ui.wait_for("id:assistant-error")?;
            ui.wait_for("Choose a file, code selection, or @ attachment before sending.")?;
            assert!(provider.requests.lock().unwrap().is_empty());
        }

        // Slash commands via both autocomplete picker and direct typing keep Context::None.
        ui.press("id:assistant-mode")?;
        ui.press("HarmonyOS Ask")?;
        for (prefix, cmd) in [("/ex", "/explain"), ("/fi", "/fix"), ("/te", "/test")] {
            ui.press(context)?;
            ui.press("id:ai.file")?;
            ui.wait_for_gone("id:assistant-context-menu", timeout)?;
            ui.wait_for("Current file")?;
            ui.press(context)?;
            ui.press("id:ai.remove")?;
            ui.wait_for_gone("id:assistant-context-menu", timeout)?;
            ui.wait_for("Add Context")?;

            ui.clear(field)?;
            ui.type_text(field, prefix)?;
            ui.wait_for("id:assistant-choices")?;
            ui.press(cmd)?;
            ui.wait_for("Add Context")?;
            ui.wait_for("id:assistant-context-hint")?;
            ui.type_text(field, "inspect")?;
            ui.press_key("enter")?;
            ui.wait_for("id:assistant-error")?;
            assert!(provider.requests.lock().unwrap().is_empty());

            ui.press("id:assistant-mode")?;
            ui.press("HarmonyOS Ask")?;
            ui.clear(field)?;
            ui.type_text(field, &format!("{cmd} direct check"))?;
            ui.wait_for("id:assistant-context-hint")?;
            ui.press("id:assistant-send")?;
            ui.wait_for("id:assistant-error")?;
            assert!(provider.requests.lock().unwrap().is_empty());
        }

        // Attaching @problems explicitly lets /explain succeed without leaking the open file or SDK.
        ui.clear(field)?;
        ui.type_text(field, "/explain @prob")?;
        ui.wait_for("id:assistant-choices")?;
        ui.press_key("tab")?;
        ui.wait_for("@problems")?;
        ui.wait_for_gone("id:assistant-context-hint", timeout)?;
        ui.wait_for_gone("id:assistant-error", timeout)?;
        ui.press("id:assistant-send")?;
        ui.wait_until("problems request sent", Duration::from_secs(3), |_| {
            provider.requests.lock().unwrap().len() == 1
        })?;
        ui.wait_for("OK")?;
        {
            let reqs = provider.requests.lock().unwrap();
            assert_eq!(reqs[0].task, Task::Explain);
            assert!(reqs[0].context.file_name.is_empty());
            assert!(reqs[0].context.code.is_empty());
            assert!(reqs[0].context.sdk.is_empty());
            assert!(reqs[0].context.tool_result.contains("PROBLEM_ONLY_MARKER"));
        }
        Ok(())
    }

    #[test]
    fn selection_and_file_scopes_send_only_matching_source_content() -> Result<(), String> {
        let (_restore, provider) = setup_mock_provider();
        let mut cfg =
            nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<ScopedChatHarness>());
        cfg.environment.os = nsh_core::platform::Os::MacOs;
        cfg.viewport = nsh_engine::Size::new(px(980.), px(820.));
        let mut ui = nsh_testing::Headless::start(cfg).unwrap();
        let timeout = Duration::from_secs(1);
        let field = "id:assistant-prompt";
        let context = "id:assistant-context";
        ui.wait_for(field)?;
        ui.wait_for("SECRET_FILE_HEADER")?;
        ui.press("Select Middle Line")?;

        // Selection scope sends only the selected snippet, never surrounding lines.
        ui.press("id:assistant-mode")?;
        ui.press("Explain selected code")?;
        ui.wait_for("id:assistant-context-hint")?;
        ui.press(context)?;
        ui.press("id:ai.selection")?;
        ui.wait_for_gone("id:assistant-context-menu", timeout)?;
        ui.wait_for("Selected code")?;
        ui.wait_for_gone("id:assistant-context-hint", timeout)?;
        ui.type_text(field, "explain selection")?;
        ui.press("id:assistant-send")?;
        ui.wait_until("selection request sent", Duration::from_secs(3), |_| {
            provider.requests.lock().unwrap().len() == 1
        })?;
        ui.wait_for("id:assistant-send")?;
        {
            let reqs = provider.requests.lock().unwrap();
            assert_eq!(reqs[0].task, Task::Explain);
            assert_eq!(reqs[0].context.file_name, "active.ets");
            assert_eq!(reqs[0].context.sdk, "5.0.0(12)");
            assert_eq!(reqs[0].context.code, "SELECTED_SNIPPET_ONLY");
            assert!(!reqs[0].context.code.contains("SECRET_FILE_HEADER"));
            assert!(!reqs[0].context.code.contains("SECRET_FILE_FOOTER"));
        }

        // After send resets context to Add Context, follow-up Explain requires re-selecting scope.
        ui.wait_for("Add Context")?;
        ui.wait_for("id:assistant-context-hint")?;

        // Explicit Current file scope with /fix sends the entire active file.
        ui.press(context)?;
        ui.press("id:ai.file")?;
        ui.wait_for_gone("id:assistant-context-menu", timeout)?;
        ui.wait_for("Current file")?;
        ui.wait_for_gone("id:assistant-context-hint", timeout)?;
        ui.type_text(field, "/fix bug")?;
        ui.press("id:assistant-send")?;
        ui.wait_until("file request sent", Duration::from_secs(3), |_| {
            provider.requests.lock().unwrap().len() == 2
        })?;
        {
            let reqs = provider.requests.lock().unwrap();
            assert_eq!(reqs[1].task, Task::Fix);
            assert_eq!(reqs[1].context.file_name, "active.ets");
            assert_eq!(reqs[1].context.sdk, "5.0.0(12)");
            assert_eq!(
                reqs[1].context.code,
                "SECRET_FILE_HEADER\nSELECTED_SNIPPET_ONLY\nSECRET_FILE_FOOTER"
            );
        }
        Ok(())
    }
}
