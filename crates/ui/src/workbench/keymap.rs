//! Editable keymap with per-preset overrides. Edits stay in the Settings draft
//! until Apply or OK persists them, so page status mirrors the settings footer.
use std::collections::HashMap;

use super::*;
use crate::{
    controls::{
        button, item_background, lucide_icon, primary_button, secondary_button,
        secondary_icon_button, text_field,
    },
    i18n::{tr, tr_string},
    icons::Lucide,
};
use nsh_base::theme;
use nsh_core::{
    KeyEvent, LineHeight,
    keymap::{Key, shifted},
    platform::Os,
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
/// Stage a keymap edit in the Settings draft. Persistence happens only when
/// Apply or OK succeeds, so this returns the exact draft status instead of
/// reporting a save.
fn stage_draft(prefs: KeymapSettings) -> crate::store::KeymapSaveStatus {
    crate::store::choose_keymap(prefs)
}

fn protected_for(stroke: Keystroke, os: Os, apple: bool) -> bool {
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

fn protected(stroke: Keystroke) -> bool {
    protected_for(stroke, super::runtime_os(), super::runtime_apple_keys())
}

fn protected_shortcut_for(
    shortcut: &Shortcut,
    action_default: Option<&str>,
    os: Os,
    apple: bool,
) -> bool {
    match shortcut {
        Shortcut::Mouse(_) => false,
        Shortcut::Keys(keys) if keys.len() == 1 => {
            let stroke = keys[0];
            protected_for(stroke, os, apple)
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

fn protected_shortcut(shortcut: &Shortcut, action_default: Option<&str>) -> bool {
    protected_shortcut_for(
        shortcut,
        action_default,
        super::runtime_os(),
        super::runtime_apple_keys(),
    )
}

/// Global system shortcuts that intercept a stroke before Open-DevEco sees
/// it. Only exact, known combinations are listed: ordinary application
/// shortcuts such as Cmd+S or Cmd+O are not system conflicts.
const MACOS_SYSTEM_SHORTCUTS: &[(&str, &str)] = &[
    ("cmd+space", "workbench.system_shortcut_spotlight"),
    ("cmd+alt+space", "workbench.system_shortcut_finder_search"),
    ("cmd+tab", "workbench.system_shortcut_app_switcher"),
    ("cmd+shift+tab", "workbench.system_shortcut_app_switcher"),
    ("ctrl+space", "workbench.system_shortcut_input_source"),
    ("ctrl+alt+space", "workbench.system_shortcut_input_source"),
    ("cmd+shift+3", "workbench.system_shortcut_screenshot"),
    ("cmd+shift+4", "workbench.system_shortcut_screenshot"),
    ("cmd+shift+5", "workbench.system_shortcut_screenshot"),
    ("cmd+ctrl+shift+3", "workbench.system_shortcut_screenshot"),
    ("cmd+ctrl+shift+4", "workbench.system_shortcut_screenshot"),
    ("ctrl+up", "workbench.system_shortcut_mission_control"),
    ("ctrl+down", "workbench.system_shortcut_mission_control"),
    ("ctrl+left", "workbench.system_shortcut_mission_control"),
    ("ctrl+right", "workbench.system_shortcut_mission_control"),
    ("cmd+alt+esc", "workbench.system_shortcut_force_quit"),
    ("cmd+ctrl+q", "workbench.system_shortcut_lock_screen"),
    ("cmd+shift+q", "workbench.system_shortcut_log_out"),
    (
        "cmd+ctrl+space",
        "workbench.system_shortcut_character_viewer",
    ),
    ("cmd+alt+d", "workbench.system_shortcut_dock"),
    ("cmd+`", "workbench.system_shortcut_window_cycle"),
    ("cmd+shift+/", "workbench.system_shortcut_help_search"),
];

fn system_shortcut_supported(os: Os) -> bool {
    matches!(os, Os::MacOs)
}

fn system_shortcut_name(stroke: Keystroke, os: Os) -> Option<&'static str> {
    if stroke.reserved(os).is_some() {
        return Some("workbench.system_shortcut_reserved");
    }
    if !system_shortcut_supported(os) {
        return None;
    }
    MACOS_SYSTEM_SHORTCUTS.iter().find_map(|(token, name)| {
        (Keystroke::parse_with(token, true).ok() == Some(stroke)).then_some(*name)
    })
}

fn shortcut_system_name(shortcut: &Shortcut, os: Os) -> Option<&'static str> {
    match shortcut {
        Shortcut::Keys(keys) => keys
            .iter()
            .find_map(|stroke| system_shortcut_name(*stroke, os)),
        Shortcut::Mouse(_) => None,
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum ConflictKind {
    System(&'static str),
    Reserved,
    Duplicate(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct ShortcutConflict {
    key: String,
    kind: ConflictKind,
}

fn push_conflict(conflicts: &mut Vec<ShortcutConflict>, key: &str, kind: ConflictKind) {
    let key = key.trim();
    if !conflicts
        .iter()
        .any(|conflict| conflict.key == key && conflict.kind == kind)
    {
        conflicts.push(ShortcutConflict {
            key: key.to_owned(),
            kind,
        });
    }
}

fn conflict_report(
    rows: &[RowData],
    plugin_shortcuts: &HashMap<String, (String, String)>,
    os: Os,
    apple: bool,
) -> Vec<Vec<ShortcutConflict>> {
    struct Entry {
        index: usize,
        target: RowTarget,
        shortcut: Shortcut,
        key: String,
    }

    let mut report = vec![Vec::new(); rows.len()];
    let mut entries = Vec::new();
    for (index, row) in rows.iter().enumerate() {
        let keys: Vec<String> = match &row.target {
            RowTarget::Builtin(_) => row.raw_keys.clone(),
            RowTarget::Plugin(id) => plugin_shortcuts
                .get(id)
                .map(|(token, _)| vec![token.clone()])
                .unwrap_or_default(),
        };
        for key in keys {
            let Ok(shortcut) = parse_shortcut_checked(&key, apple) else {
                continue;
            };
            if let Some(name) = shortcut_system_name(&shortcut, os) {
                push_conflict(&mut report[index], &key, ConflictKind::System(name));
            } else if protected_shortcut_for(&shortcut, Some(row.default_key.as_str()), os, apple) {
                push_conflict(&mut report[index], &key, ConflictKind::Reserved);
            }
            entries.push(Entry {
                index,
                target: row.target.clone(),
                shortcut,
                key,
            });
        }
    }
    for left in &entries {
        for right in &entries {
            if left.index == right.index || left.shortcut != right.shortcut {
                continue;
            }
            if target_contextual(&left.target)
                || target_contextual(&right.target)
                || contexts_disjoint(&left.target, &right.target)
            {
                continue;
            }
            push_conflict(
                &mut report[left.index],
                &left.key,
                ConflictKind::Duplicate(rows[right.index].label.clone()),
            );
        }
    }
    report
}

fn conflict_kind_label(kind: &ConflictKind) -> String {
    match kind {
        ConflictKind::System(name) => format!(
            "{}: {}",
            tr_string("workbench.conflict_system")(),
            tr_string(name)()
        ),
        ConflictKind::Reserved => tr_string("workbench.conflict_reserved")(),
        ConflictKind::Duplicate(other) => {
            format!("{}: {other}", tr_string("workbench.conflict_duplicate")())
        }
    }
}

fn conflict_badge(conflicts: &[ShortcutConflict]) -> Option<String> {
    let mut labels: Vec<String> = Vec::new();
    for conflict in conflicts {
        let label = conflict_kind_label(&conflict.kind);
        if !labels.contains(&label) {
            labels.push(label);
        }
    }
    (!labels.is_empty()).then(|| labels.join(" · "))
}

fn row_binding_text(
    row: &RowData,
    plugin_shortcuts: &HashMap<String, (String, String)>,
    apple: bool,
) -> (String, String) {
    match &row.target {
        RowTarget::Builtin(_) => (display_keys(row, apple), row.raw_keys.join(" ")),
        RowTarget::Plugin(id) => plugin_shortcuts
            .get(id)
            .map(|(token, label)| (label.clone(), token.clone()))
            .unwrap_or_default(),
    }
}

fn row_matches_query(row: &RowData, shortcuts: &str, raw_keys_text: &str, query: &str) -> bool {
    query.is_empty()
        || format!(
            "{} {} {shortcuts} {} {raw_keys_text}",
            row.group, row.label, row.display_id
        )
        .to_lowercase()
        .contains(query)
}

fn row_is_visible(
    row: &RowData,
    conflicts: &[ShortcutConflict],
    shortcuts: &str,
    raw_keys_text: &str,
    query: &str,
    conflicts_only: bool,
) -> bool {
    if conflicts_only && conflicts.is_empty() {
        return false;
    }
    row_matches_query(row, shortcuts, raw_keys_text, query)
}

fn filtered_row_indices(
    prefs: &KeymapSettings,
    plugin_shortcuts: &HashMap<String, (String, String)>,
    os: Os,
    apple: bool,
    query: &str,
    conflicts_only: bool,
) -> Vec<usize> {
    let rows = rows_for(prefs);
    let report = conflict_report(&rows, plugin_shortcuts, os, apple);
    let query = query.trim().to_lowercase();
    rows.iter()
        .enumerate()
        .filter(|(index, row)| {
            let (shortcuts, raw_keys_text) = row_binding_text(row, plugin_shortcuts, apple);
            row_is_visible(
                row,
                &report[*index],
                &shortcuts,
                &raw_keys_text,
                &query,
                conflicts_only,
            )
        })
        .map(|(index, _)| index)
        .collect()
}

fn conflict_shortcut_label(key: &str, os: Os, apple: bool) -> String {
    parse_shortcut(key, apple)
        .map(|shortcut| shortcut.label(os, apple))
        .unwrap_or_else(|_| key.to_owned())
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
    selected: Signal<Option<usize>>,
    query: Signal<String>,
    conflicts_only: Signal<bool>,
    draft: Signal<String>,
    message: Signal<String>,
    notice: Signal<String>,
    chord: Signal<bool>,
}

impl Editor {
    fn select(self, index: usize) {
        self.selected.set(Some(index));
        self.draft.set(row_shortcut(index));
        self.message.set(String::new());
        self.notice.set(String::new());
    }
    fn clear_selection(self) {
        self.selected.set(None);
        self.draft.set(String::new());
        self.message.set(String::new());
        self.notice.set(String::new());
    }
    fn visible_indices(self) -> Vec<usize> {
        let prefs = settings();
        let plugin_shortcuts = crate::plugins::effective_shortcuts_for(&prefs);
        filtered_row_indices(
            &prefs,
            &plugin_shortcuts,
            super::runtime_os(),
            super::runtime_apple_keys(),
            &self.query.get(),
            self.conflicts_only.get(),
        )
    }
    fn active_selection(self) -> Option<usize> {
        let index = self.selected.get()?;
        if self.visible_indices().contains(&index) {
            Some(index)
        } else {
            self.reconcile();
            None
        }
    }
    fn reconcile(self) {
        let visible = self.visible_indices();
        if self
            .selected
            .get()
            .is_some_and(|index| visible.contains(&index))
        {
            return;
        }
        match visible.first().copied() {
            Some(index) => self.select(index),
            None => self.clear_selection(),
        }
    }
    fn result(self, result: Result<crate::store::KeymapSaveStatus, String>) {
        match result {
            Ok(_) => {
                self.reconcile();
                if let Some(index) = self.selected.get() {
                    self.select(index);
                }
            }
            Err(error) => self.message.set(error),
        }
    }
    fn assign(self, key: Option<String>) {
        let Some(index) = self.active_selection() else {
            return;
        };
        let target = rows_for(&settings())
            .into_iter()
            .nth(index)
            .map(|row| row.target);
        let result = target
            .ok_or_else(|| nsh_core::t!("workbench.invalid"))
            .and_then(|target| change_row(&target, key))
            .map(stage_draft);
        self.result(result);
    }
    fn apply(self) {
        if self.active_selection().is_none() {
            return;
        }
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
    view().flex_1().min_w(px(96.)).child(dynamic(move || {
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
                        let default_key = editor
                            .selected
                            .get()
                            .map(row_default_key)
                            .unwrap_or_default();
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

fn lookup_shortcut(editor: Editor, query: Signal<String>, token: &str) {
    if let Some(index) = find_action_by_shortcut(&settings(), token, apple_keys()) {
        let label = row_label(index);
        query.set(label.to_string());
        editor.select(index);
        editor
            .notice
            .set(format!("{}: {label}", tr("workbench.matched")()));
    } else {
        editor.message.set(nsh_core::t!("workbench.no_match"));
        editor.notice.set(String::new());
    }
}

/// Single-stroke shortcuts while the shortcut finder has focus. Binding the
/// combinations in the app keymap lets the finder win over editor/application
/// shortcuts and captures them even where the platform does not deliver raw
/// key events to a non-input view.
fn shortcut_capture_tokens() -> Vec<String> {
    use nsh_core::keymap::Keystroke;
    const KEYS: &[&str] = &[
        "a",
        "b",
        "c",
        "d",
        "e",
        "f",
        "g",
        "h",
        "i",
        "j",
        "k",
        "l",
        "m",
        "n",
        "o",
        "p",
        "q",
        "r",
        "s",
        "t",
        "u",
        "v",
        "w",
        "x",
        "y",
        "z",
        "0",
        "1",
        "2",
        "3",
        "4",
        "5",
        "6",
        "7",
        "8",
        "9",
        "-",
        "=",
        "[",
        "]",
        "\\",
        ";",
        "'",
        "`",
        ",",
        ".",
        "/",
        "space",
        "enter",
        "tab",
        "escape",
        "backspace",
        "delete",
        "insert",
        "up",
        "down",
        "left",
        "right",
        "home",
        "end",
        "pageup",
        "pagedown",
        "f1",
        "f2",
        "f3",
        "f4",
        "f5",
        "f6",
        "f7",
        "f8",
        "f9",
        "f10",
        "f11",
        "f12",
        "f13",
        "f14",
        "f15",
        "f16",
        "f17",
        "f18",
        "f19",
        "f20",
        "f21",
        "f22",
        "f23",
        "f24",
    ];
    let os = nsh_core::element::os();
    let apple = nsh_core::element::apple_keys();
    let mut tokens = Vec::with_capacity(1200);
    for key in KEYS {
        let function = key.starts_with('f') && key.len() > 1;
        for mask in 0u8..16 {
            let ctrl = mask & 1 != 0;
            let alt = mask & 2 != 0;
            let cmd = mask & 4 != 0;
            let shift = mask & 8 != 0;
            // Plain typing is not a shortcut; function keys are the exception.
            if !(ctrl || alt || cmd) && !function {
                continue;
            }
            let mut raw = String::with_capacity(16);
            if ctrl {
                raw.push_str("ctrl+");
            }
            if alt {
                raw.push_str("alt+");
            }
            if shift {
                raw.push_str("shift+");
            }
            if cmd {
                raw.push_str("cmd+");
            }
            raw.push_str(key);
            let Ok(stroke) = Keystroke::parse_with(&raw, apple) else {
                continue;
            };
            if stroke.reserved(os).is_some() {
                continue;
            }
            tokens.push(stroke.to_string());
        }
    }
    tokens
}

fn find_field(editor: Editor, query: Signal<String>) -> impl IntoElement {
    let field = element_ref();
    nsh_core::element::after_render(move || field.focus());
    let recording = crate::projects::local::<Recording>();
    cleanup(move || recording.set(Recording(false)));
    let focused = signal(false);
    effect(move || {
        if !focused.get() {
            return;
        }
        let options = nsh_core::element::KeyOptions {
            scope: nsh_core::element::KeyScope::App,
            when: nsh_core::keymap::When::Always,
            for_focus: true,
            ..Default::default()
        };
        for token in shortcut_capture_tokens() {
            let handler_token = token.clone();
            nsh_core::element::on_key_with(&token, options, move |_| {
                lookup_shortcut(editor, query, &handler_token);
            });
        }
    });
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
        .on_focus(move || {
            focused.set(true);
            recording.set(Recording(true));
        })
        .on_blur(move || {
            focused.set(false);
            recording.set(Recording(false));
        })
        .on_mouse_up(move |event: &nsh_core::MouseEvent| {
            let token = match event.button {
                Some(nsh_core::MouseButton::Middle) => "mouse:middle",
                Some(nsh_core::MouseButton::Back) => "mouse:back",
                Some(nsh_core::MouseButton::Forward) => "mouse:forward",
                _ => return,
            };
            lookup_shortcut(editor, query, token);
        })
        .on_key_down(move |event: &KeyEvent| {
            if let Some(key) = recorded_stroke(event, apple_keys()) {
                lookup_shortcut(editor, query, &key.to_string());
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
    let query = signal(if requested.is_some() || plugin_requested {
        row_label(index)
    } else {
        String::new()
    });
    let showing_conflicts = signal(false);
    let editor = Editor {
        selected: signal(Some(index)),
        query,
        conflicts_only: showing_conflicts,
        draft: signal(row_shortcut(index)),
        message: signal(String::new()),
        notice: signal(String::new()),
        chord: signal(false),
    };
    crate::windows::settings::register_local_search(
        move || query.with_untracked(|value| !value.is_empty()),
        move || {
            query.set(String::new());
            editor.reconcile();
        },
    );
    let finding = signal(false);
    let preset = move |value, label, id: &'static str| {
        let selected = move || settings().preset == value;
        secondary_button(tr(label), move || {
            let mut prefs = settings();
            prefs.preset = value;
            editor.result(Ok(stage_draft(prefs)));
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
        .test_id("keymap.page")
        .w_full()
        .min_w(px(0.))
        .flex_col()
        .flex_1()
        .min_h(px(0.))
        .px_4()
        .py_2()
        .gap_2()
        .child(
            // Presets and document actions share one wrap-capable row: when
            // the content pane narrows or the sidebar grows, actions move to
            // their own right-aligned line instead of leaving the viewport.
            view()
                .test_id("keymap.header")
                .w_full()
                .min_w(px(0.))
                .flex_row()
                .flex_wrap()
                .items_center()
                .gap_2()
                .child(
                    view()
                        .test_id("keymap.header.presets")
                        .min_w(px(0.))
                        .max_w(relative(1.))
                        .flex_shrink(1.)
                        .flex_row()
                        .flex_wrap()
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
                        )),
                )
                .child(
                    view()
                        .test_id("keymap.header.actions")
                        .ml(auto())
                        .min_w(px(0.))
                        .max_w(relative(1.))
                        .flex_shrink(1.)
                        .flex_row()
                        .flex_wrap()
                        .items_center()
                        .gap_2()
                        .child(
                            secondary_button(tr("workbench.export"), move || {
                                let json = export_keymap(&settings());
                                store::copy_text_to_clipboard("keymap.json", json);
                                editor.message.set(String::new());
                                editor.notice.set(nsh_core::t!("workbench.exported"));
                            })
                            .test_id("keymap.export"),
                        )
                        .child(
                            secondary_button(tr("workbench.restore"), move || {
                                let mut prefs = settings();
                                prefs.overrides.remove(&prefs.preset);
                                editor.result(Ok(stage_draft(prefs)));
                            })
                            .test_id("keymap.restore"),
                        ),
                ),
        )
        .child(
            view()
                .test_id("keymap.toolbar")
                .w_full()
                .min_w(px(0.))
                .flex_row()
                .flex_wrap()
                .items_center()
                .gap_2()
                .child(
                    text_field()
                        .flex_1()
                        .min_w(px(140.))
                        .test_id("keymap.filter")
                        .placeholder(tr_string("workbench.filter"))
                        .value(move || query.get())
                        .on_change(move |next: &str| {
                            query.set(next.to_owned());
                            editor.reconcile();
                        }),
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
                )
                .child(
                    secondary_icon_button(
                        Lucide::TriangleExclamationPoint,
                        tr("workbench.show_system_conflicts"),
                        move || {
                            showing_conflicts.update(|value| *value = !*value);
                            editor.message.set(String::new());
                            editor.reconcile();
                        },
                    )
                    .test_id("keymap.system-conflicts")
                    .selected(move || showing_conflicts.get())
                    .border_color(move || {
                        if showing_conflicts.get() {
                            theme().ring
                        } else {
                            theme().border
                        }
                    })
                    .min_w(px(0.))
                    .max_w(relative(1.))
                    .flex_shrink(1.),
                ),
        )
        .child(when(
            move || finding.get(),
            move || find_field(editor, query),
        ))
        .child(dynamic(move || {
            let prefs = settings();
            let os = super::runtime_os();
            let apple = super::runtime_apple_keys();
            let plugin_shortcuts = crate::plugins::effective_shortcuts_for(&prefs);
            let all_rows = rows_for(&prefs);
            let report = conflict_report(&all_rows, &plugin_shortcuts, os, apple);
            let total = report
                .iter()
                .filter(|conflicts| !conflicts.is_empty())
                .count();
            if !showing_conflicts.get() && total == 0 {
                return Vec::new();
            }
            let q = query.get().trim().to_lowercase();
            let scope = if system_shortcut_supported(os) {
                tr_string("workbench.conflict_scope_macos")()
            } else {
                tr_string("workbench.conflict_scope_other")()
            };
            let mut children = Vec::new();
            children.push(
                view()
                    .w_full()
                    .flex_col()
                    .gap_1()
                    .px_3()
                    .py_2()
                    .rounded(|| theme().radius)
                    .border_1()
                    .border_color(|| theme().border)
                    .bg(|| theme().sidebar)
                    .child(
                        view()
                            .flex_row()
                            .items_center()
                            .gap_2()
                            .child(lucide_icon(Lucide::TriangleExclamationPoint, 14., || {
                                color(theme().destructive)
                            }))
                            .child(
                                text(SharedString::from(if total == 0 {
                                    tr_string("workbench.conflict_title")()
                                } else {
                                    tr_string("workbench.conflict_summary")()
                                        .replace("%{count}", &total.to_string())
                                }))
                                .text_size(px(12.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(|| theme().foreground)
                                .flex_1(),
                            ),
                    )
                    .child(
                        text(tr("workbench.conflict_resolution"))
                            .text_size(px(11.))
                            .whitespace_normal()
                            .line_height(LineHeight::Normal)
                            .text_color(|| theme().muted_foreground),
                    )
                    .child(
                        text(SharedString::from(scope))
                            .test_id("keymap.conflict-scope")
                            .text_size(px(11.))
                            .whitespace_normal()
                            .line_height(LineHeight::Normal)
                            .text_color(|| theme().muted_foreground),
                    )
                    .into_element(),
            );
            let mut jumps = Vec::new();
            for (index, row) in all_rows.iter().enumerate() {
                if report[index].is_empty() {
                    continue;
                }
                let (shortcuts, raw_keys_text) = row_binding_text(row, &plugin_shortcuts, apple);
                if !row_is_visible(row, &report[index], &shortcuts, &raw_keys_text, &q, false) {
                    continue;
                }
                let label = row.label.clone();
                let tokens = report[index]
                    .iter()
                    .map(|conflict| conflict_shortcut_label(&conflict.key, os, apple))
                    .collect::<Vec<_>>();
                let tokens = tokens.join(", ");
                let badge = conflict_badge(&report[index]).unwrap_or_default();
                let select = editor;
                let query = query;
                jumps.push(
                    view()
                        .w_full()
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .child(
                            secondary_button(SharedString::from(label), move || {
                                select.select(index);
                                query.set(String::new());
                            })
                            .test_id(&format!("keymap.conflict-jump-{index}")),
                        )
                        .child(
                            text(SharedString::from(tokens))
                                .text_size(px(11.))
                                .text_color(|| theme().muted_foreground),
                        )
                        .child(
                            text(SharedString::from(badge))
                                .text_size(px(11.))
                                .text_color(|| theme().destructive)
                                .flex_1()
                                .truncate(),
                        )
                        .into_element(),
                );
            }
            if !jumps.is_empty() {
                children.push(
                    scroll()
                        .w_full()
                        .max_h(px(132.))
                        .child(view().w_full().flex_col().gap_1().children(jumps))
                        .into_element(),
                );
            }
            children
        }))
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
                    let os = super::runtime_os();
                    let apple = super::runtime_apple_keys();
                    let plugin_shortcuts = crate::plugins::effective_shortcuts_for(&prefs);
                    let all_rows = rows_for(&prefs);
                    let report = conflict_report(&all_rows, &plugin_shortcuts, os, apple);
                    let any_conflicts = report.iter().any(|conflicts| !conflicts.is_empty());
                    let conflicts_only = showing_conflicts.get();
                    for (index, row) in all_rows.iter().enumerate() {
                        let conflicts = &report[index];
                        let (shortcuts, raw_keys_text) =
                            row_binding_text(row, &plugin_shortcuts, apple);
                        let label = row.label.clone();
                        let group = row.group.clone();
                        if !row_is_visible(
                            row,
                            conflicts,
                            &shortcuts,
                            &raw_keys_text,
                            &q,
                            conflicts_only,
                        ) {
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
                        let selected = move || editor.selected.get() == Some(index);
                        let color = move || {
                            if selected() {
                                theme().sidebar_primary_foreground
                            } else {
                                theme().foreground
                            }
                        };
                        let badge = conflict_badge(conflicts);
                        let mut row_button = button()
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
                            );
                        if let Some(badge) = badge {
                            row_button = row_button.child(
                                text(SharedString::from(badge))
                                    .text_size(px(10.))
                                    .text_color(|| theme().destructive)
                                    .max_w(px(240.))
                                    .truncate(),
                            );
                        }
                        rows.push(
                            row_button
                                .child(
                                    text(SharedString::from(shortcuts))
                                        .text_size(px(12.))
                                        .text_color(color),
                                )
                                .into_element(),
                        );
                    }
                    if rows.is_empty() {
                        let message = if !conflicts_only {
                            tr_string("workbench.no_matches")()
                        } else if !any_conflicts {
                            tr_string("workbench.no_system_conflicts")()
                        } else {
                            tr_string("workbench.no_conflict_matches")()
                        };
                        rows.push(text(SharedString::from(message)).m_2().into_element());
                    }
                    rows
                })),
        )
        .child(
            text(move || {
                SharedString::from(editor.selected.get().map(row_label).unwrap_or_default())
            })
            .text_size(px(13.))
            .font_weight(FontWeight::SEMIBOLD),
        )
        .child(
            view()
                .w_full()
                .min_w(px(0.))
                .flex_row()
                .flex_wrap()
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
                        .test_id("keymap.assign")
                        .disabled(move || editor.selected.get().is_none()),
                )
                .child(
                    secondary_button(tr("workbench.remove"), move || {
                        editor.assign(Some(String::new()))
                    })
                    .test_id("keymap.remove")
                    .disabled(move || editor.selected.get().is_none()),
                )
                .child(
                    secondary_button(tr("workbench.reset"), move || editor.assign(None))
                        .test_id("keymap.reset")
                        .disabled(move || editor.selected.get().is_none()),
                ),
        )
        .child(
            text(move || SharedString::from(editor.message.get()))
                .test_id("keymap.error")
                .text_size(px(12.))
                .text_color(|| theme().destructive),
        )
        .child(
            text(move || keymap_status_notice(editor))
                .test_id("keymap.notice")
                .text_size(px(12.))
                .text_color(|| theme().muted_foreground),
        )
}

fn keymap_status_notice(editor: Editor) -> SharedString {
    let local = editor.notice.get();
    match crate::store::keymap_save_status() {
        crate::store::KeymapSaveStatus::Pending => tr("workbench.pending")(),
        crate::store::KeymapSaveStatus::Saved
            if local.is_empty() && !crate::store::settings_changed() =>
        {
            SharedString::from(nsh_core::t!("workbench.saved"))
        }
        _ => SharedString::from(local),
    }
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
            selected: signal(Some(0)),
            query: signal(String::new()),
            conflicts_only: signal(false),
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
    fn wrapped_header_keeps_keyboard_focus_order_and_export_activation() -> Result<(), String> {
        let mut config =
            nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<KeymapSettingsHarness>());
        config.environment.os = nsh_core::platform::Os::MacOs;
        config.environment.idiom = nsh_core::platform::Idiom::Desktop;
        config.viewport = nsh_engine::Size::new(px(397.), px(620.));
        let mut app = nsh_testing::Headless::start(config).unwrap();
        app.wait_for("id:keymap.export")?;
        app.wait_for("id:keymap.restore")?;
        app.type_text("id:keymap.filter", "x")?;
        // Wrapped presets and actions keep DOM order, so reverse Tab from the
        // filter reaches Restore Defaults and then Export Keymap.
        app.press_key("shift+tab")?;
        app.press_key("shift+tab")?;
        app.press_key("return")?;
        app.wait_for("id:keymap.notice")?;
        assert!(
            app.screen()
                .texts()
                .iter()
                .any(|text| text.contains("Keymap exported")),
            "focused Export Keymap should run on Return"
        );
        Ok(())
    }

    #[test]
    fn no_filter_matches_clears_keymap_selection_and_disables_edits() -> Result<(), String> {
        let mut config =
            nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<KeymapSettingsHarness>());
        config.environment.os = nsh_core::platform::Os::MacOs;
        config.viewport = nsh_engine::Size::new(px(900.), px(760.));
        let mut app = nsh_testing::Headless::start(config).unwrap();
        app.wait_for("id:keymap.filter")?;
        let duplicate = ACTIONS
            .iter()
            .position(|action| action.id == "editing.duplicate")
            .unwrap();
        app.type_text("id:keymap.filter", "Duplicate Line")?;
        app.wait_for(&format!("id:keymap.row-{duplicate}"))?;
        app.press(&format!("id:keymap.row-{duplicate}"))?;
        assert!(
            app.screen()
                .selected(&format!("id:keymap.row-{duplicate}"))?
        );
        assert!(app.screen().enabled("id:keymap.remove")?);

        app.clear("id:keymap.filter")?;
        app.type_text("id:keymap.filter", "ZQQZ")?;
        app.wait_for_gone(
            &format!("id:keymap.row-{duplicate}"),
            std::time::Duration::from_secs(1),
        )?;
        for id in ["id:keymap.assign", "id:keymap.remove", "id:keymap.reset"] {
            assert!(
                !app.screen().enabled(id)?,
                "{id} should be disabled without matches"
            );
        }
        assert!(
            app.press("id:keymap.remove").is_err(),
            "disabled Remove should reject presses"
        );
        assert!(
            !app.screen()
                .texts()
                .iter()
                .any(|text| text.contains("Duplicate Line")),
            "filtered-out selection should be cleared from the editor"
        );

        app.clear("id:keymap.filter")?;
        app.wait_for("id:keymap.row-0")?;
        assert!(app.screen().selected("id:keymap.row-0")?);
        for id in ["id:keymap.assign", "id:keymap.remove", "id:keymap.reset"] {
            assert!(
                app.screen().enabled(id)?,
                "{id} should be enabled after clearing the query"
            );
        }

        app.type_text("id:keymap.filter", "Duplicate Line")?;
        app.wait_for(&format!("id:keymap.row-{duplicate}"))?;
        assert!(
            app.screen()
                .selected(&format!("id:keymap.row-{duplicate}"))?
        );
        assert!(
            app.screen().texts().iter().any(|text| text.contains("⌘D")),
            "Duplicate Line keeps its binding: {:?}",
            app.screen().texts()
        );
        Ok(())
    }

    #[component]
    fn KeymapLocaleHarness() -> impl IntoElement {
        crate::projects::test_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(LanguageOption::En);
        crate::plugins::initialize();
        store::seed_plugin_editor();
        crate::workbench::apply_keymap(KeymapSettings::default());
        view()
            .size_full()
            .flex_col()
            .child(
                view()
                    .flex_row()
                    .gap_1()
                    .child(secondary_button("Lang En", || {
                        store::set_ui_language(LanguageOption::En)
                    }))
                    .child(secondary_button("Lang ZhCn", || {
                        store::set_ui_language(LanguageOption::ZhCn)
                    }))
                    .child(secondary_button("Lang ZhTw", || {
                        store::set_ui_language(LanguageOption::ZhTw)
                    }))
                    .child(secondary_button("Lang Ru", || {
                        store::set_ui_language(LanguageOption::Ru)
                    })),
            )
            .child(settings_page())
    }

    #[test]
    fn keymap_empty_state_describes_all_actions_across_locales() -> Result<(), String> {
        let expected = [
            (
                LanguageOption::En,
                "Lang En",
                "No matching built-in commands, extension actions, or shortcuts. Clear the filter or press a shortcut combination to find an action.",
            ),
            (
                LanguageOption::ZhCn,
                "Lang ZhCn",
                "没有匹配的内置命令、扩展动作或快捷键。请清除筛选，或按下快捷键组合查找操作。",
            ),
            (
                LanguageOption::ZhTw,
                "Lang ZhTw",
                "沒有符合的內建命令、擴充動作或快速鍵。請清除篩選，或按下快速鍵組合尋找動作。",
            ),
            (
                LanguageOption::Ru,
                "Lang Ru",
                "Нет подходящих встроенных команд, действий расширений или сочетаний клавиш. Сбросьте фильтр или нажмите сочетание клавиш, чтобы найти действие.",
            ),
        ];
        let mut config =
            nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<KeymapLocaleHarness>());
        config.environment.os = nsh_core::platform::Os::MacOs;
        config.viewport = nsh_engine::Size::new(px(900.), px(760.));
        let mut app = nsh_testing::Headless::start(config).unwrap();
        app.wait_for("id:keymap.filter")?;
        for (lang, button, text) in expected {
            app.press(button)?;
            app.wait_for("id:keymap.filter")?;
            app.clear("id:keymap.filter")?;
            app.type_text("id:keymap.filter", "ZQQZ")?;
            app.wait_for(text)?;
            let plugin_command_text = crate::i18n::startup_message(lang, "plugins.no_matches");
            assert_ne!(text, plugin_command_text);
            assert!(
                !app.screen()
                    .texts()
                    .iter()
                    .any(|shown| shown.contains(&plugin_command_text)),
                "{} must not reuse the plugin command empty state",
                lang.tag()
            );
        }
        Ok(())
    }

    #[test]
    fn filter_changes_keep_selection_on_visible_rows() -> Result<(), String> {
        let mut config =
            nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<KeymapSettingsHarness>());
        config.environment.os = nsh_core::platform::Os::MacOs;
        config.viewport = nsh_engine::Size::new(px(900.), px(760.));
        let mut app = nsh_testing::Headless::start(config).unwrap();
        app.wait_for("id:keymap.filter")?;
        let duplicate = ACTIONS
            .iter()
            .position(|action| action.id == "editing.duplicate")
            .unwrap();
        let duplicate_up = ACTIONS
            .iter()
            .position(|action| action.id == "editing.duplicate_up")
            .unwrap();
        let join = ACTIONS
            .iter()
            .position(|action| action.id == "editing.join")
            .unwrap();
        assert!(app.screen().selected("id:keymap.row-0")?);

        app.type_text("id:keymap.filter", "Duplicate Line")?;
        app.wait_for(&format!("id:keymap.row-{duplicate}"))?;
        app.wait_for(&format!("id:keymap.row-{duplicate_up}"))?;
        assert!(
            app.screen()
                .selected(&format!("id:keymap.row-{duplicate}"))?
        );
        app.press(&format!("id:keymap.row-{duplicate_up}"))?;
        assert!(
            app.screen()
                .selected(&format!("id:keymap.row-{duplicate_up}"))?
        );

        app.clear("id:keymap.filter")?;
        app.wait_for("id:keymap.row-0")?;
        assert!(
            app.screen()
                .selected(&format!("id:keymap.row-{duplicate_up}"))?,
            "widening the filter should keep a still-visible selection"
        );

        app.type_text("id:keymap.filter", "Join Lines")?;
        app.wait_for(&format!("id:keymap.row-{join}"))?;
        assert!(
            app.screen().selected(&format!("id:keymap.row-{join}"))?,
            "filtering out the selected action should select a visible result"
        );
        assert!(app.screen().enabled("id:keymap.remove")?);
        Ok(())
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

    fn keymap_with(overrides: &[(&str, &str)]) -> KeymapSettings {
        let mut prefs = KeymapSettings {
            preset: KeymapPreset::DevEco,
            ..Default::default()
        };
        let map = prefs.overrides.entry(prefs.preset).or_default();
        for (id, key) in overrides {
            map.insert((*id).to_owned(), (*key).to_owned());
        }
        prefs
    }

    #[test]
    fn system_shortcut_conflicts_match_exact_platform_combos() {
        let apple = true;
        for (key, expected) in [
            ("cmd+space", Some("workbench.system_shortcut_spotlight")),
            ("ctrl+space", Some("workbench.system_shortcut_input_source")),
            ("cmd+shift+4", Some("workbench.system_shortcut_screenshot")),
            (
                "ctrl+right",
                Some("workbench.system_shortcut_mission_control"),
            ),
            ("cmd+alt+esc", Some("workbench.system_shortcut_force_quit")),
            ("cmd+q", Some("workbench.system_shortcut_reserved")),
            ("cmd+h", Some("workbench.system_shortcut_reserved")),
            ("cmd+s", None),
            ("cmd+o", None),
            ("cmd+d", None),
            ("cmd+backspace", None),
            ("alt+shift+f", None),
        ] {
            let shortcut = parse_shortcut(key, apple).unwrap();
            assert_eq!(
                shortcut_system_name(&shortcut, Os::MacOs),
                expected,
                "{key}"
            );
        }
        let chord = parse_shortcut("ctrl+k ctrl+space", apple).unwrap();
        assert_eq!(
            shortcut_system_name(&chord, Os::MacOs),
            Some("workbench.system_shortcut_input_source")
        );
        assert!(!system_shortcut_supported(Os::Linux));
        assert!(!system_shortcut_supported(Os::Windows));
        assert!(system_shortcut_supported(Os::MacOs));
        for (key, expected) in [
            ("ctrl+q", Some("workbench.system_shortcut_reserved")),
            ("alt+f4", Some("workbench.system_shortcut_reserved")),
            ("cmd+space", None),
            ("ctrl+space", None),
        ] {
            let shortcut = parse_shortcut(key, false).unwrap();
            assert_eq!(
                shortcut_system_name(&shortcut, Os::Linux),
                expected,
                "{key}"
            );
        }
    }

    #[component]
    fn ConflictReportHarness() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(LanguageOption::En);
        crate::plugins::initialize();
        let prefs = keymap_with(&[
            ("editing.join", "cmd+space"),
            ("editing.uppercase", "mod+c"),
            ("editing.duplicate", "ctrl+alt+shift+u"),
            ("editing.duplicate_up", "ctrl+alt+shift+u"),
            ("lookup.replace", "mod+h"),
            ("source.quick_def", "mod+y"),
        ]);
        let rows = rows_for(&prefs);
        let plugin_shortcuts = HashMap::new();
        let report = conflict_report(&rows, &plugin_shortcuts, Os::MacOs, true);
        let conflicts = |id: &str| {
            let index = rows
                .iter()
                .position(|row| row.display_id == id)
                .unwrap_or_else(|| panic!("missing action {id}"));
            &report[index]
        };
        assert!(conflicts("editing.join").iter().any(|conflict| {
            conflict.kind == ConflictKind::System("workbench.system_shortcut_spotlight")
        }));
        assert!(
            conflicts("editing.uppercase")
                .iter()
                .any(|conflict| { conflict.kind == ConflictKind::Reserved })
        );
        assert!(conflicts("editing.complete").iter().any(|conflict| {
            conflict.kind == ConflictKind::System("workbench.system_shortcut_input_source")
        }));
        assert!(conflicts("lookup.replace").iter().any(|conflict| {
            conflict.kind == ConflictKind::System("workbench.system_shortcut_reserved")
        }));
        assert!(
            conflicts("source.quick_def")
                .iter()
                .any(|conflict| { conflict.kind == ConflictKind::Reserved })
        );
        for id in ["editing.duplicate", "editing.duplicate_up"] {
            assert!(
                conflicts(id)
                    .iter()
                    .any(|conflict| matches!(conflict.kind, ConflictKind::Duplicate(_))),
                "{id}"
            );
        }
        assert!(conflicts("menu.save_file").is_empty());
        view().child(text("conflict-report-ok"))
    }

    #[test]
    fn conflict_report_classifies_system_reserved_and_duplicate_bindings() -> Result<(), String> {
        let mut config =
            nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<ConflictReportHarness>());
        config.environment.os = Os::MacOs;
        let mut app = nsh_testing::Headless::start(config).unwrap();
        app.wait_for("conflict-report-ok")
    }

    #[component]
    fn KeymapConflictHarness() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(LanguageOption::En);
        crate::plugins::initialize();
        store::seed_plugin_editor();
        let prefs = keymap_with(&[("editing.join", "cmd+space")]);
        crate::workbench::apply_keymap(prefs);
        view().size_full().flex_col().child(settings_page())
    }

    #[component]
    fn CleanKeymapHarness() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(LanguageOption::En);
        crate::plugins::initialize();
        store::seed_plugin_editor();
        let mut prefs = KeymapSettings {
            preset: KeymapPreset::Eclipse,
            ..Default::default()
        };
        let os = crate::workbench::runtime_os();
        let apple = crate::workbench::runtime_apple_keys();
        for _ in 0..3 {
            let rows = rows_for(&prefs);
            let plugin_shortcuts = crate::plugins::effective_shortcuts_for(&prefs);
            let report = conflict_report(&rows, &plugin_shortcuts, os, apple);
            let overrides = prefs.overrides.entry(prefs.preset).or_default();
            let mut changed = false;
            for (row, conflicts) in rows.iter().zip(&report) {
                if !conflicts.is_empty() {
                    overrides.insert(row.override_id.clone(), String::new());
                    changed = true;
                }
            }
            if !changed {
                break;
            }
        }
        crate::workbench::apply_keymap(prefs);
        view().size_full().flex_col().child(settings_page())
    }

    #[test]
    fn system_conflict_filter_combines_search_and_jumps_to_action() -> Result<(), String> {
        let mut config =
            nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<KeymapConflictHarness>());
        config.environment.os = Os::MacOs;
        config.viewport = nsh_engine::Size::new(px(1000.), px(900.));
        let mut app = nsh_testing::Headless::start(config).unwrap();
        app.wait_for("id:keymap.system-conflicts")?;
        app.wait_for("id:keymap.filter")?;
        app.press("id:keymap.system-conflicts")?;
        app.wait_for("System shortcut: Spotlight")?;
        app.wait_for_gone("Save File", std::time::Duration::from_secs(1))?;
        app.type_text("id:keymap.filter", "Join Lines")?;
        app.wait_for("Join Lines")?;
        app.wait_for_gone("Basic Completion", std::time::Duration::from_secs(1))?;
        app.clear("id:keymap.filter")?;
        app.type_text("id:keymap.filter", "no-such-action")?;
        app.wait_for("No conflicting shortcuts match the search.")?;
        app.clear("id:keymap.filter")?;
        app.type_text("id:keymap.filter", "Join Lines")?;
        let join = ACTIONS
            .iter()
            .position(|action| action.id == "editing.join")
            .unwrap();
        app.wait_for(&format!("id:keymap.conflict-jump-{join}"))?;
        app.press(&format!("id:keymap.conflict-jump-{join}"))?;
        app.wait_for("Basic Completion")?;
        app.wait_for(&format!("id:keymap.row-{join}"))?;
        Ok(())
    }

    #[test]
    fn conflict_filter_reports_empty_state_and_platform_scope() -> Result<(), String> {
        let mut config =
            nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<CleanKeymapHarness>());
        config.environment.os = Os::MacOs;
        config.viewport = nsh_engine::Size::new(px(1000.), px(820.));
        let mut app = nsh_testing::Headless::start(config).unwrap();
        app.wait_for("id:keymap.system-conflicts")?;
        app.press("id:keymap.system-conflicts")?;
        app.wait_for("No shortcut conflicts found.")?;
        app.wait_for("id:keymap.conflict-scope")?;
        assert!(
            app.screen()
                .texts()
                .iter()
                .any(|text| text.contains("Checks built-in macOS system shortcuts"))
        );

        let mut config =
            nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<CleanKeymapHarness>());
        config.environment.os = Os::Linux;
        config.viewport = nsh_engine::Size::new(px(1000.), px(820.));
        let mut app = nsh_testing::Headless::start(config).unwrap();
        app.wait_for("id:keymap.system-conflicts")?;
        app.press("id:keymap.system-conflicts")?;
        app.wait_for("id:keymap.conflict-scope")?;
        assert!(
            app.screen()
                .texts()
                .iter()
                .any(|text| text.contains("System shortcuts cannot be read on this platform"))
        );
        Ok(())
    }
}
