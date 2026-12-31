//! Project inspection and editor drafts share the settings window lifetime.
use super::{AppScreen, SettingsPage};
use crate::{projects::local, services::app_services};
use nsh_core::prelude::*;
use open_deveco_core::{CopyrightSettings, CoreResult, EditorHighlightStyle, LintRuleInfo};
use std::path::PathBuf;
pub(crate) mod profiles;
pub(crate) mod rule_docs;
pub(crate) mod scopes;
pub(crate) use profiles::{merge_profiles, persist_preferences};

#[derive(Default, Clone, PartialEq)]
pub(crate) struct Editor {
    pub copyright: CopyrightSettings,
    pub scope: String,
    pub words: String,
}

fn split(raw: &str) -> Vec<String> {
    raw.split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .collect()
}

impl Editor {
    fn load(root: &std::path::Path) -> CoreResult<Self> {
        let service = app_services().project;
        let copyright = service.load_copyright_settings(root)?;
        let words = service.load_spell_dictionary(root)?.join(", ");
        Ok(Self {
            scope: copyright.scope.join(", "),
            copyright,
            words,
        })
    }

    pub(crate) fn accepted(&self) -> Vec<String> {
        let mut seen = std::collections::BTreeSet::new();
        split(&self.words)
            .into_iter()
            .filter(|word| seen.insert(word.to_ascii_lowercase()))
            .collect()
    }

    pub(crate) fn header(&self) -> CopyrightSettings {
        CopyrightSettings {
            scope: split(&self.scope),
            ..self.copyright.clone()
        }
    }
}

#[derive(Default, Clone)]
pub(crate) struct Draft<T> {
    root: Option<PathBuf>,
    saved: T,
    pub value: T,
    pub error: Option<String>,
}

impl<T: PartialEq> Draft<T> {
    pub(crate) fn changed(&self) -> bool {
        self.value != self.saved
    }
}

fn load<T: Default + Clone + 'static>(
    read: impl FnOnce(&std::path::Path) -> CoreResult<T>,
) -> Signal<Draft<T>> {
    load_pair(move |root| {
        let value = read(root)?;
        Ok((value.clone(), value))
    })
}

fn load_pair<T: Default + Clone + 'static>(
    read: impl FnOnce(&std::path::Path) -> CoreResult<(T, T)>,
) -> Signal<Draft<T>> {
    let draft = local::<Draft<T>>();
    if draft.with_untracked(|d| d.root.is_none()) && super::current_screen() == AppScreen::Workspace
    {
        let root = super::current_project_root();
        let mut initial = Draft::default();
        match read(&root) {
            Ok((saved, value)) => {
                initial.saved = saved;
                initial.value = value;
            }
            Err(error) => initial.error = Some(super::format_err_detail(&error)),
        }
        initial.root = Some(root);
        draft.set(initial);
    }
    draft
}

pub(crate) fn editor() -> Signal<Draft<Editor>> {
    load(Editor::load)
}

pub(crate) fn inspections() -> Signal<Draft<Vec<LintRuleInfo>>> {
    load_pair(|root| {
        let saved = app_services().lsp.load_lint_rules(root)?;
        let mut value = saved.clone();
        profiles::honor_active_policy(&mut value);
        Ok((saved, value))
    })
}

/// Fold edited rules into the active profile snapshot before preferences are
/// persisted. Skip unloaded or failed drafts to avoid replacing a saved profile.
pub(crate) fn stage_inspections() {
    let root = super::current_project_root();
    let rules = local::<Draft<Vec<LintRuleInfo>>>();
    if rules.with_untracked(|draft| draft.root.as_ref() == Some(&root) && draft.error.is_none()) {
        profiles::sync_active(rules);
    }
}

/// Draft editor-only rendering style for one rule. Default follows severity.
pub(crate) fn highlight_style(code: &str) -> EditorHighlightStyle {
    super::draft_pref(|prefs| prefs.editor_highlight(code))
}

