//! Declarative extension.toml schema. The host validates capabilities before installing.
pub use super::zed::{PackageFormat, ZedExtensionManifest};
use super::{ActionGroup, Command, Dependency, Extension, Language, Menu, Setting};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, Default, Deserialize)]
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
    #[serde(default, alias = "actionGroups")]
    pub action_groups: Vec<ActionGroup>,
    #[serde(default)]
    pub languages: Vec<Language>,
    #[serde(default)]
    pub themes: Vec<String>,
    #[serde(default)]
    pub extensions: Vec<Extension>,
    #[serde(default)]
    pub settings: Vec<Setting>,
    /// Detected package format; skipped during strict Open-DevEco TOML deserialization.
    #[serde(skip)]
    pub format: PackageFormat,
    /// Original parsed Zed manifest when `format == PackageFormat::Zed`.
    #[serde(skip)]
    pub zed: Option<ZedExtensionManifest>,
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

/// A declarative v1 template can only supply the contents of Index.ets.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProjectTemplate {
    pub title: String,
    pub index: String,
}

/// v2 templates declare whole file trees and wizard inputs. Context values may
/// contain arbitrary text, while rendered paths are validated as workspace-relative.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TemplateKind {
    #[default]
    Project,
    Module,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TemplateField {
    pub key: String,
    pub title: String,
    #[serde(default)]
    pub titles: BTreeMap<String, String>,
    #[serde(default)]
    pub default: String,
    #[serde(default)]
    pub required: bool,
    #[serde(default)]
    pub choices: Vec<String>,
}

impl TemplateField {
    pub fn localized_title(&self, locale: &str) -> &str {
        self.titles
            .get(locale)
            .map(String::as_str)
            .filter(|value| !value.trim().is_empty())
            .unwrap_or(&self.title)
    }
}

/// Built-in values available to every v2 template.
pub const TEMPLATE_BUILTINS: [&str; 4] = ["project", "module", "projectName", "bundle"];

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProjectTemplateV2 {
    pub title: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub kind: TemplateKind,
    pub files: BTreeMap<String, String>,
    #[serde(default)]
    pub fields: Vec<TemplateField>,
}

fn template_identifier(key: &str) -> bool {
    !key.is_empty()
        && key.len() <= 32
        && key
            .bytes()
            .next()
            .is_some_and(|b| b.is_ascii_alphabetic() || b == b'_')
        && key
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

fn placeholder_ident(key: &str) -> bool {
    template_identifier(key)
}

fn valid_template_path(path: &str) -> bool {
    !path.is_empty()
        && path.len() <= 512
        && !path.contains(['\\', ':'])
        && !path.chars().any(char::is_control)
        && path
            .split('/')
            .all(|part| !part.is_empty() && part != "." && part != "..")
        && !path.ends_with('/')
}

fn extension_word(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 64
        && value.split('.').all(|word| {
            !word.is_empty()
                && word
                    .chars()
                    .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '_' | '-'))
        })
}

/// Replace `{{key}}` placeholders for known built-in or declared field keys.
/// Unknown placeholders are preserved so UI template syntax such as `{{message}}`
/// can appear unchanged inside generated source files.
pub fn render_template_text(
    text: &str,
    known: &BTreeSet<String>,
    values: &BTreeMap<String, String>,
) -> Result<String, String> {
    let mut output = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find("{{") {
        output.push_str(&rest[..start]);
        let after = &rest[start + 2..];
        let Some(end) = after.find("}}") else {
            output.push_str("{{");
            rest = after;
            continue;
        };
        let raw = &after[..end];
        let key = raw.trim();
        if placeholder_ident(key) && known.contains(key) {
            let value = values
                .get(key)
                .ok_or_else(|| format!("Missing template value: {key}"))?;
            output.push_str(value);
        } else {
            output.push_str("{{");
            output.push_str(raw);
            output.push_str("}}");
        }
        rest = &after[end + 2..];
    }
    output.push_str(rest);
    Ok(output)
}

