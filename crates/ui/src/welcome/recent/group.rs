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
        Action::Rename(_) => "projects.rename_group_title",
        Action::Clean(_) => "projects.clean",
        _ => "projects.create_group_title",
    })
}

pub(crate) fn dialog() -> impl IntoElement {
    view().child(group_window(false)).child(group_window(true))
}

fn group_window(cleaning: bool) -> impl IntoElement {
    let (id, size) = if cleaning {
        ("project-group-clean", (440., 230.))
    } else {
        ("project-group", (270., 138.))
    };
    let mut attrs = nsh_core::desktop::WindowAttributes::default();
    let compact = Some(Some(nsh_core::geometry::Size::new(px(270.), px(138.))));
    attrs.min_size = compact;
    if !cleaning {
        // Do not restore the size of the previous shared cleanup dialog.
        attrs.max_size = compact;
        attrs.resizable = Some(false);
    }
    crate::windows::tool_window(
        id,
        nsh_core::desktop::WindowKind::Dialog,
        size,
        || nsh_core::t!(title()),
        move || {
            edit().with(|e| match e.action {
                Action::Closed => false,
                Action::Clean(_) => cleaning,
                _ => !cleaning,
            })
        },
        |v| {
            if !v {
                close()
            }
        },
        move || {
            crate::modals::dismiss_on_escape(close);
            let issue = computed(move || {
                if cleaning {
                    return None;
                }
                edit().with(|e| e.issue(&projects::settings()))
            });
            view()
                .size_full()
                .flex_col()
                .bg(|| theme().background)
                .child(title_bar())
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
                        .p_3()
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
                    name_field(issue)
                })
                .child(
                    view()
                        .flex_row()
                        .justify_end()
                        .px_3()
                        .pb(px(11.))
                        .gap_3()
                        .child(
                            secondary_button(tr("projects.cancel"), close)
                                .min_w(px(78.))
                                .h(px(24.)),
                        )
                        .child(
                            primary_button(
                                tr(if cleaning {
                                    "welcome.remove_recent"
                                } else {
                                    "projects.apply"
                                }),
                                confirm,
                            )
                            .min_w(px(72.))
                            .h(px(24.))
                            .test_id("recent-group-confirm")
                            .disabled(move || issue.get().is_some()),
                        ),
                )
        },
    )
    .restore_bounds(cleaning)
    .attributes(attrs)
}

fn title_bar() -> impl IntoElement {
    view()
        .relative()
        .w_full()
        .flex_shrink_0()
        .child(crate::windows::window_title_bar(
            Lucide::FolderOpen,
            || tr(title())(),
            None,
        ))
        // Dialogs use app-drawn controls on macOS. Other hosts keep the native buttons.
        .child((os() == nsh_core::platform::Os::MacOs).then(|| {
            view()
                .test_id("recent-group-close")
                .absolute()
                .top(px(5.))
                .left(px(6.))
                .size(px(24.))
                .role(AccessibilityRole::Button)
                .label(tr("modals.close"))
                .focusable(false)
                .window_control(nsh_core::desktop::WindowControl::Close)
                .on_press(|_: &()| close())
                .items_center()
                .justify_center()
                .child(
                    view()
                        .size(px(12.))
                        .rounded_full()
                        .bg(|| theme().destructive),
                )
        }))
}

fn name_field(issue: Memo<Option<&'static str>>) -> View {
    let name = edit().with_untracked(|e| e.name.clone());
    let end = name.encode_utf16().count() as u32;
    let (_, field) = crate::controls::selected_input(name, end);
    view()
        .flex_col()
        .w_full()
        .flex_1()
        .min_h(px(0.))
        .pt_1()
        .px_3()
        .gap_1()
        .child(
            text(move || tr(issue.get().unwrap_or("projects.name"))())
                .h(px(20.))
                .truncate()
                .text_size(px(13.))
                .text_color(move || {
                    if issue.get() == Some("projects.name_taken") {
                        theme().destructive
                    } else {
                        theme().foreground
                    }
                }),
        )
        .child(
            field
                .test_id("recent-group-name")
                .label(tr("projects.name"))
                .on_submit(|_: &str| confirm())
                .w_full()
                .h(px(28.))
                .value(|| edit().with(|e| e.name.clone()))
                .on_change(|s: &str| edit().update(|e| e.name = s.to_owned())),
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
