//! One immutable policy per inspection. Editor requests compare the exact config bytes.
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

use globset::{GlobBuilder, GlobSet, GlobSetBuilder};
use open_deveco_core::{CoreError, CoreResult, DiagnosticSeverity as Level, LanguageId};
use oxc_formatter::{JsFormatOptions, QuoteStyle, Semicolons, TrailingCommas};
use serde::Deserialize;
use serde_json::Value;

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Config {
    files: Vec<String>,
    ignore: Vec<String>,
    rule_set: Option<Vec<String>>,
    rules: BTreeMap<String, Value>,
    overrides: Vec<OverrideConfig>,
    #[serde(alias = "format")]
    formatter: Option<Style>,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct OverrideConfig {
    files: Vec<String>,
    #[serde(alias = "excludedFiles")]
    excluded: Vec<String>,
    rules: BTreeMap<String, Value>,
}

#[derive(Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Style {
    #[serde(alias = "tabWidth")]
    indent_width: Option<u8>,
    #[serde(alias = "printWidth")]
    line_width: Option<u16>,
    quote_style: Option<String>,
    single_quote: Option<bool>,
    #[serde(alias = "trailingComma")]
    trailing_commas: Option<String>,
    semi: Option<bool>,
}

pub(crate) const DEFAULT_CONFIG: &str = r#"{
  "files": ["**/*.{ets,ts,mts,cts,tsx,js,jsx,mjs,cjs,c,cc,cpp,cxx,h,hh,hpp,hxx,inl}", "**/module.json5", "**/resources/*/element/*.{json,json5}"],
  "ignore": ["**/build/**", "**/oh_modules/**", "**/node_modules/**"],
  "ruleSet": [
    "plugin:@arkts/recommended",
    "plugin:@correctness/recommended",
    "plugin:@performance/recommended",
    "plugin:@cross-device-app-dev/recommended",
    "plugin:@security/recommended",
    "plugin:@hw-stylistic/recommended",
    "plugin:@cppaudit/recommended",
    "plugin:@i18n/recommended"
  ],
  "rules": {}
}
"#;

fn invalid(message: impl std::fmt::Display) -> CoreError {
    CoreError::InvalidInput(format!("code-linter.json5: {message}"))
}

impl Style {
    fn options(&self, ark: bool) -> CoreResult<JsFormatOptions> {
        let mut options = JsFormatOptions::default();
        if let Some(width) = self.indent_width {
            options.indent_width = width
                .try_into()
                .map_err(|_| invalid("invalid indentWidth"))?;
        }
        if let Some(width) = self.line_width {
            options.line_width = width.try_into().map_err(|_| invalid("invalid lineWidth"))?;
        }
        options.quote_style = match self.quote_style.as_deref() {
            Some("single") => QuoteStyle::Single,
            Some("double") => QuoteStyle::Double,
            None if self.single_quote.unwrap_or(ark) => QuoteStyle::Single,
            None => QuoteStyle::Double,
            _ => return Err(invalid("quoteStyle must be single or double")),
        };
        options.semicolons = if self.semi.unwrap_or(!ark) {
            Semicolons::Always
        } else {
            Semicolons::AsNeeded
        };
        options.trailing_commas = match self.trailing_commas.as_deref() {
            Some("all") | None => TrailingCommas::All,
            Some("es5") => TrailingCommas::Es5,
            Some("none") => TrailingCommas::None,
            _ => return Err(invalid("trailingComma must be all, es5 or none")),
        };
        Ok(options)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Group {
    Recommended,
    Strict,
    Performance,
    Security,
    Correctness,
    CrossDevice,
    Stylistic,
    Native,
    ClangTidy,
    I18n,
    Previewer,
    Compatibility,
}

impl Group {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Recommended => "ArkTS Recommended",
            Self::Strict => "ArkTS Strict",
            Self::Performance => "Performance",
            Self::Security => "Security",
            Self::Correctness => "Correctness",
            Self::CrossDevice => "Cross-Device",
            Self::Stylistic => "Stylistic",
            Self::Native => "C/C++ Native",
            Self::ClangTidy => "C/C++ Clang-Tidy",
            Self::I18n => "I18N",
            Self::Previewer => "Previewer",
            Self::Compatibility => "Compatibility",
        }
    }
}