impl ProjectTemplateV2 {
    pub fn validate(&self) -> Result<(), String> {
        if self.title.trim().is_empty() || self.title.len() > 128 {
            return Err("Template title is required and limited to 128 bytes".into());
        }
        if self.description.len() > 1024 {
            return Err("Template description exceeds 1024 bytes".into());
        }
        if self.files.is_empty() || self.files.len() > 128 {
            return Err("Template must declare between 1 and 128 files".into());
        }
        if self.fields.len() > 16 {
            return Err("Template declares too many wizard fields".into());
        }
        let mut fields = BTreeSet::new();
        for field in &self.fields {
            if !template_identifier(&field.key)
                || TEMPLATE_BUILTINS.contains(&field.key.as_str())
                || !fields.insert(field.key.clone())
            {
                return Err(format!(
                    "Invalid or duplicate template field: {}",
                    field.key
                ));
            }
            if field.title.trim().is_empty()
                || field.title.len() > 128
                || field.titles.len() > 16
                || field
                    .titles
                    .values()
                    .any(|value| value.trim().is_empty() || value.len() > 128)
                || field.default.len() > 512
                || field.choices.len() > 32
                || field
                    .choices
                    .iter()
                    .any(|choice| choice.len() > 512 || choice.chars().any(char::is_control))
            {
                return Err(format!("Invalid template field {}", field.key));
            }
            let unique: BTreeSet<_> = field.choices.iter().collect();
            if unique.len() != field.choices.len() {
                return Err(format!("Duplicate choice in template field {}", field.key));
            }
            if !field.choices.is_empty() && !field.choices.contains(&field.default) {
                return Err(format!(
                    "Default for template field {} is not a declared choice",
                    field.key
                ));
            }
        }
        let mut total = 0usize;
        for path in self.files.keys() {
            if !valid_template_path(path) {
                return Err(format!("Invalid template file path: {path}"));
            }
        }
        for text in self.files.values() {
            if text.contains('\0') {
                return Err("Template file contains a NUL byte".into());
            }
            total = total.saturating_add(text.len());
        }
        if total > 256 * 1024 {
            return Err("Template files exceed 256 KiB".into());
        }
        Ok(())
    }

    pub fn known_keys(&self) -> BTreeSet<String> {
        TEMPLATE_BUILTINS
            .iter()
            .map(|key| (*key).to_owned())
            .chain(self.fields.iter().map(|field| field.key.clone()))
            .collect()
    }

    /// Render every file with validated wizard values. Built-in values must be
    /// supplied in `values`; declared fields fall back to their defaults.
    pub fn render(
        &self,
        values: &BTreeMap<String, String>,
    ) -> Result<BTreeMap<String, String>, String> {
        self.validate()?;
        let mut resolved = BTreeMap::new();
        for field in &self.fields {
            let value = values
                .get(&field.key)
                .cloned()
                .unwrap_or_else(|| field.default.clone());
            if value.len() > 512 || value.chars().any(char::is_control) {
                return Err(format!("Invalid value for template field {}", field.key));
            }
            if field.required && value.trim().is_empty() {
                return Err(format!("Template field is required: {}", field.key));
            }
            if !field.choices.is_empty() && !field.choices.contains(&value) {
                return Err(format!("Unknown choice for template field {}", field.key));
            }
            resolved.insert(field.key.clone(), value);
        }
        for key in TEMPLATE_BUILTINS {
            let value = values
                .get(key)
                .cloned()
                .ok_or_else(|| format!("Missing template value: {key}"))?;
            if value.len() > 512 || value.chars().any(char::is_control) {
                return Err(format!("Invalid template value: {key}"));
            }
            resolved.insert(key.to_owned(), value);
        }
        let known = self.known_keys();
        let mut rendered = BTreeMap::new();
        for (path, text) in &self.files {
            let path = render_template_text(path, &known, &resolved)?;
            if !valid_template_path(&path) {
                return Err(format!("Rendered template path is invalid: {path}"));
            }
            if rendered.contains_key(&path) {
                return Err(format!("Template produces duplicate file: {path}"));
            }
            rendered.insert(path, render_template_text(text, &known, &resolved)?);
        }
        Ok(rendered)
    }
}

