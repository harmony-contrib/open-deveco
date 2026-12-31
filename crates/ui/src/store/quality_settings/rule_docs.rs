//! Rule documentation catalog and row selection for the Inspections settings page.
use super::*;
use open_deveco_core::LintRuleDocumentation;

/// Catalog loaded once per Settings modal from the active language service.
#[derive(Default, Clone)]
pub(crate) struct RuleDocs {
    pub loaded: bool,
    pub error: Option<String>,
    pub items: Vec<LintRuleDocumentation>,
}

/// The rule currently linked to the Settings details pane. Selection is view
/// state only and never changes a rule's enabled state or draft.
#[derive(Clone, Default, PartialEq, Eq)]
pub(crate) struct RuleSelection(pub Option<String>);

pub(crate) fn docs() -> Signal<RuleDocs> {
    let docs = local::<RuleDocs>();
    if !docs.with_untracked(|d| d.loaded) {
        let mut next = RuleDocs {
            loaded: true,
            ..Default::default()
        };
        match app_services().lsp.lint_rule_docs() {
            Ok(items) => next.items = items,
            Err(error) => next.error = Some(super::super::format_err_detail(&error)),
        }
        docs.set(next);
    }
    docs
}

pub(crate) fn selection() -> Signal<RuleSelection> {
    local::<RuleSelection>()
}

pub(crate) fn select(code: &str) {
    let state = selection();
    if state.with_untracked(|s| s.0.as_deref() != Some(code)) {
        state.set(RuleSelection(Some(code.to_owned())));
    }
}

pub(crate) fn reset() {
    local::<RuleDocs>().set(RuleDocs::default());
    local::<RuleSelection>().set(RuleSelection::default());
}