macro_rules! rules {
    ($($name:ident, $group:ident, $level:ident, $code:literal $(| $alias:literal)*;)+) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
        pub(crate) enum Rule { $($name,)+ }
        impl Rule {
            pub(crate) fn parse(code: &str) -> Option<Self> {
                match code {
                    $($code $(| $alias)* => Some(Self::$name),)+
                    _ => None,
                }
            }

            pub(crate) fn codes(self) -> &'static [&'static str] {
                match self { $(Self::$name => &[$code $(, $alias)*],)+ }
            }

            pub(crate) fn catalog() -> &'static [(Group, Self, &'static str, Level)] {
                &[$( (Group::$group, Self::$name, $code, Level::$level), )+]
            }

            fn preset(group: Group) -> impl Iterator<Item = (Self, Setting)> {
                Self::catalog()
                    .iter()
                    .copied()
                    .filter(move |(g, rule, ..)| {
                        if *g == Group::I18n && matches!(group, Group::Strict | Group::Recommended) {
                            return group == Group::Strict || *rule != Self::Hybrid;
                        }
                        *g == group || (group == Group::Strict && *g == Group::Recommended)
                    })
                    .map(|(_, rule, code, level)| (rule, Setting { code: code.into(), level }))
            }
        }
    };
}
rules! {
    Missing, I18n, Warning, "@i18n/translation-not-provided";
    Redundant, I18n, Error, "@i18n/redundant-translation";
    FormatArgs, I18n, Warning, "@i18n/inconsistent-formatting-arguments";
    Quantity, I18n, Error, "@i18n/quantity-translation";
    ArrayLength, I18n, Warning, "@i18n/inconsistent-array-length";
    Hybrid, I18n, Warning, "@i18n/hybrid-string";
    LeftRight, I18n, Warning, "@i18n/left-right-attribute";
    Symmetry, I18n, Warning, "@i18n/padding-margin-symmetry";
    Var, Recommended, Error, "arkts-no-var" | "@arkts/no-var" | "no-var" | "@typescript-eslint/no-var";
    Any, Recommended, Warning, "arkts-no-any-unknown" | "@arkts/no-any-unknown" | "@typescript-eslint/no-explicit-any";
    Equality, Recommended, Warning, "arkts-no-loose-eq" | "@arkts/no-loose-eq" | "eqeqeq" | "@typescript-eslint/eqeqeq";
    Ignore, Recommended, Warning, "arkts-no-ts-ignore" | "@arkts/no-ts-ignore" | "@typescript-eslint/ban-ts-comment";
    Entry, Recommended, Error, "arkui-entry-build" | "@arkts/entry-build" | "@arkui/entry-build";
    Debugger, Recommended, Warning, "no-debugger";
    Unknown, Strict, Error, "@arkts/no-unknown";
    NonNull, Strict, Warning, "@typescript-eslint/no-non-null-assertion";
    Unused, Strict, Warning, "@typescript-eslint/no-unused-vars";
    Const, Strict, Warning, "prefer-const" | "@typescript-eslint/prefer-const";
    Delete, Strict, Error, "@arkts/no-delete";
    With, Strict, Error, "@arkts/no-with";
    ForIn, Strict, Warning, "@arkts/no-for-in";
    Intersection, Strict, Error, "@arkts/no-intersection-types" | "arkts-no-intersection-types";
    Mapped, Strict, Error, "@arkts/no-mapped-types" | "arkts-no-mapped-types";
    TypeLiteral, Strict, Error, "@arkts/no-obj-literals-as-types" | "arkts-no-obj-literals-as-types";
    Symbol, Strict, Error, "@arkts/no-symbol" | "arkts-no-symbol";
    EmptyArray, Performance, Warning, "@performance/prefer-array-literal";
    EmptyObject, Performance, Warning, "@performance/prefer-object-literal";
    InsecureTls, Security, Error, "@security/no-tls-verification-bypass";
    WebDebugging, Security, Warning, "@security/no-web-debugging";
    WildcardMessage, Security, Warning, "@security/no-wildcard-post-message";
    SyncInBuild, Performance, Warning, "@performance/no-sync-in-build";
    NewInBuild, Performance, Warning, "@performance/no-new-in-build" | "@performance/no-object-in-build";
    ForEach, Performance, Warning, "@performance/prefer-lazy-foreach" | "@performance/prefer-lazy-for-each";
    Key, Performance, Warning, "@arkui/foreach-key";
    Credential, Security, Error, "@security/no-hardcoded-credentials" | "@security/no-hardcoded-password";
    Crypto, Security, Error, "@security/no-weak-crypto" | "@security/no-insecure-crypto";
    NewFunction, Security, Error, "@security/no-new-func" | "no-new-func";
    ImpliedEval, Security, Error, "@security/no-implied-eval" | "@typescript-eslint/no-implied-eval";
    StateWrite, Correctness, Error, "@correctness/no-state-write-in-build";
    StateVersion, Correctness, Error, "@correctness/state-version";
    StateParam, Correctness, Error, "@correctness/v2-param";
    StateEvent, Correctness, Error, "@correctness/v2-event";
    StateObserver, Correctness, Error, "@correctness/v2-observer";
    DeepWrite, Correctness, Warning, "@correctness/observe-nested-state";
    ReuseHook, Correctness, Warning, "@correctness/reusable-lifecycle";
    ReuseItem, Performance, Warning, "@performance/reuse-list-item";
    LayoutDepth, Performance, Warning, "@performance/avoid-deep-layout";
    FixedSize, CrossDevice, Warning, "@cross-device-app-dev/no-fixed-screen-size";
    WebFiles, Security, Error, "@security/restrict-web-file-access";
    Random, Security, Warning, "@security/no-insecure-random";
    Ability, Security, Warning, "@security/check-exported-ability";
    ComponentName, Stylistic, Information, "@hw-stylistic/component-name";
    Scope, Native, Error, "@cppaudit/close-handle-scope";
    Environment, Native, Warning, "@cppaudit/no-shared-env";
    Status, Native, Warning, "@cppaudit/check-napi-status";
    ClangTidy, ClangTidy, Warning, "clang-tidy";
    Eval, Security, Error, "@security/no-eval" | "no-eval";
    WebJsProxy, Security, Error, "@security/no-unsafe-js-proxy";
    WantDeserialization, Security, Warning, "@security/validate-want-parameters";
    PrivacyApi, Security, Warning, "@security/check-privacy-permission";
    PreviewerTopLevelSideEffect, Previewer, Warning, "@previewer/no-top-level-side-effect";
    PreviewerUnsupportedApi, Previewer, Warning, "@previewer/no-unsupported-native-import";
    CompatDeprecatedApi, Compatibility, Warning, "@compatibility/no-deprecated-api";
    CompatApiGuard, Compatibility, Warning, "@compatibility/check-device-api";
}

#[derive(Clone)]
pub(crate) struct Setting {
    pub code: Box<str>,
    pub level: Level,
}

#[derive(Clone)]
struct ScopedRules {
    files: GlobSet,
    excluded: GlobSet,
    files_raw: Vec<String>,
    /// Present keys were explicitly set by this override; `None` disables the rule.
    rules: BTreeMap<Rule, Option<Setting>>,
    external: BTreeMap<String, Option<Level>>,
}

impl ScopedRules {
    fn matches(&self, relative: &Path) -> bool {
        self.files.is_match(relative) && !self.excluded.is_match(relative)
    }
}

type ParsedScopedRules = (
    BTreeMap<Rule, Option<Setting>>,
    BTreeMap<String, Option<Level>>,
);

#[derive(Clone)]
pub(crate) struct Policy {
    root: PathBuf,
    pub configured: bool,
    pub(crate) allowed_terms: Vec<String>,
    files: GlobSet,
    ignore: GlobSet,
    settings: BTreeMap<Rule, Setting>,
    external: BTreeMap<String, Option<Level>>,
    overrides: Vec<ScopedRules>,
    style: Option<Style>,
}

