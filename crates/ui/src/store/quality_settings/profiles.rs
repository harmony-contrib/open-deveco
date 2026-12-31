//! Inactive profile snapshots stay in local preferences. Selecting a profile
//! is only a draft change until Apply writes the standard workspace rule file.
use super::*;
use crate::store;
use open_deveco_core::{
    CoreError, IdePreferences,
    model::{
        InspectionOverrides, InspectionProfile, InspectionProfileDocument, InspectionProfiles,
    },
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

fn capture(rules: &[LintRuleInfo], disable_new: bool) -> InspectionOverrides {
    rules
        .iter()
        .filter(|r| {
            disable_new
                || r.enabled != r.default_enabled
                || r.severity != r.default_severity
                || !r.scopes.is_empty()
        })
        .map(|r| {
            (
                r.code.clone(),
                open_deveco_core::model::InspectionRuleOverride {
                    enabled: r.enabled,
                    severity: r.severity,
                    scopes: r.scopes.clone(),
                },
            )
        })
        .collect()
}

fn known_codes(rules: Rules) -> std::collections::BTreeSet<String> {
    rules.with_untracked(|draft| draft.value.iter().map(|rule| rule.code.clone()).collect())
}

/// Replace known rule overrides while preserving rules unknown to this project.
fn merge_snapshot(
    slot: &mut InspectionOverrides,
    known: &std::collections::BTreeSet<String>,
    snapshot: InspectionOverrides,
) {
    slot.retain(|code, _| !known.contains(code));
    slot.extend(snapshot);
}

fn park(profiles: &mut InspectionProfiles, rules: Rules) {
    let id = profiles.active.clone();
    let disable_new = profiles.disable_new_rules(&id);
    let known = known_codes(rules);
    let snapshot = rules.with_untracked(|draft| capture(&draft.value, disable_new));
    if let Some(slot) = profiles.overrides_mut(&id) {
        merge_snapshot(slot, &known, snapshot);
    }
}

/// Keep a locked profile snapshot aligned with the edited rules so it
/// remembers which rules already existed. Unlocked profiles read the active
/// workspace file directly and only snapshot when switching away.
pub(crate) fn sync_active(rules: Rules) {
    let mut profiles = current();
    let id = profiles.active.clone();
    if !profiles.disable_new_rules(&id) {
        return;
    }
    let known = known_codes(rules);
    let next = rules.with_untracked(|draft| capture(&draft.value, true));
    let mut merged = profiles.overrides(&id).cloned().unwrap_or_default();
    merge_snapshot(&mut merged, &known, next);
    match profiles.overrides_mut(&id) {
        Some(slot) if *slot == merged => return,
        Some(slot) => *slot = merged,
        None => {
            let InspectionProfile::Named(name) = &id else {
                return;
            };
            profiles.named.insert(name.clone(), merged);
        }
    }
    edit(profiles);
}

/// Disable rules unknown to a locked profile unless the workspace already
/// configures them explicitly away from the engine default.
pub(crate) fn honor_active_policy(rules: &mut [LintRuleInfo]) {
    let profiles = current();
    let id = &profiles.active;
    if !profiles.disable_new_rules(id) {
        return;
    }
    let Some(snapshot) = profiles.overrides(id) else {
        return;
    };
    for rule in rules {
        if snapshot.contains_key(&rule.code) {
            continue;
        }
        if rule.enabled == rule.default_enabled
            && rule.severity == rule.default_severity
            && rule.scopes.is_empty()
        {
            rule.enabled = false;
            rule.severity = rule.default_severity;
        }
    }
}

fn apply(rules: Rules, snapshot: InspectionOverrides, disable_new: bool) {
    rules.update(|draft| {
        for rule in &mut draft.value {
            if let Some(saved) = snapshot.get(&rule.code) {
                rule.enabled = saved.enabled;
                rule.severity = saved.severity;
                rule.scopes = saved.scopes.clone();
            } else if disable_new {
                rule.enabled = false;
                rule.severity = rule.default_severity;
                rule.scopes.clear();
            } else {
                rule.enabled = rule.default_enabled;
                rule.severity = rule.default_severity;
                rule.scopes.clear();
            }
        }
    });
}

pub(crate) fn set_disable_new(rules: Rules, disable: bool) {
    let mut profiles = current();
    let id = profiles.active.clone();
    if profiles.disable_new_rules(&id) == disable {
        return;
    }
    profiles.set_disable_new_rules(&id, disable);
    let known = known_codes(rules);
    let next = rules.with_untracked(|draft| capture(&draft.value, disable));
    match profiles.overrides_mut(&id) {
        Some(slot) => merge_snapshot(slot, &known, next),
        None => {
            if let InspectionProfile::Named(name) = &id {
                profiles.named.insert(name.clone(), next);
            }
        }
    }
    edit(profiles);
}

pub(crate) fn select(rules: Rules, id: InspectionProfile) {
    let mut profiles = current();
    if profiles.active == id {
        return;
    }
    let disable_new = profiles.disable_new_rules(&id);
    let known = known_codes(rules);
    let Some(snapshot) = profiles.overrides_mut(&id).map(std::mem::take) else {
        return;
    };
    let unknown: InspectionOverrides = snapshot
        .iter()
        .filter(|(code, _)| !known.contains(*code))
        .map(|(code, value)| (code.clone(), value.clone()))
        .collect();
    park(&mut profiles, rules);
    profiles.active = id.clone();
    apply(rules, snapshot, disable_new);
    if !unknown.is_empty()
        && let Some(slot) = profiles.overrides_mut(&id)
    {
        *slot = unknown;
    }
    edit(profiles);
}

/// Why a profile name cannot be used, or `None` when it is free.
pub(crate) fn name_issue(raw: &str) -> Option<&'static str> {
    let candidate = raw.trim().to_lowercase();
    if candidate.is_empty()
        || candidate.chars().any(char::is_control)
        || candidate.chars().count() > 100
        || [
            "project default",
            "default",
            nsh_core::t!("editor_options.project").as_str(),
            nsh_core::t!("editor_options.default").as_str(),
        ]
        .iter()
        .any(|s| s.to_lowercase() == candidate)
    {
        return Some("editor_options.invalid_profile");
    }
    if current()
        .named
        .keys()
        .any(|key| key.to_lowercase() == candidate)
    {
        return Some("editor_options.profile_name_conflict");
    }
    None
}

