//! Additional editor and tool pages: file type associations, encoding rules,
//! inlay hint categories, dedicated Hot Reload / Clangd pages and memory limits.
use super::*;
use crate::controls::{
    button, config_menu_with_id_and_ref, config_menu_with_test_id, icon_button, lucide_icon,
    menu_action, option_checkbox, text_field_with_ref,
};
use crate::i18n::{tr, tr_string};
use crate::modals::dialogs::{form_row, form_row_with_id};
use open_deveco_core::FileEncoding;
use open_deveco_core::model::developer_tools::HotSwap;
use open_deveco_core::model::{
    ClangdIndexMode, FileEncodingRule, FileTypeConflict, FileTypeRule, InlayHintOptions,
    file_type_conflicts, normalized_file_type_extension,
};

pub(super) fn labels(page: SettingsPage) -> &'static [&'static str] {
    use SettingsPage::*;
    match page {
        FileTypes => &[
            "settings.file_types",
            "file_types.extension",
            "file_types.language",
            "file_types.add",
            "file_types.hint",
        ],
        FileEncodings => &[
            "settings.file_encodings",
            "file_encodings.pattern",
            "file_encodings.encoding",
            "file_encodings.add",
            "file_encodings.hint",
        ],
        InlayHints => &[
            "settings.inlay_hints",
            "prefs.hints",
            "inlay_hints.types",
            "inlay_hints.parameters",
            "inlay_hints.return_types",
            "inlay_hints.hint",
        ],
        HotReload => &[
            "settings.hot_reload",
            "developer.swap",
            "developer.profile",
            "developer.on_save",
            "developer.manual",
            "hot_reload.hint",
        ],
        Clangd => &[
            "settings.clangd",
            "clangd.path",
            "clangd.index_mode",
            "clangd.project",
            "clangd.open_files",
            "clangd.disabled",
            "clangd.hint",
        ],
        MemorySettings => &[
            "settings.memory_settings",
            "memory.ide",
            "memory.ide_unavailable",
            "memory.hvigor",
            "memory.daemon",
            "memory.xms",
            "memory.xmx",
            "memory.xms_unavailable",
            "memory.restart_hint",
            "memory.hint",
            "developer.invalid_memory",
        ],
        _ => &[],
    }
}

pub(super) fn validate(prefs: &open_deveco_core::IdePreferences) -> Result<(), String> {
    for rule in &prefs.editor_options.file_types {
        match file_type_rule_issue(rule) {
            Some(FileTypeIssue::Extension) => {
                return Err(nsh_core::t!("file_types.invalid_extension"));
            }
            Some(FileTypeIssue::Language) => {
                return Err(nsh_core::t!("file_types.invalid_language"));
            }
            None => {}
        }
    }
    if prefs
        .editor_options
        .file_types
        .iter()
        .any(|rule| !rule.has_valid_extension())
    {
        return Err(nsh_core::t!("file_types.invalid_extension"));
    }
    if let Some(conflict) = file_type_conflicts(&prefs.editor_options.file_types)
        .into_iter()
        .flatten()
        .next()
    {
        return Err(file_type_conflict_text(&conflict));
    }
    if store::memory_draft_invalid() || !prefs.developer_tools.memory.valid_applied() {
        return Err(nsh_core::t!("developer.invalid_memory"));
    }
    for rule in &prefs.editor_options.file_encodings {
        if encoding_rule_missing_pattern(rule) {
            return Err(nsh_core::t!("file_encodings.invalid_pattern"));
        }
    }
    if let Some(conflict) =
        store::format::encoding_rule_conflicts(&prefs.editor_options.file_encodings)
            .into_iter()
            .flatten()
            .next()
    {
        return Err(encoding_conflict_text(&conflict));
    }
    Ok(())
}

/// Drop untouched empty associations and encoding rules before validating or
/// persisting preferences. Blank rows left by older builds are removed too.
pub(super) fn sanitize(prefs: &mut open_deveco_core::IdePreferences) {
    prefs
        .editor_options
        .file_types
        .retain(|rule| !file_type_rule_blank(rule));
    prefs
        .editor_options
        .file_encodings
        .retain(|rule| !encoding_rule_blank(rule));
}

