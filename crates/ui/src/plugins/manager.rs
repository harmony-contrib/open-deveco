use nsh_base::{button, theme};
use nsh_core::{LineHeight, desktop::WindowKind, prelude::*};
use open_deveco_core::plugin::Action;
use serde_json::Value;

use crate::{
    controls::{lucide_icon, secondary_button, text_field},
    i18n::{tr, tr_string},
    icons::Lucide,
    store,
    windows::{tool_window, window_title_bar},
};

use super::{
    commands::{palette_actions, run_from_palette, run_from_panel},
    controller::{Page, show, ui_state},
    form::Form,
};

pub(super) fn heading(label: impl IntoReactive<SharedString>) -> impl IntoElement {
    text(label)
        .min_w(px(0.0))
        .truncate()
        .text_size(px(14.0))
        .line_height(LineHeight::Normal)
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(|| theme().foreground)
}

pub(super) fn note(label: impl IntoReactive<SharedString>) -> impl IntoElement {
    text(label)
        .min_w(px(0.0))
        .text_size(px(12.5))
        .line_height(LineHeight::Normal)
        .text_color(|| theme().muted_foreground)
}

fn matches(query: &str) -> Vec<Action> {
    let query = query.trim().to_lowercase();
    let locale = store::ui_language().tag();
    palette_actions()
        .into_iter()
        .filter(|a| {
            ui_state().with(|s| match &s.page {
                Some(Page::Picker {
                    provider, commands, ..
                }) => a.command.plugin_id == *provider && commands.contains(&a.command.id),
                _ => true,
            })
        })
        .filter(|a| {
            a.command
                .localized_title(locale)
                .to_lowercase()
                .contains(&query)
                || a.command.id.to_lowercase().contains(&query)
        })
        .collect()
}

