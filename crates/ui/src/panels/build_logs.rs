//! The Build tool window shares the live job with the main toolbar.
mod console;
mod tree;

use crate::{
    controls::{
        GroupedTab, button, grouped_tabs, icon_button, icon_menu, icon_menu_action, lucide_icon,
        spinner_icon,
    },
    i18n::{tr, tr_string},
    icons::Lucide,
    store::{
        self, analysis,
        build_output::{self as output, Page, Status, Summary},
    },
};
use nsh_base::{h_resizable, resizable_panel, theme};
use nsh_core::prelude::*;
use open_deveco_core::{
    BuildSyncAction, BuildSyncFailure, BuildSyncLocation, BuildSyncPhase, BuildSyncPhaseKind,
    BuildSyncRepair, BuildSyncStatus,
};
use std::{rc::Rc, sync::Arc};

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Selection {
    #[default]
    Root,
    File(usize),
    Issue(usize),
    Task(usize),
    SyncPhase(usize),
}

#[derive(Clone, Copy)]
struct Model {
    page: Page,
    summary: Memo<Arc<Summary>>,
    selection: Signal<Selection>,
    tree: Signal<bool>,
    expanded: Signal<bool>,
    folded: Signal<std::collections::HashSet<std::path::PathBuf>>,
    warnings: Signal<bool>,
    issues_only: Signal<bool>,
    module: Signal<Option<String>>,
}

pub(super) fn module_of_path_in(root: &std::path::Path, path: &std::path::Path) -> Option<String> {
    if path.is_absolute() && !path.starts_with(root) {
        return None;
    }
    let relative = if path.is_absolute() {
        path.strip_prefix(root).ok()?
    } else {
        path
    };
    let mut components = relative.components();
    let first = components.next()?;
    components.next()?;
    let name = first.as_os_str().to_string_lossy().into_owned();
    (!name.is_empty() && name != ".").then_some(name)
}

pub(super) fn module_of_path(path: &std::path::Path) -> Option<String> {
    module_of_path_in(&store::current_project_root(), path)
}

fn module_matches(m: Model, module: &str) -> bool {
    m.module.with(|selected| {
        selected
            .as_deref()
            .is_none_or(|wanted| module.is_empty() || module == wanted)
    })
}

fn issues_only(m: Model) -> bool {
    m.issues_only.get()
}

pub(super) fn repair_label(kind: BuildSyncRepair) -> SharedString {
    let key = match kind {
        BuildSyncRepair::InstallSdk => "build_sync.repair_install_sdk",
        BuildSyncRepair::InstallArkdown => "build_sync.repair_install_arkdown",
        BuildSyncRepair::InstallOhpmRs => "build_sync.repair_install_ohpm_rs",
        BuildSyncRepair::ConfigureSigning => "build_sync.repair_configure_signing",
        BuildSyncRepair::InstallDependencies => "build_sync.repair_install_dependencies",
        BuildSyncRepair::ConfigureCmake => "build_sync.repair_configure_cmake",
        BuildSyncRepair::OpenHvigorfile => "build_sync.repair_open_hvigorfile",
        BuildSyncRepair::OpenBuildProfile => "build_sync.repair_open_build_profile",
        BuildSyncRepair::OpenOhPackage => "build_sync.repair_open_oh_package",
        BuildSyncRepair::OpenModuleBuildProfile => "build_sync.repair_open_module_build_profile",
    };
    tr_string(key)().into()
}

pub(super) fn repair_icon(kind: BuildSyncRepair) -> Lucide {
    match kind {
        BuildSyncRepair::InstallSdk => Lucide::PackageSearch,
        BuildSyncRepair::InstallArkdown | BuildSyncRepair::InstallOhpmRs => Lucide::Download,
        BuildSyncRepair::ConfigureSigning => Lucide::Key,
        BuildSyncRepair::InstallDependencies => Lucide::Package,
        BuildSyncRepair::ConfigureCmake => Lucide::Wrench,
        BuildSyncRepair::OpenHvigorfile
        | BuildSyncRepair::OpenBuildProfile
        | BuildSyncRepair::OpenOhPackage
        | BuildSyncRepair::OpenModuleBuildProfile => Lucide::FileCode,
    }
}

