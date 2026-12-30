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
    store,
    windows::settings::{SettingsSearchEntry, SettingsSearchTarget},
    workbench,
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
use std::{
    cell::{Cell, RefCell},
    collections::{BinaryHeap, HashMap, HashSet},
    path::PathBuf,
    rc::Rc,
    sync::Arc,
    time::Duration,
};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Scope {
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
    Settings(SettingsSearchTarget),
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
    status: Option<String>,
    file: bool,
}

impl Row {
    fn status(&self) -> String {
        if let Some(status) = &self.status {
            return status.clone();
        }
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

    fn location_position(&self) -> Option<EditorPosition> {
        match &self.target {
            Target::Location(_, line, column) => Some(EditorPosition::new(
                line.saturating_sub(1),
                column.saturating_sub(1),
            )),
            _ => None,
        }
    }

    fn split_in_project(&self) {
        let Some(index) = self.split_index() else {
            return;
        };
        let position = self.location_position();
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
            Target::Settings(SettingsSearchTarget::Page(page)) => {
                store::select_settings_page(*page);
            }
            Target::Settings(SettingsSearchTarget::Plugin { plugin_id, section }) => {
                store::select_plugin_settings(plugin_id.clone(), section.clone());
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
fn score_lower(query: &str, lower: &str) -> Option<usize> {
    if query.is_empty() {
        return Some(0);
    }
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

pub(crate) fn score(query: &str, text: &str) -> Option<usize> {
    score_lower(query, &text.to_lowercase())
}

// Reusable per-file search fields. Opening Search Everywhere builds this
// index once so each query scores without re-splitting or lowercasing every
// path again.
struct FileSearchIndex {
    entries: Vec<FileSearchEntry>,
}

struct FileSearchEntry {
    path: String,
    full_path: PathBuf,
    lower_name: String,
    lower_path: String,
}

impl FileSearchIndex {
    fn from_paths(paths: impl IntoIterator<Item = (String, PathBuf)>) -> Self {
        Self {
            entries: paths
                .into_iter()
                .map(|(path, full_path)| {
                    let (_, name) = path.rsplit_once(['/', '\\']).unwrap_or(("", path.as_str()));
                    FileSearchEntry {
                        lower_name: name.to_lowercase(),
                        lower_path: path.to_lowercase(),
                        path,
                        full_path,
                    }
                })
                .collect(),
        }
    }
}

impl FileSearchEntry {
    fn row(&self, location: Option<(u32, u32)>) -> Row {
        match location {
            Some((line, column)) => {
                file_location_row(&self.path, self.full_path.clone(), line, column)
            }
            None => file_row(&self.path, self.full_path.clone()),
        }
    }
}

fn file_row(path: &str, full_path: PathBuf) -> Row {
    let (dir, name) = path.rsplit_once(['/', '\\']).unwrap_or(("", path));
    Row {
        label: name.to_owned(),
        detail: dir.replace('\\', "/"),
        shortcut: String::new(),
        target: Target::File(full_path),
        enabled: true,
        status: None,
        file: true,
    }
}

fn file_location_row(path: &str, full_path: PathBuf, line: u32, column: u32) -> Row {
    let (dir, name) = path.rsplit_once(['/', '\\']).unwrap_or(("", path));
    let detail = dir.replace('\\', "/");
    let status = Some(format!(
        "{}{name}:{line}:{column}",
        if detail.is_empty() {
            String::new()
        } else {
            format!("{detail}/")
        }
    ));
    Row {
        label: name.to_owned(),
        detail,
        shortcut: String::new(),
        target: Target::Location(full_path, line, column),
        enabled: true,
        status,
        file: true,
    }
}

fn file_rank_lower(term: &str, entry: &FileSearchEntry) -> Option<usize> {
    score_lower(term, &entry.lower_name)
        .or_else(|| score_lower(term, &entry.lower_path).map(|value| value + 40))
}

fn entry_best_match(
    entry: &FileSearchEntry,
    interpretations: &[(&str, Option<(u32, u32)>)],
) -> Option<(usize, Option<(u32, u32)>)> {
    let mut best: Option<(usize, Option<(u32, u32)>)> = None;
    for &(term, location) in interpretations {
        let Some(rank) = file_rank_lower(term, entry) else {
            continue;
        };
        let better = match best {
            None => true,
            Some((best_rank, best_location)) => {
                rank < best_rank
                    || (rank == best_rank && best_location.is_none() && location.is_some())
            }
        };
        if better {
            best = Some((rank, location));
        }
    }
    best
}

fn file_prefix_hits(paths: Vec<(String, PathBuf)>) -> Vec<(usize, Row)> {
    paths
        .into_iter()
        .map(|(path, full_path)| (0, file_row(&path, full_path)))
        .collect()
}

// Select the first `limit + 1` ranked files so the caller can tell whether
// another page exists. Allocating rows happens only for retained candidates;
// `(rank, position)` ordering keeps equal scores in original path order.
fn search_files_bounded(index: &FileSearchIndex, query: &str, limit: usize) -> Vec<(usize, Row)> {
    let capacity = limit.saturating_add(1).min(index.entries.len());
    if query.is_empty() {
        return index
            .entries
            .iter()
            .take(capacity)
            .map(|entry| (0, entry.row(None)))
            .collect();
    }
    let interpretations = file_query_interpretations(query);
    let mut best = BinaryHeap::with_capacity(capacity);
    for (position, entry) in index.entries.iter().enumerate() {
        let Some((rank, location)) = entry_best_match(entry, &interpretations) else {
            continue;
        };
        if best.len() < capacity {
            best.push((rank, position, location));
        } else if best
            .peek()
            .is_some_and(|worst| (rank, position) < (worst.0, worst.1))
        {
            best.pop();
            best.push((rank, position, location));
        }
    }
    let mut selected = best.into_vec();
    selected.sort_unstable_by_key(|&(rank, position, _)| (rank, position));
    selected
        .into_iter()
        .map(|(rank, position, location)| (rank, index.entries[position].row(location)))
        .collect()
}

#[derive(Clone, Default, PartialEq)]
struct FileSearchMatches {
    term: String,
    hits: Vec<(usize, Row)>,
}

fn file_icon_for(path: &std::path::Path, fallback: &str) -> AnyElement {
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .map(ToOwned::to_owned)
        .unwrap_or_else(|| fallback.to_owned());
    super::file_icon(move || SharedString::from(name.clone()), None, None).into_element()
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
            status: None,
            file: false,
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
                status: None,
                file: false,
            })
        })
        .collect()
}

fn command_for_settings_page(page: store::SettingsPage) -> Option<&'static str> {
    use store::SettingsPage::*;
    match page {
        Appearance => Some("settings.appearance"),
        Keymap => Some("workbench.keymap"),
        Plugins => Some("plugins.title"),
        Toolchains => Some("welcome.toolchain_title"),
        Sdk => Some("settings.sdk_manager"),
        Logging => Some("settings.logging"),
        Updates => Some("maintenance.updates"),
        _ => None,
    }
}

fn score_settings_entry(query: &str, entry: &SettingsSearchEntry) -> Option<usize> {
    score(query, &entry.title)
        .or_else(|| score(query, &format!("{} {}", entry.breadcrumb, entry.title)).map(|v| v + 15))
        .or_else(|| {
            if query.is_empty() {
                return Some(0);
            }
            entry
                .keywords
                .iter()
                .filter_map(|kw| kw.to_lowercase().find(query).map(|pos| 25 + pos.min(50)))
                .min()
        })
}

fn action_rank(query: &str, action: &workbench::Action) -> Option<(usize, String, String)> {
    let label = workbench::action_label(action.id);
    let group = nsh_core::t!(action.group);
    let rank = score(query, &label)
        .or_else(|| score(query, &format!("{group} {label}")).map(|v| v + 15))
        .or_else(|| {
            matches!(action.id, "window.hide_all_tools" | "window.maximize_tool")
                .then(|| score(query, &nsh_core::t!(action.id)).map(|v| v + 10))
                .flatten()
        })
        .or_else(|| score(query, action.id).map(|v| v + 20))?;
    Some((rank, label, group))
}

fn action_shortcut(action_id: &str) -> String {
    let os = workbench::runtime_os();
    let apple = workbench::runtime_apple_keys();
    workbench::shortcut(action_id)
        .and_then(|key| Keystroke::parse_with(&key, apple).ok())
        .map(|key| key.label(os, apple))
        .unwrap_or_default()
}

struct NonFileInput<'a> {
    scope: Scope,
    include_disabled: bool,
    shortcuts: &'a HashMap<String, String>,
    actions: &'a [workbench::Action],
    action_enabled: fn(&workbench::Action) -> bool,
    settings: &'a [SettingsSearchEntry],
}

#[cfg(test)]
struct SearchInput<'a> {
    scope: Scope,
    raw: &'a str,
    files: &'a [(String, PathBuf)],
    limit: usize,
    include_disabled: bool,
    shortcuts: &'a HashMap<String, String>,
    actions: &'a [workbench::Action],
    action_enabled: fn(&workbench::Action) -> bool,
    settings: &'a [SettingsSearchEntry],
}

#[cfg(test)]
fn results(
    scope: Scope,
    raw: &str,
    files: &[(String, PathBuf)],
    limit: usize,
    include_disabled: bool,
    shortcuts: &HashMap<String, String>,
) -> (Vec<Row>, bool) {
    let settings = if scope.includes(Scope::Settings) {
        crate::windows::settings::search_entries()
    } else {
        Vec::new()
    };
    results_with(SearchInput {
        scope,
        raw,
        files,
        limit,
        include_disabled,
        shortcuts,
        actions: workbench::ACTIONS,
        action_enabled: |action| (action.enabled)(),
        settings: &settings,
    })
}

fn finalize_hits(
    mut hits: Vec<(usize, Row)>,
    mut other: Vec<(usize, Row)>,
    limit: usize,
) -> (Vec<Row>, bool) {
    hits.append(&mut other);
    hits.sort_by_key(|(rank, row)| (!row.enabled, *rank));
    let more = hits.len() > limit;
    (
        hits.into_iter().take(limit).map(|(_, row)| row).collect(),
        more,
    )
}

