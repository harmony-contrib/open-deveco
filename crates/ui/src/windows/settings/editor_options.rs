//! Editor options share the settings draft. Mounted editors only read committed values.
use super::*;
use crate::controls::{config_menu, menu_action, option_checkbox};
use crate::editor::CodeViewTypography;
use crate::modals::dialogs::form_row;
use open_deveco_core::LanguageId;
use open_deveco_core::model::{
    AfterClose, CodeStyles, LanguageStyle, TabPolicy, TabPosition, TabsLayout, TrailingComma,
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
            "editor_options.icons",
            "editor_options.extensions",
            "editor_options.parent",
            "editor_options.full_path",
            "editor_options.sort",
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
            "editor_options.comma",
            "editor_options.brace",
            "editor_options.import_sort",
            "editor_options.imports",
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
        config_menu(
            Lucide::Settings,
            move || get().to_string().into(),
            || px(160.),
            values
                .iter()
                .copied()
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
    form_row(
        key,
        config_menu(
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
            .child(choice(
                "editor_options.layout",
                [
                    (TabsLayout::Scroll, "editor_options.scroll"),
                    (TabsLayout::Squeeze, "editor_options.squeeze"),
                    (TabsLayout::MultipleRows, "editor_options.rows"),
                ],
                || store::draft_pref(|p| p.editor_options.editor_tabs.layout),
                |v| store::edit_pref(|p| p.editor_options.editor_tabs.layout = v),
            ))
            .child(choice(
                "editor_options.tab_position",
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
            .child(check!("icons", editor_tabs.icons))
            .child(check!("extensions", editor_tabs.extensions))
            .child(check!("parent", editor_tabs.parent_on_duplicate))
            .child(check!("full_path", editor_tabs.full_path))
            .child(check!("sort", editor_tabs.alphabetical))
            .child(check!("preview", editor_tabs.preview))
            .child(limit_field())
            .child(choice(
                "editor_options.policy",
                [
                    (TabPolicy::Unchanged, "editor_options.unchanged"),
                    (TabPolicy::Unused, "editor_options.unused"),
                ],
                || store::draft_pref(|p| p.editor_options.editor_tabs.policy),
                |v| store::edit_pref(|p| p.editor_options.editor_tabs.policy = v),
            ))
            .child(choice(
                "editor_options.active_tab",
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

fn style_page() -> View {
    use LanguageId::*;
    let selected = store::code_style_language;
    let style = move || profile(selected());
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
                    .child(toggle!("editor_options.spacing", bracket_spacing))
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
        .child(secondary_button(tr("editor_options.inherit"), move || {
            store::edit_pref(|p| *slot(&mut p.editor_options.code_style, selected()) = None)
        }));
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
fn example(language: LanguageId, s: LanguageStyle) -> String {
    let indent = if s.spaces {
        " ".repeat(s.indent_width as usize)
    } else {
        "\t".to_string()
    };
    let q = if s.single_quotes { "'" } else { "\"" };
    let semi = if s.semicolons { ";" } else { "" };
    let gap = if s.bracket_spacing { " " } else { "" };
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
        imports.push(String::new());
    }
    let prefix = imports.join("\n");
    if language == LanguageId::Json5 {
        format!(
            "{prefix}{{\n{blank}{indent}devices: [\n{indent}{indent}{row}{comma}\n{indent}]{comma}\n}}"
        )
    } else {
        format!(
            "{prefix}function devices() {{\n{blank}{indent}return [\n{indent}{indent}{row}{comma}\n{indent}]{semi}\n}}"
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nsh_testing::Headless;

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
}
