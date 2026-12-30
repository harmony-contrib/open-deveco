use nsh_base::theme;
use nsh_core::{
    element::{KeyBindingHandle, KeyOptions, on_key_with_handle},
    keymap::{Key, Keystroke},
    prelude::*,
};
use open_deveco_core::plugin::{Action, MenuEntry, Request};
use std::{
    cell::RefCell,
    collections::HashMap,
    rc::Rc,
    time::{Duration, Instant},
};

use crate::{
    controls::{
        FloatingMenuItem, button, context_menu_action_with_shortcut, context_submenu_with_state,
        menu_divider, top_menu,
    },
    i18n::tr,
    icons::Lucide,
    store,
};

use super::{
    controller::{Page, background_task, catalog, report_error, show, ui_state},
    editor::Target,
    form::Values,
};

const PALETTE: &str = "commandPalette";

pub(crate) fn open_everywhere() {
    open_everywhere_scope(super::search::Scope::All);
}

pub(crate) fn open_search_files() {
    open_everywhere_scope(super::search::Scope::Files);
}

pub(crate) fn open_search_classes() {
    open_everywhere_scope(super::search::Scope::Classes);
}

pub(crate) fn open_search_text() {
    open_everywhere_scope(super::search::Scope::Text);
}

fn open_everywhere_scope(scope: super::search::Scope) {
    show(Some(Page::Everywhere { scope }));
    if matches!(
        scope,
        super::search::Scope::All | super::search::Scope::Classes | super::search::Scope::Symbols
    ) {
        store::set_workspace_symbol_query(String::new());
    }
}

pub(crate) fn open_palette() {
    show(Some(Page::Palette));
}

pub(super) fn palette_actions() -> Vec<Action> {
    catalog().actions(PALETTE, &Target::focused().context())
}

pub(super) fn run_from_palette(id: &str) {
    super::app_owner().run(|| {
        show(None);
        dispatch(PALETTE, &Target::focused(), id);
    });
}

/// Re-evaluate the current target rather than using whichever document was
/// focused when the command's enclosing menu was constructed.
pub(super) fn dispatch(location: &'static str, target: &Target, id: &str) {
    invoke(location, target, id, None, None);
}

pub(super) fn run_from_panel(id: &str, values: Values, tab: Option<usize>) {
    invoke(PALETTE, &Target::focused(), id, Some((values, tab)), None);
}

pub(super) fn run_from_docked_panel(
    provider: &str,
    window_id: &str,
    tab_id: Option<&str>,
    id: &str,
    values: Values,
) {
    let current = catalog();
    let target = Target::focused();
    let ctx = target.context();
    let Some(action) = current
        .actions(PALETTE, &ctx)
        .into_iter()
        .find(|a| a.command.plugin_id == provider && a.command.id == id && a.enabled)
    else {
        report_error(nsh_core::t!("plugins.unavailable"));
        return;
    };
    let generation = current.generation;
    let can_read_document = current
        .plugins
        .iter()
        .any(|p| p.id == provider && p.permissions.iter().any(|s| s == "editor.read-document"));
    let mut request = Request {
        generation,
        kind: "command".into(),
        command: id.to_owned(),
        language: ctx.language,
        target: ctx.filename,
        data: serde_json::json!({
            "location": PALETTE,
            "locale": store::ui_language().tag(),
            "is_dir": ctx.is_dir,
            "read_only": ctx.read_only,
            "panel": {
                "id": window_id,
                "values": values
            }
        }),
        ..Request::default()
    };
    if let Some(tab) = tab_id {
        request.data["panel"]["tab"] = tab.into();
    }
    let _ = action;
    let guard = target.capture(&mut request, can_read_document);
    let provider_owned = provider.to_owned();
    let window_owned = window_id.to_owned();
    background_task(
        move |service| service.invoke_background(request),
        move |result| {
            let response = match result {
                Ok(response) => response,
                Err(error) => return report_error(error),
            };
            if !super::controller::generation_is_current(generation) {
                return report_error(nsh_core::t!("plugins.stale"));
            }
            if let Some(ref replacement) = response.replace_selection
                && guard.and_then(|g| g.apply(replacement.clone())).is_none()
            {
                return report_error(nsh_core::t!("plugins.stale"));
            }
            if let Some(message) = &response.message {
                store::set_status_custom(format!("{provider_owned} · {message}"));
            }
            super::dock_tools::apply_command_response(&provider_owned, &window_owned, &response);
            super::status_widgets::apply_command_response(&provider_owned, &response);
            super::banners::apply_command_response(&provider_owned, &response);
            super::status_widgets::refresh_all();
            super::banners::refresh_watched();
            super::annotations::refresh_all();
        },
    );
}