pub(crate) fn set_highlight_style(code: &str, style: EditorHighlightStyle) {
    super::edit_pref(|prefs| {
        if style == EditorHighlightStyle::Default {
            prefs.inspection_highlighting.remove(code);
        } else {
            prefs.inspection_highlighting.insert(code.to_owned(), style);
        }
    });
}

pub(crate) fn highlighting_changed() -> bool {
    super::state()
        .with(|s| s.pref_draft.inspection_highlighting != s.preferences.inspection_highlighting)
}

#[derive(Default, Clone)]
pub(crate) struct Environment {
    pub key: String,
    pub value: String,
    pub original: Option<(String, String)>,
}

impl Environment {
    fn changed(&self) -> bool {
        self.original.as_ref().map_or_else(
            || !self.key.is_empty() || !self.value.is_empty(),
            |(key, value)| self.key != *key || self.value != *value,
        )
    }

    pub(crate) fn valid(&self) -> bool {
        !self.key.is_empty()
            && !self.key.starts_with(|c: char| c.is_ascii_digit())
            && self
                .key
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_')
            && !self.value.contains('\0')
    }
}

pub(crate) fn environment() -> Signal<Environment> {
    local()
}

// Include a valid pending entry when Apply/OK is pressed without Add.
pub(crate) fn stage_terminal() {
    let draft = environment().get_untracked();
    if !draft.valid() || !draft.changed() {
        return;
    }
    super::edit_pref(|p| {
        if let Some((old, _)) = draft.original {
            p.terminal_env.remove(&old);
        }
        p.terminal_env.insert(draft.key, draft.value);
    });
    environment().set(Environment::default());
}

#[derive(Clone, Default)]
struct Refresh(bool);

pub(crate) fn begin() {
    cancel();
}

pub(crate) fn cancel() {
    local::<Draft<Editor>>().set(Draft::default());
    local::<Draft<Vec<LintRuleInfo>>>().set(Draft::default());
    rule_docs::reset();
    scopes::reset_selection();
    environment().set(Environment::default());
    if highlighting_changed() {
        super::state().update(|s| {
            s.pref_draft.inspection_highlighting = s.preferences.inspection_highlighting.clone();
        });
    }
}

/// Restore one page's draft to its last applied state without touching the
/// drafts owned by other Settings pages.
pub(crate) fn revert(page: SettingsPage) {
    match page {
        SettingsPage::Editor => {
            local::<Draft<Editor>>().update(|draft| {
                draft.value = draft.saved.clone();
                draft.error = None;
            });
        }
        SettingsPage::Inspections => {
            super::state().update(|s| {
                s.pref_draft.inspection_profiles = s.preferences.inspection_profiles.clone();
                s.pref_draft.inspection_highlighting =
                    s.preferences.inspection_highlighting.clone();
                s.pref_draft.inspection_scopes = s.preferences.inspection_scopes.clone();
            });
            local::<Draft<Vec<LintRuleInfo>>>().update(|draft| {
                let mut value = draft.saved.clone();
                profiles::honor_active_policy(&mut value);
                draft.value = value;
                draft.error = None;
            });
            scopes::reset_selection();
        }
        SettingsPage::Terminal => {
            environment().set(Environment::default());
        }
        _ => {}
    }
}

pub(crate) fn changed(page: SettingsPage) -> bool {
    match page {
        SettingsPage::Editor => local::<Draft<Editor>>().with(Draft::changed),
        SettingsPage::Inspections => {
            local::<Draft<Vec<LintRuleInfo>>>().with(Draft::changed)
                || profiles::changed()
                || highlighting_changed()
                || scopes::changed()
        }
        SettingsPage::Terminal => environment().with(Environment::changed),
        _ => false,
    }
}

