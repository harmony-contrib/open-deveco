//! Shared action palette and Search Everywhere. All sources dispatch through
//! the same store functions as the editor, project tree and native menus.
use super::{
    commands::{palette_actions, run_from_palette},
    controller::{background_task, catalog, show},
};
use crate::{
    controls::{
        button, field_frame, inline_input, item_background, lucide_icon, option_checkbox,
        secondary_button,
    },
    i18n::tr,
    icons::Lucide,
    store, workbench,
};
use nsh_base::{
    editor::{EditorPosition, EditorSelection},
    theme,
};
use nsh_core::{
    keymap::{Keystroke, OverFocused, When},
    prelude::*,
};
use open_deveco_core::plugin::ui::{
    SearchEverywhereConfig, SearchEverywhereItem, SearchEverywhereMode, SearchEverywhereResponse,
};
use open_deveco_core::plugin::{Catalog, Extension, Request};
use open_deveco_core::{CompletionKind, WorkspaceSearchMatch};
use std::{cell::Cell, path::PathBuf, rc::Rc, time::Duration};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Scope {
    All,
    Classes,
    Files,
    Symbols,
    Actions,
    Text,
    Settings,
    Plugin(usize),
}

impl Scope {
    const TABS: [(Self, &'static str); 7] = [
        (Self::All, "workbench.all"),
        (Self::Classes, "workbench.classes"),
        (Self::Files, "workbench.files"),
        (Self::Symbols, "workbench.symbols"),
        (Self::Actions, "workbench.actions"),
        (Self::Text, "workbench.text"),
        (Self::Settings, "workbench.settings"),
    ];
    fn resolve(self, query: &str) -> (Self, &str) {
        if self == Self::All
            && let Some(command) = query.strip_prefix('/')
        {
            return (Self::Actions, command);
        }
        (self, query)
    }

    fn is_plugin(self) -> bool {
        matches!(self, Self::Plugin(_))
    }

    fn includes(self, scope: Self) -> bool {
        self == Self::All || self == scope
    }
}

#[derive(Clone, PartialEq)]
enum Target {
    File(PathBuf),
    Location(PathBuf, u32, u32),
    Command(usize),
    Plugin(String),
    PluginSearch {
        provider: String,
        path: Option<PathBuf>,
        line: u32,
        column: u32,
        command: Option<String>,
    },
}

#[derive(Clone, PartialEq)]
struct Row {
    label: String,
    detail: String,
    shortcut: String,
    target: Target,
    enabled: bool,
}

impl Row {
    fn status(&self) -> String {
        match &self.target {
            Target::File(_) if self.detail.is_empty() => self.label.clone(),
            Target::File(_) => format!("{}/{}", self.detail, self.label),
            Target::PluginSearch {
                path: Some(path),
                line,
                column,
                ..
            } => format!("{}:{}:{}", path.display(), line, column),
            _ => self.detail.clone(),
        }
    }

    fn split_index(&self) -> Option<usize> {
        match &self.target {
            Target::File(path) | Target::Location(path, ..) => {
                store::search_file_index(path).filter(|&index| store::can_split_tab(index))
            }
            _ => None,
        }
    }

    fn preview(&self) {
        if let Target::PluginSearch {
            path: Some(path),
            line,
            column,
            ..
        } = &self.target
        {
            super::app_owner().run(|| {
                store::open_diagnostic_location(path.clone(), *line, *column);
            });
        }
    }

    fn click(&self, clicks: u32) {
        if matches!(&self.target, Target::PluginSearch { .. }) {
            if clicks >= 2 {
                self.run();
            } else {
                self.preview();
            }
        } else {
            self.run();
        }
    }

    fn split(&self) {
        super::app_owner().run(|| self.split_in_project())
    }

    fn split_in_project(&self) {
        let Some(index) = self.split_index() else {
            return;
        };
        let position = match self.target {
            Target::Location(_, line, column) => Some(EditorPosition::new(
                line.saturating_sub(1),
                column.saturating_sub(1),
            )),
            _ => None,
        };
        show(None);
        store::split_tab(index, store::SplitDirection::Right);
        crate::projects::after_render(move || {
            if store::split_file_index() == Some(index)
                && let Some((_, api)) = super::EditorTarget::Split.api()
            {
                if let Some(pos) = position {
                    api.scroll_to_line(pos.line);
                    api.set_selections(vec![EditorSelection::caret(pos)]);
                }
                api.focus();
            }
        });
    }

    fn run(&self) {
        if !self.enabled {
            return;
        }
        if let Target::Plugin(id) = &self.target {
            return run_from_palette(id);
        }
        // Dismissing the chooser tears down the result row. Resolve files,
        // locations and commands against the window that opened it.
        super::app_owner().run(|| self.run_in_project())
    }