fn palette(picker: Option<(&str, &str)>) -> impl IntoElement {
    let query = signal(String::new());
    let mut body = view().w_full().min_w(px(0.0)).p_2().flex_col().gap_1();
    if let Some((provider, title)) = picker {
        body = body
            .child(note(SharedString::from(provider.to_owned())))
            .child(heading(SharedString::from(title.to_owned())));
    }
    body.child(
        text_field()
            .w_full()
            .auto_focus(true)
            .placeholder(tr_string("plugins.query"))
            .value(move || query.get())
            .on_change(move |next: &str| query.set(next.to_owned()))
            .on_submit(move |value: &str| {
                if let Some(first) = matches(value).iter().find(|a| a.enabled) {
                    run_from_palette(&first.command.id);
                }
            }),
    )
    .child(dynamic(move || {
        let actions = matches(&query.get());
        if actions.is_empty() {
            return vec![note(tr("plugins.no_matches")).into_element()];
        }
        let locale = store::ui_language().tag();
        actions
            .into_iter()
            .map(|action| {
                let label = action.command.localized_title(locale).to_owned();
                let shortcut = action.command.keybinding;
                let id = action.command.id;
                button()
                    .w_full()
                    .px_2()
                    .py_1()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .rounded(px(4.))
                    .disabled(!action.enabled)
                    .opacity(if action.enabled { 1.0 } else { 0.5 })
                    .hover(|s| s.bg(|| theme().accent))
                    .on_press(move || run_from_palette(&id))
                    .child(lucide_icon(Lucide::Play, 14.0, || color(theme().ring)))
                    .child(heading(SharedString::from(label)))
                    .child(note(SharedString::from(action.command.plugin_id)))
                    .child(view().flex_1())
                    .child(note(SharedString::from(shortcut)))
                    .into_element()
            })
            .collect::<Vec<_>>()
    }))
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum PanelHost {
    Window,
    Tab(usize),
    Editor,
}

/// Declarative panel with same-plugin command buttons. Bound the number and length of untrusted
/// strings; no HTML, external links or raw NSH nodes cross the boundary.
pub(super) fn panel(
    provider: &str,
    id: &str,
    content: &Value,
    host: PanelHost,
) -> impl IntoElement {
    let field = |value: &Value| {
        SharedString::from(
            value
                .as_str()
                .unwrap_or_default()
                .chars()
                .take(4096)
                .collect::<String>(),
        )
    };
    let mut body = view()
        .w_full()
        .min_w(px(0.0))
        .p_5()
        .flex_col()
        .gap_3()
        .child(note(SharedString::from(provider.to_owned())));
    if !matches!(host, PanelHost::Tab(_)) {
        body = body.child(heading(field(&content["title"])));
    }
    if content["text"].is_string() {
        body = body.child(note(field(&content["text"])));
    }
    if let Some(rows) = content["rows"].as_array() {
        for row in rows.iter().take(128) {
            body = body.child(
                view()
                    .w_full()
                    .py_2()
                    .border_t_1()
                    .border_color(|| theme().border)
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .child(note(field(&row["label"])))
                    .child(heading(field(&row["value"]))),
            );
        }
    }
    let Some(form) = Form::panel(content) else {
        return body.child(note(tr("plugins.invalid_form")));
    };
    let running: fn() -> bool = match host {
        PanelHost::Window | PanelHost::Tab(_) => || ui_state().with(|s| s.running),
        PanelHost::Editor => super::custom_editor::running,
    };
    if content["fields"]
        .as_array()
        .is_some_and(|fields| !fields.is_empty())
    {
        for input in form.render(id, running) {
            body = body.child(input);
        }
        body = body.child(note(tr("plugins.private_form")));
    }
    if let Some(ids) = content["actions"].as_array() {
        // Keep input signals mounted while editor context or command availability changes.
        let provider = provider.to_owned();
        let ids: Vec<String> = ids
            .iter()
            .take(16)
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect();
        body = body.child(dynamic(move || {
            let allowed = match host {
                PanelHost::Window | PanelHost::Tab(_) => palette_actions(),
                PanelHost::Editor => super::custom_editor::actions(),
            };
            let mut actions = view().flex_row().flex_wrap().gap_2();
            let locale = store::ui_language().tag();
            for id in &ids {
                if let Some(action) = allowed
                    .iter()
                    .find(|a| a.command.plugin_id == provider && a.command.id == *id)
                {
                    let id = id.to_owned();
                    let title =
                        SharedString::from(action.command.localized_title(locale).to_owned());
                    let enabled = action.enabled;
                    let submit = form.clone();
                    let validate = form.clone();
                    actions = actions.child(
                        secondary_button(title, move || {
                            if let Some(values) = submit.values() {
                                match host {
                                    PanelHost::Window => run_from_panel(&id, values, None),
                                    PanelHost::Tab(index) => {
                                        run_from_panel(&id, values, Some(index))
                                    }
                                    PanelHost::Editor => super::custom_editor::submit(&id, values),
                                }
                            }
                        })
                        .disabled(move || !enabled || running() || validate.values().is_none()),
                    );
                }
            }
            actions.into_element()
        }));
    }
    if host == PanelHost::Editor {
        return body;
    }
    body.child(when(running, || note(tr("plugins.running"))))
        .child(dynamic(|| {
            ui_state().with(|s| {
                s.panel_error
                    .iter()
                    .map(|msg| {
                        text(SharedString::from(msg.clone()))
                            .text_size(px(12.5))
                            .text_color(|| theme().destructive)
                            .into_element()
                    })
                    .collect::<Vec<_>>()
            })
        }))
}

/// Keep each form mounted while switching tabs. An inactive tab cannot
/// submit its draft or claim an action belonging to another tab.
fn tool_panel(provider: &str, id: &str, content: &Value) -> AnyElement {
    let Some(raw) = content.get("tabs") else {
        return panel(provider, id, content, PanelHost::Window).into_element();
    };
    let mut seen = std::collections::BTreeSet::new();
    let Some(tabs) = raw.as_array().filter(|tabs| {
        (1..=8).contains(&tabs.len())
            && tabs.iter().all(|tab| {
                tab["id"].as_str().is_some_and(|id| {
                    id.len() <= 128
                        && id.split('.').all(|part| {
                            !part.is_empty()
                                && part
                                    .bytes()
                                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
                        })
                        && seen.insert(id.to_owned())
                }) && tab["title"].as_str().is_some_and(|s| !s.trim().is_empty())
            })
    }) else {
        return note(tr("plugins.invalid_form")).into_element();
    };
    let mut bar = view()
        .w_full()
        .p_3()
        .flex_row()
        .flex_wrap()
        .gap_2()
        .border_b_1()
        .border_color(|| theme().border);
    let mut forms = view().w_full().flex_col();
    for (index, tab) in tabs.iter().enumerate() {
        let title = SharedString::from(
            tab["title"]
                .as_str()
                .unwrap_or_default()
                .chars()
                .take(80)
                .collect::<String>(),
        );
        let active = move || ui_state().with(|s| s.active_tab == index);
        bar = bar.child(crate::controls::scope_chip(title, active, move || {
            ui_state().update(|s| {
                if !s.running {
                    s.active_tab = index;
                    s.panel_error = None;
                }
            });
        }));
        let form_id = format!("{id}-{}", tab["id"].as_str().unwrap_or_default());
        forms = forms.child(
            view()
                .w_full()
                .style_when(move || !active(), |s| s.hidden())
                .child(panel(provider, &form_id, tab, PanelHost::Tab(index))),
        );
    }
    view()
        .w_full()
        .flex_col()
        .child(bar)
        .child(forms)
        .into_element()
}

fn title_key() -> &'static str {
    ui_state().with(|w| match &w.page {
        Some(Page::Palette) => "workbench.commands",
        Some(Page::Everywhere) => "workbench.everywhere",
        Some(Page::Picker { .. }) | None => "plugins.commands",
        Some(Page::Panel { .. }) => "plugins.output",
    })
}