fn patterns(items: Vec<String>) -> CoreResult<GlobSet> {
    let mut set = GlobSetBuilder::new();
    for item in items {
        let item = item.trim_start_matches("./").trim_end_matches('/');
        set.add(
            GlobBuilder::new(item)
                .literal_separator(true)
                .backslash_escape(false)
                .build()
                .map_err(invalid)?,
        );
    }
    set.build().map_err(invalid)
}

fn severity(value: &Value) -> CoreResult<Option<Level>> {
    let value = value.get(0).unwrap_or(value);
    match value.as_str() {
        Some("warn" | "warning") => Ok(Some(Level::Warning)),
        Some("error") => Ok(Some(Level::Error)),
        Some("info" | "information") => Ok(Some(Level::Information)),
        Some("hint") => Ok(Some(Level::Hint)),
        Some("off") => Ok(None),
        _ if value == 0 || value == false => Ok(None),
        _ if value == 1 => Ok(Some(Level::Warning)),
        _ if value == 2 || value == true => Ok(Some(Level::Error)),
        _ => Err(invalid("expected error, warn, info, hint or off")),
    }
}

impl Default for Policy {
    fn default() -> Self {
        Self {
            root: PathBuf::new(),
            configured: false,
            external: Default::default(),
            allowed_terms: Vec::new(),
            files: GlobSet::empty(),
            ignore: GlobSet::empty(),
            settings: [
                Group::Recommended,
                Group::Correctness,
                Group::CrossDevice,
                Group::Stylistic,
                Group::Native,
            ]
            .into_iter()
            .flat_map(Rule::preset)
            .chain(Rule::preset(Group::Security).filter(|(rule, _)| {
                matches!(
                    rule,
                    Rule::WebFiles
                        | Rule::InsecureTls
                        | Rule::WebDebugging
                        | Rule::WildcardMessage
                        | Rule::Random
                        | Rule::Ability
                        | Rule::WebJsProxy
                        | Rule::WantDeserialization
                        | Rule::PrivacyApi
                )
            }))
            .chain(Rule::preset(Group::ClangTidy))
            .chain(Rule::preset(Group::Previewer))
            .chain(Rule::preset(Group::Compatibility))
            .chain(Rule::preset(Group::Performance).filter(|(rule, _)| {
                matches!(
                    rule,
                    Rule::ReuseItem | Rule::LayoutDepth | Rule::EmptyArray | Rule::EmptyObject
                )
            }))
            .collect(),
            overrides: Vec::new(),
            style: None,
        }
    }
}

impl Policy {
    fn parse(root: &Path, text: &str) -> CoreResult<Self> {
        let mut cfg: Config = json5::from_str(text).map_err(invalid)?;
        let mut settings = BTreeMap::new();
        for name in cfg.rule_set.unwrap_or_else(|| vec!["recommended".into()]) {
            let (family, preset) = match name.strip_prefix("plugin:@") {
                None => (name.as_str(), None),
                Some(plugin) => {
                    let (family, preset) = plugin.split_once('/').ok_or_else(|| invalid(&name))?;
                    if preset.is_empty()
                        || !preset
                            .bytes()
                            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
                    {
                        return Err(invalid(format!("unsupported ruleSet {name}")));
                    }
                    (family, Some(preset))
                }
            };
            let group = match (family, preset) {
                ("recommended", None) => Group::Recommended,
                ("strict", None) | ("arkts" | "typescript-eslint", Some("all" | "strict")) => {
                    Group::Strict
                }
                ("arkts" | "typescript-eslint", Some(_)) => Group::Recommended,
                ("i18n", Some("recommended")) => {
                    settings.extend(
                        Rule::preset(Group::I18n).filter(|(rule, _)| *rule != Rule::Hybrid),
                    );
                    continue;
                }
                ("i18n", None | Some("all")) => Group::I18n,
                ("performance", _) => Group::Performance,
                ("security", _) => Group::Security,
                ("correctness", _) => Group::Correctness,
                ("cross-device-app-dev", _) => Group::CrossDevice,
                ("hw-stylistic", _) => Group::Stylistic,
                ("cppaudit", _) => Group::Native,
                ("previewer", _) => Group::Previewer,
                ("compatibility", _) => Group::Compatibility,
                // Private vendor presets are not shipped in the open-source analyzer.
                ("private", Some(_)) => continue,
                _ => return Err(invalid(format!("unsupported ruleSet {name}"))),
            };
            settings.extend(Rule::preset(group));
        }
        // The combined ArkTS rule covers both keywords. A narrower override
        // for just one keyword takes precedence, regardless of key order.
        for code in ["arkts-no-any-unknown", "@arkts/no-any-unknown"] {
            if let Some(value) = cfg.rules.remove(code) {
                for rule in [Rule::Any, Rule::Unknown] {
                    Self::override_rule(&mut settings, rule, code, &value)?;
                }
            }
        }
        if let Some(value) = cfg.rules.remove("@i18n/*") {
            for (rule, setting) in Rule::preset(Group::I18n) {
                Self::override_rule(&mut settings, rule, &setting.code, &value)?;
            }
        }
        settings.extend(Rule::preset(Group::ClangTidy));
        let mut allowed_terms = Vec::new();
        let mut external = BTreeMap::new();
        for (code, value) in cfg.rules {
            let Some(rule) = Rule::parse(&code) else {
                if let Ok(level) = severity(&value) {
                    external.insert(code, level);
                }
                continue;
            };
            if rule == Rule::Hybrid
                && let Some(terms) = value.pointer("/1/allow")
            {
                allowed_terms =
                    serde_json::from_value::<Vec<String>>(terms.clone()).map_err(invalid)?;
                allowed_terms.retain(|word| !word.is_empty());
            }
            Self::override_rule(&mut settings, rule, &code, &value)?;
        }
        let mut overrides = Vec::with_capacity(cfg.overrides.len());
        for item in cfg.overrides {
            if item.files.is_empty() || item.files.iter().any(|f| f.trim().is_empty()) {
                return Err(invalid("override files must contain at least one glob"));
            }
            let (rules, overrides_external) = Self::parse_scoped_rules(item.rules)?;
            overrides.push(ScopedRules {
                files: patterns(item.files.clone())?,
                excluded: patterns(item.excluded)?,
                files_raw: item.files,
                rules,
                external: overrides_external,
            });
        }
        if let Some(style) = &cfg.formatter {
            style.options(true)?;
        }
        Ok(Self {
            root: root.into(),
            configured: true,
            allowed_terms,
            files: patterns(cfg.files)?,
            ignore: patterns(cfg.ignore)?,
            settings,
            style: cfg.formatter,
            overrides,
            external,
        })
    }

