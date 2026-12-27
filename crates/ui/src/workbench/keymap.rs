//! Editable keymap with per-preset overrides. Persist first so the displayed
//! bindings never disagree with what the next launch will load.
use super::*;
use crate::{
    controls::{button, item_background, primary_button, secondary_button, text_field},
    i18n::{tr, tr_string},
};
use nsh_base::theme;
use nsh_core::{
    KeyEvent,
    keymap::{Key, shifted},
};

#[derive(Default)]
struct Recording(bool);

pub(crate) fn recording() -> bool {
    crate::projects::local::<Recording>().with(|r| r.0)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum MouseShortcut {
    Middle,
    Back,
    Forward,
    Button(u8),
}

impl MouseShortcut {
    fn parse(text: &str) -> Option<Self> {
        let lower = text.trim().to_ascii_lowercase();
        Some(match lower.as_str() {
            "mouse:middle" | "mouse:wheel" => Self::Middle,
            "mouse:back" | "mouse:button3" => Self::Back,
            "mouse:forward" | "mouse:button4" => Self::Forward,
            "mouse:button5" => Self::Button(5),
            _ => return None,
        })
    }
    fn token(self) -> String {
        match self {
            Self::Middle => "mouse:middle".into(),
            Self::Back => "mouse:back".into(),
            Self::Forward => "mouse:forward".into(),
            Self::Button(n) => format!("mouse:button{n}"),
        }
    }
    fn label(self) -> SharedString {
        tr(match self {
            Self::Middle => "workbench.mouse_middle",
            Self::Back => "workbench.mouse_back",
            Self::Forward => "workbench.mouse_forward",
            Self::Button(_) => "workbench.mouse_button",
        })()
    }
}

/// A binding is either one or two keyboard strokes (a chord) or a mouse button.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Shortcut {
    Keys(Vec<Keystroke>),
    Mouse(MouseShortcut),
}

impl Shortcut {
    fn label(&self, os: nsh_core::platform::Os, apple: bool) -> String {
        match self {
            Self::Keys(keys) => keys
                .iter()
                .map(|key| key.label(os, apple))
                .collect::<Vec<_>>()
                .join(" "),
            Self::Mouse(mouse) => mouse.label().to_string(),
        }
    }
    fn token(&self) -> String {
        match self {
            Self::Keys(keys) => keys
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join(" "),
            Self::Mouse(mouse) => mouse.token(),
        }
    }
}

#[derive(Clone, PartialEq, Eq)]
enum RowTarget {
    Builtin(usize),
    Plugin(String),
}

#[derive(Clone)]
struct RowData {
    target: RowTarget,
    override_id: String,
    display_id: String,
    label: String,
    group: String,
    default_key: String,
    raw_keys: Vec<String>,
}

fn rows_for(prefs: &KeymapSettings) -> Vec<RowData> {
    let apple = super::runtime_apple_keys();
    let localized = nsh_core::element::try_os().is_some();
    let locale = store::ui_language().tag().to_owned();
    let mut rows: Vec<RowData> = ACTIONS
        .iter()
        .enumerate()
        .map(|(index, action)| RowData {
            target: RowTarget::Builtin(index),
            override_id: action.id.to_owned(),
            display_id: action.id.to_owned(),
            label: if localized {
                nsh_core::t!(action.id).to_string()
            } else {
                action.id.to_owned()
            },
            group: if localized {
                nsh_core::t!(action.group).to_string()
            } else {
                action.group.to_owned()
            },
            default_key: action.default_key(prefs.preset, apple).to_owned(),
            raw_keys: action
                .keys(prefs, apple)
                .into_iter()
                .map(str::to_owned)
                .collect(),
        })
        .collect();
    let catalog = plugins::catalog();
    for command in catalog.commands.iter().cloned() {
        let key = crate::workbench::plugin_key(&command.id, &command.keybinding, prefs);
        let default_key = command.keybinding.clone();
        rows.push(RowData {
            target: RowTarget::Plugin(command.id.clone()),
            override_id: crate::workbench::plugin_override_id(&command.id),
            display_id: command.id.clone(),
            label: command.localized_title(&locale).to_owned(),
            group: if localized {
                nsh_core::t!("plugins.keymap_group").to_string()
            } else {
                "plugins.keymap_group".to_owned()
            },
            default_key,
            raw_keys: key.into_iter().collect(),
        });
    }
    rows
}

fn row_default_key(index: usize) -> String {
    rows_for(&settings())
        .get(index)
        .map(|row| row.default_key.clone())
        .unwrap_or_default()
}

fn row_shortcut(index: usize) -> String {
    let prefs = settings();
    let Some(row) = rows_for(&prefs).into_iter().nth(index) else {
        return String::new();
    };
    match &row.target {
        RowTarget::Builtin(_) => row.raw_keys.first().cloned().unwrap_or_default(),
        RowTarget::Plugin(id) => crate::plugins::effective_shortcuts_for(&prefs)
            .get(id)
            .map(|(token, _)| token.clone())
            .unwrap_or_default(),
    }
}

fn row_label(index: usize) -> String {
    rows_for(&settings())
        .get(index)
        .map(|row| row.label.clone())
        .unwrap_or_default()
}

fn target_contextual(target: &RowTarget) -> bool {
    matches!(target, RowTarget::Builtin(index) if super::contextual_shortcut(ACTIONS[*index].id))
}

fn contexts_disjoint(left: &RowTarget, right: &RowTarget) -> bool {
    matches!(
        (left, right),
        (RowTarget::Builtin(a), RowTarget::Builtin(b))
            if super::editor_only(ACTIONS[*a].id) != super::editor_only(ACTIONS[*b].id)
    )
}

