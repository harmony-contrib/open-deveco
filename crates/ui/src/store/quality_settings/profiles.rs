//! Inactive profile snapshots stay in local preferences. Selecting a profile
//! is only a draft change until Apply writes the standard workspace rule file.
use super::*;
use crate::store;
use open_deveco_core::{
    CoreError, IdePreferences,
    model::{InspectionOverrides, InspectionProfile, InspectionProfiles},
};

type Rules = Signal<Draft<Vec<LintRuleInfo>>>;

pub(super) fn changed() -> bool {
    store::state().with(|s| s.preferences.inspection_profiles != s.pref_draft.inspection_profiles)
}

pub(crate) fn current() -> InspectionProfiles {
    let root = store::current_project_root();
    store::draft_pref(|p| {
        p.inspection_profiles
            .get(&root)
            .cloned()
            .unwrap_or_default()
    })
}

fn edit(next: InspectionProfiles) {
    let root = store::current_project_root();
    store::edit_pref(|p| {
        if next == InspectionProfiles::default() {
            p.inspection_profiles.remove(&root);
        } else {
            p.inspection_profiles.insert(root, next);
        }
    });
}

fn overrides(rules: &[LintRuleInfo]) -> InspectionOverrides {
    rules
        .iter()
        .filter(|r| r.enabled != r.default_enabled || r.severity != r.default_severity)
        .map(|r| (r.code.clone(), (r.enabled, r.severity)))
        .collect()
}

fn slot<'a>(
    profiles: &'a mut InspectionProfiles,
    id: &InspectionProfile,
) -> Option<&'a mut InspectionOverrides> {
    match id {
        InspectionProfile::Project => Some(&mut profiles.project),
        InspectionProfile::Default => Some(&mut profiles.default_rules),
        InspectionProfile::Named(name) => profiles.named.get_mut(name),
    }
}

fn apply(rules: Rules, snapshot: InspectionOverrides) {
    rules.update(|draft| {
        for rule in &mut draft.value {
            (rule.enabled, rule.severity) = snapshot
                .get(&rule.code)
                .copied()
                .unwrap_or((rule.default_enabled, rule.default_severity));
        }
    });
}

fn park(profiles: &mut InspectionProfiles, rules: Rules) {
    let id = profiles.active.clone();
    if let Some(snapshot) = slot(profiles, &id) {
        *snapshot = rules.with_untracked(|draft| overrides(&draft.value));
    }
}

pub(crate) fn select(rules: Rules, id: InspectionProfile) {
    let mut profiles = current();
    if profiles.active == id {
        return;
    }
    let Some(snapshot) = slot(&mut profiles, &id).map(std::mem::take) else {
        return;
    };
    park(&mut profiles, rules);
    profiles.active = id;
    apply(rules, snapshot);
    edit(profiles);
}

pub(crate) fn name_available(raw: &str) -> bool {
    let candidate = raw.trim().to_lowercase();
    !candidate.is_empty()
        && !candidate.chars().any(char::is_control)
        && candidate.chars().count() <= 100
        && ![
            "project default",
            "default",
            nsh_core::t!("editor_options.project").as_str(),
            nsh_core::t!("editor_options.default").as_str(),
        ]
        .iter()
        .any(|s| s.to_lowercase() == candidate)
        && !current()
            .named
            .keys()
            .any(|key| key.to_lowercase() == candidate)
}

pub(crate) fn create(rules: Rules, raw: &str, rename: bool) {
    if !name_available(raw) {
        return;
    }
    let mut profiles = current();
    let name = raw.trim().to_owned();
    if rename {
        let InspectionProfile::Named(old) = &profiles.active else {
            return;
        };
        profiles.named.remove(old);
    } else {
        park(&mut profiles, rules);
    }
    profiles.named.insert(name.clone(), Default::default());
    profiles.active = InspectionProfile::Named(name);
    edit(profiles);
}

pub(crate) fn delete(rules: Rules) {
    let mut profiles = current();
    let InspectionProfile::Named(name) = &profiles.active else {
        return;
    };
    profiles.named.remove(name);
    profiles.active = InspectionProfile::Project;
    apply(rules, std::mem::take(&mut profiles.project));
    edit(profiles);
}

/// Merge other workspaces' changes while preserving this window's local draft.
pub(crate) fn merge_profiles(
    draft: &mut IdePreferences,
    previous: &IdePreferences,
    incoming: &IdePreferences,
) {
    let before = &previous.inspection_profiles;
    let updated = &incoming.inspection_profiles;
    let pending = &mut draft.inspection_profiles;
    for root in before.keys().chain(updated.keys()) {
        if pending.get(root) == before.get(root) {
            if let Some(value) = updated.get(root) {
                pending.insert(root.clone(), value.clone());
            } else {
                pending.remove(root);
            }
        }
    }
}

