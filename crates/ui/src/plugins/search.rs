//! Shared action palette and Search Everywhere. All sources dispatch through
//! the same store functions as the editor, project tree and native menus.
use super::{
    commands::{palette_actions, run_from_palette},
    controller::show,
};
use crate::{
    controls::{item_background, lucide_icon, secondary_button, text_field},
    i18n::{tr, tr_string},
    icons::Lucide,
    store, workbench,
};
use nsh_base::{button, theme};
use nsh_core::{
    keymap::{Keystroke, OverFocused, When},
    prelude::*,
};
use std::path::PathBuf;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Scope {
    All,
    Files,
    Symbols,
    Actions,
    Settings,
}

impl Scope {
    const TABS: [(Self, &'static str); 5] = [
        (Self::All, "workbench.all"),
        (Self::Files, "workbench.files"),
        (Self::Symbols, "workbench.symbols"),
        (Self::Actions, "workbench.actions"),
        (Self::Settings, "menu.settings"),
    ];
    fn includes(self, scope: Self) -> bool {
        self == Self::All || self == scope
    }
}

#[derive(Clone, PartialEq)]
enum Target {
    File(PathBuf),
    Symbol(PathBuf, u32, u32),
    Command(usize),
    Plugin(String),
}

#[derive(Clone, PartialEq)]
struct Row {
    label: String,
    detail: String,
    target: Target,
    enabled: bool,
}

impl Row {
    fn run(&self) {
        if !self.enabled {
            return;
        }
        if let Target::Plugin(id) = &self.target {
            return run_from_palette(id);
        }
        show(None);
        match &self.target {
            Target::File(path) => {
                if let Some(index) = store::search_file_index(path) {
                    crate::editor::activate_file(index)
                }
            }
            Target::Symbol(path, row, col) => {
                store::open_diagnostic_location(path.clone(), *row, *col)
            }
            Target::Command(index) => {
                let action = &workbench::ACTIONS[*index];
                if (action.enabled)() {
                    (action.run)()
                }
            }
            Target::Plugin(_) => unreachable!(),
        }
    }
}

// Prefer exact matches, then prefixes, substrings and finally compact
// subsequences. A name match should beat the same text deep in a path.
fn score(query: &str, text: &str) -> Option<usize> {
    if query.is_empty() {
        return Some(0);
    }
    let lower = text.to_lowercase();
    if lower == query {
        return Some(0);
    }
    if lower.starts_with(query) {
        return Some(1);
    }
    if let Some(pos) = lower.find(query) {
        return Some(2 + pos.min(50));
    }
    let mut chars = lower.chars().enumerate();
    let mut end = 0;
    for needle in query.chars().filter(|c| !c.is_whitespace()) {
        end = chars.find(|(_, c)| *c == needle)?.0;
    }
    Some(60 + end)
}

fn results(scope: Scope, raw: &str, files: &[(String, PathBuf)], limit: usize) -> (Vec<Row>, bool) {
    let query = raw.trim().to_lowercase();
    let mut hits = Vec::new();
    if scope.includes(Scope::Files) {
        for (path, file) in files {
            let name = path.rsplit(['/', '\\']).next().unwrap_or(path);
            let Some(rank) = score(&query, name).or_else(|| score(&query, path).map(|v| v + 40))
            else {
                continue;
            };
            hits.push((
                rank,
                Row {
                    label: name.to_owned(),
                    detail: path.clone(),
                    target: Target::File(file.clone()),
                    enabled: true,
                },
            ));
            if query.is_empty() && hits.len() > limit {
                break;
            }
        }
    }
    if scope.includes(Scope::Symbols) {
        for symbol in store::workspace_symbol_results() {
            let Some(rank) = score(&query, &symbol.name) else {
                continue;
            };
            hits.push((
                rank,
                Row {
                    label: symbol.name,
                    detail: format!("{}:{}", symbol.file.display(), symbol.range.start.line + 1),
                    target: Target::Symbol(
                        symbol.file,
                        symbol.range.start.line + 1,
                        symbol.range.start.column + 1,
                    ),
                    enabled: true,
                },
            ));
        }
    }
    if scope.includes(Scope::Actions) {
        for plugin in palette_actions() {
            let label = plugin
                .command
                .localized_title(store::ui_language().tag())
                .to_owned();
            let Some(rank) = score(&query, &label).or_else(|| score(&query, &plugin.command.id))
            else {
                continue;
            };
            hits.push((
                rank,
                Row {
                    label,
                    detail: format!(
                        "{}   {}",
                        plugin.command.plugin_id, plugin.command.keybinding
                    ),
                    target: Target::Plugin(plugin.command.id),
                    enabled: plugin.enabled,
                },
            ));
        }
    }
    for (index, action) in workbench::ACTIONS.iter().enumerate() {
        if scope == Scope::Settings {
            if action.group != "menu.settings" {
                continue;
            }
        } else if !scope.includes(Scope::Actions) {
            continue;
        }
        let label = nsh_core::t!(action.id);
        let group = nsh_core::t!(action.group);
        let Some(rank) = score(&query, &label)
            .or_else(|| score(&query, &format!("{group} {label}")).map(|v| v + 15))
            .or_else(|| score(&query, action.id).map(|v| v + 20))
        else {
            continue;
        };
        let shortcut = workbench::shortcut(action.id)
            .and_then(|key| Keystroke::parse_with(&key, apple_keys()).ok())
            .map(|key| key.label(os(), apple_keys()))
            .unwrap_or_default();
        hits.push((
            rank,
            Row {
                label,
                detail: format!("{group}   {shortcut}"),
                target: Target::Command(index),
                enabled: (action.enabled)(),
            },
        ));
    }
    hits.sort_by_key(|(rank, row)| (!row.enabled, *rank));
    let more = hits.len() > limit;
    (
        hits.into_iter().take(limit).map(|(_, row)| row).collect(),
        more,
    )
}

const ROW_HEIGHT: f32 = 29.;

fn visible_offset(index: usize, offset: f32, height: f32) -> f32 {
    let top = index as f32 * ROW_HEIGHT;
    // Move only when the selected row crosses a viewport edge.
    offset.clamp((top + ROW_HEIGHT - height.max(ROW_HEIGHT)).max(0.), top)
}

pub(super) fn palette(everywhere: bool) -> impl IntoElement {
    const PAGE: usize = 60;
    let scope = signal(if everywhere {
        Scope::All
    } else {
        Scope::Actions
    });
    let query = signal(String::new());
    let selected = signal(0usize);
    let limit = signal(PAGE);
    let results_view = element_ref();
    let height = signal(0_f32);
    let offset = signal(0_f32);
    let scroll_to = move |y: f32| {
        offset.set(y);
        results_view.scroll_to(nsh_core::geometry::point(px(0.), px(y)), false);
    };
    let reset = move || {
        selected.set(0);
        limit.set(PAGE);
        scroll_to(0.);
    };
    let files = if everywhere {
        store::search_files()
    } else {
        Vec::new()
    };
    let model = computed(move || results(scope.get(), &query.get(), &files, limit.get()));
    for (key, back) in [("up", true), ("down", false)] {
        nsh_core::element::on_key_with(
            key,
            nsh_core::element::KeyOptions {
                when: When::Always,
                over_focused: OverFocused::Always,
                ..Default::default()
            },
            move |_| {
                let len = model.with(|(rows, _)| rows.len());
                if len > 0 {
                    let next = (selected.get_untracked() + if back { len - 1 } else { 1 }) % len;
                    selected.set(next);
                    let current = offset.get_untracked();
                    let y = visible_offset(next, current, height.get_untracked());
                    if y != current {
                        scroll_to(y);
                    }
                }
            },
        );
    }
    let mut body = view()
        .w_full()
        .flex_1()
        .min_h(px(0.))
        .min_w(px(0.))
        .px_3()
        .py_2()
        .flex_col()
        .gap_2();
    let field = element_ref();
    if everywhere {
        let switch = move |tab| {
            scope.set(tab);
            reset();
            field.focus();
        };
        for (key, back) in [("tab", false), ("shift+tab", true)] {
            nsh_core::element::on_key_with(
                key,
                nsh_core::element::KeyOptions {
                    when: When::Always,
                    over_focused: OverFocused::Always,
                    ..Default::default()
                },
                move |_| {
                    let current = Scope::TABS
                        .iter()
                        .position(|(tab, _)| *tab == scope.get())
                        .unwrap_or_default();
                    let count = Scope::TABS.len();
                    let next = (current + if back { count - 1 } else { 1 }) % count;
                    switch(Scope::TABS[next].0);
                },
            );
        }
        let mut tabs = view().flex_row().items_center().gap_1();
        for (tab, label) in Scope::TABS {
            let active = move || scope.get() == tab;
            tabs = tabs.child(
                button()
                    .selected(active)
                    .h(px(28.))
                    .px_2()
                    .border_b_1()
                    .border_color(move || {
                        if active() {
                            theme().ring
                        } else {
                            theme().background
                        }
                    })
                    .hover(|s| s.bg(|| theme().accent))
                    .on_press(move || switch(tab))
                    .child(
                        text(tr(label))
                            .text_size(px(13.))
                            .text_color(|| theme().foreground),
                    ),
            );
        }
        body = body.child(tabs);
    }
    body.child(
        text_field()
            .w_full()
            .test_id("workbench.query")
            .element_ref(&field)
            .auto_focus(true)
            .placeholder(tr_string(if everywhere {
                "workbench.search"
            } else {
                "workbench.command_query"
            }))
            .value(move || query.get())
            .on_change(move |next: &str| {
                reset();
                query.set(next.to_owned());
                if everywhere {
                    store::set_workspace_symbol_query(next.to_owned());
                }
            })
            .on_submit(move |_: &str| {
                if let Some(row) = model.with(|(rows, _)| rows.get(selected.get()).cloned()) {
                    row.run()
                }
            }),
    )
    .child(
        scroll()
            .element_ref(&results_view)
            .test_id("workbench.results")
            .on_layout(move |bounds: &Bounds<Points>| height.set(bounds.size.height.0))
            .on_scroll(move |event: &nsh_core::element::ScrollEvent| offset.set(event.offset.y.0))
            .w_full()
            .flex_1()
            .min_h(px(0.))
            .child(dynamic(move || {
                let (rows, more) = model.get();
                if rows.is_empty() {
                    return vec![
                        text(tr("plugins.no_matches"))
                            .text_color(|| theme().muted_foreground)
                            .into_element(),
                    ];
                }
                let mut items = Vec::new();
                for (index, row) in rows.into_iter().enumerate() {
                    let icon = match &row.target {
                        Target::File(_) => Lucide::FileText,
                        Target::Symbol(..) => Lucide::Search,
                        Target::Command(i) if workbench::ACTIONS[*i].group == "menu.settings" => {
                            Lucide::Settings
                        }
                        Target::Command(_) => Lucide::Play,
                        Target::Plugin(_) => Lucide::Puzzle,
                    };
                    let active = move || selected.get() == index;
                    let tint = move || {
                        if active() {
                            theme().sidebar_primary_foreground
                        } else {
                            theme().foreground
                        }
                    };
                    let detail = move || {
                        if active() {
                            theme().sidebar_primary_foreground
                        } else {
                            theme().muted_foreground
                        }
                    };
                    items.push(
                        view()
                            .h(px(ROW_HEIGHT))
                            .flex_shrink_0()
                            .w_full()
                            .child(
                                button()
                                    .w_full()
                                    .px_2()
                                    .h(px(ROW_HEIGHT))
                                    .test_id(&format!("workbench.result-{index}"))
                                    .flex_row()
                                    .items_center()
                                    .gap_2()
                                    .selected(active)
                                    .disabled(!row.enabled)
                                    .opacity(if row.enabled { 1. } else { 0.5 })
                                    .bg(move || item_background(active(), false))
                                    .hover(move |s| s.bg(move || item_background(active(), true)))
                                    .child(lucide_icon(icon, 15., move || color(tint())))
                                    .child(
                                        text(SharedString::from(row.label.clone()))
                                            .text_size(px(13.))
                                            .text_color(tint)
                                            .truncate(),
                                    )
                                    .child(view().flex_1())
                                    .child(
                                        text(SharedString::from(row.detail.clone()))
                                            .min_w(px(0.))
                                            .max_w(relative(0.56))
                                            .truncate()
                                            .text_color(detail)
                                            .text_size(px(12.)),
                                    )
                                    .on_press(move || row.run()),
                            )
                            .into_element(),
                    );
                }
                if more {
                    items.push(
                        secondary_button(tr("workbench.more"), move || {
                            limit.update(|n| *n += PAGE);
                            field.focus()
                        })
                        .into_element(),
                    )
                }
                items
            })),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn keyboard_scroll_keeps_the_selected_row_visible_in_both_directions() {
        let height = ROW_HEIGHT * 4. + 5.;
        assert_eq!(visible_offset(3, 0., height), 0.);
        let offset = visible_offset(4, 0., height);
        assert_eq!(offset, ROW_HEIGHT - 5.);
        assert_eq!(visible_offset(1, offset, height), offset);
        assert_eq!(visible_offset(0, offset, height), 0.);
        let last = visible_offset(59, 0., height);
        assert_eq!(last, 60. * ROW_HEIGHT - height);
        assert_eq!(visible_offset(0, last, height), 0.);
        assert_eq!(visible_offset(7, 350., height), 7. * ROW_HEIGHT);
    }

    #[test]
    fn fuzzy_search_ranks_names_before_subsequences() {
        assert_eq!(score("demo", "Demo"), Some(0));
        assert!(score("demo", "DemoApp") < score("demo", "DevEco Model"));
        assert!(score("dmo", "DemoApp").is_some());
        assert!(score("设置", "快捷键设置").is_some());
        assert!(score("omd", "DemoApp").is_none());
    }
}

#[cfg(test)]
mod headless {
    use super::*;

    #[component]
    fn Navigation() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::LanguageOption::En);
        crate::plugins::initialize();
        store::seed_plugin_editor();
        crate::plugins::bind_shortcuts();
        view()
            .size_full()
            .flex_col()
            .child(text(|| {
                format!("selected {:?}", store::active_file_index())
            }))
            .child(text(|| format!("panel {:?}", store::settings_page())))
            .child(crate::plugins::plugin_window())
    }