/// Run a plugin command from a notification action. Revalidate that the
/// declaring plugin is still enabled and the command is still registered.
pub(crate) fn run_from_notification(plugin_id: &str, id: &str) {
    let current = catalog();
    let available = current
        .plugins
        .iter()
        .any(|plugin| plugin.id == plugin_id && plugin.enabled)
        && current
            .commands
            .iter()
            .any(|command| command.id == id && command.plugin_id == plugin_id);
    if !available {
        return report_error(nsh_core::t!("plugins.unavailable"));
    }
    super::app_owner().run(|| {
        show(None);
        dispatch(PALETTE, &Target::focused(), id);
    });
}

pub(super) fn run_lens(provider: &str, id: &str, line: u32, column: u32, name: &str) {
    let target = Target::focused();
    if !catalog()
        .actions(PALETTE, &target.context())
        .iter()
        .any(|a| a.enabled && a.command.id == id && a.command.plugin_id == provider)
    {
        return report_error(nsh_core::t!("plugins.unavailable"));
    }
    invoke(PALETTE, &target, id, None, Some((line, column, name)));
}

fn invoke(
    location: &'static str,
    target: &Target,
    id: &str,
    form: Option<(Values, Option<usize>)>,
    lens: Option<(u32, u32, &str)>,
) {
    let current = catalog();
    let ctx = target.context();
    let Some(action) = current
        .actions(location, &ctx)
        .into_iter()
        .find(|a| a.command.id == id && a.enabled)
    else {
        report_error(nsh_core::t!("plugins.unavailable"));
        return;
    };
    let provider = action.command.plugin_id;
    let can_read_document = current
        .plugins
        .iter()
        .any(|p| p.id == provider && p.permissions.iter().any(|s| s == "editor.read-document"));
    let generation = current.generation;
    let mut request = Request {
        generation,
        kind: "command".to_string(),
        command: id.to_string(),
        language: ctx.language,
        target: ctx.filename,
        data: serde_json::json!({
            "location": location,
            "locale": store::ui_language().tag(),
            "is_dir": ctx.is_dir,
            "read_only": ctx.read_only
        }),
        ..Request::default()
    };
    let revision = ui_state().with_untracked(|s| s.revision);
    let mut origin = id.to_owned();
    let from_panel = form.is_some();
    if let Some((values, tab)) = form {
        let panel = ui_state().with_untracked(|s| {
            let Some(Page::Panel {
                provider: owner,
                id: panel_id,
                content,
            }) = &s.page
            else {
                return None;
            };
            if s.running || *owner != provider {
                return None;
            }
            let (body, tab_id) = match tab {
                Some(index) if index == s.active_tab => {
                    let body = content.get("tabs")?.get(index)?;
                    (body, Some(body.get("id")?.as_str()?.to_owned()))
                }
                None if content.get("tabs").is_none() => (content, None),
                _ => return None,
            };
            body.get("actions")?
                .as_array()?
                .iter()
                .take(16)
                .any(|v| v.as_str() == Some(id))
                .then(|| (panel_id.clone(), tab_id))
        });
        let Some((panel, tab_id)) = panel else {
            return report_error(nsh_core::t!("plugins.unavailable"));
        };
        origin = panel;
        request.data["panel"] = serde_json::json!({"id":origin,"values":values});
        if let Some(tab) = tab_id {
            request.data["panel"]["tab"] = tab.into();
        }
        ui_state().update(|s| {
            s.running = true;
            s.panel_error = None;
        });
    }
    let guard = target.capture(&mut request, can_read_document);
    if let Some((line, column, name)) = lens {
        request.line = line;
        request.column = column;
        request.data["name"] = name.into();
    }
    background_task(
        move |service| service.invoke_background(request),
        move |result| {
            let same_page = ui_state().with_untracked(|s| s.revision == revision);
            if from_panel {
                if !same_page {
                    return;
                }
                ui_state().update(|s| s.running = false);
            }
            let fail = |message: String| {
                if from_panel {
                    ui_state().update(|s| s.panel_error = Some(message.clone()));
                }
                report_error(message)
            };
            let response = match result {
                Ok(response) => response,
                Err(error) => return fail(error),
            };
            if !super::controller::generation_is_current(generation) {
                return fail(nsh_core::t!("plugins.stale"));
            }
            if let Some(ref replacement) = response.replace_selection
                && guard.and_then(|g| g.apply(replacement.clone())).is_none()
            {
                return fail(nsh_core::t!("plugins.stale"));
            }
            if let Some(message) = &response.message {
                store::set_status_custom(format!("{provider} · {message}"));
            }
            super::dock_tools::apply_command_response(&provider, &origin, &response);
            super::status_widgets::apply_command_response(&provider, &response);
            super::banners::apply_command_response(&provider, &response);
            if same_page && let Some(panel) = response.data.get("panel").filter(|p| p.is_object()) {
                let id = panel["id"]
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .unwrap_or(&origin)
                    .to_owned();
                show(Some(Page::Panel {
                    provider,
                    id,
                    content: panel.clone(),
                }));
            }
            super::status_widgets::refresh_all();
            super::banners::refresh_watched();
            super::annotations::refresh_all();
        },
    );
}

