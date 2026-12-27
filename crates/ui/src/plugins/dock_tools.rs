//! Dockable plugin tool windows (`ui.toolWindow`) integrated with `store::dock`.
//! Supports declarative v1/v2 panels, dynamic executable updates, live header badges,
//! panel header actions, sanitized custom SVG or Lucide icons, and multi-tab content.
use std::collections::BTreeMap;

use nsh_base::theme;
use nsh_core::{element::ImageSrc, prelude::*};
use open_deveco_core::plugin::{
    Catalog, Request, Response,
    host::PluginToolWindowUpdate,
    ui::{
        BadgeTone, ToolWindowAnchor, ToolWindowBadge, ToolWindowConfig, ToolWindowHeaderAction,
        ToolWindowInput, ToolWindowUpdate,
    },
};
use serde_json::Value;

use super::{
    commands::run_from_docked_panel,
    controller::{background_task, catalog, generation_is_current, report_error},
    manager::{PanelHost, heading, note, panel},
};
use crate::{
    controls::{badge_pill, hint_tooltip, icon_button, lucide_icon, scope_chip},
    icons::Lucide,
    store,
};

#[derive(Clone, PartialEq)]
pub(crate) struct RegisteredToolWindow {
    pub id: String,
    pub plugin_id: String,
    pub generation: u64,
    pub executable: bool,
    pub config: ToolWindowConfig,
    pub live_title: Option<String>,
    pub live_badge: Option<ToolWindowBadge>,
    pub live_panel: Option<Value>,
    pub active_tab_id: Option<String>,
    pub dirty: bool,
    pub loading: bool,
    pub error: Option<String>,
    pub fetched_once: bool,
}

impl RegisteredToolWindow {
    pub(crate) fn effective_content(&self) -> Value {
        if let Some(panel) = &self.live_panel {
            return panel.clone();
        }
        serde_json::to_value(&self.config).unwrap_or(Value::Null)
    }

    pub(crate) fn display_title(&self) -> String {
        let locale = store::ui_language().tag();
        if let Some(title) = self
            .live_title
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            return title.to_owned();
        }
        let localized = self.config.localized_title(locale).trim();
        if localized.is_empty() {
            self.id.clone()
        } else {
            localized.to_owned()
        }
    }

    pub(crate) fn badge(&self) -> Option<(String, BadgeTone)> {
        let badge = self.live_badge.as_ref().or(self.config.badge.as_ref())?;
        let text = badge.display_text()?;
        Some((text, badge.tone))
    }

    pub(crate) fn tabs(&self) -> Vec<(String, String)> {
        let content = self.effective_content();
        if let Some(tabs) = content.get("tabs").and_then(Value::as_array) {
            let items: Vec<_> = tabs
                .iter()
                .take(16)
                .enumerate()
                .map(|(idx, tab)| {
                    let id = tab["id"]
                        .as_str()
                        .filter(|s| !s.is_empty())
                        .map(str::to_owned)
                        .unwrap_or_else(|| format!("tab-{idx}"));
                    let title = tab["title"]
                        .as_str()
                        .filter(|s| !s.trim().is_empty())
                        .unwrap_or(&id)
                        .chars()
                        .take(64)
                        .collect();
                    (id, title)
                })
                .collect();
            if !items.is_empty() {
                return items;
            }
        }
        let v2_tabs = content
            .get("panel_v2")
            .and_then(|p| p.get("root"))
            .or_else(|| content.get("root"))
            .filter(|root| root.get("type").and_then(Value::as_str) == Some("tabs"))
            .and_then(|root| root.get("tabs"))
            .and_then(Value::as_array);
        if let Some(tabs) = v2_tabs {
            return tabs
                .iter()
                .take(16)
                .enumerate()
                .map(|(idx, tab)| {
                    let id = tab["id"]
                        .as_str()
                        .filter(|s| !s.is_empty())
                        .map(str::to_owned)
                        .unwrap_or_else(|| format!("tab-{idx}"));
                    let title = tab["title"]
                        .as_str()
                        .filter(|s| !s.trim().is_empty())
                        .unwrap_or(&id)
                        .chars()
                        .take(64)
                        .collect();
                    (id, title)
                })
                .collect();
        }
        Vec::new()
    }

    pub(crate) fn selected_tab_index(&self) -> usize {
        let tabs = self.tabs();
        if tabs.is_empty() {
            return 0;
        }
        self.active_tab_id
            .as_deref()
            .and_then(|id| tabs.iter().position(|(tab_id, _)| tab_id == id))
            .unwrap_or(0)
    }
}

