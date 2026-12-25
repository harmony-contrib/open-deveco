use super::*;
use crate::controls::button;
use crate::{
    controls::{
        icon_menu, icon_menu_action, icon_menu_radio_action, primary_button, secondary_button,
    },
    projects,
};
use nsh_core::file_dialog::OpenDialog;
use open_deveco_core::{KeymapPreset, ProjectOpening, ProjectTemplateKind, WelcomeSettings};
use std::{
    collections::{BTreeMap, HashMap},
    path::{Path, PathBuf},
};

mod group;
pub(crate) use group::{clean, dialog, editing, new_group};

fn toggle_pin(path: &Path) {
    projects::edit_settings(|s| {
        if !s.pinned.remove(path) {
            s.pinned.insert(path.to_owned());
        }
    });
}

fn relocate(old: PathBuf) {
    // Removing the old row disposes its owner, including any tasks it spawned.
    crate::plugins::app_owner().run(|| {
        spawn(async move {
            let next = match pick_paths(
                OpenDialog::folders().title(nsh_core::t!("projects.locate")),
            )
            .await
            {
                Ok(Some(paths)) => paths.into_iter().next(),
                Ok(None) => None,
                Err(e) => {
                    store::welcome_error(e.to_string());
                    None
                }
            };
            let Some(next) = next else { return };
            let service = app_services().project;
            let info = match service.detect_project(&next) {
                Ok(info) => info,
                Err(e) => {
                    store::welcome_error(e.to_string());
                    return;
                }
            };
            if info.root == old {
                store::import_and_open_project(next);
                return;
            }
            if let Err(e) = service.save_recent_project(&info) {
                store::welcome_error(e.to_string());
                return;
            }
            if !projects::edit_settings(|s| {
                if s.pinned.remove(&old) {
                    s.pinned.insert(info.root.clone());
                }
                if let Some(group) = s.groups.remove(&old) {
                    s.groups.entry(info.root.clone()).or_insert(group);
                }
            }) {
                return;
            }
            if store::forget_project(&old) {
                store::import_and_open_project(info.root);
            }
        })
    });
}

fn move_menu(path: Signal<PathBuf>) -> AnyElement {
    let choices = dynamic(move || {
        let settings = projects::settings();
        let current = settings.groups.get(&path.get());
        group::names(&settings)
            .into_iter()
            .map(|name| {
                let checked = current == Some(&name);
                let label = name.clone();
                icon_menu_radio_action(
                    move || checked,
                    label,
                    move || group::move_to(path.get(), &name),
                )
                .into_element()
            })
            .collect::<Vec<_>>()
    });
    crate::controls::context_submenu(
        Some(Lucide::FolderPlus),
        tr("projects.group"),
        [
            choices.into_element(),
            icon_menu_action(
                Some(Lucide::Plus),
                tr("projects.new_group"),
                None,
                move || group::create(Some(path.get())),
            )
            .into_element(),
        ],
    )
    .into_element()
}

fn reveal_label() -> &'static str {
    use nsh_core::platform::Os;
    match os() {
        Os::MacOs => "projects.reveal_mac",
        Os::Windows => "projects.reveal_windows",
        _ => "projects.reveal",
    }
}