fn target_label(target: &RowTarget, prefs: &KeymapSettings) -> String {
    rows_for(prefs)
        .into_iter()
        .find(|row| &row.target == target)
        .map(|row| row.label)
        .unwrap_or_default()
}

fn display_keys(row: &RowData, apple: bool) -> String {
    let os = super::runtime_os();
    row.raw_keys
        .iter()
        .map(|key| {
            parse_shortcut(key, apple)
                .map(|shortcut| shortcut.label(os, apple))
                .unwrap_or_else(|_| key.to_string())
        })
        .collect::<Vec<_>>()
        .join("   ")
}

fn parse_shortcut_checked(text: &str, apple: bool) -> Result<Shortcut, &'static str> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Err("workbench.invalid");
    }
    if let Some(mouse) = MouseShortcut::parse(trimmed) {
        return Ok(Shortcut::Mouse(mouse));
    }
    let tokens: Vec<&str> = trimmed.split_whitespace().collect();
    if tokens.len() > 2 {
        return Err("workbench.invalid");
    }
    let keys = tokens
        .iter()
        .map(|token| Keystroke::parse_with(token, apple).map_err(|_| "workbench.invalid"))
        .collect::<Result<Vec<_>, _>>()?;
    Ok(Shortcut::Keys(keys))
}

pub(super) fn parse_shortcut(text: &str, apple: bool) -> Result<Shortcut, String> {
    parse_shortcut_checked(text, apple).map_err(|key| nsh_core::t!(key))
}

pub(super) fn usable_binding(key: &str, os: nsh_core::platform::Os, apple: bool) -> bool {
    match parse_shortcut_checked(key, apple) {
        Ok(Shortcut::Keys(keys)) => keys.iter().all(|stroke| stroke.reserved(os).is_none()),
        Ok(Shortcut::Mouse(_)) => true,
        Err(_) => false,
    }
}

// Option may report the typed glyph instead of the key name. Prefer the
// platform's physical code. GPUI currently provides none, so recognize
// the US Mac Option layer when that is the only information available.
fn option_key(code: &str, glyph: &str) -> Option<char> {
    if let Some(key) = code
        .strip_prefix("Key")
        .or_else(|| code.strip_prefix("Digit"))
        && key.len() == 1
        && key.as_bytes()[0].is_ascii_alphanumeric()
    {
        return key.chars().next().map(|c| c.to_ascii_lowercase());
    }
    Some(match code {
        "Slash" => '/',
        "Minus" => '-',
        "Equal" => '=',
        "Backslash" => '\\',
        "Quote" => '\'',
        "Semicolon" => ';',
        "Comma" => ',',
        "Period" => '.',
        "BracketLeft" => '[',
        "BracketRight" => ']',
        "Backquote" => '`',
        "Space" => ' ',
        "" => {
            let c = glyph.chars().next()?;
            if glyph.len() != c.len_utf8() {
                return None;
            }
            let keys = "abcdefghijklmnopqrstuvwxyz1234567890-=[];'/.,";
            let plain = "å∫ç∂´ƒ©˙ˆ∆˚¬µ˜øπœ®ß†¨√∑≈¥Ω¡™£¢∞§¶•ªº–≠“‘…æ÷≥≤";
            let shifted = "ÅıÇÎ´Ï˝ÓˆÔÒÂ˜Ø∏Œ‰Íˇ¨◊„˛Á¸⁄€‹›ﬁﬂ‡°·‚—±”’ÚÆ¿˘¯";
            return keys
                .chars()
                .zip(plain.chars().zip(shifted.chars()))
                .find_map(|(key, (a, b))| (c == a || c == b).then_some(key));
        }
        _ => return None,
    })
}

fn recorded_stroke(event: &KeyEvent, apple: bool) -> Option<Keystroke> {
    let mut modifiers = event.modifiers;
    if event.repeat || event.is_composing || event.cancelled || modifiers.alt_graph {
        return None;
    }
    let raw: &str = &event.key;
    let key = if raw == " " {
        Key::Char(' ')
    } else if apple && modifiers.alt && (!raw.is_ascii() || raw == "Dead") {
        Key::Char(option_key(&event.code, raw)?)
    } else if let [typed] = raw.as_bytes()
        && typed.is_ascii_punctuation()
        && let Some(base) =
            ('!'..='~').find(|c| *c != char::from(*typed) && shifted(*c) == char::from(*typed))
    {
        // GPUI may clear Shift after applying it to punctuation.
        modifiers.shift = true;
        Key::Char(base)
    } else {
        Keystroke::parse_with(raw, apple).ok()?.key
    };
    (modifiers.holds_shortcut() || matches!(key, Key::F(_))).then_some(Keystroke { key, modifiers })
}

fn settings() -> KeymapSettings {
    crate::store::draft_keymap()
}
fn save(prefs: KeymapSettings) -> Result<(), String> {
    crate::store::choose_keymap(prefs);
    Ok(())
}

fn protected(stroke: Keystroke) -> bool {
    let os = super::runtime_os();
    let apple = super::runtime_apple_keys();
    let m = stroke.modifiers;
    stroke.reserved(os).is_some()
        || !(m.ctrl || m.cmd || m.alt || matches!(stroke.key, Key::F(_)))
        || [
            "mod+a",
            "mod+c",
            "mod+x",
            "mod+v",
            "mod+z",
            "mod+y",
            "mod+shift+z",
            "mod+shift+v",
        ]
        .iter()
        .any(|k| Keystroke::parse_with(k, apple) == Ok(stroke))
}