struct MenuContext<'a> {
    location: &'static str,
    target: &'a Target,
    locale: &'a str,
    shortcuts: &'a HashMap<String, String>,
}

fn menu_action_element(ctx: &MenuContext<'_>, action: Action, enabled: bool) -> AnyElement {
    let target = ctx.target.clone();
    let location = ctx.location;
    let label = action.command.localized_title(ctx.locale).to_owned();
    let icon = super::contributions::icon(&action.command.icon).unwrap_or(Lucide::Puzzle);
    let shortcut = ctx
        .shortcuts
        .get(&action.command.id)
        .cloned()
        .map(SharedString::from);
    context_menu_action_with_shortcut(
        Some(icon),
        SharedString::from(label),
        shortcut,
        move || !enabled,
        move || dispatch(location, &target, &action.command.id),
    )
    .into_element()
}

fn menu_group_element(
    ctx: &MenuContext<'_>,
    group: open_deveco_core::plugin::ActionGroup,
    enabled: bool,
    children: Vec<MenuEntry>,
) -> Option<AnyElement> {
    let children: Vec<AnyElement> = children
        .into_iter()
        .filter_map(|entry| render_menu_entry(ctx, entry, enabled))
        .collect();
    if children.is_empty() {
        return None;
    }
    let icon = super::contributions::icon(&group.icon).unwrap_or(Lucide::Puzzle);
    let label = group.localized_title(ctx.locale).to_owned();
    Some(
        context_submenu_with_state(Some(icon), SharedString::from(label), children, !enabled)
            .into_element(),
    )
}

fn render_menu_entry(ctx: &MenuContext<'_>, entry: MenuEntry, enabled: bool) -> Option<AnyElement> {
    match entry {
        MenuEntry::Action(action) => {
            let active = enabled && action.enabled;
            Some(menu_action_element(ctx, action, active))
        }
        MenuEntry::Group {
            group,
            enabled: group_enabled,
            children,
        } => menu_group_element(ctx, group, enabled && group_enabled, children),
    }
}