/// Declarative `File -> New` template group contribution.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProjectFileTemplateGroup {
    pub title: String,
    #[serde(default)]
    pub titles: BTreeMap<String, String>,
    pub templates: Vec<ProjectFileTemplate>,
}

impl ProjectFileTemplateGroup {
    pub fn localized_title(&self, locale: &str) -> &str {
        self.titles
            .get(locale)
            .map(String::as_str)
            .filter(|value| !value.trim().is_empty())
            .unwrap_or(&self.title)
    }

    pub fn validate(&self) -> Result<(), String> {
        if self.title.trim().is_empty()
            || self.title.len() > 64
            || self.titles.len() > 16
            || self
                .titles
                .values()
                .any(|value| value.trim().is_empty() || value.len() > 64)
        {
            return Err("Invalid file template group title".into());
        }
        if self.templates.is_empty() || self.templates.len() > 64 {
            return Err("Expected between 1 and 64 file templates".into());
        }
        let mut names = BTreeSet::new();
        let mut total = 0usize;
        for template in &self.templates {
            let name = template.name.trim();
            if name.is_empty()
                || name.len() > 64
                || !names.insert(name.to_ascii_lowercase())
                || !extension_word(&template.extension)
                || template.children.len() > 31
            {
                return Err(format!(
                    "Invalid or duplicate file template: {}",
                    template.name
                ));
            }
            let mut suffixes = BTreeSet::from([template.extension.to_ascii_lowercase()]);
            total = total.saturating_add(template.text.len());
            for child in &template.children {
                if !extension_word(&child.extension)
                    || !suffixes.insert(child.extension.to_ascii_lowercase())
                {
                    return Err(format!(
                        "Invalid or duplicate sibling extension in template {}",
                        template.name
                    ));
                }
                total = total.saturating_add(child.text.len());
            }
        }
        if total > 512 * 1024 {
            return Err("File template group exceeds 512 KiB".into());
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProjectFileTemplate {
    pub name: String,
    pub extension: String,
    #[serde(default)]
    pub text: String,
    #[serde(default)]
    pub children: Vec<ProjectFileTemplateFile>,
    #[serde(default)]
    pub live: bool,
    #[serde(default)]
    pub reformat: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProjectFileTemplateFile {
    pub extension: String,
    #[serde(default)]
    pub text: String,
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
    pub fn project_template_v2(&self) -> Option<ProjectTemplateV2> {
        if !(self.point == "project.template" && self.version == 2 && !self.executable) {
            return None;
        }
        let template = serde_json::from_value::<ProjectTemplateV2>(self.config.clone()).ok()?;
        template.validate().ok()?;
        Some(template)
    }
    pub fn file_template_group(&self) -> Option<ProjectFileTemplateGroup> {
        if !(self.point == "project.fileTemplate" && self.version == 1 && !self.executable) {
            return None;
        }
        let group = serde_json::from_value::<ProjectFileTemplateGroup>(self.config.clone()).ok()?;
        group.validate().ok()?;
        Some(group)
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

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn v2_template_renders_multi_file_scaffolds_and_custom_fields() {
        let template: ProjectTemplateV2 = serde_json::from_value(json!({
            "title": "Feature Module",
            "description": "Adds a feature module",
            "kind": "module",
            "files": {
                "{{module}}/src/main/ets/{{feature}}.ets": "// {{project}} {{module}}\nexport const name = '{{feature}}';\n/* keep {{message}} literal */",
                "{{module}}/oh-package.json5": "{ \"name\": \"{{module}}\" }"
            },
            "fields": [
                { "key": "feature", "title": "Feature", "default": "Demo", "required": true }
            ]
        }))
        .unwrap();
        template.validate().unwrap();
        let values = BTreeMap::from([
            ("project".to_owned(), "Atlas".to_owned()),
            ("module".to_owned(), "feature".to_owned()),
            ("projectName".to_owned(), "Atlas".to_owned()),
            ("bundle".to_owned(), "com.example.atlas".to_owned()),
        ]);
        let files = template.render(&values).unwrap();
        assert_eq!(
            files
                .get("feature/src/main/ets/Demo.ets")
                .map(String::as_str),
            Some("// Atlas feature\nexport const name = 'Demo';\n/* keep {{message}} literal */")
        );
        assert_eq!(
            files.get("feature/oh-package.json5").map(String::as_str),
            Some("{ \"name\": \"feature\" }")
        );
        let mut missing = values.clone();
        missing.insert("module".into(), "../escape".into());
        assert!(template.render(&missing).is_err());
        let mut invalid_choice = BTreeMap::from([("feature".to_owned(), String::new())]);
        invalid_choice.extend(values.clone());
        assert!(template.render(&invalid_choice).is_err());
    }

    #[test]
    fn v2_template_and_file_groups_validate_paths_and_extensions() {
        let invalid = ProjectTemplateV2 {
            title: "Bad".into(),
            description: String::new(),
            kind: TemplateKind::Project,
            files: BTreeMap::from([("../outside.ets".to_owned(), "x".to_owned())]),
            fields: Vec::new(),
        };
        assert!(invalid.validate().is_err());
        let duplicate_fields = ProjectTemplateV2 {
            title: "Bad".into(),
            description: String::new(),
            kind: TemplateKind::Project,
            files: BTreeMap::from([("Ok.ets".to_owned(), "x".to_owned())]),
            fields: vec![
                TemplateField {
                    key: "name".into(),
                    title: "Name".into(),
                    titles: BTreeMap::new(),
                    default: String::new(),
                    required: false,
                    choices: Vec::new(),
                },
                TemplateField {
                    key: "name".into(),
                    title: "Again".into(),
                    titles: BTreeMap::new(),
                    default: String::new(),
                    required: false,
                    choices: Vec::new(),
                },
            ],
        };
        assert!(duplicate_fields.validate().is_err());

        let group: ProjectFileTemplateGroup = serde_json::from_value(json!({
            "title": "ArkTS",
            "templates": [
                { "name": "Model", "extension": "ets", "text": "export {}", "children": [{ "extension": "d", "text": "declare {}" }] },
                { "name": "Helper", "extension": "ts", "text": "" }
            ]
        }))
        .unwrap();
        group.validate().unwrap();
        let duplicate: ProjectFileTemplateGroup = serde_json::from_value(json!({
            "title": "ArkTS",
            "templates": [
                { "name": "Model", "extension": "ets", "text": "a", "children": [{ "extension": "ETS", "text": "b" }] }
            ]
        }))
        .unwrap();
        assert!(duplicate.validate().is_err());
    }

    #[test]
    fn extension_helpers_select_declarative_template_versions() {
        let v1 = Extension {
            id: "demo.home".into(),
            plugin_id: "demo".into(),
            point: "project.template".into(),
            version: 1,
            config: json!({"title": "Home", "index": "@Entry struct Index {}"}),
            executable: false,
        };
        assert!(v1.project_template().is_some());
        assert!(v1.project_template_v2().is_none());
        let v2 = Extension {
            version: 2,
            config: json!({
                "title": "Module",
                "kind": "module",
                "files": {"src/{{module}}/Main.ets": "// {{project}}"}
            }),
            ..v1
        };
        assert!(v2.project_template().is_none());
        assert!(v2.project_template_v2().is_some());
        let files = Extension {
            id: "demo.files".into(),
            plugin_id: "demo".into(),
            point: "project.fileTemplate".into(),
            version: 1,
            config: json!({"title": "ArkTS", "templates": [{"name": "Model", "extension": "ets", "text": ""}]}),
            executable: false,
        };
        assert!(files.file_template_group().is_some());
    }
}