    fn parse_scoped_rules(mut input: BTreeMap<String, Value>) -> CoreResult<ParsedScopedRules> {
        let mut rules = BTreeMap::new();
        let mut external = BTreeMap::new();
        for code in ["arkts-no-any-unknown", "@arkts/no-any-unknown"] {
            if let Some(value) = input.remove(code) {
                for rule in [Rule::Any, Rule::Unknown] {
                    Self::set_scoped_rule(&mut rules, rule, code, &value)?;
                }
            }
        }
        if let Some(value) = input.remove("@i18n/*") {
            for (rule, setting) in Rule::preset(Group::I18n) {
                Self::set_scoped_rule(&mut rules, rule, &setting.code, &value)?;
            }
        }
        for (code, value) in input {
            let Some(rule) = Rule::parse(&code) else {
                if let Ok(level) = severity(&value) {
                    external.insert(code, level);
                }
                continue;
            };
            Self::set_scoped_rule(&mut rules, rule, &code, &value)?;
        }
        Ok((rules, external))
    }

    fn set_scoped_rule(
        rules: &mut BTreeMap<Rule, Option<Setting>>,
        rule: Rule,
        code: &str,
        value: &Value,
    ) -> CoreResult<()> {
        let level = severity(value)?;
        rules.insert(
            rule,
            level.map(|level| Setting {
                code: code.into(),
                level,
            }),
        );
        Ok(())
    }

    fn override_rule(
        settings: &mut BTreeMap<Rule, Setting>,
        rule: Rule,
        code: &str,
        value: &Value,
    ) -> CoreResult<()> {
        if let Some(level) = severity(value)? {
            settings.insert(
                rule,
                Setting {
                    code: code.into(),
                    level,
                },
            );
        } else {
            settings.remove(&rule);
        }
        Ok(())
    }

    fn relative<'a>(&self, path: &'a Path) -> &'a Path {
        path.strip_prefix(&self.root).unwrap_or(path)
    }

    fn external_from(map: &BTreeMap<String, Option<Level>>, code: &str) -> Option<Option<Level>> {
        map.get(canonical_code(code))
            .copied()
            .or_else(|| map.get(code).copied())
    }

    pub(crate) fn external_level_for(
        &self,
        path: &Path,
        code: &str,
        original: Level,
    ) -> Option<Level> {
        if !self.configured {
            return Some(original);
        }
        let canonical = canonical_code(code);
        let relative = self.relative(path);
        if let Some(rule) = Rule::parse(canonical) {
            for scope in &self.overrides {
                if scope.matches(relative)
                    && let Some(value) = scope.rules.get(&rule)
                {
                    return value.as_ref().map(|setting| setting.level);
                }
            }
            self.settings.get(&rule).map(|setting| setting.level)
        } else {
            for scope in &self.overrides {
                if scope.matches(relative)
                    && let Some(value) = Self::external_from(&scope.external, code)
                {
                    return value;
                }
            }
            Self::external_from(&self.external, code).unwrap_or(Some(original))
        }
    }

    pub(crate) fn limited(&self, groups: &[String]) -> Self {
        let mut selected = self.clone();
        selected.settings.retain(|rule, _| {
            Rule::catalog()
                .iter()
                .any(|(group, id, ..)| id == rule && groups.iter().any(|g| g == group.label()))
        });
        for scope in &mut selected.overrides {
            scope.rules.retain(|rule, _| {
                Rule::catalog()
                    .iter()
                    .any(|(group, id, ..)| id == rule && groups.iter().any(|g| g == group.label()))
            });
        }
        selected
    }
    pub(crate) fn enabled(&self, code: &str) -> bool {
        let Some(rule) = Rule::parse(canonical_code(code)) else {
            return false;
        };
        self.settings.contains_key(&rule)
            || self
                .overrides
                .iter()
                .any(|scope| scope.rules.get(&rule).is_some_and(Option::is_some))
    }
    pub(crate) fn rule(&self, id: Rule) -> Option<&Setting> {
        self.settings.get(&id)
    }
    /// Resolve a built-in rule after applying matching file-scope overrides.
    pub(crate) fn rule_for(&self, path: &Path, id: Rule) -> Option<&Setting> {
        let relative = self.relative(path);
        for scope in &self.overrides {
            if scope.matches(relative)
                && let Some(value) = scope.rules.get(&id)
            {
                return value.as_ref();
            }
        }
        self.settings.get(&id)
    }
    pub(crate) fn accepts(&self, path: &Path) -> bool {
        let relative = self.relative(path);
        (self.files.is_empty() || self.files.is_match(relative))
            && !relative.ancestors().any(|p| self.excluded(p))
    }
    pub(crate) fn ignores_dir(&self, path: &Path) -> bool {
        self.excluded(path.strip_prefix(&self.root).unwrap_or(path))
    }
    fn excluded(&self, relative: &Path) -> bool {
        matches!(
            relative.file_name().and_then(|s| s.to_str()),
            Some(
                "node_modules"
                    | "oh_modules"
                    | ".git"
                    | ".hvigor"
                    | "build"
                    | "target"
                    | ".idea"
                    | ".cxx"
                    | ".preview"
            )
        ) || self.ignore.is_match(relative)
    }
    pub(crate) fn format(&self, kind: LanguageId) -> CoreResult<Option<JsFormatOptions>> {
        self.style
            .as_ref()
            .map(|f| f.options(kind == LanguageId::ArkTs))
            .transpose()
    }

    #[cfg(test)]
    pub(crate) fn rules_info(&self) -> Vec<open_deveco_core::LintRuleInfo> {
        self.rules_info_with_plugins(&[])
    }

    fn builtin_scopes(&self, rule: Rule, fallback: Level) -> Vec<open_deveco_core::LintRuleScope> {
        self.overrides
            .iter()
            .filter_map(|scope| {
                scope
                    .rules
                    .get(&rule)
                    .map(|value| open_deveco_core::LintRuleScope {
                        files: scope.files_raw.clone(),
                        enabled: value.is_some(),
                        severity: value.as_ref().map_or(fallback, |setting| setting.level),
                    })
            })
            .collect()
    }

    fn external_scopes(&self, code: &str, fallback: Level) -> Vec<open_deveco_core::LintRuleScope> {
        self.overrides
            .iter()
            .filter_map(|scope| {
                Self::external_from(&scope.external, code).map(|value| {
                    open_deveco_core::LintRuleScope {
                        files: scope.files_raw.clone(),
                        enabled: value.is_some(),
                        severity: value.unwrap_or(fallback),
                    }
                })
            })
            .collect()
    }

    /// Scope overrides parsed for the given rule code, used when saving diffs.
    pub(crate) fn scopes_for_code(&self, code: &str) -> Vec<open_deveco_core::LintRuleScope> {
        if let Some(rule) = Rule::parse(code) {
            let defaults = Policy::default();
            let fallback = self
                .settings
                .get(&rule)
                .or_else(|| defaults.settings.get(&rule))
                .map_or(Level::Warning, |setting| setting.level);
            self.builtin_scopes(rule, fallback)
        } else {
            let fallback = Self::external_from(&self.external, code)
                .flatten()
                .unwrap_or(Level::Warning);
            self.external_scopes(code, fallback)
        }
    }

    pub(crate) fn rules_info_with_plugins(
        &self,
        plugin_rules: &[open_deveco_core::LintRuleInfo],
    ) -> Vec<open_deveco_core::LintRuleInfo> {
        let defaults = Policy::default();
        let mut items: Vec<open_deveco_core::LintRuleInfo> = Rule::catalog()
            .iter()
            .map(|&(group, rule, code, fallback_level)| {
                let current = self.settings.get(&rule);
                let default = defaults.settings.get(&rule);
                let severity = current.map_or(fallback_level, |s| s.level);
                open_deveco_core::LintRuleInfo {
                    code: code.to_owned(),
                    group: group.label().to_owned(),
                    enabled: current.is_some(),
                    severity,
                    default_enabled: default.is_some(),
                    default_severity: default.map_or(fallback_level, |s| s.level),
                    scopes: self.builtin_scopes(rule, severity),
                }
            })
            .collect();
        for rule in plugin_rules {
            if Rule::parse(&rule.code).is_some() {
                continue;
            }
            let effective = Self::external_from(&self.external, &rule.code)
                .unwrap_or_else(|| rule.default_enabled.then_some(rule.default_severity));
            let severity = effective.unwrap_or(rule.default_severity);
            items.push(open_deveco_core::LintRuleInfo {
                code: rule.code.clone(),
                group: rule.group.clone(),
                enabled: effective.is_some(),
                severity,
                default_enabled: rule.default_enabled,
                default_severity: rule.default_severity,
                scopes: self.external_scopes(&rule.code, severity),
            });
        }
        items
    }

    pub(crate) fn plugin_rule_level_for(
        &self,
        path: &Path,
        code: &str,
        default_enabled: bool,
        default_level: Level,
    ) -> Option<Level> {
        let relative = self.relative(path);
        for scope in &self.overrides {
            if scope.matches(relative)
                && let Some(value) = Self::external_from(&scope.external, code)
            {
                return value;
            }
        }
        Self::external_from(&self.external, code)
            .unwrap_or_else(|| default_enabled.then_some(default_level))
    }
}