/// NSH menu children are created lazily on every opening. This keeps the
/// menu live after reload without rebuilding every tree node or editor tab.
pub(crate) fn menu_items(location: &'static str, target: Target) -> AnyElement {
    dynamic(move || {
        let current = catalog();
        if current.menus.is_empty() && current.action_groups.is_empty() {
            return Vec::new();
        }
        let entries = current.menu_entries(location, &target.context());
        let mut items = Vec::new();
        if !entries.is_empty() && matches!(location, "projectTree.context" | "editorTab.context") {
            items.push(menu_divider().into_element());
        }
        let locale = store::ui_language().tag().to_owned();
        let shortcuts = shortcut_labels();
        let ctx = MenuContext {
            location,
            target: &target,
            locale: &locale,
            shortcuts: &shortcuts,
        };
        for entry in entries {
            if let Some(element) = render_menu_entry(&ctx, entry, true) {
                items.push(element);
            }
        }
        items
    })
}

/// Build nested floating context menu entries from the same catalog tree.
pub(crate) fn floating_entries(location: &'static str, target: &Target) -> Vec<FloatingMenuItem> {
    fn convert(ctx: &MenuContext<'_>, entry: MenuEntry, enabled: bool) -> Option<FloatingMenuItem> {
        match entry {
            MenuEntry::Action(action) => {
                let target = ctx.target.clone();
                let location = ctx.location;
                let label: SharedString =
                    action.command.localized_title(ctx.locale).to_owned().into();
                let icon =
                    super::contributions::icon(&action.command.icon).unwrap_or(Lucide::Puzzle);
                let shortcut = ctx
                    .shortcuts
                    .get(&action.command.id)
                    .cloned()
                    .map(SharedString::from);
                let enabled = enabled && action.enabled;
                Some(FloatingMenuItem::action(
                    Some(icon),
                    label,
                    shortcut,
                    !enabled,
                    move || dispatch(location, &target, &action.command.id),
                ))
            }
            MenuEntry::Group {
                group,
                enabled: group_enabled,
                children,
            } => {
                let enabled = enabled && group_enabled;
                let items: Vec<_> = children
                    .into_iter()
                    .filter_map(|child| convert(ctx, child, enabled))
                    .collect();
                if items.is_empty() {
                    return None;
                }
                let icon = super::contributions::icon(&group.icon).unwrap_or(Lucide::Puzzle);
                let label: SharedString = group.localized_title(ctx.locale).to_owned().into();
                Some(FloatingMenuItem::submenu(Some(icon), label, items))
            }
        }
    }
    let current = catalog();
    if current.menus.is_empty() && current.action_groups.is_empty() {
        return Vec::new();
    }
    let locale = store::ui_language().tag().to_owned();
    let shortcuts = shortcut_labels();
    let ctx = MenuContext {
        location,
        target,
        locale: &locale,
        shortcuts: &shortcuts,
    };
    let context = target.context();
    current
        .menu_entries(location, &context)
        .into_iter()
        .filter_map(|entry| convert(&ctx, entry, true))
        .collect()
}

/// Show one action directly, collapse several into a compact menu. Avoid
/// updating the toolbar on caret moves that leave its commands unchanged.
pub(crate) fn command_menu(location: &'static str) -> impl IntoElement {
    let active = computed(super::EditorTarget::active);
    let actions = computed(move || {
        let current = catalog();
        if !current.menus.iter().any(|menu| menu.location == location) {
            return Vec::new();
        }
        let locale = store::ui_language().tag();
        current
            .actions(location, &Target::focused().context())
            .into_iter()
            .map(|a| {
                let title = SharedString::from(a.command.localized_title(locale).to_owned());
                (a.command.id, title, a.enabled)
            })
            .collect::<Vec<_>>()
    });
    let menu = dynamic(move || {
        let mut actions = actions.get();
        if actions.is_empty() {
            return Vec::new();
        }
        if actions.len() > 1 {
            return vec![
                top_menu(
                    tr("plugins.title"),
                    vec![menu_items(location, Target::Editor(active.get()))],
                )
                .into_element(),
            ];
        }
        let (id, title, enabled) = actions.remove(0);
        vec![
            button()
                .disabled(!enabled)
                .on_press(move || dispatch(location, &Target::focused(), &id))
                .accessibility_label(title.clone())
                .cursor_pointer()
                .tooltip(crate::controls::hint_tooltip(title.clone()))
                .px_1p5()
                .h(px(if location == "toolbar" { 26.0 } else { 20.0 }))
                .max_w(px(110.0))
                .justify_center()
                .rounded(|| theme().radius)
                .hover(|s| s.bg(|| theme().accent))
                .child(
                    text(title)
                        .truncate()
                        .text_size(px(12.0))
                        .text_color(move || {
                            if enabled {
                                theme().ring
                            } else {
                                theme().muted_foreground
                            }
                        }),
                )
                .into_element(),
        ]
    });
    if location == "statusBar" {
        return view()
            .flex_row()
            .items_center()
            .gap_1()
            .child(super::status_widgets::status_bar_widgets(Some(
                open_deveco_core::plugin::ui::StatusBarAlignment::Left,
            )))
            .child(menu)
            .into_element();
    }
    menu.into_element()
}