fn validate_root<T: PartialEq>(draft: &Draft<T>) -> Result<(), String> {
    if !draft.changed() {
        return Ok(());
    }
    if let Some(issue) = &draft.error {
        return Err(issue.clone());
    }
    if super::current_screen() != AppScreen::Workspace
        || draft.root.as_ref() != Some(&super::current_project_root())
    {
        return Err(nsh_core::t!("settings.quality_project"));
    }
    Ok(())
}

pub(crate) fn validate() -> Result<(), String> {
    if environment().with_untracked(|draft| draft.changed() && !draft.valid()) {
        return Err(nsh_core::t!("prefs.env_invalid"));
    }
    local::<Draft<Editor>>().with_untracked(validate_root)?;
    local::<Draft<Vec<LintRuleInfo>>>().with_untracked(|draft| {
        if (profiles::changed() || scopes::changed())
            && (super::current_screen() != AppScreen::Workspace
                || draft.root.as_ref() != Some(&super::current_project_root()))
        {
            return Err(nsh_core::t!("settings.quality_project"));
        }
        validate_root(draft)
    })
}

pub(crate) fn commit() -> Result<(), String> {
    let service = app_services();
    let editor = local::<Draft<Editor>>();
    let rules = local::<Draft<Vec<LintRuleInfo>>>();
    let mut edits = editor.get_untracked();
    let mut lint = rules.get_untracked();
    let root = super::current_project_root();
    let header = edits.saved.header() != edits.value.header();
    let words = edits.saved.words != edits.value.words;
    let lint_changed = lint.changed();
    let mut saved_header = false;
    let mut saved_words = false;
    let mut persist = || -> CoreResult<()> {
        if header {
            service
                .project
                .save_copyright_settings(&root, &edits.value.header())?;
            saved_header = true;
        }
        if words {
            service
                .project
                .save_spell_dictionary(&root, &split(&edits.value.words))?;
            saved_words = true;
        }
        if lint_changed {
            let path = service.lsp.save_lint_rules(&root, &lint.value)?;
            super::files_written(&[path]);
        }
        Ok(())
    };
    if let Err(err) = persist() {
        let mut message = super::format_err_detail(&err);
        if saved_words
            && let Err(e) = service
                .project
                .save_spell_dictionary(&root, &split(&edits.saved.words))
        {
            message.push_str(&format!("\n{e}"));
        }
        if saved_header
            && let Err(e) = service
                .project
                .save_copyright_settings(&root, &edits.saved.header())
        {
            message.push_str(&format!("\n{e}"));
        }
        return Err(message);
    }
    if edits.changed() {
        edits.saved = edits.value.clone();
        editor.set(edits);
    }
    if lint_changed {
        lint.saved = lint.value.clone();
        rules.set(lint);
    }
    if words
        || lint_changed
        || super::draft_pref(|p| p.spell_enabled) != super::preferences().spell_enabled
    {
        local::<Refresh>().set(Refresh(true));
    }
    Ok(())
}