pub(crate) fn valid_custom_rule_code(code: &str) -> bool {
    !code.is_empty()
        && code.len() <= 128
        && code.bytes().all(|b| {
            b.is_ascii_alphanumeric() || matches!(b, b'.' | b'@' | b'_' | b'-' | b'/' | b':')
        })
}

pub(crate) fn canonical_code(code: &str) -> &str {
    if code.starts_with("clang-tidy/") {
        return "clang-tidy";
    }
    code.strip_prefix("eslint(")
        .and_then(|id| id.strip_suffix(')'))
        .unwrap_or(code)
}

fn level_name(enabled: bool, severity: Level) -> &'static str {
    if !enabled {
        return "off";
    }
    match severity {
        Level::Error => "error",
        Level::Warning => "warn",
        Level::Information => "info",
        Level::Hint => "hint",
    }
}

fn same_rule_key(key: &str, code: &str) -> bool {
    match (Rule::parse(key), Rule::parse(code)) {
        (Some(a), Some(b)) => a == b,
        _ => canonical_code(key) == canonical_code(code),
    }
}

fn override_files(entry: &Value) -> Option<Vec<String>> {
    entry
        .get("files")?
        .as_array()?
        .iter()
        .map(|value| value.as_str().map(str::to_owned))
        .collect()
}

fn same_scope_state(
    a: &open_deveco_core::LintRuleScope,
    b: &open_deveco_core::LintRuleScope,
) -> bool {
    a.files == b.files && a.enabled == b.enabled && (!a.enabled || a.severity == b.severity)
}

fn ensure_overrides(after: &mut Value) -> CoreResult<&mut Vec<Value>> {
    let obj = after
        .as_object_mut()
        .ok_or_else(|| invalid("root value must be an object"))?;
    obj.entry("overrides")
        .or_insert_with(|| Value::Array(Vec::new()))
        .as_array_mut()
        .ok_or_else(|| invalid("overrides must be an array"))
}

