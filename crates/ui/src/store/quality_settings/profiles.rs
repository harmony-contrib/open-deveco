//! Inactive profile snapshots stay in local preferences. Selecting a profile
//! is only a draft change until Apply writes the standard workspace rule file.
use super::*;
use crate::store;
use open_deveco_core::{
    CoreError, IdePreferences,
    model::{
        IdeInspectionProfiles, InspectionOverrides, InspectionProfile, InspectionProfileDocument,
        InspectionProfiles,
    },
};

type Rules = Signal<Draft<Vec<LintRuleInfo>>>;

pub(super) fn changed() -> bool {
    let project_changed = if has_project() {
        let root = store::current_project_root();
        store::state().with(|s| {
            s.preferences.inspection_profiles.get(&root)
                != s.pref_draft.inspection_profiles.get(&root)
        })
    } else {
        store::state().with(|s| {
            s.preferences.new_project_inspection_profiles
                != s.pref_draft.new_project_inspection_profiles
        })
    };
    project_changed
        || store::state()
            .with(|s| s.preferences.ide_inspection_profiles != s.pref_draft.ide_inspection_profiles)
}

pub(crate) fn current() -> InspectionProfiles {
    let mut profiles = if has_project() {
        let root = store::current_project_root();
        store::draft_pref(|p| {
            p.inspection_profiles
                .get(&root)
                .cloned()
                .unwrap_or_default()
        })
    } else {
        store::draft_pref(|p| p.new_project_inspection_profiles.clone())
    };
    // A deleted IDE profile must not leave a project pointing at a missing scheme.
    if let InspectionProfile::Ide(name) = &profiles.active
        && !store::draft_pref(|p| p.ide_inspection_profiles.named.contains_key(name))
    {
        profiles.active = InspectionProfile::Project;
    }
    profiles
}

pub(crate) fn ide() -> IdeInspectionProfiles {
    store::draft_pref(|p| p.ide_inspection_profiles.clone())
}

fn edit(next: InspectionProfiles) {
    if has_project() {
        let root = store::current_project_root();
        store::edit_pref(|p| {
            if next == InspectionProfiles::default() {
                p.inspection_profiles.remove(&root);
            } else {
                p.inspection_profiles.insert(root, next);
            }
        });
    } else {
        store::edit_pref(|p| p.new_project_inspection_profiles = next);
    }
}

fn save(profiles: InspectionProfiles, ide: IdeInspectionProfiles) {
    save_with_active_ref(profiles, ide, None);
}

fn save_with_active_ref(
    profiles: InspectionProfiles,
    ide: IdeInspectionProfiles,
    replace: Option<(InspectionProfile, InspectionProfile)>,
) {
    if has_project() {
        let root = store::current_project_root();
        store::edit_pref(|p| {
            if profiles == InspectionProfiles::default() {
                p.inspection_profiles.remove(&root);
            } else {
                p.inspection_profiles.insert(root.clone(), profiles);
            }
            p.ide_inspection_profiles = ide;
            if let Some((old, new)) = &replace {
                for (entry_root, entry) in p.inspection_profiles.iter_mut() {
                    if entry_root != &root && entry.active == *old {
                        entry.active = new.clone();
                    }
                }
            }
        });
    } else {
        store::edit_pref(|p| {
            p.new_project_inspection_profiles = profiles;
            p.ide_inspection_profiles = ide;
            if let Some((old, new)) = &replace {
                for entry in p.inspection_profiles.values_mut() {
                    if entry.active == *old {
                        entry.active = new.clone();
                    }
                }
            }
        });
    }
}

fn overrides<'a>(
    profiles: &'a InspectionProfiles,
    ide: &'a IdeInspectionProfiles,
    id: &InspectionProfile,
) -> Option<&'a InspectionOverrides> {
    match id {
        InspectionProfile::Ide(name) => ide.overrides(name),
        _ => profiles.overrides(id),
    }
}

fn disable_new_rules(
    profiles: &InspectionProfiles,
    ide: &IdeInspectionProfiles,
    id: &InspectionProfile,
) -> bool {
    match id {
        InspectionProfile::Ide(name) => ide.disable_new_rules(name),
        _ => profiles.disable_new_rules(id),
    }
}

