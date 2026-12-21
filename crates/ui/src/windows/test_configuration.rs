//! Test run configurations. Keep edits in the owning project until Apply.
mod arguments;
mod profile;
mod selectors;
#[cfg(test)]
mod tests;

use super::tool_window;
use crate::{
    controls::{
        button, icon_button, icon_menu, lucide_icon, menu_action, option_checkbox, primary_button,
        secondary_button, secondary_icon_button, text_field,
    },
    i18n::{tr, tr_string},
    icons::Lucide,
    modals::dialogs::form_row,
    store::{
        self,
        testing::{self, Mode, tree},
    },
};
use nsh_base::theme;
use nsh_core::{desktop::WindowKind, prelude::*};
use open_deveco_core::{TestKind, TestOptions};
use profile::{Profile, Scope};
use std::path::PathBuf;

const KINDS: [(TestKind, &str); 2] = [
    (TestKind::LocalTest, "testing.local"),
    (TestKind::OhosInstrumentTest, "testing.instrument"),
];

#[derive(Default, Clone, PartialEq, Eq)]
struct Profiles {
    rows: Vec<Profile>,
    active: usize,
}
#[derive(Clone, Default)]
struct Editor {
    root: PathBuf,
    open: bool,
    saved: Profiles,
    draft: Profiles,
    child: Option<Child>,
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum Child {
    Arguments,
    Choices(Scope),
    MissingFile,
}

fn editor() -> Signal<Editor> {
    crate::projects::local()
}
fn profile() -> Profile {
    editor().with(|d| d.draft.rows[d.draft.active].clone())
}
fn update(f: impl FnOnce(&mut Profile)) {
    editor().update(|d| f(&mut d.draft.rows[d.draft.active]));
}
fn modules() -> Vec<String> {
    let mut names: Vec<_> = store::search_modules().into_iter().map(|m| m.0).collect();
    tree().with(|t| {
        for s in &t.suites {
            if !names.contains(&s.module) {
                names.push(s.module.clone());
            }
        }
    });
    names
}
fn initial(kind: TestKind, options: TestOptions) -> Profile {
    let module = tree()
        .with_untracked(|t| {
            t.suites
                .iter()
                .find(|s| s.kind == kind)
                .map(|s| s.module.clone())
        })
        .or_else(|| modules().into_iter().next())
        .unwrap_or_default();
    Profile::new(kind, module, options)
}
pub(crate) fn open() {
    let root = store::current_project_root();
    let mut saved = editor().with_untracked(|d| {
        if d.root == root {
            d.saved.clone()
        } else {
            Profiles::default()
        }
    });
    if saved.rows.is_empty() {
        let (selected, options) =
            tree().with_untracked(|t| (t.selected.clone(), t.options.clone()));
        let kind = selected
            .as_ref()
            .map(|id| id.kind)
            .or_else(|| tree().with_untracked(|t| t.suites.first().map(|s| s.kind)))
            .unwrap_or(TestKind::LocalTest);
        let mut row = initial(kind, options);
        if let Some(id) = selected
            && let Some(file) = tree().with_untracked(|t| {
                t.suites
                    .iter()
                    .find(|s| {
                        s.qualified_name() == id.suite && s.kind == kind && s.module == id.module
                    })
                    .map(|s| s.file.to_string_lossy().into_owned())
            })
        {
            row.module = id.module;
            row.file = file;
            row.suite = id.suite;
            row.scope = if id.case.is_some() {
                Scope::Method
            } else {
                Scope::Suite
            };
            row.method = id.case.unwrap_or_default();
        }
        saved.rows.push(row);
    }
    editor().set(Editor {
        root,
        open: true,
        draft: saved.clone(),
        saved,
        child: None,
    });
}
fn close() {
    editor().update(|d| {
        d.child = None;
        d.open = false;
        d.draft.clone_from(&d.saved);
    });
}
fn close_child() {
    editor().update(|d| d.child = None);
}
fn error() -> Option<&'static str> {
    let p = profile();
    if tree().with(|t| t.scanning) {
        return Some("testing.scanning");
    }
    if editor().with(|d| {
        d.draft.rows.iter().enumerate().any(|(i, other)| {
            i != d.draft.active && other.kind == p.kind && other.title() == p.title()
        })
    }) {
        return Some("test_configuration.duplicate");
    }
    p.options()
        .err()
        .or_else(|| tree().with(|t| p.targets(&t.suites).err()))
}
fn apply(run: Option<Mode>, dismiss: bool) {
    crate::projects::on_project(|| apply_draft(run, dismiss))
}