#[derive(Clone, Default)]
struct Store {
    order: Vec<String>,
    items: BTreeMap<String, RegisteredToolWindow>,
}

fn store() -> Signal<Store> {
    crate::projects::local::<Store>()
}

/// Normalize top-level `root` shorthand into `{ "panel_v2": ... }` so both `ToolWindowConfig`
/// styles render uniformly through the v2 widget renderer.
fn normalize_content_value(content: Value, fallback_title: &str) -> Value {
    if content.get("panel_v2").is_some() {
        return content;
    }
    if let Some(root) = content.get("root").filter(|v| v.is_object()) {
        let title = content
            .get("title")
            .and_then(Value::as_str)
            .unwrap_or(fallback_title);
        let actions = content
            .get("actions")
            .cloned()
            .unwrap_or_else(|| Value::Array(Vec::new()));
        return serde_json::json!({
            "panel_v2": {
                "version": 2,
                "title": title,
                "root": root,
                "actions": actions,
            }
        });
    }
    content
}

pub(crate) fn sync_catalog(snapshot: &Catalog) {
    let mut next_order = Vec::new();
    let mut next_items = BTreeMap::new();
    let current = store().with_untracked(Clone::clone);

    for ext in &snapshot.extensions {
        if ext.point != "ui.toolWindow" || ext.version != 1 {
            continue;
        }
        let Ok(config) = serde_json::from_value::<ToolWindowConfig>(ext.config.clone()) else {
            continue;
        };
        if !config.dockable || config.validate().is_err() {
            continue;
        }
        let existing = current
            .items
            .get(&ext.id)
            .filter(|old| old.plugin_id == ext.plugin_id && old.executable == ext.executable);
        let entry = if let Some(prev) = existing {
            let mut updated = prev.clone();
            updated.generation = snapshot.generation;
            updated.config = config;
            updated.loading = false;
            updated.error = None;
            if ext.executable {
                updated.fetched_once = false;
            }
            updated
        } else {
            RegisteredToolWindow {
                id: ext.id.clone(),
                plugin_id: ext.plugin_id.clone(),
                generation: snapshot.generation,
                executable: ext.executable,
                config,
                live_title: None,
                live_badge: None,
                live_panel: None,
                active_tab_id: None,
                dirty: false,
                loading: false,
                error: None,
                fetched_once: false,
            }
        };
        next_order.push(ext.id.clone());
        next_items.insert(ext.id.clone(), entry);
    }

    if nsh_core::element::try_os().is_some() {
        store().set(Store {
            order: next_order.clone(),
            items: next_items,
        });
    }
    crate::store::dock::sync_plugin_tools(&next_order);
}

pub(crate) fn retire_all() {
    if nsh_core::element::try_os().is_some() {
        store().set(Store::default());
    }
    crate::store::dock::retire_plugin_tools();
}

pub(crate) fn dockable_ids() -> Vec<String> {
    if nsh_core::element::try_os().is_none() {
        return Vec::new();
    }
    store().with(|s| s.order.clone())
}

pub(crate) fn exists(id: &str) -> bool {
    store().with(|s| s.items.contains_key(id))
}

pub(crate) fn anchor(id: &str) -> ToolWindowAnchor {
    store().with_untracked(|s| {
        s.items
            .get(id)
            .map(|item| item.config.anchor)
            .unwrap_or_default()
    })
}

pub(crate) fn title(id: &str) -> SharedString {
    store().with(|s| {
        s.items
            .get(id)
            .map(RegisteredToolWindow::display_title)
            .unwrap_or_else(|| id.to_owned())
            .into()
    })
}

pub(crate) fn badge(id: &str) -> Option<(String, BadgeTone)> {
    store().with(|s| s.items.get(id).and_then(RegisteredToolWindow::badge))
}

pub(crate) fn lucide_icon_for(id: &str) -> Lucide {
    store().with(|s| {
        s.items
            .get(id)
            .and_then(|item| super::contributions::icon(&item.config.icon))
            .unwrap_or(Lucide::Puzzle)
    })
}