pub(super) fn run_repair(action: &BuildSyncAction) {
    match action.kind {
        BuildSyncRepair::InstallSdk => store::open_sdk_manager(),
        BuildSyncRepair::InstallArkdown => store::install_arkdown(),
        BuildSyncRepair::InstallOhpmRs => store::install_ohpm_rs(),
        BuildSyncRepair::ConfigureSigning => crate::windows::signing::open_signing_configs(),
        BuildSyncRepair::InstallDependencies => store::trigger_sync(),
        BuildSyncRepair::ConfigureCmake => {
            if let Some(location) = &action.location {
                store::open_diagnostic_location(
                    location.file.clone(),
                    location.line,
                    location.column,
                );
            } else {
                store::native::configure_after_create(&store::current_project_root());
            }
        }
        BuildSyncRepair::OpenHvigorfile
        | BuildSyncRepair::OpenBuildProfile
        | BuildSyncRepair::OpenOhPackage
        | BuildSyncRepair::OpenModuleBuildProfile => {
            let location = action.location.clone().or_else(|| {
                let root = store::current_project_root();
                let base = if action.module.is_empty() {
                    root
                } else {
                    root.join(&action.module)
                };
                let name = match action.kind {
                    BuildSyncRepair::OpenHvigorfile => "hvigorfile.ts",
                    BuildSyncRepair::OpenBuildProfile | BuildSyncRepair::OpenModuleBuildProfile => {
                        "build-profile.json5"
                    }
                    BuildSyncRepair::OpenOhPackage => "oh-package.json5",
                    _ => return None,
                };
                Some(BuildSyncLocation {
                    file: base.join(name),
                    line: 1,
                    column: 0,
                })
            });
            if let Some(location) = location {
                store::open_diagnostic_location(location.file, location.line, location.column);
            }
        }
    }
}

pub(super) fn repair_button(action: &BuildSyncAction, prefix: &'static str) -> impl IntoElement {
    let kind = action.kind;
    let action = action.clone();
    button()
        .test_id(&format!("{prefix}-{}", kind.test_slug()))
        .flex_row()
        .items_center()
        .gap_1()
        .h(px(22.))
        .px_1p5()
        .rounded(px(4.))
        .hover(|s| s.bg(|| theme().accent))
        .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
        .on_press(move || run_repair(&action))
        .child(lucide_icon(repair_icon(kind), 12., || color(theme().ring)))
        .child(
            text(repair_label(kind))
                .text_size(px(11.5))
                .text_color(|| theme().foreground),
        )
}

pub(super) fn sync_phase_title(phase: &BuildSyncPhase) -> String {
    if phase.kind == BuildSyncPhaseKind::Other && phase.id.starts_with("task-") {
        let prefix = format!("task-{}-", phase.module);
        if let Some(name) = phase.id.strip_prefix(&prefix) {
            return name.to_owned();
        }
    }
    let key = match phase.kind {
        BuildSyncPhaseKind::OhpmInstall => "build_sync.phase_ohpm",
        BuildSyncPhaseKind::HvigorInit => "build_sync.phase_hvigor_init",
        BuildSyncPhaseKind::HvigorCheck => "build_sync.phase_hvigor_check",
        BuildSyncPhaseKind::ModuleSync => "build_sync.phase_module",
        BuildSyncPhaseKind::CmakeConfigure => "build_sync.phase_cmake",
        BuildSyncPhaseKind::Other => "build_sync.phase_other",
    };
    let base = tr_string(key)();
    if phase.module.is_empty() {
        base
    } else {
        format!("{base} · {}", phase.module)
    }
}

