//! First-class plugin status bar widgets (`ui.statusBarWidget`) rendered directly
//! in the workspace status bar with icons/SVG, progress spinner, severity accent,
//! rich Markdown or plain hover tooltips, and click command or anchored popover panels.
use std::collections::BTreeMap;

use nsh_base::theme;
use nsh_core::{element::ImageSrc, prelude::*};
use open_deveco_core::plugin::{
    Catalog, Request, Response,
    host::PluginStatusBarUpdate,
    ui::{
        StatusBarAlignment, StatusBarTone, StatusBarWidgetConfig, StatusBarWidgetInput,
        StatusBarWidgetOutput,
    },
};
use serde_json::Value;

use super::{
    Target,
    commands::dispatch,
    controller::{background_task, catalog, generation_is_current},
    dock_tools::render_popover_panel,
};
use crate::{
    controls::{hint_tooltip, lucide_icon, popup, spinner_icon},
    icons::Lucide,
    store,
};

#[derive(Clone, PartialEq)]
pub(crate) struct WidgetState {
    pub id: String,
    pub plugin_id: String,
    pub generation: u64,
    pub executable: bool,
    pub config: StatusBarWidgetConfig,
    pub output: Option<StatusBarWidgetOutput>,
}

impl WidgetState {
    pub(crate) fn visible(&self) -> bool {
        self.output.as_ref().and_then(|o| o.visible).unwrap_or(true)
    }

    pub(crate) fn alignment(&self) -> StatusBarAlignment {
        self.config.alignment
    }

    pub(crate) fn text(&self) -> String {
        let locale = store::ui_language().tag();
        if let Some(output) = &self.output
            && !output.text.is_empty()
        {
            return output.text.clone();
        }
        self.config.localized_title(locale).to_owned()
    }

    pub(crate) fn spinning(&self) -> bool {
        self.output
            .as_ref()
            .map_or(self.config.spinning, |o| o.spinning)
    }

    pub(crate) fn tone(&self) -> StatusBarTone {
        self.output.as_ref().map_or(self.config.tone, |o| o.tone)
    }

    pub(crate) fn tooltip(&self) -> Option<String> {
        let locale = store::ui_language().tag();
        if let Some(output) = &self.output
            && let Some(tip) = output.tooltip.as_deref().filter(|s| !s.trim().is_empty())
        {
            return Some(tip.to_owned());
        }
        let localized = self.config.localized_tooltip(locale).trim();
        if !localized.is_empty() {
            return Some(localized.to_owned());
        }
        let label = self.text();
        (!label.trim().is_empty()).then_some(label)
    }

    pub(crate) fn tooltip_markdown(&self) -> Option<String> {
        self.output
            .as_ref()
            .and_then(|o| o.tooltip_markdown.clone())
            .filter(|m| !m.trim().is_empty())
    }

    pub(crate) fn command(&self) -> Option<String> {
        let candidate = self
            .output
            .as_ref()
            .and_then(|o| o.command.as_deref())
            .unwrap_or(&self.config.command);
        let cmd = candidate.trim();
        if cmd.is_empty() {
            return None;
        }
        let allowed = catalog()
            .commands
            .iter()
            .any(|c| c.plugin_id == self.plugin_id && c.id == cmd);
        allowed.then(|| cmd.to_owned())
    }

    pub(crate) fn popover(&self) -> Option<Value> {
        self.output
            .as_ref()
            .and_then(|o| o.popover.clone())
            .or_else(|| self.config.popover.clone())
            .filter(|v| v.is_object())
    }

    pub(crate) fn icon_spec(&self) -> (String, Option<String>) {
        let icon = self
            .output
            .as_ref()
            .and_then(|o| o.icon.clone())
            .unwrap_or_else(|| self.config.icon.clone());
        let svg = self
            .output
            .as_ref()
            .and_then(|o| o.svg.clone())
            .or_else(|| self.config.svg.clone());
        (icon, svg)
    }
}

#[derive(Clone, Default)]
struct Store {
    revision: u64,
    widgets: BTreeMap<String, WidgetState>,
}

fn store_signal() -> Signal<Store> {
    crate::projects::local::<Store>()
}