fn blocked_stroke(stroke: Keystroke, os: nsh_core::platform::Os, apple: bool) -> bool {
    stroke.reserved(os).is_some()
        || [
            "mod+a",
            "mod+c",
            "mod+x",
            "mod+v",
            "mod+z",
            "mod+y",
            "mod+shift+z",
            "mod+shift+v",
            "ctrl+tab",
            "ctrl+shift+tab",
        ]
        .iter()
        .any(|key| Keystroke::parse_with(key, apple) == Ok(stroke))
}

fn acceptable_strokes(
    key: &str,
    os: nsh_core::platform::Os,
    apple: bool,
) -> Option<Vec<Keystroke>> {
    let tokens: Vec<&str> = key.split_whitespace().collect();
    if tokens.is_empty() || tokens.len() > 2 {
        return None;
    }
    let strokes: Vec<Keystroke> = tokens
        .into_iter()
        .map(|token| Keystroke::parse_with(token, apple).ok())
        .collect::<Option<_>>()?;
    strokes
        .iter()
        .all(|stroke| {
            (stroke.modifiers.holds_shortcut() || matches!(stroke.key, Key::F(_)))
                && !blocked_stroke(*stroke, os, apple)
        })
        .then_some(strokes)
}

#[cfg(test)]
fn acceptable_shortcut(key: &str, apple: bool) -> Option<Keystroke> {
    let strokes = acceptable_strokes(key, crate::workbench::runtime_os(), apple)?;
    (strokes.len() == 1).then_some(strokes[0])
}

#[derive(Clone)]
pub(super) struct BoundCommand {
    pub(super) command: open_deveco_core::plugin::Command,
    pub(super) strokes: Vec<Keystroke>,
    pub(super) label: String,
}

/// Resolve one command's effective binding. Used by the keymap page as well
/// as the runtime dispatcher so both always agree on chord and override rules.
pub(super) fn bound_commands(
    catalog: &open_deveco_core::plugin::Catalog,
    prefs: &open_deveco_core::KeymapSettings,
) -> Vec<BoundCommand> {
    bound_commands_for(
        catalog,
        prefs,
        crate::workbench::runtime_os(),
        crate::workbench::runtime_apple_keys(),
    )
}

fn bound_commands_for(
    catalog: &open_deveco_core::plugin::Catalog,
    prefs: &open_deveco_core::KeymapSettings,
    os: nsh_core::platform::Os,
    apple: bool,
) -> Vec<BoundCommand> {
    let mut used: std::collections::HashSet<Keystroke> =
        crate::workbench::bindings_for_os(prefs, os, apple)
            .into_iter()
            .map(|(_, _, stroke)| stroke)
            .collect();
    let mut chord_prefixes: std::collections::HashSet<Keystroke> = std::collections::HashSet::new();
    let mut used_chords: std::collections::HashSet<(Keystroke, Keystroke)> =
        crate::workbench::action_chords_for_os(prefs, os, apple)
            .into_iter()
            .inspect(|(first, _)| {
                chord_prefixes.insert(*first);
            })
            .collect();
    let mut out = Vec::new();
    for command in &catalog.commands {
        let Some(key) = crate::workbench::plugin_key(&command.id, &command.keybinding, prefs)
        else {
            continue;
        };
        let Some(strokes) = acceptable_strokes(&key, os, apple) else {
            continue;
        };
        let first = strokes[0];
        if used.contains(&first) || strokes.len() > 2 {
            continue;
        }
        if strokes.len() == 1 {
            if chord_prefixes.contains(&first) {
                continue;
            }
            used.insert(first);
        } else {
            let pair = (first, strokes[1]);
            if !used_chords.insert(pair) {
                continue;
            }
            chord_prefixes.insert(first);
        }
        let label = strokes
            .iter()
            .map(|stroke| stroke.label(os, apple))
            .collect::<Vec<_>>()
            .join(" ");
        out.push(BoundCommand {
            command: command.clone(),
            strokes,
            label,
        });
    }
    out
}