fn remove_override_rule(after: &mut Value, code: &str, files: &[String]) -> CoreResult<()> {
    let Some(obj) = after.as_object_mut() else {
        return Err(invalid("root value must be an object"));
    };
    let Some(overrides) = obj.get_mut("overrides") else {
        return Ok(());
    };
    let overrides = overrides
        .as_array_mut()
        .ok_or_else(|| invalid("overrides must be an array"))?;
    let mut removed = false;
    for entry in overrides.iter_mut() {
        if override_files(entry).as_deref() != Some(files) {
            continue;
        }
        if let Some(rules) = entry.get_mut("rules").and_then(Value::as_object_mut) {
            let keys: Vec<String> = rules
                .keys()
                .filter(|key| same_rule_key(key, code))
                .cloned()
                .collect();
            for key in keys {
                rules.remove(&key);
                removed = true;
            }
        }
    }
    if removed {
        overrides.retain(|entry| {
            let Some(map) = entry.as_object() else {
                return true;
            };
            let only_owned_keys = map
                .keys()
                .all(|key| matches!(key.as_str(), "files" | "rules"));
            let empty_rules = map
                .get("rules")
                .and_then(Value::as_object)
                .is_none_or(|rules| rules.is_empty());
            !(only_owned_keys && empty_rules)
        });
    }
    Ok(())
}

fn set_override_rule(
    after: &mut Value,
    code: &str,
    scope: &open_deveco_core::LintRuleScope,
) -> CoreResult<()> {
    let level = level_name(scope.enabled, scope.severity);
    let overrides = ensure_overrides(after)?;
    let target = overrides
        .iter()
        .position(|entry| override_files(entry).as_deref() == Some(scope.files.as_slice()));
    let target = match target {
        Some(index) => index,
        None => {
            overrides.push(serde_json::json!({
                "files": scope.files.clone(),
                "rules": {},
            }));
            overrides.len() - 1
        }
    };
    let entry = overrides[target]
        .as_object_mut()
        .ok_or_else(|| invalid("override entry must be an object"))?;
    let rules = entry
        .entry("rules")
        .or_insert_with(|| Value::Object(Default::default()))
        .as_object_mut()
        .ok_or_else(|| invalid("override rules must be an object"))?;
    let key = rules
        .keys()
        .find(|key| same_rule_key(key, code))
        .cloned()
        .unwrap_or_else(|| code.to_owned());
    let value = Value::String(level.into());
    if let Some(existing) = rules.get_mut(&key) {
        if let Some(options) = existing.as_array_mut() {
            if let Some(first) = options.first_mut() {
                *first = value;
            } else {
                options.push(value);
            }
        } else {
            *existing = value;
        }
    } else {
        rules.insert(key, value);
    }
    // Keep a unique setting when duplicate override blocks target the same files.
    let duplicates: Vec<usize> = overrides
        .iter()
        .enumerate()
        .filter(|(index, entry)| {
            *index != target && override_files(entry).as_deref() == Some(scope.files.as_slice())
        })
        .map(|(index, _)| index)
        .collect();
    for index in duplicates {
        if let Some(rules) = overrides[index]
            .get_mut("rules")
            .and_then(Value::as_object_mut)
        {
            let keys: Vec<String> = rules
                .keys()
                .filter(|key| same_rule_key(key, code))
                .cloned()
                .collect();
            for key in keys {
                rules.remove(&key);
            }
        }
    }
    Ok(())
}

fn reorder_overrides(
    after: &mut Value,
    rules: &[open_deveco_core::LintRuleInfo],
) -> CoreResult<()> {
    let mut nodes: Vec<Vec<String>> = Vec::new();
    let mut edges: Vec<(usize, usize)> = Vec::new();
    for rule in rules {
        let mut indices = Vec::with_capacity(rule.scopes.len());
        for scope in &rule.scopes {
            let index = match nodes.iter().position(|node| *node == scope.files) {
                Some(index) => index,
                None => {
                    nodes.push(scope.files.clone());
                    nodes.len() - 1
                }
            };
            indices.push(index);
        }
        for pair in indices.windows(2) {
            if pair[0] != pair[1] {
                edges.push((pair[0], pair[1]));
            }
        }
    }
    if nodes.is_empty() || edges.is_empty() {
        return Ok(());
    }
    let Some(overrides) = after.get_mut("overrides").and_then(Value::as_array_mut) else {
        return Ok(());
    };
    let mut positions = vec![usize::MAX; nodes.len()];
    let mut known: Vec<(usize, usize)> = Vec::new();
    for (position, entry) in overrides.iter().enumerate() {
        if let Some(files) = override_files(entry)
            && let Some(node) = nodes.iter().position(|node| *node == files)
        {
            positions[node] = positions[node].min(position);
            known.push((position, node));
        }
    }
    let mut indegree = vec![0usize; nodes.len()];
    for &(_, to) in &edges {
        indegree[to] += 1;
    }
    let mut used = vec![false; nodes.len()];
    let mut order = Vec::with_capacity(nodes.len());
    while order.len() < nodes.len() {
        let Some(next) = (0..nodes.len())
            .filter(|&index| !used[index] && indegree[index] == 0)
            .min_by_key(|&index| (positions[index], index))
        else {
            // Inconsistent per-rule orders keep the current configuration order.
            return Ok(());
        };
        used[next] = true;
        order.push(next);
        for &(from, to) in &edges {
            if from == next {
                indegree[to] = indegree[to].saturating_sub(1);
            }
        }
    }
    let current: Vec<usize> = known.iter().map(|(_, node)| *node).collect();
    let mut sorted = known.clone();
    sorted.sort_by_key(|(_, node)| {
        order
            .iter()
            .position(|item| item == node)
            .unwrap_or(usize::MAX)
    });
    if sorted.iter().map(|(_, node)| *node).eq(current) {
        return Ok(());
    }
    let entries: Vec<Value> = sorted
        .iter()
        .map(|(position, _)| overrides[*position].clone())
        .collect();
    for ((position, _), entry) in known.into_iter().zip(entries) {
        overrides[position] = entry;
    }
    Ok(())
}