pub(super) fn context_items(
    path: SharedString,
    on_open: std::rc::Rc<dyn Fn()>,
    on_remove: std::rc::Rc<dyn Fn()>,
) -> Vec<AnyElement> {
    let p = signal(PathBuf::from(path.as_str()));
    let missing = move || store::missing_recent(&p.get());
    let pinned = move || projects::settings().pinned.contains(&p.get());
    vec![
        icon_menu_action(
            Some(Lucide::ArrowUpRight),
            tr("context.open"),
            None,
            move || on_open(),
        )
        .into_element(),
        icon_menu_action(
            Some(Lucide::FolderOpen),
            tr(reveal_label()),
            None,
            move || {
                let answer = nsh_core::element::reveal_path(p.get());
                crate::plugins::app_owner().run(|| {
                    spawn(async move {
                        if let Err(message) = answer.await {
                            store::welcome_error(message);
                        }
                    })
                });
            },
        )
        .disabled(missing)
        .into_element(),
        icon_menu_action(
            Some(Lucide::SquareTerminal),
            tr("projects.terminal"),
            None,
            move || store::recent_terminal(p.get()),
        )
        .disabled(missing)
        .into_element(),
        icon_menu_action(
            Some(Lucide::Copy),
            tr("projects.copy_path"),
            None,
            move || store::copy_path(&p.get(), store::CopyPathKind::Absolute),
        )
        .into_element(),
        menu_divider().into_element(),
        icon_menu_action(
            Some(Lucide::Pin),
            move || {
                tr(if pinned() {
                    "projects.unpin"
                } else {
                    "projects.pin"
                })()
            },
            None,
            move || toggle_pin(&p.get()),
        )
        .into_element(),
        move_menu(p),
        icon_menu_action(
            Some(Lucide::CircleMinus),
            tr("projects.ungroup"),
            None,
            move || group::move_to(p.get(), ""),
        )
        .disabled(move || !projects::settings().groups.contains_key(&p.get()))
        .into_element(),
        icon_menu_action(
            Some(Lucide::FolderSearch),
            tr("projects.locate"),
            None,
            move || relocate(p.get()),
        )
        .into_element(),
        menu_divider().into_element(),
        icon_menu_action(
            Some(Lucide::X),
            tr("welcome.remove_recent"),
            None,
            move || on_remove(),
        )
        .into_element(),
    ]
}

pub(super) fn actions(
    path: SharedString,
    on_open: std::rc::Rc<dyn Fn()>,
    on_remove: std::rc::Rc<dyn Fn()>,
) -> impl IntoElement {
    let p = signal(PathBuf::from(path.as_str()));
    view()
        .flex_row()
        .items_center()
        .gap_1()
        .child(when(
            move || store::missing_recent(&p.get()),
            move || secondary_button(tr("projects.locate"), move || relocate(p.get())),
        ))
        .child(
            icon_menu(Lucide::EllipsisVertical, "projects.more", 27.)
                .children(context_items(path, on_open, on_remove)),
        )
}

#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
enum Section {
    Pinned,
    Group(String),
    Recent,
}
#[derive(Clone, PartialEq)]
struct Group {
    section: Section,
    rows: Vec<store::RecentProject>,
}

fn groups(items: Vec<store::RecentProject>, prefs: &WelcomeSettings) -> Vec<Group> {
    let mut result = BTreeMap::<Section, Vec<_>>::new();
    for name in &prefs.group_names {
        result.entry(Section::Group(name.clone())).or_default();
    }
    for item in items {
        let path = Path::new(item.path.as_str());
        let section = if prefs.pinned.contains(path) {
            Section::Pinned
        } else if let Some(name) = prefs.groups.get(path) {
            Section::Group(name.clone())
        } else {
            Section::Recent
        };
        result.entry(section).or_default().push(item);
    }
    result
        .into_iter()
        .map(|(section, rows)| Group { section, rows })
        .collect()
}

pub(super) fn list(templates: Signal<HashMap<String, ProjectTemplateKind>>) -> impl IntoElement {
    let data = computed(|| {
        let mut sections = groups(store::filtered_recent_projects(), &projects::settings());
        let filter = store::search_query().trim().to_lowercase();
        if !filter.is_empty() {
            sections.retain(|g| {
                !g.rows.is_empty()
                    || matches!(&g.section, Section::Group(n) if n.to_lowercase().contains(&filter))
            });
        }
        sections
    });
    grouped_list(data, templates)
}