pub(super) fn failure_label(failure: BuildSyncFailure) -> String {
    let key = match failure {
        BuildSyncFailure::SdkMissing => "build_sync.failure_sdk_missing",
        BuildSyncFailure::ArkdownMissing => "build_sync.failure_arkdown_missing",
        BuildSyncFailure::OhpmRsMissing => "build_sync.failure_ohpm_rs_missing",
        BuildSyncFailure::SigningMissing => "build_sync.failure_signing_missing",
        BuildSyncFailure::DependenciesMissing => "build_sync.failure_dependencies",
        BuildSyncFailure::CmakeConfig => "build_sync.failure_cmake",
        BuildSyncFailure::HvigorConfig => "build_sync.failure_hvigor",
        BuildSyncFailure::Other => "build_sync.failure_other",
    };
    tr_string(key)()
}

pub(super) fn sync_phase_icon(status: BuildSyncStatus) -> AnyElement {
    let (icon, tint) = match status {
        BuildSyncStatus::Success => (Lucide::CircleCheck, crate::icons::Tone::Success.color()),
        BuildSyncStatus::Warning => (
            Lucide::TriangleExclamationPoint,
            crate::icons::Tone::Warning.color(),
        ),
        BuildSyncStatus::Failed => (Lucide::CircleX, crate::icons::Tone::Error.color()),
        BuildSyncStatus::Cancelled => (Lucide::Ban, crate::icons::Tone::Neutral.color()),
        BuildSyncStatus::Pending => (Lucide::Clock, crate::icons::Tone::Neutral.color()),
    };
    lucide_icon(icon, 14., move || color(tint)).into_element()
}

pub(super) fn open_location(location: &BuildSyncLocation) {
    store::open_diagnostic_location(location.file.clone(), location.line, location.column);
}

pub(super) fn location_label(location: &BuildSyncLocation) -> String {
    let name = location
        .file
        .strip_prefix(store::current_project_root())
        .unwrap_or(&location.file)
        .display()
        .to_string();
    if location.line > 0 {
        format!("{name}:{}", location.line)
    } else {
        name
    }
}

fn phase(page: Page, task: &open_deveco_core::BuildTaskTiming) -> String {
    if page == Page::Sync {
        let label = match task.task.as_str() {
            "ohpm-core install" => Some("build_view.install_phase"),
            "init" | "check" => Some("build_view.init_phase"),
            _ => None,
        };
        if let Some(key) = label {
            return format!("{} [{}]", store::project_name(), tr(key)());
        }
    }
    super::analyzer::task_name(task)
}

fn tab(
    key: &'static str,
    selected: impl Fn() -> bool + Copy + 'static,
    select: impl Fn() + 'static,
    closable: impl Fn() -> bool + 'static,
    close: impl Fn() + Copy + 'static,
) -> View {
    view()
        .flex_row()
        .items_center()
        .h(move || px(crate::theme::display::dock_tab_height()))
        .px_1()
        .border_b(px(2.))
        .border_color(move || {
            if selected() {
                theme().ring
            } else {
                AdaptiveColor::TRANSPARENT
            }
        })
        .hover(|s| s.bg(|| theme().foreground.opacity(0.04)))
        .child(
            button()
                .test_id(&format!("build-tab-{key}"))
                .selected(selected)
                .h_full()
                .px_1p5()
                .justify_center()
                .on_press(select)
                .child(
                    text(tr(key))
                        .text_size(px(13.))
                        .text_color(|| theme().foreground),
                ),
        )
        .child(when(closable, move || {
            icon_button(Lucide::X, tr("tab_menu.close"), || false, close)
                .test_id(&format!("close-{key}"))
                .w(px(19.))
                .h(px(19.))
        }))
}

fn output_tab(page: Page, key: &'static str) -> impl IntoElement {
    when(
        move || output::opened(page),
        move || {
            tab(
                key,
                move || !analysis::visible() && output::selected() == page,
                move || output::select(page),
                move || {
                    output::summary(page).status != Status::Running
                        && (page != Page::Build || output::opened(Page::Sync))
                },
                move || output::close(page),
            )
        },
    )
}

