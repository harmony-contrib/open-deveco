use super::{Action, Command, Context, Extension, Language, Menu, PluginInfo, Theme};
use std::path::Path;

/// Immutable, per-generation view. Disabled plugins appear only in `plugins`.
#[derive(Debug, Clone, Default)]
pub struct Catalog {
    pub workspace_active: bool,
    pub builtin_languages: bool,
    pub generation: u64,
    pub plugins: Vec<PluginInfo>,
    pub themes: Vec<Theme>,
    pub active_theme: Option<String>,
    pub languages: Vec<Language>,
    pub commands: Vec<Command>,
    pub menus: Vec<Menu>,
    pub extensions: Vec<Extension>,
}

impl Catalog {
    /// The current workspace must be authorized. A declaration alone is insufficient.
    pub fn has_permission(&self, plugin_id: &str, permission: &str) -> bool {
        self.plugins.iter().any(|plugin| {
            plugin.id == plugin_id
                && plugin.enabled
                && plugin.permissions.iter().any(|grant| grant == permission)
        })
    }

    pub fn language_for_path(&self, path: &Path) -> Option<&Language> {
        let name = path.file_name()?.to_str()?;
        self.languages
            .iter()
            .find(|l| l.filenames.iter().any(|n| n == name))
            .or_else(|| {
                let ext = path.extension()?.to_str()?;
                self.languages
                    .iter()
                    .find(|l| l.extensions.iter().any(|e| ext.eq_ignore_ascii_case(e)))
            })
    }

    #[cfg(feature = "ide")]
    pub fn language_targets(
        &self,
        path: &Path,
        language: crate::LanguageId,
    ) -> Option<(&str, &str)> {
        use crate::LanguageId;
        let ext = path
            .extension()
            .and_then(|s| s.to_str())
            .unwrap_or_default()
            .to_ascii_lowercase();
        Some(match language {
            LanguageId::Hml => ("hml", "hml"),
            LanguageId::Css => ("css", "css"),
            LanguageId::ArkTs => ("arkts", "ets"),
            LanguageId::TypeScript => (
                "typescript",
                match ext.as_str() {
                    "jsx" => "javascriptreact",
                    "tsx" => "typescriptreact",
                    "js" | "cjs" | "mjs" => "javascript",
                    _ => "typescript",
                },
            ),
            LanguageId::Cpp => ("cpp", if ext == "c" { "c" } else { "cpp" }),
            LanguageId::Json5 => ("json5", if ext == "json" { "json" } else { "json5" }),
            LanguageId::Rust => ("rust", "rust"),
            LanguageId::Cangjie => ("cangjie", "cangjie"),
            LanguageId::Idl => ("idl", "idl"),
            LanguageId::CMake => ("cmake", "cmake"),
            LanguageId::Taihe => ("taihe", "taihe"),
            LanguageId::Plugin => {
                let lang = self.language_for_path(path)?;
                (lang.id.as_str(), lang.id.as_str())
            }
            LanguageId::PlainText => ("plaintext", "plaintext"),
        })
    }

    #[cfg(feature = "ide")]
    pub fn providers_for_path(&self, path: &Path) -> Vec<&Language> {
        let Some((family, specific)) =
            self.language_targets(path, crate::LanguageId::from_path(path, self))
        else {
            return vec![];
        };
        let mut selected: Vec<_> = self
            .languages
            .iter()
            .filter(|l| l.targets.iter().any(|t| t == family || t == specific))
            .collect();
        selected.sort_by(|a, b| b.priority.cmp(&a.priority).then_with(|| a.id.cmp(&b.id)));
        selected
    }

    /// Menus are sorted once at publication. Palette entries are implicit unless overridden.
    pub fn actions(&self, location: &str, ctx: &Context) -> Vec<Action> {
        let mut actions = Vec::new();
        for menu in self
            .menus
            .iter()
            .filter(|m| m.location == location && m.when.matches(ctx))
        {
            if let Some(cmd) = self
                .commands
                .iter()
                .find(|c| c.id == menu.command && c.when.matches(ctx))
            {
                actions.push(Action {
                    command: cmd.clone(),
                    enabled: menu.enable_when.matches(ctx) && cmd.enable_when.matches(ctx),
                });
            }
        }
        if location == "commandPalette" {
            for cmd in &self.commands {
                if cmd.when.matches(ctx)
                    && !self
                        .menus
                        .iter()
                        .any(|m| m.location == location && m.command == cmd.id)
                {
                    actions.push(Action {
                        command: cmd.clone(),
                        enabled: cmd.enable_when.matches(ctx),
                    });
                }
            }
        }
        actions
    }

    pub fn contributions<'a>(
        &'a self,
        point: &'a str,
        version: u32,
    ) -> impl Iterator<Item = &'a Extension> {
        self.extensions
            .iter()
            .filter(move |e| e.point == point && e.version == version)
    }
}