fn grouped_list(
    data: Memo<Vec<Group>>,
    templates: Signal<HashMap<String, ProjectTemplateKind>>,
) -> impl IntoElement {
    let query = computed(store::search_query);
    let rows = each(
        move || data.get(),
        |g| g.section.clone(),
        move |group, _| {
            let name = group.get_untracked().section;
            let key = match &name {
                Section::Group(name) => Some(name.clone()),
                _ => None,
            };
            // Each section survives filtering by key. Its temporary disclosure
            // applies only until the query changes, including when it is cleared.
            let hidden = signal(false);
            effect(move || {
                let _ = query.get();
                hidden.set(false);
            });
            let expanded = computed(move || {
                if !query.get().trim().is_empty() {
                    return !hidden.get();
                }
                key.as_ref()
                    .is_none_or(|k| !projects::settings().collapsed.contains(k))
            });
            let head = match name {
                Section::Group(label) => {
                    let key = label.clone();
                    let menu = group::menu(&label);
                    let context = group::menu(&label);
                    let toggle = button()
                        .test_id(&format!("recent.group.{label}"))
                        .accessibility_label(label.clone())
                        .expanded(move || Some(expanded.get()))
                        .cursor_pointer()
                        .flex_1()
                        .min_w(px(0.))
                        .flex_row()
                        .justify_start()
                        .gap_2()
                        .items_center()
                        .px_3()
                        .h(px(29.))
                        .rounded(px(4.))
                        .hover(|s| s.bg(|| theme().accent))
                        .on_press(move || {
                            if !query.get().trim().is_empty() {
                                hidden.update(|v| *v = !*v);
                                return;
                            }
                            projects::edit_settings(|s| {
                                if !s.collapsed.remove(&key) {
                                    s.collapsed.insert(key.clone());
                                }
                            });
                        })
                        .child(lucide_icon(
                            move || {
                                if expanded.get() {
                                    Lucide::ChevronDown
                                } else {
                                    Lucide::ChevronRight
                                }
                            },
                            14.,
                            || color(theme().muted_foreground),
                        ))
                        .child(
                            text(label)
                                .truncate()
                                .text_size(px(13.))
                                .font_weight(FontWeight::MEDIUM),
                        );
                    with_context_menu(
                        view()
                            .w_full()
                            .flex_row()
                            .items_center()
                            .child(toggle)
                            .child(
                                icon_menu(Lucide::EllipsisVertical, "projects.more", 27.)
                                    .children(menu),
                            ),
                        context,
                    )
                    .into_element()
                }
                other => text(tr(if other == Section::Pinned {
                    "projects.pinned"
                } else {
                    "projects.recent"
                }))
                .text_size(px(12.))
                .px_3()
                .py_1()
                .text_color(|| theme().muted_foreground)
                .into_element(),
            };
            view()
                .w_full()
                .flex_col()
                .child(head)
                .child(when(
                    move || expanded.get() && group.get().rows.is_empty(),
                    || {
                        text(tr("projects.empty_group"))
                            .pl_8()
                            .py_1()
                            .text_size(px(12.))
                            .text_color(|| theme().muted_foreground)
                    },
                ))
                .child(when(
                    move || expanded.get(),
                    move || {
                        each(
                            move || group.get().rows,
                            |item| item.path.clone(),
                            move |item, _| {
                                let path = item.get_untracked().path;
                                let badge = path.clone();
                                let open = path.clone();
                                let remove = path.clone();
                                recent_project_row(
                                    move || item.get().name,
                                    path,
                                    move || {
                                        project_icon(
                                            templates.with(|map| map.get(badge.as_str()).copied()),
                                        )
                                    },
                                    move || store::open_recent_project(open.as_str()),
                                    move || store::remove_recent_project(remove.as_str()),
                                )
                            },
                        )
                    },
                ))
        },
    );
    view()
        .w_full()
        .flex_col()
        .child(when(
            move || data.get().is_empty() && !store::search_query().trim().is_empty(),
            || {
                text(tr("projects.no_matches"))
                    .py_8()
                    .w_full()
                    .text_center()
                    .text_size(px(13.))
                    .text_color(|| theme().muted_foreground)
            },
        ))
        .child(rows)
}

