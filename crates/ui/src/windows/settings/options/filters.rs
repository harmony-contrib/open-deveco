//! View-only filters for the Inspections rule list. They combine with the
//! local text query and never touch the rule draft or saved preferences.
use super::*;
use crate::controls::{
    context_submenu_with_id, icon_menu_check_action, icon_menu_with_test_id, menu_action,
    menu_divider,
};
use open_deveco_core::{DiagnosticSeverity, LintRuleInfo};
use std::collections::BTreeSet;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(super) enum SeverityFilter {
    Error,
    Warning,
    WeakWarning,
}

impl SeverityFilter {
    pub(super) const ALL: [Self; 3] = [Self::Error, Self::Warning, Self::WeakWarning];

    pub(super) fn of(severity: DiagnosticSeverity) -> Self {
        match severity {
            DiagnosticSeverity::Error => Self::Error,
            DiagnosticSeverity::Warning => Self::Warning,
            DiagnosticSeverity::Information | DiagnosticSeverity::Hint => Self::WeakWarning,
        }
    }

    pub(super) fn label_key(self) -> &'static str {
        match self {
            Self::Error => "interaction.error",
            Self::Warning => "interaction.warning",
            Self::WeakWarning => "settings.inspections_filter_weak_warning",
        }
    }

    fn test_id(self) -> &'static str {
        match self {
            Self::Error => "inspections.filter.error",
            Self::Warning => "inspections.filter.warning",
            Self::WeakWarning => "inspections.filter.weak-warning",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(super) enum RuleLanguage {
    ArkTs,
    Cpp,
    Unknown,
}

impl RuleLanguage {
    pub(super) fn label_key(self) -> &'static str {
        match self {
            Self::ArkTs => "settings.inspections_filter_arkts",
            Self::Cpp => "settings.inspections_filter_cpp",
            Self::Unknown => "settings.inspections_filter_unknown_language",
        }
    }

    fn test_id(self) -> &'static str {
        match self {
            Self::ArkTs => "inspections.filter.language.arkts",
            Self::Cpp => "inspections.filter.language.cpp",
            Self::Unknown => "inspections.filter.language.unknown",
        }
    }
}

/// Rule metadata has no explicit language field, so classify by the known
/// rule-set group first and fall back to the rule code prefix. Anything else
/// stays in the explicit `Unknown` bucket instead of being guessed.
pub(super) fn language_of(rule: &LintRuleInfo) -> RuleLanguage {
    let group = rule.group.trim().to_ascii_lowercase();
    if group.starts_with("c/c++") || group.starts_with("cpp") || group.contains("clang-tidy") {
        return RuleLanguage::Cpp;
    }
    let code = rule.code.trim().to_ascii_lowercase();
    if code == "clang-tidy" || code.starts_with("@cppaudit/") {
        return RuleLanguage::Cpp;
    }
    let arkts_group = group.starts_with("arkts")
        || matches!(
            group.as_str(),
            "arkui"
                | "performance"
                | "security"
                | "correctness"
                | "cross-device"
                | "stylistic"
                | "i18n"
                | "previewer"
                | "compatibility"
        );
    let arkts_code = [
        "arkts-",
        "@arkts/",
        "@arkui/",
        "@performance/",
        "@security/",
        "@correctness/",
        "@cross-device-app-dev/",
        "@hw-stylistic/",
        "@i18n/",
        "@previewer/",
        "@compatibility/",
        "@typescript-eslint/",
    ]
    .iter()
    .any(|prefix| code.starts_with(prefix));
    if arkts_group || arkts_code {
        RuleLanguage::ArkTs
    } else {
        RuleLanguage::Unknown
    }
}

/// Empty severity/language sets mean "all", matching the reference filter
/// controls; checking an item narrows results to the checked set.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct FilterState {
    severities: BTreeSet<SeverityFilter>,
    languages: BTreeSet<RuleLanguage>,
}

impl FilterState {
    pub(super) fn is_active(&self) -> bool {
        !self.severities.is_empty() || !self.languages.is_empty()
    }

    pub(super) fn has_severity_filter(&self) -> bool {
        !self.severities.is_empty()
    }

    pub(super) fn toggle_severity(&mut self, filter: SeverityFilter) {
        if !self.severities.remove(&filter) {
            self.severities.insert(filter);
        }
    }

    pub(super) fn toggle_language(&mut self, language: RuleLanguage) {
        if !self.languages.remove(&language) {
            self.languages.insert(language);
        }
    }

    pub(super) fn accepts_severity(&self, severity: DiagnosticSeverity) -> bool {
        self.severities.is_empty() || self.severities.contains(&SeverityFilter::of(severity))
    }

    pub(super) fn accepts_language(&self, language: RuleLanguage) -> bool {
        self.languages.is_empty() || self.languages.contains(&language)
    }

    #[cfg(test)]
    pub(super) fn accepts(&self, rule: &LintRuleInfo) -> bool {
        self.accepts_severity(rule.severity) && self.accepts_language(language_of(rule))
    }
}