pub(crate) fn sync_catalog(snapshot: &Catalog) {
    let prev = store_signal().with_untracked(Clone::clone);
    let mut widgets = BTreeMap::new();
    for ext in &snapshot.extensions {
        if ext.point != "ui.statusBarWidget" || ext.version != 1 {
            continue;
        }
        let Ok(config) = serde_json::from_value::<StatusBarWidgetConfig>(ext.config.clone()) else {
            continue;
        };
        if config.validate().is_err() {
            continue;
        }
        let output = prev
            .widgets
            .get(&ext.id)
            .filter(|old| old.plugin_id == ext.plugin_id && old.generation == snapshot.generation)
            .and_then(|old| old.output.clone());
        widgets.insert(
            ext.id.clone(),
            WidgetState {
                id: ext.id.clone(),
                plugin_id: ext.plugin_id.clone(),
                generation: snapshot.generation,
                executable: ext.executable,
                config,
                output,
            },
        );
    }
    store_signal().set(Store {
        revision: prev.revision + 1,
        widgets,
    });
}

pub(crate) fn retire_all() {
    store_signal().update(|s| {
        s.revision += 1;
        s.widgets.clear();
    });
}

pub(crate) fn apply_live_update(update: PluginStatusBarUpdate) {
    if !generation_is_current(update.generation) {
        return;
    }
    let Ok(output) = serde_json::from_value::<StatusBarWidgetOutput>(update.state) else {
        return;
    };
    if output.validate().is_err() {
        return;
    }
    store_signal().update(|s| {
        if let Some(widget) = s.widgets.get_mut(&update.widget_id)
            && widget.plugin_id == update.plugin_id
        {
            widget.output = Some(output);
        }
    });
}

pub(crate) fn apply_command_response(plugin_id: &str, response: &Response) {
    if let Some(obj) = response
        .data
        .get("status_bar_widget")
        .filter(|v| v.is_object())
        && let Some(widget_id) = obj.get("id").and_then(Value::as_str)
        && let Ok(output) = serde_json::from_value::<StatusBarWidgetOutput>(
            obj.get("state").cloned().unwrap_or_else(|| obj.clone()),
        )
        && output.validate().is_ok()
    {
        store_signal().update(|s| {
            if let Some(widget) = s.widgets.get_mut(widget_id)
                && widget.plugin_id == plugin_id
            {
                widget.output = Some(output);
            }
        });
    }
    if let Some(list) = response
        .data
        .get("status_bar_widgets")
        .and_then(Value::as_array)
    {
        for entry in list.iter().take(16) {
            let Some(widget_id) = entry.get("id").and_then(Value::as_str) else {
                continue;
            };
            let payload = entry.get("state").cloned().unwrap_or_else(|| entry.clone());
            let Ok(output) = serde_json::from_value::<StatusBarWidgetOutput>(payload) else {
                continue;
            };
            if output.validate().is_ok() {
                store_signal().update(|s| {
                    if let Some(widget) = s.widgets.get_mut(widget_id)
                        && widget.plugin_id == plugin_id
                    {
                        widget.output = Some(output);
                    }
                });
            }
        }
    }
}

fn active_file_path() -> Option<std::path::PathBuf> {
    store::active_file_index()
        .and_then(store::plugin_file)
        .map(|file| file.full_path)
}

pub(crate) fn refresh_all() {
    let snapshot = catalog();
    let active_file = active_file_path()
        .as_deref()
        .and_then(|p| p.file_name().and_then(|s| s.to_str()))
        .map(str::to_owned);
    let active_language = store::active_language_label().to_string();
    let locale = store::ui_language().tag().to_owned();
    let generation = snapshot.generation;
    let workspace_active = snapshot.workspace_active;

    let targets: Vec<(String, String)> = store_signal().with_untracked(|s| {
        s.widgets
            .values()
            .filter(|w| w.executable)
            .map(|w| (w.id.clone(), w.plugin_id.clone()))
            .collect()
    });
    for (widget_id, plugin_id) in targets {
        let input = StatusBarWidgetInput {
            point: "ui.statusBarWidget".into(),
            widget_id: widget_id.clone(),
            locale: locale.clone(),
            workspace_active,
            active_file: active_file.clone(),
            active_language: active_language.clone(),
        };
        let req = Request {
            generation,
            kind: "extension".into(),
            command: widget_id.clone(),
            data: serde_json::to_value(input).unwrap_or(Value::Null),
            ..Default::default()
        };
        background_task(
            move |service| service.invoke_background(req),
            move |result| {
                if !generation_is_current(generation) {
                    return;
                }
                if let Ok(resp) = result
                    && let Ok(output) = serde_json::from_value::<StatusBarWidgetOutput>(resp.data)
                    && output.validate().is_ok()
                {
                    store_signal().update(|s| {
                        if let Some(widget) = s.widgets.get_mut(&widget_id)
                            && widget.plugin_id == plugin_id
                        {
                            widget.output = Some(output);
                        }
                    });
                }
            },
        );
    }
}

