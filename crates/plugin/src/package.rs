//! Import only resources named in the manifest. Installed packages are immutable copies.
mod languages;

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File};
use std::io::Read;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

use open_deveco_core::plugin::{HOST_API_VERSION, Language, SCHEMA_VERSION, Theme};

use sha2::{Digest, Sha256};

const RESOURCE_LIMIT: u64 = 512 * 1024;
const PACKAGE_LIMIT: u64 = 32 * 1024 * 1024;
const MAX_ENTRIES: usize = 256;

pub use open_deveco_core::plugin::PluginManifest;

pub(crate) struct Package {
    pub manifest: PluginManifest,
    pub themes: Vec<Theme>,
    pub digest: String,
    pub grammars: BTreeMap<String, Arc<[u8]>>,
    files: BTreeMap<PathBuf, Arc<[u8]>>,
}

pub(super) fn valid_id(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 128
        && value.split('.').all(|segment| {
            !segment.is_empty()
                && segment
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        })
}

pub(super) fn check_resource(base: &Path, relative: &str) -> Result<PathBuf, String> {
    if relative.is_empty()
        || relative.contains(['\\', ':'])
        || relative
            .split('/')
            .any(|s| s.is_empty() || s == "." || s == "..")
    {
        return Err(format!("Invalid package path {relative}"));
    }
    let mut path = base.to_path_buf();
    for part in Path::new(relative).components() {
        let Component::Normal(segment) = part else {
            return Err("Expected a relative resource path".into());
        };
        path.push(segment);
        let metadata = fs::symlink_metadata(&path).map_err(|e| format!("{relative}: {e}"))?;
        if metadata.is_symlink() {
            return Err(format!("Symlink in package path {relative}"));
        }
    }
    let canonical = path.canonicalize().map_err(|e| e.to_string())?;
    if !canonical.starts_with(base) || !canonical.is_file() {
        return Err(format!("Not a package file: {relative}"));
    }
    Ok(canonical)
}

