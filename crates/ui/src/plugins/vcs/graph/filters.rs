//! Filters other than the free-text search are applied before pagination.
use super::*;
use crate::controls::{menu_action, menu_divider, primary_button};
use nsh_base::menu;
use vcs::AuthorFilter;

#[derive(Default, Clone, Copy, PartialEq)]
enum Field {
    #[default]
    Closed,
    User,
    Path,
    Branch,
}

#[derive(Clone, Default)]
struct Input(String);

pub(super) fn close() {
    crate::projects::local::<Field>().set(Field::Closed);
}

fn edit(field: Field) {
    let text = crate::projects::local::<Log>().with_untracked(|s| match field {
        Field::User => match &s.filter.author {
            AuthorFilter::Text(text) => text.clone(),
            _ => String::new(),
        },
        Field::Path => s.path.clone().unwrap_or_default(),
        Field::Branch => s
            .branch
            .as_ref()
            .map(|r| r.name.clone())
            .unwrap_or_default(),
        Field::Closed => String::new(),
    });
    crate::projects::local::<Input>().set(Input(text));
    crate::projects::local::<Field>().set(field);
}

fn apply(change: impl FnOnce(&mut Log)) {
    close();
    crate::projects::local::<Log>().update(|s| {
        change(s);
        s.filter_by(s.branch.clone());
    });
    load(false);
}

fn item(key: &'static str, f: impl Fn() + 'static) -> AnyElement {
    menu_action(tr(key), f).into_element()
}

fn dropdown(key: &'static str, value: Option<String>, items: Vec<AnyElement>) -> AnyElement {
    let on = value.is_some();
    let label = value.unwrap_or_else(|| nsh_core::t!(key));
    let mut list = menu()
        .offset(px(3.))
        .popup_style(|s| {
            s.p_1()
                .min_w(px(148.))
                .rounded(px(6.))
                .bg(|| theme().popover)
                .border_1()
                .border_color(|| theme().border)
                .shadow_md()
        })
        .trigger(
            view()
                .test_id(&format!("git.dropdown.{key}"))
                .focusable(true)
                .accessible(true)
                .label(SharedString::from(label.clone()))
                .role(AccessibilityRole::Button)
                .focus_visible(|s| s.outline(px(1.)).outline_color(|| theme().ring))
                .flex_row()
                .items_center()
                .h(px(25.))
                .max_w(px(106.))
                .gap_1()
                .px_1()
                .rounded(px(4.))
                .hover(|s| s.bg(|| theme().accent))
                .tooltip(crate::controls::hint_tooltip(SharedString::from(
                    label.clone(),
                )))
                .child(
                    text(SharedString::from(label))
                        .min_w(px(0.))
                        .truncate()
                        .text_size(px(12.))
                        .text_color(move || if on { theme().ring } else { theme().foreground }),
                )
                .child(lucide_icon(Lucide::ChevronDown, 11., || {
                    color(theme().muted_foreground)
                })),
        );
    for entry in items {
        list = list.child(entry);
    }
    list.into_element()
}

const DATES: [(&str, Option<u16>); 5] = [
    ("vcs.any_date", None),
    ("vcs.last_day", Some(1)),
    ("vcs.last_week", Some(7)),
    ("vcs.last_month", Some(30)),
    ("vcs.last_quarter", Some(90)),
];
const KINDS: [(&str, Option<bool>); 3] = [
    ("vcs.all_commits", None),
    ("vcs.only_merges", Some(true)),
    ("vcs.no_merges", Some(false)),
];