/// Positive one-based line or column number from a diagnostic suffix.
fn positive_number(text: &str) -> Option<u32> {
    if text.is_empty() || !text.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    text.parse::<u32>().ok().filter(|value| *value > 0)
}

struct LocationSuffix<'a> {
    base: &'a str,
    line: u32,
    column: u32,
    has_column: bool,
}

/// Split a trailing `:line` or `:line:column` off a file query. Only positive
/// numbers are locations, and a Windows drive colon is never a separator.
fn location_suffix(query: &str) -> Option<LocationSuffix<'_>> {
    let (before_last, last) = query.rsplit_once(':')?;
    let last = positive_number(last)?;
    if before_last.is_empty() {
        return None;
    }
    if let Some((base, line)) = before_last.rsplit_once(':')
        && !base.is_empty()
        && let Some(line) = positive_number(line)
    {
        return Some(LocationSuffix {
            base,
            line,
            column: last,
            has_column: true,
        });
    }
    Some(LocationSuffix {
        base: before_last,
        line: last,
        column: 1,
        has_column: false,
    })
}

/// File queries can mean a literal name containing colons or a path followed
/// by a diagnostic line and optional column. Try both and keep the best match.
fn file_query_interpretations(query: &str) -> Vec<(&str, Option<(u32, u32)>)> {
    let mut interpretations = vec![(query, None)];
    let Some(suffix) = location_suffix(query) else {
        return interpretations;
    };
    interpretations.push((suffix.base, Some((suffix.line, suffix.column))));
    if suffix.has_column
        && let Some((base, last)) = query.rsplit_once(':')
        && let Some(line) = positive_number(last)
    {
        // `name:12:5` can also name a literal `name:12` file at line 5.
        interpretations.push((base, Some((line, 1))));
    }
    interpretations
}

#[cfg(test)]
fn results_with(input: SearchInput<'_>) -> (Vec<Row>, bool) {
    let query = input.raw.trim().to_lowercase();
    let file_hits = if input.scope.includes(Scope::Files) {
        let index = FileSearchIndex::from_paths(input.files.iter().cloned());
        search_files_bounded(&index, &query, input.limit)
    } else {
        Vec::new()
    };
    let non_file = NonFileInput {
        scope: input.scope,
        include_disabled: input.include_disabled,
        shortcuts: input.shortcuts,
        actions: input.actions,
        action_enabled: input.action_enabled,
        settings: input.settings,
    };
    let other = non_file_hits(&non_file, &query);
    finalize_hits(file_hits, other, input.limit)
}

fn non_file_hits(input: &NonFileInput<'_>, query: &str) -> Vec<(usize, Row)> {
    let mut hits = Vec::new();
    if input.scope.includes(Scope::Symbols) || input.scope == Scope::Classes {
        let root = store::current_project_root();
        for symbol in store::workspace_symbol_results() {
            if input.scope == Scope::Classes
                && !matches!(
                    symbol.kind,
                    CompletionKind::Class | CompletionKind::Struct | CompletionKind::Interface
                )
            {
                continue;
            }
            let Some(rank) = score(query, &symbol.name) else {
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
                    status: None,
                    file: false,
                },
            ));
        }
    }
    if input.scope.includes(Scope::Actions) {
        for plugin in palette_actions() {
            if !input.include_disabled && !plugin.enabled {
                continue;
            }
            let label = plugin
                .command
                .localized_title(store::ui_language().tag())
                .to_owned();
            let Some(rank) = score(query, &label).or_else(|| score(query, &plugin.command.id))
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
                    shortcut: input
                        .shortcuts
                        .get(&plugin.command.id)
                        .cloned()
                        .unwrap_or_default(),
                    target: Target::Plugin(plugin.command.id),
                    enabled: plugin.enabled,
                    status: None,
                    file: false,
                },
            ));
        }
    }
    let mut handled_actions = HashSet::new();
    let mut settings_hits = Vec::new();
    if input.scope.includes(Scope::Settings) {
        for entry in input.settings {
            let page_rank = score_settings_entry(query, entry);
            let mapped = match &entry.target {
                SettingsSearchTarget::Page(page) => command_for_settings_page(*page)
                    .and_then(|id| input.actions.iter().position(|action| action.id == id)),
                SettingsSearchTarget::Plugin { .. } => None,
            };
            if let Some(action_index) = mapped {
                handled_actions.insert(action_index);
                let action = &input.actions[action_index];
                let cmd_match = action_rank(query, action);
                let cmd_rank = cmd_match.as_ref().map(|(r, _, _)| *r);
                let Some(rank) = [page_rank, cmd_rank].into_iter().flatten().min() else {
                    continue;
                };
                let enabled = (input.action_enabled)(action);
                if !enabled && !input.include_disabled {
                    continue;
                }
                let label = cmd_match
                    .map(|(_, label, _)| label)
                    .unwrap_or_else(|| entry.title.clone());
                settings_hits.push((
                    rank,
                    Row {
                        label,
                        detail: entry.breadcrumb.clone(),
                        shortcut: action_shortcut(action.id),
                        target: Target::Command(action_index),
                        enabled,
                        status: None,
                        file: false,
                    },
                ));
                continue;
            }
            let Some(rank) = page_rank else {
                continue;
            };
            settings_hits.push((
                rank,
                Row {
                    label: entry.title.clone(),
                    detail: entry.breadcrumb.clone(),
                    shortcut: String::new(),
                    target: Target::Settings(entry.target.clone()),
                    enabled: true,
                    status: None,
                    file: false,
                },
            ));
        }
    }
    for (index, action) in input.actions.iter().enumerate() {
        if handled_actions.contains(&index) {
            continue;
        }
        if input.scope == Scope::Settings {
            if action.group != "menu.settings" {
                continue;
            }
        } else if !input.scope.includes(Scope::Actions) {
            continue;
        }
        let Some((rank, label, group)) = action_rank(query, action) else {
            continue;
        };
        let enabled = (input.action_enabled)(action);
        if !enabled && !input.include_disabled {
            continue;
        }
        hits.push((
            rank,
            Row {
                label,
                detail: group,
                shortcut: action_shortcut(action.id),
                target: Target::Command(index),
                enabled,
                status: None,
                file: false,
            },
        ));
    }
    hits.extend(settings_hits);
    hits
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

