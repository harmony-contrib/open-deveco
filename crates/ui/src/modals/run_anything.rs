//! Run Anything modal: prioritized project Run/Debug configurations, tasks, and typed commands.
use nsh_base::theme;
use nsh_core::LineHeight;
use nsh_core::prelude::*;
use open_deveco_core::{BuildTarget, HvigorTask};
use std::collections::HashSet;

use crate::controls::viewport::InputFocus;
use crate::controls::{
    badge_pill, button, hint_tooltip, item_background, lucide_icon, modal_surface, primary_button,
    secondary_button, text_field_with_ref, tool_title,
};
use crate::i18n::{tr, tr_string};
use crate::icons::Lucide;
use crate::store::configurations::ConfigSummary;
use crate::store::{self, AppScreen};

#[derive(Clone, Default)]
struct Draft {
    open: bool,
    query: String,
    selected: usize,
    error: Option<String>,
    return_focus: InputFocus,
}

fn modal_state() -> Signal<Draft> {
    crate::projects::local::<Draft>()
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub(crate) enum Section {
    Configuration,
    Task,
    Command,
}

impl Section {
    fn title_key(self) -> &'static str {
        match self {
            Self::Configuration => "run_anything.section_configs",
            Self::Task => "run_anything.section_tasks",
            Self::Command => "run_anything.section_command",
        }
    }
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub(crate) enum ActionKind {
    Config(usize),
    BuildModule,
    BuildTarget(BuildTarget),
    Sync,
    Rebuild,
    Clean,
    OhpmCommand(String),
    RunTests,
    Lint,
    HvigorTask(HvigorTask),
    HvigorCommand(String),
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub(crate) struct Entry {
    pub section: Section,
    pub icon: Lucide,
    pub title: String,
    pub command: String,
    pub detail: String,
    pub badge: Option<&'static str>,
    pub action: ActionKind,
}

pub(crate) fn has_open_project() -> bool {
    store::current_screen() == AppScreen::Workspace
        && !store::current_project_root().as_os_str().is_empty()
}

pub(crate) fn is_open() -> bool {
    modal_state().with(|d| d.open)
}

pub(crate) fn open() {
    let return_focus = InputFocus::capture();
    modal_state().set(Draft {
        open: true,
        query: String::new(),
        selected: 0,
        error: None,
        return_focus,
    });
}

/// Defers opening until the triggering popup menu closes and settles focus on the next frame.
pub(crate) fn open_after_menu() {
    let owner = crate::projects::owner();
    let launch = move || {
        spawn(async move {
            nsh_core::element::next_frame().await;
            match owner {
                Some(owner) if owner.is_live() => owner.run(open),
                Some(_) => {}
                None => open(),
            }
        });
    };
    match owner {
        Some(owner) if owner.is_live() => owner.run(launch),
        Some(_) => {}
        None => launch(),
    }
}

pub(crate) fn close() {
    let focus = modal_state().with_untracked(|d| d.return_focus);
    modal_state().update(|d| {
        d.open = false;
        d.error = None;
    });
    crate::projects::after_render(move || {
        if !crate::modals::is_open() && focus != InputFocus::None {
            focus.restore();
        }
    });
}

fn finish_execution() {
    modal_state().update(|d| {
        d.open = false;
        d.error = None;
    });
}

fn hvigor_task_command(task: &HvigorTask) -> String {
    match &task.module {
        Some((module, _)) => format!("hvigorw :{module}:{}", task.name),
        None => format!("hvigorw {}", task.name),
    }
}

fn preset_entries(
    configs: &[ConfigSummary],
    tasks: &[HvigorTask],
    active_module: &str,
    arkui_x_targets: &[BuildTarget],
) -> Vec<Entry> {
    let mut items = Vec::new();
    let mut ordered_configs: Vec<&ConfigSummary> = configs.iter().collect();
    ordered_configs.sort_by_key(|cfg| (!cfg.active, !cfg.pinned, cfg.index));
    for cfg in ordered_configs {
        let badge = if cfg.active {
            Some("run_anything.badge_active")
        } else if cfg.pinned {
            Some("run_anything.badge_pinned")
        } else {
            None
        };
        let detail = format!(
            "{} · {} · {} · {}",
            cfg.module_name,
            cfg.product_name,
            cfg.target.as_str().to_uppercase(),
            cfg.build_mode.as_str()
        );
        items.push(Entry {
            section: Section::Configuration,
            icon: Lucide::Play,
            title: cfg.name.clone(),
            command: format!("run {}", cfg.name),
            detail,
            badge,
            action: ActionKind::Config(cfg.index),
        });
    }

    let mut seen_commands = HashSet::new();
    let build_module_title = if active_module.is_empty() {
        nsh_core::t!("toolbar.build_module")
    } else {
        format!("{} '{active_module}'", nsh_core::t!("toolbar.build_module"))
    };
    seen_commands.insert("hvigorw assemblehap".to_owned());
    items.push(Entry {
        section: Section::Task,
        icon: Lucide::Hammer,
        title: build_module_title,
        command: "build".into(),
        detail: "hvigorw assembleHap".into(),
        badge: None,
        action: ActionKind::BuildModule,
    });

    seen_commands.insert("hvigorw assembleapp".to_owned());
    items.push(Entry {
        section: Section::Task,
        icon: Lucide::Package,
        title: nsh_core::t!("run_anything.task_build_app"),
        command: "hvigorw assembleApp".into(),
        detail: nsh_core::t!("hvigor.task_assemble_app"),
        badge: None,
        action: ActionKind::BuildTarget(BuildTarget::App),
    });

    for &target in arkui_x_targets {
        if target == BuildTarget::App {
            continue;
        }
        let label = store::arkui_x::label(target);
        items.push(Entry {
            section: Section::Task,
            icon: Lucide::Package,
            title: label.to_string(),
            command: format!("build {}", target.as_str()),
            detail: nsh_core::t!("run_config.build_as"),
            badge: None,
            action: ActionKind::BuildTarget(target),
        });
    }

    items.push(Entry {
        section: Section::Task,
        icon: Lucide::RefreshCw,
        title: nsh_core::t!("menu.sync_project"),
        command: "sync".into(),
        detail: nsh_core::t!("toolbar.sync"),
        badge: None,
        action: ActionKind::Sync,
    });
    items.push(Entry {
        section: Section::Task,
        icon: Lucide::RotateCw,
        title: nsh_core::t!("run_config.rebuild"),
        command: "rebuild".into(),
        detail: "hvigorw clean && assemble".into(),
        badge: None,
        action: ActionKind::Rebuild,
    });
    seen_commands.insert("hvigorw clean".to_owned());
    items.push(Entry {
        section: Section::Task,
        icon: Lucide::Eraser,
        title: nsh_core::t!("run_config.clean"),
        command: "hvigorw clean".into(),
        detail: nsh_core::t!("hvigor.task_clean"),
        badge: None,
        action: ActionKind::Clean,
    });
    seen_commands.insert("ohpm install".to_owned());
    items.push(Entry {
        section: Section::Task,
        icon: Lucide::Package,
        title: nsh_core::t!("run_anything.task_ohpm_install"),
        command: "ohpm install".into(),
        detail: "ohpm".into(),
        badge: None,
        action: ActionKind::OhpmCommand("ohpm install".into()),
    });
    seen_commands.insert("ohpm update".to_owned());
    items.push(Entry {
        section: Section::Task,
        icon: Lucide::Package,
        title: nsh_core::t!("run_anything.task_ohpm_update"),
        command: "ohpm update".into(),
        detail: "ohpm".into(),
        badge: None,
        action: ActionKind::OhpmCommand("ohpm update".into()),
    });
    items.push(Entry {
        section: Section::Task,
        icon: Lucide::Play,
        title: nsh_core::t!("testing.run_all"),
        command: "test".into(),
        detail: "Hypium / LocalTest".into(),
        badge: None,
        action: ActionKind::RunTests,
    });
    items.push(Entry {
        section: Section::Task,
        icon: Lucide::ShieldCheck,
        title: nsh_core::t!("menu.code_lint"),
        command: "lint".into(),
        detail: nsh_core::t!("toolbar.lint"),
        badge: None,
        action: ActionKind::Lint,
    });

    for task in tasks {
        let cmd = hvigor_task_command(task);
        if !seen_commands.insert(cmd.to_lowercase()) {
            continue;
        }
        items.push(Entry {
            section: Section::Task,
            icon: Lucide::Terminal,
            title: cmd.clone(),
            command: cmd,
            detail: task.description.clone(),
            badge: None,
            action: ActionKind::HvigorTask(task.clone()),
        });
    }
    items
}

fn entry_match_rank(entry: &Entry, trimmed: &str) -> Option<(u8, u8)> {
    let query_lower = trimmed.to_lowercase();
    let title_lower = entry.title.to_lowercase();
    let command_lower = entry.command.to_lowercase();
    let detail_lower = entry.detail.to_lowercase();
    if title_lower == query_lower || command_lower == query_lower {
        return Some((0, section_rank(entry.section)));
    }
    if title_lower.starts_with(&query_lower) || command_lower.starts_with(&query_lower) {
        return Some((1, section_rank(entry.section)));
    }
    let tokens: Vec<&str> = query_lower.split_whitespace().collect();
    let haystack = format!("{title_lower} {command_lower} {detail_lower}");
    if !tokens.is_empty() && tokens.iter().all(|token| haystack.contains(token)) {
        return Some((2, section_rank(entry.section)));
    }
    if tokens.len() == 1
        && trimmed.chars().count() >= 2
        && (crate::plugins::fuzzy_score(&entry.title, trimmed).is_some()
            || crate::plugins::fuzzy_score(&entry.command, trimmed).is_some())
    {
        return Some((3, section_rank(entry.section)));
    }
    None
}

fn section_rank(section: Section) -> u8 {
    match section {
        Section::Command => 0,
        Section::Configuration => 1,
        Section::Task => 2,
    }
}

fn parse_typed_command(trimmed: &str) -> Option<Entry> {
    if store::hvigor::is_explicit_command(trimmed) {
        store::hvigor::parse_command(trimmed)?;
        return Some(Entry {
            section: Section::Command,
            icon: Lucide::Terminal,
            title: trimmed.to_owned(),
            command: trimmed.to_owned(),
            detail: nsh_core::t!("hvigor.execute"),
            badge: Some("run_anything.badge_command"),
            action: ActionKind::HvigorCommand(trimmed.to_owned()),
        });
    }
    if trimmed
        .split_whitespace()
        .next()
        .is_some_and(|head| head.eq_ignore_ascii_case("ohpm"))
    {
        store::parse_ohpm_command(trimmed)?;
        return Some(Entry {
            section: Section::Command,
            icon: Lucide::Terminal,
            title: trimmed.to_owned(),
            command: trimmed.to_owned(),
            detail: nsh_core::t!("run_anything.section_command"),
            badge: Some("run_anything.badge_command"),
            action: ActionKind::OhpmCommand(trimmed.to_owned()),
        });
    }
    None
}

pub(crate) fn build_entries(
    query: &str,
    open_project: bool,
    configs: &[ConfigSummary],
    tasks: &[HvigorTask],
    active_module: &str,
    arkui_x_targets: &[BuildTarget],
) -> Vec<Entry> {
    if !open_project {
        return Vec::new();
    }
    let presets = preset_entries(configs, tasks, active_module, arkui_x_targets);
    let trimmed = query.trim();
    if trimmed.is_empty() {
        return presets;
    }

    let mut scored: Vec<((u8, u8, usize), Entry)> = presets
        .into_iter()
        .enumerate()
        .filter_map(|(order, entry)| {
            entry_match_rank(&entry, trimmed).map(|rank| ((rank.0, rank.1, order), entry))
        })
        .collect();
    scored.sort_by_key(|(key, _)| *key);
    let mut results: Vec<Entry> = scored.into_iter().map(|(_, entry)| entry).collect();

    if let Some(typed) = parse_typed_command(trimmed)
        && !results
            .iter()
            .any(|existing| existing.command.eq_ignore_ascii_case(&typed.command))
    {
        results.insert(0, typed);
    }
    results
}

fn current_entries(query: &str) -> Vec<Entry> {
    let open_project = has_open_project();
    let configs = store::configurations::summaries();
    let (_, tasks) = store::hvigor::tasks();
    let active_module = store::selected_module_label();
    let arkui_x_targets = store::arkui_x::targets();
    build_entries(
        query,
        open_project,
        &configs,
        &tasks,
        active_module.as_ref(),
        &arkui_x_targets,
    )
}

fn check_build_ready(check_module: bool) -> Result<(), String> {
    if store::build_busy() {
        return Err(nsh_core::t!("run_anything.busy"));
    }
    if crate::companion::needs_node() {
        return Err(nsh_core::t!("run_anything.node_required"));
    }
    if check_module && store::module_is_unloaded(store::selected_module_label().as_ref()) {
        return Err(nsh_core::t!("status.module_unloaded"));
    }
    Ok(())
}

fn execute_action(action: ActionKind) -> Result<(), String> {
    if !has_open_project() {
        return Err(nsh_core::t!("run_anything.no_project"));
    }
    match action {
        ActionKind::Config(index) => store::configurations::try_run_config(index),
        ActionKind::BuildModule => {
            check_build_ready(true)?;
            store::trigger_build();
            Ok(())
        }
        ActionKind::BuildTarget(target) => {
            check_build_ready(true)?;
            store::build_as(target);
            Ok(())
        }
        ActionKind::Sync => {
            check_build_ready(true)?;
            store::trigger_sync();
            if !store::build_busy() && !store::transfer::is_open() {
                let status = store::status_message();
                if !status.is_empty() {
                    return Err(status.to_string());
                }
            }
            Ok(())
        }
        ActionKind::Rebuild => {
            check_build_ready(true)?;
            store::rebuild();
            Ok(())
        }
        ActionKind::Clean => {
            check_build_ready(true)?;
            store::clean();
            Ok(())
        }
        ActionKind::OhpmCommand(cmd) => store::run_anything_ohpm(&cmd),
        ActionKind::RunTests => {
            if store::build_busy() || store::debug_active() {
                return Err(nsh_core::t!("run_anything.busy"));
            }
            if crate::companion::needs_node() {
                return Err(nsh_core::t!("run_anything.node_required"));
            }
            if !store::testing::can_run() {
                return Err(nsh_core::t!("run_anything.no_tests"));
            }
            store::testing::run_all();
            Ok(())
        }
        ActionKind::Lint => {
            store::trigger_lint();
            Ok(())
        }
        ActionKind::HvigorTask(task) => store::hvigor::try_run(task),
        ActionKind::HvigorCommand(cmd) => store::hvigor::try_command(&cmd),
    }
}

fn execute_unmatched_query(query: &str) -> Result<(), String> {
    if !has_open_project() {
        return Err(nsh_core::t!("run_anything.no_project"));
    }
    let trimmed = query.trim();
    if store::hvigor::is_explicit_command(trimmed) {
        return store::hvigor::try_command(trimmed);
    }
    if trimmed
        .split_whitespace()
        .next()
        .is_some_and(|head| head.eq_ignore_ascii_case("ohpm"))
    {
        return store::run_anything_ohpm(trimmed);
    }
    Err(nsh_core::t!("run_anything.unsupported_command"))
}

fn record_failure(message: String) {
    store::set_status_custom(message.clone());
    modal_state().update(|d| d.error = Some(message));
}

fn run_entry(entry: Entry, query_field: ElementRef) {
    match execute_action(entry.action) {
        Ok(()) => finish_execution(),
        Err(message) => {
            record_failure(message);
            query_field.focus();
        }
    }
}

pub(crate) fn dialog() -> impl IntoElement {
    crate::modals::dismiss_on_escape(close);
    let query_field = element_ref();
    let row_refs = stored(Vec::<ElementRef>::new());
    let rows = computed(move || modal_state().with(|d| current_entries(&d.query)));
    let selected_index = computed(move || {
        let len = rows.with(|items| items.len());
        if len == 0 {
            0
        } else {
            modal_state().with(|d| d.selected.min(len - 1))
        }
    });

    crate::projects::after_render(move || {
        if is_open() {
            query_field.focus();
        }
    });

    for (key, forward) in [("up", false), ("down", true)] {
        nsh_core::element::on_key_with(
            key,
            nsh_core::element::KeyOptions {
                when: nsh_core::keymap::When::Always,
                over_focused: nsh_core::keymap::OverFocused::Always,
                repeat: true,
                ..Default::default()
            },
            move |_| {
                let len = rows.with_untracked(|items| items.len());
                if len == 0 {
                    return;
                }
                let next = modal_state().with_untracked(|d| {
                    let current = d.selected.min(len - 1);
                    (current + if forward { 1 } else { len - 1 }) % len
                });
                modal_state().update(|d| d.selected = next);
                row_refs.with(|refs| {
                    if let Some(elem) = refs.get(next) {
                        elem.reveal(Default::default());
                    }
                });
            },
        );
    }

    let confirm_selected = move || {
        let active_entry = rows.with_untracked(|items| {
            let idx = modal_state().with_untracked(|d| d.selected);
            items.get(idx).cloned()
        });
        if let Some(entry) = active_entry {
            run_entry(entry, query_field);
            return;
        }
        let query = modal_state().with_untracked(|d| d.query.clone());
        if let Err(message) = execute_unmatched_query(&query) {
            record_failure(message);
            query_field.focus();
        }
    };

    let shell = crate::controls::modal_shell(640.0)
        .test_id("run-anything-modal")
        .child(
            view()
                .w_full()
                .flex_row()
                .items_center()
                .justify_between()
                .gap_2()
                .child(tool_title(Lucide::Terminal, tr("run_anything.title")))
                .child(when(has_open_project, || {
                    text(store::project_name)
                        .test_id("run-anything-project")
                        .max_w(px(220.))
                        .truncate()
                        .text_size(px(11.5))
                        .text_color(|| theme().muted_foreground)
                })),
        )
        .child(
            text_field_with_ref(query_field)
                .test_id("run-anything-query")
                .auto_focus(true)
                .submit_behavior(SubmitBehavior::Submit)
                .hover(|s| s.border_color(|| theme().ring.opacity(0.65)))
                .on_submit(move |value: &str| {
                    if modal_state().with_untracked(|d| d.query != value) {
                        modal_state().update(|d| {
                            d.query = value.to_owned();
                            d.selected = 0;
                            d.error = None;
                        });
                    }
                    confirm_selected();
                })
                .w_full()
                .h(px(34.0))
                .value(move || modal_state().with(|d| d.query.clone()))
                .on_change(move |value: &str| {
                    modal_state().update(|d| {
                        d.query = value.to_owned();
                        d.selected = 0;
                        d.error = None;
                    });
                })
                .placeholder(tr_string("run_anything.placeholder")),
        )
        .child(when(
            || !has_open_project(),
            || {
                view()
                    .test_id("run-anything-no-project")
                    .w_full()
                    .px_3()
                    .py_2()
                    .rounded(px(4.))
                    .bg(|| crate::theme::warning().opacity(0.1))
                    .border_1()
                    .border_color(|| crate::theme::warning().opacity(0.45))
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .child(lucide_icon(Lucide::CircleExclamationPoint, 14., || {
                        color(crate::theme::warning())
                    }))
                    .child(
                        text(tr("run_anything.no_project"))
                            .flex_1()
                            .min_w(px(0.))
                            .whitespace_normal()
                            .text_size(px(12.))
                            .line_height(LineHeight::Normal)
                            .text_color(|| theme().foreground),
                    )
            },
        ))
        .child(when(
            || modal_state().with(|d| d.error.is_some()),
            || {
                view()
                    .test_id("run-anything-error")
                    .w_full()
                    .px_3()
                    .py_2()
                    .rounded(px(4.))
                    .bg(|| theme().destructive.opacity(0.08))
                    .border_1()
                    .border_color(|| theme().destructive.opacity(0.45))
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .child(lucide_icon(Lucide::CircleExclamationPoint, 14., || {
                        color(theme().destructive)
                    }))
                    .child(
                        text(|| {
                            modal_state()
                                .with(|d| SharedString::from(d.error.clone().unwrap_or_default()))
                        })
                        .flex_1()
                        .min_w(px(0.))
                        .whitespace_normal()
                        .text_size(px(12.))
                        .line_height(LineHeight::Normal)
                        .text_color(|| theme().destructive),
                    )
            },
        ))
        .child(
            scroll()
                .test_id("run-anything-results")
                .w_full()
                .max_h(px(340.))
                .child(dynamic(move || {
                    let items = rows.get();
                    if items.is_empty() {
                        row_refs.replace(Vec::new());
                        if !has_open_project() {
                            return Vec::new();
                        }
                        return vec![
                            view()
                                .test_id("run-anything-empty")
                                .w_full()
                                .px_2()
                                .py_3()
                                .items_center()
                                .child(
                                    text(tr("run_anything.empty"))
                                        .text_size(px(12.))
                                        .text_color(|| theme().muted_foreground),
                                )
                                .into_element(),
                        ];
                    }

                    let mut children = Vec::new();
                    let mut refs = Vec::with_capacity(items.len());
                    let mut last_section = None;
                    for (index, entry) in items.into_iter().enumerate() {
                        if last_section != Some(entry.section) {
                            last_section = Some(entry.section);
                            children.push(
                                text(tr(entry.section.title_key()))
                                    .test_id(&format!("run-anything-section-{index}"))
                                    .px_2()
                                    .pt_1p5()
                                    .pb_0p5()
                                    .text_size(px(11.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(|| theme().muted_foreground)
                                    .into_element(),
                            );
                        }
                        let row_ref = element_ref();
                        refs.push(row_ref);
                        let row_entry = entry.clone();
                        let active = move || selected_index.get() == index;
                        let fg = move || {
                            if active() {
                                theme().sidebar_primary_foreground
                            } else {
                                theme().foreground
                            }
                        };
                        let muted = move || {
                            if active() {
                                theme().sidebar_primary_foreground.opacity(0.85)
                            } else {
                                theme().muted_foreground
                            }
                        };
                        let tooltip = if entry.detail.is_empty() {
                            entry.command.clone()
                        } else {
                            format!("{} — {}", entry.command, entry.detail)
                        };
                        children.push(
                            button()
                                .element_ref(&row_ref)
                                .test_id(&format!("run-anything-row-{index}"))
                                .role(AccessibilityRole::Option)
                                .accessibility_state(move || AccessibilityState {
                                    selected: active(),
                                    ..Default::default()
                                })
                                .tooltip(hint_tooltip(SharedString::from(tooltip)))
                                .w_full()
                                .h(px(36.))
                                .px_2()
                                .rounded(px(4.))
                                .flex_row()
                                .items_center()
                                .gap_2()
                                .bg(move || item_background(active(), false))
                                .hover(move |s| s.bg(move || item_background(active(), true)))
                                .on_press(move || run_entry(row_entry.clone(), query_field))
                                .child(lucide_icon(entry.icon, 14., move || color(fg())))
                                .child(
                                    text(entry.title)
                                        .min_w(px(0.))
                                        .text_size(px(13.))
                                        .text_color(fg)
                                        .truncate(),
                                )
                                .when_some(entry.badge, |row, badge_key| {
                                    row.child(badge_pill(tr(badge_key), || theme().foreground))
                                })
                                .child(view().flex_1())
                                .child(
                                    text(if entry.detail.is_empty() {
                                        entry.command
                                    } else {
                                        entry.detail
                                    })
                                    .max_w(px(260.))
                                    .truncate()
                                    .text_size(px(11.5))
                                    .text_color(muted),
                                )
                                .into_element(),
                        );
                    }
                    row_refs.replace(refs);
                    children
                })),
        )
        .child(
            view()
                .w_full()
                .pt_1()
                .border_t_1()
                .border_color(|| theme().border)
                .flex_row()
                .items_center()
                .justify_between()
                .gap_2()
                .child(
                    text(tr("run_anything.hint"))
                        .text_size(px(11.5))
                        .text_color(|| theme().muted_foreground),
                )
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap_1p5()
                        .child(
                            secondary_button(tr("modals.cancel"), close)
                                .test_id("run-anything-cancel"),
                        )
                        .child(
                            primary_button(tr("hvigor.run"), confirm_selected)
                                .test_id("run-anything-confirm"),
                        ),
                ),
        );

    view().absolute().child(
        nsh_base::dialog()
            .label(tr("run_anything.title"))
            .animation(nsh_core::ModalAnimation::None)
            .auto_focus(true)
            .close_on_escape(false)
            .close_on_swipe(false)
            .close_on_backdrop_press(false)
            .child(
                modal_surface(145)
                    .child(
                        nsh_base::button()
                            .test_id("run-anything-backdrop")
                            .focusable(false)
                            .bg(|| AdaptiveColor::TRANSPARENT)
                            .hover(|s| s.bg(|| AdaptiveColor::TRANSPARENT))
                            .absolute()
                            .inset_0()
                            .on_press(close),
                    )
                    .child(shell),
            ),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use nsh_engine::{EngineConfig, Size};
    use nsh_testing::Headless;
    use open_deveco_core::BuildMode;

    fn sample_configs() -> Vec<ConfigSummary> {
        vec![
            ConfigSummary {
                index: 0,
                name: "EntryAbility".into(),
                module_name: "entry".into(),
                product_name: "default".into(),
                target_name: "default".into(),
                build_mode: BuildMode::Debug,
                target: BuildTarget::Hap,
                active: false,
                pinned: false,
            },
            ConfigSummary {
                index: 1,
                name: "PinnedConfig".into(),
                module_name: "entry".into(),
                product_name: "default".into(),
                target_name: "default".into(),
                build_mode: BuildMode::Release,
                target: BuildTarget::Hap,
                active: false,
                pinned: true,
            },
            ConfigSummary {
                index: 2,
                name: "ActiveConfig".into(),
                module_name: "feature".into(),
                product_name: "default".into(),
                target_name: "default".into(),
                build_mode: BuildMode::Debug,
                target: BuildTarget::Hap,
                active: true,
                pinned: false,
            },
        ]
    }

    fn sample_tasks() -> Vec<HvigorTask> {
        vec![
            HvigorTask {
                module: None,
                group: "build".into(),
                name: "clean".into(),
                description: "Clear outputs".into(),
            },
            HvigorTask {
                module: Some(("entry".into(), "default".into())),
                group: "build".into(),
                name: "assembleHap".into(),
                description: "Build entry HAP".into(),
            },
        ]
    }

    #[test]
    fn configurations_prioritize_active_and_pinned_above_project_tasks() -> Result<(), String> {
        #[component]
        fn Probe() -> impl IntoElement {
            crate::projects::test_scope();
            crate::i18n::init_i18n(crate::LanguageOption::En);
            let entries = build_entries(
                "",
                true,
                &sample_configs(),
                &sample_tasks(),
                "entry",
                &[BuildTarget::Hap, BuildTarget::App],
            );
            assert_eq!(entries[0].section, Section::Configuration);
            assert_eq!(entries[0].title, "ActiveConfig");
            assert_eq!(entries[1].title, "PinnedConfig");
            assert_eq!(entries[2].title, "EntryAbility");
            assert_eq!(entries[3].section, Section::Task);
            assert!(entries.iter().any(
                |e| matches!(e.action, ActionKind::HvigorTask(ref t) if t.name == "assembleHap")
            ));
            assert!(entries.iter().any(|e| e.command == "ohpm install"));
            assert!(entries.iter().any(|e| e.command == "test"));
            text("probe-ok")
        }

        let mut config = EngineConfig::new(nsh_testing::windowed_root::<Probe>());
        config.viewport = Size::new(px(640.), px(480.));
        let mut app = Headless::start(config).map_err(|e| format!("{e:?}"))?;
        app.wait_for("probe-ok")?;
        Ok(())
    }

    #[test]
    fn filtering_and_typed_commands_handle_valid_invalid_and_closed_project() -> Result<(), String>
    {
        #[component]
        fn Probe() -> impl IntoElement {
            crate::projects::test_scope();
            crate::i18n::init_i18n(crate::LanguageOption::En);
            let root = std::env::temp_dir().join("open-deveco-run-anything-unit");
            store::seed_project_context(
                root.clone(),
                "demo",
                vec![open_deveco_core::ModuleInfo {
                    name: "entry".into(),
                    kind: open_deveco_core::ModuleKind::Entry,
                    root: root.join("entry"),
                    targets: vec![open_deveco_core::ModuleTargetInfo {
                        name: "default".into(),
                        apply_to_products: Vec::new(),
                    }],
                    abilities: vec!["EntryAbility".into()],
                    device_types: Vec::new(),
                }],
            );
            let closed = build_entries(
                "hvigorw clean",
                false,
                &sample_configs(),
                &sample_tasks(),
                "entry",
                &[BuildTarget::Hap],
            );
            assert!(closed.is_empty());

            let typed_hvigor = build_entries(
                "hvigorw :entry:customTask",
                true,
                &sample_configs(),
                &sample_tasks(),
                "entry",
                &[BuildTarget::Hap],
            );
            assert_eq!(typed_hvigor[0].section, Section::Command);
            assert_eq!(
                typed_hvigor[0].action,
                ActionKind::HvigorCommand("hvigorw :entry:customTask".into())
            );

            let unknown_module = build_entries(
                "hvigorw :missingModule:customTask",
                true,
                &sample_configs(),
                &sample_tasks(),
                "entry",
                &[BuildTarget::Hap],
            );
            assert!(!unknown_module.iter().any(|e| e.section == Section::Command));

            let typed_ohpm = build_entries(
                "ohpm install",
                true,
                &sample_configs(),
                &sample_tasks(),
                "entry",
                &[BuildTarget::Hap],
            );
            assert!(
                typed_ohpm
                    .iter()
                    .any(|e| e.action == ActionKind::OhpmCommand("ohpm install".into()))
            );

            let bad_typed = build_entries(
                "hvigorw",
                true,
                &sample_configs(),
                &sample_tasks(),
                "entry",
                &[BuildTarget::Hap],
            );
            assert!(!bad_typed.iter().any(|e| e.section == Section::Command));

            let unmatched = build_entries(
                "zzz-no-such-task",
                true,
                &sample_configs(),
                &sample_tasks(),
                "entry",
                &[BuildTarget::Hap],
            );
            assert!(unmatched.is_empty());
            text("probe-ok")
        }

        let mut config = EngineConfig::new(nsh_testing::windowed_root::<Probe>());
        config.viewport = Size::new(px(640.), px(480.));
        let mut app = Headless::start(config).map_err(|e| format!("{e:?}"))?;
        app.wait_for("probe-ok")?;
        Ok(())
    }

    #[test]
    fn run_anything_ohpm_rejects_empty_module_name_instead_of_silent_noop() -> Result<(), String> {
        #[component]
        fn Probe() -> impl IntoElement {
            crate::projects::test_scope();
            crate::i18n::init_i18n(crate::LanguageOption::En);
            let root = std::env::temp_dir().join("open-deveco-run-anything-empty-mod");
            store::seed_project_and_open_files_for_test(
                root.clone(),
                vec![open_deveco_core::OhpmModuleDeps {
                    module_name: String::new(),
                    oh_package_path: root.join("oh-package.json5"),
                    package_dir: root.clone(),
                    local_dependency_roots: Vec::new(),
                    dependencies: Vec::new(),
                    dev_dependencies: Vec::new(),
                    dynamic_dependencies: Vec::new(),
                }],
                0,
                Vec::new(),
            );
            assert!(store::run_anything_ohpm("ohpm install").is_err());
            text("empty-module-checked")
        }

        let mut config = EngineConfig::new(nsh_testing::windowed_root::<Probe>());
        config.viewport = Size::new(px(640.), px(480.));
        let mut app = Headless::start(config).map_err(|e| format!("{e:?}"))?;
        app.wait_for("empty-module-checked")
    }
}
