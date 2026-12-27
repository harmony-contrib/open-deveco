//! Right-hand build tool window. Keep selection local to the panel and tree
//! expansion per project window so remounting or refreshing retains it.
use crate::{
    controls::{
        icon_button, icon_menu_radio_action, lucide_icon, popup_menu, rows::Rows, select_trigger,
        text_field_with_ref, tool_title,
    },
    i18n::tr,
    icons::Lucide,
    store::{self, configurations, hvigor},
};
use nsh_base::theme;
use nsh_core::prelude::*;
use open_deveco_core::{BuildMode, HvigorTask};
use std::collections::{BTreeMap, BTreeSet};

fn row() -> View {
    view().flex_row().items_center().min_w(px(0.)).w_full()
}

fn keys(anchor: ElementRef, bindings: &'static [&'static str], action: impl Fn(&str) + 'static) {
    let action = stored(action);
    let focused = signal(false);
    anchor.on_focus_in(move || focused.set(true));
    anchor.on_focus_out(move || focused.set(false));
    effect(move || {
        if !focused.get() {
            return;
        }
        for &key in bindings {
            nsh_core::element::on_key_with(
                key,
                nsh_core::element::KeyOptions {
                    for_focus: true,
                    when: nsh_core::keymap::When::Always,
                    ..Default::default()
                },
                move |_| action.with(|run| run(key)),
            );
        }
    });
}

/// Stable id of the project root node.
const PROJECT_ROOT: &str = "/";

#[derive(Clone, PartialEq, Debug)]
struct Expansion {
    collapsed: bool,
    exceptions: BTreeSet<String>,
}
impl Default for Expansion {
    /// The project root opens on first use; deeper folders stay folded so
    /// module entries and tool headings remain visible.
    fn default() -> Self {
        Self::all_collapsed()
    }
}
impl Expansion {
    fn all_open() -> Self {
        Self {
            collapsed: false,
            exceptions: BTreeSet::new(),
        }
    }
    /// Collapse every folder below the project root. The root stays open so
    /// first-level entries remain visible and directly selectable; folding
    /// the root itself is a separate manual action on that node.
    fn all_collapsed() -> Self {
        Self {
            collapsed: true,
            exceptions: BTreeSet::from([PROJECT_ROOT.to_owned()]),
        }
    }
    fn open(&self, id: &str) -> bool {
        self.collapsed == self.exceptions.contains(id)
    }
    fn set_open(&mut self, id: &str, open: bool) {
        if self.collapsed == open {
            self.exceptions.insert(id.into());
        } else {
            self.exceptions.remove(id);
        }
    }
    fn expand(&mut self, id: &str) {
        self.set_open(id, true);
    }
    fn collapse(&mut self, id: &str) {
        self.set_open(id, false);
    }
    fn toggle(&mut self, id: &str) {
        self.set_open(id, !self.open(id));
    }
}

#[derive(Clone, Copy)]
struct Tree {
    rows: Rows,
    expansion: Signal<Expansion>,
    selected: Signal<Option<HvigorTask>>,
    selected_config: Signal<Option<usize>>,
    config_anchors: Stored<BTreeMap<usize, ElementRef>>,
    return_focus: Signal<Option<(usize, ElementRef)>>,
}