fn content() -> impl IntoElement {
    crate::modals::dismiss_on_escape(|| show(None));
    let page = computed(|| ui_state().with(|w| w.page.clone()));
    view()
        .w_full()
        .h_full()
        .flex_1()
        .min_w(px(0.0))
        .min_h(px(0.0))
        .flex_col()
        .overflow_hidden()
        .bg(|| theme().background)
        .text_color(|| theme().foreground)
        .child(window_title_bar(
            if matches!(page.get(), Some(Page::Palette | Page::Everywhere)) {
                Lucide::Search
            } else {
                Lucide::Puzzle
            },
            || SharedString::from(nsh_core::t!(title_key())),
            None,
        ))
        .child(dynamic(move || {
            page.with(|page| match page {
                Some(Page::Palette) => super::search::palette(false).into_element(),
                Some(Page::Everywhere) => super::search::palette(true).into_element(),
                Some(Page::Picker {
                    provider, title, ..
                }) => scroll()
                    .flex_1()
                    .min_h(px(0.))
                    .w_full()
                    .child(palette(Some((provider, title))))
                    .into_element(),
                Some(Page::Panel {
                    provider,
                    id,
                    content,
                }) => scroll()
                    .flex_1()
                    .min_h(px(0.))
                    .w_full()
                    .child(tool_panel(provider, id, content))
                    .into_element(),
                None => view().into_element(),
            })
        }))
        .child(when(
            move || !matches!(page.get(), Some(Page::Everywhere)),
            || {
                view()
                    .w_full()
                    .px_4()
                    .py_2p5()
                    .bg(|| theme().sidebar)
                    .border_t_1()
                    .border_color(|| theme().border)
                    .flex_row()
                    .items_center()
                    .justify_end()
                    .child(secondary_button(tr("plugins.done"), || show(None)).min_w(px(72.)))
            },
        ))
}

pub(crate) fn dialog_open() -> bool {
    ui_state().with(|w| w.page.is_some())
}

pub(crate) fn plugin_window() -> impl IntoElement {
    tool_window(
        "open-deveco-plugins",
        WindowKind::Dialog,
        (660.0, 580.0),
        || nsh_core::t!(title_key()),
        dialog_open,
        |open| {
            if !open {
                show(None);
            }
        },
        content,
    )
}
