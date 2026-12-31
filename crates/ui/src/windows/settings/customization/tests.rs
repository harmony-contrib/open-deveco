use super::*;
use nsh_testing::Headless;
use open_deveco_core::PluginHighlight;
use open_deveco_core::model::unique_live_template_abbreviation;

#[component]
fn SettingsFixture() -> impl IntoElement {
    crate::theme::apply_ide_theme();
    crate::i18n::init_i18n(crate::LanguageOption::En);
    crate::plugins::initialize();
    store::seed_plugin_editor();
    store::select_settings_page(SettingsPage::LiveTemplates);
    let mut tabs = row();
    for (label, page) in [
        ("View live", SettingsPage::LiveTemplates),
        ("View files", SettingsPage::FileTemplates),
        ("View colors", SettingsPage::ColorScheme),
        ("View rules", SettingsPage::Todo),
    ] {
        tabs = tabs.child(secondary_button(label, move || {
            store::select_settings_page(page)
        }));
    }
    view()
        .size_full()
        .flex_col()
        .child(tabs)
        .child(
            row()
                .child(secondary_button(
                    "Discard edits",
                    store::close_settings_modal,
                ))
                .child(secondary_button(
                    "Apply edits",
                    store::apply_toolchain_draft,
                ))
                .child(secondary_button(
                    "Close settings",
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
                    format!(
                        "Applied templates {}",
                        store::editor_pref(|p| p.customization.live_templates.items.len())
                    )
                }))
                .child(text(|| {
                    format!(
                        "Draft templates {}",
                        draft(|c| c.live_templates.items.len())
                    )
                }))
                .child(text(|| {
                    format!(
                        "Draft groups {}",
                        draft(|c| {
                            c.live_templates
                                .groups
                                .iter()
                                .map(|g| g.name.clone())
                                .collect::<Vec<_>>()
                                .join("|")
                        })
                    )
                }))
                .child(text(|| {
                    format!(
                        "Draft placements {}",
                        draft(|c| {
                            c.live_templates
                                .items
                                .iter()
                                .map(|t| format!("{}@{}", t.abbreviation, t.group))
                                .collect::<Vec<_>>()
                                .join("|")
                        })
                    )
                }))
                .child(text(|| {
                    format!(
                        "Applied groups {}",
                        store::editor_pref(|p| {
                            p.customization
                                .live_templates
                                .groups
                                .iter()
                                .map(|g| g.name.clone())
                                .collect::<Vec<_>>()
                                .join("|")
                        })
                    )
                }))
                .child(text(|| {
                    let contexts = draft(|c| {
                        c.live_templates
                            .items
                            .last()
                            .map(|t| t.contexts.join("+"))
                            .unwrap_or_default()
                    });
                    format!(
                        "Draft contexts {}",
                        if contexts.is_empty() { "-" } else { &contexts }
                    )
                }))
                .child(text(|| {
                    let variables = draft(|c| {
                        c.live_templates
                            .items
                            .last()
                            .map(|t| {
                                t.variables
                                    .iter()
                                    .map(|v| format!("{}={}", v.name, v.default))
                                    .collect::<Vec<_>>()
                                    .join("|")
                            })
                            .unwrap_or_default()
                    });
                    format!(
                        "Draft variables {}",
                        if variables.is_empty() {
                            "-"
                        } else {
                            &variables
                        }
                    )
                }))
                .child(text(|| {
                    let scheme = draft(|c| {
                        if c.file_templates.active_scheme.is_empty() {
                            "Default".to_owned()
                        } else {
                            c.file_templates.active_scheme.clone()
                        }
                    });
                    format!("Draft scheme {scheme}")
                }))
                .child(text(|| {
                    let scheme = store::editor_pref(|p| {
                        if p.customization.file_templates.active_scheme.is_empty() {
                            "Default".to_owned()
                        } else {
                            p.customization.file_templates.active_scheme.clone()
                        }
                    });
                    format!("Applied scheme {scheme}")
                }))
                .child(text(|| {
                    let includes = draft(|c| {
                        c.file_templates
                            .includes()
                            .iter()
                            .map(|i| format!("{}={}", i.name, i.text.replace('\n', "\\n")))
                            .collect::<Vec<_>>()
                            .join("|")
                    });
                    format!(
                        "Draft includes {}",
                        if includes.is_empty() {
                            "-".to_owned()
                        } else {
                            includes
                        }
                    )
                }))
                .child(text(|| {
                    let includes = store::editor_pref(|p| {
                        p.customization
                            .file_templates
                            .includes()
                            .iter()
                            .map(|i| format!("{}={}", i.name, i.text.replace('\n', "\\n")))
                            .collect::<Vec<_>>()
                            .join("|")
                    });
                    format!(
                        "Applied includes {}",
                        if includes.is_empty() {
                            "-".to_owned()
                        } else {
                            includes
                        }
                    )
                }))
                .child(text(|| {
                    let texts = draft(|c| {
                        c.file_templates
                            .items()
                            .iter()
                            .map(|t| t.file.text.clone())
                            .collect::<Vec<_>>()
                            .join("|")
                    });
                    format!("Draft file texts {texts}")
                }))
                .child(text(|| {
                    let names = draft(|c| {
                        c.file_templates
                            .items()
                            .iter()
                            .map(|t| t.name.clone())
                            .collect::<Vec<_>>()
                            .join("|")
                    });
                    format!("Draft file names {names}")
                }))
                .child(text(|| {
                    let names = store::editor_pref(|p| {
                        p.customization
                            .file_templates
                            .items()
                            .iter()
                            .map(|t| t.name.clone())
                            .collect::<Vec<_>>()
                            .join("|")
                    });
                    format!("Applied file names {names}")
                }))
                .child(text(|| {
                    let details = draft(|c| {
                        c.file_templates
                            .items()
                            .iter()
                            .map(|t| {
                                let children = t
                                    .children
                                    .iter()
                                    .map(|ch| format!("{}=>{}", ch.extension, ch.text))
                                    .collect::<Vec<_>>()
                                    .join(",");
                                format!(
                                    "{}:{}:{}:{}",
                                    t.name, t.file.text, t.file.extension, children
                                )
                            })
                            .collect::<Vec<_>>()
                            .join("|")
                    });
                    format!("Draft file details {details}")
                }))
                .child(text(|| {
                    let error = store::preference_error()
                        .map(|error| error.to_string())
                        .unwrap_or_default();
                    format!("Error {error}")
                })),
        )
        .child(when(store::show_settings_modal, move || {
            super::super::preference_page()
        }))
}