impl Tree {
    fn folder(
        self,
        rank: ReadSignal<usize>,
        id: String,
        label: String,
        level: usize,
    ) -> AnyElement {
        let anchor = element_ref();
        let test_id = format!("hvigor.folder:{id}");
        let id = stored(id);
        let open = computed(move || id.with(|id| self.expansion.with(|s| s.open(id))));
        let with_id = move |action: fn(&mut Expansion, &str)| {
            let key = id.with(|key| key.clone());
            self.expansion.update(|s| action(s, &key));
        };
        let toggle = move || with_id(Expansion::toggle);
        let expand = move || with_id(Expansion::expand);
        let collapse = move || with_id(Expansion::collapse);
        let expand_all = move || self.expansion.set(Expansion::all_open());
        let collapse_all = move || self.expansion.set(Expansion::all_collapsed());
        let focused = signal(false);
        self.rows.bind(
            move || rank.get(),
            level,
            anchor,
            move || Some(open.get()),
            toggle,
        );
        keys(anchor, &["enter", "space"], move |_| toggle());
        anchor.on_focus_in(move || {
            self.selected.set(None);
            self.selected_config.set(None);
            focused.set(true);
        });
        anchor.on_focus_out(move || focused.set(false));
        crate::controls::with_context_menu(
            row()
                .element_ref(&anchor)
                .focusable(true)
                .test_id(&test_id)
                .role(AccessibilityRole::TreeItem)
                .label(SharedString::from(label.clone()))
                .accessibility_state(move || AccessibilityState {
                    expanded: Some(open.get()),
                    selected: focused.get(),
                    ..Default::default()
                })
                .on_press(move |ev: &PressEvent| {
                    anchor.focus();
                    if ev.clicks == 2 {
                        toggle();
                    }
                })
                .pl(px(6. + level as f32 * 14.))
                .h(px(23.))
                .gap_1()
                .hover(|s| s.bg(|| theme().accent))
                .style_when(move || focused.get(), |s| s.bg(|| theme().accent))
                .focus_visible(|s| s.outline(px(1.)).outline_color(|| theme().ring))
                .child(
                    view()
                        .w(px(15.))
                        .h_full()
                        .items_center()
                        .justify_center()
                        .on_press(move |_: &PressEvent| toggle())
                        .rotate(move || if open.get() { deg(90.) } else { deg(0.) })
                        .child(lucide_icon(Lucide::ChevronRight, 13., || {
                            color(theme().muted_foreground)
                        })),
                )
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
            [
                crate::controls::context_menu_action(
                    Some(Lucide::ChevronRight),
                    tr("hvigor.expand_node"),
                    None,
                    move || open.get(),
                    expand,
                )
                .into_element(),
                crate::controls::context_menu_action(
                    Some(Lucide::ChevronDown),
                    tr("hvigor.collapse_node"),
                    None,
                    move || !open.get(),
                    collapse,
                )
                .into_element(),
                crate::controls::menu_divider().into_element(),
                crate::controls::context_menu_action(
                    Some(Lucide::ChevronsUpDown),
                    tr("hvigor.expand"),
                    None,
                    || false,
                    expand_all,
                )
                .into_element(),
                crate::controls::context_menu_action(
                    Some(Lucide::ChevronsDownUp),
                    tr("hvigor.collapse"),
                    None,
                    || false,
                    collapse_all,
                )
                .into_element(),
            ],
        )
        .into_element()
    }
}

