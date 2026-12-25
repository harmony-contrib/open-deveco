use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// One dynamic or configured context value. Plugins can publish booleans,
/// strings and signed integers through `host::set_context`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum ContextValue {
    Bool(bool),
    Integer(i64),
    String(String),
}

impl ContextValue {
    pub fn truthy(&self) -> bool {
        match self {
            Self::Bool(value) => *value,
            Self::Integer(value) => *value != 0,
            Self::String(value) => !value.is_empty(),
        }
    }

    pub fn as_text(&self) -> String {
        match self {
            Self::Bool(value) => value.to_string(),
            Self::Integer(value) => value.to_string(),
            Self::String(value) => value.clone(),
        }
    }

    fn matches(&self, expected: &str) -> bool {
        match self {
            Self::Bool(value) => value.to_string() == expected,
            Self::Integer(value) => value.to_string() == expected,
            Self::String(value) => value.as_str() == expected,
        }
    }
}

impl From<bool> for ContextValue {
    fn from(value: bool) -> Self {
        Self::Bool(value)
    }
}

impl From<&str> for ContextValue {
    fn from(value: &str) -> Self {
        Self::String(value.to_owned())
    }
}

impl From<String> for ContextValue {
    fn from(value: String) -> Self {
        Self::String(value)
    }
}

impl From<i64> for ContextValue {
    fn from(value: i64) -> Self {
        Self::Integer(value)
    }
}

#[derive(Clone, Debug, Default)]
pub struct Context {
    pub language: String,
    pub filename: String,
    /// Set only while evaluating buttons in this custom editor.
    pub editor_view: String,
    pub is_dir: bool,
    pub has_selection: bool,
    pub read_only: bool,
    /// Whether a workspace/project is currently open.
    pub workspace_open: bool,
    /// Whether the active target resolves to an existing workspace file.
    pub workspace_has_file: bool,
    /// Lowercase platform name: `macos`, `windows`, `linux`, `android`, `ios` or `web`.
    pub os: String,
    pub debug_active: bool,
    pub debug_paused: bool,
    pub build_running: bool,
    /// IDE setting values exposed to `setting.<name>` predicates.
    pub settings: BTreeMap<String, ContextValue>,
    /// Plugin values published with `host::set_context`.
    pub values: BTreeMap<String, ContextValue>,
}

impl Context {
    pub fn extension(&self) -> String {
        std::path::Path::new(&self.filename)
            .extension()
            .and_then(|value| value.to_str())
            .unwrap_or_default()
            .to_ascii_lowercase()
    }

    /// Resolve a built-in key before a plugin-published dynamic value.
    pub fn value(&self, key: &str) -> Option<ContextValue> {
        if let Some(name) = key.strip_prefix("setting.") {
            return self.settings.get(name).cloned();
        }
        let builtin = match key {
            "language" => ContextValue::String(self.language.clone()),
            "editor.view" => ContextValue::String(self.editor_view.clone()),
            "resource.filename" => ContextValue::String(self.filename.clone()),
            "resource.extension" => ContextValue::String(self.extension()),
            "resource.isDirectory" => ContextValue::Bool(self.is_dir),
            "editor.hasSelection" => ContextValue::Bool(self.has_selection),
            "editor.readOnly" => ContextValue::Bool(self.read_only),
            "workspace.open" => ContextValue::Bool(self.workspace_open),
            "workspace.hasFile" => ContextValue::Bool(self.workspace_has_file),
            "os" => ContextValue::String(self.os.to_ascii_lowercase()),
            "debug.active" => ContextValue::Bool(self.debug_active),
            "debug.paused" => ContextValue::Bool(self.debug_paused),
            "build.running" => ContextValue::Bool(self.build_running),
            _ => return self.values.get(key).cloned(),
        };
        Some(builtin)
    }
}

/// Dynamic keys must be namespaced (dotted) and cannot shadow host state.
pub fn valid_context_key(key: &str) -> bool {
    !key.is_empty()
        && key.len() <= 64
        && key.split('.').all(|segment| {
            !segment.is_empty()
                && segment.len() <= 32
                && segment
                    .bytes()
                    .next()
                    .is_some_and(|b| b.is_ascii_alphabetic() || b == b'_')
                && segment
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
        })
}

/// Plugin values cannot overwrite built-in host, editor, workspace or setting keys.
pub fn is_reserved_context_key(key: &str) -> bool {
    matches!(key, "language" | "os")
        || [
            "workspace.",
            "resource.",
            "editor.",
            "setting.",
            "debug.",
            "build.",
            "host.",
            "plugin.",
        ]
        .iter()
        .any(|prefix| key.starts_with(prefix))
}

fn condition_key(key: &str) -> Result<&str, String> {
    let key = key.trim();
    if !valid_context_key(key) {
        return Err(format!("Unknown predicate: {key}"));
    }
    Ok(key)
}

/// Restricted, pre-parsed menu predicates. No script execution at menu-open time.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(try_from = "String")]
pub struct Condition(Vec<Vec<Predicate>>);

#[derive(Clone, Debug)]
enum Predicate {
    Equals {
        key: String,
        expected: String,
        ignore_case: bool,
    },
    Truthy {
        key: String,
    },
    Not(Box<Predicate>),
}

fn scalar(value: &str) -> Result<String, String> {
    let parsed: serde_json::Value =
        serde_json::from_str(value.trim()).map_err(|e| format!("Expected quoted value: {e}"))?;
    match parsed {
        serde_json::Value::String(text) => Ok(text),
        serde_json::Value::Bool(flag) => Ok(flag.to_string()),
        serde_json::Value::Number(number) => Ok(number.to_string()),
        _ => Err("Expected a string, boolean or number".into()),
    }
}