fn apply_draft(run: Option<Mode>, dismiss: bool) {
    if error().is_some()
        || editor().with_untracked(|d| {
            !d.open || d.child.is_some() || d.root != store::current_project_root()
        })
    {
        return;
    }
    let p = profile();
    let Ok(options) = p.options() else {
        return;
    };
    let Ok(targets) = tree().with_untracked(|t| p.targets(&t.suites)) else {
        return;
    };
    if run.is_some() && (!testing::can_run() || (run == Some(Mode::Debug) && targets.len() != 1)) {
        return;
    }
    editor().update(|d| d.saved.clone_from(&d.draft));
    tree().update(|t| t.options = options);
    if dismiss {
        close();
    }
    if let Some(mode) = run {
        testing::run_configured((p.module, p.kind), targets, mode);
    }
}

pub(crate) fn window() -> impl IntoElement {
    tool_window(
        "test-configurations",
        WindowKind::Dialog,
        (937., 700.),
        tr_string("run_config.title"),
        || editor().with(|d| d.open),
        |open| {
            if !open {
                close()
            }
        },
        content,
    )
}

fn title(key: &'static str) -> impl IntoElement {
    crate::controls::viewport::title_bar(34.).child(
        crate::controls::viewport::centered_title().child(
            text(tr(key))
                .truncate()
                .font_weight(FontWeight::SEMIBOLD)
                .text_size(px(13.)),
        ),
    )
}
fn content() -> View {
    let blocked = || editor().with(|d| d.child.is_some());
    crate::modals::dismiss_on_escape(move || if blocked() { close_child() } else { close() });
    view()
        .size_full()
        .flex_col()
        .min_h(px(0.))
        .bg(|| theme().sidebar)
        .text_color(|| theme().foreground)
        .child(
            super::modal_background(blocked)
                .flex_col()
                .child(title("run_config.title"))
                .child(
                    view()
                        .w_full()
                        .flex_1()
                        .min_h(px(0.))
                        .flex_row()
                        .border_t_1()
                        .border_color(|| theme().border)
                        .child(sidebar())
                        .child(
                            view()
                                .flex_1()
                                .h_full()
                                .min_w(px(0.))
                                .flex_col()
                                .child(scroll().w_full().flex_1().min_h(px(0.)).child(details()))
                                .child(when(
                                    || error().is_some(),
                                    || {
                                        text(|| {
                                            error().map_or_else(SharedString::default, |k| tr(k)())
                                        })
                                        .test_id("test-configuration-error")
                                        .px_3()
                                        .py_1()
                                        .text_size(px(12.))
                                        .text_color(|| theme().destructive)
                                    },
                                )),
                        ),
                )
                .child(footer()),
        )
        .child(arguments::window())
        .child(selectors::window())
}