pub(crate) fn name_available(raw: &str) -> bool {
    name_issue(raw).is_none()
}

fn portable_name(id: &InspectionProfile) -> String {
    match id {
        InspectionProfile::Project => "Project Default".into(),
        InspectionProfile::Default => "Default".into(),
        InspectionProfile::Named(name) => name.clone(),
    }
}

/// Snapshot the active profile including rule edits not yet applied, while
/// keeping unknown rule overrides already stored in that profile.
pub(crate) fn export_document(rules: Rules) -> InspectionProfileDocument {
    let profiles = current();
    let id = profiles.active.clone();
    let disable_new = profiles.disable_new_rules(&id);
    let mut overrides = profiles.overrides(&id).cloned().unwrap_or_default();
    let known = rules.with_untracked(|draft| {
        draft
            .value
            .iter()
            .map(|rule| rule.code.clone())
            .collect::<std::collections::BTreeSet<_>>()
    });
    overrides.retain(|code, _| !known.contains(code));
    let captured = rules.with_untracked(|draft| capture(&draft.value, disable_new));
    overrides.extend(captured);
    InspectionProfileDocument::from_overrides(portable_name(&id), disable_new, &overrides)
}

/// Add an imported named profile to the preferences draft and make it active.
/// Returns `false` without changes when the name is unavailable.
pub(crate) fn import_profile(
    rules: Rules,
    raw_name: &str,
    overrides: InspectionOverrides,
    disable_new: bool,
) -> bool {
    if name_issue(raw_name).is_some() {
        return false;
    }
    let name = raw_name.trim().to_owned();
    let mut profiles = current();
    park(&mut profiles, rules);
    profiles.named.insert(name.clone(), overrides.clone());
    profiles.set_disable_new_rules(&InspectionProfile::Named(name.clone()), disable_new);
    profiles.active = InspectionProfile::Named(name);
    apply(rules, overrides, disable_new);
    edit(profiles);
    true
}

pub(crate) fn create(rules: Rules, raw: &str, rename: bool) {
    if !name_available(raw) {
        return;
    }
    let mut profiles = current();
    let name = raw.trim().to_owned();
    if rename {
        let old = match &profiles.active {
            InspectionProfile::Named(old) => old.clone(),
            _ => return,
        };
        let snapshot = profiles.named.remove(&old).unwrap_or_default();
        let disable_new = profiles.named_disable_new.remove(&old).unwrap_or(false);
        profiles.named.insert(name.clone(), snapshot);
        profiles.set_disable_new_rules(&InspectionProfile::Named(name.clone()), disable_new);
        profiles.active = InspectionProfile::Named(name);
        edit(profiles);
        return;
    }
    park(&mut profiles, rules);
    let source = profiles.active.clone();
    let snapshot = profiles.overrides(&source).cloned().unwrap_or_default();
    let disable_new = profiles.disable_new_rules(&source);
    profiles.named.insert(name.clone(), snapshot);
    profiles.set_disable_new_rules(&InspectionProfile::Named(name.clone()), disable_new);
    profiles.active = InspectionProfile::Named(name);
    edit(profiles);
}