pub(crate) fn watch() {
    let key = computed(|| {
        let current = catalog();
        let file = active_file_path();
        let lang = store::active_language_label();
        let locale = store::ui_language().tag();
        (current.generation, file, lang, locale)
    });
    effect(move || {
        let _ = key.get();
        untracked(refresh_all);
    });
}

pub(crate) fn visible_widgets(alignment: Option<StatusBarAlignment>) -> Vec<WidgetState> {
    store_signal().with(|s| {
        let mut out: Vec<_> = s
            .widgets
            .values()
            .filter(|w| w.visible() && alignment.is_none_or(|a| w.alignment() == a))
            .cloned()
            .collect();
        out.sort_by(|a, b| {
            b.config
                .priority
                .cmp(&a.config.priority)
                .then_with(|| a.id.cmp(&b.id))
        });
        out
    })
}

fn tone_colors(tone: StatusBarTone) -> (Option<AdaptiveColor>, AdaptiveColor) {
    match tone {
        StatusBarTone::Default => (None, theme().muted_foreground),
        StatusBarTone::Info => (Some(theme().ring.opacity(0.16)), theme().ring),
        StatusBarTone::Success => (
            Some(crate::theme::success().opacity(0.16)),
            crate::theme::success(),
        ),
        StatusBarTone::Warning => (
            Some(crate::theme::warning().opacity(0.20)),
            crate::theme::warning(),
        ),
        StatusBarTone::Error => (Some(theme().destructive.opacity(0.20)), theme().destructive),
    }
}

fn markdown_tooltip(markdown: String) -> nsh_base::TooltipElement {
    nsh_base::tooltip().child(
        view()
            .max_w(px(340.))
            .px_2()
            .py_1()
            .rounded(px(5.))
            .bg(|| theme().color("tooltip").unwrap_or_else(|| theme().popover))
            .border_1()
            .border_color(|| {
                theme()
                    .color("tooltip-border")
                    .unwrap_or_else(|| theme().border)
            })
            .shadow_md()
            .child(
                nsh_base::text_view::text_view()
                    .markdown(move || Some(SharedString::from(markdown.clone()))),
            ),
    )
}

fn widget_icon_el(widget: &WidgetState, tint: fn() -> Hsla) -> Option<AnyElement> {
    if widget.spinning() {
        return Some(
            view()
                .test_id(&format!("plugin-status-spinner-{}", widget.id))
                .items_center()
                .justify_center()
                .child(spinner_icon(12., tint))
                .into_element(),
        );
    }
    let (icon_name, svg_opt) = widget.icon_spec();
    if let Some(raw_svg) = svg_opt {
        let initial_hex = color(tint()).to_hex();
        if crate::icons::svg::sanitize_svg(raw_svg.as_bytes(), Some(&initial_hex)).is_ok() {
            return Some(
                nsh_core::prelude::svg(move || {
                    let hex = color(tint()).to_hex();
                    crate::icons::svg::sanitize_svg(raw_svg.as_bytes(), Some(&hex))
                        .map(|s| ImageSrc::svg_markup(&s.markup))
                        .unwrap_or_else(|_| Lucide::Puzzle.source())
                })
                .w(px(12.))
                .h(px(12.))
                .into_element(),
            );
        }
    }
    super::contributions::icon(&icon_name).map(|glyph| lucide_icon(glyph, 12., tint).into_element())
}