/// If persisting the selected profile fails after the effective rules were
/// written, restore the previous policy and keep the user's edits available.
pub(crate) fn persist_preferences(persist: impl FnOnce() -> CoreResult<()>) -> CoreResult<()> {
    let rules = local::<Draft<Vec<LintRuleInfo>>>();
    let previous = rules.get_untracked();
    super::commit().map_err(CoreError::InvalidInput)?;
    if let Err(error) = persist() {
        if previous.changed() {
            let result = app_services()
                .lsp
                .save_lint_rules(&store::current_project_root(), &previous.saved);
            rules.set(previous);
            match result {
                Ok(path) => store::files_written(&[path]),
                Err(rollback) => return Err(CoreError::Internal(format!("{error}\n{rollback}"))),
            }
        }
        return Err(error);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::set_app_services;
    use open_deveco_core::{
        AppServices, Diagnostic, DiagnosticSeverity::*, LanguageId, LspService,
    };
    use std::{
        path::Path,
        sync::{Arc, Mutex},
    };

    struct Policy(Mutex<Vec<LintRuleInfo>>);

    impl LspService for Policy {
        fn name(&self) -> &'static str {
            "inspection profile fixture"
        }
        fn open_document(&self, _: &Path, _: LanguageId, _: &str) -> CoreResult<()> {
            Ok(())
        }
        fn lint_document(&self, _: &Path, _: &str) -> CoreResult<Vec<Diagnostic>> {
            Ok(Vec::new())
        }
        fn format_document(&self, _: &Path, text: &str) -> CoreResult<String> {
            Ok(text.into())
        }
        fn load_lint_rules(&self, _: &Path) -> CoreResult<Vec<LintRuleInfo>> {
            Ok(self.0.lock().unwrap().clone())
        }
        fn save_lint_rules(&self, root: &Path, rules: &[LintRuleInfo]) -> CoreResult<PathBuf> {
            *self.0.lock().unwrap() = rules.to_vec();
            Ok(root.join("code-linter.json5"))
        }
    }
    struct Restore(AppServices);
    impl Drop for Restore {
        fn drop(&mut self) {
            set_app_services(self.0.clone());
        }
    }

    #[component]
    fn ProfileFixture() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::LanguageOption::En);
        crate::plugins::initialize();
        store::seed_plugin_editor();
        store::select_settings_page(SettingsPage::Inspections);
        let done = signal(false);
        view()
            .size_full()
            .flex_col()
            .child(crate::controls::secondary_button(
                "Exercise transaction",
                move || {
                    let draft = super::super::inspections();
                    assert_eq!(draft.get_untracked().value[0].severity, Error);
                    select(draft, InspectionProfile::Default);
                    assert_eq!(draft.get_untracked().value[0].severity, Warning);
                    create(draft, "Mobile", false);
                    assert!(!name_available(" mobile "));
                    create(draft, "Native", true);
                    assert_eq!(current().active, InspectionProfile::Named("Native".into()));
                    draft.update(|d| d.value[0].severity = Hint);
                    assert!(super::super::validate().is_ok());
                    let disk = || {
                        app_services()
                            .lsp
                            .load_lint_rules(&store::current_project_root())
                            .unwrap()[0]
                            .severity
                    };
                    assert_eq!(disk(), Error);
                    assert!(
                        persist_preferences(|| Err(CoreError::Internal("not persisted".into())))
                            .is_err()
                    );
                    assert_eq!(disk(), Error);
                    assert_eq!(draft.get_untracked().value[0].severity, Hint);
                    assert!(store::settings_page_modified(SettingsPage::Inspections));
                    store::apply_toolchain_draft();
                    assert_eq!(disk(), Hint);
                    assert!(!store::settings_page_modified(SettingsPage::Inspections));
                    store::close_settings_modal();
                    store::select_settings_page(SettingsPage::Inspections);
                    let draft = super::super::inspections();
                    assert_eq!(current().active, InspectionProfile::Named("Native".into()));
                    assert_eq!(draft.get_untracked().value[0].severity, Hint);
                    delete(draft);
                    assert_eq!(draft.get_untracked().value[0].severity, Error);
                    store::close_settings_modal();
                    store::select_settings_page(SettingsPage::Inspections);
                    assert_eq!(current().active, InspectionProfile::Named("Native".into()));
                    let draft = super::super::inspections();
                    delete(draft);
                    store::apply_toolchain_draft();
                    assert_eq!(disk(), Error);
                    assert_eq!(current(), InspectionProfiles::default());
                    done.set(true);
                },
            ))
            .child(when(
                move || done.get(),
                || text("Profile transaction verified"),
            ))
    }
    #[test]
    fn inspection_profiles_apply_cancel_reopen_and_rollback_failed_persistence()
    -> Result<(), String> {
        let old = app_services();
        let _restore = Restore(old.clone());
        let rules = vec![LintRuleInfo {
            code: "arkts-no-var".into(),
            group: "ArkTS".into(),
            severity: Error,
            default_severity: Warning,
            enabled: true,
            default_enabled: true,
        }];
        set_app_services(AppServices {
            lsp: Arc::new(Policy(Mutex::new(rules))),
            ..old
        });
        let mut ui = nsh_testing::Headless::start(nsh_engine::EngineConfig::new(
            nsh_testing::windowed_root::<ProfileFixture>(),
        ))
        .expect("inspection profiles");
        ui.wait_for("Exercise transaction")?;
        ui.press("Exercise transaction")?;
        ui.wait_for("Profile transaction verified")
    }

    #[test]
    fn incoming_profiles_merge_around_independent_window_edits() {
        let previous = IdePreferences::default();
        let mut draft = previous.clone();
        let mut other = previous.clone();
        draft.inspection_profiles.insert(
            "mine".into(),
            InspectionProfiles {
                active: InspectionProfile::Default,
                ..Default::default()
            },
        );
        other.inspection_profiles.insert(
            "other".into(),
            InspectionProfiles {
                active: InspectionProfile::Default,
                ..Default::default()
            },
        );
        merge_profiles(&mut draft, &previous, &other);
        assert_eq!(draft.inspection_profiles.len(), 2);
        merge_profiles(&mut draft, &other, &previous);
        assert_eq!(draft.inspection_profiles.len(), 1);
        assert!(draft.inspection_profiles.contains_key(Path::new("mine")));
    }
}