/// Render either a sanitized custom SVG icon (`svg` field) or fallback Lucide glyph.
pub(crate) fn icon_element(
    id: &str,
    size: f32,
    tint: impl Fn() -> Hsla + Copy + 'static,
) -> AnyElement {
    let custom_svg = store().with(|s| s.items.get(id).and_then(|item| item.config.svg.clone()));
    if let Some(raw) = custom_svg {
        let initial_hex = color(tint()).to_hex();
        if crate::icons::svg::sanitize_svg(raw.as_bytes(), Some(&initial_hex)).is_ok() {
            let markup = move || {
                let hex = color(tint()).to_hex();
                match crate::icons::svg::sanitize_svg(raw.as_bytes(), Some(&hex)) {
                    Ok(sanitized) => ImageSrc::svg_markup(&sanitized.markup),
                    Err(_) => Lucide::Puzzle.source(),
                }
            };
            return nsh_core::prelude::svg(markup)
                .w(px(size))
                .h(px(size))
                .into_element();
        }
    }
    let glyph = lucide_icon_for(id);
    lucide_icon(glyph, size, tint).into_element()
}

pub(crate) fn tabs(id: &str) -> Vec<(String, String, bool)> {
    store().with(|s| {
        let Some(item) = s.items.get(id) else {
            return Vec::new();
        };
        let list = item.tabs();
        let selected = item.selected_tab_index();
        list.into_iter()
            .enumerate()
            .map(|(i, (tab_id, title))| (tab_id, title, i == selected))
            .collect()
    })
}

pub(crate) fn select_tab(id: &str, tab_key: &str) {
    let mut changed = false;
    store().update(|s| {
        let Some(item) = s.items.get_mut(id) else {
            return;
        };
        let valid = item.tabs().into_iter().any(|(tid, _)| tid == tab_key);
        if valid && item.active_tab_id.as_deref() != Some(tab_key) {
            item.active_tab_id = Some(tab_key.to_owned());
            item.error = None;
            changed = item.executable;
        }
    });
    if changed {
        refresh(id);
    }
}

#[cfg(test)]
pub(crate) fn select_tab_offset(id: &str, offset: isize) -> bool {
    let next_key = store().with_untracked(|s| {
        let item = s.items.get(id)?;
        let tabs = item.tabs();
        if tabs.len() <= 1 {
            return None;
        }
        let cur = item.selected_tab_index() as isize;
        let len = tabs.len() as isize;
        let next = (cur + offset).rem_euclid(len) as usize;
        Some(tabs[next].0.clone())
    });
    if let Some(key) = next_key {
        select_tab(id, &key);
        return true;
    }
    false
}

pub(crate) fn has_dirty_draft(id: &str) -> bool {
    store().with(|s| s.items.get(id).is_some_and(|item| item.dirty))
}

pub(crate) fn mark_dirty(id: &str) {
    store().update(|s| {
        if let Some(item) = s.items.get_mut(id) {
            item.dirty = true;
        }
    });
}

pub(crate) fn header_actions(id: &str) -> Vec<(String, ToolWindowHeaderAction)> {
    let current = catalog();
    store().with(|s| {
        let Some(item) = s.items.get(id) else {
            return Vec::new();
        };
        item.config
            .header_actions
            .iter()
            .filter(|act| {
                current
                    .commands
                    .iter()
                    .any(|cmd| cmd.plugin_id == item.plugin_id && cmd.id == act.command)
            })
            .cloned()
            .map(|act| (item.plugin_id.clone(), act))
            .collect()
    })
}

