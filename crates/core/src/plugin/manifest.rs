//! Declarative extension.toml schema. The host validates capabilities before installing.
use super::{Command, Dependency, Extension, Language, Menu, Setting};
use serde::Deserialize;
use std::collections::BTreeMap;

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PluginManifest {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub names: BTreeMap<String, String>,
    #[serde(default)]
    pub descriptions: BTreeMap<String, String>,
    pub version: String,
    pub schema_version: u32,
    pub api_version: String,
    #[serde(default)]
    pub description: String,
    /// Optional marketplace metadata; release tooling reads these values.
    #[serde(default)]
    pub publisher: String,
    #[serde(default)]
    pub category: String,
    #[serde(default)]
    pub license: String,
    #[serde(default)]
    pub repository: String,
    pub component: Option<String>,
    #[serde(default)]
    pub host: super::host::HostOptions,
    #[serde(default)]
    pub permissions: Vec<String>,
    #[serde(default)]
    pub dependencies: Vec<Dependency>,
    #[serde(default)]
    pub commands: Vec<Command>,
    #[serde(default)]
    pub menus: Vec<Menu>,
    #[serde(default)]
    pub languages: Vec<Language>,
    #[serde(default)]
    pub themes: Vec<String>,
    #[serde(default)]
    pub extensions: Vec<Extension>,
    #[serde(default)]
    pub settings: Vec<Setting>,
}

impl PluginManifest {
    pub fn effective_settings(
        &self,
        saved: &BTreeMap<String, serde_json::Value>,
    ) -> Result<BTreeMap<String, serde_json::Value>, String> {
        let mut values = self
            .settings
            .iter()
            .map(|field| (field.key.clone(), field.default.clone()))
            .collect::<BTreeMap<_, _>>();
        for (key, value) in saved {
            let field = self
                .settings
                .iter()
                .find(|field| field.key == *key)
                .ok_or_else(|| format!("Unknown setting {key} for {}", self.id))?;
            field.validate(value)?;
            values.insert(key.clone(), value.clone());
        }
        Ok(values)
    }

    /// Merge per-workspace overrides over the global override map. Both maps
    /// use the same schema; workspace values take precedence per key.
    pub fn effective_scoped_settings(
        &self,
        global: &BTreeMap<String, serde_json::Value>,
        workspace: &BTreeMap<String, serde_json::Value>,
    ) -> Result<BTreeMap<String, serde_json::Value>, String> {
        let mut merged = global.clone();
        merged.extend(workspace.iter().map(|(k, v)| (k.clone(), v.clone())));
        self.effective_settings(&merged)
    }

    /// Gentle schema migration for a plugin upgrade: removed keys and invalid
    /// values fall back to defaults, numeric values clamp to new bounds, and
    /// values matching the new default are no longer stored as overrides.
    pub fn migrate_settings(
        &self,
        saved: &BTreeMap<String, serde_json::Value>,
    ) -> BTreeMap<String, serde_json::Value> {
        let mut result = BTreeMap::new();
        for field in &self.settings {
            if let Some(value) = saved.get(&field.key)
                && let Some(value) = field.migrate(value)
                && value != field.default
            {
                result.insert(field.key.clone(), value);
            }
        }
        result
    }
}

/// A declarative template can only supply the contents of Index.ets.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProjectTemplate {
    pub title: String,
    pub index: String,
}

/// A local JSON schema bound to one complete file name.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Json5Schema {
    pub filename: String,
    pub schema: serde_json::Value,
}

// Data-only packages may not trigger reference retrieval, execute arbitrary
// regular expressions, or cause recursive/branching schema evaluation.
fn local_schema(value: &serde_json::Value, depth: u8) -> bool {
    if depth > 24 {
        return false;
    }
    let Some(fields) = value.as_object() else {
        return value.is_boolean();
    };
    fields.iter().all(|(k, v)| match k.as_str() {
        "properties" => v
            .as_object()
            .is_some_and(|map| map.values().all(|s| local_schema(s, depth + 1))),
        "items" | "additionalProperties" => local_schema(v, depth + 1),
        "required" => v
            .as_array()
            .is_some_and(|a| a.iter().all(|i| i.is_string())),
        "type" => matches!(
            v.as_str(),
            Some("object" | "array" | "string" | "number" | "integer" | "boolean" | "null")
        ),
        "enum" => v.is_array(),
        "title" | "description" => v.is_string(),
        "minimum" | "maximum" => v.is_number(),
        "minItems" | "maxItems" | "minLength" | "maxLength" => v.is_u64(),
        "const" | "default" => true,
        _ => false,
    })
}
impl Extension {
    pub fn project_template(&self) -> Option<ProjectTemplate> {
        (self.point == "project.template" && self.version == 1 && !self.executable)
            .then(|| serde_json::from_value::<ProjectTemplate>(self.config.clone()).ok())
            .flatten()
            .filter(|t| {
                !t.title.trim().is_empty()
                    && t.title.len() <= 128
                    && !t.index.trim().is_empty()
                    && t.index.len() <= 128 * 1024
            })
    }
    pub fn json5_schema(&self) -> Option<Json5Schema> {
        (self.point == "json5.schema" && self.version == 1 && !self.executable)
            .then(|| serde_json::from_value::<Json5Schema>(self.config.clone()).ok())
            .flatten()
            .filter(|s| {
                s.filename.ends_with(".json5")
                    && !s.filename.contains(['/', '\\'])
                    && local_schema(&s.schema, 0)
            })
    }
}
