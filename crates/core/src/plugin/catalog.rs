use super::{
    Action, ActionGroup, Command, Context, Extension, IconTheme, Language, Menu, PluginInfo, Theme,
    ThemeAppearance,
};
use std::path::Path;

/// One rendered menu entry: a single action or a nested action group.
#[derive(Clone, Debug)]
pub enum MenuEntry {
    Action(Action),
    Group {
        group: ActionGroup,
        enabled: bool,
        children: Vec<MenuEntry>,
    },
}

/// Immutable, per-generation view. Disabled plugins appear only in `plugins`.
#[derive(Debug, Clone, Default)]
pub struct Catalog {
    pub workspace_active: bool,
    pub builtin_languages: bool,
    pub generation: u64,
    pub plugins: Vec<PluginInfo>,
    pub themes: Vec<Theme>,
    pub active_theme: Option<String>,
    pub icon_themes: Vec<IconTheme>,
    pub languages: Vec<Language>,
    pub commands: Vec<Command>,
    pub menus: Vec<Menu>,
    pub action_groups: Vec<ActionGroup>,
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

    /// Build the nested menu tree for one location. Action groups declared by
    /// plugins become submenus; nested groups are flattened in order for each
    /// level. Conditions are evaluated once against the supplied context.
    pub fn menu_entries(&self, location: &str, ctx: &Context) -> Vec<MenuEntry> {
        let known: std::collections::HashSet<&str> = self
            .action_groups
            .iter()
            .filter(|group| group.location == location)
            .map(|group| group.id.as_str())
            .collect();
        let mut groups: Vec<&ActionGroup> = self
            .action_groups
            .iter()
            .filter(|group| group.location == location && group.when.matches(ctx))
            .collect();
        groups.sort_by(|a, b| (a.order, &a.id).cmp(&(b.order, &b.id)));
        let mut actions = Vec::new();
        for menu in self
            .menus
            .iter()
            .filter(|menu| menu.location == location && menu.when.matches(ctx))
        {
            let Some(cmd) = self
                .commands
                .iter()
                .find(|command| command.id == menu.command && command.when.matches(ctx))
            else {
                continue;
            };
            let mut command = cmd.clone();
            if !menu.title.trim().is_empty() {
                command.title = menu.title.clone();
            }
            if !menu.titles.is_empty() {
                command.titles = menu.titles.clone();
            }
            let action = Action {
                command,
                enabled: menu.enable_when.matches(ctx) && cmd.enable_when.matches(ctx),
            };
            actions.push((menu.clone(), action));
        }
        fn build<'a>(
            parent: Option<&str>,
            groups: &'a [&'a ActionGroup],
            actions: &'a [(Menu, Action)],
            known: &std::collections::HashSet<&str>,
            ctx: &Context,
            depth: usize,
        ) -> Vec<(i32, String, MenuEntry)> {
            if depth > 16 {
                return Vec::new();
            }
            let mut out: Vec<(i32, String, MenuEntry)> = Vec::new();
            for group in groups {
                let group_parent = (!group.parent.is_empty()).then_some(group.parent.as_str());
                if group_parent != parent {
                    continue;
                }
                let children = build(
                    Some(group.id.as_str()),
                    groups,
                    actions,
                    known,
                    ctx,
                    depth + 1,
                );
                out.push((
                    group.order,
                    group.id.clone(),
                    MenuEntry::Group {
                        group: ActionGroup::clone(*group),
                        enabled: group.enable_when.matches(ctx),
                        children: children.into_iter().map(|(_, _, entry)| entry).collect(),
                    },
                ));
            }
            for (menu, action) in actions {
                let menu_parent = (!menu.parent.is_empty() && known.contains(menu.parent.as_str()))
                    .then_some(menu.parent.as_str());
                if menu_parent != parent {
                    continue;
                }
                out.push((
                    menu.order,
                    menu.command.clone(),
                    MenuEntry::Action(action.clone()),
                ));
            }
            out.sort_by(|a, b| (a.0, &a.1).cmp(&(b.0, &b.1)));
            out
        }
        build(None, &groups, &actions, &known, ctx, 0)
            .into_iter()
            .map(|(_, _, entry)| entry)
            .collect()
    }

    pub fn contributions<'a>(
        &'a self,
        point: &'a str,
        version: u32,
    ) -> impl Iterator<Item = &'a Extension> {
        self.extensions
            .iter()
            .filter(move |entry| entry.point == point && entry.version == version)
    }

    /// Resolve the active icon theme for `target` appearance, automatically
    /// pairing same-family light/dark variants when the selected variant has
    /// the opposite appearance.
    pub fn resolve_icon_theme(
        &self,
        active_id: Option<&str>,
        target: ThemeAppearance,
    ) -> Option<&IconTheme> {
        let id = active_id?;
        let selected = self
            .icon_themes
            .iter()
            .find(|theme| theme.id == id)
            .or_else(|| {
                self.icon_themes
                    .iter()
                    .find(|theme| theme.family == id && theme.appearance == Some(target))
            })
            .or_else(|| self.icon_themes.iter().find(|theme| theme.family == id))?;
        if selected.appearance.is_none() || selected.appearance == Some(target) {
            return Some(selected);
        }
        self.icon_themes
            .iter()
            .find(|theme| {
                theme.plugin_id == selected.plugin_id
                    && theme.family == selected.family
                    && theme.appearance == Some(target)
            })
            .or(Some(selected))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plugin::{ActionGroup, Command, Condition, Menu};

    fn cmd(id: &str) -> Command {
        Command {
            plugin_id: "demo".into(),
            id: id.into(),
            title: id.into(),
            ..Default::default()
        }
    }

    fn menu(location: &str, command: &str, parent: &str, order: i32) -> Menu {
        Menu {
            command: command.into(),
            location: location.into(),
            parent: parent.into(),
            order,
            ..Default::default()
        }
    }

    fn group(id: &str, parent: &str, order: i32, when: &str) -> ActionGroup {
        ActionGroup {
            plugin_id: "demo".into(),
            id: id.into(),
            title: id.into(),
            location: "projectTree.context".into(),
            parent: parent.into(),
            order,
            when: Condition::try_from(when.to_owned()).unwrap(),
            ..Default::default()
        }
    }

    #[test]
    fn menu_entries_build_nested_groups_in_order_and_respect_conditions() {
        let catalog = Catalog {
            commands: vec![
                cmd("demo.top"),
                cmd("demo.child"),
                cmd("demo.grand"),
                cmd("demo.hidden"),
            ],
            menus: vec![
                menu("projectTree.context", "demo.top", "", 5),
                menu("projectTree.context", "demo.child", "demo.group", 10),
                menu("projectTree.context", "demo.grand", "demo.sub", 2),
                menu("projectTree.context", "demo.hidden", "demo.off", 1),
            ],
            action_groups: vec![
                group("demo.group", "", 10, ""),
                group("demo.sub", "demo.group", 1, ""),
                group("demo.off", "", 20, "workspace.open"),
            ],
            ..Default::default()
        };
        let ctx = Context::default();
        let entries = catalog.menu_entries("projectTree.context", &ctx);
        assert_eq!(entries.len(), 2);
        match &entries[0] {
            MenuEntry::Action(action) => assert_eq!(action.command.id, "demo.top"),
            _ => panic!("expected top action first"),
        }
        match &entries[1] {
            MenuEntry::Group {
                group, children, ..
            } => {
                assert_eq!(group.id, "demo.group");
                assert_eq!(children.len(), 2);
                match &children[1] {
                    MenuEntry::Action(action) => assert_eq!(action.command.id, "demo.child"),
                    _ => panic!("expected child action"),
                }
                match &children[0] {
                    MenuEntry::Group {
                        group, children, ..
                    } => {
                        assert_eq!(group.id, "demo.sub");
                        match &children[0] {
                            MenuEntry::Action(action) => {
                                assert_eq!(action.command.id, "demo.grand")
                            }
                            _ => panic!("expected nested action"),
                        }
                    }
                    _ => panic!("expected nested group"),
                }
            }
            _ => panic!("expected nested group second"),
        }
        let open = Context {
            workspace_open: true,
            ..Default::default()
        };
        let entries = catalog.menu_entries("projectTree.context", &open);
        assert_eq!(entries.len(), 3);
        assert!(catalog.actions("projectTree.context", &ctx).len() == 4);
    }
}