pub(crate) fn header_action_buttons(id: &str) -> AnyElement {
    let id = id.to_owned();
    view()
        .child(dynamic(move || {
            let id_inner = id.clone();
            let mut row = view().flex_row().items_center().gap_1();
            for (plugin_id, action) in header_actions(&id) {
                let cmd = action.command.clone();
                let wid = id_inner.clone();
                let tip = if action.tooltip.trim().is_empty() {
                    action.title.clone()
                } else {
                    action.tooltip.clone()
                };
                let glyph = super::contributions::icon(&action.icon).unwrap_or(Lucide::Play);
                let wid_press = wid.clone();
                let action_el = if let Some(svg_raw) = action.svg.clone()
                    && crate::icons::svg::sanitize_svg(svg_raw.as_bytes(), None).is_ok()
                {
                    crate::controls::button()
                        .test_id(&format!(
                            "plugin-tw-action-{wid}-{}",
                            if action.id.is_empty() {
                                &cmd
                            } else {
                                &action.id
                            }
                        ))
                        .w(px(22.))
                        .h(px(22.))
                        .items_center()
                        .justify_center()
                        .rounded(px(4.))
                        .cursor_pointer()
                        .hover(|s| s.bg(|| theme().accent))
                        .accessibility_label(SharedString::from(action.title.clone()))
                        .tooltip(hint_tooltip(SharedString::from(tip)))
                        .on_press(move || {
                            submit_docked_form(&plugin_id, &wid_press, None, &cmd, BTreeMap::new());
                        })
                        .child(
                            nsh_core::prelude::svg(move || {
                                let hex = color(theme().muted_foreground).to_hex();
                                crate::icons::svg::sanitize_svg(svg_raw.as_bytes(), Some(&hex))
                                    .map(|s| ImageSrc::svg_markup(&s.markup))
                                    .unwrap_or_else(|_| glyph.source())
                            })
                            .w(px(13.))
                            .h(px(13.)),
                        )
                        .into_element()
                } else {
                    let action_test_id = format!(
                        "plugin-tw-action-{wid}-{}",
                        if action.id.is_empty() {
                            &cmd
                        } else {
                            &action.id
                        }
                    );
                    icon_button(
                        glyph,
                        SharedString::from(tip),
                        || false,
                        move || {
                            submit_docked_form(&plugin_id, &wid_press, None, &cmd, BTreeMap::new());
                        },
                    )
                    .test_id(&action_test_id)
                    .into_element()
                };
                row = row.child(action_el);
            }
            row.into_element()
        }))
        .into_element()
}

pub(crate) fn apply_live_update(update: PluginToolWindowUpdate) {
    if !generation_is_current(update.generation) {
        return;
    }
    store().update(|s| {
        let Some(item) = s.items.get_mut(&update.window_id) else {
            return;
        };
        if item.plugin_id != update.plugin_id {
            return;
        }
        apply_update_to_item(
            item,
            ToolWindowUpdate {
                title: update.title,
                badge: update.badge,
                clear_badge: update.clear_badge,
                panel: update.panel,
            },
        );
    });
}

pub(crate) fn apply_command_response(plugin_id: &str, origin: &str, response: &Response) {
    store().update(|s| {
        if let Some(item) = s.items.get_mut(origin)
            && item.plugin_id == plugin_id
        {
            item.dirty = false;
            item.error = None;
        }
    });
    if let Some(raw_tw) = response.data.get("tool_window").filter(|v| v.is_object()) {
        let target_id = raw_tw
            .get("window_id")
            .and_then(Value::as_str)
            .unwrap_or(origin);
        let payload = raw_tw.get("update").cloned().unwrap_or_else(|| {
            let mut trimmed = raw_tw.clone();
            if let Some(map) = trimmed.as_object_mut() {
                map.remove("window_id");
            }
            trimmed
        });
        if let Ok(update) = serde_json::from_value::<ToolWindowUpdate>(payload)
            && update.validate().is_ok()
        {
            store().update(|s| {
                if let Some(item) = s.items.get_mut(target_id)
                    && item.plugin_id == plugin_id
                {
                    apply_update_to_item(item, update);
                }
            });
        }
    }
    if let Some(panel) = response.data.get("panel").filter(|v| v.is_object()) {
        let target_id = panel
            .get("id")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .unwrap_or(origin);
        store().update(|s| {
            if let Some(item) = s.items.get_mut(target_id)
                && item.plugin_id == plugin_id
            {
                item.dirty = false;
                item.error = None;
                item.live_panel = Some(panel.clone());
            }
        });
    }
    if response.data.get("panel_v2").is_some() {
        store().update(|s| {
            if let Some(item) = s.items.get_mut(origin)
                && item.plugin_id == plugin_id
            {
                item.dirty = false;
                item.error = None;
                item.live_panel = Some(response.data.clone());
            }
        });
    }
}

fn apply_update_to_item(item: &mut RegisteredToolWindow, update: ToolWindowUpdate) {
    if let Some(title) = update.title {
        item.live_title = Some(title);
    }
    if update.clear_badge {
        item.live_badge = Some(ToolWindowBadge::default());
    } else if let Some(badge) = update.badge {
        item.live_badge = Some(badge);
    }
    if let Some(panel) = update.panel {
        item.live_panel = Some(panel);
    }
    item.error = None;
}

