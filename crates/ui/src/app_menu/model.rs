//! Menu entries are resolved once per menu context. Both renderers use
//! the same actions, enabled state, checkmarks and keyboard shortcuts.
use super::*;
use crate::controls::{
    app_icon, context_submenu_with_check, context_submenu_with_state, icon_menu_action,
    icon_menu_with_state, menu_divider, top_menu_with_state,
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
    editor_only: bool,
    checked: Option<bool>,
    radio: bool,
    disabled: bool,
    detail: Option<String>,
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
            Role::Quit => Some("maintenance.exit"),
            _ => None,
        };
        let label = key.map_or_else(|| role.label().to_string(), |k| tr_string(k)());
        Self {
            role: Some(role),
            ..Self::new(label)
        }
    }
    pub(super) fn keyed(mut self, key: &'static str) -> Self {
        self.key = Some(key);
        self
    }
    pub(super) fn disabled(mut self, value: bool) -> Self {
        self.disabled |= value;
        self
    }
    pub(super) fn checked(mut self, value: bool) -> Self {
        self.checked = Some(value);
        self
    }
    pub(super) fn radio(mut self) -> Self {
        self.radio = true;
        self
    }
    pub(super) fn shortcut(mut self, key: &str, editor_only: bool) -> Self {
        self.shortcut = Some(key.to_owned());
        self.editor_only = editor_only;
        self
    }
    pub(super) fn on_select(mut self, run: impl Fn() + 'static) -> Self {
        self.run = Some(Box::new(run));
        self
    }
    pub(super) fn detail(mut self, detail: impl Into<String>) -> Self {
        self.detail = Some(detail.into());
        self
    }
    fn disabled_or_empty(&self) -> bool {
        self.disabled || (self.children.is_empty() && self.role.is_none() && self.run.is_none())
    }
    pub(super) fn native(mut self) -> Native {
        if self.separator {
            return Native::separator();
        }
        // GPUI installs every native key equivalent as an app-wide binding
        // on macOS, bypassing NSH's shortcut_when. Keep the menu clickable
        // and show the shortcut, but leave keyboard dispatch to source_focus.
        // Recording also needs the keys of otherwise global app commands.
        if nsh_core::element::os() == Os::MacOs
            && (self.editor_only || crate::workbench::recording())
            && let Some(key) = self.shortcut.take()
        {
            self.label.push('\t');
            self.label.push_str(&key_label(&key));
        }
        // NSH 0.10 only carries checkmarks through to native actions. GPUI
        // also drops submenu icons on macOS, so mark the displayed title
        // there without changing the underlying name or the custom menu.
        if nsh_core::element::os() == Os::MacOs
            && !self.children.is_empty()
            && self.checked == Some(true)
        {
            self.label.insert_str(0, "✓ ");
        }
        let disabled = self.disabled_or_empty();
        let mut item = if let Some(role) = self.role {
            Native::role(role)
        } else if !self.children.is_empty() {
            Native::submenu(
                self.label,
                self.children
                    .into_iter()
                    .map(|child| child.disabled(disabled).native()),
            )
        } else {
            let entry = Native::new(self.label);
            if let Some(run) = self.run {
                entry.on_select(run)
            } else {
                entry
            }
        };
        if let Some(key) = self.shortcut {
            item = item.shortcut(&key);
            if self.editor_only {
                item = item.shortcut_when(nsh_core::keymap::When::NotEditing);
            }
        }
        if let Some(check) = self.checked {
            item = item.checked(check);
        }
        if let Some(detail) = self.detail {
            item = item.subtitle(detail);
        }
        item.disabled(disabled)
    }
    pub(crate) fn custom(self) -> AnyElement {
        if self.separator {
            return menu_divider().into_element();
        }
        let disabled = self.disabled_or_empty();
        let Item {
            label,
            role,
            shortcut,
            checked,
            radio,
            detail,
            run,
            children,
            ..
        } = self;
        let label = SharedString::from(label);
        if let Some(detail) = detail {
            let detail = SharedString::from(detail);
            let activate = move || {
                if disabled {
                    return;
                }
                if let Some(role) = role {
                    perform_menu_role(role);
                } else if let Some(run) = &run {
                    run();
                }
            };
            let item = match checked {
                Some(checked) if radio => crate::controls::icon_menu_radio_action_detail(
                    move || checked,
                    label,
                    detail,
                    activate,
                ),
                Some(checked) => crate::controls::icon_menu_check_action_detail(
                    move || checked,
                    label,
                    detail,
                    activate,
                ),
                None => crate::controls::icon_menu_action_detail(None, label, detail, activate),
            };
            return item.disabled(disabled).into_element();
        }
        if !children.is_empty() {
            let items = children
                .into_iter()
                .map(move |item| item.disabled(disabled).custom());
            return match checked {
                Some(active) => context_submenu_with_check(
                    active.then_some(Lucide::Check),
                    active,
                    radio,
                    label,
                    items,
                    disabled,
                )
                .into_element(),
                None => context_submenu_with_state(None, label, items, disabled).into_element(),
            };
        }
        let shortcut = shortcut.map(|key| key_label(&key).into()).or_else(|| {
            role?
                .shortcut(nsh_core::element::apple_keys())
                .map(|shortcut| shortcut.label_for(nsh_core::element::os()).into())
        });
        let activate = move || {
            if disabled {
                return;
            }
            if let Some(role) = role {
                perform_menu_role(role);
            } else if let Some(run) = &run {
                run();
            }
        };
        let item = match (checked, radio, shortcut) {
            (Some(checked), true, Some(shortcut)) => {
                crate::controls::icon_menu_radio_action_with_shortcut(
                    move || checked,
                    label,
                    shortcut,
                    activate,
                )
            }
            (Some(checked), true, None) => {
                crate::controls::icon_menu_radio_action(move || checked, label, activate)
            }
            (Some(checked), false, Some(shortcut)) => {
                crate::controls::icon_menu_check_action_with_shortcut(
                    move || checked,
                    label,
                    shortcut,
                    activate,
                )
            }
            (Some(checked), false, None) => {
                crate::controls::icon_menu_check_action(move || checked, label, activate)
            }
            (None, _, shortcut) => icon_menu_action(None, label, shortcut, activate),
        };
        item.disabled(disabled).into_element()
    }
}