pub(crate) fn save_rules(
    root: &Path,
    rules: &[open_deveco_core::LintRuleInfo],
) -> CoreResult<PathBuf> {
    use std::io::Write;
    let path = root.join("code-linter.json5");
    let metadata = match fs::symlink_metadata(&path) {
        Ok(m) if m.is_file() => Some(m),
        Ok(_) => return Err(invalid("expected a regular file")),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return Err(invalid(e)),
    };
    let raw = if metadata.is_some() {
        fs::read_to_string(&path).map_err(invalid)?
    } else {
        DEFAULT_CONFIG.to_owned()
    };
    let baseline = if metadata.is_some() {
        Policy::parse(root, &raw)?
    } else {
        Policy::default()
    };
    let before: Value = json5::from_str(&raw).map_err(invalid)?;
    let mut after = before.clone();
    for rule in rules {
        let new = Value::String(level_name(rule.enabled, rule.severity).into());
        if let Some(id) = Rule::parse(&rule.code) {
            let existing = baseline.rule(id);
            if existing.map(|s| s.level) != rule.enabled.then_some(rule.severity) {
                let obj = after
                    .as_object_mut()
                    .ok_or_else(|| invalid("root value must be an object"))?;
                let map = obj
                    .entry("rules")
                    .or_insert_with(|| Value::Object(Default::default()))
                    .as_object_mut()
                    .ok_or_else(|| invalid("rules must be an object"))?;
                // Keep aliases, extra options, unrelated settings and their comments.
                // The combined Any/Unknown spelling belongs to Any; a narrower
                // Unknown setting needs its own key.
                let key = existing
                    .map(|s| s.code.as_ref())
                    .filter(|k| Rule::parse(k) == Some(id) && map.contains_key(*k))
                    .or_else(|| {
                        map.keys()
                            .rev()
                            .find(|k| Rule::parse(k) == Some(id))
                            .map(String::as_str)
                    })
                    .unwrap_or(&rule.code)
                    .to_owned();
                if let Some(Value::Array(options)) = map.get_mut(&key)
                    && let Some(level) = options.first_mut()
                {
                    *level = new;
                } else {
                    map.insert(key, new);
                }
            }
        } else {
            if !valid_custom_rule_code(&rule.code) {
                return Err(invalid(format!("unknown rule {}", rule.code)));
            }
            let current = Policy::external_from(&baseline.external, &rule.code)
                .unwrap_or_else(|| rule.default_enabled.then_some(rule.default_severity));
            if current != rule.enabled.then_some(rule.severity) {
                let obj = after
                    .as_object_mut()
                    .ok_or_else(|| invalid("root value must be an object"))?;
                let map = obj
                    .entry("rules")
                    .or_insert_with(|| Value::Object(Default::default()))
                    .as_object_mut()
                    .ok_or_else(|| invalid("rules must be an object"))?;
                if let Some(Value::Array(options)) = map.get_mut(&rule.code)
                    && let Some(level) = options.first_mut()
                {
                    *level = new;
                } else {
                    map.insert(rule.code.clone(), new);
                }
            }
        }
        for scope in &rule.scopes {
            if scope.files.is_empty() || scope.files.iter().any(|pattern| pattern.trim().is_empty())
            {
                return Err(invalid("override files must contain at least one glob"));
            }
        }
        let previous = baseline.scopes_for_code(&rule.code);
        for old in &previous {
            if !rule.scopes.iter().any(|scope| scope.files == old.files) {
                remove_override_rule(&mut after, &rule.code, &old.files)?;
            }
        }
        for scope in &rule.scopes {
            let unchanged = previous.iter().any(|old| same_scope_state(old, scope));
            if !unchanged {
                set_override_rule(&mut after, &rule.code, scope)?;
            }
        }
    }
    reorder_overrides(&mut after, rules)?;
    if before.get("overrides").is_none()
        && after
            .get("overrides")
            .and_then(Value::as_array)
            .is_some_and(Vec::is_empty)
        && let Some(obj) = after.as_object_mut()
    {
        obj.remove("overrides");
    }
    if before == after && metadata.is_some() {
        return Ok(path);
    }
    let out = open_deveco_json5_edit::patch(&raw, &before, &after).map_err(invalid)?;
    Policy::parse(root, &out)?;
    let mut temp = tempfile::NamedTempFile::new_in(root).map_err(invalid)?;
    temp.write_all(out.as_bytes()).map_err(invalid)?;
    if let Some(meta) = metadata {
        if meta.permissions().readonly() || fs::read_to_string(&path).map_err(invalid)? != raw {
            return Err(invalid(
                "configuration is read-only or changed while saving",
            ));
        }
        temp.as_file()
            .set_permissions(meta.permissions())
            .map_err(invalid)?;
        temp.persist(&path).map_err(invalid)?;
    } else {
        temp.persist_noclobber(&path).map_err(invalid)?;
    }
    Ok(path)
}

struct Cached {
    root: PathBuf,
    source: Option<String>,
    policy: Arc<Policy>,
}

#[derive(Default)]
pub(crate) struct PolicyCache(Mutex<Option<Cached>>);
impl PolicyCache {
    pub(crate) fn load(&self, root: &Path) -> CoreResult<Arc<Policy>> {
        let path = root.join("code-linter.json5");
        let source = match fs::read_to_string(&path) {
            Ok(s) => Some(s),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
            Err(e) => return Err(invalid(e)),
        };
        let mut cache = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(c) = cache.as_ref()
            && c.root == root
            && c.source == source
        {
            return Ok(c.policy.clone());
        }
        let policy = Arc::new(match &source {
            Some(s) => Policy::parse(root, s)?,
            None => Policy {
                root: root.into(),
                ..Default::default()
            },
        });
        *cache = Some(Cached {
            root: root.into(),
            source,
            policy: policy.clone(),
        });
        Ok(policy)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inspection_severities_round_trip_without_dropping_rule_options() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("code-linter.json5");
        fs::write(
            &path,
            r#"{rules:{"arkts-no-var":["warn",{allow:["foo"]}]}}"#,
        )
        .unwrap();
        let cache = PolicyCache::default();
        for (level, expected) in [(Level::Information, "info"), (Level::Hint, "hint")] {
            let mut rules = cache.load(dir.path()).unwrap().rules_info();
            let rule = rules.iter_mut().find(|r| r.code == "arkts-no-var").unwrap();
            rule.severity = level;
            save_rules(dir.path(), &rules).unwrap();
            let after = cache.load(dir.path()).unwrap().rules_info();
            let rule = after.iter().find(|r| r.code == "arkts-no-var").unwrap();
            assert_eq!(rule.severity, level);
            let json: Value = json5::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
            assert_eq!(json["rules"]["arkts-no-var"][0], expected);
            assert_eq!(json["rules"]["arkts-no-var"][1]["allow"][0], "foo");
        }
    }