pub(super) fn customize() -> impl IntoElement {
    use super::customize::{heading, link, numbers, row};
    use crate::theme::combo;

    let modes = [
        ("projects.ask", ProjectOpening::Ask),
        ("projects.new", ProjectOpening::New),
        ("projects.current", ProjectOpening::Current),
    ];
    let mut opening = combo("projects.mode", move || {
        tr(modes
            .into_iter()
            .find(|(_, choice)| *choice == projects::settings().opening)
            .unwrap()
            .0)()
    });
    for (key, mode) in modes {
        opening = opening.child(icon_menu_radio_action(
            move || projects::settings().opening == mode,
            tr(key),
            move || {
                projects::edit_settings(|prefs| prefs.opening = mode);
            },
        ));
    }

    let mut keys = combo("customize.preset", || {
        match crate::workbench::settings().preset {
            KeymapPreset::DevEco => "DevEco".into(),
            KeymapPreset::VsCode => "VS Code".into(),
            KeymapPreset::Eclipse => "Eclipse".into(),
            KeymapPreset::VisualStudio => "Visual Studio".into(),
        }
    });
    for (label, preset) in [
        ("DevEco", KeymapPreset::DevEco),
        ("VS Code", KeymapPreset::VsCode),
        ("Eclipse", KeymapPreset::Eclipse),
        ("Visual Studio", KeymapPreset::VisualStudio),
    ] {
        keys = keys.child(icon_menu_radio_action(
            move || crate::workbench::settings().preset == preset,
            label,
            move || {
                let mut prefs = crate::workbench::settings();
                prefs.preset = preset;
                match app_services().project.save_keymap(&prefs) {
                    Ok(()) => crate::workbench::apply_keymap(prefs),
                    Err(e) => store::welcome_error(e.to_string()),
                }
            },
        ));
    }

    let mut editor_font = combo("prefs.family", || {
        store::editor_pref(|p| {
            if p.editor_font.is_empty() {
                "monospace".into()
            } else {
                p.editor_font.clone().into()
            }
        })
    });
    for name in [
        "monospace",
        "Menlo",
        "Consolas",
        "JetBrains Mono",
        "DejaVu Sans Mono",
        "Fira Code",
    ] {
        let family = if name == "monospace" { "" } else { name };
        editor_font = editor_font.child(icon_menu_radio_action(
            move || store::editor_pref(|p| p.editor_font == family),
            name,
            move || store::quick_preference(|p| p.editor_font = family.to_owned()),
        ));
    }

    view()
        .w_full()
        .flex_col()
        .gap_2()
        .child(heading("projects.keymap"))
        .child(
            row("customize.preset", keys).child(link("welcome.configure_action", || {
                store::select_settings_page(store::SettingsPage::Keymap)
            })),
        )
        .child(heading("prefs.editor"))
        .child(row("prefs.family", editor_font))
        .child(numbers(
            "projects.font",
            [11, 12, 13, 14, 15, 16, 17, 18, 20, 22, 24, 28, 32],
            " px",
            || store::editor_pref(|p| p.font_size),
            |value| store::quick_preference(|p| p.font_size = value),
        ))
        .child(row("projects.mode", opening))
        .child(crate::controls::option_checkbox(
            "projects.reopen_last",
            || projects::settings().reopen_last_projects,
            |value| {
                projects::edit_settings(|s| {
                    s.reopen_last_projects = value;
                    if !value {
                        s.last_projects.clear();
                    }
                });
            },
        ))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pinning_preserves_group_membership_and_recency_without_duplicates() {
        let recent = ["Beta", "Delta", "Alpha"].map(|path| store::RecentProject {
            name: path.into(),
            path: path.into(),
        });
        let mut prefs = WelcomeSettings::default();
        prefs.groups.insert("Alpha".into(), "Studio".into());
        prefs.pinned.insert("Alpha".into());
        let rows = groups(recent.to_vec(), &prefs);
        assert!(matches!(rows[0].section, Section::Pinned));
        assert_eq!(rows[1].rows, recent[..2]);
        prefs.pinned.clear();
        let rows = groups(recent.to_vec(), &prefs);
        assert!(matches!(&rows[0].section,Section::Group(s) if s=="Studio"));
        assert_eq!(rows[0].rows, recent[2..]);
    }
}

#[cfg(test)]
mod menu_tests {
    use super::*;
    use nsh_engine::{EngineConfig, Size};
    use nsh_testing::Headless;

