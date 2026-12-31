//! Named file scopes for inspection overrides and the scope currently edited
//! for each rule. Scope definitions stay in the settings draft until Apply.
use super::*;
use crate::store;
use open_deveco_core::model::InspectionScope;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) enum RuleScopeSelection {
    #[default]
    All,
    Patterns(Vec<String>),
}

pub(crate) fn selection() -> Signal<std::collections::BTreeMap<usize, RuleScopeSelection>> {
    crate::projects::local()
}

pub(crate) fn selected(index: usize) -> RuleScopeSelection {
    selection().with(|map| map.get(&index).cloned().unwrap_or_default())
}

pub(crate) fn select(index: usize, value: RuleScopeSelection) {
    selection().update(|map| {
        if value == RuleScopeSelection::All {
            map.remove(&index);
        } else {
            map.insert(index, value);
        }
    });
}

pub(crate) fn reset_selection() {
    selection().set(Default::default());
}

pub(crate) fn current() -> Vec<InspectionScope> {
    if !has_project() {
        return store::draft_pref(|p| p.new_project_inspection_scopes.clone());
    }
    let root = store::current_project_root();
    store::draft_pref(|p| p.inspection_scopes.get(&root).cloned().unwrap_or_default())
}

pub(crate) fn save(next: Vec<InspectionScope>) {
    let project = has_project();
    let root = store::current_project_root();
    let previous = current();
    let remapped: Vec<(Vec<String>, Vec<String>)> = next
        .iter()
        .filter_map(|scope| {
            previous
                .iter()
                .find(|old| old.name == scope.name && old.patterns != scope.patterns)
                .map(|old| (old.patterns.clone(), scope.patterns.clone()))
        })
        .collect();
    store::edit_pref(|p| {
        if project {
            if next.is_empty() {
                p.inspection_scopes.remove(&root);
            } else {
                p.inspection_scopes.insert(root.clone(), next.clone());
            }
        } else if next.is_empty() {
            p.new_project_inspection_scopes.clear();
        } else {
            p.new_project_inspection_scopes = next.clone();
        }
    });
    let rules = local::<Draft<Vec<LintRuleInfo>>>();
    rules.update(|draft| {
        for rule in &mut draft.value {
            for scope in &mut rule.scopes {
                if let Some((_, patterns)) = remapped.iter().find(|(old, _)| *old == scope.files) {
                    scope.files = patterns.clone();
                }
            }
            sort_rule_scopes(rule, &next);
        }
    });
}

/// Keep rule scope overrides in the shared scope priority order. Raw scopes
/// without a named definition stay after the named ones.
pub(crate) fn sort_rule_scopes(rule: &mut LintRuleInfo, definitions: &[InspectionScope]) {
    rule.scopes.sort_by_key(|scope| {
        definitions
            .iter()
            .position(|definition| definition.patterns == scope.files)
            .unwrap_or(usize::MAX)
    });
}

pub(crate) fn changed() -> bool {
    if !has_project() {
        return store::draft_pref(|p| p.new_project_inspection_scopes.clone())
            != store::preferences().new_project_inspection_scopes;
    }
    let root = store::current_project_root();
    store::draft_pref(|p| p.inspection_scopes.get(&root).cloned().unwrap_or_default())
        != store::preferences()
            .inspection_scopes
            .get(&root)
            .cloned()
            .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::SettingsPage;

    #[component]
    fn ScopeDraftHarness() -> impl IntoElement {
        crate::projects::test_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::LanguageOption::En);
        crate::plugins::initialize();
        crate::store::seed_plugin_editor();
        crate::store::select_settings_page(SettingsPage::Inspections);
        assert_eq!(current(), Vec::new());
        let scopes = vec![InspectionScope {
            name: "Tests".into(),
            patterns: vec!["tests/**".into(), "**/*.test.ets".into()],
        }];
        save(scopes.clone());
        assert!(changed());
        assert_eq!(current(), scopes);
        crate::store::close_settings_modal();
        assert!(!changed());
        assert_eq!(current(), Vec::new());
        nsh_core::prelude::text("scope-draft-ok")
    }

    #[test]
    fn scope_definitions_are_draft_only_until_the_settings_are_committed() -> Result<(), String> {
        let mut app = nsh_testing::Headless::start(nsh_engine::EngineConfig::new(
            nsh_testing::windowed_root::<ScopeDraftHarness>(),
        ))
        .unwrap();
        app.wait_for("scope-draft-ok")
    }
}