fn fixture() -> Headless {
    Headless::start(nsh_engine::EngineConfig {
        viewport: nsh_engine::Size::new(px(940.), px(1100.)),
        ..nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<SettingsFixture>())
    })
    .expect("Customization settings")
}

#[test]
fn live_templates_and_file_headers_share_the_settings_transaction() -> Result<(), String> {
    let mut ui = fixture();
    ui.wait_for("id:template-add")?;
    ui.press("id:template-add")?;
    ui.wait_for("Live Template")?;
    ui.press("Live Template")?;
    ui.type_text("id:customization.abbreviation", "logx")?;
    ui.type_text("id:customization.template_text", "log($END$)")?;
    ui.wait_for("Draft templates 6")?;
    ui.wait_for("Applied templates 5")?;
    ui.press("View files")?;
    ui.type_text("id:customization.header", "// header")?;
    ui.press("View live")?;
    ui.wait_for("Draft templates 6")?;
    ui.press("View files")?;
    assert_eq!(
        ui.screen().input_text("id:customization.header")?,
        Some("// header")
    );
    ui.press("Discard edits")?;
    ui.press("View files")?;
    assert_eq!(ui.screen().input_text("id:customization.header")?, Some(""));
    ui.wait_for("Draft templates 5")?;
    ui.press("View live")?;
    ui.press("id:template-copy")?;
    ui.press("Apply edits")?;
    ui.wait_for("Applied templates 6")?;
    ui.wait_for("Saved")?;
    Ok(())
}

#[test]
fn live_template_duplicate_generates_unique_abbreviations_and_reopens() -> Result<(), String> {
    let mut ui = fixture();
    ui.wait_for("id:template-add")?;
    ui.wait_for("Draft templates 5")?;
    assert_eq!(
        ui.screen().input_text("id:customization.abbreviation")?,
        Some("logd")
    );

    ui.press("id:template-copy")?;
    ui.wait_for("Draft templates 6")?;
    assert_eq!(
        ui.screen().input_text("id:customization.abbreviation")?,
        Some("logd_copy")
    );
    ui.press("id:template-copy")?;
    ui.wait_for("Draft templates 7")?;
    assert_eq!(
        ui.screen().input_text("id:customization.abbreviation")?,
        Some("logd_copy1")
    );
    ui.press("id:template-copy")?;
    ui.wait_for("Draft templates 8")?;
    assert_eq!(
        ui.screen().input_text("id:customization.abbreviation")?,
        Some("logd_copy2")
    );

    ui.press("✓  logd   ")?;
    assert_eq!(
        ui.screen().input_text("id:customization.abbreviation")?,
        Some("logd")
    );
    ui.press("id:template-copy")?;
    ui.wait_for("Draft templates 9")?;
    assert_eq!(
        ui.screen().input_text("id:customization.abbreviation")?,
        Some("logd_copy3")
    );
    ui.wait_for(
        "Draft placements logd@ArkTS|arkrow@ArkTS|clog@TypeScript|cout@C++|prln@Rust|logd_copy@ArkTS|logd_copy1@ArkTS|logd_copy2@ArkTS|logd_copy3@ArkTS",
    )?;

    ui.press("Apply edits")?;
    ui.wait_for("Applied templates 9")?;
    ui.wait_for("Saved")?;
    ui.press("Close settings")?;
    ui.press("View live")?;
    ui.wait_for("Draft templates 9")?;
    ui.wait_for(
        "Draft placements logd@ArkTS|arkrow@ArkTS|clog@TypeScript|cout@C++|prln@Rust|logd_copy@ArkTS|logd_copy1@ArkTS|logd_copy2@ArkTS|logd_copy3@ArkTS",
    )?;
    for (label, abbreviation) in [
        ("✓  logd_copy   ", "logd_copy"),
        ("✓  logd_copy1   ", "logd_copy1"),
        ("✓  logd_copy2   ", "logd_copy2"),
        ("✓  logd_copy3   ", "logd_copy3"),
    ] {
        ui.press(label)?;
        assert_eq!(
            ui.screen().input_text("id:customization.abbreviation")?,
            Some(abbreviation)
        );
    }
    Ok(())
}

#[test]
fn live_template_reformat_option_toggles_and_applies() -> Result<(), String> {
    let checked = |ui: &Headless| -> Result<bool, String> {
        Ok(ui
            .screen()
            .accessibility_state("id:customization.reformat")?
            .checked
            == Some(nsh_core::Checked::True))
    };
    let mut ui = fixture();
    ui.wait_for("id:template-add")?;
    ui.wait_for("Reformat according to style")?;
    ui.wait_for("id:customization.reformat")?;
    assert!(!checked(&ui)?);
    ui.press("id:customization.reformat")?;
    ui.wait_for("Unsaved")?;
    assert!(checked(&ui)?);
    ui.press("Apply edits")?;
    ui.wait_for("Saved")?;
    assert!(checked(&ui)?);
    ui.press("Close settings")?;
    ui.press("View live")?;
    ui.wait_for("id:customization.reformat")?;
    assert!(checked(&ui)?);
    Ok(())
}

#[test]
fn live_template_contexts_multiselect_escape_and_no_contexts() -> Result<(), String> {
    let mut ui = fixture();
    ui.wait_for("id:template-add")?;
    ui.press("id:template-add")?;
    ui.wait_for("Live Template")?;
    ui.press("Live Template")?;
    ui.wait_for("Draft templates 6")?;
    ui.wait_for("Draft contexts -")?;
    ui.wait_for("No applicable contexts")?;
    ui.type_text("id:customization.abbreviation", "ctx")?;
    ui.type_text("id:customization.template_text", "ctx($END$)")?;
    ui.press("id:customization.context")?;
    ui.wait_for("id:context-everywhere")?;
    ui.wait_for("id:context-arkts")?;
    ui.wait_for("id:context-javascript")?;
    ui.wait_for("id:context-typescript")?;
    ui.press("id:context-arkts")?;
    ui.press("id:context-typescript")?;
    ui.wait_for("Draft contexts arkts+typescript")?;
    ui.press_key("escape")?;
    ui.wait_for_gone("id:context-arkts", std::time::Duration::from_secs(1))?;
    ui.wait_for("ArkTS, TypeScript")?;
    assert_eq!(
        ui.screen().input_text("id:customization.abbreviation")?,
        Some("ctx")
    );
    ui.wait_for("Unsaved")?;
    ui.press("id:customization.context")?;
    ui.press("id:context-everywhere")?;
    ui.wait_for("Draft contexts *")?;
    ui.press_key("escape")?;
    ui.wait_for("Everywhere")?;
    ui.press("id:customization.context")?;
    ui.press("id:context-everywhere")?;
    ui.wait_for("Draft contexts -")?;
    ui.press_key("escape")?;
    ui.wait_for("No applicable contexts")?;
    ui.wait_for("id:customization.template_text")?;
    Ok(())
}