fn task_row(tree: Tree, task: HvigorTask, rank: ReadSignal<usize>, level: usize) -> AnyElement {
    let selected = tree.selected;
    let label = task.name.clone();
    let description = if task.description.is_empty() {
        label.clone()
    } else {
        task.description.clone()
    };
    let test_id = match &task.module {
        Some((module, target)) => format!("hvigor.task:{module}@{target}:{}", task.name),
        None => format!("hvigor.task:{}", task.name),
    };
    let key = task.clone();
    let launch = task.clone();
    let keyboard = task.clone();
    let anchor = element_ref();
    tree.rows
        .bind(move || rank.get(), level, anchor, || None, || {});
    keys(anchor, &["enter"], move |_| hvigor::run(keyboard.clone()));
    let focus = task.clone();
    let ctx_run = task.clone();
    let ctx_save = task.clone();
    let ctx_before = task.clone();
    anchor.on_focus_in(move || {
        tree.selected_config.set(None);
        selected.set(Some(focus.clone()));
    });
    // Selection follows the task's identity so refreshed descriptions and
    // groups keep the matching row active.
    let active = computed(move || {
        selected.with(|current| {
            current
                .as_ref()
                .is_some_and(|current| hvigor::same_task(current, &key))
        })
    });
    crate::controls::with_context_menu(
        row()
            .h(px(23.))
            .pl(px(21. + level as f32 * 14.))
            .gap_1()
            .style_when(move || active.get(), |s| s.bg(|| theme().accent))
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
                    .element_ref(&anchor)
                    .test_id(&test_id)
                    .focusable(true)
                    .role(AccessibilityRole::TreeItem)
                    .label(SharedString::from(label.clone()))
                    .accessibility_state(move || AccessibilityState {
                        selected: active.get(),
                        ..Default::default()
                    })
                    .focus_visible(|s| s.outline(px(1.)).outline_color(|| theme().ring))
                    .flex_1()
                    .min_w(px(0.))
                    .h_full()
                    .justify_center()
                    .on_press(move |event: &PressEvent| {
                        anchor.focus();
                        tree.selected_config.set(None);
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
            ),
        vec![
            crate::controls::context_menu_action(
                Some(Lucide::Play),
                tr("hvigor.run"),
                None,
                store::build_busy,
                move || hvigor::run(ctx_run.clone()),
            )
            .into_element(),
            crate::controls::context_menu_action(
                Some(Lucide::BookmarkPlus),
                tr("hvigor.save_as_config"),
                None,
                || false,
                move || configurations::save_hvigor_task(&ctx_save),
            )
            .into_element(),
            crate::controls::context_menu_action(
                Some(Lucide::ListPlus),
                tr("hvigor.add_before_launch"),
                None,
                || false,
                move || {
                    configurations::add_before_launch(
                        open_deveco_core::BeforeLaunchStep::HvigorTask {
                            name: ctx_before.name.clone(),
                            module: ctx_before.module.as_ref().map(|(m, _)| m.clone()),
                        },
                    )
                },
            )
            .into_element(),
        ],
    )
    .into_element()
}

fn config_row(
    tree: Tree,
    config: configurations::HvigorConfig,
    rank: ReadSignal<usize>,
    level: usize,
) -> AnyElement {
    let configurations::HvigorConfig { index, name, task } = config;
    let label = name.clone();
    let detail = if task.trim().is_empty() { name } else { task };
    let anchor = element_ref();
    tree.rows
        .bind(move || rank.get(), level, anchor, || None, || {});
    let anchors = tree.config_anchors;
    effect(move || {
        anchors.with(|map| {
            map.insert(index, anchor);
        });
        cleanup(move || {
            anchors.try_with(|map| {
                if map.get(&index).is_some_and(|current| *current == anchor) {
                    map.remove(&index);
                }
            });
        });
    });
    let edit = stored(move || {
        configurations::edit_config(index);
        tree.return_focus.set(Some((index, anchor)));
    });
    keys(anchor, &["enter"], move |_| edit.with(|edit| edit()));
    anchor.on_focus_in(move || {
        tree.selected.set(None);
        tree.selected_config.set(Some(index));
    });
    let active = computed(move || {
        tree.selected_config
            .with(|selected| *selected == Some(index))
    });
    crate::controls::with_context_menu(
        row()
            .h(px(23.))
            .pl(px(52.))
            .gap_1()
            .style_when(move || active.get(), |s| s.bg(|| theme().accent))
            .hover(|s| s.bg(|| theme().accent))
            .child(
                view()
                    .element_ref(&anchor)
                    .test_id(&format!("hvigor.config:{index}"))
                    .focusable(true)
                    .role(AccessibilityRole::TreeItem)
                    .label(SharedString::from(label.clone()))
                    .accessibility_state(move || AccessibilityState {
                        selected: active.get(),
                        ..Default::default()
                    })
                    .focus_visible(|s| s.outline(px(1.)).outline_color(|| theme().ring))
                    .flex_1()
                    .min_w(px(0.))
                    .h_full()
                    .justify_center()
                    .on_press(move |event: &PressEvent| {
                        anchor.focus();
                        tree.selected.set(None);
                        tree.selected_config.set(Some(index));
                        if event.clicks == 2 {
                            edit.with(|edit| edit());
                        }
                    })
                    .child(
                        text(label)
                            .text_size(px(13.))
                            .truncate()
                            .text_color(|| theme().foreground),
                    )
                    .tooltip(crate::controls::hint_tooltip(SharedString::from(detail))),
            ),
        vec![
            crate::controls::context_menu_action(
                Some(Lucide::Play),
                tr("toolbar.run"),
                None,
                store::build_busy,
                move || configurations::run_config(index),
            )
            .into_element(),
            crate::controls::context_menu_action(
                Some(Lucide::SlidersHorizontal),
                tr("run_config.edit"),
                None,
                || false,
                move || edit.with(|edit| edit()),
            )
            .into_element(),
        ],
    )
    .into_element()
}

enum Entry {
    Folder(String, String),
    Task(HvigorTask),
    Config(configurations::HvigorConfig),
    EmptyConfigs,
}

fn tree(
    tree: Tree,
    project: String,
    tasks: Vec<HvigorTask>,
    mut configs: Vec<configurations::HvigorConfig>,
) -> View {
    let mut entries = vec![(0, Entry::Folder(PROJECT_ROOT.into(), project))];
    let mut scopes = BTreeMap::<_, BTreeMap<String, Vec<_>>>::new();
    for task in tasks {
        scopes
            .entry(task.module.clone())
            .or_default()
            .entry(task.group.clone())
            .or_default()
            .push(task);
    }
    for (module, groups) in scopes {
        let scope = module
            .as_ref()
            .map(|(m, t)| format!("{m}@{t}"))
            .unwrap_or_default();
        let level = if module.is_some() { 2 } else { 1 };
        if let Some((name, target)) = &module {
            let label = if target == "default" { name } else { &scope };
            entries.push((1, Entry::Folder(scope.clone(), label.clone())));
        }
        entries.push((
            level,
            Entry::Folder(format!("{scope}/tasks"), nsh_core::t!("hvigor.tasks")),
        ));
        for (name, mut tasks) in groups {
            entries.push((
                level + 1,
                Entry::Folder(format!("{scope}/group/{name}"), name),
            ));
            tasks.sort_by(|a, b| a.name.cmp(&b.name));
            entries.extend(tasks.into_iter().map(|task| (level + 2, Entry::Task(task))));
        }
        if module.is_none() {
            entries.push((
                1,
                Entry::Folder("/configs".into(), nsh_core::t!("hvigor.configurations")),
            ));
            if configs.is_empty() {
                entries.push((2, Entry::EmptyConfigs));
            } else {
                entries.extend(configs.drain(..).map(|config| (2, Entry::Config(config))));
            }
        }
    }
    // Reconcile the visible ranks by stable index. A disclosure changes its
    // descendants only, so the focused heading remains the same native node.
    let entries = stored(entries);
    let visible = computed(move || {
        tree.expansion.with(|expansion| {
            entries.with(|entries| {
                let mut hidden_below = None;
                let mut visible = Vec::new();
                for (i, (depth, entry)) in entries.iter().enumerate() {
                    if hidden_below.is_some_and(|level| *depth > level) {
                        continue;
                    }
                    hidden_below = match entry {
                        Entry::Folder(id, _) if !expansion.open(id) => Some(*depth),
                        _ => None,
                    };
                    visible.push(i);
                }
                visible
            })
        })
    });
    view().flex_col().w_full().min_w(px(0.)).child(each(
        move || visible.get(),
        |index| *index,
        move |index, rank| {
            entries.with(|items| {
                let (depth, entry) = &items[index.get_untracked()];
                match entry {
                    Entry::Folder(id, name) => tree.folder(rank, id.clone(), name.clone(), *depth),
                    Entry::Task(task) => task_row(tree, task.clone(), rank, *depth),
                    Entry::Config(config) => config_row(tree, config.clone(), rank, *depth),
                    Entry::EmptyConfigs => row()
                        .test_id("hvigor.configs.empty")
                        .h(px(23.))
                        .pl(px(52.))
                        .w_full()
                        .justify_start()
                        .child(
                            text(tr("hvigor.no_configurations"))
                                .text_size(px(12.))
                                .text_color(|| theme().muted_foreground),
                        )
                        .into_element(),
                }
            })
        },
    ))
}

fn selector(product: bool) -> View {
    let label = if product {
        "run_config.product"
    } else {
        "run_config.mode"
    };
    let test_id = if product {
        "hvigor.product"
    } else {
        "hvigor.mode"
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
                        .test_id(test_id)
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
                            icon_menu_radio_action(
                                move || selected() == choice,
                                name.clone(),
                                move || {
                                    let name = name.clone();
                                    crate::projects::on_project(move || {
                                        if product {
                                            hvigor::change_product(&name)
                                        } else {
                                            configurations::set_mode(BuildMode::from(name.as_str()))
                                        }
                                    })
                                },
                            )
                            .into_element()
                        })
                        .collect::<Vec<_>>()
                })),
        )
}