    #[component]
    fn RecentMenus() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::LanguageOption::En);
        crate::plugins::initialize();
        let opened = signal(false);
        view()
            .w_full()
            .flex_col()
            .child(recent_project_row(
                "Workspace",
                "/test/project path".into(),
                || project_icon(None),
                move || opened.set(true),
                || {},
            ))
            .child(when(move || opened.get(), || text("Opened")))
            .child(dialog())
    }

    #[test]
    fn project_menus_share_actions_and_copy_the_unabridged_path() -> Result<(), String> {
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<RecentMenus>());
        config.environment.os = nsh_core::platform::Os::MacOs;
        config.viewport = Size::new(px(900.), px(680.));
        let mut app = Headless::start(config).unwrap();
        app.wait_for("Workspace")?;
        app.right_click("Workspace")?;
        app.wait_for("Open in Terminal")?;
        app.press("Copy Project Path")?;
        assert_eq!(app.screen().clipboard(), Some("/test/project path"));
        app.press("Project Actions")?;
        app.wait_for("Open in Terminal")?;
        app.wait_for("Copy Project Path")?;
        app.press("Move to Group")?;
        app.wait_for("New Project Group…")?;
        app.press("New Project Group…")?;
        app.wait_for("id:recent-group-name")?;
        app.wait_for("Create New Project Group")?;
        app.wait_for("Project group name")?;
        let field = app.screen().layout("id:recent-group-name")?.unwrap().bounds;
        let title = app
            .screen()
            .layout("Create New Project Group")?
            .unwrap()
            .bounds;
        assert!(
            field.top() >= title.bottom(),
            "{field:?} overlaps title {title:?}"
        );
        assert!(!app.screen().enabled("id:recent-group-confirm")?);
        app.type_text("id:recent-group-name", "Studio")?;
        assert!(app.screen().enabled("id:recent-group-confirm")?);
        app.press_key("escape")?;
        app.wait_for_gone("id:recent-group-name", std::time::Duration::from_secs(1))?;
        assert!(!app.shows("Opened"));
        Ok(())
    }

    #[component]
    fn FilteredGroups() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::LanguageOption::En);
        store::set_search_query("a".into());
        let data = computed(|| {
            vec![Group {
                section: Section::Group("Studio".into()),
                rows: vec![store::RecentProject {
                    name: "Atlas".into(),
                    path: "/data/atlas".into(),
                }],
            }]
        });
        view()
            .size_full()
            .flex_col()
            .child(secondary_button("Change", || {
                store::set_search_query("at".into())
            }))
            .child(secondary_button("Clear", || {
                store::set_search_query(String::new())
            }))
            .child(grouped_list(data, signal(HashMap::new())))
    }

    #[test]
    fn folding_a_filtered_group_only_applies_to_the_current_query() -> Result<(), String> {
        let mut app = Headless::start(EngineConfig::new(nsh_testing::windowed_root::<
            FilteredGroups,
        >()))
        .unwrap();
        let toggle = "id:recent.group.Studio";
        app.wait_for("Atlas")?;
        for next in ["Change", "Clear"] {
            app.press(toggle)?;
            app.wait_for_gone("Atlas", std::time::Duration::from_secs(1))?;
            assert_eq!(
                app.screen().accessibility_state(toggle)?.expanded,
                Some(false)
            );
            app.press(next)?;
            app.wait_for("Atlas")?;
            assert_eq!(
                app.screen().accessibility_state(toggle)?.expanded,
                Some(true)
            );
        }
        app.press("Change")?;
        app.wait_for("Atlas")
    }

    #[component]
    fn StartProjects() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::LanguageOption::En);
        crate::plugins::initialize();
        view()
            .size_full()
            .flex_col()
            .child(projects_panel())
            .child(when(store::show_new_project_modal, || text("Creating")))
            .child(when(store::show_clone_repo_modal, || text("Cloning")))
            .child(when(samples::visible, || text("Browsing")))
    }

    #[test]
    fn empty_list_has_four_shortcuts_and_search_has_its_own_message() -> Result<(), String> {
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<StartProjects>());
        config.viewport = Size::new(px(610.), px(520.));
        let mut app = Headless::start(config).unwrap();
        app.wait_for("id:welcome.quick.open")?;
        for (action, result) in [
            ("new", "Creating"),
            ("clone", "Cloning"),
            ("samples", "Browsing"),
        ] {
            app.press(&format!("id:welcome.quick.{action}"))?;
            app.wait_for(result)?;
        }
        app.type_text("id:welcome-search", "unknown")?;
        app.wait_for("No matching projects or groups")?;
        app.wait_for_gone("id:welcome.quick.open", std::time::Duration::from_secs(1))
    }
}
