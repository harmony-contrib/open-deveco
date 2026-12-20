//! Right-hand build tool window. Keep tree state local to its owning panel.
use crate::{
    controls::{
        icon_button, icon_menu_check_action, lucide_icon, popup_menu, select_trigger, text_field,
        tool_title,
    },
    i18n::tr,
    icons::Lucide,
    store::{self, configurations, hvigor},
};
use nsh_base::{button, theme};
use nsh_core::prelude::*;
use open_deveco_core::{BuildMode, HvigorTask};
use std::collections::{BTreeMap, BTreeSet};

fn row() -> View {
    view().flex_row().items_center().min_w(px(0.)).w_full()
}

#[derive(Clone, Default, PartialEq)]
struct Expansion {
    collapsed: bool,
    exceptions: BTreeSet<String>,
}
impl Expansion {
    fn open(&self, id: &str) -> bool {
        self.collapsed == self.exceptions.contains(id)
    }
    fn toggle(&mut self, id: &str) {
        if !self.exceptions.remove(id) {
            self.exceptions.insert(id.into());
        }
    }
}

fn folder(
    expansion: Signal<Expansion>,
    id: String,
    label: String,
    level: usize,
    children: Vec<AnyElement>,
) -> View {
    let open = expansion.with_untracked(|s| s.open(&id));
    let mut root = view().flex_col().w_full().min_w(px(0.)).child(
        row()
            .pl(px(6. + level as f32 * 14.))
            .h(px(23.))
            .gap_1()
            .hover(|s| s.bg(|| theme().accent))
            .on_press(move |_: &PressEvent| expansion.update(|s| s.toggle(&id)))
            .child(lucide_icon(
                if open {
                    Lucide::ChevronDown
                } else {
                    Lucide::ChevronRight
                },
                13.,
                || color(theme().muted_foreground),
            ))
            .child(lucide_icon(
                if level == 0 {
                    Lucide::FolderRoot
                } else {
                    Lucide::Folder
                },
                15.,
                || color(theme().muted_foreground),
            ))
            .child(
                text(label)
                    .text_size(px(13.))
                    .truncate()
                    .text_color(|| theme().foreground),
            ),
    );
    if open {
        root = root.children(children)
    }
    root
}

fn task_row(task: HvigorTask, selected: Signal<Option<HvigorTask>>, level: usize) -> AnyElement {
    let label = task.name.clone();
    let description = if task.description.is_empty() {
        label.clone()
    } else {
        task.description.clone()
    };
    let key = task.clone();
    let launch = task.clone();
    row()
        .h(px(23.))
        .pl(px(21. + level as f32 * 14.))
        .gap_1()
        .style_when(
            move || selected.with(|s| s.as_ref() == Some(&key)),
            |s| s.bg(|| theme().accent),
        )
        .hover(|s| s.bg(|| theme().accent))
        .child(
            icon_button(
                Lucide::Play,
                tr("hvigor.run"),
                || false,
                move || hvigor::run(launch.clone()),
            )
            .disabled(store::build_busy),
        )
        .child(
            view()
                .flex_1()
                .min_w(px(0.))
                .h_full()
                .justify_center()
                .on_press(move |event: &PressEvent| {
                    selected.set(Some(task.clone()));
                    if event.clicks == 2 {
                        hvigor::run(task.clone())
                    }
                })
                .child(
                    text(label)
                        .text_size(px(13.))
                        .truncate()
                        .text_color(|| theme().foreground),
                )
                .tooltip(crate::controls::hint_tooltip(SharedString::from(
                    description,
                ))),
        )
        .into_element()
}

fn tree(
    expansion: Signal<Expansion>,
    selected: Signal<Option<HvigorTask>>,
    project: String,
    tasks: Vec<HvigorTask>,
) -> View {
    let mut scopes = BTreeMap::<_, BTreeMap<String, Vec<_>>>::new();
    for task in tasks {
        scopes
            .entry(task.module.clone())
            .or_default()
            .entry(task.group.clone())
            .or_default()
            .push(task)
    }
    let mut children = vec![];
    for (module, groups) in scopes {
        let scope = module
            .as_ref()
            .map(|(m, t)| format!("{m}@{t}"))
            .unwrap_or_default();
        let level = if module.is_some() { 2 } else { 1 };
        let mut sections = vec![];
        for (name, mut tasks) in groups {
            tasks.sort_by(|a, b| a.name.cmp(&b.name));
            let rows = tasks
                .into_iter()
                .map(|task| task_row(task, selected, level + 2))
                .collect();
            sections.push(
                folder(expansion, format!("{scope}/{name}"), name, level + 1, rows).into_element(),
            )
        }
        let tasks = folder(
            expansion,
            format!("{scope}/tasks"),
            nsh_core::t!("hvigor.tasks"),
            level,
            sections,
        )
        .into_element();
        if let Some((module, target)) = module {
            let label = if target == "default" {
                module
            } else {
                scope.clone()
            };
            children.push(folder(expansion, scope, label, 1, vec![tasks]).into_element());
        } else {
            children.push(tasks)
        }
    }
    let (_, profiles) = configurations::choices();
    let configs = profiles
        .into_iter()
        .enumerate()
        .map(|(i, name)| {
            button()
                .h(px(23.))
                .pl(px(52.))
                .w_full()
                .justify_start()
                .hover(|s| s.bg(|| theme().accent))
                .on_press(move || configurations::choose(i))
                .child(
                    text(name)
                        .text_size(px(13.))
                        .text_color(|| theme().foreground),
                )
                .into_element()
        })
        .collect();
    children.push(
        folder(
            expansion,
            "/configs".into(),
            nsh_core::t!("hvigor.configurations"),
            1,
            configs,
        )
        .into_element(),
    );
    folder(expansion, "/".into(), project, 0, children)
}

