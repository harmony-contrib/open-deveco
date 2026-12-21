use super::*;
use nsh_testing::Headless;
use open_deveco_core::PluginHighlight;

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
    let mut rules = TodoRules::default();
    rules.filters.push(TodoFilter {
        name: "Outstanding".into(),
        patterns: vec!["missing".into()],
    });
    assert!(todo::validate(&rules).is_err());
    rules.filters[0].patterns[0] = rules.rules[1].pattern.clone();
    preferences.todo = Some(rules);
    validate(&preferences).unwrap();
    text("Validation complete")
}

#[test]
fn validation_rejects_duplicate_outputs_and_disallowed_pattern_references() -> Result<(), String> {
    let config = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<ValidationFixture>());
    let mut ui = Headless::start(config).expect("Template validation");
    ui.wait_for("Validation complete")?;
    Ok(())
}
