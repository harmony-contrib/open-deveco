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
    #[serde(alias = "format")]
    formatter: Option<Style>,
}

#[derive(Default, Deserialize)]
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
pub(super) enum Group {
    Recommended,
    Strict,
    Performance,
    Security,
    Correctness,
    CrossDevice,
    Stylistic,
    Native,
    I18n,
    Previewer,
    Compatibility,
}

impl Group {
    fn label(self) -> &'static str {
        match self {
            Self::Recommended => "ArkTS Recommended",
            Self::Strict => "ArkTS Strict",
            Self::Performance => "Performance",
            Self::Security => "Security",
            Self::Correctness => "Correctness",
            Self::CrossDevice => "Cross-Device",
            Self::Stylistic => "Stylistic",
            Self::Native => "C/C++ Native",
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
            fn parse(code: &str) -> Option<Self> {
                match code {
                    $($code $(| $alias)* => Some(Self::$name),)+
                    _ => None,
                }
            }

            fn catalog() -> &'static [(Group, Self, &'static str, Level)] {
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
    SyncInBuild, Performance, Warning, "@performance/no-sync-in-build";
    NewInBuild, Performance, Warning, "@performance/no-new-in-build" | "@performance/no-object-in-build";
    ForEach, Performance, Warning, "@performance/prefer-lazy-foreach" | "@performance/prefer-lazy-for-each";
    Key, Performance, Warning, "@arkui/foreach-key";
    Credential, Security, Error, "@security/no-hardcoded-credentials" | "@security/no-hardcoded-password";
    Crypto, Security, Error, "@security/no-weak-crypto" | "@security/no-insecure-crypto";
    NewFunction, Security, Error, "@security/no-new-func" | "no-new-func";
    ImpliedEval, Security, Error, "@security/no-implied-eval" | "@typescript-eslint/no-implied-eval";
    StateWrite, Correctness, Error, "@correctness/no-state-write-in-build";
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
    Eval, Security, Error, "@security/no-eval" | "no-eval";
    WebJsProxy, Security, Error, "@security/no-unsafe-js-proxy";
    WantDeserialization, Security, Warning, "@security/validate-want-parameters";
    PrivacyApi, Security, Warning, "@security/check-privacy-permission";
    PreviewerTopLevelSideEffect, Previewer, Warning, "@previewer/no-top-level-side-effect";
    PreviewerUnsupportedApi, Previewer, Warning, "@previewer/no-unsupported-native-import";
    CompatDeprecatedApi, Compatibility, Warning, "@compatibility/no-deprecated-api";
    CompatApiGuard, Compatibility, Warning, "@compatibility/check-device-api";
}

pub(crate) struct Setting {
    pub code: Box<str>,
    pub level: Level,
}

pub(crate) struct Policy {
    root: PathBuf,
    pub configured: bool,
    pub(crate) allowed_terms: Vec<String>,
    files: GlobSet,
    ignore: GlobSet,
    settings: BTreeMap<Rule, Setting>,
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
                        | Rule::Random
                        | Rule::Ability
                        | Rule::WebJsProxy
                        | Rule::WantDeserialization
                        | Rule::PrivacyApi
                )
            }))
            .chain(Rule::preset(Group::Previewer))
            .chain(Rule::preset(Group::Compatibility))
            .chain(
                Rule::preset(Group::Performance)
                    .filter(|(rule, _)| matches!(rule, Rule::ReuseItem | Rule::LayoutDepth)),
            )
            .collect(),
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
        let mut allowed_terms = Vec::new();
        for (code, value) in cfg.rules {
            let Some(rule) = Rule::parse(&code) else {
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
        })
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

    pub(crate) fn rule(&self, id: Rule) -> Option<&Setting> {
        self.settings.get(&id)
    }
    pub(crate) fn accepts(&self, path: &Path) -> bool {
        let relative = path.strip_prefix(&self.root).unwrap_or(path);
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

    pub(crate) fn rules_info(&self) -> Vec<open_deveco_core::LintRuleInfo> {
        let defaults = Policy::default();
        Rule::catalog()
            .iter()
            .map(|&(group, rule, code, fallback_level)| {
                let current = self.settings.get(&rule);
                let default = defaults.settings.get(&rule);
                open_deveco_core::LintRuleInfo {
                    code: code.to_owned(),
                    group: group.label().to_owned(),
                    enabled: current.is_some(),
                    severity: current.map_or(fallback_level, |s| s.level),
                    default_enabled: default.is_some(),
                    default_severity: default.map_or(fallback_level, |s| s.level),
                }
            })
            .collect()
    }
}

pub(crate) fn save_rules(
    root: &Path,
    rules: &[open_deveco_core::LintRuleInfo],
) -> CoreResult<PathBuf> {
    let path = root.join("code-linter.json5");
    let raw = match fs::read_to_string(&path) {
        Ok(s) => s,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => DEFAULT_CONFIG.to_owned(),
        Err(e) => return Err(invalid(e)),
    };
    let mut doc: Value = json5::from_str(&raw).map_err(invalid)?;
    let obj = doc
        .as_object_mut()
        .ok_or_else(|| invalid("root value must be an object"))?;
    let mut map = serde_json::Map::new();
    if let Some(existing) = obj.get("rules").and_then(Value::as_object) {
        for (k, v) in existing {
            map.insert(k.clone(), v.clone());
        }
    }
    for rule in rules {
        let severity_str = if !rule.enabled {
            "off"
        } else {
            match rule.severity {
                Level::Error => "error",
                Level::Warning => "warn",
                Level::Information => "info",
                Level::Hint => "hint",
            }
        };
        // Option-bearing rules (for example an i18n allowlist) keep their
        // arguments even when the default severity is restored.
        if let Some(Value::Array(options)) = map.get_mut(&rule.code)
            && let Some(level) = options.first_mut()
        {
            *level = Value::String(severity_str.to_owned());
        } else if rule.enabled == rule.default_enabled && rule.severity == rule.default_severity {
            map.remove(&rule.code);
        } else {
            map.insert(rule.code.clone(), Value::String(severity_str.to_owned()));
        }
    }
    obj.insert("rules".to_owned(), Value::Object(map));
    let mut out = serde_json::to_string_pretty(&doc).map_err(invalid)?;
    out.push('\n');
    use std::io::Write;
    let mut temp = tempfile::NamedTempFile::new_in(root).map_err(invalid)?;
    temp.write_all(out.as_bytes()).map_err(invalid)?;
    temp.persist(&path).map_err(invalid)?;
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
            let json: Value = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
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
}
