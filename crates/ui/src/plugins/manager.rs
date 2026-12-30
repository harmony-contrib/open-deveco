use nsh_base::theme;
use nsh_core::{LineHeight, desktop::WindowKind, prelude::*};
use serde_json::Value;

use crate::{
    controls::{button, lucide_icon, primary_button, secondary_button, text_field},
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

#[derive(Clone, PartialEq)]
struct Choice {
    id: String,
    label: String,
    enabled: bool,
}

fn mark_panel_dirty() {
    ui_state().update(|state| state.panel_dirty = true);
}

#[derive(Clone, Default)]
struct PanelCloseOrigin(Option<crate::controls::viewport::InputFocus>);

fn panel_close_origin() -> Signal<PanelCloseOrigin> {
    crate::projects::local()
}

pub(super) fn request_close_panel() {
    let panel = ui_state().with_untracked(|s| {
        s.page
            .as_ref()
            .is_some_and(|page| matches!(page, Page::Panel { .. }))
    });
    if panel && ui_state().with_untracked(|s| s.panel_dirty) {
        let origin = crate::controls::viewport::InputFocus::capture();
        panel_close_origin().set(PanelCloseOrigin(Some(origin)));
        ui_state().update(|state| state.panel_close_confirm = true);
    } else {
        show(None);
    }
}

fn cancel_panel_close() {
    let origin = panel_close_origin().with_untracked(|origin| origin.0);
    panel_close_origin().set(Default::default());
    ui_state().update(|state| state.panel_close_confirm = false);
    if let Some(origin) = origin {
        crate::projects::after_render(move || origin.restore());
    }
}

fn confirm_close_panel() {
    panel_close_origin().set(Default::default());
    ui_state().update(|state| {
        state.panel_close_confirm = false;
        state.panel_dirty = false;
    });
    show(None);
}

fn choices(query: &str) -> Vec<Choice> {
    let query = query.trim().to_lowercase();
    let locale = store::ui_language().tag();
    ui_state().with(|s| {
        let Some(Page::Picker {
            provider, commands, ..
        }) = &s.page
        else {
            return vec![];
        };
        palette_actions()
            .into_iter()
            .filter(|a| a.command.plugin_id == *provider && commands.contains(&a.command.id))
            .filter_map(|a| {
                let label = a.command.localized_title(locale).to_owned();
                (label.to_lowercase().contains(&query)
                    || a.command.id.to_lowercase().contains(&query))
                .then_some(Choice {
                    label,
                    id: a.command.id,
                    enabled: a.enabled,
                })
            })
            .collect()
    })
}

fn picker(provider: &str, title: &str) -> impl IntoElement {
    use super::search::{ROW_HEIGHT, visible_offset};
    use crate::controls::item_background;
    use nsh_core::keymap::{OverFocused, When};

    let query = signal(String::new());
    let rows = computed(move || choices(&query.get()));
    let shortcuts = computed(super::commands::shortcut_labels);
    let selected = signal(None::<usize>);
    let list = element_ref();
    let offset = signal(0.);
    let height = signal(0.);
    let reveal = move |index| {
        let top = visible_offset(index, offset.get_untracked(), height.get_untracked());
        if top != offset.get_untracked() {
            offset.set(top);
            list.scroll_to(nsh_core::geometry::point(px(0.), px(top)), false);
        }
    };
    effect(move || {
        let first = rows.with(|items| items.iter().position(|row| row.enabled));
        selected.set(first);
        reveal(first.unwrap_or_default());
    });
    for (key, back) in [("up", true), ("down", false)] {
        nsh_core::element::on_key_with(
            key,
            nsh_core::element::KeyOptions {
                when: When::Always,
                over_focused: OverFocused::Always,
                repeat: true,
                ..Default::default()
            },
            move |_| {
                let Some(index) = selected.get_untracked() else {
                    return;
                };
                let next = rows.with(|items| {
                    let n = items.len();
                    (1..=n)
                        .map(|step| (index + if back { n - step } else { step }) % n)
                        .find(|&i| items[i].enabled)
                });
                if let Some(i) = next {
                    selected.set(Some(i));
                    reveal(i);
                }
            },
        );
    }
    view()
        .w_full()
        .min_w(px(0.))
        .flex_1()
        .min_h(px(0.))
        .p_2()
        .flex_col()
        .gap_1()
        .child(note(SharedString::from(provider.to_owned())))
        .child(heading(SharedString::from(title.to_owned())))
        .child(
            text_field()
                .test_id("plugin-picker-query")
                .w_full()
                .auto_focus(true)
                .label(tr("plugins.query"))
                .placeholder(tr_string("plugins.query"))
                .value(move || query.get())
                .on_change(move |next: &str| query.set(next.to_owned()))
                .on_submit(move |_: &str| {
                    if let Some(row) = rows.with(|items| items.get(selected.get()?).cloned())
                        && row.enabled
                    {
                        run_from_palette(&row.id);
                    }
                }),
        )
        .child(
            scroll()
                .element_ref(&list)
                .w_full()
                .flex_1()
                .min_h(px(0.))
                .on_layout(move |b: &Bounds<Points>| height.set(b.size.height.0))
                .on_scroll(move |e: &nsh_core::element::ScrollEvent| offset.set(e.offset.y.0))
                .child(dynamic(move || {
                    let entries = rows.get();
                    if entries.is_empty() {
                        return vec![note(tr("plugins.no_matches")).into_element()];
                    }
                    entries
                        .into_iter()
                        .enumerate()
                        .map(|(index, row)| {
                            let active = move || selected.get() == Some(index);
                            let tint = move || {
                                if active() {
                                    theme().sidebar_primary_foreground
                                } else {
                                    theme().foreground
                                }
                            };
                            let shortcut =
                                shortcuts.with(|s| s.get(&row.id).cloned().unwrap_or_default());
                            button()
                                .test_id(&format!("plugin-picker-row-{index}"))
                                .w_full()
                                .h(px(ROW_HEIGHT))
                                .flex_shrink_0()
                                .px_2()
                                .flex_row()
                                .items_center()
                                .gap_2()
                                .rounded(px(4.))
                                .selected(active)
                                .disabled(!row.enabled)
                                .opacity(if row.enabled { 1. } else { 0.5 })
                                .bg(move || item_background(active(), false))
                                .hover(move |s| s.bg(move || item_background(active(), true)))
                                .on_press(move || run_from_palette(&row.id))
                                .child(lucide_icon(Lucide::Play, 14., move || color(tint())))
                                .child(
                                    text(row.label)
                                        .flex_1()
                                        .min_w(px(0.))
                                        .truncate()
                                        .text_size(px(13.))
                                        .text_color(tint),
                                )
                                .child(text(shortcut).text_size(px(12.)).text_color(tint))
                                .into_element()
                        })
                        .collect::<Vec<_>>()
                })),
        )
}

#[derive(Clone, PartialEq)]
pub(super) enum PanelHost {
    Window,
    Tab(usize),
    Editor,
    Docked {
        window_id: String,
        tab_id: Option<String>,
    },
}

#[derive(Clone, Default)]
struct PanelForms(std::rc::Rc<std::cell::RefCell<std::collections::HashMap<String, Form>>>);

fn cached_panel_form(
    content: &Value,
    provider: &str,
    id: &str,
    key: Option<&str>,
    dirty: Option<std::rc::Rc<dyn Fn()>>,
) -> Option<Form> {
    let Some(key) = key else {
        return Form::panel(content, dirty);
    };
    let key = format!("{provider}:{id}:{key}");
    let cache = crate::projects::local::<PanelForms>();
    if let Some(form) = cache.with_untracked(|cache| cache.0.borrow().get(&key).cloned()) {
        return Some(form);
    }
    let form = super::app_owner().run(|| Form::panel(content, dirty))?;
    cache.update(|cache| {
        cache.0.borrow_mut().insert(key, form.clone());
    });
    Some(form)
}

/// Declarative panel with same-plugin command buttons. Bound the number and length of untrusted
/// strings; no HTML, external links or raw NSH nodes cross the boundary.
pub(super) fn panel(
    provider: &str,
    id: &str,
    content: &Value,
    host: PanelHost,
    form_key: Option<&str>,
) -> impl IntoElement {
    if let Some(v2) = super::v2::try_render(provider, content, host.clone()) {
        return view().w_full().min_w(px(0.0)).flex_col().child(v2);
    }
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
    if !matches!(host, PanelHost::Tab(_) | PanelHost::Docked { .. }) {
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
    let dirty: Option<std::rc::Rc<dyn Fn()>> = match &host {
        PanelHost::Window | PanelHost::Tab(_) => Some(std::rc::Rc::new(mark_panel_dirty)),
        PanelHost::Docked { window_id, .. } => {
            let wid = window_id.clone();
            Some(std::rc::Rc::new(move || {
                super::dock_tools::mark_dirty(&wid)
            }))
        }
        PanelHost::Editor => None,
    };
    let form_key_owned = form_key;
    let Some(form) = cached_panel_form(content, provider, id, form_key_owned, dirty) else {
        return body.child(note(tr("plugins.invalid_form")));
    };
    let running: fn() -> bool = match host {
        PanelHost::Window | PanelHost::Tab(_) => || ui_state().with(|s| s.running),
        PanelHost::Editor => super::custom_editor::running,
        PanelHost::Docked { .. } => || false,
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
        let dynamic_host = host.clone();
        body = body.child(dynamic(move || {
            let allowed = match &dynamic_host {
                PanelHost::Window | PanelHost::Tab(_) | PanelHost::Docked { .. } => {
                    palette_actions()
                }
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
                    let host_action = dynamic_host.clone();
                    let provider_action = provider.clone();
                    actions = actions.child(
                        secondary_button(title, move || {
                            if let Some(values) = submit.values() {
                                match &host_action {
                                    PanelHost::Window => run_from_panel(&id, values, None),
                                    PanelHost::Tab(index) => {
                                        run_from_panel(&id, values, Some(*index))
                                    }
                                    PanelHost::Editor => super::custom_editor::submit(&id, values),
                                    PanelHost::Docked { window_id, tab_id } => {
                                        super::dock_tools::submit_docked_form(
                                            &provider_action,
                                            window_id,
                                            tab_id.as_deref(),
                                            &id,
                                            values,
                                        );
                                    }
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
    if matches!(host, PanelHost::Editor | PanelHost::Docked { .. }) {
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
        return panel(provider, id, content, PanelHost::Window, None).into_element();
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
                .child(panel(
                    provider,
                    &form_id,
                    tab,
                    PanelHost::Tab(index),
                    Some(&form_id),
                )),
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
        Some(Page::Everywhere { .. }) => "workbench.everywhere",
        Some(Page::Picker { .. }) | None => "plugins.commands",
        Some(Page::Panel { .. }) => "plugins.output",
    })
}

#[derive(Clone, Copy, Default, PartialEq)]
struct SearchFocusOrigin(Option<crate::controls::viewport::InputFocus>);

fn search_page_open() -> bool {
    ui_state().with_untracked(|s| matches!(s.page, Some(Page::Palette | Page::Everywhere { .. })))
}

fn content() -> impl IntoElement {
    let page = computed(|| ui_state().with(|w| w.page.clone()));
    // Re-opening the search dialog with the same page must rebuild its scope,
    // query and focus instead of keeping the previous session mounted.
    let search_revision = computed(|| {
        ui_state().with(|w| {
            matches!(w.page, Some(Page::Palette | Page::Everywhere { .. })).then_some(w.revision)
        })
    });
    let stored_origin = crate::projects::local::<SearchFocusOrigin>();
    let origin = match stored_origin.with_untracked(|stored| stored.0) {
        Some(origin) => origin,
        None => {
            let origin = crate::controls::viewport::InputFocus::capture();
            stored_origin.set(SearchFocusOrigin(Some(origin)));
            origin
        }
    };
    // Keep the pre-dialog focus across Palette -> Everywhere transitions, then
    // release it once the dialog has actually closed.
    cleanup(move || {
        crate::projects::after_render(move || {
            if !search_page_open() {
                stored_origin.set(SearchFocusOrigin(None));
            }
        });
    });
    crate::modals::dismiss_on_escape(move || {
        if ui_state().with_untracked(|s| s.panel_close_confirm) {
            cancel_panel_close();
            return;
        }
        let restore = matches!(
            page.get_untracked(),
            Some(Page::Palette | Page::Everywhere { .. })
        );
        if matches!(page.get_untracked(), Some(Page::Panel { .. }))
            && ui_state().with_untracked(|s| s.panel_dirty)
        {
            request_close_panel();
            return;
        }
        show(None);
        if restore {
            crate::projects::after_render(move || {
                if !crate::modals::is_open() {
                    origin.restore();
                }
            });
        }
    });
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
        .child(when(
            move || !matches!(page.get(), Some(Page::Palette)),
            move || {
                let icon = if matches!(page.get(), Some(Page::Everywhere { .. })) {
                    Lucide::Search
                } else {
                    Lucide::Puzzle
                };
                window_title_bar(icon, || SharedString::from(nsh_core::t!(title_key())), None)
            },
        ))
        .child(dynamic(move || {
            let _ = search_revision.get();
            page.with(|page| match page {
                Some(Page::Palette) => {
                    super::search::palette(false, super::search::Scope::Actions).into_element()
                }
                Some(Page::Everywhere { scope }) => {
                    super::search::palette(true, *scope).into_element()
                }
                Some(Page::Picker {
                    provider, title, ..
                }) => picker(provider, title).into_element(),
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
            move || ui_state().with(|s| s.panel_close_confirm),
            || {
                let cancel = element_ref();
                let confirm = element_ref();
                crate::controls::popup_tabs(vec![cancel, confirm]);
                nsh_core::element::after_render(move || cancel.focus());
                view()
                    .w_full()
                    .test_id("plugin-draft-confirm")
                    .px_4()
                    .py_2()
                    .gap_2()
                    .bg(|| theme().muted)
                    .border_t_1()
                    .border_color(|| theme().border)
                    .flex_row()
                    .items_center()
                    .child(
                        text(tr("plugins.unsaved_draft"))
                            .flex_1()
                            .min_w(px(0.))
                            .text_size(px(12.5))
                            .text_color(|| theme().foreground),
                    )
                    .child(
                        secondary_button(tr("modals.cancel"), cancel_panel_close)
                            .element_ref(&cancel)
                            .test_id("plugin-draft-cancel")
                            .min_w(px(72.)),
                    )
                    .child(
                        primary_button(tr("window.close_discard"), confirm_close_panel)
                            .element_ref(&confirm)
                            .test_id("plugin-draft-close")
                            .min_w(px(120.)),
                    )
            },
        ))
        .child(when(
            move || !matches!(page.get(), Some(Page::Everywhere { .. } | Page::Palette)),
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
                    .child(secondary_button(tr("plugins.done"), request_close_panel).min_w(px(72.)))
            },
        ))
}

pub(crate) fn dialog_open() -> bool {
    ui_state().with(|w| w.page.is_some())
}

pub(crate) fn plugin_window() -> impl IntoElement {
    // Keep the chooser's placement separate from plugin panels.
    let palette =
        computed(|| ui_state().with(|s| s.page.as_ref().map(|p| matches!(p, Page::Palette))));
    dynamic(move || {
        let (id, size) = if palette.get()? {
            ("open-deveco-actions", (670., 713.))
        } else {
            ("open-deveco-plugins", (660., 580.))
        };
        Some(tool_window(
            id,
            WindowKind::Dialog,
            size,
            || nsh_core::t!(title_key()),
            true,
            |open| {
                if !open {
                    request_close_panel();
                }
            },
            content,
        ))
    })
}