fn sidebar() -> View {
    let single = || editor().with(|d| d.draft.rows.len() < 2);
    let mut add = icon_menu(Lucide::Plus, "run_config.new", 26.);
    for (kind, key) in KINDS {
        add = add.child(menu_action(tr(key), move || {
            let p = initial(kind, TestOptions::default());
            editor().update(|d| {
                d.draft.active = d.draft.rows.len();
                d.draft.rows.push(p);
            });
        }));
    }
    view()
        .w(relative(0.285))
        .min_w(px(126.))
        .max_w(px(267.))
        .flex_shrink_0()
        .h_full()
        .flex_col()
        .border_r_1()
        .border_color(|| theme().border)
        .child(
            view()
                .w_full()
                .flex_row()
                .items_center()
                .h(px(30.))
                .border_b_1()
                .border_color(|| theme().border)
                .child(add)
                .child(
                    icon_button(
                        Lucide::Minus,
                        tr("run_config.remove"),
                        || false,
                        || {
                            editor().update(|d| {
                                let list = &mut d.draft;
                                if list.rows.len() > 1 {
                                    list.rows.remove(list.active);
                                    list.active = list.active.min(list.rows.len() - 1);
                                }
                            })
                        },
                    )
                    .disabled(single)
                    .style_when(single, |s| s.opacity(0.4)),
                )
                .child(icon_button(
                    Lucide::Copy,
                    tr("run_config.copy"),
                    || false,
                    || {
                        editor().update(|d| {
                            let list = &mut d.draft;
                            let mut copy = list.rows[list.active].clone();
                            let base = copy.title();
                            let mut n = 2;
                            loop {
                                copy.name = format!("{base} ({n})");
                                if list
                                    .rows
                                    .iter()
                                    .all(|p| p.kind != copy.kind || p.title() != copy.name)
                                {
                                    break;
                                }
                                n += 1;
                            }
                            list.active = list.rows.len();
                            list.rows.push(copy);
                        })
                    },
                )),
        )
        .child(
            scroll().flex_1().min_h(px(0.)).w_full().child(
                view()
                    .w_full()
                    .flex_col()
                    .p_1()
                    .children(KINDS.map(|(kind, key)| {
                        let icon = if kind == TestKind::LocalTest {
                            Lucide::Check
                        } else {
                            Lucide::Smartphone
                        };
                        let rows = computed(move || {
                            editor().with(|d| {
                                d.draft
                                    .rows
                                    .iter()
                                    .enumerate()
                                    .filter(|(_, p)| p.kind == kind)
                                    .map(|(i, p)| (i, p.title()))
                                    .collect::<Vec<_>>()
                            })
                        });
                        let expanded = signal(true);
                        view()
                            .w_full()
                            .flex_col()
                            .child(
                                button()
                                    .w_full()
                                    .h(px(25.))
                                    .flex_row()
                                    .items_center()
                                    .justify_start()
                                    .gap_1()
                                    .test_id(key)
                                    .on_press(move || {
                                        if let Some((i, _)) = rows.get().first() {
                                            let selected = profile().kind == kind;
                                            expanded.set(!selected || !expanded.get());
                                            editor().update(|d| d.draft.active = *i);
                                        } else {
                                            let p = initial(kind, TestOptions::default());
                                            expanded.set(true);
                                            editor().update(|d| {
                                                d.draft.active = d.draft.rows.len();
                                                d.draft.rows.push(p);
                                            });
                                        }
                                    })
                                    .child(lucide_icon(
                                        move || {
                                            if expanded.get() && !rows.get().is_empty() {
                                                Lucide::ChevronDown
                                            } else {
                                                Lucide::ChevronRight
                                            }
                                        },
                                        12.,
                                        || color(theme().muted_foreground),
                                    ))
                                    .child(lucide_icon(icon, 14., || color(theme().ring)))
                                    .child(
                                        text(tr(key))
                                            .truncate()
                                            .min_w(px(0.))
                                            .text_size(px(13.))
                                            .font_weight(FontWeight::SEMIBOLD),
                                    ),
                            )
                            .child(when(
                                move || expanded.get(),
                                move || {
                                    dynamic(move || {
                                        rows.get()
                                            .into_iter()
                                            .map(|(index, name)| {
                                                let active = move || {
                                                    editor().with(|d| d.draft.active == index)
                                                };
                                                button()
                                                    .w_full()
                                                    .h(px(23.))
                                                    .pl(px(25.))
                                                    .pr_1()
                                                    .rounded(px(4.))
                                                    .flex_row()
                                                    .items_center()
                                                    .justify_start()
                                                    .gap_1()
                                                    .selected(active)
                                                    .bg(move || {
                                                        if active() {
                                                            theme().ring.opacity(0.16)
                                                        } else {
                                                            AdaptiveColor::TRANSPARENT
                                                        }
                                                    })
                                                    .hover(|s| s.bg(|| theme().accent))
                                                    .on_press(move || {
                                                        editor().update(|d| d.draft.active = index)
                                                    })
                                                    .child(lucide_icon(icon, 13., || {
                                                        color(theme().ring)
                                                    }))
                                                    .child(
                                                        text(name)
                                                            .flex_1()
                                                            .truncate()
                                                            .min_w(px(0.))
                                                            .text_size(px(13.)),
                                                    )
                                                    .into_element()
                                            })
                                            .collect::<Vec<_>>()
                                    })
                                },
                            ))
                            .into_element()
                    })),
            ),
        )
}
fn details() -> View {
    view()
        .w_full()
        .min_w(px(0.))
        .flex_col()
        .p_4()
        .gap_3()
        .child(form_row(
            "run_config.name",
            text_field()
                .test_id("test-name")
                .w_full()
                .h(px(27.))
                .value(|| profile().name)
                .placeholder(|| profile().title())
                .on_change(|v: &str| update(|p| p.name = v.into())),
        ))
        .child(
            view()
                .w_full()
                .border_b_1()
                .border_color(|| theme().border)
                .child(
                    text(tr("run_config.general"))
                        .text_size(px(13.))
                        .px_3()
                        .py_2()
                        .border_b(px(2.))
                        .border_color(|| theme().ring),
                ),
        )
        .child(selectors::fields())
        .child(arguments::parameters())
        .child(when(
            || profile().kind == TestKind::OhosInstrumentTest,
            || {
                view()
                    .w_full()
                    .flex_col()
                    .gap_2()
                    .child(section("run_config.installation"))
                    .child(option_checkbox(
                        "run_config.dependencies",
                        || !profile().options.skip_dependencies,
                        |v| update(|p| p.options.skip_dependencies = !v),
                    ))
                    .child(option_checkbox(
                        "test_configuration.only_test",
                        || profile().options.only_test_package,
                        |v| update(|p| p.options.only_test_package = v),
                    ))
                    .child(option_checkbox(
                        "test_configuration.capture",
                        || profile().options.capture_failures,
                        |v| update(|p| p.options.capture_failures = v),
                    ))
            },
        ))
        .child(section("run_config.before"))
        .child(
            view()
                .w_full()
                .flex_row()
                .items_center()
                .gap_2()
                .px_2()
                .h(px(30.))
                .bg(|| theme().background)
                .border_1()
                .border_color(|| theme().border)
                .child(lucide_icon(Lucide::Hammer, 14., || color(theme().ring)))
                .child(
                    text(|| {
                        tr(if profile().kind == TestKind::LocalTest {
                            "test_configuration.build_local"
                        } else {
                            "test_configuration.build_instrument"
                        })()
                    })
                    .text_size(px(13.)),
                ),
        )
}
fn section(key: &'static str) -> View {
    view()
        .w_full()
        .flex_row()
        .items_center()
        .gap_2()
        .child(
            text(tr(key))
                .text_size(px(13.))
                .font_weight(FontWeight::MEDIUM),
        )
        .child(view().flex_1().h(px(1.)).bg(|| theme().border))
}
fn buttons() -> View {
    view()
        .w_full()
        .flex_row()
        .flex_wrap()
        .flex_shrink_0()
        .items_center()
        .justify_end()
        .gap_2()
        .px_3()
        .py_2()
}
fn footer() -> View {
    let invalid = || error().is_some();
    let busy = move || invalid() || !testing::can_run();
    let unchanged = move || invalid() || editor().with(|d| d.draft == d.saved);
    buttons()
        .border_t_1()
        .border_color(|| theme().border)
        .child(
            view()
                .flex_row()
                .items_center()
                .child(
                    secondary_icon_button(Lucide::Play, tr("toolbar.run"), || {
                        apply(Some(Mode::Run), true)
                    })
                    .test_id("test-run")
                    .disabled(busy)
                    .style_when(busy, |s| s.opacity(0.45)),
                )
                .child(
                    icon_menu(Lucide::ChevronDown, "test_configuration.more", 28.)
                        .child(
                            menu_action(tr("toolbar.debug"), || apply(Some(Mode::Debug), true))
                                .disabled(move || {
                                    busy()
                                        || tree().with(|t| {
                                            profile()
                                                .targets(&t.suites)
                                                .is_ok_and(|targets| targets.len() != 1)
                                        })
                                }),
                        )
                        .child(
                            menu_action(tr("testing.with_coverage"), || {
                                apply(Some(Mode::Coverage), true)
                            })
                            .disabled(busy),
                        ),
                ),
        )
        .child(secondary_button(tr("modals.cancel"), close).test_id("test-cancel"))
        .child(
            secondary_button(tr("settings.apply"), || apply(None, false))
                .test_id("test-apply")
                .disabled(unchanged)
                .style_when(unchanged, |s| s.opacity(0.45)),
        )
        .child(
            primary_button(tr("modals.ok"), || apply(None, true))
                .test_id("test-ok")
                .disabled(invalid)
                .style_when(invalid, |s| s.opacity(0.45)),
        )
}