#[test]
fn live_template_variables_dialog_edits_reorders_validates_cancels_and_syncs() -> Result<(), String>
{
    let mut ui = fixture();
    ui.wait_for("id:template-add")?;
    ui.press("id:template-add")?;
    ui.wait_for("Live Template")?;
    ui.press("Live Template")?;
    ui.wait_for("Draft templates 6")?;
    assert!(!ui.screen().enabled("id:template-edit-variables")?);
    ui.type_text("id:customization.abbreviation", "hi")?;
    ui.type_text(
        "id:customization.template_text",
        "$GREET$ $WHO$ $GREET$ $END$",
    )?;
    ui.wait_for("Draft variables GREET=|WHO=")?;
    ui.wait_for("id:template-edit-variables")?;
    assert!(ui.screen().enabled("id:template-edit-variables")?);

    ui.press("id:template-edit-variables")?;
    ui.wait_for("id:variables-ok")?;
    assert_eq!(ui.screen().input_text("id:variable-name-0")?, Some("GREET"));
    assert_eq!(ui.screen().input_text("id:variable-name-1")?, Some("WHO"));
    assert_eq!(ui.screen().input_text("id:variable-default-0")?, Some(""));
    ui.type_text("id:variable-default-0", "Hello")?;
    ui.type_text("id:variable-default-1", "World")?;
    ui.press("id:variable-up-1")?;
    assert_eq!(ui.screen().input_text("id:variable-name-0")?, Some("WHO"));
    assert_eq!(
        ui.screen().input_text("id:variable-default-0")?,
        Some("World")
    );

    ui.clear("id:variable-name-0")?;
    ui.wait_for("id:variables-error")?;
    ui.press("id:variables-ok")?;
    ui.wait_for("id:variables-ok")?;
    ui.type_text("id:variable-name-0", "GREET")?;
    ui.wait_for("id:variables-error")?;
    ui.press("id:variables-cancel")?;
    ui.wait_for_gone("id:variables-ok", std::time::Duration::from_secs(1))?;
    ui.wait_for("Draft variables GREET=|WHO=")?;

    ui.press("id:template-edit-variables")?;
    ui.wait_for("id:variables-ok")?;
    assert_eq!(ui.screen().input_text("id:variable-name-0")?, Some("GREET"));
    assert_eq!(ui.screen().input_text("id:variable-default-0")?, Some(""));
    ui.type_text("id:variable-default-0", "Hello")?;
    ui.type_text("id:variable-default-1", "World")?;
    ui.press("id:variable-up-1")?;
    ui.press("id:variables-ok")?;
    ui.wait_for_gone("id:variables-ok", std::time::Duration::from_secs(1))?;
    ui.wait_for("Draft variables WHO=World|GREET=Hello")?;

    ui.clear("id:customization.template_text")?;
    ui.type_text("id:customization.template_text", "$GREET$ $END$")?;
    ui.wait_for("Draft variables GREET=Hello")?;
    ui.clear("id:customization.template_text")?;
    ui.type_text("id:customization.template_text", "plain $END$")?;
    ui.wait_for("Draft variables -")?;
    assert!(!ui.screen().enabled("id:template-edit-variables")?);
    Ok(())
}

#[test]
fn live_template_variable_rename_updates_body_and_validates_names() -> Result<(), String> {
    let mut ui = fixture();
    ui.wait_for("id:template-add")?;
    ui.press("id:template-add")?;
    ui.wait_for("Live Template")?;
    ui.press("Live Template")?;
    ui.wait_for("Draft templates 6")?;
    ui.type_text("id:customization.abbreviation", "greet")?;
    ui.type_text(
        "id:customization.template_text",
        "hi $WHO$ ${WHO} \\$WHO$ $END$",
    )?;
    ui.wait_for("Draft variables WHO=")?;
    ui.press("id:template-edit-variables")?;
    ui.wait_for("id:variables-ok")?;
    ui.clear("id:variable-name-0")?;
    ui.type_text("id:variable-name-0", "PERSON")?;
    ui.type_text("id:variable-default-0", "Dev")?;
    ui.press("id:variables-ok")?;
    ui.wait_for_gone("id:variables-ok", std::time::Duration::from_secs(1))?;
    ui.wait_for("Draft variables PERSON=Dev")?;
    assert_eq!(
        ui.screen().input_text("id:customization.template_text")?,
        Some("hi $PERSON$ ${PERSON} \\$WHO$ $END$")
    );
    Ok(())
}

#[test]
fn todo_child_dialog_validates_and_cancel_reverts_the_child_only() -> Result<(), String> {
    let mut ui = fixture();
    ui.wait_for("View rules")?;
    ui.press("View rules")?;
    ui.press("id:todo-pattern-add")?;
    ui.wait_for("id:todo-effect")?;
    ui.type_text("id:customization.pattern", "(")?;
    ui.press("id:todo-dialog-ok")?;
    ui.wait_for("id:todo-dialog-cancel")?;
    ui.press("id:todo-dialog-cancel")?;
    ui.wait_for("Saved")?;
    ui.press("id:todo-pattern-add")?;
    ui.type_text("id:customization.pattern", "BUG")?;
    ui.press("id:todo-dialog-ok")?;
    ui.wait_for("Unsaved")?;
    ui.press("id:todo-filter-add")?;
    ui.type_text("id:customization.name", "My bugs")?;
    ui.press("id:todo-dialog-ok")?;
    ui.wait_for("Use a unique filter name and select at least one pattern.")?;
    ui.press("id:todo-dialog-cancel")?;
    ui.wait_for("Unsaved")?;
    ui.press("Discard edits")?;
    ui.press("View rules")?;
    ui.wait_for("Saved")?;
    Ok(())
}