fn protected_shortcut(shortcut: &Shortcut, action_default: Option<&str>) -> bool {
    let os = super::runtime_os();
    let apple = super::runtime_apple_keys();
    match shortcut {
        Shortcut::Mouse(_) => false,
        Shortcut::Keys(keys) if keys.len() == 1 => {
            let stroke = keys[0];
            protected(stroke)
                && action_default
                    .and_then(|default| parse_shortcut(default, apple).ok())
                    .as_ref()
                    != Some(shortcut)
        }
        Shortcut::Keys(keys) => {
            keys.iter().any(|stroke| stroke.reserved(os).is_some())
                || !keys.iter().any(|stroke| {
                    stroke.modifiers.holds_shortcut() || matches!(stroke.key, Key::F(_))
                })
        }
    }
}

fn all_shortcuts(prefs: &KeymapSettings) -> Vec<(RowTarget, String, Shortcut)> {
    let os = super::runtime_os();
    let apple = super::runtime_apple_keys();
    let plugin_shortcuts = crate::plugins::effective_shortcuts_for(prefs);
    let mut out = Vec::new();
    for row in rows_for(prefs) {
        match &row.target {
            RowTarget::Builtin(_) => {
                for key in row.raw_keys {
                    if let Ok(shortcut) = parse_shortcut(&key, apple)
                        && !matches!(&shortcut, Shortcut::Keys(keys) if keys.iter().any(|s| s.reserved(os).is_some()))
                    {
                        out.push((row.target.clone(), key, shortcut));
                    }
                }
            }
            RowTarget::Plugin(id) => {
                if let Some((token, _)) = plugin_shortcuts.get(id)
                    && let Ok(shortcut) = parse_shortcut(token, apple)
                {
                    out.push((row.target.clone(), token.clone(), shortcut));
                }
            }
        }
    }
    out
}

fn change_row(target: &RowTarget, key: Option<String>) -> Result<KeymapSettings, String> {
    let mut prefs = settings();
    let apple = super::runtime_apple_keys();
    // Check existing bindings before the proposed override can hide a
    // conflicting default during resolution.
    let existing = all_shortcuts(&prefs);
    let Some(row) = rows_for(&prefs)
        .into_iter()
        .find(|row| &row.target == target)
    else {
        return Err(nsh_core::t!("workbench.invalid"));
    };
    let overrides = prefs.overrides.entry(prefs.preset).or_default();
    match key {
        Some(key) => {
            let key = key.trim().to_owned();
            if !key.is_empty() {
                let shortcut =
                    parse_shortcut(&key, apple).map_err(|_| nsh_core::t!("workbench.invalid"))?;
                if protected_shortcut(&shortcut, Some(row.default_key.as_str())) {
                    return Err(nsh_core::t!("workbench.invalid"));
                }
                overrides.insert(row.override_id, shortcut.token());
            } else {
                overrides.insert(row.override_id, String::new());
            }
        }
        None => {
            overrides.remove(&row.override_id);
        }
    }
    // Resetting one action may conflict with a reassigned default as well.
    let Some(updated) = rows_for(&prefs)
        .into_iter()
        .find(|row| &row.target == target)
    else {
        return Err(nsh_core::t!("workbench.invalid"));
    };
    for key in &updated.raw_keys {
        let shortcut = parse_shortcut(key, apple).map_err(|_| nsh_core::t!("workbench.invalid"))?;
        let conflict = existing
            .iter()
            .find(|(other, _, other_shortcut)| {
                other != target
                    && *other_shortcut == shortcut
                    && !target_contextual(target)
                    && !target_contextual(other)
                    && !contexts_disjoint(target, other)
            })
            .map(|(other, _, _)| target_label(other, &prefs));
        if let Some(name) = conflict {
            return Err(format!("{}  {name}", nsh_core::t!("workbench.conflict")));
        }
    }
    Ok(prefs)
}

#[cfg(test)]
fn change(action: &Action, key: Option<String>) -> Result<KeymapSettings, String> {
    let index = ACTIONS
        .iter()
        .position(|candidate| candidate.id == action.id)
        .ok_or_else(|| nsh_core::t!("workbench.invalid"))?;
    change_row(&RowTarget::Builtin(index), key)
}

fn find_action_by_shortcut(prefs: &KeymapSettings, key: &str, apple: bool) -> Option<usize> {
    let target = parse_shortcut(key, apple).ok()?;
    let plugin_shortcuts = crate::plugins::effective_shortcuts_for(prefs);
    rows_for(prefs)
        .into_iter()
        .position(|row| match &row.target {
            RowTarget::Builtin(_) => row
                .raw_keys
                .iter()
                .any(|candidate| parse_shortcut(candidate, apple).ok().as_ref() == Some(&target)),
            RowTarget::Plugin(id) => {
                plugin_shortcuts
                    .get(id)
                    .and_then(|(token, _)| parse_shortcut(token, apple).ok())
                    .as_ref()
                    == Some(&target)
            }
        })
}

pub(crate) fn export_keymap(prefs: &KeymapSettings) -> String {
    serde_json::to_string_pretty(prefs).unwrap_or_else(|_| "{}".into())
}

#[derive(Clone, Copy)]
struct Editor {
    selected: Signal<usize>,
    draft: Signal<String>,
    message: Signal<String>,
    notice: Signal<String>,
    chord: Signal<bool>,
}

