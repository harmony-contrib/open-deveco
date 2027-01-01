//! Editor options share the settings draft. Mounted editors only read committed values.
use super::*;
use crate::controls::{
    button, config_menu_with_state, config_menu_with_test_id, lucide_icon, menu_action,
    option_checkbox, option_checkbox_with_state,
};
use crate::editor::CodeViewTypography;
use crate::modals::dialogs::form_row;
use open_deveco_core::LanguageId;
use open_deveco_core::model::{
    AfterClose, CloseButtonPosition, CodeStyles, LanguageStyle, TabInsertion, TabPolicy,
    TabPosition, TabsLayout, TrailingComma, WrapStrategy,
};

pub(super) fn labels(page: SettingsPage) -> &'static [&'static str] {
    use SettingsPage::*;
    match page {
        EditorGeneral => &[
            "editor_options.lines",
            "editor_options.active",
            "editor_options.guides",
            "editor_options.whitespace",
            "editor_options.rulers",
            "editor_options.ruler_column",
            "editor_options.scroll_beyond",
            "editor_options.sticky_lines",
            "editor_options.sticky_max",
        ],
        AutoImport => &[
            "editor_options.auto",
            "editor_options.arkts",
            "editor_options.typescript",
        ],
        Folding => &[
            "editor_options.fold",
            "editor_options.fold_default",
            "editor_options.header",
            "editor_options.imports",
            "editor_options.comments",
            "editor_options.methods",
            "editor_options.regions",
        ],
        SmartKeys => &[
            "editor_options.brackets",
            "editor_options.quotes",
            "editor_options.surround",
            "editor_options.tab_out",
            "editor_options.indent",
            "editor_options.close_comment",
            "editor_options.stub",
        ],
        EditorTabs => &[
            "editor_options.layout",
            "editor_options.scroll",
            "editor_options.squeeze",
            "editor_options.rows",
            "editor_options.tab_position",
            "editor_options.tab_top",
            "editor_options.tab_left",
            "editor_options.tab_right",
            "editor_options.tab_bottom",
            "editor_options.tab_none",
            "editor_options.tab_bar_hidden",
            "editor_options.close_button_position",
            "editor_options.close_left",
            "editor_options.close_right",
            "editor_options.close_none",
            "editor_options.mark_modified",
            "editor_options.pinned_separate_row",
            "editor_options.small_font",
            "editor_options.icons",
            "editor_options.extensions",
            "editor_options.parent",
            "editor_options.full_path",
            "editor_options.sort",
            "editor_options.tab_insertion",
            "editor_options.insertion_end",
            "editor_options.insertion_next_to_current",
            "editor_options.preview",
            "editor_options.limit",
            "editor_options.policy",
            "editor_options.active_tab",
            "editor_options.unchanged",
            "editor_options.unused",
            "editor_options.left",
            "editor_options.right",
            "editor_options.recent",
        ],
        CodeStyle => &[
            "editor_options.arkts",
            "editor_options.typescript",
            "editor_options.json5",
            "editor_options.cpp",
            "editor_options.xml",
            "editor_options.css",
            "prefs.tab",
            "editor_options.indent_size",
            "prefs.spaces",
            "editor_options.keep_indents_on_empty_lines",
            "prefs.wrap",
            "editor_options.indents",
            "editor_options.width",
            "editor_options.punctuation",
            "editor_options.semicolons",
            "editor_options.single",
            "editor_options.spacing",
            "editor_options.spaces",
            "editor_options.spaces_before_parentheses",
            "editor_options.space_before_declaration_parentheses",
            "editor_options.space_before_call_parentheses",
            "editor_options.space_before_control_parentheses",
            "editor_options.spaces_around_operators",
            "editor_options.space_around_operators",
            "editor_options.spaces_before_left_brace",
            "editor_options.space_before_left_brace",
            "editor_options.comma",
            "editor_options.brace",
            "editor_options.import_sort",
            "editor_options.imports",
            "editor_options.blank_lines",
            "editor_options.blank_in_code",
            "editor_options.blank_after_imports",
            "editor_options.blank_around_class",
            "editor_options.blank_around_field",
            "editor_options.blank_around_method",
            "editor_options.blank_around_function",
            "editor_options.blank_around_field_interface",
            "editor_options.blank_around_method_interface",
            "editor_options.blank_around_field_struct",
            "editor_options.blank_around_method_struct",
            "editor_options.invalid_blank_lines",
            "editor_options.wrapping",
            "editor_options.arrays",
            "editor_options.array_new_line_after_bracket",
            "editor_options.array_closing_bracket_new_line",
            "editor_options.array_align_multiline",
            "editor_options.objects",
            "editor_options.variable_declarations",
            "editor_options.es6_import_export",
            "editor_options.union_intersection_types",
            "editor_options.union_align",
            "editor_options.wrap_do_not",
            "editor_options.wrap_if_necessary",
            "editor_options.wrap_chop_down",
            "editor_options.wrap_always",
            "editorconfig.enabled",
            "editorconfig.hint",
            "editor_options.detect_indent",
            "settings.code_style_preview",
        ],
        _ => &[],
    }
}

pub(super) fn validate(options: &open_deveco_core::EditorOptions) -> Result<(), String> {
    if !(1..=1000).contains(&options.editor_tabs.limit) {
        return Err(nsh_core::t!("editor_options.invalid_limit"));
    }
    if !(1..=10).contains(&options.sticky_lines.max_lines) {
        return Err(nsh_core::t!("editor_options.invalid_sticky"));
    }
    if !(20..=320).contains(&options.general.ruler_column) {
        return Err(nsh_core::t!("editor_options.invalid_ruler"));
    }
    let styles = [
        options.code_style.arkts,
        options.code_style.typescript,
        options.code_style.json5,
        options.code_style.cpp,
        options.code_style.xml,
        options.code_style.css,
    ];
    if styles
        .into_iter()
        .flatten()
        .any(|style| !style.blank_line_rules().valid())
    {
        return Err(nsh_core::t!("editor_options.invalid_blank_lines"));
    }
    Ok(())
}

fn limit_field() -> View {
    let invalid = || store::draft_pref(|p| validate(&p.editor_options).is_err());
    view()
        .w_full()
        .flex_col()
        .gap_1()
        .child(form_row(
            "editor_options.limit",
            text_field()
                .test_id("editor_options.limit")
                .w(px(96.))
                .value(|| {
                    store::draft_pref(|p| {
                        let n = p.editor_options.editor_tabs.limit;
                        if n == 0 { String::new() } else { n.to_string() }
                    })
                })
                .on_change(|input: &str| {
                    store::edit_pref(|p| {
                        p.editor_options.editor_tabs.limit = input.trim().parse().unwrap_or(0)
                    })
                })
                .style_when(invalid, |s| s.border_color(|| theme().destructive)),
        ))
        .child(when(invalid, || {
            text(tr("editor_options.invalid_limit"))
                .text_color(|| theme().destructive)
                .whitespace_normal()
        }))
}

fn number(
    key: &'static str,
    values: &[u16],
    get: impl Fn() -> u16 + Copy + 'static,
    set: impl Fn(u16) + Copy + 'static,
) -> View {
    form_row(
        key,
        config_menu_with_test_id(
            Lucide::Settings,
            move || get().to_string().into(),
            || px(160.),
            Some(key),
            values
                .iter()
                .copied()
                .map(|n| menu_action(n.to_string(), move || set(n)).into_element())
                .collect(),
        ),
    )
}

fn blank_number(
    key: &'static str,
    test_id: &'static str,
    get: impl Fn() -> u8 + Copy + 'static,
    set: impl Fn(u8) + Copy + 'static,
) -> View {
    form_row(
        key,
        config_menu_with_test_id(
            Lucide::Settings,
            move || get().to_string().into(),
            || px(160.),
            Some(test_id),
            (0..=open_deveco_core::MAX_BLANK_LINES)
                .map(|n| menu_action(n.to_string(), move || set(n)).into_element())
                .collect(),
        ),
    )
}