pub(crate) fn main_menu(icon: Lucide) -> impl IntoElement {
    let groups = menus(false);
    // Disable the trigger itself. A wrapper view can be reused as the
    // expanded menu's measuring node with the collapsed button's width.
    icon_menu_with_state(icon, "menu.main", 30., crate::modals::is_open).child(dynamic(move || {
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
                .map(|group| (group.key, group.disabled_or_empty(), group.label))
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
                .map(|(key, disabled, label)| {
                    let groups = groups.clone();
                    let items = dynamic(move || {
                        groups()
                            .into_iter()
                            .find(|item| item.key == key)
                            .into_iter()
                            .flat_map(|group| group.children)
                            .map(|item| item.disabled(disabled).custom())
                            .collect::<Vec<_>>()
                    });
                    top_menu_with_state(
                        SharedString::from(label),
                        vec![items.into_element()],
                        disabled,
                    )
                    .into_element()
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
    fn RenameAvailability() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        crate::plugins::initialize();
        store::seed_plugin_editor();
        let native = menus(true);
        let custom = menus(false);
        let check = |writable: bool| {
            for items in [native(), custom()] {
                let rename = items
                    .iter()
                    .find(|i| i.key == Some("menu.refactor"))
                    .unwrap()
                    .children
                    .iter()
                    .find(|i| i.label == tr_string("tab_menu.rename_file")())
                    .unwrap();
                assert_eq!(rename.disabled, !writable);
                assert_eq!(rename.run.is_some(), writable);
            }
        };
        check(true);
        store::format::toggle_lock();
        check(false);
        store::format::toggle_lock();
        check(true);
        store::seed_dirty_project_file("oh_modules/example/Index.ets");
        check(false);
        store::select_file(1);
        check(true);
        store::select_file(0);
        check(false);
        text("rename checked")
    }

    #[test]
    fn rename_follows_the_active_file_and_its_lock_in_both_menus() -> Result<(), String> {
        let config = EngineConfig::new(nsh_testing::windowed_root::<RenameAvailability>());
        Headless::start(config)
            .expect("rename menu")
            .wait_for("rename checked")
    }

    #[component]
    fn SameMenus() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        crate::plugins::initialize();
        store::seed_plugin_editor();
        let native = menus(true)();
        let mut custom = menus(false)();
        let about = &native[0].children[0];
        assert_eq!(about.label, tr_string("maintenance.about")());
        assert!(about.run.is_some());
        assert_eq!(native[0].children.last().unwrap().role, Some(Role::Quit));
        if matches!(nsh_core::element::os(), Os::Windows | Os::Linux) {
            let file = custom
                .iter_mut()
                .find(|i| i.key == Some("menu.file"))
                .unwrap();
            let exit = file.children.pop().unwrap();
            assert_eq!(exit.role, Some(Role::Quit));
            assert_eq!(exit.label, tr_string("maintenance.exit")());
            assert!(file.children.pop().unwrap().separator);
        }
        let layouts = &custom
            .iter()
            .find(|i| i.key == Some("menu.window"))
            .unwrap()
            .children[2];
        assert_eq!(layouts.key, Some("layouts.title"));
        let items = &layouts.children;
        assert_eq!(items[0].label, "Default");
        assert_eq!(items[0].checked, Some(false));
        assert!(items[0].children.is_empty());
        assert!(items[1].separator && items[3].separator);
        assert_eq!(items[2].label, "Custom");
        assert_eq!(items[2].checked, Some(true));
        assert_eq!(items[2].children[0].label, "Restore");
        assert_eq!(items[2].children[0].shortcut.as_deref(), Some("shift+f12"));
        assert!(!items[2].children[0].disabled);
        assert_eq!(items[2].children[1].label, "Save Changes");
        assert!(!items[2].children[1].disabled);
        assert!(items[2].children[1].run.is_some());
        assert_eq!(items[2].children[2].label, "Rename");
        assert!(!items[2].children[2].disabled);
        assert!(items[2].children[2].run.is_some());
        assert!(items[2].children[3].separator);
        assert_eq!(items[2].children[4].label, "Delete…");
        assert!(items[2].children[4].disabled);
        assert!(items[2].children[4].run.is_none());
        assert_eq!(items[4].label, "Save Current Layout as New…");
        store::layouts::reset();
        let after_reset = menus(false)();
        let reset_items = &after_reset
            .iter()
            .find(|i| i.key == Some("menu.window"))
            .unwrap()
            .children[2]
            .children;
        assert_eq!(reset_items[0].checked, Some(true));
        assert_eq!(reset_items[2].checked, Some(false));
        assert_eq!(reset_items[2].children[0].label, "Apply");
        assert!(!reset_items[2].children[0].disabled);
        assert_eq!(reset_items[2].children[1].label, "Rename");
        assert!(!reset_items[2].children[1].disabled);
        assert!(reset_items[2].children[1].run.is_some());
        assert!(reset_items[2].children[2].separator);
        assert_eq!(reset_items[2].children[3].label, "Delete…");
        assert!(!reset_items[2].children[3].disabled);
        assert!(reset_items[2].children[3].run.is_some());
        let help = custom
            .iter_mut()
            .find(|i| i.key == Some("menu.help"))
            .unwrap();
        let quick_start = &help.children[0];
        assert_eq!(quick_start.label, "Quick Start");
        assert!(quick_start.run.is_some() && quick_start.shortcut.is_none());
        let guide = help
            .children
            .iter()
            .position(|item| item.label == "User Guide")
            .unwrap();
        assert!(help.children[guide - 1].separator);
        assert!(help.children[guide].run.is_some() && help.children[guide].shortcut.is_none());
        assert!(
            help.children
                .iter()
                .any(|item| item.label == "Learn" && item.run.is_some())
        );
        let issue = help
            .children
            .iter()
            .find(|item| item.label == tr_string("maintenance.issue")())
            .unwrap();
        assert_eq!(issue.label, tr_string("maintenance.issue")());
        assert!(!issue.disabled && issue.run.is_some());
        let survey = help
            .children
            .iter()
            .find(|item| item.label == tr_string("maintenance.survey")())
            .unwrap();
        assert_eq!(survey.label, tr_string("maintenance.survey")());
        assert!(survey.disabled && survey.run.is_none());
        let unavailable = tr_string("maintenance.survey_unavailable")();
        assert_eq!(survey.detail.as_deref(), Some(unavailable.as_str()));
        let export = help
            .children
            .iter()
            .position(|item| item.label == tr_string("maintenance.export")())
            .unwrap();
        let snapshot = &help.children[export + 1];
        assert_eq!(snapshot.label, "Capture Memory Snapshot");
        assert!(snapshot.run.is_some());
        assert!(help.children[export - 1].separator && help.children[export + 2].separator);
        let tools = &help.children[export + 3];
        assert_eq!(tools.key, Some("maintenance.tools"));
        assert_eq!(tools.children[0].label, snapshot.label);
        assert!(tools.children[0].run.is_some() && tools.children[1].separator);
        let help_about = help.children.pop().unwrap();
        assert_eq!(help_about.label, about.label);
        assert!(help_about.run.is_some());
        assert!(help.children.pop().unwrap().separator);
        assert_eq!(
            native.iter().skip(1).map(structure).collect::<Vec<_>>(),
            custom.iter().map(structure).collect::<Vec<_>>()
        );
        let tools = custom
            .iter()
            .find(|item| item.key == Some("menu.tools"))
            .unwrap();
        let partner = tools
            .children
            .iter()
            .find(|item| item.label == "Partner SDK")
            .unwrap();
        assert!(!partner.disabled);
        assert!(partner.run.is_some());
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
    fn ApiMenus() -> impl IntoElement {
        crate::projects::test_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::LanguageOption::En);
        crate::plugins::initialize();
        store::seed_plugin_editor();
        store::update_active_content("Widget".into());
        let mut keys = open_deveco_core::KeymapSettings::default();
        keys.overrides
            .entry(keys.preset)
            .or_default()
            .insert("source.api".into(), "ctrl+alt+8".into());
        crate::workbench::apply_keymap(keys);
        let mut menu = menus(false)();
        let actions = ["menu.help", "menu.view", "menu.tools"].map(|id| {
            let mut group = menu.iter_mut().find(|g| g.key == Some(id)).unwrap();
            if id == "menu.view" {
                group = group
                    .children
                    .iter_mut()
                    .find(|g| g.key == Some("menu.tool_windows"))
                    .unwrap();
            }
            let item = group
                .children
                .iter_mut()
                .find(|i| i.label == "API Reference")
                .unwrap();
            assert_eq!(item.shortcut.as_deref(), Some("ctrl+alt+8"));
            crate::controls::secondary_button(id, item.run.take().unwrap())
        });
        view()
            .size_full()
            .flex_col()
            .child(view().flex_row().children(actions))
            .child(text(|| {
                format!(
                    "{:?} {} {}",
                    store::active_file_index(),
                    store::is_tab_dirty(0),
                    store::active_content()
                )
            }))
            .child(when(store::show_settings_modal, || {
                text(|| format!("{:?} settings", store::settings_page()))
            }))
            .child(crate::workspace::workspace_shell())
    }

    #[test]
    fn api_reference_menus_share_one_window_and_preserve_the_unsaved_file() -> Result<(), String> {
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<ApiMenus>());
        config.environment.os = Os::MacOs;
        config.viewport = nsh_engine::Size::new(px(1160.), px(740.));
        let mut ui = Headless::start(config).unwrap();
        let timeout = std::time::Duration::from_secs(2);
        ui.wait_for("Some(0) true Widget")?;
        ui.press("menu.help")?;
        ui.wait_for("id:source.api.sdk")?;
        assert_eq!(ui.screen().input_text("id:source.query")?, Some("Widget"));
        ui.clear("id:source.query")?;
        ui.type_text("id:source.query", "Button")?;
        for action in ["menu.view", "menu.tools"] {
            ui.press(action)?;
            assert_eq!(ui.screen().count("id:source.api")?, 1);
            assert_eq!(ui.screen().input_text("id:source.query")?, Some("Button"));
        }
        ui.press_key("escape")?;
        ui.wait_for_gone("id:source.api", timeout)?;
        ui.wait_for("Some(0) true Widget")?;
        ui.press_key("x")?;
        ui.wait_for("Some(0) true xWidget")?;
        ui.press_key("ctrl+alt+8")?;
        ui.wait_for("id:source.api.sdk")?;
        ui.press_window_close("source.api-8")?;
        ui.wait_for_gone("id:source.api", timeout)?;
        ui.wait_for("Some(0) true xWidget")?;
        ui.press_key("y")?;
        ui.wait_for("Some(0) true xyWidget")?;
        ui.press("menu.tools")?;
        ui.wait_for("id:source.api.sdk")?;
        ui.press("id:source.api.sdk")?;
        ui.wait_for("Sdk settings")
    }

    #[component]
    fn NativeEditorCommands() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        crate::plugins::initialize();
        store::seed_plugin_editor();
        crate::workbench::apply_keymap(Default::default());
        let edits = signal(0);
        let saves = signal(0);
        let actions = [
            "editing.delete",
            "editing.duplicate",
            "editing.line_comment",
            "editing.expand",
            "editing.shrink",
            "navigation.next_match",
            "source.this",
            "source.types",
            "source.show_api",
        ]
        .map(|id| super::super::action(id, move || edits.update(|n| *n += 1)));
        let mut menu = Item::submenu("Commands", actions);
        menu.children
            .push(super::super::action("menu.save_file", move || {
                saves.update(|n| *n += 1)
            }));
        set_application_menu(vec![menu.native()]);
        view()
            .size_full()
            .flex_col()
            .child(
                crate::controls::text_field()
                    .auto_focus(true)
                    .test_id("search"),
            )
            .child(crate::controls::secondary_button("Tool window", || {}))
            .child(text(move || {
                format!("Edits {} saves {}", edits.get(), saves.get())
            }))
    }

    #[test]
    fn mac_native_menu_leaves_source_shortcuts_to_a_focused_input() -> Result<(), String> {
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<NativeEditorCommands>());
        config.environment.os = Os::MacOs;
        let mut app = Headless::start(config).expect("native menu");
        app.wait_for("id:search")?;
        app.type_text("id:search", "query")?;
        for key in [
            "cmd+backspace",
            "cmd+d",
            "cmd+/",
            "alt+up",
            "alt+down",
            "ctrl+g",
            "ctrl+t",
            "ctrl+h",
            "ctrl+alt+a",
        ] {
            app.press_key(key)?;
        }
        app.press_key("cmd+s")?;
        app.wait_for("Edits 0 saves 1")?;
        app.press_key("tab")?;
        // A tool window may own keys without being a native text field.
        // When::NotEditing alone would still allow the menu to run here.
        app.press_key("cmd+d")?;
        app.press_key("ctrl+t")?;
        app.press_key("cmd+s")?;
        app.wait_for("Edits 0 saves 2")
    }

    #[component]
    fn FocusedSource() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        crate::plugins::initialize();
        store::seed_plugin_editor_arkts("alpha");
        let mut prefs = open_deveco_core::KeymapSettings::default();
        prefs
            .overrides
            .entry(prefs.preset)
            .or_default()
            .insert("editing.duplicate".into(), "ctrl+shift+u".into());
        crate::workbench::apply_keymap(prefs);
        crate::workbench::bind(false);
        super::super::install();
        view()
            .size_full()
            .flex_col()
            .child(text(|| {
                format!(
                    "Picker {} text {:?}",
                    store::source::visible(),
                    store::active_content().as_str()
                )
            }))
            .child(crate::controls::secondary_button("Source", || {
                crate::plugins::EditorTarget::Primary.focus_source()
            }))
            .child(crate::editor::editor_pane())
            .child(when(
                store::source::visible,
                crate::panels::source::editor_popup,
            ))
    }

    #[test]
    fn mac_source_shortcuts_follow_focus_and_keymap_overrides() -> Result<(), String> {
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<FocusedSource>());
        config.environment.os = Os::MacOs;
        config.viewport = nsh_engine::Size::new(px(1100.), px(620.));
        let mut app = Headless::start(config).expect("source focus and native menus");
        app.wait_for("id:workspace-editor")?;
        app.press("Source")?;
        app.press_key("cmd+f")?;
        app.wait_for("id:find.query")?;
        app.type_text("id:find.query", "test-only")?;
        app.press_key("cmd+backspace")?;
        app.press_key("ctrl+shift+u")?;
        app.wait_for(r#"Picker false text "alpha""#)?;
        app.press_key("ctrl+t")?;
        app.wait_for("Nothing here")?;
        app.wait_for_gone("Extract Variable…", std::time::Duration::from_secs(1))?;
        app.press_key("escape")?;
        app.wait_for_gone("id:source.popup", std::time::Duration::from_secs(1))?;
        app.wait_for("id:find.query")?;
        app.press_key("escape")?;
        app.wait_for_gone("id:find.query", std::time::Duration::from_secs(1))?;
        app.press_key("ctrl+shift+u")?;
        app.wait_for(r#"Picker false text "alpha\nalpha""#)?;
        app.press_key("ctrl+t")?;
        app.wait_for(r#"Picker true text "alpha\nalpha""#)?;
        app.wait_for("Extract Variable…")
    }

    #[component]
    fn MenuState() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        crate::plugins::initialize();
        store::seed_plugin_editor();
        let mut prefs = open_deveco_core::KeymapSettings::default();
        let help = menus(true);
        let find_action = || {
            let group = help()
                .into_iter()
                .find(|i| i.key == Some("menu.help"))
                .unwrap();
            let mut children = group.children.into_iter();
            assert_eq!(children.next().unwrap().label, "Quick Start");
            assert_eq!(children.next().unwrap().label, "API Reference");
            let item = children.next().unwrap();
            assert_eq!(item.label, "Find Action…");
            assert!(children.next().unwrap().separator);
            item
        };
        for (preset, shortcut) in [
            (open_deveco_core::KeymapPreset::VsCode, "mod+shift+p"),
            (open_deveco_core::KeymapPreset::DevEco, "mod+shift+a"),
        ] {
            prefs.preset = preset;
            crate::workbench::apply_keymap(prefs.clone());
            let item = find_action();
            assert_eq!(item.shortcut.as_deref(), Some(shortcut));
            assert!(item.run.is_some());
            assert_eq!(
                crate::workbench::shortcut("workbench.commands").as_deref(),
                Some("mod+shift+p")
            );
        }
        for binding in ["ctrl+shift+9", ""] {
            prefs
                .overrides
                .entry(prefs.preset)
                .or_default()
                .insert("workbench.commands".into(), binding.into());
            crate::workbench::apply_keymap(prefs.clone());
            assert_eq!(
                find_action().shortcut.as_deref(),
                (!binding.is_empty()).then_some(binding)
            );
        }
        let ids = [
            ("workbench.left", "menu.toggle_explorer"),
            ("settings.sdk_manager", "menu.sdk_manager"),
            ("welcome.toolchain_title", "menu.sdk_settings"),
            ("menu.open_device_manager", "tabs.device"),
            ("menu.open_ohpm", "tabs.ohpm"),
        ];
        let overrides = prefs.overrides.entry(prefs.preset).or_default();
        for (index, (id, _)) in ids.iter().enumerate() {
            overrides.insert((*id).into(), format!("ctrl+alt+{index}"));
        }
        crate::workbench::apply_keymap(prefs);
        for (index, (_, label)) in ids.into_iter().enumerate() {
            assert_eq!(
                crate::workbench::shortcut(label),
                Some(format!("ctrl+alt+{index}"))
            );
        }
        assert!(Item::submenu("Empty", []).disabled_or_empty());
        assert!(!Item::role(Role::ToggleFullScreen).disabled_or_empty());
        let bar = menus(false);
        for paused in [false, true] {
            store::simulate(
                None,
                paused.then(|| open_deveco_core::DebugSessionStatus::Paused {
                    thread_id: 1,
                    reason: "breakpoint".into(),
                }),
            );
            let items = bar();
            let run = items.iter().find(|i| i.key == Some("menu.run")).unwrap();
            let actions = run
                .children
                .iter()
                .find(|i| i.key == Some("debugger.actions"))
                .unwrap();
            let eval = actions
                .children
                .iter()
                .find(|i| i.label == tr_string("debugger.evaluate")())
                .unwrap();
            assert_eq!(eval.shortcut.as_deref(), Some("alt+f8"));
            assert_eq!(eval.disabled, !paused);
            assert_eq!(eval.run.is_some(), paused);
            let build = items.iter().find(|i| i.key == Some("menu.build")).unwrap();
            for (label, mode) in [
                ("run_config.debug", BuildMode::Debug),
                ("run_config.release", BuildMode::Release),
            ] {
                let entry = build
                    .children
                    .iter()
                    .find(|i| i.label == tr_string(label)())
                    .unwrap();
                assert_eq!(entry.checked, Some(profiles::mode() == mode));
            }
        }
        store::open_preferences();
        let item = find_action();
        assert!(item.disabled && item.run.is_none());
        assert!(bar().iter().all(Item::disabled_or_empty));
        view()
            .size_full()
            .flex_col()
            .child(expanded_menu())
            .child(main_menu(Lucide::Menu))
    }

    #[test]
    fn menu_tracks_run_modes_aliases_and_modal_disabled_state() -> Result<(), String> {
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<MenuState>());
        config.environment.os = Os::Windows;
        config.viewport = nsh_engine::Size::new(px(1520.), px(600.));
        let mut app = Headless::start(config).expect("menu state");
        app.wait_for("Help")?;
        for heading in ["File", "Edit", "View", "Run", "Window", "Help", "Main Menu"] {
            assert!(!app.screen().enabled(heading)?, "{heading}");
        }
        Ok(())
    }

    #[component]
    fn FindAction() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        crate::plugins::initialize();
        store::seed_plugin_editor_arkts("alpha");
        crate::workbench::apply_keymap(Default::default());
        crate::workbench::bind(false);
        super::super::install();
        let source = crate::plugins::EditorTarget::Primary;
        view()
            .size_full()
            .flex_col()
            .child(
                crate::windows::project_page()
                    .flex_col()
                    .child(expanded_menu())
                    .child(
                        crate::controls::text_field()
                            .test_id("origin")
                            .auto_focus(true),
                    )
                    .child(crate::controls::secondary_button("Source", move || {
                        source.focus_source()
                    }))
                    .child(text(|| {
                        format!("Buffer {:?}", store::active_content().as_str())
                    }))
                    .child(text(|| format!("Page {:?}", store::settings_page())))
                    .child(crate::editor::editor_pane()),
            )
            .child(crate::plugins::plugin_window())
            .child(when(
                store::show_settings_modal,
                crate::workbench::settings_page,
            ))
    }

    fn palette_app(os: Os) -> Headless {
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<FindAction>());
        config.environment.os = os;
        config.viewport = nsh_engine::Size::new(px(1520.), px(840.));
        Headless::start(config).expect("workspace command palette")
    }

    #[test]
    fn help_find_action_filters_and_runs_the_keyboard_selection() -> Result<(), String> {
        let mut app = palette_app(Os::Windows);
        app.wait_for("Help")?;
        app.press("Help")?;
        app.wait_for("Find Action…")?;
        app.press("Find Action…")?;
        app.wait_for("id:workbench.query")?;
        assert!(app.screen().selected("id:workbench.actions")?);
        app.press_keys(&["s", "e", "t"])?;
        assert_eq!(app.screen().input_text("id:workbench.query")?, Some("set"));
        assert!(app.screen().selected("id:workbench.result-0")?);
        app.press_key("down")?;
        assert!(app.screen().selected("id:workbench.result-1")?);
        app.press_key("up")?;
        assert!(app.screen().selected("id:workbench.result-0")?);
        app.clear("id:workbench.query")?;
        app.press_keys(&["k", "y", "m", "p"])?;
        app.wait_for("Keymap")?;
        app.press_key("enter")?;
        app.wait_for("Page Keymap")?;
        app.wait_for("id:keymap.filter")?;
        app.press_key("mod+shift+a")?;
        assert_eq!(app.screen().count("id:workbench.query")?, 0);
        Ok(())
    }

    #[test]
    fn find_action_escape_returns_typing_to_the_previous_field_or_source() -> Result<(), String> {
        let mut app = palette_app(Os::MacOs);
        app.wait_for("id:origin")?;
        app.type_text("id:origin", "a")?;
        app.press_key("cmd+shift+a")?;
        app.wait_for("id:workbench.query")?;
        app.press_keys(&["s", "e", "t"])?;
        app.press_key("cmd+,")?;
        assert_eq!(app.screen().count("id:keymap.filter")?, 0);
        assert_eq!(app.screen().input_text("id:workbench.query")?, Some("set"));
        app.press_key("escape")?;
        app.wait_for_gone("id:workbench.query", std::time::Duration::from_secs(1))?;
        app.press_key("b")?;
        assert_eq!(app.screen().input_text("id:origin")?, Some("ab"));
        app.press("Source")?;
        app.press_key("cmd+shift+p")?;
        app.wait_for("id:workbench.query")?;
        app.press_key("escape")?;
        app.wait_for_gone("id:workbench.query", std::time::Duration::from_secs(1))?;
        app.press_key("x")?;
        app.wait_for(r#"Buffer "xalpha""#)
    }

    #[test]
    fn help_find_action_escape_restores_the_field_before_the_menu() -> Result<(), String> {
        let mut app = palette_app(Os::Windows);
        app.wait_for("id:origin")?;
        app.type_text("id:origin", "a")?;
        app.press("Help")?;
        app.wait_for("Find Action…")?;
        app.press("Find Action…")?;
        app.wait_for("id:workbench.query")?;
        app.press_key("escape")?;
        app.wait_for_gone("id:workbench.query", std::time::Duration::from_secs(1))?;
        app.press_key("b")?;
        assert_eq!(app.screen().input_text("id:origin")?, Some("ab"));
        Ok(())
    }

    #[test]
    fn find_action_escape_returns_typing_to_the_replace_field() -> Result<(), String> {
        let mut app = palette_app(Os::MacOs);
        app.wait_for("id:origin")?;
        app.press("Source")?;
        app.press_key("cmd+r")?;
        app.wait_for("id:find.value")?;
        app.type_text("id:find.query", "alpha")?;
        app.type_text("id:find.value", "bet")?;
        app.press_key("cmd+shift+a")?;
        app.wait_for("id:workbench.query")?;
        app.press_key("escape")?;
        app.wait_for_gone("id:workbench.query", std::time::Duration::from_secs(1))?;
        app.press_key("a")?;
        assert_eq!(app.screen().input_text("id:find.value")?, Some("beta"));
        assert_eq!(app.screen().input_text("id:find.query")?, Some("alpha"));
        app.wait_for(r#"Buffer "alpha""#)
    }

    #[test]
    fn find_action_exposes_disabled_matches_without_running_them() -> Result<(), String> {
        let mut app = palette_app(Os::MacOs);
        app.wait_for("id:origin")?;
        app.press_key("cmd+shift+a")?;
        app.wait_for("id:workbench.query")?;
        app.type_text("id:workbench.query", "cpp.switch")?;
        app.wait_for("Nothing to show")?;
        app.press("Include disabled actions")?;
        app.wait_for("id:workbench.result-0")?;
        assert!(!app.screen().enabled("id:workbench.result-0")?);
        app.press_key("enter")?;
        app.wait_for("id:workbench.query")?;
        app.clear("id:workbench.query")?;
        app.type_text("id:workbench.query", "Command Palette")?;
        app.wait_for("id:workbench.assign_shortcut")?;
        app.press_key("alt+enter")?;
        app.wait_for("id:keymap.filter")?;
        assert_eq!(
            app.screen().input_text("id:keymap.filter")?,
            Some("Command Palette")
        );
        Ok(())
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

    #[component]
    fn LayoutDispatch() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::LanguageOption::En);
        store::seed_plugin_editor();
        crate::workbench::apply_keymap(Default::default());
        let menu = super::super::layouts_menu(store::layouts::entries());
        let restore_custom = menu.children[2].children[0].run.as_ref().unwrap();

        store::toggle_left_sidebar();
        store::layouts::save_as("Narrow").unwrap();
        assert!(!store::show_left_sidebar());
        restore_custom();
        assert!(store::show_left_sidebar());
        assert_eq!(store::layouts::entries().active, Some(1));

        store::layouts::apply(2);
        store::toggle_left_sidebar();
        (crate::workbench::action("layouts.restore").run)();
        assert!(!store::show_left_sidebar());
        assert_eq!(store::layouts::entries().active, Some(2));
        let mut prefs = crate::workbench::settings();
        prefs
            .overrides
            .entry(prefs.preset)
            .or_default()
            .insert("menu.references".into(), "shift+f12".into());
        crate::workbench::apply_keymap(prefs);
        assert!(crate::workbench::shortcut("layouts.restore").is_none());
        let commands: Vec<_> = crate::workbench::bindings()
            .into_iter()
            .filter(|(_, key, _)| key == "shift+f12")
            .map(|(action, _, _)| action.id)
            .collect();
        assert_eq!(commands, ["menu.references"]);
        text("Layout dispatch")
    }

    #[test]
    fn named_layouts_menu_keeps_its_target_while_the_shortcut_follows_selection()
    -> Result<(), String> {
        let config = EngineConfig::new(nsh_testing::windowed_root::<LayoutDispatch>());
        let mut app = Headless::start(config).unwrap();
        app.wait_for("Layout dispatch")
    }

    #[component]
    fn ActiveToolMenu() -> impl IntoElement {
        use store::dock::{Mode, Tool};
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        crate::plugins::initialize();
        store::seed_plugin_editor();
        let active_menu = || {
            let items = menus(false)();
            items
                .into_iter()
                .find(|item| item.key == Some("menu.window"))
                .unwrap()
                .children
                .into_iter()
                .find(|item| item.key == Some("window.active_tool"))
                .unwrap()
        };
        let idle = active_menu();
        assert!(!idle.disabled);
        assert!(idle.children[0].disabled);
        assert_eq!(idle.children[0].key, Some("stripe.view_mode"));
        assert_eq!(
            idle.children[0]
                .children
                .iter()
                .map(|item| (item.label.as_str(), item.disabled, item.run.is_none()))
                .collect::<Vec<_>>(),
            [
                ("Dock Pinned", true, true),
                ("Dock Unpinned", true, true),
                ("Undock", true, true),
                ("Float", true, true),
                ("Window", true, true),
            ]
        );

        store::dock::hide_side_tools();
        let none_open = active_menu();
        assert!(none_open.disabled);

        let previewer = Tool::Right(store::RightPanelTab::Previewer);
        previewer.set_mode(Mode::Dock);
        let active = active_menu();
        assert!(!active.disabled);
        let view = &active.children[0];
        assert_eq!(view.children[0].label, "Dock Pinned");
        assert_eq!(view.children[0].checked, Some(true));
        assert_eq!(view.children[1].label, "Dock Unpinned");
        assert_eq!(view.children[1].checked, Some(false));
        assert_eq!(view.children[2].label, "Undock");
        assert_eq!(view.children[2].checked, Some(false));
        assert_eq!(view.children[3].checked, Some(false));
        assert_eq!(view.children[4].checked, Some(false));
        (view.children[3].run.as_ref().unwrap())();
        assert_eq!(previewer.mode(), Mode::Float);
        let active = active_menu();
        let view = &active.children[0];
        assert_eq!(view.children[0].checked, Some(false));
        assert_eq!(view.children[3].checked, Some(true));

        let terminal = Tool::Bottom(store::BottomTab::Terminal);
        terminal.set_mode(Mode::Dock);
        let active = active_menu();
        let view = &active.children[0];
        assert_eq!(view.children[0].checked, Some(true));
        assert_eq!(view.children[3].checked, Some(false));
        (view.children[4].run.as_ref().unwrap())();
        assert_eq!(terminal.mode(), Mode::Window);
        assert_eq!(previewer.mode(), Mode::Float);
        let active = active_menu();
        assert_eq!(active.children[0].children[4].checked, Some(true));

        terminal.toggle();
        assert!(!active_menu().disabled);
        previewer.toggle();
        // Jump to Last Tool Window keeps Active Tool Window enabled while a focused tool stays in
        // MRU; removing both focused tools disables the submenu completely.
        assert!(!active_menu().disabled);
        previewer.remove();
        terminal.remove();
        assert!(active_menu().disabled);
        text("Active tool menu")
    }

    #[test]
    fn active_tool_window_menu_tracks_focus_target_and_mode() -> Result<(), String> {
        let config = EngineConfig::new(nsh_testing::windowed_root::<ActiveToolMenu>());
        Headless::start(config)
            .expect("active tool menu")
            .wait_for("Active tool menu")
    }

    #[cfg(feature = "terminal")]
    #[component]
    fn GroupTabsMenu() -> impl IntoElement {
        use store::dock::{Mode, Tool};
        crate::projects::test_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        crate::plugins::initialize();
        store::seed_plugin_editor();
        let active_menu = || {
            menus(false)()
                .into_iter()
                .find(|item| item.key == Some("menu.window"))
                .unwrap()
                .children
                .into_iter()
                .find(|item| item.key == Some("window.active_tool"))
                .unwrap()
        };
        let group_item = || {
            active_menu()
                .children
                .into_iter()
                .find(|item| item.key == Some("window.group_tabs"))
                .unwrap()
        };

        let idle = group_item();
        assert_eq!(idle.label, "Group Tabs");
        assert!(idle.disabled && idle.run.is_none());
        assert_eq!(idle.checked, Some(false));
        assert_eq!(
            idle.detail.as_deref(),
            Some("Requires an active tool window with multiple tabs")
        );

        let terminal = Tool::Bottom(store::BottomTab::Terminal);
        store::terminal::reset();
        store::terminal::new_session();
        terminal.set_mode(Mode::Dock);
        let single = group_item();
        assert!(single.disabled && single.run.is_none());
        assert!(single.detail.is_some());

        store::terminal::new_session();
        let available = group_item();
        assert!(!available.disabled);
        assert_eq!(available.checked, Some(false));
        assert!(available.detail.is_none());
        assert!(available.run.is_some());
        assert!(!store::dock::tabs_grouped(Tool::Bottom(
            store::BottomTab::BuildOutput
        )));
        (available.run.as_ref().unwrap())();
        assert!(store::dock::tabs_grouped(terminal));
        assert!(!store::dock::tabs_grouped(Tool::Bottom(
            store::BottomTab::BuildOutput
        )));
        let grouped = group_item();
        assert_eq!(grouped.checked, Some(true));
        assert!(!grouped.disabled);

        let previewer = Tool::Right(store::RightPanelTab::Previewer);
        previewer.set_mode(Mode::Dock);
        let unsupported = group_item();
        assert!(unsupported.disabled && unsupported.run.is_none());
        assert_eq!(unsupported.checked, Some(false));
        assert!(unsupported.detail.is_some());
        assert!(store::dock::tabs_grouped(terminal));
        assert!(!store::dock::tabs_grouped(previewer));

        let mut keys = open_deveco_core::KeymapSettings::default();
        keys.overrides
            .entry(keys.preset)
            .or_default()
            .insert("window.group_tabs".into(), "ctrl+alt+g".into());
        crate::workbench::apply_keymap(keys);
        terminal.set_mode(Mode::Dock);
        let shortcut = group_item();
        assert_eq!(shortcut.shortcut.as_deref(), Some("ctrl+alt+g"));
        assert!(!shortcut.disabled);

        (shortcut.run.as_ref().unwrap())();
        assert!(!store::dock::tabs_grouped(terminal));
        let tabs = store::terminal::tabs();
        store::terminal::close(tabs[1].id);
        let last = group_item();
        assert!(last.disabled && last.run.is_none());
        crate::workbench::apply_keymap(Default::default());
        text("Group tabs menu")
    }

    #[cfg(feature = "terminal")]
    #[test]
    fn active_tool_window_menu_groups_only_supported_multi_tab_tools() -> Result<(), String> {
        let config = EngineConfig::new(nsh_testing::windowed_root::<GroupTabsMenu>());
        Headless::start(config)
            .expect("group tabs menu")
            .wait_for("Group tabs menu")
    }

    #[cfg(feature = "terminal")]
    #[component]
    fn CloseTabsMenu() -> impl IntoElement {
        use store::dock::{Mode, Tool};
        crate::projects::test_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        crate::plugins::initialize();
        store::seed_plugin_editor();
        let active_menu = || {
            menus(false)()
                .into_iter()
                .find(|item| item.key == Some("menu.window"))
                .unwrap()
                .children
                .into_iter()
                .find(|item| item.key == Some("window.active_tool"))
                .unwrap()
        };
        let close_item = |key: &'static str| {
            active_menu()
                .children
                .into_iter()
                .find(|item| item.key == Some(key))
                .unwrap()
        };
        let idle = close_item("window.close_active_tab");
        assert_eq!(idle.label, "Close Active Tab");
        assert!(idle.disabled && idle.run.is_none());
        assert!(close_item("window.close_other_tabs").disabled);
        assert!(close_item("window.close_all_tabs").disabled);

        let terminal = Tool::Bottom(store::BottomTab::Terminal);
        store::terminal::reset();
        store::terminal::new_session();
        terminal.set_mode(Mode::Dock);

        let active = close_item("window.close_active_tab");
        assert_eq!(active.label, "Close Active Tab");
        assert!(!active.disabled && active.run.is_some());
        assert!(active.detail.is_none());
        let other = close_item("window.close_other_tabs");
        assert_eq!(other.label, "Close Other Tabs");
        assert!(other.disabled && other.run.is_none());
        assert_eq!(other.detail.as_deref(), Some("No other tabs can be closed"));
        let all = close_item("window.close_all_tabs");
        assert_eq!(all.label, "Close All Tabs");
        assert!(!all.disabled && all.run.is_some());

        (active.run.as_ref().unwrap())();
        assert!(store::dock::close_confirm_open());
        let pending = store::dock::pending_close().unwrap();
        assert_eq!(pending.tabs.len(), 1);
        assert_eq!(pending.tabs[0].key.as_str(), "1");
        assert!(pending.tabs[0].risk.is_some());
        store::dock::cancel_pending_close();
        assert_eq!(store::terminal::tabs().len(), 1);

        store::terminal::new_session();
        let other = close_item("window.close_other_tabs");
        assert!(!other.disabled && other.run.is_some());
        (other.run.as_ref().unwrap())();
        let pending = store::dock::pending_close().unwrap();
        assert_eq!(pending.tabs.len(), 1);
        assert_eq!(pending.tabs[0].key.as_str(), "1");
        store::dock::cancel_pending_close();
        assert_eq!(store::terminal::tabs().len(), 2);

        let all = close_item("window.close_all_tabs");
        (all.run.as_ref().unwrap())();
        let pending = store::dock::pending_close().unwrap();
        assert_eq!(pending.tabs.len(), 2);
        store::dock::cancel_pending_close();
        assert_eq!(store::terminal::tabs().len(), 2);

        let previewer = Tool::Right(store::RightPanelTab::Previewer);
        previewer.set_mode(Mode::Dock);
        for key in [
            "window.close_active_tab",
            "window.close_other_tabs",
            "window.close_all_tabs",
        ] {
            let item = close_item(key);
            assert!(item.disabled && item.run.is_none(), "{key}");
            assert!(item.detail.is_some(), "{key}");
        }
        text("Close tabs menu")
    }

    #[cfg(feature = "terminal")]
    #[test]
    fn active_tool_window_menu_closes_tool_tabs_with_confirmation() -> Result<(), String> {
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<CloseTabsMenu>());
        config.environment.os = Os::MacOs;
        config.environment.idiom = nsh_core::platform::Idiom::Desktop;
        Headless::start(config)
            .expect("close tabs menu")
            .wait_for("Close tabs menu")
    }

    #[cfg(feature = "terminal")]
    #[component]
    fn SelectTabsMenu() -> impl IntoElement {
        use store::dock::{Mode, Tool};
        crate::projects::test_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        crate::plugins::initialize();
        store::seed_plugin_editor();
        crate::workbench::apply_keymap(Default::default());
        let active_menu = || {
            menus(false)()
                .into_iter()
                .find(|item| item.key == Some("menu.window"))
                .unwrap()
                .children
                .into_iter()
                .find(|item| item.key == Some("window.active_tool"))
                .unwrap()
        };
        let select_item = |key: &'static str| {
            active_menu()
                .children
                .into_iter()
                .find(|item| item.key == Some(key))
                .unwrap()
        };
        let unavailable = Some("Requires an active tool window with multiple tabs");
        for key in ["window.select_next_tab", "window.select_previous_tab"] {
            let idle = select_item(key);
            assert!(idle.disabled && idle.run.is_none(), "{key}");
            assert_eq!(idle.detail.as_deref(), unavailable, "{key}");
        }
        let idle = select_item("window.select_next_tab");
        assert_eq!(idle.label, "Select Next Tab");
        assert_eq!(
            select_item("window.select_previous_tab").label,
            "Select Previous Tab"
        );

        let terminal = Tool::Bottom(store::BottomTab::Terminal);
        store::terminal::reset();
        store::terminal::new_session();
        terminal.set_mode(Mode::Dock);
        let single = select_item("window.select_next_tab");
        assert!(single.disabled && single.run.is_none());
        assert_eq!(single.detail.as_deref(), unavailable);
        assert!(select_item("window.select_previous_tab").disabled);

        store::terminal::new_session();
        store::build_output::select(store::build_output::Page::Sync);
        let editor_tabs = store::open_tabs();
        let active_file = store::active_file_index();
        let next = select_item("window.select_next_tab");
        assert_eq!(next.label, "Select Next Tab");
        assert_eq!(next.shortcut.as_deref(), Some("mod+shift+]"));
        assert!(!next.disabled && next.run.is_some() && next.detail.is_none());
        let previous = select_item("window.select_previous_tab");
        assert_eq!(previous.label, "Select Previous Tab");
        assert_eq!(previous.shortcut.as_deref(), Some("mod+shift+["));
        assert!(!previous.disabled && previous.run.is_some() && previous.detail.is_none());

        (next.run.as_ref().unwrap())();
        assert_eq!(store::terminal::active(), Some(1));
        assert_eq!(store::open_tabs(), editor_tabs);
        assert_eq!(store::active_file_index(), active_file);
        assert_eq!(
            store::build_output::selected(),
            store::build_output::Page::Sync
        );
        (previous.run.as_ref().unwrap())();
        assert_eq!(store::terminal::active(), Some(2));
        assert_eq!(store::open_tabs(), editor_tabs);

        store::hilog::add();
        Tool::Bottom(store::BottomTab::HiLog).set_mode(Mode::Dock);
        let hilog_tabs = store::hilog::tabs();
        assert_eq!(hilog_tabs.len(), 2);
        let next = select_item("window.select_next_tab");
        assert!(!next.disabled && next.run.is_some());
        (next.run.as_ref().unwrap())();
        assert_eq!(store::hilog::selected(), hilog_tabs[0].0);
        let previous = select_item("window.select_previous_tab");
        (previous.run.as_ref().unwrap())();
        assert_eq!(store::hilog::selected(), hilog_tabs[1].0);
        assert_eq!(store::open_tabs(), editor_tabs);

        let previewer = Tool::Right(store::RightPanelTab::Previewer);
        previewer.set_mode(Mode::Dock);
        for key in ["window.select_next_tab", "window.select_previous_tab"] {
            let item = select_item(key);
            assert!(item.disabled && item.run.is_none(), "{key}");
            assert_eq!(item.detail.as_deref(), unavailable, "{key}");
        }
        text("Select tabs menu")
    }

    #[cfg(feature = "terminal")]
    #[test]
    fn active_tool_window_menu_selects_internal_tabs_and_wraps() -> Result<(), String> {
        let config = EngineConfig::new(nsh_testing::windowed_root::<SelectTabsMenu>());
        Headless::start(config)
            .expect("select tabs menu")
            .wait_for("Select tabs menu")
    }

    #[component]
    fn ResizeToolWindowMenu() -> impl IntoElement {
        use store::dock::{Mode, Slot, Tool};
        crate::projects::test_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        crate::plugins::initialize();
        store::seed_plugin_editor();
        crate::workbench::apply_keymap(Default::default());
        store::dock::set_viewport_width(1080.);
        store::dock::set_viewport_height(660.);

        let resize_menu = || {
            menus(false)()
                .into_iter()
                .find(|item| item.key == Some("menu.window"))
                .unwrap()
                .children
                .into_iter()
                .find(|item| item.key == Some("window.active_tool"))
                .unwrap()
                .children
                .into_iter()
                .find(|item| item.key == Some("window.resize"))
                .unwrap()
        };
        let item = |key: &'static str| {
            resize_menu()
                .children
                .into_iter()
                .find(|item| item.key == Some(key))
                .unwrap()
        };

        let idle = resize_menu();
        assert_eq!(idle.label, "Resize");
        assert_eq!(
            idle.children
                .iter()
                .map(|item| item.label.as_str())
                .collect::<Vec<_>>(),
            [
                "Stretch to Left",
                "Stretch to Right",
                "Stretch to Top",
                "Stretch to Bottom",
            ]
        );
        for direction in idle.children.iter() {
            assert!(direction.disabled && direction.run.is_none());
            assert_eq!(
                direction.detail.as_deref(),
                Some("Requires an active tool window")
            );
        }

        let previewer = Tool::Right(store::RightPanelTab::Previewer);
        previewer.set_mode(Mode::Dock);
        let left = item("window.resize_left");
        assert!(!left.disabled && left.run.is_some() && left.detail.is_none());
        assert_eq!(
            left.shortcut.as_deref(),
            crate::workbench::shortcut("window.resize_left").as_deref()
        );
        assert!(!item("window.resize_right").disabled);
        let top = item("window.resize_up");
        assert!(top.disabled && top.run.is_none());
        assert_eq!(
            top.detail.as_deref(),
            Some("This direction is unavailable for the current dock edge")
        );
        assert!(item("window.resize_down").disabled);

        (item("window.resize_left").run.as_ref().unwrap())();
        assert_eq!(store::dock::size(Slot::RightTop), Some(426.));
        (item("window.resize_left").run.as_ref().unwrap())();
        assert_eq!(store::dock::size(Slot::RightTop), Some(440.));
        let bounded = item("window.resize_left");
        assert!(bounded.disabled && bounded.run.is_none());
        assert_eq!(
            bounded.detail.as_deref(),
            Some("Not enough space to resize in this direction")
        );
        (item("window.resize_right").run.as_ref().unwrap())();
        assert_eq!(store::dock::size(Slot::RightTop), Some(392.));

        let project = Tool::Left(store::LeftToolTab::Project);
        project.set_mode(Mode::Dock);
        assert!(!item("window.resize_left").disabled);
        assert!(!item("window.resize_right").disabled);
        assert!(item("window.resize_up").disabled);
        (item("window.resize_right").run.as_ref().unwrap())();
        assert_eq!(store::dock::size(Slot::LeftTop), Some(426.));
        (item("window.resize_left").run.as_ref().unwrap())();
        assert_eq!(store::dock::size(Slot::LeftTop), Some(378.));

        let terminal = Tool::Bottom(store::BottomTab::Terminal);
        terminal.set_mode(Mode::Dock);
        assert!(item("window.resize_left").disabled);
        assert!(item("window.resize_right").disabled);
        assert!(!item("window.resize_up").disabled);
        assert!(!item("window.resize_down").disabled);
        (item("window.resize_up").run.as_ref().unwrap())();
        assert!((store::dock::size(Slot::BottomLeft).unwrap() - 285.6).abs() < 0.01);
        (item("window.resize_down").run.as_ref().unwrap())();
        assert!((store::dock::size(Slot::BottomLeft).unwrap() - 237.6).abs() < 0.01);

        previewer.set_mode(Mode::Float);
        for key in [
            "window.resize_left",
            "window.resize_right",
            "window.resize_up",
            "window.resize_down",
        ] {
            let floating = item(key);
            assert!(floating.disabled && floating.run.is_none(), "{key}");
            assert_eq!(
                floating.detail.as_deref(),
                Some("Dock the tool window to resize it"),
                "{key}"
            );
        }

        previewer.set_mode(Mode::Dock);
        store::dock::resize(Slot::LeftTop, 378.);
        store::dock::resize(Slot::RightTop, 3000.);
        store::dock::set_viewport_width(900.);
        let shrunk = item("window.resize_right");
        assert!(!shrunk.disabled && shrunk.run.is_some());
        assert!(item("window.resize_left").disabled);
        (shrunk.run.as_ref().unwrap())();
        assert_eq!(store::dock::size(Slot::RightTop), Some(220.));

        project.set_mode(Mode::Dock);
        store::dock::set_viewport_width(600.);
        for key in ["window.resize_left", "window.resize_right"] {
            let narrow = item(key);
            assert!(narrow.disabled && narrow.run.is_none(), "{key}");
            assert_eq!(
                narrow.detail.as_deref(),
                Some("Not enough space to resize in this direction"),
                "{key}"
            );
        }
        text("Resize tool window menu")
    }

    #[test]
    fn active_tool_window_menu_resizes_docked_edges_with_bounds_and_modes() -> Result<(), String> {
        let config = EngineConfig::new(nsh_testing::windowed_root::<ResizeToolWindowMenu>());
        Headless::start(config)
            .expect("resize tool window menu")
            .wait_for("Resize tool window menu")
    }

    #[component]
    fn EditorStretchMenu() -> impl IntoElement {
        crate::projects::test_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        crate::plugins::initialize();
        store::seed_plugin_editor();
        crate::workbench::apply_keymap(Default::default());

        let stretch_menu = || {
            menus(false)()
                .into_iter()
                .find(|item| item.key == Some("menu.window"))
                .unwrap()
                .children
                .into_iter()
                .find(|item| item.key == Some("settings.editor_tabs"))
                .unwrap()
                .children
                .into_iter()
                .find(|item| item.key == Some("editor.stretch"))
                .unwrap()
        };
        let item = |key: &'static str| {
            stretch_menu()
                .children
                .into_iter()
                .find(|item| item.key == Some(key))
                .unwrap()
        };
        let disabled = "Open an adjacent split editor in this direction first";
        let no_space = "Not enough space to stretch in this direction";
        let keys = [
            "editor.stretch_left",
            "editor.stretch_right",
            "editor.stretch_top",
            "editor.stretch_bottom",
        ];

        let idle = stretch_menu();
        assert_eq!(idle.label, "Stretch Editor");
        assert_eq!(
            idle.children
                .iter()
                .map(|item| item.label.as_str())
                .collect::<Vec<_>>(),
            ["Left", "Right", "Top", "Bottom"]
        );
        for key in keys {
            let entry = item(key);
            assert!(entry.disabled && entry.run.is_none(), "{key}");
            assert_eq!(entry.detail.as_deref(), Some(disabled), "{key}");
        }

        store::split_tab(0, store::SplitDirection::Right);
        let left = item("editor.stretch_left");
        let right = item("editor.stretch_right");
        assert!(!left.disabled && left.run.is_some() && left.detail.is_none());
        assert!(!right.disabled && right.run.is_some() && right.detail.is_none());
        assert_eq!(
            left.shortcut.as_deref(),
            crate::workbench::shortcut("editor.stretch_left").as_deref()
        );
        for key in ["editor.stretch_top", "editor.stretch_bottom"] {
            let entry = item(key);
            assert!(entry.disabled && entry.run.is_none(), "{key}");
            assert_eq!(entry.detail.as_deref(), Some(disabled), "{key}");
        }

        let before = store::split_weight(&[], 0, 0.5);
        (left.run.as_ref().unwrap())();
        let left_weight = store::split_weight(&[], 0, 0.5);
        assert!(left_weight < before);
        (right.run.as_ref().unwrap())();
        let right_weight = store::split_weight(&[], 0, 0.5);
        assert!(right_weight > left_weight);

        // Changing the splitter orientation refreshes the enabled directions.
        store::rotate_root_split_for_test();
        for key in ["editor.stretch_left", "editor.stretch_right"] {
            let entry = item(key);
            assert!(entry.disabled && entry.run.is_none(), "{key}");
            assert_eq!(entry.detail.as_deref(), Some(disabled), "{key}");
        }
        for key in ["editor.stretch_top", "editor.stretch_bottom"] {
            let entry = item(key);
            assert!(!entry.disabled && entry.run.is_some(), "{key}");
            assert!(entry.detail.is_none(), "{key}");
        }
        store::rotate_root_split_for_test();

        let mut steps = 0;
        loop {
            let entry = item("editor.stretch_left");
            let Some(run) = entry.run.as_ref() else {
                assert_eq!(entry.detail.as_deref(), Some(no_space));
                break;
            };
            run();
            steps += 1;
            assert!(steps < 20);
        }
        let clamped = store::split_weight(&[], 0, 0.5);
        assert!(clamped >= store::EDITOR_PANE_MIN / (800.0 - 1.0) - 1e-3);

        store::close_split();
        for key in keys {
            let entry = item(key);
            assert!(entry.disabled && entry.run.is_none(), "{key}");
            assert_eq!(entry.detail.as_deref(), Some(disabled), "{key}");
        }

        store::split_tab(0, store::SplitDirection::Down);
        for key in keys {
            let entry = item(key);
            let enabled = matches!(key, "editor.stretch_top" | "editor.stretch_bottom");
            assert_eq!(!entry.disabled, enabled, "{key}");
        }
        let before = store::split_weight(&[], 0, 0.5);
        (item("editor.stretch_top").run.as_ref().unwrap())();
        let top_weight = store::split_weight(&[], 0, 0.5);
        assert!(top_weight < before);
        (item("editor.stretch_bottom").run.as_ref().unwrap())();
        assert!(store::split_weight(&[], 0, 0.5) > top_weight);

        // A nested split exposes both axes of adjacent splitters.
        store::split_tab(0, store::SplitDirection::Right);
        for key in keys {
            let entry = item(key);
            assert!(!entry.disabled && entry.run.is_some(), "{key}");
        }
        text("Editor stretch menu")
    }

    #[test]
    fn editor_stretch_menu_tracks_layout_availability_and_clamps() -> Result<(), String> {
        let config = EngineConfig::new(nsh_testing::windowed_root::<EditorStretchMenu>());
        Headless::start(config)
            .expect("editor stretch menu")
            .wait_for("Editor stretch menu")
    }

    #[component]
    fn EditorStretchShortcutUi() -> impl IntoElement {
        use store::dock::{Mode, Slot, Tool};
        crate::projects::test_scope();
        crate::projects::test_focus_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        crate::plugins::initialize();
        store::seed_plugin_editor();
        crate::workbench::apply_keymap(Default::default());
        crate::workbench::bind(false);
        store::split_tab(0, store::SplitDirection::Right);
        store::set_split_extent(&[], 800.);
        view()
            .size_full()
            .flex_col()
            .child(
                text(move || {
                    let state = store::stretch_state();
                    format!(
                        "weight={:.3} panel={} active={} l={} r={} t={} b={}",
                        store::split_weight(&[], 0, 0.5),
                        store::dock::size(Slot::RightTop).is_some(),
                        store::dock::active_tool().is_some(),
                        state.left.enabled(),
                        state.right.enabled(),
                        state.top.enabled(),
                        state.bottom.enabled(),
                    )
                })
                .test_id("stretch-shortcut-state"),
            )
            .child(
                crate::controls::secondary_button("Focus Panel", || {
                    let previewer = Tool::Right(store::RightPanelTab::Previewer);
                    previewer.set_mode(Mode::Dock);
                    store::dock::set_viewport_width(1080.);
                    store::dock::set_viewport_height(660.);
                })
                .test_id("stretch-focus-panel"),
            )
            .child(
                crate::controls::secondary_button("Rotate", store::rotate_root_split_for_test)
                    .test_id("stretch-rotate"),
            )
            .child(expanded_menu())
    }

    #[test]
    fn editor_stretch_shortcuts_resize_editor_then_tool_window_and_refresh_rotation()
    -> Result<(), String> {
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<EditorStretchShortcutUi>());
        config.environment.os = Os::MacOs;
        config.environment.idiom = nsh_core::platform::Idiom::Desktop;
        config.viewport = nsh_engine::Size::new(px(1160.), px(740.));
        let mut app = Headless::start(config).expect("editor stretch shortcut ui");
        app.wait_for("weight=0.500 panel=false active=false l=true r=true t=false b=false")?;
        app.press_key("ctrl+alt+left")?;
        app.wait_for("weight=0.440 panel=false active=false l=true r=true t=false b=false")?;

        app.press("id:stretch-focus-panel")?;
        app.wait_for("weight=0.440 panel=false active=true l=true r=true t=false b=false")?;
        app.press_key("ctrl+alt+left")?;
        app.wait_for("weight=0.440 panel=true active=true l=true r=true t=false b=false")?;

        app.press("id:stretch-rotate")?;
        app.wait_for("weight=0.440 panel=true active=true l=false r=false t=true b=true")?;
        Ok(())
    }

    #[component]
    fn MaximizeToolWindowMenu() -> impl IntoElement {
        use store::dock::{DockEdge, Mode, Slot, Tool};
        crate::projects::test_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        crate::plugins::initialize();
        store::seed_plugin_editor();

        let maximize_item = || {
            menus(false)()
                .into_iter()
                .find(|item| item.key == Some("menu.window"))
                .unwrap()
                .children
                .into_iter()
                .find(|item| item.key == Some("window.active_tool"))
                .unwrap()
                .children
                .into_iter()
                .find(|item| item.key == Some("window.maximize_tool"))
                .unwrap()
        };

        let idle = maximize_item();
        assert_eq!(idle.label, "Maximize Tool Window");
        assert!(idle.disabled && idle.run.is_none());
        assert_eq!(
            idle.detail.as_deref(),
            Some("Requires an active tool window")
        );

        let project = Tool::Left(store::LeftToolTab::Project);
        project.move_to(Slot::LeftTop);
        let left_item = maximize_item();
        assert!(!left_item.disabled && left_item.run.is_some());
        (left_item.run.as_ref().unwrap())();
        assert_eq!(store::dock::maximized_edge(), Some(DockEdge::Left));
        let left_restore = maximize_item();
        assert_eq!(left_restore.label, "Restore Tool Window");
        (left_restore.run.as_ref().unwrap())();
        assert_eq!(store::dock::maximized_edge(), None);

        let previewer = Tool::Right(store::RightPanelTab::Previewer);
        previewer.move_to(Slot::RightTop);
        let right_item = maximize_item();
        (right_item.run.as_ref().unwrap())();
        assert_eq!(store::dock::maximized_edge(), Some(DockEdge::Right));

        previewer.set_mode(Mode::Float);
        assert_eq!(store::dock::maximized_edge(), None);
        let floating = maximize_item();
        assert!(floating.disabled && floating.run.is_none());
        assert_eq!(
            floating.detail.as_deref(),
            Some("Dock the tool window to maximize it")
        );

        previewer.set_mode(Mode::Window);
        let windowed = maximize_item();
        assert!(windowed.disabled && windowed.run.is_none());
        assert_eq!(
            windowed.detail.as_deref(),
            Some("Dock the tool window to maximize it")
        );

        text("Maximize tool window menu ok")
    }

    #[test]
    fn active_tool_window_menu_tracks_maximize_across_edges_and_detached_modes()
    -> Result<(), String> {
        let config = EngineConfig::new(nsh_testing::windowed_root::<MaximizeToolWindowMenu>());
        Headless::start(config)
            .expect("maximize tool window menu")
            .wait_for("Maximize tool window menu ok")
    }

    #[cfg(feature = "terminal")]
    #[component]
    fn SelectTabsMenuUi() -> impl IntoElement {
        use store::dock::{Mode, Tool};
        crate::projects::test_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        crate::plugins::initialize();
        store::seed_plugin_editor();
        store::terminal::reset();
        store::terminal::new_session();
        store::terminal::new_session();
        Tool::Bottom(store::BottomTab::Terminal).set_mode(Mode::Dock);
        view()
            .size_full()
            .flex_col()
            .child(
                text(move || {
                    format!(
                        "tabs={} active={:?} editor={:?}",
                        store::terminal::tabs().len(),
                        store::terminal::active(),
                        store::open_tabs()
                    )
                })
                .test_id("select-tabs-ui-state"),
            )
            .child(expanded_menu())
    }

    #[cfg(feature = "terminal")]
    #[test]
    fn window_menu_selects_tool_tabs_and_escape_cancels_without_changing_selection()
    -> Result<(), String> {
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<SelectTabsMenuUi>());
        config.environment.os = Os::MacOs;
        config.environment.idiom = nsh_core::platform::Idiom::Desktop;
        config.viewport = nsh_engine::Size::new(px(1000.), px(700.));
        let mut app = Headless::start(config).expect("select tabs menu ui");
        app.wait_for("tabs=2 active=Some(2) editor=[0, 1]")?;
        app.press("Window")?;
        app.press("Active Tool Window")?;
        app.wait_for("Select Next Tab")?;
        app.wait_for("Select Previous Tab")?;
        app.press("Select Next Tab")?;
        app.wait_for("tabs=2 active=Some(1) editor=[0, 1]")?;

        app.press("Window")?;
        app.press("Active Tool Window")?;
        app.press_key("escape")?;
        app.press_key("escape")?;
        app.wait_for_gone("Select Next Tab", std::time::Duration::from_secs(1))?;
        app.wait_for("tabs=2 active=Some(1) editor=[0, 1]")?;
        Ok(())
    }

    #[component]
    fn ResizeMenuUi() -> impl IntoElement {
        crate::projects::test_scope();
        crate::projects::test_focus_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        crate::plugins::initialize();
        store::seed_plugin_editor();
        crate::workbench::apply_keymap(Default::default());
        crate::workbench::bind(false);
        view()
            .size_full()
            .flex_col()
            .child(
                text(move || {
                    format!(
                        "resize-width={:?}",
                        store::dock::size(store::dock::Slot::RightTop)
                    )
                })
                .test_id("resize-menu-state"),
            )
            .child(expanded_menu())
            .child(crate::workspace::workspace_shell())
    }

    #[test]
    fn window_menu_resizes_tool_window_and_escape_closes_submenu_without_change()
    -> Result<(), String> {
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<ResizeMenuUi>());
        config.environment.os = Os::MacOs;
        config.environment.idiom = nsh_core::platform::Idiom::Desktop;
        config.viewport = nsh_engine::Size::new(px(1160.), px(740.));
        let mut app = Headless::start(config).expect("resize menu ui");
        app.wait_for("id:stripe.more")?;
        app.wait_for("text:/resize-width=None/")?;
        app.press("Previewer")?;
        app.wait_for("id:preview.refresh")?;
        let width = |app: &Headless| -> Result<f32, String> {
            Ok(app
                .screen()
                .layout("id:workspace-right")?
                .ok_or("missing workspace-right")?
                .bounds
                .size
                .width
                .0)
        };
        let before = width(&app)?;

        app.press("Window")?;
        app.wait_for("Active Tool Window")?;
        app.press("Active Tool Window")?;
        app.wait_for("Resize")?;
        let trigger = "role:menuitem[Resize]";
        assert_eq!(
            app.screen().accessibility_state(trigger)?.expanded,
            Some(false)
        );
        assert!(app.screen().accessibility_state(trigger)?.has_popup);
        app.press("Resize")?;
        app.wait_for("Stretch to Left")?;
        assert_eq!(
            app.screen().accessibility_state(trigger)?.expanded,
            Some(true)
        );
        app.press("Stretch to Left")?;
        app.wait_for("text:/resize-width=Some/")?;
        let grown = width(&app)?;
        assert!(grown > before, "before {before}, grown {grown}");

        app.press("Window")?;
        app.press("Active Tool Window")?;
        app.wait_for("Resize")?;
        app.press("Resize")?;
        app.wait_for("Stretch to Left")?;
        app.press_key("escape")?;
        app.press_key("escape")?;
        app.press_key("escape")?;
        app.wait_for_gone("Stretch to Left", std::time::Duration::from_secs(1))?;
        assert_eq!(width(&app)?, grown);
        Ok(())
    }

    #[component]
    fn ViewDebuggingMenuUi() -> impl IntoElement {
        crate::projects::test_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        crate::plugins::initialize();
        store::seed_plugin_editor();
        crate::workbench::apply_keymap(open_deveco_core::KeymapSettings::default());
        view().size_full().flex_col().child(expanded_menu())
    }

    #[test]
    fn view_debugging_nested_menu_is_keyboard_dismissible_and_explains_disabled_state()
    -> Result<(), String> {
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<ViewDebuggingMenuUi>());
        config.viewport = nsh_engine::Size::new(px(1000.), px(700.));
        let mut app = Headless::start(config).unwrap();
        app.wait_for("Tools")?;
        app.press("Tools")?;
        app.press("View Debugging")?;
        app.wait_for("Show View Updates")?;
        app.wait_for("Color Cache Rendered")?;
        app.wait_for("Overdraw")?;
        app.wait_for("Select an online HarmonyOS device to toggle Overdraw.")?;
        app.wait_for("Select an online HarmonyOS device to toggle Color Cache Rendered.")?;
        app.wait_for("Select an online HarmonyOS device to toggle Show View Updates.")?;
        app.press_key("escape")?;
        app.press_key("escape")?;
        app.wait_for_gone("Overdraw", std::time::Duration::from_secs(1))?;
        app.wait_for_gone("Color Cache Rendered", std::time::Duration::from_secs(1))?;
        Ok(())
    }

    #[component]
    fn ViewDebuggingMenu() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        crate::plugins::initialize();
        store::seed_plugin_editor();
        let tools = menus(false)()
            .into_iter()
            .find(|item| item.key == Some("menu.tools"))
            .unwrap();
        let debugging = tools
            .children
            .iter()
            .find(|item| item.key == Some("view_debugging.title"))
            .unwrap();
        assert_eq!(debugging.label, "View Debugging");
        assert!(!debugging.disabled);
        let boundary = &debugging.children[0];
        assert_eq!(boundary.label, "Show View Boundary");
        assert!(boundary.disabled);
        assert!(boundary.run.is_none());
        assert_eq!(
            boundary.detail.as_deref(),
            Some("Select an online HarmonyOS device to toggle Show View Boundary.")
        );
        let updates = &debugging.children[1];
        assert_eq!(updates.label, "Show View Updates");
        assert!(updates.disabled);
        assert!(updates.run.is_none());
        assert_eq!(
            updates.detail.as_deref(),
            Some("Select an online HarmonyOS device to toggle Show View Updates.")
        );
        let color_cache = &debugging.children[2];
        assert_eq!(color_cache.label, "Color Cache Rendered");
        assert!(color_cache.disabled);
        assert!(color_cache.run.is_none());
        assert_eq!(
            color_cache.detail.as_deref(),
            Some("Select an online HarmonyOS device to toggle Color Cache Rendered.")
        );
        let overdraw = &debugging.children[3];
        assert_eq!(overdraw.label, "Overdraw");
        assert!(overdraw.disabled);
        assert!(overdraw.run.is_none());
        assert_eq!(
            overdraw.detail.as_deref(),
            Some("Select an online HarmonyOS device to toggle Overdraw.")
        );
        let helper = tools
            .children
            .iter()
            .find(|item| item.label == "ObfuscationHelper")
            .unwrap();
        assert_eq!(helper.label, "ObfuscationHelper");
        assert!(!helper.disabled);
        assert!(helper.run.is_some());
        text("View debugging menu")
    }

    #[test]
    fn tools_menu_exposes_disabled_view_debugging_without_a_target() -> Result<(), String> {
        let config = EngineConfig::new(nsh_testing::windowed_root::<ViewDebuggingMenu>());
        Headless::start(config)
            .expect("view debugging menu")
            .wait_for("View debugging menu")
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

    const SURVEY_URL: &str = "https://survey.example.test/help";

    #[component]
    fn SurveyMenu() -> impl IntoElement {
        crate::projects::test_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        crate::plugins::initialize();
        store::seed_plugin_editor();
        store::quick_preference(|prefs| {
            prefs.maintenance.satisfaction_survey_url = Some(SURVEY_URL.into());
        });
        let items = menus(false)();
        let help = items
            .iter()
            .find(|item| item.key == Some("menu.help"))
            .unwrap();
        let survey = help
            .children
            .iter()
            .find(|item| item.label == "Satisfaction Survey")
            .unwrap();
        assert_eq!(survey.label, "Satisfaction Survey");
        assert!(!survey.disabled && survey.detail.is_none());
        assert!(survey.run.is_some());
        assert!(
            help.children
                .iter()
                .any(|item| item.label == "Report a Problem…" && item.run.is_some())
        );
        let run_from_menu = || {
            let items = menus(false)();
            let help = items
                .iter()
                .find(|item| item.key == Some("menu.help"))
                .expect("Help menu");
            let survey = help
                .children
                .iter()
                .find(|item| item.label == "Satisfaction Survey")
                .expect("Survey menu item");
            (survey.run.as_ref().expect("survey menu action"))();
        };
        view()
            .size_full()
            .child(text("Survey menu"))
            .child(
                crate::controls::secondary_button("Open Help survey", run_from_menu)
                    .test_id("survey.menu.run"),
            )
            .child(crate::maintenance::survey_window())
    }

    #[test]
    fn help_survey_menu_confirms_before_opening_the_controlled_url() -> Result<(), String> {
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<SurveyMenu>());
        config.environment.os = Os::MacOs;
        config.viewport = nsh_engine::Size::new(px(1160.), px(740.));
        let mut app = Headless::start(config).expect("survey menu");
        app.wait_for("id:survey.menu.run")?;
        app.press("id:survey.menu.run")?;
        app.wait_for("id:survey.confirm")?;
        app.wait_for("text:/survey.example.test/")?;
        assert!(app.screen().opened_urls().is_empty());
        app.press("Cancel")?;
        app.wait_for_gone("id:survey.confirm", std::time::Duration::from_secs(1))?;
        assert!(app.screen().opened_urls().is_empty());
        Ok(())
    }
    #[component]
    fn PresentationModeMenu() -> impl IntoElement {
        crate::projects::test_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        crate::plugins::initialize();
        store::seed_plugin_editor();
        crate::workbench::apply_keymap(Default::default());
        let bar = menus(false);
        let item = || {
            let items = bar();
            let view = items
                .into_iter()
                .find(|item| item.key == Some("menu.view"))
                .expect("View menu");
            let appearance = view
                .children
                .into_iter()
                .find(|item| item.key == Some("menu.appearance"))
                .expect("Appearance submenu");
            appearance
                .children
                .into_iter()
                .find(|item| {
                    matches!(
                        item.label.as_str(),
                        "Enter Presentation Mode" | "Exit Presentation Mode"
                    )
                })
                .expect("Presentation Mode menu item")
        };
        let enter = item();
        assert_eq!(enter.label, "Enter Presentation Mode");
        assert_eq!(enter.shortcut.as_deref(), Some("mod+alt+shift+p"));
        assert!(enter.run.is_some());
        (enter.run.as_ref().expect("presentation action"))();
        assert!(store::presentation_mode_active());
        let exit = item();
        assert_eq!(exit.label, "Exit Presentation Mode");
        assert_eq!(exit.shortcut.as_deref(), Some("mod+alt+shift+p"));
        (exit.run.as_ref().expect("presentation action"))();
        assert!(!store::presentation_mode_active());
        assert_eq!(item().label, "Enter Presentation Mode");
        text("Presentation mode menu")
    }

    #[test]
    fn presentation_mode_menu_switches_enter_and_exit_labels() -> Result<(), String> {
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<PresentationModeMenu>());
        config.environment.os = Os::MacOs;
        config.environment.idiom = nsh_core::platform::Idiom::Desktop;
        config.viewport = nsh_engine::Size::new(px(1160.), px(740.));
        let mut app = Headless::start(config).expect("presentation menu");
        app.wait_for("Presentation mode menu")
    }

    #[derive(Default)]
    struct MenuUpdateService {
        calls: std::sync::atomic::AtomicUsize,
    }

    impl open_deveco_core::AppMaintenanceService for MenuUpdateService {
        fn check_update(
            &self,
            _: open_deveco_core::UpdateChannel,
            _: &str,
        ) -> open_deveco_core::CoreResult<Option<open_deveco_core::AppUpdateInfo>> {
            self.calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Ok(None)
        }

        fn export_bundle(
            &self,
            _: &[(String, String)],
        ) -> open_deveco_core::CoreResult<open_deveco_core::DiagnosticBundle> {
            Err(open_deveco_core::CoreError::NotImplemented(
                "diagnostic bundle",
            ))
        }

        fn take_crash_report(&self) -> Option<std::path::PathBuf> {
            None
        }

        fn memory_bytes(&self) -> Option<u64> {
            None
        }
    }

    fn verify_update_menus(expected_supported: bool) {
        let label = tr_string("maintenance.check")();
        let unavailable = tr_string("maintenance.check_unavailable")();
        let native = menus(true)();
        let custom = menus(false)();

        let app_check = native[0]
            .children
            .iter()
            .find(|item| item.label == label)
            .expect("macOS application Check for Updates item");
        let help_native = native
            .iter()
            .find(|item| item.key == Some("menu.help"))
            .unwrap()
            .children
            .iter()
            .find(|item| item.label == label)
            .expect("native Help Check for Updates item");
        let help_custom = custom
            .iter()
            .find(|item| item.key == Some("menu.help"))
            .unwrap()
            .children
            .iter()
            .find(|item| item.label == label)
            .expect("custom Help Check for Updates item");

        for item in [app_check, help_native, help_custom] {
            assert_eq!(item.disabled, !expected_supported);
            assert_eq!(item.run.is_some(), expected_supported);
            assert_eq!(
                item.detail.as_deref(),
                (!expected_supported).then_some(unavailable.as_str())
            );
        }
        assert_eq!(
            (crate::workbench::action("maintenance.check").enabled)(),
            expected_supported
        );
    }

    #[component]
    fn UpdateMenuAbsentHarness() -> impl IntoElement {
        crate::projects::test_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::LanguageOption::En);
        crate::plugins::initialize();
        store::seed_plugin_editor();
        verify_update_menus(false);
        text("Update menus absent verified")
    }

    #[component]
    fn UpdateMenuPresentHarness() -> impl IntoElement {
        crate::projects::test_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::LanguageOption::En);
        crate::plugins::initialize();
        store::seed_plugin_editor();
        verify_update_menus(true);
        let run_help_check = || {
            let items = menus(false)();
            let help = items
                .iter()
                .find(|item| item.key == Some("menu.help"))
                .expect("Help menu");
            let check = help
                .children
                .iter()
                .find(|item| item.label == tr_string("maintenance.check")())
                .expect("Check for Updates item");
            (check.run.as_ref().expect("enabled check action"))();
        };
        view()
            .size_full()
            .child(text("Update menus present verified"))
            .child(
                crate::controls::secondary_button("Run Help Check", run_help_check)
                    .test_id("menu.check.run"),
            )
            .child(crate::maintenance::notice_window())
    }

    #[test]
    fn help_and_app_update_menus_gate_on_maintenance_service_availability() -> Result<(), String> {
        let _lock = crate::maintenance::SERVICE_TEST_LOCK
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        {
            let _service = crate::maintenance::set_test_service(None);
            let mut config =
                EngineConfig::new(nsh_testing::windowed_root::<UpdateMenuAbsentHarness>());
            config.environment.os = Os::MacOs;
            Headless::start(config)
                .expect("update menu absent")
                .wait_for("Update menus absent verified")?;
        }
        {
            let service = std::sync::Arc::new(MenuUpdateService::default());
            let _service = crate::maintenance::set_test_service(Some(service.clone()));
            let mut config =
                EngineConfig::new(nsh_testing::windowed_root::<UpdateMenuPresentHarness>());
            config.environment.os = Os::MacOs;
            config.viewport = nsh_engine::Size::new(px(1060.), px(720.));
            let mut app = Headless::start(config).expect("update menu present");
            app.wait_for("id:menu.check.run")?;
            app.press("id:menu.check.run")?;
            app.wait_for("Open-DevEco is up to date.")?;
            assert_eq!(service.calls.load(std::sync::atomic::Ordering::SeqCst), 1);
            app.press("OK")?;
            app.wait_for_gone(
                "Open-DevEco is up to date.",
                std::time::Duration::from_secs(1),
            )?;
        }
        Ok(())
    }

    struct MenuExportService {
        temp_dir: std::path::PathBuf,
        calls: std::sync::atomic::AtomicUsize,
    }

    impl open_deveco_core::AppMaintenanceService for MenuExportService {
        fn check_update(
            &self,
            _: open_deveco_core::UpdateChannel,
            _: &str,
        ) -> open_deveco_core::CoreResult<Option<open_deveco_core::AppUpdateInfo>> {
            Ok(None)
        }

        fn export_bundle(
            &self,
            _: &[(String, String)],
        ) -> open_deveco_core::CoreResult<open_deveco_core::DiagnosticBundle> {
            let n = self.calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            let staged = self.temp_dir.join(format!("menu-export-{n}.zip"));
            std::fs::write(&staged, b"PK-menu-export")
                .map_err(|e| open_deveco_core::CoreError::Internal(e.to_string()))?;
            Ok(open_deveco_core::DiagnosticBundle {
                path: staged,
                files: 1,
                bytes: 14,
            })
        }

        fn take_crash_report(&self) -> Option<std::path::PathBuf> {
            None
        }

        fn memory_bytes(&self) -> Option<u64> {
            None
        }
    }

    fn verify_export_menus(expected_supported: bool) {
        let label = tr_string("maintenance.export")();
        let unavailable = tr_string("maintenance.export_unavailable")();
        let native = menus(true)();
        let custom = menus(false)();

        let help_native = native
            .iter()
            .find(|item| item.key == Some("menu.help"))
            .unwrap()
            .children
            .iter()
            .find(|item| item.label == label)
            .expect("native Help Collect Logs and Diagnostic Data item");
        let help_custom = custom
            .iter()
            .find(|item| item.key == Some("menu.help"))
            .unwrap()
            .children
            .iter()
            .find(|item| item.label == label)
            .expect("custom Help Collect Logs and Diagnostic Data item");

        for item in [help_native, help_custom] {
            assert_eq!(item.disabled, !expected_supported);
            assert_eq!(item.run.is_some(), expected_supported);
            let expected_detail = if expected_supported {
                None
            } else {
                Some(unavailable.as_str())
            };
            assert_eq!(item.detail.as_deref(), expected_detail);
        }
        assert_eq!(
            (crate::workbench::action("maintenance.export").enabled)(),
            expected_supported
        );
    }

    #[component]
    fn ExportMenuAbsentHarness() -> impl IntoElement {
        crate::projects::test_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::LanguageOption::En);
        crate::plugins::initialize();
        store::seed_plugin_editor();
        verify_export_menus(false);
        text("Export menus absent verified")
    }

    #[component]
    fn ExportMenuPresentHarness() -> impl IntoElement {
        crate::projects::test_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::LanguageOption::En);
        crate::plugins::initialize();
        store::seed_plugin_editor();
        verify_export_menus(true);
        let run_help_export = || {
            let items = menus(false)();
            let help = items
                .iter()
                .find(|item| item.key == Some("menu.help"))
                .expect("Help menu");
            let export = help
                .children
                .iter()
                .find(|item| item.label == tr_string("maintenance.export")())
                .expect("Collect Logs and Diagnostic Data item");
            (export.run.as_ref().expect("enabled export action"))();
        };
        view()
            .size_full()
            .flex_col()
            .child(text(|| format!("status={}", store::status_message())))
            .child(
                crate::controls::secondary_button("Run Help Export", run_help_export)
                    .test_id("menu.export.run"),
            )
            .child(crate::maintenance::notice_window())
    }

    #[test]
    fn help_export_diagnostics_menu_gates_on_maintenance_service_availability() -> Result<(), String>
    {
        let _lock = crate::maintenance::SERVICE_TEST_LOCK
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        {
            let _service = crate::maintenance::set_test_service(None);
            let mut config =
                EngineConfig::new(nsh_testing::windowed_root::<ExportMenuAbsentHarness>());
            config.environment.os = Os::MacOs;
            Headless::start(config)
                .expect("export menu absent")
                .wait_for("Export menus absent verified")?;
        }
        let temp = tempfile::tempdir().map_err(|error| error.to_string())?;
        {
            let service = std::sync::Arc::new(MenuExportService {
                temp_dir: temp.path().to_path_buf(),
                calls: std::sync::atomic::AtomicUsize::new(0),
            });
            let _service = crate::maintenance::set_test_service(Some(service.clone()));
            let mut config =
                EngineConfig::new(nsh_testing::windowed_root::<ExportMenuPresentHarness>());
            config.environment.os = Os::MacOs;
            config.viewport = nsh_engine::Size::new(px(1060.), px(720.));
            let mut app = Headless::start(config).expect("export menu present");
            app.wait_for("id:menu.export.run")?;
            app.wait_for("status=Ready")?;

            // Cancel Save dialog -> zero service calls and no success notification.
            app.on_pick_save_path(None)?;
            app.press("id:menu.export.run")?;
            app.wait_for("status=Ready")?;
            assert_eq!(app.screen().file_requests().len(), 1);
            assert_eq!(service.calls.load(std::sync::atomic::Ordering::SeqCst), 0);

            // Confirm Save dialog -> exports bundle cleanly and updates status.
            let target = temp.path().join("help-export.zip");
            app.on_pick_save_path(Some(target.clone()))?;
            app.press("id:menu.export.run")?;
            let expected_status = format!(
                "status=Collect Logs and Diagnostic Data  {}",
                target.display()
            );
            app.wait_for(&expected_status)?;
            assert_eq!(service.calls.load(std::sync::atomic::Ordering::SeqCst), 1);
            assert!(target.exists());
        }
        Ok(())
    }

    #[component]
    fn ToolWindowsMenuHarness() -> impl IntoElement {
        crate::projects::test_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        crate::plugins::initialize();
        store::seed_plugin_editor();
        crate::workbench::apply_keymap(open_deveco_core::KeymapSettings::default());
        view()
            .size_full()
            .flex_col()
            .child(expanded_menu())
            .child(text(|| {
                let native_items = menus(true)();
                let custom_items = menus(false)();
                let extract = |items: &[Item]| -> String {
                    let view_group = items.iter().find(|g| g.key == Some("menu.view")).unwrap();
                    let tool_windows = view_group
                        .children
                        .iter()
                        .find(|g| g.key == Some("menu.tool_windows"))
                        .unwrap();
                    let search = tool_windows
                        .children
                        .iter()
                        .find(|i| i.label == "Search")
                        .unwrap();
                    search.shortcut.clone().unwrap_or_else(|| "none".to_owned())
                };
                format!("Menu:{}:{}", extract(&native_items), extract(&custom_items))
            }))
            .child(crate::controls::secondary_button("Override Find", || {
                let mut prefs = open_deveco_core::KeymapSettings::default();
                prefs
                    .overrides
                    .entry(prefs.preset)
                    .or_default()
                    .insert("tabs.search".into(), "ctrl+alt+9".into());
                crate::workbench::apply_keymap(prefs);
            }))
            .child(crate::controls::secondary_button("Clear Find", || {
                let mut prefs = open_deveco_core::KeymapSettings::default();
                prefs
                    .overrides
                    .entry(prefs.preset)
                    .or_default()
                    .insert("tabs.search".into(), String::new());
                crate::workbench::apply_keymap(prefs);
            }))
            .child(crate::controls::secondary_button("Reset Keymap", || {
                crate::workbench::apply_keymap(open_deveco_core::KeymapSettings::default());
            }))
    }

    #[test]
    fn view_tool_windows_search_shortcut_syncs_with_keymap_overrides_across_platforms()
    -> Result<(), String> {
        for (os, default_label, override_label) in [
            (Os::MacOs, "⌘3", "⌃⌥9"),
            (Os::Windows, "Ctrl+3", "Ctrl+Alt+9"),
            (Os::Linux, "Ctrl+3", "Ctrl+Alt+9"),
        ] {
            let mut config =
                EngineConfig::new(nsh_testing::windowed_root::<ToolWindowsMenuHarness>());
            config.environment.os = os;
            config.viewport = nsh_engine::Size::new(px(1160.), px(720.));
            let mut ui = Headless::start(config).expect("tool windows menu harness");

            let timeout = std::time::Duration::from_secs(1);
            ui.wait_for("Menu:mod+3:mod+3")?;
            ui.press("View")?;
            ui.wait_for("Tool Windows")?;
            ui.press("Tool Windows")?;
            ui.wait_for("Search")?;
            ui.wait_for(default_label)?;
            ui.press_key("escape")?;
            ui.press_key("escape")?;
            ui.wait_for_gone("Search", timeout)?;

            ui.press("Override Find")?;
            ui.wait_for("Menu:ctrl+alt+9:ctrl+alt+9")?;
            ui.press("View")?;
            ui.wait_for("Tool Windows")?;
            ui.press("Tool Windows")?;
            ui.wait_for(override_label)?;
            ui.press_key("escape")?;
            ui.press_key("escape")?;
            ui.wait_for_gone("Search", timeout)?;

            ui.press("Clear Find")?;
            ui.wait_for("Menu:none:none")?;

            ui.press("Reset Keymap")?;
            ui.wait_for("Menu:mod+3:mod+3")?;
        }
        Ok(())
    }

    #[component]
    fn ViewToolWindowsOhpmHarness() -> impl IntoElement {
        use crate::i18n::LanguageOption;
        crate::projects::test_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::LanguageOption::En);
        crate::plugins::initialize();
        store::seed_plugin_editor();
        view()
            .size_full()
            .flex_col()
            .child(
                view()
                    .flex_row()
                    .gap_1()
                    .child(crate::controls::secondary_button("Lang En", || {
                        store::set_ui_language(LanguageOption::En);
                    }))
                    .child(crate::controls::secondary_button("Lang ZhCn", || {
                        store::set_ui_language(LanguageOption::ZhCn);
                    }))
                    .child(crate::controls::secondary_button("Lang ZhTw", || {
                        store::set_ui_language(LanguageOption::ZhTw);
                    }))
                    .child(crate::controls::secondary_button("Lang Ru", || {
                        store::set_ui_language(LanguageOption::Ru);
                    })),
            )
            .child(text(|| {
                let items = menus(false)();
                let view_group = items.iter().find(|g| g.key == Some("menu.view")).unwrap();
                let tool_windows = view_group
                    .children
                    .iter()
                    .find(|g| g.key == Some("menu.tool_windows"))
                    .unwrap();
                let expected = nsh_core::t!("tabs.ohpm_index");
                let count = tool_windows
                    .children
                    .iter()
                    .filter(|item| item.label == expected || item.label == "Ohpm Index")
                    .count();
                format!("OHPM:{expected}:{count}")
            }))
            .child(text(|| format!("Active:{:?}", store::active_left_tab())))
            .child(crate::controls::secondary_button(
                "Open OHPM Tool Window",
                || {
                    let items = menus(false)();
                    let view_group = items.iter().find(|g| g.key == Some("menu.view")).unwrap();
                    let tool_windows = view_group
                        .children
                        .iter()
                        .find(|g| g.key == Some("menu.tool_windows"))
                        .unwrap();
                    let ohpm = tool_windows
                        .children
                        .iter()
                        .find(|item| item.label == nsh_core::t!("tabs.ohpm_index"))
                        .expect("single OHPM Index entry in View -> Tool Windows");
                    (ohpm.run.as_ref().expect("ohpm tool window action"))();
                },
            ))
    }

    #[test]
    fn view_tool_windows_has_single_consistent_ohpm_index_entry_across_locales()
    -> Result<(), String> {
        let mut config =
            EngineConfig::new(nsh_testing::windowed_root::<ViewToolWindowsOhpmHarness>());
        config.environment.os = Os::MacOs;
        config.viewport = nsh_engine::Size::new(px(1160.), px(720.));
        let mut ui = Headless::start(config).expect("view tool windows ohpm harness");
        ui.wait_for("Lang En")?;

        for (button, expected) in [
            ("Lang En", "OHPM Index"),
            ("Lang ZhCn", "OHPM 索引"),
            ("Lang ZhTw", "OHPM 索引"),
            ("Lang Ru", "Индекс OHPM"),
        ] {
            ui.press(button)?;
            ui.wait_for(&format!("OHPM:{expected}:1"))?;
        }

        ui.press("Lang En")?;
        ui.wait_for("OHPM:OHPM Index:1")?;
        ui.press("Open OHPM Tool Window")?;
        ui.wait_for("Active:OhpmIndex")
    }

    #[component]
    fn ViewToolWindowsQuickStartHarness() -> impl IntoElement {
        use crate::i18n::LanguageOption;
        crate::projects::test_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::LanguageOption::En);
        crate::plugins::initialize();
        store::seed_plugin_editor();
        store::update_active_content("unsaved".into());
        view()
            .size_full()
            .flex_col()
            .child(
                view()
                    .flex_row()
                    .gap_1()
                    .child(crate::controls::secondary_button("Lang En", || {
                        store::set_ui_language(LanguageOption::En);
                    }))
                    .child(crate::controls::secondary_button("Lang ZhCn", || {
                        store::set_ui_language(LanguageOption::ZhCn);
                    }))
                    .child(crate::controls::secondary_button("Lang ZhTw", || {
                        store::set_ui_language(LanguageOption::ZhTw);
                    }))
                    .child(crate::controls::secondary_button("Lang Ru", || {
                        store::set_ui_language(LanguageOption::Ru);
                    }))
                    .child(crate::controls::secondary_button(
                        "Toggle Quick Start",
                        || {
                            let items = menus(false)();
                            let view_group =
                                items.iter().find(|g| g.key == Some("menu.view")).unwrap();
                            let tool_windows = view_group
                                .children
                                .iter()
                                .find(|g| g.key == Some("menu.tool_windows"))
                                .unwrap();
                            let start = tool_windows
                                .children
                                .iter()
                                .find(|item| item.label == nsh_core::t!("learn.start"))
                                .expect("Quick Start entry in View -> Tool Windows");
                            (start.run.as_ref().expect("quick start action"))();
                        },
                    ))
                    .child(crate::controls::secondary_button("Clear Tabs", || {
                        store::close_all_tabs();
                    })),
            )
            .child(text(|| {
                let items = menus(false)();
                let view_group = items.iter().find(|g| g.key == Some("menu.view")).unwrap();
                let tool_windows = view_group
                    .children
                    .iter()
                    .find(|g| g.key == Some("menu.tool_windows"))
                    .unwrap();
                let expected = nsh_core::t!("learn.start");
                let count = tool_windows
                    .children
                    .iter()
                    .filter(|item| item.label == expected)
                    .count();
                format!("QS:{expected}:{count}")
            }))
            .child(text(|| {
                format!(
                    "Screen:{:?} Tabs:{:?} Dirty:{} Content:{}",
                    store::current_screen(),
                    store::open_tabs(),
                    store::is_tab_dirty(0),
                    store::active_content(),
                )
            }))
            .child(crate::workspace::workspace_shell())
    }

    #[test]
    fn view_tool_windows_exposes_quick_start_and_preserves_editor_across_locales()
    -> Result<(), String> {
        let timeout = std::time::Duration::from_secs(2);
        let mut config =
            EngineConfig::new(nsh_testing::windowed_root::<ViewToolWindowsQuickStartHarness>());
        config.environment.os = Os::MacOs;
        config.viewport = nsh_engine::Size::new(px(1160.), px(740.));
        let mut ui = Headless::start(config).expect("view tool windows quick start harness");
        ui.wait_for("Lang En")?;

        for (button, expected) in [
            ("Lang En", "Quick Start"),
            ("Lang ZhCn", "快速入门"),
            ("Lang ZhTw", "快速入門"),
            ("Lang Ru", "Быстрый старт"),
        ] {
            ui.press(button)?;
            ui.wait_for(&format!("QS:{expected}:1"))?;
        }

        // Dirty editor context preserved when Quick Start opens and dismisses via Escape.
        ui.press("Lang En")?;
        ui.wait_for("QS:Quick Start:1")?;
        ui.wait_for("Screen:Workspace Tabs:[0, 1] Dirty:true Content:unsaved")?;
        ui.press("Toggle Quick Start")?;
        ui.wait_for("id:dock.RightTop >> id:quick-start")?;
        ui.wait_for("id:quick-start.arkts")?;
        ui.wait_for("Screen:Workspace Tabs:[0, 1] Dirty:true Content:unsaved")?;
        ui.press_key("escape")?;
        ui.wait_for_gone("id:quick-start", timeout)?;
        ui.press_key("x")?;
        ui.wait_for("Screen:Workspace Tabs:[0, 1] Dirty:true Content:xunsaved")?;

        // Empty workspace also opens and dismisses Quick Start cleanly without returning to Welcome.
        ui.press("Clear Tabs")?;
        ui.wait_for("Don't Save")?;
        ui.press("Don't Save")?;
        ui.wait_for("Screen:Workspace Tabs:[] Dirty:false Content:")?;
        ui.press("Toggle Quick Start")?;
        ui.wait_for("id:dock.RightTop >> id:quick-start")?;
        ui.press_key("escape")?;
        ui.wait_for_gone("id:quick-start", timeout)?;
        ui.wait_for("Screen:Workspace Tabs:[] Dirty:false Content:")
    }

    #[derive(Default)]
    struct TodoMenuGate {
        blocked: bool,
        calls: usize,
        active: usize,
        max_active: usize,
        items_by_root:
            std::collections::BTreeMap<std::path::PathBuf, Vec<open_deveco_core::TodoMatch>>,
    }

    type SharedTodoMenuGate = std::sync::Arc<(std::sync::Mutex<TodoMenuGate>, std::sync::Condvar)>;

    struct ReleaseTodoMenuGate(SharedTodoMenuGate);

    impl Drop for ReleaseTodoMenuGate {
        fn drop(&mut self) {
            let (lock, cv) = &*self.0;
            let mut guard = lock.lock().unwrap_or_else(|e| e.into_inner());
            guard.blocked = false;
            cv.notify_all();
        }
    }

    struct TodoMenuProjectService {
        base: std::sync::Arc<dyn open_deveco_core::ProjectService>,
        gate: SharedTodoMenuGate,
    }

    impl open_deveco_core::ProjectService for TodoMenuProjectService {
        fn name(&self) -> &'static str {
            self.base.name()
        }
        fn detect_project(
            &self,
            root: &std::path::Path,
        ) -> open_deveco_core::CoreResult<open_deveco_core::ProjectInfo> {
            self.base.detect_project(root)
        }
        fn list_recent_projects(
            &self,
        ) -> open_deveco_core::CoreResult<Vec<open_deveco_core::RecentProjectRecord>> {
            self.base.list_recent_projects()
        }
        fn save_recent_project(
            &self,
            info: &open_deveco_core::ProjectInfo,
        ) -> open_deveco_core::CoreResult<()> {
            self.base.save_recent_project(info)
        }
        fn load_watches(
            &self,
            root: &std::path::Path,
        ) -> open_deveco_core::CoreResult<Vec<String>> {
            self.base.load_watches(root)
        }
        fn save_watches(
            &self,
            root: &std::path::Path,
            watches: &[String],
        ) -> open_deveco_core::CoreResult<()> {
            self.base.save_watches(root, watches)
        }
        fn load_breakpoints(
            &self,
            root: &std::path::Path,
        ) -> open_deveco_core::CoreResult<open_deveco_core::DebugBreakpoints> {
            self.base.load_breakpoints(root)
        }
        fn save_breakpoints(
            &self,
            root: &std::path::Path,
            state: &open_deveco_core::DebugBreakpoints,
        ) -> open_deveco_core::CoreResult<()> {
            self.base.save_breakpoints(root, state)
        }
        fn list_project_files(
            &self,
            root: &std::path::Path,
        ) -> open_deveco_core::CoreResult<Vec<open_deveco_core::ProjectTreeItem>> {
            self.base.list_project_files(root)
        }
        fn read_project_file(
            &self,
            path: &std::path::Path,
        ) -> open_deveco_core::CoreResult<String> {
            self.base.read_project_file(path)
        }
        fn write_project_file(
            &self,
            path: &std::path::Path,
            content: &str,
        ) -> open_deveco_core::CoreResult<()> {
            self.base.write_project_file(path, content)
        }
        fn rename_project_file(
            &self,
            from: &std::path::Path,
            to: &std::path::Path,
        ) -> open_deveco_core::CoreResult<()> {
            self.base.rename_project_file(from, to)
        }
        fn create_project_entry(
            &self,
            root: &std::path::Path,
            path: &std::path::Path,
            dir: bool,
        ) -> open_deveco_core::CoreResult<()> {
            self.base.create_project_entry(root, path, dir)
        }
        fn delete_project_entry(
            &self,
            root: &std::path::Path,
            path: &std::path::Path,
        ) -> open_deveco_core::CoreResult<()> {
            self.base.delete_project_entry(root, path)
        }
        fn index_resources(
            &self,
            root: &std::path::Path,
        ) -> open_deveco_core::CoreResult<Vec<open_deveco_core::ResourceEntry>> {
            self.base.index_resources(root)
        }
        fn extract_outline(
            &self,
            path: &std::path::Path,
            source: &str,
        ) -> open_deveco_core::CoreResult<Vec<open_deveco_core::OutlineSymbol>> {
            self.base.extract_outline(path, source)
        }
        fn load_toolchain_settings(
            &self,
        ) -> open_deveco_core::CoreResult<open_deveco_core::ToolchainSettings> {
            self.base.load_toolchain_settings()
        }
        fn save_toolchain_settings(
            &self,
            settings: &open_deveco_core::ToolchainSettings,
        ) -> open_deveco_core::CoreResult<()> {
            self.base.save_toolchain_settings(settings)
        }
        fn load_ui_locale(&self) -> open_deveco_core::CoreResult<Option<String>> {
            self.base.load_ui_locale()
        }
        fn save_ui_locale(&self, locale: Option<&str>) -> open_deveco_core::CoreResult<()> {
            self.base.save_ui_locale(locale)
        }
        fn load_log_level(&self) -> open_deveco_core::CoreResult<Option<String>> {
            self.base.load_log_level()
        }
        fn save_log_level(
            &self,
            level: open_deveco_core::LogRecordLevel,
        ) -> open_deveco_core::CoreResult<()> {
            self.base.save_log_level(level)
        }
        fn detect_toolchain_settings(
            &self,
        ) -> open_deveco_core::CoreResult<open_deveco_core::ToolchainSettings> {
            self.base.detect_toolchain_settings()
        }
        fn watch_workspace(&self, root: &std::path::Path) -> open_deveco_core::CoreResult<()> {
            self.base.watch_workspace(root)
        }
        fn take_workspace_changed(&self) -> bool {
            self.base.take_workspace_changed()
        }
        fn resolve_resource(
            &self,
            root: &std::path::Path,
            expr: &str,
        ) -> open_deveco_core::CoreResult<Option<String>> {
            self.base.resolve_resource(root, expr)
        }
        fn scan_todo_patterns(
            &self,
            path: &std::path::Path,
            _is_file: bool,
            patterns: &[open_deveco_core::TodoPattern],
            _multiline: bool,
        ) -> open_deveco_core::CoreResult<Vec<open_deveco_core::TodoMatch>> {
            let (lock, cv) = &*self.gate;
            let mut guard = lock.lock().unwrap_or_else(|e| e.into_inner());
            guard.calls += 1;
            guard.active += 1;
            guard.max_active = guard.max_active.max(guard.active);
            cv.notify_all();
            while guard.blocked {
                guard = cv.wait(guard).unwrap_or_else(|e| e.into_inner());
            }
            guard.active -= 1;
            let matches = guard
                .items_by_root
                .get(path)
                .into_iter()
                .flatten()
                .filter(|item| patterns.iter().any(|p| p.name == item.name))
                .cloned()
                .collect();
            cv.notify_all();
            Ok(matches)
        }
    }

    static TODO_MENU_CTX: std::sync::Mutex<Option<(crate::Appearance, SharedTodoMenuGate)>> =
        std::sync::Mutex::new(None);

    #[component]
    fn ViewToolWindowsTodoHarness() -> impl IntoElement {
        use crate::i18n::LanguageOption;
        let (appearance, gate) = TODO_MENU_CTX.lock().unwrap().clone().unwrap();
        let mut services = crate::services::test_services();
        services.project = std::sync::Arc::new(TodoMenuProjectService {
            base: services.project.clone(),
            gate: gate.clone(),
        });
        let window_id = if matches!(appearance, crate::Appearance::Light) {
            4021
        } else {
            4022
        };
        crate::projects::mount_test_panel(
            window_id,
            "view-tool-windows-todo",
            std::path::PathBuf::from("empty-proj"),
            services,
            appearance,
            move || {
                crate::plugins::initialize();
                store::seed_plugin_editor();
                store::mcp::test_support::prepare_test_workspace(std::path::PathBuf::from(
                    "empty-proj",
                ));
                store::update_active_content("unsaved".into());
                let release_gate = gate.clone();
                let block_gate = gate.clone();
                view()
                    .size_full()
                    .flex_col()
                    .child(expanded_menu())
                    .child(
                        view()
                            .flex_row()
                            .gap_1()
                            .child(crate::controls::secondary_button("Lang En", || {
                                store::set_ui_language(LanguageOption::En);
                            }))
                            .child(crate::controls::secondary_button("Lang ZhCn", || {
                                store::set_ui_language(LanguageOption::ZhCn);
                            }))
                            .child(crate::controls::secondary_button("Lang ZhTw", || {
                                store::set_ui_language(LanguageOption::ZhTw);
                            }))
                            .child(crate::controls::secondary_button("Lang Ru", || {
                                store::set_ui_language(LanguageOption::Ru);
                            }))
                            .child(crate::controls::secondary_button(
                                "Open Todo Menu Action",
                                || {
                                    let items = menus(false)();
                                    let view_group =
                                        items.iter().find(|g| g.key == Some("menu.view")).unwrap();
                                    let tool_windows = view_group
                                        .children
                                        .iter()
                                        .find(|g| g.key == Some("menu.tool_windows"))
                                        .unwrap();
                                    let todo = tool_windows
                                        .children
                                        .iter()
                                        .find(|item| item.label == tr_string("todo.title")())
                                        .expect("TODO entry in View -> Tool Windows");
                                    (todo.run.as_ref().expect("todo tool window action"))();
                                },
                            ))
                            .child(crate::controls::secondary_button(
                                "Switch Populated Project",
                                move || {
                                    let (lock, cv) = &*block_gate;
                                    let mut guard = lock.lock().unwrap_or_else(|e| e.into_inner());
                                    guard.blocked = true;
                                    guard.calls = 0;
                                    guard.max_active = 0;
                                    cv.notify_all();
                                    drop(guard);
                                    store::mcp::test_support::prepare_test_workspace(
                                        std::path::PathBuf::from("todo-proj"),
                                    );
                                },
                            ))
                            .child(crate::controls::secondary_button(
                                "Release Todo Scan",
                                move || {
                                    let (lock, cv) = &*release_gate;
                                    let mut guard = lock.lock().unwrap_or_else(|e| e.into_inner());
                                    guard.blocked = false;
                                    cv.notify_all();
                                },
                            )),
                    )
                    .child(text(|| {
                        let items = menus(false)();
                        let view_group = items.iter().find(|g| g.key == Some("menu.view")).unwrap();
                        let tool_windows = view_group
                            .children
                            .iter()
                            .find(|g| g.key == Some("menu.tool_windows"))
                            .unwrap();
                        let expected = tr_string("todo.title")();
                        let count = tool_windows
                            .children
                            .iter()
                            .filter(|item| item.label == expected)
                            .count();
                        format!("TodoMenu:{expected}:{count}")
                    }))
                    .child(text(|| {
                        format!("TodoVisible:{}", store::BottomTab::Todo.visible())
                    }))
                    .child(text(|| {
                        format!("ActiveBottom:{:?}", store::active_bottom_tab())
                    }))
                    .child(text(|| format!("Content:{}", store::active_content())))
                    .child(crate::workspace::workspace_shell())
            },
        )
    }

    #[test]
    fn view_tool_windows_todo_shares_instance_preserves_state_and_handles_empty_project_across_locales_and_themes()
    -> Result<(), String> {
        let timeout = std::time::Duration::from_secs(2);
        struct ResetCtx;
        impl Drop for ResetCtx {
            fn drop(&mut self) {
                *TODO_MENU_CTX.lock().unwrap() = None;
            }
        }
        let _reset = ResetCtx;

        for appearance in [crate::Appearance::Light, crate::Appearance::Dark] {
            let mut items_by_root = std::collections::BTreeMap::new();
            items_by_root.insert(
                std::path::PathBuf::from("todo-proj"),
                vec![
                    open_deveco_core::TodoMatch {
                        path: "todo-proj/entry/src/Main.ets".into(),
                        line: 1,
                        column: 4,
                        name: "TODO".into(),
                        text: "TODO keep me".into(),
                    },
                    open_deveco_core::TodoMatch {
                        path: "todo-proj/entry/src/Main.ets".into(),
                        line: 2,
                        column: 4,
                        name: "FIXME".into(),
                        text: "FIXME shared filter".into(),
                    },
                ],
            );
            let gate = std::sync::Arc::new((
                std::sync::Mutex::new(TodoMenuGate {
                    blocked: false,
                    calls: 0,
                    active: 0,
                    max_active: 0,
                    items_by_root,
                }),
                std::sync::Condvar::new(),
            ));
            let _gate_guard = ReleaseTodoMenuGate(gate.clone());
            *TODO_MENU_CTX.lock().unwrap() = Some((appearance, gate.clone()));

            let mut config =
                EngineConfig::new(nsh_testing::windowed_root::<ViewToolWindowsTodoHarness>());
            config.environment.os = Os::MacOs;
            config.viewport = nsh_engine::Size::new(px(1240.), px(920.));
            let mut ui = Headless::start(config).expect("view tool windows todo harness");
            ui.wait_for("TodoMenu:TODO:1")?;

            // Localized menu verification across all 4 locales.
            for (button, expected) in [
                ("Lang En", "TodoMenu:TODO:1"),
                ("Lang ZhCn", "TodoMenu:TODO:1"),
                ("Lang ZhTw", "TodoMenu:TODO:1"),
                ("Lang Ru", "TodoMenu:TODO:1"),
            ] {
                ui.press(button)?;
                ui.wait_for(expected)?;
            }
            ui.press("Lang En")?;
            ui.wait_for("TodoVisible:false")?;

            // Opening View -> Tool Windows exposes TODO; Escape dismisses without opening TODO.
            ui.press("View")?;
            ui.wait_for("Tool Windows")?;
            ui.press("Tool Windows")?;
            ui.wait_for("TODO")?;
            ui.press_key("escape")?;
            ui.press_key("escape")?;
            ui.wait_for_gone("TODO", timeout)?;
            assert!(ui.screen().layout("id:todo-panel")?.is_none());

            // Activate TODO via the View -> Tool Windows menu popup in an empty project.
            ui.press("View")?;
            ui.wait_for("Tool Windows")?;
            ui.press("Tool Windows")?;
            ui.wait_for("TODO")?;
            ui.press("TODO")?;
            ui.wait_for("id:dock.BottomLeft >> id:todo-panel")?;
            ui.wait_for("Found 0 TODO items in 0 files")?;
            ui.wait_for("id:todo.empty")?;
            ui.wait_for("id:todo.no-preview")?;
            assert!(!ui.screen().enabled("id:todo.next")?);
            assert!(!ui.screen().enabled("id:todo.previous")?);

            // Switch to populated project with blocked scan, hide & reopen from View -> Tool Windows.
            ui.press("Open Todo Menu Action")?;
            ui.wait_for_gone("id:todo-panel", timeout)?;
            ui.press("Switch Populated Project")?;
            ui.press("Open Todo Menu Action")?;
            ui.wait_for("id:dock.BottomLeft >> id:todo-panel")?;
            {
                let (lock, cv) = &*gate;
                let mut guard = lock.lock().unwrap();
                while guard.calls == 0 {
                    guard = cv.wait(guard).unwrap();
                }
                assert_eq!(guard.calls, 1);
                assert_eq!(guard.max_active, 1);
            }

            // Reopen while scan #1 is still in flight: no duplicate scan tasks stack up.
            ui.press("Open Todo Menu Action")?;
            ui.wait_for_gone("id:todo-panel", timeout)?;
            ui.press("Open Todo Menu Action")?;
            ui.wait_for("id:dock.BottomLeft >> id:todo-panel")?;
            assert_eq!(gate.0.lock().unwrap().calls, 1);
            assert_eq!(gate.0.lock().unwrap().max_active, 1);

            // Pick a non-default scope and filter before scan #1 completes.
            ui.press("id:todo.scope")?;
            ui.wait_for("id:todo.scope-picker")?;
            ui.type_text("id:todo.filter", "FIXME")?;

            // Finish scan #1 -> matches filtered item cleanly with exactly 1 scan call.
            ui.press("Release Todo Scan")?;
            ui.wait_for("Found 1 TODO item in 1 file")?;
            assert_eq!(gate.0.lock().unwrap().calls, 1);
            assert_eq!(gate.0.lock().unwrap().max_active, 1);

            // Hide TODO, then open TODO from the sidebar stripe icon (`id:stripe.tool.todo.title`):
            // same BottomTab::Todo instance, preserved scope + filter, and zero additional scans.
            ui.press("Open Todo Menu Action")?;
            ui.wait_for_gone("id:todo-panel", timeout)?;
            ui.press("id:stripe.tool.todo.title >> TODO")?;
            ui.wait_for("id:dock.BottomLeft >> id:todo-panel")?;
            ui.wait_for("TodoVisible:true")?;
            ui.wait_for("ActiveBottom:Todo")?;
            ui.wait_for("id:todo.scope-picker")?;
            ui.wait_for("Found 1 TODO item in 1 file")?;
            assert_eq!(ui.screen().input_text("id:todo.filter")?, Some("FIXME"));
            assert_eq!(gate.0.lock().unwrap().calls, 1);

            // Also remove from sidebar and reopen via More Tool Windows (`id:stripe.open.todo.title`).
            ui.right_click("id:stripe.tool.todo.title >> TODO")?;
            ui.wait_for("Remove from Sidebar")?;
            ui.press("Remove from Sidebar")?;
            ui.wait_for_gone("id:stripe.tool.todo.title", timeout)?;
            ui.wait_for_gone("id:todo-panel", timeout)?;
            ui.press("id:stripe.more")?;
            ui.wait_for("id:stripe.search")?;
            ui.type_text("id:stripe.search", "todo")?;
            ui.press("id:stripe.open.todo.title")?;
            ui.wait_for("id:dock.BottomLeft >> id:todo-panel")?;
            ui.wait_for("TodoVisible:true")?;
            ui.wait_for("ActiveBottom:Todo")?;
            ui.wait_for("id:todo.scope-picker")?;
            ui.wait_for("Found 1 TODO item in 1 file")?;
            assert_eq!(ui.screen().input_text("id:todo.filter")?, Some("FIXME"));
            assert_eq!(gate.0.lock().unwrap().calls, 1);

            // Escape inside the TODO tree or filter field returns focus to the active editor cleanly
            // without clearing the user's filter text or closing the TODO panel.
            ui.press("id:todo.match")?;
            ui.press_key("escape")?;
            ui.press_key("x")?;
            ui.wait_for("Content:xunsaved")?;
            ui.type_text("id:todo.filter", "")?;
            ui.press_key("escape")?;
            ui.press_key("y")?;
            ui.wait_for("Content:xyunsaved")?;
            assert_eq!(ui.screen().input_text("id:todo.filter")?, Some("FIXME"));
        }
        Ok(())
    }

    #[component]
    fn StatusBarAppearanceMenuHarness() -> impl IntoElement {
        use crate::i18n::LanguageOption;
        crate::projects::test_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::LanguageOption::En);
        crate::plugins::initialize();
        store::seed_plugin_editor();
        store::set_ui_language(LanguageOption::En);
        crate::workbench::apply_keymap(Default::default());

        let bar = std::rc::Rc::new(menus(false));
        let status_item = {
            let bar = bar.clone();
            move || {
                let items = bar();
                let view_menu = items
                    .into_iter()
                    .find(|item| item.key == Some("menu.view"))
                    .expect("View menu");
                let appearance = view_menu
                    .children
                    .into_iter()
                    .find(|item| item.key == Some("menu.appearance"))
                    .expect("Appearance submenu");
                let expected = nsh_core::t!("menu.status_bar");
                appearance
                    .children
                    .into_iter()
                    .find(|item| item.label == expected)
                    .expect("Status Bar menu item")
            }
        };

        store::breadcrumbs::set_position(crate::store::breadcrumbs::Position::Bottom);
        let initial = status_item();
        assert_eq!(initial.checked, Some(true));
        assert!(!initial.disabled);
        assert!(store::status_bar_visible());
        assert!(!store::distraction_free());
        assert!((crate::workbench::action("menu.status_bar").enabled)());

        (initial.run.as_ref().expect("toggle status bar"))();
        assert!(!store::status_bar_preference());
        assert!(!store::status_bar_visible());
        assert!(!store::distraction_free());
        assert_eq!(
            store::breadcrumbs::position(),
            crate::store::breadcrumbs::Position::Bottom
        );
        let hidden = status_item();
        assert_eq!(hidden.checked, Some(false));
        assert!(!hidden.disabled);

        // Presentation mode temporarily disables chrome toggles while preserving preference.
        store::toggle_presentation_mode();
        assert!(store::presentation_mode_active());
        assert!(!(crate::workbench::action("menu.status_bar").enabled)());
        let presenting = status_item();
        assert!(presenting.disabled);
        assert_eq!(presenting.checked, Some(false));
        store::toggle_status_bar();
        assert!(!store::status_bar_preference());
        store::exit_presentation_mode();
        assert!(!store::status_bar_preference());
        assert!(!store::status_bar_visible());

        // Turn Status Bar back on, verify distraction-free mode preserves true preference.
        (status_item().run.as_ref().expect("show status bar"))();
        assert!(store::status_bar_preference());
        assert!(store::status_bar_visible());
        assert_eq!(status_item().checked, Some(true));

        toggle_distraction_free();
        assert!(store::distraction_free());
        assert!(!(crate::workbench::action("menu.status_bar").enabled)());
        let df_item = status_item();
        assert!(df_item.disabled);
        assert_eq!(df_item.checked, Some(false));
        assert!(store::status_bar_preference());
        toggle_distraction_free();
        assert!(!store::distraction_free());
        assert!(store::status_bar_visible());
        assert_eq!(status_item().checked, Some(true));
        assert_eq!(
            store::breadcrumbs::position(),
            crate::store::breadcrumbs::Position::Bottom
        );

        view()
            .flex_col()
            .child(text(move || {
                format!(
                    "MenuStatusBar:{}:{}",
                    status_item().label,
                    status_item().checked == Some(true)
                )
            }))
            .child(crate::controls::secondary_button("Lang En", || {
                store::set_ui_language(LanguageOption::En);
            }))
            .child(crate::controls::secondary_button("Lang ZhCn", || {
                store::set_ui_language(LanguageOption::ZhCn);
            }))
            .child(crate::controls::secondary_button("Lang ZhTw", || {
                store::set_ui_language(LanguageOption::ZhTw);
            }))
            .child(crate::controls::secondary_button("Lang Ru", || {
                store::set_ui_language(LanguageOption::Ru);
            }))
    }

    #[test]
    fn status_bar_appearance_menu_toggles_cleanly_across_locales_and_presentation_modes()
    -> Result<(), String> {
        let mut config =
            EngineConfig::new(nsh_testing::windowed_root::<StatusBarAppearanceMenuHarness>());
        config.environment.os = Os::MacOs;
        config.environment.idiom = nsh_core::platform::Idiom::Desktop;
        config.viewport = nsh_engine::Size::new(px(1160.), px(740.));
        let mut app = Headless::start(config).expect("status bar appearance menu");
        app.wait_for("MenuStatusBar:Status Bar:true")?;
        for (button, expected) in [
            ("Lang ZhCn", "MenuStatusBar:状态栏:true"),
            ("Lang ZhTw", "MenuStatusBar:狀態列:true"),
            ("Lang Ru", "MenuStatusBar:Строка состояния:true"),
            ("Lang En", "MenuStatusBar:Status Bar:true"),
        ] {
            app.press(button)?;
            app.wait_for(expected)?;
        }
        Ok(())
    }

    #[component]
    fn ToolbarAppearanceMenuHarness() -> impl IntoElement {
        use crate::i18n::LanguageOption;
        crate::projects::test_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::LanguageOption::En);
        crate::plugins::initialize();
        store::seed_plugin_editor();
        store::set_ui_language(LanguageOption::En);
        crate::workbench::apply_keymap(Default::default());

        let bar = std::rc::Rc::new(menus(false));
        let toolbar_item = {
            let bar = bar.clone();
            move || {
                let items = bar();
                let view_menu = items
                    .into_iter()
                    .find(|item| item.key == Some("menu.view"))
                    .expect("View menu");
                let appearance = view_menu
                    .children
                    .into_iter()
                    .find(|item| item.key == Some("menu.appearance"))
                    .expect("Appearance submenu");
                let expected = nsh_core::t!("menu.toolbar");
                appearance
                    .children
                    .into_iter()
                    .find(|item| item.label == expected)
                    .expect("Toolbar menu item")
            }
        };

        store::breadcrumbs::set_position(crate::store::breadcrumbs::Position::Bottom);
        let initial = toolbar_item();
        assert_eq!(initial.checked, Some(true));
        assert!(!initial.disabled);
        assert!(store::toolbar_visible());
        assert!(store::status_bar_visible());
        assert!(!store::distraction_free());
        assert!((crate::workbench::action("menu.toolbar").enabled)());

        (initial.run.as_ref().expect("toggle toolbar"))();
        assert!(!store::toolbar_preference());
        assert!(!store::toolbar_visible());
        assert!(store::status_bar_visible());
        assert!(!store::distraction_free());
        assert_eq!(
            store::breadcrumbs::position(),
            crate::store::breadcrumbs::Position::Bottom
        );
        let hidden = toolbar_item();
        assert_eq!(hidden.checked, Some(false));
        assert!(!hidden.disabled);

        // Presentation mode disables toolbar toggle while keeping user's hidden preference intact.
        store::toggle_presentation_mode();
        assert!(store::presentation_mode_active());
        assert!(!(crate::workbench::action("menu.toolbar").enabled)());
        let presenting = toolbar_item();
        assert!(presenting.disabled);
        assert_eq!(presenting.checked, Some(false));
        store::toggle_toolbar();
        assert!(!store::toolbar_preference());
        store::exit_presentation_mode();
        assert!(!store::toolbar_preference());
        assert!(!store::toolbar_visible());

        // Turn Toolbar back on and verify distraction-free mode preserves true preference.
        (toolbar_item().run.as_ref().expect("show toolbar"))();
        assert!(store::toolbar_preference());
        assert!(store::toolbar_visible());
        assert_eq!(toolbar_item().checked, Some(true));

        toggle_distraction_free();
        assert!(store::distraction_free());
        assert!(!(crate::workbench::action("menu.toolbar").enabled)());
        let df_item = toolbar_item();
        assert!(df_item.disabled);
        assert_eq!(df_item.checked, Some(false));
        assert!(store::toolbar_preference());
        toggle_distraction_free();
        assert!(!store::distraction_free());
        assert!(store::toolbar_visible());
        assert_eq!(toolbar_item().checked, Some(true));
        assert_eq!(
            store::breadcrumbs::position(),
            crate::store::breadcrumbs::Position::Bottom
        );

        view()
            .flex_col()
            .child(text(move || {
                format!(
                    "MenuToolbar:{}:{}",
                    toolbar_item().label,
                    toolbar_item().checked == Some(true)
                )
            }))
            .child(crate::controls::secondary_button("Lang En", || {
                store::set_ui_language(LanguageOption::En);
            }))
            .child(crate::controls::secondary_button("Lang ZhCn", || {
                store::set_ui_language(LanguageOption::ZhCn);
            }))
            .child(crate::controls::secondary_button("Lang ZhTw", || {
                store::set_ui_language(LanguageOption::ZhTw);
            }))
            .child(crate::controls::secondary_button("Lang Ru", || {
                store::set_ui_language(LanguageOption::Ru);
            }))
    }

    #[test]
    fn toolbar_appearance_menu_toggles_cleanly_across_locales_and_presentation_modes()
    -> Result<(), String> {
        let mut config =
            EngineConfig::new(nsh_testing::windowed_root::<ToolbarAppearanceMenuHarness>());
        config.environment.os = Os::MacOs;
        config.environment.idiom = nsh_core::platform::Idiom::Desktop;
        config.viewport = nsh_engine::Size::new(px(1160.), px(740.));
        let mut app = Headless::start(config).expect("toolbar appearance menu");
        app.wait_for("MenuToolbar:Toolbar:true")?;
        for (button, expected) in [
            ("Lang ZhCn", "MenuToolbar:工具栏:true"),
            ("Lang ZhTw", "MenuToolbar:工具列:true"),
            ("Lang Ru", "MenuToolbar:Панель инструментов:true"),
            ("Lang En", "MenuToolbar:Toolbar:true"),
        ] {
            app.press(button)?;
            app.wait_for(expected)?;
        }
        Ok(())
    }

    struct ApiRefMenuLsp;

    impl open_deveco_core::LspService for ApiRefMenuLsp {
        fn configure_workspace(
            &self,
            _: &std::path::Path,
            _: &open_deveco_core::ToolchainSettings,
        ) {
        }

        fn name(&self) -> &'static str {
            "API Reference menu stub"
        }

        fn open_document(
            &self,
            _: &std::path::Path,
            _: open_deveco_core::LanguageId,
            _: &str,
        ) -> open_deveco_core::CoreResult<()> {
            Ok(())
        }

        fn format_document(
            &self,
            _: &std::path::Path,
            text: &str,
        ) -> open_deveco_core::CoreResult<String> {
            Ok(text.into())
        }

        fn lint_document(
            &self,
            _: &std::path::Path,
            _: &str,
        ) -> open_deveco_core::CoreResult<Vec<open_deveco_core::Diagnostic>> {
            Ok(vec![])
        }

        fn api_versions(&self) -> Vec<(u32, String)> {
            vec![(12, "API 12".into()), (99, "API 99".into())]
        }

        fn api_reference_for(
            &self,
            query: &str,
            sdk: Option<&std::path::Path>,
            api: Option<u32>,
        ) -> open_deveco_core::CoreResult<Option<Vec<open_deveco_core::source::ApiEntry>>> {
            use open_deveco_core::{
                LocationLink,
                source::{ApiEntry, SymbolSite},
            };
            if sdk.is_none() || api == Some(99) {
                return Ok(None);
            }
            let sample = |label: &str, signature: &str, summary: &str| ApiEntry {
                site: SymbolSite {
                    label: label.into(),
                    location: LocationLink {
                        file: "source.ets".into(),
                        range: Default::default(),
                    },
                },
                module: "@kit.CameraKit / @ohos.multimedia.camera".into(),
                signature: signature.into(),
                summary: summary.into(),
                since: "12".into(),
                permission: String::new(),
                syscap: String::new(),
                atomicservice: false,
                form: false,
                crossplatform: false,
                deprecated: String::new(),
                parameters: vec![("config".into(), "`UIAbility` configuration".into())],
                example: String::new(),
            };
            let query = query.trim();
            if query.eq_ignore_ascii_case("UIAbility") {
                return Ok(Some(vec![sample(
                    "UIAbility",
                    "interface UIAbility {}",
                    "Ability entry.",
                )]));
            }
            if query.is_empty() || query.eq_ignore_ascii_case("capture") {
                return Ok(Some(vec![sample(
                    "capture",
                    "capture(config: UIAbility): void",
                    "See {@link app.UIAbility}.",
                )]));
            }
            Ok(Some(vec![]))
        }

        fn api_migration(
            &self,
            _: &open_deveco_core::ApiMigrationRequest,
            _: &std::sync::atomic::AtomicBool,
        ) -> open_deveco_core::CoreResult<open_deveco_core::ApiMigrationReport> {
            Ok(Default::default())
        }
    }

    static API_MENU_APPEARANCE: std::sync::Mutex<Option<crate::Appearance>> =
        std::sync::Mutex::new(None);

    #[component]
    fn ViewToolWindowsApiReferenceHarness() -> impl IntoElement {
        use crate::i18n::LanguageOption;
        let appearance = API_MENU_APPEARANCE.lock().unwrap().unwrap();
        let mut services = crate::services::test_services();
        services.lsp = std::sync::Arc::new(ApiRefMenuLsp);
        let window_id = if matches!(appearance, crate::Appearance::Light) {
            4031
        } else {
            4032
        };
        crate::projects::mount_test_panel(
            window_id,
            "view-tool-windows-api-reference",
            std::path::PathBuf::from("api-ref-proj"),
            services,
            appearance,
            move || {
                crate::plugins::initialize();
                store::seed_plugin_editor();
                store::update_active_content("Widget".into());
                let mut keys = open_deveco_core::KeymapSettings::default();
                keys.overrides
                    .entry(keys.preset)
                    .or_default()
                    .insert("source.api".into(), "ctrl+alt+8".into());
                crate::workbench::apply_keymap(keys);

                view()
                    .size_full()
                    .flex_col()
                    .child(expanded_menu())
                    .child(
                        view()
                            .flex_row()
                            .gap_1()
                            .child(crate::controls::secondary_button("Lang En", || {
                                store::set_ui_language(LanguageOption::En);
                            }))
                            .child(crate::controls::secondary_button("Lang ZhCn", || {
                                store::set_ui_language(LanguageOption::ZhCn);
                            }))
                            .child(crate::controls::secondary_button("Lang ZhTw", || {
                                store::set_ui_language(LanguageOption::ZhTw);
                            }))
                            .child(crate::controls::secondary_button("Lang Ru", || {
                                store::set_ui_language(LanguageOption::Ru);
                            }))
                            .child(crate::controls::secondary_button(
                                "Configure Mock SDK",
                                || {
                                    store::set_draft_sdk_path("/mock-sdk".into());
                                    store::apply_toolchain_draft();
                                    store::close_settings_modal();
                                },
                            ))
                            .child(crate::controls::secondary_button(
                                "Invoke Tools API",
                                || {
                                    let items = menus(false)();
                                    let tools = items
                                        .iter()
                                        .find(|g| g.key == Some("menu.tools"))
                                        .expect("Tools menu");
                                    let item = tools
                                        .children
                                        .iter()
                                        .find(|i| i.label == tr_string("source.api")())
                                        .expect("Tools -> API Reference");
                                    (item.run.as_ref().expect("tools api run"))();
                                },
                            ))
                            .child(crate::controls::secondary_button("Invoke Help API", || {
                                let items = menus(false)();
                                let help = items
                                    .iter()
                                    .find(|g| g.key == Some("menu.help"))
                                    .expect("Help menu");
                                let item = help
                                    .children
                                    .iter()
                                    .find(|i| i.label == tr_string("source.api")())
                                    .expect("Help -> API Reference");
                                (item.run.as_ref().expect("help api run"))();
                            }))
                            .child(crate::controls::secondary_button("Detach Window", || {
                                store::dock::Tool::Right(store::RightPanelTab::ApiReference)
                                    .set_mode(store::dock::Mode::Window);
                            })),
                    )
                    .child(text(|| {
                        let items = menus(false)();
                        let view_group = items.iter().find(|g| g.key == Some("menu.view")).unwrap();
                        let tool_windows = view_group
                            .children
                            .iter()
                            .find(|g| g.key == Some("menu.tool_windows"))
                            .unwrap();
                        let expected_api = tr_string("source.api")();
                        let expected_change = tr_string("migration.title")();
                        let count = tool_windows
                            .children
                            .iter()
                            .filter(|item| item.label == expected_api)
                            .count();
                        let api_pos = tool_windows
                            .children
                            .iter()
                            .position(|item| item.label == expected_api);
                        let change_pos = tool_windows
                            .children
                            .iter()
                            .position(|item| item.label == expected_change);
                        let has_separator_between =
                            api_pos.zip(change_pos).is_some_and(|(api, change)| {
                                api > change
                                    && tool_windows.children[change..api]
                                        .iter()
                                        .any(|item| item.separator)
                            });
                        let shortcut = api_pos
                            .and_then(|idx| tool_windows.children[idx].shortcut.clone())
                            .unwrap_or_default();
                        format!("ApiMenu:{expected_api}:{count}:{has_separator_between}:{shortcut}")
                    }))
                    .child(text(|| {
                        let tool = store::dock::Tool::Right(store::RightPanelTab::ApiReference);
                        format!(
                            "ApiState:vis={}:mode={:?}:dirty={}:content={}",
                            store::RightPanelTab::ApiReference.visible(),
                            tool.mode(),
                            store::is_tab_dirty(0),
                            store::active_content(),
                        )
                    }))
                    .child(when(store::show_settings_modal, || {
                        text(|| format!("{:?} settings", store::settings_page()))
                    }))
                    .child(crate::workspace::workspace_shell())
            },
        )
    }

    #[test]
    fn view_tool_windows_exposes_api_reference_shares_sidebar_preserves_query_and_guides_missing_sdk_across_locales_and_themes()
    -> Result<(), String> {
        let timeout = std::time::Duration::from_secs(2);
        struct ResetCtx;
        impl Drop for ResetCtx {
            fn drop(&mut self) {
                *API_MENU_APPEARANCE.lock().unwrap() = None;
            }
        }
        let _reset = ResetCtx;

        for appearance in [crate::Appearance::Light, crate::Appearance::Dark] {
            *API_MENU_APPEARANCE.lock().unwrap() = Some(appearance);
            let mut config = EngineConfig::new(nsh_testing::windowed_root::<
                ViewToolWindowsApiReferenceHarness,
            >());
            config.environment.os = Os::MacOs;
            config.viewport = nsh_engine::Size::new(px(1280.), px(1600.));
            let mut ui = Headless::start(config).expect("view tool windows api reference harness");
            ui.wait_for("Lang En")?;

            // 1. All 4 locales expose a single API Reference item in the Right group, separated
            // from API Change Assistant and honoring source.api keymap overrides.
            for (button, expected_label) in [
                ("Lang En", "API Reference"),
                ("Lang ZhCn", "API 参考"),
                ("Lang ZhTw", "API 參考"),
                ("Lang Ru", "Справочник API"),
            ] {
                ui.press(button)?;
                ui.wait_for(&format!("ApiMenu:{expected_label}:1:true:ctrl+alt+8"))?;
            }
            ui.press("Lang En")?;
            ui.wait_for("ApiMenu:API Reference:1:true:ctrl+alt+8")?;
            ui.wait_for("ApiState:vis=false:mode=Dock:dirty=true:content=Widget")?;

            // 2. Escape dismisses View -> Tool Windows before activation without opening the panel.
            ui.press("View")?;
            ui.wait_for("Tool Windows")?;
            ui.press("Tool Windows")?;
            ui.wait_for("role:menuitem[/^API Reference/]")?;
            ui.press_key("escape")?;
            ui.press_key("escape")?;
            ui.wait_for_gone("role:menuitem[/^API Reference/]", timeout)?;
            ui.wait_for("ApiState:vis=false:mode=Dock:dirty=true:content=Widget")?;

            // 3. Missing SDK: opening View -> Tool Windows -> API Reference docks into the right
            // sidebar (same instance as stripe) and displays actionable SDK Manager guidance.
            ui.press("View")?;
            ui.wait_for("Tool Windows")?;
            ui.press("Tool Windows")?;
            ui.wait_for("role:menuitem[/^API Reference/]")?;
            ui.press("role:menuitem[/^API Reference/]")?;
            ui.wait_for("id:dock.RightTop >> id:source.api")?;
            ui.wait_for("ApiState:vis=true:mode=Dock:dirty=true:content=Widget")?;
            ui.wait_for("id:source.api.sdk")?;
            ui.wait_for(
                "Configure a local SDK to look up API declarations, parameters and examples offline.",
            )?;
            ui.press("id:source.api.sdk")?;
            ui.wait_for("Sdk settings")?;

            // 4. Configure SDK -> closes settings and loads declarations in the docked panel;
            // verify specific missing API level message (API 99) also shows SDK Manager guidance.
            ui.press("Configure Mock SDK")?;
            ui.wait_for("capture(config: UIAbility): void")?;
            ui.press("id:source.api.level >> Project default")?;
            ui.wait_for("id:source.api.level.99")?;
            ui.press("id:source.api.level.99")?;
            ui.wait_for("id:source.api.sdk")?;
            ui.wait_for(
                "No API declarations for API 99 were found. Install the corresponding SDK in SDK Manager.",
            )?;
            ui.press("id:source.api.level >> API 99")?;
            ui.wait_for("id:source.api.level.12")?;
            ui.press("id:source.api.level.12")?;
            ui.wait_for("capture(config: UIAbility): void")?;

            // 5. Reinvoking View -> Tool Windows -> API Reference focuses id:source.query directly
            // without overwriting existing state, and Escape returns focus to the editor cleanly
            // without closing the docked sidebar or losing the active query.
            ui.press("View")?;
            ui.wait_for("Tool Windows")?;
            ui.press("Tool Windows")?;
            ui.wait_for("role:menuitem[/^API Reference/]")?;
            ui.press("role:menuitem[/^API Reference/]")?;
            ui.wait_for("id:dock.RightTop >> id:source.api")?;
            for ch in ["c", "a", "p", "t", "u", "r", "e"] {
                ui.press_key(ch)?;
            }
            assert_eq!(ui.screen().input_text("id:source.query")?, Some("capture"));
            ui.wait_for("id:source.api.type.0")?;
            ui.press("id:source.api.type.0")?;
            ui.wait_for("interface UIAbility {}")?;
            assert_eq!(
                ui.screen().input_text("id:source.query")?,
                Some("UIAbility")
            );

            ui.press_key("escape")?;
            ui.wait_for("id:dock.RightTop >> id:source.api")?;
            assert_eq!(
                ui.screen().input_text("id:source.query")?,
                Some("UIAbility")
            );
            ui.press_key("x")?;
            ui.wait_for("ApiState:vis=true:mode=Dock:dirty=true:content=xWidget")?;

            // 6. Hiding via right sidebar stripe icon and reopening via View -> Tool Windows ->
            // API Reference reopens the exact same docked panel and preserves query + back history.
            ui.press("id:stripe.tool.source.api >> API Reference")?;
            ui.wait_for_gone("id:source.api", timeout)?;
            ui.wait_for("ApiState:vis=false:mode=Dock:dirty=true:content=xWidget")?;
            ui.press("View")?;
            ui.wait_for("Tool Windows")?;
            ui.press("Tool Windows")?;
            ui.wait_for("role:menuitem[/^API Reference/]")?;
            ui.press("role:menuitem[/^API Reference/]")?;
            ui.wait_for("id:dock.RightTop >> id:source.api")?;
            ui.wait_for("interface UIAbility {}")?;
            assert_eq!(
                ui.screen().input_text("id:source.query")?,
                Some("UIAbility")
            );
            ui.press("id:source.api.navigation.back")?;
            ui.wait_for("capture(config: UIAbility): void")?;
            assert_eq!(ui.screen().input_text("id:source.query")?, Some("capture"));

            // 7. Switching away to another right tab and reopening from View -> Tool Windows
            // restores API Reference with preserved query and forward history.
            ui.press("id:stripe.tool.tabs.previewer >> Previewer")?;
            ui.wait_for_gone("id:source.api", timeout)?;
            ui.press("View")?;
            ui.wait_for("Tool Windows")?;
            ui.press("Tool Windows")?;
            ui.wait_for("role:menuitem[/^API Reference/]")?;
            ui.press("role:menuitem[/^API Reference/]")?;
            ui.wait_for("id:dock.RightTop >> id:source.api")?;
            ui.wait_for("capture(config: UIAbility): void")?;
            ui.press("id:source.api.navigation.forward")?;
            ui.wait_for("interface UIAbility {}")?;
            assert_eq!(
                ui.screen().input_text("id:source.query")?,
                Some("UIAbility")
            );

            // 8. Invoking Tools / Help API Reference while docked keeps the docked sidebar
            // instance and existing query instead of opening a second window or overwriting.
            ui.press("Invoke Tools API")?;
            assert_eq!(ui.screen().count("id:source.api")?, 1);
            ui.wait_for("ApiState:vis=true:mode=Dock:dirty=true:content=xWidget")?;
            assert_eq!(
                ui.screen().input_text("id:source.query")?,
                Some("UIAbility")
            );
            ui.press("Invoke Help API")?;
            assert_eq!(ui.screen().count("id:source.api")?, 1);
            ui.wait_for("ApiState:vis=true:mode=Dock:dirty=true:content=xWidget")?;
            assert_eq!(
                ui.screen().input_text("id:source.query")?,
                Some("UIAbility")
            );

            // 9. Detached Mode::Window preserves query; Escape dismisses window cleanly and returns
            // focus to editor while still preserving query when reopened.
            ui.press("Detach Window")?;
            ui.wait_for("ApiState:vis=true:mode=Window:dirty=true:content=xWidget")?;
            ui.wait_for("interface UIAbility {}")?;
            assert_eq!(ui.screen().count("id:source.api")?, 1);
            assert_eq!(
                ui.screen().input_text("id:source.query")?,
                Some("UIAbility")
            );
            ui.press_key("escape")?;
            ui.wait_for_gone("id:source.api", timeout)?;
            ui.press_key("y")?;
            ui.wait_for("ApiState:vis=false:mode=Window:dirty=true:content=xyWidget")?;
            ui.press("View")?;
            ui.wait_for("Tool Windows")?;
            ui.press("Tool Windows")?;
            ui.wait_for("role:menuitem[/^API Reference/]")?;
            ui.press("role:menuitem[/^API Reference/]")?;
            ui.wait_for("ApiState:vis=true:mode=Window:dirty=true:content=xyWidget")?;
            ui.wait_for("interface UIAbility {}")?;
            assert_eq!(
                ui.screen().input_text("id:source.query")?,
                Some("UIAbility")
            );
        }
        Ok(())
    }

    #[test]
    fn view_tool_windows_includes_git_log_gated_by_repository() -> Result<(), String> {
        #[component]
        fn GitMenuHarness() -> impl IntoElement {
            untracked(|| {
                crate::projects::test_scope();
                crate::theme::apply_ide_theme();
                crate::i18n::init_i18n(crate::LanguageOption::En);
                crate::plugins::initialize();
                store::seed_plugin_editor();
            });
            let status = signal(String::from("ready"));
            view().child(text(move || status.get())).child(
                nsh_base::button()
                    .test_id("verify")
                    .on_press(move || {
                        let groups = menus(false)();
                        let view_group = groups
                            .iter()
                            .find(|g| g.key == Some("menu.view"))
                            .expect("View menu");
                        let tool_windows = view_group
                            .children
                            .iter()
                            .find(|g| g.key == Some("menu.tool_windows"))
                            .expect("Tool Windows menu");
                        let git_label = crate::i18n::tr_string("vcs.open")();
                        let git = tool_windows
                            .children
                            .iter()
                            .find(|item| item.label == git_label)
                            .expect("Git log entry in Tool Windows");
                        assert!(
                            git.disabled,
                            "Git log must be disabled without a repository"
                        );
                        status.set("ok".into());
                    })
                    .child(text("Verify")),
            )
        }

        let mut config = EngineConfig::new(nsh_testing::windowed_root::<GitMenuHarness>());
        config.environment.os = Os::MacOs;
        let mut ui = Headless::start(config).expect("git tool window menu harness");
        ui.wait_for("text:ready")?;
        ui.press("id:verify")?;
        ui.wait_for("text:ok")
    }

    #[test]
    fn appearance_menu_toggles_tool_window_bars_and_restores_after_distraction_free()
    -> Result<(), String> {
        #[component]
        fn BarsHarness() -> impl IntoElement {
            untracked(|| {
                crate::projects::test_scope();
                crate::theme::apply_ide_theme();
                crate::i18n::init_i18n(crate::LanguageOption::En);
                crate::plugins::initialize();
                store::seed_plugin_editor();
            });
            let status = signal(String::from("ready"));
            view().child(text(move || status.get())).child(
                nsh_base::button()
                    .test_id("verify")
                    .on_press(move || {
                        assert!(store::tool_window_bars_visible());
                        assert!((crate::workbench::action("menu.tool_window_bars").enabled)());
                        let groups = menus(false)();
                        let appearance = groups
                            .iter()
                            .find(|g| g.key == Some("menu.view"))
                            .and_then(|v| {
                                v.children.iter().find(|g| g.key == Some("menu.appearance"))
                            })
                            .expect("Appearance menu");
                        let label = nsh_core::t!("menu.tool_window_bars");
                        let item = appearance
                            .children
                            .iter()
                            .find(|i| i.label == label)
                            .expect("Tool Window Bars entry");
                        assert_eq!(item.checked, Some(true));

                        // Toggle off independently without entering distraction-free mode.
                        store::toggle_tool_window_bars();
                        assert!(!store::tool_window_bars_visible());
                        assert!(!store::distraction_free_layout());

                        // Entering and exiting distraction-free preserves the user preference.
                        store::toggle_distraction_free();
                        assert!(!store::tool_window_bars_visible());
                        assert!(!(crate::workbench::action("menu.tool_window_bars").enabled)());
                        store::toggle_distraction_free();
                        assert!(!store::tool_window_bars_visible());

                        // Toggle back on restores visibility.
                        store::toggle_tool_window_bars();
                        assert!(store::tool_window_bars_visible());
                        status.set("ok".into());
                    })
                    .child(text("Verify")),
            )
        }

        let mut config = EngineConfig::new(nsh_testing::windowed_root::<BarsHarness>());
        config.environment.os = Os::MacOs;
        let mut ui = Headless::start(config).expect("tool window bars menu harness");
        ui.wait_for("text:ready")?;
        ui.press("id:verify")?;
        ui.wait_for("text:ok")
    }

    #[test]
    fn view_tool_windows_includes_commit_gated_by_repository() -> Result<(), String> {
        #[component]
        fn CommitMenuHarness() -> impl IntoElement {
            untracked(|| {
                crate::projects::test_scope();
                crate::theme::apply_ide_theme();
                crate::i18n::init_i18n(crate::LanguageOption::En);
                crate::plugins::initialize();
                store::seed_plugin_editor();
            });
            let status = signal(String::from("ready"));
            view().child(text(move || status.get())).child(
                nsh_base::button()
                    .test_id("verify")
                    .on_press(move || {
                        let groups = menus(false)();
                        let view_group = groups
                            .iter()
                            .find(|g| g.key == Some("menu.view"))
                            .expect("View menu");
                        let tool_windows = view_group
                            .children
                            .iter()
                            .find(|g| g.key == Some("menu.tool_windows"))
                            .expect("Tool Windows menu");
                        let commit_label = crate::i18n::tr_string("vcs.commit_tab")();
                        let commit = tool_windows
                            .children
                            .iter()
                            .find(|item| item.label == commit_label)
                            .expect("Commit entry in Tool Windows");
                        assert!(
                            commit.disabled,
                            "Commit must be disabled without a repository"
                        );
                        status.set("ok".into());
                    })
                    .child(text("Verify")),
            )
        }

        let mut config = EngineConfig::new(nsh_testing::windowed_root::<CommitMenuHarness>());
        config.environment.os = Os::MacOs;
        let mut ui = Headless::start(config).expect("commit tool window menu harness");
        ui.wait_for("text:ready")?;
        ui.press("id:verify")?;
        ui.wait_for("text:ok")
    }

    #[component]
    fn ZenModeMenuHarness() -> impl IntoElement {
        crate::projects::test_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::LanguageOption::En);
        crate::plugins::initialize();
        store::seed_plugin_editor();
        crate::workbench::apply_keymap(Default::default());
        let bar = std::rc::Rc::new(menus(false));
        let native_bar = std::rc::Rc::new(menus(true));
        let appearance_item = move |native: bool, expected: &str| {
            let items = if native { native_bar() } else { bar() };
            let view_menu = items
                .into_iter()
                .find(|item| item.key == Some("menu.view"))
                .expect("View menu");
            let appearance = view_menu
                .children
                .into_iter()
                .find(|item| item.key == Some("menu.appearance"))
                .expect("Appearance submenu");
            appearance
                .children
                .into_iter()
                .find(|item| item.label == expected)
        };

        assert!((crate::workbench::action("appearance.zen_mode").enabled)());
        assert_eq!(
            crate::workbench::shortcut("appearance.zen_mode").as_deref(),
            Some("mod+alt+shift+z")
        );

        let enter_en = appearance_item(false, "Enter Zen Mode").expect("Enter Zen Mode menu item");
        assert_eq!(enter_en.shortcut.as_deref(), Some("mod+alt+shift+z"));
        assert!(!enter_en.disabled);
        (enter_en.run.as_ref().expect("enter zen"))();
        assert!(store::zen_mode_active());
        assert!(store::distraction_free_layout());

        // Standalone distraction-free & chrome items disable cleanly while Zen Mode owns layout.
        let df_disabled = appearance_item(false, "Enter Distraction Free Mode")
            .expect("Distraction Free menu item");
        assert!(df_disabled.disabled);
        let status_disabled = appearance_item(false, "Status Bar").expect("Status Bar menu item");
        assert!(status_disabled.disabled);
        assert_eq!(status_disabled.checked, Some(false));
        let toolbar_disabled = appearance_item(false, "Toolbar").expect("Toolbar menu item");
        assert!(toolbar_disabled.disabled);
        assert_eq!(toolbar_disabled.checked, Some(false));

        let exit_en = appearance_item(false, "Exit Zen Mode").expect("Exit Zen Mode menu item");
        assert_eq!(exit_en.shortcut.as_deref(), Some("mod+alt+shift+z"));
        (exit_en.run.as_ref().expect("exit zen"))();
        assert!(!store::zen_mode_active());
        assert!(!store::distraction_free_layout());
        assert!(
            !appearance_item(false, "Enter Distraction Free Mode")
                .unwrap()
                .disabled
        );
        assert!(!appearance_item(false, "Status Bar").unwrap().disabled);
        assert_eq!(
            appearance_item(false, "Status Bar").unwrap().checked,
            Some(true)
        );
        assert!(!appearance_item(false, "Toolbar").unwrap().disabled);
        assert_eq!(
            appearance_item(false, "Toolbar").unwrap().checked,
            Some(true)
        );

        let zen_label = move || {
            let enter = nsh_core::t!("menu.zen_mode");
            let exit = nsh_core::t!("menu.exit_zen_mode");
            let action_label = nsh_core::t!("appearance.zen_mode");
            let expected = if store::zen_mode_active() {
                &exit
            } else {
                &enter
            };
            let active = appearance_item(false, expected).expect("localized zen menu item");
            let native_active =
                appearance_item(true, expected).expect("native localized zen menu item");
            assert_eq!(active.label, native_active.label);
            format!("ZenMenu:{}:{action_label}", active.label)
        };
        view()
            .flex_col()
            .child(text(zen_label))
            .child(crate::controls::secondary_button("Toggle Zen", || {
                store::toggle_zen_mode();
            }))
            .child(crate::controls::secondary_button("Lang ZhCn", || {
                store::set_ui_language(crate::LanguageOption::ZhCn);
            }))
            .child(crate::controls::secondary_button("Lang ZhTw", || {
                store::set_ui_language(crate::LanguageOption::ZhTw);
            }))
            .child(crate::controls::secondary_button("Lang Ru", || {
                store::set_ui_language(crate::LanguageOption::Ru);
            }))
            .child(crate::controls::secondary_button("Lang En", || {
                store::set_ui_language(crate::LanguageOption::En);
            }))
    }

    #[test]
    fn zen_mode_appearance_menu_syncs_labels_shortcuts_and_all_locales() -> Result<(), String> {
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<ZenModeMenuHarness>());
        config.environment.os = Os::MacOs;
        config.environment.idiom = nsh_core::platform::Idiom::Desktop;
        config.viewport = nsh_engine::Size::new(px(1160.), px(740.));
        let mut app = Headless::start(config).expect("zen mode appearance menu");
        app.wait_for("ZenMenu:Enter Zen Mode:Toggle Zen Mode")?;
        for (button, enter_expected, exit_expected) in [
            (
                "Lang ZhCn",
                "ZenMenu:进入禅模式:切换禅模式",
                "ZenMenu:退出禅模式:切换禅模式",
            ),
            (
                "Lang ZhTw",
                "ZenMenu:進入禪模式:切換禪模式",
                "ZenMenu:結束禪模式:切換禪模式",
            ),
            (
                "Lang Ru",
                "ZenMenu:Войти в режим Zen:Переключить режим Zen",
                "ZenMenu:Выйти из режима Zen:Переключить режим Zen",
            ),
            (
                "Lang En",
                "ZenMenu:Enter Zen Mode:Toggle Zen Mode",
                "ZenMenu:Exit Zen Mode:Toggle Zen Mode",
            ),
        ] {
            app.press(button)?;
            app.wait_for(enter_expected)?;
            app.press("Toggle Zen")?;
            app.wait_for(exit_expected)?;
            app.press("Toggle Zen")?;
            app.wait_for(enter_expected)?;
        }
        Ok(())
    }

    #[component]
    fn PresentationAssistantMenuHarness() -> impl IntoElement {
        crate::projects::test_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::LanguageOption::En);
        crate::plugins::initialize();
        crate::workbench::apply_keymap(Default::default());
        store::seed_plugin_editor();

        let native = menus(true);
        let custom = menus(false);
        let appearance_item = move |is_native: bool, expected: &str| {
            let items = if is_native { native() } else { custom() };
            let view_menu = items
                .into_iter()
                .find(|item| item.key == Some("menu.view"))
                .expect("View menu");
            let appearance = view_menu
                .children
                .into_iter()
                .find(|item| item.key == Some("menu.appearance"))
                .expect("Appearance submenu");
            appearance
                .children
                .into_iter()
                .find(|item| item.label == expected)
        };

        assert!((crate::workbench::action(
            "appearance.presentation_assistant"
        )
        .enabled)());
        assert_eq!(
            crate::workbench::shortcut("appearance.presentation_assistant").as_deref(),
            None
        );
        assert!(!store::presentation_assistant_enabled());

        // Present in View -> Appearance, checkable, and completely independent from Presentation Mode.
        let initial = appearance_item(false, "Presentation Assistant")
            .expect("Presentation Assistant menu item");
        assert_eq!(initial.checked, Some(false));
        assert_eq!(initial.shortcut, None);
        assert!(!initial.disabled);
        (initial.run.as_ref().expect("toggle presentation assistant"))();
        assert!(store::presentation_assistant_enabled());
        assert!(store::preferences().presentation_assistant);
        assert!(!store::presentation_mode_active());

        let checked = appearance_item(false, "Presentation Assistant")
            .expect("Checked Presentation Assistant menu item");
        assert_eq!(checked.checked, Some(true));
        let native_checked = appearance_item(true, "Presentation Assistant")
            .expect("Native Checked Presentation Assistant menu item");
        assert_eq!(native_checked.checked, Some(true));

        // User-assigned keymap override appears cleanly on the Appearance menu item.
        let mut keymap = open_deveco_core::KeymapSettings::default();
        keymap
            .overrides
            .entry(open_deveco_core::KeymapPreset::DevEco)
            .or_default()
            .insert(
                "appearance.presentation_assistant".into(),
                "ctrl+alt+p".into(),
            );
        crate::workbench::apply_keymap(keymap);
        let with_override = appearance_item(false, "Presentation Assistant")
            .expect("Overridden Presentation Assistant menu item");
        assert_eq!(with_override.shortcut.as_deref(), Some("ctrl+alt+p"));

        (appearance_item(false, "Presentation Assistant")
            .expect("Checked Presentation Assistant menu item")
            .run
            .as_ref()
            .expect("disable presentation assistant"))();
        assert!(!store::presentation_assistant_enabled());
        assert!(!store::preferences().presentation_assistant);

        let summary = move || {
            let menu_label = nsh_core::t!("menu.presentation_assistant");
            let action_label = nsh_core::t!("appearance.presentation_assistant");
            let custom_item = appearance_item(false, &menu_label).expect("custom item");
            let native_item = appearance_item(true, &menu_label).expect("native item");
            assert_eq!(custom_item.label, native_item.label);
            assert_eq!(
                custom_item.checked,
                Some(store::presentation_assistant_enabled())
            );
            format!(
                "AssistantMenu:{}:{}:{action_label}",
                custom_item.label,
                store::presentation_assistant_enabled()
            )
        };

        view()
            .flex_col()
            .child(text(summary))
            .child(crate::controls::secondary_button(
                "Toggle Assistant",
                || {
                    store::toggle_presentation_assistant();
                },
            ))
            .child(crate::controls::secondary_button("Lang ZhCn", || {
                store::set_ui_language(crate::LanguageOption::ZhCn);
            }))
            .child(crate::controls::secondary_button("Lang ZhTw", || {
                store::set_ui_language(crate::LanguageOption::ZhTw);
            }))
            .child(crate::controls::secondary_button("Lang Ru", || {
                store::set_ui_language(crate::LanguageOption::Ru);
            }))
            .child(crate::controls::secondary_button("Lang En", || {
                store::set_ui_language(crate::LanguageOption::En);
            }))
    }

    #[test]
    fn presentation_assistant_appearance_menu_syncs_check_shortcut_and_all_locales()
    -> Result<(), String> {
        let mut config =
            EngineConfig::new(nsh_testing::windowed_root::<PresentationAssistantMenuHarness>());
        config.environment.os = Os::MacOs;
        config.environment.idiom = nsh_core::platform::Idiom::Desktop;
        config.viewport = nsh_engine::Size::new(px(1160.), px(740.));
        let mut app = Headless::start(config).expect("presentation assistant appearance menu");
        app.wait_for("AssistantMenu:Presentation Assistant:false:Toggle Presentation Assistant")?;
        for (button, off_expected, on_expected) in [
            (
                "Lang ZhCn",
                "AssistantMenu:演示操作提示:false:切换演示操作提示",
                "AssistantMenu:演示操作提示:true:切换演示操作提示",
            ),
            (
                "Lang ZhTw",
                "AssistantMenu:演示操作提示:false:切換演示操作提示",
                "AssistantMenu:演示操作提示:true:切換演示操作提示",
            ),
            (
                "Lang Ru",
                "AssistantMenu:Помощник презентации:false:Переключить помощник презентации",
                "AssistantMenu:Помощник презентации:true:Переключить помощник презентации",
            ),
            (
                "Lang En",
                "AssistantMenu:Presentation Assistant:false:Toggle Presentation Assistant",
                "AssistantMenu:Presentation Assistant:true:Toggle Presentation Assistant",
            ),
        ] {
            app.press(button)?;
            app.wait_for(off_expected)?;
            app.press("Toggle Assistant")?;
            app.wait_for(on_expected)?;
            app.press("Toggle Assistant")?;
            app.wait_for(off_expected)?;
        }
        Ok(())
    }

    #[component]
    fn CompactModeMenuHarness() -> impl IntoElement {
        crate::projects::test_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::LanguageOption::En);
        crate::plugins::initialize();
        crate::workbench::apply_keymap(Default::default());
        store::seed_plugin_editor();

        let native = menus(true);
        let custom = menus(false);
        let appearance_item = move |is_native: bool, expected: &str| {
            let items = if is_native { native() } else { custom() };
            let view_menu = items
                .into_iter()
                .find(|item| item.key == Some("menu.view"))
                .expect("View menu");
            let appearance = view_menu
                .children
                .into_iter()
                .find(|item| item.key == Some("menu.appearance"))
                .expect("Appearance submenu");
            appearance
                .children
                .into_iter()
                .find(|item| item.label == expected)
        };

        assert!((crate::workbench::action("appearance.compact_mode").enabled)());
        assert_eq!(
            crate::workbench::shortcut("appearance.compact_mode").as_deref(),
            None
        );
        assert!(!store::compact_mode());

        // Present in View -> Appearance, checkable, and completely independent from Presentation/Zen Modes.
        let initial = appearance_item(false, "Compact Mode").expect("Compact Mode menu item");
        assert_eq!(initial.checked, Some(false));
        assert_eq!(initial.shortcut, None);
        assert!(!initial.disabled);
        (initial.run.as_ref().expect("toggle compact mode"))();
        assert!(store::compact_mode());
        assert!(store::preferences().compact_mode);
        assert!(!store::presentation_mode_active());
        assert!(!store::zen_mode_active());
        assert!(!store::distraction_free());

        let checked =
            appearance_item(false, "Compact Mode").expect("Checked Compact Mode menu item");
        assert_eq!(checked.checked, Some(true));
        let native_checked =
            appearance_item(true, "Compact Mode").expect("Native Checked Compact Mode menu item");
        assert_eq!(native_checked.checked, Some(true));

        // User-assigned keymap override appears cleanly on the Appearance menu item.
        let mut keymap = open_deveco_core::KeymapSettings::default();
        keymap
            .overrides
            .entry(open_deveco_core::KeymapPreset::DevEco)
            .or_default()
            .insert("appearance.compact_mode".into(), "ctrl+alt+c".into());
        crate::workbench::apply_keymap(keymap);
        let with_override =
            appearance_item(false, "Compact Mode").expect("Overridden Compact Mode menu item");
        assert_eq!(with_override.shortcut.as_deref(), Some("ctrl+alt+c"));

        (appearance_item(false, "Compact Mode")
            .expect("Checked Compact Mode menu item")
            .run
            .as_ref()
            .expect("disable compact mode"))();
        assert!(!store::compact_mode());
        assert!(!store::preferences().compact_mode);

        let summary = move || {
            let menu_label = nsh_core::t!("menu.compact_mode");
            let action_label = nsh_core::t!("appearance.compact_mode");
            let custom_item = appearance_item(false, &menu_label).expect("custom item");
            let native_item = appearance_item(true, &menu_label).expect("native item");
            assert_eq!(custom_item.label, native_item.label);
            assert_eq!(custom_item.checked, Some(store::compact_mode()));
            format!(
                "CompactMenu:{}:{}:{action_label}",
                custom_item.label,
                store::compact_mode()
            )
        };

        view()
            .flex_col()
            .child(text(summary))
            .child(crate::controls::secondary_button("Toggle Compact", || {
                store::toggle_compact_mode();
            }))
            .child(crate::controls::secondary_button("Lang ZhCn", || {
                store::set_ui_language(crate::LanguageOption::ZhCn);
            }))
            .child(crate::controls::secondary_button("Lang ZhTw", || {
                store::set_ui_language(crate::LanguageOption::ZhTw);
            }))
            .child(crate::controls::secondary_button("Lang Ru", || {
                store::set_ui_language(crate::LanguageOption::Ru);
            }))
            .child(crate::controls::secondary_button("Lang En", || {
                store::set_ui_language(crate::LanguageOption::En);
            }))
    }

    #[test]
    fn compact_mode_appearance_menu_syncs_check_shortcut_and_all_locales() -> Result<(), String> {
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<CompactModeMenuHarness>());
        config.environment.os = Os::MacOs;
        config.environment.idiom = nsh_core::platform::Idiom::Desktop;
        config.viewport = nsh_engine::Size::new(px(1160.), px(740.));
        let mut app = Headless::start(config).expect("compact mode appearance menu");
        app.wait_for("CompactMenu:Compact Mode:false:Toggle Compact Mode")?;
        for (button, off_expected, on_expected) in [
            (
                "Lang ZhCn",
                "CompactMenu:紧凑模式:false:切换紧凑模式",
                "CompactMenu:紧凑模式:true:切换紧凑模式",
            ),
            (
                "Lang ZhTw",
                "CompactMenu:緊湊模式:false:切換緊湊模式",
                "CompactMenu:緊湊模式:true:切換緊湊模式",
            ),
            (
                "Lang Ru",
                "CompactMenu:Компактный режим:false:Переключить компактный режим",
                "CompactMenu:Компактный режим:true:Переключить компактный режим",
            ),
            (
                "Lang En",
                "CompactMenu:Compact Mode:false:Toggle Compact Mode",
                "CompactMenu:Compact Mode:true:Toggle Compact Mode",
            ),
        ] {
            app.press(button)?;
            app.wait_for(off_expected)?;
            app.press("Toggle Compact")?;
            app.wait_for(on_expected)?;
            app.press("Toggle Compact")?;
            app.wait_for(off_expected)?;
        }
        Ok(())
    }

    #[component]
    fn HideActiveToolMenuHarness() -> impl IntoElement {
        use store::dock::{Mode, Tool};
        crate::projects::test_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::LanguageOption::En);
        crate::plugins::initialize();
        crate::workbench::apply_keymap(Default::default());
        store::seed_plugin_editor();

        let native = menus(true);
        let custom = menus(false);
        let hide_item = move |is_native: bool| {
            let items = if is_native { native() } else { custom() };
            let window_menu = items
                .into_iter()
                .find(|item| item.key == Some("menu.window"))
                .expect("Window menu");
            let active = window_menu
                .children
                .into_iter()
                .find(|item| item.key == Some("window.active_tool"))
                .expect("Active Tool Window menu");
            let hide = active
                .children
                .into_iter()
                .find(|item| item.key == Some("window.hide_active_tool"))
                .expect("Hide Active Tool Window menu item");
            (active.disabled, hide)
        };

        assert!(!(crate::workbench::action("window.hide_active_tool").enabled)());
        assert_eq!(
            crate::workbench::shortcut("window.hide_active_tool").as_deref(),
            Some("shift+escape")
        );

        // With Project visible on the left edge and editor focused, Active Tool Window stays
        // enabled for Hide Side Tool Windows while Hide Active Tool Window stays disabled.
        let (menu_disabled, idle) = hide_item(false);
        assert!(!menu_disabled);
        assert!(idle.disabled && idle.run.is_none());
        assert_eq!(idle.label, "Hide Active Tool Window");
        assert_eq!(idle.shortcut.as_deref(), Some("shift+escape"));
        assert_eq!(
            idle.detail.as_deref(),
            Some("Requires an active tool window")
        );

        // Open Project + Bookmarks side by side; focusing Bookmarks enables Hide Active Tool Window
        // and hiding it leaves Project visible while clearing active_tool.
        let project = Tool::Left(store::LeftToolTab::Project);
        let bookmarks = Tool::Left(store::LeftToolTab::Bookmarks);
        project.set_mode(Mode::Dock);
        bookmarks.set_mode(Mode::Dock);
        assert_eq!(store::dock::active_tool(), Some(bookmarks));

        let (menu_disabled, active) = hide_item(false);
        assert!(!menu_disabled);
        assert!(!active.disabled && active.run.is_some());
        assert!(active.detail.is_none());
        let (native_disabled, native_active) = hide_item(true);
        assert!(!native_disabled && !native_active.disabled);
        assert_eq!(active.label, native_active.label);

        (active.run.as_ref().unwrap())();
        assert!(!bookmarks.visible());
        assert!(project.visible());
        assert_eq!(store::dock::active_tool(), None);
        assert!(!hide_item(false).0);
        assert!(hide_item(false).1.disabled);
        store::dock::hide_side_tools();
        assert!(!hide_item(false).0);
        assert!(hide_item(false).1.disabled);
        bookmarks.remove();
        project.remove();
        assert!(hide_item(false).0);

        // Live keymap override reflects immediately on the menu item.
        let mut keymap = open_deveco_core::KeymapSettings::default();
        keymap
            .overrides
            .entry(open_deveco_core::KeymapPreset::DevEco)
            .or_default()
            .insert("window.hide_active_tool".into(), "ctrl+shift+h".into());
        crate::workbench::apply_keymap(keymap);
        assert_eq!(hide_item(false).1.shortcut.as_deref(), Some("ctrl+shift+h"));

        let summary = move || {
            let label = nsh_core::t!("window.hide_active_tool");
            let custom_item = hide_item(false).1;
            let native_item = hide_item(true).1;
            assert_eq!(custom_item.label, native_item.label);
            assert_eq!(custom_item.label, label);
            format!(
                "HideToolMenu:{}:{}",
                custom_item.label,
                store::dock::active_tool().is_some()
            )
        };
        view()
            .flex_col()
            .child(text(summary))
            .child(crate::controls::secondary_button("Lang ZhCn", || {
                store::set_ui_language(crate::LanguageOption::ZhCn);
            }))
            .child(crate::controls::secondary_button("Lang ZhTw", || {
                store::set_ui_language(crate::LanguageOption::ZhTw);
            }))
            .child(crate::controls::secondary_button("Lang Ru", || {
                store::set_ui_language(crate::LanguageOption::Ru);
            }))
            .child(crate::controls::secondary_button("Lang En", || {
                store::set_ui_language(crate::LanguageOption::En);
            }))
    }

    #[test]
    fn hide_active_tool_window_menu_tracks_active_tool_shortcuts_and_all_locales()
    -> Result<(), String> {
        let mut config =
            EngineConfig::new(nsh_testing::windowed_root::<HideActiveToolMenuHarness>());
        config.environment.os = Os::MacOs;
        config.environment.idiom = nsh_core::platform::Idiom::Desktop;
        config.viewport = nsh_engine::Size::new(px(1160.), px(740.));
        let mut app = Headless::start(config).expect("hide active tool menu");
        app.wait_for("HideToolMenu:Hide Active Tool Window:false")?;
        for (button, expected) in [
            ("Lang ZhCn", "HideToolMenu:隐藏活动工具窗口:false"),
            ("Lang ZhTw", "HideToolMenu:隱藏使用中工具視窗:false"),
            (
                "Lang Ru",
                "HideToolMenu:Скрыть активное окно инструментов:false",
            ),
            ("Lang En", "HideToolMenu:Hide Active Tool Window:false"),
        ] {
            app.press(button)?;
            app.wait_for(expected)?;
        }
        Ok(())
    }

    #[component]
    fn HideSideToolsMenuHarness() -> impl IntoElement {
        use store::dock::{Mode, Tool};
        crate::projects::test_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::LanguageOption::En);
        crate::plugins::initialize();
        crate::workbench::apply_keymap(Default::default());
        store::seed_plugin_editor();
        store::select_bottom_stripe_tab(store::BottomTab::Run);
        let native = menus(true);
        let custom = menus(false);
        let side_item = move |is_native: bool| {
            let items = if is_native { native() } else { custom() };
            let window_menu = items
                .into_iter()
                .find(|item| item.key == Some("menu.window"))
                .expect("Window menu");
            let active = window_menu
                .children
                .into_iter()
                .find(|item| item.key == Some("window.active_tool"))
                .expect("Active Tool Window menu");
            let view_mode = active
                .children
                .iter()
                .find(|item| item.key == Some("stripe.view_mode"))
                .expect("View Mode menu")
                .disabled;
            let hide_active = active
                .children
                .iter()
                .find(|item| item.key == Some("window.hide_active_tool"))
                .expect("Hide Active Tool Window item")
                .disabled;
            let hide_side = active
                .children
                .into_iter()
                .find(|item| item.key == Some("window.hide_side_tools"))
                .expect("Hide Side Tool Windows item");
            (active.disabled, view_mode, hide_active, hide_side)
        };

        // Editor focused with Project open -> parent menu and Hide Side Tool Windows are enabled
        // while active-only items stay disabled.
        store::dock::set_active_tool(None);
        let (menu_disabled, view_disabled, active_disabled, item) = side_item(false);
        assert!(!menu_disabled && view_disabled && active_disabled);
        assert!(!item.disabled && item.run.is_some());
        assert_eq!(item.label, "Hide Side Tool Windows");
        assert!(item.detail.is_none());
        assert!((crate::workbench::action("window.hide_side_tools").enabled)());

        // Move Terminal (bottom origin) to RightBottom so it is recognized as a side panel.
        let terminal = Tool::Bottom(store::BottomTab::Terminal);
        terminal.move_to(store::dock::Slot::RightBottom);
        let previewer = Tool::Right(store::RightPanelTab::Previewer);
        previewer.set_mode(Mode::Float);
        store::dock::set_active_tool(None);
        assert!(terminal.visible());

        // Invoke native menu item; side tools (Project + moved Terminal) hide while Run + Float stay.
        let (_, _, _, native_item) = side_item(true);
        assert_eq!(native_item.label, item.label);
        (native_item.run.as_ref().unwrap())();
        assert!(!Tool::Left(store::LeftToolTab::Project).visible());
        assert!(!terminal.visible());
        assert!(store::BottomTab::Run.visible());
        assert!(previewer.visible());

        // Once no side tools remain visible, Hide Side Tool Windows disables while parent menu
        // stays enabled until Run and Float Previewer are also closed.
        let (menu_disabled, _, _, disabled_item) = side_item(false);
        assert!(!menu_disabled);
        assert!(disabled_item.disabled && disabled_item.run.is_none());
        assert_eq!(
            disabled_item.detail.as_deref(),
            Some("Requires at least one visible side tool window")
        );
        assert!(!(crate::workbench::action("window.hide_side_tools").enabled)());
        Tool::Bottom(store::BottomTab::Run).toggle();
        previewer.toggle();
        assert!(!side_item(false).0);
        for tool in [
            Tool::Left(store::LeftToolTab::Project),
            terminal,
            previewer,
            Tool::Bottom(store::BottomTab::Run),
        ] {
            tool.remove();
        }
        assert!(side_item(false).0);

        // Keymap override updates custom and native shortcuts immediately.
        let mut keymap = open_deveco_core::KeymapSettings::default();
        keymap
            .overrides
            .entry(open_deveco_core::KeymapPreset::DevEco)
            .or_default()
            .insert("window.hide_side_tools".into(), "ctrl+shift+f11".into());
        crate::workbench::apply_keymap(keymap);
        assert_eq!(
            side_item(false).3.shortcut.as_deref(),
            Some("ctrl+shift+f11")
        );
        assert_eq!(
            side_item(true).3.shortcut.as_deref(),
            Some("ctrl+shift+f11")
        );

        let summary = move || {
            let custom_item = side_item(false).3;
            let native_item = side_item(true).3;
            assert_eq!(custom_item.label, native_item.label);
            format!(
                "HideSideMenu:{}:{}:{}",
                custom_item.label,
                custom_item.detail.as_deref().unwrap_or(""),
                store::dock::has_visible_side_tools()
            )
        };
        view()
            .flex_col()
            .child(text(summary))
            .child(crate::controls::secondary_button("Lang ZhCn", || {
                store::set_ui_language(crate::LanguageOption::ZhCn);
            }))
            .child(crate::controls::secondary_button("Lang ZhTw", || {
                store::set_ui_language(crate::LanguageOption::ZhTw);
            }))
            .child(crate::controls::secondary_button("Lang Ru", || {
                store::set_ui_language(crate::LanguageOption::Ru);
            }))
            .child(crate::controls::secondary_button("Lang En", || {
                store::set_ui_language(crate::LanguageOption::En);
            }))
    }

    #[test]
    fn hide_side_tool_windows_menu_tracks_side_slots_shortcuts_and_all_locales()
    -> Result<(), String> {
        let mut config =
            EngineConfig::new(nsh_testing::windowed_root::<HideSideToolsMenuHarness>());
        config.environment.os = Os::MacOs;
        config.environment.idiom = nsh_core::platform::Idiom::Desktop;
        config.viewport = nsh_engine::Size::new(px(1160.), px(740.));
        let mut app = Headless::start(config).expect("hide side tool windows menu");
        app.wait_for(
            "HideSideMenu:Hide Side Tool Windows:Requires at least one visible side tool window:false",
        )?;
        for (button, expected) in [
            (
                "Lang ZhCn",
                "HideSideMenu:隐藏侧边工具窗口:至少需要一个可见的侧边工具窗口:false",
            ),
            (
                "Lang ZhTw",
                "HideSideMenu:隱藏側邊工具視窗:至少需要一個可見的側邊工具視窗:false",
            ),
            (
                "Lang Ru",
                "HideSideMenu:Скрыть боковые окна инструментов:Требуется хотя бы одно видимое боковое окно инструментов:false",
            ),
            (
                "Lang En",
                "HideSideMenu:Hide Side Tool Windows:Requires at least one visible side tool window:false",
            ),
        ] {
            app.press(button)?;
            app.wait_for(expected)?;
        }
        Ok(())
    }

    #[component]
    fn HideAllToolsMenuHarness() -> impl IntoElement {
        use store::dock::{Mode, Tool};
        crate::projects::test_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        crate::plugins::initialize();
        store::seed_plugin_editor();
        crate::workbench::apply_keymap(Default::default());

        let custom = menus(false);
        let native = menus(true);
        let all_item = move |is_native: bool| {
            let items = if is_native { native() } else { custom() };
            let window_menu = items
                .into_iter()
                .find(|item| item.key == Some("menu.window"))
                .expect("Window menu");
            let active = window_menu
                .children
                .into_iter()
                .find(|item| item.key == Some("window.active_tool"))
                .expect("Active Tool Window menu");
            let hide_all = active
                .children
                .into_iter()
                .find(|item| item.key == Some("window.hide_all_tools"))
                .expect("Hide All Windows item");
            (active.disabled, hide_all)
        };

        let project = Tool::Left(store::LeftToolTab::Project);
        let terminal = Tool::Bottom(store::BottomTab::Terminal);
        terminal.set_mode(Mode::Dock);
        store::dock::set_active_tool(None);

        let (menu_disabled, hide_item) = all_item(false);
        assert!(!menu_disabled);
        assert!(!hide_item.disabled && hide_item.run.is_some());
        assert_eq!(hide_item.label, "Hide All Windows");
        assert_eq!(hide_item.shortcut.as_deref(), Some("mod+shift+f12"));
        assert!(hide_item.detail.is_none());
        assert_eq!(
            crate::workbench::action_label("window.hide_all_tools"),
            "Hide All Windows"
        );
        assert!((crate::workbench::action("window.hide_all_tools").enabled)());
        let (native_disabled, native_hide) = all_item(true);
        assert!(!native_disabled && native_hide.label == "Hide All Windows");

        // Running Hide All Windows closes visible tools and flips menu & Find Action to Restore Windows.
        (native_hide.run.as_ref().unwrap())();
        assert!(!project.visible() && !terminal.visible());
        let (restore_menu_disabled, restore_item) = all_item(false);
        assert!(!restore_menu_disabled);
        assert!(!restore_item.disabled && restore_item.run.is_some());
        assert_eq!(restore_item.label, "Restore Windows");
        assert_eq!(restore_item.shortcut.as_deref(), Some("mod+shift+f12"));
        assert!(restore_item.detail.is_none());
        assert_eq!(
            crate::workbench::action_label("window.hide_all_tools"),
            "Restore Windows"
        );
        assert_eq!(all_item(true).1.label, "Restore Windows");

        // Running Restore Windows brings tools back cleanly.
        (restore_item.run.as_ref().unwrap())();
        assert!(project.visible() && terminal.visible());
        assert_eq!(all_item(false).1.label, "Hide All Windows");

        // Closing tools without a snapshot disables Hide All Windows with detail, while parent
        // Active Tool Window remains enabled as long as a focused tool stays in MRU.
        terminal.toggle();
        store::dock::hide_side_tools();
        let (idle_disabled, idle_item) = all_item(false);
        assert!(!idle_disabled && idle_item.disabled && idle_item.run.is_none());
        assert_eq!(idle_item.label, "Hide All Windows");
        assert_eq!(
            idle_item.detail.as_deref(),
            Some("Requires at least one visible or restorable tool window")
        );
        assert!(!(crate::workbench::action("window.hide_all_tools").enabled)());

        // Keymap override updates custom and native shortcuts immediately, including while hidden.
        let mut keymap = open_deveco_core::KeymapSettings::default();
        keymap
            .overrides
            .entry(open_deveco_core::KeymapPreset::DevEco)
            .or_default()
            .insert("window.hide_all_tools".into(), "ctrl+alt+f12".into());
        crate::workbench::apply_keymap(keymap);
        assert_eq!(all_item(false).1.shortcut.as_deref(), Some("ctrl+alt+f12"));
        assert_eq!(all_item(true).1.shortcut.as_deref(), Some("ctrl+alt+f12"));

        let restore_probe = signal(false);
        let summary = move || {
            let _ = restore_probe.get();
            let custom_item = all_item(false).1;
            let native_item = all_item(true).1;
            assert_eq!(custom_item.label, native_item.label);
            format!(
                "HideAllMenu:{}:{}",
                custom_item.label,
                custom_item.detail.as_deref().unwrap_or("")
            )
        };
        view()
            .flex_col()
            .child(text(summary))
            .child(crate::controls::secondary_button(
                "Seed Restore",
                move || {
                    project.set_mode(Mode::Dock);
                    store::dock::hide_all_tools();
                    restore_probe.update(|v| *v = !*v);
                },
            ))
            .child(crate::controls::secondary_button(
                "Clear Snapshot",
                move || {
                    store::dock::restore_all_tools();
                    store::dock::hide_side_tools();
                    restore_probe.update(|v| *v = !*v);
                },
            ))
            .child(crate::controls::secondary_button("Lang ZhCn", || {
                store::set_ui_language(crate::LanguageOption::ZhCn);
            }))
            .child(crate::controls::secondary_button("Lang ZhTw", || {
                store::set_ui_language(crate::LanguageOption::ZhTw);
            }))
            .child(crate::controls::secondary_button("Lang Ru", || {
                store::set_ui_language(crate::LanguageOption::Ru);
            }))
            .child(crate::controls::secondary_button("Lang En", || {
                store::set_ui_language(crate::LanguageOption::En);
            }))
    }

    #[test]
    fn hide_all_windows_menu_tracks_restore_shortcuts_and_all_locales() -> Result<(), String> {
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<HideAllToolsMenuHarness>());
        config.environment.os = Os::MacOs;
        config.environment.idiom = nsh_core::platform::Idiom::Desktop;
        config.viewport = nsh_engine::Size::new(px(1160.), px(740.));
        let mut app = Headless::start(config).expect("hide all windows menu");
        app.wait_for(
            "HideAllMenu:Hide All Windows:Requires at least one visible or restorable tool window",
        )?;
        for (button, expected) in [
            (
                "Lang ZhCn",
                "HideAllMenu:隐藏所有窗口:至少需要一个可见或可恢复的工具窗口",
            ),
            (
                "Lang ZhTw",
                "HideAllMenu:隱藏所有視窗:至少需要一個可見或可還原的工具視窗",
            ),
            (
                "Lang Ru",
                "HideAllMenu:Скрыть все окна:Требуется хотя бы одно видимое или доступное для восстановления окно инструментов",
            ),
            (
                "Lang En",
                "HideAllMenu:Hide All Windows:Requires at least one visible or restorable tool window",
            ),
        ] {
            app.press(button)?;
            app.wait_for(expected)?;
        }

        app.press("Seed Restore")?;
        for (button, expected) in [
            ("Lang En", "HideAllMenu:Restore Windows:"),
            ("Lang ZhCn", "HideAllMenu:恢复窗口:"),
            ("Lang ZhTw", "HideAllMenu:還原視窗:"),
            ("Lang Ru", "HideAllMenu:Восстановить окна:"),
        ] {
            app.press(button)?;
            app.wait_for(expected)?;
        }
        app.press("Clear Snapshot")?;
        app.press("Lang En")?;
        app.wait_for(
            "HideAllMenu:Hide All Windows:Requires at least one visible or restorable tool window",
        )
    }

    #[component]
    fn JumpLastToolMenuHarness() -> impl IntoElement {
        use store::dock::Tool;
        crate::projects::test_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::LanguageOption::En);
        crate::plugins::initialize();
        crate::workbench::apply_keymap(Default::default());
        store::seed_plugin_editor();

        let native = menus(true);
        let custom = menus(false);
        let jump_item = move |is_native: bool| {
            let items = if is_native { native() } else { custom() };
            let window_menu = items
                .into_iter()
                .find(|item| item.key == Some("menu.window"))
                .expect("Window menu");
            let active = window_menu
                .children
                .into_iter()
                .find(|item| item.key == Some("window.active_tool"))
                .expect("Active Tool Window menu");
            let jump = active
                .children
                .into_iter()
                .find(|item| item.key == Some("window.jump_to_last_tool"))
                .expect("Jump to Last Tool Window item");
            (active.disabled, jump)
        };

        // Initially Project is open on the left edge so Active Tool Window stays enabled for
        // Hide Side / Hide All, while Jump to Last Tool Window is disabled until a tool focuses;
        // hiding Project without focusing any tool disables the submenu completely.
        let (menu_disabled, idle) = jump_item(false);
        assert!(!menu_disabled && idle.disabled && idle.run.is_none());
        assert_eq!(idle.label, "Jump to Last Tool Window");
        assert_eq!(idle.shortcut.as_deref(), Some("f12"));
        assert_eq!(
            idle.detail.as_deref(),
            Some("Requires a previously focused tool window")
        );
        assert_eq!(
            crate::workbench::action_label("window.jump_to_last_tool"),
            "Jump to Last Tool Window"
        );
        assert!(!(crate::workbench::action("window.jump_to_last_tool").enabled)());
        store::dock::hide_side_tools();
        assert!(jump_item(false).0);
        Tool::Left(store::LeftToolTab::Project).toggle();
        store::dock::set_active_tool(None);

        // VS Code preset leaves Jump to Last Tool Window unbound so F12 stays free for Go to Definition.
        let vscode_keymap = open_deveco_core::KeymapSettings {
            preset: open_deveco_core::KeymapPreset::VsCode,
            ..Default::default()
        };
        crate::workbench::apply_keymap(vscode_keymap);
        assert!(jump_item(false).1.shortcut.is_none());
        assert_eq!(
            crate::workbench::shortcut("workbench.definition").as_deref(),
            Some("f12")
        );

        // Restore DevEco preset -> F12 active; focusing A -> B -> A records MRU and survives editor focus & hide.
        crate::workbench::apply_keymap(Default::default());
        assert_eq!(jump_item(false).1.shortcut.as_deref(), Some("f12"));

        let project = Tool::Left(store::LeftToolTab::Project);
        let run = Tool::Bottom(store::BottomTab::Run);
        run.toggle();
        store::dock::set_active_tool(Some(project));
        store::dock::set_active_tool(Some(run));
        store::dock::set_active_tool(Some(project));
        store::dock::toggle_all_tools();
        assert!(!project.visible() && !run.visible());

        let (active_menu_disabled, enabled_item) = jump_item(false);
        assert!(!active_menu_disabled && !enabled_item.disabled && enabled_item.run.is_some());
        assert!(enabled_item.detail.is_none());
        assert!((crate::workbench::action("window.jump_to_last_tool").enabled)());

        // Invoking via native menu restores and activates Project (last focused).
        let (native_menu_disabled, native_item) = jump_item(true);
        assert!(!native_menu_disabled && !native_item.disabled);
        assert_eq!(native_item.label, enabled_item.label);
        (native_item.run.as_ref().unwrap())();
        assert!(project.visible() && !run.visible());
        assert_eq!(store::dock::active_tool(), Some(project));

        // Removing all MRU tools disables both Jump to Last Tool Window and Active Tool Window.
        project.remove();
        run.remove();
        let (empty_menu_disabled, empty_item) = jump_item(false);
        assert!(empty_menu_disabled && empty_item.disabled && empty_item.run.is_none());

        // Verify live keymap override reflects on custom and native menu items.
        let mut override_keymap = open_deveco_core::KeymapSettings::default();
        override_keymap
            .overrides
            .entry(open_deveco_core::KeymapPreset::DevEco)
            .or_default()
            .insert("window.jump_to_last_tool".into(), "alt+f12".into());
        crate::workbench::apply_keymap(override_keymap);
        assert_eq!(jump_item(false).1.shortcut.as_deref(), Some("alt+f12"));
        assert_eq!(jump_item(true).1.shortcut.as_deref(), Some("alt+f12"));

        // Re-seed BuildOutput so enabled locale formatting can be verified as well, then clear again for disabled locales.
        Tool::Bottom(store::BottomTab::BuildOutput).toggle();
        let probe = signal(false);
        let summary = move || {
            let _ = probe.get();
            let custom_item = jump_item(false).1;
            let native_item = jump_item(true).1;
            assert_eq!(custom_item.label, native_item.label);
            format!(
                "JumpMenu:{}:{}",
                custom_item.label,
                custom_item.detail.unwrap_or_default()
            )
        };

        view()
            .flex_col()
            .child(text(summary))
            .child(crate::controls::secondary_button("Clear MRU", move || {
                Tool::Bottom(store::BottomTab::BuildOutput).remove();
                probe.update(|v| *v = !*v);
            }))
            .child(crate::controls::secondary_button("Lang ZhCn", || {
                store::set_ui_language(crate::LanguageOption::ZhCn);
            }))
            .child(crate::controls::secondary_button("Lang ZhTw", || {
                store::set_ui_language(crate::LanguageOption::ZhTw);
            }))
            .child(crate::controls::secondary_button("Lang Ru", || {
                store::set_ui_language(crate::LanguageOption::Ru);
            }))
            .child(crate::controls::secondary_button("Lang En", || {
                store::set_ui_language(crate::LanguageOption::En);
            }))
    }

    #[test]
    fn jump_to_last_tool_menu_tracks_mru_removal_shortcuts_and_all_locales() -> Result<(), String> {
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<JumpLastToolMenuHarness>());
        config.environment.os = Os::MacOs;
        config.environment.idiom = nsh_core::platform::Idiom::Desktop;
        config.viewport = nsh_engine::Size::new(px(1160.), px(740.));
        let mut app = Headless::start(config).expect("jump to last tool menu");
        app.wait_for("JumpMenu:Jump to Last Tool Window:")?;
        for (button, expected) in [
            ("Lang ZhCn", "JumpMenu:跳转到上一个工具窗口:"),
            ("Lang ZhTw", "JumpMenu:跳到上一個工具視窗:"),
            (
                "Lang Ru",
                "JumpMenu:Перейти к последнему окну инструментов:",
            ),
            ("Lang En", "JumpMenu:Jump to Last Tool Window:"),
        ] {
            app.press(button)?;
            app.wait_for(expected)?;
        }

        app.press("Clear MRU")?;
        for (button, expected) in [
            (
                "Lang En",
                "JumpMenu:Jump to Last Tool Window:Requires a previously focused tool window",
            ),
            (
                "Lang ZhCn",
                "JumpMenu:跳转到上一个工具窗口:需要先聚焦过一个工具窗口",
            ),
            (
                "Lang ZhTw",
                "JumpMenu:跳到上一個工具視窗:需要先聚焦過一個工具視窗",
            ),
            (
                "Lang Ru",
                "JumpMenu:Перейти к последнему окну инструментов:Требуется ранее сфокусированное окно инструментов",
            ),
        ] {
            app.press(button)?;
            app.wait_for(expected)?;
        }
        Ok(())
    }

    #[component]
    fn MaximizeToolMenuHarness() -> impl IntoElement {
        use store::dock::{DockEdge, Mode, Tool};
        crate::projects::test_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::LanguageOption::En);
        crate::plugins::initialize();
        crate::workbench::apply_keymap(Default::default());
        store::seed_plugin_editor();

        let native = menus(true);
        let custom = menus(false);
        let max_item = move |is_native: bool| {
            let items = if is_native { native() } else { custom() };
            let window_menu = items
                .into_iter()
                .find(|item| item.key == Some("menu.window"))
                .expect("Window menu");
            let active = window_menu
                .children
                .into_iter()
                .find(|item| item.key == Some("window.active_tool"))
                .expect("Active Tool Window menu");
            active
                .children
                .into_iter()
                .find(|item| item.key == Some("window.maximize_tool"))
                .expect("Maximize Tool Window item")
        };

        // 1. Editor focus -> disabled with localized reason.
        store::dock::set_active_tool(None);
        let custom_idle = max_item(false);
        let native_idle = max_item(true);
        assert!(custom_idle.disabled && custom_idle.run.is_none());
        assert!(native_idle.disabled && native_idle.run.is_none());
        assert_eq!(custom_idle.label, "Maximize Tool Window");
        assert_eq!(
            custom_idle.detail.as_deref(),
            Some("Requires an active tool window")
        );
        assert_eq!(custom_idle.shortcut.as_deref(), Some("mod+shift+'"));
        assert!(!(crate::workbench::action("window.maximize_tool").enabled)());

        // 2. Focus Project (Dock) -> enabled with live shortcut; invoke maximizes & flips label to Restore Tool Window.
        let project = Tool::Left(store::LeftToolTab::Project);
        let terminal = Tool::Bottom(store::BottomTab::Terminal);
        terminal.set_mode(Mode::Dock);
        store::dock::set_active_tool(Some(project));
        let custom_ready = max_item(false);
        let native_ready = max_item(true);
        assert!(!custom_ready.disabled && custom_ready.detail.is_none());
        assert_eq!(custom_ready.shortcut.as_deref(), Some("mod+shift+'"));
        assert_eq!(native_ready.shortcut.as_deref(), Some("mod+shift+'"));
        assert!((crate::workbench::action("window.maximize_tool").enabled)());

        (native_ready.run.as_ref().unwrap())();
        assert_eq!(store::dock::maximized_edge(), Some(DockEdge::Left));
        let restore_item = max_item(false);
        assert_eq!(restore_item.label, "Restore Tool Window");
        assert_eq!(max_item(true).label, "Restore Tool Window");
        assert_eq!(
            crate::workbench::action_label("window.maximize_tool"),
            "Restore Tool Window"
        );
        (restore_item.run.as_ref().unwrap())();
        assert_eq!(store::dock::maximized_edge(), None);
        assert_eq!(max_item(false).label, "Maximize Tool Window");
        assert_eq!(
            crate::workbench::action_label("window.maximize_tool"),
            "Maximize Tool Window"
        );

        // 3. Switching active tool to DockUnpinned keeps enabled; Undock/Float/Window disable with detached detail.
        terminal.set_mode(Mode::DockUnpinned);
        store::dock::set_active_tool(Some(terminal));
        assert!(!max_item(false).disabled);
        for mode in [Mode::Undock, Mode::Float, Mode::Window] {
            terminal.set_mode(mode);
            let item = max_item(false);
            assert!(item.disabled && item.run.is_none());
            assert_eq!(
                item.detail.as_deref(),
                Some("Dock the tool window to maximize it")
            );
        }
        terminal.set_mode(Mode::Dock);
        store::dock::set_active_tool(None);

        // 4. Keymap override updates both custom and native menu items live.
        let mut keymap = open_deveco_core::KeymapSettings::default();
        keymap
            .overrides
            .entry(open_deveco_core::KeymapPreset::DevEco)
            .or_default()
            .insert("window.maximize_tool".into(), "ctrl+alt+m".into());
        crate::workbench::apply_keymap(keymap);
        assert_eq!(max_item(false).shortcut.as_deref(), Some("ctrl+alt+m"));
        assert_eq!(max_item(true).shortcut.as_deref(), Some("ctrl+alt+m"));

        // Reactive probe across modes & all 4 locales.
        let probe = signal(0u32);
        let summary = move || {
            let _ = probe.get();
            let c = max_item(false);
            let n = max_item(true);
            assert_eq!(c.label, n.label);
            assert_eq!(c.detail, n.detail);
            assert_eq!(c.disabled, n.disabled);
            assert_eq!(c.disabled, c.run.is_none());
            assert_eq!(n.disabled, n.run.is_none());
            assert_eq!(
                c.label,
                crate::workbench::action_label("window.maximize_tool")
            );
            format!(
                "MaxMenu:{}:{}:{}:{}",
                c.disabled,
                c.label,
                c.detail.as_deref().unwrap_or(""),
                c.shortcut.as_deref().unwrap_or("")
            )
        };

        view()
            .flex_col()
            .child(text(summary))
            .child(crate::controls::secondary_button(
                "Focus Project",
                move || {
                    project.set_mode(Mode::Dock);
                    store::dock::set_active_tool(Some(project));
                    probe.update(|v| *v += 1);
                },
            ))
            .child(crate::controls::secondary_button(
                "Toggle Distraction Free",
                move || {
                    crate::store::toggle_distraction_free();
                    probe.update(|v| *v += 1);
                },
            ))
            .child(crate::controls::secondary_button(
                "Focus Editor",
                move || {
                    store::dock::set_active_tool(None);
                    probe.update(|v| *v += 1);
                },
            ))
            .child(crate::controls::secondary_button(
                "Maximize Active",
                move || {
                    store::dock::toggle_maximize_active_tool();
                    probe.update(|v| *v += 1);
                },
            ))
            .child(crate::controls::secondary_button(
                "Float Active",
                move || {
                    project.set_mode(Mode::Float);
                    store::dock::set_active_tool(Some(project));
                    probe.update(|v| *v += 1);
                },
            ))
            .child(crate::controls::secondary_button("Lang ZhCn", || {
                store::set_ui_language(crate::LanguageOption::ZhCn);
            }))
            .child(crate::controls::secondary_button("Lang ZhTw", || {
                store::set_ui_language(crate::LanguageOption::ZhTw);
            }))
            .child(crate::controls::secondary_button("Lang Ru", || {
                store::set_ui_language(crate::LanguageOption::Ru);
            }))
            .child(crate::controls::secondary_button("Lang En", || {
                store::set_ui_language(crate::LanguageOption::En);
            }))
    }

    #[test]
    fn maximize_tool_window_menu_tracks_active_tool_shortcuts_modes_and_all_locales()
    -> Result<(), String> {
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<MaximizeToolMenuHarness>());
        config.environment.os = Os::MacOs;
        config.environment.idiom = nsh_core::platform::Idiom::Desktop;
        config.viewport = nsh_engine::Size::new(px(1160.), px(740.));
        let mut app = Headless::start(config).expect("maximize tool window menu");

        // Wait for the initial frame before dispatching button clicks.
        app.wait_for(
            "MaxMenu:true:Maximize Tool Window:Requires an active tool window:ctrl+alt+m",
        )?;

        // Docked active project -> Maximize / Restore labels across all 4 locales.
        app.press("Focus Project")?;
        for (button, expected) in [
            ("Lang En", "MaxMenu:false:Maximize Tool Window::ctrl+alt+m"),
            ("Lang ZhCn", "MaxMenu:false:最大化工具窗口::ctrl+alt+m"),
            ("Lang ZhTw", "MaxMenu:false:最大化工具視窗::ctrl+alt+m"),
            (
                "Lang Ru",
                "MaxMenu:false:Развернуть окно инструмента::ctrl+alt+m",
            ),
        ] {
            app.press(button)?;
            app.wait_for(expected)?;
        }

        // Distraction Free mode keeps active tool recorded internally while disabling menu items.
        app.press("Toggle Distraction Free")?;
        app.press("Lang En")?;
        app.wait_for(
            "MaxMenu:true:Maximize Tool Window:Requires an active tool window:ctrl+alt+m",
        )?;
        app.press("Toggle Distraction Free")?;
        app.wait_for("MaxMenu:false:Maximize Tool Window::ctrl+alt+m")?;

        app.press("Maximize Active")?;
        for (button, expected) in [
            ("Lang En", "MaxMenu:false:Restore Tool Window::ctrl+alt+m"),
            ("Lang ZhCn", "MaxMenu:false:恢复工具窗口::ctrl+alt+m"),
            ("Lang ZhTw", "MaxMenu:false:還原工具視窗::ctrl+alt+m"),
            (
                "Lang Ru",
                "MaxMenu:false:Восстановить окно инструмента::ctrl+alt+m",
            ),
        ] {
            app.press(button)?;
            app.wait_for(expected)?;
        }

        // Detached tool -> unavailable detail across all 4 locales.
        app.press("Float Active")?;
        for (button, expected) in [
            (
                "Lang En",
                "MaxMenu:true:Maximize Tool Window:Dock the tool window to maximize it:ctrl+alt+m",
            ),
            (
                "Lang ZhCn",
                "MaxMenu:true:最大化工具窗口:请先停靠工具窗口再最大化:ctrl+alt+m",
            ),
            (
                "Lang ZhTw",
                "MaxMenu:true:最大化工具視窗:請先停靠工具視窗再最大化:ctrl+alt+m",
            ),
            (
                "Lang Ru",
                "MaxMenu:true:Развернуть окно инструмента:Закрепите окно инструментов, чтобы развернуть его:ctrl+alt+m",
            ),
        ] {
            app.press(button)?;
            app.wait_for(expected)?;
        }

        // Editor focus -> inactive detail across all 4 locales.
        app.press("Focus Editor")?;
        for (button, expected) in [
            (
                "Lang En",
                "MaxMenu:true:Maximize Tool Window:Requires an active tool window:ctrl+alt+m",
            ),
            (
                "Lang ZhCn",
                "MaxMenu:true:最大化工具窗口:需要活动工具窗口:ctrl+alt+m",
            ),
            (
                "Lang ZhTw",
                "MaxMenu:true:最大化工具視窗:需要使用中工具視窗:ctrl+alt+m",
            ),
            (
                "Lang Ru",
                "MaxMenu:true:Развернуть окно инструмента:Требуется активное окно инструментов:ctrl+alt+m",
            ),
        ] {
            app.press(button)?;
            app.wait_for(expected)?;
        }
        Ok(())
    }

    #[component]
    fn MoveToMenuHarness() -> impl IntoElement {
        use store::dock::{LOCATIONS, Mode, Slot, Tool};
        crate::projects::test_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::LanguageOption::En);
        crate::plugins::initialize();
        crate::workbench::apply_keymap(Default::default());
        store::seed_plugin_editor();

        let native = menus(true);
        let custom = menus(false);
        let move_menu = move |is_native: bool| {
            let items = if is_native { native() } else { custom() };
            let window_menu = items
                .into_iter()
                .find(|item| item.key == Some("menu.window"))
                .expect("Window menu");
            let active = window_menu
                .children
                .into_iter()
                .find(|item| item.key == Some("window.active_tool"))
                .expect("Active Tool Window menu");
            active
                .children
                .into_iter()
                .find(|item| item.key == Some("stripe.move_to"))
                .expect("Move to submenu")
        };

        // 1. Editor focused -> Move to submenu and all 6 slot children are disabled with run == None.
        let idle_custom = move_menu(false);
        let idle_native = move_menu(true);
        assert!(idle_custom.disabled && idle_native.disabled);
        assert_eq!(idle_custom.label, "Move to");
        assert_eq!(idle_native.label, "Move to");
        assert_eq!(
            idle_custom
                .children
                .iter()
                .map(|c| c.key.unwrap())
                .collect::<Vec<_>>(),
            [
                "window.move_to_left_top",
                "window.move_to_left_bottom",
                "window.move_to_bottom_left",
                "window.move_to_bottom_right",
                "window.move_to_right_bottom",
                "window.move_to_right_top",
            ]
        );
        assert_eq!(
            idle_custom
                .children
                .iter()
                .map(|c| (c.label.as_str(), c.disabled, c.run.is_none()))
                .collect::<Vec<_>>(),
            [
                ("Left Top", true, true),
                ("Left Bottom", true, true),
                ("Bottom Left", true, true),
                ("Bottom Right", true, true),
                ("Right Bottom", true, true),
                ("Right Top", true, true),
            ]
        );
        for (slot, _) in LOCATIONS {
            assert!(!(crate::workbench::action(
                store::dock::move_to_action_key(slot)
            )
            .enabled)());
        }

        // 2. Focus Bookmarks -> Move to submenu enables, current slot disables, other 5 slots move cleanly.
        let bookmarks = Tool::Left(store::LeftToolTab::Bookmarks);
        bookmarks.set_mode(Mode::Dock);
        let mut sequence = [
            Slot::LeftTop,
            Slot::LeftBottom,
            Slot::BottomLeft,
            Slot::BottomRight,
            Slot::RightBottom,
            Slot::RightTop,
            Slot::LeftTop,
        ]
        .into_iter();
        let initial_target = sequence.next().unwrap();
        let first_menu = move_menu(false);
        assert!(!first_menu.disabled);
        let initial_idx = LOCATIONS
            .iter()
            .position(|(s, _)| *s == bookmarks.slot())
            .unwrap();
        assert!(first_menu.children[initial_idx].disabled);
        assert!(first_menu.children[initial_idx].run.is_none());

        for target in std::iter::once(initial_target).chain(sequence) {
            if bookmarks.slot() == target {
                continue;
            }
            let target_key = store::dock::move_to_action_key(target);
            let menu_now = move_menu(false);
            let item = menu_now
                .children
                .iter()
                .find(|c| c.key == Some(target_key))
                .expect("target move slot item");
            assert!(!item.disabled && item.run.is_some());
            (item.run.as_ref().unwrap())();

            assert_eq!(bookmarks.slot(), target);
            assert!(bookmarks.visible());
            assert_eq!(bookmarks.mode(), Mode::Dock);
            assert_eq!(store::dock::active_tool(), Some(bookmarks));

            let updated_custom = move_menu(false);
            let updated_native = move_menu(true);
            for (i, (slot, _)) in LOCATIONS.iter().enumerate() {
                let is_current = *slot == target;
                assert_eq!(updated_custom.children[i].disabled, is_current);
                assert_eq!(updated_custom.children[i].run.is_none(), is_current);
                assert_eq!(updated_native.children[i].disabled, is_current);
                assert_eq!(updated_native.children[i].run.is_none(), is_current);
                assert_eq!(
                    (crate::workbench::action(store::dock::move_to_action_key(*slot)).enabled)(),
                    !is_current
                );
            }
        }

        // 3. Returning focus to Editor disables Move to submenu; re-focusing Bookmarks + Distraction Free
        // disables both custom & native Move to submenus cleanly without changing slot.
        store::dock::set_active_tool(None);
        assert!(move_menu(false).disabled && move_menu(true).disabled);
        store::dock::set_active_tool(Some(bookmarks));
        assert!(!move_menu(false).disabled);
        crate::store::toggle_distraction_free();
        assert!(move_menu(false).disabled && move_menu(true).disabled);
        assert!(!(crate::workbench::action("window.move_to_right_top").enabled)());
        crate::store::toggle_distraction_free();
        assert!(!move_menu(false).disabled);

        // 4. Custom keymap override reflects immediately on custom & native Move to sub-items.
        let mut override_keymap = open_deveco_core::KeymapSettings::default();
        override_keymap
            .overrides
            .entry(open_deveco_core::KeymapPreset::DevEco)
            .or_default()
            .insert("window.move_to_right_top".into(), "alt+shift+r".into());
        crate::workbench::apply_keymap(override_keymap);
        assert_eq!(
            move_menu(false)
                .children
                .last()
                .unwrap()
                .shortcut
                .as_deref(),
            Some("alt+shift+r")
        );
        assert_eq!(
            move_menu(true).children.last().unwrap().shortcut.as_deref(),
            Some("alt+shift+r")
        );

        let probe = signal(false);
        let summary = move || {
            let _ = probe.get();
            let custom_sub = move_menu(false);
            let native_sub = move_menu(true);
            assert_eq!(custom_sub.label, native_sub.label);
            let labels = custom_sub
                .children
                .iter()
                .map(|c| c.label.as_str())
                .collect::<Vec<_>>()
                .join(",");
            format!(
                "MoveTo:{}:{}:{}:{labels}",
                custom_sub.disabled,
                custom_sub.label,
                crate::workbench::action_label("window.move_to_right_top"),
            )
        };

        view()
            .flex_col()
            .child(text(summary))
            .child(crate::controls::secondary_button(
                "Focus Editor",
                move || {
                    store::dock::set_active_tool(None);
                    probe.update(|v| *v = !*v);
                },
            ))
            .child(crate::controls::secondary_button("Focus BM", move || {
                store::dock::set_active_tool(Some(bookmarks));
                probe.update(|v| *v = !*v);
            }))
            .child(crate::controls::secondary_button("Lang ZhCn", || {
                store::set_ui_language(crate::LanguageOption::ZhCn);
            }))
            .child(crate::controls::secondary_button("Lang ZhTw", || {
                store::set_ui_language(crate::LanguageOption::ZhTw);
            }))
            .child(crate::controls::secondary_button("Lang Ru", || {
                store::set_ui_language(crate::LanguageOption::Ru);
            }))
            .child(crate::controls::secondary_button("Lang En", || {
                store::set_ui_language(crate::LanguageOption::En);
            }))
    }

    #[test]
    fn move_to_menu_tracks_six_slots_disables_current_editor_distraction_free_and_all_locales()
    -> Result<(), String> {
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<MoveToMenuHarness>());
        config.environment.os = Os::MacOs;
        config.environment.idiom = nsh_core::platform::Idiom::Desktop;
        config.viewport = nsh_engine::Size::new(px(1160.), px(740.));
        let mut app = Headless::start(config).expect("move to menu");
        app.wait_for(
            "MoveTo:false:Move to:Move to Right Top:Left Top,Left Bottom,Bottom Left,Bottom Right,Right Bottom,Right Top",
        )?;
        for (button, expected) in [
            (
                "Lang ZhCn",
                "MoveTo:false:移动至:移动至右上:左上,左下,底部左侧,底部右侧,右下,右上",
            ),
            (
                "Lang ZhTw",
                "MoveTo:false:移至:移至右上:左上,左下,底部左側,底部右側,右下,右上",
            ),
            (
                "Lang Ru",
                "MoveTo:false:Переместить в:Переместить в: Справа вверху:Слева вверху,Слева внизу,Снизу слева,Снизу справа,Справа внизу,Справа вверху",
            ),
            (
                "Lang En",
                "MoveTo:false:Move to:Move to Right Top:Left Top,Left Bottom,Bottom Left,Bottom Right,Right Bottom,Right Top",
            ),
        ] {
            app.press(button)?;
            app.wait_for(expected)?;
        }
        app.press("Focus Editor")?;
        app.wait_for(
            "MoveTo:true:Move to:Move to Right Top:Left Top,Left Bottom,Bottom Left,Bottom Right,Right Bottom,Right Top",
        )?;
        app.press("Focus BM")?;
        app.wait_for(
            "MoveTo:false:Move to:Move to Right Top:Left Top,Left Bottom,Bottom Left,Bottom Right,Right Bottom,Right Top",
        )?;
        Ok(())
    }

    #[component]
    fn SplitOrientationMenuHarness() -> impl IntoElement {
        crate::projects::test_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        crate::plugins::initialize();
        crate::workbench::apply_keymap(Default::default());
        store::seed_plugin_editor();

        let label = tr_string("editor.change_splitter_orientation")();
        let item = |nested: bool| {
            let window = menus(false)()
                .into_iter()
                .find(|item| item.key == Some("menu.window"))
                .expect("Window menu");
            let items = if nested {
                window
                    .children
                    .into_iter()
                    .find(|item| item.key == Some("settings.editor_tabs"))
                    .expect("Editor Tabs menu")
                    .children
            } else {
                window.children
            };
            items
                .into_iter()
                .find(|item| item.label == label)
                .expect("Change Splitter Orientation item")
        };

        assert!(!(crate::workbench::action(
            "editor.change_splitter_orientation"
        )
        .enabled)());
        for nested in [false, true] {
            let idle = item(nested);
            assert_eq!(idle.label, label);
            assert!(idle.disabled && idle.run.is_none());
            assert_eq!(idle.shortcut.as_deref(), Some("mod+alt+\\"));
        }

        store::split_tab(0, store::SplitDirection::Right);
        assert_eq!(store::split_mode(), Some(store::SplitDirection::Right));
        assert_eq!(store::editor_group_count(), 2);
        assert!((crate::workbench::action(
            "editor.change_splitter_orientation"
        )
        .enabled)());
        let direct = item(false);
        assert!(!direct.disabled && direct.run.is_some());
        assert_eq!(direct.shortcut.as_deref(), Some("mod+alt+\\"));
        (direct.run.as_ref().expect("rotate orientation"))();
        assert_eq!(store::split_mode(), Some(store::SplitDirection::Down));
        assert_eq!(store::editor_group_count(), 2);

        let mut prefs = crate::workbench::settings();
        prefs.overrides.entry(prefs.preset).or_default().insert(
            "editor.change_splitter_orientation".into(),
            "ctrl+alt+o".into(),
        );
        crate::workbench::apply_keymap(prefs);
        assert_eq!(item(false).shortcut.as_deref(), Some("ctrl+alt+o"));
        assert_eq!(item(true).shortcut.as_deref(), Some("ctrl+alt+o"));
        let nested = item(true);
        assert!(!nested.disabled);
        (nested.run.as_ref().expect("rotate orientation"))();
        assert_eq!(store::split_mode(), Some(store::SplitDirection::Right));
        assert_eq!(store::editor_group_count(), 2);

        store::close_split();
        crate::workbench::apply_keymap(Default::default());
        assert_eq!(store::editor_group_count(), 1);
        let idle = item(false);
        assert!(idle.disabled && idle.run.is_none());
        view().child(text("Split orientation menu"))
    }

    #[test]
    fn split_orientation_menu_tracks_split_availability_and_shortcut() -> Result<(), String> {
        let config = EngineConfig::new(nsh_testing::windowed_root::<SplitOrientationMenuHarness>());
        Headless::start(config)
            .expect("split orientation menu")
            .wait_for("Split orientation menu")
    }

    #[component]
    fn PowerSaveMenuHarness() -> impl IntoElement {
        crate::projects::test_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::LanguageOption::En);
        crate::plugins::initialize();
        crate::workbench::apply_keymap(Default::default());
        store::seed_plugin_editor();

        let native = menus(true);
        let custom = menus(false);
        let file_item = move |is_native: bool, expected_key: &str| {
            let items = if is_native { native() } else { custom() };
            let file = items
                .into_iter()
                .find(|item| item.key == Some("menu.file"))
                .expect("File menu");
            let item = file
                .children
                .into_iter()
                .find(|item| item.key == Some("menu.power_save"))
                .expect("Power Save Mode menu item");
            assert_eq!(item.label, expected_key);
            item
        };

        let action = crate::workbench::action("menu.power_save");
        assert!((action.enabled)());
        assert_eq!(action.group, "menu.file");
        assert_eq!(
            crate::workbench::action_label("menu.power_save"),
            "Power Save Mode"
        );
        assert!(!store::power_save_mode());

        let initial = file_item(false, "Power Save Mode");
        assert_eq!(initial.checked, Some(false));
        assert_eq!(initial.shortcut, None);
        assert!(!initial.disabled);
        assert!(
            initial
                .detail
                .as_deref()
                .is_some_and(|detail| detail.contains("automatic document analysis"))
        );
        (initial.run.as_ref().expect("enable power save"))();
        assert!(store::power_save_mode());
        assert!(store::preferences().power_save_mode);

        let checked = file_item(false, "Power Save Mode");
        assert_eq!(checked.checked, Some(true));
        let native_checked = file_item(true, "Power Save Mode");
        assert_eq!(native_checked.checked, Some(true));

        // The customize list exposes the status bar option independently of
        // emulator power controls.
        assert!(
            crate::editor::status::StatusWidget::ALL
                .contains(&crate::editor::status::StatusWidget::PowerSave)
        );
        assert_eq!(
            crate::editor::status::StatusWidget::PowerSave.key(),
            "status_bar.power_save"
        );

        (checked.run.as_ref().expect("disable power save"))();
        assert!(!store::power_save_mode());
        assert!(!store::preferences().power_save_mode);
        view().child(text("PowerSaveMenu"))
    }

    #[component]
    fn SplitterNavigationMenuHarness() -> impl IntoElement {
        crate::projects::test_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::LanguageOption::En);
        crate::plugins::initialize();
        crate::workbench::apply_keymap(Default::default());
        store::seed_test_files(&[
            ("A.ets", "alpha", false, false),
            ("B.ets", "beta", false, false),
        ]);
        store::select_file(0);
        let window_item = |key: &'static str| {
            menus(false)()
                .into_iter()
                .find(|item| item.key == Some("menu.window"))
                .expect("Window menu")
                .children
                .into_iter()
                .find(|item| item.key == Some(key))
                .unwrap_or_else(|| panic!("missing Window menu item {key}"))
        };
        let tab_item = |key: &'static str| {
            window_item("settings.editor_tabs")
                .children
                .into_iter()
                .find(|item| item.key == Some(key))
                .unwrap_or_else(|| panic!("missing Editor Tabs item {key}"))
        };
        let before = window_item("editor.previous_splitter");
        assert_eq!(before.label, "Go to Previous Splitter");
        assert!(before.disabled && before.run.is_none());
        let before_next = tab_item("editor.next_splitter");
        assert_eq!(before_next.label, "Go to Next Splitter");
        assert!(before_next.disabled && before_next.run.is_none());
        assert!(!store::can_cycle_groups());
        assert!(!(crate::workbench::action("editor.previous_splitter").enabled)());
        assert!(!(crate::workbench::action("editor.next_splitter").enabled)());

        store::split_and_move_tab(1, store::GroupId::PRIMARY, store::SplitDirection::Right);
        assert!(store::can_cycle_groups());
        assert!((crate::workbench::action("editor.previous_splitter").enabled)());
        assert!((crate::workbench::action("editor.next_splitter").enabled)());
        let previous = window_item("editor.previous_splitter");
        let next = tab_item("editor.next_splitter");
        assert_eq!(previous.label, "Go to Previous Splitter");
        assert_eq!(next.label, "Go to Next Splitter");
        assert!(!previous.disabled && previous.run.is_some());
        assert!(!next.disabled && next.run.is_some());
        assert_eq!(
            previous.shortcut.as_deref(),
            crate::workbench::shortcut("editor.previous_splitter").as_deref()
        );
        assert_eq!(
            next.shortcut.as_deref(),
            crate::workbench::shortcut("editor.next_splitter").as_deref()
        );
        assert_eq!(store::focused_group(), store::GroupId::SPLIT);
        (previous.run.as_ref().unwrap())();
        assert_eq!(store::focused_group(), store::GroupId::PRIMARY);
        assert_eq!(store::group_tabs(store::GroupId::PRIMARY), vec![0]);
        assert_eq!(store::group_tabs(store::GroupId::SPLIT), vec![1]);
        (next.run.as_ref().unwrap())();
        assert_eq!(store::focused_group(), store::GroupId::SPLIT);
        view().child(text("SplitterNavigationMenu"))
    }

    #[test]
    fn splitter_navigation_menu_and_actions_disable_with_one_group() -> Result<(), String> {
        let mut config =
            EngineConfig::new(nsh_testing::windowed_root::<SplitterNavigationMenuHarness>());
        config.environment.os = Os::MacOs;
        config.environment.idiom = nsh_core::platform::Idiom::Desktop;
        config.viewport = nsh_engine::Size::new(px(1160.), px(740.));
        let mut app = Headless::start(config).expect("splitter navigation menu");
        app.wait_for("SplitterNavigationMenu")?;
        Ok(())
    }

    #[component]
    fn PinTabMenuHarness() -> impl IntoElement {
        crate::projects::test_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        crate::plugins::initialize();
        crate::workbench::apply_keymap(Default::default());
        store::seed_test_files(&[]);

        let pin_item = || {
            menus(false)()
                .into_iter()
                .find(|item| item.key == Some("menu.window"))
                .expect("Window menu")
                .children
                .into_iter()
                .find(|item| item.key == Some("settings.editor_tabs"))
                .expect("Editor Tabs menu")
                .children
                .into_iter()
                .find(|item| item.key == Some("tab_menu.pin_tab"))
                .expect("Pin Tab item")
        };

        let idle = pin_item();
        assert_eq!(idle.label, "Pin Tab");
        assert!(idle.disabled && idle.run.is_none());
        assert_eq!(idle.checked, None);

        store::seed_test_files(&[
            ("A.ets", "alpha", false, false),
            ("B.ets", "beta", false, false),
        ]);
        store::select_file(0);

        let pin = pin_item();
        assert_eq!(pin.label, "Pin Tab");
        assert!(!pin.disabled && pin.run.is_some());
        (pin.run.as_ref().expect("pin active tab"))();
        assert!(store::is_tab_pinned(0));
        assert_eq!(store::open_tabs(), vec![0, 1]);
        let unpin = pin_item();
        assert_eq!(unpin.label, "Unpin Tab");
        assert!(!unpin.disabled && unpin.run.is_some());
        (unpin.run.as_ref().expect("unpin active tab"))();
        assert!(!store::is_tab_pinned(0));
        assert_eq!(pin_item().label, "Pin Tab");

        store::split_and_move_tab(1, store::GroupId::PRIMARY, store::SplitDirection::Right);
        assert_eq!(store::focused_group(), store::GroupId::SPLIT);
        assert_eq!(store::active_file_index(), Some(1));
        assert_eq!(store::group_tabs(store::GroupId::PRIMARY), vec![0]);
        assert_eq!(store::group_tabs(store::GroupId::SPLIT), vec![1]);

        let split_pin = pin_item();
        assert_eq!(split_pin.label, "Pin Tab");
        assert!(!split_pin.disabled && split_pin.run.is_some());
        (split_pin.run.as_ref().expect("pin split tab"))();
        assert!(store::is_tab_pinned(1));
        assert_eq!(pin_item().label, "Unpin Tab");

        store::focus_group(store::GroupId::PRIMARY);
        assert_eq!(store::active_file_index(), Some(0));
        let primary_pin = pin_item();
        assert_eq!(primary_pin.label, "Pin Tab");
        assert!(!primary_pin.disabled && primary_pin.run.is_some());
        (primary_pin.run.as_ref().expect("pin primary tab"))();
        assert!(store::is_tab_pinned(0));
        assert_eq!(pin_item().label, "Unpin Tab");

        store::focus_group(store::GroupId::SPLIT);
        assert_eq!(store::active_file_index(), Some(1));
        let split_unpin = pin_item();
        assert_eq!(split_unpin.label, "Unpin Tab");
        assert!(!split_unpin.disabled && split_unpin.run.is_some());
        (split_unpin.run.as_ref().expect("unpin split tab"))();
        assert!(!store::is_tab_pinned(1));
        assert_eq!(pin_item().label, "Pin Tab");

        store::focus_group(store::GroupId::PRIMARY);
        assert_eq!(store::active_file_index(), Some(0));
        assert!(store::is_tab_pinned(0));
        assert_eq!(pin_item().label, "Unpin Tab");
        assert!(!pin_item().disabled);

        let active_editor_pin = menus(false)()
            .into_iter()
            .find(|item| item.key == Some("menu.view"))
            .and_then(|view| {
                view.children
                    .into_iter()
                    .find(|item| item.key == Some("menu.active_editor"))
            })
            .and_then(|menu| {
                menu.children
                    .into_iter()
                    .find(|item| item.key == Some("tab_menu.pin_tab"))
            });
        if let Some(item) = active_editor_pin {
            assert_eq!(item.label, "Unpin Tab");
            assert!(!item.disabled && item.run.is_some());
        }

        text("Pin tab menu")
    }

    #[test]
    fn pin_tab_menu_toggles_active_group_tab_state_and_labels() -> Result<(), String> {
        let config = EngineConfig::new(nsh_testing::windowed_root::<PinTabMenuHarness>());
        Headless::start(config)
            .expect("pin tab menu")
            .wait_for("Pin tab menu")
    }

    #[test]
    fn file_menu_power_save_toggle_is_checkable_searchable_and_persisted() -> Result<(), String> {
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<PowerSaveMenuHarness>());
        config.environment.os = Os::MacOs;
        config.environment.idiom = nsh_core::platform::Idiom::Desktop;
        config.viewport = nsh_engine::Size::new(px(1160.), px(740.));
        let mut app = Headless::start(config).expect("power save menu");
        app.wait_for("PowerSaveMenu")?;
        Ok(())
    }

    #[component]
    fn EditorMaximizeMenuHarness() -> impl IntoElement {
        use store::SplitDirection;
        crate::projects::test_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::LanguageOption::En);
        crate::plugins::initialize();
        crate::workbench::apply_keymap(Default::default());
        store::seed_plugin_editor();

        let probe = signal(0u32);
        let summary = move || {
            let _ = probe.get();
            let items = menus(false)();
            let window = items
                .iter()
                .find(|item| item.key == Some("menu.window"))
                .expect("Window menu");
            let main = window
                .children
                .iter()
                .find(|item| item.key == Some("editor.maximize"))
                .expect("Window maximize item");
            let tabs = window
                .children
                .iter()
                .find(|item| item.key == Some("settings.editor_tabs"))
                .and_then(|menu| {
                    menu.children
                        .iter()
                        .find(|item| item.key == Some("editor.maximize"))
                })
                .expect("Editor Tabs maximize item");
            let editor = items
                .iter()
                .find(|item| item.key == Some("menu.view"))
                .and_then(|menu| {
                    menu.children
                        .iter()
                        .find(|item| item.key == Some("menu.active_editor"))
                })
                .and_then(|menu| {
                    menu.children
                        .iter()
                        .find(|item| item.key == Some("editor.maximize"))
                })
                .expect("Active Editor maximize item");
            assert_eq!(main.label, tabs.label);
            assert_eq!(main.label, editor.label);
            assert_eq!(main.disabled, tabs.disabled);
            assert_eq!(main.disabled, editor.disabled);
            assert_eq!(main.disabled, main.run.is_none());
            assert_eq!(
                main.label,
                crate::workbench::action_label("editor.maximize")
            );
            format!(
                "MaxEditorMenu:{}:{}:{}:{}",
                main.label,
                main.disabled,
                main.run.is_some(),
                store::editor_group_maximized()
            )
        };

        view()
            .flex_col()
            .child(text(summary))
            .child(crate::controls::secondary_button(
                "Split Right",
                move || {
                    if let Some(index) = store::active_file_index() {
                        store::split_tab(index, SplitDirection::Right);
                    }
                    probe.update(|value| *value += 1);
                },
            ))
            .child(crate::controls::secondary_button(
                "Toggle Maximize",
                move || {
                    (crate::workbench::action("editor.maximize").run)();
                    probe.update(|value| *value += 1);
                },
            ))
            .child(crate::controls::secondary_button(
                "Close Group",
                move || {
                    store::close_editor_group(store::focused_group());
                    probe.update(|value| *value += 1);
                },
            ))
            .child(crate::controls::secondary_button("Lang ZhCn", || {
                store::set_ui_language(crate::LanguageOption::ZhCn);
            }))
            .child(crate::controls::secondary_button("Lang ZhTw", || {
                store::set_ui_language(crate::LanguageOption::ZhTw);
            }))
            .child(crate::controls::secondary_button("Lang Ru", || {
                store::set_ui_language(crate::LanguageOption::Ru);
            }))
            .child(crate::controls::secondary_button("Lang En", || {
                store::set_ui_language(crate::LanguageOption::En);
            }))
    }

    #[test]
    fn editor_maximize_menu_toggles_label_enabled_state_and_all_locales() -> Result<(), String> {
        let mut config =
            EngineConfig::new(nsh_testing::windowed_root::<EditorMaximizeMenuHarness>());
        config.environment.os = Os::MacOs;
        config.environment.idiom = nsh_core::platform::Idiom::Desktop;
        config.viewport = nsh_engine::Size::new(px(1160.), px(740.));
        let mut app = Headless::start(config).expect("editor maximize menu");

        app.wait_for("MaxEditorMenu:Maximize Editor:true:false:false")?;

        app.press("Split Right")?;
        for (language, label) in [
            ("Lang En", "Maximize Editor"),
            ("Lang ZhCn", "最大化编辑器"),
            ("Lang ZhTw", "最大化編輯器"),
            ("Lang Ru", "Развернуть редактор"),
        ] {
            app.press(language)?;
            app.wait_for(&format!("MaxEditorMenu:{label}:false:true:false"))?;
        }

        app.press("Toggle Maximize")?;
        for (language, label) in [
            ("Lang ZhCn", "恢复均分"),
            ("Lang ZhTw", "恢復均分"),
            ("Lang Ru", "Выровнять разделение"),
            ("Lang En", "Normalize Splits"),
        ] {
            app.press(language)?;
            app.wait_for(&format!("MaxEditorMenu:{label}:false:true:true"))?;
        }

        app.press("Toggle Maximize")?;
        app.wait_for("MaxEditorMenu:Maximize Editor:false:true:false")?;
        app.press("Close Group")?;
        app.wait_for("MaxEditorMenu:Maximize Editor:true:false:false")
    }

    #[component]
    fn SplitMoveMenuHarness() -> impl IntoElement {
        crate::projects::test_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        crate::plugins::initialize();
        crate::workbench::apply_keymap(Default::default());

        let window_children = || {
            menus(false)()
                .into_iter()
                .find(|item| item.key == Some("menu.window"))
                .expect("Window menu")
                .children
        };
        let window_item = |key: &'static str| {
            window_children()
                .into_iter()
                .find(|item| item.key == Some(key))
                .unwrap_or_else(|| panic!("missing Window menu item {key}"))
        };
        let window_label = |label: &'static str| {
            window_children()
                .into_iter()
                .find(|item| item.label == label)
                .unwrap_or_else(|| panic!("missing Window menu item {label}"))
        };
        let tabs_item = |key: &'static str| {
            window_item("settings.editor_tabs")
                .children
                .into_iter()
                .find(|item| item.key == Some(key))
                .unwrap_or_else(|| panic!("missing Editor Tabs item {key}"))
        };
        let tabs_label = |label: &'static str| {
            window_item("settings.editor_tabs")
                .children
                .into_iter()
                .find(|item| item.label == label)
                .unwrap_or_else(|| panic!("missing Editor Tabs item {label}"))
        };

        // No open document disables both copies and moves in either menu.
        store::seed_test_files(&[]);
        assert_eq!(store::active_file_index(), None);
        assert!(!(crate::workbench::action("editor.split_move_right").enabled)());
        assert!(!(crate::workbench::action("editor.split_move_down").enabled)());
        for item in [
            window_label("Split Right"),
            window_label("Split Down"),
            window_item("editor.split_move_right"),
            window_item("editor.split_move_down"),
            tabs_label("Split Right"),
            tabs_label("Split Down"),
            tabs_item("editor.split_move_right"),
            tabs_item("editor.split_move_down"),
        ] {
            assert!(item.disabled && item.run.is_none(), "{}", item.label);
        }

        store::seed_test_files(&[
            ("A.ets", "alpha", false, false),
            ("B.ets", "beta", false, false),
        ]);
        store::select_file(0);
        for (key, label) in [
            ("editor.split_move_right", "Split and Move Right"),
            ("editor.split_move_down", "Split and Move Down"),
        ] {
            assert_eq!(crate::workbench::action_label(key), label);
            assert!((crate::workbench::action(key).enabled)(), "{key}");
            for item in [window_item(key), tabs_item(key)] {
                assert_eq!(item.key, Some(key));
                assert_eq!(item.label, label);
                assert!(!item.disabled && item.run.is_some(), "{key}");
            }
        }
        for label in ["Split Right", "Split Down"] {
            for item in [window_label(label), tabs_label(label)] {
                assert_eq!(item.label, label);
                assert!(!item.disabled && item.run.is_some(), "{label}");
            }
        }

        // Copying a split keeps the source tab and adds a target view.
        for (direction, label) in [
            (store::SplitDirection::Right, "Split Right"),
            (store::SplitDirection::Down, "Split Down"),
        ] {
            assert_eq!(store::group_tabs(store::GroupId::PRIMARY), vec![0, 1]);
            assert!(store::group_tabs(store::GroupId::SPLIT).is_empty());
            assert_eq!(store::editor_group_count(), 1);
            let item = tabs_label(label);
            (item.run.as_ref().expect("split copy action"))();
            assert_eq!(store::editor_group_count(), 2, "{label}");
            assert_eq!(store::split_mode(), Some(direction), "{label}");
            assert_eq!(store::group_tabs(store::GroupId::PRIMARY), vec![0, 1]);
            assert_eq!(store::group_tabs(store::GroupId::SPLIT), vec![0]);
            assert_eq!(store::open_tabs(), vec![0, 1]);
            assert_eq!(
                store::group_tabs(store::GroupId::PRIMARY).len()
                    + store::group_tabs(store::GroupId::SPLIT).len(),
                3,
                "{label}"
            );
            store::close_split();
            assert_eq!(store::editor_group_count(), 1);
            store::focus_group(store::GroupId::PRIMARY);
            store::select_file(0);
        }

        // Moving a split removes the tab from the source and adds it to the
        // target, so one fewer visible tab exists across both groups.
        for (key, direction, top_level, moved, remaining) in [
            (
                "editor.split_move_right",
                store::SplitDirection::Right,
                true,
                1usize,
                0usize,
            ),
            (
                "editor.split_move_down",
                store::SplitDirection::Down,
                false,
                0usize,
                1usize,
            ),
        ] {
            store::focus_group(store::GroupId::PRIMARY);
            store::select_file(moved);
            assert_eq!(store::group_tabs(store::GroupId::PRIMARY), vec![0, 1]);
            let item = if top_level {
                window_item(key)
            } else {
                tabs_item(key)
            };
            assert!(!item.disabled && item.run.is_some(), "{key}");
            (item.run.as_ref().expect("split move action"))();
            assert_eq!(store::editor_group_count(), 2, "{key}");
            assert_eq!(store::split_mode(), Some(direction), "{key}");
            assert_eq!(
                store::group_tabs(store::GroupId::PRIMARY),
                vec![remaining],
                "{key}"
            );
            assert_eq!(
                store::group_tabs(store::GroupId::SPLIT),
                vec![moved],
                "{key}"
            );
            assert_eq!(store::open_tabs(), vec![0, 1], "{key}");
            assert_eq!(store::focused_group(), store::GroupId::SPLIT, "{key}");
            assert_eq!(store::active_file_index(), Some(moved), "{key}");
            assert_eq!(
                store::group_tabs(store::GroupId::PRIMARY).len()
                    + store::group_tabs(store::GroupId::SPLIT).len(),
                2,
                "{key}"
            );
            store::close_split();
            assert_eq!(store::editor_group_count(), 1);
        }
        view().child(text("Split move menu"))
    }

    #[test]
    fn editor_tabs_menu_exposes_split_move_and_keeps_split_copy_separate() -> Result<(), String> {
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<SplitMoveMenuHarness>());
        config.environment.os = Os::MacOs;
        config.environment.idiom = nsh_core::platform::Idiom::Desktop;
        config.viewport = nsh_engine::Size::new(px(1160.), px(740.));
        Headless::start(config)
            .expect("split move menu")
            .wait_for("Split move menu")
    }

    #[component]
    fn SplitMoveSingleTabMenuHarness() -> impl IntoElement {
        crate::projects::test_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        crate::plugins::initialize();
        crate::workbench::apply_keymap(Default::default());

        let window_item = |key: &'static str| {
            menus(false)()
                .into_iter()
                .find(|item| item.key == Some("menu.window"))
                .expect("Window menu")
                .children
                .into_iter()
                .find(|item| item.key == Some(key))
                .unwrap_or_else(|| panic!("missing Window menu item {key}"))
        };
        let tabs_item = |key: &'static str| {
            window_item("settings.editor_tabs")
                .children
                .into_iter()
                .find(|item| item.key == Some(key))
                .unwrap_or_else(|| panic!("missing Editor Tabs item {key}"))
        };

        store::seed_test_files(&[
            ("A.ets", "alpha", false, false),
            ("B.ets", "beta", false, false),
        ]);
        store::select_file(1);
        let move_right = window_item("editor.split_move_right");
        assert!(!move_right.disabled && move_right.run.is_some());
        (move_right.run.as_ref().expect("split move right"))();
        assert_eq!(store::editor_group_count(), 2);
        assert_eq!(store::group_tabs(store::GroupId::PRIMARY), vec![0]);
        assert_eq!(store::group_tabs(store::GroupId::SPLIT), vec![1]);
        assert_eq!(store::focused_group(), store::GroupId::SPLIT);

        // A non-primary source with one tab leaves no empty split behind.
        let move_down = tabs_item("editor.split_move_down");
        assert!(!move_down.disabled && move_down.run.is_some());
        (move_down.run.as_ref().expect("split move down"))();
        assert_eq!(store::editor_group_count(), 2);
        assert_eq!(
            store::group_ids(),
            vec![store::GroupId::PRIMARY, store::GroupId(2)]
        );
        assert_eq!(store::group_tabs(store::GroupId::PRIMARY), vec![0]);
        assert!(store::group_tabs(store::GroupId::SPLIT).is_empty());
        assert_eq!(store::group_tabs(store::GroupId(2)), vec![1]);
        assert_eq!(store::open_tabs(), vec![0, 1]);
        assert_eq!(store::focused_group(), store::GroupId(2));
        assert_eq!(store::active_file_index(), Some(1));

        // Moving the only primary tab rekeys the new group as primary.
        store::close_split();
        assert_eq!(store::editor_group_count(), 1);
        assert_eq!(store::group_tabs(store::GroupId::PRIMARY), vec![0, 1]);
        store::seed_test_files(&[("Only.ets", "only", false, false)]);
        store::select_file(0);
        assert_eq!(store::group_tabs(store::GroupId::PRIMARY), vec![0]);

        let move_single = tabs_item("editor.split_move_right");
        assert!(!move_single.disabled && move_single.run.is_some());
        (move_single.run.as_ref().expect("split move single tab"))();
        assert_eq!(store::editor_group_count(), 1);
        assert_eq!(store::group_ids(), vec![store::GroupId::PRIMARY]);
        assert_eq!(store::group_tabs(store::GroupId::PRIMARY), vec![0]);
        assert!(store::group_tabs(store::GroupId::SPLIT).is_empty());
        assert_eq!(store::open_tabs(), vec![0]);
        assert_eq!(store::focused_group(), store::GroupId::PRIMARY);
        assert_eq!(store::active_file_index(), Some(0));
        assert_eq!(store::split_mode(), None);
        view().child(text("Split move single tab menu"))
    }

    #[test]
    fn split_move_menu_cleans_up_emptied_source_groups() -> Result<(), String> {
        let mut config =
            EngineConfig::new(nsh_testing::windowed_root::<SplitMoveSingleTabMenuHarness>());
        config.environment.os = Os::MacOs;
        config.environment.idiom = nsh_core::platform::Idiom::Desktop;
        config.viewport = nsh_engine::Size::new(px(1160.), px(740.));
        Headless::start(config)
            .expect("split move single tab menu")
            .wait_for("Split move single tab menu")
    }

    #[component]
    fn ReadOnlyCloseMenuHarness() -> impl IntoElement {
        crate::projects::test_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        crate::plugins::initialize();
        crate::workbench::apply_keymap(Default::default());
        store::seed_test_files(&[
            ("editable.ets", "alpha", false, false),
            ("locked.ets", "beta", false, false),
            ("other.ets", "gamma", false, false),
        ]);
        store::select_file(1);
        store::format::toggle_lock();
        store::select_file(0);
        let tab_item = |key: &'static str| {
            menus(false)()
                .into_iter()
                .find(|item| item.key == Some("menu.window"))
                .expect("Window menu")
                .children
                .into_iter()
                .find(|item| item.key == Some("settings.editor_tabs"))
                .expect("Editor Tabs menu")
                .children
                .into_iter()
                .find(|item| item.key == Some(key))
                .unwrap_or_else(|| panic!("missing Editor Tabs item {key}"))
        };
        let read_only = tab_item("tab_menu.close_read_only");
        assert_eq!(read_only.label, "Close All Read-Only");
        assert!(!read_only.disabled && read_only.run.is_some());
        let all = tab_item("tab_menu.close_all");
        assert_eq!(all.label, "Close All Tabs");
        assert!(!all.disabled && all.run.is_some());

        (read_only.run.as_ref().expect("close read-only tabs"))();
        assert_eq!(store::group_tabs(false), vec![0, 2]);
        let read_only = tab_item("tab_menu.close_read_only");
        assert!(read_only.disabled && read_only.run.is_none());

        store::toggle_pin_tab(0);
        store::toggle_pin_tab(2);
        let all = tab_item("tab_menu.close_all");
        assert!(all.disabled && all.run.is_none());
        let read_only = tab_item("tab_menu.close_read_only");
        assert!(read_only.disabled && read_only.run.is_none());
        view().child(text("ReadOnlyCloseMenu"))
    }

    #[test]
    fn editor_tabs_menu_offers_close_read_only_and_disables_close_all_for_pinned_tabs()
    -> Result<(), String> {
        let mut config =
            EngineConfig::new(nsh_testing::windowed_root::<ReadOnlyCloseMenuHarness>());
        config.environment.os = Os::MacOs;
        config.environment.idiom = nsh_core::platform::Idiom::Desktop;
        config.viewport = nsh_engine::Size::new(px(1160.), px(740.));
        let mut app = Headless::start(config).expect("read only close menu");
        app.wait_for("ReadOnlyCloseMenu")?;
        Ok(())
    }

    #[component]
    fn SplitScopeMenuHarness() -> impl IntoElement {
        use store::SplitDirection;
        crate::projects::test_scope();
        crate::projects::test_focus_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::LanguageOption::En);
        crate::plugins::initialize();
        crate::workbench::apply_keymap(Default::default());
        store::seed_test_files(&[
            ("A.ets", "alpha", false, false),
            ("B.ets", "beta", false, true),
            ("C.ets", "gamma", true, false),
        ]);
        store::select_file(0);
        store::set_editor_cursor_pos(4, 5);
        let probe = signal(0u32);
        let summary = move || {
            let _ = probe.get();
            let items = menus(false)();
            let window = items
                .iter()
                .find(|item| item.key == Some("menu.window"))
                .expect("Window menu");
            let main_unsplit = window
                .children
                .iter()
                .find(|item| item.label == "Unsplit")
                .expect("Window Unsplit item");
            let main_all = window
                .children
                .iter()
                .find(|item| item.label == "Unsplit All")
                .expect("Window Unsplit All item");
            let tabs = window
                .children
                .iter()
                .find(|item| item.key == Some("settings.editor_tabs"))
                .expect("Editor Tabs menu");
            let tab_unsplit = tabs
                .children
                .iter()
                .find(|item| item.label == "Unsplit")
                .expect("Editor Tabs Unsplit item");
            let tab_all = tabs
                .children
                .iter()
                .find(|item| item.label == "Unsplit All")
                .expect("Editor Tabs Unsplit All item");
            assert_eq!(main_unsplit.label, "Unsplit");
            assert_eq!(tab_unsplit.label, "Unsplit");
            assert_eq!(main_all.label, "Unsplit All");
            assert_eq!(tab_all.label, "Unsplit All");
            assert_eq!(main_unsplit.disabled, tab_unsplit.disabled);
            assert_eq!(main_all.disabled, tab_all.disabled);
            assert_eq!(
                main_unsplit.disabled,
                !(crate::workbench::action("editor.close_split").enabled)()
            );
            assert_eq!(
                main_all.disabled,
                !(crate::workbench::action("editor.close_split_all").enabled)()
            );
            assert_eq!(main_unsplit.disabled, main_unsplit.run.is_none());
            assert_eq!(main_all.disabled, main_all.run.is_none());
            format!(
                "SplitScope groups={} focus={} active={:?} cursor={:?} tabs={} dirty={} pinned={} unsplit={}:{} all={}:{}",
                store::editor_group_count(),
                store::focused_group().index(),
                store::active_file_index(),
                store::editor_cursor_pos(),
                store::group_tabs(store::GroupId::PRIMARY).len(),
                store::is_tab_dirty(1),
                store::is_tab_pinned(2),
                main_unsplit.disabled,
                tab_unsplit.disabled,
                main_all.disabled,
                tab_all.disabled,
            )
        };

        view()
            .size_full()
            .flex_col()
            .child(text(summary))
            .child(crate::controls::secondary_button(
                "Make Three Columns",
                move || {
                    store::split_and_move_tab(1, store::GroupId::PRIMARY, SplitDirection::Right);
                    store::split_and_move_tab(2, store::GroupId::PRIMARY, SplitDirection::Right);
                    probe.update(|value| *value += 1);
                },
            ))
            .child(crate::controls::secondary_button(
                "Focus Primary",
                move || {
                    store::focus_group(store::GroupId::PRIMARY);
                    probe.update(|value| *value += 1);
                },
            ))
            .child(crate::controls::secondary_button("Focus Last", move || {
                if let Some(&group) = store::group_ids().last() {
                    store::focus_group(group);
                }
                probe.update(|value| *value += 1);
            }))
            .child(crate::controls::secondary_button(
                "Second Cursor",
                move || {
                    store::set_editor_cursor_pos(6, 7);
                    probe.update(|value| *value += 1);
                },
            ))
            .child(crate::controls::secondary_button(
                "Run Unsplit",
                move || {
                    (crate::workbench::action("editor.close_split").run)();
                    probe.update(|value| *value += 1);
                },
            ))
            .child(crate::controls::secondary_button(
                "Run Unsplit All",
                move || {
                    (crate::workbench::action("editor.close_split_all").run)();
                    probe.update(|value| *value += 1);
                },
            ))
    }

    #[test]
    fn editor_unsplit_and_unsplit_all_scopes_are_independent_of_focus() -> Result<(), String> {
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<SplitScopeMenuHarness>());
        config.environment.os = Os::MacOs;
        config.environment.idiom = nsh_core::platform::Idiom::Desktop;
        config.viewport = nsh_engine::Size::new(px(1160.), px(740.));
        let mut app = Headless::start(config).expect("split scope menu");

        app.wait_for(
            "SplitScope groups=1 focus=0 active=Some(0) cursor=(4, 5) tabs=3 dirty=true pinned=true unsplit=true:true all=true:true",
        )?;

        app.press("Make Three Columns")?;
        app.wait_for(
            "SplitScope groups=3 focus=2 active=Some(2) cursor=(4, 5) tabs=1 dirty=true pinned=true unsplit=false:false all=false:false",
        )?;

        // Focusing the primary group and invoking Unsplit leaves one adjacent
        // split instead of removing both secondary groups.
        app.press("Focus Primary")?;
        app.wait_for(
            "SplitScope groups=3 focus=0 active=Some(0) cursor=(4, 5) tabs=1 dirty=true pinned=true unsplit=false:false all=false:false",
        )?;
        app.press("Run Unsplit")?;
        app.wait_for(
            "SplitScope groups=2 focus=0 active=Some(0) cursor=(4, 5) tabs=2 dirty=true pinned=true unsplit=false:false all=false:false",
        )?;
        app.press("Run Unsplit All")?;
        app.wait_for(
            "SplitScope groups=1 focus=0 active=Some(0) cursor=(4, 5) tabs=3 dirty=true pinned=true unsplit=true:true all=true:true",
        )?;

        // A focused secondary group also closes only one adjacent split, and
        // Unsplit All merges everything back into the primary group.
        app.press("Make Three Columns")?;
        app.press("Focus Last")?;
        app.wait_for(
            "SplitScope groups=3 focus=1 active=Some(1) cursor=(4, 5) tabs=1 dirty=true pinned=true unsplit=false:false all=false:false",
        )?;
        app.press("Second Cursor")?;
        app.wait_for(
            "SplitScope groups=3 focus=1 active=Some(1) cursor=(6, 7) tabs=1 dirty=true pinned=true unsplit=false:false all=false:false",
        )?;
        app.press("Run Unsplit")?;
        app.wait_for(
            "SplitScope groups=2 focus=2 active=Some(2) cursor=(4, 5) tabs=1 dirty=true pinned=true unsplit=false:false all=false:false",
        )?;
        app.press("Run Unsplit All")?;
        app.wait_for(
            "SplitScope groups=1 focus=0 active=Some(2) cursor=(4, 5) tabs=3 dirty=true pinned=true unsplit=true:true all=true:true",
        )?;
        Ok(())
    }
}