fn grouped_header_tabs() -> Vec<GroupedTab> {
    let analysis_visible = analysis::visible();
    let mut tabs = Vec::new();
    for (page, key, label) in [
        (Page::Sync, "sync", "toolbar.sync"),
        (Page::Build, "build", "analysis.output"),
        (Page::Tools, "tools", "settings_categories.external_tools"),
    ] {
        if !output::opened(page) {
            continue;
        }
        let closable = output::summary(page).status != Status::Running
            && (page != Page::Build || output::opened(Page::Sync));
        let close: Option<Rc<dyn Fn()>> =
            closable.then(|| Rc::new(move || output::close(page)) as Rc<dyn Fn()>);
        tabs.push(GroupedTab {
            key: key.into(),
            label: tr(label)(),
            selected: !analysis_visible && output::selected() == page,
            pinned: false,
            closable,
            select: Rc::new(move || output::select(page)),
            close,
        });
    }
    if analysis::opened() {
        tabs.push(GroupedTab {
            key: "analyzer".into(),
            label: tr("analysis.build")(),
            selected: analysis_visible,
            pinned: false,
            closable: true,
            select: Rc::new(analysis::show),
            close: Some(Rc::new(|| analysis::hide(true))),
        });
    }
    tabs
}

fn grouped_header_selector() -> impl IntoElement {
    grouped_tabs(
        "build",
        move || {
            if analysis::visible() {
                tr("analysis.build")()
            } else {
                match output::selected() {
                    Page::Sync => tr("toolbar.sync")(),
                    Page::Tools => tr("settings_categories.external_tools")(),
                    Page::Build => tr("analysis.output")(),
                }
            }
        },
        grouped_header_tabs,
    )
}

fn plain_header_tabs() -> Vec<AnyElement> {
    vec![
        output_tab(Page::Sync, "toolbar.sync").into_element(),
        output_tab(Page::Build, "analysis.output").into_element(),
        output_tab(Page::Tools, "settings_categories.external_tools").into_element(),
        when(analysis::opened, || {
            tab(
                "analysis.build",
                analysis::visible,
                analysis::show,
                || true,
                || analysis::hide(true),
            )
        })
        .into_element(),
    ]
}