pub(super) fn menu(
    filter: Signal<FilterState>,
    query: Signal<String>,
    languages: &[RuleLanguage],
) -> nsh_base::MenuElement {
    let mut menu = icon_menu_with_test_id(
        Lucide::Funnel,
        "settings.inspections_filter_menu",
        26.,
        "inspections.filter",
    );
    for severity in SeverityFilter::ALL {
        let checked = move || filter.with(|state| state.severities.contains(&severity));
        menu = menu.child(
            icon_menu_check_action(checked, tr(severity.label_key()), move || {
                filter.update(|state| state.toggle_severity(severity));
            })
            .test_id(severity.test_id()),
        );
    }
    if !languages.is_empty() {
        menu = menu.child(menu_divider());
        let mut items: Vec<AnyElement> = Vec::with_capacity(languages.len());
        for &language in languages {
            let checked = move || filter.with(|state| state.languages.contains(&language));
            items.push(
                icon_menu_check_action(checked, tr(language.label_key()), move || {
                    filter.update(|state| state.toggle_language(language));
                })
                .test_id(language.test_id())
                .into_element(),
            );
        }
        menu = menu.child(context_submenu_with_id(
            "inspections.filter.language",
            None,
            tr("settings.inspections_filter_language"),
            items,
        ));
    }
    menu.child(menu_divider()).child(
        menu_action(tr("settings.inspections_filter_clear"), move || {
            filter.set(FilterState::default());
            query.set(String::new());
        })
        .test_id("inspections.filter.clear")
        .disabled(move || {
            !filter.with(|state| state.is_active()) && query.with(|value| value.is_empty())
        }),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rule(code: &str, group: &str, severity: DiagnosticSeverity) -> LintRuleInfo {
        LintRuleInfo {
            code: code.into(),
            group: group.into(),
            enabled: true,
            severity,
            default_enabled: true,
            default_severity: severity,
            scopes: Vec::new(),
        }
    }

    #[test]
    fn weak_warning_groups_information_and_hint() {
        assert_eq!(
            SeverityFilter::of(DiagnosticSeverity::Information),
            SeverityFilter::WeakWarning
        );
        assert_eq!(
            SeverityFilter::of(DiagnosticSeverity::Hint),
            SeverityFilter::WeakWarning
        );
        assert_eq!(
            SeverityFilter::of(DiagnosticSeverity::Error),
            SeverityFilter::Error
        );
        assert_eq!(
            SeverityFilter::of(DiagnosticSeverity::Warning),
            SeverityFilter::Warning
        );
    }

    #[test]
    fn languages_prefer_groups_then_code_prefixes_and_keep_unknown_explicit() {
        assert_eq!(
            language_of(&rule(
                "arkts-no-var",
                "ArkTS Recommended",
                DiagnosticSeverity::Error
            )),
            RuleLanguage::ArkTs
        );
        assert_eq!(
            language_of(&rule(
                "@hw-stylistic/component-name",
                "Stylistic",
                DiagnosticSeverity::Information
            )),
            RuleLanguage::ArkTs
        );
        assert_eq!(
            language_of(&rule(
                "@cppaudit/close-handle-scope",
                "C/C++ Native",
                DiagnosticSeverity::Error
            )),
            RuleLanguage::Cpp
        );
        assert_eq!(
            language_of(&rule("clang-tidy", "Custom", DiagnosticSeverity::Warning)),
            RuleLanguage::Cpp
        );
        assert_eq!(
            language_of(&rule(
                "plugin-custom-rule",
                "Plugin (demo)",
                DiagnosticSeverity::Warning
            )),
            RuleLanguage::Unknown
        );
    }

    #[test]
    fn filter_combines_severity_and_language_as_allow_lists() {
        let error_arkts = rule("arkts-no-var", "ArkTS", DiagnosticSeverity::Error);
        let warning_cpp = rule("cpp-check", "C/C++ Native", DiagnosticSeverity::Warning);
        let hint_arkts = rule("arkts-hint", "ArkTS", DiagnosticSeverity::Hint);
        let mut filter = FilterState::default();
        assert!(filter.accepts(&error_arkts));
        assert!(filter.accepts(&warning_cpp));
        assert!(filter.accepts(&hint_arkts));

        filter.toggle_severity(SeverityFilter::Error);
        assert!(filter.accepts(&error_arkts));
        assert!(!filter.accepts(&warning_cpp));
        assert!(!filter.accepts(&hint_arkts));

        filter.toggle_severity(SeverityFilter::WeakWarning);
        assert!(filter.accepts(&hint_arkts));
        assert!(!filter.accepts(&warning_cpp));

        filter.toggle_language(RuleLanguage::ArkTs);
        assert!(filter.accepts(&error_arkts));
        assert!(filter.accepts(&hint_arkts));
        assert!(!filter.accepts(&warning_cpp));

        filter = FilterState::default();
        filter.toggle_language(RuleLanguage::Unknown);
        assert!(!filter.accepts(&error_arkts));
        assert!(!filter.accepts(&warning_cpp));
    }
}
