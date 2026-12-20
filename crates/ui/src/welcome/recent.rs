use super::*;
use crate::{
    controls::{
        config_menu, icon_menu, icon_menu_action, menu_action, primary_button, secondary_button,
        text_field,
    },
    projects,
};
use nsh_core::file_dialog::OpenDialog;
use open_deveco_core::{KeymapPreset, ProjectOpening, ProjectTemplateKind, WelcomeSettings};
use std::{
    collections::{BTreeMap, HashMap},
    path::{Path, PathBuf},
};

#[derive(Clone, Default)]
struct Edit {
    path: Option<PathBuf>,
    name: String,
}
fn edit() -> Signal<Edit> {
    projects::local()
}
pub(crate) fn editing() -> bool {
    edit().with(|s| s.path.is_some())
}
fn close() {
    edit().set(Edit::default())
}

fn toggle_pin(path: &Path) {
    projects::edit_settings(|s| {
        if !s.pinned.remove(path) {
            s.pinned.insert(path.to_owned());
        }
    });
}
fn set_group(path: &Path, name: &str) {
    if projects::edit_settings(|s| {
        s.pinned.remove(path);
        if name.is_empty() {
            s.groups.remove(path);
        } else {
            s.groups.insert(path.to_owned(), name.into());
            s.collapsed.remove(name);
        }
    }) {
        close();
    }
}
fn confirm() {
    let e = edit().get_untracked();
    if let Some(path) = e.path
        && !e.name.trim().is_empty()
    {
        set_group(&path, e.name.trim());
    }
}
pub(crate) fn dialog() -> impl IntoElement {
    crate::windows::tool_window(
        "project-group",
        nsh_core::desktop::WindowKind::Dialog,
        (390., 182.),
        tr_string("projects.group"),
        editing,
        |v| {
            if !v {
                close()
            }
        },
        || {
            crate::modals::dismiss_on_escape(close);
            view()
                .size_full()
                .p_5()
                .gap_3()
                .flex_col()
                .bg(|| theme().background)
                .child(text(tr("projects.name")).font_weight(FontWeight::MEDIUM))
                .child(
                    text_field()
                        .auto_focus(true)
                        .on_submit(|_: &str| confirm())
                        .w_full()
                        .value(|| edit().with(|e| e.name.clone()))
                        .on_change(|s: &str| edit().update(|e| e.name = s.to_owned())),
                )
                .child(
                    view().flex_row().gap_1().flex_wrap().children(
                        projects::settings()
                            .groups
                            .into_values()
                            .collect::<std::collections::BTreeSet<_>>()
                            .into_iter()
                            .map(|n| {
                                crate::controls::scope_chip(
                                    n.clone(),
                                    || false,
                                    move || edit().update(|e| e.name = n.clone()),
                                )
                            }),
                    ),
                )
                .child(
                    view()
                        .flex_row()
                        .justify_end()
                        .gap_2()
                        .child(secondary_button(tr("projects.cancel"), close))
                        .child(
                            primary_button(tr("projects.apply"), confirm)
                                .disabled(|| edit().with(|e| e.name.trim().is_empty())),
                        ),
                )
        },
    )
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

fn row_menu_items(p: Signal<PathBuf>) -> Vec<AnyElement> {
    let pinned = move || projects::settings().pinned.contains(&p.get());
    vec![
        icon_menu_action(
            Some(Lucide::Pin),
            move || {
                if pinned() {
                    tr("projects.unpin")()
                } else {
                    tr("projects.pin")()
                }
            },
            None,
            move || toggle_pin(&p.get()),
        )
        .into_element(),
        icon_menu_action(
            Some(Lucide::FolderPlus),
            tr("projects.group"),
            None,
            move || {
                edit().set(Edit {
                    path: Some(p.get()),
                    name: projects::settings()
                        .groups
                        .get(&p.get())
                        .cloned()
                        .unwrap_or_default(),
                })
            },
        )
        .into_element(),
        icon_menu_action(
            Some(Lucide::CircleMinus),
            tr("projects.ungroup"),
            None,
            move || set_group(&p.get(), ""),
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
    ]
}

pub(super) fn context_items(
    path: SharedString,
    on_open: std::rc::Rc<dyn Fn()>,
    on_remove: std::rc::Rc<dyn Fn()>,
) -> Vec<AnyElement> {
    let p = signal(PathBuf::from(path.as_str()));
    let mut items = vec![
        icon_menu_action(
            Some(Lucide::ArrowUpRight),
            tr("context.open"),
            None,
            move || on_open(),
        )
        .into_element(),
        icon_menu_action(
            Some(Lucide::FolderOpen),
            tr("context.reveal_project"),
            None,
            move || drop(nsh_core::element::reveal_path(p.get())),
        )
        .into_element(),
        menu_divider().into_element(),
    ];
    items.extend(row_menu_items(p));
    items.push(menu_divider().into_element());
    items.push(
        icon_menu_action(
            Some(Lucide::X),
            tr("welcome.remove_recent"),
            None,
            move || on_remove(),
        )
        .into_element(),
    );
    items
}

pub(super) fn actions(path: SharedString) -> impl IntoElement {
    let p = signal(PathBuf::from(path.as_str()));
    let missing = move || store::missing_recent(&p.get());
    let mut menu = icon_menu(Lucide::EllipsisVertical, "projects.more", 27.);
    for item in row_menu_items(p) {
        menu = menu.child(item);
    }
    view()
        .flex_row()
        .items_center()
        .gap_1()
        .child(when(missing, move || {
            secondary_button(tr("projects.locate"), move || relocate(p.get()))
        }))
        .child(menu)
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
    let data = computed(|| groups(store::filtered_recent_projects(), &projects::settings()));
    each(
        move || data.get(),
        |g| g.section.clone(),
        move |group, _| {
            let name = group.get_untracked().section;
            let key = match &name {
                Section::Group(name) => Some(name.clone()),
                _ => None,
            };
            let forced = signal(None::<bool>);
            let expanded = computed(move || {
                if !store::search_query().trim().is_empty() {
                    return forced.get().unwrap_or(true);
                }
                key.as_ref()
                    .is_none_or(|k| !projects::settings().collapsed.contains(k))
            });
            let head = match name {
                Section::Group(label) => {
                    let key = label.clone();
                    button()
                        .w_full()
                        .flex_row()
                        .justify_start()
                        .gap_2()
                        .items_center()
                        .px_3()
                        .h(px(29.))
                        .rounded(px(4.))
                        .hover(|s| s.bg(|| theme().accent))
                        .on_press(move || {
                            if !store::search_query().trim().is_empty() {
                                forced.set(Some(!expanded.get()));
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
                                .text_size(px(13.))
                                .font_weight(FontWeight::MEDIUM),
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
            view().w_full().flex_col().child(head).child(when(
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
    )
}

fn row(key: &'static str, value: impl IntoElement) -> impl IntoElement {
    view()
        .w_full()
        .flex_row()
        .items_center()
        .gap_3()
        .child(text(tr(key)).flex_1().text_size(px(13.)))
        .child(value)
}
pub(super) fn customize() -> impl IntoElement {
    let modes = [
        ("projects.ask", ProjectOpening::Ask),
        ("projects.new", ProjectOpening::New),
        ("projects.current", ProjectOpening::Current),
    ];
    view()
        .w_full()
        .flex_col()
        .gap_2()
        .child(row(
            "prefs.family",
            config_menu(
                Lucide::Type,
                || {
                    store::editor_pref(|p| {
                        if p.editor_font.is_empty() {
                            "monospace".into()
                        } else {
                            p.editor_font.clone().into()
                        }
                    })
                },
                || px(255.),
                [
                    "monospace",
                    "Menlo",
                    "Consolas",
                    "JetBrains Mono",
                    "DejaVu Sans Mono",
                    "Fira Code",
                ]
                .into_iter()
                .map(|name| {
                    menu_action(name, move || {
                        store::quick_preference(|p| {
                            p.editor_font = if name == "monospace" {
                                String::new()
                            } else {
                                name.to_owned()
                            }
                        })
                    })
                    .into_element()
                })
                .collect(),
            ),
        ))
        .child(row(
            "projects.font",
            config_menu(
                Lucide::Type,
                || store::editor_pref(|p| format!("{} px", p.font_size).into()),
                || px(170.),
                [11, 12, 13, 14, 15, 16, 17, 18, 20, 22, 24, 28, 32]
                    .into_iter()
                    .map(|n| {
                        menu_action(format!("{n} px"), move || {
                            store::quick_preference(|p| p.font_size = n)
                        })
                        .into_element()
                    })
                    .collect(),
            ),
        ))
        .child(row(
            "projects.keymap",
            config_menu(
                Lucide::Settings,
                || match crate::workbench::settings().preset {
                    KeymapPreset::DevEco => "DevEco".into(),
                    KeymapPreset::VsCode => "VS Code".into(),
                },
                || px(190.),
                [
                    ("DevEco", KeymapPreset::DevEco),
                    ("VS Code", KeymapPreset::VsCode),
                ]
                .into_iter()
                .map(|(label, preset)| {
                    menu_action(label, move || {
                        let mut prefs = crate::workbench::settings();
                        prefs.preset = preset;
                        match app_services().project.save_keymap(&prefs) {
                            Ok(()) => crate::workbench::apply_keymap(prefs),
                            Err(e) => store::welcome_error(e.to_string()),
                        }
                    })
                    .into_element()
                })
                .collect(),
            ),
        ))
        .child(row(
            "projects.mode",
            config_menu(
                Lucide::FolderOpen,
                move || {
                    tr(modes
                        .into_iter()
                        .find(|(_, choice)| *choice == projects::settings().opening)
                        .unwrap()
                        .0)()
                },
                || px(200.),
                modes
                    .into_iter()
                    .map(|(key, choice)| {
                        menu_action(tr(key), move || {
                            projects::edit_settings(|p| p.opening = choice);
                        })
                        .into_element()
                    })
                    .collect(),
            ),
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