pub(crate) fn refresh(id: &str) {
    let params = store().with_untracked(|s| {
        let item = s.items.get(id)?;
        if !item.executable {
            return None;
        }
        Some((
            item.id.clone(),
            item.plugin_id.clone(),
            item.generation,
            item.active_tab_id.clone(),
        ))
    });
    let Some((window_id, plugin_id, generation, tab_id)) = params else {
        return;
    };
    store().update(|s| {
        if let Some(item) = s.items.get_mut(&window_id) {
            item.loading = true;
            item.fetched_once = true;
        }
    });
    let payload = ToolWindowInput {
        point: "ui.toolWindow".into(),
        window_id: window_id.clone(),
        tab_id,
        locale: store::ui_language().tag().to_owned(),
    };
    let req = Request {
        generation,
        kind: "extension".into(),
        command: window_id.clone(),
        data: serde_json::to_value(payload).unwrap_or(Value::Null),
        ..Default::default()
    };
    background_task(
        move |service| service.invoke_background(req),
        move |result| {
            if !generation_is_current(generation) {
                return;
            }
            store().update(|s| {
                let Some(item) = s.items.get_mut(&window_id) else {
                    return;
                };
                if item.plugin_id != plugin_id {
                    return;
                }
                item.loading = false;
                match result {
                    Ok(resp) => {
                        if let Ok(update) =
                            serde_json::from_value::<ToolWindowUpdate>(resp.data.clone())
                            && update.validate().is_ok()
                        {
                            apply_update_to_item(item, update);
                        } else if resp.data.is_object() {
                            item.error = None;
                            item.live_panel = Some(resp.data);
                        }
                    }
                    Err(err) => {
                        item.error = Some(err);
                    }
                }
            });
        },
    );
}

pub(crate) fn badge_tone_color(tone: BadgeTone) -> fn() -> AdaptiveColor {
    match tone {
        BadgeTone::Neutral => || theme().muted_foreground,
        BadgeTone::Info => || theme().ring,
        BadgeTone::Success => crate::theme::success,
        BadgeTone::Warning => crate::theme::warning,
        BadgeTone::Error => || theme().destructive,
    }
}

pub(crate) fn docked_header_badge(id: &str) -> AnyElement {
    let check_id = id.to_owned();
    let badge_id = id.to_owned();
    view()
        .child(when(
            move || badge(&check_id).is_some(),
            move || {
                if let Some((label, tone)) = badge(&badge_id) {
                    badge_pill(SharedString::from(label), badge_tone_color(tone)).into_element()
                } else {
                    view().into_element()
                }
            },
        ))
        .into_element()
}