const CHORD_WINDOW: Duration = Duration::from_millis(1500);

#[derive(Default)]
struct ChordShared {
    pending: Option<(String, Instant)>,
    entries: Vec<ChordEntry>,
    handles: HashMap<String, KeyBindingHandle>,
}

struct ChordEntry {
    prefix: String,
    second: String,
    command: String,
}

fn chord_target<'a>(
    entries: impl Iterator<Item = (&'a str, &'a str, &'a str)>,
    pending: Option<(&str, Instant)>,
    second: &str,
    now: Instant,
) -> Option<String> {
    let (prefix, at) = pending?;
    if now.duration_since(at) > CHORD_WINDOW {
        return None;
    }
    entries
        .filter(|(candidate, suffix, _)| *candidate == prefix && *suffix == second)
        .map(|(_, _, command)| command.to_owned())
        .next()
}

fn bind_chords(bindings: Vec<(String, String, String)>) {
    if bindings.is_empty() {
        return;
    }
    let shared = Rc::new(RefCell::new(ChordShared::default()));
    let mut prefixes = Vec::new();
    let mut suffixes = Vec::new();
    for (prefix, second, command) in bindings {
        if !prefixes.contains(&prefix) {
            prefixes.push(prefix.clone());
        }
        if !suffixes.contains(&second) {
            suffixes.push(second.clone());
        }
        shared.borrow_mut().entries.push(ChordEntry {
            prefix,
            second,
            command,
        });
    }
    // Second strokes start transparent. A recognized first stroke arms only
    // the matching suffix bindings so they consume the following key.
    for second in &suffixes {
        let second = second.clone();
        let state = shared.clone();
        let suffix = second.clone();
        let handle = on_key_with_handle(
            &second,
            KeyOptions {
                when: nsh_core::keymap::When::Always,
                pass_through: true,
                ..Default::default()
            },
            move |_| {
                let now = Instant::now();
                let (dispatch_id, clear) = {
                    let state = state.borrow();
                    let pending = state
                        .pending
                        .as_ref()
                        .map(|(prefix, at)| (prefix.as_str(), *at));
                    let target = chord_target(
                        state.entries.iter().map(|entry| {
                            (
                                entry.prefix.as_str(),
                                entry.second.as_str(),
                                entry.command.as_str(),
                            )
                        }),
                        pending,
                        &suffix,
                        now,
                    );
                    let clear = state.pending.is_some()
                        && (target.is_some()
                            || now.duration_since(pending.map(|p| p.1).unwrap_or(now))
                                > CHORD_WINDOW
                            || !state.entries.iter().any(|entry| entry.second == suffix));
                    (target, clear)
                };
                if clear {
                    let handles: Vec<_> = {
                        let mut state = state.borrow_mut();
                        state.pending = None;
                        state.handles.values().cloned().collect()
                    };
                    for handle in handles {
                        handle.set_pass_through(true);
                    }
                }
                if let Some(id) = dispatch_id
                    && !crate::modals::is_open()
                {
                    dispatch(PALETTE, &Target::focused(), &id);
                }
            },
        );
        shared.borrow_mut().handles.insert(second, handle);
    }
    for prefix in prefixes {
        let prefix_for_handler = prefix.clone();
        let state = shared.clone();
        crate::bind_main_shortcut(&prefix, move || {
            let now = Instant::now();
            let (handles, armed_suffixes) = {
                let mut state = state.borrow_mut();
                state.pending = Some((prefix_for_handler.clone(), now));
                let mut handles = Vec::new();
                let mut armed_suffixes = std::collections::HashSet::new();
                for entry in &state.entries {
                    if entry.prefix == prefix_for_handler {
                        armed_suffixes.insert(entry.second.clone());
                    }
                }
                for (suffix, handle) in &state.handles {
                    handles.push((suffix.clone(), handle.clone()));
                }
                (handles, armed_suffixes)
            };
            for (suffix, handle) in handles {
                handle.set_pass_through(!armed_suffixes.contains(&suffix));
            }
        });
    }
}