pub(super) fn palette(everywhere: bool, initial_scope: Scope) -> impl IntoElement {
    const PAGE: usize = 60;
    let row_height = if everywhere {
        ROW_HEIGHT
    } else {
        ACTION_HEIGHT
    };
    let scope = signal(if everywhere {
        initial_scope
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
    let active_tab = computed(move || query.with(|q| scope.get().resolve(q).0));
    // Opening Find Action alone need not collect every workspace path. Build
    // the reusable file index once the Files scope is reachable, then score it
    // off the UI update path.
    let file_index = Rc::new(RefCell::new(None::<Arc<FileSearchIndex>>));
    let file_index_ready = signal(false);
    let file_index_pending = Rc::new(Cell::new(false));
    {
        let slot = file_index.clone();
        let pending = file_index_pending.clone();
        effect(move || {
            let tab = active_tab.get();
            if !tab.includes(Scope::Files) || file_index_ready.get() || pending.get() {
                return;
            }
            pending.set(true);
            let snapshot = store::search_files();
            let slot = slot.clone();
            let pending = pending.clone();
            background_task(
                move |_| Ok(Arc::new(FileSearchIndex::from_paths(snapshot))),
                move |result| {
                    pending.set(false);
                    match result {
                        Ok(index) => {
                            *slot.borrow_mut() = Some(index);
                            file_index_ready.set(true);
                        }
                        Err(error) => log::warn!("Search Everywhere file index failed: {error}"),
                    }
                },
            );
        });
    }
    let file_matches = signal(FileSearchMatches::default());
    let file_pending = signal(false);
    {
        let file_index = file_index.clone();
        effect(move || {
            let tab = active_tab.get();
            let raw = query.get();
            let count = limit.get();
            let ready = file_index_ready.get();
            if !tab.includes(Scope::Files) || raw.trim().is_empty() {
                store::cancel_search_files();
                file_pending.set(false);
                if file_matches.with_untracked(|m| !m.term.is_empty() || !m.hits.is_empty()) {
                    file_matches.set(FileSearchMatches::default());
                }
                return;
            }
            file_pending.set(true);
            if !ready {
                return;
            }
            let Some(index) = file_index.borrow().clone() else {
                return;
            };
            let term = raw.trim().to_lowercase();
            let request_term = term.clone();
            store::request_search_files(
                move || Ok(search_files_bounded(&index, &request_term, count)),
                move |result| {
                    file_pending.set(false);
                    match result {
                        Ok(hits) => file_matches.set(FileSearchMatches { term, hits }),
                        Err(error) => {
                            log::warn!("Search Everywhere file search failed: {error}")
                        }
                    }
                },
            );
            cleanup(store::cancel_search_files);
        });
    }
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
        let raw = query.get();
        let (_, term) = scope.get().resolve(&raw);
        let query = term.trim().to_lowercase();
        let count = limit.get();
        let include = tab != Scope::Actions || include_disabled.get();
        let file_hits = if tab.includes(Scope::Files) {
            if query.is_empty() {
                file_prefix_hits(store::search_file_prefix(count.saturating_add(1)))
            } else {
                file_matches.with(|matches| {
                    if matches.term == query {
                        matches.hits.clone()
                    } else {
                        Vec::new()
                    }
                })
            }
        } else {
            Vec::new()
        };
        let (mut rows, mut more) = if tab == Scope::Files {
            finalize_hits(file_hits, Vec::new(), count)
        } else {
            let settings = if tab.includes(Scope::Settings) {
                crate::windows::settings::search_entries()
            } else {
                Vec::new()
            };
            shortcuts.with(|keys| {
                let input = NonFileInput {
                    scope: tab,
                    include_disabled: include,
                    shortcuts: keys,
                    actions: workbench::ACTIONS,
                    action_enabled: |action| (action.enabled)(),
                    settings: &settings,
                };
                let other = non_file_hits(&input, &query);
                finalize_hits(file_hits, other, count)
            })
        };
        if everywhere && tab == Scope::All {
            let plugin_rows = plugin_matches.get();
            if !plugin_rows.is_empty() {
                rows.extend(plugin_rows);
                more = rows.len() > count;
                rows.truncate(count);
            }
        }
        (rows, more)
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
                            } else if file_pending.get() && active_tab.get().includes(Scope::Files)
                            {
                                nsh_core::t!("workbench.searching")
                            } else {
                                nsh_core::t!("maintenance.empty")
                            },
                        )
                        .text_color(|| theme().muted_foreground)
                        .into_element(),
                    ];
                }
                let mut items = Vec::new();
                let term = if matches!(active_tab.get(), Scope::Actions | Scope::Settings) {
                    query.with(|q| scope.get().resolve(q).1.trim().to_lowercase())
                } else {
                    String::new()
                };
                for (index, row) in rows.into_iter().enumerate() {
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
                    let icon_elem: Option<AnyElement> = match &row.target {
                        Target::File(path) => Some(file_icon_for(path, &row.label)),
                        Target::Location(path, ..) if row.file => {
                            Some(file_icon_for(path, &row.label))
                        }
                        Target::Location(..) => Some(
                            lucide_icon(Lucide::Search, 15., move || color(tint())).into_element(),
                        ),
                        Target::Settings(_) => Some(
                            lucide_icon(Lucide::Settings, 15., move || color(tint()))
                                .into_element(),
                        ),
                        Target::Command(i)
                            if workbench::ACTIONS[*i].group == "menu.settings"
                                || workbench::ACTIONS[*i].id == "menu.settings" =>
                        {
                            Some(
                                lucide_icon(Lucide::Settings, 15., move || color(tint()))
                                    .into_element(),
                            )
                        }
                        Target::Command(_) if active_tab.get() == Scope::Actions => None,
                        Target::Command(_) => Some(
                            lucide_icon(Lucide::Play, 15., move || color(tint())).into_element(),
                        ),
                        Target::Plugin(_) | Target::PluginSearch { .. } => Some(
                            lucide_icon(Lucide::Puzzle, 15., move || color(tint())).into_element(),
                        ),
                    };
                    let action = matches!(
                        &row.target,
                        Target::Command(_)
                            | Target::Plugin(_)
                            | Target::PluginSearch { .. }
                            | Target::Settings(_)
                    );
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
                                    .child(view().size(px(15.)).child(icon_elem))
                                    .child(
                                        result_label(&row.label, &term, active)
                                            .min_w(px(0.))
                                            .text_size(px(13.))
                                            .text_color(tint)
                                            .truncate(),
                                    )
                                    .child((!row.shortcut.is_empty()).then(|| {
                                        text(SharedString::from(row.shortcut.clone()))
                                            .test_id(&format!("workbench.result-shortcut-{index}"))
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

    fn sample_search_files() -> Vec<(String, PathBuf)> {
        [
            "src/Cart.ets",
            "src/Cart.ets.bak",
            "feature/cart/list.ets",
            "src/other.ets",
            "src/MyCartHome.ets",
            "z/CartHome.ets",
            "a/b/c/a-r-t.ets",
            "a/cart/cart.ets",
            "a/ACartNote.ets",
            "path/only/c-a-r-t.ets",
            "NoMatch.txt",
            "cart/other.ets",
            "src/Zebra.ets",
            "src/CARTS.ets",
            "win\\dir\\CartFile.ets",
            "CART",
            "Cart.ets",
            "cart",
        ]
        .into_iter()
        .map(|path| (path.to_owned(), PathBuf::from("/project").join(path)))
        .collect()
    }

    fn reference_file_results(
        files: &[(String, PathBuf)],
        raw: &str,
        limit: usize,
    ) -> (Vec<Row>, bool) {
        let query = raw.trim().to_lowercase();
        let mut hits = Vec::new();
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
                    status: None,
                    file: true,
                },
            ));
            if query.is_empty() && hits.len() > limit {
                break;
            }
        }
        hits.sort_by_key(|(rank, row)| (!row.enabled, *rank));
        let more = hits.len() > limit;
        (
            hits.into_iter().take(limit).map(|(_, row)| row).collect(),
            more,
        )
    }

    #[test]
    fn bounded_file_search_matches_naive_results_across_queries_and_limits() {
        let files = sample_search_files();
        let shortcuts = HashMap::new();
        for raw in [
            "", "cart", "CART", " cart ", "zzzz", "ct", "a", "ets", "Cart", "/", "c a r t",
        ] {
            for limit in [0, 1, 2, 5, 17, 60] {
                let expected = reference_file_results(&files, raw, limit);
                let actual = results(Scope::Files, raw, &files, limit, true, &shortcuts);
                assert!(
                    actual == expected,
                    "query {raw:?} limit {limit}: mismatched file results"
                );
            }
        }
    }

    #[test]
    fn file_search_prefers_names_and_keeps_equal_scores_stable() {
        let files: Vec<(String, PathBuf)> = [
            "b/Report.ets",
            "a/Report.ets",
            "d/ReportExtra.ets",
            "c/AReport.ets",
            "cart/other.ets",
            "x/MyCart.ets",
        ]
        .into_iter()
        .map(|path| (path.to_owned(), PathBuf::from("/project").join(path)))
        .collect();
        let index = FileSearchIndex::from_paths(files.clone());
        let rows: Vec<_> = search_files_bounded(&index, "report", 20)
            .into_iter()
            .map(|(_, row)| row)
            .collect();
        assert_eq!(
            rows.iter().map(|row| row.status()).collect::<Vec<_>>(),
            [
                "b/Report.ets",
                "a/Report.ets",
                "d/ReportExtra.ets",
                "c/AReport.ets",
            ]
        );
        let rows: Vec<_> = search_files_bounded(&index, "cart", 20)
            .into_iter()
            .map(|(_, row)| row)
            .collect();
        let labels: Vec<_> = rows.iter().map(|row| row.label.as_str()).collect();
        assert_eq!(&labels[..2], ["MyCart.ets", "other.ets"]);
    }

    #[test]
    fn large_file_search_stays_bounded_for_hits_and_misses() {
        for count in [50_000usize, 100_000] {
            let files: Vec<(String, PathBuf)> = (0..count)
                .map(|i| {
                    let path = format!("entry/src/main/ets/feature{i:04}/pages/CartItem{i:06}.ets");
                    (path.clone(), PathBuf::from("/project").join(path))
                })
                .collect();
            let index = FileSearchIndex::from_paths(files);
            let hits = search_files_bounded(&index, "cart", 60);
            assert_eq!(hits.len(), 61);
            assert!(hits.iter().all(|(rank, _)| *rank == 1));
            assert_eq!(hits[0].1.label, "CartItem000000.ets");
            assert_eq!(hits[60].1.label, "CartItem000060.ets");
            assert!(search_files_bounded(&index, "zzzz", 60).is_empty());
        }
    }

    #[test]
    fn file_search_parses_line_and_column_suffixes_across_path_forms() {
        let files = vec![
            (
                "entry/src/main/ets/pages/Index.ets".to_owned(),
                "/project/entry/src/main/ets/pages/Index.ets".into(),
            ),
            (
                "feature/src/Index.ets".to_owned(),
                "/project/feature/src/Index.ets".into(),
            ),
            (
                r"C:\project\entry\Index.ets".to_owned(),
                r"C:\project\entry\Index.ets".into(),
            ),
            (
                "docs/report:2024.txt".to_owned(),
                "/project/docs/report:2024.txt".into(),
            ),
            ("src/widget:12".to_owned(), "/project/src/widget:12".into()),
            ("src/widget".to_owned(), "/project/src/widget".into()),
        ];
        let shortcuts = HashMap::new();

        let (rows, _) = results(Scope::Files, "Index.ets:11:5", &files, 60, true, &shortcuts);
        assert_eq!(rows.len(), 3);
        for row in &rows {
            assert!(
                matches!(&row.target, Target::Location(_, 11, 5)),
                "expected location target for {}/{}",
                row.detail,
                row.label
            );
            assert_eq!(row.label, "Index.ets");
        }
        let entry = rows
            .iter()
            .find(|row| {
                matches!(
                    &row.target,
                    Target::Location(path, _, _)
                        if path == &PathBuf::from("/project/entry/src/main/ets/pages/Index.ets")
                )
            })
            .expect("relative Index.ets location");
        assert_eq!(entry.detail, "entry/src/main/ets/pages");
        assert_eq!(entry.status(), "entry/src/main/ets/pages/Index.ets:11:5");
        let split = entry
            .location_position()
            .expect("split position for diagnosed file");
        assert_eq!((split.line, split.column), (10, 4));
        let feature = rows
            .iter()
            .find(|row| {
                matches!(
                    &row.target,
                    Target::Location(path, _, _)
                        if path == &PathBuf::from("/project/feature/src/Index.ets")
                )
            })
            .expect("duplicate basename location");
        assert_eq!(feature.status(), "feature/src/Index.ets:11:5");
        let windows = rows
            .iter()
            .find(|row| {
                matches!(
                    &row.target,
                    Target::Location(path, _, _)
                        if path == &PathBuf::from(r"C:\project\entry\Index.ets")
                )
            })
            .expect("Windows drive path location");
        assert_eq!(windows.detail, "C:/project/entry");
        assert_eq!(windows.status(), "C:/project/entry/Index.ets:11:5");

        let (rows, _) = results(Scope::Files, "Index.ets:11", &files, 60, true, &shortcuts);
        assert_eq!(rows.len(), 3);
        assert!(
            rows.iter()
                .all(|row| matches!(&row.target, Target::Location(_, 11, 1)))
        );

        let (rows, _) = results(
            Scope::Files,
            "feature/src/Index.ets:4:7",
            &files,
            60,
            true,
            &shortcuts,
        );
        assert_eq!(rows.len(), 1);
        assert!(matches!(
            &rows[0].target,
            Target::Location(path, 4, 7)
                if path == &PathBuf::from("/project/feature/src/Index.ets")
        ));
        assert_eq!(rows[0].status(), "feature/src/Index.ets:4:7");

        let (rows, _) = results(
            Scope::Files,
            r"C:\project\entry\Index.ets:11:5",
            &files,
            60,
            true,
            &shortcuts,
        );
        assert_eq!(rows.len(), 1);
        assert!(matches!(
            &rows[0].target,
            Target::Location(path, 11, 5)
                if path == &PathBuf::from(r"C:\project\entry\Index.ets")
        ));

        // Plain queries keep the file target and existing path status.
        let (rows, _) = results(
            Scope::Files,
            "feature/src/Index.ets",
            &files,
            60,
            true,
            &shortcuts,
        );
        assert_eq!(rows.len(), 1);
        assert!(matches!(
            &rows[0].target,
            Target::File(path) if path == &PathBuf::from("/project/feature/src/Index.ets")
        ));
        assert_eq!(rows[0].status(), "feature/src/Index.ets");
        assert!(rows[0].location_position().is_none());

        // Literal names with colons still match when they are not suffixes.
        let (rows, _) = results(
            Scope::Files,
            "docs/report:2024.txt",
            &files,
            60,
            true,
            &shortcuts,
        );
        assert_eq!(rows.len(), 1);
        assert!(matches!(
            &rows[0].target,
            Target::File(path) if path == &PathBuf::from("/project/docs/report:2024.txt")
        ));

        // An unambiguous numeric colon name matches literally, while the same
        // suffix also locates a sibling file without the colon suffix.
        let (rows, _) = results(Scope::Files, "widget:12", &files, 60, true, &shortcuts);
        assert!(rows.iter().any(|row| matches!(
            &row.target,
            Target::File(path) if path == &PathBuf::from("/project/src/widget:12")
        )));
        assert!(rows.iter().any(|row| matches!(
            &row.target,
            Target::Location(path, 12, 1) if path == &PathBuf::from("/project/src/widget")
        )));

        for query in [
            "Index.ets:0",
            "Index.ets:11:0",
            "Index.ets:-1",
            "Index.ets:11:abc",
            ":11:5",
        ] {
            let (rows, _) = results(Scope::Files, query, &files, 60, true, &shortcuts);
            assert!(
                rows.iter()
                    .all(|row| !matches!(row.target, Target::Location(..))),
                "unexpected location for {query:?}"
            );
        }
    }

    #[component]
    fn VerifySettingsLocales() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::LanguageOption::En);

        view()
            .size_full()
            .flex_col()
            .child(
                crate::controls::button()
                    .test_id("locale.zh-cn")
                    .on_press(|| crate::i18n::apply_locale(crate::LanguageOption::ZhCn))
                    .child(text("zh-cn")),
            )
            .child(
                crate::controls::button()
                    .test_id("locale.zh-tw")
                    .on_press(|| crate::i18n::apply_locale(crate::LanguageOption::ZhTw))
                    .child(text("zh-tw")),
            )
            .child(
                crate::controls::button()
                    .test_id("locale.ru")
                    .on_press(|| crate::i18n::apply_locale(crate::LanguageOption::Ru))
                    .child(text("ru")),
            )
            .child(text(|| {
                let root = nsh_core::t!("settings.title");
                let (tag, queries): (&str, &[(&str, store::SettingsPage, &str)]) =
                    match root.as_str() {
                        "Settings" => (
                            "en",
                            &[
                                ("Code Style", store::SettingsPage::CodeStyle, "Code Style"),
                                (
                                    "Inspections",
                                    store::SettingsPage::Inspections,
                                    "Inspections",
                                ),
                                (
                                    "Actions on Save",
                                    store::SettingsPage::ActionsOnSave,
                                    "Actions on Save",
                                ),
                            ],
                        ),
                        "设置" => (
                            "zh-CN",
                            &[
                                ("代码样式", store::SettingsPage::CodeStyle, "代码样式"),
                                ("代码检查", store::SettingsPage::Inspections, "代码检查"),
                                ("保存时动作", store::SettingsPage::ActionsOnSave, "保存时动作"),
                                ("保存时操作", store::SettingsPage::ActionsOnSave, "保存时动作"),
                            ],
                        ),
                        "設定" => (
                            "zh-TW",
                            &[
                                ("程式碼樣式", store::SettingsPage::CodeStyle, "程式碼樣式"),
                                ("程式碼檢查", store::SettingsPage::Inspections, "程式碼檢查"),
                                ("儲存時動作", store::SettingsPage::ActionsOnSave, "儲存時動作"),
                            ],
                        ),
                        "Настройки" => (
                            "ru",
                            &[
                                ("Стиль кода", store::SettingsPage::CodeStyle, "Стиль кода"),
                                ("Инспекции", store::SettingsPage::Inspections, "Инспекции"),
                                (
                                    "Действия при сохранении",
                                    store::SettingsPage::ActionsOnSave,
                                    "Действия при сохранении",
                                ),
                            ],
                        ),
                        other => panic!("unexpected settings.title for locale check: {other:?}"),
                    };

                let shortcuts = HashMap::new();
                let (all_settings, _) = results(Scope::Settings, "", &[], 200, true, &shortcuts);
                assert!(
                    all_settings.len() >= 44,
                    "expected all 44 settings pages for {tag}, got {}",
                    all_settings.len()
                );

                // Overlapping commands must never create duplicate labels in Settings or All scopes.
                let keymap_title = nsh_core::t!("workbench.keymap");
                for scope in [Scope::Settings, Scope::All] {
                    let (matched, _) = results(scope, &keymap_title, &[], 60, true, &shortcuts);
                    let exact_keymap_count = matched
                        .iter()
                        .filter(|row| row.label == keymap_title)
                        .count();
                    assert_eq!(
                        exact_keymap_count, 1,
                        "expected deduplicated Keymap entry in {scope:?} for {tag}"
                    );
                }

                for (query, expected_page, expected_label) in queries {
                    let (rows, _) = results(Scope::Settings, query, &[], 20, true, &shortcuts);
                    assert!(
                        matches!(
                            rows.first().map(|r| &r.target),
                            Some(Target::Settings(SettingsSearchTarget::Page(p))) if p == expected_page
                        ),
                        "expected top Settings hit for {query:?} ({tag}) to be {expected_page:?}, got {:?}",
                        rows.first().map(|r| (&r.label, &r.detail))
                    );
                    assert_eq!(rows[0].label, *expected_label);
                    assert!(
                        rows[0].detail.starts_with(&format!("{root} › ")),
                        "expected localized breadcrumb prefix {root:?} on {expected_page:?}: {}",
                        rows[0].detail
                    );
                }

                format!("locale-verified {tag}")
            }))
    }

    #[test]
    fn settings_scope_indexes_all_subpages_across_all_four_locales() -> Result<(), String> {
        let mut config =
            nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<VerifySettingsLocales>());
        config.viewport = nsh_engine::Size::new(px(800.), px(600.));
        let mut ui = nsh_testing::Headless::start(config).unwrap();
        ui.wait_for("locale-verified en")?;
        ui.press("id:locale.zh-cn")?;
        ui.wait_for("locale-verified zh-CN")?;
        ui.press("id:locale.zh-tw")?;
        ui.wait_for("locale-verified zh-TW")?;
        ui.press("id:locale.ru")?;
        ui.wait_for("locale-verified ru")
    }

    #[component]
    fn VerifySettingsAvailabilityAndDedupe() -> impl IntoElement {
        fn availability(action: &workbench::Action) -> bool {
            !matches!(action.id, "workbench.keymap" | "settings.logging")
        }

        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::LanguageOption::En);
        let mut settings = crate::windows::settings::search_entries();
        settings.push(SettingsSearchEntry {
            target: SettingsSearchTarget::Plugin {
                plugin_id: "sample.plugin".to_owned(),
                section: Some("general".to_owned()),
            },
            title: "Sample Plugin Section".to_owned(),
            breadcrumb: "Settings › Plugins › Sample Plugin".to_owned(),
            keywords: vec!["sample.plugin".to_owned(), "general".to_owned()],
        });
        let shortcuts = HashMap::new();
        let keymap_index = workbench::ACTIONS
            .iter()
            .position(|a| a.id == "workbench.keymap")
            .expect("keymap action index");

        // Disabled command (Keymap) must stay omitted when include_disabled is false
        // instead of falling through to an enabled SettingsPage entry.
        let (filtered, _) = results_with(SearchInput {
            scope: Scope::Settings,
            raw: "Keymap",
            files: &[],
            limit: 20,
            include_disabled: false,
            shortcuts: &shortcuts,
            actions: workbench::ACTIONS,
            action_enabled: availability,
            settings: &settings,
        });
        assert!(
            filtered.iter().all(|row| row.label != "Keymap"),
            "disabled menu.settings command must stay hidden when include_disabled=false"
        );

        // When include_disabled=true, Keymap appears once with enabled=false and Target::Command.
        let (with_disabled, _) = results_with(SearchInput {
            scope: Scope::Settings,
            raw: "Keymap",
            files: &[],
            limit: 20,
            include_disabled: true,
            shortcuts: &shortcuts,
            actions: workbench::ACTIONS,
            action_enabled: availability,
            settings: &settings,
        });
        assert_eq!(with_disabled.len(), 1);
        assert!(!with_disabled[0].enabled);
        assert!(matches!(
            with_disabled[0].target,
            Target::Command(idx) if idx == keymap_index
        ));

        // Disabled logging command stays visible-disabled without emitting a duplicate SettingsPage::Logging row.
        let (logs, _) = results_with(SearchInput {
            scope: Scope::Settings,
            raw: "Logs",
            files: &[],
            limit: 20,
            include_disabled: true,
            shortcuts: &shortcuts,
            actions: workbench::ACTIONS,
            action_enabled: availability,
            settings: &settings,
        });
        assert_eq!(logs.iter().filter(|row| row.label == "Logs").count(), 1);
        assert!(
            logs.iter()
                .find(|row| row.label == "Logs")
                .is_some_and(|r| !r.enabled)
        );

        // Plugin configurable section is searchable directly in Settings scope.
        let (plugin_rows, _) = results_with(SearchInput {
            scope: Scope::Settings,
            raw: "Sample Plugin",
            files: &[],
            limit: 20,
            include_disabled: false,
            shortcuts: &shortcuts,
            actions: workbench::ACTIONS,
            action_enabled: availability,
            settings: &settings,
        });
        assert!(matches!(
            plugin_rows.first().map(|r| &r.target),
            Some(Target::Settings(SettingsSearchTarget::Plugin { plugin_id, section }))
                if plugin_id == "sample.plugin" && section.as_deref() == Some("general")
        ));

        view().size_full().child(text("settings-availability-ok"))
    }

    #[test]
    fn settings_scope_preserves_command_availability_and_deduplicates_overlaps()
    -> Result<(), String> {
        let mut config = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<
            VerifySettingsAvailabilityAndDedupe,
        >());
        config.viewport = nsh_engine::Size::new(px(800.), px(600.));
        let mut ui = nsh_testing::Headless::start(config).unwrap();
        ui.wait_for("settings-availability-ok")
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
            .child(text(|| format!("cursor {:?}", store::editor_cursor_pos())))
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
        ui.wait_for("id:workbench.open_right")?;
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
    fn file_search_suffix_uses_coordinates_for_enter_and_click() -> Result<(), String> {
        let mut config = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<Navigation>());
        config.viewport = nsh_engine::Size::new(px(1100.), px(700.));
        let mut ui = nsh_testing::Headless::start(config).unwrap();
        ui.wait_for("selected Some(0)")?;

        ui.press_key("mod+p")?;
        ui.wait_for("id:workbench.query")?;
        ui.press("id:workbench.files")?;
        ui.type_text("id:workbench.query", "inactive.rs:3:2")?;
        ui.wait_for("id:workbench.result-0")?;
        ui.press_key("enter")?;
        ui.wait_for("selected Some(1)")?;
        ui.wait_for("cursor (3, 2)")?;

        ui.press_key("mod+p")?;
        ui.wait_for("id:workbench.query")?;
        ui.type_text("id:workbench.query", "active.ets:2:4")?;
        ui.wait_for("id:workbench.result-0")?;
        ui.press("id:workbench.result-0")?;
        ui.wait_for("selected Some(0)")?;
        ui.wait_for("cursor (2, 4)")?;

        // A plain query still opens the file without moving the caret.
        ui.press_key("mod+p")?;
        ui.wait_for("id:workbench.query")?;
        ui.type_text("id:workbench.query", "active.ets")?;
        ui.wait_for("id:workbench.result-0")?;
        ui.press_key("enter")?;
        ui.wait_for("selected Some(0)")?;
        ui.wait_for("cursor (2, 4)")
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

    #[component]
    fn DirectSearchHarness() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::LanguageOption::En);
        crate::plugins::initialize();
        store::seed_plugin_editor();
        crate::plugins::bind_shortcuts();
        let origin = signal(String::new());
        view()
            .size_full()
            .flex_col()
            .child(
                crate::controls::text_field()
                    .test_id("origin.field")
                    .auto_focus(true)
                    .value(move || origin.get())
                    .on_change(move |next: &str| origin.set(next.to_owned())),
            )
            .child(text(move || format!("origin={}", origin.get())))
            .child(text(|| {
                format!("selected {:?}", store::active_file_index())
            }))
            .child(
                button()
                    .test_id("open.class")
                    .on_press(|| (crate::workbench::action("workbench.goto_class").run)())
                    .child(text("Class")),
            )
            .child(
                button()
                    .test_id("open.file")
                    .on_press(|| (crate::workbench::action("workbench.goto_file").run)())
                    .child(text("File")),
            )
            .child(
                button()
                    .test_id("open.text")
                    .on_press(|| (crate::workbench::action("workbench.goto_text").run)())
                    .child(text("Text")),
            )
            .child(crate::plugins::plugin_window())
    }

    #[test]
    fn direct_search_actions_open_scoped_tabs_focus_input_and_restore_focus() -> Result<(), String>
    {
        let mut config =
            nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<DirectSearchHarness>());
        config.environment.os = nsh_core::platform::Os::MacOs;
        config.environment.idiom = nsh_core::platform::Idiom::Desktop;
        config.viewport = nsh_engine::Size::new(px(1100.), px(700.));
        let mut ui = nsh_testing::Headless::start(config).unwrap();
        ui.wait_for("origin=")?;
        ui.wait_for("selected Some(0)")?;

        // The DevEco macOS shortcut opens the query already scoped to Files.
        ui.press_key("mod+shift+o")?;
        ui.wait_for("id:workbench.query")?;
        assert!(ui.screen().selected("id:workbench.files")?);
        assert!(!ui.screen().selected("id:workbench.all")?);
        ui.press_keys(&["z", "z", "z", "z"])?;
        ui.wait_for("Nothing to show")?;
        ui.press_key("escape")?;
        ui.wait_for_gone("id:workbench.query", Duration::from_secs(1))?;
        ui.press_keys(&["x"])?;
        ui.wait_for("origin=x")?;

        // Re-opening clears the previous query and focuses the input again.
        ui.press_key("mod+shift+o")?;
        ui.wait_for("id:workbench.query")?;
        assert!(ui.screen().selected("id:workbench.files")?);
        ui.press_keys(&["i", "n", "c", "t", "r", "s"])?;
        ui.wait_for("id:workbench.result-0")?;
        ui.wait_for("inactive.rs")?;
        ui.press_key("escape")?;
        ui.wait_for_gone("id:workbench.query", Duration::from_secs(1))?;
        ui.press_keys(&["y"])?;
        ui.wait_for("origin=xy")?;

        ui.press("id:open.class")?;
        ui.wait_for("id:workbench.query")?;
        assert!(ui.screen().selected("id:workbench.classes")?);
        assert!(!ui.screen().selected("id:workbench.all")?);
        ui.press_key("escape")?;
        ui.wait_for_gone("id:workbench.query", Duration::from_secs(1))?;
        ui.press_keys(&["z"])?;
        ui.wait_for("origin=xyz")?;

        ui.press("id:open.text")?;
        ui.wait_for("id:workbench.query")?;
        assert!(ui.screen().selected("id:workbench.text")?);
        ui.wait_for("Type text to find")?;
        ui.press_key("escape")?;
        ui.wait_for_gone("id:workbench.query", Duration::from_secs(1))?;
        ui.press_keys(&["w"])?;
        ui.wait_for("origin=xyzw")?;

        ui.press("id:open.file")?;
        ui.wait_for("id:workbench.query")?;
        assert!(ui.screen().selected("id:workbench.files")?);
        ui.press_keys(&["i", "n", "c", "t", "r", "s"])?;
        ui.wait_for("id:workbench.result-0")?;
        ui.wait_for("inactive.rs")?;
        ui.press_key("escape")?;
        ui.wait_for_gone("id:workbench.query", Duration::from_secs(1))?;
        ui.press_keys(&["q"])?;
        ui.wait_for("origin=xyzwq")?;

        // Running the action from Find Action keeps the same initial scope
        // and returns focus to the editor field when cancelled.
        ui.press_key("mod+shift+p")?;
        ui.wait_for("id:workbench.query")?;
        ui.type_text("id:workbench.query", "gocls")?;
        ui.wait_for("Go to Class…")?;
        ui.press("Go to Class…")?;
        ui.wait_for_gone("Go to Class…", Duration::from_secs(2))?;
        assert!(ui.screen().selected("id:workbench.classes")?);
        assert!(!ui.screen().selected("id:workbench.all")?);
        ui.press_key("escape")?;
        ui.wait_for_gone("id:workbench.query", Duration::from_secs(1))?;
        ui.press_keys(&["r"])?;
        ui.wait_for("origin=xyzwqr")
    }

    #[component]
    fn SettingsSearchHarness() -> impl IntoElement {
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
            .child(crate::windows::settings_window())
    }

    #[test]
    fn settings_scope_opens_subpages_without_duplicate_commands() -> Result<(), String> {
        let mut config =
            nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<SettingsSearchHarness>());
        config.environment.os = nsh_core::platform::Os::MacOs;
        config.environment.idiom = nsh_core::platform::Idiom::Desktop;
        config.viewport = nsh_engine::Size::new(px(1100.), px(700.));
        let mut ui = nsh_testing::Headless::start(config).unwrap();
        ui.wait_for("selected Some(0)")?;

        for (query, expected_detail, expected_nav_id, expected_panel) in [
            (
                "Code Style",
                "Settings › Editor",
                "id:settings.code_style",
                "panel CodeStyle",
            ),
            (
                "Inspections",
                "Settings › Editor",
                "id:settings.inspections",
                "panel Inspections",
            ),
            (
                "Actions on Save",
                "Settings › Tools",
                "id:vision.save",
                "panel ActionsOnSave",
            ),
        ] {
            ui.press_key("mod+p")?;
            ui.wait_for("id:workbench.query")?;
            ui.press("id:workbench.settings")?;
            ui.type_text("id:workbench.query", query)?;
            ui.wait_for("id:workbench.result-0")?;
            ui.wait_for(expected_detail)?;
            ui.press_key("enter")?;
            ui.wait_for(expected_panel)?;
            ui.wait_for(expected_nav_id)?;
            assert!(ui.screen().selected(expected_nav_id)?);
            ui.press("id:settings-cancel")?;
            ui.wait_for_gone("id:settings-footer", Duration::from_secs(1))?;
        }

        // Overlapping Keymap entry appears only once in Settings scope and still opens Keymap.
        ui.press_key("mod+p")?;
        ui.wait_for("id:workbench.query")?;
        ui.press("id:workbench.settings")?;
        ui.type_text("id:workbench.query", "Keymap")?;
        ui.wait_for("id:workbench.result-0")?;
        assert!(
            ui.screen()
                .layout("id:workbench.result-1")
                .ok()
                .flatten()
                .is_none(),
            "Keymap must not emit a duplicate second result row in Settings scope"
        );
        ui.press_key("enter")?;
        ui.wait_for("panel Keymap")?;
        ui.wait_for("id:workbench.keymap")?;
        assert!(ui.screen().selected("id:workbench.keymap")?);
        Ok(())
    }

    #[component]
    fn NavigationDarkZhCn() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        nsh_core::element::set_color_scheme(Appearance::Dark);
        crate::i18n::init_i18n(crate::LanguageOption::ZhCn);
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
            .child(crate::windows::settings_window())
    }

    #[test]
    fn settings_scope_opens_zh_cn_subpages_via_keyboard_in_dark_theme() -> Result<(), String> {
        let mut config =
            nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<NavigationDarkZhCn>());
        config.environment.os = nsh_core::platform::Os::MacOs;
        config.environment.idiom = nsh_core::platform::Idiom::Desktop;
        config.viewport = nsh_engine::Size::new(px(1100.), px(700.));
        let mut ui = nsh_testing::Headless::start(config).unwrap();
        ui.wait_for("selected Some(0)")?;

        for (query, expected_nav_id, expected_panel) in [
            ("代码样式", "id:settings.code_style", "panel CodeStyle"),
            ("检查", "id:settings.inspections", "panel Inspections"),
            ("保存时操作", "id:vision.save", "panel ActionsOnSave"),
        ] {
            ui.press_key("mod+p")?;
            ui.wait_for("id:workbench.query")?;
            ui.press("id:workbench.settings")?;
            ui.type_text("id:workbench.query", query)?;
            ui.wait_for("id:workbench.result-0")?;
            ui.press_key("down")?;
            ui.press_key("up")?;
            assert!(ui.screen().selected("id:workbench.result-0")?);
            ui.press_key("enter")?;
            ui.wait_for(expected_panel)?;
            ui.wait_for(expected_nav_id)?;
            assert!(ui.screen().selected(expected_nav_id)?);
            ui.press("id:settings-cancel")?;
            ui.wait_for_gone("id:settings-footer", Duration::from_secs(1))?;
        }
        Ok(())
    }

    struct SearchIconPlugins(std::sync::Arc<Catalog>);

    impl open_deveco_core::plugin::PluginService for SearchIconPlugins {
        fn catalog(&self) -> std::sync::Arc<Catalog> {
            self.0.clone()
        }
    }

    struct RestoreSearchIcons(open_deveco_core::AppServices);

    impl Drop for RestoreSearchIcons {
        fn drop(&mut self) {
            crate::services::set_app_services(self.0.clone());
        }
    }

    #[component]
    fn SearchZedIconsHarness() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::LanguageOption::En);
        crate::plugins::initialize();
        crate::theme::choose_icon_theme(false, Some("search.light".into()));
        store::seed_plugin_editor();
        crate::plugins::bind_shortcuts();
        view()
            .size_full()
            .flex_col()
            .child(text(|| {
                format!("selected {:?}", store::active_file_index())
            }))
            .child(crate::plugins::plugin_window())
    }

    #[test]
    fn search_everywhere_renders_zed_icon_theme_for_file_results() -> Result<(), String> {
        use open_deveco_core::plugin::{FileIconEntry, IconTheme, ThemeAppearance};
        use std::{collections::BTreeMap, sync::Arc};

        let old = crate::services::app_services();
        let _restore = RestoreSearchIcons(old.clone());
        let svg_bytes: Arc<[u8]> = Arc::from(
            br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><rect width="16" height="16" fill="#e06c75"/></svg>"##
                .as_slice(),
        );
        let catalog = Arc::new(Catalog {
            generation: 1,
            icon_themes: vec![
                IconTheme {
                    id: "search.light".into(),
                    plugin_id: "search-icons".into(),
                    family: "Search Icons".into(),
                    name: "Search Light".into(),
                    appearance: Some(ThemeAppearance::Light),
                    file_suffixes: BTreeMap::from([("rs".into(), "rust".into())]),
                    file_icons: BTreeMap::from([(
                        "rust".into(),
                        FileIconEntry {
                            path: "icons/rust.svg".into(),
                        },
                    )]),
                    assets: BTreeMap::from([("icons/rust.svg".into(), svg_bytes.clone())]),
                    ..Default::default()
                },
                IconTheme {
                    id: "search.dark".into(),
                    plugin_id: "search-icons".into(),
                    family: "Search Icons".into(),
                    name: "Search Dark".into(),
                    appearance: Some(ThemeAppearance::Dark),
                    file_suffixes: BTreeMap::from([("rs".into(), "rust".into())]),
                    file_icons: BTreeMap::from([(
                        "rust".into(),
                        FileIconEntry {
                            path: "icons/dark-rust.svg".into(),
                        },
                    )]),
                    assets: BTreeMap::from([("icons/dark-rust.svg".into(), svg_bytes)]),
                    ..Default::default()
                },
            ],
            ..Default::default()
        });
        crate::services::set_app_services(open_deveco_core::AppServices {
            plugins: Arc::new(SearchIconPlugins(catalog)),
            ..old
        });

        let mut config =
            nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<SearchZedIconsHarness>());
        config.environment.color_scheme = nsh_core::platform::ColorScheme::Light;
        config.viewport = nsh_engine::Size::new(px(1100.), px(700.));
        let mut ui = nsh_testing::Headless::start(config).unwrap();
        ui.wait_for("selected Some(0)")?;
        ui.press_key("mod+p")?;
        ui.wait_for("id:workbench.query")?;
        ui.press("id:workbench.files")?;
        ui.type_text("id:workbench.query", "inctrs")?;
        ui.wait_for("id:workbench.result-0 >> id:zed-icon:icons/rust.svg")?;

        ui.set_environment("dark", |env| {
            env.color_scheme = nsh_core::platform::ColorScheme::Dark;
        })?;
        ui.wait_for("id:workbench.result-0 >> id:zed-icon:icons/dark-rust.svg")
    }

    fn large_search_files() -> Vec<(String, PathBuf)> {
        let root = PathBuf::from("/project");
        let mut files = Vec::with_capacity(50_001);
        let shorter = "entry/src/main/ets/pages/CarOnly.ets".to_owned();
        files.push((shorter.clone(), root.join(shorter)));
        for i in 0..50_000 {
            let path = format!("entry/src/main/ets/feature{i:04}/pages/CartItem{i:06}.ets");
            files.push((path.clone(), root.join(path)));
        }
        files
    }

    #[component]
    fn LargeFileSearchHarness() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        crate::plugins::initialize();
        store::seed_search_files(large_search_files());
        crate::plugins::bind_shortcuts();
        view()
            .size_full()
            .flex_col()
            .child(text(|| format!("split {:?}", store::split_file_index())))
            .child(crate::plugins::plugin_window())
    }

    #[test]
    fn fast_typing_backspace_pagination_scroll_and_split_on_large_file_sets() -> Result<(), String>
    {
        let mut config =
            nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<LargeFileSearchHarness>());
        config.environment.os = nsh_core::platform::Os::MacOs;
        config.environment.idiom = nsh_core::platform::Idiom::Desktop;
        config.viewport = nsh_engine::Size::new(px(1100.), px(700.));
        let mut ui = nsh_testing::Headless::start(config).unwrap();
        ui.wait_for("split None")?;
        ui.press_key("mod+p")?;
        ui.wait_for("id:workbench.query")?;
        ui.press("id:workbench.files")?;

        // Type faster than the background search can settle; only the latest
        // query ("cart") must remain visible.
        ui.press_keys(&["z", "z", "backspace", "backspace", "c", "a", "r", "t"])?;
        ui.wait_for("id:workbench.result-0 >> CartItem000000.ets")?;
        ui.wait_for("id:workbench.result-59")?;

        // Backspacing to "car" surfaces the shorter filename match.
        ui.press_key("backspace")?;
        ui.wait_for("id:workbench.result-0 >> CarOnly.ets")?;

        ui.type_text("id:workbench.query", "t")?;
        ui.wait_for("id:workbench.result-0 >> CartItem000000.ets")?;
        ui.wait_for("id:workbench.result-59")?;
        ui.press("id:workbench.more")?;
        ui.wait_for("id:workbench.result-60")?;
        ui.wait_for("id:workbench.result-119")?;

        ui.scroll("id:workbench.results", px(30. * ROW_HEIGHT))?;
        let top = ui
            .screen()
            .layout("id:workbench.result-0")?
            .expect("top result row");
        assert!(top.clipped);
        let visible = ui
            .screen()
            .layout("id:workbench.result-30")?
            .expect("scrolled result row");
        assert!(!visible.clipped);

        ui.clear("id:workbench.query")?;
        ui.type_text("id:workbench.query", "zzzz")?;
        ui.wait_for("Nothing to show")?;

        ui.clear("id:workbench.query")?;
        ui.type_text("id:workbench.query", "cart")?;
        ui.wait_for("id:workbench.open_right")?;
        ui.press("id:workbench.open_right")?;
        ui.wait_for("split Some(1)")
    }
}