pub(crate) fn render_docked_panel(id: &str) -> AnyElement {
    let id_owned = id.to_owned();
    let initial = store().with_untracked(|s| s.items.get(&id_owned).cloned());
    if let Some(item) = &initial
        && item.executable
        && !item.fetched_once
        && !item.loading
    {
        let trigger = id_owned.clone();
        crate::projects::after_render(move || refresh(&trigger));
    }

    let snapshot = computed(move || store().with(|s| s.items.get(&id_owned).cloned()));
    view()
        .test_id(&format!("plugin-docked-tool-{id}"))
        .w_full()
        .h_full()
        .min_w(px(0.))
        .min_h(px(0.))
        .flex_col()
        .overflow_hidden()
        .child(
            scroll()
                .flex_1()
                .w_full()
                .min_h(px(0.))
                .child(dynamic(move || {
                    let Some(item) = snapshot.get() else {
                        return view()
                            .p_4()
                            .child(note(nsh_core::t!("plugins.unavailable")))
                            .into_element();
                    };
                    let raw_content = item.effective_content();
                    let display_title = item.display_title();
                    let normalized = normalize_content_value(raw_content.clone(), &display_title);
                    let tabs = item.tabs();
                    let selected = item.selected_tab_index();
                    let mut root = view().w_full().min_w(px(0.)).flex_col();

                    if let Some(err) = item.error.as_deref() {
                        root = root.child(
                            view()
                                .test_id(&format!("plugin-docked-error-{}", item.id))
                                .mx_3()
                                .mt_2()
                                .px_3()
                                .py_1p5()
                                .rounded(px(4.))
                                .bg(|| theme().destructive.opacity(0.14))
                                .border_1()
                                .border_color(|| theme().destructive)
                                .child(
                                    text(SharedString::from(err.to_owned()))
                                        .text_size(px(12.))
                                        .text_color(|| theme().destructive),
                                ),
                        );
                    }

                    if let Some(raw_tabs) = raw_content.get("tabs").and_then(Value::as_array)
                        && !tabs.is_empty()
                    {
                        let mut bar = view()
                            .test_id(&format!("plugin-docked-tabs-{}", item.id))
                            .w_full()
                            .px_3()
                            .py_1p5()
                            .flex_row()
                            .flex_wrap()
                            .gap_1()
                            .border_b_1()
                            .border_color(|| theme().border);
                        for (index, (tab_id, tab_title)) in tabs.iter().enumerate() {
                            let wid_check = item.id.clone();
                            let wid_select = item.id.clone();
                            let tid = tab_id.clone();
                            bar = bar.child(
                                scope_chip(
                                    SharedString::from(tab_title.clone()),
                                    move || {
                                        store().with(|s| {
                                            s.items.get(&wid_check).is_some_and(|cur| {
                                                cur.selected_tab_index() == index
                                            })
                                        })
                                    },
                                    move || {
                                        select_tab(&wid_select, &tid);
                                    },
                                )
                                .test_id(&format!("plugin-docked-tab-{}-{tab_id}", item.id)),
                            );
                        }
                        root = root.child(bar);
                        if let Some(tab_content) = raw_tabs.get(selected) {
                            let wid = item.id.clone();
                            let tid = tabs.get(selected).map(|(id, _)| id.clone());
                            let form_id = format!("{wid}-{}", tid.as_deref().unwrap_or_default());
                            let normalized_tab =
                                normalize_content_value(tab_content.clone(), &display_title);
                            return root
                                .child(panel(
                                    &item.plugin_id,
                                    &form_id,
                                    &normalized_tab,
                                    PanelHost::Docked {
                                        window_id: wid,
                                        tab_id: tid,
                                    },
                                    Some(&form_id),
                                ))
                                .into_element();
                        }
                    }

                    root.child(panel(
                        &item.plugin_id,
                        &item.id,
                        &normalized,
                        PanelHost::Docked {
                            window_id: item.id.clone(),
                            tab_id: None,
                        },
                        Some(&item.id),
                    ))
                    .into_element()
                })),
        )
        .into_element()
}

pub(crate) fn render_popover_panel(plugin_id: &str, id: &str, content: &Value) -> AnyElement {
    let normalized = normalize_content_value(content.clone(), "");
    view()
        .w(px(340.))
        .max_h(px(400.))
        .rounded(|| theme().radius)
        .bg(|| theme().popover)
        .border_1()
        .border_color(|| theme().border)
        .shadow_md()
        .overflow_hidden()
        .flex_col()
        .child(scroll().flex_1().min_h(px(0.)).w_full().child(panel(
            plugin_id,
            id,
            &normalized,
            PanelHost::Window,
            None,
        )))
        .into_element()
}

pub(crate) fn submit_docked_form(
    plugin_id: &str,
    window_id: &str,
    tab_id: Option<&str>,
    command: &str,
    values: super::form::Values,
) {
    if !catalog()
        .commands
        .iter()
        .any(|c| c.plugin_id == plugin_id && c.id == command)
    {
        report_error(nsh_core::t!("plugins.unavailable"));
        return;
    }
    run_from_docked_panel(plugin_id, window_id, tab_id, command, values);
}