impl Editor {
    fn select(self, index: usize) {
        self.selected.set(index);
        self.draft.set(row_shortcut(index));
        self.message.set(String::new());
        self.notice.set(String::new());
    }
    fn result(self, result: Result<(), String>) {
        match result {
            Ok(()) => {
                self.select(self.selected.get());
                self.notice.set(nsh_core::t!("workbench.saved"));
            }
            Err(error) => self.message.set(error),
        }
    }
    fn assign(self, key: Option<String>) {
        let index = self.selected.get();
        let target = rows_for(&settings())
            .into_iter()
            .nth(index)
            .map(|row| row.target);
        let result = target
            .ok_or_else(|| nsh_core::t!("workbench.invalid"))
            .and_then(|target| change_row(&target, key))
            .and_then(save);
        self.result(result);
    }
    fn apply(self) {
        let draft = self.draft.get().trim().to_lowercase();
        if draft.is_empty() {
            self.message.set(nsh_core::t!("workbench.invalid"))
        } else {
            self.assign(Some(draft))
        }
    }
}

fn shortcut_field(editor: Editor) -> impl IntoElement {
    // Native inputs own printable keys (including Option) and don't bubble
    // them. Keep recording on a focusable view. Typing a shortcut by name
    // switches to the normal text input until focus leaves it.
    let recording = crate::projects::local::<Recording>();
    let typing = signal(false);
    let pending = signal(None::<Keystroke>);
    // The pending chord belongs to this field and is already disposed at
    // cleanup. Only the window's recording flag outlives it.
    cleanup(move || recording.set(Recording(false)));
    view().flex_1().min_w(px(0.)).child(dynamic(move || {
        if typing.get() {
            return text_field()
                .test_id("keymap.manual")
                .w_full()
                .auto_focus(true)
                .placeholder(tr_string("workbench.chord_enter"))
                .value(move || editor.draft.get())
                .on_change(move |next: &str| {
                    editor.draft.set(next.to_owned());
                    editor.message.set(String::new());
                    editor.notice.set(String::new());
                })
                .on_submit(move |_: &str| editor.apply())
                .on_blur(move || typing.set(false))
                .into_element();
        }
        let field = element_ref();
        view()
            .test_id("keymap.shortcut")
            // On macOS Cmd+? would open Help search after on_key_down
            // reports the stroke, taking subsequent keys from the recorder.
            .capture_keys(if apple_keys() {
                nsh_core::KeyCapture::keys([Keystroke::parse_with("cmd+shift+/", true).unwrap()])
            } else {
                nsh_core::KeyCapture::None
            })
            .accessible(true)
            .label(tr("workbench.enter"))
            .w_full()
            .h(px(30.))
            .px_2()
            .flex_row()
            .items_center()
            .rounded(|| theme().radius)
            .bg(|| theme().background)
            .border_1()
            .border_color(|| theme().input)
            .focus(|s| s.border_color(|| theme().ring))
            .element_ref(&field)
            .focusable(true)
            .on_press(move || field.focus())
            .on_focus(move || {
                recording.set(Recording(true));
                pending.set(None);
            })
            .on_blur(move || {
                recording.set(Recording(false));
                pending.set(None);
            })
            .on_mouse_up(move |event: &nsh_core::MouseEvent| {
                let Some(button) = event.button else {
                    return;
                };
                let Some(mouse) = (match button {
                    nsh_core::MouseButton::Middle => Some(MouseShortcut::Middle),
                    nsh_core::MouseButton::Back => Some(MouseShortcut::Back),
                    nsh_core::MouseButton::Forward => Some(MouseShortcut::Forward),
                    _ => None,
                }) else {
                    return;
                };
                if recording.with(|r| r.0) {
                    pending.set(None);
                    editor.draft.set(Shortcut::Mouse(mouse).token());
                    editor.message.set(String::new());
                    editor.notice.set(String::new());
                }
            })
            .on_key_down(move |event: &KeyEvent| {
                if let Some(key) = recorded_stroke(event, apple_keys()) {
                    if editor.chord.get() {
                        let chord = match pending.get() {
                            Some(first) => {
                                pending.set(None);
                                format!("{} {}", first, key)
                            }
                            None => {
                                pending.set(Some(key));
                                key.to_string()
                            }
                        };
                        let default_key = row_default_key(editor.selected.get());
                        if !protected_shortcut(
                            &parse_shortcut(&chord, apple_keys())
                                .unwrap_or(Shortcut::Mouse(MouseShortcut::Middle)),
                            Some(default_key.as_str()),
                        ) {
                            editor.draft.set(chord);
                            editor.message.set(String::new());
                            editor.notice.set(String::new());
                        }
                    } else if !protected(key) {
                        editor.draft.set(key.to_string());
                        editor.message.set(String::new());
                        editor.notice.set(String::new());
                    }
                } else if !event.repeat
                    && !event.is_composing
                    && !event.cancelled
                    && !event.modifiers.holds_shortcut()
                    && !event.modifiers.alt_graph
                {
                    let raw: &str = &event.key;
                    if raw == "Enter" {
                        editor.apply();
                    } else if raw == "Backspace" || raw == "Delete" {
                        editor.draft.set(String::new());
                        pending.set(None);
                        editor.message.set(String::new());
                        editor.notice.set(String::new());
                    } else if raw.len() == 1 && raw.as_bytes()[0].is_ascii_graphic() {
                        editor.draft.set(raw.to_owned());
                        pending.set(None);
                        editor.message.set(String::new());
                        editor.notice.set(String::new());
                        recording.set(Recording(false));
                        typing.set(true);
                    }
                }
            })
            .child(
                text(move || {
                    let draft = editor.draft.get();
                    if draft.is_empty() {
                        tr("workbench.enter")()
                    } else {
                        draft.into()
                    }
                })
                .flex_1()
                .truncate()
                .text_size(px(13.))
                .text_color(move || {
                    if editor.draft.with(String::is_empty) {
                        theme().muted_foreground
                    } else {
                        theme().foreground
                    }
                }),
            )
            .into_element()
    }))
}

