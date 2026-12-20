//! Menu entries are resolved once per menu context. Both renderers use
//! the same actions, enabled state, checkmarks and keyboard shortcuts.
use super::*;
use crate::controls::{
    app_icon, context_submenu, icon_menu, icon_menu_action, menu_divider, top_menu,
};
use crate::icons::Lucide;
use nsh_core::element::desktop::perform_menu_role;

#[derive(Default)]
pub(crate) struct Item {
    pub(super) key: Option<&'static str>,
    label: String,
    role: Option<Role>,
    separator: bool,
    shortcut: Option<String>,
    checked: Option<bool>,
    disabled: bool,
    run: Option<Box<dyn Fn()>>,
    pub(super) children: Vec<Item>,
}

impl Item {
    pub(super) fn new(label: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            ..Self::default()
        }
    }
    pub(super) fn group(key: &'static str, items: impl IntoIterator<Item = Item>) -> Self {
        Self {
            key: Some(key),
            ..Self::submenu(tr_string(key)(), items)
        }
    }
    pub(super) fn submenu(label: impl Into<String>, items: impl IntoIterator<Item = Item>) -> Self {
        Self {
            children: items.into_iter().collect(),
            ..Self::new(label)
        }
    }
    pub(crate) fn separator() -> Self {
        Self {
            separator: true,
            ..Self::default()
        }
    }
    pub(super) fn role(role: Role) -> Self {
        let key = match role {
            Role::Undo => Some("menu.undo"),
            Role::Redo => Some("menu.redo"),
            Role::Cut => Some("menu.cut"),
            Role::Copy => Some("menu.copy"),
            Role::Paste => Some("menu.paste"),
            Role::SelectAll => Some("menu.select_all"),
            Role::ToggleFullScreen => Some("menu.fullscreen"),
            Role::Minimize => Some("menu.minimize"),
            Role::Zoom => Some("menu.zoom"),
            Role::Close => Some("menu.close_window"),
            _ => None,
        };
        let label = key.map_or_else(|| role.label().to_string(), |k| tr_string(k)());
        Self {
            role: Some(role),
            ..Self::new(label)
        }
    }
    pub(super) fn disabled(mut self, value: bool) -> Self {
        self.disabled |= value;
        self
    }
    pub(super) fn checked(mut self, value: bool) -> Self {
        self.checked = Some(value);
        self
    }
    pub(super) fn shortcut(mut self, key: &str) -> Self {
        self.shortcut = Some(key.to_owned());
        self
    }
    pub(super) fn on_select(mut self, run: impl Fn() + 'static) -> Self {
        self.run = Some(Box::new(run));
        self
    }
    pub(super) fn native(self) -> Native {
        if self.separator {
            return Native::separator();
        }
        let mut item = if let Some(role) = self.role {
            Native::role(role)
        } else if !self.children.is_empty() {
            Native::submenu(self.label, self.children.into_iter().map(Self::native))
        } else {
            let entry = Native::new(self.label);
            if let Some(run) = self.run {
                entry.on_select(run)
            } else {
                entry.disabled(true)
            }
        };
        if let Some(key) = self.shortcut {
            item = item.shortcut(&key);
        }
        if let Some(check) = self.checked {
            item = item.checked(check);
        }
        item.disabled(self.disabled)
    }
    pub(crate) fn custom(self) -> AnyElement {
        if self.separator {
            return menu_divider().into_element();
        }
        if !self.children.is_empty() {
            return context_submenu(
                None,
                SharedString::from(self.label),
                self.children.into_iter().map(Self::custom),
            )
            .into_element();
        }
        let shortcut = self.shortcut.map(|key| key_label(&key).into()).or_else(|| {
            self.role?
                .shortcut(nsh_core::element::apple_keys())
                .map(|shortcut| shortcut.label_for(nsh_core::element::os()).into())
        });
        let disabled = self.disabled || (self.role.is_none() && self.run.is_none());
        icon_menu_action(
            self.checked.unwrap_or(false).then_some(Lucide::Check),
            SharedString::from(self.label),
            shortcut,
            move || {
                if disabled {
                    return;
                }
                if let Some(role) = self.role {
                    perform_menu_role(role);
                } else if let Some(run) = &self.run {
                    run();
                }
            },
        )
        .disabled(disabled)
        .into_element()
    }
}

pub(crate) fn main_menu(icon: Lucide) -> impl IntoElement {
    let groups = menus(false);
    icon_menu(icon, "menu.main", 30.).child(dynamic(move || {
        groups().into_iter().map(Item::custom).collect::<Vec<_>>()
    }))
}