#[test]
fn child_file_and_scheme_overrides_are_reversible() -> Result<(), String> {
    let mut ui = fixture();
    ui.wait_for("View files")?;
    ui.press("View files")?;
    ui.press("id:template-child")?;
    ui.type_text("id:customization.extension", "test.ets")?;
    ui.wait_for("Unsaved")?;
    ui.press("id:template-remove")?;
    ui.wait_for("Saved")?;
    ui.press("View colors")?;
    ui.wait_for("id:scheme-preview")?;
    ui.press("Comments")?;
    let comment = ui
        .screen()
        .input_text("id:scheme-color")?
        .unwrap()
        .to_owned();
    ui.press("Inherit values from the scheme")?;
    ui.press("Bold")?;
    assert_eq!(
        ui.screen().input_text("id:scheme-color")?,
        Some(comment.as_str())
    );
    ui.press("View rules")?;
    ui.press("View colors")?;
    assert_eq!(
        ui.screen().input_text("id:scheme-color")?,
        Some(comment.as_str())
    );
    ui.press("Keywords")?;
    ui.clear("id:scheme-color")?;
    ui.type_text("id:scheme-color", "#3478E5")?;
    ui.press("View rules")?;
    ui.press("View colors")?;
    assert_eq!(ui.screen().input_text("id:scheme-color")?, Some("#3478E5"));
    ui.press("Discard edits")?;
    ui.wait_for("Saved")?;
    Ok(())
}

#[test]
fn keyword_overrides_have_language_boundaries_and_utf16_ranges() {
    let tint = EditorTint {
        language: "arkts".into(),
        role: "keyword".into(),
        color: "#3478E5".into(),
        background: "#FAFAFA".into(),
        stripe: "#EC781F".into(),
        bold: true,
        italic: true,
        underline: true,
    };
    let styles = |language| {
        crate::highlighter::preview_styles(
            language,
            "😀 let",
            vec![PluginHighlight {
                range: 5..8,
                scope: "keyword".into(),
            }],
            std::slice::from_ref(&tint),
        )
    };
    assert!(styles("typescript").is_empty());
    let rendered = styles("arkts");
    let (range, style) = rendered.first().unwrap();
    assert_eq!(range.start.column, 3);
    assert_eq!(range.end.column, 6);
    assert_eq!(style.color, Hsla::parse_hex("#3478E5").unwrap());
    assert_eq!(style.background, Hsla::parse_hex("#FAFAFA").ok());
    assert_eq!(style.stripe, Hsla::parse_hex("#EC781F").ok());
    assert!(
        crate::plugins::syntax_decoration(*range, *style)
            .overview_ruler
            .is_some()
    );
    assert!(style.bold && style.italic && style.underline);
}

#[component]
fn ValidationFixture() -> impl IntoElement {
    crate::i18n::init_i18n(crate::LanguageOption::En);
    let mut preferences = CustomizationPreferences::default();
    validate(&preferences).unwrap();
    let template = &mut preferences.file_templates.items[0];
    template.children.push(template.file.clone());
    assert!(validate(&preferences).is_err());
    preferences.file_templates.items[0].children.clear();
    preferences.file_templates.items[0].file.text = "#parse(\"Missing\")".into();
    assert!(validate(&preferences).is_err());
    preferences.file_templates.items[0].file.text.clear();
    preferences.file_templates.includes = vec![FileTemplateInclude {
        name: "Loop".into(),
        text: "#parse(\"Loop\")".into(),
    }];
    assert!(validate(&preferences).is_err());
    preferences.file_templates.includes[0].text = "snippet".into();
    assert!(validate(&preferences).is_ok());
    preferences
        .file_templates
        .includes
        .push(FileTemplateInclude {
            name: "Loop".into(),
            text: String::new(),
        });
    assert!(validate(&preferences).is_err());
    preferences.file_templates.includes.pop();
    assert!(preferences.file_templates.create_scheme("Project"));
    assert!(validate(&preferences).is_ok());
    preferences.file_templates.schemes[0].name = "Default".into();
    assert!(validate(&preferences).is_err());
    preferences.file_templates.schemes[0].name = "Project".into();
    preferences.file_templates.select_scheme("");
    preferences.file_templates.items[0].file.text = "#parse(\"Loop\")".into();
    preferences.file_templates.includes[0].text = "snippet".into();
    assert!(validate(&preferences).is_ok());
    preferences.file_templates.active_scheme = "Missing".into();
    assert!(validate(&preferences).is_err());
    preferences.file_templates.active_scheme.clear();
    preferences.file_templates.items[0].file.text.clear();
    preferences.file_templates.includes.clear();
    let mut rules = TodoRules::default();
    rules.filters.push(TodoFilter {
        name: "Outstanding".into(),
        patterns: vec!["missing".into()],
    });
    assert!(todo::validate(&rules).is_err());
    rules.filters[0].patterns[0] = rules.rules[1].pattern.clone();
    preferences.todo = Some(rules);
    validate(&preferences).unwrap();
    let template = |contexts: &[&str], abbreviation: &str| LiveTemplate {
        group: "ArkTS".into(),
        contexts: contexts.iter().map(|c| (*c).to_owned()).collect(),
        abbreviation: abbreviation.into(),
        text: "x".into(),
        ..Default::default()
    };
    let mut live = CustomizationPreferences::default();
    live.live_templates.items.clear();
    live.live_templates.items.push(template(&["arkts"], "log"));
    live.live_templates
        .items
        .push(template(&["typescript"], "log"));
    live.live_templates.items.push(template(&[], "log"));
    validate(&live).unwrap();
    live.live_templates
        .items
        .push(template(&["typescript", "cpp"], "log"));
    assert!(validate(&live).is_err());
    live.live_templates.items.pop();
    let mut bad_vars = template(&["arkts"], "vars");
    bad_vars.variables = vec![
        open_deveco_core::model::LiveTemplateVariable {
            name: "A".into(),
            default: "x".into(),
        },
        open_deveco_core::model::LiveTemplateVariable {
            name: "A".into(),
            default: "y".into(),
        },
    ];
    live.live_templates.items.push(bad_vars);
    assert!(validate(&live).is_err());
    live.live_templates.items.pop();
    live.live_templates.items.pop();
    live.live_templates
        .items
        .push(template(&[EVERYWHERE_CONTEXT], "all"));
    live.live_templates.items.push(template(&["arkts"], "all"));
    assert!(validate(&live).is_err());

    // Repeated duplication from the same original produces distinct,
    // applicable abbreviations that pass preference validation.
    let source = template(&["arkts"], "logd");
    let mut copies = CustomizationPreferences::default();
    copies.live_templates.items.clear();
    copies.live_templates.items.push(source.clone());
    for _ in 0..3 {
        let mut copy = source.clone();
        copy.abbreviation = unique_live_template_abbreviation(
            &source.abbreviation,
            &source.contexts,
            &copies.live_templates.items,
        );
        copies.live_templates.items.push(copy);
    }
    let abbreviations: Vec<&str> = copies
        .live_templates
        .items
        .iter()
        .map(|item| item.abbreviation.as_str())
        .collect();
    assert_eq!(
        abbreviations,
        ["logd", "logd_copy", "logd_copy1", "logd_copy2"]
    );
    validate(&copies).unwrap();
    let mut overlapping = copies.clone();
    overlapping
        .live_templates
        .items
        .push(template(&["arkts"], "logd_copy"));
    assert!(validate(&overlapping).is_err());
    text("Validation complete")
}