fn choice<T: Copy + Eq + 'static, const N: usize>(
    key: &'static str,
    values: [(T, &'static str); N],
    get: impl Fn() -> T + Copy + 'static,
    set: impl Fn(T) + Copy + 'static,
) -> View {
    choice_with_id(key, Some(key), values, get, set)
}

fn choice_with_id<T: Copy + Eq + 'static, const N: usize>(
    key: &'static str,
    test_id: Option<&'static str>,
    values: [(T, &'static str); N],
    get: impl Fn() -> T + Copy + 'static,
    set: impl Fn(T) + Copy + 'static,
) -> View {
    choice_with_state(key, test_id, || false, values, get, set)
}

fn choice_with_state<T: Copy + Eq + 'static, const N: usize>(
    key: &'static str,
    test_id: Option<&'static str>,
    disabled: impl Fn() -> bool + Copy + 'static,
    values: [(T, &'static str); N],
    get: impl Fn() -> T + Copy + 'static,
    set: impl Fn(T) + Copy + 'static,
) -> View {
    form_row(
        key,
        config_menu_with_state(
            Lucide::Settings,
            move || {
                let selected = get();
                tr(values
                    .iter()
                    .find(|v| v.0 == selected)
                    .expect("exhaustive choices")
                    .1)()
            },
            || px(290.),
            test_id,
            disabled,
            values
                .into_iter()
                .map(|(value, label)| menu_action(tr(label), move || set(value)).into_element())
                .collect(),
        ),
    )
}

fn heading(key: &'static str) -> impl IntoElement {
    text(tr(key))
        .text_size(px(13.))
        .font_weight(FontWeight::MEDIUM)
        .text_color(|| theme().foreground)
}

fn spacing_group(
    id: &'static str,
    label_key: &'static str,
    open: Signal<bool>,
    body: impl Fn() -> View + 'static,
) -> View {
    view()
        .w_full()
        .flex_col()
        .rounded(px(4.))
        .border_1()
        .border_color(|| theme().border)
        .child(
            button()
                .test_id(id)
                .w_full()
                .h(px(30.))
                .px_2()
                .flex_row()
                .items_center()
                .gap_2()
                .accessibility_label(crate::controls::disclosure_label(tr(label_key)))
                .expanded(move || Some(open.get()))
                .on_press(move || open.update(|value| *value = !*value))
                .child(lucide_icon(
                    move || {
                        if open.get() {
                            Lucide::ChevronDown
                        } else {
                            Lucide::ChevronRight
                        }
                    },
                    13.,
                    || color(theme().muted_foreground),
                ))
                .child(
                    text(tr(label_key))
                        .text_size(px(13.))
                        .text_color(|| theme().foreground),
                ),
        )
        .child(when(
            move || open.get(),
            move || {
                view()
                    .w_full()
                    .flex_col()
                    .gap_2()
                    .px_5()
                    .py_2()
                    .child(body())
            },
        ))
}

pub(super) fn page(page: SettingsPage) -> AnyElement {
    use SettingsPage::*;
    macro_rules! check {
        ($key:literal,$group:ident.$field:ident) => {
            option_checkbox(
                concat!("editor_options.", $key),
                || store::draft_pref(|p| p.editor_options.$group.$field),
                |value| store::edit_pref(|p| p.editor_options.$group.$field = value),
            )
        };
    }
    macro_rules! check_id {
        ($key:literal,$group:ident.$field:ident) => {
            option_checkbox(
                concat!("editor_options.", $key),
                || store::draft_pref(|p| p.editor_options.$group.$field),
                |value| store::edit_pref(|p| p.editor_options.$group.$field = value),
            )
            .test_id(concat!("editor_options.", $key))
        };
    }
    macro_rules! tab_appearance {
        ($key:literal,$field:ident) => {
            option_checkbox_with_state(
                concat!("editor_options.", $key),
                || !store::draft_pref(|p| p.editor_options.editor_tabs.appearance_enabled()),
                || store::draft_pref(|p| p.editor_options.editor_tabs.$field),
                |value| {
                    store::edit_pref(|p| {
                        let tabs = &mut p.editor_options.editor_tabs;
                        if tabs.appearance_enabled() {
                            tabs.$field = value;
                        }
                    })
                },
            )
            .test_id(concat!("editor_options.", $key))
        };
    }
    let body = view().w_full().min_w(px(0.)).flex_col().gap_3();
    match page {
        EditorGeneral => body
            .child(check!("lines", general.line_numbers))
            .child(check!("active", general.active_line))
            .child(check!("guides", general.indent_guides))
            .child(check!("whitespace", general.whitespaces))
            .child(check!("rulers", general.rulers))
            .child(when(
                || store::draft_pref(|p| p.editor_options.general.rulers),
                || {
                    number(
                        "editor_options.ruler_column",
                        &[60, 80, 100, 120, 140, 160],
                        || store::draft_pref(|p| p.editor_options.general.ruler_column),
                        |v| store::edit_pref(|p| p.editor_options.general.ruler_column = v),
                    )
                },
            ))
            .child(check!("scroll_beyond", general.scroll_beyond_last_line))
            .child(check!("sticky_lines", sticky_lines.enabled))
            .child(when(
                || store::draft_pref(|p| p.editor_options.sticky_lines.enabled),
                || {
                    number(
                        "editor_options.sticky_max",
                        &[1, 2, 3, 4, 5, 6, 7, 8, 9, 10],
                        || {
                            store::draft_pref(|p| {
                                u16::from(p.editor_options.sticky_lines.max_lines)
                            })
                        },
                        |v| store::edit_pref(|p| p.editor_options.sticky_lines.max_lines = v as u8),
                    )
                },
            )),
        AutoImport => body
            .child(heading("editor_options.auto"))
            .child(check!("arkts", auto_import.arkts))
            .child(check!("typescript", auto_import.typescript)),
        Folding => body.child(check!("fold", folding.enabled)).child(when(
            || store::draft_pref(|p| p.editor_options.folding.enabled),
            || {
                view()
                    .w_full()
                    .flex_col()
                    .gap_3()
                    .child(heading("editor_options.fold_default"))
                    .child(check!("header", folding.file_header))
                    .child(check!("imports", folding.imports))
                    .child(check!("comments", folding.comments))
                    .child(check!("methods", folding.methods))
                    .child(check!("regions", folding.regions))
            },
        )),
        SmartKeys => body
            .child(check!("brackets", smart_keys.paired_brackets))
            .child(check!("quotes", smart_keys.paired_quotes))
            .child(check!("surround", smart_keys.surround_selection))
            .child(check!("tab_out", smart_keys.tab_out))
            .child(check!("indent", smart_keys.smart_indent))
            .child(check!("close_comment", smart_keys.close_comment))
            .child(check!("stub", smart_keys.documentation_stub)),
        EditorTabs => body
            .child(choice_with_state(
                "editor_options.layout",
                Some("editor_options.layout"),
                || !store::draft_pref(|p| p.editor_options.editor_tabs.layout_enabled()),
                [
                    (TabsLayout::Scroll, "editor_options.scroll"),
                    (TabsLayout::Squeeze, "editor_options.squeeze"),
                    (TabsLayout::MultipleRows, "editor_options.rows"),
                ],
                || store::draft_pref(|p| p.editor_options.editor_tabs.effective_layout()),
                |v| {
                    store::edit_pref(|p| {
                        let tabs = &mut p.editor_options.editor_tabs;
                        if tabs.layout_enabled() {
                            tabs.layout = v;
                        }
                    })
                },
            ))
            .child(choice_with_id(
                "editor_options.tab_position",
                Some("editor_options.tab_position"),
                [
                    (TabPosition::Top, "editor_options.tab_top"),
                    (TabPosition::Left, "editor_options.tab_left"),
                    (TabPosition::Right, "editor_options.tab_right"),
                    (TabPosition::Bottom, "editor_options.tab_bottom"),
                    (TabPosition::None, "editor_options.tab_none"),
                ],
                || store::draft_pref(|p| p.editor_options.editor_tabs.position),
                |v| store::edit_pref(|p| p.editor_options.editor_tabs.position = v),
            ))
            .child(choice_with_state(
                "editor_options.close_button_position",
                Some("editor_options.close_button_position"),
                || !store::draft_pref(|p| p.editor_options.editor_tabs.appearance_enabled()),
                [
                    (CloseButtonPosition::Left, "editor_options.close_left"),
                    (CloseButtonPosition::Right, "editor_options.close_right"),
                    (CloseButtonPosition::None, "editor_options.close_none"),
                ],
                || store::draft_pref(|p| p.editor_options.editor_tabs.close_button_position),
                |v| {
                    store::edit_pref(|p| {
                        let tabs = &mut p.editor_options.editor_tabs;
                        if tabs.appearance_enabled() {
                            tabs.close_button_position = v;
                        }
                    })
                },
            ))
            .child(tab_appearance!("mark_modified", mark_modified))
            .child(
                option_checkbox_with_state(
                    "editor_options.pinned_separate_row",
                    || {
                        !store::draft_pref(|p| {
                            p.editor_options.editor_tabs.position.is_horizontal()
                        })
                    },
                    || store::draft_pref(|p| p.editor_options.editor_tabs.pinned_separate_row),
                    |value| {
                        store::edit_pref(|p| {
                            let tabs = &mut p.editor_options.editor_tabs;
                            if tabs.position.is_horizontal() {
                                tabs.pinned_separate_row = value;
                            }
                        })
                    },
                )
                .test_id("editor_options.pinned_separate_row"),
            )
            .child(when(
                || store::draft_pref(|p| p.editor_options.editor_tabs.position.is_hidden()),
                || {
                    text(tr("editor_options.tab_bar_hidden"))
                        .test_id("editor_options.tab_bar_hidden")
                        .text_size(px(12.))
                        .text_color(|| theme().muted_foreground)
                        .whitespace_normal()
                },
            ))
            .child(tab_appearance!("small_font", small_font))
            .child(tab_appearance!("icons", icons))
            .child(tab_appearance!("extensions", extensions))
            .child(tab_appearance!("parent", parent_on_duplicate))
            .child(tab_appearance!("full_path", full_path))
            .child(check_id!("sort", editor_tabs.alphabetical))
            .child(choice_with_id(
                "editor_options.tab_insertion",
                Some("editor_options.tab_insertion"),
                [
                    (TabInsertion::End, "editor_options.insertion_end"),
                    (
                        TabInsertion::NextToCurrent,
                        "editor_options.insertion_next_to_current",
                    ),
                ],
                || store::draft_pref(|p| p.editor_options.editor_tabs.insertion),
                |v| {
                    store::edit_pref(|p| p.editor_options.editor_tabs.insertion = v);
                },
            ))
            .child(check_id!("preview", editor_tabs.preview))
            .child(limit_field())
            .child(choice_with_id(
                "editor_options.policy",
                Some("editor_options.policy"),
                [
                    (TabPolicy::Unchanged, "editor_options.unchanged"),
                    (TabPolicy::Unused, "editor_options.unused"),
                ],
                || store::draft_pref(|p| p.editor_options.editor_tabs.policy),
                |v| store::edit_pref(|p| p.editor_options.editor_tabs.policy = v),
            ))
            .child(choice_with_id(
                "editor_options.active_tab",
                Some("editor_options.active_tab"),
                [
                    (AfterClose::Left, "editor_options.left"),
                    (AfterClose::Right, "editor_options.right"),
                    (AfterClose::Recent, "editor_options.recent"),
                ],
                || store::draft_pref(|p| p.editor_options.editor_tabs.after_close),
                |v| store::edit_pref(|p| p.editor_options.editor_tabs.after_close = v),
            )),
        CodeStyle => body.child(style_page()),
        _ => unreachable!("expected editor settings"),
    }
    .into_element()
}

fn profile(language: LanguageId) -> LanguageStyle {
    store::draft_pref(|p| {
        p.editor_options
            .code_style
            .get(language)
            .unwrap_or(LanguageStyle {
                tab_width: p.tab_width,
                indent_width: p.tab_width,
                spaces: p.spaces,
                ..Default::default()
            })
    })
}
fn slot(styles: &mut CodeStyles, language: LanguageId) -> &mut Option<LanguageStyle> {
    match language {
        LanguageId::ArkTs => &mut styles.arkts,
        LanguageId::TypeScript => &mut styles.typescript,
        LanguageId::Json5 => &mut styles.json5,
        LanguageId::Cpp => &mut styles.cpp,
        LanguageId::Hml => &mut styles.xml,
        LanguageId::Css => &mut styles.css,
        _ => unreachable!("unsupported language"),
    }
}
fn update(language: LanguageId, f: impl FnOnce(&mut LanguageStyle)) {
    let mut draft = profile(language);
    f(&mut draft);
    store::edit_pref(|p| *slot(&mut p.editor_options.code_style, language) = Some(draft))
}
fn supports_import_sort(language: LanguageId) -> bool {
    matches!(language, LanguageId::ArkTs | LanguageId::TypeScript)
}
fn supports_blank_lines(language: LanguageId) -> bool {
    matches!(language, LanguageId::ArkTs | LanguageId::TypeScript)
}

fn supports_wrapping(language: LanguageId) -> bool {
    matches!(language, LanguageId::ArkTs | LanguageId::TypeScript)
}

fn strategy_choice(
    key: &'static str,
    test_id: &'static str,
    get: impl Fn() -> WrapStrategy + Copy + 'static,
    set: impl Fn(WrapStrategy) + Copy + 'static,
) -> View {
    choice_with_id(
        key,
        Some(test_id),
        [
            (WrapStrategy::DoNotWrap, "editor_options.wrap_do_not"),
            (
                WrapStrategy::WrapIfNecessary,
                "editor_options.wrap_if_necessary",
            ),
            (
                WrapStrategy::ChopDownIfLong,
                "editor_options.wrap_chop_down",
            ),
            (WrapStrategy::WrapAlways, "editor_options.wrap_always"),
        ],
        get,
        set,
    )
}

fn wrapping_options(selected: fn() -> LanguageId) -> View {
    let style = move || profile(selected());
    view()
        .w_full()
        .flex_col()
        .gap_3()
        .child(heading("editor_options.wrapping"))
        .child(
            view()
                .w_full()
                .flex_col()
                .gap_1()
                .child(strategy_choice(
                    "editor_options.arrays",
                    "code_style.arrays",
                    move || style().array_wrapping.strategy,
                    move |value| update(selected(), |s| s.array_wrapping.strategy = value),
                ))
                .child(option_checkbox(
                    "editor_options.array_new_line_after_bracket",
                    move || style().array_wrapping.new_line_after_open_bracket,
                    move |value| {
                        update(selected(), |s| {
                            s.array_wrapping.new_line_after_open_bracket = value
                        })
                    },
                ))
                .child(option_checkbox(
                    "editor_options.array_closing_bracket_new_line",
                    move || style().array_wrapping.closing_bracket_on_new_line,
                    move |value| {
                        update(selected(), |s| {
                            s.array_wrapping.closing_bracket_on_new_line = value
                        })
                    },
                ))
                .child(option_checkbox(
                    "editor_options.array_align_multiline",
                    move || style().array_wrapping.align_when_multiline,
                    move |value| {
                        update(selected(), |s| {
                            s.array_wrapping.align_when_multiline = value
                        })
                    },
                )),
        )
        .child(
            view()
                .w_full()
                .flex_col()
                .gap_1()
                .child(strategy_choice(
                    "editor_options.objects",
                    "code_style.objects",
                    move || style().object_wrapping.strategy,
                    move |value| update(selected(), |s| s.object_wrapping.strategy = value),
                ))
                .child(strategy_choice(
                    "editor_options.variable_declarations",
                    "code_style.variables",
                    move || style().variable_wrapping.strategy,
                    move |value| update(selected(), |s| s.variable_wrapping.strategy = value),
                ))
                .child(strategy_choice(
                    "editor_options.es6_import_export",
                    "code_style.imports",
                    move || style().import_wrapping.strategy,
                    move |value| update(selected(), |s| s.import_wrapping.strategy = value),
                ))
                .child(strategy_choice(
                    "editor_options.union_intersection_types",
                    "code_style.union",
                    move || style().union_wrapping.strategy,
                    move |value| update(selected(), |s| s.union_wrapping.strategy = value),
                ))
                .child(option_checkbox(
                    "editor_options.union_align",
                    move || style().union_wrapping.align_when_multiline,
                    move |value| {
                        update(selected(), |s| {
                            s.union_wrapping.align_when_multiline = value
                        })
                    },
                )),
        )
}

fn style_page() -> View {
    use LanguageId::*;
    let selected = store::code_style_language;
    let style = move || profile(selected());
    let before_parentheses_open = signal(true);
    let around_operators_open = signal(true);
    let before_left_brace_open = signal(true);
    macro_rules! toggle {
        ($key:literal,$field:ident) => {
            option_checkbox(
                $key,
                move || style().$field,
                move |value| update(selected(), |s| s.$field = value),
            )
        };
    }
    let mut tabs = view().w_full().flex_row().flex_wrap().gap_1();
    for (id, label) in [
        (ArkTs, "editor_options.arkts"),
        (TypeScript, "editor_options.typescript"),
        (Cpp, "editor_options.cpp"),
        (Json5, "editor_options.json5"),
        (Hml, "editor_options.xml"),
        (Css, "editor_options.css"),
    ] {
        tabs = tabs.child(
            secondary_button(tr(label), move || store::set_code_style_language(id))
                .selected(move || selected() == id)
                .bg(move || {
                    if selected() == id {
                        theme().accent
                    } else {
                        theme().background
                    }
                }),
        );
    }
    let options = view()
        .min_w(px(238.))
        .flex_1()
        .flex_col()
        .gap_3()
        .child(heading("editor_options.indents"))
        .child(number(
            "prefs.tab",
            &[1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16],
            move || style().tab_width.into(),
            move |n| update(selected(), |s| s.tab_width = n as u8),
        ))
        .child(number(
            "editor_options.indent_size",
            &[1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16],
            move || style().indent_width.into(),
            move |n| update(selected(), |s| s.indent_width = n as u8),
        ))
        .child(toggle!("prefs.spaces", spaces))
        .child(toggle!(
            "editor_options.keep_indents_on_empty_lines",
            keep_indents_on_empty_lines
        ))
        .child(option_checkbox(
            "prefs.wrap",
            || store::draft_pref(|p| p.wrap),
            |v| store::edit_pref(|p| p.wrap = v),
        ))
        .child(number(
            "editor_options.width",
            &[40, 60, 72, 80, 88, 100, 120, 140, 160, 200, 240, 320],
            move || style().line_width,
            move |n| update(selected(), |s| s.line_width = n),
        ))
        .child(when(
            move || matches!(selected(), Cpp | Css),
            move || toggle!("editor_options.brace", brace_next_line),
        ))
        .child(when(
            move || matches!(selected(), ArkTs | TypeScript | Json5),
            move || {
                view()
                    .w_full()
                    .flex_col()
                    .gap_3()
                    .child(heading("editor_options.punctuation"))
                    .child(when(
                        move || selected() != Json5,
                        move || toggle!("editor_options.semicolons", semicolons),
                    ))
                    .child(toggle!("editor_options.single", single_quotes))
                    .child(when(
                        move || selected() != ArkTs,
                        move || toggle!("editor_options.spacing", bracket_spacing),
                    ))
                    .child(choice(
                        "editor_options.comma",
                        [
                            (TrailingComma::Keep, "editor_options.keep"),
                            (TrailingComma::Remove, "editor_options.remove"),
                            (TrailingComma::Multiline, "editor_options.multiline"),
                        ],
                        move || style().trailing_comma,
                        move |v| update(selected(), |s| s.trailing_comma = v),
                    ))
            },
        ))
        .child(when(
            move || selected() == ArkTs,
            move || {
                view()
                    .w_full()
                    .flex_col()
                    .gap_2()
                    .child(heading("editor_options.spaces"))
                    .child(spacing_group(
                        "code_style.spaces_before_parentheses",
                        "editor_options.spaces_before_parentheses",
                        before_parentheses_open,
                        move || {
                            view()
                                .w_full()
                                .flex_col()
                                .gap_2()
                                .child(toggle!(
                                    "editor_options.space_before_declaration_parentheses",
                                    space_before_declaration_parentheses
                                ))
                                .child(toggle!(
                                    "editor_options.space_before_call_parentheses",
                                    space_before_call_parentheses
                                ))
                                .child(toggle!(
                                    "editor_options.space_before_control_parentheses",
                                    space_before_control_parentheses
                                ))
                        },
                    ))
                    .child(spacing_group(
                        "code_style.spaces_around_operators",
                        "editor_options.spaces_around_operators",
                        around_operators_open,
                        move || {
                            view().w_full().flex_col().gap_2().child(toggle!(
                                "editor_options.space_around_operators",
                                space_around_operators
                            ))
                        },
                    ))
                    .child(spacing_group(
                        "code_style.spaces_before_left_brace",
                        "editor_options.spaces_before_left_brace",
                        before_left_brace_open,
                        move || {
                            view().w_full().flex_col().gap_2().child(toggle!(
                                "editor_options.space_before_left_brace",
                                space_before_left_brace
                            ))
                        },
                    ))
                    .child(toggle!("editor_options.spacing", bracket_spacing))
            },
        ))
        .child(when(
            move || supports_import_sort(selected()),
            move || {
                view()
                    .w_full()
                    .flex_col()
                    .gap_3()
                    .child(heading("editor_options.imports"))
                    .child(toggle!("editor_options.import_sort", import_sort))
            },
        ))
        .child(when(
            move || supports_blank_lines(selected()),
            move || {
                view()
                    .w_full()
                    .flex_col()
                    .gap_3()
                    .child(heading("editor_options.blank_lines"))
                    .child(blank_number(
                        "editor_options.blank_in_code",
                        "blank_lines.in_code",
                        move || style().keep_blank_lines_in_code,
                        move |n| update(selected(), |s| s.keep_blank_lines_in_code = n),
                    ))
                    .child(blank_number(
                        "editor_options.blank_after_imports",
                        "blank_lines.after_imports",
                        move || style().blank_lines_after_imports,
                        move |n| update(selected(), |s| s.blank_lines_after_imports = n),
                    ))
                    .child(blank_number(
                        "editor_options.blank_around_class",
                        "blank_lines.around_class",
                        move || style().blank_lines_around_class,
                        move |n| update(selected(), |s| s.blank_lines_around_class = n),
                    ))
                    .child(blank_number(
                        "editor_options.blank_around_field",
                        "blank_lines.around_field",
                        move || style().blank_lines_around_field,
                        move |n| update(selected(), |s| s.blank_lines_around_field = n),
                    ))
                    .child(blank_number(
                        "editor_options.blank_around_method",
                        "blank_lines.around_method",
                        move || style().blank_lines_around_method,
                        move |n| update(selected(), |s| s.blank_lines_around_method = n),
                    ))
                    .child(blank_number(
                        "editor_options.blank_around_function",
                        "blank_lines.around_function",
                        move || style().blank_lines_around_function,
                        move |n| update(selected(), |s| s.blank_lines_around_function = n),
                    ))
                    .child(blank_number(
                        "editor_options.blank_around_field_interface",
                        "blank_lines.around_field_interface",
                        move || style().blank_lines_around_field_in_interface,
                        move |n| {
                            update(selected(), |s| s.blank_lines_around_field_in_interface = n)
                        },
                    ))
                    .child(blank_number(
                        "editor_options.blank_around_method_interface",
                        "blank_lines.around_method_interface",
                        move || style().blank_lines_around_method_in_interface,
                        move |n| {
                            update(selected(), |s| s.blank_lines_around_method_in_interface = n)
                        },
                    ))
                    .child(when(
                        move || selected() == ArkTs,
                        move || {
                            view()
                                .w_full()
                                .flex_col()
                                .gap_3()
                                .child(blank_number(
                                    "editor_options.blank_around_field_struct",
                                    "blank_lines.around_field_struct",
                                    move || style().blank_lines_around_field_in_struct,
                                    move |n| {
                                        update(selected(), |s| {
                                            s.blank_lines_around_field_in_struct = n
                                        })
                                    },
                                ))
                                .child(blank_number(
                                    "editor_options.blank_around_method_struct",
                                    "blank_lines.around_method_struct",
                                    move || style().blank_lines_around_method_in_struct,
                                    move |n| {
                                        update(selected(), |s| {
                                            s.blank_lines_around_method_in_struct = n
                                        })
                                    },
                                ))
                        },
                    ))
            },
        ))
        .child(secondary_button(tr("editor_options.inherit"), move || {
            store::edit_pref(|p| *slot(&mut p.editor_options.code_style, selected()) = None)
        }))
        .child(when(
            move || supports_wrapping(selected()),
            move || wrapping_options(selected),
        ));
    let preview = view()
        .min_w(px(238.))
        .flex_1()
        .flex_col()
        .gap_2()
        .child(heading("settings.code_style_preview"))
        .child(
            nsh_base::editor()
                .test_id("code-style-preview")
                .w_full()
                .h(px(300.))
                .read_only(true)
                .show_whitespaces(true)
                .tab_size(move || Some(style().tab_width.into()))
                .soft_wrap(|| store::draft_pref(|p| p.wrap))
                .fixed_code_typography(13., 20.)
                .language(move || {
                    Some(
                        match selected() {
                            ArkTs => "arkts",
                            TypeScript => "typescript",
                            Json5 => "json5",
                            Css => "css",
                            Hml => "hml",
                            _ => "cpp",
                        }
                        .into(),
                    )
                })
                .value(move || Some(example(selected(), style()).into())),
        );
    let editorconfig = view()
        .w_full()
        .flex_col()
        .gap_1()
        .pt_2()
        .border_t_1()
        .border_color(|| theme().border)
        .test_id("editorconfig.section")
        .child(view().test_id("editorconfig.toggle").child(option_checkbox(
            "editorconfig.enabled",
            || store::draft_pref(|p| p.editor_options.editorconfig),
            |value| store::edit_pref(|p| p.editor_options.editorconfig = value),
        )))
        .child(
            text(tr("editorconfig.hint"))
                .text_size(px(12.))
                .text_color(|| theme().muted_foreground)
                .whitespace_normal(),
        );
    let detection = view()
        .w_full()
        .flex_col()
        .gap_1()
        .pt_2()
        .border_t_1()
        .border_color(|| theme().border)
        .test_id("indent-detection.section")
        .child(
            view()
                .test_id("indent-detection.toggle")
                .child(option_checkbox(
                    "editor_options.detect_indent",
                    || store::draft_pref(|p| p.editor_options.detect_indent),
                    |value| store::edit_pref(|p| p.editor_options.detect_indent = value),
                )),
        );
    view()
        .w_full()
        .flex_col()
        .gap_3()
        .child(tabs)
        .child(
            view()
                .w_full()
                .flex_row()
                .flex_wrap()
                .gap_4()
                .child(options)
                .child(preview),
        )
        .child(detection)
        .child(editorconfig)
}

// Keep the example local. Changing a draft must never invoke the project's
// formatter or execute an external language tool.
fn legacy_script_example(language: LanguageId, s: LanguageStyle) -> String {
    let indent = if s.spaces {
        " ".repeat(s.indent_width as usize)
    } else {
        "\t".to_string()
    };
    let q = if s.single_quotes { "'" } else { "\"" };
    let semi = if s.semicolons { ";" } else { "" };
    let gap = if s.bracket_spacing { " " } else { "" };
    let decl_gap = if s.space_before_declaration_parentheses {
        " "
    } else {
        ""
    };
    let call_gap = if s.space_before_call_parentheses {
        " "
    } else {
        ""
    };
    let control_gap = if s.space_before_control_parentheses {
        " "
    } else {
        ""
    };
    let op_gap = if s.space_around_operators { " " } else { "" };
    let brace_gap = if s.space_before_left_brace { " " } else { "" };
    let comma = if s.trailing_comma == TrailingComma::Remove {
        ""
    } else {
        ","
    };
    let width = s.line_width as usize;
    let blank = if s.keep_indents_on_empty_lines {
        format!("{indent}\n")
    } else {
        String::new()
    };
    match language {
        LanguageId::Css => {
            let sep = if s.brace_next_line { "\n" } else { " " };
            return format!(
                ".card{sep}{{\n{blank}{indent}color: {q}HarmonyOS{q}{semi}\n{indent}padding: 8px{semi}\n}}"
            );
        }
        LanguageId::Hml => {
            return format!(
                "<resources>\n{blank}{indent}<string name={q}app_name{q}>{q}OpenHarmony{q}</string>\n{indent}<color name={q}primary{q}>{q}#1759c1{q}</color>\n</resources>"
            );
        }
        _ => {}
    }
    let value = format!("{{{gap}name: {q}HarmonyOS{q}{gap}}}");
    if language == LanguageId::Cpp {
        let sep = if s.brace_next_line { "\n" } else { " " };
        let param = if width < 60 {
            format!("\n{indent}{indent}int minimum, int maximum")
        } else {
            "int minimum, int maximum".to_owned()
        };
        return format!(
            "int clampValue(int value, {param}){sep}{{\n{blank}{indent}return std::clamp(value, minimum, maximum);\n}}"
        );
    }
    let second = format!("{{{gap}name: {q}OpenHarmony{q}{gap}}}");
    let row = if width < 65 {
        format!("{value},\n{indent}{indent}{second}")
    } else {
        format!("{value}, {second}")
    };
    if language == LanguageId::Json5 {
        return format!(
            "{{\n{blank}{indent}devices: [\n{indent}{indent}{row}{comma}\n{indent}]{comma}\n}}"
        );
    }
    let mut imports = Vec::new();
    if supports_import_sort(language) {
        let mut entries = [
            (
                "./zeta",
                format!("import {{{gap}zeta{gap}}} from {q}./zeta{q}{semi}"),
            ),
            (
                "./alpha",
                format!("import {{{gap}alpha{gap}}} from {q}./alpha{q}{semi}"),
            ),
        ];
        if s.import_sort {
            entries.sort_by_key(|(module, _)| *module);
        }
        imports.extend(entries.into_iter().map(|(_, line)| line));
    }
    let extra = if s.keep_indents_on_empty_lines {
        format!("{indent}{indent}\n").repeat(4)
    } else {
        "\n".repeat(4)
    };
    let mut source = String::new();
    if !imports.is_empty() {
        source.push_str(&imports.join("\n"));
        source.push('\n');
    }
    if language == LanguageId::ArkTs {
        source.push_str("abstract class Devices {\n");
        source.push_str(&format!("{indent}value: number = 1{semi}\n"));
        source.push_str(&format!("{indent}name: string = {q}HarmonyOS{q}{semi}\n"));
        source.push_str(&format!(
            "{indent}devices(): string {{\n{blank}{indent}{indent}const first = 1{semi}\n{extra}{indent}{indent}return this.name{semi}\n{indent}}}\n"
        ));
        source.push_str("}\n");
        source.push_str("interface Device {\n");
        source.push_str(&format!("{indent}name: string{semi}\n"));
        source.push_str(&format!("{indent}label(): string{semi}\n"));
        source.push_str(&format!("{indent}label2(): string{semi}\n"));
        source.push_str("}\n");
        source.push_str("@Component\n");
        source.push_str(&format!("struct DeviceItem{brace_gap}{{\n"));
        source.push_str(&format!(
            "{indent}@State name: string = {q}HarmonyOS{q}{semi}\n"
        ));
        source.push_str(&format!("{indent}@State count: number = 0{semi}\n"));
        source.push_str(&format!(
            "{indent}build{decl_gap}(){brace_gap}{{\n{indent}{indent}Text{call_gap}(this.name){semi}\n{indent}}}\n"
        ));
        source.push_str("}\n");
        source.push_str(&format!("struct Preview{brace_gap}{{\n"));
        source.push_str(&format!(
            "{indent}build{decl_gap}(){brace_gap}{{\n{indent}{indent}Column{call_gap}(){brace_gap}{{\n{indent}{indent}{indent}Text{call_gap}({q}HarmonyOS{q})\n{indent}{indent}}}\n{indent}}}\n"
        ));
        source.push_str("}\n");
        source.push_str(&format!(
            "function devices{decl_gap}(count: number){brace_gap}{{\n{indent}let item{op_gap}={op_gap}{value}{semi}\n{indent}let total{op_gap}={op_gap}count{op_gap}+{op_gap}1{semi}\n{indent}if{control_gap}(total{op_gap}>{op_gap}0){brace_gap}{{\n{indent}{indent}devices{call_gap}(total){semi}\n{indent}}}\n{indent}return [\n{indent}{indent}{row}{comma}\n{indent}]{semi}\n}}\n"
        ));
    } else {
        source.push_str("abstract class Devices {\n");
        source.push_str(&format!("{indent}value: number = 1{semi}\n"));
        source.push_str(&format!("{indent}name: string = {q}HarmonyOS{q}{semi}\n"));
        source.push_str(&format!(
            "{indent}devices(): string {{\n{blank}{indent}{indent}const first = 1{semi}\n{extra}{indent}{indent}return this.name{semi}\n{indent}}}\n"
        ));
        source.push_str("}\n");
        source.push_str("interface Device {\n");
        source.push_str(&format!("{indent}name: string{semi}\n"));
        source.push_str(&format!("{indent}label(): string{semi}\n"));
        source.push_str(&format!("{indent}label2(): string{semi}\n"));
        source.push_str("}\n");
        source.push_str(&format!(
            "function devices() {{\n{blank}{indent}return [\n{indent}{indent}{row}{comma}\n{indent}]{semi}\n}}"
        ));
    }
    let normalized = open_deveco_core::normalize_blank_lines(&source, &s.blank_line_rules());
    normalized.trim_end_matches('\n').to_owned()
}

fn example(language: LanguageId, s: LanguageStyle) -> String {
    if matches!(language, LanguageId::ArkTs | LanguageId::TypeScript) {
        let legacy = legacy_script_example(language, s);
        let wrapping = open_deveco_core::model::code_style_preview(language, s);
        let combined = format!("{legacy}\n\n{wrapping}");
        let normalized = open_deveco_core::normalize_blank_lines(&combined, &s.blank_line_rules());
        normalized.trim_end_matches('\n').to_owned()
    } else {
        open_deveco_core::model::code_style_preview(language, s)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nsh_testing::Headless;

    fn spacing_flags(s: LanguageStyle) -> String {
        format!(
            "{}{}{}{}{}",
            s.space_before_declaration_parentheses as u8,
            s.space_before_call_parentheses as u8,
            s.space_before_control_parentheses as u8,
            s.space_around_operators as u8,
            s.space_before_left_brace as u8,
        )
    }

    #[component]
    fn EditorOptionsFixture() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::LanguageOption::En);
        crate::plugins::initialize();
        store::seed_plugin_editor();
        store::select_settings_page(SettingsPage::EditorGeneral);
        let active = computed(store::settings_page);
        let mut nav = view().w_full().flex_row();
        for (label, p) in [
            ("General options", SettingsPage::EditorGeneral),
            ("Imports page", SettingsPage::AutoImport),
            ("Folding page", SettingsPage::Folding),
            ("Smart keys page", SettingsPage::SmartKeys),
            ("Tabs page", SettingsPage::EditorTabs),
            ("Styles page", SettingsPage::CodeStyle),
        ] {
            nav = nav.child(secondary_button(label, move || {
                store::select_settings_page(p)
            }));
        }
        view()
            .size_full()
            .flex_col()
            .child(nav)
            .child(
                view()
                    .flex_row()
                    .flex_wrap()
                    .child(secondary_button(
                        "Apply edits",
                        store::apply_toolchain_draft,
                    ))
                    .child(secondary_button(
                        "Discard edits",
                        store::close_settings_modal,
                    ))
                    .child(text(|| {
                        if store::settings_changed() {
                            "Unsaved"
                        } else {
                            "Saved"
                        }
                    }))
                    .child(text(|| {
                        store::editor_pref(|prefs| {
                            let e = &prefs.editor_options;
                            format!(
                                "flags {}{}{}{}{}",
                                e.general.line_numbers as u8,
                                e.auto_import.arkts as u8,
                                e.folding.methods as u8,
                                e.smart_keys.paired_quotes as u8,
                                e.editor_tabs.icons as u8
                            )
                        })
                    }))
                    .child(text(|| {
                        store::draft_pref(|prefs| {
                            let s = prefs.editor_options.code_style;
                            format!(
                                "profiles {}{}",
                                s.arkts.is_some() as u8,
                                s.typescript.is_some() as u8
                            )
                        })
                    }))
                    .child(text(|| {
                        store::draft_pref(|prefs| {
                            let e = &prefs.editor_options;
                            format!(
                                "layout {}{}{}{}",
                                e.general.rulers as u8,
                                e.general.scroll_beyond_last_line as u8,
                                e.sticky_lines.enabled as u8,
                                e.sticky_lines.max_lines
                            )
                        })
                    }))
                    .child(text(|| {
                        let style = store::editor_pref(|prefs| {
                            prefs.editor_options.code_style.get(LanguageId::ArkTs)
                        });
                        format!("spacing saved {}", spacing_flags(style.unwrap_or_default()))
                    }))
                    .child(text(|| {
                        let style = store::draft_pref(|prefs| {
                            prefs.editor_options.code_style.get(LanguageId::ArkTs)
                        });
                        format!("spacing draft {}", spacing_flags(style.unwrap_or_default()))
                    }))
                    .child(text(|| {
                        let tabs = store::editor_pref(|prefs| prefs.editor_options.editor_tabs);
                        format!("tabs saved {:?} {:?}", tabs.position, tabs.layout)
                    }))
                    .child(text(|| {
                        let tabs = store::draft_pref(|prefs| prefs.editor_options.editor_tabs);
                        format!("tabs draft {:?} {:?}", tabs.position, tabs.layout)
                    }))
                    .child(text(|| {
                        let tabs = store::editor_pref(|prefs| prefs.editor_options.editor_tabs);
                        format!("tabs insertion saved {:?}", tabs.insertion)
                    }))
                    .child(text(|| {
                        let tabs = store::draft_pref(|prefs| prefs.editor_options.editor_tabs);
                        format!("tabs insertion draft {:?}", tabs.insertion)
                    }))
                    .child(text(|| {
                        let tabs = store::editor_pref(|prefs| prefs.editor_options.editor_tabs);
                        format!(
                            "tabs appearance saved {}{}{}{}{}{}",
                            tabs.icons as u8,
                            tabs.extensions as u8,
                            tabs.parent_on_duplicate as u8,
                            tabs.full_path as u8,
                            tabs.alphabetical as u8,
                            tabs.preview as u8
                        )
                    }))
                    .child(text(|| {
                        let tabs = store::draft_pref(|prefs| prefs.editor_options.editor_tabs);
                        format!(
                            "tabs appearance draft {}{}{}{}{}{}",
                            tabs.icons as u8,
                            tabs.extensions as u8,
                            tabs.parent_on_duplicate as u8,
                            tabs.full_path as u8,
                            tabs.alphabetical as u8,
                            tabs.preview as u8
                        )
                    }))
                    .child(text(|| {
                        let tabs = store::editor_pref(|prefs| prefs.editor_options.editor_tabs);
                        format!(
                            "tabs closing saved {:?} {:?} {}",
                            tabs.policy, tabs.after_close, tabs.limit
                        )
                    }))
                    .child(text(|| {
                        let tabs = store::draft_pref(|prefs| prefs.editor_options.editor_tabs);
                        format!(
                            "tabs closing draft {:?} {:?} {}",
                            tabs.policy, tabs.after_close, tabs.limit
                        )
                    }))
                    .child(text(|| {
                        let tabs = store::editor_pref(|prefs| prefs.editor_options.editor_tabs);
                        format!("close saved {:?}", tabs.close_button_position)
                    }))
                    .child(text(|| {
                        let tabs = store::draft_pref(|prefs| prefs.editor_options.editor_tabs);
                        format!("close draft {:?}", tabs.close_button_position)
                    }))
                    .child(text(|| {
                        format!(
                            "mark saved {}",
                            store::editor_pref(|prefs| prefs
                                .editor_options
                                .editor_tabs
                                .mark_modified) as u8
                        )
                    }))
                    .child(text(|| {
                        format!(
                            "mark draft {}",
                            store::draft_pref(|prefs| prefs
                                .editor_options
                                .editor_tabs
                                .mark_modified) as u8
                        )
                    }))
                    .child(text(|| {
                        format!(
                            "pinned row {}{}",
                            store::editor_pref(|prefs| {
                                prefs.editor_options.editor_tabs.pinned_separate_row as u8
                            }),
                            store::draft_pref(|prefs| {
                                prefs.editor_options.editor_tabs.pinned_separate_row as u8
                            })
                        )
                    }))
                    .child(text(|| {
                        format!(
                            "small font {}{}",
                            store::editor_pref(|prefs| {
                                prefs.editor_options.editor_tabs.small_font as u8
                            }),
                            store::draft_pref(|prefs| {
                                prefs.editor_options.editor_tabs.small_font as u8
                            })
                        )
                    })),
            )
            .child(when(store::show_settings_modal, move || {
                dynamic(move || {
                    let selected = active.get();
                    untracked(move || page(selected))
                })
            }))
    }

    #[test]
    fn editor_pages_share_a_transaction_but_keep_language_profiles_independent()
    -> Result<(), String> {
        let mut ui = Headless::start(nsh_engine::EngineConfig {
            viewport: nsh_engine::Size::new(px(1080.), px(1080.)),
            ..nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<EditorOptionsFixture>())
        })
        .expect("editor options");
        ui.wait_for("Show line numbers")?;
        ui.wait_for("layout 0115")?;
        ui.press("Show print margin (ruler)")?;
        ui.wait_for("layout 1115")?;
        ui.press("Show sticky lines")?;
        ui.wait_for("layout 1105")?;
        ui.press("Show line numbers")?;
        ui.wait_for("Unsaved")?;
        ui.press("Imports page")?;
        ui.press("ArkTS")?;
        ui.press("Folding page")?;
        ui.press("Method bodies")?;
        ui.press("Smart keys page")?;
        ui.press("Insert pair quote")?;
        ui.press("Tabs page")?;
        ui.press("Show file icon")?;
        ui.type_text("id:editor_options.limit", "1001")?;
        ui.wait_for("Enter a tab limit between 1 and 1000.")?;
        ui.press("Apply edits")?;
        ui.wait_for("flags 10011")?;
        ui.type_text("id:editor_options.limit", "17")?;
        ui.press("Apply edits")?;
        ui.wait_for("flags 01100")?;
        ui.wait_for("Saved")?;
        ui.press("Styles page")?;
        ui.wait_for("id:code-style-preview")?;
        ui.press("Use single quotes")?;
        ui.wait_for("profiles 10")?;
        ui.press("TypeScript")?;
        ui.press("Use semicolon to terminate statements")?;
        ui.wait_for("profiles 11")?;
        ui.press("Reset language settings")?;
        ui.wait_for("profiles 10")?;
        ui.press("Discard edits")?;
        ui.press("Styles page")?;
        ui.wait_for("profiles 00")?;
        ui.wait_for("flags 01100")
    }

    fn tabs_settings_app() -> Result<Headless, String> {
        let mut ui = Headless::start(nsh_engine::EngineConfig {
            viewport: nsh_engine::Size::new(px(1080.), px(1800.)),
            ..nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<EditorOptionsFixture>())
        })
        .expect("editor options");
        ui.wait_for("Show line numbers")?;
        ui.press("Tabs page")?;
        ui.wait_for("tabs saved Top Scroll")?;
        Ok(ui)
    }

    fn choose_tabs_menu(ui: &mut Headless, control: &str, option: &str) -> Result<(), String> {
        ui.press(&format!("id:{control}"))?;
        ui.press(&format!("role:menuitem[{option}]"))
    }

    #[test]
    fn vertical_tab_positions_disable_horizontal_layout_and_restore_it() -> Result<(), String> {
        let mut ui = tabs_settings_app()?;
        assert!(ui.screen().enabled("id:editor_options.layout")?);
        assert!(ui.screen().enabled("id:editor_options.tab_position")?);
        choose_tabs_menu(&mut ui, "editor_options.layout", "Multiple rows")?;
        ui.wait_for("tabs draft Top MultipleRows")?;
        assert!(ui.screen().enabled("id:editor_options.layout")?);

        for position in ["Left", "Right"] {
            choose_tabs_menu(&mut ui, "editor_options.tab_position", position)?;
            ui.wait_for(&format!("tabs draft {position} MultipleRows"))?;
            assert!(
                !ui.screen().enabled("id:editor_options.layout")?,
                "{position} tab strip must disable horizontal layout choices"
            );
            assert!(ui.screen().enabled("id:editor_options.tab_position")?);
            // The disabled control reports the effective vertical layout while
            // the stored horizontal choice remains available for restoration.
            ui.wait_for("Scroll tabs panel")?;
        }

        for position in ["Top", "Bottom"] {
            choose_tabs_menu(&mut ui, "editor_options.tab_position", position)?;
            ui.wait_for(&format!("tabs draft {position} MultipleRows"))?;
            assert!(
                ui.screen().enabled("id:editor_options.layout")?,
                "{position} tab strip must re-enable layout choices"
            );
            ui.wait_for("Multiple rows")?;
        }
        Ok(())
    }

    #[test]
    fn pinned_row_option_is_disabled_for_vertical_and_hidden_tab_positions() -> Result<(), String> {
        let checked = |ui: &Headless| -> Result<bool, String> {
            Ok(ui
                .screen()
                .accessibility_state("id:editor_options.pinned_separate_row")?
                .checked
                == Some(nsh_core::Checked::True))
        };
        let mut ui = tabs_settings_app()?;
        ui.wait_for("pinned row 00")?;
        assert!(
            ui.screen()
                .enabled("id:editor_options.pinned_separate_row")?
        );
        assert!(!checked(&ui)?);

        ui.press("id:editor_options.pinned_separate_row")?;
        ui.wait_for("pinned row 01")?;
        assert!(checked(&ui)?);

        for position in ["Left", "Right", "None"] {
            choose_tabs_menu(&mut ui, "editor_options.tab_position", position)?;
            ui.wait_for(&format!("tabs draft {position} Scroll"))?;
            ui.wait_for("pinned row 01")?;
            assert!(
                !ui.screen()
                    .enabled("id:editor_options.pinned_separate_row")?,
                "{position} must disable the separate pinned row option"
            );
            assert!(
                checked(&ui)?,
                "{position} must preserve the stored pinned row preference"
            );
        }

        for position in ["Top", "Bottom"] {
            choose_tabs_menu(&mut ui, "editor_options.tab_position", position)?;
            ui.wait_for(&format!("tabs draft {position} Scroll"))?;
            assert!(
                ui.screen()
                    .enabled("id:editor_options.pinned_separate_row")?,
                "{position} must enable the separate pinned row option"
            );
            assert!(checked(&ui)?);
        }

        ui.press("Apply edits")?;
        ui.wait_for("pinned row 11")?;
        ui.wait_for("tabs saved Bottom Scroll")?;
        ui.wait_for("Saved")?;
        choose_tabs_menu(&mut ui, "editor_options.tab_position", "None")?;
        ui.wait_for("tabs draft None Scroll")?;
        assert!(
            !ui.screen()
                .enabled("id:editor_options.pinned_separate_row")?
        );
        assert!(checked(&ui)?);
        choose_tabs_menu(&mut ui, "editor_options.tab_position", "Bottom")?;
        ui.wait_for("tabs draft Bottom Scroll")?;
        assert!(
            ui.screen()
                .enabled("id:editor_options.pinned_separate_row")?
        );
        assert!(checked(&ui)?);
        Ok(())
    }

    #[test]
    fn vertical_tab_position_apply_cancel_and_reopen_match_render_settings() -> Result<(), String> {
        let mut ui = tabs_settings_app()?;
        choose_tabs_menu(&mut ui, "editor_options.layout", "Multiple rows")?;
        ui.wait_for("tabs draft Top MultipleRows")?;
        choose_tabs_menu(&mut ui, "editor_options.tab_position", "Left")?;
        ui.wait_for("tabs draft Left MultipleRows")?;
        assert!(!ui.screen().enabled("id:editor_options.layout")?);
        ui.wait_for("Scroll tabs panel")?;

        ui.press("Apply edits")?;
        ui.wait_for("tabs saved Left MultipleRows")?;
        ui.wait_for("tabs draft Left MultipleRows")?;
        ui.wait_for("Saved")?;
        assert!(!ui.screen().enabled("id:editor_options.layout")?);
        ui.wait_for("Scroll tabs panel")?;

        choose_tabs_menu(&mut ui, "editor_options.tab_position", "Top")?;
        ui.wait_for("tabs draft Top MultipleRows")?;
        ui.wait_for("tabs saved Left MultipleRows")?;
        assert!(ui.screen().enabled("id:editor_options.layout")?);
        ui.wait_for("Multiple rows")?;

        choose_tabs_menu(&mut ui, "editor_options.layout", "Squeeze tabs")?;
        ui.wait_for("tabs draft Top Squeeze")?;
        ui.press("Discard edits")?;
        ui.wait_for_gone(
            "id:editor_options.layout",
            std::time::Duration::from_secs(1),
        )?;

        ui.press("Tabs page")?;
        ui.wait_for("tabs saved Left MultipleRows")?;
        ui.wait_for("tabs draft Left MultipleRows")?;
        assert!(!ui.screen().enabled("id:editor_options.layout")?);
        ui.wait_for("Scroll tabs panel")?;

        choose_tabs_menu(&mut ui, "editor_options.tab_position", "Right")?;
        ui.wait_for("tabs draft Right MultipleRows")?;
        assert!(!ui.screen().enabled("id:editor_options.layout")?);
        ui.press("Apply edits")?;
        ui.wait_for("tabs saved Right MultipleRows")?;
        ui.wait_for("Scroll tabs panel")
    }

    #[test]
    fn hidden_tab_position_disables_bar_appearance_and_restores_configuration() -> Result<(), String>
    {
        let mut ui = tabs_settings_app()?;
        ui.wait_for("tabs appearance draft 111101")?;
        choose_tabs_menu(&mut ui, "editor_options.layout", "Multiple rows")?;
        ui.wait_for("tabs draft Top MultipleRows")?;
        ui.press("Show file icon")?;
        ui.wait_for("tabs appearance draft 011101")?;
        ui.press("Show file extension")?;
        ui.wait_for("tabs appearance draft 001101")?;
        ui.press("Show directory for non-unique file names")?;
        ui.wait_for("tabs appearance draft 000101")?;
        ui.press("Show full path on mouse hover")?;
        ui.wait_for("tabs appearance draft 000001")?;

        choose_tabs_menu(&mut ui, "editor_options.tab_position", "None")?;
        ui.wait_for("tabs draft None MultipleRows")?;
        ui.wait_for("id:editor_options.tab_bar_hidden")?;
        for control in [
            "editor_options.layout",
            "editor_options.mark_modified",
            "editor_options.small_font",
            "editor_options.icons",
            "editor_options.extensions",
            "editor_options.parent",
            "editor_options.full_path",
        ] {
            let selector = format!("id:{control}");
            assert!(
                !ui.screen().enabled(&selector)?,
                "{control} must be disabled while the tab bar is hidden"
            );
        }
        for control in [
            "editor_options.tab_position",
            "editor_options.sort",
            "editor_options.preview",
            "editor_options.limit",
            "editor_options.policy",
            "editor_options.active_tab",
        ] {
            let selector = format!("id:{control}");
            assert!(
                ui.screen().enabled(&selector)?,
                "{control} must stay enabled while the tab bar is hidden"
            );
        }
        // Disabled appearance controls keep showing the stored choice and
        // reject presses instead of discarding the configuration.
        ui.wait_for("tabs appearance draft 000001")?;
        ui.wait_for("Multiple rows")?;
        assert!(ui.press("Show file icon").is_err());
        assert!(ui.press("id:editor_options.layout").is_err());
        assert!(ui.press("id:editor_options.mark_modified").is_err());
        ui.wait_for("tabs appearance draft 000001")?;
        ui.wait_for("tabs draft None MultipleRows")?;

        // Closing policy and activation stay interactive while hidden.
        choose_tabs_menu(&mut ui, "editor_options.policy", "Close unused tabs")?;
        ui.wait_for("tabs closing draft Unused Right 30")?;
        choose_tabs_menu(
            &mut ui,
            "editor_options.active_tab",
            "Activate most recently opened tab",
        )?;
        ui.wait_for("tabs closing draft Unused Recent 30")?;

        choose_tabs_menu(&mut ui, "editor_options.tab_position", "Top")?;
        ui.wait_for("tabs draft Top MultipleRows")?;
        ui.wait_for_gone(
            "id:editor_options.tab_bar_hidden",
            std::time::Duration::from_secs(1),
        )?;
        for control in [
            "editor_options.layout",
            "editor_options.mark_modified",
            "editor_options.small_font",
            "editor_options.icons",
            "editor_options.extensions",
            "editor_options.parent",
            "editor_options.full_path",
        ] {
            let selector = format!("id:{control}");
            assert!(
                ui.screen().enabled(&selector)?,
                "{control} must be enabled again after the tab bar returns"
            );
        }
        ui.wait_for("tabs appearance draft 000001")?;
        ui.wait_for("Multiple rows")?;
        ui.press("Show file icon")?;
        ui.wait_for("tabs appearance draft 100001")
    }

    #[test]
    fn hidden_tab_position_apply_cancel_and_reopen_preserve_appearance() -> Result<(), String> {
        let mut ui = tabs_settings_app()?;
        choose_tabs_menu(&mut ui, "editor_options.layout", "Squeeze tabs")?;
        ui.wait_for("tabs draft Top Squeeze")?;
        ui.press("Show file icon")?;
        ui.wait_for("tabs appearance draft 011101")?;
        choose_tabs_menu(&mut ui, "editor_options.tab_position", "None")?;
        ui.wait_for("tabs draft None Squeeze")?;
        ui.wait_for("id:editor_options.tab_bar_hidden")?;
        assert!(!ui.screen().enabled("id:editor_options.layout")?);
        assert!(!ui.screen().enabled("id:editor_options.mark_modified")?);
        assert!(!ui.screen().enabled("id:editor_options.icons")?);
        ui.wait_for("Squeeze tabs")?;
        ui.wait_for("tabs appearance draft 011101")?;

        ui.press("Apply edits")?;
        ui.wait_for("tabs saved None Squeeze")?;
        ui.wait_for("tabs draft None Squeeze")?;
        ui.wait_for("tabs appearance saved 011101")?;
        ui.wait_for("tabs appearance draft 011101")?;
        ui.wait_for("Saved")?;
        assert!(!ui.screen().enabled("id:editor_options.layout")?);
        assert!(!ui.screen().enabled("id:editor_options.icons")?);
        ui.wait_for("Squeeze tabs")?;

        // Closing policy stays editable under a hidden bar; discard restores it.
        choose_tabs_menu(&mut ui, "editor_options.policy", "Close unused tabs")?;
        ui.wait_for("tabs closing draft Unused Right 30")?;
        ui.press("Discard edits")?;
        ui.wait_for_gone(
            "id:editor_options.layout",
            std::time::Duration::from_secs(1),
        )?;
        ui.press("Tabs page")?;
        ui.wait_for("tabs saved None Squeeze")?;
        ui.wait_for("tabs draft None Squeeze")?;
        ui.wait_for("tabs appearance saved 011101")?;
        ui.wait_for("tabs appearance draft 011101")?;
        ui.wait_for("tabs closing saved Unchanged Right 30")?;
        ui.wait_for("tabs closing draft Unchanged Right 30")?;
        ui.wait_for("id:editor_options.tab_bar_hidden")?;
        assert!(!ui.screen().enabled("id:editor_options.layout")?);
        assert!(!ui.screen().enabled("id:editor_options.icons")?);
        ui.wait_for("Squeeze tabs")?;

        choose_tabs_menu(&mut ui, "editor_options.tab_position", "Bottom")?;
        ui.wait_for("tabs draft Bottom Squeeze")?;
        ui.wait_for("tabs saved None Squeeze")?;
        ui.wait_for_gone(
            "id:editor_options.tab_bar_hidden",
            std::time::Duration::from_secs(1),
        )?;
        assert!(ui.screen().enabled("id:editor_options.layout")?);
        assert!(ui.screen().enabled("id:editor_options.mark_modified")?);
        assert!(ui.screen().enabled("id:editor_options.icons")?);
        assert!(ui.screen().enabled("id:editor_options.extensions")?);
        assert!(ui.screen().enabled("id:editor_options.parent")?);
        assert!(ui.screen().enabled("id:editor_options.full_path")?);
        ui.wait_for("tabs appearance draft 011101")?;
        ui.wait_for("Squeeze tabs")?;

        ui.press("Apply edits")?;
        ui.wait_for("tabs saved Bottom Squeeze")?;
        ui.wait_for("tabs appearance saved 011101")?;
        ui.wait_for("tabs closing saved Unchanged Right 30")?;
        ui.wait_for("Saved")
    }

    #[test]
    fn mark_modified_apply_cancel_and_reopen_match_saved_settings() -> Result<(), String> {
        let checked = |ui: &Headless| -> Result<bool, String> {
            Ok(ui
                .screen()
                .accessibility_state("id:editor_options.mark_modified")?
                .checked
                == Some(nsh_core::Checked::True))
        };
        let mut ui = tabs_settings_app()?;
        ui.wait_for("mark saved 1")?;
        ui.wait_for("mark draft 1")?;
        assert!(ui.screen().enabled("id:editor_options.mark_modified")?);
        assert!(checked(&ui)?);

        ui.press("id:editor_options.mark_modified")?;
        ui.wait_for("mark draft 0")?;
        ui.wait_for("mark saved 1")?;
        assert!(!checked(&ui)?);
        ui.press("Discard edits")?;
        ui.wait_for_gone(
            "id:editor_options.mark_modified",
            std::time::Duration::from_secs(1),
        )?;
        ui.press("Tabs page")?;
        ui.wait_for("mark saved 1")?;
        ui.wait_for("mark draft 1")?;
        assert!(checked(&ui)?);

        ui.press("id:editor_options.mark_modified")?;
        ui.wait_for("mark draft 0")?;
        ui.press("Apply edits")?;
        ui.wait_for("mark saved 0")?;
        ui.wait_for("mark draft 0")?;
        ui.wait_for("Saved")?;
        assert!(!checked(&ui)?);
        ui.press("Discard edits")?;
        ui.wait_for_gone(
            "id:editor_options.mark_modified",
            std::time::Duration::from_secs(1),
        )?;
        ui.press("Tabs page")?;
        ui.wait_for("mark saved 0")?;
        ui.wait_for("mark draft 0")?;
        assert!(!checked(&ui)?);

        ui.press("id:editor_options.mark_modified")?;
        ui.wait_for("mark draft 1")?;
        ui.press("Apply edits")?;
        ui.wait_for("mark saved 1")?;
        ui.wait_for("mark draft 1")?;
        assert!(checked(&ui)?);
        ui.wait_for("Saved")
    }

    #[test]
    fn close_button_position_apply_cancel_and_reopen_match_saved_settings() -> Result<(), String> {
        let mut ui = tabs_settings_app()?;
        ui.wait_for("close saved Right")?;
        ui.wait_for("close draft Right")?;
        assert!(
            ui.screen()
                .enabled("id:editor_options.close_button_position")?
        );

        choose_tabs_menu(&mut ui, "editor_options.close_button_position", "Left")?;
        ui.wait_for("close draft Left")?;
        ui.wait_for("close saved Right")?;
        ui.press("Discard edits")?;
        ui.wait_for_gone(
            "id:editor_options.close_button_position",
            std::time::Duration::from_secs(1),
        )?;
        ui.press("Tabs page")?;
        ui.wait_for("close saved Right")?;
        ui.wait_for("close draft Right")?;

        choose_tabs_menu(&mut ui, "editor_options.close_button_position", "Left")?;
        ui.press("Apply edits")?;
        ui.wait_for("close saved Left")?;
        ui.wait_for("close draft Left")?;
        ui.wait_for("Saved")?;

        choose_tabs_menu(&mut ui, "editor_options.close_button_position", "None")?;
        ui.wait_for("close draft None")?;
        ui.wait_for("close saved Left")?;
        ui.press("Discard edits")?;
        ui.wait_for_gone(
            "id:editor_options.close_button_position",
            std::time::Duration::from_secs(1),
        )?;
        ui.press("Tabs page")?;
        ui.wait_for("close saved Left")?;
        ui.wait_for("close draft Left")?;

        choose_tabs_menu(&mut ui, "editor_options.close_button_position", "None")?;
        ui.press("Apply edits")?;
        ui.wait_for("close saved None")?;
        ui.wait_for("close draft None")?;
        ui.press("Discard edits")?;
        ui.press("Tabs page")?;
        ui.wait_for("close saved None")?;
        ui.wait_for("close draft None")?;

        choose_tabs_menu(&mut ui, "editor_options.close_button_position", "Right")?;
        ui.press("Apply edits")?;
        ui.wait_for("close saved Right")?;
        ui.wait_for("close draft Right")
    }

    #[test]
    fn arkts_preview_exposes_syntax_position_spacing_rules() {
        let base = LanguageStyle::default();
        let preview = example(LanguageId::ArkTs, base);
        for expected in [
            "function devices(count: number) {",
            "build() {",
            "Column() {",
            "Text('HarmonyOS')",
            "if (total > 0) {",
            "devices(total);",
            "let total = count + 1;",
            "let item = { name: 'HarmonyOS' };",
            "struct Preview {",
        ] {
            assert!(preview.contains(expected), "{expected}: {preview}");
        }

        let declaration = example(
            LanguageId::ArkTs,
            LanguageStyle {
                space_before_declaration_parentheses: true,
                ..base
            },
        );
        assert!(
            declaration.contains("function devices (count: number) {"),
            "{declaration}"
        );
        assert!(declaration.contains("build () {"), "{declaration}");
        assert!(declaration.contains("Column() {"), "{declaration}");
        assert!(declaration.contains("if (total > 0) {"), "{declaration}");

        let call = example(
            LanguageId::ArkTs,
            LanguageStyle {
                space_before_call_parentheses: true,
                ..base
            },
        );
        assert!(call.contains("Column () {"), "{call}");
        assert!(call.contains("Text ('HarmonyOS')"), "{call}");
        assert!(call.contains("devices (total);"), "{call}");
        assert!(call.contains("function devices(count: number) {"), "{call}");
        assert!(call.contains("build() {"), "{call}");
        assert!(call.contains("if (total > 0) {"), "{call}");

        let control = example(
            LanguageId::ArkTs,
            LanguageStyle {
                space_before_control_parentheses: false,
                ..base
            },
        );
        assert!(control.contains("if(total > 0) {"), "{control}");
        assert!(
            control.contains("function devices(count: number) {"),
            "{control}"
        );
        assert!(control.contains("devices(total);"), "{control}");

        let operators = example(
            LanguageId::ArkTs,
            LanguageStyle {
                space_around_operators: false,
                ..base
            },
        );
        assert!(operators.contains("let total=count+1;"), "{operators}");
        assert!(operators.contains("if (total>0) {"), "{operators}");
        assert!(
            operators.contains("let item={ name: 'HarmonyOS' };"),
            "{operators}"
        );
        assert!(
            operators.contains("function devices(count: number) {"),
            "{operators}"
        );
        assert!(operators.contains("Column() {"), "{operators}");

        let brace = example(
            LanguageId::ArkTs,
            LanguageStyle {
                space_before_left_brace: false,
                ..base
            },
        );
        assert!(
            brace.contains("function devices(count: number){"),
            "{brace}"
        );
        assert!(brace.contains("build(){"), "{brace}");
        assert!(brace.contains("Column(){"), "{brace}");
        assert!(brace.contains("if (total > 0){"), "{brace}");
        assert!(brace.contains("struct Preview{"), "{brace}");
        assert!(
            brace.contains("let item = { name: 'HarmonyOS' };"),
            "{brace}"
        );

        let object_literal = example(
            LanguageId::ArkTs,
            LanguageStyle {
                bracket_spacing: false,
                ..base
            },
        );
        assert!(
            object_literal.contains("let item = {name: 'HarmonyOS'};"),
            "{object_literal}"
        );
        assert!(
            object_literal.contains("function devices(count: number) {"),
            "{object_literal}"
        );
        assert!(
            object_literal.contains("if (total > 0) {"),
            "{object_literal}"
        );
    }

    #[test]
    fn arkts_spacing_rules_leave_other_language_previews_unchanged() {
        let base = LanguageStyle::default();
        let changed = LanguageStyle {
            space_before_declaration_parentheses: true,
            space_before_call_parentheses: true,
            space_before_control_parentheses: false,
            space_around_operators: false,
            space_before_left_brace: false,
            ..base
        };
        assert_ne!(
            example(LanguageId::ArkTs, base),
            example(LanguageId::ArkTs, changed)
        );
        for language in [
            LanguageId::TypeScript,
            LanguageId::Json5,
            LanguageId::Cpp,
            LanguageId::Hml,
            LanguageId::Css,
        ] {
            assert_eq!(
                example(language, base),
                example(language, changed),
                "{language:?}"
            );
        }
    }

    #[test]
    fn arkts_spacing_groups_expand_collapse_and_edit_the_draft() -> Result<(), String> {
        let mut ui = Headless::start(nsh_engine::EngineConfig {
            viewport: nsh_engine::Size::new(px(1200.), px(1800.)),
            ..nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<EditorOptionsFixture>())
        })
        .expect("editor options");
        ui.wait_for("Show line numbers")?;
        ui.wait_for("spacing draft 00111")?;
        ui.press("Styles page")?;
        ui.wait_for("id:code-style-preview")?;
        ui.wait_for("Function/Component declaration parentheses")?;
        ui.wait_for("Spaces around operators")?;
        ui.wait_for("Spaces before left brace")?;

        ui.press("id:code_style.spaces_before_parentheses")?;
        ui.wait_for_gone(
            "Function/Component declaration parentheses",
            std::time::Duration::from_secs(1),
        )?;
        ui.wait_for("spacing draft 00111")?;
        ui.press("id:code_style.spaces_before_parentheses")?;
        ui.wait_for("Function/Component declaration parentheses")?;
        ui.press("Function/Component declaration parentheses")?;
        ui.wait_for("spacing draft 10111")?;
        ui.wait_for("spacing saved 00111")?;

        ui.press("id:code_style.spaces_around_operators")?;
        ui.wait_for_gone("Spaces around operators", std::time::Duration::from_secs(1))?;
        ui.press("id:code_style.spaces_around_operators")?;
        ui.wait_for("Spaces around operators")?;
        ui.press("id:code_style.spaces_before_left_brace")?;
        ui.wait_for_gone(
            "Spaces before left brace",
            std::time::Duration::from_secs(1),
        )?;
        ui.press("id:code_style.spaces_before_left_brace")?;
        ui.wait_for("Spaces before left brace")
    }

    #[test]
    fn arkts_spacing_settings_save_and_reopen() -> Result<(), String> {
        let mut ui = Headless::start(nsh_engine::EngineConfig {
            viewport: nsh_engine::Size::new(px(1200.), px(1800.)),
            ..nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<EditorOptionsFixture>())
        })
        .expect("editor options");
        ui.wait_for("Show line numbers")?;
        ui.wait_for("spacing saved 00111")?;
        ui.press("Styles page")?;
        ui.wait_for("id:code-style-preview")?;
        ui.wait_for("spacing draft 00111")?;
        ui.press("Function/Component declaration parentheses")?;
        ui.press("Function/Component call parentheses")?;
        ui.press("Control condition parentheses")?;
        ui.press("Spaces around operators")?;
        ui.press("Spaces before left brace")?;
        ui.wait_for("spacing draft 11000")?;
        ui.wait_for("spacing saved 00111")?;
        ui.press("Apply edits")?;
        ui.wait_for("spacing saved 11000")?;
        ui.wait_for("spacing draft 11000")?;
        ui.wait_for("Saved")?;
        ui.press("Discard edits")?;
        ui.wait_for_gone("id:code-style-preview", std::time::Duration::from_secs(1))?;
        ui.press("Styles page")?;
        ui.wait_for("spacing draft 11000")?;
        ui.wait_for("spacing saved 11000")?;
        ui.wait_for("Saved")
    }

    #[test]
    fn preview_uses_the_selected_languages_punctuation_and_indentation() {
        let style = LanguageStyle {
            tab_width: 3,
            indent_width: 3,
            trailing_comma: TrailingComma::Remove,
            single_quotes: false,
            semicolons: false,
            brace_next_line: true,
            ..Default::default()
        };
        let ts = example(LanguageId::TypeScript, style);
        assert!(ts.contains("\n   return [") && ts.contains("\"HarmonyOS\"") && !ts.contains(';'));
        assert!(example(LanguageId::Cpp, style).contains(")\n{"));
        assert!(!example(LanguageId::Json5, style).contains("],"));
    }

    #[test]
    fn preview_separates_tab_width_from_indent_width() {
        let spaces = LanguageStyle {
            tab_width: 4,
            indent_width: 2,
            ..Default::default()
        };
        let ts = example(LanguageId::TypeScript, spaces);
        assert!(ts.contains("\n  return ["), "{ts}");
        assert!(!ts.contains("\n    return ["), "{ts}");
        let tabs = LanguageStyle {
            spaces: false,
            ..spaces
        };
        let ts = example(LanguageId::TypeScript, tabs);
        assert!(ts.contains("\n\treturn ["), "{ts}");
        let css = example(LanguageId::Css, spaces);
        assert!(css.contains("\n  color:"), "{css}");
    }

    #[test]
    fn xml_css_and_import_sort_change_the_preview() {
        let style = LanguageStyle {
            import_sort: true,
            ..Default::default()
        };
        let ts = example(LanguageId::TypeScript, style);
        assert!(ts.find("./alpha").unwrap() < ts.find("./zeta").unwrap());
        let xml = example(LanguageId::Hml, style);
        assert!(xml.contains("<resources>"));
        let css = example(LanguageId::Css, style);
        assert!(css.contains(".card {"));
    }

    #[test]
    fn import_sort_preview_matches_formatted_order_and_only_scripts_support_it() {
        let off = LanguageStyle::default();
        let on = LanguageStyle {
            import_sort: true,
            ..off
        };
        for language in [LanguageId::ArkTs, LanguageId::TypeScript] {
            assert!(supports_import_sort(language));
            let before = example(language, off);
            let after = example(language, on);
            let imports = |text: String| {
                text.lines()
                    .filter(|line| line.starts_with("import "))
                    .map(str::to_owned)
                    .collect::<Vec<_>>()
            };
            assert_eq!(
                imports(before),
                [
                    "import { zeta } from './zeta';",
                    "import { alpha } from './alpha';",
                ]
            );
            assert_eq!(
                imports(after),
                [
                    "import { alpha } from './alpha';",
                    "import { zeta } from './zeta';",
                ]
            );
        }
        for language in [
            LanguageId::Json5,
            LanguageId::Cpp,
            LanguageId::Hml,
            LanguageId::Css,
        ] {
            assert!(!supports_import_sort(language));
            assert_eq!(example(language, off), example(language, on));
        }
    }

    #[test]
    fn import_sort_toggle_is_only_shown_for_scripts() -> Result<(), String> {
        let mut ui = Headless::start(nsh_engine::EngineConfig {
            viewport: nsh_engine::Size::new(px(1080.), px(1080.)),
            ..nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<EditorOptionsFixture>())
        })
        .expect("editor options");
        ui.wait_for("Show line numbers")?;
        ui.press("Styles page")?;
        ui.wait_for("id:code-style-preview")?;
        ui.wait_for("Sort imports")?;
        ui.press("TypeScript")?;
        ui.wait_for("Sort imports")?;
        for tab in ["C/C++", "JSON / JSON5", "XML", "CSS"] {
            ui.press(tab)?;
            ui.wait_for_gone("Sort imports", std::time::Duration::from_secs(1))?;
        }
        ui.press("ArkTS")?;
        ui.wait_for("Sort imports")
    }

    #[test]
    fn keep_indents_on_empty_lines_changes_every_language_preview() {
        let off = LanguageStyle::default();
        let on = LanguageStyle {
            tab_width: 4,
            indent_width: 3,
            keep_indents_on_empty_lines: true,
            ..off
        };
        for language in [
            LanguageId::ArkTs,
            LanguageId::TypeScript,
            LanguageId::Json5,
            LanguageId::Cpp,
            LanguageId::Hml,
            LanguageId::Css,
        ] {
            let before = example(language, off);
            let after = example(language, on);
            assert!(!before.contains("\n   \n"), "{language:?}: {before}");
            assert!(after.contains("\n   \n"), "{language:?}: {after}");
        }
    }

    #[component]
    fn CodeStyleFlowFixture() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::LanguageOption::En);
        crate::plugins::initialize();
        crate::highlighter::register_ide_languages();
        store::seed_plugin_editor_arkts("first\nsecond\nthird");
        store::format::set_indent(None);
        store::set_code_style_language(LanguageId::ArkTs);
        store::set_editor_cursor_pos(2, 3);
        crate::workbench::bind(false);
        let language = store::code_style_language;
        view()
            .size_full()
            .flex_col()
            .child(text(|| {
                let (line, column) = store::editor_cursor_pos();
                format!("Cursor {line}:{column}")
            }))
            .child(text(|| {
                format!(
                    "File {}",
                    store::active_file_path()
                        .map(|path| path.display().to_string())
                        .unwrap_or_default()
                )
            }))
            .child(text(|| {
                format!(
                    "Content {}",
                    store::active_content().as_str().replace('\n', "|")
                )
            }))
            .child(text(|| {
                format!("Indent {:?}", store::format::indent(store::focused_group()))
            }))
            .child(text(|| format!("Page {:?}", store::settings_page())))
            .child(text(move || format!("StyleLang {:?}", language())))
            .child(text(move || {
                let language = language();
                let style = store::draft_pref(|p| p.editor_options.code_style.get(language));
                format!(
                    "Draft {:?} keep={} single={}",
                    language,
                    style.is_some_and(|style| style.keep_indents_on_empty_lines),
                    style.is_none_or(|style| style.single_quotes),
                )
            }))
            .child(text(|| {
                let style = store::draft_pref(|p| p.editor_options.code_style.arkts);
                let style = style.unwrap_or_default();
                format!(
                    "ArkBlanks {} {} {}",
                    style.keep_blank_lines_in_code,
                    style.blank_lines_after_imports,
                    style.blank_lines_around_field_in_struct
                )
            }))
            .child(text(|| {
                let style = store::draft_pref(|p| p.editor_options.code_style.typescript);
                let style = style.unwrap_or_default();
                format!(
                    "TsBlanks {} {}",
                    style.keep_blank_lines_in_code, style.blank_lines_after_imports
                )
            }))
            .child(text(move || {
                let style = store::draft_pref(|p| {
                    p.editor_options
                        .code_style
                        .get(language())
                        .unwrap_or_default()
                });
                format!(
                    "Wrap {:?} {:?} {} {} {}",
                    style.array_wrapping.strategy,
                    style.union_wrapping.strategy,
                    style.array_wrapping.new_line_after_open_bracket,
                    style.array_wrapping.closing_bracket_on_new_line,
                    style.union_wrapping.align_when_multiline,
                )
            }))
            .child(text(|| {
                let arkts =
                    store::editor_pref(|p| p.editor_options.code_style.arkts.unwrap_or_default());
                let typescript = store::editor_pref(|p| {
                    p.editor_options.code_style.typescript.unwrap_or_default()
                });
                format!(
                    "Saved {:?} {:?}",
                    arkts.array_wrapping.strategy, typescript.union_wrapping.strategy
                )
            }))
            .child(
                view()
                    .w_full()
                    .h(px(300.))
                    .flex_shrink_0()
                    .flex_col()
                    .child(crate::editor::editor_pane())
                    .child(crate::editor::status::controls()),
            )
            .child(when(store::show_settings_modal, move || {
                view()
                    .flex_1()
                    .min_h(px(0.))
                    .w_full()
                    .child(super::super::settings_window_content())
            }))
    }

    fn code_style_flow() -> Headless {
        Headless::start(nsh_engine::EngineConfig {
            viewport: nsh_engine::Size::new(px(1400.), px(1500.)),
            ..nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<CodeStyleFlowFixture>())
        })
        .expect("code style flow")
    }

    #[test]
    fn status_indent_menu_opens_current_language_settings_and_cancel_restores_editor()
    -> Result<(), String> {
        let mut ui = code_style_flow();
        ui.wait_for("Cursor 2:3")?;
        ui.wait_for("File active.ets")?;
        ui.wait_for("Indent (2, true)")?;

        // File-level quick values keep overriding the language defaults.
        ui.press("id:status-indent")?;
        ui.press("4 spaces")?;
        ui.wait_for("Indent (4, true)")?;
        ui.wait_for("id:status-indent >> 4 spaces")?;
        ui.wait_for("Cursor 2:3")?;

        // The menu distinguishes language defaults from clearing the file override.
        ui.press("id:status-indent")?;
        ui.wait_for("Configure Indents for ArkTS…")?;
        ui.wait_for("Edit ArkTS code style defaults")?;
        ui.wait_for("Use Editor Settings")?;
        ui.wait_for("Clear this file's indentation override")?;
        ui.press("Configure Indents for ArkTS…")?;
        ui.wait_for("Page CodeStyle")?;
        ui.wait_for("StyleLang ArkTs")?;
        ui.wait_for("id:code-style-preview")?;
        ui.wait_for("id:settings-cancel")?;

        // Draft edits update the preview and stay isolated per language tab.
        ui.press("Keep indents on empty lines")?;
        ui.wait_for("Draft ArkTs keep=true single=true")?;
        ui.press("Use single quotes")?;
        ui.wait_for("Draft ArkTs keep=true single=false")?;
        ui.press("TypeScript")?;
        ui.wait_for("StyleLang TypeScript")?;
        ui.wait_for("Draft TypeScript keep=false single=true")?;
        ui.press("Keep indents on empty lines")?;
        ui.wait_for("Draft TypeScript keep=true single=true")?;
        ui.press("ArkTS")?;
        ui.wait_for("StyleLang ArkTs")?;
        ui.wait_for("Draft ArkTs keep=true single=false")?;

        // Cancel discards drafts while preserving the editor, cursor, and file override.
        ui.press("id:settings-cancel")?;
        ui.wait_for_gone("id:settings-cancel", std::time::Duration::from_secs(1))?;
        ui.wait_for("Draft ArkTs keep=false single=true")?;
        ui.wait_for("Indent (4, true)")?;
        ui.wait_for("Cursor 2:3")?;
        ui.wait_for("File active.ets")?;
        ui.press_key("q")?;
        ui.wait_for("Content first|seqcond|third")?;

        // Reopening from the menu shows saved defaults, not discarded drafts.
        ui.press("id:status-indent")?;
        ui.press("Configure Indents for ArkTS…")?;
        ui.wait_for("StyleLang ArkTs")?;
        ui.wait_for("Draft ArkTs keep=false single=true")?;
        ui.press("TypeScript")?;
        ui.wait_for("Draft TypeScript keep=false single=true")?;
        ui.press("id:settings-cancel")?;
        ui.wait_for_gone("id:settings-cancel", std::time::Duration::from_secs(1))?;

        // Use Editor Settings still clears only the current file's override.
        ui.press("id:status-indent")?;
        ui.wait_for("Clear this file's indentation override")?;
        ui.press("Use Editor Settings")?;
        ui.wait_for("Indent (2, true)")?;
        ui.wait_for("id:status-indent >> 2 spaces")?;
        Ok(())
    }

    fn blank_gap_before(text: &str, marker: &str) -> usize {
        let lines: Vec<&str> = text.lines().collect();
        let index = lines
            .iter()
            .position(|line| line.trim_start().starts_with(marker))
            .unwrap_or_else(|| panic!("missing marker {marker:?} in:\n{text}"));
        let mut count = 0;
        let mut cursor = index;
        while cursor > 0 && lines[cursor - 1].trim().is_empty() {
            count += 1;
            cursor -= 1;
        }
        count
    }

    #[test]
    fn preview_applies_blank_line_rules_for_imports_and_declarations() {
        let style = LanguageStyle {
            keep_blank_lines_in_code: 3,
            blank_lines_after_imports: 2,
            blank_lines_around_class: 1,
            blank_lines_around_field: 1,
            blank_lines_around_method: 2,
            blank_lines_around_function: 3,
            blank_lines_around_field_in_interface: 2,
            blank_lines_around_method_in_interface: 2,
            blank_lines_around_field_in_struct: 2,
            blank_lines_around_method_in_struct: 2,
            ..Default::default()
        };
        let preview = example(LanguageId::ArkTs, style);
        assert_eq!(
            blank_gap_before(&preview, "import { alpha }"),
            0,
            "{preview}"
        );
        assert_eq!(
            blank_gap_before(&preview, "abstract class Devices"),
            2,
            "{preview}"
        );
        assert_eq!(
            blank_gap_before(&preview, "interface Device"),
            1,
            "{preview}"
        );
        assert_eq!(blank_gap_before(&preview, "@Component"), 1, "{preview}");
        assert_eq!(
            blank_gap_before(&preview, "function devices(count: number)"),
            3,
            "{preview}"
        );
        assert_eq!(blank_gap_before(&preview, "name: string ="), 1, "{preview}");
        assert_eq!(
            blank_gap_before(&preview, "devices(): string"),
            2,
            "{preview}"
        );
        assert_eq!(
            blank_gap_before(&preview, "return this.name"),
            3,
            "{preview}"
        );
        assert_eq!(
            blank_gap_before(&preview, "label(): string"),
            2,
            "{preview}"
        );
        assert_eq!(
            blank_gap_before(&preview, "label2(): string"),
            2,
            "{preview}"
        );
        assert_eq!(blank_gap_before(&preview, "@State count"), 2, "{preview}");
        assert_eq!(blank_gap_before(&preview, "build()"), 2, "{preview}");

        // TypeScript uses the shared rules without ArkUI struct declarations.
        let ts = example(LanguageId::TypeScript, style);
        assert_eq!(blank_gap_before(&ts, "abstract class Devices"), 2, "{ts}");
        assert_eq!(blank_gap_before(&ts, "function devices()"), 3, "{ts}");
        assert!(!ts.contains("struct DeviceItem"));
    }

    #[component]
    fn BlankLineValidationHarness() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::LanguageOption::En);
        let mut style = LanguageStyle {
            keep_blank_lines_in_code: open_deveco_core::MAX_BLANK_LINES + 1,
            ..Default::default()
        };
        let mut options = open_deveco_core::EditorOptions {
            code_style: CodeStyles {
                arkts: Some(style),
                ..Default::default()
            },
            ..Default::default()
        };
        assert!(validate(&options).is_err());
        style.keep_blank_lines_in_code = open_deveco_core::MAX_BLANK_LINES;
        style.blank_lines_after_imports = open_deveco_core::MAX_BLANK_LINES;
        options.code_style.arkts = Some(style);
        assert!(validate(&options).is_ok());
        text("blank validation verified")
    }

    #[test]
    fn blank_line_draft_validation_rejects_out_of_range_values() -> Result<(), String> {
        let mut app = Headless::start(nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<
            BlankLineValidationHarness,
        >()))
        .expect("blank line validation harness");
        app.wait_for("blank validation verified")
    }

    #[test]
    fn blank_line_drafts_cancel_and_reopen_with_defaults() -> Result<(), String> {
        let mut ui = code_style_flow();
        ui.wait_for("Cursor 2:3")?;
        ui.press("id:status-indent")?;
        ui.press("Configure Indents for ArkTS…")?;
        ui.wait_for("Page CodeStyle")?;
        ui.wait_for("ArkBlanks 2 1 0")?;
        ui.wait_for("Blank Lines")?;

        ui.press("id:blank_lines.in_code")?;
        ui.press("role:menuitem[4]")?;
        ui.wait_for("ArkBlanks 4 1 0")?;
        ui.press("id:blank_lines.after_imports")?;
        ui.press("role:menuitem[5]")?;
        ui.wait_for("ArkBlanks 4 5 0")?;
        ui.press("id:blank_lines.around_field_struct")?;
        ui.press("role:menuitem[6]")?;
        ui.wait_for("ArkBlanks 4 5 6")?;

        // Drafts stay isolated per language tab while the preview updates live.
        ui.press("TypeScript")?;
        ui.wait_for("StyleLang TypeScript")?;
        ui.wait_for("TsBlanks 2 1")?;
        ui.wait_for("id:code-style-preview")?;
        ui.press("ArkTS")?;
        ui.wait_for("StyleLang ArkTs")?;
        ui.wait_for("ArkBlanks 4 5 6")?;

        // Cancel discards numeric blank-line drafts and reopening restores saved values.
        ui.press("id:settings-cancel")?;
        ui.wait_for_gone("id:settings-cancel", std::time::Duration::from_secs(1))?;
        ui.wait_for("ArkBlanks 2 1 0")?;
        ui.press("id:status-indent")?;
        ui.press("Configure Indents for ArkTS…")?;
        ui.wait_for("Page CodeStyle")?;
        ui.wait_for("ArkBlanks 2 1 0")?;
        ui.press("id:settings-cancel")?;
        ui.wait_for_gone("id:settings-cancel", std::time::Duration::from_secs(1))?;
        Ok(())
    }

    #[test]
    fn status_indent_menu_opens_the_current_files_language_page() -> Result<(), String> {
        let mut ui = code_style_flow();
        ui.wait_for("Cursor 2:3")?;
        ui.press("id:status-language")?;
        ui.press("TypeScript")?;
        ui.wait_for("id:status-language >> TypeScript")?;

        ui.press("id:status-indent")?;
        ui.wait_for("Configure Indents for TypeScript…")?;
        ui.wait_for("Edit TypeScript code style defaults")?;
        ui.press("Configure Indents for TypeScript…")?;
        ui.wait_for("Page CodeStyle")?;
        ui.wait_for("StyleLang TypeScript")?;
        ui.wait_for("Draft TypeScript keep=false single=true")?;
        ui.wait_for("id:code-style-preview")?;
        ui.press("Keep indents on empty lines")?;
        ui.wait_for("Draft TypeScript keep=true single=true")?;
        ui.press("id:settings-cancel")?;
        ui.wait_for_gone("id:settings-cancel", std::time::Duration::from_secs(1))?;
        ui.wait_for("Draft ArkTs keep=false single=true")
    }

    #[test]
    fn wrapping_rules_change_only_their_own_preview_constructs() {
        use open_deveco_core::model::{
            ArrayWrapping, ImportWrapping, ObjectWrapping, UnionIntersectionWrapping,
            VariableWrapping,
        };
        let base = LanguageStyle::default();
        let array_plain = example(
            LanguageId::ArkTs,
            LanguageStyle {
                array_wrapping: ArrayWrapping {
                    strategy: WrapStrategy::DoNotWrap,
                    ..Default::default()
                },
                ..base
            },
        );
        assert!(
            array_plain.contains("return [{ name: 'HarmonyOS' }, { name: 'OpenHarmony' }"),
            "{array_plain}"
        );
        assert!(
            array_plain.contains("const config = {\n    name:"),
            "{array_plain}"
        );
        assert!(array_plain.contains("type Result =\n  |"), "{array_plain}");

        let object_plain = example(
            LanguageId::ArkTs,
            LanguageStyle {
                object_wrapping: ObjectWrapping {
                    strategy: WrapStrategy::DoNotWrap,
                },
                ..base
            },
        );
        assert!(
            object_plain.contains("const config = { name: 'HarmonyOS'"),
            "{object_plain}"
        );
        assert!(
            object_plain.contains("return [\n    { name:"),
            "{object_plain}"
        );
        assert!(
            object_plain.contains("type Result =\n  |"),
            "{object_plain}"
        );

        let variables_plain = example(
            LanguageId::ArkTs,
            LanguageStyle {
                variable_wrapping: VariableWrapping {
                    strategy: WrapStrategy::DoNotWrap,
                },
                ..base
            },
        );
        assert!(
            variables_plain.contains("let first = 1, second = 2, third = 3, fourth = 4;"),
            "{variables_plain}"
        );
        assert!(
            variables_plain.contains("const config = {\n    name:"),
            "{variables_plain}"
        );

        let imports_wrapped = example(
            LanguageId::ArkTs,
            LanguageStyle {
                import_wrapping: ImportWrapping {
                    strategy: WrapStrategy::WrapAlways,
                },
                ..base
            },
        );
        assert!(
            imports_wrapped.contains("import {\n  zeta,\n} from './zeta';"),
            "{imports_wrapped}"
        );
        assert!(
            imports_wrapped.contains("const config = {\n    name:"),
            "{imports_wrapped}"
        );

        let types_plain = example(
            LanguageId::ArkTs,
            LanguageStyle {
                union_wrapping: UnionIntersectionWrapping {
                    strategy: WrapStrategy::DoNotWrap,
                    align_when_multiline: false,
                },
                ..base
            },
        );
        assert!(
            types_plain.contains(
                "type Result = 'pending' | 'running' | 'succeeded' | 'failed' | 'cancelled' | 'deferred' | 'suspended';"
            ),
            "{types_plain}"
        );
        assert!(
            types_plain.contains(
                "type Combined = Configuration & Environment & Platform & Deployment & Telemetry & Permission & Resource & Lifecycle;"
            ),
            "{types_plain}"
        );
        assert!(
            types_plain.contains("return [\n    { name:"),
            "{types_plain}"
        );

        let types_aligned = example(
            LanguageId::ArkTs,
            LanguageStyle {
                union_wrapping: UnionIntersectionWrapping {
                    strategy: WrapStrategy::WrapAlways,
                    align_when_multiline: true,
                },
                ..base
            },
        );
        assert!(
            types_aligned.contains("type Result = 'pending'\n"),
            "{types_aligned}"
        );
        let union_line = types_aligned
            .lines()
            .find(|line| line.trim_start().starts_with("| 'running'"))
            .expect("wrapped union member");
        assert_eq!(union_line.len() - union_line.trim_start().len(), 14);
        let intersection_line = types_aligned
            .lines()
            .find(|line| line.trim_start().starts_with("Environment &"))
            .expect("wrapped intersection member");
        assert_eq!(
            intersection_line.len() - intersection_line.trim_start().len(),
            16
        );

        let brackets = example(
            LanguageId::ArkTs,
            LanguageStyle {
                array_wrapping: ArrayWrapping {
                    strategy: WrapStrategy::WrapAlways,
                    new_line_after_open_bracket: false,
                    closing_bracket_on_new_line: false,
                    align_when_multiline: false,
                },
                ..base
            },
        );
        assert!(
            brackets.contains("return [{ name: 'HarmonyOS' },\n"),
            "{brackets}"
        );
        assert!(brackets.contains("];"), "{brackets}");
    }

    #[test]
    fn wrapping_controls_are_script_only_isolated_and_survive_apply() -> Result<(), String> {
        let mut ui = code_style_flow();
        ui.wait_for("Cursor 2:3")?;
        ui.press("id:status-indent")?;
        ui.press("Configure Indents for ArkTS…")?;
        ui.wait_for("Page CodeStyle")?;
        ui.wait_for("Wrapping and Braces")?;
        ui.wait_for("Wrap WrapIfNecessary WrapIfNecessary true true false")?;
        ui.wait_for("Saved WrapIfNecessary WrapIfNecessary")?;

        ui.press("id:code_style.arrays")?;
        ui.press("Wrap always")?;
        ui.wait_for("Wrap WrapAlways WrapIfNecessary true true false")?;
        ui.press("id:code_style.union")?;
        ui.press("Do not wrap")?;
        ui.wait_for("Wrap WrapAlways DoNotWrap true true false")?;
        ui.press("Align")?;
        ui.wait_for("Wrap WrapAlways DoNotWrap true true true")?;
        ui.press("New line after '['")?;
        ui.wait_for("Wrap WrapAlways DoNotWrap false true true")?;

        ui.press("TypeScript")?;
        ui.wait_for("StyleLang TypeScript")?;
        ui.wait_for("Wrap WrapIfNecessary WrapIfNecessary true true false")?;
        ui.press("JSON / JSON5")?;
        ui.wait_for_gone("Wrapping and Braces", std::time::Duration::from_secs(1))?;
        ui.press("C/C++")?;
        ui.wait_for_gone("Wrapping and Braces", std::time::Duration::from_secs(1))?;
        ui.press("ArkTS")?;
        ui.wait_for("Wrap WrapAlways DoNotWrap false true true")?;

        ui.press("id:settings-apply")?;
        ui.wait_for("Saved WrapAlways WrapIfNecessary")?;
        ui.press("id:settings-cancel")?;
        ui.wait_for_gone("id:settings-cancel", std::time::Duration::from_secs(1))?;
        ui.wait_for("Wrap WrapAlways DoNotWrap false true true")?;

        ui.press("id:status-indent")?;
        ui.press("Configure Indents for ArkTS…")?;
        ui.wait_for("Wrap WrapAlways DoNotWrap false true true")?;
        ui.wait_for("Saved WrapAlways WrapIfNecessary")?;
        Ok(())
    }

    #[test]
    fn tab_insertion_policy_applies_and_restores_on_discard() -> Result<(), String> {
        let mut ui = tabs_settings_app()?;
        ui.wait_for("tabs insertion saved End")?;
        ui.wait_for("tabs insertion draft End")?;
        assert!(ui.screen().enabled("id:editor_options.tab_insertion")?);

        choose_tabs_menu(
            &mut ui,
            "editor_options.tab_insertion",
            "Next to current tab",
        )?;
        ui.wait_for("tabs insertion draft NextToCurrent")?;
        ui.wait_for("tabs insertion saved End")?;
        ui.press("Apply edits")?;
        ui.wait_for("tabs insertion saved NextToCurrent")?;
        ui.wait_for("Saved")?;

        choose_tabs_menu(&mut ui, "editor_options.tab_insertion", "At the end")?;
        ui.wait_for("tabs insertion draft End")?;
        ui.press("Discard edits")?;
        ui.wait_for_gone(
            "id:editor_options.tab_insertion",
            std::time::Duration::from_secs(1),
        )?;
        ui.press("Tabs page")?;
        ui.wait_for("tabs insertion saved NextToCurrent")?;
        ui.wait_for("tabs insertion draft NextToCurrent")?;

        // Insertion stays editable while the tab bar is hidden.
        choose_tabs_menu(&mut ui, "editor_options.tab_position", "None")?;
        ui.wait_for("tabs draft None Scroll")?;
        assert!(ui.screen().enabled("id:editor_options.tab_insertion")?);
        Ok(())
    }

    #[test]
    fn small_font_option_covers_visible_positions_and_preserves_hidden_state() -> Result<(), String>
    {
        let checked = |ui: &Headless| -> Result<bool, String> {
            Ok(ui
                .screen()
                .accessibility_state("id:editor_options.small_font")?
                .checked
                == Some(nsh_core::Checked::True))
        };
        let mut ui = tabs_settings_app()?;
        ui.wait_for("small font 00")?;
        assert!(ui.screen().enabled("id:editor_options.small_font")?);
        assert!(!checked(&ui)?);

        ui.press("id:editor_options.small_font")?;
        ui.wait_for("small font 01")?;
        assert!(checked(&ui)?);

        for position in ["Left", "Right"] {
            choose_tabs_menu(&mut ui, "editor_options.tab_position", position)?;
            ui.wait_for(&format!("tabs draft {position} Scroll"))?;
            assert!(
                ui.screen().enabled("id:editor_options.small_font")?,
                "{position} tab labels must accept the small-font option"
            );
            assert!(checked(&ui)?, "{position} must keep the drafted checkbox");
        }
        for position in ["Top", "Bottom"] {
            choose_tabs_menu(&mut ui, "editor_options.tab_position", position)?;
            ui.wait_for(&format!("tabs draft {position} Scroll"))?;
            assert!(
                ui.screen().enabled("id:editor_options.small_font")?,
                "{position} tab labels must accept the small-font option"
            );
            assert!(checked(&ui)?);
        }

        ui.press("Apply edits")?;
        ui.wait_for("small font 11")?;
        ui.wait_for("tabs saved Bottom Scroll")?;
        ui.wait_for("Saved")?;

        choose_tabs_menu(&mut ui, "editor_options.tab_position", "None")?;
        ui.wait_for("tabs draft None Scroll")?;
        ui.wait_for("id:editor_options.tab_bar_hidden")?;
        assert!(
            !ui.screen().enabled("id:editor_options.small_font")?,
            "hidden tab bars must disable the small-font option"
        );
        assert!(checked(&ui)?, "hidden placement must keep the saved choice");
        ui.wait_for("small font 11")?;
        assert!(ui.press("id:editor_options.small_font").is_err());

        choose_tabs_menu(&mut ui, "editor_options.tab_position", "Top")?;
        ui.wait_for("tabs draft Top Scroll")?;
        assert!(ui.screen().enabled("id:editor_options.small_font")?);
        assert!(checked(&ui)?);
        ui.press("id:editor_options.small_font")?;
        ui.wait_for("small font 10")?;
        ui.press("Discard edits")?;
        ui.wait_for("small font 11")?;
        ui.press("Tabs page")?;
        ui.wait_for("small font 11")?;
        ui.wait_for("tabs saved Bottom Scroll")?;
        ui.wait_for("tabs draft Bottom Scroll")?;
        assert!(checked(&ui)?);

        Ok(())
    }
}