fn heading(key: &'static str) -> impl IntoElement {
    text(tr(key))
        .text_size(px(13.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(|| theme().foreground)
}

fn note(key: &'static str) -> impl IntoElement {
    text(tr(key))
        .text_size(px(12.))
        .whitespace_normal()
        .text_color(|| theme().muted_foreground)
}

fn language_name(key: &str) -> SharedString {
    match key.trim().to_ascii_lowercase().as_str() {
        "arkts" => tr("editor_options.arkts")(),
        "typescript" | "ts" | "javascript" | "js" => tr("editor_options.typescript")(),
        "cpp" | "c++" | "c_cpp" => tr("editor_options.cpp")(),
        "json5" | "json" => tr("editor_options.json5")(),
        "xml" | "hml" => tr("editor_options.xml")(),
        "css" => tr("editor_options.css")(),
        "rust" => tr("editor_options.lang_rust")(),
        "cangjie" | "cj" => tr("editor_options.lang_cangjie")(),
        "cmake" => tr("editor_options.lang_cmake")(),
        "idl" => tr("editor_options.lang_idl")(),
        "plaintext" | "plain" | "text" | "" => tr("editor_options.lang_plain")(),
        _ => SharedString::from(key.trim().to_owned()),
    }
}

const LANGUAGES: [&str; 9] = [
    "arkts",
    "typescript",
    "cpp",
    "json5",
    "xml",
    "css",
    "rust",
    "cangjie",
    "plaintext",
];

#[derive(Clone, PartialEq)]
struct TypeRow {
    id: u64,
    rule: FileTypeRule,
    extension_ref: ElementRef,
    language_ref: ElementRef,
}

fn file_type_conflict_text(conflict: &FileTypeConflict) -> String {
    nsh_core::t!(
        "file_types.conflict",
        extension = conflict.extension.as_str(),
        language = language_name(&conflict.earlier_language).to_string()
    )
}

fn persist_type_rules(rows: Signal<Vec<TypeRow>>) {
    let snapshot = rows
        .get_untracked()
        .into_iter()
        .map(|row| row.rule)
        .collect::<Vec<_>>();
    store::edit_pref(move |p| p.editor_options.file_types = snapshot);
}

fn replace_file_type_mapping(rows: Signal<Vec<TypeRow>>, id: u64) {
    let mut changed = false;
    rows.update(|list| {
        let Some(current) = list.iter().find(|row| row.id == id).cloned() else {
            return;
        };
        let extension = normalized_file_type_extension(&current.rule.extension);
        if extension.is_empty() || current.rule.language.trim().is_empty() {
            return;
        }
        let language = current.rule.language;
        let mut kept = false;
        list.retain_mut(|row| {
            if normalized_file_type_extension(&row.rule.extension) != extension {
                return true;
            }
            if kept {
                return false;
            }
            kept = true;
            row.rule.extension = extension.clone();
            row.rule.language = language.clone();
            true
        });
        changed = true;
    });
    if changed {
        persist_type_rules(rows);
    }
}

#[derive(Clone, PartialEq)]
struct EncodingRow {
    id: u64,
    rule: FileEncodingRule,
    pattern_ref: ElementRef,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FileTypeIssue {
    Extension,
    Language,
}

fn is_plaintext_language(language: &str) -> bool {
    matches!(
        language.trim().to_ascii_lowercase().as_str(),
        "" | "plaintext" | "plain" | "text"
    )
}

fn file_type_rule_blank(rule: &FileTypeRule) -> bool {
    rule.extension.trim().is_empty() && is_plaintext_language(&rule.language)
}

fn file_type_rule_issue(rule: &FileTypeRule) -> Option<FileTypeIssue> {
    if rule.extension.trim().is_empty() {
        (!is_plaintext_language(&rule.language)).then_some(FileTypeIssue::Extension)
    } else if !rule.has_valid_extension() {
        Some(FileTypeIssue::Extension)
    } else if rule.language.trim().is_empty() {
        Some(FileTypeIssue::Language)
    } else {
        None
    }
}

fn encoding_rule_blank(rule: &FileEncodingRule) -> bool {
    rule.pattern.trim().is_empty() && rule.encoding == FileEncoding::default()
}

fn encoding_rule_missing_pattern(rule: &FileEncodingRule) -> bool {
    rule.pattern.trim().is_empty() && !encoding_rule_blank(rule)
}

fn file_types_page() -> View {
    let draft = store::draft_pref(|p| p.editor_options.file_types.clone());
    let next_id_value = draft.len() as u64;
    let initial: Vec<TypeRow> = draft
        .into_iter()
        .filter(|rule| !file_type_rule_blank(rule))
        .enumerate()
        .map(|(index, mut rule)| {
            rule.normalize_extension();
            TypeRow {
                id: index as u64,
                rule,
                extension_ref: element_ref(),
                language_ref: element_ref(),
            }
        })
        .collect();
    let rows = signal(initial);
    let next_id = signal(next_id_value);
    let push = move || {
        let id = next_id.get_untracked();
        next_id.set(id + 1);
        rows.update(|list| {
            list.push(TypeRow {
                id,
                rule: FileTypeRule::default(),
                extension_ref: element_ref(),
                language_ref: element_ref(),
            });
        });
        persist_type_rules(rows);
    };
    effect(move || {
        if store::settings_changed() {
            return;
        }
        let has_empty =
            rows.with_untracked(|list| list.iter().any(|row| file_type_rule_blank(&row.rule)));
        if has_empty {
            rows.update(|list| list.retain(|row| !file_type_rule_blank(&row.rule)));
        }
    });
    effect(move || {
        if store::preference_error().is_none() {
            return;
        }
        let target = rows.with_untracked(|list| {
            list.iter()
                .find_map(|row| match file_type_rule_issue(&row.rule) {
                    Some(FileTypeIssue::Extension) => Some(row.extension_ref),
                    Some(FileTypeIssue::Language) => Some(row.language_ref),
                    None => None,
                })
        });
        if let Some(target) = target {
            crate::projects::after_render(move || target.focus());
        }
    });
    view()
        .w_full()
        .flex_col()
        .gap_3()
        .child(
            view()
                .w_full()
                .flex_row()
                .justify_between()
                .items_center()
                .child(heading("settings.file_types"))
                .child(secondary_button(tr("file_types.add"), push).test_id("file_types.add")),
        )
        .child(
            view()
                .w_full()
                .flex_row()
                .gap_2()
                .px_1()
                .child(
                    text(tr("file_types.extension"))
                        .w(px(160.))
                        .text_size(px(12.))
                        .text_color(|| theme().muted_foreground),
                )
                .child(
                    text(tr("file_types.language"))
                        .flex_1()
                        .text_size(px(12.))
                        .text_color(|| theme().muted_foreground),
                ),
        )
        .child(each(
            move || rows.get(),
            |row| row.id,
            move |row, _| {
                let id = row.get_untracked().id;
                let extension_ref = row.get_untracked().extension_ref;
                let language_ref = row.get_untracked().language_ref;
                let issue = move || file_type_rule_issue(&row.get().rule);
                let conflict = move || -> Option<FileTypeConflict> {
                    let list = rows.get();
                    let index = list.iter().position(|item| item.id == id)?;
                    let rules = list
                        .iter()
                        .map(|item| item.rule.clone())
                        .collect::<Vec<_>>();
                    file_type_conflicts(&rules).into_iter().nth(index).flatten()
                };
                view()
                    .w_full()
                    .flex_col()
                    .gap_1()
                    .test_id(&format!("file_types.row-{id}"))
                    .child(
                        view()
                            .w_full()
                            .flex_row()
                            .items_center()
                            .gap_2()
                            .child(
                                text_field_with_ref(extension_ref)
                                    .test_id(&format!("file_types.extension-{id}"))
                                    .w(px(160.))
                                    .placeholder(tr_string("file_types.extension_placeholder"))
                                    .value(move || row.get().rule.extension)
                                    .style_when(
                                        move || {
                                            matches!(issue(), Some(FileTypeIssue::Extension))
                                                || conflict().is_some()
                                        },
                                        |s| s.border_color(|| theme().destructive),
                                    )
                                    .on_change(move |value: &str| {
                                        let value = normalized_file_type_extension(value);
                                        rows.update(|list| {
                                            if let Some(item) =
                                                list.iter_mut().find(|item| item.id == id)
                                            {
                                                item.rule.extension = value;
                                            }
                                        });
                                        persist_type_rules(rows);
                                    }),
                            )
                            .child(
                                view().flex_1().child(config_menu_with_id_and_ref(
                                    Lucide::ChevronDown,
                                    move || language_name(&row.get().rule.language),
                                    || px(220.),
                                    format!("file_types.language-{id}").into(),
                                    language_ref,
                                    LANGUAGES
                                        .into_iter()
                                        .map(|language| {
                                            menu_action(language_name(language), move || {
                                                rows.update(|list| {
                                                    if let Some(item) =
                                                        list.iter_mut().find(|item| item.id == id)
                                                    {
                                                        item.rule.language = language.into();
                                                    }
                                                });
                                                persist_type_rules(rows);
                                            })
                                            .into_element()
                                        })
                                        .collect(),
                                )),
                            )
                            .child(
                                icon_button(
                                    Lucide::Trash,
                                    tr("modals.delete"),
                                    || false,
                                    move || {
                                        rows.update(|list| {
                                            list.retain(|item| item.id != id);
                                        });
                                        persist_type_rules(rows);
                                    },
                                )
                                .test_id(&format!("file_types.remove-{id}")),
                            ),
                    )
                    .child(when(
                        move || issue().is_some() || conflict().is_some(),
                        move || {
                            view()
                                .test_id(&format!("file_types.error-{id}"))
                                .w_full()
                                .flex_row()
                                .items_center()
                                .gap_2()
                                .child(
                                    text(move || match conflict() {
                                        Some(conflict) => file_type_conflict_text(&conflict).into(),
                                        None => match issue() {
                                            Some(FileTypeIssue::Extension) => {
                                                tr("file_types.invalid_extension")()
                                            }
                                            Some(FileTypeIssue::Language) => {
                                                tr("file_types.invalid_language")()
                                            }
                                            None => SharedString::default(),
                                        },
                                    })
                                    .flex_1()
                                    .text_size(px(12.))
                                    .whitespace_normal()
                                    .text_color(|| theme().destructive),
                                )
                                .child(when(
                                    move || conflict().is_some(),
                                    move || {
                                        secondary_button(tr("file_types.replace"), move || {
                                            replace_file_type_mapping(rows, id);
                                        })
                                        .test_id(&format!("file_types.replace-{id}"))
                                    },
                                ))
                        },
                    ))
            },
        ))
        .child(note("file_types.hint"))
}

fn encoding_name(encoding: FileEncoding) -> SharedString {
    encoding.label().into()
}

fn encoding_conflict_text(conflict: &store::format::EncodingRuleConflict) -> String {
    nsh_core::t!(
        "file_encodings.conflict",
        pattern = conflict.pattern.as_str(),
        encoding = conflict.earlier_encoding.label()
    )
}

fn persist_encoding_rules(rows: Signal<Vec<EncodingRow>>) {
    let snapshot = rows
        .get_untracked()
        .into_iter()
        .map(|row| row.rule)
        .collect::<Vec<_>>();
    store::edit_pref(move |p| p.editor_options.file_encodings = snapshot);
}

fn move_encoding_rule(
    rows: Signal<Vec<EncodingRow>>,
    id: u64,
    delta: isize,
    up: ElementRef,
    down: ElementRef,
) {
    let Some(index) = rows.with_untracked(|list| list.iter().position(|row| row.id == id)) else {
        return;
    };
    let len = rows.with_untracked(Vec::len);
    let Some(target) = index.checked_add_signed(delta) else {
        return;
    };
    if target >= len {
        return;
    }
    rows.update(|list| {
        if let Some(current) = list.iter().position(|row| row.id == id) {
            list.swap(current, target);
        }
    });
    persist_encoding_rules(rows);
    // Keep keyboard focus on the moved row. The button that reached the top
    // or bottom is disabled, so hand focus to the opposite control in the
    // same row instead of dropping it.
    let focus = if delta < 0 {
        if target == 0 { down } else { up }
    } else if target + 1 == len {
        up
    } else {
        down
    };
    crate::projects::after_render(move || focus.focus());
}

fn file_encodings_page() -> View {
    let draft = store::draft_pref(|p| p.editor_options.file_encodings.clone());
    let next_id_value = draft.len() as u64;
    let initial: Vec<EncodingRow> = draft
        .into_iter()
        .enumerate()
        .filter(|(_, rule)| !encoding_rule_blank(rule))
        .map(|(index, rule)| EncodingRow {
            id: index as u64,
            rule,
            pattern_ref: element_ref(),
        })
        .collect();
    let rows = signal(initial);
    let next_id = signal(next_id_value);
    let push = move || {
        let id = next_id.get_untracked();
        next_id.set(id + 1);
        rows.update(|list| {
            list.push(EncodingRow {
                id,
                rule: FileEncodingRule::default(),
                pattern_ref: element_ref(),
            });
        });
        persist_encoding_rules(rows);
    };
    effect(move || {
        if store::settings_changed() {
            return;
        }
        let has_empty =
            rows.with_untracked(|list| list.iter().any(|row| encoding_rule_blank(&row.rule)));
        if has_empty {
            rows.update(|list| list.retain(|row| !encoding_rule_blank(&row.rule)));
        }
    });
    effect(move || {
        if store::preference_error().is_none() {
            return;
        }
        let target = rows.with_untracked(|list| {
            list.iter()
                .find(|row| encoding_rule_missing_pattern(&row.rule))
                .map(|row| row.pattern_ref)
        });
        if let Some(target) = target {
            crate::projects::after_render(move || target.focus());
        }
    });
    view()
        .w_full()
        .flex_col()
        .gap_3()
        .child(
            view()
                .w_full()
                .flex_row()
                .justify_between()
                .items_center()
                .child(heading("settings.file_encodings"))
                .child(
                    secondary_button(tr("file_encodings.add"), push).test_id("file_encodings.add"),
                ),
        )
        .child(
            view()
                .w_full()
                .flex_row()
                .gap_2()
                .px_1()
                .child(
                    text(tr("file_encodings.pattern"))
                        .flex_1()
                        .text_size(px(12.))
                        .text_color(|| theme().muted_foreground),
                )
                .child(
                    text(tr("file_encodings.encoding"))
                        .w(px(160.))
                        .text_size(px(12.))
                        .text_color(|| theme().muted_foreground),
                ),
        )
        .child(each(
            move || rows.get(),
            |row| row.id,
            move |row, index| {
                let id = row.get_untracked().id;
                let pattern_ref = row.get_untracked().pattern_ref;
                let up_ref = element_ref();
                let down_ref = element_ref();
                let missing_pattern = move || encoding_rule_missing_pattern(&row.get().rule);
                let conflict = move || -> Option<store::format::EncodingRuleConflict> {
                    let list = rows.get();
                    let index = list.iter().position(|item| item.id == id)?;
                    let rules = list
                        .iter()
                        .map(|item| item.rule.clone())
                        .collect::<Vec<_>>();
                    store::format::encoding_rule_conflicts(&rules)
                        .into_iter()
                        .nth(index)
                        .flatten()
                };
                let invalid = move || missing_pattern() || conflict().is_some();
                view()
                    .w_full()
                    .flex_col()
                    .gap_1()
                    .test_id(&format!("file_encodings.row-{id}"))
                    .child(
                        view()
                            .w_full()
                            .flex_row()
                            .items_center()
                            .gap_2()
                            .child(
                                text_field_with_ref(pattern_ref)
                                    .test_id(&format!("file_encodings.pattern-{id}"))
                                    .flex_1()
                                    .placeholder(tr_string("file_encodings.pattern_placeholder"))
                                    .value(move || row.get().rule.pattern)
                                    .style_when(invalid, |s| s.border_color(|| theme().destructive))
                                    .on_change(move |value: &str| {
                                        let value = value.trim().replace('\\', "/");
                                        rows.update(|list| {
                                            if let Some(item) =
                                                list.iter_mut().find(|item| item.id == id)
                                            {
                                                item.rule.pattern = value;
                                            }
                                        });
                                        persist_encoding_rules(rows);
                                    }),
                            )
                            .child(crate::controls::config_menu_with_id(
                                Lucide::ChevronDown,
                                move || encoding_name(row.get().rule.encoding),
                                || px(160.),
                                format!("file_encodings.encoding-{id}").into(),
                                FileEncoding::ALL
                                    .into_iter()
                                    .map(|encoding| {
                                        menu_action(encoding_name(encoding), move || {
                                            rows.update(|list| {
                                                if let Some(item) =
                                                    list.iter_mut().find(|item| item.id == id)
                                                {
                                                    item.rule.encoding = encoding;
                                                }
                                            });
                                            persist_encoding_rules(rows);
                                        })
                                        .into_element()
                                    })
                                    .collect(),
                            ))
                            .child(
                                icon_button(
                                    Lucide::ArrowUp,
                                    tr("file_encodings.move_up"),
                                    || false,
                                    move || move_encoding_rule(rows, id, -1, up_ref, down_ref),
                                )
                                .element_ref(&up_ref)
                                .disabled(move || index.get() == 0)
                                .test_id(&format!("file_encodings.up-{id}")),
                            )
                            .child(
                                icon_button(
                                    Lucide::ArrowDown,
                                    tr("file_encodings.move_down"),
                                    || false,
                                    move || move_encoding_rule(rows, id, 1, up_ref, down_ref),
                                )
                                .element_ref(&down_ref)
                                .disabled(move || {
                                    let last = rows.with(|list| list.len().saturating_sub(1));
                                    index.get() >= last
                                })
                                .test_id(&format!("file_encodings.down-{id}")),
                            )
                            .child(
                                icon_button(
                                    Lucide::Trash,
                                    tr("modals.delete"),
                                    || false,
                                    move || {
                                        rows.update(|list| {
                                            list.retain(|item| item.id != id);
                                        });
                                        persist_encoding_rules(rows);
                                    },
                                )
                                .test_id(&format!("file_encodings.remove-{id}")),
                            ),
                    )
                    .child(when(invalid, move || {
                        let message = move || {
                            if missing_pattern() {
                                tr("file_encodings.invalid_pattern")()
                            } else {
                                conflict()
                                    .map(|conflict| encoding_conflict_text(&conflict))
                                    .unwrap_or_default()
                                    .into()
                            }
                        };
                        view()
                            .test_id(&format!("file_encodings.error-{id}"))
                            .w_full()
                            .child(
                                text(message)
                                    .text_size(px(12.))
                                    .whitespace_normal()
                                    .text_color(|| theme().destructive),
                            )
                    }))
            },
        ))
        .child(note("file_encodings.hint"))
}

const INLAY_LANGUAGES: [(&str, &str); 8] = [
    ("arkts", "editor_options.arkts"),
    ("typescript", "editor_options.typescript"),
    ("cpp", "editor_options.cpp"),
    ("rust", "editor_options.lang_rust"),
    ("cangjie", "editor_options.lang_cangjie"),
    ("json5", "editor_options.json5"),
    ("css", "editor_options.css"),
    ("xml", "editor_options.xml"),
];

fn inlay_options(key: &str) -> InlayHintOptions {
    store::draft_pref(|p| {
        p.editor_options
            .inlay_hint_languages
            .get(key)
            .copied()
            .unwrap_or_default()
    })
}

fn update_inlay(key: &'static str, change: impl FnOnce(&mut InlayHintOptions)) {
    store::edit_pref(|p| {
        let mut options = p
            .editor_options
            .inlay_hint_languages
            .get(key)
            .copied()
            .unwrap_or_default();
        change(&mut options);
        p.editor_options
            .inlay_hint_languages
            .insert(key.to_owned(), options);
    });
}

fn inlay_category(
    language: &'static str,
    key: &'static str,
    field: fn(&mut InlayHintOptions) -> &mut bool,
) -> impl IntoElement {
    let id = format!("inlay_hints.{language}.{key}");
    view().test_id(&id).child(option_checkbox(
        match key {
            "types" => "inlay_hints.types",
            "parameters" => "inlay_hints.parameters",
            _ => "inlay_hints.return_types",
        },
        move || *field(&mut inlay_options(language)),
        move |value| update_inlay(language, |options| *field(options) = value),
    ))
}

fn inlay_hints_page() -> View {
    let expanded = signal(vec!["arkts"]);
    let mut tree = view().w_full().flex_col().gap_1();
    for (language, label) in INLAY_LANGUAGES {
        let open = move || expanded.with(|list| list.contains(&language));
        let id = format!("inlay_hints.toggle-{language}");
        tree = tree.child(
            view()
                .w_full()
                .flex_col()
                .rounded(px(4.))
                .border_1()
                .border_color(|| theme().border)
                .child(
                    button()
                        .test_id(&id)
                        .w_full()
                        .h(px(30.))
                        .px_2()
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .on_press(move || {
                            expanded.update(|list| {
                                if let Some(index) = list.iter().position(|l| *l == language) {
                                    list.remove(index);
                                } else {
                                    list.push(language);
                                }
                            });
                        })
                        .child(lucide_icon(
                            move || {
                                if open() {
                                    Lucide::ChevronDown
                                } else {
                                    Lucide::ChevronRight
                                }
                            },
                            13.,
                            || color(theme().muted_foreground),
                        ))
                        .child(
                            text(tr(label))
                                .text_size(px(13.))
                                .text_color(|| theme().foreground),
                        )
                        .child(
                            text(move || {
                                if inlay_options(language).enabled {
                                    SharedString::default()
                                } else {
                                    tr("plugins.disabled")()
                                }
                            })
                            .text_size(px(11.))
                            .text_color(|| theme().muted_foreground),
                        ),
                )
                .child(when(open, move || {
                    view()
                        .w_full()
                        .flex_col()
                        .gap_1()
                        .px_5()
                        .pb_2()
                        .child(
                            view()
                                .test_id(&format!("inlay_hints.enabled-{language}"))
                                .child(option_checkbox(
                                    "inlay_hints.enabled_language",
                                    move || inlay_options(language).enabled,
                                    move |value| update_inlay(language, |o| o.enabled = value),
                                )),
                        )
                        .child(inlay_category(language, "types", |o| &mut o.types))
                        .child(inlay_category(language, "parameters", |o| {
                            &mut o.parameters
                        }))
                        .child(inlay_category(language, "return_types", |o| {
                            &mut o.return_types
                        }))
                })),
        );
    }
    view()
        .w_full()
        .flex_col()
        .gap_3()
        .child(heading("settings.inlay_hints"))
        .child(view().test_id("inlay_hints.master").child(option_checkbox(
            "prefs.hints",
            || store::draft_pref(|p| p.inlay_hints),
            |value| store::edit_pref(|p| p.inlay_hints = value),
        )))
        .child(tree)
        .child(note("inlay_hints.hint"))
}

fn hot_reload_page() -> View {
    view()
        .w_full()
        .flex_col()
        .gap_3()
        .child(heading("settings.hot_reload"))
        .child(
            view().test_id("hot_reload.swap").child(form_row(
                "developer.swap",
                config_menu_with_test_id(
                    Lucide::Settings,
                    move || {
                        let current = store::draft_pref(|p| p.developer_tools.debugger.hot_swap);
                        tr(match current {
                            HotSwap::Configuration => "developer.profile",
                            HotSwap::OnSave => "developer.on_save",
                            HotSwap::Manual => "developer.manual",
                        })()
                    },
                    || px(260.),
                    Some("hot_reload.swap.trigger"),
                    [
                        (HotSwap::Configuration, "developer.profile"),
                        (HotSwap::OnSave, "developer.on_save"),
                        (HotSwap::Manual, "developer.manual"),
                    ]
                    .into_iter()
                    .map(|(value, key)| {
                        menu_action(tr(key), move || {
                            store::edit_pref(|p| p.developer_tools.debugger.hot_swap = value)
                        })
                        .into_element()
                    })
                    .collect(),
                ),
            )),
        )
        .child(note("hot_reload.hint"))
}

const CLANGD_MODES: [(ClangdIndexMode, &str); 3] = [
    (ClangdIndexMode::Project, "clangd.project"),
    (ClangdIndexMode::OpenFiles, "clangd.open_files"),
    (ClangdIndexMode::Disabled, "clangd.disabled"),
];

fn clangd_page() -> View {
    view()
        .w_full()
        .flex_col()
        .gap_3()
        .child(heading("settings.clangd"))
        .child(form_row(
            "clangd.path",
            text_field()
                .test_id("clangd.path")
                .w_full()
                .value(store::draft_clangd)
                .on_change(|value: &str| store::set_draft_clangd(value.to_owned())),
        ))
        .child(
            view().test_id("clangd.index_mode").child(form_row(
                "clangd.index_mode",
                config_menu_with_test_id(
                    Lucide::Settings,
                    move || {
                        let current = store::draft_pref(|p| p.developer_tools.clangd_index);
                        tr(CLANGD_MODES
                            .iter()
                            .find(|(mode, _)| *mode == current)
                            .map(|(_, key)| *key)
                            .unwrap_or("clangd.project"))()
                    },
                    || px(260.),
                    Some("clangd.index_mode.trigger"),
                    CLANGD_MODES
                        .into_iter()
                        .map(|(mode, key)| {
                            menu_action(tr(key), move || {
                                store::edit_pref(|p| p.developer_tools.clangd_index = mode)
                            })
                            .into_element()
                        })
                        .collect(),
                ),
            )),
        )
        .child(note("clangd.hint"))
}

fn memory_field(
    id: &'static str,
    label: &'static str,
    field: store::MemoryField,
) -> impl IntoElement {
    let enabled = field.is_applied();
    let error = move || store::memory_field_error(field);
    let invalid = move || error().is_some();
    form_row_with_id(
        label,
        id,
        view()
            .w_full()
            .min_w(px(0.))
            .flex_col()
            .gap_1()
            .child(
                view()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .child(
                        text_field()
                            .test_id(id)
                            .w(px(120.))
                            .disabled(!enabled)
                            .value(move || store::draft_memory_text(field))
                            .on_change(move |value: &str| {
                                store::set_draft_memory_text(field, value.to_owned());
                            })
                            .style_when(invalid, |s| s.border_color(|| theme().destructive)),
                    )
                    .child(
                        text("MB")
                            .text_size(px(12.))
                            .text_color(|| theme().muted_foreground),
                    ),
            )
            .child(when(invalid, move || {
                let message = move || {
                    error()
                        .map(|error| nsh_core::t!(error.locale_key()))
                        .unwrap_or_default()
                };
                view().test_id(&format!("{id}.error")).child(
                    text(message)
                        .text_size(px(12.))
                        .whitespace_normal()
                        .text_color(|| theme().destructive),
                )
            })),
    )
}

fn memory_group(
    title: &'static str,
    xms_id: &'static str,
    xms_field: store::MemoryField,
    xmx_id: &'static str,
    xmx_field: store::MemoryField,
) -> impl IntoElement {
    view()
        .w_full()
        .flex_col()
        .gap_2()
        .p_2()
        .rounded_md()
        .border_1()
        .border_color(|| theme().border)
        .child(heading(title))
        .child(memory_field(xms_id, "memory.xms", xms_field))
        .child(memory_field(xmx_id, "memory.xmx", xmx_field))
}

fn memory_settings_page() -> View {
    view()
        .w_full()
        .flex_col()
        .gap_3()
        .child(heading("settings.memory_settings"))
        .child(
            view()
                .w_full()
                .flex_col()
                .gap_2()
                .p_2()
                .rounded_md()
                .border_1()
                .border_color(|| theme().border)
                .child(heading("memory.ide"))
                .child(
                    view()
                        .test_id("memory.ide_unavailable")
                        .w_full()
                        .child(note("memory.ide_unavailable")),
                ),
        )
        .child(memory_group(
            "memory.hvigor",
            "memory.hvigor_xms",
            store::MemoryField::HvigorXms,
            "memory.hvigor_xmx",
            store::MemoryField::HvigorXmx,
        ))
        .child(memory_group(
            "memory.daemon",
            "memory.daemon_xms",
            store::MemoryField::DaemonXms,
            "memory.daemon_xmx",
            store::MemoryField::DaemonXmx,
        ))
        .child(note("memory.xms_unavailable"))
        .child(note("memory.restart_hint"))
        .child(when(
            || !store::draft_pref(|p| p.developer_tools.memory.valid_applied()),
            || {
                text(tr("developer.invalid_memory"))
                    .text_size(px(12.))
                    .text_color(|| theme().destructive)
            },
        ))
        .child(note("memory.hint"))
}

pub(super) fn page(page: SettingsPage) -> AnyElement {
    use SettingsPage::*;
    match page {
        FileTypes => file_types_page().into_element(),
        FileEncodings => file_encodings_page().into_element(),
        InlayHints => inlay_hints_page().into_element(),
        HotReload => hot_reload_page().into_element(),
        Clangd => clangd_page().into_element(),
        MemorySettings => memory_settings_page().into_element(),
        _ => unreachable!("expected advanced settings page"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nsh_testing::Headless;

    #[component]
    fn FileEncodingsFixture() -> impl IntoElement {
        crate::projects::test_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::LanguageOption::En);
        store::edit_pref(|p| {
            p.editor_options.file_encodings = vec![
                FileEncodingRule {
                    pattern: "*.d.ts".into(),
                    encoding: FileEncoding::Gbk,
                },
                FileEncodingRule {
                    pattern: "*.d.ets".into(),
                    encoding: FileEncoding::Utf16Le,
                },
                FileEncodingRule {
                    pattern: "*.ts".into(),
                    encoding: FileEncoding::Utf8Bom,
                },
            ];
        });
        view().size_full().flex_col().child(file_encodings_page())
    }

    #[test]
    fn file_encoding_settings_display_and_accept_multi_segment_suffixes() -> Result<(), String> {
        let mut app = Headless::start(nsh_engine::EngineConfig {
            viewport: nsh_engine::Size::new(px(900.), px(900.)),
            ..nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<FileEncodingsFixture>())
        })
        .expect("file encodings settings");
        app.wait_for("id:file_encodings.pattern-0")?;
        app.wait_for("id:file_encodings.pattern-1")?;
        app.wait_for("id:file_encodings.pattern-2")?;
        for (id, pattern) in [
            ("file_encodings.pattern-0", "*.d.ts"),
            ("file_encodings.pattern-1", "*.d.ets"),
            ("file_encodings.pattern-2", "*.ts"),
        ] {
            assert_eq!(app.screen().input_text(&format!("id:{id}"))?, Some(pattern));
        }
        app.wait_for("GBK")?;
        app.wait_for("UTF-16 LE")?;
        app.wait_for("UTF-8 BOM")?;

        app.press("id:file_encodings.add")?;
        app.wait_for("id:file_encodings.pattern-3")?;
        app.type_text("id:file_encodings.pattern-3", "*.D.TS")?;
        assert_eq!(
            app.screen().input_text("id:file_encodings.pattern-3")?,
            Some("*.D.TS")
        );
        Ok(())
    }

    fn encoding_rule(pattern: &str, encoding: FileEncoding) -> FileEncodingRule {
        FileEncodingRule {
            pattern: pattern.into(),
            encoding,
        }
    }

    #[component]
    fn FileEncodingsConflictFixture() -> impl IntoElement {
        crate::projects::test_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::LanguageOption::En);
        store::edit_pref(|p| {
            p.editor_options.file_encodings = vec![
                encoding_rule("  *.ets  ", FileEncoding::Gbk),
                encoding_rule("*.ets", FileEncoding::Utf16Le),
                encoding_rule("*.d.ets", FileEncoding::Utf8),
                encoding_rule("./entry//src/", FileEncoding::Utf8),
                encoding_rule("entry\\src", FileEncoding::Gbk),
            ];
        });
        view().size_full().flex_col().child(file_encodings_page())
    }

    #[test]
    fn file_encoding_settings_flag_normalized_conflicts_and_clear_on_edit() -> Result<(), String> {
        let timeout = std::time::Duration::from_secs(2);
        let mut app = Headless::start(nsh_engine::EngineConfig {
            viewport: nsh_engine::Size::new(px(900.), px(900.)),
            ..nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<
                FileEncodingsConflictFixture,
            >())
        })
        .expect("file encodings conflict settings");
        app.wait_for("id:file_encodings.pattern-4")?;
        app.wait_for("id:file_encodings.error-1")?;
        app.wait_for("id:file_encodings.error-4")?;
        app.wait_for("id:file_encodings.error-1 >> text:/already mapped to GBK/")?;
        app.wait_for("id:file_encodings.error-4 >> text:/already mapped to UTF-8/")?;
        for row in [0, 2, 3] {
            assert!(
                app.screen()
                    .layout(&format!("id:file_encodings.error-{row}"))?
                    .is_none(),
                "row {row} should not conflict"
            );
        }

        // Editing the normalized duplicate pattern resolves only that row.
        app.clear("id:file_encodings.pattern-1")?;
        app.type_text("id:file_encodings.pattern-1", "*.ts")?;
        app.wait_for_gone("id:file_encodings.error-1", timeout)?;
        app.wait_for("id:file_encodings.error-4")?;

        // Matching the earlier target encoding also resolves a duplicate.
        app.press("id:file_encodings.encoding-4")?;
        app.wait_for("role:menuitem[UTF-8]")?;
        app.press("role:menuitem[UTF-8]")?;
        app.wait_for_gone("id:file_encodings.error-4", timeout)?;
        Ok(())
    }

    fn seed_encoding_preferences(rules: Vec<FileEncodingRule>) {
        let mut prefs = open_deveco_core::IdePreferences::default();
        prefs.editor_options.file_encodings = rules;
        store::seed_preferences_for_test(prefs);
    }

    fn encoding_rules_text(rules: &[FileEncodingRule]) -> String {
        rules
            .iter()
            .map(|rule| format!("{}={}", rule.pattern, rule.encoding.label()))
            .collect::<Vec<_>>()
            .join(",")
    }

    #[component]
    fn FileEncodingsWindowFixture() -> impl IntoElement {
        crate::projects::test_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::LanguageOption::En);
        crate::plugins::initialize();
        seed_encoding_preferences(vec![encoding_rule("*.ets", FileEncoding::Gbk)]);
        store::open_preferences();
        store::select_settings_page(SettingsPage::FileEncodings);
        view()
            .size_full()
            .flex_col()
            .child(
                text(|| {
                    let rules = store::editor_pref(|p| p.editor_options.file_encodings.clone());
                    format!("applied-encodings [{}]", encoding_rules_text(&rules))
                })
                .test_id("file_encodings.applied"),
            )
            .child(
                text(|| {
                    let rules = store::draft_pref(|p| p.editor_options.file_encodings.clone());
                    format!("draft-encodings [{}]", encoding_rules_text(&rules))
                })
                .test_id("file_encodings.draft"),
            )
            .child(when(store::show_settings_modal, || {
                view()
                    .flex_1()
                    .min_h(px(0.))
                    .w_full()
                    .child(super::super::settings_window_content())
            }))
            .child(when(
                move || !store::show_settings_modal(),
                move || {
                    primary_button(tr("settings.file_encodings"), || {
                        store::select_settings_page(SettingsPage::FileEncodings)
                    })
                    .test_id("file-encodings-reopen")
                },
            ))
    }

    #[test]
    fn file_encoding_conflict_blocks_ok_until_resolved() -> Result<(), String> {
        let timeout = std::time::Duration::from_secs(2);
        let mut app = Headless::start(nsh_engine::EngineConfig {
            viewport: nsh_engine::Size::new(px(1120.), px(900.)),
            ..nsh_engine::EngineConfig::new(
                nsh_testing::windowed_root::<FileEncodingsWindowFixture>(),
            )
        })
        .expect("file encodings settings window");
        app.wait_for("id:file_encodings.pattern-0")?;
        app.wait_for("id:settings-footer")?;
        assert_eq!(
            app.screen().input_text("id:file_encodings.pattern-0")?,
            Some("*.ets")
        );

        // A duplicate with the same target is harmless.
        app.press("id:file_encodings.add")?;
        app.wait_for("id:file_encodings.pattern-1")?;
        app.press("id:file_encodings.encoding-1")?;
        app.wait_for("role:menuitem[GBK]")?;
        app.press("role:menuitem[GBK]")?;
        app.wait_for_gone("role:menuitem[GBK]", timeout)?;
        app.type_text("id:file_encodings.pattern-1", "*.ets")?;
        assert!(app.screen().layout("id:file_encodings.error-1")?.is_none());

        // Changing the target on the duplicate creates an unreachable rule.
        app.press("id:file_encodings.encoding-1")?;
        app.wait_for("role:menuitem[UTF-16 LE]")?;
        app.press("role:menuitem[UTF-16 LE]")?;
        app.wait_for_gone("role:menuitem[UTF-16 LE]", timeout)?;
        app.wait_for("id:file_encodings.error-1")?;
        app.wait_for("id:file_encodings.error-1 >> text:/already mapped to GBK/")?;

        // OK is blocked while the conflict remains and nothing is persisted.
        app.press("id:settings-ok")?;
        app.wait_for("text:/invalid input: .*already mapped to GBK/")?;
        assert!(app.screen().layout("id:settings-footer")?.is_some());
        assert!(app.screen().layout("id:file_encodings.row-1")?.is_some());
        // Editing to a genuinely different pattern clears the conflict and saves.
        app.clear("id:file_encodings.pattern-1")?;
        app.type_text("id:file_encodings.pattern-1", "*.d.ets")?;
        app.wait_for_gone("id:file_encodings.error-1", timeout)?;
        app.wait_for_gone("text:/invalid input: .*already mapped to GBK/", timeout)?;
        app.press("id:settings-ok")?;
        app.wait_for_gone("id:settings-footer", timeout)?;
        app.press("id:file-encodings-reopen")?;
        app.wait_for("id:file_encodings.pattern-1")?;
        assert_eq!(
            app.screen().input_text("id:file_encodings.pattern-1")?,
            Some("*.d.ets")
        );
        Ok(())
    }

    #[test]
    fn file_encoding_conflict_cancel_discards_draft() -> Result<(), String> {
        let timeout = std::time::Duration::from_secs(2);
        let mut app = Headless::start(nsh_engine::EngineConfig {
            viewport: nsh_engine::Size::new(px(1120.), px(900.)),
            ..nsh_engine::EngineConfig::new(
                nsh_testing::windowed_root::<FileEncodingsWindowFixture>(),
            )
        })
        .expect("file encodings settings window");
        app.wait_for("id:file_encodings.pattern-0")?;
        app.wait_for("id:settings-footer")?;

        app.press("id:file_encodings.add")?;
        app.wait_for("id:file_encodings.pattern-1")?;
        app.type_text("id:file_encodings.pattern-1", "*.ets")?;
        app.press("id:file_encodings.encoding-1")?;
        app.wait_for("role:menuitem[UTF-16 LE]")?;
        app.press("role:menuitem[UTF-16 LE]")?;
        app.wait_for_gone("role:menuitem[UTF-16 LE]", timeout)?;
        app.wait_for("id:file_encodings.error-1")?;

        app.press("id:settings-cancel")?;
        app.wait_for_gone("id:settings-footer", timeout)?;
        app.wait_for("id:file-encodings-reopen")?;
        app.press("id:file-encodings-reopen")?;
        app.wait_for("id:settings-footer")?;
        app.wait_for("id:file_encodings.pattern-0")?;
        assert_eq!(
            app.screen().input_text("id:file_encodings.pattern-0")?,
            Some("*.ets")
        );
        assert!(
            app.screen()
                .layout("id:file_encodings.pattern-1")?
                .is_none()
        );
        assert!(app.screen().layout("id:file_encodings.error-0")?.is_none());
        Ok(())
    }

    #[test]
    fn file_encoding_empty_rule_discarded_on_apply_and_reopen() -> Result<(), String> {
        let timeout = std::time::Duration::from_secs(2);
        let mut app = Headless::start(nsh_engine::EngineConfig {
            viewport: nsh_engine::Size::new(px(1120.), px(900.)),
            ..nsh_engine::EngineConfig::new(
                nsh_testing::windowed_root::<FileEncodingsWindowFixture>(),
            )
        })
        .expect("file encodings settings window");
        app.wait_for("id:file_encodings.pattern-0")?;
        app.wait_for("applied-encodings [*.ets=GBK]")?;
        app.wait_for("draft-encodings [*.ets=GBK]")?;

        app.press("id:file_encodings.add")?;
        app.wait_for("id:file_encodings.pattern-1")?;
        app.wait_for("draft-encodings [*.ets=GBK,=UTF-8]")?;
        assert!(app.screen().layout("id:file_encodings.error-1")?.is_none());

        app.press("id:settings-apply")?;
        app.wait_for_gone("id:file_encodings.pattern-1", timeout)?;
        app.wait_for("draft-encodings [*.ets=GBK]")?;
        app.wait_for("applied-encodings [*.ets=GBK]")?;

        app.press("id:settings-ok")?;
        app.wait_for_gone("id:settings-footer", timeout)?;
        app.press("id:file-encodings-reopen")?;
        app.wait_for("id:settings-footer")?;
        app.wait_for("id:file_encodings.pattern-0")?;
        assert!(
            app.screen()
                .layout("id:file_encodings.pattern-1")?
                .is_none()
        );
        app.wait_for("applied-encodings [*.ets=GBK]")?;
        app.wait_for("draft-encodings [*.ets=GBK]")?;
        assert_eq!(
            app.screen().input_text("id:file_encodings.pattern-0")?,
            Some("*.ets")
        );
        Ok(())
    }

    #[test]
    fn file_encoding_partial_rule_blocks_and_focuses_pattern() -> Result<(), String> {
        let timeout = std::time::Duration::from_secs(2);
        let mut app = Headless::start(nsh_engine::EngineConfig {
            viewport: nsh_engine::Size::new(px(1120.), px(900.)),
            ..nsh_engine::EngineConfig::new(
                nsh_testing::windowed_root::<FileEncodingsWindowFixture>(),
            )
        })
        .expect("file encodings settings window");
        app.wait_for("id:file_encodings.pattern-0")?;
        app.wait_for("applied-encodings [*.ets=GBK]")?;

        app.press("id:file_encodings.add")?;
        app.wait_for("id:file_encodings.pattern-1")?;
        app.press("id:file_encodings.encoding-1")?;
        app.wait_for("role:menuitem[GBK]")?;
        app.press("role:menuitem[GBK]")?;
        app.wait_for_gone("role:menuitem[GBK]", timeout)?;
        app.wait_for("draft-encodings [*.ets=GBK,=GBK]")?;
        app.wait_for("id:file_encodings.error-1")?;
        app.wait_for(
            "id:file_encodings.error-1 >> text:/Enter a file or directory pattern for each encoding rule./",
        )?;

        app.press("id:settings-ok")?;
        app.wait_for("invalid input: Enter a file or directory pattern for each encoding rule.")?;
        assert!(app.screen().layout("id:settings-footer")?.is_some());
        app.wait_for("applied-encodings [*.ets=GBK]")?;

        // The blocked pattern field receives focus, so typing completes it.
        app.press_key("a")?;
        app.wait_for("draft-encodings [*.ets=GBK,a=GBK]")?;
        assert_eq!(
            app.screen().input_text("id:file_encodings.pattern-1")?,
            Some("a")
        );
        app.wait_for_gone("id:file_encodings.error-1", timeout)?;

        // Clearing it makes the row partial again; deleting it unblocks saving.
        app.clear("id:file_encodings.pattern-1")?;
        app.wait_for("id:file_encodings.error-1")?;
        app.press("id:file_encodings.remove-1")?;
        app.wait_for_gone("id:file_encodings.error-1", timeout)?;
        app.wait_for("draft-encodings [*.ets=GBK]")?;
        app.press("id:settings-ok")?;
        app.wait_for_gone("id:settings-footer", timeout)?;
        app.press("id:file-encodings-reopen")?;
        app.wait_for("id:settings-footer")?;
        assert!(
            app.screen()
                .layout("id:file_encodings.pattern-1")?
                .is_none()
        );
        app.wait_for("applied-encodings [*.ets=GBK]")?;
        Ok(())
    }

    #[test]
    fn file_encoding_rule_delete_cancel_restores_and_ok_persists_removal() -> Result<(), String> {
        let timeout = std::time::Duration::from_secs(2);
        let mut app = Headless::start(nsh_engine::EngineConfig {
            viewport: nsh_engine::Size::new(px(1120.), px(900.)),
            ..nsh_engine::EngineConfig::new(
                nsh_testing::windowed_root::<FileEncodingsWindowFixture>(),
            )
        })
        .expect("file encodings settings window");
        app.wait_for("id:file_encodings.pattern-0")?;
        app.wait_for("applied-encodings [*.ets=GBK]")?;

        app.press("id:file_encodings.remove-0")?;
        app.wait_for_gone("id:file_encodings.pattern-0", timeout)?;
        app.wait_for("draft-encodings []")?;
        app.wait_for("applied-encodings [*.ets=GBK]")?;

        // Cancel discards the deletion, so reopening restores the saved rule.
        app.press("id:settings-cancel")?;
        app.wait_for_gone("id:settings-footer", timeout)?;
        app.wait_for("applied-encodings [*.ets=GBK]")?;
        app.press("id:file-encodings-reopen")?;
        app.wait_for("id:file_encodings.pattern-0")?;
        app.wait_for("draft-encodings [*.ets=GBK]")?;

        // Deleting and confirming persists the removal.
        app.press("id:file_encodings.remove-0")?;
        app.wait_for_gone("id:file_encodings.pattern-0", timeout)?;
        app.press("id:settings-ok")?;
        app.wait_for_gone("id:settings-footer", timeout)?;
        app.wait_for("applied-encodings []")?;
        app.press("id:file-encodings-reopen")?;
        app.wait_for("id:settings-footer")?;
        assert!(
            app.screen()
                .layout("id:file_encodings.pattern-0")?
                .is_none()
        );
        app.wait_for("applied-encodings []")?;
        app.wait_for("draft-encodings []")?;
        Ok(())
    }

    #[component]
    fn EncodingsValidationHarness() -> impl IntoElement {
        let mut prefs = open_deveco_core::IdePreferences::default();
        // Same normalized pattern and target, and distinct patterns, stay valid.
        prefs.editor_options.file_encodings = vec![
            encoding_rule("*.ets", FileEncoding::Gbk),
            encoding_rule("  *.ets  ", FileEncoding::Gbk),
            encoding_rule("*.d.ets", FileEncoding::Utf16Le),
        ];
        assert!(super::super::validate(&prefs).is_ok());
        prefs
            .editor_options
            .file_encodings
            .push(encoding_rule("*.ets", FileEncoding::Utf16Le));
        assert!(super::super::validate(&prefs).is_err());
        prefs.editor_options.file_encodings.pop();
        prefs.editor_options.file_encodings[1].encoding = FileEncoding::Utf8;
        assert!(super::super::validate(&prefs).is_err());
        text("encoding-validation-ok")
    }

    #[test]
    fn encoding_validation_checks_normalized_duplicate_targets() -> Result<(), String> {
        let mut app = Headless::start(nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<
            EncodingsValidationHarness,
        >()))
        .unwrap();
        app.wait_for("encoding-validation-ok")
    }

    #[component]
    fn MemorySettingsFixture() -> impl IntoElement {
        crate::projects::test_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::LanguageOption::En);
        store::edit_pref(|p| {
            p.developer_tools.memory.ide_xms_mb = 512;
            p.developer_tools.memory.ide_xmx_mb = 4096;
            p.developer_tools.memory.hvigor_xms_mb = 128;
            p.developer_tools.memory.hvigor_xmx_mb = 1536;
            p.developer_tools.memory.daemon_xms_mb = 128;
            p.developer_tools.memory.daemon_xmx_mb = 1536;
        });
        view()
            .size_full()
            .flex_col()
            .child(memory_settings_page())
            .child(text(|| {
                let m = store::draft_pref(|p| p.developer_tools.memory.clone());
                format!(
                    "IDE {} {} · Hvigor {} {} · Daemon {} {}",
                    m.ide_xms_mb,
                    m.ide_xmx_mb,
                    m.hvigor_xms_mb,
                    m.hvigor_xmx_mb,
                    m.daemon_xms_mb,
                    m.daemon_xmx_mb
                )
            }))
    }

    #[test]
    fn memory_settings_explains_unavailable_ide_heap_and_keeps_build_tool_limits_editable()
    -> Result<(), String> {
        let mut app = Headless::start(nsh_engine::EngineConfig {
            viewport: nsh_engine::Size::new(px(900.), px(1100.)),
            ..nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<MemorySettingsFixture>())
        })
        .expect("memory settings");
        app.wait_for("id:memory.hvigor_xms")?;
        app.wait_for("id:memory.ide_unavailable")?;
        app.wait_for(
            "The native desktop host does not use IDE -Xms/-Xmx heap flags, so IDE heap limits are not configurable here. Saved values are kept for compatibility.",
        )?;
        assert!(app.screen().layout("id:memory.ide_xms")?.is_none());
        assert!(app.screen().layout("id:memory.ide_xmx")?.is_none());
        assert!(app.screen().layout("id:memory.daemon_xmx")?.is_some());
        app.wait_for("IDE 512 4096 · Hvigor 128 1536 · Daemon 128 1536")?;

        app.clear("id:memory.hvigor_xmx")?;
        app.type_text("id:memory.hvigor_xmx", "3072")?;
        app.wait_for("IDE 512 4096 · Hvigor 128 3072 · Daemon 128 1536")?;
        Ok(())
    }

    #[test]
    fn memory_settings_disable_unsupported_initial_heaps_with_explanation() -> Result<(), String> {
        let mut app = Headless::start(nsh_engine::EngineConfig {
            viewport: nsh_engine::Size::new(px(900.), px(1100.)),
            ..nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<MemorySettingsFixture>())
        })
        .expect("memory settings");
        app.wait_for("id:memory.hvigor_xms")?;
        app.wait_for(
            "Initial heap is not supported by Hvigor or its daemon; these values are disabled and not passed to builds.",
        )?;
        app.wait_for(
            "Daemon heap changes take effect when Hvigor starts a new daemon; normal builds use the Hvigor heap.",
        )?;
        for disabled in ["id:memory.hvigor_xms", "id:memory.daemon_xms"] {
            assert!(
                app.screen()
                    .accessibility(Some(disabled))?
                    .unwrap()
                    .disabled
            );
        }
        for enabled in ["id:memory.hvigor_xmx", "id:memory.daemon_xmx"] {
            assert!(!app.screen().accessibility(Some(enabled))?.unwrap().disabled);
        }
        Ok(())
    }

    #[component]
    fn MemorySettingsWindowFixture() -> impl IntoElement {
        crate::projects::test_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::LanguageOption::En);
        crate::plugins::initialize();
        store::open_preferences();
        store::select_settings_page(SettingsPage::MemorySettings);
        view()
            .size_full()
            .flex_col()
            .child(
                text(|| {
                    format!(
                        "saved-memory {}",
                        store::editor_pref(|p| p.developer_tools.memory.hvigor_xmx_mb)
                    )
                })
                .test_id("memory.saved"),
            )
            .child(when(store::show_settings_modal, || {
                view()
                    .flex_1()
                    .min_h(px(0.))
                    .w_full()
                    .child(super::super::settings_window_content())
            }))
    }

    #[test]
    fn memory_settings_preserve_invalid_drafts_across_pages_and_apply_after_fix()
    -> Result<(), String> {
        let timeout = std::time::Duration::from_secs(2);
        let mut app = Headless::start(nsh_engine::EngineConfig {
            viewport: nsh_engine::Size::new(px(1120.), px(900.)),
            ..nsh_engine::EngineConfig::new(
                nsh_testing::windowed_root::<MemorySettingsWindowFixture>(),
            )
        })
        .expect("memory settings window");
        app.wait_for("id:memory.hvigor_xmx")?;
        app.wait_for("saved-memory 1536")?;
        assert_eq!(
            app.screen().input_text("id:memory.hvigor_xmx")?,
            Some("1536")
        );
        assert!(!app.screen().enabled("id:settings-apply")?);

        // Clearing keeps the raw empty draft and explains the missing value.
        app.clear("id:memory.hvigor_xmx")?;
        assert_eq!(app.screen().input_text("id:memory.hvigor_xmx")?, Some(""));
        app.wait_for("id:memory.hvigor_xmx.error")?;
        app.wait_for("Enter a heap size in MB.")?;
        assert!(app.screen().enabled("id:settings-apply")?);

        // Non-integer text is preserved verbatim, including after blur.
        app.type_text("id:memory.hvigor_xmx", "abc")?;
        assert_eq!(
            app.screen().input_text("id:memory.hvigor_xmx")?,
            Some("abc")
        );
        app.wait_for("Enter a whole number of MB.")?;
        app.press_key("tab")?;
        assert_eq!(
            app.screen().input_text("id:memory.hvigor_xmx")?,
            Some("abc")
        );
        app.wait_for("Enter a whole number of MB.")?;

        // Out-of-range values keep their raw text and report the allowed range.
        app.clear("id:memory.hvigor_xmx")?;
        app.type_text("id:memory.hvigor_xmx", "99999")?;
        app.wait_for("Enter a heap size between 16 and 65536 MB.")?;
        app.press("id:settings-apply")?;
        app.wait_for("text:/Heap sizes must be between 16 and 65536 MB/")?;
        assert!(app.screen().layout("id:settings-footer")?.is_some());
        assert_eq!(
            app.screen().input_text("id:memory.hvigor_xmx")?,
            Some("99999")
        );
        assert!(app.screen().layout("id:memory.hvigor_xmx.error")?.is_some());

        // Switching pages and returning preserves the raw error context.
        app.press("id:settings.appearance")?;
        app.wait_for("id:appearance.zoom")?;
        app.wait_for("text:/Heap sizes must be between 16 and 65536 MB/")?;
        app.wait_for("id:settings.memory_settings")?;
        app.press("id:settings.memory_settings")?;
        app.wait_for("id:memory.hvigor_xmx")?;
        assert_eq!(
            app.screen().input_text("id:memory.hvigor_xmx")?,
            Some("99999")
        );
        app.wait_for("id:memory.hvigor_xmx.error")?;
        app.wait_for("Enter a heap size between 16 and 65536 MB.")?;

        // Correcting the value clears the hint and lets Apply persist it.
        app.clear("id:memory.hvigor_xmx")?;
        app.type_text("id:memory.hvigor_xmx", "256")?;
        app.wait_for_gone("id:memory.hvigor_xmx.error", timeout)?;
        assert!(app.screen().layout("id:memory.hvigor_xmx.error")?.is_none());
        assert!(app.screen().enabled("id:settings-apply")?);
        app.press("id:settings-apply")?;
        app.wait_for("saved-memory 256")?;
        app.wait_for_gone("id:settings-footer-hint >> text:/Heap sizes/", timeout)?;
        assert_eq!(
            app.screen().input_text("id:memory.hvigor_xmx")?,
            Some("256")
        );
        assert!(!app.screen().enabled("id:settings-apply")?);
        assert!(app.screen().layout("id:memory.hvigor_xmx.error")?.is_none());
        Ok(())
    }

    #[component]
    fn MemoryValidationHarness() -> impl IntoElement {
        let mut prefs = open_deveco_core::IdePreferences::default();
        prefs.developer_tools.memory.ide_xms_mb = 0;
        prefs.developer_tools.memory.ide_xmx_mb = 0;
        assert!(super::super::validate(&prefs).is_ok());

        // Disabled initial-heap values are retained for compatibility and do
        // not block saving unrelated settings.
        prefs.developer_tools.memory.hvigor_xms_mb = 2048;
        prefs.developer_tools.memory.hvigor_xmx_mb = 1024;
        assert!(super::super::validate(&prefs).is_ok());

        prefs.developer_tools.memory.daemon_xmx_mb = 8;
        assert!(super::super::validate(&prefs).is_err());
        text("memory-validation-ok")
    }

    #[test]
    fn memory_validation_checks_applied_build_tool_limits() -> Result<(), String> {
        let mut app = Headless::start(nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<
            MemoryValidationHarness,
        >()))
        .unwrap();
        app.wait_for("memory-validation-ok")
    }

    fn init_file_types_fixture() {
        crate::projects::test_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        crate::plugins::initialize();
    }

    fn file_types_window() -> impl IntoElement {
        view()
            .size_full()
            .flex_col()
            .child(
                secondary_button("Reopen File Types", || {
                    store::select_settings_page(SettingsPage::FileTypes);
                })
                .test_id("file_types.reopen"),
            )
            .child(
                text(|| {
                    let rules = store::editor_pref(|p| p.editor_options.file_types.clone())
                        .into_iter()
                        .map(|rule| format!("{}={}", rule.extension, rule.language))
                        .collect::<Vec<_>>()
                        .join(",");
                    let resolved = store::plugin_language_id("entry/src/main/ets/pages/active.ets");
                    format!("saved-rules [{rules}] resolved {resolved}")
                })
                .test_id("file_types.saved"),
            )
            .child(
                text(|| {
                    let rules = store::draft_pref(|p| p.editor_options.file_types.clone())
                        .into_iter()
                        .map(|rule| format!("{}={}", rule.extension, rule.language))
                        .collect::<Vec<_>>()
                        .join(",");
                    let error = store::preference_error()
                        .map(|error| error.to_string())
                        .unwrap_or_default();
                    format!("draft-rules [{rules}] error [{error}]")
                })
                .test_id("file_types.draft"),
            )
            .child(when(store::show_settings_modal, || {
                view()
                    .flex_1()
                    .min_h(px(0.))
                    .w_full()
                    .child(super::super::settings_window_content())
            }))
    }

    #[component]
    fn FileTypesWindowFixture() -> impl IntoElement {
        init_file_types_fixture();
        store::open_preferences();
        store::select_settings_page(SettingsPage::FileTypes);
        file_types_window()
    }

    #[component]
    fn LegacyFileTypesWindowFixture() -> impl IntoElement {
        init_file_types_fixture();
        store::select_settings_page(SettingsPage::FileTypes);
        let legacy: open_deveco_core::IdePreferences = serde_json::from_str(
            r#"{"editor_options":{"file_types":[{"extension":"ets","language":""}]}}"#,
        )
        .unwrap();
        store::edit_pref(move |p| {
            p.editor_options.file_types = legacy.editor_options.file_types;
        });
        file_types_window()
    }

    #[component]
    fn EmptyLanguageFileTypesWindowFixture() -> impl IntoElement {
        init_file_types_fixture();
        store::select_settings_page(SettingsPage::FileTypes);
        store::edit_pref(|p| {
            p.editor_options.file_types = vec![FileTypeRule {
                extension: "ets".into(),
                language: String::new(),
            }];
        });
        file_types_window()
    }

    #[test]
    fn file_types_default_plain_text_saves_plaintext_and_applies_to_ets() -> Result<(), String> {
        let timeout = std::time::Duration::from_secs(2);
        let mut app = Headless::start(nsh_engine::EngineConfig {
            viewport: nsh_engine::Size::new(px(1120.), px(920.)),
            ..nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<FileTypesWindowFixture>())
        })
        .expect("file types settings window");
        app.wait_for("id:settings-footer")?;
        app.wait_for("saved-rules [] resolved arkts")?;

        app.press("id:file_types.add")?;
        app.wait_for("id:file_types.extension-0")?;
        app.wait_for("Plain Text")?;
        app.wait_for("draft-rules [=plaintext] error []")?;
        app.type_text("id:file_types.extension-0", "ets")?;
        assert_eq!(
            app.screen().input_text("id:file_types.extension-0")?,
            Some("ets")
        );
        app.wait_for("draft-rules [ets=plaintext] error []")?;

        app.press("id:settings-ok")?;
        app.wait_for_gone("id:settings-footer", timeout)?;
        app.wait_for("saved-rules [ets=plaintext] resolved plaintext")?;

        // Reopening shows the saved association instead of an empty language.
        app.press("id:file_types.reopen")?;
        app.wait_for("id:file_types.extension-0")?;
        assert_eq!(
            app.screen().input_text("id:file_types.extension-0")?,
            Some("ets")
        );
        app.wait_for("Plain Text")?;
        app.wait_for("draft-rules [ets=plaintext] error []")?;
        Ok(())
    }

    #[test]
    fn file_types_explicit_language_selection_persists_and_reopens() -> Result<(), String> {
        let timeout = std::time::Duration::from_secs(2);
        let mut app = Headless::start(nsh_engine::EngineConfig {
            viewport: nsh_engine::Size::new(px(1120.), px(920.)),
            ..nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<FileTypesWindowFixture>())
        })
        .expect("file types settings window");
        app.wait_for("id:file_types.add")?;
        app.press("id:file_types.add")?;
        app.wait_for("id:file_types.extension-0")?;
        app.type_text("id:file_types.extension-0", "ets")?;

        app.press("Plain Text")?;
        app.wait_for("Rust")?;
        app.press("Rust")?;
        app.wait_for("draft-rules [ets=rust] error []")?;
        app.wait_for_gone("Plain Text", timeout)?;

        app.press("id:settings-ok")?;
        app.wait_for_gone("id:settings-footer", timeout)?;
        app.wait_for("saved-rules [ets=rust] resolved rust")?;

        app.press("id:file_types.reopen")?;
        app.wait_for("id:file_types.extension-0")?;
        assert_eq!(
            app.screen().input_text("id:file_types.extension-0")?,
            Some("ets")
        );
        app.wait_for("Rust")?;
        app.wait_for("draft-rules [ets=rust] error []")?;

        // Explicitly choosing Plain Text persists the canonical name too.
        app.press("Rust")?;
        app.wait_for("Plain Text")?;
        app.press("Plain Text")?;
        app.wait_for("draft-rules [ets=plaintext] error []")?;
        app.wait_for_gone("Rust", timeout)?;
        app.press("id:settings-ok")?;
        app.wait_for_gone("id:settings-footer", timeout)?;
        app.wait_for("saved-rules [ets=plaintext] resolved plaintext")?;
        Ok(())
    }

    #[test]
    fn file_types_legacy_empty_language_loads_as_plaintext() -> Result<(), String> {
        let timeout = std::time::Duration::from_secs(2);
        let mut app = Headless::start(nsh_engine::EngineConfig {
            viewport: nsh_engine::Size::new(px(1120.), px(920.)),
            ..nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<
                LegacyFileTypesWindowFixture,
            >())
        })
        .expect("legacy file types settings window");
        app.wait_for("id:file_types.extension-0")?;
        assert_eq!(
            app.screen().input_text("id:file_types.extension-0")?,
            Some("ets")
        );
        app.wait_for("Plain Text")?;
        app.wait_for("draft-rules [ets=plaintext] error []")?;
        app.wait_for("saved-rules [] resolved arkts")?;

        app.press("id:settings-ok")?;
        app.wait_for_gone("id:settings-footer", timeout)?;
        app.wait_for("saved-rules [ets=plaintext] resolved plaintext")?;
        Ok(())
    }

    #[test]
    fn file_types_empty_language_is_blocked_until_selected() -> Result<(), String> {
        let timeout = std::time::Duration::from_secs(2);
        let mut app = Headless::start(nsh_engine::EngineConfig {
            viewport: nsh_engine::Size::new(px(1120.), px(920.)),
            ..nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<
                EmptyLanguageFileTypesWindowFixture,
            >())
        })
        .expect("invalid file types settings window");
        app.wait_for("id:file_types.extension-0")?;
        app.wait_for("draft-rules [ets=] error []")?;
        app.wait_for("saved-rules [] resolved arkts")?;

        app.press("id:settings-ok")?;
        app.wait_for("invalid input: Select a language for each file type association.")?;
        app.wait_for(
            "draft-rules [ets=] error [invalid input: Select a language for each file type association.]",
        )?;
        assert!(app.screen().layout("id:settings-footer")?.is_some());
        app.wait_for("saved-rules [] resolved arkts")?;

        // Choosing a language clears the error and allows saving.
        app.press("Plain Text")?;
        app.wait_for("Rust")?;
        app.press("Rust")?;
        app.wait_for("draft-rules [ets=rust] error []")?;
        app.press("id:settings-ok")?;
        app.wait_for_gone("id:settings-footer", timeout)?;
        app.wait_for("saved-rules [ets=rust] resolved rust")?;
        Ok(())
    }

    #[test]
    fn file_types_normalize_star_dot_leading_dot_and_whitespace() -> Result<(), String> {
        let timeout = std::time::Duration::from_secs(2);
        let mut app = Headless::start(nsh_engine::EngineConfig {
            viewport: nsh_engine::Size::new(px(1120.), px(920.)),
            ..nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<FileTypesWindowFixture>())
        })
        .expect("file types settings window");
        app.wait_for("id:settings-footer")?;
        app.wait_for("saved-rules [] resolved arkts")?;

        app.press("id:file_types.add")?;
        app.wait_for("id:file_types.extension-0")?;
        app.type_text("id:file_types.extension-0", "*.ets")?;
        assert_eq!(
            app.screen().input_text("id:file_types.extension-0")?,
            Some("ets")
        );
        app.wait_for_gone("id:file_types.error-0", timeout)?;
        app.wait_for("draft-rules [ets=plaintext] error []")?;
        app.press("Plain Text")?;
        app.wait_for("Rust")?;
        app.press("Rust")?;
        app.wait_for("draft-rules [ets=rust] error []")?;

        app.press("id:file_types.add")?;
        app.wait_for("id:file_types.extension-1")?;
        app.type_text("id:file_types.extension-1", ".mjs")?;
        assert_eq!(
            app.screen().input_text("id:file_types.extension-1")?,
            Some("mjs")
        );
        app.wait_for("draft-rules [ets=rust,mjs=plaintext] error []")?;

        app.press("id:file_types.add")?;
        app.wait_for("id:file_types.extension-2")?;
        app.type_text("id:file_types.extension-2", "  *.TS  ")?;
        assert_eq!(
            app.screen().input_text("id:file_types.extension-2")?,
            Some("ts")
        );
        app.wait_for("draft-rules [ets=rust,mjs=plaintext,ts=plaintext] error []")?;
        app.wait_for_gone("id:file_types.error-2", timeout)?;

        app.press("id:settings-ok")?;
        app.wait_for_gone("id:settings-footer", timeout)?;
        app.wait_for("saved-rules [ets=rust,mjs=plaintext,ts=plaintext] resolved rust")?;

        app.press("id:file_types.reopen")?;
        app.wait_for("id:file_types.extension-2")?;
        for (id, expected) in [
            ("file_types.extension-0", "ets"),
            ("file_types.extension-1", "mjs"),
            ("file_types.extension-2", "ts"),
        ] {
            assert_eq!(
                app.screen().input_text(&format!("id:{id}"))?,
                Some(expected),
                "{id}"
            );
        }
        app.wait_for("draft-rules [ets=rust,mjs=plaintext,ts=plaintext] error []")?;
        Ok(())
    }

    #[test]
    fn file_types_empty_association_discarded_on_apply_and_reopen() -> Result<(), String> {
        let timeout = std::time::Duration::from_secs(2);
        let mut app = Headless::start(nsh_engine::EngineConfig {
            viewport: nsh_engine::Size::new(px(1120.), px(920.)),
            ..nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<FileTypesWindowFixture>())
        })
        .expect("file types settings window");
        app.wait_for("id:settings-footer")?;
        app.wait_for("saved-rules [] resolved arkts")?;

        app.press("id:file_types.add")?;
        app.wait_for("id:file_types.extension-0")?;
        app.wait_for("draft-rules [=plaintext] error []")?;
        assert!(app.screen().layout("id:file_types.error-0")?.is_none());

        app.press("id:settings-apply")?;
        app.wait_for_gone("id:file_types.extension-0", timeout)?;
        app.wait_for("draft-rules [] error []")?;
        app.wait_for("saved-rules [] resolved arkts")?;

        app.press("id:settings-ok")?;
        app.wait_for_gone("id:settings-footer", timeout)?;
        app.press("id:file_types.reopen")?;
        app.wait_for("id:settings-footer")?;
        app.wait_for("saved-rules [] resolved arkts")?;
        assert!(app.screen().layout("id:file_types.extension-0")?.is_none());
        Ok(())
    }

    #[test]
    fn file_types_invalid_composite_pattern_is_flagged_and_blocks_apply() -> Result<(), String> {
        let timeout = std::time::Duration::from_secs(2);
        let mut app = Headless::start(nsh_engine::EngineConfig {
            viewport: nsh_engine::Size::new(px(1120.), px(920.)),
            ..nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<FileTypesWindowFixture>())
        })
        .expect("file types settings window");
        app.wait_for("id:settings-footer")?;
        app.wait_for("saved-rules [] resolved arkts")?;

        app.press("id:file_types.add")?;
        app.wait_for("id:file_types.extension-0")?;
        app.type_text("id:file_types.extension-0", "*.d.ts")?;
        assert_eq!(
            app.screen().input_text("id:file_types.extension-0")?,
            Some("d.ts")
        );
        app.wait_for("draft-rules [d.ts=plaintext] error []")?;
        app.wait_for("id:file_types.error-0")?;
        app.wait_for("id:file_types.error-0 >> text:/one extension/")?;
        app.press("Plain Text")?;
        app.wait_for("Rust")?;
        app.press("Rust")?;
        app.wait_for("draft-rules [d.ts=rust] error []")?;

        // Both Apply and OK stay blocked and persist nothing.
        app.press("id:settings-apply")?;
        app.wait_for("text:/invalid input: .*one extension/")?;
        assert!(app.screen().layout("id:settings-footer")?.is_some());
        assert!(app.screen().layout("id:file_types.row-0")?.is_some());
        app.wait_for("saved-rules [] resolved arkts")?;
        app.press("id:settings-ok")?;
        app.wait_for("text:/invalid input: .*one extension/")?;
        assert!(app.screen().layout("id:settings-footer")?.is_some());
        app.wait_for("saved-rules [] resolved arkts")?;

        // Correcting the pattern clears the inline error and saves canonical ets.
        app.clear("id:file_types.extension-0")?;
        app.type_text("id:file_types.extension-0", "*.ets")?;
        assert_eq!(
            app.screen().input_text("id:file_types.extension-0")?,
            Some("ets")
        );
        app.wait_for_gone("id:file_types.error-0", timeout)?;
        app.wait_for_gone("text:/invalid input: .*one extension/", timeout)?;
        app.press("id:settings-apply")?;
        app.wait_for("saved-rules [ets=rust] resolved rust")?;
        app.wait_for_gone("Unsaved settings changes", timeout)?;
        Ok(())
    }

    #[test]
    fn file_types_partial_association_blocks_and_focuses_extension() -> Result<(), String> {
        let timeout = std::time::Duration::from_secs(2);
        let mut app = Headless::start(nsh_engine::EngineConfig {
            viewport: nsh_engine::Size::new(px(1120.), px(920.)),
            ..nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<FileTypesWindowFixture>())
        })
        .expect("file types settings window");
        app.wait_for("id:settings-footer")?;
        app.wait_for("saved-rules [] resolved arkts")?;

        app.press("id:file_types.add")?;
        app.wait_for("id:file_types.extension-0")?;
        app.press("Plain Text")?;
        app.wait_for("Rust")?;
        app.press("Rust")?;
        app.wait_for("draft-rules [=rust] error []")?;
        app.wait_for("id:file_types.error-0")?;
        app.wait_for("id:file_types.error-0 >> text:/one extension/")?;

        app.press("id:settings-ok")?;
        app.wait_for("text:/invalid input: .*one extension/")?;
        assert!(app.screen().layout("id:settings-footer")?.is_some());
        app.wait_for("saved-rules [] resolved arkts")?;

        // The blocked extension field receives focus, so typing fills it.
        app.press_key("e")?;
        app.wait_for("draft-rules [e=rust] error []")?;
        assert_eq!(
            app.screen().input_text("id:file_types.extension-0")?,
            Some("e")
        );
        app.wait_for_gone("id:file_types.error-0", timeout)?;

        // Removing the partial row unblocks saving without persisting a blank.
        app.press("id:file_types.remove-0")?;
        app.wait_for_gone("id:file_types.extension-0", timeout)?;
        app.wait_for("draft-rules [] error []")?;
        app.press("id:settings-ok")?;
        app.wait_for_gone("id:settings-footer", timeout)?;
        app.press("id:file_types.reopen")?;
        app.wait_for("id:settings-footer")?;
        assert!(app.screen().layout("id:file_types.extension-0")?.is_none());
        Ok(())
    }

    fn encoding_order_text(rules: &[FileEncodingRule]) -> String {
        rules
            .iter()
            .map(|rule| rule.pattern.as_str())
            .collect::<Vec<_>>()
            .join(", ")
    }

    #[component]
    fn EncodingOrderWindowFixture() -> impl IntoElement {
        crate::projects::test_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::LanguageOption::En);
        crate::plugins::initialize();
        let mut prefs = open_deveco_core::IdePreferences::default();
        prefs.editor_options.file_encodings = vec![
            FileEncodingRule {
                pattern: "*.ets".into(),
                encoding: FileEncoding::Gbk,
            },
            FileEncodingRule {
                pattern: "*.log".into(),
                encoding: FileEncoding::Utf8Bom,
            },
            FileEncodingRule {
                pattern: "entry/Main.ets".into(),
                encoding: FileEncoding::Utf8,
            },
        ];
        store::seed_preferences_for_test(prefs);
        store::select_settings_page(SettingsPage::FileEncodings);
        view()
            .size_full()
            .flex_col()
            .child(
                view()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .p_2()
                    .child(
                        secondary_button("Reopen encodings", || {
                            store::select_settings_page(SettingsPage::FileEncodings);
                        })
                        .test_id("file_encodings.reopen"),
                    )
                    .child(
                        text(|| {
                            format!(
                                "Draft order: {}",
                                encoding_order_text(&store::draft_pref(|p| {
                                    p.editor_options.file_encodings.clone()
                                }))
                            )
                        })
                        .test_id("file_encodings.draft_order"),
                    )
                    .child(
                        text(|| {
                            format!(
                                "Applied order: {}",
                                encoding_order_text(&store::editor_pref(|p| {
                                    p.editor_options.file_encodings.clone()
                                }))
                            )
                        })
                        .test_id("file_encodings.applied_order"),
                    )
                    .child(
                        text(|| {
                            let rules = store::preferences().editor_options.file_encodings.clone();
                            let root = std::path::Path::new("/workspace");
                            let resolve = |path: &str| {
                                format!(
                                    "{:?}",
                                    crate::store::format::encoding_rule_for(
                                        &rules,
                                        root,
                                        std::path::Path::new(path)
                                    )
                                )
                            };
                            format!(
                                "Applied resolution: {} {} {}",
                                resolve("/workspace/entry/Main.ets"),
                                resolve("/workspace/entry/Other.ets"),
                                resolve("/workspace/debug.log"),
                            )
                        })
                        .test_id("file_encodings.applied_resolution"),
                    ),
            )
            .child(when(store::show_settings_modal, || {
                view()
                    .flex_1()
                    .min_h(px(0.))
                    .w_full()
                    .child(settings_window_content())
            }))
    }

    fn open_file_encodings_window() -> Headless {
        let mut config = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<
            EncodingOrderWindowFixture,
        >());
        config.environment.os = nsh_core::platform::Os::MacOs;
        config.viewport = nsh_engine::Size::new(px(1120.), px(900.));
        Headless::start(config).expect("file encodings settings window")
    }

    fn rule_row_tops(app: &Headless) -> Result<[f32; 3], String> {
        let mut tops = [0.0; 3];
        for (id, top) in tops.iter_mut().enumerate() {
            *top = app
                .screen()
                .layout(&format!("id:file_encodings.row-{id}"))?
                .ok_or_else(|| format!("missing file_encodings.row-{id}"))?
                .bounds
                .top()
                .0;
        }
        Ok(tops)
    }

    #[test]
    fn file_encoding_rules_reorder_with_keyboard_keep_focus_and_restore_on_cancel()
    -> Result<(), String> {
        let timeout = std::time::Duration::from_secs(2);
        let initial = "*.ets, *.log, entry/Main.ets";
        let mut app = open_file_encodings_window();
        app.wait_for("id:file_encodings.pattern-2")?;
        app.wait_for(&format!("Draft order: {initial}"))?;
        app.wait_for(&format!("Applied order: {initial}"))?;

        for (id, name, disabled) in [
            ("file_encodings.up-0", "Move Rule Up", true),
            ("file_encodings.down-0", "Move Rule Down", false),
            ("file_encodings.up-1", "Move Rule Up", false),
            ("file_encodings.down-2", "Move Rule Down", true),
        ] {
            let node = app
                .screen()
                .accessibility(Some(&format!("id:{id}")))?
                .ok_or_else(|| format!("missing move control {id}"))?;
            assert_eq!(node.role, Some(AccessibilityRole::Button), "{id}");
            assert_eq!(node.name, name, "{id}");
            assert_eq!(node.disabled, disabled, "{id}");
        }

        // Tab from the exception's pattern field to its move-up button and
        // activate it twice without moving focus: the first move keeps the
        // row in the middle and must retain focus on the same control.
        app.type_text("id:file_encodings.pattern-2", "")?;
        app.press_key("tab")?;
        app.press_key("tab")?;
        app.press_key("space")?;
        app.wait_for("Draft order: *.ets, entry/Main.ets, *.log")?;
        app.press_key("space")?;
        app.wait_for("Draft order: entry/Main.ets, *.ets, *.log")?;

        let tops = rule_row_tops(&app)?;
        assert!(
            tops[2] < tops[0] && tops[0] < tops[1],
            "rows should render in moved order: {tops:?}"
        );
        assert_eq!(
            app.screen().input_text("id:file_encodings.pattern-2")?,
            Some("entry/Main.ets")
        );
        assert!(
            app.screen()
                .accessibility(Some("id:file_encodings.up-2"))?
                .unwrap()
                .disabled
        );
        assert!(
            !app.screen()
                .accessibility(Some("id:file_encodings.down-2"))?
                .unwrap()
                .disabled
        );
        assert!(
            app.screen()
                .accessibility(Some("id:file_encodings.down-1"))?
                .unwrap()
                .disabled
        );

        // Cancel discards the reordered draft and reopening shows the applied order.
        app.press("id:settings-cancel")?;
        app.wait_for_gone("id:settings-footer", timeout)?;
        app.wait_for(&format!("Applied order: {initial}"))?;
        app.wait_for(&format!("Draft order: {initial}"))?;
        app.press("id:file_encodings.reopen")?;
        app.wait_for("id:file_encodings.pattern-2")?;
        app.wait_for(&format!("Draft order: {initial}"))?;
        let tops = rule_row_tops(&app)?;
        assert!(
            tops[0] < tops[1] && tops[1] < tops[2],
            "reopened rows should restore original order: {tops:?}"
        );
        Ok(())
    }

    #[test]
    fn file_encoding_rules_apply_reordered_exception_and_persist_after_reopen() -> Result<(), String>
    {
        let timeout = std::time::Duration::from_secs(2);
        let initial = "*.ets, *.log, entry/Main.ets";
        let moved = "entry/Main.ets, *.ets, *.log";
        let mut app = open_file_encodings_window();
        app.wait_for("id:file_encodings.pattern-2")?;
        app.wait_for(&format!("Applied order: {initial}"))?;
        app.wait_for("Applied resolution: Some(Gbk) Some(Gbk) Some(Utf8Bom)")?;

        // Move the exception above the generic *.ets rule with the keyboard.
        app.type_text("id:file_encodings.pattern-2", "")?;
        app.press_key("tab")?;
        app.press_key("tab")?;
        app.press_key("space")?;
        app.press_key("space")?;
        app.wait_for(&format!("Draft order: {moved}"))?;
        // Reordering only changes the draft before Apply.
        app.wait_for("Applied order: *.ets, *.log, entry/Main.ets")?;
        app.wait_for("Applied resolution: Some(Gbk) Some(Gbk) Some(Utf8Bom)")?;
        assert!(app.screen().enabled("id:settings-apply")?);

        app.press("id:settings-apply")?;
        app.wait_for(&format!("Applied order: {moved}"))?;
        app.wait_for("Applied resolution: Some(Utf8) Some(Gbk) Some(Utf8Bom)")?;
        app.wait_for_gone("Unsaved settings changes", timeout)?;

        app.press("id:settings-cancel")?;
        app.wait_for_gone("id:settings-footer", timeout)?;
        app.press("id:file_encodings.reopen")?;
        app.wait_for("id:file_encodings.pattern-2")?;
        app.wait_for(&format!("Draft order: {moved}"))?;
        app.wait_for(&format!("Applied order: {moved}"))?;
        app.wait_for("Applied resolution: Some(Utf8) Some(Gbk) Some(Utf8Bom)")?;
        let tops = rule_row_tops(&app)?;
        assert!(
            tops[0] < tops[1] && tops[1] < tops[2],
            "reopened rows should retain the applied order: {tops:?}"
        );
        assert_eq!(
            app.screen().input_text("id:file_encodings.pattern-0")?,
            Some("entry/Main.ets")
        );
        Ok(())
    }

    fn seed_file_type_preferences(rules: Vec<FileTypeRule>) {
        let mut prefs = open_deveco_core::IdePreferences::default();
        prefs.editor_options.file_types = rules;
        store::seed_preferences_for_test(prefs);
    }

    #[component]
    fn RustFileTypesWindowFixture() -> impl IntoElement {
        init_file_types_fixture();
        seed_file_type_preferences(vec![FileTypeRule {
            extension: "ets".into(),
            language: "rust".into(),
        }]);
        store::select_settings_page(SettingsPage::FileTypes);
        file_types_window()
    }

    #[test]
    fn file_types_duplicate_conflict_blocks_save_and_replace_applies_css() -> Result<(), String> {
        let timeout = std::time::Duration::from_secs(2);
        let mut app = Headless::start(nsh_engine::EngineConfig {
            viewport: nsh_engine::Size::new(px(1120.), px(920.)),
            ..nsh_engine::EngineConfig::new(
                nsh_testing::windowed_root::<RustFileTypesWindowFixture>(),
            )
        })
        .expect("file types conflict settings window");
        app.wait_for("id:file_types.extension-0")?;
        app.wait_for("saved-rules [ets=rust] resolved rust")?;
        app.wait_for("draft-rules [ets=rust] error []")?;

        // Adding a normalized duplicate immediately flags the conflicting row.
        app.press("id:file_types.add")?;
        app.wait_for("id:file_types.extension-1")?;
        app.type_text("id:file_types.extension-1", " .ETS ")?;
        assert_eq!(
            app.screen().input_text("id:file_types.extension-1")?,
            Some("ets")
        );
        app.wait_for("draft-rules [ets=rust,ets=plaintext] error []")?;
        app.press("Plain Text")?;
        app.wait_for("role:menuitem[CSS]")?;
        app.press("role:menuitem[CSS]")?;
        app.wait_for_gone("role:menuitem[CSS]", timeout)?;
        app.wait_for("draft-rules [ets=rust,ets=css] error []")?;
        app.wait_for("id:file_types.error-1")?;
        app.wait_for("id:file_types.error-1 >> text:/already mapped to Rust/")?;
        assert!(app.screen().layout("id:file_types.error-0")?.is_none());

        // OK and Apply both stay blocked and nothing is persisted.
        app.press("id:settings-ok")?;
        app.wait_for("text:/invalid input: .*already mapped to Rust/")?;
        assert!(app.screen().layout("id:settings-footer")?.is_some());
        assert!(app.screen().layout("id:file_types.row-1")?.is_some());
        app.wait_for("saved-rules [ets=rust] resolved rust")?;
        app.press("id:settings-apply")?;
        app.wait_for("text:/invalid input: .*already mapped to Rust/")?;
        assert!(app.screen().layout("id:settings-footer")?.is_some());
        app.wait_for("saved-rules [ets=rust] resolved rust")?;

        // Replacing the earlier mapping resolves the conflict to the new language.
        app.press("id:file_types.replace-1")?;
        app.wait_for_gone("id:file_types.row-1", timeout)?;
        app.wait_for_gone("id:file_types.error-1", timeout)?;
        app.wait_for("draft-rules [ets=css] error []")?;
        app.wait_for_gone("text:/invalid input: .*already mapped to Rust/", timeout)?;
        assert!(app.screen().layout("id:file_types.error-0")?.is_none());

        // Apply saves without closing the dialog; OK then closes it.
        app.press("id:settings-apply")?;
        app.wait_for("saved-rules [ets=css] resolved css")?;
        assert!(app.screen().layout("id:settings-footer")?.is_some());
        app.press("id:settings-ok")?;
        app.wait_for_gone("id:settings-footer", timeout)?;
        app.wait_for("saved-rules [ets=css] resolved css")?;

        // Reopening shows the single normalized association.
        app.press("id:file_types.reopen")?;
        app.wait_for("id:file_types.extension-0")?;
        assert_eq!(
            app.screen().input_text("id:file_types.extension-0")?,
            Some("ets")
        );
        assert!(app.screen().layout("id:file_types.row-1")?.is_none());
        app.wait_for("draft-rules [ets=css] error []")?;
        app.wait_for("CSS")?;
        Ok(())
    }

    #[test]
    fn file_types_duplicate_conflict_edit_and_cancel_discard_draft() -> Result<(), String> {
        let timeout = std::time::Duration::from_secs(2);
        let mut app = Headless::start(nsh_engine::EngineConfig {
            viewport: nsh_engine::Size::new(px(1120.), px(920.)),
            ..nsh_engine::EngineConfig::new(
                nsh_testing::windowed_root::<RustFileTypesWindowFixture>(),
            )
        })
        .expect("file types conflict settings window");
        app.wait_for("id:file_types.extension-0")?;
        app.wait_for("saved-rules [ets=rust] resolved rust")?;

        app.press("id:file_types.add")?;
        app.wait_for("id:file_types.extension-1")?;
        app.type_text("id:file_types.extension-1", " .ETS ")?;
        app.press("Plain Text")?;
        app.wait_for("role:menuitem[CSS]")?;
        app.press("role:menuitem[CSS]")?;
        app.wait_for_gone("role:menuitem[CSS]", timeout)?;
        app.wait_for("draft-rules [ets=rust,ets=css] error []")?;
        app.wait_for("id:file_types.error-1")?;
        app.wait_for("id:file_types.error-1 >> text:/already mapped to Rust/")?;

        // Editing the duplicate to a different extension clears only that row.
        app.clear("id:file_types.extension-1")?;
        app.type_text("id:file_types.extension-1", "ts")?;
        app.wait_for("draft-rules [ets=rust,ts=css] error []")?;
        app.wait_for_gone("id:file_types.error-1", timeout)?;
        assert!(app.screen().layout("id:file_types.error-0")?.is_none());

        // Restoring the duplicate brings the warning back; Cancel discards it.
        app.clear("id:file_types.extension-1")?;
        app.type_text("id:file_types.extension-1", ".ETS")?;
        app.wait_for("draft-rules [ets=rust,ets=css] error []")?;
        app.wait_for("id:file_types.error-1")?;
        app.press("id:settings-cancel")?;
        app.wait_for_gone("id:settings-footer", timeout)?;
        app.wait_for("saved-rules [ets=rust] resolved rust")?;
        app.wait_for("draft-rules [ets=rust] error []")?;
        app.press("id:file_types.reopen")?;
        app.wait_for("id:file_types.extension-0")?;
        assert!(app.screen().layout("id:file_types.row-1")?.is_none());
        assert!(app.screen().layout("id:file_types.error-0")?.is_none());
        app.wait_for("Rust")?;
        Ok(())
    }

    #[test]
    fn file_types_same_language_duplicates_are_consistent_and_save() -> Result<(), String> {
        let timeout = std::time::Duration::from_secs(2);
        let mut app = Headless::start(nsh_engine::EngineConfig {
            viewport: nsh_engine::Size::new(px(1120.), px(920.)),
            ..nsh_engine::EngineConfig::new(
                nsh_testing::windowed_root::<RustFileTypesWindowFixture>(),
            )
        })
        .expect("file types duplicate settings window");
        app.wait_for("id:file_types.extension-0")?;
        app.wait_for("saved-rules [ets=rust] resolved rust")?;

        app.press("id:file_types.add")?;
        app.wait_for("id:file_types.extension-1")?;
        app.type_text("id:file_types.extension-1", "ETS")?;
        app.wait_for("id:file_types.error-1")?;
        app.press("Plain Text")?;
        app.wait_for("role:menuitem[Rust]")?;
        app.press("role:menuitem[Rust]")?;
        app.wait_for_gone("role:menuitem[Rust]", timeout)?;
        app.wait_for("draft-rules [ets=rust,ets=rust] error []")?;
        app.wait_for_gone("id:file_types.error-1", timeout)?;

        // Identical normalized extension and language are redundant but consistent.
        app.press("id:settings-ok")?;
        app.wait_for_gone("id:settings-footer", timeout)?;
        app.wait_for("saved-rules [ets=rust,ets=rust] resolved rust")?;
        app.press("id:file_types.reopen")?;
        app.wait_for("id:file_types.extension-1")?;
        assert!(app.screen().layout("id:file_types.error-1")?.is_none());
        app.wait_for("draft-rules [ets=rust,ets=rust] error []")?;
        Ok(())
    }
}