pub(crate) fn panel() -> View {
    let expansion = crate::projects::local::<Expansion>();
    let selected = signal(None::<HvigorTask>);
    let selected_config = signal(None::<usize>);
    let config_anchors = stored(BTreeMap::<usize, ElementRef>::new());
    let return_focus = signal(None::<(usize, ElementRef)>);
    let navigation = Tree {
        rows: Rows::new(),
        expansion,
        selected,
        selected_config,
        config_anchors,
        return_focus,
    };
    effect(move || {
        if configurations::is_open() {
            return;
        }
        let Some((index, fallback)) = return_focus.with_untracked(|pending| *pending) else {
            return;
        };
        return_focus.set(None);
        crate::projects::after_render(move || {
            let target = config_anchors
                .with(|anchors| anchors.get(&index).copied())
                .unwrap_or(fallback);
            target.focus();
        });
    });
    let command = signal(false);
    let trigger = element_ref();
    let input = signal("hvigor ".to_owned());
    let submit = move || {
        if store::build_busy() {
            return;
        }
        if hvigor::command(&input.get_untracked()) {
            command.set(false);
        } else {
            store::set_status_custom(nsh_core::t!("hvigor.invalid"))
        }
    };
    let tasks = computed(hvigor::tasks);
    let configs = computed(configurations::hvigor_configs);
    effect(move || {
        let (_, rows) = tasks.get();
        let current = selected.with_untracked(|selected| selected.clone());
        if let Some(current) = current
            && !rows.iter().any(|row| hvigor::same_task(row, &current))
        {
            selected.set(None);
        }
    });
    let tab = store::RightPanelTab::Hvigor;
    view()
        .test_id("hvigor.panel")
        .size_full()
        .min_w(px(0.))
        .min_h(px(0.))
        .flex_col()
        .bg(|| theme().sidebar)
        .child(
            super::on_header_double_click(
                row()
                    .h(move || px(crate::theme::display::dock_header_height()))
                    .flex_shrink_0()
                    .px_2(),
            )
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
                    .element_ref(&trigger)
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
                        move || expansion.set(Expansion::all_open()),
                    )
                    .test_id("hvigor.expand"),
                )
                .child(
                    icon_button(
                        Lucide::ChevronsDownUp,
                        tr("hvigor.collapse"),
                        || false,
                        move || expansion.set(Expansion::all_collapsed()),
                    )
                    .test_id("hvigor.collapse"),
                )
                .child(
                    icon_button(
                        Lucide::Activity,
                        tr("hvigor.daemon_status"),
                        || false,
                        || hvigor::daemon(open_deveco_core::HvigorDaemon::Status),
                    )
                    .disabled(store::build_busy)
                    .test_id("hvigor.daemon-status"),
                )
                .child(
                    icon_button(
                        Lucide::Square,
                        tr("hvigor.daemon_stop"),
                        || false,
                        || hvigor::daemon(open_deveco_core::HvigorDaemon::Stop),
                    )
                    .disabled(store::build_busy)
                    .test_id("hvigor.daemon-stop"),
                )
                .child(
                    crate::controls::icon_menu(Lucide::Settings, "hvigor.settings", 15.)
                        .child(crate::controls::menu_action(
                            tr("developer.sync_settings"),
                            || store::select_settings_page(store::SettingsPage::AutoSync),
                        ))
                        .child(crate::controls::menu_action(
                            tr("developer.hvigor_settings"),
                            || store::select_settings_page(store::SettingsPage::Hvigor),
                        )),
                ),
        )
        .child(when(
            move || command.get(),
            move || {
                let field = element_ref();
                keys(field, &["escape"], move |_| {
                    command.set(false);
                    trigger.focus();
                });
                row()
                    .px_2()
                    .gap_1()
                    .child(
                        text_field_with_ref(field)
                            .auto_focus(true)
                            .submit_behavior(SubmitBehavior::Submit)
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
        .child(build_variants_matrix())
        .child(
            scroll()
                .flex_1()
                .min_h(px(0.))
                .w_full()
                .child(dynamic(move || {
                    let (name, rows) = tasks.get();
                    tree(navigation, name, rows, configs.get())
                })),
        )
}

fn build_variants_matrix() -> impl IntoElement {
    let open = signal(false);
    let variants = computed(configurations::module_variants);
    view()
        .w_full()
        .flex_col()
        .border_b_1()
        .border_color(|| theme().border)
        .child(
            crate::controls::button()
                .test_id("hvigor.build-variants")
                .w_full()
                .px_2()
                .h(px(26.))
                .justify_start()
                .flex_row()
                .items_center()
                .gap_1()
                .hover(|s| s.bg(|| theme().accent))
                .on_press(move || open.set(!open.get()))
                .child(lucide_icon(
                    move || {
                        if open.get() {
                            Lucide::ChevronDown
                        } else {
                            Lucide::ChevronRight
                        }
                    },
                    12.,
                    || color(theme().muted_foreground),
                ))
                .child(
                    text(tr("hvigor.build_variants"))
                        .text_size(px(12.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(|| theme().foreground),
                ),
        )
        .child(when(
            move || open.get(),
            move || {
                view()
                    .w_full()
                    .px_2()
                    .pb_1p5()
                    .flex_col()
                    .gap_1()
                    .child(dynamic(move || {
                        variants
                            .get()
                            .into_iter()
                            .map(|(module, selected, targets)| {
                                let m_label = module.clone();
                                let sel_label = selected.clone();
                                row()
                                    .w_full()
                                    .gap_2()
                                    .child(
                                        text(m_label)
                                            .flex_1()
                                            .truncate()
                                            .text_size(px(12.))
                                            .text_color(|| theme().muted_foreground),
                                    )
                                    .child(
                                        popup_menu()
                                            .trigger(
                                                select_trigger()
                                                    .h(px(22.))
                                                    .px_1p5()
                                                    .child(
                                                        text(sel_label)
                                                            .text_size(px(11.5))
                                                            .text_color(|| theme().foreground),
                                                    )
                                                    .child(lucide_icon(
                                                        Lucide::ChevronDown,
                                                        10.,
                                                        || color(theme().muted_foreground),
                                                    )),
                                            )
                                            .children(targets.into_iter().map(|t| {
                                                let mod_name = module.clone();
                                                let t_val = t.clone();
                                                let is_sel = t == selected;
                                                crate::controls::icon_menu_radio_action(
                                                    move || is_sel,
                                                    t,
                                                    move || {
                                                        configurations::set_module_target(
                                                            &mod_name, &t_val,
                                                        )
                                                    },
                                                )
                                            })),
                                    )
                                    .into_element()
                            })
                            .collect::<Vec<_>>()
                    }))
            },
        ))
}

#[test]
fn initial_expansion_opens_only_the_project_root() {
    let expansion = Expansion::default();
    assert!(expansion.open(PROJECT_ROOT));
    for id in [
        "/tasks",
        "/configs",
        "/group/build",
        "entry@default",
        "entry@default/tasks",
        "entry@default/group/build",
    ] {
        assert!(!expansion.open(id), "{id} should start folded");
    }
    assert_eq!(expansion, Expansion::all_collapsed());
}

#[test]
fn collapsing_then_opening_a_folder_preserves_nested_disclosures() {
    let mut expansion = Expansion::default();
    expansion.expand("entry");
    assert!(expansion.open("entry"));
    expansion.collapse("/");
    assert!(!expansion.open("/"));
    assert!(expansion.open("entry"));
    expansion.expand("/");
    assert!(expansion.open("/"));
    assert!(expansion.open("entry"));
    expansion.collapse("entry");
    assert!(!expansion.open("entry"));
    expansion.toggle("entry");
    assert!(expansion.open("entry"));
}

#[test]
fn expand_all_opens_every_folder_and_collapse_all_keeps_root_open() {
    let mut expansion = Expansion::all_open();
    for id in [
        PROJECT_ROOT,
        "/tasks",
        "entry@default",
        "entry@default/group/build",
    ] {
        assert!(expansion.open(id), "{id} should be open");
    }
    expansion = Expansion::all_collapsed();
    assert!(expansion.open(PROJECT_ROOT));
    for id in [
        "/tasks",
        "/configs",
        "entry@default",
        "entry@default/group/build",
    ] {
        assert!(!expansion.open(id), "{id} should be closed below the root");
    }
    // Repeating Collapse All is idempotent.
    assert_eq!(Expansion::all_collapsed(), expansion);

    // A manual root collapse hides every child; Collapse All restores the
    // root and leaves the children folded.
    expansion.collapse(PROJECT_ROOT);
    assert!(!expansion.open(PROJECT_ROOT));
    assert!(!expansion.open("/tasks"));
    expansion = Expansion::all_collapsed();
    assert!(expansion.open(PROJECT_ROOT));
    assert!(!expansion.open("/tasks"));
    assert!(!expansion.open("entry@default"));
}