#[test]
fn validation_rejects_duplicate_outputs_and_disallowed_pattern_references() -> Result<(), String> {
    let config = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<ValidationFixture>());
    let mut ui = Headless::start(config).expect("Template validation");
    ui.wait_for("Validation complete")?;
    Ok(())
}

#[test]
fn live_template_restore_button_is_scoped_to_missing_defaults() -> Result<(), String> {
    let mut ui = fixture();
    ui.wait_for("id:template-add")?;
    ui.wait_for("Draft templates 5")?;
    assert!(!ui.screen().enabled("id:template-restore")?);
    assert_eq!(
        ui.screen().accessibility_description("id:template-restore")?,
        Some(
            "Restores only missing default templates. Custom templates, groups, variables, contexts, and edits to existing templates are kept."
                .to_owned()
        )
    );

    // Edit a built-in default's text and variables.
    ui.clear("id:customization.template_text")?;
    ui.type_text(
        "id:customization.template_text",
        "console.debug($TAG$ $END$)",
    )?;
    ui.press("id:template-edit-variables")?;
    ui.wait_for("id:variables-ok")?;
    assert_eq!(ui.screen().input_text("id:variable-name-0")?, Some("TAG"));
    ui.type_text("id:variable-default-0", "tag")?;
    ui.press("id:variables-ok")?;
    ui.wait_for_gone("id:variables-ok", std::time::Duration::from_secs(1))?;

    // Add a custom group and a custom template with variables and contexts.
    ui.press("id:template-add")?;
    ui.wait_for("Template Group…")?;
    ui.press("Template Group…")?;
    ui.wait_for("id:customization.group_name")?;
    ui.type_text("id:customization.group_name", "Logging")?;
    ui.press("id:template-group-ok")?;
    ui.wait_for_gone(
        "id:customization.group_name",
        std::time::Duration::from_secs(1),
    )?;
    ui.press("id:template-add")?;
    ui.wait_for("Live Template")?;
    ui.press("Live Template")?;
    ui.wait_for("Draft templates 6")?;
    ui.type_text("id:customization.abbreviation", "mylog")?;
    ui.type_text("id:customization.template_text", "log($VALUE$ $END$)")?;
    ui.press("id:template-edit-variables")?;
    ui.wait_for("id:variables-ok")?;
    ui.type_text("id:variable-default-0", "v")?;
    ui.press("id:variables-ok")?;
    ui.wait_for_gone("id:variables-ok", std::time::Duration::from_secs(1))?;
    ui.wait_for("Draft variables VALUE=v")?;
    ui.press("id:customization.context")?;
    ui.wait_for("id:context-typescript")?;
    ui.wait_for("id:context-cpp")?;
    ui.press("id:context-typescript")?;
    ui.press("id:context-cpp")?;
    ui.wait_for("Draft contexts typescript+cpp")?;
    ui.press_key("escape")?;
    ui.wait_for_gone("id:context-cpp", std::time::Duration::from_secs(1))?;
    ui.wait_for("C++, TypeScript")?;
    assert!(!ui.screen().enabled("id:template-restore")?);

    // Removing a built-in enables restore; custom items do not satisfy the
    // missing default.
    ui.press("✓  arkrow   ")?;
    ui.press("id:template-remove")?;
    ui.wait_for("Draft templates 5")?;
    assert!(ui.screen().enabled("id:template-restore")?);

    ui.press("id:template-restore")?;
    ui.wait_for("Draft templates 6")?;
    assert!(!ui.screen().enabled("id:template-restore")?);
    ui.wait_for("Draft groups ArkTS|TypeScript|C++|Rust|Logging")?;
    ui.wait_for(
        "Draft placements logd@ArkTS|clog@TypeScript|cout@C++|prln@Rust|mylog@Logging|arkrow@ArkTS",
    )?;

    // The restored default is the only addition; the custom template and the
    // edited default keep their text, variables and contexts.
    ui.press("✓  mylog   ")?;
    assert_eq!(
        ui.screen().input_text("id:customization.template_text")?,
        Some("log($VALUE$ $END$)")
    );
    ui.wait_for("C++, TypeScript")?;
    ui.press("id:template-edit-variables")?;
    ui.wait_for("id:variables-ok")?;
    assert_eq!(ui.screen().input_text("id:variable-default-0")?, Some("v"));
    ui.press("id:variables-cancel")?;
    ui.wait_for_gone("id:variables-ok", std::time::Duration::from_secs(1))?;

    ui.press("✓  logd   ")?;
    assert_eq!(
        ui.screen().input_text("id:customization.template_text")?,
        Some("console.debug($TAG$ $END$)")
    );
    ui.press("id:template-edit-variables")?;
    ui.wait_for("id:variables-ok")?;
    assert_eq!(ui.screen().input_text("id:variable-name-0")?, Some("TAG"));
    assert_eq!(
        ui.screen().input_text("id:variable-default-0")?,
        Some("tag")
    );
    ui.press("id:variables-cancel")?;
    ui.wait_for_gone("id:variables-ok", std::time::Duration::from_secs(1))?;
    Ok(())
}