fn find_field(editor: Editor, query: Signal<String>) -> impl IntoElement {
    let field = element_ref();
    nsh_core::element::after_render(move || field.focus());
    let recording = crate::projects::local::<Recording>();
    cleanup(move || recording.set(Recording(false)));
    let lookup = move |token: &str| {
        if let Some(index) = find_action_by_shortcut(&settings(), token, apple_keys()) {
            let label = row_label(index);
            editor.select(index);
            query.set(label.to_string());
            editor
                .notice
                .set(format!("{}: {label}", tr("workbench.matched")()));
        } else {
            editor.message.set(nsh_core::t!("workbench.no_match"));
        }
    };
    view()
        .test_id("keymap.find-shortcut-field")
        .accessible(true)
        .label(tr("workbench.find_prompt"))
        .w_full()
        .h(px(30.))
        .px_2()
        .flex_row()
        .items_center()
        .rounded(|| theme().radius)
        .bg(|| theme().background)
        .border_1()
        .border_color(|| theme().ring)
        .element_ref(&field)
        .focusable(true)
        .on_press(move || field.focus())
        .on_focus(move || recording.set(Recording(true)))
        .on_blur(move || recording.set(Recording(false)))
        .on_mouse_up(move |event: &nsh_core::MouseEvent| {
            let token = match event.button {
                Some(nsh_core::MouseButton::Middle) => "mouse:middle",
                Some(nsh_core::MouseButton::Back) => "mouse:back",
                Some(nsh_core::MouseButton::Forward) => "mouse:forward",
                _ => return,
            };
            lookup(token);
        })
        .on_key_down(move |event: &KeyEvent| {
            if let Some(key) = recorded_stroke(event, apple_keys()) {
                lookup(&key.to_string());
            } else if !event.repeat
                && !event.is_composing
                && !event.cancelled
                && event.key.as_ref() == "Escape"
            {
                editor.message.set(String::new());
            }
        })
        .child(
            text(tr("workbench.find_prompt"))
                .text_size(px(13.))
                .text_color(|| theme().muted_foreground),
        )
}

#[derive(Default, Clone)]
struct RequestedAction {
    action: Option<usize>,
    plugin: Option<String>,
}

pub(crate) fn assign_shortcut(index: usize) {
    crate::projects::local::<RequestedAction>().set(RequestedAction {
        action: Some(index),
        plugin: None,
    });
    store::select_settings_page(SettingsPage::Keymap);
}

pub(crate) fn assign_plugin_shortcut(id: String) {
    crate::projects::local::<RequestedAction>().set(RequestedAction {
        action: None,
        plugin: Some(id),
    });
    store::select_settings_page(SettingsPage::Keymap);
}

pub(crate) fn quick_menu_entries(prefix: &'static str) -> Vec<AnyElement> {
    let mut items = Vec::with_capacity(6);
    for (preset, suffix, label_key) in [
        (KeymapPreset::DevEco, "deveco", "workbench.deveco"),
        (KeymapPreset::VsCode, "vscode", "workbench.vscode"),
        (KeymapPreset::Eclipse, "eclipse", "workbench.eclipse"),
        (
            KeymapPreset::VisualStudio,
            "visual_studio",
            "workbench.visual_studio",
        ),
    ] {
        let id = format!("{prefix}.{suffix}");
        items.push(
            crate::controls::icon_menu_radio_action(
                move || super::settings().preset == preset,
                tr(label_key),
                move || {
                    let mut prefs = super::settings();
                    if prefs.preset == preset {
                        return;
                    }
                    prefs.preset = preset;
                    if let Err(err) = app_services().project.save_keymap(&prefs) {
                        log::error!("Failed to save keymap preset: {err}");
                        return;
                    }
                    super::apply_keymap(prefs);
                },
            )
            .test_id(&id)
            .into_element(),
        );
    }
    let open_id = format!("{prefix}.open");
    items.push(crate::controls::menu_divider().into_element());
    items.push(
        crate::controls::icon_menu_action(
            Some(crate::icons::Lucide::Keyboard),
            tr("workbench.keymap"),
            None,
            || store::select_settings_page(SettingsPage::Keymap),
        )
        .test_id(&open_id)
        .into_element(),
    );
    items
}