pub(crate) fn bind_shortcuts() {
    crate::workbench::bind(false);
    // NSH unbinds handlers as their owner is disposed. Refreshing the
    // catalog or keymap disposes the previous effect before installing new keys.
    effect(move || {
        let current = catalog();
        let prefs = crate::workbench::settings();
        let mut chords = Vec::new();
        for bound in bound_commands(&current, &prefs) {
            let id = bound.command.id.clone();
            if bound.strokes.len() == 1 {
                crate::bind_main_shortcut(&bound.strokes[0].to_string(), move || {
                    dispatch(PALETTE, &Target::focused(), &id)
                });
            } else {
                chords.push((
                    bound.strokes[0].to_string(),
                    bound.strokes[1].to_string(),
                    bound.command.id.clone(),
                ));
            }
        }
        bind_chords(chords);
    });
}

pub(super) fn shortcut_labels() -> std::collections::HashMap<String, String> {
    let prefs = crate::workbench::settings();
    bound_commands(&catalog(), &prefs)
        .into_iter()
        .map(|bound| (bound.command.id, bound.label))
        .collect()
}

pub(crate) fn effective_single_strokes(
    prefs: &open_deveco_core::KeymapSettings,
) -> std::collections::HashSet<Keystroke> {
    bound_commands(&catalog(), prefs)
        .into_iter()
        .filter(|bound| bound.strokes.len() == 1)
        .map(|bound| bound.strokes[0])
        .collect()
}