#[test]
fn live_template_add_menu_offers_template_and_named_group() -> Result<(), String> {
    let mut ui = fixture();
    ui.wait_for("id:template-add")?;
    ui.wait_for("Draft templates 5")?;
    ui.wait_for("Saved")?;

    // Group checkboxes still toggle every template in that group.
    ui.press("role:checkbox[TypeScript]")?;
    ui.wait_for("–  clog   ")?;
    ui.press("role:checkbox[TypeScript]")?;
    ui.wait_for("✓  clog   ")?;
    ui.press("id:template-group-0")?;
    ui.wait_for("Saved")?;

    // Opening the add menu does not insert anything; escaping it keeps the
    // draft untouched.
    ui.press("id:template-add")?;
    ui.wait_for("Live Template")?;
    ui.wait_for("Template Group…")?;
    ui.wait_for("Draft templates 5")?;
    ui.press_key("escape")?;
    ui.wait_for_gone("Live Template", std::time::Duration::from_secs(1))?;
    ui.wait_for("Draft templates 5")?;
    ui.wait_for("Saved")?;

    // The menu highlights Live Template, so Enter enters a new template
    // draft, and cancelling edits discards that draft.
    ui.press("id:template-add")?;
    ui.wait_for("Live Template")?;
    ui.press_key("enter")?;
    ui.wait_for("Draft templates 6")?;
    ui.wait_for("Unsaved")?;
    ui.press_keys(&["k", "b", "d"])?;
    assert_eq!(
        ui.screen().input_text("id:customization.abbreviation")?,
        Some("kbd")
    );
    ui.type_text("id:customization.template_text", "kbd($END$)")?;
    ui.press("Discard edits")?;
    ui.wait_for("Draft templates 5")?;
    ui.wait_for("Saved")?;
    ui.press("View live")?;
    ui.wait_for("id:template-add")?;

    // The group dialog validates unique names and Cancel leaves the draft
    // unchanged.
    ui.press("id:template-add")?;
    ui.wait_for("Template Group…")?;
    ui.press("Template Group…")?;
    ui.wait_for("id:customization.group_name")?;
    ui.press("id:template-group-cancel")?;
    ui.wait_for_gone(
        "id:customization.group_name",
        std::time::Duration::from_secs(1),
    )?;
    ui.wait_for("Draft groups ArkTS|TypeScript|C++|Rust")?;

    ui.press("id:template-add")?;
    ui.wait_for("Template Group…")?;
    ui.press_key("down")?;
    ui.press_key("enter")?;
    ui.wait_for("id:customization.group_name")?;
    ui.type_text("id:customization.group_name", "ArkTS")?;
    ui.wait_for("Enter a unique group name.")?;
    assert!(!ui.screen().enabled("id:template-group-ok")?);
    ui.clear("id:customization.group_name")?;
    ui.type_text("id:customization.group_name", "Logging")?;
    ui.press("id:template-group-ok")?;
    ui.wait_for_gone(
        "id:customization.group_name",
        std::time::Duration::from_secs(1),
    )?;
    ui.wait_for("Draft groups ArkTS|TypeScript|C++|Rust|Logging")?;

    // A template added after choosing the new group belongs to it.
    ui.press("id:template-add")?;
    ui.wait_for("Live Template")?;
    ui.press("Live Template")?;
    ui.wait_for("Draft templates 6")?;
    ui.type_text("id:customization.abbreviation", "logx")?;
    ui.type_text("id:customization.template_text", "log($END$)")?;
    ui.wait_for(
        "Draft placements logd@ArkTS|arkrow@ArkTS|clog@TypeScript|cout@C++|prln@Rust|logx@Logging",
    )?;

    // A second group lets the template move without changing its language
    // context, and applied groups survive closing and reopening settings.
    ui.press("id:template-add")?;
    ui.wait_for("Template Group…")?;
    ui.press("Template Group…")?;
    ui.wait_for("id:customization.group_name")?;
    ui.press_keys(&["o", "t", "h", "e", "r"])?;
    ui.press_key("enter")?;
    ui.wait_for_gone(
        "id:customization.group_name",
        std::time::Duration::from_secs(1),
    )?;
    ui.wait_for("Draft groups ArkTS|TypeScript|C++|Rust|Logging|other")?;
    ui.press("Logging")?;
    ui.press("id:customization.group")?;
    ui.wait_for("role:menuitemradio[other]")?;
    ui.press("role:menuitemradio[other]")?;
    ui.wait_for(
        "Draft placements logd@ArkTS|arkrow@ArkTS|clog@TypeScript|cout@C++|prln@Rust|logx@other",
    )?;
    ui.press("Apply edits")?;
    ui.wait_for("Applied templates 6")?;
    ui.wait_for("Applied groups ArkTS|TypeScript|C++|Rust|Logging|other")?;
    ui.wait_for("Saved")?;
    ui.press("Close settings")?;
    ui.press("View live")?;
    ui.wait_for("id:template-add")?;
    ui.wait_for("Draft groups ArkTS|TypeScript|C++|Rust|Logging|other")?;
    ui.wait_for(
        "Draft placements logd@ArkTS|arkrow@ArkTS|clog@TypeScript|cout@C++|prln@Rust|logx@other",
    )?;
    Ok(())
}