    fn run_in_project(&self) {
        show(None);
        match &self.target {
            Target::File(path) => {
                if let Some(index) = store::search_file_index(path) {
                    crate::editor::activate_file(index)
                }
            }
            Target::Location(path, row, col) => {
                store::open_diagnostic_location(path.clone(), *row, *col)
            }
            Target::Command(index) => {
                let action = &workbench::ACTIONS[*index];
                if (action.enabled)() {
                    (action.run)()
                }
            }
            Target::PluginSearch {
                provider,
                path,
                line,
                column,
                command,
            } => {
                if let Some(command) = command
                    && super::project_view::run_provider_command(provider, command)
                {
                    return;
                }
                if let Some(path) = path {
                    store::open_diagnostic_location(path.clone(), (*line).max(1), (*column).max(1));
                }
            }
            Target::Plugin(_) => unreachable!(),
        }
    }
}

// Prefer exact matches, then prefixes, substrings and finally compact
// subsequences. A name match should beat the same text deep in a path.
pub(crate) fn score(query: &str, text: &str) -> Option<usize> {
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

fn text_results(hits: Vec<WorkspaceSearchMatch>, limit: usize) -> (Vec<Row>, bool) {
    let more = hits.len() > limit;
    let rows = hits
        .into_iter()
        .take(limit)
        .map(|hit| Row {
            label: hit.preview.trim().to_owned(),
            detail: format!("{}:{}:{}", hit.relative_path, hit.line, hit.column),
            shortcut: String::new(),
            target: Target::Location(hit.full_path, hit.line, hit.column),
            enabled: true,
        })
        .collect();
    (rows, more)
}

fn search_providers(
    catalog: &Catalog,
    mode: SearchEverywhereMode,
) -> Vec<(&Extension, SearchEverywhereConfig)> {
    catalog
        .extensions
        .iter()
        .filter(|entry| {
            entry.point == "ui.searchEverywhere"
                && entry.version == 1
                && entry.executable
                && catalog.has_permission(&entry.plugin_id, "extension.ui.searchEverywhere")
        })
        .filter_map(|entry| {
            let config =
                serde_json::from_value::<SearchEverywhereConfig>(entry.config.clone()).ok()?;
            config.validate().ok()?;
            (config.mode == mode).then_some((entry, config))
        })
        .collect()
}

fn plugin_search_rows(
    items: Vec<SearchEverywhereItem>,
    provider: &str,
    catalog: &Catalog,
    root: &std::path::Path,
) -> Vec<Row> {
    items
        .into_iter()
        .filter_map(|item| {
            let command = (!item.command.is_empty()).then(|| {
                catalog
                    .commands
                    .iter()
                    .any(|entry| entry.id == item.command && entry.plugin_id == provider)
                    .then(|| item.command.clone())
            });
            let command = command.flatten();
            if command.is_none() && item.path.is_empty() {
                return None;
            }
            let path = (!item.path.is_empty()).then(|| root.join(&item.path));
            let detail = if !item.subtitle.is_empty() {
                item.subtitle.clone()
            } else if !item.path.is_empty() {
                item.path.clone()
            } else {
                provider.to_owned()
            };
            Some(Row {
                label: item.title,
                detail,
                shortcut: String::new(),
                target: Target::PluginSearch {
                    provider: provider.to_owned(),
                    path,
                    line: item.line.max(1),
                    column: item.column.max(1),
                    command,
                },
                enabled: true,
            })
        })
        .collect()
}

fn results(
    scope: Scope,
    raw: &str,
    files: &[(String, PathBuf)],
    limit: usize,
    include_disabled: bool,
    shortcuts: &std::collections::HashMap<String, String>,
) -> (Vec<Row>, bool) {
    let query = raw.trim().to_lowercase();
    let mut hits = Vec::new();
    if scope.includes(Scope::Files) {
        for (path, file) in files {
            let (dir, name) = path.rsplit_once(['/', '\\']).unwrap_or(("", path));
            let Some(rank) = score(&query, name).or_else(|| score(&query, path).map(|v| v + 40))
            else {
                continue;
            };
            hits.push((
                rank,
                Row {
                    label: name.to_owned(),
                    detail: dir.replace('\\', "/"),
                    shortcut: String::new(),
                    target: Target::File(file.clone()),
                    enabled: true,
                },
            ));
            if query.is_empty() && hits.len() > limit {
                break;
            }
        }
    }
    if scope.includes(Scope::Symbols) || scope == Scope::Classes {
        let root = store::current_project_root();
        for symbol in store::workspace_symbol_results() {
            if scope == Scope::Classes
                && !matches!(
                    symbol.kind,
                    CompletionKind::Class | CompletionKind::Struct | CompletionKind::Interface
                )
            {
                continue;
            }
            let Some(rank) = score(&query, &symbol.name) else {
                continue;
            };
            hits.push((
                rank,
                Row {
                    label: symbol.name,
                    detail: format!(
                        "{}:{}",
                        symbol
                            .file
                            .strip_prefix(&root)
                            .unwrap_or(&symbol.file)
                            .display(),
                        symbol.range.start.line + 1
                    ),
                    shortcut: String::new(),
                    target: Target::Location(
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
            if !include_disabled && !plugin.enabled {
                continue;
            }
            let label = plugin
                .command
                .localized_title(store::ui_language().tag())
                .to_owned();
            let Some(rank) = score(&query, &label).or_else(|| score(&query, &plugin.command.id))
            else {
                continue;
            };
            let description = plugin
                .command
                .localized_description(store::ui_language().tag());
            hits.push((
                rank,
                Row {
                    label,
                    detail: if description.trim().is_empty() {
                        plugin.command.plugin_id
                    } else {
                        description.to_owned()
                    },
                    shortcut: shortcuts
                        .get(&plugin.command.id)
                        .cloned()
                        .unwrap_or_default(),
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
        let enabled = (action.enabled)();
        if !enabled && !include_disabled {
            continue;
        }
        let shortcut = workbench::shortcut(action.id)
            .and_then(|key| Keystroke::parse_with(&key, apple_keys()).ok())
            .map(|key| key.label(os(), apple_keys()))
            .unwrap_or_default();
        hits.push((
            rank,
            Row {
                label,
                detail: group,
                shortcut,
                target: Target::Command(index),
                enabled,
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

pub(super) const ROW_HEIGHT: f32 = 29.;
const ACTION_HEIGHT: f32 = 24.;

pub(super) fn visible_offset(index: usize, offset: f32, height: f32) -> f32 {
    result_offset(index, offset, height, ROW_HEIGHT)
}

fn result_offset(index: usize, offset: f32, height: f32, row_height: f32) -> f32 {
    let top = index as f32 * row_height;
    // Move only when the selected row crosses a viewport edge.
    offset.clamp((top + row_height - height.max(row_height)).max(0.), top)
}

// Mark the matched part of the selected action, retaining the original case.
// Case conversion can expand a character, so never slice the original label
// at a byte offset in its lowercase form.
fn match_parts<'a>(label: &'a str, term: &str) -> Option<(&'a str, &'a str, &'a str)> {
    if term.is_empty() {
        return None;
    }
    let lower = label.to_lowercase();
    let start = lower.find(term)?;
    let mut offsets = label
        .char_indices()
        .map(|(byte, _)| byte)
        .chain([label.len()]);
    let begin = offsets.nth(lower[..start].chars().count())?;
    let end = offsets.nth(term.chars().count() - 1)?;
    let matched = &label[begin..end];
    (matched.to_lowercase() == term).then_some((&label[..begin], matched, &label[end..]))
}

fn result_label(
    label: &str,
    term: &str,
    active: impl Fn() -> bool + Copy + 'static,
) -> nsh_core::element::Text {
    let Some((before, matched, after)) = match_parts(label, term) else {
        return text(SharedString::from(label.to_owned()));
    };
    text(SharedString::from(before.to_owned()))
        .child(
            text(SharedString::from(matched.to_owned()))
                .rounded(px(2.))
                .bg(move || {
                    if active() {
                        crate::theme::warning()
                    } else {
                        AdaptiveColor::TRANSPARENT
                    }
                })
                .text_color(move || {
                    if active() {
                        theme().background
                    } else {
                        theme().foreground
                    }
                }),
        )
        .child(text(SharedString::from(after.to_owned())))
}

pub(super) fn palette(everywhere: bool) -> impl IntoElement {
    const PAGE: usize = 60;
    let row_height = if everywhere {
        ROW_HEIGHT
    } else {
        ACTION_HEIGHT
    };
    let scope = signal(if everywhere {
        Scope::All
    } else {
        Scope::Actions
    });
    // Settings remain searchable as actions in Find Action.
    let plugin_tabs = computed(|| {
        search_providers(&catalog(), SearchEverywhereMode::Tab)
            .into_iter()
            .map(|(entry, config)| {
                let title = if config.title.trim().is_empty() {
                    entry.id.clone()
                } else {
                    config.title
                };
                (entry.plugin_id.clone(), entry.id.clone(), title)
            })
            .collect::<Vec<(String, String, String)>>()
    });
    let all_tabs = move || -> Vec<(Scope, String, String)> {
        let mut tabs: Vec<(Scope, String, String)> = Scope::TABS
            .iter()
            .take(if everywhere {
                Scope::TABS.len()
            } else {
                Scope::TABS.len() - 1
            })
            .map(|(tab, key)| (*tab, nsh_core::t!(*key).to_string(), (*key).to_owned()))
            .collect();
        if everywhere {
            for (index, (_, _, title)) in plugin_tabs.get().into_iter().enumerate() {
                tabs.push((
                    Scope::Plugin(index),
                    title,
                    format!("workbench.plugin-tab-{index}"),
                ));
            }
        }
        tabs
    };
    let include_disabled = signal(false);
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
    // Opening Find Action alone need not collect every workspace path.
    let files = std::cell::OnceCell::new();
    let active_tab = computed(move || query.with(|q| scope.get().resolve(q).0));
    let matches = signal((Vec::<Row>::new(), false));
    let message = signal(String::new());
    effect(move || {
        if active_tab.get() != Scope::Text {
            return;
        }
        let q = query.get();
        let count = limit.get();
        matches.set((Vec::new(), false));
        if q.is_empty() {
            message.set(nsh_core::t!("workbench.find_text"));
            return;
        }
        message.set(nsh_core::t!("workbench.searching"));
        store::request_search_text(q, count + 1, move |result| match result {
            Ok(hits) => {
                message.set(String::new());
                matches.set(text_results(hits, count));
            }
            Err(error) => message.set(error),
        });
        cleanup(store::cancel_search_text);
    });
    let plugin_matches = signal(Vec::<Row>::new());
    let plugin_request = Rc::new(Cell::new(0u64));
    effect(move || {
        let tab = active_tab.get();
        let q = query.get();
        let generation = catalog().generation;
        let current = catalog();
        let (providers, mode): (Vec<(String, String)>, &'static str) = if !everywhere {
            (Vec::new(), "tab")
        } else {
            match tab {
                Scope::All => (
                    search_providers(&current, SearchEverywhereMode::All)
                        .into_iter()
                        .map(|(entry, _)| (entry.plugin_id.clone(), entry.id.clone()))
                        .collect(),
                    "all",
                ),
                Scope::Plugin(index) => (
                    search_providers(&current, SearchEverywhereMode::Tab)
                        .into_iter()
                        .nth(index)
                        .map(|(entry, _)| vec![(entry.plugin_id.clone(), entry.id.clone())])
                        .unwrap_or_default(),
                    "tab",
                ),
                _ => (Vec::new(), "tab"),
            }
        };
        let term = q.trim().to_owned();
        let seq = plugin_request.get() + 1;
        plugin_request.set(seq);
        plugin_matches.set(Vec::new());
        if providers.is_empty() || term.is_empty() {
            return;
        }
        let root = store::current_project_root_untracked();
        let timer_seq = plugin_request.clone();
        super::app_owner().run(move || {
            spawn(async move {
                nsh_core::element::timer(Duration::from_millis(90)).await;
                if timer_seq.get() != seq {
                    return;
                }
                background_task(
                    move |service| {
                        let snapshot = service.catalog();
                        let mut rows = Vec::new();
                        for (provider, id) in providers {
                            let request = Request {
                                generation,
                                kind: "extension".into(),
                                command: id.clone(),
                                data: serde_json::json!({
                                    "point": "ui.searchEverywhere",
                                    "mode": mode,
                                    "query": term,
                                    "limit": 20,
                                }),
                                ..Request::default()
                            };
                            let response = match service.invoke(request) {
                                Ok(response) => response,
                                Err(error) => {
                                    log::warn!("{id} Search Everywhere: {error}");
                                    continue;
                                }
                            };
                            let parsed = match serde_json::from_value::<SearchEverywhereResponse>(
                                response.data,
                            ) {
                                Ok(parsed) => parsed,
                                Err(error) => {
                                    log::warn!("{id} Search Everywhere reply: {error}");
                                    continue;
                                }
                            };
                            rows.extend(plugin_search_rows(
                                parsed.accepted(20),
                                &provider,
                                &snapshot,
                                &root,
                            ));
                        }
                        Ok(rows)
                    },
                    move |result| {
                        if timer_seq.get() != seq || catalog().generation != generation {
                            return;
                        }
                        match result {
                            Ok(rows) => {
                                let _ = plugin_matches.try_set(rows);
                            }
                            Err(error) => log::warn!("Search Everywhere failed: {error}"),
                        }
                    },
                );
            });
        });
    });
    let shortcuts = computed(super::commands::shortcut_labels);
    let model = computed(move || {
        if active_tab.get() == Scope::Text {
            return matches.get();
        }
        let tab = active_tab.get();
        if tab.is_plugin() {
            let rows = plugin_matches.get();
            let count = limit.get();
            let more = rows.len() > count;
            return (rows.into_iter().take(count).collect(), more);
        }
        query.with(|q| {
            let (tab, term) = scope.get().resolve(q);
            let paths = if tab.includes(Scope::Files) {
                files.get_or_init(store::search_files).as_slice()
            } else {
                &[]
            };
            let include = tab != Scope::Actions || include_disabled.get();
            let (mut rows, mut more) =
                shortcuts.with(|keys| results(tab, term, paths, limit.get(), include, keys));
            if everywhere && tab == Scope::All {
                let plugin_rows = plugin_matches.get();
                if !plugin_rows.is_empty() {
                    let count = limit.get();
                    rows.extend(plugin_rows);
                    more = rows.len() > count;
                    rows.truncate(count);
                }
            }
            (rows, more)
        })
    });
    let current_row = computed(move || model.with(|(rows, _)| rows.get(selected.get()).cloned()));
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
                let len = model.with(|(rows, _)| rows.len());
                if len > 0 {
                    let next = (selected.get_untracked() + if back { len - 1 } else { 1 }) % len;
                    selected.set(next);
                    let current = offset.get_untracked();
                    let y = result_offset(next, current, height.get_untracked(), row_height);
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
        .flex_col()
        .gap_1p5();
    let field = element_ref();
    let more_button = element_ref();
    let split_button = element_ref();
    crate::controls::viewport::reveal_field(field);
    // The editor can still own native focus when a child window is built.
    // Transfer it after the query field is mounted, just as on tab changes.
    nsh_core::element::after_render(move || field.focus());
    let scopes = {
        let switch = move |tab: Scope| {
            let current = query.get_untracked();
            let (_, term) = scope.get_untracked().resolve(&current);
            if term != current {
                query.set(term.to_owned());
            }
            if matches!(tab, Scope::All | Scope::Classes | Scope::Symbols)
                && (scope.get_untracked() == Scope::Actions
                    || store::workspace_symbol_query() != term)
            {
                store::set_workspace_symbol_query(term.to_owned());
            }
            scope.set(tab);
            reset();
            field.focus();
        };
        // Scope traversal belongs to the query. At the boundaries include
        // the available result actions, without claiming Tab in other inputs.
        #[derive(Clone, Copy, PartialEq)]
        enum Focus {
            Query,
            More,
            Split,
        }
        let focus = signal(None::<Focus>);
        for (element, part) in [
            (field, Focus::Query),
            (more_button, Focus::More),
            (split_button, Focus::Split),
        ] {
            element.on_focus_in(move || {
                focus.set(Some(part));
                if part == Focus::More {
                    element.reveal(Default::default());
                }
            });
            element.on_focus_out(move || {
                if focus.get_untracked() == Some(part) {
                    focus.set(None);
                }
            });
        }
        effect(move || {
            let Some(part) = focus.get() else { return };
            for (key, back) in [("tab", false), ("shift+tab", true)] {
                nsh_core::element::on_key_with(
                    key,
                    nsh_core::element::KeyOptions {
                        when: When::Always,
                        over_focused: OverFocused::Always,
                        ..Default::default()
                    },
                    move |_| {
                        let more = model.with_untracked(|(_, more)| *more);
                        let split = current_row.with_untracked(|row| {
                            row.as_ref().and_then(Row::split_index).is_some()
                        });
                        let tabs_now = all_tabs();
                        let current = tabs_now
                            .iter()
                            .position(|(tab, _, _)| *tab == active_tab.get_untracked())
                            .unwrap_or_default();
                        let count = tabs_now.len();
                        match (part, back) {
                            (Focus::Query, true) if current == 0 && split => split_button.focus(),
                            (Focus::Query, true) if current == 0 && more => more_button.focus(),
                            (Focus::Query, false) if current + 1 == count && more => {
                                more_button.focus()
                            }
                            (Focus::Query, false) if current + 1 == count && split => {
                                split_button.focus()
                            }
                            (Focus::Query, _) => {
                                let next = (current
                                    + if count == 0 {
                                        0
                                    } else if back {
                                        count - 1
                                    } else {
                                        1
                                    })
                                    % count.max(1);
                                if let Some((tab, _, _)) = tabs_now.get(next) {
                                    switch(*tab);
                                }
                            }
                            (Focus::More, false) if split => split_button.focus(),
                            (Focus::Split, true) if more => more_button.focus(),
                            _ => field.focus(),
                        }
                    },
                );
            }
        });
        let strip = view()
            .w_full()
            .min_h(px(40.))
            .px_2()
            .flex_row()
            .flex_wrap()
            .flex_shrink_0()
            .items_center()
            .gap_1();
        let strip = strip.child(dynamic(move || {
            all_tabs()
                .into_iter()
                .map(|(tab, label, test_id)| {
                    let active = move || active_tab.get() == tab;
                    button()
                        .test_id(&test_id)
                        .selected(active)
                        .h(px(38.))
                        .px_2()
                        .border_b(px(2.))
                        .border_color(move || {
                            if active() {
                                theme().ring
                            } else {
                                AdaptiveColor::TRANSPARENT
                            }
                        })
                        .hover(|s| s.bg(|| theme().accent))
                        .on_press(move || switch(tab))
                        .child(
                            text(SharedString::from(label))
                                .text_size(px(13.))
                                .text_color(|| theme().foreground),
                        )
                        .into_element()
                })
                .collect::<Vec<_>>()
        }));
        strip.child(view().flex_1()).child(when(
            move || active_tab.get() == Scope::Actions,
            move || {
                option_checkbox(
                    "workbench.include_disabled",
                    move || include_disabled.get(),
                    move |include| {
                        include_disabled.set(include);
                        reset();
                        field.focus();
                    },
                )
            },
        ))
    };
    body = if everywhere {
        body.child(scopes)
    } else {
        body.child(
            nsh_base::title_bar()
                .w_full()
                .flex_shrink_0()
                .bg(|| theme().sidebar)
                .child(scopes),
        )
    };
    let field_view = inline_input()
        .flex_1()
        .h(px(28.))
        .test_id("workbench.query")
        .element_ref(&field)
        .placeholder(move || match active_tab.get() {
            Scope::All | Scope::Plugin(_) => nsh_core::t!("workbench.search"),
            Scope::Actions => nsh_core::t!("workbench.command_query"),
            _ => String::new(),
        })
        .value(move || query.get())
        .on_change(move |next: &str| {
            reset();
            query.set(next.to_owned());
            if matches!(
                scope.get_untracked().resolve(next).0,
                Scope::All | Scope::Classes | Scope::Symbols
            ) {
                store::set_workspace_symbol_query(next.to_owned());
            }
        })
        .submit_behavior(SubmitBehavior::Submit)
        .on_submit(move |_: &str| {
            if let Some(row) = current_row.get() {
                row.run()
            }
        });
    body = body.child(
        view().w_full().px_2().flex_shrink_0().child(
            field_frame()
                .w_full()
                .h(px(33.))
                .border_2()
                .child(lucide_icon(Lucide::Search, 15., || {
                    color(theme().muted_foreground)
                }))
                .child(field_view),
        ),
    );
    body = body.child(
        scroll()
            .element_ref(&results_view)
            .test_id("workbench.results")
            .px_2()
            .on_layout(move |bounds: &Bounds<Points>| height.set(bounds.size.height.0))
            .on_scroll(move |event: &nsh_core::element::ScrollEvent| offset.set(event.offset.y.0))
            .w_full()
            .flex_1()
            .min_h(px(0.))
            .child(dynamic(move || {
                let (rows, more) = model.get();
                if rows.is_empty() {
                    return vec![
                        text(
                            if active_tab.get() == Scope::Text && !message.get().is_empty() {
                                message.get()
                            } else {
                                nsh_core::t!("maintenance.empty")
                            },
                        )
                        .text_color(|| theme().muted_foreground)
                        .into_element(),
                    ];
                }
                let mut items = Vec::new();
                let term = if active_tab.get() == Scope::Actions {
                    query.with(|q| scope.get().resolve(q).1.trim().to_lowercase())
                } else {
                    String::new()
                };
                for (index, row) in rows.into_iter().enumerate() {
                    let icon = match &row.target {
                        Target::File(_) => Some(Lucide::FileText),
                        Target::Location(..) => Some(Lucide::Search),
                        Target::Command(i)
                            if workbench::ACTIONS[*i].group == "menu.settings"
                                || workbench::ACTIONS[*i].id == "menu.settings" =>
                        {
                            Some(Lucide::Settings)
                        }
                        Target::Command(_) if active_tab.get() == Scope::Actions => None,
                        Target::Command(_) => Some(Lucide::Play),
                        Target::Plugin(_) | Target::PluginSearch { .. } => Some(Lucide::Puzzle),
                    };
                    let action = matches!(
                        &row.target,
                        Target::Command(_) | Target::Plugin(_) | Target::PluginSearch { .. }
                    );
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
                            .key(format!("workbench.result-item-{index}"))
                            .h(px(row_height))
                            .flex_shrink_0()
                            .w_full()
                            .child(
                                view()
                                    .key(format!("workbench.result-{index}"))
                                    .accessible(true)
                                    .focusable(true)
                                    .role(AccessibilityRole::Button)
                                    .accessibility_state(move || AccessibilityState {
                                        selected: active(),
                                        ..Default::default()
                                    })
                                    .w_full()
                                    .px_2()
                                    .h(px(row_height))
                                    .test_id(&format!("workbench.result-{index}"))
                                    .flex_row()
                                    .items_center()
                                    .gap_2()
                                    .disabled(!row.enabled)
                                    .opacity(if row.enabled { 1. } else { 0.5 })
                                    .bg(move || item_background(active(), false))
                                    .hover(move |s| s.bg(move || item_background(active(), true)))
                                    .rounded(px(4.))
                                    .child(view().size(px(15.)).child(
                                        icon.map(|icon| {
                                            lucide_icon(icon, 15., move || color(tint()))
                                        }),
                                    ))
                                    .child(
                                        result_label(&row.label, &term, active)
                                            .min_w(px(0.))
                                            .text_size(px(13.))
                                            .text_color(tint)
                                            .truncate(),
                                    )
                                    .child((!row.shortcut.is_empty()).then(|| {
                                        text(SharedString::from(row.shortcut.clone()))
                                            .text_size(px(12.))
                                            .text_color(detail)
                                    }))
                                    .child(action.then(|| view().flex_1()))
                                    .child(
                                        text(SharedString::from(row.detail.clone()))
                                            .min_w(px(0.))
                                            .max_w(relative(0.56))
                                            .truncate()
                                            .text_color(detail)
                                            .text_size(px(12.)),
                                    )
                                    .on_press(move |event: &PressEvent| {
                                        if row.enabled {
                                            row.click(event.clicks);
                                        }
                                    }),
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
                        .test_id("workbench.more")
                        .element_ref(&more_button)
                        .into_element(),
                    )
                }
                items
            })),
    );
    #[derive(Clone, PartialEq, Eq)]
    enum AssignTarget {
        Builtin(usize),
        Plugin(String),
    }
    let command = computed(move || {
        current_row.with(|row| match row.as_ref()?.target.clone() {
            Target::Command(index) => Some(AssignTarget::Builtin(index)),
            Target::Plugin(id) => Some(AssignTarget::Plugin(id)),
            Target::PluginSearch {
                command: Some(id),
                provider,
                ..
            } if catalog()
                .commands
                .iter()
                .any(|entry| entry.id == id && entry.plugin_id == provider) =>
            {
                Some(AssignTarget::Plugin(id))
            }
            _ => None,
        })
    });
    let assignable = move || {
        command.get().is_some()
            && (active_tab.get() == Scope::Actions || active_tab.get().is_plugin())
    };
    let assign = move || {
        if assignable()
            && let Some(target) = command.get_untracked()
        {
            super::app_owner().run(move || {
                show(None);
                match target {
                    AssignTarget::Builtin(index) => workbench::assign_shortcut(index),
                    AssignTarget::Plugin(id) => workbench::assign_plugin_shortcut(id),
                }
            });
        }
    };
    effect(move || {
        if assignable() {
            nsh_core::element::on_key_with(
                "alt+enter",
                nsh_core::element::KeyOptions {
                    when: When::Always,
                    over_focused: OverFocused::Always,
                    ..Default::default()
                },
                move |_| assign(),
            );
        }
    });
    body.child(
        view()
            .w_full()
            .h(px(29.))
            .px_3()
            .bg(|| theme().sidebar)
            .flex_shrink_0()
            .flex_row()
            .items_center()
            .gap_2()
            .border_t_1()
            .border_color(|| theme().border)
            .child(
                text(move || {
                    if active_tab.get() == Scope::Actions {
                        String::new()
                    } else {
                        current_row.with(|row| row.as_ref().map(Row::status).unwrap_or_default())
                    }
                })
                .flex_1()
                .min_w(px(0.))
                .truncate()
                .text_size(px(12.))
                .text_color(|| theme().muted_foreground),
            )
            .child(when(assignable, move || {
                button()
                    .test_id("workbench.assign_shortcut")
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .h(px(26.))
                    .on_press(assign)
                    .child(
                        text(tr("workbench.assign_shortcut"))
                            .text_color(|| theme().ring)
                            .text_size(px(13.)),
                    )
                    .child(
                        text(SharedString::from(key_label("alt+enter")))
                            .text_color(|| theme().muted_foreground)
                            .text_size(px(12.)),
                    )
            }))
            .child(when(
                move || current_row.with(|row| row.as_ref().and_then(Row::split_index).is_some()),
                move || {
                    button()
                        .test_id("workbench.open_right")
                        .element_ref(&split_button)
                        .focus_visible(|s| s.outline(px(1.)).outline_color(|| theme().ring))
                        .h(px(26.))
                        .px_2()
                        .hover(|s| s.bg(|| theme().accent))
                        .child(
                            text(tr("workbench.open_right"))
                                .text_size(px(12.))
                                .text_color(|| theme().foreground),
                        )
                        .on_press(move || {
                            if let Some(row) = current_row.get() {
                                row.split();
                            }
                        })
                },
            )),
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
    fn selected_action_preserves_localized_match_case_and_row_position() {
        assert_eq!(match_parts("Settings", "set"), Some(("", "Set", "tings")));
        assert_eq!(match_parts("项目设置", "设置"), Some(("项目", "设置", "")));
        assert_eq!(
            match_parts("Мои Настройки", "наст"),
            Some(("Мои ", "Наст", "ройки"))
        );
        assert_eq!(match_parts("Keymap", "kymp"), None);
        assert_eq!(match_parts("Settings", ""), None);
        let height = 4. * ACTION_HEIGHT;
        assert_eq!(result_offset(4, 0., height, ACTION_HEIGHT), ACTION_HEIGHT);
        assert_eq!(result_offset(0, ACTION_HEIGHT, height, ACTION_HEIGHT), 0.);
    }

    #[test]
    fn commands_only_override_the_all_tab_and_paths_stay_relative() {
        assert!(Scope::All.resolve("/run") == (Scope::Actions, "run"));
        assert!(Scope::Text.resolve("/run") == (Scope::Text, "/run"));
        let files = vec![(
            "entry/src/Main.ets".to_owned(),
            "/project/entry/src/Main.ets".into(),
        )];
        let (rows, _) = results(Scope::Files, "main", &files, 1, true, &Default::default());
        assert_eq!(rows[0].label, "Main.ets");
        assert_eq!(rows[0].detail, "entry/src");
        assert_eq!(rows[0].status(), "entry/src/Main.ets");
    }

    #[test]
    fn text_search_keeps_the_exact_match_location_and_paginates() {
        let hit = WorkspaceSearchMatch {
            relative_path: "src/index.ets".to_owned(),
            full_path: "/project/src/index.ets".into(),
            line: 5,
            column: 2,
            preview: "  build() {".to_owned(),
        };
        let (rows, more) = text_results(vec![hit.clone(), hit], 1);
        assert!(more);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].label, "build() {");
        assert_eq!(rows[0].status(), "src/index.ets:5:2");
        assert!(matches!(rows[0].target, Target::Location(_, 5, 2)));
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
            .child(text(|| format!("split {:?}", store::split_file_index())))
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
    fn narrow_palette_reaches_all_scopes_and_footer_actions() -> Result<(), String> {
        let mut config = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<Navigation>());
        config.viewport = nsh_engine::Size::new(px(420.), px(650.));
        let mut ui = nsh_testing::Headless::start(config).unwrap();
        ui.wait_for("selected Some(0)")?;
        ui.press_key("mod+p")?;
        ui.wait_for("id:workbench.query")?;
        for (_, id) in Scope::TABS {
            assert!(
                !ui.screen().layout(&format!("id:{id}"))?.unwrap().clipped,
                "{id}"
            );
        }
        ui.type_text("id:workbench.query", "inctrs")?;
        ui.wait_for("id:workbench.open_right")?;
        ui.press_key("shift+tab")?;
        ui.press_key("enter")?;
        ui.wait_for("split Some(1)")?;
        ui.wait_for("selected Some(1)")
    }

    #[test]
    fn tabs_switch_with_the_keyboard_and_split_keeps_the_primary_editor() -> Result<(), String> {
        let mut config = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<Navigation>());
        config.viewport = nsh_engine::Size::new(px(1100.), px(700.));
        let mut ui = nsh_testing::Headless::start(config).unwrap();
        ui.wait_for("selected Some(0)")?;
        ui.press_key("mod+p")?;
        ui.wait_for("id:workbench.query")?;
        ui.press_key("tab")?;
        assert!(ui.screen().selected("id:workbench.classes")?);
        ui.type_text("id:workbench.query", "AbsentClassForSearchTest")?;
        ui.wait_for("Nothing to show")?;
        ui.clear("id:workbench.query")?;
        ui.press("id:workbench.text")?;
        ui.wait_for("Type text to find")?;
        ui.press("id:workbench.files")?;
        ui.type_text("id:workbench.query", "inctrs")?;
        ui.press("id:workbench.open_right")?;
        ui.wait_for("split Some(1)")?;
        ui.wait_for("selected Some(1)")?;
        ui.press_key("mod+p")?;
        ui.wait_for("id:workbench.query")?;
        ui.type_text("id:workbench.query", "/kymp")?;
        assert!(ui.screen().selected("id:workbench.actions")?);
        ui.press_key("enter")?;
        ui.wait_for("panel Keymap")
    }

    #[test]
    fn fuzzy_open_and_command_palette_dispatch_to_the_workspace() -> Result<(), String> {
        let mut config = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<Navigation>());
        config.viewport = nsh_engine::Size::new(px(1100.), px(700.));
        let mut ui = nsh_testing::Headless::start(config).unwrap();
        ui.wait_for("selected Some(0)")?;
        ui.press_key("mod+p")?;
        ui.wait_for("id:workbench.query")?;
        ui.press_keys(&["i", "n", "c", "t", "r", "s"])?;
        ui.wait_for("inactive.rs")?;
        ui.press_key("enter")?;
        ui.wait_for("selected Some(1)")?;
        ui.press_key("mod+shift+p")?;
        ui.wait_for("id:workbench.query")?;
        ui.press_keys(&["k", "y", "m", "p"])?;
        ui.wait_for("Keymap")?;
        ui.press("Keymap")?;
        ui.wait_for("panel Keymap")
    }
}
