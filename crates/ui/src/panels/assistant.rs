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
            .min_h(move || px(crate::theme::display::dock_header_height()))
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
    .child(when(
        || chat().with(|s| s.page != Page::Chat && s.consent.is_some()),
        || {
            button()
                .test_id("assistant-header-consent")
                .accessibility_label(tr("ai.approval_pending_badge"))
                .on_press(ai::view_consent)
                .tooltip(crate::controls::hint_tooltip(tr(
                    "ai.approval_pending_hint",
                )))
                .flex_row()
                .items_center()
                .gap_1()
                .px_1p5()
                .py_0p5()
                .rounded(px(4.))
                .border_1()
                .border_color(|| crate::theme::warning().opacity(0.45))
                .bg(|| crate::theme::warning().opacity(0.14))
                .cursor_pointer()
                .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
                .child(lucide_icon(Lucide::TriangleExclamationPoint, 12., || {
                    color(crate::theme::warning())
                }))
                .child(
                    text(tr("ai.approval_pending_badge"))
                        .text_size(px(11.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(crate::theme::warning),
                )
        },
    ))
    .child(
        icon_button(Lucide::Plus, tr("ai.new"), || false, || ai::new_chat(None))
            .test_id("assistant-new-chat"),
    );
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
        } else if let Some(suffix) = key.strip_prefix("ai.") {
            button.test_id(&format!("assistant-nav-{suffix}"))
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
struct PendingAttachment {
    row_id: &'static str,
    remove_id: &'static str,
    icon: Lucide,
    badge_key: &'static str,
    remove_key: &'static str,
    body: fn() -> SharedString,
    tooltip: fn() -> SharedString,
    on_remove: fn(),
}

fn attachment_chip(spec: PendingAttachment) -> View {
    row()
        .test_id(spec.row_id)
        .w_full()
        .items_center()
        .gap_1p5()
        .px_2()
        .py_1()
        .rounded(px(6.))
        .bg(|| theme().muted)
        .border_1()
        .border_color(|| theme().border.opacity(0.45))
        .child(lucide_icon(spec.icon, 12.5, || {
            color(theme().muted_foreground)
        }))
        .child(
            text(tr(spec.badge_key))
                .flex_shrink_0()
                .px_1()
                .py_0p5()
                .rounded(px(3.))
                .bg(|| theme().secondary)
                .text_size(px(10.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(|| theme().secondary_foreground),
        )
        .child(
            text(spec.body)
                .flex_1()
                .min_w(px(0.))
                .text_size(px(12.))
                .text_color(|| theme().foreground)
                .truncate()
                .tooltip(crate::controls::hint_tooltip(spec.tooltip)),
        )
        .child(
            icon_button(Lucide::X, tr(spec.remove_key), || false, spec.on_remove)
                .test_id(spec.remove_id)
                .disabled(ai::busy)
                .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring)),
        )
}

fn diagnostic_body() -> SharedString {
    chat().with(|s| {
        s.diagnostic
            .as_ref()
            .map(|d| SharedString::from(d.message.clone()))
            .unwrap_or_default()
    })
}

fn diagnostic_tooltip() -> SharedString {
    chat().with(|s| {
        s.diagnostic
            .as_ref()
            .map(|d| SharedString::from(format!("{}:{} {}", d.file.display(), d.line, d.message)))
            .unwrap_or_default()
    })
}

fn tool_result_body() -> SharedString {
    chat().with(|s| SharedString::from(s.tool_result.replace(['\r', '\n'], " ")))
}

fn tool_result_tooltip() -> SharedString {
    chat().with(|s| SharedString::from(s.tool_result.clone()))
}

fn pending_attachments() -> impl IntoElement {
    when(
        || chat().with(|s| s.diagnostic.is_some() || !s.tool_result.is_empty()),
        || {
            col()
                .test_id("assistant-pending-attachments")
                .w_full()
                .gap_1()
                .child(when(
                    || chat().with(|s| s.diagnostic.is_some()),
                    || {
                        attachment_chip(PendingAttachment {
                            row_id: "assistant-diagnostic-attachment",
                            remove_id: "assistant-diagnostic-remove",
                            icon: Lucide::TriangleExclamationPoint,
                            badge_key: "ai.diagnostic_badge",
                            remove_key: "ai.remove_diagnostic",
                            body: diagnostic_body,
                            tooltip: diagnostic_tooltip,
                            on_remove: ai::clear_diagnostic,
                        })
                    },
                ))
                .child(when(
                    || chat().with(|s| !s.tool_result.is_empty()),
                    || {
                        attachment_chip(PendingAttachment {
                            row_id: "assistant-tool-attachment",
                            remove_id: "assistant-tool-remove",
                            icon: Lucide::Wrench,
                            badge_key: "ai.tool_result_badge",
                            remove_key: "ai.remove_tool_result",
                            body: tool_result_body,
                            tooltip: tool_result_tooltip,
                            on_remove: ai::clear_tool_result,
                        })
                    },
                ))
        },
    )
}

fn composer(log: ElementRef, follow: Signal<bool>) -> View {
    let input = element_ref();
    let context_open = signal(false);
    let model = computed(|| ai::settings().model);
    let enabled = computed(|| ai::settings().enabled);
    col()
        .p_2()
        .gap_1()
        .child(when(
            move || !enabled.get() && !chat().with(|s| s.turns.is_empty()),
            || {
                row()
                    .test_id("assistant-disabled-banner")
                    .w_full()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .px_2()
                    .py_1()
                    .rounded(px(6.))
                    .bg(|| theme().muted.opacity(0.65))
                    .child(lucide_icon(Lucide::Info, 12., || {
                        color(theme().muted_foreground)
                    }))
                    .child(
                        text(tr("ai.off"))
                            .flex_1()
                            .min_w(px(120.))
                            .whitespace_normal()
                            .text_size(px(11.5))
                            .text_color(|| theme().muted_foreground),
                    )
                    .child(
                        secondary_button(tr("ai.configure"), || ai::page(Page::Model))
                            .test_id("assistant-disabled-configure"),
                    )
            },
        ))
        .child(when(
            || chat().with(|s| !s.error.is_empty()),
            || {
                row()
                    .test_id("assistant-error")
                    .w_full()
                    .items_start()
                    .gap_1p5()
                    .px_2()
                    .py_1()
                    .rounded(px(6.))
                    .border_1()
                    .border_color(|| theme().destructive.opacity(0.35))
                    .bg(|| theme().destructive.opacity(0.10))
                    .child(lucide_icon(Lucide::TriangleExclamationPoint, 12., || {
                        color(theme().destructive)
                    }))
                    .child(
                        col()
                            .flex_1()
                            .min_w(px(0.))
                            .gap_1()
                            .child(
                                text(|| chat().with(|s| s.error.clone()))
                                    .w_full()
                                    .min_w(px(0.))
                                    .whitespace_normal()
                                    .text_size(px(12.))
                                    .text_color(|| theme().destructive),
                            )
                            .child(when(ai::has_failed_attachment, || {
                                row().w_full().flex_wrap().gap_1().child(
                                    secondary_button(
                                        tr("ai.remove_failed_attachment"),
                                        ai::remove_failed_attachment,
                                    )
                                    .test_id("assistant-remove-failed"),
                                )
                            })),
                    )
            },
        ))
        .child(when(
            || chat().with(|s| s.recoverable_draft.is_some()),
            move || {
                let focus_input = input;
                row()
                    .test_id("assistant-draft-recovery")
                    .w_full()
                    .flex_wrap()
                    .items_center()
                    .gap_1p5()
                    .px_2()
                    .py_1()
                    .rounded(px(6.))
                    .border_1()
                    .border_color(|| crate::theme::warning().opacity(0.35))
                    .bg(|| crate::theme::warning().opacity(0.10))
                    .child(lucide_icon(Lucide::RotateCw, 12., || {
                        color(crate::theme::warning())
                    }))
                    .child(
                        col()
                            .flex_1()
                            .min_w(px(120.))
                            .gap_0p5()
                            .child(
                                text(tr("ai.restore_draft_hint"))
                                    .w_full()
                                    .min_w(px(0.))
                                    .whitespace_normal()
                                    .text_size(px(11.5))
                                    .text_color(|| theme().foreground),
                            )
                            .child(
                                text(ai::recoverable_draft_preview)
                                    .w_full()
                                    .min_w(px(0.))
                                    .truncate()
                                    .text_size(px(11.))
                                    .text_color(|| theme().muted_foreground),
                            ),
                    )
                    .child(
                        secondary_button(tr("ai.restore_draft"), move || {
                            ai::restore_draft();
                            focus_input.focus();
                        })
                        .test_id("assistant-restore-draft"),
                    )
                    .child(
                        icon_button(
                            Lucide::X,
                            tr("ai.dismiss_draft"),
                            || false,
                            ai::dismiss_recoverable_draft,
                        )
                        .test_id("assistant-dismiss-draft"),
                    )
            },
        ))
        .child(when(ai::preparing_attachments, || {
            row()
                .test_id("assistant-preparing")
                .w_full()
                .items_center()
                .gap_1p5()
                .px_2()
                .py_1()
                .rounded(px(6.))
                .bg(|| theme().muted.opacity(0.65))
                .child(lucide_icon(Lucide::Clock, 12., || {
                    color(theme().muted_foreground)
                }))
                .child(
                    text(tr("ai.preparing_attachments"))
                        .flex_1()
                        .min_w(px(0.))
                        .whitespace_normal()
                        .text_size(px(11.5))
                        .text_color(|| theme().muted_foreground),
                )
        }))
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
                .child(pending_attachments())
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
                                .test_id("assistant-model-button")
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
                                    .test_id("assistant-stop")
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
#[derive(Clone, Default)]
struct PluginAgentUiState {
    refresh: u64,
    confirmed: std::collections::BTreeSet<(String, String)>,
    in_flight: std::collections::BTreeSet<(String, String)>,
    status_error: Option<String>,
}

fn plugin_agent_ui() -> Signal<PluginAgentUiState> {
    crate::projects::local::<PluginAgentUiState>()
}

fn dispatch_plugin_agent_action(
    key: (String, String),
    op: impl FnOnce(&dyn open_deveco_core::ai::AiService) -> open_deveco_core::CoreResult<()>
    + Send
    + 'static,
) {
    if plugin_agent_ui().with_untracked(|s| s.in_flight.contains(&key)) {
        return;
    }
    let Some(ai_svc) = app_services().ai else {
        return;
    };
    let done_key = key.clone();
    plugin_agent_ui().update(|s| {
        s.in_flight.insert(key);
        s.status_error = None;
    });
    crate::plugins::background_task(
        move |_| op(ai_svc.as_ref()).map_err(|err| err.to_string()),
        move |res| {
            plugin_agent_ui().update(|s| {
                s.in_flight.remove(&done_key);
                match res {
                    Ok(()) => s.refresh = s.refresh.wrapping_add(1),
                    Err(err) => s.status_error = Some(err),
                }
            });
        },
    );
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
    list.child(dynamic(move || {
        let (refresh, status_error) =
            plugin_agent_ui().with(|s| (s.refresh, s.status_error.clone()));
        let _ = refresh;
        let statuses = app_services()
            .ai
            .map(|svc| svc.plugin_agent_server_statuses())
            .unwrap_or_default();
        if statuses.is_empty() {
            return vec![];
        }
        let mut section = col()
            .pt_2()
            .gap_2()
            .child(label(tr("ai.plugin_agent_servers")));
        for entry in statuses {
            let key = (entry.plugin_id.clone(), entry.server_id.clone());
            let key_check = key.clone();
            let key_toggle = key.clone();
            let key_toggle_disabled = key.clone();
            let key_launch = key.clone();
            let key_launch_disabled = key.clone();
            let key_stop = key.clone();
            let key_stop_disabled = key.clone();
            let server_id = entry.server_id.clone();
            let supported = entry.target_supported;
            let running = entry.running;
            let status_key = if !supported {
                "ai.plugin_agent_unsupported"
            } else if running {
                "ai.plugin_agent_running"
            } else if entry.installed {
                "ai.plugin_agent_installed"
            } else {
                "ai.plugin_agent_not_installed"
            };
            let is_confirmed = move || plugin_agent_ui().with(|s| s.confirmed.contains(&key_check));
            let mut card = col()
                .p_2()
                .gap_1p5()
                .rounded(px(6.))
                .border_1()
                .border_color(|| theme().border)
                .bg(|| theme().muted.opacity(0.35))
                .child(
                    row()
                        .justify_between()
                        .child(label(entry.display_name.clone()))
                        .child(
                            text(tr(status_key))
                                .px_1p5()
                                .py_0p5()
                                .rounded(px(4.))
                                .text_size(px(11.))
                                .bg(move || {
                                    if running {
                                        theme().secondary
                                    } else if !supported {
                                        theme().destructive.opacity(0.14)
                                    } else {
                                        theme().muted
                                    }
                                })
                                .text_color(move || {
                                    if running {
                                        theme().secondary_foreground
                                    } else if !supported {
                                        theme().destructive
                                    } else {
                                        theme().muted_foreground
                                    }
                                }),
                        ),
                );
            if !entry.detail.is_empty() {
                card = card.child(muted(entry.detail.clone()));
            }
            card = card
                .child(
                    scope_chip(
                        tr("ai.plugin_agent_trust_confirm"),
                        is_confirmed,
                        move || {
                            plugin_agent_ui().update(|s| {
                                if !s.confirmed.insert(key_toggle.clone()) {
                                    s.confirmed.remove(&key_toggle);
                                }
                                s.status_error = None;
                            });
                        },
                    )
                    .test_id(&format!("assistant-agent-trust-{server_id}"))
                    .disabled(move || {
                        plugin_agent_ui().with(|s| s.in_flight.contains(&key_toggle_disabled))
                    }),
                )
                .child(
                    row()
                        .child(
                            secondary_button(tr("ai.plugin_agent_launch"), move || {
                                let trust_ok = plugin_agent_ui()
                                    .with_untracked(|s| s.confirmed.contains(&key_launch));
                                let root = crate::store::current_project_root();
                                let workspace_opt = (!root.as_os_str().is_empty()).then_some(root);
                                let key_bg = key_launch.clone();
                                dispatch_plugin_agent_action(key_launch.clone(), move |ai_svc| {
                                    ai_svc
                                        .launch_plugin_agent_server(
                                            &key_bg.0,
                                            &key_bg.1,
                                            trust_ok,
                                            true,
                                            workspace_opt.as_deref(),
                                        )
                                        .map(|_| ())
                                });
                            })
                            .test_id(&format!("assistant-agent-launch-{server_id}"))
                            .disabled(move || {
                                !supported
                                    || running
                                    || plugin_agent_ui().with(|s| {
                                        !s.confirmed.contains(&key_launch_disabled)
                                            || s.in_flight.contains(&key_launch_disabled)
                                    })
                            }),
                        )
                        .child(
                            secondary_button(tr("ai.plugin_agent_stop"), move || {
                                let key_bg = key_stop.clone();
                                dispatch_plugin_agent_action(key_stop.clone(), move |ai_svc| {
                                    ai_svc.stop_plugin_agent_server(&key_bg.0, &key_bg.1)
                                });
                            })
                            .test_id(&format!("assistant-agent-stop-{server_id}"))
                            .disabled(move || {
                                !running
                                    || plugin_agent_ui()
                                        .with(|s| s.in_flight.contains(&key_stop_disabled))
                            }),
                        ),
                );
            section = section.child(card);
        }
        if let Some(err) = status_error {
            section = section.child(
                text(err)
                    .test_id("assistant-agent-error")
                    .text_size(px(11.5))
                    .text_color(|| theme().destructive),
            );
        }
        vec![section.into_element()]
    }))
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
    if !turn.slash_sections.is_empty() {
        let mut sections = col()
            .test_id(&format!("assistant-slash-sections-{index}"))
            .gap_1()
            .p_1p5()
            .rounded(px(6.))
            .border_1()
            .border_color(|| theme().border)
            .bg(|| theme().muted.opacity(0.35))
            .child(muted(tr("ai.plugin_slash_sections")));
        for sec in &turn.slash_sections {
            let start = sec.start as usize;
            let end = sec.end as usize;
            let valid = start <= end
                && end <= turn.reply.len()
                && turn.reply.is_char_boundary(start)
                && turn.reply.is_char_boundary(end);
            let excerpt = if valid {
                turn.reply[start..end].trim().lines().next().unwrap_or("")
            } else {
                ""
            };
            let caption = if excerpt.is_empty() {
                sec.label.clone()
            } else {
                format!("{} · {excerpt}", sec.label)
            };
            sections = sections.child(
                row()
                    .px_1p5()
                    .py_0p5()
                    .rounded(px(4.))
                    .bg(|| theme().secondary)
                    .child(
                        text(caption)
                            .text_size(px(11.5))
                            .text_color(|| theme().secondary_foreground)
                            .truncate(),
                    ),
            );
        }
        answer = answer.child(sections);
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
        .child(agent::secondary_consent())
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
        tool_result: std::sync::Mutex<Option<String>>,
    }

    impl open_deveco_core::ai::AiProvider for CapturingProvider {
        fn stream(
            &self,
            request: &open_deveco_core::ai::AiRequest,
            _: &std::sync::atomic::AtomicBool,
            emit: &mut dyn FnMut(&str),
        ) -> open_deveco_core::CoreResult<()> {
            self.requests.lock().unwrap().push(request.clone());
            let reply = if request.prompt.contains("[fences:embedded]") {
                "Here is the snippet:\n```ets\nconst s = \"```\";\n/*\n * ```\n */\nconst after = 42;\n```\nDone."
            } else if request.prompt.contains("[fences:four]") {
                "````markdown\n```ets\nconst inner = 4;\n```\n````\n"
            } else if request.prompt.contains("[fences:unclosed]") {
                "Header\n```ets\nconst trap = \"```\";\nconst unclosed = 1;"
            } else {
                "OK"
            };
            emit(reply);
            Ok(())
        }
        fn tools(
            &self,
            _: &std::sync::atomic::AtomicBool,
        ) -> open_deveco_core::CoreResult<Vec<open_deveco_core::ai::McpTool>> {
            if self.tool_result.lock().unwrap().is_some() {
                Ok(vec![open_deveco_core::ai::McpTool {
                    name: "mock_mcp".into(),
                    description: "Mock MCP tool".into(),
                    input_schema: "{}".into(),
                }])
            } else {
                Ok(Vec::new())
            }
        }
        fn call_tool(
            &self,
            _: &str,
            _: &str,
            _: &std::sync::atomic::AtomicBool,
        ) -> open_deveco_core::CoreResult<String> {
            self.tool_result
                .lock()
                .unwrap()
                .clone()
                .ok_or(open_deveco_core::CoreError::NotImplemented("mock"))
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

    fn scoped_chat_body() -> View {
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

    #[component]
    fn ScopedChatHarness() -> impl IntoElement {
        scoped_chat_body()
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

    fn setup_mock_provider_with_mcp(
        tool_output: &str,
    ) -> (RestoreServices, std::sync::Arc<CapturingProvider>) {
        let old = crate::services::default_services();
        let restore = RestoreServices(old.clone());
        let provider = std::sync::Arc::new(CapturingProvider {
            requests: Default::default(),
            tool_result: std::sync::Mutex::new(Some(tool_output.to_owned())),
        });
        let service = std::sync::Arc::new(MockAiService {
            provider: provider.clone(),
            settings: open_deveco_core::ai::AiSettings {
                enabled: true,
                model: "mock".into(),
                mcp_endpoint: "https://example.invalid".into(),
                ..Default::default()
            },
        });
        crate::services::set_app_services(open_deveco_core::AppServices {
            ai: Some(service),
            ..old
        });
        (restore, provider)
    }

    fn scoped_chat_with_diagnostic_trigger(appearance: Appearance) -> impl IntoElement {
        let body = scoped_chat_body();
        nsh_core::element::set_color_scheme(appearance);
        view()
            .size_full()
            .flex_col()
            .child(
                secondary_button("Attach Diagnostic", || {
                    let path =
                        store::pane_path(EditorTarget::active().group()).expect("active file path");
                    ai::prepare(
                        Task::Fix,
                        Some(open_deveco_core::Diagnostic {
                            file: path,
                            line: 2,
                            column: 1,
                            severity: open_deveco_core::DiagnosticSeverity::Error,
                            code: Some("arkts-diag-code".into()),
                            message: "DIAG_PROBLEM_MARKER".into(),
                            range: None,
                        }),
                    );
                })
                .test_id("assistant-test-prepare-diagnostic"),
            )
            .child(view().flex_1().min_h(px(0.)).child(body))
    }

    #[component]
    fn ScopedAttachmentsLightHarness() -> impl IntoElement {
        scoped_chat_with_diagnostic_trigger(Appearance::Light)
    }

    #[component]
    fn ScopedAttachmentsDarkHarness() -> impl IntoElement {
        scoped_chat_with_diagnostic_trigger(Appearance::Dark)
    }

    fn attach_mcp_tool_via_ui(ui: &mut nsh_testing::Headless) -> Result<(), String> {
        ui.press("MCP")?;
        ui.wait_for("text:https://example.invalid")?;
        ui.press("List tools")?;
        ui.wait_for("mock_mcp")?;
        ui.press("mock_mcp")?;
        ui.press("id:assistant-tool-call")?;
        ui.wait_for("id:assistant-tool-attach")?;
        ui.press("id:assistant-tool-attach")?;
        ui.wait_for("id:assistant-tool-attachment")
    }

    #[test]
    fn diagnostic_and_mcp_tool_attachments_display_together_and_remove_independently()
    -> Result<(), String> {
        let (_restore, provider) = setup_mock_provider_with_mcp("MCP_RESULT_MARKER");
        let mut cfg = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<
            ScopedAttachmentsLightHarness,
        >());
        cfg.environment.os = nsh_core::platform::Os::MacOs;
        cfg.viewport = nsh_engine::Size::new(px(980.), px(860.));
        let mut ui = nsh_testing::Headless::start(cfg).unwrap();
        let timeout = std::time::Duration::from_secs(2);
        let field = "id:assistant-prompt";
        ui.wait_for(field)?;
        ui.wait_for("SECRET_FILE_HEADER")?;

        // 1. Order A: attach MCP tool result first, then diagnostic -> both render without duplicates.
        attach_mcp_tool_via_ui(&mut ui)?;
        ui.press("id:assistant-test-prepare-diagnostic")?;
        ui.wait_for("id:assistant-diagnostic-attachment")?;
        assert_eq!(ui.screen().count("id:assistant-diagnostic-attachment")?, 1);
        assert_eq!(ui.screen().count("id:assistant-tool-attachment")?, 1);
        ui.wait_for("DIAG_PROBLEM_MARKER")?;
        ui.wait_for("MCP_RESULT_MARKER")?;
        assert!(
            !ui.screen()
                .layout("id:assistant-diagnostic-attachment")?
                .unwrap()
                .clipped
        );
        assert!(
            !ui.screen()
                .layout("id:assistant-tool-attachment")?
                .unwrap()
                .clipped
        );

        // Sending without removing carries both diagnostic and MCP tool result + file context.
        ui.type_text(field, "verify both attached")?;
        ui.press("id:assistant-send")?;
        ui.wait_until("both request sent", timeout, |_| {
            provider.requests.lock().unwrap().len() == 1
        })?;
        ui.wait_for("id:assistant-send")?;
        {
            let reqs = provider.requests.lock().unwrap();
            assert!(reqs[0].context.diagnostic.contains("DIAG_PROBLEM_MARKER"));
            assert_eq!(reqs[0].context.tool_result, "MCP_RESULT_MARKER");
            assert!(reqs[0].context.code.contains("SELECTED_SNIPPET_ONLY"));
        }

        // 2. Remove ONLY diagnostic -> keeps MCP tool result AND file context intact.
        attach_mcp_tool_via_ui(&mut ui)?;
        ui.press("id:assistant-test-prepare-diagnostic")?;
        ui.wait_for("id:assistant-diagnostic-attachment")?;
        ui.wait_for("Current file")?;
        ui.press("id:assistant-diagnostic-remove")?;
        ui.wait_for_gone("id:assistant-diagnostic-attachment", timeout)?;
        assert_eq!(ui.screen().count("id:assistant-tool-attachment")?, 1);
        ui.wait_for("MCP_RESULT_MARKER")?;
        ui.wait_for("Current file")?;

        ui.type_text(field, "after removing diagnostic")?;
        ui.press("id:assistant-send")?;
        ui.wait_until("mcp-only request sent", timeout, |_| {
            provider.requests.lock().unwrap().len() == 2
        })?;
        ui.wait_for("id:assistant-send")?;
        {
            let reqs = provider.requests.lock().unwrap();
            assert!(reqs[1].context.diagnostic.is_empty());
            assert_eq!(reqs[1].context.tool_result, "MCP_RESULT_MARKER");
            assert!(reqs[1].context.code.contains("SELECTED_SNIPPET_ONLY"));
        }

        // 3. Order B: attach diagnostic first, then MCP tool result -> remove ONLY MCP tool result.
        ui.press("id:assistant-test-prepare-diagnostic")?;
        ui.wait_for("id:assistant-diagnostic-attachment")?;
        attach_mcp_tool_via_ui(&mut ui)?;
        assert_eq!(ui.screen().count("id:assistant-diagnostic-attachment")?, 1);
        assert_eq!(ui.screen().count("id:assistant-tool-attachment")?, 1);
        ui.wait_for("DIAG_PROBLEM_MARKER")?;
        ui.wait_for("MCP_RESULT_MARKER")?;

        ui.press("id:assistant-tool-remove")?;
        ui.wait_for_gone("id:assistant-tool-attachment", timeout)?;
        assert_eq!(ui.screen().count("id:assistant-diagnostic-attachment")?, 1);
        ui.wait_for("DIAG_PROBLEM_MARKER")?;
        ui.wait_for("Current file")?;

        ui.type_text(field, "after removing mcp")?;
        ui.press("id:assistant-send")?;
        ui.wait_until("diagnostic-only request sent", timeout, |_| {
            provider.requests.lock().unwrap().len() == 3
        })?;
        {
            let reqs = provider.requests.lock().unwrap();
            assert!(reqs[2].context.tool_result.is_empty());
            assert!(reqs[2].context.diagnostic.contains("DIAG_PROBLEM_MARKER"));
            assert!(reqs[2].context.code.contains("SELECTED_SNIPPET_ONLY"));
        }
        Ok(())
    }

    #[test]
    fn pending_attachments_stay_accessible_and_removable_in_dark_theme() -> Result<(), String> {
        let (_restore, provider) = setup_mock_provider_with_mcp("DARK_MCP_MARKER");
        let mut cfg = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<
            ScopedAttachmentsDarkHarness,
        >());
        cfg.environment.os = nsh_core::platform::Os::MacOs;
        cfg.viewport = nsh_engine::Size::new(px(980.), px(860.));
        let mut ui = nsh_testing::Headless::start(cfg).unwrap();
        let timeout = std::time::Duration::from_secs(2);
        ui.wait_for("id:assistant-prompt")?;
        ui.wait_for("SECRET_FILE_HEADER")?;

        ui.press("id:assistant-test-prepare-diagnostic")?;
        attach_mcp_tool_via_ui(&mut ui)?;
        assert_eq!(ui.screen().count("id:assistant-diagnostic-attachment")?, 1);
        assert_eq!(ui.screen().count("id:assistant-tool-attachment")?, 1);
        assert!(
            !ui.screen()
                .layout("id:assistant-diagnostic-remove")?
                .unwrap()
                .clipped
        );
        assert!(
            !ui.screen()
                .layout("id:assistant-tool-remove")?
                .unwrap()
                .clipped
        );

        ui.press("id:assistant-tool-remove")?;
        ui.wait_for_gone("id:assistant-tool-attachment", timeout)?;
        ui.press("id:assistant-send")?;
        ui.wait_until("dark request sent", timeout, |_| {
            provider.requests.lock().unwrap().len() == 1
        })?;
        let reqs = provider.requests.lock().unwrap();
        assert!(reqs[0].context.tool_result.is_empty());
        assert!(reqs[0].context.diagnostic.contains("DIAG_PROBLEM_MARKER"));
        Ok(())
    }

    fn fence_chat_body(appearance: Appearance) -> impl IntoElement {
        let body = scoped_chat_body();
        nsh_core::element::set_color_scheme(appearance);
        view()
            .size_full()
            .flex_col()
            .child(
                text(move || format!("Buf={}", store::active_content().replace('\n', "|")))
                    .test_id("assistant-test-buffer"),
            )
            .child(view().flex_1().min_h(px(0.)).child(body))
    }

    #[component]
    fn FenceChatLightHarness() -> impl IntoElement {
        fence_chat_body(Appearance::Light)
    }

    #[component]
    fn FenceChatDarkHarness() -> impl IntoElement {
        fence_chat_body(Appearance::Dark)
    }

    fn verify_assistant_fences(root: fn() -> nsh_engine::Root) -> Result<(), String> {
        let (_restore, provider) = setup_mock_provider();
        let mut cfg = nsh_engine::EngineConfig::new(root());
        cfg.environment.os = nsh_core::platform::Os::MacOs;
        cfg.viewport = nsh_engine::Size::new(px(1080.), px(820.));
        let mut ui = nsh_testing::Headless::start(cfg).unwrap();
        let timeout = Duration::from_secs(3);
        let field = "id:assistant-prompt";
        let context = "id:assistant-context";
        ui.wait_for(field)?;
        ui.wait_for("SECRET_FILE_HEADER")?;

        // 1. Embedded triple backticks in string/comment: Copy, Review, and inline apply share exact full text.
        ui.press(context)?;
        ui.press("id:ai.file")?;
        ui.wait_for_gone("id:assistant-context-menu", timeout)?;
        ui.type_text(field, "[fences:embedded]")?;
        ui.press("id:assistant-send")?;
        ui.wait_until("embedded reply completed", timeout, |_| {
            provider.requests.lock().unwrap().len() == 1
        })?;
        ui.wait_for("id:assistant-copy-code-0-1")?;
        ui.wait_for("id:assistant-review-0-1")?;
        ui.wait_for("id:assistant-insert-0-1")?;
        ui.wait_for("id:assistant-create-0-1")?;
        ui.press("id:assistant-copy-code-0-1")?;
        let expected_embedded = "const s = \"```\";\n/*\n * ```\n */\nconst after = 42;";
        assert_eq!(ui.screen().clipboard(), Some(expected_embedded));

        ui.press("id:assistant-review-0-1")?;
        ui.wait_for("id:ai-accept-0")?;
        ui.press("id:ai-accept-0")?;
        ui.wait_for("Buf=const s = \"```\";|/*| * ```| */|const after = 42;")?;

        // 2. Outer four-backtick fence: Copy and Insert preserve inner triple-backtick fences intact.
        ui.press(context)?;
        ui.press("id:ai.file")?;
        ui.wait_for_gone("id:assistant-context-menu", timeout)?;
        ui.type_text(field, "[fences:four]")?;
        ui.press("id:assistant-send")?;
        ui.wait_until("four-backtick reply completed", timeout, |_| {
            provider.requests.lock().unwrap().len() == 2
        })?;
        ui.wait_for("id:assistant-copy-code-1-0")?;
        ui.press("id:assistant-copy-code-1-0")?;
        assert_eq!(
            ui.screen().clipboard(),
            Some("```ets\nconst inner = 4;\n```")
        );
        ui.press("id:assistant-insert-1-0")?;
        ui.wait_until("inserted four-backtick block", timeout, |s| {
            s.texts()
                .iter()
                .any(|t| t.starts_with("Buf=") && t.contains("```ets|const inner = 4;|```"))
        })?;

        // 3. Unclosed fence containing inline backticks renders only plain text with zero action buttons.
        ui.press(context)?;
        ui.press("id:ai.file")?;
        ui.wait_for_gone("id:assistant-context-menu", timeout)?;
        ui.type_text(field, "[fences:unclosed]")?;
        ui.press("id:assistant-send")?;
        ui.wait_until("unclosed reply completed", timeout, |_| {
            provider.requests.lock().unwrap().len() == 3
        })?;
        ui.wait_for("id:assistant-send")?;
        ui.wait_for("id:assistant-copy-reply-2")?;
        ui.wait_for("Header\n```ets\nconst trap = \"```\";\nconst unclosed = 1;")?;
        for button_id in [
            "id:assistant-copy-code-2-0",
            "id:assistant-copy-code-2-1",
            "id:assistant-review-2-0",
            "id:assistant-review-2-1",
            "id:assistant-insert-2-0",
            "id:assistant-insert-2-1",
            "id:assistant-create-2-0",
            "id:assistant-create-2-1",
        ] {
            assert_eq!(ui.screen().count(button_id)?, 0, "{button_id}");
        }
        Ok(())
    }

    #[test]
    fn assistant_fences_preserve_embedded_backticks_match_inline_review_and_suppress_unclosed_actions_across_themes()
    -> Result<(), String> {
        verify_assistant_fences(nsh_testing::windowed_root::<FenceChatLightHarness>)?;
        verify_assistant_fences(nsh_testing::windowed_root::<FenceChatDarkHarness>)
    }

    struct ToggleableProvider {
        inline_release: std::sync::Arc<std::sync::atomic::AtomicBool>,
        inline_started: std::sync::Arc<std::sync::atomic::AtomicUsize>,
        inline_cancelled: std::sync::Arc<std::sync::atomic::AtomicUsize>,
    }

    impl open_deveco_core::ai::AiProvider for ToggleableProvider {
        fn stream(
            &self,
            request: &open_deveco_core::ai::AiRequest,
            cancel: &std::sync::atomic::AtomicBool,
            emit: &mut dyn FnMut(&str),
        ) -> open_deveco_core::CoreResult<()> {
            use std::sync::atomic::Ordering;
            if request.prompt.contains("[inline:wait]") {
                self.inline_started.fetch_add(1, Ordering::AcqRel);
                let started = std::time::Instant::now();
                while !self.inline_release.load(Ordering::Acquire) {
                    if cancel.load(Ordering::Acquire) {
                        self.inline_cancelled.fetch_add(1, Ordering::AcqRel);
                        return Err(open_deveco_core::CoreError::NotImplemented("cancelled"));
                    }
                    if started.elapsed() > Duration::from_secs(5) {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(5));
                }
                if cancel.load(Ordering::Acquire) {
                    self.inline_cancelled.fetch_add(1, Ordering::AcqRel);
                    return Err(open_deveco_core::CoreError::NotImplemented("cancelled"));
                }
                emit("```ets\nUPDATED_HEADER\nSELECTED_SNIPPET_ONLY\nUPDATED_FOOTER\n```");
            } else if request.prompt.contains("[inline:two-hunks]") {
                emit("```ets\nUPDATED_HEADER\nSELECTED_SNIPPET_ONLY\nUPDATED_FOOTER\n```");
            } else {
                emit("Sidebar reply OK");
            }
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

    struct ToggleableAiService {
        provider: std::sync::Arc<ToggleableProvider>,
        enabled: std::sync::Arc<std::sync::atomic::AtomicBool>,
    }

    impl open_deveco_core::ai::AiService for ToggleableAiService {
        fn provider(
            &self,
        ) -> open_deveco_core::CoreResult<std::sync::Arc<dyn open_deveco_core::ai::AiProvider>>
        {
            Ok(self.provider.clone())
        }
        fn settings(&self) -> open_deveco_core::ai::AiSettings {
            open_deveco_core::ai::AiSettings {
                enabled: self.enabled.load(std::sync::atomic::Ordering::Acquire),
                model: "mock".into(),
                ..Default::default()
            }
        }
        fn configure(
            &self,
            settings: open_deveco_core::ai::AiSettings,
            _: String,
        ) -> open_deveco_core::CoreResult<()> {
            self.enabled
                .store(settings.enabled, std::sync::atomic::Ordering::Release);
            Ok(())
        }
    }

    fn setup_inline_isolation_provider() -> (RestoreServices, std::sync::Arc<ToggleableProvider>) {
        let old = crate::services::default_services();
        let restore = RestoreServices(old.clone());
        let provider = std::sync::Arc::new(ToggleableProvider {
            inline_release: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
            inline_started: std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0)),
            inline_cancelled: std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0)),
        });
        let service = std::sync::Arc::new(ToggleableAiService {
            provider: provider.clone(),
            enabled: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true)),
        });
        crate::services::set_app_services(open_deveco_core::AppServices {
            ai: Some(service),
            ..old
        });
        (restore, provider)
    }

    fn set_mock_ai_enabled(enabled: bool) {
        if let Some(service) = crate::services::app_services().ai {
            let mut settings = service.settings();
            settings.enabled = enabled;
            let _ = service.configure(settings, String::new());
        }
        ai::configured(false, enabled);
    }

    fn inline_isolation_body(appearance: Appearance) -> impl IntoElement {
        use nsh_base::editor::{EditorEdit, EditorPosition, EditorRange, EditorSelection};
        let body = scoped_chat_body();
        nsh_core::element::set_color_scheme(appearance);
        view()
            .size_full()
            .flex_col()
            .child(
                row()
                    .w_full()
                    .gap_2()
                    .child(
                        text(move || {
                            format!("Buf={}", crate::store::active_content().replace('\n', "|"))
                        })
                        .test_id("assistant-inline-buffer"),
                    )
                    .child(
                        secondary_button("Select All", || {
                            if let Some((_, api)) = EditorTarget::Primary.api() {
                                api.set_selections(vec![EditorSelection::new(
                                    EditorPosition::new(0, 0),
                                    EditorPosition::new(2, 18),
                                )]);
                                api.focus();
                            }
                        })
                        .test_id("assistant-test-select-all"),
                    )
                    .child(
                        secondary_button("Edit Last", || {
                            if let Some((_, api)) = EditorTarget::Primary.api() {
                                api.edit(vec![EditorEdit::new(
                                    EditorRange::new(
                                        EditorPosition::new(2, 0),
                                        EditorPosition::new(2, 18),
                                    ),
                                    "LOCAL_CONFLICT".to_owned(),
                                )]);
                            }
                        })
                        .test_id("assistant-test-edit-last"),
                    )
                    .child(
                        secondary_button("Disable AI", || set_mock_ai_enabled(false))
                            .test_id("assistant-test-disable-ai"),
                    )
                    .child(
                        secondary_button("Enable AI", || set_mock_ai_enabled(true))
                            .test_id("assistant-test-enable-ai"),
                    )
                    .child(
                        secondary_button("Reset AI", ai::reset).test_id("assistant-test-reset-ai"),
                    ),
            )
            .child(view().flex_1().min_h(px(0.)).child(body))
    }

    #[component]
    fn InlineIsolationLightHarness() -> impl IntoElement {
        inline_isolation_body(Appearance::Light)
    }

    #[component]
    fn InlineIsolationDarkHarness() -> impl IntoElement {
        inline_isolation_body(Appearance::Dark)
    }

    fn send_sidebar_message(
        ui: &mut nsh_testing::Headless,
        timeout: Duration,
        prompt: &str,
    ) -> Result<(), String> {
        ui.press("id:assistant-context")?;
        ui.press("id:ai.file")?;
        ui.wait_for_gone("id:assistant-context-menu", timeout)?;
        ui.clear("id:assistant-prompt")?;
        ui.type_text("id:assistant-prompt", prompt)?;
        ui.press("id:assistant-send")?;
        ui.wait_for(prompt)?;
        ui.wait_for("Sidebar reply OK")?;
        ui.wait_for("id:assistant-send")?;
        Ok(())
    }

    fn switch_to_history_chat(
        ui: &mut nsh_testing::Headless,
        timeout: Duration,
        title: &str,
    ) -> Result<(), String> {
        ui.press("Show Chat History")?;
        ui.wait_for("id:assistant-close")?;
        ui.wait_for(title)?;
        ui.press(title)?;
        ui.wait_for_gone("id:assistant-close", timeout)?;
        ui.wait_for("Sidebar reply OK")?;
        ui.wait_for("id:assistant-send")?;
        Ok(())
    }

    fn verify_inline_isolation(root: fn() -> nsh_engine::Root) -> Result<(), String> {
        use std::sync::atomic::Ordering;
        let (_restore, provider) = setup_inline_isolation_provider();
        let mut cfg = nsh_engine::EngineConfig::new(root());
        cfg.environment.os = nsh_core::platform::Os::MacOs;
        cfg.viewport = nsh_engine::Size::new(px(1080.), px(820.));
        let mut ui = nsh_testing::Headless::start(cfg).unwrap();
        let timeout = Duration::from_secs(3);
        ui.wait_for("id:assistant-prompt")?;
        ui.wait_for("SECRET_FILE_HEADER")?;

        // Seed two saved sidebar conversations so both New Chat and History switching can be exercised.
        send_sidebar_message(&mut ui, timeout, "First sidebar chat")?;
        ui.press("id:assistant-new-chat")?;
        ui.wait_for_gone("First sidebar chat", timeout)?;
        send_sidebar_message(&mut ui, timeout, "Second sidebar chat")?;

        // 1. Unsubmitted inline draft persists across New Chat and History switching.
        ui.press("id:assistant-test-select-all")?;
        ui.press_key("mod+i")?;
        ui.wait_for("id:ai-instruction")?;
        ui.type_text("id:ai-instruction", "Draft [inline:wait]")?;
        assert_eq!(
            ui.screen().input_text("id:ai-instruction")?,
            Some("Draft [inline:wait]")
        );

        ui.press("id:assistant-new-chat")?;
        ui.wait_for_gone("Second sidebar chat", timeout)?;
        assert_eq!(
            ui.screen().input_text("id:ai-instruction")?,
            Some("Draft [inline:wait]")
        );

        switch_to_history_chat(&mut ui, timeout, "First sidebar chat")?;
        assert_eq!(
            ui.screen().input_text("id:ai-instruction")?,
            Some("Draft [inline:wait]")
        );

        // 2. In-flight inline request survives New Chat and History switching without cancellation.
        ui.press("id:ai-submit")?;
        ui.wait_until("first inline request started", timeout, |_| {
            provider.inline_started.load(Ordering::Acquire) == 1
        })?;
        ui.wait_for("id:ai-stop")?;

        ui.press("id:assistant-new-chat")?;
        ui.wait_for_gone("First sidebar chat", timeout)?;
        assert_eq!(provider.inline_cancelled.load(Ordering::Acquire), 0);
        ui.wait_for("id:ai-stop")?;

        switch_to_history_chat(&mut ui, timeout, "First sidebar chat")?;
        assert_eq!(provider.inline_cancelled.load(Ordering::Acquire), 0);
        ui.wait_for("id:ai-stop")?;

        provider.inline_release.store(true, Ordering::Release);
        ui.wait_for("id:ai-review-0")?;
        ui.wait_for("id:ai-review-1")?;

        // 3. Unreviewed multi-hunk inline diff persists across New Chat and History switch, with per-hunk Accept + Undo intact.
        ui.press("id:assistant-new-chat")?;
        ui.wait_for_gone("First sidebar chat", timeout)?;
        assert_eq!(ui.screen().count("id:ai-review-0")?, 1);
        assert_eq!(ui.screen().count("id:ai-review-1")?, 1);

        switch_to_history_chat(&mut ui, timeout, "First sidebar chat")?;
        assert_eq!(ui.screen().count("id:ai-review-0")?, 1);
        assert_eq!(ui.screen().count("id:ai-review-1")?, 1);

        ui.press("id:ai-accept-0")?;
        ui.wait_for("Buf=UPDATED_HEADER|SELECTED_SNIPPET_ONLY|SECRET_FILE_FOOTER")?;
        ui.wait_for_gone("id:ai-review-1", timeout)?;
        ui.wait_for("id:ai-accept-0")?;

        ui.press("id:ai-accept-0")?;
        ui.wait_for("Buf=UPDATED_HEADER|SELECTED_SNIPPET_ONLY|UPDATED_FOOTER")?;
        ui.wait_for_gone("id:ai-review-0", timeout)?;

        ui.press_key("mod+z")?;
        ui.wait_for("Buf=UPDATED_HEADER|SELECTED_SNIPPET_ONLY|SECRET_FILE_FOOTER")?;
        ui.press_key("mod+z")?;
        ui.wait_for("Buf=SECRET_FILE_HEADER|SELECTED_SNIPPET_ONLY|SECRET_FILE_FOOTER")?;

        // 4. Baseline original-text alignment detects manual buffer edits cleanly after sidebar switches.
        ui.press("id:assistant-test-select-all")?;
        ui.press_key("mod+i")?;
        ui.wait_for("id:ai-instruction")?;
        ui.type_text("id:ai-instruction", "[inline:two-hunks]")?;
        ui.press("id:ai-submit")?;
        ui.wait_for("id:ai-review-0")?;
        ui.wait_for("id:ai-review-1")?;

        ui.press("id:assistant-new-chat")?;
        ui.wait_for_gone("First sidebar chat", timeout)?;
        switch_to_history_chat(&mut ui, timeout, "Second sidebar chat")?;

        ui.press("id:assistant-test-edit-last")?;
        ui.wait_for("id:ai-review-1 >> text:/The target changed/")?;
        assert_eq!(
            ui.screen()
                .count("id:ai-review-0 >> text:/The target changed/")?,
            0
        );
        ui.press("id:ai-accept-0")?;
        ui.wait_for("Buf=UPDATED_HEADER|SELECTED_SNIPPET_ONLY|LOCAL_CONFLICT")?;
        ui.wait_for_gone("id:ai-review-1", timeout)?;
        ui.wait_for("id:ai-review-0 >> text:/The target changed/")?;
        ui.press("id:ai-reject-0")?;
        ui.wait_for_gone("id:ai-review-0", timeout)?;

        // 5. Explicit inline close/Esc, disabling AI, and project reset still cancel pending jobs and clear inline state.
        ui.press("id:assistant-test-select-all")?;
        ui.press_key("mod+i")?;
        ui.wait_for("id:ai-instruction")?;
        ui.type_text("id:ai-instruction", "esc draft")?;
        ui.press_key("escape")?;
        ui.wait_for_gone("id:ai-instruction", timeout)?;

        provider.inline_release.store(false, Ordering::Release);
        ui.press("id:assistant-test-select-all")?;
        ui.press_key("mod+i")?;
        ui.wait_for("id:ai-instruction")?;
        ui.type_text("id:ai-instruction", "[inline:wait]")?;
        ui.press("id:ai-submit")?;
        ui.wait_until("second inline request started", timeout, |_| {
            provider.inline_started.load(Ordering::Acquire) == 2
        })?;
        ui.wait_for("id:ai-stop")?;
        ui.press("id:ai-close")?;
        ui.wait_for_gone("id:ai-instruction", timeout)?;
        ui.wait_until("explicit close cancels job", timeout, |_| {
            provider.inline_cancelled.load(Ordering::Acquire) == 1
        })?;

        ui.press("id:assistant-test-select-all")?;
        ui.press_key("mod+i")?;
        ui.wait_for("id:ai-instruction")?;
        ui.type_text("id:ai-instruction", "[inline:wait]")?;
        ui.press("id:ai-submit")?;
        ui.wait_until("third inline request started", timeout, |_| {
            provider.inline_started.load(Ordering::Acquire) == 3
        })?;
        ui.wait_for("id:ai-stop")?;
        ui.press("id:assistant-test-disable-ai")?;
        ui.wait_for_gone("id:ai-inline", timeout)?;
        ui.wait_until("disabling AI cancels job", timeout, |_| {
            provider.inline_cancelled.load(Ordering::Acquire) == 2
        })?;

        ui.press("id:assistant-test-enable-ai")?;
        ui.press("id:assistant-test-select-all")?;
        ui.press_key("mod+i")?;
        ui.wait_for("id:ai-instruction")?;
        ui.type_text("id:ai-instruction", "[inline:wait]")?;
        ui.press("id:ai-submit")?;
        ui.wait_until("fourth inline request started", timeout, |_| {
            provider.inline_started.load(Ordering::Acquire) == 4
        })?;
        ui.wait_for("id:ai-stop")?;
        ui.press("id:assistant-test-reset-ai")?;
        ui.wait_for_gone("id:ai-inline", timeout)?;
        ui.wait_until("project reset cancels job", timeout, |_| {
            provider.inline_cancelled.load(Ordering::Acquire) == 3
        })?;
        Ok(())
    }

    #[test]
    fn inline_ai_survives_sidebar_chat_switch_and_cleans_up_on_close_or_reset_across_themes()
    -> Result<(), String> {
        verify_inline_isolation(nsh_testing::windowed_root::<InlineIsolationLightHarness>)?;
        verify_inline_isolation(nsh_testing::windowed_root::<InlineIsolationDarkHarness>)
    }

    struct SymbolFixtureMeta {
        source: String,
        symbols: Vec<open_deveco_core::OutlineSymbol>,
        short_label: String,
        long_label: String,
        build_label: String,
        fallback_label: String,
        giant_label: String,
    }

    fn symbol_mention_fixture() -> SymbolFixtureMeta {
        use open_deveco_core::OutlineSymbol;

        let mut lines = vec![
            "export function shortHelper(): number {".to_owned(),
            "  return 1;".to_owned(),
            "}".to_owned(),
        ];
        let short_end = lines.len() as u32;

        lines.extend([
            "export function SIBLING_MARKER_372(): number {".to_owned(),
            "  return 2;".to_owned(),
            "}".to_owned(),
        ]);

        let build_start = lines.len() as u32 + 3;
        lines.extend([
            "@Component".to_owned(),
            "struct NestedBox {".to_owned(),
            "  build() {".to_owned(),
            "    NESTED_BUILD_MARKER_372".to_owned(),
            "  }".to_owned(),
        ]);
        let build_end = lines.len() as u32;
        lines.push("}".to_owned());

        let long_start = lines.len() as u32 + 1;
        lines.push("export function longProcessor(): number {".to_owned());
        for i in 1..=25 {
            lines.push(format!("  let step{i} = {i};"));
        }
        lines.push("  return LONG_TAIL_MARKER_372;".to_owned());
        lines.push("}".to_owned());
        let long_end = lines.len() as u32;

        let giant_start = lines.len() as u32 + 1;
        lines.push("export function oversizedFunc(): number {".to_owned());
        for i in 1..=215 {
            lines.push(format!("  let row{i} = {i};"));
        }
        lines.push("  return OVERSIZED_DROPPED_372;".to_owned());
        lines.push("}".to_owned());
        let giant_end = lines.len() as u32;
        let giant_capped_end = giant_start + ai::mentions::SYMBOL_MAX_LINES as u32 - 1;

        let fallback_start = lines.len() as u32 + 1;
        lines.extend([
            "export function fallbackTail() {".to_owned(),
            "  return FALLBACK_EOF_MARKER_372;".to_owned(),
        ]);
        let fallback_end = lines.len() as u32;

        let symbols = vec![
            OutlineSymbol {
                name: "shortHelper".into(),
                kind: "function".into(),
                line: 1,
                depth: 0,
                start_line: Some(1),
                end_line: Some(short_end),
                range_exact: true,
            },
            OutlineSymbol {
                name: "SIBLING_MARKER_372".into(),
                kind: "function".into(),
                line: short_end + 1,
                depth: 0,
                start_line: Some(short_end + 1),
                end_line: Some(short_end + 3),
                range_exact: true,
            },
            OutlineSymbol {
                name: "build".into(),
                kind: "method".into(),
                line: build_start,
                depth: 1,
                start_line: Some(build_start),
                end_line: Some(build_end),
                range_exact: true,
            },
            OutlineSymbol {
                name: "longProcessor".into(),
                kind: "function".into(),
                line: long_start,
                depth: 0,
                start_line: Some(long_start),
                end_line: Some(long_end),
                range_exact: true,
            },
            OutlineSymbol {
                name: "oversizedFunc".into(),
                kind: "function".into(),
                line: giant_start,
                depth: 0,
                start_line: Some(giant_start),
                end_line: Some(giant_end),
                range_exact: true,
            },
            OutlineSymbol {
                name: "fallbackTail".into(),
                kind: "function".into(),
                line: fallback_start,
                depth: 0,
                start_line: Some(fallback_start),
                end_line: None,
                range_exact: false,
            },
        ];

        SymbolFixtureMeta {
            source: lines.join("\n"),
            symbols,
            short_label: format!("@symbol shortHelper · active.ets:1-{short_end}"),
            long_label: format!("@symbol longProcessor · active.ets:{long_start}-{long_end}"),
            build_label: format!("@symbol build · active.ets:{build_start}-{build_end}"),
            fallback_label: format!(
                "@symbol fallbackTail · active.ets:{fallback_start}-{fallback_end}"
            ),
            giant_label: format!(
                "@symbol oversizedFunc · active.ets:{giant_start}-{giant_capped_end}"
            ),
        }
    }

    fn symbol_mention_body(appearance: Appearance) -> impl IntoElement {
        let fixture = symbol_mention_fixture();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        crate::plugins::initialize();
        crate::store::seed_plugin_editor_arkts(&fixture.source);
        crate::store::seed_outline_symbols(fixture.symbols);
        nsh_core::element::set_color_scheme(appearance);
        view().size_full().flex_col().child(panel())
    }

    #[component]
    fn SymbolMentionsLightHarness() -> impl IntoElement {
        symbol_mention_body(Appearance::Light)
    }

    #[component]
    fn SymbolMentionsDarkHarness() -> impl IntoElement {
        symbol_mention_body(Appearance::Dark)
    }

    fn attach_symbol_query(
        ui: &mut nsh_testing::Headless,
        timeout: Duration,
        query: &str,
        expected_label: &str,
        expected_warning: Option<&str>,
    ) -> Result<(), String> {
        let field = "id:assistant-prompt";
        ui.type_text(field, query)?;
        ui.wait_for("id:assistant-choices")?;
        ui.wait_for(expected_label)?;
        if let Some(badge) = expected_warning {
            ui.wait_for("id:assistant-choice-warning-0")?;
            ui.wait_for(badge)?;
        } else {
            assert_eq!(ui.screen().count("id:assistant-choice-warning-0")?, 0);
        }
        ui.press_key("enter")?;
        ui.wait_for_gone("id:assistant-choices", timeout)?;
        ui.wait_for(expected_label)?;
        Ok(())
    }

    fn verify_symbol_mentions(root: fn() -> nsh_engine::Root) -> Result<(), String> {
        let (_restore, provider) = setup_mock_provider();
        let meta = symbol_mention_fixture();
        let mut cfg = nsh_engine::EngineConfig::new(root());
        cfg.environment.os = nsh_core::platform::Os::MacOs;
        cfg.viewport = nsh_engine::Size::new(px(640.), px(900.));
        let mut ui = nsh_testing::Headless::start(cfg).unwrap();
        let timeout = Duration::from_secs(3);
        let field = "id:assistant-prompt";
        ui.wait_for(field)?;

        // 1. Short function includes exact range and zero sibling leakage when inspected.
        attach_symbol_query(
            &mut ui,
            timeout,
            "@symbol shortHelper",
            &meta.short_label,
            None,
        )?;
        assert_eq!(ui.screen().count("id:assistant-attachment-warning-0")?, 0);
        ui.press("id:assistant-attachment-inspect-0")?;
        ui.wait_for("id:assistant-attachment-preview-0")?;
        ui.wait_for("id:assistant-attachment-preview-0 >> text:/return 1;/")?;
        assert_eq!(
            ui.screen()
                .count("id:assistant-attachment-preview-warning-0")?,
            0
        );
        assert!(
            !ui.screen()
                .texts()
                .iter()
                .any(|t| t.contains("SIBLING_MARKER_372"))
        );
        ui.press("id:assistant-attachment-preview-close-0")?;
        ui.wait_for_gone("id:assistant-attachment-preview-0", timeout)?;

        // 2. Long (>20 lines) function retains full body and tail marker when inspected.
        attach_symbol_query(
            &mut ui,
            timeout,
            "@symbol longProcessor",
            &meta.long_label,
            None,
        )?;
        ui.press("id:assistant-attachment-inspect-1")?;
        ui.wait_for("id:assistant-attachment-preview-1")?;
        ui.wait_for("id:assistant-attachment-preview-1 >> text:/return LONG_TAIL_MARKER_372;/")?;
        ui.press("id:assistant-attachment-preview-close-1")?;
        ui.wait_for_gone("id:assistant-attachment-preview-1", timeout)?;

        // 3. Nested method attaches exact internal method span.
        attach_symbol_query(&mut ui, timeout, "@symbol build", &meta.build_label, None)?;

        // 4. Fallback symbol surfaces heuristic warning badge in picker, chip, and preview.
        attach_symbol_query(
            &mut ui,
            timeout,
            "@symbol fallbackTail",
            &meta.fallback_label,
            Some("Approx. range"),
        )?;
        ui.wait_for("id:assistant-attachment-warning-3")?;
        assert!(
            !ui.screen()
                .layout("id:assistant-attachment-inspect-3")?
                .unwrap()
                .clipped
        );
        ui.press("id:assistant-attachment-inspect-3")?;
        ui.wait_for("id:assistant-attachment-preview-warning-3")?;
        ui.wait_for("Exact symbol end could not be resolved; showing a bounded heuristic range.")?;
        ui.wait_for("id:assistant-attachment-preview-3 >> text:/return FALLBACK_EOF_MARKER_372;/")?;
        ui.press("id:assistant-attachment-preview-close-3")?;
        ui.wait_for_gone("id:assistant-attachment-preview-3", timeout)?;

        // 5. Oversized symbol (>200 lines) surfaces truncation warning badge and hint before send.
        attach_symbol_query(
            &mut ui,
            timeout,
            "@symbol oversizedFunc",
            &meta.giant_label,
            Some("Truncated"),
        )?;
        ui.wait_for("id:assistant-attachment-warning-4")?;
        ui.press("id:assistant-attachment-inspect-4")?;
        ui.wait_for("id:assistant-attachment-preview-warning-4")?;
        ui.wait_for(
            "Symbol exceeded the attachment limit (200 lines / 32 KiB) and was truncated.",
        )?;
        ui.press("id:assistant-attachment-preview-close-4")?;
        ui.wait_for_gone("id:assistant-attachment-preview-4", timeout)?;

        // 6. Send prompt and verify model request sees exact spans without sibling/tail leaks.
        ui.type_text(field, "Inspect symbols")?;
        ui.press("id:assistant-send")?;
        ui.wait_until("symbol request sent", timeout, |_| {
            provider.requests.lock().unwrap().len() == 1
        })?;
        let reqs = provider.requests.lock().unwrap();
        let attached = &reqs[0].context.tool_result;
        assert!(attached.contains(&meta.short_label));
        assert!(!attached.contains("SIBLING_MARKER_372"));
        assert!(attached.contains(&meta.long_label));
        assert!(attached.contains("LONG_TAIL_MARKER_372"));
        assert!(attached.contains(&meta.build_label));
        assert!(attached.contains("NESTED_BUILD_MARKER_372"));
        assert!(attached.contains(&meta.fallback_label));
        assert!(attached.contains("FALLBACK_EOF_MARKER_372"));
        assert!(attached.contains(&meta.giant_label));
        assert!(!attached.contains("OVERSIZED_DROPPED_372"));
        Ok(())
    }

    #[test]
    fn symbol_mentions_preserve_exact_spans_surface_warnings_and_preview_before_send_across_themes()
    -> Result<(), String> {
        verify_symbol_mentions(nsh_testing::windowed_root::<SymbolMentionsLightHarness>)?;
        verify_symbol_mentions(nsh_testing::windowed_root::<SymbolMentionsDarkHarness>)
    }

    fn cross_module_symbol_body(appearance: Appearance) -> impl IntoElement {
        use open_deveco_core::{ModuleInfo, ModuleKind, OutlineSymbol};
        use std::path::PathBuf;

        let make_page = |marker: &str| {
            let mut lines = (1..=9)
                .map(|i| format!("// header line {i}"))
                .collect::<Vec<_>>();
            lines.extend([
                "  build() {".to_owned(),
                "    Column() {".to_owned(),
                format!("      Text('{marker}')"),
                "    }".to_owned(),
                "  }".to_owned(),
            ]);
            lines.join("\n")
        };

        let root = PathBuf::from("/workspace/app");
        let entry_path = root.join("entry/src/main/ets/pages/Index.ets");
        let feature_path = root.join("feature/src/main/ets/pages/Index.ets");
        let make_outline = || {
            vec![OutlineSymbol {
                name: "build".into(),
                kind: "method".into(),
                line: 10,
                depth: 1,
                start_line: Some(10),
                end_line: Some(14),
                range_exact: true,
            }]
        };

        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        crate::plugins::initialize();
        crate::store::seed_project_context(
            root.clone(),
            "app",
            vec![
                ModuleInfo {
                    name: "entry".into(),
                    kind: ModuleKind::Entry,
                    root: root.join("entry"),
                    targets: vec![],
                    abilities: vec![],
                    device_types: vec![],
                },
                ModuleInfo {
                    name: "feature".into(),
                    kind: ModuleKind::Hsp,
                    root: root.join("feature"),
                    targets: vec![],
                    abilities: vec![],
                    device_types: vec![],
                },
            ],
        );
        ai::mentions::seed_symbol_files(
            vec![
                (
                    entry_path,
                    "entry/src/main/ets/pages/Index.ets".into(),
                    make_page("ENTRY_BUILD_BODY_373"),
                ),
                (
                    feature_path,
                    "feature/src/main/ets/pages/Index.ets".into(),
                    make_page("FEATURE_BUILD_BODY_373"),
                ),
            ],
            0,
            make_outline(),
        );
        nsh_core::element::set_color_scheme(appearance);
        view()
            .size_full()
            .flex_col()
            .child(
                row()
                    .w_full()
                    .gap_2()
                    .child(
                        secondary_button("Switch Entry", move || {
                            ai::mentions::select_symbol_file(0, make_outline());
                        })
                        .test_id("assistant-test-switch-entry"),
                    )
                    .child(
                        secondary_button("Switch Feature", move || {
                            ai::mentions::select_symbol_file(1, make_outline());
                        })
                        .test_id("assistant-test-switch-feature"),
                    ),
            )
            .child(view().flex_1().min_h(px(0.)).child(panel()))
    }

    #[component]
    fn CrossModuleSymbolsLightHarness() -> impl IntoElement {
        cross_module_symbol_body(Appearance::Light)
    }

    #[component]
    fn CrossModuleSymbolsDarkHarness() -> impl IntoElement {
        cross_module_symbol_body(Appearance::Dark)
    }

    fn verify_cross_module_symbol_mentions(root: fn() -> nsh_engine::Root) -> Result<(), String> {
        let (_restore, provider) = setup_mock_provider();
        let mut cfg = nsh_engine::EngineConfig::new(root());
        cfg.environment.os = nsh_core::platform::Os::MacOs;
        cfg.viewport = nsh_engine::Size::new(px(640.), px(900.));
        let mut ui = nsh_testing::Headless::start(cfg).unwrap();
        let timeout = Duration::from_secs(3);
        let field = "id:assistant-prompt";
        let entry_label = "@symbol build · entry/src/main/ets/pages/Index.ets:10-14";
        let feature_label = "@symbol build · feature/src/main/ets/pages/Index.ets:10-14";
        ui.wait_for(field)?;

        // 1. Attach `build` from `entry` module.
        ui.type_text(field, "@symbol build")?;
        ui.wait_for("id:assistant-choices")?;
        ui.wait_for("id:assistant-choice-module-0 >> text:entry")?;
        ui.wait_for(entry_label)?;
        ui.press_key("enter")?;
        ui.wait_for_gone("id:assistant-choices", timeout)?;
        ui.wait_for("id:assistant-attachment-module-0 >> text:entry")?;
        ui.wait_for(entry_label)?;

        // 2. Switch to `feature` and attach same-named same-line `build`; both stay attached.
        ui.press("id:assistant-test-switch-feature")?;
        ui.type_text(field, "@symbol build")?;
        ui.wait_for("id:assistant-choices")?;
        ui.wait_for("id:assistant-choice-module-0 >> text:feature")?;
        ui.wait_for(feature_label)?;
        ui.press_key("enter")?;
        ui.wait_for_gone("id:assistant-choices", timeout)?;
        ui.wait_for("id:assistant-attachment-module-0 >> text:entry")?;
        ui.wait_for("id:assistant-attachment-module-1 >> text:feature")?;
        ui.wait_for(entry_label)?;
        ui.wait_for(feature_label)?;

        // 3. Re-selecting identical symbol in `feature` deduplicates without a 3rd chip.
        ui.type_text(field, "@symbol build")?;
        ui.wait_for("id:assistant-choices")?;
        ui.press_key("enter")?;
        ui.wait_for_gone("id:assistant-choices", timeout)?;
        assert_eq!(ui.screen().count("id:assistant-attachment-chip-2")?, 0);

        // 4. Open preview on `feature`, then remove `entry`; `feature` chip & preview remain open.
        ui.press("id:assistant-attachment-inspect-1")?;
        ui.wait_for("id:assistant-attachment-preview-1 >> text:/FEATURE_BUILD_BODY_373/")?;
        ui.press("id:assistant-attachment-chip-0")?;
        ui.wait_for_gone("id:assistant-attachment-chip-1", timeout)?;
        ui.wait_for("id:assistant-attachment-module-0 >> text:feature")?;
        ui.wait_for("id:assistant-attachment-preview-0 >> text:/FEATURE_BUILD_BODY_373/")?;

        // 5. Re-attach `entry` alongside `feature` and verify both reach the provider distinctly.
        ui.press("id:assistant-test-switch-entry")?;
        ui.type_text(field, "@symbol build")?;
        ui.wait_for("id:assistant-choices")?;
        ui.press_key("enter")?;
        ui.wait_for_gone("id:assistant-choices", timeout)?;
        ui.type_text(field, "Compare both modules")?;
        ui.press("id:assistant-send")?;
        ui.wait_until("cross-module symbol request sent", timeout, |_| {
            provider.requests.lock().unwrap().len() == 1
        })?;
        let reqs = provider.requests.lock().unwrap();
        let attached = &reqs[0].context.tool_result;
        assert!(attached.contains(&format!("[feature] {feature_label}")));
        assert!(attached.contains("FEATURE_BUILD_BODY_373"));
        assert!(attached.contains(&format!("[entry] {entry_label}")));
        assert!(attached.contains("ENTRY_BUILD_BODY_373"));
        Ok(())
    }

    #[test]
    fn cross_module_same_named_symbol_attachments_stay_distinct_and_remove_independently_across_themes()
    -> Result<(), String> {
        verify_cross_module_symbol_mentions(
            nsh_testing::windowed_root::<CrossModuleSymbolsLightHarness>,
        )?;
        verify_cross_module_symbol_mentions(
            nsh_testing::windowed_root::<CrossModuleSymbolsDarkHarness>,
        )
    }

    static FILE_MENTIONS_TEST_ROOT: std::sync::Mutex<Option<std::path::PathBuf>> =
        std::sync::Mutex::new(None);

    struct FileGateAgent {
        root: std::path::PathBuf,
        read_paths: std::sync::Arc<std::sync::Mutex<Vec<String>>>,
    }

    impl open_deveco_core::mcp::AgentSession for FileGateAgent {
        fn tools(&self) -> Vec<open_deveco_core::ai::McpTool> {
            Vec::new()
        }

        fn call(
            &self,
            name: &str,
            arguments: &str,
            _: &std::sync::atomic::AtomicBool,
        ) -> open_deveco_core::CoreResult<String> {
            let args: serde_json::Value = serde_json::from_str(arguments)
                .map_err(|e| open_deveco_core::CoreError::InvalidInput(e.to_string()))?;
            let rel = args["path"].as_str().unwrap_or("");
            if name == "read_file" {
                self.read_paths.lock().unwrap().push(rel.to_owned());
                if !ai::mentions::workspace_read_allowed(&self.root, rel) {
                    return Err(open_deveco_core::CoreError::ProcessFailed(
                        "Invalid or protected relative file path".into(),
                    ));
                }
                let text = std::fs::read_to_string(self.root.join(rel))
                    .map_err(|e| open_deveco_core::CoreError::ProcessFailed(e.to_string()))?;
                return Ok(serde_json::json!({"text": text}).to_string());
            }
            Err(open_deveco_core::CoreError::NotImplemented("tool"))
        }

        fn poll(
            &self,
            _: &mut dyn FnMut() -> open_deveco_core::mcp::View,
        ) -> Option<open_deveco_core::mcp::Approval> {
            None
        }

        fn decide(&self, _: u64, _: bool) {}

        fn stop(&self) {}
    }

    struct FileGateMcpService {
        root: std::path::PathBuf,
        read_paths: std::sync::Arc<std::sync::Mutex<Vec<String>>>,
    }

    impl open_deveco_core::mcp::Service for FileGateMcpService {
        fn agent(
            &self,
            _: open_deveco_core::ProjectInfo,
            _: std::collections::BTreeSet<String>,
        ) -> open_deveco_core::CoreResult<std::sync::Arc<dyn open_deveco_core::mcp::AgentSession>>
        {
            Ok(std::sync::Arc::new(FileGateAgent {
                root: self.root.clone(),
                read_paths: self.read_paths.clone(),
            }))
        }

        fn clients(&self) -> Vec<&'static str> {
            Vec::new()
        }

        fn tools(&self) -> Vec<open_deveco_core::mcp::Tool> {
            Vec::new()
        }

        fn start(
            &self,
            _: open_deveco_core::ProjectInfo,
            _: open_deveco_core::mcp::Settings,
        ) -> open_deveco_core::CoreResult<std::sync::Arc<dyn open_deveco_core::mcp::Session>>
        {
            Err(open_deveco_core::CoreError::NotImplemented("server"))
        }
    }

    fn unsaved_file_mentions_body(appearance: Appearance) -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        crate::plugins::initialize();
        let root = FILE_MENTIONS_TEST_ROOT.lock().unwrap().clone().unwrap();
        let base_entries = vec![
            (
                root.join("entry/src/Index.ets"),
                "entry/src/Index.ets".to_owned(),
                "DISK_SAVED_374".to_owned(),
                false,
            ),
            (
                root.join(".env"),
                ".env".to_owned(),
                "DOTENV_DIRTY_SECRET_374".to_owned(),
                true,
            ),
            (
                root.join("local.properties"),
                "local.properties".to_owned(),
                "LOCAL_PROPS_DIRTY_SECRET_374".to_owned(),
                true,
            ),
        ];
        #[cfg(unix)]
        let entries = {
            let mut list = base_entries;
            list.push((
                root.join("entry/escape.ets"),
                "entry/escape.ets".to_owned(),
                "SYMLINK_DIRTY_SECRET_374".to_owned(),
                true,
            ));
            list
        };
        #[cfg(not(unix))]
        let entries = base_entries;
        ai::mentions::seed_file_workspace(root, entries);
        ai::new_chat(None);
        crate::workbench::bind(false);
        let _poll = set_interval(Duration::from_millis(10), ai::poll);
        nsh_core::element::set_color_scheme(appearance);
        view()
            .size_full()
            .flex_col()
            .child(
                row()
                    .w_full()
                    .gap_1()
                    .child(
                        secondary_button("Edit Initial", || {
                            ai::mentions::set_file_buffer_state(
                                "entry/src/Index.ets",
                                "DIRTY_INITIAL_374",
                                true,
                            );
                        })
                        .test_id("assistant-test-edit-initial"),
                    )
                    .child(
                        secondary_button("Edit Updated", || {
                            ai::mentions::set_file_buffer_state(
                                "entry/src/Index.ets",
                                "DIRTY_UPDATED_374",
                                true,
                            );
                        })
                        .test_id("assistant-test-edit-updated"),
                    )
                    .child(
                        secondary_button("Save Clean", || {
                            ai::mentions::set_file_buffer_state(
                                "entry/src/Index.ets",
                                "DISK_SAVED_374",
                                false,
                            );
                        })
                        .test_id("assistant-test-save-clean"),
                    )
                    .child(
                        secondary_button("Attach Env", || {
                            ai::mentions::attach_for_test(ai::mentions::Item::new(
                                "@file .env",
                                ai::mentions::Source::File(".env".into()),
                            ));
                        })
                        .test_id("assistant-test-attach-dotenv"),
                    )
                    .child(
                        secondary_button("Attach Link", || {
                            ai::mentions::attach_for_test(ai::mentions::Item::new(
                                "@file entry/escape.ets",
                                ai::mentions::Source::File("entry/escape.ets".into()),
                            ));
                        })
                        .test_id("assistant-test-attach-symlink"),
                    )
                    .child(
                        secondary_button("Clear Env", || {
                            ai::new_chat(None);
                        })
                        .test_id("assistant-test-clear-chat"),
                    ),
            )
            .child(view().flex_1().min_h(px(0.)).child(panel()))
    }

    #[component]
    fn UnsavedFileMentionsLightHarness() -> impl IntoElement {
        unsaved_file_mentions_body(Appearance::Light)
    }

    #[component]
    fn UnsavedFileMentionsDarkHarness() -> impl IntoElement {
        unsaved_file_mentions_body(Appearance::Dark)
    }

    fn verify_unsaved_file_mentions(root_view: fn() -> nsh_engine::Root) -> Result<(), String> {
        let holder = tempfile::tempdir().unwrap();
        let root = holder.path().join("workspace");
        let outside = holder.path().join("outside");
        std::fs::create_dir_all(root.join("entry/src")).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        std::fs::write(root.join("entry/src/Index.ets"), "DISK_SAVED_374").unwrap();
        std::fs::write(root.join(".env"), "DOTENV_DISK_374").unwrap();
        std::fs::write(root.join("local.properties"), "sdk.dir=/secret").unwrap();
        let outside_secret = outside.join("secret.txt");
        std::fs::write(&outside_secret, "OUTSIDE_SECRET_374").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(&outside_secret, root.join("entry/escape.ets")).unwrap();

        *FILE_MENTIONS_TEST_ROOT.lock().unwrap() = Some(root.clone());
        let (_restore, provider) = setup_mock_provider();
        let read_paths = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let _mcp = crate::store::mcp::test_support::install_test_service(std::sync::Arc::new(
            FileGateMcpService {
                root: root.clone(),
                read_paths: read_paths.clone(),
            },
        ));

        let mut cfg = nsh_engine::EngineConfig::new(root_view());
        cfg.environment.os = nsh_core::platform::Os::MacOs;
        cfg.viewport = nsh_engine::Size::new(px(680.), px(920.));
        let mut ui = nsh_testing::Headless::start(cfg).unwrap();
        let timeout = Duration::from_secs(3);
        let field = "id:assistant-prompt";
        ui.wait_for(field)?;

        // 1. Picker filters out protected/symlinked files and omits unsaved badge while clean.
        ui.type_text(field, "@file ")?;
        ui.wait_for("id:assistant-choices")?;
        ui.wait_for("@file entry/src/Index.ets")?;
        assert_eq!(ui.screen().count("id:assistant-choice-unsaved-0")?, 0);
        assert_eq!(ui.screen().count("@file .env")?, 0);
        assert_eq!(ui.screen().count("@file local.properties")?, 0);
        assert_eq!(ui.screen().count("@file entry/escape.ets")?, 0);
        ui.press_key("escape")?;
        ui.wait_for_gone("id:assistant-choices", timeout)?;
        ui.clear(field)?;

        // 2. Edit without saving -> Add Context and @file picker show Unsaved badge; inspect card & send get live edits.
        ui.press("id:assistant-test-edit-initial")?;
        ui.press("id:assistant-context")?;
        ui.wait_for("id:assistant-context-menu")?;
        ui.press_key("right")?;
        ui.wait_for("id:assistant-context-search")?;
        ui.wait_for("id:assistant-context-unsaved-@file entry/src/Index.ets >> text:Unsaved")?;
        assert_eq!(ui.screen().count("id:assistant-context-@file .env")?, 0);
        ui.press_key("escape")?;
        ui.wait_for_gone("id:assistant-context-menu", timeout)?;

        ui.type_text(field, "@file Index")?;
        ui.wait_for("id:assistant-choices")?;
        ui.wait_for("id:assistant-choice-unsaved-0 >> text:Unsaved")?;
        ui.press_key("enter")?;
        ui.wait_for_gone("id:assistant-choices", timeout)?;
        ui.wait_for("id:assistant-attachment-unsaved-0 >> text:Unsaved")?;
        assert!(
            !ui.screen()
                .layout("id:assistant-attachment-unsaved-0")?
                .unwrap()
                .clipped
        );

        // Edit AGAIN after attaching @file; live preview and send must reflect the latest buffer.
        ui.press("id:assistant-test-edit-updated")?;
        ui.press("id:assistant-attachment-inspect-0")?;
        ui.wait_for("id:assistant-attachment-preview-unsaved-0")?;
        ui.wait_for("id:assistant-attachment-preview-0 >> text:/DIRTY_UPDATED_374/")?;
        assert!(
            !ui.screen()
                .layout("id:assistant-attachment-preview-0")?
                .unwrap()
                .clipped
        );

        ui.type_text(field, "review modified")?;
        ui.press("id:assistant-send")?;
        ui.wait_until("unsaved file request sent", timeout, |_| {
            provider.requests.lock().unwrap().len() == 1
        })?;
        ui.wait_for("id:assistant-send")?;
        {
            let reqs = provider.requests.lock().unwrap();
            assert!(reqs[0].context.tool_result.contains("DIRTY_UPDATED_374"));
            assert!(!reqs[0].context.tool_result.contains("DISK_SAVED_374"));
            assert!(!reqs[0].context.tool_result.contains("DIRTY_INITIAL_374"));
            assert!(
                read_paths
                    .lock()
                    .unwrap()
                    .iter()
                    .any(|p| p == "entry/src/Index.ets")
            );
        }

        // 3. Save/clean file -> unsaved badge disappears and send uses saved disk content.
        ui.press("id:assistant-test-save-clean")?;
        ui.type_text(field, "@file Index")?;
        ui.wait_for("id:assistant-choices")?;
        assert_eq!(ui.screen().count("id:assistant-choice-unsaved-0")?, 0);
        ui.press_key("enter")?;
        ui.wait_for_gone("id:assistant-choices", timeout)?;
        ui.wait_for("@file entry/src/Index.ets")?;
        assert_eq!(ui.screen().count("id:assistant-attachment-unsaved-0")?, 0);

        ui.type_text(field, "review saved")?;
        ui.press("id:assistant-send")?;
        ui.wait_until("saved file request sent", timeout, |_| {
            provider.requests.lock().unwrap().len() == 2
        })?;
        ui.wait_for("id:assistant-send")?;
        {
            let reqs = provider.requests.lock().unwrap();
            assert!(reqs[1].context.tool_result.contains("DISK_SAVED_374"));
            assert!(!reqs[1].context.tool_result.contains("DIRTY_UPDATED_374"));
        }

        // 4. Forced protected/symlinked dirty attachments never leak preview or send to provider.
        ui.press("id:assistant-test-attach-dotenv")?;
        ui.wait_for("@file .env")?;
        assert_eq!(ui.screen().count("id:assistant-attachment-unsaved-0")?, 0);
        assert_eq!(ui.screen().count("id:assistant-attachment-inspect-0")?, 0);
        ui.type_text(field, "blocked dotenv")?;
        ui.press("id:assistant-send")?;
        ui.wait_for("id:assistant-error")?;
        assert_eq!(provider.requests.lock().unwrap().len(), 2);

        #[cfg(unix)]
        {
            ui.press("id:assistant-test-clear-chat")?;
            ui.wait_for_gone("id:assistant-error", timeout)?;
            ui.press("id:assistant-test-attach-symlink")?;
            ui.wait_for("@file entry/escape.ets")?;
            assert_eq!(ui.screen().count("id:assistant-attachment-unsaved-0")?, 0);
            assert_eq!(ui.screen().count("id:assistant-attachment-inspect-0")?, 0);
            ui.type_text(field, "blocked symlink")?;
            ui.press("id:assistant-send")?;
            ui.wait_for("id:assistant-error")?;
            assert_eq!(provider.requests.lock().unwrap().len(), 2);
        }

        *FILE_MENTIONS_TEST_ROOT.lock().unwrap() = None;
        Ok(())
    }

    #[test]
    fn unsaved_file_mentions_show_badge_preview_and_enforce_protection_across_themes()
    -> Result<(), String> {
        verify_unsaved_file_mentions(
            nsh_testing::windowed_root::<UnsavedFileMentionsLightHarness>,
        )?;
        verify_unsaved_file_mentions(nsh_testing::windowed_root::<UnsavedFileMentionsDarkHarness>)
    }

    #[derive(Clone, Copy, PartialEq, Eq)]
    enum DelayedToolMode {
        External,
        LocalWorkspace,
    }

    struct LocalApprovalSlot {
        approval: open_deveco_core::mcp::Approval,
        started: std::time::Instant,
        sender: Option<std::sync::mpsc::Sender<bool>>,
    }

    struct DelayedApprovalFixture {
        mode: std::sync::Mutex<DelayedToolMode>,
        delay_ms: std::sync::atomic::AtomicU64,
        local_timeout_ms: std::sync::atomic::AtomicU64,
        hold_before_ask: std::sync::atomic::AtomicBool,
        external_calls: std::sync::Mutex<Vec<String>>,
        local_calls: std::sync::Mutex<Vec<String>>,
        local_decisions: std::sync::Mutex<Vec<(u64, bool)>>,
        active_local_approval: std::sync::Mutex<Option<LocalApprovalSlot>>,
        last_consent_id: std::sync::atomic::AtomicU64,
        last_stale_allowed: std::sync::atomic::AtomicBool,
    }

    impl Default for DelayedApprovalFixture {
        fn default() -> Self {
            Self {
                mode: std::sync::Mutex::new(DelayedToolMode::External),
                delay_ms: std::sync::atomic::AtomicU64::new(80),
                local_timeout_ms: std::sync::atomic::AtomicU64::new(5_000),
                hold_before_ask: std::sync::atomic::AtomicBool::new(false),
                external_calls: Default::default(),
                local_calls: Default::default(),
                local_decisions: Default::default(),
                active_local_approval: Default::default(),
                last_consent_id: Default::default(),
                last_stale_allowed: Default::default(),
            }
        }
    }

    impl DelayedApprovalFixture {
        fn clear_local_approval(&self, allow: bool) {
            if let Some(slot) = self.active_local_approval.lock().unwrap().take()
                && let Some(tx) = slot.sender
            {
                let _ = tx.send(allow);
            }
        }
    }

    impl open_deveco_core::mcp::AgentSession for DelayedApprovalFixture {
        fn tools(&self) -> Vec<open_deveco_core::ai::McpTool> {
            vec![open_deveco_core::ai::McpTool {
                name: "create_new_file".into(),
                description: "Create file".into(),
                input_schema: "{}".into(),
            }]
        }

        fn call(
            &self,
            name: &str,
            arguments: &str,
            cancel: &std::sync::atomic::AtomicBool,
        ) -> open_deveco_core::CoreResult<String> {
            static NEXT_LOCAL_ID: std::sync::atomic::AtomicU64 =
                std::sync::atomic::AtomicU64::new(100);
            let id = NEXT_LOCAL_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let (tx, rx) = std::sync::mpsc::channel();
            {
                let mut slot = self.active_local_approval.lock().unwrap();
                *slot = Some(LocalApprovalSlot {
                    approval: open_deveco_core::mcp::Approval {
                        id,
                        tool: "create_new_file",
                        details: arguments.to_owned(),
                    },
                    started: std::time::Instant::now(),
                    sender: Some(tx),
                });
            }
            let timeout = std::time::Duration::from_millis(
                self.local_timeout_ms
                    .load(std::sync::atomic::Ordering::Acquire),
            );
            let started = std::time::Instant::now();
            while !cancel.load(std::sync::atomic::Ordering::Acquire) {
                let Some(rem) = timeout.checked_sub(started.elapsed()) else {
                    self.clear_local_approval(false);
                    return Err(open_deveco_core::CoreError::ProcessFailed(
                        "Permission denied".into(),
                    ));
                };
                match rx.recv_timeout(rem.min(std::time::Duration::from_millis(20))) {
                    Ok(true) if !cancel.load(std::sync::atomic::Ordering::Acquire) => {
                        self.local_calls
                            .lock()
                            .unwrap()
                            .push(format!("{name}:{arguments}"));
                        return Ok("created".into());
                    }
                    Ok(_) | Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                        return Err(open_deveco_core::CoreError::ProcessFailed(
                            "Permission denied".into(),
                        ));
                    }
                    Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
                }
            }
            self.clear_local_approval(false);
            Err(open_deveco_core::CoreError::ProcessFailed(
                "Cancelled".into(),
            ))
        }

        fn poll(
            &self,
            _: &mut dyn FnMut() -> open_deveco_core::mcp::View,
        ) -> Option<open_deveco_core::mcp::Approval> {
            let mut slot = self.active_local_approval.lock().unwrap();
            let entry = slot.as_ref()?;
            let timeout = std::time::Duration::from_millis(
                self.local_timeout_ms
                    .load(std::sync::atomic::Ordering::Acquire),
            );
            if entry.started.elapsed() >= timeout {
                if let Some(taken) = slot.take()
                    && let Some(tx) = taken.sender
                {
                    let _ = tx.send(false);
                }
                return None;
            }
            Some(entry.approval.clone())
        }

        fn decide(&self, id: u64, permit: bool) {
            self.local_decisions.lock().unwrap().push((id, permit));
            let mut slot = self.active_local_approval.lock().unwrap();
            if slot.as_ref().is_some_and(|entry| entry.approval.id == id)
                && let Some(taken) = slot.take()
                && let Some(tx) = taken.sender
            {
                let _ = tx.send(permit);
            }
        }

        fn stop(&self) {
            self.clear_local_approval(false);
        }
    }

    impl open_deveco_core::mcp::Service for DelayedApprovalFixture {
        fn agent(
            &self,
            _: open_deveco_core::ProjectInfo,
            _: std::collections::BTreeSet<String>,
        ) -> open_deveco_core::CoreResult<std::sync::Arc<dyn open_deveco_core::mcp::AgentSession>>
        {
            Ok(std::sync::Arc::new(Self {
                mode: std::sync::Mutex::new(*self.mode.lock().unwrap()),
                delay_ms: std::sync::atomic::AtomicU64::new(
                    self.delay_ms.load(std::sync::atomic::Ordering::Acquire),
                ),
                local_timeout_ms: std::sync::atomic::AtomicU64::new(
                    self.local_timeout_ms
                        .load(std::sync::atomic::Ordering::Acquire),
                ),
                hold_before_ask: std::sync::atomic::AtomicBool::new(
                    self.hold_before_ask
                        .load(std::sync::atomic::Ordering::Acquire),
                ),
                external_calls: std::sync::Mutex::new(Vec::new()),
                local_calls: std::sync::Mutex::new(Vec::new()),
                local_decisions: std::sync::Mutex::new(Vec::new()),
                active_local_approval: std::sync::Mutex::new(None),
                last_consent_id: Default::default(),
                last_stale_allowed: Default::default(),
            }))
        }

        fn clients(&self) -> Vec<&'static str> {
            Vec::new()
        }

        fn tools(&self) -> Vec<open_deveco_core::mcp::Tool> {
            Vec::new()
        }

        fn start(
            &self,
            _: open_deveco_core::ProjectInfo,
            _: open_deveco_core::mcp::Settings,
        ) -> open_deveco_core::CoreResult<std::sync::Arc<dyn open_deveco_core::mcp::Session>>
        {
            Err(open_deveco_core::CoreError::NotImplemented("server"))
        }
    }

    struct DelayedApprovalProvider {
        fixture: std::sync::Arc<DelayedApprovalFixture>,
    }

    impl open_deveco_core::ai::AiProvider for DelayedApprovalProvider {
        fn stream(
            &self,
            _: &open_deveco_core::ai::AiRequest,
            _: &std::sync::atomic::AtomicBool,
            _: &mut dyn FnMut(&str),
        ) -> open_deveco_core::CoreResult<()> {
            unreachable!()
        }

        fn tools(
            &self,
            _: &std::sync::atomic::AtomicBool,
        ) -> open_deveco_core::CoreResult<Vec<open_deveco_core::ai::McpTool>> {
            Ok(vec![open_deveco_core::ai::McpTool {
                name: "update".into(),
                description: "Update workspace target".into(),
                input_schema: "{}".into(),
            }])
        }

        fn agent(
            &self,
            _: &open_deveco_core::ai::AiRequest,
            cancel: &std::sync::atomic::AtomicBool,
            _: &[open_deveco_core::ai::McpTool],
            emit: &mut dyn FnMut(&str),
            call: &mut dyn FnMut(&str, &str) -> open_deveco_core::CoreResult<String>,
        ) -> open_deveco_core::CoreResult<()> {
            let delay = std::time::Duration::from_millis(
                self.fixture
                    .delay_ms
                    .load(std::sync::atomic::Ordering::Acquire),
            );
            let started = std::time::Instant::now();
            while started.elapsed() < delay {
                if cancel.load(std::sync::atomic::Ordering::Acquire) {
                    return Err(open_deveco_core::CoreError::ProcessFailed(
                        "Cancelled".into(),
                    ));
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            let hold_deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
            while self
                .fixture
                .hold_before_ask
                .load(std::sync::atomic::Ordering::Acquire)
                && std::time::Instant::now() < hold_deadline
            {
                if cancel.load(std::sync::atomic::Ordering::Acquire) {
                    return Err(open_deveco_core::CoreError::ProcessFailed(
                        "Cancelled".into(),
                    ));
                }
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            let mode = *self.fixture.mode.lock().unwrap();
            let result = match mode {
                DelayedToolMode::External => call("mcp_update", r#"{"target":"entry"}"#),
                DelayedToolMode::LocalWorkspace => call(
                    "create_new_file",
                    r#"{"path":"entry/src/New.ets","text":"hi"}"#,
                ),
            };
            match result {
                Ok(out) => {
                    emit(&format!("Done:{out}"));
                    Ok(())
                }
                Err(err) => Err(err),
            }
        }

        fn call_tool(
            &self,
            name: &str,
            _: &str,
            _: &std::sync::atomic::AtomicBool,
        ) -> open_deveco_core::CoreResult<String> {
            self.fixture
                .external_calls
                .lock()
                .unwrap()
                .push(name.to_owned());
            Ok("external-ok".into())
        }
    }

    struct DelayedApprovalAiService {
        fixture: std::sync::Arc<DelayedApprovalFixture>,
    }

    impl open_deveco_core::ai::AiService for DelayedApprovalAiService {
        fn provider(
            &self,
        ) -> open_deveco_core::CoreResult<std::sync::Arc<dyn open_deveco_core::ai::AiProvider>>
        {
            Ok(std::sync::Arc::new(DelayedApprovalProvider {
                fixture: self.fixture.clone(),
            }))
        }

        fn settings(&self) -> open_deveco_core::ai::AiSettings {
            open_deveco_core::ai::AiSettings {
                enabled: true,
                model: "mock".into(),
                mcp_endpoint: "https://example.invalid".into(),
                ..Default::default()
            }
        }

        fn configure(
            &self,
            _: open_deveco_core::ai::AiSettings,
            _: String,
        ) -> open_deveco_core::CoreResult<()> {
            Ok(())
        }
    }

    static DELAYED_APPROVAL_FIXTURE: std::sync::Mutex<
        Option<(std::sync::Arc<DelayedApprovalFixture>, Appearance)>,
    > = std::sync::Mutex::new(None);

    #[component]
    fn DelayedApprovalHarness() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        let (fixture, appearance) = DELAYED_APPROVAL_FIXTURE.lock().unwrap().clone().unwrap();
        ai::new_chat(None);
        crate::workbench::bind(false);
        let _poll = set_interval(Duration::from_millis(10), ai::poll);
        let capture = fixture.clone();
        effect(move || {
            if let Some(id) = chat().with(|s| s.consent.as_ref().map(|c| c.id)) {
                capture
                    .last_consent_id
                    .store(id, std::sync::atomic::Ordering::Release);
            }
        });
        nsh_core::element::set_color_scheme(appearance);
        view()
            .size_full()
            .flex_col()
            .child(
                row()
                    .w_full()
                    .gap_1()
                    .child(
                        secondary_button("Stale Allow", move || {
                            let stale_id = fixture
                                .last_consent_id
                                .load(std::sync::atomic::Ordering::Acquire);
                            let accepted = ai::agent::decide_request(stale_id, true);
                            fixture
                                .last_stale_allowed
                                .store(accepted, std::sync::atomic::Ordering::Release);
                        })
                        .test_id("assistant-test-stale-allow"),
                    )
                    .child(
                        secondary_button("History Switch", || {
                            ai::new_chat(Some(999));
                        })
                        .test_id("assistant-test-switch-history"),
                    ),
            )
            .child(view().flex_1().min_h(px(0.)).child(panel()))
    }

    struct LocalAgentSessionForwarder {
        fixture: std::sync::Arc<DelayedApprovalFixture>,
    }

    impl open_deveco_core::mcp::AgentSession for LocalAgentSessionForwarder {
        fn tools(&self) -> Vec<open_deveco_core::ai::McpTool> {
            self.fixture.tools()
        }
        fn call(
            &self,
            name: &str,
            arguments: &str,
            cancel: &std::sync::atomic::AtomicBool,
        ) -> open_deveco_core::CoreResult<String> {
            self.fixture.call(name, arguments, cancel)
        }
        fn poll(
            &self,
            view: &mut dyn FnMut() -> open_deveco_core::mcp::View,
        ) -> Option<open_deveco_core::mcp::Approval> {
            self.fixture.poll(view)
        }
        fn decide(&self, id: u64, permit: bool) {
            self.fixture.decide(id, permit);
        }
        fn stop(&self) {
            self.fixture.stop();
        }
    }

    struct LocalMcpForwarderService {
        fixture: std::sync::Arc<DelayedApprovalFixture>,
    }

    impl open_deveco_core::mcp::Service for LocalMcpForwarderService {
        fn agent(
            &self,
            _: open_deveco_core::ProjectInfo,
            _: std::collections::BTreeSet<String>,
        ) -> open_deveco_core::CoreResult<std::sync::Arc<dyn open_deveco_core::mcp::AgentSession>>
        {
            Ok(std::sync::Arc::new(LocalAgentSessionForwarder {
                fixture: self.fixture.clone(),
            }))
        }
        fn clients(&self) -> Vec<&'static str> {
            Vec::new()
        }
        fn tools(&self) -> Vec<open_deveco_core::mcp::Tool> {
            Vec::new()
        }
        fn start(
            &self,
            _: open_deveco_core::ProjectInfo,
            _: open_deveco_core::mcp::Settings,
        ) -> open_deveco_core::CoreResult<std::sync::Arc<dyn open_deveco_core::mcp::Session>>
        {
            Err(open_deveco_core::CoreError::NotImplemented("server"))
        }
    }

    fn verify_secondary_page_approval_flows(appearance: Appearance) -> Result<(), String> {
        let fixture = std::sync::Arc::new(DelayedApprovalFixture::default());
        let old = app_services();
        let _restore = RestoreServices(old.clone());
        let _mcp = crate::store::mcp::test_support::install_test_service(std::sync::Arc::new(
            LocalMcpForwarderService {
                fixture: fixture.clone(),
            },
        ));
        crate::services::set_app_services(open_deveco_core::AppServices {
            ai: Some(std::sync::Arc::new(DelayedApprovalAiService {
                fixture: fixture.clone(),
            })),
            ..old
        });
        *DELAYED_APPROVAL_FIXTURE.lock().unwrap() = Some((fixture.clone(), appearance));

        let mut cfg =
            nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<DelayedApprovalHarness>());
        cfg.environment.os = nsh_core::platform::Os::MacOs;
        cfg.viewport = nsh_engine::Size::new(px(480.), px(820.));
        let mut ui = nsh_testing::Headless::start(cfg).unwrap();
        let timeout = Duration::from_secs(6);
        let field = "id:assistant-prompt";
        ui.wait_for(field)?;

        // Enable Agent mode and trigger delayed external tool call while switching straight to Rules (unsaved).
        ui.press("id:assistant-agent")?;
        ui.type_text(field, "run delayed external")?;
        ui.press("id:assistant-send")?;
        ui.press("id:assistant-nav-rules")?;
        ui.wait_for("id:ai.rules")?;
        ui.type_text("id:ai.rules", "Unsaved rules draft")?;

        ui.wait_for("id:assistant-header-consent >> text:Approval needed")?;
        ui.wait_for("id:agent-secondary-consent")?;
        ui.wait_for("id:agent-secondary-consent-tool >> text:update")?;
        ui.wait_for("id:agent-secondary-consent-source >> text:External MCP")?;
        assert!(
            !ui.screen()
                .layout("id:assistant-header-consent")?
                .unwrap()
                .clipped
        );
        assert!(
            !ui.screen()
                .layout("id:agent-secondary-consent")?
                .unwrap()
                .clipped
        );

        // Switching across EVERY secondary page keeps header badge and actionable banner visible.
        for nav_id in [
            "id:assistant-nav-history",
            "id:assistant-nav-agent",
            "id:assistant-nav-mcp",
            "id:assistant-skills",
            "id:assistant-nav-model",
            "id:assistant-nav-prompts",
            "id:assistant-nav-knowledge",
            "id:assistant-nav-rules",
        ] {
            ui.press(nav_id)?;
            ui.wait_for("id:assistant-header-consent >> text:Approval needed")?;
            ui.wait_for("id:agent-secondary-consent-tool >> text:update")?;
            assert!(
                !ui.screen()
                    .layout("id:agent-secondary-consent")?
                    .unwrap()
                    .clipped
            );
        }

        // Deny directly from Rules -> keeps unsaved Rules draft intact and clears consent.
        ui.type_text("id:ai.rules", "Draft kept after deny")?;
        ui.press("id:agent-secondary-deny")?;
        ui.wait_for_gone("id:agent-secondary-consent", timeout)?;
        ui.wait_for_gone("id:assistant-header-consent", timeout)?;
        assert_eq!(
            ui.screen().input_text("id:ai.rules")?,
            Some("Draft kept after deny")
        );
        assert!(fixture.external_calls.lock().unwrap().is_empty());

        // Start second request, switch to History, click View request -> jumps to Chat & Allow works.
        ui.press("id:assistant-close")?;
        ui.wait_for("id:assistant-send")?;
        ui.type_text(field, "view from history")?;
        ui.press("id:assistant-send")?;
        ui.press("id:assistant-nav-history")?;
        ui.wait_for("id:agent-secondary-consent")?;
        ui.press("id:agent-secondary-view")?;
        ui.wait_for("id:agent-consent-tool >> text:update")?;
        ui.wait_for_gone("id:assistant-header-consent", timeout)?;
        ui.press("id:agent-allow")?;
        ui.wait_for("text:Done:external-ok")?;
        ui.wait_for("id:assistant-send")?;
        assert_eq!(*fixture.external_calls.lock().unwrap(), ["update"]);

        // Start third request, switch to History, click Stop -> clears consent & rejects stale Allow.
        ui.type_text(field, "stop from secondary")?;
        ui.press("id:assistant-send")?;
        ui.press("id:assistant-nav-history")?;
        ui.wait_for("id:agent-secondary-consent")?;
        ui.press("id:agent-secondary-stop")?;
        ui.wait_for_gone("id:agent-secondary-consent", timeout)?;
        ui.wait_for_gone("id:assistant-header-consent", timeout)?;
        ui.press("id:assistant-test-stale-allow")?;
        assert!(
            !fixture
                .last_stale_allowed
                .load(std::sync::atomic::Ordering::Acquire)
        );
        assert_eq!(fixture.external_calls.lock().unwrap().len(), 1);

        *DELAYED_APPROVAL_FIXTURE.lock().unwrap() = None;
        Ok(())
    }

    fn verify_approval_timeout_and_session_switch(appearance: Appearance) -> Result<(), String> {
        let _timeout_guard = ai::agent::set_test_approval_timeout(600);
        let fixture = std::sync::Arc::new(DelayedApprovalFixture::default());
        fixture
            .delay_ms
            .store(40, std::sync::atomic::Ordering::Release);
        fixture
            .local_timeout_ms
            .store(600, std::sync::atomic::Ordering::Release);
        let old = app_services();
        let _restore = RestoreServices(old.clone());
        let _mcp = crate::store::mcp::test_support::install_test_service(std::sync::Arc::new(
            LocalMcpForwarderService {
                fixture: fixture.clone(),
            },
        ));
        crate::services::set_app_services(open_deveco_core::AppServices {
            ai: Some(std::sync::Arc::new(DelayedApprovalAiService {
                fixture: fixture.clone(),
            })),
            ..old
        });
        *DELAYED_APPROVAL_FIXTURE.lock().unwrap() = Some((fixture.clone(), appearance));

        let mut cfg =
            nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<DelayedApprovalHarness>());
        cfg.environment.os = nsh_core::platform::Os::MacOs;
        cfg.viewport = nsh_engine::Size::new(px(480.), px(820.));
        let mut ui = nsh_testing::Headless::start(cfg).unwrap();
        let timeout = Duration::from_secs(6);
        let field = "id:assistant-prompt";
        ui.wait_for(field)?;
        ui.press("id:assistant-agent")?;

        // 1. External approval timeout clears secondary banner and header indicator and rejects stale allow.
        fixture
            .hold_before_ask
            .store(true, std::sync::atomic::Ordering::Release);
        ui.type_text(field, "external timeout")?;
        ui.press("id:assistant-send")?;
        ui.press("id:assistant-nav-rules")?;
        ui.wait_for("id:ai.rules")?;
        fixture
            .hold_before_ask
            .store(false, std::sync::atomic::Ordering::Release);
        ui.wait_for("id:agent-secondary-consent")?;
        ui.wait_for("id:assistant-header-consent")?;
        ui.wait_for_gone("id:agent-secondary-consent", timeout)?;
        ui.wait_for_gone("id:assistant-header-consent", timeout)?;
        ui.press("id:assistant-test-stale-allow")?;
        assert!(
            !fixture
                .last_stale_allowed
                .load(std::sync::atomic::Ordering::Acquire)
        );
        assert!(fixture.external_calls.lock().unwrap().is_empty());

        // 2. Local workspace approval timeout clears secondary banner and header indicator and rejects stale allow.
        *fixture.mode.lock().unwrap() = DelayedToolMode::LocalWorkspace;
        ui.press("id:assistant-close")?;
        ui.wait_for("id:assistant-send")?;
        fixture
            .hold_before_ask
            .store(true, std::sync::atomic::Ordering::Release);
        ui.type_text(field, "local timeout")?;
        ui.press("id:assistant-send")?;
        ui.press("id:assistant-nav-history")?;
        ui.wait_for("id:assistant-history-search")?;
        fixture
            .hold_before_ask
            .store(false, std::sync::atomic::Ordering::Release);
        ui.wait_for("id:agent-secondary-consent-source >> text:Workspace")?;
        ui.wait_for("id:agent-secondary-consent-tool >> text:create_new_file")?;
        ui.wait_for_gone("id:agent-secondary-consent", timeout)?;
        ui.wait_for_gone("id:assistant-header-consent", timeout)?;
        ui.press("id:assistant-test-stale-allow")?;
        assert!(
            !fixture
                .last_stale_allowed
                .load(std::sync::atomic::Ordering::Acquire)
        );
        assert!(fixture.local_calls.lock().unwrap().is_empty());
        assert!(
            !fixture
                .local_decisions
                .lock()
                .unwrap()
                .iter()
                .any(|(_, allow)| *allow)
        );

        // 3. New Chat and History switch abort pending local approval and reject stale allow.
        fixture
            .local_timeout_ms
            .store(10_000, std::sync::atomic::Ordering::Release);
        ui.press("id:assistant-close")?;
        ui.wait_for("id:assistant-send")?;
        ui.type_text(field, "abort on new chat")?;
        ui.press("id:assistant-send")?;
        ui.press("id:assistant-nav-rules")?;
        ui.wait_for("id:agent-secondary-consent")?;
        ui.press("id:assistant-new-chat")?;
        ui.wait_for_gone("id:agent-secondary-consent", timeout)?;
        ui.wait_for_gone("id:assistant-header-consent", timeout)?;
        ui.press("id:assistant-test-stale-allow")?;
        assert!(
            !fixture
                .last_stale_allowed
                .load(std::sync::atomic::Ordering::Acquire)
        );
        assert!(fixture.local_calls.lock().unwrap().is_empty());

        ui.wait_for("id:assistant-send")?;
        ui.press("id:assistant-agent")?;
        ui.type_text(field, "abort on history switch")?;
        ui.press("id:assistant-send")?;
        ui.press("id:assistant-nav-history")?;
        ui.wait_for("id:agent-secondary-consent")?;
        ui.press("id:assistant-test-switch-history")?;
        ui.wait_for_gone("id:agent-secondary-consent", timeout)?;
        ui.wait_for_gone("id:assistant-header-consent", timeout)?;
        ui.press("id:assistant-test-stale-allow")?;
        assert!(
            !fixture
                .last_stale_allowed
                .load(std::sync::atomic::Ordering::Acquire)
        );
        assert!(fixture.local_calls.lock().unwrap().is_empty());

        *DELAYED_APPROVAL_FIXTURE.lock().unwrap() = None;
        Ok(())
    }

    #[derive(Clone)]
    struct MultiWinApprovalState {
        fixture: std::sync::Arc<DelayedApprovalFixture>,
        services: open_deveco_core::AppServices,
        root_a: std::path::PathBuf,
        root_b: std::path::PathBuf,
        appearance: Appearance,
    }

    static MULTI_WIN_APPROVAL_FIXTURE: std::sync::Mutex<Option<MultiWinApprovalState>> =
        std::sync::Mutex::new(None);

    #[component]
    fn TwoAssistantSecondaryConsentWindows() -> impl IntoElement {
        let state = MULTI_WIN_APPROVAL_FIXTURE.lock().unwrap().clone().unwrap();
        let svc_a = state.services.clone();
        let svc_b = state.services;
        let root_a = state.root_a;
        let root_b = state.root_b;
        let appearance = state.appearance;
        let _keep = state.fixture;
        view()
            .child(
                crate::desktop_window()
                    .id("win-a".to_owned())
                    .title(|| "Window A".to_owned())
                    .default_size(size(px(520.), px(860.)))
                    .content(move || {
                        let _poll = set_interval(Duration::from_millis(10), ai::poll);
                        crate::projects::mount_test_panel(
                            20,
                            "win-a",
                            root_a.clone(),
                            svc_a.clone(),
                            appearance,
                            panel,
                        )
                    }),
            )
            .child(
                crate::desktop_window()
                    .id("win-b".to_owned())
                    .title(|| "Window B".to_owned())
                    .default_size(size(px(520.), px(860.)))
                    .content(move || {
                        let _poll = set_interval(Duration::from_millis(10), ai::poll);
                        crate::projects::mount_test_panel(
                            21,
                            "win-b",
                            root_b.clone(),
                            svc_b.clone(),
                            appearance,
                            panel,
                        )
                    }),
            )
    }

    fn verify_multi_window_secondary_consent_isolation(
        appearance: Appearance,
    ) -> Result<(), String> {
        let holder = tempfile::tempdir().unwrap();
        let root_a = holder.path().join("win-a");
        let root_b = holder.path().join("win-b");
        std::fs::create_dir_all(&root_a).unwrap();
        std::fs::create_dir_all(&root_b).unwrap();

        let fixture = std::sync::Arc::new(DelayedApprovalFixture::default());
        let old = app_services();
        let _restore = RestoreServices(old.clone());
        let _mcp = crate::store::mcp::test_support::install_test_service(std::sync::Arc::new(
            LocalMcpForwarderService {
                fixture: fixture.clone(),
            },
        ));
        let services = open_deveco_core::AppServices {
            ai: Some(std::sync::Arc::new(DelayedApprovalAiService {
                fixture: fixture.clone(),
            })),
            ..old
        };
        *MULTI_WIN_APPROVAL_FIXTURE.lock().unwrap() = Some(MultiWinApprovalState {
            fixture: fixture.clone(),
            services,
            root_a,
            root_b,
            appearance,
        });

        let mut cfg = nsh_engine::EngineConfig::new(nsh_engine::Root::of::<
            TwoAssistantSecondaryConsentWindows,
        >());
        cfg.environment.os = nsh_core::platform::Os::MacOs;
        let mut ui = nsh_testing::Headless::start(cfg).unwrap();
        let timeout = Duration::from_secs(6);

        ui.wait_for("id:win-a >> id:assistant-prompt")?;
        ui.wait_for("id:win-b >> id:assistant-prompt")?;

        ui.press("id:win-b >> id:assistant-nav-rules")?;
        ui.wait_for("id:win-b >> id:ai.rules")?;

        ui.press("id:win-a >> id:assistant-agent")?;
        ui.type_text("id:win-a >> id:assistant-prompt", "window a only")?;
        ui.press("id:win-a >> id:assistant-send")?;
        ui.press("id:win-a >> id:assistant-nav-rules")?;

        ui.wait_for("id:win-a >> id:assistant-header-consent")?;
        ui.wait_for("id:win-a >> id:agent-secondary-consent")?;
        assert_eq!(
            ui.screen()
                .count("id:win-b >> id:assistant-header-consent")?,
            0
        );
        assert_eq!(
            ui.screen()
                .count("id:win-b >> id:agent-secondary-consent")?,
            0
        );
        assert_eq!(ui.screen().count("id:win-b >> id:agent-consent")?, 0);

        ui.press("id:win-a >> id:agent-secondary-deny")?;
        ui.wait_for_gone("id:win-a >> id:agent-secondary-consent", timeout)?;
        ui.wait_for_gone("id:win-a >> id:assistant-header-consent", timeout)?;

        *MULTI_WIN_APPROVAL_FIXTURE.lock().unwrap() = None;
        Ok(())
    }

    #[test]
    fn secondary_pages_surface_pending_approval_timeout_and_session_safety_across_themes()
    -> Result<(), String> {
        for appearance in [Appearance::Light, Appearance::Dark] {
            verify_secondary_page_approval_flows(appearance)?;
            verify_approval_timeout_and_session_switch(appearance)?;
            verify_multi_window_secondary_consent_isolation(appearance)?;
        }
        Ok(())
    }

    #[derive(Clone)]
    struct SlowReadGate {
        entered: std::sync::Arc<(std::sync::Mutex<bool>, std::sync::Condvar)>,
        released: std::sync::Arc<(std::sync::Mutex<bool>, std::sync::Condvar)>,
    }

    impl SlowReadGate {
        fn new() -> Self {
            Self {
                entered: std::sync::Arc::new((
                    std::sync::Mutex::new(false),
                    std::sync::Condvar::new(),
                )),
                released: std::sync::Arc::new((
                    std::sync::Mutex::new(false),
                    std::sync::Condvar::new(),
                )),
            }
        }

        fn release(&self) {
            *self.released.0.lock().unwrap() = true;
            self.released.1.notify_all();
        }
    }

    struct DraftRetryAgent {
        gate: std::sync::Arc<std::sync::Mutex<Option<SlowReadGate>>>,
        oversized: String,
    }

    impl open_deveco_core::mcp::AgentSession for DraftRetryAgent {
        fn tools(&self) -> Vec<open_deveco_core::ai::McpTool> {
            Vec::new()
        }

        fn call(
            &self,
            name: &str,
            arguments: &str,
            cancel: &std::sync::atomic::AtomicBool,
        ) -> open_deveco_core::CoreResult<String> {
            if name != "read_file" {
                return Err(open_deveco_core::CoreError::NotImplemented("tool"));
            }
            let args: serde_json::Value = serde_json::from_str(arguments)
                .map_err(|e| open_deveco_core::CoreError::InvalidInput(e.to_string()))?;
            let path = args["path"].as_str().unwrap_or("");
            match path {
                "entry/Valid.ets" => Ok(serde_json::json!({"text": "VALID_FILE_381"}).to_string()),
                "entry/Broken.ets" => Err(open_deveco_core::CoreError::ProcessFailed(
                    "Permission denied".into(),
                )),
                "entry/Huge.ets" => Ok(serde_json::json!({"text": self.oversized}).to_string()),
                "entry/SlowBroken.ets" => {
                    if let Some(gate) = self.gate.lock().unwrap().take() {
                        *gate.entered.0.lock().unwrap() = true;
                        gate.entered.1.notify_all();
                        let guard = gate.released.0.lock().unwrap();
                        let _ = gate.released.1.wait_timeout_while(
                            guard,
                            Duration::from_secs(5),
                            |ok| !*ok && !cancel.load(std::sync::atomic::Ordering::Acquire),
                        );
                    }
                    Err(open_deveco_core::CoreError::ProcessFailed(
                        "Remote mount unavailable".into(),
                    ))
                }
                _ => Err(open_deveco_core::CoreError::ProcessFailed(
                    "Missing test file".into(),
                )),
            }
        }

        fn poll(
            &self,
            _: &mut dyn FnMut() -> open_deveco_core::mcp::View,
        ) -> Option<open_deveco_core::mcp::Approval> {
            None
        }

        fn decide(&self, _: u64, _: bool) {}

        fn stop(&self) {}
    }

    struct DraftRetryMcpService {
        gate: std::sync::Arc<std::sync::Mutex<Option<SlowReadGate>>>,
        oversized: String,
    }

    impl open_deveco_core::mcp::Service for DraftRetryMcpService {
        fn agent(
            &self,
            _: open_deveco_core::ProjectInfo,
            _: std::collections::BTreeSet<String>,
        ) -> open_deveco_core::CoreResult<std::sync::Arc<dyn open_deveco_core::mcp::AgentSession>>
        {
            Ok(std::sync::Arc::new(DraftRetryAgent {
                gate: self.gate.clone(),
                oversized: self.oversized.clone(),
            }))
        }

        fn clients(&self) -> Vec<&'static str> {
            Vec::new()
        }

        fn tools(&self) -> Vec<open_deveco_core::mcp::Tool> {
            Vec::new()
        }

        fn start(
            &self,
            _: open_deveco_core::ProjectInfo,
            _: open_deveco_core::mcp::Settings,
        ) -> open_deveco_core::CoreResult<std::sync::Arc<dyn open_deveco_core::mcp::Session>>
        {
            Err(open_deveco_core::CoreError::NotImplemented("server"))
        }
    }

    struct RecordingChatProject {
        fallback: std::sync::Arc<dyn open_deveco_core::ProjectService>,
        saved_chats: std::sync::Arc<std::sync::Mutex<Vec<open_deveco_core::ai::ChatRecord>>>,
    }

    impl open_deveco_core::ProjectService for RecordingChatProject {
        fn name(&self) -> &'static str {
            "recording-chat-project"
        }
        fn detect_project(
            &self,
            root: &std::path::Path,
        ) -> open_deveco_core::CoreResult<open_deveco_core::ProjectInfo> {
            self.fallback.detect_project(root)
        }
        fn list_recent_projects(
            &self,
        ) -> open_deveco_core::CoreResult<Vec<open_deveco_core::RecentProjectRecord>> {
            self.fallback.list_recent_projects()
        }
        fn save_recent_project(
            &self,
            project: &open_deveco_core::ProjectInfo,
        ) -> open_deveco_core::CoreResult<()> {
            self.fallback.save_recent_project(project)
        }
        fn list_project_files(
            &self,
            root: &std::path::Path,
        ) -> open_deveco_core::CoreResult<Vec<open_deveco_core::ProjectTreeItem>> {
            self.fallback.list_project_files(root)
        }
        fn read_project_file(
            &self,
            file_path: &std::path::Path,
        ) -> open_deveco_core::CoreResult<String> {
            self.fallback.read_project_file(file_path)
        }
        fn write_project_file(
            &self,
            file_path: &std::path::Path,
            content: &str,
        ) -> open_deveco_core::CoreResult<()> {
            self.fallback.write_project_file(file_path, content)
        }
        fn rename_project_file(
            &self,
            old_path: &std::path::Path,
            new_path: &std::path::Path,
        ) -> open_deveco_core::CoreResult<()> {
            self.fallback.rename_project_file(old_path, new_path)
        }
        fn create_project_entry(
            &self,
            workspace_root: &std::path::Path,
            relative_path: &std::path::Path,
            is_dir: bool,
        ) -> open_deveco_core::CoreResult<()> {
            self.fallback
                .create_project_entry(workspace_root, relative_path, is_dir)
        }
        fn delete_project_entry(
            &self,
            workspace_root: &std::path::Path,
            relative_path: &std::path::Path,
        ) -> open_deveco_core::CoreResult<()> {
            self.fallback
                .delete_project_entry(workspace_root, relative_path)
        }
        fn index_resources(
            &self,
            root: &std::path::Path,
        ) -> open_deveco_core::CoreResult<Vec<open_deveco_core::ResourceEntry>> {
            self.fallback.index_resources(root)
        }
        fn extract_outline(
            &self,
            file_path: &std::path::Path,
            content: &str,
        ) -> open_deveco_core::CoreResult<Vec<open_deveco_core::OutlineSymbol>> {
            self.fallback.extract_outline(file_path, content)
        }
        fn load_toolchain_settings(
            &self,
        ) -> open_deveco_core::CoreResult<open_deveco_core::ToolchainSettings> {
            self.fallback.load_toolchain_settings()
        }
        fn save_toolchain_settings(
            &self,
            settings: &open_deveco_core::ToolchainSettings,
        ) -> open_deveco_core::CoreResult<()> {
            self.fallback.save_toolchain_settings(settings)
        }
        fn load_ui_locale(&self) -> open_deveco_core::CoreResult<Option<String>> {
            self.fallback.load_ui_locale()
        }
        fn save_ui_locale(&self, locale: Option<&str>) -> open_deveco_core::CoreResult<()> {
            self.fallback.save_ui_locale(locale)
        }
        fn load_log_level(&self) -> open_deveco_core::CoreResult<Option<String>> {
            self.fallback.load_log_level()
        }
        fn save_log_level(
            &self,
            level: open_deveco_core::LogRecordLevel,
        ) -> open_deveco_core::CoreResult<()> {
            self.fallback.save_log_level(level)
        }
        fn detect_toolchain_settings(
            &self,
        ) -> open_deveco_core::CoreResult<open_deveco_core::ToolchainSettings> {
            self.fallback.detect_toolchain_settings()
        }
        fn watch_workspace(&self, root: &std::path::Path) -> open_deveco_core::CoreResult<()> {
            self.fallback.watch_workspace(root)
        }
        fn take_workspace_changed(&self) -> bool {
            self.fallback.take_workspace_changed()
        }
        fn resolve_resource(
            &self,
            workspace_root: &std::path::Path,
            resource_expr: &str,
        ) -> open_deveco_core::CoreResult<Option<String>> {
            self.fallback
                .resolve_resource(workspace_root, resource_expr)
        }
        fn save_ai_chat(
            &self,
            _root: &std::path::Path,
            chat: &open_deveco_core::ai::ChatRecord,
        ) -> open_deveco_core::CoreResult<()> {
            self.saved_chats.lock().unwrap().push(chat.clone());
            Ok(())
        }
    }

    static PREFLIGHT_TEST_STATE: std::sync::Mutex<Option<(Appearance, std::path::PathBuf)>> =
        std::sync::Mutex::new(None);

    #[component]
    fn PreflightRecoveryHarness() -> impl IntoElement {
        let (appearance, root) = PREFLIGHT_TEST_STATE.lock().unwrap().clone().unwrap();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        crate::plugins::initialize();
        nsh_core::element::set_color_scheme(appearance);
        ai::mentions::seed_file_workspace(
            root.clone(),
            vec![
                (
                    root.join("entry/Valid.ets"),
                    "entry/Valid.ets".into(),
                    "VALID_FILE_381".into(),
                    false,
                ),
                (
                    root.join("entry/Broken.ets"),
                    "entry/Broken.ets".into(),
                    String::new(),
                    false,
                ),
                (
                    root.join("entry/Huge.ets"),
                    "entry/Huge.ets".into(),
                    String::new(),
                    false,
                ),
                (
                    root.join("entry/SlowBroken.ets"),
                    "entry/SlowBroken.ets".into(),
                    String::new(),
                    false,
                ),
            ],
        );
        let _poll = set_interval(Duration::from_millis(10), ai::poll);
        col()
            .size_full()
            .child(
                row()
                    .child(
                        button()
                            .test_id("assistant-test-attach-unreadable")
                            .on_press(|| {
                                ai::mentions::attach_for_test(ai::mentions::Item::new(
                                    "@file entry/Valid.ets",
                                    ai::mentions::Source::File("entry/Valid.ets".into()),
                                ));
                                ai::mentions::attach_for_test(ai::mentions::Item::new(
                                    "@file entry/Broken.ets",
                                    ai::mentions::Source::File("entry/Broken.ets".into()),
                                ));
                            })
                            .child(text("attach-unreadable")),
                    )
                    .child(
                        button()
                            .test_id("assistant-test-attach-oversized")
                            .on_press(|| {
                                ai::mentions::attach_for_test(ai::mentions::Item::new(
                                    "@file entry/Valid.ets",
                                    ai::mentions::Source::File("entry/Valid.ets".into()),
                                ));
                                ai::mentions::attach_for_test(ai::mentions::Item::new(
                                    "@file entry/Huge.ets",
                                    ai::mentions::Source::File("entry/Huge.ets".into()),
                                ));
                            })
                            .child(text("attach-oversized")),
                    )
                    .child(
                        button()
                            .test_id("assistant-test-attach-empty-log")
                            .on_press(|| {
                                ai::mentions::attach_for_test(ai::mentions::Item::new(
                                    "@build-log",
                                    ai::mentions::Source::Text(String::new()),
                                ));
                            })
                            .child(text("attach-empty-log")),
                    )
                    .child(
                        button()
                            .test_id("assistant-test-attach-slow")
                            .on_press(|| {
                                ai::mentions::attach_for_test(ai::mentions::Item::new(
                                    "@file entry/Valid.ets",
                                    ai::mentions::Source::File("entry/Valid.ets".into()),
                                ));
                                ai::mentions::attach_for_test(ai::mentions::Item::new(
                                    "@file entry/SlowBroken.ets",
                                    ai::mentions::Source::File("entry/SlowBroken.ets".into()),
                                ));
                            })
                            .child(text("attach-slow")),
                    ),
            )
            .child(panel())
    }

    fn verify_preflight_attachment_recovery(appearance: Appearance) -> Result<(), String> {
        let holder = tempfile::tempdir().unwrap();
        let root = holder.path().to_path_buf();
        *PREFLIGHT_TEST_STATE.lock().unwrap() = Some((appearance, root));

        let gate_slot: std::sync::Arc<std::sync::Mutex<Option<SlowReadGate>>> =
            std::sync::Arc::new(std::sync::Mutex::new(None));
        let oversized = "Z".repeat(260 * 1024);
        let _mcp = crate::store::mcp::test_support::install_test_service(std::sync::Arc::new(
            DraftRetryMcpService {
                gate: gate_slot.clone(),
                oversized,
            },
        ));

        let saved_chats = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let provider = std::sync::Arc::new(CapturingProvider::default());
        let old = crate::services::default_services();
        let _restore = RestoreServices(old.clone());
        crate::services::set_app_services(open_deveco_core::AppServices {
            project: std::sync::Arc::new(RecordingChatProject {
                fallback: old.project.clone(),
                saved_chats: saved_chats.clone(),
            }),
            ai: Some(std::sync::Arc::new(MockAiService {
                provider: provider.clone(),
                settings: open_deveco_core::ai::AiSettings {
                    enabled: true,
                    model: "mock".into(),
                    ..Default::default()
                },
            })),
            ..old
        });

        let mut cfg =
            nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<PreflightRecoveryHarness>());
        cfg.environment.os = nsh_core::platform::Os::MacOs;
        cfg.viewport = nsh_engine::Size::new(px(480.), px(820.));
        let mut ui = nsh_testing::Headless::start(cfg).unwrap();
        let timeout = Duration::from_secs(3);
        let field = "id:assistant-prompt";
        ui.wait_for(field)?;

        // 1. Valid @file + unreadable @file -> no LLM call, no ghost turn/history, prompt & both chips kept.
        ui.press("id:assistant-test-attach-unreadable")?;
        ui.wait_for("@file entry/Valid.ets")?;
        ui.wait_for("@file entry/Broken.ets")?;
        ui.type_text(field, "Explain Valid and Broken")?;
        ui.press("id:assistant-send")?;
        ui.wait_for("id:assistant-error")?;
        ui.wait_for("id:assistant-attachment-failed-1")?;
        ui.wait_for("id:assistant-remove-failed")?;
        assert!(!ui.screen().layout("id:assistant-error")?.unwrap().clipped);
        assert!(provider.requests.lock().unwrap().is_empty());
        assert!(saved_chats.lock().unwrap().is_empty());
        assert_eq!(ui.screen().count("id:assistant-transcript")?, 0);
        assert_eq!(
            ui.screen().input_text(field)?,
            Some("Explain Valid and Broken")
        );
        assert_eq!(ui.screen().count("@file entry/Valid.ets")?, 1);
        assert_eq!(ui.screen().count("@file entry/Broken.ets")?, 1);

        // One-click remove the failed chip -> error clears, valid chip + prompt remain, resend succeeds.
        ui.press("id:assistant-attachment-chip-1")?;
        ui.wait_for_gone("id:assistant-attachment-chip-1", timeout)?;
        ui.wait_for_gone("id:assistant-error", timeout)?;
        assert_eq!(
            ui.screen().input_text(field)?,
            Some("Explain Valid and Broken")
        );
        ui.press("id:assistant-send")?;
        ui.wait_until(
            "retry request sent after removing broken file",
            timeout,
            |_| provider.requests.lock().unwrap().len() == 1,
        )?;
        ui.wait_for("id:assistant-send")?;
        ui.wait_until("completed turn persisted once", timeout, |_| {
            saved_chats
                .lock()
                .unwrap()
                .last()
                .is_some_and(|r| r.exchanges.len() == 1 && r.exchanges[0].complete)
        })?;
        {
            let reqs = provider.requests.lock().unwrap();
            assert_eq!(reqs[0].prompt, "Explain Valid and Broken");
            assert!(reqs[0].context.tool_result.contains("VALID_FILE_381"));
        }

        // 2. Oversized attachment fails pre-flight without adding a ghost turn after existing Turn 0.
        let saves_after_turn0 = saved_chats.lock().unwrap().len();
        ui.press("id:assistant-test-attach-oversized")?;
        ui.wait_for("id:assistant-attachment-chip-1")?;
        ui.type_text(field, "Check oversized attachment")?;
        ui.press("id:assistant-send")?;
        ui.wait_for("id:assistant-error")?;
        ui.wait_for("id:assistant-attachment-failed-1")?;
        ui.wait_for("id:assistant-remove-failed")?;
        assert_eq!(provider.requests.lock().unwrap().len(), 1);
        assert_eq!(saved_chats.lock().unwrap().len(), saves_after_turn0);
        assert_eq!(
            ui.screen().input_text(field)?,
            Some("Check oversized attachment")
        );
        ui.press("id:assistant-remove-failed")?;
        ui.wait_for_gone("id:assistant-attachment-chip-1", timeout)?;
        ui.wait_for_gone("id:assistant-error", timeout)?;
        ui.press("id:assistant-send")?;
        ui.wait_until("retry after removing oversized file", timeout, |_| {
            provider.requests.lock().unwrap().len() == 2
        })?;
        ui.wait_for("id:assistant-send")?;
        ui.wait_until("second completed turn persisted", timeout, |_| {
            saved_chats
                .lock()
                .unwrap()
                .last()
                .is_some_and(|r| r.exchanges.len() == 2 && r.exchanges.iter().all(|e| e.complete))
        })?;

        // 3. Empty @build-log fails pre-flight cleanly without LLM request or ghost turn.
        let saves_after_turn1 = saved_chats.lock().unwrap().len();
        ui.press("id:assistant-test-attach-empty-log")?;
        ui.wait_for("@build-log")?;
        ui.type_text(field, "Inspect empty build log")?;
        ui.press("id:assistant-send")?;
        ui.wait_for("id:assistant-error")?;
        ui.wait_for("id:assistant-attachment-failed-0")?;
        assert_eq!(provider.requests.lock().unwrap().len(), 2);
        assert_eq!(saved_chats.lock().unwrap().len(), saves_after_turn1);
        assert_eq!(
            ui.screen().input_text(field)?,
            Some("Inspect empty build log")
        );
        ui.press("id:assistant-remove-failed")?;
        ui.wait_for_gone("@build-log", timeout)?;
        ui.wait_for_gone("id:assistant-error", timeout)?;
        ui.clear(field)?;

        // 4. Async pre-flight failure after user starts typing a new draft preserves the new draft
        // and surfaces Restore previous draft.
        let gate = SlowReadGate::new();
        *gate_slot.lock().unwrap() = Some(gate.clone());
        ui.press("id:assistant-test-attach-slow")?;
        ui.wait_for("id:assistant-attachment-chip-1")?;
        ui.type_text(field, "Old draft before slow fail")?;
        ui.press("id:assistant-send")?;
        ui.wait_for("id:assistant-preparing")?;
        {
            let guard = gate.entered.0.lock().unwrap();
            let (_guard, wait_res) = gate
                .entered
                .1
                .wait_timeout_while(guard, timeout, |entered| !*entered)
                .unwrap();
            assert!(!wait_res.timed_out());
        }
        ui.type_text(field, "New typed draft")?;
        gate.release();

        ui.wait_for("id:assistant-error")?;
        ui.wait_for("id:assistant-draft-recovery")?;
        ui.wait_for("id:assistant-restore-draft")?;
        assert!(
            !ui.screen()
                .layout("id:assistant-draft-recovery")?
                .unwrap()
                .clipped
        );
        assert_eq!(provider.requests.lock().unwrap().len(), 2);
        assert_eq!(saved_chats.lock().unwrap().len(), saves_after_turn1);
        assert_eq!(ui.screen().input_text(field)?, Some("New typed draft"));

        // Further typing in the new draft clears the banner error while keeping draft recovery available.
        ui.type_text(field, "!")?;
        ui.wait_for_gone("id:assistant-error", timeout)?;
        ui.wait_for("id:assistant-draft-recovery")?;
        assert_eq!(ui.screen().input_text(field)?, Some("New typed draft!"));

        // Restoring previous draft brings back prompt + attachments + failed chip + error, ready to fix & resend.
        ui.press("id:assistant-restore-draft")?;
        ui.wait_for_gone("id:assistant-draft-recovery", timeout)?;
        ui.wait_for("id:assistant-attachment-failed-1")?;
        ui.wait_for("id:assistant-error")?;
        assert_eq!(
            ui.screen().input_text(field)?,
            Some("Old draft before slow fail")
        );
        ui.press("id:assistant-remove-failed")?;
        ui.wait_for_gone("id:assistant-attachment-chip-1", timeout)?;
        ui.wait_for_gone("id:assistant-error", timeout)?;
        ui.press("id:assistant-send")?;
        ui.wait_until("restored draft resend succeeds", timeout, |_| {
            provider.requests.lock().unwrap().len() == 3
        })?;
        ui.wait_until("third completed turn persisted cleanly", timeout, |_| {
            saved_chats
                .lock()
                .unwrap()
                .last()
                .is_some_and(|r| r.exchanges.len() == 3 && r.exchanges.iter().all(|e| e.complete))
        })?;
        {
            let reqs = provider.requests.lock().unwrap();
            assert_eq!(reqs[2].prompt, "Old draft before slow fail");
            assert!(reqs[2].context.tool_result.contains("VALID_FILE_381"));
        }

        *PREFLIGHT_TEST_STATE.lock().unwrap() = None;
        Ok(())
    }

    #[test]
    fn pre_send_attachment_failures_preserve_draft_protect_new_typing_and_avoid_ghost_history_across_themes()
    -> Result<(), String> {
        for appearance in [Appearance::Light, Appearance::Dark] {
            verify_preflight_attachment_recovery(appearance)?;
        }
        Ok(())
    }

    static MCP_GATE_TEST_STATE: std::sync::Mutex<Option<(Appearance, std::path::PathBuf)>> =
        std::sync::Mutex::new(None);

    #[component]
    fn McpPermissionMentionsHarness() -> impl IntoElement {
        let (appearance, root) = MCP_GATE_TEST_STATE.lock().unwrap().clone().unwrap();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        crate::plugins::initialize();
        ai::mentions::seed_file_workspace(
            root.clone(),
            vec![
                (
                    root.join("entry/Valid.ets"),
                    "entry/Valid.ets".into(),
                    "DIRTY_BUFFER_386".into(),
                    true,
                ),
                (
                    root.join("entry/Extra.ets"),
                    "entry/Extra.ets".into(),
                    "EXTRA_386".into(),
                    false,
                ),
            ],
        );
        ai::seed_test_diagnostic(open_deveco_core::Diagnostic {
            file: root.join("entry/Valid.ets"),
            line: 2,
            column: 1,
            severity: open_deveco_core::DiagnosticSeverity::Warning,
            code: Some("check".into()),
            message: "ALLOWED_PROBLEM_386".into(),
            range: None,
        });
        nsh_core::element::set_color_scheme(appearance);
        let _poll = set_interval(Duration::from_millis(10), ai::poll);
        col()
            .size_full()
            .child(
                row()
                    .child(
                        button()
                            .test_id("assistant-test-draft-hide-read")
                            .on_press(|| {
                                crate::store::mcp::edit(|s| {
                                    s.hidden.insert("read_file".into());
                                });
                            })
                            .child(text("draft-hide-read")),
                    )
                    .child(
                        button()
                            .test_id("assistant-test-apply-mcp")
                            .on_press(ai::apply_mcp_draft_for_test)
                            .child(text("apply-mcp")),
                    )
                    .child(
                        button()
                            .test_id("assistant-test-hide-folder")
                            .on_press(|| {
                                crate::store::mcp::edit(|s| {
                                    s.hidden.insert("list_directory_tree".into());
                                });
                                ai::apply_mcp_draft_for_test();
                            })
                            .child(text("apply-hide-folder")),
                    )
                    .child(
                        button()
                            .test_id("assistant-test-restore-mcp")
                            .on_press(|| {
                                crate::store::mcp::edit(|s| {
                                    s.hidden.remove("read_file");
                                    s.hidden.remove("list_directory_tree");
                                });
                                ai::apply_mcp_draft_for_test();
                            })
                            .child(text("restore-mcp")),
                    )
                    .child(text(|| {
                        let read_hidden = ai::mentions::mcp_tool_hidden("read_file");
                        let tree_hidden = ai::mentions::mcp_tool_hidden("list_directory_tree");
                        format!("mcp-hidden:read={read_hidden},tree={tree_hidden}")
                    })),
            )
            .child(panel())
    }

    fn verify_hidden_mcp_tool_mention_gating(appearance: Appearance) -> Result<(), String> {
        let holder = tempfile::tempdir().unwrap();
        let root = holder.path().to_path_buf();
        std::fs::create_dir_all(root.join("entry")).unwrap();
        std::fs::write(root.join("entry/Valid.ets"), "DISK_VALID_386").unwrap();
        std::fs::write(root.join("entry/Extra.ets"), "DISK_EXTRA_386").unwrap();
        *MCP_GATE_TEST_STATE.lock().unwrap() = Some((appearance, root.clone()));

        let gate_slot: std::sync::Arc<std::sync::Mutex<Option<SlowReadGate>>> =
            std::sync::Arc::new(std::sync::Mutex::new(None));
        let _mcp = crate::store::mcp::test_support::install_test_service(std::sync::Arc::new(
            DraftRetryMcpService {
                gate: gate_slot,
                oversized: String::new(),
            },
        ));
        let saved_chats = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let provider = std::sync::Arc::new(CapturingProvider::default());
        let old = crate::services::default_services();
        let _restore = RestoreServices(old.clone());
        crate::services::set_app_services(open_deveco_core::AppServices {
            project: std::sync::Arc::new(RecordingChatProject {
                fallback: old.project.clone(),
                saved_chats: saved_chats.clone(),
            }),
            ai: Some(std::sync::Arc::new(MockAiService {
                provider: provider.clone(),
                settings: open_deveco_core::ai::AiSettings {
                    enabled: true,
                    model: "mock".into(),
                    ..Default::default()
                },
            })),
            ..old
        });

        let mut cfg = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<
            McpPermissionMentionsHarness,
        >());
        cfg.environment.os = nsh_core::platform::Os::MacOs;
        cfg.viewport = nsh_engine::Size::new(px(480.), px(820.));
        let mut ui = nsh_testing::Headless::start(cfg).unwrap();
        let timeout = Duration::from_secs(3);
        let field = "id:assistant-prompt";
        ui.wait_for(field)?;

        // 0. Unapplied Settings draft must NOT prematurely disable @file.
        ui.press("id:assistant-test-draft-hide-read")?;
        ui.type_text(field, "@fi")?;
        ui.wait_for("id:assistant-choices")?;
        ui.wait_for("id:assistant-choice-0 >> text:/@file/")?;
        assert!(ui.screen().enabled("id:assistant-choice-0")?);
        assert_eq!(ui.screen().count("id:assistant-choice-disabled-0")?, 0);
        ui.clear(field)?;

        // 1. Applying `read_file` hidden disables @file across @, @file, fuzzy @<file>, and Add Context.
        ui.press("id:assistant-test-apply-mcp")?;
        ui.type_text(field, "@")?;
        ui.wait_for("id:assistant-choice-disabled-0")?;
        ui.wait_for("id:assistant-choice-0 >> text:/read_file/")?;
        assert!(!ui.screen().enabled("id:assistant-choice-0")?);
        assert!(
            !ui.screen()
                .layout("id:assistant-choice-disabled-0")?
                .unwrap()
                .clipped
        );
        ui.clear(field)?;

        ui.type_text(field, "@file ")?;
        ui.wait_for("id:assistant-choices-permission >> text:/read_file/")?;
        assert!(
            !ui.screen()
                .layout("id:assistant-choices-permission")?
                .unwrap()
                .clipped
        );
        assert!(!ui.screen().enabled("id:assistant-choice-0")?);
        assert_eq!(ui.screen().count("id:assistant-choice-unsaved-0")?, 0);
        ui.press_key("enter")?;
        ui.press_key("tab")?;
        assert_eq!(ui.screen().count("id:assistant-attachment-chip-0")?, 0);
        ui.clear(field)?;

        ui.type_text(field, "@Valid")?;
        ui.wait_for("id:assistant-choices-permission >> text:/read_file/")?;
        assert!(!ui.screen().enabled("id:assistant-choice-0")?);
        ui.press_key("enter")?;
        assert_eq!(ui.screen().count("id:assistant-attachment-chip-0")?, 0);
        ui.clear(field)?;

        ui.press("id:assistant-context")?;
        ui.wait_for("id:assistant-context-menu")?;
        ui.wait_for("id:assistant-context-files-blocked")?;
        ui.wait_for("id:ai.context_files >> text:/read_file/")?;
        assert!(!ui.screen().enabled("id:ai.context_files")?);
        assert!(
            !ui.screen()
                .layout("id:assistant-context-files-blocked")?
                .unwrap()
                .clipped
        );
        ui.press_key("escape")?;
        ui.wait_for_gone("id:assistant-context-menu", timeout)?;

        // Meanwhile @folder (not yet hidden) still attaches normally.
        ui.type_text(field, "@folder entry")?;
        ui.wait_for("id:assistant-choice-0")?;
        assert!(ui.screen().enabled("id:assistant-choice-0")?);
        ui.press_key("enter")?;
        ui.wait_for("@folder entry")?;
        ui.press("id:assistant-attachment-chip-0")?;
        ui.wait_for_gone("id:assistant-attachment-chip-0", timeout)?;

        // 2. Applying `list_directory_tree` hidden disables @folder with explicit tool reason.
        ui.press("id:assistant-test-hide-folder")?;
        ui.type_text(field, "@fo")?;
        ui.wait_for("id:assistant-choice-disabled-0")?;
        ui.wait_for("id:assistant-choice-0 >> text:/list_directory_tree/")?;
        assert!(!ui.screen().enabled("id:assistant-choice-0")?);
        assert!(
            !ui.screen()
                .layout("id:assistant-choice-disabled-0")?
                .unwrap()
                .clipped
        );
        ui.press_key("enter")?;
        assert_eq!(ui.screen().input_text(field)?, Some("@fo"));
        ui.clear(field)?;

        ui.type_text(field, "@folder ")?;
        ui.wait_for("id:assistant-choices-permission >> text:/list_directory_tree/")?;
        assert!(!ui.screen().enabled("id:assistant-choice-0")?);
        ui.press_key("enter")?;
        assert_eq!(ui.screen().count("id:assistant-attachment-chip-0")?, 0);
        ui.clear(field)?;

        // 3. Attach @file (dirty) + @folder + @problems while enabled, then revoke permissions before send.
        ui.press("id:assistant-test-restore-mcp")?;
        ui.type_text(field, "@file Valid")?;
        ui.wait_for("id:assistant-choice-0 >> text:@file entry/Valid.ets")?;
        ui.press_key("enter")?;
        ui.wait_for("@file entry/Valid.ets")?;

        ui.type_text(field, "@folder entry")?;
        ui.wait_for("id:assistant-choice-0 >> text:@folder entry")?;
        ui.press_key("enter")?;
        ui.wait_for("@folder entry")?;

        ui.type_text(field, "@prob")?;
        ui.wait_for("id:assistant-choice-0")?;
        ui.press_key("enter")?;
        ui.wait_for("@problems")?;

        ui.type_text(field, "Check revoked attachments")?;

        // Revoke `read_file`: chip immediately flags permission error and suppresses dirty preview.
        ui.press("id:assistant-test-draft-hide-read")?;
        ui.press("id:assistant-test-apply-mcp")?;
        ui.wait_for("id:assistant-attachment-perm-error-0")?;
        ui.wait_for("id:assistant-attachment-chip-0 >> text:/read_file/")?;
        assert_eq!(ui.screen().count("id:assistant-attachment-inspect-0")?, 0);
        assert!(
            !ui.screen()
                .layout("id:assistant-attachment-perm-error-0")?
                .unwrap()
                .clipped
        );

        ui.press("id:assistant-send")?;
        ui.wait_for("id:assistant-error >> text:/read_file/")?;
        ui.wait_for("id:assistant-remove-failed")?;
        assert!(provider.requests.lock().unwrap().is_empty());
        assert!(saved_chats.lock().unwrap().is_empty());
        assert_eq!(ui.screen().count("id:assistant-transcript")?, 0);
        ui.wait_for("text:mcp-hidden:read=true,tree=false")?;

        ui.press("id:assistant-remove-failed")?;
        ui.wait_for_gone("id:assistant-error", timeout)?;
        assert_eq!(ui.screen().count("@file entry/Valid.ets")?, 0);

        // Revoke `list_directory_tree`: @folder chip flags list_directory_tree; sending fails without LLM call.
        ui.press("id:assistant-test-hide-folder")?;
        ui.wait_for("id:assistant-attachment-perm-error-0")?;
        ui.wait_for("id:assistant-attachment-chip-0 >> text:/list_directory_tree/")?;
        ui.press("id:assistant-send")?;
        ui.wait_for("id:assistant-error >> text:/list_directory_tree/")?;
        assert!(provider.requests.lock().unwrap().is_empty());
        assert!(saved_chats.lock().unwrap().is_empty());
        ui.wait_for("text:mcp-hidden:read=true,tree=true")?;

        // Removing the disallowed @folder chip lets the preserved prompt + allowed @problems resend cleanly.
        ui.press("id:assistant-attachment-chip-0")?;
        ui.wait_for_gone("id:assistant-error", timeout)?;
        assert_eq!(
            ui.screen().input_text(field)?,
            Some("Check revoked attachments")
        );
        ui.press("id:assistant-send")?;
        ui.wait_until("allowed @problems request sent", timeout, |_| {
            provider.requests.lock().unwrap().len() == 1
        })?;
        ui.wait_for("id:assistant-send")?;
        {
            let reqs = provider.requests.lock().unwrap();
            assert_eq!(reqs[0].prompt, "Check revoked attachments");
            assert!(reqs[0].context.tool_result.contains("ALLOWED_PROBLEM_386"));
            assert!(!reqs[0].context.tool_result.contains("DIRTY_BUFFER_386"));
            assert!(!reqs[0].context.tool_result.contains("DISK_VALID_386"));
        }

        // Clean up applied hidden tools before returning.
        ui.press("id:assistant-test-restore-mcp")?;
        ui.wait_for("text:mcp-hidden:read=false,tree=false")?;
        *MCP_GATE_TEST_STATE.lock().unwrap() = None;
        Ok(())
    }

    #[test]
    fn hidden_mcp_tools_gate_file_and_folder_mentions_and_flag_revoked_attachments_across_themes()
    -> Result<(), String> {
        for appearance in [Appearance::Light, Appearance::Dark] {
            verify_hidden_mcp_tool_mention_gating(appearance)?;
        }
        Ok(())
    }

    type LaunchGate = std::sync::Arc<(std::sync::Mutex<bool>, std::sync::Condvar)>;

    struct PluginAssistantState {
        trusted_mcp: std::sync::Mutex<bool>,
        agent_running: std::sync::Mutex<bool>,
        agent_confirm_seen: std::sync::Mutex<bool>,
        agent_launch_calls: std::sync::atomic::AtomicUsize,
        agent_launch_gate: std::sync::Mutex<Option<LaunchGate>>,
        agent_launch_error: std::sync::Mutex<Option<String>>,
        slash_runs: std::sync::Mutex<Vec<(String, Vec<String>)>>,
    }

    impl Default for PluginAssistantState {
        fn default() -> Self {
            Self {
                trusted_mcp: std::sync::Mutex::new(false),
                agent_running: std::sync::Mutex::new(false),
                agent_confirm_seen: std::sync::Mutex::new(false),
                agent_launch_calls: std::sync::atomic::AtomicUsize::new(0),
                agent_launch_gate: std::sync::Mutex::new(None),
                agent_launch_error: std::sync::Mutex::new(None),
                slash_runs: std::sync::Mutex::new(Vec::new()),
            }
        }
    }

    struct PluginUiAiService {
        provider: std::sync::Arc<CapturingProvider>,
        state: std::sync::Arc<PluginAssistantState>,
    }

    impl open_deveco_core::ai::AiService for PluginUiAiService {
        fn provider(
            &self,
        ) -> open_deveco_core::CoreResult<std::sync::Arc<dyn open_deveco_core::ai::AiProvider>>
        {
            Ok(self.provider.clone())
        }
        fn configure(
            &self,
            _: open_deveco_core::ai::AiSettings,
            _: String,
        ) -> open_deveco_core::CoreResult<()> {
            Ok(())
        }
        fn settings(&self) -> open_deveco_core::ai::AiSettings {
            let trusted = *self.state.trusted_mcp.lock().unwrap();
            open_deveco_core::ai::AiSettings {
                enabled: true,
                model: "mock".into(),
                trusted_plugin_mcp: if trusted {
                    vec![open_deveco_core::PluginContextServerTrust {
                        plugin_id: "zed.demo".into(),
                        server_name: "ctx-mcp".into(),
                        trusted: true,
                    }]
                } else {
                    Vec::new()
                },
                ..Default::default()
            }
        }
        fn plugin_context_servers(&self) -> Vec<open_deveco_core::PluginContextServerState> {
            let trusted = *self.state.trusted_mcp.lock().unwrap();
            vec![open_deveco_core::PluginContextServerState {
                plugin_id: "zed.demo".into(),
                server_name: "ctx-mcp".into(),
                pool_key: "zed_zed.demo_ctx-mcp_0001".into(),
                installation_instructions: "Install MCP bin".into(),
                settings_schema: "{}".into(),
                default_settings: "{}".into(),
                trusted,
                connected: trusted,
            }]
        }
        fn set_plugin_context_server_trusted(
            &self,
            _plugin_id: &str,
            _server_name: &str,
            trusted: bool,
        ) -> open_deveco_core::CoreResult<()> {
            *self.state.trusted_mcp.lock().unwrap() = trusted;
            Ok(())
        }
        fn plugin_slash_commands(&self) -> Vec<open_deveco_core::PluginSlashCommandSpec> {
            vec![open_deveco_core::PluginSlashCommandSpec {
                plugin_id: "zed.demo".into(),
                name: "review".into(),
                description: "Review changes".into(),
                tooltip_text: "Review plugin diff".into(),
                requires_argument: true,
            }]
        }
        fn complete_plugin_slash_command(
            &self,
            _plugin_id: &str,
            _command_name: &str,
            _args: &[String],
        ) -> open_deveco_core::CoreResult<Vec<open_deveco_core::PluginSlashCommandCompletion>>
        {
            Ok(vec![open_deveco_core::PluginSlashCommandCompletion {
                label: "src/main.ets".into(),
                new_text: "src/main.ets".into(),
                run_command: false,
            }])
        }
        fn run_plugin_slash_command(
            &self,
            _plugin_id: &str,
            command_name: &str,
            args: &[String],
            _workspace_root: Option<&std::path::Path>,
        ) -> open_deveco_core::CoreResult<open_deveco_core::PluginSlashCommandOutput> {
            self.state
                .slash_runs
                .lock()
                .unwrap()
                .push((command_name.to_owned(), args.to_vec()));
            let text = "HeaderLine\nDetailsBody".to_owned();
            Ok(open_deveco_core::PluginSlashCommandOutput {
                text,
                sections: vec![open_deveco_core::PluginSlashCommandSection {
                    start: 0,
                    end: 10,
                    label: "Overview".into(),
                }],
            })
        }
        fn plugin_indexed_docs_providers(
            &self,
        ) -> Vec<open_deveco_core::PluginIndexedDocsProviderSpec> {
            vec![open_deveco_core::PluginIndexedDocsProviderSpec {
                plugin_id: "zed.demo".into(),
                provider_name: "ark-docs".into(),
            }]
        }
        fn suggest_plugin_docs_packages(
            &self,
            _plugin_id: &str,
            _provider_name: &str,
        ) -> open_deveco_core::CoreResult<Vec<String>> {
            Ok(vec!["arkui-kit".into()])
        }
        fn index_plugin_docs(
            &self,
            _plugin_id: &str,
            _provider_name: &str,
            package_name: &str,
        ) -> open_deveco_core::CoreResult<std::collections::BTreeMap<String, String>> {
            Ok(std::collections::BTreeMap::from([(
                format!("{package_name}::Column"),
                "Indexed container doc".into(),
            )]))
        }
        fn plugin_agent_server_statuses(&self) -> Vec<open_deveco_core::PluginAgentServerStatus> {
            let running = *self.state.agent_running.lock().unwrap();
            vec![open_deveco_core::PluginAgentServerStatus {
                plugin_id: "zed.demo".into(),
                server_id: "mock-agent".into(),
                display_name: "Mock External Agent".into(),
                running,
                installed: false,
                target_supported: true,
                detail: "darwin-aarch64".into(),
            }]
        }
        fn launch_plugin_agent_server(
            &self,
            _plugin_id: &str,
            _server_id: &str,
            trusted_confirm: bool,
            _allow_download: bool,
            _workspace_root: Option<&std::path::Path>,
        ) -> open_deveco_core::CoreResult<open_deveco_core::PluginAgentServerStatus> {
            self.state
                .agent_launch_calls
                .fetch_add(1, std::sync::atomic::Ordering::AcqRel);
            if !trusted_confirm {
                return Err(open_deveco_core::CoreError::InvalidInput(
                    "Confirmation required".into(),
                ));
            }
            if let Some(gate) = self.state.agent_launch_gate.lock().unwrap().clone() {
                let (mu, cv) = &*gate;
                let guard = mu.lock().unwrap();
                let _unused = cv.wait_while(guard, |released| !*released).unwrap();
            }
            if let Some(err) = self.state.agent_launch_error.lock().unwrap().clone() {
                return Err(open_deveco_core::CoreError::ProcessFailed(err));
            }
            *self.state.agent_confirm_seen.lock().unwrap() = true;
            *self.state.agent_running.lock().unwrap() = true;
            Ok(open_deveco_core::PluginAgentServerStatus {
                plugin_id: "zed.demo".into(),
                server_id: "mock-agent".into(),
                display_name: "Mock External Agent".into(),
                running: true,
                installed: true,
                target_supported: true,
                detail: "mock-agent-bin".into(),
            })
        }
        fn stop_plugin_agent_server(
            &self,
            _plugin_id: &str,
            _server_id: &str,
        ) -> open_deveco_core::CoreResult<()> {
            *self.state.agent_running.lock().unwrap() = false;
            Ok(())
        }
    }

    static PLUGIN_ZED_APPEARANCE: std::sync::Mutex<Appearance> =
        std::sync::Mutex::new(Appearance::Light);

    #[component]
    fn PluginZedAssistantHarness() -> impl IntoElement {
        let appearance = *PLUGIN_ZED_APPEARANCE.lock().unwrap();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        crate::plugins::initialize();
        nsh_core::element::set_color_scheme(appearance);
        let _poll = set_interval(Duration::from_millis(10), ai::poll);
        col().size_full().child(panel())
    }

    #[test]
    fn zed_slash_docs_context_servers_and_agent_servers_work_end_to_end_across_themes()
    -> Result<(), String> {
        for appearance in [Appearance::Light, Appearance::Dark] {
            *PLUGIN_ZED_APPEARANCE.lock().unwrap() = appearance;
            let state = std::sync::Arc::new(PluginAssistantState::default());
            let provider = std::sync::Arc::new(CapturingProvider::default());
            let old = crate::services::default_services();
            let _restore = RestoreServices(old.clone());
            crate::services::set_app_services(open_deveco_core::AppServices {
                ai: Some(std::sync::Arc::new(PluginUiAiService {
                    provider: provider.clone(),
                    state: state.clone(),
                })),
                ..old
            });

            let mut cfg = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<
                PluginZedAssistantHarness,
            >());
            cfg.environment.os = nsh_core::platform::Os::MacOs;
            cfg.viewport = nsh_engine::Size::new(px(520.), px(840.));
            let mut ui = nsh_testing::Headless::start(cfg).unwrap();
            let timeout = Duration::from_secs(3);
            let field = "id:assistant-prompt";
            ui.wait_for(field)?;

            // 1. Plugin slash command completion -> argument completion -> structured section rendering.
            ui.type_text(field, "/rev")?;
            ui.wait_for("id:assistant-choice-0 >> text:/\\/review/")?;
            ui.press_key("enter")?;
            ui.wait_for("id:assistant-choice-0 >> text:src/main.ets")?;
            ui.press_key("tab")?;
            ui.wait_until("prompt updated with arg", timeout, |s| {
                s.input_text(field).ok().flatten() == Some("/review src/main.ets")
            })?;
            ui.press("id:assistant-send")?;
            ui.wait_for("id:assistant-slash-sections-0 >> text:/Overview/")?;
            ui.wait_for("text:/DetailsBody/")?;
            assert_eq!(
                *state.slash_runs.lock().unwrap(),
                vec![("review".to_owned(), vec!["src/main.ets".to_owned()])]
            );
            assert!(provider.requests.lock().unwrap().is_empty());

            // 2. Indexed docs suggestions attach via @docs.
            ui.type_text(field, "@docs ark")?;
            ui.wait_for("id:assistant-choice-0 >> text:/arkui-kit/")?;
            ui.press_key("enter")?;
            ui.wait_for("id:assistant-attachment-chip-0 >> text:/arkui-kit/")?;
            ui.clear(field)?;

            // 3. MCP Context Server trust toggle gates List tools cleanly.
            ui.press("id:assistant-nav-mcp")?;
            ui.wait_for("Install MCP bin")?;
            ui.wait_for("Trust required")?;
            assert!(!ui.screen().enabled("List tools")?);
            ui.press("id:assistant-plugin-mcp-trust-zed.demo-ctx-mcp")?;
            ui.wait_for("Revoke Trust")?;
            assert!(ui.screen().enabled("List tools")?);
            ui.press("id:assistant-plugin-mcp-trust-zed.demo-ctx-mcp")?;
            ui.wait_for("Trust required")?;
            assert!(!ui.screen().enabled("List tools")?);

            // 4. External Agent Servers require explicit trust confirmation and launch/stop off the UI thread.
            ui.press("id:assistant-nav-agent")?;
            ui.wait_for("Mock External Agent")?;
            assert!(
                !ui.screen()
                    .enabled("id:assistant-agent-launch-mock-agent")?
            );
            assert!(!ui.screen().enabled("id:assistant-agent-stop-mock-agent")?);
            ui.press("id:assistant-agent-trust-mock-agent")?;
            assert!(
                ui.screen()
                    .enabled("id:assistant-agent-launch-mock-agent")?
            );
            ui.press("id:assistant-agent-launch-mock-agent")?;
            ui.wait_until("agent running", timeout, |s| {
                s.enabled("id:assistant-agent-stop-mock-agent")
                    .unwrap_or(false)
            })?;
            assert!(*state.agent_confirm_seen.lock().unwrap());
            assert!(
                !ui.screen()
                    .enabled("id:assistant-agent-launch-mock-agent")?
            );
            ui.press("id:assistant-agent-stop-mock-agent")?;
            ui.wait_until("agent stopped", timeout, |s| {
                !s.enabled("id:assistant-agent-stop-mock-agent")
                    .unwrap_or(true)
            })?;
        }
        Ok(())
    }

    #[test]
    fn agent_server_launch_runs_off_ui_thread_and_guards_duplicate_clicks() -> Result<(), String> {
        *PLUGIN_ZED_APPEARANCE.lock().unwrap() = Appearance::Light;
        let state = std::sync::Arc::new(PluginAssistantState::default());
        let gate = std::sync::Arc::new((std::sync::Mutex::new(false), std::sync::Condvar::new()));
        *state.agent_launch_gate.lock().unwrap() = Some(gate.clone());
        let provider = std::sync::Arc::new(CapturingProvider::default());
        let old = crate::services::default_services();
        let _restore = RestoreServices(old.clone());
        crate::services::set_app_services(open_deveco_core::AppServices {
            ai: Some(std::sync::Arc::new(PluginUiAiService {
                provider,
                state: state.clone(),
            })),
            ..old
        });

        let mut cfg = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<
            PluginZedAssistantHarness,
        >());
        cfg.environment.os = nsh_core::platform::Os::MacOs;
        cfg.viewport = nsh_engine::Size::new(px(520.), px(840.));
        let mut ui = nsh_testing::Headless::start(cfg).unwrap();
        let timeout = Duration::from_secs(3);

        ui.wait_for("id:assistant-nav-agent")?;
        ui.press("id:assistant-nav-agent")?;
        ui.wait_for("Mock External Agent")?;
        ui.press("id:assistant-agent-trust-mock-agent")?;
        assert!(
            ui.screen()
                .enabled("id:assistant-agent-launch-mock-agent")?
        );

        // Clicking Launch dispatches onto background task without freezing UI and disables duplicate clicks.
        ui.press("id:assistant-agent-launch-mock-agent")?;
        ui.wait_until(
            "launch call started and in-flight guard active",
            timeout,
            |s| {
                state
                    .agent_launch_calls
                    .load(std::sync::atomic::Ordering::Acquire)
                    == 1
                    && !s
                        .enabled("id:assistant-agent-launch-mock-agent")
                        .unwrap_or(true)
            },
        )?;
        assert!(!ui.screen().enabled("id:assistant-agent-stop-mock-agent")?);

        // While background download/launch is still blocked, UI remains interactive (page switching works).
        ui.press("id:assistant-nav-mcp")?;
        ui.wait_for("Install MCP bin")?;
        ui.press("id:assistant-nav-agent")?;
        ui.wait_until(
            "in-flight guard persists across page switch",
            timeout,
            |s| {
                !s.enabled("id:assistant-agent-launch-mock-agent")
                    .unwrap_or(true)
            },
        )?;
        assert_eq!(
            state
                .agent_launch_calls
                .load(std::sync::atomic::Ordering::Acquire),
            1
        );

        // First test failure path: release barrier with error -> error surfaces & Launch re-enables.
        *state.agent_launch_error.lock().unwrap() = Some("Network download failed".into());
        {
            let (mu, cv) = &*gate;
            *mu.lock().unwrap() = true;
            cv.notify_all();
        }
        ui.wait_for("id:assistant-agent-error")?;
        ui.wait_for("text:/Network download failed/")?;
        ui.wait_until("launch re-enabled after failure", timeout, |s| {
            s.enabled("id:assistant-agent-launch-mock-agent")
                .unwrap_or(false)
        })?;
        Ok(())
    }
}