#[test]
fn file_template_schemes_switch_edit_apply_and_cancel() -> Result<(), String> {
    let mut ui = fixture();
    ui.wait_for("View files")?;
    ui.press("View files")?;
    ui.wait_for("Draft scheme Default")?;
    ui.wait_for("Applied scheme Default")?;

    ui.press("id:template-scheme-add")?;
    ui.wait_for("id:customization.scheme_name")?;
    ui.type_text("id:customization.scheme_name", "Default")?;
    ui.wait_for("Enter a unique scheme name that is not Default.")?;
    assert!(!ui.screen().enabled("id:scheme-dialog-ok")?);
    ui.clear("id:customization.scheme_name")?;
    ui.type_text("id:customization.scheme_name", "Project")?;
    assert!(ui.screen().enabled("id:scheme-dialog-ok")?);
    ui.press("id:scheme-dialog-ok")?;
    ui.wait_for_gone("id:scheme-dialog-ok", std::time::Duration::from_secs(1))?;
    ui.wait_for("Draft scheme Project")?;
    ui.wait_for("Draft includes -")?;
    ui.wait_for("Unsaved")?;

    ui.type_text("id:customization.header", "// project header")?;
    ui.type_text("id:customization.template_text", "project body")?;
    assert_eq!(
        ui.screen().input_text("id:customization.template_text")?,
        Some("project body")
    );

    ui.press("id:customization.scheme")?;
    ui.wait_for("id:scheme-default")?;
    ui.press("id:scheme-default")?;
    ui.wait_for("Draft scheme Default")?;
    assert_eq!(ui.screen().input_text("id:customization.header")?, Some(""));
    assert_eq!(
        ui.screen().input_text("id:customization.template_text")?,
        Some("")
    );
    ui.type_text("id:customization.header", "// default header")?;

    ui.press("id:customization.scheme")?;
    ui.wait_for("id:scheme-Project")?;
    ui.press("id:scheme-Project")?;
    ui.wait_for("Draft scheme Project")?;
    assert_eq!(
        ui.screen().input_text("id:customization.header")?,
        Some("// project header")
    );
    assert_eq!(
        ui.screen().input_text("id:customization.template_text")?,
        Some("project body")
    );

    ui.press("Discard edits")?;
    ui.wait_for("Saved")?;
    ui.press("View files")?;
    ui.wait_for("Draft scheme Default")?;
    ui.wait_for("Applied scheme Default")?;
    assert_eq!(ui.screen().input_text("id:customization.header")?, Some(""));

    ui.press("id:template-scheme-add")?;
    ui.wait_for("id:customization.scheme_name")?;
    ui.type_text("id:customization.scheme_name", "Project")?;
    ui.press("id:scheme-dialog-ok")?;
    ui.wait_for_gone("id:scheme-dialog-ok", std::time::Duration::from_secs(1))?;
    ui.wait_for("Draft scheme Project")?;
    ui.type_text("id:customization.header", "// applied project")?;
    ui.press("Apply edits")?;
    ui.wait_for("Applied scheme Project")?;
    ui.wait_for("Saved")?;

    ui.press("Close settings")?;
    ui.press("View files")?;
    ui.wait_for("Draft scheme Project")?;
    assert_eq!(
        ui.screen().input_text("id:customization.header")?,
        Some("// applied project")
    );

    ui.press("id:template-scheme-remove")?;
    ui.wait_for("Draft scheme Default")?;
    ui.press("Apply edits")?;
    ui.wait_for("Applied scheme Default")?;
    ui.wait_for("Saved")?;
    Ok(())
}

#[test]
fn file_template_includes_edit_diagnose_and_apply() -> Result<(), String> {
    let mut ui = fixture();
    ui.wait_for("View files")?;
    ui.press("View files")?;
    ui.wait_for("Draft includes -")?;

    ui.press("id:include-add")?;
    ui.wait_for("Draft includes Include=")?;
    assert_eq!(
        ui.screen().input_text("id:customization.include_name")?,
        Some("Include")
    );
    ui.clear("id:customization.include_name")?;
    ui.type_text("id:customization.include_name", "Header")?;
    ui.type_text("id:customization.include_text", "// generated")?;
    ui.wait_for("Draft includes Header=// generated")?;

    ui.type_text("id:customization.template_text", "#parse(\"Header\")")?;
    assert_eq!(
        ui.screen().input_text("id:customization.template_text")?,
        Some("#parse(\"Header\")")
    );
    ui.clear("id:customization.template_text")?;
    ui.type_text("id:customization.template_text", "#parse(\"Missing\")")?;
    ui.wait_for("Missing include \"Missing\".")?;
    ui.press("Apply edits")?;
    ui.wait_for("Error invalid input: ArkTS File: Missing include \"Missing\".")?;
    ui.wait_for("Applied includes -")?;
    ui.wait_for("Unsaved")?;

    ui.clear("id:customization.template_text")?;
    ui.type_text("id:customization.template_text", "#parse(\"Header\")")?;
    ui.wait_for_gone(
        "id:template-include-error",
        std::time::Duration::from_secs(1),
    )?;
    ui.clear("id:customization.include_text")?;
    ui.type_text("id:customization.include_text", "#parse(\"Header\")")?;
    ui.wait_for("Cyclic include reference: Header -> Header.")?;
    ui.press("Apply edits")?;
    ui.wait_for("Error invalid input: ArkTS File: Cyclic include reference: Header -> Header.")?;

    ui.clear("id:customization.include_text")?;
    ui.type_text("id:customization.include_text", "// generated")?;
    ui.wait_for_gone(
        "id:template-include-error",
        std::time::Duration::from_secs(1),
    )?;
    ui.press("Apply edits")?;
    ui.wait_for("Applied includes Header=// generated")?;
    ui.wait_for("Saved")?;

    ui.clear("id:customization.template_text")?;
    ui.press("id:include-remove")?;
    ui.wait_for("Draft includes -")?;
    ui.press("Apply edits")?;
    ui.wait_for("Applied includes -")?;
    ui.wait_for("Saved")?;
    Ok(())
}

