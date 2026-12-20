//! Project groups are welcome preferences. Membership never moves project files.
use super::*;
use std::collections::BTreeSet;

#[derive(Clone, Default)]
enum Action {
    #[default]
    Closed,
    New(Option<PathBuf>),
    Rename(String),
    Clean(Vec<PathBuf>),
}

#[derive(Clone, Default)]
struct Edit {
    action: Action,
    name: String,
}

impl Edit {
    fn issue(&self, prefs: &WelcomeSettings) -> Option<&'static str> {
        let name = self.name.trim();
        if name.is_empty() {
            return Some("projects.name");
        }
        if !matches!(&self.action, Action::Rename(old) if old == name)
            && names(prefs).contains(name)
        {
            return Some("projects.name_taken");
        }
        None
    }
}

fn edit() -> Signal<Edit> {
    projects::local()
}
pub(crate) fn editing() -> bool {
    edit().with(|e| !matches!(e.action, Action::Closed))
}
fn close() {
    edit().set(Edit::default())
}
pub(crate) fn new_group() {
    create(None);
}
pub(super) fn create(path: Option<PathBuf>) {
    edit().set(Edit {
        action: Action::New(path),
        name: String::new(),
    });
}
pub(crate) fn clean() {
    store::check_recent_paths(|paths| {
        if editing() {
            return;
        }
        if paths.is_empty() {
            store::welcome_error(nsh_core::t!("projects.no_missing"));
            return;
        }
        edit().set(Edit {
            action: Action::Clean(paths),
            name: String::new(),
        });
    });
}

pub(super) fn names(prefs: &WelcomeSettings) -> BTreeSet<String> {
    // Older settings stored membership only. Keep those names on first edit.
    prefs
        .group_names
        .iter()
        .chain(prefs.groups.values())
        .cloned()
        .collect()
}

fn assign(prefs: &mut WelcomeSettings, path: PathBuf, name: &str) {
    if let Some(old) = prefs.groups.remove(&path) {
        prefs.group_names.insert(old);
    }
    if !name.is_empty() {
        prefs.pinned.remove(&path);
        prefs.collapsed.remove(name);
        prefs.group_names.insert(name.into());
        prefs.groups.insert(path, name.into());
    }
}

pub(super) fn move_to(path: PathBuf, name: &str) {
    projects::edit_settings(|prefs| assign(prefs, path, name));
}

fn replace(prefs: &mut WelcomeSettings, old: &str, new: Option<&str>) {
    prefs.group_names.remove(old);
    let collapsed = prefs.collapsed.remove(old);
    if let Some(name) = new {
        prefs.group_names.insert(name.into());
        if collapsed {
            prefs.collapsed.insert(name.into());
        }
        for group in prefs
            .groups
            .values_mut()
            .filter(|name| name.as_str() == old)
        {
            *group = name.into();
        }
    } else {
        prefs.groups.retain(|_, name| name.as_str() != old);
    }
}

fn confirm() {
    let e = edit().get_untracked();
    if let Action::Clean(paths) = e.action {
        close();
        store::clean_recent_paths(paths);
        return;
    }
    if e.issue(&projects::settings()).is_some() {
        return;
    }
    let name = e.name.trim();
    if projects::edit_settings(|s| match e.action {
        Action::New(Some(path)) => assign(s, path, name),
        Action::New(None) => {
            s.group_names.insert(name.into());
        }
        Action::Rename(old) => replace(s, &old, Some(name)),
        _ => {}
    }) {
        store::set_search_query(String::new());
        close();
    }
}

fn title() -> &'static str {
    edit().with(|e| match e.action {
        Action::Rename(_) => "projects.rename_group",
        Action::Clean(_) => "projects.clean",
        _ => "projects.new_group",
    })
}

