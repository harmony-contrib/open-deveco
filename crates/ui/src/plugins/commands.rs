use nsh_base::theme;
use nsh_core::{keymap::Keystroke, prelude::*};
use open_deveco_core::plugin::{Action, Request};

use crate::{
    controls::{button, context_menu_action, menu_divider, top_menu},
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
    show(Some(Page::Everywhere));
    store::set_workspace_symbol_query(String::new());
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
            if let Some(replacement) = response.replace_selection
                && guard.and_then(|g| g.apply(replacement)).is_none()
            {
                return fail(nsh_core::t!("plugins.stale"));
            }
            if let Some(message) = response.message {
                store::set_status_custom(format!("{provider} · {message}"));
            }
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
        },
    );
}

/// NSH menu children are created lazily on every opening. This keeps the
/// menu live after reload without rebuilding every tree node or editor tab.
pub(crate) fn menu_items(location: &'static str, target: Target) -> AnyElement {
    dynamic(move || {
        let current = catalog();
        if current.menus.is_empty() {
            return Vec::new();
        }
        let actions = current.actions(location, &target.context());
        let mut items = Vec::new();
        if !actions.is_empty() && matches!(location, "projectTree.context" | "editorTab.context") {
            items.push(menu_divider().into_element());
        }
        let locale = store::ui_language().tag();
        for action in actions {
            let disabled = !action.enabled;
            let target = target.clone();
            let label = action.command.localized_title(locale).to_owned();
            items.push(
                context_menu_action(
                    Some(Lucide::Puzzle),
                    SharedString::from(label),
                    None,
                    move || disabled,
                    move || dispatch(location, &target, &action.command.id),
                )
                .into_element(),
            );
        }
        items
    })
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
    dynamic(move || {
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
    })
}

fn acceptable_shortcut(key: &str, apple: bool) -> Option<Keystroke> {
    let stroke = Keystroke::parse_with(key, apple).ok()?;
    let m = stroke.modifiers;
    // Never intercept unmodified text input, clipboard, undo/redo or IDE bindings.
    if !(m.ctrl || m.cmd)
        || !(m.shift || m.alt)
        || [
            "ctrl+alt+l",
            "ctrl+shift+o",
            "mod+shift+f",
            "mod+shift+p",
            "mod+shift+z",
            "mod+shift+v",
        ]
        .iter()
        .any(|s| Keystroke::parse_with(s, apple) == Ok(stroke))
    {
        return None;
    }
    Some(stroke)
}

pub(crate) fn bind_shortcuts() {
    crate::workbench::bind(false);
    // NSH unbinds handlers as their owner is disposed. Refreshing the
    // catalog disposes the previous effect before installing its new keys.
    effect(move || {
        for (command, _) in shortcuts(&catalog()) {
            let id = command.id.clone();
            crate::bind_main_shortcut(&command.keybinding, move || {
                dispatch(PALETTE, &Target::focused(), &id)
            });
        }
    });
}

fn shortcuts(
    catalog: &open_deveco_core::plugin::Catalog,
) -> impl Iterator<Item = (&open_deveco_core::plugin::Command, Keystroke)> {
    let mut used: Vec<_> = crate::workbench::bindings()
        .into_iter()
        .map(|(_, _, stroke)| stroke)
        .collect();
    catalog.commands.iter().filter_map(move |command| {
        let shortcut = acceptable_shortcut(&command.keybinding, apple_keys())?;
        if shortcut.reserved(os()).is_some() || used.contains(&shortcut) {
            return None;
        }
        used.push(shortcut);
        Some((command, shortcut))
    })
}

pub(super) fn shortcut_labels() -> std::collections::HashMap<String, String> {
    shortcuts(&catalog())
        .map(|(command, stroke)| (command.id.clone(), keystroke_label(stroke)))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shortcuts_leave_input_and_builtin_bindings_alone() {
        for apple in [true, false] {
            for key in [
                "a",
                "unknown",
                "mod+c",
                "mod+shift+z",
                "mod+shift+p",
                "ctrl+alt+l",
            ] {
                assert!(acceptable_shortcut(key, apple).is_none(), "{key}");
            }
            assert!(acceptable_shortcut("mod+shift+u", apple).is_some());
        }
    }
}