pub(crate) fn delete(rules: Rules) {
    let mut profiles = current();
    let InspectionProfile::Named(name) = profiles.active.clone() else {
        return;
    };
    profiles.named.remove(&name);
    profiles.named_disable_new.remove(&name);
    profiles.active = InspectionProfile::Project;
    let disable_new = profiles.disable_new_rules(&InspectionProfile::Project);
    let snapshot = std::mem::take(&mut profiles.project);
    apply(rules, snapshot, disable_new);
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
    super::stage_inspections();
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
                    draft.update(|d| {
                        d.value[0].severity = Hint;
                        d.value[0].scopes = vec![open_deveco_core::LintRuleScope {
                            files: vec!["tests/**".into()],
                            enabled: true,
                            severity: Error,
                        }];
                    });
                    assert!(super::super::validate().is_ok());
                    let disk = || {
                        app_services()
                            .lsp
                            .load_lint_rules(&store::current_project_root())
                            .unwrap()[0]
                            .severity
                    };
                    let disk_scopes = || {
                        app_services()
                            .lsp
                            .load_lint_rules(&store::current_project_root())
                            .unwrap()[0]
                            .scopes
                            .clone()
                    };
                    assert_eq!(disk(), Error);
                    assert!(
                        persist_preferences(|| Err(CoreError::Internal("not persisted".into())))
                            .is_err()
                    );
                    assert_eq!(disk(), Error);
                    assert!(disk_scopes().is_empty());
                    assert_eq!(draft.get_untracked().value[0].severity, Hint);
                    assert_eq!(draft.get_untracked().value[0].scopes.len(), 1);
                    assert!(store::settings_page_modified(SettingsPage::Inspections));
                    store::apply_toolchain_draft();
                    assert_eq!(disk(), Hint);
                    assert_eq!(disk_scopes().len(), 1);
                    assert!(!store::settings_page_modified(SettingsPage::Inspections));
                    store::close_settings_modal();
                    store::select_settings_page(SettingsPage::Inspections);
                    let draft = super::super::inspections();
                    assert_eq!(current().active, InspectionProfile::Named("Native".into()));
                    assert_eq!(draft.get_untracked().value[0].severity, Hint);
                    assert_eq!(draft.get_untracked().value[0].scopes.len(), 1);
                    delete(draft);
                    assert_eq!(draft.get_untracked().value[0].severity, Error);
                    assert!(draft.get_untracked().value[0].scopes.is_empty());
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
            scopes: Vec::new(),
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

    fn rule(draft: Rules, code: &str) -> LintRuleInfo {
        draft.with_untracked(|d| {
            d.value
                .iter()
                .find(|r| r.code == code)
                .cloned()
                .expect("rule should be present")
        })
    }

    fn fixture_rule(code: &str, enabled: bool) -> LintRuleInfo {
        LintRuleInfo {
            code: code.into(),
            group: "ArkTS".into(),
            enabled,
            severity: Warning,
            default_enabled: true,
            default_severity: Warning,
            scopes: Vec::new(),
        }
    }

    #[component]
    fn NewRulePolicyFixture() -> impl IntoElement {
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
                "Exercise new rule policy",
                move || {
                    let root = store::current_project_root();
                    let draft = super::super::inspections();
                    assert_eq!(draft.get_untracked().value.len(), 2);
                    assert!(rule(draft, "arkts-no-var").enabled);
                    assert!(!rule(draft, "arkts-no-any-unknown").enabled);
                    assert!(!current().disable_new_rules(&InspectionProfile::Project));

                    set_disable_new(draft, true);
                    assert!(current().disable_new_rules(&InspectionProfile::Project));
                    // Existing rules keep their explicit enabled state.
                    assert!(rule(draft, "arkts-no-var").enabled);
                    assert!(!rule(draft, "arkts-no-any-unknown").enabled);

                    create(draft, "Locked", false);
                    let locked = InspectionProfile::Named("Locked".into());
                    assert_eq!(current().active, locked);
                    assert!(current().disable_new_rules(&locked));
                    create(draft, "Strict", true);
                    let strict = InspectionProfile::Named("Strict".into());
                    assert_eq!(current().active, strict);
                    assert!(current().disable_new_rules(&strict));
                    assert!(!current().named.contains_key("Locked"));
                    delete(draft);
                    assert_eq!(current().active, InspectionProfile::Project);
                    assert!(current().disable_new_rules(&InspectionProfile::Project));
                    assert!(current().named_disable_new.is_empty());

                    store::apply_toolchain_draft();
                    assert!(!store::settings_page_modified(SettingsPage::Inspections));
                    store::close_settings_modal();
                    store::select_settings_page(SettingsPage::Inspections);
                    let draft = super::super::inspections();
                    assert!(current().disable_new_rules(&InspectionProfile::Project));
                    assert!(rule(draft, "arkts-no-var").enabled);
                    assert!(!rule(draft, "arkts-no-any-unknown").enabled);

                    // A rule added by a later upgrade starts disabled.
                    let mut updated = draft.get_untracked().value;
                    updated.push(fixture_rule("arkts-new-rule", true));
                    app_services().lsp.save_lint_rules(&root, &updated).unwrap();
                    store::close_settings_modal();
                    store::select_settings_page(SettingsPage::Inspections);
                    let draft = super::super::inspections();
                    assert_eq!(draft.get_untracked().value.len(), 3);
                    assert!(rule(draft, "arkts-no-var").enabled);
                    assert!(!rule(draft, "arkts-no-any-unknown").enabled);
                    assert!(!rule(draft, "arkts-new-rule").enabled);

                    // Enabling the new rule persists while older rules stay intact.
                    draft.update(|d| {
                        for rule in &mut d.value {
                            if rule.code == "arkts-new-rule" {
                                rule.enabled = true;
                            }
                        }
                    });
                    store::apply_toolchain_draft();
                    assert!(!store::settings_page_modified(SettingsPage::Inspections));
                    store::close_settings_modal();
                    store::select_settings_page(SettingsPage::Inspections);
                    let draft = super::super::inspections();
                    assert!(rule(draft, "arkts-no-var").enabled);
                    assert!(!rule(draft, "arkts-no-any-unknown").enabled);
                    assert!(rule(draft, "arkts-new-rule").enabled);

                    // Later additions honor the same policy and stay per-profile.
                    let mut updated = draft.get_untracked().value;
                    updated.push(fixture_rule("arkts-later", true));
                    app_services().lsp.save_lint_rules(&root, &updated).unwrap();
                    store::close_settings_modal();
                    store::select_settings_page(SettingsPage::Inspections);
                    let draft = super::super::inspections();
                    assert!(!rule(draft, "arkts-later").enabled);
                    select(draft, InspectionProfile::Default);
                    assert!(rule(draft, "arkts-no-any-unknown").enabled);
                    assert!(rule(draft, "arkts-new-rule").enabled);
                    assert!(rule(draft, "arkts-later").enabled);
                    select(draft, InspectionProfile::Project);
                    assert!(rule(draft, "arkts-no-var").enabled);
                    assert!(!rule(draft, "arkts-no-any-unknown").enabled);
                    assert!(rule(draft, "arkts-new-rule").enabled);
                    assert!(!rule(draft, "arkts-later").enabled);

                    // Cancelling profile and policy edits leaves saved state in place.
                    select(draft, InspectionProfile::Default);
                    set_disable_new(draft, true);
                    assert!(current().disable_new_rules(&InspectionProfile::Default));
                    store::close_settings_modal();
                    store::select_settings_page(SettingsPage::Inspections);
                    let draft = super::super::inspections();
                    assert_eq!(current().active, InspectionProfile::Project);
                    assert!(current().disable_new_rules(&InspectionProfile::Project));
                    assert!(!current().disable_new_rules(&InspectionProfile::Default));
                    assert!(!rule(draft, "arkts-later").enabled);

                    store::apply_toolchain_draft();
                    store::close_settings_modal();
                    store::select_settings_page(SettingsPage::Inspections);
                    let draft = super::super::inspections();
                    assert!(rule(draft, "arkts-no-var").enabled);
                    assert!(!rule(draft, "arkts-no-any-unknown").enabled);
                    assert!(rule(draft, "arkts-new-rule").enabled);
                    assert!(!rule(draft, "arkts-later").enabled);
                    done.set(true);
                },
            ))
            .child(when(
                move || done.get(),
                || text("New rule policy verified"),
            ))
    }

    #[test]
    fn new_rule_policy_is_per_profile_and_persists_through_apply_reload_cancel()
    -> Result<(), String> {
        let old = app_services();
        let _restore = Restore(old.clone());
        let rules = vec![
            fixture_rule("arkts-no-var", true),
            fixture_rule("arkts-no-any-unknown", false),
        ];
        set_app_services(AppServices {
            lsp: Arc::new(Policy(Mutex::new(rules))),
            ..old
        });
        let mut ui = nsh_testing::Headless::start(nsh_engine::EngineConfig::new(
            nsh_testing::windowed_root::<NewRulePolicyFixture>(),
        ))
        .expect("new rule policy");
        ui.wait_for("Exercise new rule policy")?;
        ui.press("Exercise new rule policy")?;
        ui.wait_for("New rule policy verified")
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