pub(crate) fn expanded_menu() -> impl IntoElement {
    // Keep the focusable triggers mounted when editing a buffer changes
    // undo availability. Replacing them between pointer down and pointer
    // up would drop the click and dismiss the popup.
    let groups = std::rc::Rc::new(menus(false));
    let headings = computed({
        let groups = groups.clone();
        move || {
            groups()
                .into_iter()
                .map(|group| (group.key, group.label))
                .collect::<Vec<_>>()
        }
    });
    view()
        .flex_row()
        .items_center()
        .pr_1()
        .child(app_icon(19.))
        .child(dynamic(move || {
            headings
                .get()
                .into_iter()
                .map(|(key, label)| {
                    let groups = groups.clone();
                    let items = dynamic(move || {
                        groups()
                            .into_iter()
                            .find(|item| item.key == key)
                            .into_iter()
                            .flat_map(|group| group.children)
                            .map(Item::custom)
                            .collect::<Vec<_>>()
                    });
                    top_menu(SharedString::from(label), vec![items.into_element()]).into_element()
                })
                .collect::<Vec<_>>()
        }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use nsh_engine::EngineConfig;
    use nsh_testing::Headless;

    fn structure(item: &Item) -> String {
        format!(
            "{} {:?} {:?} {:?} {} [{}]",
            item.label,
            item.shortcut,
            item.role,
            item.checked,
            item.disabled,
            item.children
                .iter()
                .map(structure)
                .collect::<Vec<_>>()
                .join(",")
        )
    }

    #[component]
    fn SameMenus() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        crate::plugins::initialize();
        store::seed_plugin_editor();
        let native = menus(true)();
        let custom = menus(false)();
        assert_eq!(
            native.iter().skip(1).map(structure).collect::<Vec<_>>(),
            custom.iter().map(structure).collect::<Vec<_>>()
        );
        for key in [
            "menu.file",
            "menu.edit",
            "menu.view",
            "vcs.git",
            "menu.refactor",
            "menu.window",
        ] {
            assert!(
                custom.iter().any(|item| item.key == Some(key)),
                "missing {key}"
            );
        }
        text("Menus match")
    }

    #[component]
    fn ZoomCommands() -> impl IntoElement {
        use crate::theme::display;
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        crate::plugins::initialize();
        store::seed_plugin_editor();
        for zoom in [100, 80, 125, 200] {
            display::set_zoom(zoom);
            let menu = super::super::zoom_menu();
            for (item, (key, disabled)) in menu.children.iter().zip([
                ("ctrl+alt+=", zoom == 200),
                ("ctrl+alt+-", zoom == 80),
                ("ctrl+alt+0", zoom == 100),
            ]) {
                assert_eq!(item.shortcut.as_deref(), Some(key));
                assert_eq!(item.disabled, disabled);
                assert_eq!(item.run.is_none(), disabled);
            }
            let choices = &menu.children[4..];
            assert_eq!(choices.len(), display::ZOOM_LEVELS.len());
            for (item, value) in choices.iter().zip(display::ZOOM_LEVELS) {
                assert_eq!(item.checked, Some(zoom == value));
                assert_eq!(item.disabled, zoom == value);
            }
        }
        let mut keys = crate::workbench::settings();
        keys.overrides
            .entry(keys.preset)
            .or_default()
            .insert("appearance.zoom_reset".into(), "ctrl+alt+8".into());
        crate::workbench::apply_keymap(keys);
        let menu = super::super::zoom_menu();
        let reset = &menu.children[2];
        assert_eq!(reset.shortcut.as_deref(), Some("ctrl+alt+8"));
        reset.run.as_ref().unwrap()();
        assert_eq!(display::zoom(), 100);
        store::open_preferences();
        let disabled = super::super::zoom_menu();
        assert!(
            disabled
                .children
                .iter()
                .filter(|i| !i.separator)
                .all(|i| i.disabled && i.run.is_none())
        );
        text("Zoom commands checked")
    }

    #[test]
    fn zoom_menu_respects_bounds_keymap_overrides_and_modal_blocking() -> Result<(), String> {
        let config = EngineConfig::new(nsh_testing::windowed_root::<ZoomCommands>());
        Headless::start(config)
            .expect("zoom menu model")
            .wait_for("Zoom commands checked")
    }

    #[test]
    fn host_menus_share_structure_state_and_shortcuts() -> Result<(), String> {
        for os in [Os::Windows, Os::Linux, Os::MacOs] {
            let mut config = EngineConfig::new(nsh_testing::windowed_root::<SameMenus>());
            config.environment.os = os;
            Headless::start(config)
                .expect("menu model")
                .wait_for("Menus match")?;
        }
        Ok(())
    }
}