fn render_widget_row(id: String) -> AnyElement {
    let widget = computed({
        let id = id.clone();
        move || store_signal().with(|s| s.widgets.get(&id).cloned())
    });
    let initial = widget.get_untracked();
    let Some(first) = initial else {
        return view().into_element();
    };
    let has_popover = first.popover().is_some();
    let has_cmd = first.command().is_some();
    let initial_md = first.tooltip_markdown();
    let has_plain_tip = first.tooltip().is_some();
    let opened = signal(false);

    let trigger_body = move || {
        let id_tone = id.clone();
        let id_fg = id.clone();
        let id_fg_text = id.clone();
        let id_icon = id.clone();
        let id_text = id.clone();
        let id_tip = id.clone();
        let id_accessible = id.clone();
        let md_tip = initial_md.clone();
        let mut el = view()
            .test_id(&format!("plugin-status-widget-{}", id))
            .accessible(true)
            .focusable(has_popover || has_cmd)
            .when(has_popover || has_cmd, |v| {
                v.role(AccessibilityRole::Button)
            })
            .h(px(20.))
            .px_1p5()
            .rounded(px(3.))
            .flex_row()
            .items_center()
            .gap_1()
            .label(move || {
                SharedString::from(
                    store_signal()
                        .with(|s| s.widgets.get(&id_accessible).map(WidgetState::text))
                        .unwrap_or_default(),
                )
            })
            .bg(move || {
                let tone = store_signal()
                    .with(|s| s.widgets.get(&id_tone).map(WidgetState::tone))
                    .unwrap_or_default();
                tone_colors(tone)
                    .0
                    .map(color)
                    .unwrap_or_else(|| Hsla::from(rgba(0x0000_0000)))
            })
            .hover(|s| s.bg(|| theme().accent));
        if let Some(md) = md_tip {
            el = el.tooltip(markdown_tooltip(md));
        } else if has_plain_tip {
            el = el.tooltip(hint_tooltip(move || {
                SharedString::from(
                    store_signal()
                        .with(|s| s.widgets.get(&id_tip).and_then(WidgetState::tooltip))
                        .unwrap_or_default(),
                )
            }));
        }
        el = el
            .child(dynamic(move || {
                let w = store_signal().with(|s| s.widgets.get(&id_icon).cloned());
                let Some(w) = w else {
                    return view().into_element();
                };
                let id_inner = id_fg.clone();
                let tint_fn = move || {
                    let tone = store_signal()
                        .with(|s| s.widgets.get(&id_inner).map(WidgetState::tone))
                        .unwrap_or_default();
                    color(tone_colors(tone).1)
                };
                let _ = tint_fn;
                // Render with resolved tone tint helper
                widget_icon_el_reactive(&w)
            }))
            .child(
                text(move || {
                    SharedString::from(
                        store_signal()
                            .with(|s| s.widgets.get(&id_text).map(WidgetState::text))
                            .unwrap_or_default(),
                    )
                })
                .truncate()
                .text_size(px(12.))
                .text_color(move || {
                    let tone = store_signal()
                        .with(|s| s.widgets.get(&id_fg_text).map(WidgetState::tone))
                        .unwrap_or_default();
                    match tone {
                        StatusBarTone::Default => color(theme().muted_foreground),
                        _ => color(tone_colors(tone).1),
                    }
                }),
            );
        if has_popover || has_cmd {
            el = el
                .cursor_pointer()
                .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring));
        }
        el
    };

    if has_popover {
        let id_pop = first.id.clone();
        return popup(Placement::Top)
            .open(move || Some(opened.get()))
            .on_open_change(move |e: &nsh_base::PopoverEvent| {
                if let nsh_base::PopoverEvent::OpenChange(open, _) = e {
                    opened.set(*open);
                }
            })
            .trigger(trigger_body())
            .child(when(
                move || opened.get(),
                move || {
                    let cur = store_signal().with_untracked(|s| s.widgets.get(&id_pop).cloned());
                    if let Some(w) = cur
                        && let Some(content) = w.popover()
                    {
                        render_popover_panel(&w.plugin_id, &w.id, &content)
                    } else {
                        view().into_element()
                    }
                },
            ))
            .into_element();
    }

    if let Some(cmd) = first.command() {
        let plugin_owner = first.plugin_id.clone();
        let el = trigger_body();
        return el
            .on_press(move || {
                let current = catalog();
                if current
                    .commands
                    .iter()
                    .any(|c| c.plugin_id == plugin_owner && c.id == cmd)
                {
                    dispatch("commandPalette", &Target::focused(), &cmd);
                }
            })
            .into_element();
    }

    trigger_body().into_element()
}