    #[test]
    fn saves_and_reloads_rule_overrides_without_persisting_defaults() {
        let dir = tempfile::tempdir().unwrap();
        let cache = PolicyCache::default();
        let mut rules = cache.load(dir.path()).unwrap().rules_info();
        assert!(!rules.is_empty());

        let var_rule = rules
            .iter_mut()
            .find(|r| r.code == "arkts-no-var")
            .expect("arkts-no-var rule should exist");
        var_rule.enabled = false;

        let any_rule = rules
            .iter_mut()
            .find(|r| r.code == "arkts-no-any-unknown")
            .expect("arkts-no-any-unknown rule should exist");
        any_rule.enabled = true;
        any_rule.severity = Level::Error;

        let written = save_rules(dir.path(), &rules).unwrap();
        assert_eq!(written, dir.path().join("code-linter.json5"));

        let reloaded = cache.load(dir.path()).unwrap().rules_info();
        let var_after = reloaded.iter().find(|r| r.code == "arkts-no-var").unwrap();
        assert!(!var_after.enabled);
        let any_after = reloaded
            .iter()
            .find(|r| r.code == "arkts-no-any-unknown")
            .unwrap();
        assert!(any_after.enabled);
        assert_eq!(any_after.severity, Level::Error);

        let raw: Value = json5::from_str(&fs::read_to_string(&written).unwrap()).unwrap();
        let map = raw.get("rules").and_then(Value::as_object).unwrap();
        assert_eq!(map.len(), 2);
        assert_eq!(map.get("arkts-no-var").and_then(Value::as_str), Some("off"));
        assert_eq!(
            map.get("arkts-no-any-unknown").and_then(Value::as_str),
            Some("error")
        );
    }

    #[test]
    fn scoped_overrides_preserve_options_and_remove_empty_blocks() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let path = root.join("code-linter.json5");
        fs::write(
            &path,
            r#"{
                rules: {"arkts-no-var": ["warn", {allow: ["foo"]}]},
                overrides: [{
                    files: ["tests/**"],
                    excluded: ["tests/fixtures/**"],
                    rules: {"arkts-no-var": ["error", {keep: true}], "no-debugger": "off"},
                }, {
                    files: ["src/**"],
                    rules: {"arkts-no-var": "error"},
                }],
            }"#,
        )
        .unwrap();
        let cache = PolicyCache::default();
        let mut rules = cache.load(root).unwrap().rules_info();
        let rule = rules.iter_mut().find(|r| r.code == "arkts-no-var").unwrap();
        assert_eq!(rule.scopes.len(), 2);
        rule.scopes[0].severity = Level::Information;
        save_rules(root, &rules).unwrap();
        let raw: Value = json5::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(raw["overrides"][0]["rules"]["arkts-no-var"][0], "info");
        assert_eq!(
            raw["overrides"][0]["rules"]["arkts-no-var"][1]["keep"],
            true
        );
        assert_eq!(raw["overrides"][0]["excluded"][0], "tests/fixtures/**");
        assert_eq!(raw["overrides"][0]["rules"]["no-debugger"], "off");

        let rule = rules.iter_mut().find(|r| r.code == "arkts-no-var").unwrap();
        rule.scopes.clear();
        save_rules(root, &rules).unwrap();
        let raw: Value = json5::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        let overrides = raw["overrides"].as_array().unwrap();
        assert_eq!(overrides.len(), 1);
        assert_eq!(overrides[0]["files"][0], "tests/**");
        assert_eq!(overrides[0]["rules"]["no-debugger"], "off");
        assert!(overrides[0]["rules"].get("arkts-no-var").is_none());
        assert_eq!(raw["rules"]["arkts-no-var"][1]["allow"][0], "foo");
        let loaded = cache.load(root).unwrap();
        let rule = loaded
            .rules_info()
            .into_iter()
            .find(|r| r.code == "arkts-no-var")
            .unwrap();
        assert!(rule.scopes.is_empty());
        assert_eq!(rule.severity, Level::Warning);
    }

    #[test]
    fn invalid_scope_overrides_are_rejected_without_writing() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let path = root.join("code-linter.json5");
        fs::write(&path, "{rules: {'arkts-no-var': 'warn'}}").unwrap();
        let mut rules = PolicyCache::default().load(root).unwrap().rules_info();
        let rule = rules.iter_mut().find(|r| r.code == "arkts-no-var").unwrap();
        rule.scopes.push(open_deveco_core::LintRuleScope {
            files: Vec::new(),
            enabled: true,
            severity: Level::Error,
        });
        assert!(save_rules(root, &rules).is_err());
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            "{rules: {'arkts-no-var': 'warn'}}"
        );
        fs::write(
            &path,
            "{overrides: [{files: [], rules: {'arkts-no-var': 'error'}}]}",
        )
        .unwrap();
        assert!(Policy::parse(root, &fs::read_to_string(&path).unwrap()).is_err());
        fs::write(
            &path,
            "{overrides: [{files: ['[bad'], rules: {'arkts-no-var': 'error'}}]}",
        )
        .unwrap();
        assert!(Policy::parse(root, &fs::read_to_string(&path).unwrap()).is_err());
        fs::write(
            &path,
            "{overrides: [{files: ['tests/**'], rules: {'arkts-no-var': 'oops'}}]}",
        )
        .unwrap();
        assert!(Policy::parse(root, &fs::read_to_string(&path).unwrap()).is_err());
    }

    #[test]
    fn clang_tidy_group_is_enabled_and_selectable() {
        let policy = Policy::default();
        assert!(policy.enabled("clang-tidy/modernize-use-nullptr"));
        assert!(
            policy
                .rules_info()
                .iter()
                .any(|rule| rule.code == "clang-tidy" && rule.group == "C/C++ Clang-Tidy")
        );
        let limited = policy.limited(&["C/C++ Clang-Tidy".into()]);
        assert!(limited.enabled("clang-tidy/readability-magic-numbers"));
        let native = policy.limited(&["C/C++ Native".into()]);
        assert!(!native.enabled("clang-tidy/readability-magic-numbers"));
    }
}