pub(crate) fn dialog() -> impl IntoElement {
    crate::windows::tool_window(
        "project-group",
        nsh_core::desktop::WindowKind::Dialog,
        (440., 230.),
        || nsh_core::t!(title()),
        editing,
        |v| {
            if !v {
                close()
            }
        },
        || {
            crate::modals::dismiss_on_escape(close);
            let cleaning = edit().with_untracked(|e| matches!(e.action, Action::Clean(_)));
            let issue = computed(move || {
                if cleaning {
                    return None;
                }
                edit().with(|e| e.issue(&projects::settings()))
            });
            view()
                .size_full()
                .p_4()
                .gap_2()
                .flex_col()
                .bg(|| theme().background)
                .child(text(|| tr(title())()).font_weight(FontWeight::SEMIBOLD))
                .child(if cleaning {
                    let paths = edit().with_untracked(|e| match &e.action {
                        Action::Clean(paths) => paths.clone(),
                        _ => Vec::new(),
                    });
                    view()
                        .flex_col()
                        .w_full()
                        .flex_1()
                        .min_h(px(0.))
                        .gap_2()
                        .child(
                            text(tr("projects.clean_hint"))
                                .text_size(px(12.))
                                .text_color(|| theme().muted_foreground),
                        )
                        .child(
                            scroll().flex_1().w_full().min_h(px(0.)).child(
                                view()
                                    .w_full()
                                    .flex_col()
                                    .gap_1()
                                    .children(paths.into_iter().map(|p| {
                                        let display = p.display().to_string();
                                        text(display.clone())
                                            .w_full()
                                            .number_of_lines(1u32)
                                            .text_overflow(EllipsizeMode::Middle)
                                            .tooltip(hint_tooltip(display))
                                            .text_size(px(12.))
                                            .into_element()
                                    })),
                            ),
                        )
                } else {
                    view()
                        .flex_col()
                        .w_full()
                        .flex_1()
                        .min_h(px(0.))
                        .gap_2()
                        .child(
                            text_field()
                                .test_id("recent-group-name")
                                .auto_focus(true)
                                .placeholder(tr_string("projects.name"))
                                .on_submit(|_: &str| confirm())
                                .w_full()
                                .value(|| edit().with(|e| e.name.clone()))
                                .on_change(|s: &str| edit().update(|e| e.name = s.to_owned())),
                        )
                        .child(dynamic(move || {
                            issue
                                .get()
                                .filter(|&key| key != "projects.name")
                                .map(|key| {
                                    text(tr(key))
                                        .text_size(px(12.))
                                        .text_color(|| theme().destructive)
                                })
                        }))
                })
                .child(
                    view()
                        .flex_row()
                        .justify_end()
                        .gap_2()
                        .child(secondary_button(tr("projects.cancel"), close))
                        .child(
                            primary_button(
                                tr(if cleaning {
                                    "welcome.remove_recent"
                                } else {
                                    "projects.apply"
                                }),
                                confirm,
                            )
                            .test_id("recent-group-confirm")
                            .disabled(move || issue.get().is_some()),
                        ),
                )
        },
    )
}

pub(super) fn menu(name: &str) -> Vec<AnyElement> {
    let rename = name.to_owned();
    let remove = name.to_owned();
    vec![
        icon_menu_action(
            Some(Lucide::Pencil),
            tr("projects.rename_group"),
            None,
            move || {
                edit().set(Edit {
                    action: Action::Rename(rename.clone()),
                    name: rename.clone(),
                });
            },
        )
        .into_element(),
        icon_menu_action(
            Some(Lucide::CircleMinus),
            tr("projects.remove_group"),
            None,
            move || {
                projects::edit_settings(|s| replace(s, &remove, None));
            },
        )
        .into_element(),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_groups_survive_moves_and_renames_keep_collapse_and_pins() {
        let mut prefs = WelcomeSettings::default();
        let path = PathBuf::from("demo");
        prefs.groups.insert(path.clone(), "A".into());
        assign(&mut prefs, path.clone(), "B");
        assert!(prefs.group_names.contains("A"));
        prefs.collapsed.insert("B".into());
        prefs.pinned.insert(path.clone());
        replace(&mut prefs, "B", Some("C"));
        assert_eq!(prefs.groups[&path], "C");
        assert!(prefs.collapsed.contains("C"));
        assert_eq!(
            Edit {
                action: Action::New(None),
                name: " C ".into()
            }
            .issue(&prefs),
            Some("projects.name_taken")
        );
        replace(&mut prefs, "C", None);
        assert!(prefs.pinned.contains(&path));
        assert!(prefs.groups.is_empty());
        assert!(prefs.collapsed.is_empty());
        assert_eq!(names(&prefs), BTreeSet::from(["A".into()]));
    }
}