#[test]
fn file_template_copies_pick_unique_names_and_preserve_content() -> Result<(), String> {
    const DEFAULT_NAMES: &str =
        "ArkTS File|TypeScript File|C++ Source File|JSON5 File|JavaScript File|HML File|CSS File";
    let mut ui = fixture();
    ui.wait_for("View files")?;
    ui.press("View files")?;
    ui.wait_for(&format!("Draft file names {DEFAULT_NAMES}"))?;

    // Give the source template body content and a child file to duplicate.
    ui.type_text("id:customization.template_text", "ark body")?;
    ui.press("id:template-child")?;
    ui.type_text("id:customization.extension", "test.ets")?;
    ui.type_text("id:customization.template_text", "child body")?;
    ui.press("id:file-template-0")?;
    assert_eq!(
        ui.screen().input_text("id:customization.template_text")?,
        Some("ark body")
    );

    // First copy picks (2); copying that copy picks (3) rather than nesting.
    ui.press("id:template-copy")?;
    let after_first = format!("{DEFAULT_NAMES}|ArkTS File (2)");
    ui.wait_for(&format!("Draft file names {after_first}"))?;
    let details = |ui: &Headless| -> String {
        ui.screen()
            .texts()
            .into_iter()
            .find_map(|text| text.strip_prefix("Draft file details ").map(str::to_owned))
            .unwrap_or_default()
    };
    assert!(
        details(&ui).contains("ArkTS File (2):ark body:ets:test.ets=>child body"),
        "{}",
        details(&ui)
    );
    ui.press("id:template-copy")?;
    let after_copy_of_copy = format!("{after_first}|ArkTS File (3)");
    ui.wait_for(&format!("Draft file names {after_copy_of_copy}"))?;

    // Copying the original again collides with existing (2) and (3).
    ui.press("id:file-template-0")?;
    ui.press("id:template-copy")?;
    let after_second_original = format!("{after_copy_of_copy}|ArkTS File (4)");
    ui.wait_for(&format!("Draft file names {after_second_original}"))?;
    assert_eq!(
        ui.screen().input_text("id:customization.template_text")?,
        Some("ark body")
    );
    assert_eq!(
        ui.screen().input_text("id:customization.extension")?,
        Some("ets")
    );

    // Deleting the middle copy makes (2) available again.
    ui.press("id:file-template-7")?;
    ui.press("id:template-remove")?;
    let after_delete = format!("{DEFAULT_NAMES}|ArkTS File (3)|ArkTS File (4)");
    ui.wait_for(&format!("Draft file names {after_delete}"))?;

    ui.press("id:file-template-7")?;
    ui.press("id:template-copy")?;
    let after_reuse = format!("{after_delete}|ArkTS File (2)");
    ui.wait_for(&format!("Draft file names {after_reuse}"))?;

    // Repeated copying after reusing the gap advances to the next free name.
    ui.press("id:template-copy")?;
    let final_names = format!("{after_reuse}|ArkTS File (5)");
    ui.wait_for(&format!("Draft file names {final_names}"))?;
    assert!(
        details(&ui).contains("ArkTS File (5):ark body:ets:test.ets=>child body"),
        "{}",
        details(&ui)
    );

    // Validation accepts the unique names, and Apply/reopen keeps them.
    ui.press("Apply edits")?;
    ui.wait_for(&format!("Applied file names {final_names}"))?;
    ui.wait_for("Saved")?;
    ui.press("Close settings")?;
    ui.press("View files")?;
    ui.wait_for(&format!("Draft file names {final_names}"))?;
    ui.press("id:file-template-9")?;
    assert_eq!(
        ui.screen().input_text("id:customization.template_text")?,
        Some("ark body")
    );
    assert_eq!(
        ui.screen().input_text("id:customization.extension")?,
        Some("ets")
    );
    assert!(
        details(&ui).contains("ArkTS File (2):ark body:ets:test.ets=>child body"),
        "{}",
        details(&ui)
    );
    Ok(())
}

#[test]
fn child_file_template_copies_duplicate_within_parent_and_persist() -> Result<(), String> {
    const DEFAULT_NAMES: &str =
        "ArkTS File|TypeScript File|C++ Source File|JSON5 File|JavaScript File|HML File|CSS File";
    let mut ui = fixture();
    ui.wait_for("View files")?;
    ui.press("View files")?;
    ui.wait_for(&format!("Draft file names {DEFAULT_NAMES}"))?;

    ui.type_text("id:customization.template_text", "ark body")?;
    ui.press("id:template-child")?;
    ui.type_text("id:customization.extension", "ts")?;
    ui.type_text("id:customization.template_text", "child body")?;
    ui.press("id:file-template-0-child-0")?;
    assert_eq!(
        ui.screen().input_text("id:customization.extension")?,
        Some("ts")
    );

    let screen_text = |ui: &Headless, prefix: &str| -> String {
        ui.screen()
            .texts()
            .into_iter()
            .find_map(|text| text.strip_prefix(prefix).map(str::to_owned))
            .unwrap_or_default()
    };
    let details = |ui: &Headless| screen_text(ui, "Draft file details ");

    // Copying a selected child duplicates it inside the parent with a unique
    // extension instead of adding another top-level template.
    ui.press("id:template-copy")?;
    ui.wait_for(
        "text:/Draft file details ArkTS File:ark body:ets:ts=>child body,ts-2=>child body/",
    )?;
    assert_eq!(
        screen_text(&ui, "Draft file names "),
        DEFAULT_NAMES,
        "{}",
        details(&ui)
    );
    assert_eq!(
        ui.screen().input_text("id:customization.extension")?,
        Some("ts-2")
    );
    assert_eq!(
        ui.screen().input_text("id:customization.template_text")?,
        Some("child body")
    );

    // Copying the copied child advances the suffix without nesting it.
    ui.press("id:template-copy")?;
    ui.wait_for("text:/Draft file details ArkTS File:ark body:ets:ts=>child body,ts-2=>child body,ts-3=>child body/")?;
    assert_eq!(
        ui.screen().input_text("id:customization.extension")?,
        Some("ts-3")
    );

    // Copying the original child again reuses the next free suffix.
    ui.press("id:file-template-0-child-0")?;
    assert_eq!(
        ui.screen().input_text("id:customization.extension")?,
        Some("ts")
    );
    ui.press("id:template-copy")?;
    ui.wait_for("text:/Draft file details ArkTS File:ark body:ets:ts=>child body,ts-2=>child body,ts-3=>child body,ts-4=>child body/")?;
    assert_eq!(
        ui.screen().input_text("id:customization.extension")?,
        Some("ts-4")
    );

    // Parent copy still duplicates the whole template with unique name.
    ui.press("id:file-template-0")?;
    ui.press("id:template-copy")?;
    let final_names = format!("{DEFAULT_NAMES}|ArkTS File (2)");
    ui.wait_for(&format!("Draft file names {final_names}"))?;
    assert!(
        details(&ui).contains(
            "ArkTS File (2):ark body:ets:ts=>child body,ts-2=>child body,ts-3=>child body,ts-4=>child body"
        ),
        "{}",
        details(&ui)
    );
    assert_eq!(
        ui.screen().input_text("id:customization.extension")?,
        Some("ets")
    );
    assert_eq!(
        ui.screen().input_text("id:customization.template_text")?,
        Some("ark body")
    );

    // Validation accepts child copies, and Apply/reopen persists them.
    ui.press("Apply edits")?;
    ui.wait_for(&format!("Applied file names {final_names}"))?;
    ui.wait_for("Saved")?;
    ui.press("Close settings")?;
    ui.press("View files")?;
    ui.wait_for(&format!("Draft file names {final_names}"))?;
    assert!(
        details(&ui).contains(
            "ArkTS File:ark body:ets:ts=>child body,ts-2=>child body,ts-3=>child body,ts-4=>child body"
        ),
        "{}",
        details(&ui)
    );
    ui.press("id:file-template-0-child-1")?;
    assert_eq!(
        ui.screen().input_text("id:customization.extension")?,
        Some("ts-2")
    );
    assert_eq!(
        ui.screen().input_text("id:customization.template_text")?,
        Some("child body")
    );
    ui.press("id:file-template-7-child-3")?;
    assert_eq!(
        ui.screen().input_text("id:customization.extension")?,
        Some("ts-4")
    );
    Ok(())
}