pub(crate) fn effective_shortcuts_for(
    prefs: &open_deveco_core::KeymapSettings,
) -> HashMap<String, (String, String)> {
    bound_commands(&catalog(), prefs)
        .into_iter()
        .map(|bound| {
            let token = bound
                .strokes
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join(" ");
            (bound.command.id, (token, bound.label))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shortcuts_leave_input_and_builtin_bindings_alone() {
        let prefs = open_deveco_core::KeymapSettings::default();
        for apple in [true, false] {
            for key in ["a", "unknown", "mod+c", "mod+shift+z", "ctrl+tab"] {
                assert!(acceptable_shortcut(key, apple).is_none(), "{key}");
            }
            assert!(acceptable_shortcut("mod+shift+u", apple).is_some());
            assert!(
                acceptable_strokes("ctrl+k ctrl+u", crate::workbench::runtime_os(), apple)
                    .is_some()
            );
            assert!(
                acceptable_strokes(
                    "ctrl+k ctrl+u ctrl+x",
                    crate::workbench::runtime_os(),
                    apple
                )
                .is_none()
            );
            assert!(
                acceptable_strokes("alt+shift+x", crate::workbench::runtime_os(), apple).is_some()
            );
        }
        let default_used: std::collections::HashSet<Keystroke> =
            crate::workbench::bindings_for(&prefs)
                .into_iter()
                .map(|(_, _, stroke)| stroke)
                .collect();
        let apple = crate::workbench::runtime_apple_keys();
        for key in ["mod+shift+f", "mod+shift+p", "ctrl+alt+l"] {
            let stroke = Keystroke::parse_with(key, apple).unwrap();
            assert!(default_used.contains(&stroke), "{key}");
        }
    }

    #[test]
    fn bound_commands_respect_presets_overrides_conflicts_and_duplicate_chords() {
        use open_deveco_core::{
            KeymapPreset, KeymapSettings,
            plugin::{Catalog, Command},
        };

        let make_cmd = |id: &str, keybinding: &str| Command {
            id: id.into(),
            plugin_id: "demo".into(),
            title: id.into(),
            keybinding: keybinding.into(),
            ..Default::default()
        };
        let catalog = Catalog {
            commands: vec![
                make_cmd("demo.conflict_refs", "alt+f7"),
                make_cmd("demo.reserved_copy", "mod+c"),
                make_cmd("demo.invalid", "not+a+shortcut"),
                make_cmd("demo.valid", "mod+shift+u"),
                make_cmd("demo.chord_first", "ctrl+alt+k ctrl+u"),
                make_cmd("demo.chord_dup", "ctrl+alt+k ctrl+u"),
                make_cmd("demo.chord_second", "ctrl+alt+k ctrl+j"),
                make_cmd("demo.prefix_collide", "ctrl+alt+k"),
            ],
            ..Default::default()
        };

        for (os, apple) in [
            (nsh_core::platform::Os::MacOs, true),
            (nsh_core::platform::Os::Linux, false),
            (nsh_core::platform::Os::Windows, false),
        ] {
            // 1. Default DevEco binds alt+f7 to Find Usages (`menu.references`) across all OSes,
            //    and rejects invalid, reserved, and duplicate chords.
            let mut prefs = KeymapSettings::default();
            let bound_ids = |prefs: &KeymapSettings| -> Vec<String> {
                bound_commands_for(&catalog, prefs, os, apple)
                    .into_iter()
                    .map(|b| b.command.id)
                    .collect()
            };
            assert_eq!(
                bound_ids(&prefs),
                vec!["demo.valid", "demo.chord_first", "demo.chord_second"],
                "{os:?}"
            );

            // 2. Switching to Eclipse (where `menu.references` is ctrl+shift+g) frees alt+f7.
            prefs.preset = KeymapPreset::Eclipse;
            assert_eq!(
                bound_ids(&prefs),
                vec![
                    "demo.conflict_refs",
                    "demo.valid",
                    "demo.chord_first",
                    "demo.chord_second"
                ],
                "{os:?}"
            );

            // 3. Rebinding `menu.references` under DevEco recomputes conflict cleanly.
            prefs.preset = KeymapPreset::DevEco;
            assert!(!bound_ids(&prefs).contains(&"demo.conflict_refs".to_string()));
            prefs
                .overrides
                .entry(KeymapPreset::DevEco)
                .or_default()
                .insert("menu.references".into(), "ctrl+alt+9".into());
            assert!(bound_ids(&prefs).contains(&"demo.conflict_refs".to_string()));

            // 4. Custom plugin overrides allow unbinding a command or assigning a free shortcut.
            let overrides = prefs.overrides.entry(KeymapPreset::DevEco).or_default();
            overrides.insert("plugin:demo.valid".into(), String::new());
            overrides.insert("plugin:demo.reserved_copy".into(), "alt+shift+y".into());
            let ids = bound_ids(&prefs);
            assert!(!ids.contains(&"demo.valid".to_string()));
            assert!(ids.contains(&"demo.reserved_copy".to_string()));
        }
        assert!(
            !bound_commands(&catalog, &KeymapSettings::default())
                .into_iter()
                .any(|b| b.command.id == "demo.conflict_refs")
        );
    }

    #[test]
    fn chord_resolution_matches_prefix_suffix_and_expiry() {
        let entries = [
            ("ctrl+k", "ctrl+u", "demo.upper"),
            ("ctrl+k", "ctrl+c", "demo.lower"),
        ];
        let now = Instant::now();
        let pending = ("ctrl+k", now);
        assert_eq!(
            chord_target(
                entries.iter().map(|(p, s, c)| (*p, *s, *c)),
                Some(pending),
                "ctrl+u",
                now + Duration::from_millis(100)
            )
            .as_deref(),
            Some("demo.upper")
        );
        assert_eq!(
            chord_target(
                entries.iter().map(|(p, s, c)| (*p, *s, *c)),
                Some(pending),
                "ctrl+u",
                now + Duration::from_secs(2)
            ),
            None
        );
        assert_eq!(
            chord_target(
                entries.iter().map(|(p, s, c)| (*p, *s, *c)),
                Some(pending),
                "ctrl+x",
                now
            ),
            None
        );
    }
}