pub(crate) fn refresh() {
    if local::<Refresh>().with_untracked(|r| r.0) {
        local::<Refresh>().set(Refresh(false));
        super::lsp::refresh_inspections();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[component]
    fn FailedQualitySave() -> impl IntoElement {
        use open_deveco_core::DiagnosticSeverity;
        crate::i18n::init_i18n(crate::LanguageOption::En);
        crate::store::seed_plugin_editor();
        begin();
        let form = editor();
        form.update(|d| {
            d.value.words = "OpenHarmony".into();
            d.value.copyright.author = "Contributor".into();
        });
        let rules = inspections();
        rules.update(|d| {
            d.error = None;
            d.value.push(LintRuleInfo {
                code: "arkts-no-var".into(),
                group: "ArkTS".into(),
                enabled: true,
                severity: DiagnosticSeverity::Hint,
                default_severity: DiagnosticSeverity::Warning,
                default_enabled: true,
                scopes: Vec::new(),
            });
        });
        assert!(validate().is_ok());
        // The UI fallback host does not support writing a lint policy.
        assert!(commit().is_err());
        assert!(changed(SettingsPage::Editor));
        assert!(changed(SettingsPage::Inspections));
        assert_eq!(form.get_untracked().value.words, "OpenHarmony");
        assert!(form.get_untracked().saved.copyright.author.is_empty());
        crate::store::state().update(|s| s.project.root.push("other-project"));
        assert!(validate().is_err());
        cancel();
        assert!(!changed(SettingsPage::Editor));
        assert!(!changed(SettingsPage::Inspections));
        text("Draft retained until cancel")
    }

    #[component]
    fn HighlightPreferenceFixture() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::LanguageOption::En);
        crate::plugins::initialize();
        crate::store::seed_plugin_editor();
        crate::store::select_settings_page(SettingsPage::Inspections);
        let done = signal(false);
        view()
            .size_full()
            .flex_col()
            .child(crate::controls::secondary_button(
                "Exercise highlight preference",
                move || {
                    // Reset any saved value from an earlier test/baseline.
                    set_highlight_style("arkts-no-var", EditorHighlightStyle::Default);
                    crate::store::close_settings_modal();
                    crate::store::select_settings_page(SettingsPage::Inspections);
                    assert_eq!(
                        highlight_style("arkts-no-var"),
                        EditorHighlightStyle::Default
                    );
                    assert!(!highlighting_changed());

                    set_highlight_style("arkts-no-var", EditorHighlightStyle::Hint);
                    assert_eq!(highlight_style("arkts-no-var"), EditorHighlightStyle::Hint);
                    assert!(highlighting_changed());
                    assert!(changed(SettingsPage::Inspections));
                    assert!(crate::store::settings_page_modified(
                        SettingsPage::Inspections
                    ));

                    // Apply writes IDE preferences only; code-linter rules
                    // and their severities are not persisted by this change.
                    crate::store::apply_toolchain_draft();
                    assert_eq!(
                        crate::store::preferences()
                            .inspection_highlighting
                            .get("arkts-no-var"),
                        Some(&EditorHighlightStyle::Hint)
                    );
                    assert!(!highlighting_changed());
                    assert!(!crate::store::settings_page_modified(
                        SettingsPage::Inspections
                    ));

                    // Reopening reads the saved override; resetting follows
                    // severity again and Cancel discards the draft change.
                    crate::store::close_settings_modal();
                    crate::store::select_settings_page(SettingsPage::Inspections);
                    assert_eq!(highlight_style("arkts-no-var"), EditorHighlightStyle::Hint);
                    set_highlight_style("arkts-no-var", EditorHighlightStyle::Default);
                    assert!(highlighting_changed());
                    crate::store::close_settings_modal();
                    assert_eq!(
                        crate::store::preferences().editor_highlight("arkts-no-var"),
                        EditorHighlightStyle::Hint
                    );
                    crate::store::select_settings_page(SettingsPage::Inspections);
                    assert_eq!(highlight_style("arkts-no-var"), EditorHighlightStyle::Hint);
                    done.set(true);
                },
            ))
            .child(when(
                move || done.get(),
                || text("Highlight preference verified"),
            ))
    }

    #[test]
    fn highlight_preferences_apply_and_cancel_without_touching_lint_rules() -> Result<(), String> {
        let mut ui = nsh_testing::Headless::start(nsh_engine::EngineConfig::new(
            nsh_testing::windowed_root::<HighlightPreferenceFixture>(),
        ))
        .expect("highlight preferences");
        ui.wait_for("Exercise highlight preference")?;
        ui.press("Exercise highlight preference")?;
        ui.wait_for("Highlight preference verified")
    }

    #[test]
    fn failed_policy_keeps_editor_drafts_and_stale_project_cannot_apply() -> Result<(), String> {
        let mut ui = nsh_testing::Headless::start(nsh_engine::EngineConfig::new(
            nsh_testing::windowed_root::<FailedQualitySave>(),
        ))
        .expect("Quality drafts");
        ui.wait_for("Draft retained until cancel")
    }
}