pub(super) fn controls() -> AnyElement {
    let log = crate::projects::local::<Log>().get();
    let mut refs = vec![
        item("vcs.all_branches", || apply(|s| s.branch = None)),
        item("vcs.choose_ref", || edit(Field::Branch)),
        menu_divider().into_element(),
    ];
    let current = store::git_branch().unwrap_or_default();
    let mut names = store::git::references();
    names.sort_by_key(|r| r.kind != vcs::RefKind::Local || r.name != current);
    if let Some(head) = names
        .first()
        .filter(|r| r.kind == vcs::RefKind::Local && r.name == current)
        .cloned()
    {
        refs.push(item("vcs.head", move || {
            apply(|s| s.branch = Some(head.clone()))
        }));
    }
    for r in names.into_iter().take(9) {
        let name = match r.kind {
            vcs::RefKind::Local => r.name.clone(),
            vcs::RefKind::Remote => format!("{} · {}", nsh_core::t!("vcs.remotes"), r.name),
            vcs::RefKind::Tag => format!("{} · {}", nsh_core::t!("vcs.tags"), r.name),
        };
        refs.push(
            menu_action(SharedString::from(name), move || {
                apply(|s| s.branch = Some(r.clone()))
            })
            .into_element(),
        );
    }
    let mut authors = vec![
        item("vcs.any_user", || {
            apply(|s| s.filter.author = AuthorFilter::All)
        }),
        item("vcs.me", || apply(|s| s.filter.author = AuthorFilter::Me)),
        item("vcs.enter_user", || edit(Field::User)),
    ];
    for author in log
        .rows
        .iter()
        .map(|r| r.commit.author.clone())
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .take(9)
    {
        authors.push(
            menu_action(SharedString::from(author.clone()), move || {
                apply(|s| s.filter.author = AuthorFilter::Text(author.clone()))
            })
            .into_element(),
        );
    }
    let mut paths = vec![
        item("vcs.any_path", || {
            apply(|s| {
                s.path = None;
                s.excluded.clear();
            })
        }),
        item("vcs.enter_path", || edit(Field::Path)),
    ];
    if let Some((root, path)) = store::active_file_index()
        .and_then(store::plugin_file)
        .and_then(|f| store::git::locate(&f.full_path))
        && root == log.root
    {
        paths.push(item("vcs.active_file", move || {
            apply(|s| s.path = Some(path.clone()))
        }));
    }
    let roots = store::git::roots().repos;
    let mut path_label = log.path.clone();
    if roots.len() > 1 {
        paths.push(menu_divider().into_element());
        paths.push(item("vcs.all_roots", || {
            apply(|s| {
                s.excluded.clear();
                s.branch = None;
            })
        }));
        let count = roots.iter().filter(|r| !log.excluded.contains(*r)).count();
        if count < roots.len() {
            path_label = Some(format!(
                "{} {count}/{}",
                nsh_core::t!("vcs.filter_path"),
                roots.len()
            ));
        }
        for root in &roots {
            let checked = !log.excluded.contains(root);
            let path = root.clone();
            let label = SharedString::from(root.display().to_string());
            paths.push(
                nsh_base::menu_item()
                    .disabled(checked && count == 1)
                    .style_when(checked && count == 1, |s| s.opacity(0.5))
                    .px_2()
                    .py_1()
                    .rounded(px(4.))
                    .hover(|s| s.bg(|| theme().accent))
                    .on_select(move || {
                        if checked && count == 1 {
                            return;
                        }
                        apply(|s| {
                            s.branch = None;
                            if checked {
                                s.excluded.insert(path.clone());
                            } else {
                                s.excluded.remove(&path);
                            }
                        });
                    })
                    .child(
                        view()
                            .flex_row()
                            .gap_2()
                            .items_center()
                            .child(lucide_icon(
                                if checked {
                                    Lucide::SquareCheck
                                } else {
                                    Lucide::Square
                                },
                                14.,
                                || color(theme().ring),
                            ))
                            .child(
                                text(label)
                                    .text_size(px(12.))
                                    .text_color(|| theme().foreground),
                            ),
                    )
                    .into_element(),
            );
        }
    }
    let date = DATES
        .iter()
        .find(|(_, v)| v.is_some() && *v == log.filter.days)
        .map(|(k, _)| nsh_core::t!(*k));
    let kind = KINDS
        .iter()
        .find(|(_, v)| v.is_some() && *v == log.filter.merges)
        .map(|(k, _)| nsh_core::t!(*k));
    let author = match log.filter.author {
        AuthorFilter::Me => Some(nsh_core::t!("vcs.me")),
        AuthorFilter::Text(text) => Some(text),
        AuthorFilter::All => None,
    };
    view()
        .flex_row()
        .items_center()
        .min_w(px(0.))
        .gap_1()
        .child(dropdown(
            "vcs.filter_branch",
            log.branch.map(|b| b.name),
            refs,
        ))
        .child(dropdown("vcs.filter_user", author, authors))
        .child(dropdown(
            "vcs.filter_date",
            date,
            DATES
                .into_iter()
                .map(|(key, d)| item(key, move || apply(|s| s.filter.days = d)))
                .collect(),
        ))
        .child(dropdown("vcs.filter_path", path_label, paths))
        .child(dropdown(
            "vcs.filter_type",
            kind,
            KINDS
                .into_iter()
                .map(|(key, m)| item(key, move || apply(|s| s.filter.merges = m)))
                .collect(),
        ))
        .child(icon_button(
            Lucide::RotateCcw,
            tr("vcs.clear_filters"),
            || false,
            || open(None),
        ))
        .into_element()
}

pub(super) fn entry() -> AnyElement {
    let field = crate::projects::local::<Field>().get();
    let key = match field {
        Field::Closed => return view().into_element(),
        Field::User => "vcs.enter_user",
        Field::Path => "vcs.enter_path",
        Field::Branch => "vcs.choose_ref",
    };
    let input = crate::projects::local::<Input>();
    let error = signal(false);
    view()
        .w_full()
        .h(px(34.))
        .px_2()
        .gap_2()
        .flex_row()
        .items_center()
        .child(lucide_icon(Lucide::ListFilter, 14., || color(theme().ring)))
        .child(
            text(tr(key))
                .text_size(px(12.))
                .text_color(|| theme().foreground),
        )
        .child(
            text_field()
                .flex_1()
                .h(px(26.))
                .value(move || input.with(|s| s.0.clone()))
                .on_change(move |s: &str| {
                    input.set(Input(s.into()));
                    error.set(false);
                }),
        )
        .child(when(
            move || error.get(),
            || {
                text(tr("vcs.invalid_filter"))
                    .text_color(|| theme().destructive)
                    .text_size(px(12.))
            },
        ))
        .child(primary_button(tr("vcs.apply_filter"), move || {
            let value = input.get_untracked().0.trim().to_owned();
            match field {
                Field::User => apply(|s| {
                    s.filter.author = if value.is_empty() {
                        AuthorFilter::All
                    } else {
                        AuthorFilter::Text(value)
                    }
                }),
                Field::Path => {
                    let path = value.trim_end_matches('/').to_owned();
                    if !value.is_empty() && !vcs::valid_path(&path) {
                        error.set(true);
                        return;
                    }
                    apply(|s| s.path = (!path.is_empty()).then_some(path));
                }
                Field::Branch => {
                    let branch = store::git::references()
                        .into_iter()
                        .find(|r| r.name == value);
                    if branch.is_none() && !value.is_empty() {
                        error.set(true);
                        return;
                    }
                    apply(|s| s.branch = branch);
                }
                _ => {}
            }
        }))
        .child(secondary_button(tr("modals.cancel"), close))
        .into_element()
}