impl Predicate {
    fn parse(term: &str) -> Result<Self, String> {
        let term = term.trim();
        let negated = term.starts_with('!');
        let term = term.strip_prefix('!').unwrap_or(term).trim();
        let predicate = if let Some((key, value)) = term.split_once("==") {
            let key = condition_key(key)?;
            let expected = scalar(value)?;
            let ignore_case = matches!(key, "resource.extension" | "os");
            Self::Equals {
                key: key.to_owned(),
                expected: if ignore_case {
                    expected.to_ascii_lowercase()
                } else {
                    expected
                },
                ignore_case,
            }
        } else {
            let key = condition_key(term)?;
            if !matches!(
                key,
                "editor.hasSelection"
                    | "editor.readOnly"
                    | "resource.isDirectory"
                    | "workspace.open"
                    | "workspace.hasFile"
                    | "debug.active"
                    | "debug.paused"
                    | "build.running"
            ) && !key.contains('.')
            {
                return Err(format!("Unknown predicate: {key}"));
            }
            Self::Truthy {
                key: key.to_owned(),
            }
        };
        Ok(if negated {
            Self::Not(Box::new(predicate))
        } else {
            predicate
        })
    }

    fn matches(&self, ctx: &Context) -> bool {
        match self {
            Self::Equals {
                key,
                expected,
                ignore_case,
            } => ctx.value(key).is_some_and(|value| {
                if *ignore_case {
                    value.as_text().eq_ignore_ascii_case(expected)
                } else {
                    value.matches(expected)
                }
            }),
            Self::Truthy { key } => ctx.value(key).is_some_and(|value| value.truthy()),
            Self::Not(predicate) => !predicate.matches(ctx),
        }
    }
}

impl TryFrom<String> for Condition {
    type Error = String;
    fn try_from(value: String) -> Result<Self, String> {
        if value.trim().is_empty() {
            return Ok(Self::default());
        }
        if value.len() > 1024 {
            return Err("Menu predicate too long".into());
        }
        value
            .split("||")
            .map(|group| group.split("&&").map(Predicate::parse).collect())
            .collect::<Result<Vec<_>, _>>()
            .map(Self)
    }
}

impl Condition {
    pub fn matches(&self, ctx: &Context) -> bool {
        self.0.is_empty() || self.0.iter().any(|and| and.iter().all(|p| p.matches(ctx)))
    }
}

/// Validate a dynamic context value before it is published by the host.
pub fn validate_context_value(value: &ContextValue) -> Result<(), String> {
    match value {
        ContextValue::String(text) if text.len() > 1024 || text.chars().any(char::is_control) => {
            Err("Context string exceeds 1024 bytes or has control characters".into())
        }
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn precedence_and_invalid_predicates() {
        let c = Condition::try_from(
            r#"language == "demo" && !editor.readOnly || resource.isDirectory"#.to_owned(),
        )
        .unwrap();
        let mut ctx = Context {
            language: "demo".into(),
            ..Default::default()
        };
        assert!(c.matches(&ctx));
        let editor = Condition::try_from(r#"editor.view == "demo.editor""#.to_owned()).unwrap();
        assert!(!editor.matches(&ctx));
        ctx.editor_view = "demo.editor".into();
        assert!(editor.matches(&ctx));
        ctx.read_only = true;
        assert!(!c.matches(&ctx));
        ctx.is_dir = true;
        assert!(c.matches(&ctx));
        for expr in [
            "x",
            "editor.hasSelection && ",
            "os.exec()",
            "language == nope",
        ] {
            assert!(Condition::try_from(expr.to_owned()).is_err());
        }
    }

    #[test]
    fn context_keys_cover_workspace_resource_debug_build_os_settings_and_dynamic_values() {
        let ctx = Context {
            filename: "Entry.ETS".into(),
            is_dir: false,
            workspace_open: true,
            workspace_has_file: true,
            os: "macos".into(),
            debug_active: true,
            debug_paused: true,
            build_running: true,
            settings: BTreeMap::from([
                ("formatOnSave".into(), ContextValue::Bool(true)),
                ("tabWidth".into(), ContextValue::Integer(2)),
            ]),
            values: BTreeMap::from([
                ("example.ready".into(), ContextValue::Bool(true)),
                ("example.phase".into(), ContextValue::String("beta".into())),
            ]),
            ..Default::default()
        };
        for expr in [
            "workspace.open",
            "workspace.hasFile",
            r#"resource.extension == "ets""#,
            "debug.active",
            "debug.paused",
            "build.running",
            r#"os == "macos""#,
            "setting.formatOnSave",
            r#"setting.tabWidth == 2"#,
            "example.ready",
            r#"example.phase == "beta""#,
            r#"example.ready == true"#,
            "!resource.isDirectory",
        ] {
            assert!(
                Condition::try_from(expr.to_owned()).unwrap().matches(&ctx),
                "{expr}"
            );
        }
        for expr in [
            r#"resource.extension == "ts""#,
            r#"os == "linux""#,
            "setting.missing",
            "example.missing",
            "!workspace.open",
            "plugin.forged",
        ] {
            assert!(
                !Condition::try_from(expr.to_owned()).unwrap().matches(&ctx),
                "{expr}"
            );
        }
        assert!(valid_context_key("example.ready"));
        assert!(!valid_context_key("os.exec()"));
        for key in [
            "os",
            "language",
            "workspace.open",
            "setting.x",
            "build.running",
        ] {
            assert!(is_reserved_context_key(key), "{key}");
        }
        assert!(!is_reserved_context_key("example.ready"));
    }
}