#[cfg(test)]
mod text_snapshot {
    use super::*;
    use nsh_engine::EngineConfig;
    use nsh_testing::Headless;
    use open_deveco_core::{
        AppServices, CoreError, CoreResult, LogRecordLevel, OutlineSymbol, ProjectInfo,
        ProjectService, ProjectTreeItem, RecentProjectRecord, ResourceEntry, ToolchainSettings,
        WorkspaceSearchOptions,
    };
    use std::collections::BTreeMap;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::sync::{Arc, Condvar, Mutex};
    use std::time::Duration;

    static TEXT_SNAPSHOT_LOCK: Mutex<()> = Mutex::new(());

    const DISK_HIT: &str =
        "base line\nconst emoji = '🌳';\nDiskOnlyLine\nCancelFirst\nCancelSecond\n";
    const UNSAVED_HIT: &str =
        "base line\nconst emoji = '🌳'; UniqueUnsaved\nCancelFirst\nCancelSecond\n";

    fn snapshot_root() -> PathBuf {
        std::env::temp_dir().join("open-deveco-issue-948-snapshot")
    }

    fn switch_root(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!("open-deveco-issue-948-{name}"))
    }

    struct SearchGate {
        query: String,
        entered: AtomicBool,
        open: Mutex<bool>,
        ready: Condvar,
    }

    impl SearchGate {
        fn new(query: &str) -> Arc<Self> {
            Arc::new(Self {
                query: query.to_owned(),
                entered: AtomicBool::new(false),
                open: Mutex::new(false),
                ready: Condvar::new(),
            })
        }

        fn wait(&self) {
            self.entered.store(true, Ordering::SeqCst);
            let mut open = self.open.lock().unwrap();
            while !*open {
                open = self.ready.wait(open).unwrap();
            }
        }

        fn release(&self) {
            *self.open.lock().unwrap() = true;
            self.ready.notify_all();
        }
    }

    struct SnapshotProject {
        disk: Mutex<BTreeMap<PathBuf, String>>,
        gates: Mutex<Vec<Arc<SearchGate>>>,
        calls: Mutex<Vec<(String, BTreeMap<PathBuf, String>)>>,
        completed: AtomicUsize,
        text_calls: AtomicUsize,
    }

    impl SnapshotProject {
        fn new(disk: BTreeMap<PathBuf, String>) -> Self {
            Self {
                disk: Mutex::new(disk),
                gates: Mutex::new(Vec::new()),
                calls: Mutex::new(Vec::new()),
                completed: AtomicUsize::new(0),
                text_calls: AtomicUsize::new(0),
            }
        }

        fn add_gate(&self, query: &str) -> Arc<SearchGate> {
            let gate = SearchGate::new(query);
            self.gates.lock().unwrap().push(gate.clone());
            gate
        }

        fn set_disk(&self, path: PathBuf, content: &str) {
            self.disk.lock().unwrap().insert(path, content.to_owned());
        }

        fn search(
            &self,
            root: &Path,
            options: &WorkspaceSearchOptions,
            buffers: &BTreeMap<PathBuf, String>,
        ) -> Vec<open_deveco_core::WorkspaceSearchMatch> {
            if let Some(gate) = self
                .gates
                .lock()
                .unwrap()
                .iter()
                .find(|gate| gate.query == options.query)
                .cloned()
            {
                gate.wait();
            }
            let disk = self.disk.lock().unwrap();
            search_text(&disk, root, options, buffers)
        }
    }

    fn search_text(
        disk: &BTreeMap<PathBuf, String>,
        root: &Path,
        options: &WorkspaceSearchOptions,
        buffers: &BTreeMap<PathBuf, String>,
    ) -> Vec<open_deveco_core::WorkspaceSearchMatch> {
        if options.query.is_empty() || options.limit == 0 {
            return Vec::new();
        }
        let needle = if options.case_sensitive {
            options.query.clone()
        } else {
            options.query.to_ascii_lowercase()
        };
        let mut hits = Vec::new();
        for (path, disk_text) in disk {
            if !path.starts_with(root) {
                continue;
            }
            let text = buffers.get(path).unwrap_or(disk_text);
            if text.len() > 2 * 1024 * 1024 || text.contains('\0') {
                continue;
            }
            let relative = path
                .strip_prefix(root)
                .expect("search root")
                .to_string_lossy()
                .replace('\\', "/");
            let text = text.strip_prefix('\u{feff}').unwrap_or(text);
            for (index, line) in text.split('\n').enumerate() {
                let line = line.strip_suffix('\r').unwrap_or(line);
                let haystack = if options.case_sensitive {
                    line.to_owned()
                } else {
                    line.to_ascii_lowercase()
                };
                let mut from = 0;
                while let Some(offset) = haystack[from..].find(&needle) {
                    let at = from + offset;
                    let column = line[..at].encode_utf16().count() as u32 + 1;
                    hits.push(open_deveco_core::WorkspaceSearchMatch {
                        relative_path: relative.clone(),
                        full_path: path.clone(),
                        line: index as u32 + 1,
                        column,
                        preview: line.trim().to_owned(),
                    });
                    if hits.len() >= options.limit {
                        return hits;
                    }
                    from = at + needle.len().max(1);
                }
            }
        }
        hits
    }

    impl ProjectService for SnapshotProject {
        fn name(&self) -> &'static str {
            "snapshot-project"
        }

        fn detect_project(&self, root: &Path) -> CoreResult<ProjectInfo> {
            Ok(ProjectInfo {
                arkui_x: None,
                name: "Snapshot".into(),
                root: root.to_path_buf(),
                bundle_name: None,
                modules: Vec::new(),
                products: Vec::new(),
                build_modes: Vec::new(),
            })
        }

        fn list_recent_projects(&self) -> CoreResult<Vec<RecentProjectRecord>> {
            Ok(Vec::new())
        }

        fn save_recent_project(&self, _: &ProjectInfo) -> CoreResult<()> {
            Ok(())
        }

        fn list_project_files(&self, _: &Path) -> CoreResult<Vec<ProjectTreeItem>> {
            Ok(Vec::new())
        }

        fn read_project_file(&self, path: &Path) -> CoreResult<String> {
            self.disk
                .lock()
                .unwrap()
                .get(path)
                .cloned()
                .ok_or_else(|| CoreError::InvalidInput(format!("missing {}", path.display())))
        }

        fn write_project_file(&self, path: &Path, content: &str) -> CoreResult<()> {
            self.disk
                .lock()
                .unwrap()
                .insert(path.to_path_buf(), content.to_owned());
            Ok(())
        }

        fn rename_project_file(&self, _: &Path, _: &Path) -> CoreResult<()> {
            Ok(())
        }

        fn create_project_entry(&self, _: &Path, _: &Path, _: bool) -> CoreResult<()> {
            Ok(())
        }

        fn delete_project_entry(&self, _: &Path, _: &Path) -> CoreResult<()> {
            Ok(())
        }

        fn index_resources(&self, _: &Path) -> CoreResult<Vec<ResourceEntry>> {
            Ok(Vec::new())
        }

        fn extract_outline(&self, _: &Path, _: &str) -> CoreResult<Vec<OutlineSymbol>> {
            Ok(Vec::new())
        }

        fn load_toolchain_settings(&self) -> CoreResult<ToolchainSettings> {
            Ok(ToolchainSettings::default())
        }

        fn save_toolchain_settings(&self, _: &ToolchainSettings) -> CoreResult<()> {
            Ok(())
        }

        fn load_ui_locale(&self) -> CoreResult<Option<String>> {
            Ok(None)
        }

        fn save_ui_locale(&self, _: Option<&str>) -> CoreResult<()> {
            Ok(())
        }

        fn load_log_level(&self) -> CoreResult<Option<String>> {
            Ok(None)
        }

        fn save_log_level(&self, _: LogRecordLevel) -> CoreResult<()> {
            Ok(())
        }

        fn detect_toolchain_settings(&self) -> CoreResult<ToolchainSettings> {
            Ok(ToolchainSettings::default())
        }

        fn watch_workspace(&self, _: &Path) -> CoreResult<()> {
            Ok(())
        }

        fn take_workspace_changed(&self) -> bool {
            false
        }

        fn resolve_resource(&self, _: &Path, _: &str) -> CoreResult<Option<String>> {
            Ok(None)
        }

        fn search_workspace_text(
            &self,
            root: &Path,
            query: &str,
            case_sensitive: bool,
            limit: usize,
        ) -> CoreResult<Vec<open_deveco_core::WorkspaceSearchMatch>> {
            self.text_calls.fetch_add(1, Ordering::SeqCst);
            let disk = self.disk.lock().unwrap();
            Ok(search_text(
                &disk,
                root,
                &WorkspaceSearchOptions {
                    query: query.into(),
                    case_sensitive,
                    limit,
                    ..Default::default()
                },
                &BTreeMap::new(),
            ))
        }

        fn search_workspace(
            &self,
            root: &Path,
            options: &WorkspaceSearchOptions,
        ) -> CoreResult<Vec<open_deveco_core::WorkspaceSearchMatch>> {
            self.search_workspace_text(root, &options.query, options.case_sensitive, options.limit)
        }

        fn search_workspace_buffers(
            &self,
            root: &Path,
            options: &WorkspaceSearchOptions,
            buffers: &BTreeMap<PathBuf, String>,
        ) -> CoreResult<Vec<open_deveco_core::WorkspaceSearchMatch>> {
            self.calls
                .lock()
                .unwrap()
                .push((options.query.clone(), buffers.clone()));
            let hits = self.search(root, options, buffers);
            self.completed.fetch_add(1, Ordering::SeqCst);
            Ok(hits)
        }
    }

    struct RestoreServices(AppServices);

    impl Drop for RestoreServices {
        fn drop(&mut self) {
            crate::services::set_app_services(self.0.clone());
        }
    }

    fn install(project: Arc<SnapshotProject>) -> RestoreServices {
        let previous = crate::services::app_services();
        crate::services::set_app_services(AppServices {
            project,
            ..crate::services::test_services()
        });
        RestoreServices(previous)
    }

    fn wait_atomic(ui: &mut Headless, what: &str, done: impl Fn() -> bool) -> Result<(), String> {
        let deadline = std::time::Instant::now() + Duration::from_secs(2);
        loop {
            if done() {
                return Ok(());
            }
            if std::time::Instant::now() >= deadline {
                return Err(format!("{what} never happened"));
            }
            ui.wait(Duration::from_millis(20))?;
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[component]
    fn SnapshotHarness() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        crate::plugins::initialize();
        let jump = signal(Option::<(u32, u32)>::None);
        view()
            .size_full()
            .flex_col()
            .child(secondary_button("Seed", || {
                store::seed_search_workspace(
                    snapshot_root(),
                    &[("entry/Index.ets", DISK_HIT, false)],
                );
            }))
            .child(secondary_button("Unsaved", || {
                store::seed_search_buffer("entry/Index.ets", UNSAVED_HIT, true);
            }))
            .child(secondary_button("Undo", || {
                store::seed_search_buffer("entry/Index.ets", DISK_HIT, true);
            }))
            .child(secondary_button("Saved", || {
                store::seed_search_buffer("entry/Index.ets", UNSAVED_HIT, false);
            }))
            .child(secondary_button("Open Search", || {
                crate::plugins::open_everywhere();
            }))
            .child(secondary_button("Capture Jump", move || {
                jump.set(store::take_pending_jump());
            }))
            .child(text(move || match jump.get() {
                Some((line, column)) => format!("jump Some(({line}, {column}))"),
                None => "jump none".to_owned(),
            }))
            .child(crate::plugins::plugin_window())
    }

    #[test]
    fn search_everywhere_text_uses_unsaved_buffers_and_utf16_jumps() -> Result<(), String> {
        let _lock = TEXT_SNAPSHOT_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let root = snapshot_root();
        let path = root.join("entry/Index.ets");
        let mock = Arc::new(SnapshotProject::new(BTreeMap::from([(
            path.clone(),
            DISK_HIT.to_owned(),
        )])));
        let _restore = install(mock.clone());
        let config = EngineConfig::new(nsh_testing::windowed_root::<SnapshotHarness>());
        let mut ui = Headless::start(config).unwrap();
        ui.wait_for("jump none")?;
        ui.press("Seed")?;
        ui.press("Unsaved")?;

        ui.press("Open Search")?;
        ui.wait_for("id:workbench.query")?;
        ui.press("id:workbench.text")?;
        ui.type_text("id:workbench.query", "UniqueUnsaved")?;
        ui.wait_for("entry/Index.ets:2:21")?;
        assert!(ui.screen().shows("const emoji = '🌳'; UniqueUnsaved"));
        {
            let calls = mock.calls.lock().unwrap();
            let (query, buffers) = calls.last().expect("search call");
            assert_eq!(query, "UniqueUnsaved");
            assert_eq!(buffers.get(&path).map(String::as_str), Some(UNSAVED_HIT));
        }
        assert_eq!(mock.text_calls.load(Ordering::SeqCst), 0);
        ui.press("id:workbench.result-0")?;
        ui.wait_for_gone("id:workbench.query", Duration::from_secs(2))?;
        ui.press("Capture Jump")?;
        ui.wait_for("jump Some((1, 20))")?;

        // A line deleted in the unsaved buffer no longer matches disk content.
        ui.press("Open Search")?;
        ui.wait_for("id:workbench.query")?;
        ui.press("id:workbench.text")?;
        ui.type_text("id:workbench.query", "DiskOnlyLine")?;
        ui.wait_for("Nothing to show")?;
        ui.press_key("escape")?;
        ui.wait_for_gone("id:workbench.query", Duration::from_secs(1))?;

        // Undo restores the disk snapshot without saving.
        ui.press("Undo")?;
        ui.press("Open Search")?;
        ui.wait_for("id:workbench.query")?;
        ui.press("id:workbench.text")?;
        ui.type_text("id:workbench.query", "UniqueUnsaved")?;
        ui.wait_for("Nothing to show")?;
        ui.clear("id:workbench.query")?;
        ui.type_text("id:workbench.query", "DiskOnlyLine")?;
        ui.wait_for("entry/Index.ets:3:1")?;
        ui.press_key("escape")?;
        ui.wait_for_gone("id:workbench.query", Duration::from_secs(1))?;

        // Saving publishes the text to disk and clears dirty buffers.
        mock.set_disk(path.clone(), UNSAVED_HIT);
        ui.press("Saved")?;
        ui.press("Open Search")?;
        ui.wait_for("id:workbench.query")?;
        ui.press("id:workbench.text")?;
        ui.type_text("id:workbench.query", "UniqueUnsaved")?;
        ui.wait_for("entry/Index.ets:2:21")?;
        {
            let calls = mock.calls.lock().unwrap();
            let (query, buffers) = calls.last().expect("saved search call");
            assert_eq!(query, "UniqueUnsaved");
            assert!(
                buffers.is_empty(),
                "clean saved buffers must resolve to disk"
            );
        }
        assert!(ui.screen().shows("jump Some((1, 20))"));
        Ok(())
    }

    #[test]
    fn search_everywhere_text_discards_superseded_query_results() -> Result<(), String> {
        let _lock = TEXT_SNAPSHOT_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let root = snapshot_root();
        let path = root.join("entry/Index.ets");
        let mock = Arc::new(SnapshotProject::new(BTreeMap::from([(
            path,
            DISK_HIT.to_owned(),
        )])));
        let first = mock.add_gate("CancelFirst");
        let second = mock.add_gate("CancelSecond");
        let _restore = install(mock.clone());
        let config = EngineConfig::new(nsh_testing::windowed_root::<SnapshotHarness>());
        let mut ui = Headless::start(config).unwrap();
        ui.wait_for("jump none")?;
        ui.press("Seed")?;
        ui.press("Open Search")?;
        ui.wait_for("id:workbench.query")?;
        ui.press("id:workbench.text")?;
        ui.type_text("id:workbench.query", "CancelFirst")?;
        wait_atomic(&mut ui, "first search enters", || {
            first.entered.load(Ordering::SeqCst)
        })?;
        ui.clear("id:workbench.query")?;
        ui.type_text("id:workbench.query", "CancelSecond")?;
        first.release();
        wait_atomic(&mut ui, "superseded search reaches second query", || {
            second.entered.load(Ordering::SeqCst)
        })?;
        assert_eq!(mock.completed.load(Ordering::SeqCst), 1);
        assert!(!ui.screen().shows("entry/Index.ets:4:1"));
        assert!(!ui.screen().shows("CancelFirst"));
        second.release();
        ui.wait_for("entry/Index.ets:5:1")?;
        ui.wait_for("CancelSecond")?;
        assert!(!ui.screen().shows("entry/Index.ets:4:1"));
        assert_eq!(mock.completed.load(Ordering::SeqCst), 2);
        let calls = mock.calls.lock().unwrap();
        assert_eq!(calls.len(), 2);
        assert_eq!(calls[0].0, "CancelFirst");
        assert_eq!(calls[1].0, "CancelSecond");
        Ok(())
    }

    #[component]
    fn SwitchHarness() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        crate::plugins::initialize();
        let result = signal("result idle".to_owned());
        view()
            .size_full()
            .flex_col()
            .child(secondary_button("Seed A", || {
                store::seed_search_workspace(
                    switch_root("a"),
                    &[("entry/Index.ets", "ProjectADisk\n", false)],
                );
                store::seed_search_buffer("entry/Index.ets", "ProjectAUnsaved\n", true);
            }))
            .child(secondary_button("Switch B", || {
                store::seed_search_workspace(
                    switch_root("b"),
                    &[("entry/Index.ets", "ProjectBToken\n", false)],
                );
            }))
            .child(secondary_button("Start A", move || {
                store::request_search_text("ProjectAUnsaved".into(), 10, move |outcome| {
                    result.set(match outcome {
                        Ok(hits) => {
                            format!("result {:?}", hits.first().map(|hit| hit.preview.clone()))
                        }
                        Err(error) => format!("error {error}"),
                    });
                });
            }))
            .child(text(move || result.get()))
            .child(text(|| {
                format!("root {}", store::current_project_root().display())
            }))
            .child(secondary_button("Open Search", || {
                crate::plugins::open_everywhere();
            }))
            .child(crate::plugins::plugin_window())
    }

    #[test]
    fn switching_projects_drops_stale_text_results_and_uses_new_root() -> Result<(), String> {
        let _lock = TEXT_SNAPSHOT_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let root_a = switch_root("a");
        let root_b = switch_root("b");
        let path_a = root_a.join("entry/Index.ets");
        let path_b = root_b.join("entry/Index.ets");
        let mock = Arc::new(SnapshotProject::new(BTreeMap::from([
            (path_a.clone(), "ProjectADisk\n".to_owned()),
            (path_b, "ProjectBToken\n".to_owned()),
        ])));
        let gate = mock.add_gate("ProjectAUnsaved");
        let _restore = install(mock.clone());
        let config = EngineConfig::new(nsh_testing::windowed_root::<SwitchHarness>());
        let mut ui = Headless::start(config).unwrap();
        ui.wait_for("result idle")?;
        ui.press("Seed A")?;
        ui.wait_for(&format!("root {}", root_a.display()))?;
        ui.press("Start A")?;
        wait_atomic(&mut ui, "old project search enters", || {
            gate.entered.load(Ordering::SeqCst)
        })?;
        {
            let calls = mock.calls.lock().unwrap();
            assert_eq!(calls.len(), 1);
            assert_eq!(
                calls[0].1.get(&path_a).map(String::as_str),
                Some("ProjectAUnsaved\n")
            );
        }
        ui.press("Switch B")?;
        ui.wait_for(&format!("root {}", root_b.display()))?;
        gate.release();
        wait_atomic(&mut ui, "stale search completes", || {
            mock.completed.load(Ordering::SeqCst) == 1
        })?;
        ui.wait(Duration::from_millis(100))?;
        assert!(ui.screen().shows("result idle"));
        assert!(!ui.screen().shows("ProjectAUnsaved"));

        ui.press("Open Search")?;
        ui.wait_for("id:workbench.query")?;
        ui.press("id:workbench.text")?;
        ui.type_text("id:workbench.query", "ProjectBToken")?;
        ui.wait_for("entry/Index.ets:1:1")?;
        ui.wait_for("ProjectBToken")?;
        {
            let calls = mock.calls.lock().unwrap();
            let (query, buffers) = calls.last().expect("new project search");
            assert_eq!(query, "ProjectBToken");
            assert!(
                buffers.is_empty(),
                "new project must not inherit old buffers"
            );
        }
        Ok(())
    }
}