pub(crate) fn settings_page() -> impl IntoElement {
    let mut requested = None;
    let mut requested_plugin = None;
    crate::projects::local::<RequestedAction>().update(|action| {
        requested = action.action.take();
        requested_plugin = action.plugin.take();
    });
    let plugin_requested = requested_plugin.is_some();
    let index = requested
        .or_else(|| {
            requested_plugin.and_then(|id| {
                rows_for(&settings())
                    .into_iter()
                    .position(|row| row.target == RowTarget::Plugin(id.clone()))
            })
        })
        .unwrap_or_default();
    let editor = Editor {
        selected: signal(index),
        draft: signal(row_shortcut(index)),
        message: signal(String::new()),
        notice: signal(String::new()),
        chord: signal(false),
    };
    let query = signal(if requested.is_some() || plugin_requested {
        row_label(index)
    } else {
        String::new()
    });
    let finding = signal(false);
    let preset = move |value, label, id: &'static str| {
        let selected = move || settings().preset == value;
        secondary_button(tr(label), move || {
            let mut prefs = settings();
            prefs.preset = value;
            editor.result(save(prefs));
        })
        .test_id(id)
        .selected(selected)
        .border_color(move || {
            if selected() {
                theme().ring
            } else {
                theme().border
            }
        })
    };
    view()
        .flex_col()
        .flex_1()
        .min_h(px(0.))
        .px_4()
        .py_2()
        .gap_2()
        .child(
            view()
                .flex_row()
                .items_center()
                .gap_2()
                .child(preset(
                    KeymapPreset::DevEco,
                    "workbench.deveco",
                    "keymap.preset.deveco",
                ))
                .child(preset(
                    KeymapPreset::VsCode,
                    "workbench.vscode",
                    "keymap.preset.vscode",
                ))
                .child(preset(
                    KeymapPreset::Eclipse,
                    "workbench.eclipse",
                    "keymap.preset.eclipse",
                ))
                .child(preset(
                    KeymapPreset::VisualStudio,
                    "workbench.visual_studio",
                    "keymap.preset.visual_studio",
                ))
                .child(view().flex_1())
                .child(
                    secondary_button(tr("workbench.export"), move || {
                        let json = export_keymap(&settings());
                        store::copy_text_to_clipboard("keymap.json", json);
                        editor.message.set(String::new());
                        editor.notice.set(nsh_core::t!("workbench.exported"));
                    })
                    .test_id("keymap.export"),
                )
                .child(secondary_button(tr("workbench.restore"), move || {
                    let mut prefs = settings();
                    prefs.overrides.remove(&prefs.preset);
                    editor.result(save(prefs));
                })),
        )
        .child(
            view()
                .w_full()
                .flex_row()
                .items_center()
                .gap_2()
                .child(
                    text_field()
                        .flex_1()
                        .test_id("keymap.filter")
                        .placeholder(tr_string("workbench.filter"))
                        .value(move || query.get())
                        .on_change(move |next: &str| query.set(next.to_owned())),
                )
                .child(
                    secondary_button(tr("workbench.find_shortcut"), move || {
                        finding.update(|value| *value = !*value);
                        editor.message.set(String::new());
                    })
                    .test_id("keymap.find-shortcut")
                    .selected(move || finding.get())
                    .border_color(move || {
                        if finding.get() {
                            theme().ring
                        } else {
                            theme().border
                        }
                    }),
                ),
        )
        .child(when(
            move || finding.get(),
            move || find_field(editor, query),
        ))
        .child(
            scroll()
                .flex_1()
                .min_h(px(0.))
                .border_1()
                .border_color(|| theme().border)
                .child(dynamic(move || {
                    let q = query.get().trim().to_lowercase();
                    let mut rows = Vec::new();
                    let mut last: Option<String> = None;
                    let prefs = settings();
                    let apple = super::runtime_apple_keys();
                    let plugin_shortcuts = crate::plugins::effective_shortcuts_for(&prefs);
                    let all_rows = rows_for(&prefs);
                    for (index, row) in all_rows.iter().enumerate() {
                        let (shortcuts, raw_keys_text) = match &row.target {
                            RowTarget::Builtin(_) => {
                                (display_keys(row, apple), row.raw_keys.join(" "))
                            }
                            RowTarget::Plugin(id) => plugin_shortcuts
                                .get(id)
                                .map(|(token, label)| (label.clone(), token.clone()))
                                .unwrap_or_default(),
                        };
                        let label = row.label.clone();
                        let group = row.group.clone();
                        if !q.is_empty()
                            && !format!(
                                "{group} {label} {shortcuts} {} {raw_keys_text}",
                                row.display_id
                            )
                            .to_lowercase()
                            .contains(&q)
                        {
                            continue;
                        }
                        if last.as_deref() != Some(group.as_str()) {
                            last = Some(group.clone());
                            rows.push(
                                view()
                                    .w_full()
                                    .px_2()
                                    .py_1()
                                    .bg(|| theme().sidebar)
                                    .child(
                                        text(SharedString::from(group))
                                            .text_size(px(12.))
                                            .font_weight(FontWeight::SEMIBOLD),
                                    )
                                    .into_element(),
                            );
                        }
                        let selected = move || editor.selected.get() == index;
                        let color = move || {
                            if selected() {
                                theme().sidebar_primary_foreground
                            } else {
                                theme().foreground
                            }
                        };
                        rows.push(
                            button()
                                .w_full()
                                .px_3()
                                .h(px(27.))
                                .test_id(&format!("keymap.row-{index}"))
                                .flex_row()
                                .items_center()
                                .gap_2()
                                .selected(selected)
                                .bg(move || item_background(selected(), false))
                                .hover(move |s| s.bg(move || item_background(selected(), true)))
                                .on_press(move || editor.select(index))
                                .child(
                                    text(SharedString::from(label))
                                        .text_size(px(13.))
                                        .text_color(color)
                                        .flex_1()
                                        .truncate(),
                                )
                                .child(
                                    text(SharedString::from(shortcuts))
                                        .text_size(px(12.))
                                        .text_color(color),
                                )
                                .into_element(),
                        );
                    }
                    if rows.is_empty() {
                        rows.push(text(tr("plugins.no_matches")).m_2().into_element());
                    }
                    rows
                })),
        )
        .child(
            text(move || SharedString::from(row_label(editor.selected.get())))
                .text_size(px(13.))
                .font_weight(FontWeight::SEMIBOLD),
        )
        .child(
            view()
                .flex_row()
                .gap_1()
                .items_center()
                .child(shortcut_field(editor))
                .child(
                    secondary_button(tr("workbench.chord"), move || {
                        editor.chord.update(|value| *value = !*value);
                        editor.message.set(String::new());
                    })
                    .test_id("keymap.chord")
                    .selected(move || editor.chord.get())
                    .border_color(move || {
                        if editor.chord.get() {
                            theme().ring
                        } else {
                            theme().border
                        }
                    }),
                )
                .child(
                    primary_button(tr("workbench.assign"), move || editor.apply())
                        .test_id("keymap.assign"),
                )
                .child(
                    secondary_button(tr("workbench.remove"), move || {
                        editor.assign(Some(String::new()))
                    })
                    .test_id("keymap.remove"),
                )
                .child(
                    secondary_button(tr("workbench.reset"), move || editor.assign(None))
                        .test_id("keymap.reset"),
                ),
        )
        .child(
            text(move || SharedString::from(editor.message.get()))
                .test_id("keymap.error")
                .text_size(px(12.))
                .text_color(|| theme().destructive),
        )
        .child(
            text(move || SharedString::from(editor.notice.get()))
                .test_id("keymap.notice")
                .text_size(px(12.))
                .text_color(|| theme().muted_foreground),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recorder_normalizes_typed_glyphs_with_and_without_physical_keys() {
        for (key, code, expected) in [
            (" ", "", "ctrl+space"),
            ("?", "", "cmd+shift+/"),
            ("+", "Equal", "cmd+shift+="),
            ("+", "", "cmd+shift+="),
            (">", "", "cmd+shift+."),
            ("O", "", "cmd+o"),
            ("ø", "", "alt+o"),
            ("Ø", "KeyO", "shift+alt+o"),
            ("∂", "KeyO", "alt+o"),
            ("÷", "Slash", "alt+/"),
            ("ArrowDown", "", "alt+down"),
            ("F11", "", "f11"),
        ] {
            let expected = Keystroke::parse_with(expected, true).unwrap();
            let mut event = KeyEvent::default();
            event.key = key.into();
            event.code = code.into();
            event.modifiers = expected.modifiers;
            if matches!(key, "?" | "+" | ">") {
                event.modifiers.shift = false;
            }
            assert_eq!(recorded_stroke(&event, true), Some(expected), "{key}");
            event.modifiers.alt_graph = true;
            assert_eq!(recorded_stroke(&event, true), None);
            event.modifiers.alt_graph = false;
            event.repeat = true;
            assert_eq!(recorded_stroke(&event, true), None);
        }
    }

    #[component]
    fn RecorderHarness() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(LanguageOption::En);
        crate::plugins::initialize();
        store::seed_plugin_editor();
        crate::workbench::apply_keymap(Default::default());
        crate::workbench::bind(false);
        let editor = Editor {
            selected: signal(0),
            draft: signal(String::new()),
            message: signal(String::new()),
            notice: signal(String::new()),
            chord: signal(false),
        };
        view()
            .size_full()
            .flex_col()
            .child(shortcut_field(editor))
            .child(text(move || {
                format!("Recording {} [{}]", recording(), editor.draft.get())
            }))
            .child(text_field().test_id("keymap.other"))
    }

    #[test]
    fn recorder_replaces_draft_without_typing_into_a_native_field() -> Result<(), String> {
        // NSH headless dispatches raw key events on its simulated Linux desktop.
        let mut config =
            nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<RecorderHarness>());
        config.environment.os = nsh_core::platform::Os::Linux;
        let mut app = nsh_testing::Headless::start(config).unwrap();
        app.wait_for("id:keymap.shortcut")?;
        app.press("id:keymap.shortcut")?;
        app.wait_for("Recording true []")?;
        for (key, expected) in [
            ("ctrl+space", "ctrl+space"),
            ("ctrl+shift+/", "ctrl+shift+/"),
            ("cmd+shift+/", "shift+cmd+/"),
            ("cmd+shift+=", "shift+cmd+="),
            ("cmd+shift+.", "shift+cmd+."),
            ("alt+o", "alt+o"),
            ("ctrl+s", "ctrl+s"),
        ] {
            app.press_key(key)?;
            app.wait_for(&format!("Recording true [{expected}]"))?;
        }
        app.press_key("tab")?;
        app.wait_for("Recording false [ctrl+s]")
    }

    #[component]
    fn BindingHarness() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(LanguageOption::En);
        crate::plugins::initialize();
        crate::store::seed_plugin_editor();
        crate::workbench::bind(false);
        let action = ACTIONS.iter().find(|a| a.id == "workbench.left").unwrap();
        assert!(
            change(action, Some("mod+s".into()))
                .unwrap_err()
                .contains("Save File")
        );
        assert!(
            change(action, Some("shift+f12".into()))
                .unwrap_err()
                .contains("Restore")
        );
        assert!(change(action, Some("mod+x".into())).is_err());
        assert!(change(action, Some("z".into())).is_err());
        let visible = LeftToolTab::Project.visible();
        view()
            .size_full()
            .flex_col()
            .child(text(move || {
                format!("Changed {}", LeftToolTab::Project.visible() != visible)
            }))
            .child(
                button()
                    .on_press(move || {
                        let next = change(action, Some("ctrl+shift+u".into())).unwrap();
                        global::<Preferences>().set(Preferences(next));
                    })
                    .child(text("Assign")),
            )
            .child(
                button()
                    .on_press(move || {
                        let mut next = settings();
                        next.preset = KeymapPreset::VsCode;
                        global::<Preferences>().set(Preferences(next));
                    })
                    .child(text("Switch")),
            )
    }

    #[test]
    fn chord_and_mouse_shortcuts_parse_round_trip_and_export() {
        let apple = true;
        assert_eq!(
            parse_shortcut("ctrl+k ctrl+c", apple).unwrap().token(),
            "ctrl+k ctrl+c"
        );
        assert_eq!(
            parse_shortcut("mouse:middle", apple).unwrap().token(),
            "mouse:middle"
        );
        assert!(!usable_binding(
            "ctrl+k ctrl+c ctrl+x",
            nsh_core::platform::Os::MacOs,
            apple
        ));
        assert!(!usable_binding(
            "mouse:left",
            nsh_core::platform::Os::MacOs,
            apple
        ));
        assert!(!usable_binding(
            "nonsense",
            nsh_core::platform::Os::MacOs,
            apple
        ));

        let action = ACTIONS.iter().find(|a| a.id == "editing.join").unwrap();
        // Chord override persists and resolves as a single display label.
        let mut chord = KeymapSettings::default();
        chord
            .overrides
            .entry(chord.preset)
            .or_default()
            .insert(action.id.into(), "ctrl+k ctrl+u".into());
        assert_eq!(action.keys(&chord, apple), ["ctrl+k ctrl+u"]);
        // Mouse override is accepted and exported with the keymap.
        let mut mouse = KeymapSettings::default();
        mouse
            .overrides
            .entry(mouse.preset)
            .or_default()
            .insert(action.id.into(), "mouse:back".into());
        assert_eq!(action.keys(&mouse, apple), ["mouse:back"]);
        let exported = export_keymap(&mouse);
        let parsed: KeymapSettings = serde_json::from_str(&exported).unwrap();
        assert_eq!(parsed, mouse);
        assert!(exported.contains("mouse:back"));
    }

    #[test]
    fn find_actions_by_shortcut_matches_current_preset_bindings() {
        let apple = true;
        let mut prefs = KeymapSettings {
            preset: KeymapPreset::DevEco,
            ..Default::default()
        };
        let duplicate = ACTIONS
            .iter()
            .position(|a| a.id == "editing.duplicate")
            .unwrap();
        assert_eq!(
            find_action_by_shortcut(&prefs, "cmd+d", apple),
            Some(duplicate)
        );
        prefs.preset = KeymapPreset::VsCode;
        assert_eq!(
            find_action_by_shortcut(&prefs, "cmd+d", apple),
            Some(
                ACTIONS
                    .iter()
                    .position(|a| a.id == "navigation.next_match")
                    .unwrap()
            )
        );
        assert_eq!(find_action_by_shortcut(&prefs, "mouse:back", apple), None);
    }

    #[test]
    fn eclipse_and_visual_studio_presets_have_distinct_defaults() {
        let mut prefs = KeymapSettings {
            preset: KeymapPreset::Eclipse,
            ..Default::default()
        };
        let definition = ACTIONS
            .iter()
            .find(|a| a.id == "workbench.definition")
            .unwrap();
        assert_eq!(definition.keys(&prefs, false), ["f3"]);
        let references = ACTIONS.iter().find(|a| a.id == "menu.references").unwrap();
        assert_eq!(references.keys(&prefs, false), ["ctrl+shift+g"]);
        prefs.preset = KeymapPreset::VisualStudio;
        let delete = ACTIONS.iter().find(|a| a.id == "editing.delete").unwrap();
        assert_eq!(delete.keys(&prefs, false), ["ctrl+shift+l"]);
        let format = ACTIONS.iter().find(|a| a.id == "menu.code_format").unwrap();
        assert_eq!(format.keys(&prefs, false), ["ctrl+shift+i"]);
    }

    #[component]
    fn KeymapSettingsHarness() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(LanguageOption::En);
        crate::plugins::initialize();
        store::seed_plugin_editor();
        crate::workbench::apply_keymap(KeymapSettings::default());
        view().size_full().flex_col().child(settings_page())
    }

    #[test]
    fn find_shortcut_button_captures_keys_and_export_reports_success() -> Result<(), String> {
        let mut config =
            nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<KeymapSettingsHarness>());
        config.environment.os = nsh_core::platform::Os::MacOs;
        config.viewport = nsh_engine::Size::new(px(900.), px(760.));
        let mut app = nsh_testing::Headless::start(config).unwrap();
        app.wait_for("id:keymap.preset.eclipse")?;
        app.wait_for("id:keymap.find-shortcut")?;
        app.press("id:keymap.find-shortcut")?;
        app.wait_for("id:keymap.find-shortcut-field")?;
        app.press_key("cmd+d")?;
        app.wait_for("id:keymap.notice")?;
        assert!(
            app.screen()
                .texts()
                .iter()
                .any(|text| text.contains("Duplicate Line"))
        );
        app.press("id:keymap.export")?;
        app.wait_for("Keymap exported")
    }

    #[test]
    fn keymap_rejects_conflicts_and_releases_replaced_bindings() -> Result<(), String> {
        let config = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<BindingHarness>());
        let mut app = nsh_testing::Headless::start(config).unwrap();
        app.wait_for("Changed false")?;
        app.press("Assign")?;
        app.press_key("ctrl+shift+u")?;
        app.wait_for("Changed true")?;
        app.press("Switch")?;
        app.press_key("ctrl+shift+u")?;
        app.wait_for("Changed true")?;
        app.press_key("mod+b")?;
        app.wait_for("Changed false")
    }
}