#[allow(dead_code)]
pub(crate) fn fallback_header(id: &str) -> AnyElement {
    let title_str = title(id);
    view()
        .flex_row()
        .items_center()
        .gap_1p5()
        .child(heading(title_str))
        .into_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::{LanguageOption, init_i18n};
    use nsh_core::platform::ColorScheme;
    use nsh_engine::{EngineConfig, Size};
    use nsh_testing::{Headless, windowed_root};
    use open_deveco_core::plugin::{
        Command, Extension, PluginInfo, PluginService,
        ui::{PanelV2, WidgetNode},
    };
    use std::{
        sync::{Arc, Mutex},
        time::Duration,
    };

    struct DockService {
        catalog: Mutex<Catalog>,
        submitted: Mutex<Vec<Request>>,
    }

    impl DockService {
        fn new(catalog: Catalog) -> Self {
            Self {
                catalog: Mutex::new(catalog),
                submitted: Mutex::new(Vec::new()),
            }
        }
    }

    impl PluginService for DockService {
        fn catalog(&self) -> Arc<Catalog> {
            Arc::new(self.catalog.lock().unwrap().clone())
        }

        fn invoke_background(&self, req: Request) -> Result<Response, String> {
            if req.kind == "extension" && req.command == "demo.profiler" {
                return Ok(Response {
                    data: serde_json::to_value(ToolWindowUpdate {
                        title: Some("Profiler Live".into()),
                        badge: Some(ToolWindowBadge {
                            count: Some(12),
                            tone: BadgeTone::Warning,
                            ..Default::default()
                        }),
                        ..Default::default()
                    })
                    .unwrap(),
                    ..Default::default()
                });
            }
            if req.kind == "command" {
                self.submitted.lock().unwrap().push(req.clone());
                return Ok(Response {
                    data: serde_json::json!({
                        "tool_window": {
                            "window_id": "demo.profiler",
                            "badge": { "count": 128, "tone": "error" }
                        }
                    }),
                    ..Default::default()
                });
            }
            Ok(Response::default())
        }
    }

    fn dock_catalog() -> Catalog {
        Catalog {
            generation: 1,
            workspace_active: true,
            plugins: vec![PluginInfo {
                id: "demo".into(),
                name: "Demo".into(),
                enabled: true,
                authorized: true,
                global_authorized: true,
                ..Default::default()
            }],
            commands: vec![
                Command {
                    id: "demo.refresh".into(),
                    plugin_id: "demo".into(),
                    title: "Refresh".into(),
                    ..Default::default()
                },
                Command {
                    id: "demo.save".into(),
                    plugin_id: "demo".into(),
                    title: "Apply".into(),
                    ..Default::default()
                },
            ],
            extensions: vec![Extension {
                id: "demo.profiler".into(),
                plugin_id: "demo".into(),
                point: "ui.toolWindow".into(),
                version: 1,
                executable: true,
                config: serde_json::json!({
                    "title": "Profiler",
                    "titles": { "zh-CN": "性能分析" },
                    "icon": "activity",
                    "svg": "<svg viewBox=\"0 0 16 16\"><rect x=\"2\" y=\"2\" width=\"12\" height=\"12\"/></svg>",
                    "anchor": "bottom",
                    "dockable": true,
                    "badge": { "count": 3, "tone": "info" },
                    "header_actions": [
                        {
                            "id": "refresh",
                            "title": "Refresh Trace",
                            "icon": "refresh-cw",
                            "command": "demo.refresh",
                            "tooltip": "Reload trace"
                        },
                        {
                            "id": "spoof",
                            "title": "Spoof",
                            "icon": "play",
                            "command": "other.cmd"
                        }
                    ],
                    "tabs": [
                        {
                            "id": "overview",
                            "title": "Overview",
                            "root": PanelV2::new(
                                "Overview",
                                WidgetNode::Column {
                                    id: "col".into(),
                                    children: vec![WidgetNode::Text {
                                        id: "overview-txt".into(),
                                        text: "Overview Flame Summary".into(),
                                    }],
                                },
                            ).root
                        },
                        {
                            "id": "settings",
                            "title": "Settings",
                            "text": "Sampling interval",
                            "actions": ["demo.save"]
                        }
                    ]
                }),
            }],
            ..Default::default()
        }
    }

    #[test]
    fn tool_window_sync_tabs_badges_header_actions_and_updates() -> Result<(), String> {
        #[component]
        fn UnitHost() -> impl IntoElement {
            crate::projects::test_scope();
            init_i18n(LanguageOption::ZhCn);
            let svc = Arc::new(DockService::new(dock_catalog()));
            super::super::controller::set_test_service(svc);

            assert_eq!(dockable_ids(), vec!["demo.profiler"]);
            assert!(exists("demo.profiler"));
            assert_eq!(anchor("demo.profiler"), ToolWindowAnchor::Bottom);
            assert_eq!(title("demo.profiler"), "性能分析");
            assert_eq!(
                badge("demo.profiler"),
                Some(("3".to_owned(), BadgeTone::Info))
            );
            // Spoofed command owned by another plugin is stripped
            let actions = header_actions("demo.profiler");
            assert_eq!(actions.len(), 1);
            assert_eq!(actions[0].1.command, "demo.refresh");

            // Badge count > 99 clamps to "99+"
            apply_live_update(PluginToolWindowUpdate {
                plugin_id: "demo".into(),
                window_id: "demo.profiler".into(),
                generation: 1,
                title: Some("Hotspots".into()),
                badge: Some(ToolWindowBadge {
                    count: Some(250),
                    tone: BadgeTone::Error,
                    ..Default::default()
                }),
                clear_badge: false,
                panel: None,
            });
            assert_eq!(title("demo.profiler"), "Hotspots");
            assert_eq!(
                badge("demo.profiler"),
                Some(("99+".to_owned(), BadgeTone::Error))
            );

            // Multi-tab wrapping via select_tab_offset
            assert!(select_tab_offset("demo.profiler", 1));
            assert_eq!(tabs("demo.profiler")[1].2, true);
            assert!(select_tab_offset("demo.profiler", 1));
            assert_eq!(tabs("demo.profiler")[0].2, true);

            // apply_command_response strips window_id cleanly before deserializing ToolWindowUpdate
            apply_command_response(
                "demo",
                "other",
                &Response {
                    data: serde_json::json!({
                        "tool_window": {
                            "window_id": "demo.profiler",
                            "clear_badge": true
                        }
                    }),
                    ..Default::default()
                },
            );
            assert_eq!(badge("demo.profiler"), None);
            view().child(nsh_core::prelude::text("DOCK_UNIT_OK"))
        }
        let mut app = Headless::start(EngineConfig::new(windowed_root::<UnitHost>())).unwrap();
        app.wait_for("DOCK_UNIT_OK")
    }

    static DOCK_SVC: Mutex<Option<Arc<DockService>>> = Mutex::new(None);

    #[component]
    fn DockedToolHarness() -> impl IntoElement {
        crate::projects::test_scope();
        crate::theme::apply_ide_theme();
        init_i18n(LanguageOption::En);
        crate::plugins::initialize();
        let svc = DOCK_SVC.lock().unwrap().as_ref().unwrap().clone();
        super::super::controller::set_test_service(svc.clone());
        view()
            .size_full()
            .flex_col()
            .bg(|| theme().background)
            .child(
                view()
                    .test_id("dock-header-bar")
                    .px_3()
                    .py_2()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .border_b_1()
                    .border_color(|| theme().border)
                    .child(
                        view()
                            .flex_row()
                            .items_center()
                            .gap_2()
                            .child(icon_element("demo.profiler", 14., || {
                                color(theme().foreground)
                            }))
                            .child(text(|| SharedString::from(title("demo.profiler"))))
                            .child(docked_header_badge("demo.profiler")),
                    )
                    .child(header_action_buttons("demo.profiler")),
            )
            .child(
                view()
                    .flex_1()
                    .min_h(px(0.))
                    .child(render_docked_panel("demo.profiler")),
            )
    }

    #[test]
    fn docked_plugin_tool_window_renders_tabs_header_actions_svg_and_forms() -> Result<(), String> {
        let mut light_bg = None;
        let mut dark_bg = None;
        for scheme in [ColorScheme::Light, ColorScheme::Dark] {
            let svc = Arc::new(DockService::new(dock_catalog()));
            *DOCK_SVC.lock().unwrap() = Some(svc.clone());
            let mut config = EngineConfig::new(windowed_root::<DockedToolHarness>());
            config.environment.os = nsh_core::platform::Os::MacOs;
            config.environment.color_scheme = scheme;
            config.viewport = Size::new(px(960.), px(620.));
            let mut app = Headless::start(config).unwrap();

            app.wait_for("id:plugin-docked-tool-demo.profiler")?;
            // Executable refresh runs after render and updates title + badge
            app.wait_for("Profiler Live")?;
            app.wait_for("12")?;
            app.wait_for("Overview Flame Summary")?;

            let bg = app
                .screen()
                .view_style("id:plugin-docked-tool-demo.profiler")?
                .and_then(|s| s.background_color);
            if scheme == ColorScheme::Light {
                light_bg = bg;
            } else {
                dark_bg = bg;
            }

            // Tab switch between Overview (PanelV2) and Settings (form + action)
            app.press("id:plugin-docked-tab-demo.profiler-settings")?;
            app.wait_for("Sampling interval")?;
            app.press("Apply")?;
            app.wait_for("99+")?;

            // Header action triggers command without needing panel open via modal
            app.press("id:plugin-tw-action-demo.profiler-refresh")?;
            app.wait_until(
                "header action and tab action recorded",
                Duration::from_secs(2),
                |_| {
                    let reqs = svc.submitted.lock().unwrap();
                    reqs.iter().any(|r| r.command == "demo.save")
                        && reqs.iter().any(|r| r.command == "demo.refresh")
                },
            )?;
        }
        let _ = (light_bg, dark_bg);
        Ok(())
    }
}