    #[test]
    fn arrows_scroll_results_and_wrap_without_blurring_the_query() -> Result<(), String> {
        let mut config = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<Navigation>());
        config.viewport = nsh_engine::Size::new(px(1100.), px(700.));
        let mut ui = nsh_testing::Headless::start(config).unwrap();
        ui.wait_for("selected Some(0)")?;
        ui.press_key("mod+p")?;
        ui.wait_for("id:workbench.query")?;
        let first = "id:workbench.result-0";
        let last = "id:workbench.result-59";
        ui.press_key("up")?;
        assert!(ui.screen().selected(last)?);
        assert!(!ui.screen().layout(last)?.unwrap().clipped);
        ui.press_key("down")?;
        assert!(ui.screen().selected(first)?);
        assert!(!ui.screen().layout(first)?.unwrap().clipped);
        ui.press_key("up")?;
        ui.type_text("id:workbench.query", "inctrs")?;
        assert!(ui.screen().selected(first)?);
        assert!(!ui.screen().layout(first)?.unwrap().clipped);
        ui.press_key("enter")?;
        ui.wait_for("selected Some(1)")
    }

    #[test]
    fn fuzzy_open_and_command_palette_dispatch_to_the_workspace() -> Result<(), String> {
        let mut config = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<Navigation>());
        config.viewport = nsh_engine::Size::new(px(1100.), px(700.));
        let mut ui = nsh_testing::Headless::start(config).unwrap();
        ui.wait_for("selected Some(0)")?;
        ui.press_key("mod+p")?;
        ui.wait_for("id:workbench.query")?;
        ui.type_text("id:workbench.query", "inctrs")?;
        ui.wait_for("inactive.rs")?;
        ui.press_key("enter")?;
        ui.wait_for("selected Some(1)")?;
        ui.press_key("mod+shift+p")?;
        ui.wait_for("id:workbench.query")?;
        ui.type_text("id:workbench.query", "kymp")?;
        ui.wait_for("Keymap")?;
        ui.press("Keymap")?;
        ui.wait_for("panel Keymap")
    }
}