fn selector(product: bool) -> View {
    let label = if product {
        "run_config.product"
    } else {
        "run_config.mode"
    };
    let selected = move || {
        if product {
            configurations::active_product()
        } else {
            hvigor::modes().0
        }
    };
    row()
        .px_2()
        .h(px(29.))
        .gap_2()
        .child(
            text(tr(label))
                .text_size(px(12.))
                .text_color(|| theme().muted_foreground),
        )
        .child(
            popup_menu()
                .trigger(
                    select_trigger()
                        .flex_1()
                        .h(px(24.))
                        .child(
                            text(selected)
                                .flex_1()
                                .text_size(px(13.))
                                .truncate()
                                .text_color(|| theme().foreground),
                        )
                        .child(lucide_icon(Lucide::ChevronDown, 13., || {
                            color(theme().muted_foreground)
                        })),
                )
                .child(dynamic(move || {
                    let options = if product {
                        configurations::variants()
                            .into_iter()
                            .map(|(name, _)| name)
                            .collect::<BTreeSet<_>>()
                            .into_iter()
                            .collect()
                    } else {
                        hvigor::modes().1
                    };
                    options
                        .into_iter()
                        .map(move |name| {
                            let choice = name.clone();
                            icon_menu_check_action(
                                move || selected() == choice,
                                name.clone(),
                                move || {
                                    if product {
                                        hvigor::change_product(&name)
                                    } else {
                                        configurations::set_mode(BuildMode::from(name.as_str()))
                                    }
                                },
                            )
                            .into_element()
                        })
                        .collect::<Vec<_>>()
                })),
        )
}

pub(crate) fn panel() -> View {
    let expansion = signal(Expansion::default());
    let selected = signal(None::<HvigorTask>);
    let command = signal(false);
    let input = signal("hvigor ".to_owned());
    let submit = move || {
        if !store::build_busy() && hvigor::command(&input.get_untracked()) {
            command.set(false);
        } else {
            store::set_status_custom(nsh_core::t!("hvigor.invalid"))
        }
    };
    let tasks = computed(hvigor::tasks);
    let tab = store::RightPanelTab::Hvigor;
    view()
        .test_id("hvigor.panel")
        .size_full()
        .min_w(px(0.))
        .min_h(px(0.))
        .flex_col()
        .bg(|| theme().sidebar)
        .child(
            row()
                .h(px(40.))
                .flex_shrink_0()
                .px_2()
                .child(tool_title(tab.icon(), tr(tab.i18n_key())).flex_1())
                .child(icon_button(
                    Lucide::Minus,
                    tr("explorer.hide_right_panel"),
                    || false,
                    store::toggle_right_panel,
                )),
        )
        .child(
            row()
                .px_2()
                .h(px(30.))
                .flex_shrink_0()
                .gap_1()
                .child(
                    icon_button(
                        Lucide::SquareTerminal,
                        tr("hvigor.execute"),
                        move || command.get(),
                        move || command.set(!command.get_untracked()),
                    )
                    .test_id("hvigor.command"),
                )
                .child(
                    icon_button(
                        Lucide::RefreshCw,
                        tr("hvigor.refresh"),
                        || false,
                        hvigor::refresh,
                    )
                    .disabled(store::build_busy)
                    .test_id("hvigor.refresh"),
                )
                .child(
                    icon_button(
                        Lucide::ChevronsUpDown,
                        tr("hvigor.expand"),
                        || false,
                        move || expansion.set(Expansion::default()),
                    )
                    .test_id("hvigor.expand"),
                )
                .child(
                    icon_button(
                        Lucide::ChevronsDownUp,
                        tr("hvigor.collapse"),
                        || false,
                        move || {
                            expansion.set(Expansion {
                                collapsed: true,
                                ..Default::default()
                            })
                        },
                    )
                    .test_id("hvigor.collapse"),
                )
                .child(icon_button(
                    Lucide::Settings,
                    tr("hvigor.settings"),
                    || false,
                    store::open_toolchain_settings,
                )),
        )
        .child(when(
            move || command.get(),
            move || {
                row()
                    .px_2()
                    .gap_1()
                    .child(
                        text_field()
                            .auto_focus(true)
                            .value(move || input.get())
                            .on_change(move |s: &str| input.set(s.into()))
                            .on_submit(move |_: &str| submit())
                            .flex_1()
                            .test_id("hvigor.input"),
                    )
                    .child(
                        icon_button(Lucide::Play, tr("hvigor.run"), || false, submit)
                            .disabled(store::build_busy)
                            .test_id("hvigor.submit"),
                    )
            },
        ))
        .child(selector(true))
        .child(selector(false))
        .child(
            scroll()
                .flex_1()
                .min_h(px(0.))
                .w_full()
                .child(dynamic(move || {
                    let _ = expansion.get();
                    let (name, rows) = tasks.get();
                    tree(expansion, selected, name, rows)
                })),
        )
}

#[test]
fn collapsing_then_opening_a_folder_preserves_nested_disclosures() {
    let mut expansion = Expansion::default();
    assert!(expansion.open("entry"));
    expansion.toggle("entry");
    assert!(!expansion.open("entry"));
    expansion = Expansion {
        collapsed: true,
        ..Default::default()
    };
    expansion.toggle("/");
    assert!(expansion.open("/"));
    assert!(!expansion.open("entry"));
}