pub(crate) fn read_bounded(path: &Path, limit: u64) -> Result<Vec<u8>, String> {
    let mut bytes = Vec::new();
    let file = File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    file.take(limit + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() as u64 > limit {
        return Err(format!("{} exceeds size limit", path.display()));
    }
    Ok(bytes)
}

impl Package {
    pub fn read(base: &Path) -> Result<Self, String> {
        let base = base.canonicalize().map_err(|e| e.to_string())?;
        let raw = read_bounded(&check_resource(&base, "extension.toml")?, RESOURCE_LIMIT)?;
        let mut manifest: PluginManifest =
            toml::from_slice(&raw).map_err(|e| format!("extension.toml: {e}"))?;
        manifest.validate(false)?;
        let mut total = raw.len() as u64;
        let mut files = BTreeMap::from([(PathBuf::from("extension.toml"), Arc::<[u8]>::from(raw))]);
        let mut seen = BTreeSet::from(["extension.toml".to_owned()]);
        let mut load = |name: &str, limit: u64| -> Result<Arc<[u8]>, String> {
            let path = check_resource(&base, name)?;
            if !seen.insert(name.to_ascii_lowercase()) {
                return Err(format!("Duplicate resource: {name}"));
            }
            let bytes = read_bounded(&path, limit.min(PACKAGE_LIMIT - total))?;
            total += bytes.len() as u64;
            Ok(bytes.into())
        };
        let mut themes = Vec::new();
        let mut ids = BTreeSet::new();
        for name in &manifest.themes {
            let bytes = load(name, RESOURCE_LIMIT)?;
            let mut theme: Theme =
                serde_json::from_slice(&bytes).map_err(|e| format!("{name}: {e}"))?;
            if !valid_id(&theme.id)
                || !theme.id.starts_with(&format!("{}.", manifest.id))
                || !ids.insert(theme.id.clone())
                || theme.name.trim().is_empty()
            {
                return Err(format!("Invalid or duplicate theme ID: {}", theme.id));
            }
            for color in theme.colors.values().chain(theme.syntax.values()) {
                if !color.starts_with('#')
                    || color.len() != 7
                    || !color[1..].bytes().all(|b| b.is_ascii_hexdigit())
                {
                    return Err(format!("Expected #RRGGBB in {name}"));
                }
            }
            theme.plugin_id = manifest.id.clone();
            themes.push(theme);
            files.insert(PathBuf::from(name), bytes);
        }
        let grammars = languages::read(&mut manifest.languages, &mut files, &mut load)?;
        if let Some(name) = &manifest.component {
            let bytes = load(name, PACKAGE_LIMIT)?;
            files.insert(PathBuf::from(name), bytes);
        }
        let mut hash = Sha256::new();
        for (path, bytes) in &files {
            let name = path.to_str().ok_or("Non UTF-8 manifest path")?;
            hash.update((name.len() as u64).to_le_bytes());
            hash.update(name.as_bytes());
            hash.update((bytes.len() as u64).to_le_bytes());
            hash.update(bytes);
        }
        Ok(Self {
            manifest,
            themes,
            grammars,
            digest: format!("{:x}", hash.finalize()),
            files,
        })
    }

    pub fn component(&self) -> Option<&[u8]> {
        self.manifest
            .component
            .as_ref()
            .map(|name| self.files[Path::new(name)].as_ref())
    }

    pub fn persist(&self, packages: &Path) -> Result<(), String> {
        let path = packages.join(&self.digest);
        if path.exists() {
            if Self::read(&path)?.digest != self.digest {
                return Err("Corrupt installed copy".into());
            }
            return Ok(());
        }
        let staging = tempfile::tempdir_in(packages).map_err(|e| e.to_string())?;
        for (relative, bytes) in &self.files {
            let dest = staging.path().join(relative);
            fs::create_dir_all(dest.parent().ok_or("Missing package directory")?)
                .map_err(|e| e.to_string())?;
            fs::write(dest, bytes).map_err(|e| e.to_string())?;
        }
        fs::rename(staging.path(), path).map_err(|e| e.to_string())
    }
}

pub(super) trait ValidateManifest: Sized {
    fn validate_schema(&self) -> Result<(), String>;
    fn builtin(source: &str) -> Result<Self, String>;
    fn validate(&mut self, builtin: bool) -> Result<(), String>;
}
impl ValidateManifest for PluginManifest {
    fn validate_schema(&self) -> Result<(), String> {
        let mut keys = BTreeSet::new();
        if self.settings.len() > 64 {
            return Err("At most 64 settings per plugin".into());
        }
        for field in &self.settings {
            let choices: BTreeSet<_> = field.choices.iter().collect();
            if !valid_id(&field.key)
                || !keys.insert(&field.key)
                || field.title.trim().is_empty()
                || field.title.len() > 256
                || field
                    .titles
                    .values()
                    .any(|s| s.trim().is_empty() || s.len() > 256)
                || field.description.len() > 4096
                || field.section.len() > 128
                || field.subsection.len() > 128
                || field
                    .section_titles
                    .values()
                    .any(|s| s.trim().is_empty() || s.len() > 128)
                || field
                    .subsection_titles
                    .values()
                    .any(|s| s.trim().is_empty() || s.len() > 128)
                || field.section_titles.len() > 64
                || field.subsection_titles.len() > 64
                || choices.len() != field.choices.len()
                || choices.len() > 32
                || choices.iter().any(|s| s.is_empty() || s.len() > 4096)
            {
                return Err(format!(
                    "Invalid or duplicate plugin setting: {}",
                    field.key
                ));
            }
            if !field.section.is_empty() && !valid_id(&field.section) {
                return Err(format!("Invalid setting section: {}", field.section));
            }
            field.validate_schema()?;
        }
        Ok(())
    }

    /// Native adapters are a host privilege. No path from the install index
    /// or an extension package can select this validation mode.
    fn builtin(source: &str) -> Result<Self, String> {
        let mut manifest: Self =
            toml::from_str(source).map_err(|e| format!("Embedded plugin: {e}"))?;
        manifest.validate(true)?;
        if manifest.languages.is_empty()
            || manifest.languages.iter().any(|l| l.adapter.is_empty())
            || manifest.component.is_some()
            || !manifest.permissions.is_empty()
            || !manifest.dependencies.is_empty()
            || !manifest.commands.is_empty()
            || !manifest.extensions.is_empty()
            || !manifest.settings.is_empty()
            || !manifest.themes.is_empty()
        {
            return Err("Embedded language manifests may only register native adapters".into());
        }
        Ok(manifest)
    }

    fn validate(&mut self, builtin: bool) -> Result<(), String> {
        if self.schema_version != SCHEMA_VERSION {
            return Err(format!(
                "Unsupported plugin schema {}, expected {SCHEMA_VERSION}",
                self.schema_version
            ));
        }
        let requirement = semver::VersionReq::parse(&self.api_version)
            .map_err(|error| format!("Invalid plugin API version requirement: {error}"))?;
        if !requirement
            .matches(&semver::Version::parse(HOST_API_VERSION).expect("valid host version"))
        {
            return Err(format!(
                "Plugin requires API {requirement}, host provides {HOST_API_VERSION}"
            ));
        }
        self.validate_schema()?;
        for (labels, limit) in [(&self.names, 128), (&self.descriptions, 4096)] {
            if labels.len() > 64
                || labels.iter().any(|(key, label)| {
                    !valid_id(key) || label.trim().is_empty() || label.len() > limit
                })
            {
                return Err("Invalid localized plugin metadata".into());
            }
        }
        if !valid_id(&self.id) || self.name.trim().is_empty() || self.name.len() > 128 {
            return Err("Invalid plugin id or name".into());
        }
        for (label, limit) in [
            (&self.publisher, 128),
            (&self.category, 128),
            (&self.license, 256),
            (&self.repository, 1024),
        ] {
            if label.len() > limit || label.chars().any(char::is_control) {
                return Err("Invalid plugin release metadata".into());
            }
        }
        semver::Version::parse(&self.version).map_err(|e| format!("Plugin version: {e}"))?;
        if self.themes.len()
            + self.dependencies.len()
            + self.commands.len()
            + self.menus.len()
            + self.action_groups.len()
            + self.languages.len()
            + self.extensions.len()
            + self.settings.len()
            > MAX_ENTRIES
        {
            return Err("Too many plugin contributions".into());
        }
        let mut declared = BTreeSet::new();
        for dep in &self.dependencies {
            if !valid_id(&dep.id) || dep.id == self.id || !declared.insert(&dep.id) {
                return Err(format!("Invalid, duplicate or self dependency: {}", dep.id));
            }
            semver::VersionReq::parse(&dep.version)
                .map_err(|e| format!("Invalid version requirement for {}: {e}", dep.id))?;
        }
        self.permissions.sort();
        self.permissions.dedup();
        for permission in &self.permissions {
            if !matches!(
                permission.as_str(),
                "editor.read-selection"
                    | "editor.replace-selection"
                    | "editor.read-document"
                    | "editor.edit-document"
                    | "process.language-server"
                    | "storage.private"
                    | "storage.secrets"
                    | "host.progress"
                    | "host.notifications"
                    | "syntax.read"
                    | "syntax.write"
                    | "vcs.read"
                    | "vcs.write"
                    | "project.read"
                    | "workspace.read"
                    | "workspace.write"
                    | "network.https"
                    | "host.events"
                    | "host.context"
                    | "editor.read-workspace"
                    | "editor.edit-workspace"
                    | "editor.index-workspace"
            ) && !permission
                .strip_prefix("service.call.")
                .is_some_and(|id| self.dependencies.iter().any(|dep| dep.id == id))
                && !permission
                    .strip_prefix("extension.")
                    .is_some_and(|point| self.extensions.iter().any(|ext| ext.point == point))
            {
                return Err(format!("Unsupported permission: {permission}"));
            }
        }
        crate::host_api::validate(&self.host, &self.permissions)?;
        if self.host != Default::default() && self.component.is_none() {
            return Err("Host capabilities require a Wasm component".into());
        }
        let require = |perm: &str| {
            if self.permissions.iter().any(|p| p == perm) {
                Ok(())
            } else {
                Err(format!("Missing permission: {perm}"))
            }
        };
        let prefix = format!("{}.", self.id);
        if self
            .permissions
            .iter()
            .any(|p| p == "editor.index-workspace")
            && !self.languages.iter().any(|lang| lang.index_workspace)
        {
            return Err("editor.index-workspace requires an indexed workspace language".into());
        }
        let mut ids = BTreeSet::new();
        let mut register = |id: &str| {
            if !valid_id(id) || !id.starts_with(&prefix) || !ids.insert(id.to_owned()) {
                return Err(format!("Duplicate or unqualified contribution ID: {id}"));
            }
            Ok(())
        };
        for command in &mut self.commands {
            register(&command.id)?;
            if command.title.trim().is_empty()
                || command.title.len() > 128
                || command.titles.len() > 64
                || command
                    .titles
                    .values()
                    .any(|label| label.trim().is_empty() || label.len() > 128)
                || command.description.len() > 1024
                || command.descriptions.len() > 64
                || command
                    .descriptions
                    .values()
                    .any(|label| label.trim().is_empty() || label.len() > 1024)
                || !command.icon.is_empty()
                    && (command.icon.len() > 64
                        || !command
                            .icon
                            .bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b == b'-'))
            {
                return Err(format!("Invalid command metadata: {}", command.id));
            }
            command.plugin_id = self.id.clone();
        }
        if self.permissions.iter().any(|p| p == "syntax.read") {
            require("editor.read-document")?;
        }
        let mut group_ids = BTreeSet::new();
        for group in &mut self.action_groups {
            register(&group.id)?;
            if !group_ids.insert(group.id.clone())
                || group.title.trim().is_empty()
                || group.title.len() > 128
                || group.titles.len() > 64
                || group
                    .titles
                    .values()
                    .any(|label| label.trim().is_empty() || label.len() > 128)
                || group.location.len() > 128
                || !valid_id(&group.location)
                || group.group.len() > 128
                || group.parent.len() > 128
                || !group.icon.is_empty()
                    && (group.icon.len() > 64
                        || !group
                            .icon
                            .bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b == b'-'))
            {
                return Err(format!("Invalid action group: {}", group.id));
            }
            group.plugin_id = self.id.clone();
        }
        for group in &self.action_groups {
            if group.parent.is_empty() {
                continue;
            }
            if group.parent == group.id
                || !group_ids.contains(&group.parent)
                || self
                    .action_groups
                    .iter()
                    .find(|parent| parent.id == group.parent)
                    .is_some_and(|parent| parent.location != group.location)
            {
                return Err(format!("Invalid parent group for {}", group.id));
            }
            let mut cursor = group.parent.as_str();
            for _ in 0..=self.action_groups.len() {
                let Some(parent) = self.action_groups.iter().find(|item| item.id == cursor) else {
                    break;
                };
                if parent.parent == group.id {
                    return Err("Action group cycle is not allowed".into());
                }
                if parent.parent.is_empty() {
                    break;
                }
                cursor = parent.parent.as_str();
            }
        }
        let mut locations = BTreeSet::new();
        for menu in &self.menus {
            // Hosts can expose additional named menu locations without an SDK change.
            if !valid_id(&menu.location)
                || !locations.insert((&menu.location, &menu.command))
                || !self.commands.iter().any(|cmd| cmd.id == menu.command)
                || (!menu.parent.is_empty() && !group_ids.contains(&menu.parent))
                || menu.title.len() > 128
                || menu.titles.len() > 64
                || menu
                    .titles
                    .values()
                    .any(|label| label.trim().is_empty() || label.len() > 128)
            {
                return Err(format!(
                    "Invalid menu entry {} at {}",
                    menu.command, menu.location
                ));
            }
        }
        let mut executable = !self.commands.is_empty();
        for ext in &mut self.extensions {
            register(&ext.id)?;
            if !valid_id(&ext.point) || ext.version == 0 {
                return Err("Invalid extension point or version".into());
            }
            if (ext.point == "project.template"
                && match ext.version {
                    1 => ext.project_template().is_none(),
                    2 => ext.project_template_v2().is_none(),
                    _ => true,
                })
                || (ext.point == "project.fileTemplate" && ext.file_template_group().is_none())
                || (ext.point == "json5.schema" && ext.json5_schema().is_none())
            {
                return Err(format!("Invalid declarative extension {}", ext.id));
            }
            if ext.point == "test.runner"
                && ext.version == 1
                && ["cases", "coverage"].iter().any(|key| {
                    ext.config
                        .get(*key)
                        .is_some_and(|value| !value.is_boolean() || !ext.executable)
                })
            {
                return Err(
                    "test.runner cases/coverage requires an executable and a boolean".into(),
                );
            }
            if ext.point == "vcs.provider" {
                require("extension.vcs.provider")?;
                if ext.config["git"] == true {
                    require("vcs.read")?;
                }
                if open_deveco_core::plugin::vcs::validate_provider(ext)? {
                    require("vcs.write")?;
                }
            }
            if ext.point == "refactor.provider" {
                require("editor.read-document")?;
                require("editor.edit-document")?;
                require("syntax.read")?;
                require("syntax.write")?;
                crate::refactor::validate(ext, &self.languages)?;
            }
            if ext.point == "ui.editorAnnotations" {
                require("editor.read-document")?;
                crate::annotations::validate(ext)?;
            }
            if ext.point == "ui.projectViewDecorator" {
                require("extension.ui.projectViewDecorator")?;
                crate::ui::validate_decorator(ext)?;
            }
            if ext.point == "ui.treeProvider" {
                require("extension.ui.treeProvider")?;
                crate::ui::validate_tree_provider(ext)?;
            }
            if ext.point == "ui.searchEverywhere" {
                require("extension.ui.searchEverywhere")?;
                crate::ui::validate_search(ext)?;
            }
            if ext.point == "plugin.events" {
                require("extension.plugin.events")?;
                crate::events::validate_plugin(ext, &self.dependencies)?;
            }
            if ext.point == "ide.events" && ext.version == 1 {
                require("extension.ide.events")?;
                crate::events::validate(ext)?;
            }
            if ext.point == "ui.editor" && ext.version == 1 {
                crate::editor::validate(ext, require)?;
            }
            if ext.point == "plugin.service" && ext.version == 1 {
                crate::service::validate(ext)?;
            }
            ext.plugin_id = self.id.clone();
            executable |= ext.executable;
        }
        for language in &mut self.languages {
            language.plugin_id = self.id.clone();
            if !valid_id(&language.id)
                || language.name.trim().is_empty()
                || !(1..=8).contains(&language.tab_size)
                || language.targets.is_empty()
                    && language.extensions.is_empty()
                    && language.filenames.is_empty()
                || language
                    .extensions
                    .iter()
                    .any(|s| !valid_id(s) || s.contains('.'))
                || language
                    .filenames
                    .iter()
                    .any(|s| s.is_empty() || s.contains(['/', '\\']))
            {
                return Err(format!("Invalid language {}", language.id));
            }
            languages::validate_provider(language, builtin)?;
            if !language.grammar.is_empty()
                && (!valid_id(&language.grammar) || language.grammar.contains('.'))
            {
                return Err(format!("Invalid grammar name for {}", language.id));
            }
            if !language.query_files.runnables.is_empty() {
                require("editor.read-document")?;
            }
            if !language.grammar_wasm.is_empty() {
                if language.grammar.is_empty() {
                    return Err(format!("Missing grammar name for {}", language.id));
                }
                require("editor.read-document")?;
            }
            if !language.grammar.is_empty()
                && (!language.grammar_file.is_empty() || !language.patterns.is_empty())
            {
                return Err(format!("Choose one syntax engine for {}", language.id));
            }
            if language.query_files != Default::default() && language.grammar.is_empty() {
                return Err(format!(
                    "Queries require a Tree-sitter grammar for {}",
                    language.id
                ));
            }
            if language.workspace {
                require("editor.read-workspace")?;
                if language
                    .providers
                    .iter()
                    .any(|p| matches!(p.as_str(), "rename" | "refactor"))
                {
                    require("editor.edit-workspace")?;
                }
            }
            if language.index_workspace {
                if !language.workspace {
                    return Err("index_workspace requires workspace=true".into());
                }
                require("editor.index-workspace")?;
                require("editor.read-document")?;
            }
            if language.server {
                require("process.language-server")?;
            }
            for provider in &language.providers {
                executable = true;
                require("editor.read-document")?;
                match provider.as_str() {
                    "format" | "rename" | "codeAction" | "refactor" => {
                        require("editor.edit-document")?
                    }
                    "completion" | "diagnostics" | "hover" | "definition" | "references"
                    | "signatureHelp" | "inlayHint" | "foldingRange" | "semanticTokens"
                    | "documentSymbol" => {}
                    _ => return Err(format!("Unknown provider: {provider}")),
                }
            }
        }
        if executable != self.component.is_some() {
            return Err(
                "A Wasm component and executable contributions must be declared together".into(),
            );
        }
        Ok(())
    }
}