fn set_disable_new_rules(
    profiles: &mut InspectionProfiles,
    ide: &mut IdeInspectionProfiles,
    id: &InspectionProfile,
    disable: bool,
) {
    match id {
        InspectionProfile::Ide(name) => ide.set_disable_new_rules(name, disable),
        _ => profiles.set_disable_new_rules(id, disable),
    }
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

fn park_into(rules: Rules, profiles: &mut InspectionProfiles, ide: &mut IdeInspectionProfiles) {
    let id = profiles.active.clone();
    let disable_new = disable_new_rules(profiles, ide, &id);
    let known = known_codes(rules);
    let snapshot = rules.with_untracked(|draft| capture(&draft.value, disable_new));
    match &id {
        InspectionProfile::Ide(name) => {
            if let Some(slot) = ide.overrides_mut(name) {
                merge_snapshot(slot, &known, snapshot);
            } else {
                ide.named.insert(name.clone(), snapshot);
            }
        }
        _ => {
            if let Some(slot) = profiles.overrides_mut(&id) {
                merge_snapshot(slot, &known, snapshot);
            }
        }
    }
}

/// Keep a locked profile snapshot aligned with the edited rules so it
/// remembers which rules already existed. Unlocked profiles read the active
/// workspace file directly and only snapshot when switching away. IDE-scoped
/// profiles also refresh on Apply so other projects see the applied rules.
pub(crate) fn sync_active(rules: Rules) {
    let mut profiles = current();
    let mut ide = ide();
    let id = profiles.active.clone();
    let ide_scoped = matches!(id, InspectionProfile::Ide(_));
    if has_project() && !ide_scoped && !disable_new_rules(&profiles, &ide, &id) {
        return;
    }
    let disable_new = disable_new_rules(&profiles, &ide, &id);
    let known = known_codes(rules);
    let next = rules.with_untracked(|draft| capture(&draft.value, disable_new));
    if ide_scoped {
        let InspectionProfile::Ide(name) = &id else {
            return;
        };
        let mut merged = ide.overrides(name).cloned().unwrap_or_default();
        merge_snapshot(&mut merged, &known, next);
        let changed = match ide.overrides_mut(name) {
            Some(slot) if *slot == merged => false,
            Some(slot) => {
                *slot = merged;
                true
            }
            None => {
                ide.named.insert(name.clone(), merged);
                true
            }
        };
        if changed {
            store::edit_pref(|p| p.ide_inspection_profiles = ide);
        }
        return;
    }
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
    let ide = ide();
    let id = &profiles.active;
    if !disable_new_rules(&profiles, &ide, id) {
        return;
    }
    let Some(snapshot) = overrides(&profiles, &ide, id) else {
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

fn apply_to_slice(rules: &mut [LintRuleInfo], snapshot: &InspectionOverrides, disable_new: bool) {
    for rule in rules {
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
}

fn apply(rules: Rules, snapshot: InspectionOverrides, disable_new: bool) {
    rules.update(|draft| apply_to_slice(&mut draft.value, &snapshot, disable_new));
}

fn resolve_active(
    profiles: &InspectionProfiles,
    ide: &IdeInspectionProfiles,
) -> (InspectionOverrides, bool) {
    let mut resolved = profiles.clone();
    if let InspectionProfile::Ide(name) = &resolved.active
        && !ide.named.contains_key(name)
    {
        resolved.active = InspectionProfile::Project;
    }
    let id = resolved.active.clone();
    let snapshot = overrides(&resolved, ide, &id).cloned().unwrap_or_default();
    let disable_new = disable_new_rules(&resolved, ide, &id);
    (snapshot, disable_new)
}

/// Apply the active new-project profile snapshot to catalog rule metadata.
pub(crate) fn new_project_rules(mut rules: Vec<LintRuleInfo>) -> Vec<LintRuleInfo> {
    let profiles = current();
    let ide = ide();
    let (snapshot, disable_new) = resolve_active(&profiles, &ide);
    apply_to_slice(&mut rules, &snapshot, disable_new);
    rules
}

/// Apply a saved new-project profile stack to rules before creating a project.
pub(crate) fn apply_profile_to_rules(
    rules: &mut [LintRuleInfo],
    profiles: &InspectionProfiles,
    ide: &IdeInspectionProfiles,
) {
    let (snapshot, disable_new) = resolve_active(profiles, ide);
    apply_to_slice(rules, &snapshot, disable_new);
}

pub(crate) fn set_disable_new(rules: Rules, disable: bool) {
    let mut profiles = current();
    let mut ide = ide();
    let id = profiles.active.clone();
    if disable_new_rules(&profiles, &ide, &id) == disable {
        return;
    }
    set_disable_new_rules(&mut profiles, &mut ide, &id, disable);
    let known = known_codes(rules);
    let next = rules.with_untracked(|draft| capture(&draft.value, disable));
    if let InspectionProfile::Ide(name) = &id {
        if let Some(slot) = ide.overrides_mut(name) {
            merge_snapshot(slot, &known, next);
        } else {
            ide.named.insert(name.clone(), next);
        }
    } else {
        match profiles.overrides_mut(&id) {
            Some(slot) => merge_snapshot(slot, &known, next),
            None => {
                if let InspectionProfile::Named(name) = &id {
                    profiles.named.insert(name.clone(), next);
                }
            }
        }
    }
    save(profiles, ide);
}

/// Restore the active profile's rules to their factory defaults in the draft.
/// Other profiles, new-rule policies, rule scopes and scope definitions stay
/// unchanged until the settings are applied.
pub(crate) fn restore_defaults(rules: Rules) {
    let mut profiles = current();
    let mut ide = ide();
    let id = profiles.active.clone();
    let disable_new = disable_new_rules(&profiles, &ide, &id);
    let (known, snapshot) = rules.with_untracked(|draft| {
        let mut restored = draft.value.clone();
        for rule in &mut restored {
            rule.enabled = rule.default_enabled;
            rule.severity = rule.default_severity;
        }
        (
            restored
                .iter()
                .map(|rule| rule.code.clone())
                .collect::<std::collections::BTreeSet<_>>(),
            capture(&restored, disable_new),
        )
    });
    rules.update(|draft| {
        for rule in &mut draft.value {
            rule.enabled = rule.default_enabled;
            rule.severity = rule.default_severity;
        }
    });
    if let InspectionProfile::Ide(name) = &id {
        match ide.overrides_mut(name) {
            Some(slot) => merge_snapshot(slot, &known, snapshot),
            None => {
                ide.named.insert(name.clone(), snapshot);
            }
        }
    } else {
        match profiles.overrides_mut(&id) {
            Some(slot) => merge_snapshot(slot, &known, snapshot),
            None => {
                if let InspectionProfile::Named(name) = &id {
                    profiles.named.insert(name.clone(), snapshot);
                }
            }
        }
    }
    save(profiles, ide);
}

pub(crate) fn select(rules: Rules, id: InspectionProfile) {
    let mut profiles = current();
    let mut ide = ide();
    if profiles.active == id {
        return;
    }
    let disable_new = disable_new_rules(&profiles, &ide, &id);
    let known = known_codes(rules);
    let snapshot = match &id {
        InspectionProfile::Ide(name) => ide.overrides_mut(name).map(std::mem::take),
        _ => profiles.overrides_mut(&id).map(std::mem::take),
    };
    let Some(snapshot) = snapshot else {
        return;
    };
    let unknown: InspectionOverrides = snapshot
        .iter()
        .filter(|(code, _)| !known.contains(*code))
        .map(|(code, value)| (code.clone(), value.clone()))
        .collect();
    park_into(rules, &mut profiles, &mut ide);
    profiles.active = id.clone();
    apply(rules, snapshot, disable_new);
    if !unknown.is_empty() {
        match &id {
            InspectionProfile::Ide(name) => {
                if let Some(slot) = ide.overrides_mut(name) {
                    *slot = unknown;
                }
            }
            _ => {
                if let Some(slot) = profiles.overrides_mut(&id) {
                    *slot = unknown;
                }
            }
        }
    }
    save(profiles, ide);
}

fn normalized(raw: &str) -> String {
    raw.trim().to_lowercase()
}

fn reserved(candidate: &str) -> bool {
    [
        "project default",
        "default",
        nsh_core::t!("editor_options.project").as_str(),
        nsh_core::t!("editor_options.default").as_str(),
    ]
    .iter()
    .any(|s| s.to_lowercase() == candidate)
}

/// Why `raw` cannot name a profile in the selected scope, or `None` when free.
/// Names are compared case-insensitively within their scope; `ignore` skips
/// the profile currently being renamed. Project and IDE scopes do not collide.
pub(crate) fn name_issue(raw: &str, ide_scope: bool, ignore: Option<&str>) -> Option<&'static str> {
    let candidate = normalized(raw);
    if candidate.is_empty()
        || candidate.chars().any(char::is_control)
        || candidate.chars().count() > 100
        || reserved(&candidate)
    {
        return Some("editor_options.invalid_profile");
    }
    let ignored = ignore.map(normalized);
    let conflict = |key: &String| {
        let key = key.to_lowercase();
        key == candidate && ignored.as_deref() != Some(key.as_str())
    };
    if ide_scope {
        if ide().named.keys().any(conflict) {
            return Some("editor_options.ide_profile_conflict");
        }
    } else if current().named.keys().any(conflict) {
        return Some(if has_project() {
            "editor_options.project_profile_conflict"
        } else {
            "editor_options.new_project_profile_conflict"
        });
    }
    None
}

#[cfg(test)]
fn name_available(raw: &str) -> bool {
    name_issue(raw, false, None).is_none()
}

fn portable_name(id: &InspectionProfile) -> String {
    match id {
        InspectionProfile::Project => "Project Default".into(),
        InspectionProfile::Default => "Default".into(),
        InspectionProfile::Named(name) | InspectionProfile::Ide(name) => name.clone(),
    }
}

/// Snapshot the active profile including rule edits not yet applied, while
/// keeping unknown rule overrides already stored in that profile.
pub(crate) fn export_document(rules: Rules) -> InspectionProfileDocument {
    let profiles = current();
    let ide = ide();
    let id = profiles.active.clone();
    let disable_new = disable_new_rules(&profiles, &ide, &id);
    let mut overrides = overrides(&profiles, &ide, &id).cloned().unwrap_or_default();
    let known = known_codes(rules);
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
    if name_issue(raw_name, false, None).is_some() {
        return false;
    }
    let name = raw_name.trim().to_owned();
    let mut profiles = current();
    let mut ide = ide();
    park_into(rules, &mut profiles, &mut ide);
    profiles.named.insert(name.clone(), overrides.clone());
    profiles.set_disable_new_rules(&InspectionProfile::Named(name.clone()), disable_new);
    profiles.active = InspectionProfile::Named(name);
    apply(rules, overrides, disable_new);
    save(profiles, ide);
    true
}

/// Suggested unique name in the IDE scope, following DevEco's `copy`,
/// `copy1`, `copy2` progression and keeping within the 100-character limit.
pub(crate) fn suggest_ide_name(active: &InspectionProfile) -> String {
    let name = match active {
        InspectionProfile::Project => nsh_core::t!("editor_options.project").as_str().to_owned(),
        InspectionProfile::Default => nsh_core::t!("editor_options.default").as_str().to_owned(),
        InspectionProfile::Named(name) | InspectionProfile::Ide(name) => name.clone(),
    };
    if name_issue(&name, true, None).is_none() {
        return name;
    }
    let stem = name.trim_end_matches(|c: char| c.is_ascii_digit());
    let base = if stem.ends_with("copy") {
        stem.trim_end().to_owned()
    } else {
        format!("{} copy", name.trim())
    };
    if name_issue(&base, true, None).is_none() {
        return base;
    }
    let mut suffix = 1u32;
    loop {
        let tail = suffix.to_string();
        let max = 100usize.saturating_sub(tail.chars().count());
        let mut candidate: String = base.chars().take(max).collect();
        candidate.push_str(&tail);
        if name_issue(&candidate, true, None).is_none() {
            return candidate;
        }
        suffix = suffix.saturating_add(1);
    }
}

/// Duplicate the active profile into a project-scope named profile, or rename
/// the active profile within its own scope.
pub(crate) fn create(rules: Rules, raw: &str, rename: bool) {
    if rename {
        rename_active(raw);
    } else {
        duplicate(rules, raw);
    }
}

fn duplicate(rules: Rules, raw: &str) {
    if name_issue(raw, false, None).is_some() {
        return;
    }
    let mut profiles = current();
    let mut ide = ide();
    let name = raw.trim().to_owned();
    park_into(rules, &mut profiles, &mut ide);
    let source = profiles.active.clone();
    let snapshot = overrides(&profiles, &ide, &source)
        .cloned()
        .unwrap_or_default();
    let disable_new = disable_new_rules(&profiles, &ide, &source);
    profiles.named.insert(name.clone(), snapshot);
    profiles.set_disable_new_rules(&InspectionProfile::Named(name.clone()), disable_new);
    profiles.active = InspectionProfile::Named(name);
    save(profiles, ide);
}

fn rename_active(raw: &str) {
    let mut profiles = current();
    let mut ide = ide();
    let active = profiles.active.clone();
    match active {
        InspectionProfile::Named(old) => {
            if name_issue(raw, false, Some(&old)).is_some() {
                return;
            }
            let name = raw.trim().to_owned();
            let snapshot = profiles.named.remove(&old).unwrap_or_default();
            let disable_new = profiles.named_disable_new.remove(&old).unwrap_or(false);
            profiles.named.insert(name.clone(), snapshot);
            profiles.set_disable_new_rules(&InspectionProfile::Named(name.clone()), disable_new);
            profiles.active = InspectionProfile::Named(name);
            save(profiles, ide);
        }
        InspectionProfile::Ide(old) => {
            if name_issue(raw, true, Some(&old)).is_some() {
                return;
            }
            let name = raw.trim().to_owned();
            let snapshot = ide.named.remove(&old).unwrap_or_default();
            let disable_new = ide.named_disable_new.remove(&old).unwrap_or(false);
            ide.named.insert(name.clone(), snapshot);
            ide.set_disable_new_rules(&name, disable_new);
            profiles.active = InspectionProfile::Ide(name.clone());
            save_with_active_ref(
                profiles,
                ide,
                Some((InspectionProfile::Ide(old), InspectionProfile::Ide(name))),
            );
        }
        _ => {}
    }
}

/// Copy the active project-scope profile (including unapplied rule edits) into
/// the IDE scope and select the new shared profile. The original project
/// profile and its snapshot stay intact. Returns `false` on invalid/conflict.
pub(crate) fn copy_to_ide(rules: Rules, raw: &str) -> bool {
    let mut profiles = current();
    if matches!(profiles.active, InspectionProfile::Ide(_)) {
        return false;
    }
    if name_issue(raw, true, None).is_some() {
        return false;
    }
    let mut ide = ide();
    let name = raw.trim().to_owned();
    park_into(rules, &mut profiles, &mut ide);
    let source = profiles.active.clone();
    let snapshot = overrides(&profiles, &ide, &source)
        .cloned()
        .unwrap_or_default();
    let disable_new = disable_new_rules(&profiles, &ide, &source);
    ide.named.insert(name.clone(), snapshot);
    ide.set_disable_new_rules(&name, disable_new);
    profiles.active = InspectionProfile::Ide(name);
    save(profiles, ide);
    true
}

pub(crate) fn delete(rules: Rules) {
    let mut profiles = current();
    let mut ide = ide();
    match profiles.active.clone() {
        InspectionProfile::Named(name) => {
            profiles.named.remove(&name);
            profiles.named_disable_new.remove(&name);
            profiles.active = InspectionProfile::Project;
            let disable_new = profiles.disable_new_rules(&InspectionProfile::Project);
            let snapshot = std::mem::take(&mut profiles.project);
            apply(rules, snapshot, disable_new);
            save(profiles, ide);
        }
        InspectionProfile::Ide(name) => {
            ide.named.remove(&name);
            ide.named_disable_new.remove(&name);
            profiles.active = InspectionProfile::Project;
            let disable_new = profiles.disable_new_rules(&InspectionProfile::Project);
            let snapshot = std::mem::take(&mut profiles.project);
            apply(rules, snapshot, disable_new);
            save_with_active_ref(
                profiles,
                ide,
                Some((InspectionProfile::Ide(name), InspectionProfile::Project)),
            );
        }
        _ => {}
    }
}

/// Merge other workspaces' changes while preserving this window's local draft.
pub(crate) fn merge_profiles(
    draft: &mut IdePreferences,
    previous: &IdePreferences,
    incoming: &IdePreferences,
) {
    merge_map(
        &mut draft.inspection_profiles,
        &previous.inspection_profiles,
        &incoming.inspection_profiles,
    );
    if draft.ide_inspection_profiles == previous.ide_inspection_profiles {
        draft.ide_inspection_profiles = incoming.ide_inspection_profiles.clone();
    } else {
        merge_map(
            &mut draft.ide_inspection_profiles.named,
            &previous.ide_inspection_profiles.named,
            &incoming.ide_inspection_profiles.named,
        );
        merge_map(
            &mut draft.ide_inspection_profiles.named_disable_new,
            &previous.ide_inspection_profiles.named_disable_new,
            &incoming.ide_inspection_profiles.named_disable_new,
        );
    }
    if draft.new_project_inspection_profiles == previous.new_project_inspection_profiles {
        draft.new_project_inspection_profiles = incoming.new_project_inspection_profiles.clone();
    }
    if draft.new_project_inspection_scopes == previous.new_project_inspection_scopes {
        draft.new_project_inspection_scopes = incoming.new_project_inspection_scopes.clone();
    }
}

fn merge_map<K: Ord + Clone, V: PartialEq + Clone>(
    pending: &mut std::collections::BTreeMap<K, V>,
    before: &std::collections::BTreeMap<K, V>,
    updated: &std::collections::BTreeMap<K, V>,
) {
    for key in before.keys().chain(updated.keys()) {
        if pending.get(key) == before.get(key) {
            if let Some(value) = updated.get(key) {
                pending.insert(key.clone(), value.clone());
            } else {
                pending.remove(key);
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
            rules.set(previous.clone());
            if has_project() {
                let result = app_services()
                    .lsp
                    .save_lint_rules(&store::current_project_root(), &previous.saved);
                match result {
                    Ok(path) => store::files_written(&[path]),
                    Err(rollback) => {
                        return Err(CoreError::Internal(format!("{error}\n{rollback}")));
                    }
                }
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

    #[component]
    fn IdeProfileFixture() -> impl IntoElement {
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
                "Exercise IDE profiles",
                move || {
                    let root_a = store::current_project_root();
                    let root_b = root_a.join("ide-profile-project-b");
                    let draft = super::super::inspections();
                    assert_eq!(current().active, InspectionProfile::Project);
                    draft.update(|d| d.value[0].severity = Hint);
                    create(draft, "Local A", false);
                    let local_a = InspectionProfile::Named("Local A".into());
                    assert_eq!(current().active, local_a);
                    set_disable_new(draft, true);
                    let before_copy = current()
                        .named
                        .get("Local A")
                        .cloned()
                        .expect("project snapshot");
                    assert!(copy_to_ide(draft, "Shared"));
                    let shared = InspectionProfile::Ide("Shared".into());
                    assert_eq!(current().active, shared);
                    assert_eq!(current().named.get("Local A"), Some(&before_copy));
                    assert!(current().disable_new_rules(&local_a));
                    assert!(ide().named.contains_key("Shared"));
                    assert!(ide().disable_new_rules("Shared"));
                    // Duplicating an IDE profile creates a project-scoped copy.
                    create(draft, "Project Fork", false);
                    assert_eq!(
                        current().active,
                        InspectionProfile::Named("Project Fork".into())
                    );
                    store::close_settings_modal();
                    assert!(store::preferences().inspection_profiles.is_empty());
                    assert!(store::preferences().ide_inspection_profiles.is_empty());

                    // Persist a project profile, then verify copy cancellation.
                    store::select_settings_page(SettingsPage::Inspections);
                    let draft = super::super::inspections();
                    assert_eq!(current().active, InspectionProfile::Project);
                    draft.update(|d| d.value[0].severity = Hint);
                    create(draft, "Local A", false);
                    set_disable_new(draft, true);
                    store::apply_toolchain_draft();
                    assert!(!store::settings_page_modified(SettingsPage::Inspections));
                    assert_eq!(
                        store::preferences().inspection_profiles[&root_a].active,
                        InspectionProfile::Named("Local A".into())
                    );
                    assert!(store::preferences().ide_inspection_profiles.is_empty());

                    store::close_settings_modal();
                    store::select_settings_page(SettingsPage::Inspections);
                    let draft = super::super::inspections();
                    let saved_local = current()
                        .named
                        .get("Local A")
                        .cloned()
                        .expect("saved project profile");
                    assert_eq!(current().active, InspectionProfile::Named("Local A".into()));
                    assert_eq!(draft.get_untracked().value[0].severity, Hint);
                    assert_eq!(
                        suggest_ide_name(&InspectionProfile::Project),
                        "Project Default copy"
                    );
                    assert_eq!(
                        suggest_ide_name(&InspectionProfile::Named("Local A".into())),
                        "Local A"
                    );
                    assert!(name_issue("default", true, None).is_some());
                    assert!(name_issue("Shared", true, None).is_none());

                    // Cancelling the settings draft never changes the original.
                    assert!(copy_to_ide(draft, "Shared"));
                    assert!(ide().named.contains_key("Shared"));
                    assert_eq!(current().active, InspectionProfile::Ide("Shared".into()));
                    assert_eq!(current().named.get("Local A"), Some(&saved_local));
                    store::close_settings_modal();
                    assert!(store::preferences().ide_inspection_profiles.is_empty());
                    assert_eq!(
                        store::preferences().inspection_profiles[&root_a].active,
                        InspectionProfile::Named("Local A".into())
                    );
                    assert_eq!(
                        store::preferences().inspection_profiles[&root_a]
                            .named
                            .get("Local A"),
                        Some(&saved_local)
                    );

                    store::select_settings_page(SettingsPage::Inspections);
                    let draft = super::super::inspections();
                    assert!(copy_to_ide(draft, "Shared"));
                    assert!(!copy_to_ide(draft, "Shared"));
                    select(draft, InspectionProfile::Named("Local A".into()));
                    assert!(!copy_to_ide(draft, "shared"));
                    assert_eq!(current().active, InspectionProfile::Named("Local A".into()));
                    assert!(copy_to_ide(draft, "Shared copy"));
                    select(draft, InspectionProfile::Named("Local A".into()));
                    assert!(copy_to_ide(draft, "Team Shared"));
                    assert_eq!(
                        suggest_ide_name(&InspectionProfile::Ide("Shared".into())),
                        "Shared copy1"
                    );
                    assert_eq!(
                        suggest_ide_name(&InspectionProfile::Ide("Shared copy".into())),
                        "Shared copy1"
                    );
                    assert_eq!(name_issue("Team Shared", true, Some("Team Shared")), None);
                    assert_eq!(
                        name_issue("team shared", true, None),
                        Some("editor_options.ide_profile_conflict")
                    );
                    store::apply_toolchain_draft();
                    assert!(!store::settings_page_modified(SettingsPage::Inspections));
                    let prefs = store::preferences();
                    assert_eq!(
                        prefs.inspection_profiles[&root_a].active,
                        InspectionProfile::Ide("Team Shared".into())
                    );
                    assert_eq!(
                        prefs.inspection_profiles[&root_a].named.get("Local A"),
                        Some(&saved_local)
                    );
                    assert!(prefs.ide_inspection_profiles.named.contains_key("Shared"));
                    assert!(
                        prefs
                            .ide_inspection_profiles
                            .named
                            .contains_key("Shared copy")
                    );
                    assert!(
                        prefs
                            .ide_inspection_profiles
                            .named
                            .contains_key("Team Shared")
                    );
                    assert!(
                        prefs
                            .ide_inspection_profiles
                            .disable_new_rules("Team Shared")
                    );

                    // Project B sees IDE profiles but not project A's copy.
                    store::state().update(|s| s.project.root = root_b.clone());
                    store::close_settings_modal();
                    store::select_settings_page(SettingsPage::Inspections);
                    let draft = super::super::inspections();
                    assert_eq!(current().active, InspectionProfile::Project);
                    assert!(current().named.is_empty());
                    assert_eq!(
                        ide().named.keys().cloned().collect::<Vec<_>>(),
                        vec!["Shared", "Shared copy", "Team Shared",]
                    );
                    select(draft, InspectionProfile::Ide("Team Shared".into()));
                    assert_eq!(
                        current().active,
                        InspectionProfile::Ide("Team Shared".into())
                    );
                    assert_eq!(draft.get_untracked().value[0].severity, Hint);
                    create(draft, "Local B", false);
                    assert_eq!(current().active, InspectionProfile::Named("Local B".into()));
                    assert!(current().named.contains_key("Local B"));
                    assert!(!current().named.contains_key("Local A"));
                    store::apply_toolchain_draft();
                    let prefs = store::preferences();
                    assert!(
                        prefs.inspection_profiles[&root_b]
                            .named
                            .contains_key("Local B")
                    );
                    assert!(
                        !prefs.inspection_profiles[&root_b]
                            .named
                            .contains_key("Local A")
                    );
                    assert_eq!(
                        prefs.inspection_profiles[&root_a].active,
                        InspectionProfile::Ide("Team Shared".into())
                    );
                    assert!(
                        prefs.inspection_profiles[&root_a]
                            .named
                            .contains_key("Local A")
                    );
                    assert!(
                        !prefs.inspection_profiles[&root_a]
                            .named
                            .contains_key("Local B")
                    );

                    // Let project B also share the IDE profile, then delete it
                    // from project A and verify both projects fall back safely.
                    store::close_settings_modal();
                    store::select_settings_page(SettingsPage::Inspections);
                    let draft = super::super::inspections();
                    select(draft, InspectionProfile::Ide("Team Shared".into()));
                    store::apply_toolchain_draft();
                    assert_eq!(
                        store::preferences().inspection_profiles[&root_b].active,
                        InspectionProfile::Ide("Team Shared".into())
                    );
                    store::state().update(|s| s.project.root = root_a.clone());
                    store::close_settings_modal();
                    store::select_settings_page(SettingsPage::Inspections);
                    let draft = super::super::inspections();
                    assert_eq!(
                        current().active,
                        InspectionProfile::Ide("Team Shared".into())
                    );
                    assert!(current().named.contains_key("Local A"));
                    assert!(!current().named.contains_key("Local B"));
                    assert_eq!(draft.get_untracked().value[0].severity, Hint);
                    delete(draft);
                    assert_eq!(current().active, InspectionProfile::Project);
                    assert!(!ide().named.contains_key("Team Shared"));
                    assert!(ide().named.contains_key("Shared"));
                    store::apply_toolchain_draft();
                    let prefs = store::preferences();
                    assert_eq!(
                        prefs.inspection_profiles[&root_b].active,
                        InspectionProfile::Project
                    );
                    assert!(
                        prefs.inspection_profiles[&root_b]
                            .named
                            .contains_key("Local B")
                    );
                    assert!(
                        prefs.inspection_profiles[&root_a]
                            .named
                            .contains_key("Local A")
                    );

                    store::state().update(|s| {
                        s.project.root = root_a.clone();
                        s.preferences.inspection_profiles.remove(&root_a);
                        s.preferences.inspection_profiles.remove(&root_b);
                        s.preferences.ide_inspection_profiles = Default::default();
                        s.pref_draft = s.preferences.clone();
                    });
                    store::close_settings_modal();
                    done.set(true);
                },
            ))
            .child(when(move || done.get(), || text("IDE profiles verified")))
    }

    #[test]
    fn copy_to_ide_shares_ide_profiles_and_isolates_project_copies() -> Result<(), String> {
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
            nsh_testing::windowed_root::<IdeProfileFixture>(),
        ))
        .expect("IDE profiles");
        ui.wait_for("Exercise IDE profiles")?;
        ui.press("Exercise IDE profiles")?;
        ui.wait_for("IDE profiles verified")
    }

    #[test]
    fn incoming_ide_profiles_merge_around_independent_window_edits() {
        let previous = IdePreferences::default();
        let mut draft = previous.clone();
        let mut other = previous.clone();
        other
            .ide_inspection_profiles
            .named
            .insert("Shared".into(), Default::default());
        merge_profiles(&mut draft, &previous, &other);
        assert!(draft.ide_inspection_profiles.named.contains_key("Shared"));
        draft
            .ide_inspection_profiles
            .named
            .insert("Mine".into(), Default::default());
        merge_profiles(&mut draft, &previous, &other);
        assert!(draft.ide_inspection_profiles.named.contains_key("Shared"));
        assert!(draft.ide_inspection_profiles.named.contains_key("Mine"));
        let mut incoming = other.clone();
        incoming
            .ide_inspection_profiles
            .named
            .get_mut("Shared")
            .unwrap()
            .insert(
                "arkts-no-var".into(),
                open_deveco_core::model::InspectionRuleOverride {
                    enabled: true,
                    severity: Error,
                    scopes: Vec::new(),
                },
            );
        merge_profiles(&mut draft, &other, &incoming);
        assert!(draft.ide_inspection_profiles.named["Shared"].contains_key("arkts-no-var"));
        assert!(draft.ide_inspection_profiles.named.contains_key("Mine"));
    }

    #[component]
    fn RestoreDefaultsFixture() -> impl IntoElement {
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
                "Exercise restore defaults",
                move || {
                    let mobile = InspectionProfile::Named("Mobile".into());
                    let scoped = open_deveco_core::LintRuleScope {
                        files: vec!["tests/**".into()],
                        enabled: false,
                        severity: Hint,
                    };
                    let prepare = |draft: Rules| {
                        set_disable_new(draft, true);
                        draft.update(|d| {
                            for rule in &mut d.value {
                                match rule.code.as_str() {
                                    "arkts-no-var" => {
                                        rule.enabled = false;
                                        rule.severity = Error;
                                        rule.scopes = vec![scoped.clone()];
                                    }
                                    "arkts-no-any" => rule.severity = Error,
                                    _ => {}
                                }
                            }
                        });
                        create(draft, "Mobile", false);
                        assert_eq!(current().active, mobile);
                        set_disable_new(draft, false);
                        assert!(!current().disable_new_rules(&mobile));
                    };

                    // Restoring only changes the active profile's draft rules.
                    let draft = super::super::inspections();
                    assert_eq!(rule(draft, "arkts-no-var").severity, Error);
                    assert_eq!(rule(draft, "arkts-no-any").severity, Hint);
                    prepare(draft);
                    let project_snapshot = current().project.clone();
                    assert!(current().disable_new_rules(&InspectionProfile::Project));
                    draft.update(|d| {
                        for rule in &mut d.value {
                            if rule.code == "arkts-no-var" {
                                rule.enabled = true;
                                rule.severity = Hint;
                            } else if rule.code == "arkts-no-any" {
                                rule.enabled = false;
                                rule.severity = Warning;
                            }
                        }
                    });
                    restore_defaults(draft);
                    let restored = rule(draft, "arkts-no-var");
                    assert!(restored.enabled);
                    assert_eq!(restored.severity, Warning);
                    assert_eq!(restored.scopes, vec![scoped.clone()]);
                    let restored_other = rule(draft, "arkts-no-any");
                    assert!(restored_other.enabled);
                    assert_eq!(restored_other.severity, Warning);
                    assert!(!current().disable_new_rules(&mobile));
                    assert!(current().disable_new_rules(&InspectionProfile::Project));
                    assert_eq!(current().project, project_snapshot);
                    let snapshot = current().overrides(&mobile).cloned().unwrap();
                    assert_eq!(snapshot["arkts-no-var"].severity, Warning);
                    assert_eq!(snapshot["arkts-no-var"].scopes, vec![scoped.clone()]);
                    assert!(!snapshot.contains_key("arkts-no-any"));
                    assert!(super::super::changed(SettingsPage::Inspections));

                    // Cancel discards both rule and profile draft changes.
                    store::close_settings_modal();
                    store::select_settings_page(SettingsPage::Inspections);
                    let draft = super::super::inspections();
                    assert_eq!(current(), InspectionProfiles::default());
                    assert_eq!(rule(draft, "arkts-no-var").severity, Error);
                    assert_eq!(rule(draft, "arkts-no-any").severity, Hint);

                    // Apply persists the restored current profile and policies.
                    prepare(draft);
                    let project_snapshot = current().project.clone();
                    restore_defaults(draft);
                    store::apply_toolchain_draft();
                    assert!(!store::settings_page_modified(SettingsPage::Inspections));
                    store::close_settings_modal();
                    store::select_settings_page(SettingsPage::Inspections);
                    let draft = super::super::inspections();
                    assert_eq!(current().active, mobile);
                    assert!(!current().disable_new_rules(&mobile));
                    assert!(current().disable_new_rules(&InspectionProfile::Project));
                    assert_eq!(current().project, project_snapshot);
                    let restored = rule(draft, "arkts-no-var");
                    assert!(restored.enabled);
                    assert_eq!(restored.severity, Warning);
                    assert_eq!(restored.scopes, vec![scoped]);
                    let restored_other = rule(draft, "arkts-no-any");
                    assert!(restored_other.enabled);
                    assert_eq!(restored_other.severity, Warning);
                    let disk = app_services()
                        .lsp
                        .load_lint_rules(&store::current_project_root())
                        .unwrap();
                    assert_eq!(disk[0].severity, Warning);
                    assert_eq!(disk[1].severity, Warning);
                    done.set(true);
                },
            ))
            .child(when(
                move || done.get(),
                || text("Restore defaults verified"),
            ))
    }

    #[test]
    fn restore_defaults_is_draft_only_per_profile_and_keeps_policies_and_scopes()
    -> Result<(), String> {
        let old = app_services();
        let _restore = Restore(old.clone());
        let rules = vec![
            LintRuleInfo {
                code: "arkts-no-var".into(),
                group: "ArkTS".into(),
                severity: Error,
                default_severity: Warning,
                enabled: true,
                default_enabled: true,
                scopes: Vec::new(),
            },
            LintRuleInfo {
                code: "arkts-no-any".into(),
                group: "ArkTS".into(),
                severity: Hint,
                default_severity: Warning,
                enabled: true,
                default_enabled: true,
                scopes: Vec::new(),
            },
        ];
        set_app_services(AppServices {
            lsp: Arc::new(Policy(Mutex::new(rules))),
            ..old
        });
        let mut ui = nsh_testing::Headless::start(nsh_engine::EngineConfig::new(
            nsh_testing::windowed_root::<RestoreDefaultsFixture>(),
        ))
        .expect("restore defaults");
        ui.wait_for("Exercise restore defaults")?;
        ui.press("Exercise restore defaults")?;
        ui.wait_for("Restore defaults verified")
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