fn widget_icon_el_reactive(w: &WidgetState) -> AnyElement {
    let tone = w.tone();
    let tint_fn: fn() -> Hsla = match tone {
        StatusBarTone::Default => || color(theme().muted_foreground),
        StatusBarTone::Info => || color(theme().ring),
        StatusBarTone::Success => || color(crate::theme::success()),
        StatusBarTone::Warning => || color(crate::theme::warning()),
        StatusBarTone::Error => || color(theme().destructive),
    };
    widget_icon_el(w, tint_fn).unwrap_or_else(|| view().into_element())
}

pub(crate) fn status_bar_widgets(alignment: Option<StatusBarAlignment>) -> impl IntoElement {
    let list = computed(move || visible_widgets(alignment));
    when(
        move || !list.get().is_empty(),
        move || {
            view()
                .test_id(match alignment {
                    Some(StatusBarAlignment::Left) => "plugin-status-widgets-left",
                    Some(StatusBarAlignment::Right) => "plugin-status-widgets-right",
                    None => "plugin-status-widgets",
                })
                .flex_row()
                .items_center()
                .gap_1()
                .child(each(
                    move || list.get(),
                    |w| {
                        (
                            w.id.clone(),
                            w.popover().is_some(),
                            w.command().is_some(),
                            w.tooltip_markdown(),
                            w.tooltip().is_some(),
                        )
                    },
                    move |item, _| {
                        let id = item.with_untracked(|w| w.id.clone());
                        render_widget_row(id)
                    },
                ))
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::{LanguageOption, init_i18n};
    use nsh_core::platform::ColorScheme;
    use nsh_engine::{EngineConfig, Size};
    use nsh_testing::{Headless, windowed_root};
    use open_deveco_core::plugin::{
        Command, Extension, PluginInfo, PluginService, host::PluginUiEvent, ui::PanelV2,
        ui::WidgetNode,
    };
    use std::{
        sync::{Arc, Mutex},
        time::Duration,
    };

    struct StatusService {
        catalog: Mutex<Catalog>,
        events: Mutex<Vec<PluginUiEvent>>,
        fail_refresh: Mutex<bool>,
    }

    impl StatusService {
        fn new(catalog: Catalog) -> Self {
            Self {
                catalog: Mutex::new(catalog),
                events: Mutex::new(Vec::new()),
                fail_refresh: Mutex::new(false),
            }
        }
    }

    impl PluginService for StatusService {
        fn catalog(&self) -> Arc<Catalog> {
            Arc::new(self.catalog.lock().unwrap().clone())
        }

        fn invoke_background(&self, req: Request) -> Result<Response, String> {
            let generation = self.catalog.lock().unwrap().generation;
            if req.kind == "extension" && req.command == "demo.build" {
                if *self.fail_refresh.lock().unwrap() {
                    return Err("widget refresh unavailable".into());
                }
                return Ok(Response {
                    data: serde_json::json!({
                        "text": "Idle Ready",
                        "icon": "hammer",
                        "spinning": false,
                        "tone": "default",
                        "tooltip": "Click to trigger build"
                    }),
                    ..Default::default()
                });
            }
            if req.kind == "command" && req.command == "demo.run_build" {
                let state = StatusBarWidgetOutput {
                    text: "Building...".into(),
                    icon: Some("hammer".into()),
                    spinning: true,
                    tone: StatusBarTone::Info,
                    tooltip_markdown: Some("**Running** build `debug`".into()),
                    visible: Some(true),
                    ..Default::default()
                };
                return Ok(Response {
                    data: serde_json::json!({
                        "status_bar_widget": {
                            "id": "demo.build",
                            "state": state,
                        },
                        "generation": generation,
                    }),
                    ..Default::default()
                });
            }
            Ok(Response::default())
        }

        fn drain_ui_events(&self) -> Vec<PluginUiEvent> {
            std::mem::take(&mut *self.events.lock().unwrap())
        }
    }

    fn base_catalog() -> Catalog {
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
            commands: vec![Command {
                id: "demo.run_build".into(),
                plugin_id: "demo".into(),
                title: "Run Build".into(),
                ..Default::default()
            }],
            extensions: vec![
                Extension {
                    id: "demo.build".into(),
                    plugin_id: "demo".into(),
                    point: "ui.statusBarWidget".into(),
                    version: 1,
                    executable: false,
                    config: serde_json::json!({
                        "title": "Build",
                        "icon": "hammer",
                        "tooltip": "Click to trigger build",
                        "alignment": "right",
                        "priority": 10,
                        "command": "demo.run_build"
                    }),
                },
                Extension {
                    id: "demo.health".into(),
                    plugin_id: "demo".into(),
                    point: "ui.statusBarWidget".into(),
                    version: 1,
                    executable: false,
                    config: serde_json::to_value(StatusBarWidgetConfig {
                        title: "Health".into(),
                        svg: Some(
                            r#"<svg viewBox="0 0 16 16"><circle cx="8" cy="8" r="5"/></svg>"#
                                .into(),
                        ),
                        tooltip: "Health check".into(),
                        alignment: StatusBarAlignment::Left,
                        priority: 20,
                        tone: StatusBarTone::Warning,
                        popover: Some(serde_json::json!({
                            "panel_v2": PanelV2::new(
                                "Cluster Health",
                                WidgetNode::Column {
                                    id: "root".into(),
                                    children: vec![WidgetNode::Text {
                                        id: "msg".into(),
                                        text: "Cluster Health Details".into(),
                                    }],
                                },
                            )
                        })),
                        ..Default::default()
                    })
                    .unwrap(),
                },
            ],
            ..Default::default()
        }
    }

    #[test]
    fn status_widget_sorting_visibility_and_live_updates() -> Result<(), String> {
        #[component]
        fn UnitHost() -> impl IntoElement {
            crate::projects::test_scope();
            init_i18n(LanguageOption::En);
            let mut catalog = base_catalog();
            catalog.extensions.push(Extension {
                id: "demo.alpha".into(),
                plugin_id: "demo".into(),
                point: "ui.statusBarWidget".into(),
                version: 1,
                executable: false,
                config: serde_json::json!({
                    "title": "Alpha",
                    "alignment": "right",
                    "priority": 25
                }),
            });
            let svc = Arc::new(StatusService::new(catalog));
            super::super::controller::set_test_service(svc);
            let right_ids: Vec<_> = visible_widgets(Some(StatusBarAlignment::Right))
                .into_iter()
                .map(|w| w.id)
                .collect();
            assert_eq!(right_ids, vec!["demo.alpha", "demo.build"]);
            let left_ids: Vec<_> = visible_widgets(Some(StatusBarAlignment::Left))
                .into_iter()
                .map(|w| w.id)
                .collect();
            assert_eq!(left_ids, vec!["demo.health"]);

            apply_live_update(PluginStatusBarUpdate {
                plugin_id: "demo".into(),
                widget_id: "demo.alpha".into(),
                generation: 1,
                state: serde_json::json!({
                    "text": "Hidden",
                    "visible": false
                }),
            });
            let after_hide: Vec<_> = visible_widgets(Some(StatusBarAlignment::Right))
                .into_iter()
                .map(|w| w.id)
                .collect();
            assert_eq!(after_hide, vec!["demo.build"]);

            retire_all();
            assert!(visible_widgets(None).is_empty());
            view().child(text("STATUS_UNIT_OK"))
        }
        let mut app = Headless::start(EngineConfig::new(windowed_root::<UnitHost>())).unwrap();
        app.wait_for("STATUS_UNIT_OK")
    }

    static STATUS_SVC: Mutex<Option<Arc<StatusService>>> = Mutex::new(None);

    #[component]
    fn StatusHarness() -> impl IntoElement {
        crate::projects::test_scope();
        crate::theme::apply_ide_theme();
        init_i18n(LanguageOption::En);
        crate::plugins::initialize();
        let svc = STATUS_SVC.lock().unwrap().as_ref().unwrap().clone();
        super::super::controller::set_test_service(svc.clone());
        apply_live_update(PluginStatusBarUpdate {
            plugin_id: "demo".into(),
            widget_id: "demo.health".into(),
            generation: 1,
            state: serde_json::json!({
                "text": "Health Warn",
                "tone": "warning",
                "tooltip_markdown": "**Latency**: `18ms`",
                "popover": {
                    "panel_v2": PanelV2::new(
                        "Cluster Health",
                        WidgetNode::Column {
                            id: "root".into(),
                            children: vec![WidgetNode::Text {
                                id: "msg".into(),
                                text: "Cluster Health Details".into(),
                            }],
                        },
                    )
                }
            }),
        });
        view()
            .size_full()
            .flex_col()
            .justify_between()
            .p_4()
            .child(
                view()
                    .flex_row()
                    .gap_2()
                    .child(crate::controls::secondary_button("Alert Error", {
                        let svc = svc.clone();
                        move || {
                            svc.events
                                .lock()
                                .unwrap()
                                .push(PluginUiEvent::StatusBarWidget(PluginStatusBarUpdate {
                                    plugin_id: "demo".into(),
                                    widget_id: "demo.health".into(),
                                    generation: 1,
                                    state: serde_json::json!({
                                        "text": "Health Down",
                                        "tone": "error",
                                        "tooltip_markdown": "**Latency**: `timeout`"
                                    }),
                                }));
                            super::super::controller::poll_host_events();
                        }
                    }))
                    .child(crate::controls::secondary_button("Disable Plugin", {
                        let svc = svc;
                        move || {
                            {
                                let mut cat = svc.catalog.lock().unwrap();
                                cat.generation += 1;
                                cat.extensions.clear();
                                cat.plugins[0].enabled = false;
                            }
                            super::super::controller::refresh_catalog();
                        }
                    })),
            )
            .child(
                view()
                    .w_full()
                    .flex_row()
                    .justify_between()
                    .child(status_bar_widgets(Some(StatusBarAlignment::Left)))
                    .child(status_bar_widgets(Some(StatusBarAlignment::Right))),
            )
    }

    #[test]
    fn status_bar_widgets_render_tones_spinner_tooltips_commands_and_popover() -> Result<(), String>
    {
        let mut light_warn_bg = None;
        let mut dark_warn_bg = None;
        for scheme in [ColorScheme::Light, ColorScheme::Dark] {
            *STATUS_SVC.lock().unwrap() = Some(Arc::new(StatusService::new(base_catalog())));
            let mut config = EngineConfig::new(windowed_root::<StatusHarness>());
            config.environment.os = nsh_core::platform::Os::MacOs;
            config.environment.color_scheme = scheme;
            config.viewport = Size::new(px(900.), px(460.));
            let mut app = Headless::start(config).unwrap();

            app.wait_for("id:plugin-status-widget-demo.build")?;
            app.wait_for("id:plugin-status-widget-demo.health")?;
            app.wait_for("Build")?;
            app.wait_for("Health Warn")?;

            let warn_bg = app
                .screen()
                .view_style("id:plugin-status-widget-demo.health")?
                .and_then(|s| s.background_color);
            assert!(warn_bg.is_some());
            if scheme == ColorScheme::Light {
                light_warn_bg = warn_bg;
            } else {
                dark_warn_bg = warn_bg;
            }

            // Plain tooltip on build widget + Markdown tooltip on health widget
            app.hover("id:plugin-status-widget-demo.build")?;
            app.wait_for("Click to trigger build")?;
            app.hover("id:plugin-status-widget-demo.health")?;
            app.wait_for("Latency: 18ms")?;

            // Clicking build widget dispatches command and switches text + spinner + markdown tooltip
            app.press("id:plugin-status-widget-demo.build")?;
            app.wait_for("Building...")?;

            // Clicking health widget opens anchored PanelV2 popover; Escape closes it
            app.press("id:plugin-status-widget-demo.health")?;
            app.wait_for("Cluster Health Details")?;
            app.press_key("escape")?;
            app.wait_for_gone("Cluster Health Details", Duration::from_secs(1))?;

            // Live HostCall event updates tone to Error and changes pill styling
            app.press("Alert Error")?;
            app.wait_for("Health Down")?;
            let err_bg = app
                .screen()
                .view_style("id:plugin-status-widget-demo.health")?
                .and_then(|s| s.background_color);
            assert_ne!(err_bg, warn_bg);

            // Disabling plugin cleans up status bar widgets
            app.press("Disable Plugin")?;
            app.wait_for_gone("id:plugin-status-widget-demo.build", Duration::from_secs(1))?;
            app.wait_for_gone(
                "id:plugin-status-widget-demo.health",
                Duration::from_secs(1),
            )?;
        }
        assert_ne!(light_warn_bg, dark_warn_bg);
        Ok(())
    }
}