fn header() -> View {
    super::tool_header()
        .flex_wrap()
        .border_b_1()
        .border_color(|| theme().border)
        .child(
            text(tr("tabs.build"))
                .text_size(px(13.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(|| theme().foreground)
                .mr_2(),
        )
        .child(
            when(
                || {
                    store::dock::tabs_grouped(store::dock::Tool::Bottom(
                        store::BottomTab::BuildOutput,
                    ))
                },
                move || grouped_header_selector().into_element(),
            )
            .otherwise(plain_header_tabs),
        )
        .child(view().flex_1())
        .child(when(store::build_busy, || {
            view()
                .flex_row()
                .items_center()
                .gap_1p5()
                .child(spinner_icon(14., || color(theme().ring)))
                .child(
                    text(store::progress_label)
                        .test_id("build-panel-progress")
                        .text_size(px(12.))
                        .text_color(|| theme().muted_foreground),
                )
                .child(when(analysis::visible, stop))
        }))
        .child(super::analyzer::actions())
        .child(when(
            || !output::history().is_empty(),
            || {
                crate::controls::icon_menu(Lucide::Clock, "build_view.history", 26.)
                    .test_id("build-history")
                    .child(dynamic(|| {
                        output::history()
                            .into_iter()
                            .map(|(i, label, _, elapsed)| {
                                let text = match elapsed {
                                    Some(ms) => format!("{label} ({ms} ms)"),
                                    None => label,
                                };
                                icon_menu_action(Some(Lucide::Clock), text, None, move || {
                                    output::restore_history(i)
                                })
                                .into_element()
                            })
                            .collect::<Vec<_>>()
                    }))
            },
        ))
        .child(
            icon_menu(Lucide::EllipsisVertical, "build_view.options", 26.)
                .child(icon_menu_action(
                    Some(Lucide::ChartNoAxesColumn),
                    tr("analysis.build"),
                    None,
                    analysis::show,
                ))
                .child(icon_menu_action(
                    Some(Lucide::Package),
                    tr("analysis.package"),
                    None,
                    analysis::choose_package,
                ))
                .child(super::maximize_menu_item(true))
                .child(icon_menu_action(
                    Some(Lucide::Minus),
                    tr("explorer.hide_tool"),
                    None,
                    store::toggle_bottom_panel,
                )),
        )
        .child(super::hide_tool())
}

fn stop() -> impl IntoElement {
    button()
        .test_id("build-stop")
        .accessibility_label(tr("panels.build_cancel"))
        .tooltip(crate::controls::hint_tooltip(tr("panels.build_cancel")))
        .on_press(store::cancel_active_build)
        .disabled(store::cancelling)
        .disabled_style(|s| s.opacity(0.45))
        .w(px(26.))
        .h(px(26.))
        .items_center()
        .justify_center()
        .rounded(px(4.))
        .hover(|s| s.bg(|| theme().accent))
        .child(
            view()
                .w(px(11.))
                .h(px(11.))
                .rounded(px(2.))
                .bg(|| theme().destructive),
        )
}

fn rail() -> View {
    view()
        .w(px(34.))
        .flex_shrink_0()
        .min_h(px(0.))
        .flex_col()
        .items_center()
        .py_1()
        .gap_0p5()
}

fn actions(m: Model) -> impl IntoElement {
    let empty =
        move || !m.tree.get() || (m.summary.with(|s| s.tasks.is_empty()) && !tree::has_issues(m));
    scroll()
        .w(px(35.))
        .flex_shrink_0()
        .h_full()
        .border_r_1()
        .border_color(|| theme().border)
        .child(
            rail()
                .child(
                    icon_button(
                        Lucide::RotateCw,
                        tr("build_view.rerun"),
                        || false,
                        output::rerun,
                    )
                    .test_id("build-rerun")
                    .disabled(|| !output::can_rerun()),
                )
                .child(when(store::build_busy, stop))
                .child(when(
                    || !store::build_busy(),
                    || {
                        icon_button(Lucide::Square, tr("panels.build_cancel"), || false, || {})
                            .disabled(true)
                    },
                ))
                .child(
                    icon_button(
                        Lucide::ListTree,
                        tr("build_view.toggle"),
                        move || m.tree.get(),
                        move || m.tree.update(|v| *v = !*v),
                    )
                    .test_id("build-toggle-tree"),
                )
                .child(view().h(px(1.)).w(px(22.)).my_1().bg(|| theme().border))
                .child(
                    icon_button(
                        Lucide::ArrowUp,
                        tr("build_view.previous"),
                        || false,
                        move || tree::navigate(m, false),
                    )
                    .test_id("build-previous")
                    .disabled(move || !tree::has_issues(m)),
                )
                .child(
                    icon_button(
                        Lucide::ArrowDown,
                        tr("build_view.next"),
                        || false,
                        move || tree::navigate(m, true),
                    )
                    .test_id("build-next")
                    .disabled(move || !tree::has_issues(m)),
                )
                .child(
                    icon_button(
                        Lucide::ChevronsUpDown,
                        tr("explorer.expand_all"),
                        || false,
                        move || {
                            m.expanded.set(true);
                            if m.folded.with_untracked(|f| !f.is_empty()) {
                                m.folded.update(|f| f.clear());
                            }
                        },
                    )
                    .test_id("build-expand")
                    .disabled(move || {
                        empty() || (m.expanded.get() && m.folded.with(|f| f.is_empty()))
                    }),
                )
                .child(
                    icon_button(
                        Lucide::ChevronsDownUp,
                        tr("explorer.collapse_all"),
                        || false,
                        move || m.expanded.set(false),
                    )
                    .test_id("build-collapse")
                    .disabled(move || empty() || !m.expanded.get()),
                )
                .child(
                    icon_button(
                        Lucide::TriangleExclamationPoint,
                        tr("build_view.warnings"),
                        move || m.warnings.get(),
                        move || {
                            m.warnings.update(|v| *v = !*v);
                            if let Selection::Issue(i) = m.selection.get_untracked()
                                && !tree::visible(m, i)
                            {
                                m.selection.set(Selection::Root);
                            }
                        },
                    )
                    .test_id("build-warnings")
                    .disabled(move || {
                        !m.tree.get()
                            || !m.summary.with(|s| {
                                s.diagnostics.iter().any(|d| {
                                    d.severity == open_deveco_core::DiagnosticSeverity::Warning
                                })
                            })
                    }),
                ),
        )
}

fn content(page: Page, tree: Signal<bool>, warnings: Signal<bool>, wrap: Signal<bool>) -> View {
    let m = Model {
        page,
        summary: computed(move || output::summary(page)),
        selection: signal(Selection::Root),
        tree,
        expanded: signal(true),
        folded: signal(Default::default()),
        warnings,
        issues_only: signal(false),
        module: signal(None),
    };
    if page == Page::Tools {
        return console::panel(m, wrap);
    }
    let narrow = signal(false);
    let missing_arkdown = computed(move || {
        let logs = output::lines(page);
        m.summary
            .with(|s| store::output_reports_missing_arkdown(&logs, s.sync.as_ref()))
    });
    let missing_ohpm_rs = computed(move || {
        let logs = output::lines(page);
        m.summary
            .with(|s| store::output_reports_missing_ohpm_rs(&logs, s.sync.as_ref()))
    });
    view()
        .test_id("build-content")
        .flex_1()
        .min_h(px(0.))
        .w_full()
        .flex_col()
        .child(when(
            move || missing_arkdown.get(),
            || {
                view()
                    .test_id("build-install-arkdown-banner")
                    .w_full()
                    .px_3()
                    .py_2()
                    .flex_col()
                    .gap_1p5()
                    .bg(|| theme().card)
                    .border_b_1()
                    .border_color(|| theme().border)
                    .child(
                        view()
                            .w_full()
                            .flex_row()
                            .flex_wrap()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .child(
                                view()
                                    .flex_row()
                                    .items_center()
                                    .gap_2()
                                    .child(lucide_icon(
                                        Lucide::TriangleExclamationPoint,
                                        14.,
                                        || color(crate::theme::warning()),
                                    ))
                                    .child(
                                        text(tr("build_sync.failure_arkdown_missing"))
                                            .text_size(px(12.5))
                                            .text_color(|| theme().foreground),
                                    ),
                            )
                            .child(
                                crate::controls::primary_icon_button(
                                    Lucide::Download,
                                    store::arkdown_install_label,
                                    store::install_arkdown,
                                )
                                .test_id("build-install-arkdown")
                                .disabled(store::arkdown_installing),
                            ),
                    )
                    .child(when(
                        || {
                            store::arkdown_installing()
                                || !store::arkdown_install_detail().is_empty()
                        },
                        || {
                            view()
                                .w_full()
                                .flex_col()
                                .gap_1()
                                .child(when(store::arkdown_installing, || {
                                    view()
                                        .w_full()
                                        .h(px(4.))
                                        .rounded_full()
                                        .overflow_hidden()
                                        .bg(|| theme().muted)
                                        .child(
                                            view()
                                                .h_full()
                                                .w(move || {
                                                    relative(
                                                        (store::arkdown_install_percent() as f32
                                                            / 100.0)
                                                            .clamp(0.05, 1.0),
                                                    )
                                                })
                                                .bg(|| theme().ring),
                                        )
                                }))
                                .child(
                                    text(store::arkdown_install_detail)
                                        .w_full()
                                        .whitespace_normal()
                                        .text_size(px(11.0))
                                        .text_color(|| {
                                            if !store::arkdown_installing()
                                                && store::arkdown_install_percent() == 0
                                            {
                                                theme().destructive
                                            } else {
                                                theme().muted_foreground
                                            }
                                        }),
                                )
                        },
                    ))
            },
        ))
        .child(when(
            move || missing_ohpm_rs.get(),
            || {
                view()
                    .test_id("build-install-ohpm-rs-banner")
                    .w_full()
                    .px_3()
                    .py_2()
                    .flex_col()
                    .gap_1p5()
                    .bg(|| theme().card)
                    .border_b_1()
                    .border_color(|| theme().border)
                    .child(
                        view()
                            .w_full()
                            .flex_row()
                            .flex_wrap()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .child(
                                view()
                                    .flex_row()
                                    .items_center()
                                    .gap_2()
                                    .child(lucide_icon(
                                        Lucide::TriangleExclamationPoint,
                                        14.,
                                        || color(crate::theme::warning()),
                                    ))
                                    .child(
                                        text(tr("build_sync.failure_ohpm_rs_missing"))
                                            .text_size(px(12.5))
                                            .text_color(|| theme().foreground),
                                    ),
                            )
                            .child(
                                crate::controls::primary_icon_button(
                                    Lucide::Download,
                                    store::ohpm_rs_install_label,
                                    store::install_ohpm_rs,
                                )
                                .test_id("build-install-ohpm-rs")
                                .disabled(store::ohpm_rs_installing),
                            ),
                    )
                    .child(when(
                        || {
                            store::ohpm_rs_installing()
                                || !store::ohpm_rs_install_detail().is_empty()
                        },
                        || {
                            view()
                                .w_full()
                                .flex_col()
                                .gap_1()
                                .child(when(store::ohpm_rs_installing, || {
                                    view()
                                        .w_full()
                                        .h(px(4.))
                                        .rounded_full()
                                        .overflow_hidden()
                                        .bg(|| theme().muted)
                                        .child(
                                            view()
                                                .h_full()
                                                .w(move || {
                                                    relative(
                                                        (store::ohpm_rs_install_percent() as f32
                                                            / 100.0)
                                                            .clamp(0.05, 1.0),
                                                    )
                                                })
                                                .bg(|| theme().ring),
                                        )
                                }))
                                .child(
                                    text(store::ohpm_rs_install_detail)
                                        .w_full()
                                        .whitespace_normal()
                                        .text_size(px(11.0))
                                        .text_color(|| {
                                            if !store::ohpm_rs_installing()
                                                && store::ohpm_rs_install_percent() == 0
                                            {
                                                theme().destructive
                                            } else {
                                                theme().muted_foreground
                                            }
                                        }),
                                )
                        },
                    ))
            },
        ))
        .child(
            view()
                .flex_1()
                .min_h(px(0.))
                .w_full()
                .flex_row()
                .on_layout(move |bounds: &Bounds<Points>| narrow.set(bounds.size.width < px(590.)))
                .child(actions(m))
                .child(
                    view().flex_1().min_w(px(0.)).h_full().child(
                        h_resizable()
                            .handle_class(
                                "bg-border group-hover:bg-primary group-active:bg-primary",
                            )
                            .child(
                                resizable_panel()
                                    .visible(move || tree.get())
                                    .min_size(px(142.))
                                    .size(Some(px(322.)))
                                    .child(tree::panel(m)),
                            )
                            .child(
                                resizable_panel()
                                    .visible(move || !narrow.get() || !tree.get())
                                    .min_size(px(180.))
                                    .child(console::panel(m, wrap)),
                            ),
                    ),
                ),
        )
}

pub fn logs_panel() -> impl IntoElement {
    let tree = signal(true);
    let warnings = signal(true);
    let wrap = signal(false);
    let page = computed(|| (output::selected(), output::revision()));
    view()
        .flex_1()
        .w_full()
        .min_w(px(0.))
        .min_h(px(0.))
        .flex_col()
        .bg(|| theme().background)
        .child(header())
        .child(when(analysis::visible, super::analyzer::panel))
        .child(when(
            || !analysis::visible(),
            move || dynamic(move || content(page.get().0, tree, warnings, wrap).into_element()),
        ))
}
