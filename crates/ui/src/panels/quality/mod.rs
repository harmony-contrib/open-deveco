//! AppAnalyzer shares the workspace's active product, build mode and device.
mod cloud;
mod remote;
mod results;
mod settings;

use crate::{
    controls::{
        button, config_menu, icon_button, lucide_icon, menu_action, primary_icon_button,
        scope_chip, secondary_button, secondary_icon_button, text_field,
    },
    i18n::tr,
    icons::Lucide,
    services::app_services,
    store::{self, RightPanelTab, configurations as config},
};
use nsh_base::theme;
use nsh_core::{
    file_dialog::{FileFilter, OpenDialog, SaveDialog},
    prelude::*,
};
use open_deveco_core::{
    AppAnalyzerCategory as Category, AppQualityReport, BuildMode, DeviceState,
    GraphicsFrameCapture, QualityFormat, QualityMode, QualityRule as Rule, QualitySettings,
    QualityStage, UiInspectorNode,
};
use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU8, Ordering},
    },
};

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Page {
    #[default]
    Home,
    Settings,
    Report,
    Graphics,
    History,
}

#[derive(Clone, Default)]
struct State {
    page: Page,
    settings: QualitySettings,
    draft: Vec<String>,
    package: Option<PathBuf>,
    task: Option<Arc<AtomicBool>>,
    error: Option<SharedString>,
    reports: Vec<Arc<AppQualityReport>>,
    selected: usize,
    baseline: Option<Arc<AppQualityReport>>,
    violation: Option<usize>,
    frame: Option<Arc<GraphicsFrameCapture>>,
    step: usize,
    heat: bool,
    inspector_import: Option<UiInspectorNode>,
    category_filter: Option<Category>,
    failures_only: bool,
    selected_check: Option<usize>,
    stage: QualityStage,
    progress: Option<Arc<AtomicU8>>,
    cloud: cloud::CloudUi,
    remote: remote::RemoteUi,
}

fn state() -> Signal<State> {
    crate::projects::local::<State>()
}
fn busy() -> bool {
    state().with(|s| s.task.is_some())
}
fn cancelling() -> bool {
    state().with(|s| {
        s.task
            .as_ref()
            .is_some_and(|task| task.load(Ordering::Acquire))
    })
}
fn cancel() {
    state().update(|s| {
        if let Some(token) = &s.task {
            token.store(true, Ordering::Release)
        }
    });
}
pub(crate) fn reset() {
    cancel();
    cloud::cancel();
    remote::cancel();
    state().set(State::default())
}
fn go(page: Page) {
    if busy() {
        return;
    }
    state().update(|s| {
        s.page = page;
        s.error = None;
        if page == Page::Settings {
            s.draft = settings::fields(&s.settings);
        }
    });
}
pub(crate) fn open() {
    if !RightPanelTab::AppAnalyzer.visible() {
        store::select_right_stripe_tab(RightPanelTab::AppAnalyzer);
    }
}
pub(crate) fn graphics() {
    open();
    go(Page::Graphics)
}
/// Open AppAnalyzer with UX detection ready for an ArkUI Inspector node.
pub(crate) fn run_ux_detect_from_inspector(node: UiInspectorNode) {
    open();
    state().update(|s| {
        if !s.settings.categories.contains(&Category::Ux) {
            s.settings.categories.push(Category::Ux);
        }
        s.page = Page::Home;
        s.error = None;
        s.inspector_import = Some(node);
    });
}
pub(super) fn graphics_button() -> impl IntoElement {
    secondary_icon_button(Lucide::Layers, tr("quality.graphics"), graphics)
}
fn error(message: impl Into<SharedString>) {
    state().update(|s| s.error = Some(message.into()))
}

enum Analysis {
    Report(Arc<AppQualityReport>, Option<String>),
    Frame(Arc<GraphicsFrameCapture>),
}

fn run(mode: Option<QualityMode>) {
    if busy() {
        return;
    }
    let report_run = mode.is_some();
    let mut request = config::quality_target();
    state().with_untracked(|s| {
        request.settings = s.settings.clone();
        request.package = s.package.clone();
    });
    if let Some(mode) = mode {
        request.settings.mode = mode
    }
    let device_required = mode.is_none()
        || request.settings.categories.iter().any(|c| {
            matches!(
                c,
                Category::Ux | Category::Performance | Category::Stability
            )
        });
    if request.settings.categories.is_empty() && mode.is_some() {
        error(nsh_core::t!("quality.select"));
        return;
    }
    if !config::mode_supported(&request.build_mode) {
        error(nsh_core::t!(
            "quality.mode_unsupported",
            mode = request.build_mode.as_str()
        ));
        return;
    }
    if !config::active_variant_valid() {
        error(nsh_core::t!("quality.target"));
        return;
    }
    if device_required && remote::selected_device().is_some() {
        error(nsh_core::t!("quality.remote_local_guard"));
        return;
    }
    if request.launch.bundle_name.is_empty()
        || request.module_root.as_os_str().is_empty()
        || (device_required
            && store::selected_online_device().as_deref()
                != Some(request.launch.device_id.as_str()))
    {
        error(nsh_core::t!("quality.target"));
        return;
    }
    let token = Arc::new(AtomicBool::new(false));
    let progress =
        report_run.then(|| Arc::new(AtomicU8::new(QualityStage::InstallCheck.index() as u8)));
    state().update(|s| {
        s.task = Some(token.clone());
        s.error = None;
        s.progress = progress.clone();
        s.stage = QualityStage::InstallCheck;
    });
    let task = token.clone();
    let stage_token = progress.clone();
    let services = app_services();
    let tools = store::current_toolchain();
    crate::plugins::background_task(
        move |_| {
            services.device.configure_toolchain(&tools);
            if mode.is_some() {
                let shared = stage_token;
                let progress = move |next: QualityStage| {
                    if let Some(shared) = &shared {
                        shared.store(next.index() as u8, Ordering::Release);
                    }
                };
                services
                    .profiler
                    .analyze_quality_with_progress(&request, &task, &progress)
                    .map(|r| {
                        let warning = if task.load(Ordering::Acquire) {
                            None
                        } else {
                            services
                                .profiler
                                .save_quality_report(&request.project_root, &r)
                                .err()
                                .map(|e| e.to_string())
                        };
                        Analysis::Report(Arc::new(r), warning)
                    })
            } else {
                services
                    .profiler
                    .capture_graphics(
                        &request.launch.device_id,
                        &request.launch.bundle_name,
                        &task,
                    )
                    .map(|f| Analysis::Frame(Arc::new(f)))
            }
            .map_err(|e| e.to_string())
        },
        move |result| {
            state().update(|s| {
                if !s
                    .task
                    .as_ref()
                    .is_some_and(|active| Arc::ptr_eq(active, &token))
                {
                    return;
                }
                s.task = None;
                s.progress = None;
                if token.load(Ordering::Acquire) {
                    return;
                }
                match result {
                    Ok(Analysis::Report(report, warning)) => {
                        s.error = warning.map(Into::into);
                        s.reports.insert(0, report);
                        s.reports.truncate(5);
                        s.selected = 0;
                        s.violation = None;
                        s.selected_check = None;
                        s.category_filter = None;
                        s.failures_only = false;
                        s.progress = None;
                        s.page = Page::Report;
                    }
                    Ok(Analysis::Frame(frame)) => {
                        s.step = frame.steps.len();
                        s.heat = true;
                        s.frame = Some(frame);
                        s.progress = None;
                        s.page = Page::Graphics;
                    }
                    Err(e) => s.error = Some(e.into()),
                }
            })
        },
    );
}

fn load_history() {
    go(Page::History);
    let root = store::current_project_root();
    if root.as_os_str().is_empty() {
        return;
    }
    let services = app_services();
    let path = root.clone();
    crate::plugins::background_task(
        move |_| {
            services
                .profiler
                .quality_history(&path)
                .map_err(|e| e.to_string())
        },
        move |result| {
            if root != store::current_project_root() {
                return;
            }
            state().update(|s| {
                if s.page != Page::History {
                    return;
                }
                match result {
                    Ok(reports) => {
                        for report in reports {
                            if !s.reports.iter().any(|r| {
                                r.recorded_ms == report.recorded_ms && r.bundle == report.bundle
                            }) {
                                s.reports.push(Arc::new(report));
                            }
                        }
                        s.reports.sort_by_key(|r| std::cmp::Reverse(r.recorded_ms));
                        s.reports.truncate(50);
                    }
                    Err(e) => s.error = Some(e.into()),
                }
            });
        },
    );
}

fn pick_hap() {
    let root = store::current_project_root();
    spawn(async move {
        let dialog = OpenDialog::files()
            .directory(root.clone())
            .title(nsh_core::t!("quality.hap"))
            .filter(FileFilter::new("HAP", ["hap"]));
        match pick_paths(dialog).await {
            Ok(Some(paths)) if !busy() && root == store::current_project_root() => {
                state().update(|s| s.package = paths.into_iter().next())
            }
            Err(e) => error(e),
            _ => {}
        }
    });
}

fn export(format: QualityFormat, ext: &'static str) {
    let Some(report) = state().with_untracked(|s| s.reports.get(s.selected).cloned()) else {
        return;
    };
    let services = app_services();
    let root = store::current_project_root();
    spawn(async move {
        let dialog = SaveDialog::new()
            .directory(root)
            .file_name(format!("app-analyzer.{ext}"))
            .title(nsh_core::t!("quality.export"));
        match pick_save_path(dialog).await {
            Ok(Some(path)) => crate::plugins::background_task(
                move |_| {
                    let text = services
                        .profiler
                        .render_quality_report(&report, format)
                        .map_err(|e| e.to_string())?;
                    services
                        .project
                        .write_project_file(&path, &text)
                        .map_err(|e| e.to_string())?;
                    Ok(path)
                },
                |result| match result {
                    Ok(path) => store::set_status_custom(format!(
                        "{} · {}",
                        nsh_core::t!("inspection.exported"),
                        path.display()
                    )),
                    Err(e) => store::set_status_custom(e),
                },
            ),
            Err(e) => error(e),
            _ => {}
        }
    });
}

fn row() -> View {
    view()
        .w_full()
        .min_w(px(0.))
        .flex_row()
        .items_center()
        .gap_1()
        .flex_wrap()
}
fn column() -> View {
    view().w_full().min_w(px(0.)).flex_col().gap_2()
}
fn hint(key: &'static str) -> impl IntoElement {
    text(tr(key))
        .w_full()
        .text_size(px(12.))
        .text_color(|| theme().muted_foreground)
}
fn heading(key: &'static str) -> impl IntoElement {
    text(tr(key))
        .text_size(px(14.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(|| theme().foreground)
}

fn selectors() -> impl IntoElement {
    dynamic(|| {
        let mut devices: Vec<_> = store::devices()
            .into_iter()
            .filter(|d| d.state == DeviceState::Online)
            .map(|d| {
                let label = store::device_label(&d.name, &d.id);
                menu_action(label, move || {
                    remote::clear_selection();
                    store::select_device(d.id.clone())
                })
                .into_element()
            })
            .collect();
        devices
            .push(menu_action(tr("menu.refresh_devices"), store::refresh_devices).into_element());
        let variants = config::variants()
            .into_iter()
            .map(|(product, target)| {
                menu_action(format!("{product} / {target}"), move || {
                    config::switch_variant(&product, &target)
                })
                .into_element()
            })
            .collect();
        let modes = config::project_modes()
            .into_iter()
            .map(|name| {
                let label = name.clone();
                menu_action(name, move || {
                    config::set_mode(BuildMode::from(label.as_str()))
                })
                .into_element()
            })
            .collect();
        column()
            .child(
                row()
                    .child(config_menu(
                        Lucide::Smartphone,
                        || {
                            store::selected_online_device()
                                .and_then(|id| store::devices().into_iter().find(|d| d.id == id))
                                .map(|d| store::device_label(&d.name, &d.id))
                                .unwrap_or_else(tr("quality.device"))
                        },
                        || px(248.),
                        devices,
                    ))
                    .child(icon_button(
                        Lucide::RefreshCw,
                        tr("menu.refresh_devices"),
                        store::devices_refreshing,
                        store::refresh_devices,
                    ))
                    .child(
                        text(|| {
                            if store::selected_online_device().is_some() {
                                tr("quality.remote_local_connected")()
                            } else {
                                tr("quality.remote_local_none")()
                            }
                        })
                        .test_id("quality.local-status")
                        .text_size(px(11.5))
                        .text_color(|| theme().muted_foreground),
                    ),
            )
            .child(remote::selector())
            .child(
                row()
                    .child(view().test_id("quality.product-menu").child(config_menu(
                        Lucide::Layers,
                        || {
                            format!(
                                "{} · {}",
                                nsh_core::t!("quality.product"),
                                config::active_product()
                            )
                            .into()
                        },
                        || px(175.),
                        variants,
                    )))
                    .child(view().test_id("quality.mode-menu").child(config_menu(
                        Lucide::Settings,
                        || {
                            format!(
                                "{} · {}",
                                nsh_core::t!("quality.mode"),
                                config::quality_target().build_mode
                            )
                            .into()
                        },
                        || px(178.),
                        modes,
                    ))),
            )
            .child(when(
                || !config::mode_supported(&config::quality_target().build_mode),
                || {
                    text(|| {
                        nsh_core::t!(
                            "quality.mode_unsupported",
                            mode = config::quality_target().build_mode.as_str()
                        )
                    })
                    .test_id("quality.mode-unsupported")
                    .w_full()
                    .text_size(px(12.))
                    .text_color(|| theme().destructive)
                },
            ))
            .child(
                text(|| config::quality_target().launch.bundle_name)
                    .truncate()
                    .text_size(px(12.))
                    .text_color(|| theme().muted_foreground),
            )
            .into_element()
    })
}

fn home() -> impl IntoElement {
    let mut categories = row();
    for (category, key) in [
        (Category::Ux, "quality.ux"),
        (Category::Performance, "quality.performance"),
        (Category::Stability, "quality.stability"),
        (Category::Compliance, "quality.compliance"),
        (Category::Compatibility, "quality.compatibility"),
        (Category::Security, "quality.security"),
    ] {
        categories = categories.child(scope_chip(
            tr(key),
            move || state().with(|s| s.settings.categories.contains(&category)),
            move || {
                state().update(|s| {
                    if s.settings.categories.contains(&category) {
                        s.settings.categories.retain(|c| *c != category)
                    } else {
                        s.settings.categories.push(category)
                    }
                })
            },
        ));
    }
    column()
        .child(
            view()
                .w_full()
                .flex_col()
                .items_center()
                .py_3()
                .gap_2()
                .child(lucide_icon(Lucide::Activity, 44., || {
                    color(theme().muted_foreground)
                }))
                .child(
                    text(tr("quality.title"))
                        .text_size(px(20.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(|| theme().foreground),
                ),
        )
        .child(hint("quality.description"))
        .child(when(
            || state().with(|s| s.inspector_import.is_some()),
            || {
                let node = state()
                    .with(|s| s.inspector_import.clone())
                    .unwrap_or_default();
                let summary = if node.id.trim().is_empty() {
                    node.widget_type.clone()
                } else {
                    format!("{} #{}", node.widget_type, node.id)
                };
                row()
                    .w_full()
                    .p_2()
                    .rounded(px(4.))
                    .border_1()
                    .border_color(|| theme().border)
                    .bg(|| theme().card)
                    .test_id("quality.inspector-import")
                    .child(
                        text(nsh_core::t!(
                            "quality.inspector_import",
                            node = summary.as_str()
                        ))
                        .flex_1()
                        .min_w(px(0.))
                        .truncate()
                        .text_size(px(12.))
                        .text_color(|| theme().foreground),
                    )
                    .child(icon_button(
                        Lucide::X,
                        tr("quality.clear"),
                        || false,
                        || state().update(|s| s.inspector_import = None),
                    ))
            },
        ))
        .child(selectors())
        .child(heading("quality.categories"))
        .child(categories)
        .child(when(
            || state().with(|s| s.settings.categories.contains(&Category::Compliance)),
            || {
                row()
                    .child(secondary_button(tr("quality.hap"), pick_hap))
                    .child(when(
                        || state().with(|s| s.package.is_some()),
                        || {
                            row()
                                .child(
                                    text(|| {
                                        state().with(|s| {
                                            s.package
                                                .as_ref()
                                                .and_then(|p| p.file_name())
                                                .map(|n| n.to_string_lossy().into_owned())
                                                .unwrap_or_default()
                                        })
                                    })
                                    .truncate()
                                    .text_size(px(12.)),
                                )
                                .child(icon_button(
                                    Lucide::X,
                                    tr("quality.clear"),
                                    || false,
                                    || state().update(|s| s.package = None),
                                ))
                        },
                    ))
            },
        ))
        .child(
            when(
                || {
                    state().with(|s| {
                        !s.settings.categories.is_empty()
                            && s.settings.categories.iter().all(|c| {
                                matches!(
                                    c,
                                    Category::Compliance
                                        | Category::Security
                                        | Category::Compatibility
                                )
                            })
                    })
                },
                || {
                    primary_icon_button(Lucide::Scan, tr("quality.local"), || {
                        run(Some(QualityMode::Manual))
                    })
                },
            )
            .otherwise(|| {
                column().child(hint("quality.automatic_hint")).child(
                    row()
                        .justify_center()
                        .child(primary_icon_button(
                            Lucide::Scan,
                            tr("quality.auto"),
                            || run(Some(QualityMode::Automatic)),
                        ))
                        .child(secondary_icon_button(
                            Lucide::Activity,
                            tr("quality.manual"),
                            || run(Some(QualityMode::Manual)),
                        )),
                )
            }),
        )
        .child(
            row()
                .justify_center()
                .child(secondary_button(tr("quality.history"), load_history))
                .child(secondary_button(tr("quality.settings"), || {
                    go(Page::Settings)
                })),
        )
        .child(cloud::home())
        .child(graphics_button())
}

fn stage_key(stage: QualityStage) -> &'static str {
    match stage {
        QualityStage::InstallCheck => "quality.step_install",
        QualityStage::ScenarioRun => "quality.step_scenario",
        QualityStage::DataAggregation => "quality.step_aggregate",
    }
}

fn wizard() -> impl IntoElement {
    dynamic(|| {
        let active = state().with(|s| s.stage);
        let mut steps = column().w_full().gap_1().test_id("quality.wizard");
        for stage in QualityStage::ALL {
            let done = stage.index() < active.index();
            let current = stage == active;
            steps = steps.child(
                row()
                    .w_full()
                    .items_center()
                    .gap_2()
                    .child(
                        view()
                            .w(px(18.))
                            .h(px(18.))
                            .rounded_full()
                            .items_center()
                            .justify_center()
                            .bg(move || {
                                if done {
                                    crate::theme::success()
                                } else if current {
                                    theme().primary
                                } else {
                                    theme().muted
                                }
                            })
                            .child(lucide_icon(
                                if done { Lucide::Check } else { Lucide::Circle },
                                11.,
                                move || {
                                    color(if done || current {
                                        theme().primary_foreground
                                    } else {
                                        theme().muted_foreground
                                    })
                                },
                            )),
                    )
                    .child(
                        text(tr(stage_key(stage)))
                            .text_size(px(12.))
                            .font_weight(if current {
                                FontWeight::SEMIBOLD
                            } else {
                                FontWeight::NORMAL
                            })
                            .text_color(move || {
                                if current {
                                    theme().foreground
                                } else if done {
                                    crate::theme::success()
                                } else {
                                    theme().muted_foreground
                                }
                            }),
                    ),
            );
        }
        steps.into_element()
    })
}

pub(crate) fn body() -> impl IntoElement {
    let _poll = set_interval(std::time::Duration::from_millis(80), || {
        let next = state().with_untracked(|s| {
            s.progress
                .as_ref()
                .map(|p| QualityStage::from_index(p.load(Ordering::Acquire)))
        });
        if let Some(next) = next
            && state().with_untracked(|s| s.stage != next)
        {
            state().update(|s| s.stage = next);
        }
    });
    column()
        .child(when(
            || state().with(|s| s.error.is_some()),
            || {
                view()
                    .test_id("quality.error")
                    .child(super::error_banner(|| {
                        state().with(|s| s.error.clone().unwrap_or_default())
                    }))
            },
        ))
        .child(
            when(busy, || {
                let report_run = || state().with(|s| s.progress.is_some());
                column()
                    .child(when(report_run, || {
                        column().test_id("quality.progress").child(wizard()).child(
                            when(cancelling, || hint("quality.cancelling"))
                                .otherwise(|| hint("quality.collecting")),
                        )
                    }))
                    .child(when(
                        move || !report_run(),
                        || {
                            when(cancelling, || hint("quality.cancelling"))
                                .otherwise(|| hint("quality.collecting"))
                        },
                    ))
                    .child(
                        secondary_icon_button(Lucide::Square, tr("quality.stop"), cancel)
                            .disabled(cancelling),
                    )
            })
            .otherwise(|| {
                column()
                    .child(when(
                        || state().with(|s| !matches!(s.page, Page::Home | Page::Settings)),
                        || {
                            row().child(secondary_icon_button(
                                Lucide::ChevronLeft,
                                tr("quality.home"),
                                || go(Page::Home),
                            ))
                        },
                    ))
                    .child(when(|| state().with(|s| s.page == Page::Home), home))
                    .child(when(
                        || state().with(|s| s.page == Page::Settings),
                        settings::body,
                    ))
                    .child(when(
                        || state().with(|s| s.page == Page::Report),
                        results::report,
                    ))
                    .child(when(
                        || state().with(|s| s.page == Page::Graphics),
                        results::graphics,
                    ))
                    .child(when(
                        || state().with(|s| s.page == Page::History),
                        results::history,
                    ))
            }),
        )
        .child(when(cloud::dialog_open, cloud::dialog))
        .child(when(remote::dialog_open, remote::dialog))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::LanguageOption;
    use crate::services::{app_services, set_app_services};
    use nsh_engine::{EngineConfig, Points, Root, Size};
    use nsh_testing::Headless;
    use open_deveco_core::{
        AppServices, CloudTestConfirmation, CloudTestDevice, CloudTestPermissionIssue,
        CloudTestPreflight, CloudTestRequest, CloudTestState, CloudTestTask, CloudTestTaskStatus,
        CoreError, CoreResult, LogRecordLevel, ModuleInfo, ModuleKind, ModuleTargetInfo,
        OutlineSymbol, ProductInfo, ProjectInfo, ProjectService, ProjectTreeItem,
        RecentProjectRecord, ResourceEntry, RunConfiguration, RunConfigurations, TestEvent,
        TestRunReport, TestRunRequest, TestService, TestSuite, ToolchainSettings,
    };
    use std::path::Path;
    use std::sync::atomic::AtomicUsize;

    static QUALITY_TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    struct RestoreServices(AppServices);
    impl Drop for RestoreServices {
        fn drop(&mut self) {
            set_app_services(self.0.clone());
        }
    }

    struct QualityProject;

    impl ProjectService for QualityProject {
        fn name(&self) -> &'static str {
            "quality-test-project"
        }
        fn detect_project(&self, root: &Path) -> CoreResult<ProjectInfo> {
            Ok(ProjectInfo {
                arkui_x: None,
                name: "Demo".into(),
                root: root.to_path_buf(),
                bundle_name: Some("org.demo".into()),
                modules: Vec::new(),
                products: Vec::new(),
                build_modes: Vec::new(),
            })
        }
        fn list_recent_projects(&self) -> CoreResult<Vec<RecentProjectRecord>> {
            Ok(Vec::new())
        }
        fn save_recent_project(&self, _: &ProjectInfo) -> CoreResult<()> {
            Ok(())
        }
        fn list_project_files(&self, _: &Path) -> CoreResult<Vec<ProjectTreeItem>> {
            Ok(Vec::new())
        }
        fn read_project_file(&self, _: &Path) -> CoreResult<String> {
            Ok(String::new())
        }
        fn write_project_file(&self, _: &Path, _: &str) -> CoreResult<()> {
            Ok(())
        }
        fn rename_project_file(&self, _: &Path, _: &Path) -> CoreResult<()> {
            Ok(())
        }
        fn create_project_entry(&self, _: &Path, _: &Path, _: bool) -> CoreResult<()> {
            Ok(())
        }
        fn delete_project_entry(&self, _: &Path, _: &Path) -> CoreResult<()> {
            Ok(())
        }
        fn index_resources(&self, _: &Path) -> CoreResult<Vec<ResourceEntry>> {
            Ok(Vec::new())
        }
        fn extract_outline(&self, _: &Path, _: &str) -> CoreResult<Vec<OutlineSymbol>> {
            Ok(Vec::new())
        }
        fn load_toolchain_settings(&self) -> CoreResult<ToolchainSettings> {
            Ok(ToolchainSettings::default())
        }
        fn save_toolchain_settings(&self, _: &ToolchainSettings) -> CoreResult<()> {
            Ok(())
        }
        fn load_ui_locale(&self) -> CoreResult<Option<String>> {
            Ok(None)
        }
        fn save_ui_locale(&self, _: Option<&str>) -> CoreResult<()> {
            Ok(())
        }
        fn load_log_level(&self) -> CoreResult<Option<String>> {
            Ok(None)
        }
        fn save_log_level(&self, _: LogRecordLevel) -> CoreResult<()> {
            Ok(())
        }
        fn detect_toolchain_settings(&self) -> CoreResult<ToolchainSettings> {
            Ok(ToolchainSettings::default())
        }
        fn watch_workspace(&self, _: &Path) -> CoreResult<()> {
            Ok(())
        }
        fn take_workspace_changed(&self) -> bool {
            false
        }
        fn resolve_resource(&self, _: &Path, _: &str) -> CoreResult<Option<String>> {
            Ok(None)
        }
        fn save_run_configurations(&self, _: &Path, _: &RunConfigurations) -> CoreResult<()> {
            Ok(())
        }
    }

    fn install_project_services() -> RestoreServices {
        let old = app_services();
        set_app_services(AppServices {
            project: Arc::new(QualityProject),
            ..old.clone()
        });
        RestoreServices(old)
    }

    fn project_fixture(
        modes: &[&str],
        profile: RunConfiguration,
    ) -> (ProjectInfo, RunConfiguration) {
        let root = PathBuf::from("demo");
        let project = ProjectInfo {
            arkui_x: None,
            name: "Demo".into(),
            root: root.clone(),
            bundle_name: Some("org.demo".into()),
            modules: vec![ModuleInfo {
                name: "entry".into(),
                kind: ModuleKind::Entry,
                root: root.join("entry"),
                targets: vec![ModuleTargetInfo {
                    name: "default".into(),
                    apply_to_products: Vec::new(),
                }],
                abilities: vec!["EntryAbility".into()],
                device_types: Vec::new(),
            }],
            products: ["default", "pro"]
                .into_iter()
                .map(|name| ProductInfo {
                    name: name.into(),
                    bundle_name: Some(format!("org.demo.{name}")),
                    ..Default::default()
                })
                .collect(),
            build_modes: modes.iter().map(|mode| (*mode).to_owned()).collect(),
        };
        (project, profile)
    }

    fn entry_profile(product: &str, mode: BuildMode) -> RunConfiguration {
        RunConfiguration {
            name: "entry".into(),
            module_name: "entry".into(),
            product_name: product.into(),
            target_name: "default".into(),
            build_mode: mode,
            ..Default::default()
        }
    }

    #[component]
    fn QualityHarness() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(LanguageOption::ZhCn);
        scroll().w(px(440.)).h_full().child(body())
    }

    #[component]
    fn CaptureHarness() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(LanguageOption::ZhCn);
        state().update(|s| {
            s.page = Page::Graphics;
            s.frame = Some(Arc::new(GraphicsFrameCapture::default()));
            s.task = Some(Arc::default());
        });
        column()
            .child(secondary_button(tr("quality.clear"), || {
                state().update(|s| s.task = None)
            }))
            .child(secondary_button(tr("quality.history"), || {
                state().update(|s| {
                    s.reports.push(Arc::new(AppQualityReport {
                        pages: vec![open_deveco_core::UiInspectorSnapshot {
                            screen_width: 100,
                            screen_height: 100,
                            ..Default::default()
                        }],
                        violations: vec![open_deveco_core::UxViolation {
                            rule: Rule::Touch,
                            component: "Button".into(),
                            page: 0,
                            node: 0,
                            rect: Default::default(),
                            source: None,
                        }],
                        ..Default::default()
                    }));
                    s.violation = Some(0);
                    s.page = Page::Report;
                })
            }))
            .child(body())
    }

    #[test]
    fn cancelling_graphics_empty_steps_and_closing_a_screenshot() -> Result<(), String> {
        let mut app = Headless::start(EngineConfig {
            viewport: Size::new(Points(460.), Points(980.)),
            ..EngineConfig::new(Root::of::<CaptureHarness>())
        })
        .unwrap();
        app.wait_for("取消")?;
        app.press("取消")?;
        app.wait_for("正在取消采集…")?;
        app.press("清除")?;
        app.wait_for("将目标应用切到前台，捕获单帧后逐步查看绘制区域。")?;
        app.press("体检历史")?;
        app.wait_for("id:quality-close-finding")?;
        app.press("id:quality-close-finding")?;
        app.wait_for_gone(
            "id:quality-close-finding",
            std::time::Duration::from_secs(1),
        )?;
        app.wait_for("体检报告")?;
        Ok(())
    }

    #[test]
    fn quality_wizard_keeps_categories_and_handles_missing_devices() -> Result<(), String> {
        let mut app = Headless::start(EngineConfig {
            viewport: Size::new(Points(460.), Points(980.)),
            ..EngineConfig::new(Root::of::<QualityHarness>())
        })
        .expect("quality panel starts");
        app.wait_for("自动全面体检")?;
        app.press("自动全面体检")?;
        app.wait_for("请选择可运行的模块，设备体检还需选择在线设备。")?;
        for label in ["体验与无障碍", "性能", "稳定性"] {
            app.press(label)?;
        }
        app.wait_for("本地包体检")?;
        app.press("体检设置")?;
        app.wait_for("冷启动首帧（ms）")?;
        app.press_key("escape")?;
        app.wait_for_gone(
            "id:quality-close-settings",
            std::time::Duration::from_secs(1),
        )?;
        app.wait_for("本地包体检")?;
        app.press("体检设置")?;
        app.wait_for("冷启动首帧（ms）")?;
        app.press("id:quality-close-settings")?;
        app.wait_for("本地包体检")?;
        app.press("体检设置")?;
        app.wait_for("冷启动首帧（ms）")?;
        app.type_text("id:quality-setting-0", "99")?;
        app.press_key("enter")?;
        let invalid = "请检查取值范围。通过上限应为非负数，且不高于警告上限。";
        app.wait_for(invalid)?;
        app.press("恢复默认值")?;
        app.wait_for_gone(invalid, std::time::Duration::from_secs(1))?;
        app.type_text("id:quality-setting-4", "\n")?;
        app.wait_for("本地包体检")?;
        app.press("体检历史")?;
        app.wait_for("当前工程暂无报告。")?;
        app.press("返回 AppAnalyzer")?;
        app.press("图形分析器")?;
        app.wait_for("捕获单帧")?;
        Ok(())
    }

    #[component]
    fn ReportHarness() -> impl IntoElement {
        use open_deveco_core::{
            BenchmarkThreshold, QualityCheck, QualityOutcome, UiInspectorSnapshot, UiRect,
            UxViolation,
        };
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(LanguageOption::En);
        state().set(State::default());
        let snapshot = UiInspectorSnapshot {
            screen_width: 100,
            screen_height: 100,
            screenshot_png: Some(vec![1, 2, 3]),
            ..Default::default()
        };
        let violation = UxViolation {
            rule: Rule::Touch,
            page: 0,
            node: 0,
            component: "Button".into(),
            rect: UiRect {
                left: 0,
                top: 0,
                right: 24,
                bottom: 24,
            },
            source: None,
        };
        let report = AppQualityReport {
            recorded_ms: 1000,
            bundle: "org.demo".into(),
            product: "default".into(),
            build_mode: "debug".into(),
            score: Some(80),
            outcome: Some(QualityOutcome::Fail),
            checks: vec![
                QualityCheck {
                    category: Category::Ux,
                    threshold: BenchmarkThreshold {
                        rule: Rule::Touch,
                        pass_max: 0.,
                        warn_max: 0.,
                    },
                    value: Some(2.),
                    outcome: QualityOutcome::Fail,
                    source: None,
                },
                QualityCheck {
                    category: Category::Performance,
                    threshold: BenchmarkThreshold {
                        rule: Rule::ColdStartMs,
                        pass_max: 1500.,
                        warn_max: 2500.,
                    },
                    value: Some(1200.),
                    outcome: QualityOutcome::Pass,
                    source: None,
                },
                QualityCheck {
                    category: Category::Performance,
                    threshold: BenchmarkThreshold {
                        rule: Rule::JankPercent,
                        pass_max: 5.,
                        warn_max: 10.,
                    },
                    value: Some(7.),
                    outcome: QualityOutcome::Warning,
                    source: None,
                },
                QualityCheck {
                    category: Category::Security,
                    threshold: BenchmarkThreshold {
                        rule: Rule::UnprotectedAbilities,
                        pass_max: 0.,
                        warn_max: 0.,
                    },
                    value: Some(1.),
                    outcome: QualityOutcome::Fail,
                    source: None,
                },
            ],
            violations: vec![
                violation.clone(),
                UxViolation {
                    page: 1,
                    ..violation
                },
            ],
            pages: vec![snapshot.clone(), UiInspectorSnapshot { ..snapshot }],
            ..Default::default()
        };
        let baseline = AppQualityReport {
            recorded_ms: 500,
            bundle: "org.demo".into(),
            product: "default".into(),
            build_mode: "debug".into(),
            score: Some(60),
            outcome: Some(QualityOutcome::Warning),
            checks: vec![QualityCheck {
                category: Category::Performance,
                threshold: BenchmarkThreshold {
                    rule: Rule::ColdStartMs,
                    pass_max: 1500.,
                    warn_max: 2500.,
                },
                value: Some(2000.),
                outcome: QualityOutcome::Warning,
                source: None,
            }],
            ..Default::default()
        };
        state().update(|s| {
            s.reports.push(Arc::new(report));
            s.reports.push(Arc::new(baseline));
            s.selected = 0;
            s.baseline = Some(s.reports[1].clone());
            s.page = Page::Report;
        });
        view()
            .size_full()
            .w(px(440.))
            .h_full()
            .child(scroll().size_full().child(body()))
    }

    #[test]
    fn scorecard_dashboard_filters_and_drilldown_show_measured_vs_threshold() -> Result<(), String>
    {
        let mut config =
            nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<ReportHarness>());
        config.viewport = nsh_engine::Size::new(px(460.), px(1200.));
        let mut app = Headless::start(config).unwrap();
        app.wait_for("80 / 100")?;
        app.wait_for("id:quality.score-ring")?;
        app.wait_for("id:quality.category.performance")?;
        app.wait_for("id:quality.category.security")?;
        app.wait_for("id:quality.baseline-summary")?;
        app.wait_for("id:quality.check.0")?;

        // Failures-only filters pass and warning rows out.
        app.press("id:quality.filter.failures")?;
        app.wait_for_gone("id:quality.check.1", std::time::Duration::from_secs(1))?;
        app.wait_for("id:quality.check.0")?;
        app.wait_for("id:quality.check.3")?;
        app.press("id:quality.filter.failures")?;
        app.wait_for("id:quality.check.1")?;

        // Category cards filter the check list, and All restores it.
        app.press("id:quality.category.performance")?;
        app.wait_for_gone("id:quality.check.0", std::time::Duration::from_secs(1))?;
        app.wait_for("id:quality.check.1")?;
        app.wait_for("id:quality.check.2")?;
        app.press("id:quality.filter.all")?;
        app.wait_for("id:quality.check.0")?;

        // Selecting a failed check opens the detail drawer with threshold bars
        // and the related screenshot filmstrip.
        app.press("id:quality.check.0")?;
        app.wait_for("id:quality-rule-drawer")?;
        app.wait_for("Measured")?;
        app.wait_for("Pass ≤")?;
        app.wait_for("Warning ≤")?;
        app.wait_for("id:quality.threshold-bar")?;
        app.wait_for("id:quality-show-finding")?;
        app.wait_for("id:quality.filmstrip.0")?;
        app.wait_for("id:quality.filmstrip.1")?;
        app.wait_for("1/2 · Button #1 · Touch area < 48 vp")?;
        app.press("id:quality.filmstrip.1")?;
        app.wait_for("2/2 · Button #1 · Touch area < 48 vp")?;
        app.press("id:quality-close-check")?;
        app.wait_for_gone("id:quality-rule-drawer", std::time::Duration::from_secs(1))?;

        // A non-UX check still shows its thresholds and baseline reading.
        app.press("id:quality.check.1")?;
        app.wait_for("id:quality-rule-drawer")?;
        app.wait_for("1200")?;
        app.wait_for("1500")?;
        app.wait_for("2500")?;
        Ok(())
    }

    #[component]
    fn WizardHarness() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(LanguageOption::En);
        state().set(State::default());
        state().update(|s| {
            s.task = Some(Arc::new(AtomicBool::new(false)));
            s.progress = Some(Arc::new(AtomicU8::new(1)));
            s.stage = QualityStage::ScenarioRun;
        });
        view()
            .size_full()
            .w(px(440.))
            .h_full()
            .child(scroll().size_full().child(body()))
    }

    #[test]
    fn app_analyzer_wizard_lists_each_detection_stage() -> Result<(), String> {
        let mut config =
            nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<WizardHarness>());
        config.viewport = nsh_engine::Size::new(px(460.), px(520.));
        let mut app = Headless::start(config).unwrap();
        app.wait_for("id:quality.wizard")?;
        app.wait_for("Install & target check")?;
        app.wait_for("Scenario run")?;
        app.wait_for("Data aggregation")?;
        app.wait_for("Collecting evidence from the selected app…")?;
        Ok(())
    }

    #[component]
    fn InspectorImportHarness() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(LanguageOption::En);
        state().set(State::default());
        view()
            .size_full()
            .flex_col()
            .child(
                button()
                    .test_id("run-inspector-ux")
                    .on_press(|| {
                        run_ux_detect_from_inspector(UiInspectorNode {
                            id: "list_1".into(),
                            widget_type: "List".into(),
                            ..Default::default()
                        })
                    })
                    .child(text("Run inspector UX")),
            )
            .child(body())
    }

    #[component]
    fn PerformanceActionsHarness() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(LanguageOption::En);
        state().set(State::default());
        state().update(|s| {
            s.reports.push(Arc::new(AppQualityReport {
                pages: vec![open_deveco_core::UiInspectorSnapshot {
                    screen_width: 100,
                    screen_height: 100,
                    ..Default::default()
                }],
                checks: vec![open_deveco_core::QualityCheck {
                    category: Category::Performance,
                    threshold: open_deveco_core::BenchmarkThreshold {
                        rule: Rule::JankPercent,
                        pass_max: 5.,
                        warn_max: 10.,
                    },
                    value: Some(18.),
                    outcome: open_deveco_core::QualityOutcome::Fail,
                    source: Some(open_deveco_core::QualitySource {
                        path: "entry/src/main/ets/pages/Index.ets".into(),
                        line: 12,
                        column: 3,
                    }),
                }],
                violations: vec![open_deveco_core::UxViolation {
                    rule: Rule::JankPercent,
                    component: "List".into(),
                    page: 0,
                    node: 0,
                    rect: Default::default(),
                    source: Some(open_deveco_core::QualitySource {
                        path: "entry/src/main/ets/pages/Index.ets".into(),
                        line: 12,
                        column: 3,
                    }),
                }],
                ..Default::default()
            }));
            s.violation = Some(0);
            s.page = Page::Report;
        });
        view()
            .size_full()
            .flex_col()
            .child(text(|| {
                format!("profiler-visible {}", store::BottomTab::Profiler.visible())
            }))
            .child(body())
    }

    #[test]
    fn app_analyzer_performance_findings_offer_ai_fix_and_profiler() -> Result<(), String> {
        let mut app = Headless::start(EngineConfig {
            viewport: Size::new(Points(920.), Points(1100.)),
            ..EngineConfig::new(Root::of::<PerformanceActionsHarness>())
        })
        .unwrap();
        app.wait_for("id:quality-ai-fix")?;
        app.wait_for("id:quality-open-profiler")?;
        app.wait_for("id:quality-check-ai-fix-0")?;
        app.wait_for("id:quality-check-profiler-0")?;
        app.press("id:quality-open-profiler")?;
        app.wait_for("profiler-visible true")?;
        app.press("id:quality-check-profiler-0")?;
        Ok(())
    }

    #[test]
    fn inspector_node_opens_ux_detect_in_app_analyzer() -> Result<(), String> {
        let mut app = Headless::start(EngineConfig {
            viewport: Size::new(Points(460.), Points(980.)),
            ..EngineConfig::new(Root::of::<InspectorImportHarness>())
        })
        .unwrap();
        app.wait_for("id:run-inspector-ux")?;
        app.press("id:run-inspector-ux")?;
        app.wait_for("ArkUI Inspector node: List #list_1")?;
        app.wait_for("id:quality.inspector-import")?;
        Ok(())
    }

    #[component]
    fn SelectorHarness() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(LanguageOption::En);
        state().set(State::default());
        let (project, profile) = project_fixture(
            &["debug", "release", "staging"],
            entry_profile("default", BuildMode::Debug),
        );
        config::seed_quality_fixture(project, profile);
        view()
            .size_full()
            .w(px(440.))
            .flex_col()
            .child(selectors())
            .child(
                text_field()
                    .auto_focus(true)
                    .test_id("quality.focus-anchor"),
            )
            .child(
                text(|| {
                    let request = config::quality_target();
                    format!(
                        "request {} -> {} / {} @ {}",
                        request.product,
                        request.launch.bundle_name,
                        request.launch.module_name.unwrap_or_default(),
                        request.build_mode
                    )
                })
                .test_id("quality.request"),
            )
            .child(
                button()
                    .test_id("quality.invalid-variant")
                    .on_press(|| config::switch_variant("missing", "default"))
                    .child(text("invalid variant")),
            )
    }

    #[test]
    fn custom_modes_and_products_follow_project_selection_and_keyboard() -> Result<(), String> {
        let _lock = QUALITY_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _restore = install_project_services();
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<SelectorHarness>());
        config.environment.os = nsh_core::platform::Os::MacOs;
        config.environment.idiom = nsh_core::platform::Idiom::Desktop;
        config.viewport = Size::new(px(460.), px(760.));
        let mut app = Headless::start(config).unwrap();
        app.wait_for("Build Mode · debug")?;
        app.wait_for("request default -> org.demo.default / entry @ debug")?;
        app.type_text("id:quality.focus-anchor", "x")?;

        // Shift+Tab reaches the last selector, Build Mode. Return opens the
        // project mode list and Escape closes it without changing the request.
        app.press_key("shift+tab")?;
        app.press_key("return")?;
        app.wait_for("release")?;
        app.wait_for("staging")?;
        app.press_key("escape")?;
        app.wait_for_gone("staging", std::time::Duration::from_secs(1))?;
        app.wait_for("request default -> org.demo.default / entry @ debug")?;

        // Focus returns to the trigger; select the custom staging mode.
        app.press_key("return")?;
        app.wait_for("staging")?;
        app.press_key("down")?;
        app.press_key("down")?;
        app.press_key("enter")?;
        app.wait_for("Build Mode · staging")?;
        app.wait_for("request default -> org.demo.default / entry @ staging")?;

        // Product selection updates the displayed product and the request bundle.
        app.press("Product · default")?;
        app.wait_for("pro / default")?;
        app.press("pro / default")?;
        app.wait_for("Product · pro")?;
        app.wait_for("request pro -> org.demo.pro / entry @ staging")?;

        // Unknown product/target pairs are rejected without rewriting the request.
        app.press("id:quality.invalid-variant")?;
        app.wait_for("request pro -> org.demo.pro / entry @ staging")?;
        Ok(())
    }

    #[component]
    fn UnknownModeHarness() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(LanguageOption::En);
        state().set(State {
            settings: QualitySettings {
                categories: vec![Category::Compliance],
                ..Default::default()
            },
            ..Default::default()
        });
        let (project, profile) = project_fixture(
            &["staging"],
            entry_profile("default", BuildMode::Custom("preview".into())),
        );
        config::seed_quality_fixture(project, profile);
        view()
            .size_full()
            .w(px(440.))
            .h_full()
            .child(scroll().size_full().child(body()))
    }

    #[test]
    fn unknown_mode_is_reported_without_rewriting_to_debug() -> Result<(), String> {
        let _lock = QUALITY_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _restore = install_project_services();
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<UnknownModeHarness>());
        config.viewport = Size::new(px(460.), px(980.));
        let mut app = Headless::start(config).unwrap();
        app.wait_for("Build Mode · preview")?;
        app.wait_for("id:quality.mode-unsupported")?;
        assert!(
            app.screen().texts().iter().any(
                |text| text.contains("preview") && text.contains("not defined in this project")
            )
        );

        // The menu lists only the project's modes, never the old hardcoded pair.
        app.press("Build Mode · preview")?;
        app.wait_for("staging")?;
        assert!(
            !app.screen()
                .texts()
                .iter()
                .any(|text| text.trim() == "debug")
        );
        assert!(
            !app.screen()
                .texts()
                .iter()
                .any(|text| text.trim() == "release")
        );
        app.press_key("escape")?;
        app.wait_for_gone("staging", std::time::Duration::from_secs(1))?;

        // Starting analysis rejects the unknown mode explicitly; it never
        // falls back to Debug in the displayed value or the request.
        app.press("Check package locally")?;
        app.wait_for("id:quality.error")?;
        assert!(
            app.screen().texts().iter().any(
                |text| text.contains("preview") && text.contains("not defined in this project")
            )
        );
        app.wait_for("Build Mode · preview")?;
        Ok(())
    }

    struct CloudMock {
        access: std::sync::Mutex<Option<CloudTestState>>,
        sign_in_access: std::sync::Mutex<Option<CloudTestState>>,
        task: std::sync::Mutex<Option<CloudTestTask>>,
        remote: std::sync::Mutex<Option<CloudTestState>>,
        remote_sign_in: std::sync::Mutex<Option<CloudTestState>>,
        preflight_calls: AtomicUsize,
        start_calls: AtomicUsize,
        status_calls: AtomicUsize,
        sign_in_calls: AtomicUsize,
        remote_calls: AtomicUsize,
        remote_sign_in_calls: AtomicUsize,
    }

    impl CloudMock {
        fn new(access: Option<CloudTestState>) -> Self {
            Self {
                access: std::sync::Mutex::new(access),
                sign_in_access: std::sync::Mutex::new(None),
                task: std::sync::Mutex::new(None),
                remote: std::sync::Mutex::new(None),
                remote_sign_in: std::sync::Mutex::new(None),
                preflight_calls: AtomicUsize::new(0),
                start_calls: AtomicUsize::new(0),
                status_calls: AtomicUsize::new(0),
                sign_in_calls: AtomicUsize::new(0),
                remote_calls: AtomicUsize::new(0),
                remote_sign_in_calls: AtomicUsize::new(0),
            }
        }

        fn set_remote(&self, state: Option<CloudTestState>) {
            *self.remote.lock().unwrap_or_else(|e| e.into_inner()) = state;
        }

        fn ready_remote() -> CloudTestState {
            CloudTestState::Ready {
                account: "Dev".into(),
                app: open_deveco_core::cloud::App {
                    id: "app-1".into(),
                    name: "Demo".into(),
                    bundle: "org.demo".into(),
                },
                devices: vec![
                    CloudTestDevice {
                        id: "phone-1".into(),
                        name: "Remote Mate".into(),
                        api: Some(23),
                        device_type: "phone".into(),
                    },
                    CloudTestDevice {
                        id: "tablet-2".into(),
                        name: "Remote Pad".into(),
                        api: Some(24),
                        device_type: "tablet".into(),
                    },
                ],
            }
        }

        fn cloud_device() -> CloudTestDevice {
            CloudTestDevice {
                id: "cloud-1".into(),
                name: "Cloud Mate".into(),
                api: Some(23),
                device_type: "phone".into(),
            }
        }

        fn ready() -> CloudTestState {
            CloudTestState::Ready {
                account: "Dev".into(),
                app: open_deveco_core::cloud::App {
                    id: "app-1".into(),
                    name: "Demo".into(),
                    bundle: "org.demo".into(),
                },
                devices: vec![Self::cloud_device()],
            }
        }
    }

    impl TestService for CloudMock {
        fn name(&self) -> &'static str {
            "cloud-mock"
        }
        fn discover(&self, _: &ProjectInfo) -> CoreResult<Vec<TestSuite>> {
            Ok(Vec::new())
        }
        fn run(
            &self,
            _: &TestRunRequest,
            _: &AtomicBool,
            _: &mut dyn FnMut(TestEvent),
        ) -> CoreResult<TestRunReport> {
            unreachable!()
        }
        fn cloud_test_preflight(
            &self,
            project: &ProjectInfo,
            request: &CloudTestRequest,
            _: &AtomicBool,
        ) -> CoreResult<CloudTestPreflight> {
            self.preflight_calls.fetch_add(1, Ordering::SeqCst);
            let access = self
                .access
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .clone();
            CloudTestPreflight::evaluate(project, request, access)
        }
        fn cloud_test_sign_in(&self, _: &AtomicBool) -> CoreResult<String> {
            self.sign_in_calls.fetch_add(1, Ordering::SeqCst);
            let next = self
                .sign_in_access
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .clone();
            if next.is_some() {
                *self.access.lock().unwrap_or_else(|e| e.into_inner()) = next;
            }
            Ok("Dev".into())
        }
        fn cloud_test_start(
            &self,
            project: &ProjectInfo,
            request: &CloudTestRequest,
            confirmation: &CloudTestConfirmation,
            _: &AtomicBool,
        ) -> CoreResult<CloudTestTask> {
            self.start_calls.fetch_add(1, Ordering::SeqCst);
            let access = self
                .access
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .clone();
            let preflight = CloudTestPreflight::evaluate(project, request, access)?;
            let CloudTestState::Ready { app, devices, .. } = preflight.state else {
                return Err(CoreError::InvalidInput("Cloud testing is not ready".into()));
            };
            if !confirmation.authorizes(request, &preflight.scope) {
                return Err(CoreError::InvalidInput(
                    "Cloud testing confirmation does not match".into(),
                ));
            }
            let task = CloudTestTask {
                id: "cloud-1".into(),
                app_id: app.id,
                app_name: app.name,
                bundle: preflight.scope.bundle,
                product: preflight.scope.product,
                module: preflight.scope.module,
                build_mode: preflight.scope.build_mode,
                package: preflight.scope.package.into(),
                categories: preflight.scope.categories,
                devices,
                status: CloudTestTaskStatus::Queued,
                message: String::new(),
            };
            *self.task.lock().unwrap_or_else(|e| e.into_inner()) = Some(task.clone());
            Ok(task)
        }
        fn cloud_test_status(
            &self,
            _: &ProjectInfo,
            task: &CloudTestTask,
            _: &AtomicBool,
        ) -> CoreResult<CloudTestTask> {
            self.status_calls.fetch_add(1, Ordering::SeqCst);
            let mut next = self
                .task
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .clone()
                .unwrap_or_else(|| task.clone());
            next.status = CloudTestTaskStatus::Running;
            next.message = "Cloud task running".into();
            *self.task.lock().unwrap_or_else(|e| e.into_inner()) = Some(next.clone());
            Ok(next)
        }
        fn remote_real_device_state(
            &self,
            _bundle: &str,
            _: &AtomicBool,
        ) -> CoreResult<CloudTestState> {
            self.remote_calls.fetch_add(1, Ordering::SeqCst);
            Ok(self
                .remote
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .clone()
                .unwrap_or(CloudTestState::Unavailable(
                    open_deveco_core::CloudTestUnavailableReason::NotConfigured,
                )))
        }
        fn remote_real_device_sign_in(&self, _: &AtomicBool) -> CoreResult<String> {
            self.remote_sign_in_calls.fetch_add(1, Ordering::SeqCst);
            let next = self
                .remote_sign_in
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .clone();
            if next.is_some() {
                self.set_remote(next);
            }
            Ok("Dev".into())
        }
    }

    fn install_cloud_services(mock: Arc<CloudMock>) -> RestoreServices {
        let old = app_services();
        let tests: Arc<dyn TestService> = mock;
        set_app_services(AppServices {
            tests,
            ..old.clone()
        });
        RestoreServices(old)
    }

    fn cloud_project() -> (ProjectInfo, RunConfiguration) {
        let (mut project, profile) = project_fixture(
            &["debug", "release"],
            entry_profile("default", BuildMode::Debug),
        );
        project.modules[0].device_types = vec!["phone".into()];
        for product in &mut project.products {
            if product.name == "default" {
                product.bundle_name = Some("org.demo".into());
            }
            product.compatible_sdk_version = Some("6.1.0(23)".into());
        }
        (project, profile)
    }

    #[component]
    fn CloudHarness() -> impl IntoElement {
        crate::projects::test_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(LanguageOption::En);
        crate::plugins::initialize();
        let (project, profile) = cloud_project();
        config::seed_quality_fixture(project, profile);
        view()
            .size_full()
            .w(px(460.))
            .h_full()
            .flex_col()
            .child(
                text_field()
                    .auto_focus(true)
                    .test_id("quality.focus-anchor"),
            )
            .child(
                scroll()
                    .flex_1()
                    .min_h(px(0.))
                    .child(view().w_full().p_3().flex_col().child(super::cloud::home())),
            )
            .child(when(super::cloud::dialog_open, super::cloud::dialog))
    }

    #[test]
    fn cloud_test_requires_confirmation_and_cancel_returns_focus() -> Result<(), String> {
        let _lock = QUALITY_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let mock = Arc::new(CloudMock::new(Some(CloudMock::ready())));
        let _restore = install_cloud_services(mock.clone());
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<CloudHarness>());
        config.viewport = Size::new(px(460.), px(760.));
        let mut app = Headless::start(config).unwrap();
        app.wait_for("id:quality.cloud-open")?;
        app.press("id:quality.cloud-open")?;
        app.wait_for("id:quality.cloud-dialog")?;
        app.wait_for("id:quality.cloud-confirm")?;
        assert_eq!(mock.start_calls.load(Ordering::SeqCst), 0);

        // Escape cancels the confirmation and returns focus to the opener.
        app.press_key("escape")?;
        app.wait_for_gone("id:quality.cloud-dialog", std::time::Duration::from_secs(1))?;
        app.press_key("return")?;
        app.wait_for("id:quality.cloud-dialog")?;
        app.wait_for("id:quality.cloud-confirm")?;

        // The Cancel button also closes without building or uploading.
        app.press("id:quality.cloud-cancel")?;
        app.wait_for_gone("id:quality.cloud-dialog", std::time::Duration::from_secs(1))?;
        app.press_key("return")?;
        app.wait_for("id:quality.cloud-dialog")?;
        app.wait_for("id:quality.cloud-confirm")?;
        assert_eq!(mock.start_calls.load(Ordering::SeqCst), 0);

        // Only explicit confirmation starts the build and cloud task.
        app.press("id:quality.cloud-confirm")?;
        app.wait_for("id:quality.cloud-task")?;
        app.wait_for("cloud-1")?;
        assert_eq!(mock.start_calls.load(Ordering::SeqCst), 1);
        app.press("id:quality.cloud-refresh")?;
        app.wait_for("Running")?;
        assert_eq!(mock.status_calls.load(Ordering::SeqCst), 1);
        app.press("id:quality.cloud-close-task")?;
        app.wait_for_gone("id:quality.cloud-dialog", std::time::Duration::from_secs(1))?;
        app.wait_for("id:quality.cloud-latest")?;
        app.press("id:quality.cloud-view-status")?;
        app.wait_for("id:quality.cloud-task")?;
        Ok(())
    }

    #[test]
    fn cloud_test_unconfigured_guides_setup_without_starting() -> Result<(), String> {
        let _lock = QUALITY_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let mock = Arc::new(CloudMock::new(None));
        let _restore = install_cloud_services(mock.clone());
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<CloudHarness>());
        config.viewport = Size::new(px(460.), px(760.));
        let mut app = Headless::start(config).unwrap();
        app.wait_for("id:quality.cloud-open")?;
        app.press("id:quality.cloud-open")?;
        app.wait_for("Not configured")?;
        app.wait_for("Configure AGC adapter…")?;
        app.wait_for("id:quality.cloud-configure")?;
        assert_eq!(app.screen().count("id:quality.cloud-confirm")?, 0);
        assert_eq!(mock.start_calls.load(Ordering::SeqCst), 0);
        app.press("id:quality.cloud-cancel")?;
        app.wait_for_gone("id:quality.cloud-dialog", std::time::Duration::from_secs(1))?;
        Ok(())
    }

    #[test]
    fn cloud_test_signed_out_signs_in_before_ready_confirmation() -> Result<(), String> {
        let _lock = QUALITY_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let mock = Arc::new(CloudMock::new(Some(CloudTestState::SignedOut)));
        *mock.sign_in_access.lock().unwrap() = Some(CloudMock::ready());
        let _restore = install_cloud_services(mock.clone());
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<CloudHarness>());
        config.viewport = Size::new(px(460.), px(760.));
        let mut app = Headless::start(config).unwrap();
        app.wait_for("id:quality.cloud-open")?;
        app.press("id:quality.cloud-open")?;
        app.wait_for("Sign in required")?;
        app.wait_for("id:quality.cloud-sign-in")?;
        assert_eq!(app.screen().count("id:quality.cloud-confirm")?, 0);
        app.press("id:quality.cloud-sign-in")?;
        app.wait_for("Signed in as Dev")?;
        app.wait_for("id:quality.cloud-confirm")?;
        assert_eq!(mock.sign_in_calls.load(Ordering::SeqCst), 1);
        assert_eq!(mock.start_calls.load(Ordering::SeqCst), 0);
        app.press("id:quality.cloud-cancel")?;
        app.wait_for_gone("id:quality.cloud-dialog", std::time::Duration::from_secs(1))?;
        Ok(())
    }

    #[test]
    fn cloud_test_permission_denied_explains_and_never_starts() -> Result<(), String> {
        let _lock = QUALITY_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let denied = CloudTestState::PermissionDenied(CloudTestPermissionIssue::AppNotRegistered {
            bundle: "org.demo".into(),
        });
        let mock = Arc::new(CloudMock::new(Some(denied)));
        let _restore = install_cloud_services(mock.clone());
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<CloudHarness>());
        config.viewport = Size::new(px(460.), px(760.));
        let mut app = Headless::start(config).unwrap();
        app.wait_for("id:quality.cloud-open")?;
        app.press("id:quality.cloud-open")?;
        app.wait_for("Permission required")?;
        app.wait_for(
            "No application with bundle org.demo exists in AGC. Create it in AppGallery Connect first.",
        )?;
        assert_eq!(app.screen().count("id:quality.cloud-confirm")?, 0);
        assert_eq!(mock.start_calls.load(Ordering::SeqCst), 0);
        app.press("id:quality.cloud-refresh-state")?;
        app.wait_for("Permission required")?;
        app.press_key("escape")?;
        app.wait_for_gone("id:quality.cloud-dialog", std::time::Duration::from_secs(1))?;
        Ok(())
    }
    #[component]
    fn RemoteHarness() -> impl IntoElement {
        crate::projects::test_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(LanguageOption::En);
        crate::plugins::initialize();
        let (project, profile) = cloud_project();
        config::seed_quality_fixture(project, profile);
        view()
            .size_full()
            .w(px(460.))
            .h_full()
            .flex_col()
            .child(
                text_field()
                    .auto_focus(true)
                    .test_id("quality.focus-anchor"),
            )
            .child(
                scroll().flex_1().min_h(px(0.)).child(
                    view()
                        .w_full()
                        .p_3()
                        .flex_col()
                        .gap_2()
                        .child(super::remote::selector())
                        .child(
                            secondary_button(tr("quality.auto"), || {
                                run(Some(QualityMode::Automatic))
                            })
                            .test_id("quality.remote-run"),
                        )
                        .child(
                            text(|| state().with(|s| s.error.clone().unwrap_or_default()))
                                .test_id("quality.remote-error-text"),
                        ),
                ),
            )
            .child(
                text(|| {
                    format!(
                        "toolbar target {}",
                        store::selected_device_id().unwrap_or_default()
                    )
                })
                .test_id("quality.toolbar-target"),
            )
            .child(
                button()
                    .test_id("quality.seed-local")
                    .on_press(|| store::select_device("local-phone".into()))
                    .child(text(tr("quality.local"))),
            )
            .child(when(super::remote::dialog_open, super::remote::dialog))
    }

    #[test]
    fn remote_real_device_picker_distinguishes_states_and_preserves_toolbar_target()
    -> Result<(), String> {
        let _lock = QUALITY_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let mock = Arc::new(CloudMock::new(None));
        mock.set_remote(Some(CloudTestState::Unavailable(
            open_deveco_core::CloudTestUnavailableReason::NotConfigured,
        )));
        let _restore = install_cloud_services(mock.clone());
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<RemoteHarness>());
        config.viewport = Size::new(px(460.), px(760.));
        let mut app = Headless::start(config).unwrap();

        // The local run target exists before the remote picker is touched.
        app.wait_for("id:quality.seed-local")?;
        app.press("id:quality.seed-local")?;
        app.wait_for("toolbar target local-phone")?;

        // Open from the remote entry; later Escape/Return verifies the opener
        // regains keyboard focus.
        app.press("id:quality.remote-open")?;
        app.wait_for("id:quality.remote-dialog")?;
        app.wait_for("Not configured")?;
        app.wait_for("Configure provider…")?;
        app.wait_for("id:quality.remote-configure")?;
        assert_eq!(app.screen().count("id:quality.remote-list")?, 0);
        assert_eq!(mock.remote_calls.load(Ordering::SeqCst), 1);

        // Escape closes and returns focus to the entry; Return opens it again.
        app.press_key("escape")?;
        app.wait_for_gone(
            "id:quality.remote-dialog",
            std::time::Duration::from_secs(1),
        )?;
        app.wait_for("Remote Real Device · Not configured")?;
        app.press_key("return")?;
        app.wait_for("id:quality.remote-dialog")?;
        app.wait_for("id:quality.remote-cancel")?;
        app.press("id:quality.remote-cancel")?;
        app.wait_for_gone(
            "id:quality.remote-dialog",
            std::time::Duration::from_secs(1),
        )?;
        app.wait_for("toolbar target local-phone")?;

        // Sign-in state explains the requirement, then exposes only actual
        // devices returned by the provider.
        mock.set_remote(Some(CloudTestState::SignedOut));
        *mock
            .remote_sign_in
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = Some(CloudMock::ready_remote());
        app.press("id:quality.remote-open")?;
        app.wait_for("Sign in required")?;
        app.wait_for("id:quality.remote-sign-in")?;
        app.press("id:quality.remote-sign-in")?;
        app.wait_for("Connected as Dev")?;
        app.wait_for("id:quality.remote-list")?;
        app.wait_for("Remote Mate (phone-1) · phone · API 23")?;
        app.wait_for("Remote Pad (tablet-2) · tablet · API 24")?;
        assert_eq!(mock.remote_sign_in_calls.load(Ordering::SeqCst), 1);
        app.wait_for("toolbar target local-phone")?;

        // Filtering narrows the provider list without fabricating entries.
        app.type_text("id:quality.remote-filter", "tablet")?;
        app.wait_for("Remote Pad (tablet-2) · tablet · API 24")?;
        app.wait_for_gone(
            "Remote Mate (phone-1) · phone · API 23",
            std::time::Duration::from_secs(1),
        )?;

        // Selecting a remote device closes the picker and leaves the toolbar target.
        app.press("id:quality.remote-device-tablet-2")?;
        app.wait_for_gone(
            "id:quality.remote-dialog",
            std::time::Duration::from_secs(1),
        )?;
        app.wait_for("Remote: Remote Pad (tablet-2) · tablet · API 24")?;
        app.wait_for("toolbar target local-phone")?;
        app.wait_for("id:quality.remote-clear")?;
        app.wait_for(
            "Remote real device selected. The run toolbar device stays unchanged; local checks still require a local device.",
        )?;
        // Local checks must not silently run on the toolbar device while a
        // remote device is selected.
        app.press("id:quality.remote-run")?;
        app.wait_for(
            "A remote real device is selected. Switch to a local device or use Cloud Testing.",
        )?;

        // A filter with no matches explains the empty result, and closing with
        // Escape keeps both the selected remote device and toolbar target.
        app.press("id:quality.remote-open")?;
        app.wait_for("id:quality.remote-filter")?;
        app.type_text("id:quality.remote-filter", "-zzz")?;
        app.wait_for("No remote devices match “tablet-zzz”.")?;
        app.press_key("escape")?;
        app.wait_for_gone(
            "id:quality.remote-dialog",
            std::time::Duration::from_secs(1),
        )?;
        app.wait_for("Remote: Remote Pad (tablet-2) · tablet · API 24")?;
        app.wait_for("toolbar target local-phone")?;

        // Clearing the remote selection also keeps the toolbar target intact.
        app.press("id:quality.remote-clear")?;
        app.wait_for("Remote Real Device · 2 available")?;
        app.wait_for("toolbar target local-phone")?;
        Ok(())
    }

    #[test]
    fn remote_real_device_picker_shows_no_fake_targets_for_empty_and_denied_states()
    -> Result<(), String> {
        let _lock = QUALITY_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let mock = Arc::new(CloudMock::new(None));
        let empty = CloudTestState::Ready {
            account: "Dev".into(),
            app: open_deveco_core::cloud::App {
                id: "app-1".into(),
                name: "Demo".into(),
                bundle: "org.demo".into(),
            },
            devices: Vec::new(),
        };
        mock.set_remote(Some(empty));
        let _restore = install_cloud_services(mock.clone());
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<RemoteHarness>());
        config.viewport = Size::new(px(460.), px(760.));
        let mut app = Headless::start(config).unwrap();

        app.wait_for("id:quality.remote-open")?;
        app.press("id:quality.remote-open")?;
        app.wait_for("Connected as Dev")?;
        app.wait_for("No remote real devices are available.")?;
        assert_eq!(app.screen().count("id:quality.remote-list")?, 0);
        assert_eq!(app.screen().count("id:quality.remote-device-phone-1")?, 0);
        app.press("id:quality.remote-cancel")?;
        app.wait_for_gone(
            "id:quality.remote-dialog",
            std::time::Duration::from_secs(1),
        )?;
        app.wait_for("Remote Real Device · No devices")?;

        // Permission failures explain the cause and offer recovery actions.
        mock.set_remote(Some(CloudTestState::PermissionDenied(
            open_deveco_core::CloudTestPermissionIssue::AppNotRegistered {
                bundle: "org.demo".into(),
            },
        )));
        app.press("id:quality.remote-open")?;
        app.wait_for("Permission required")?;
        app.wait_for(
            "No application with bundle org.demo exists in AppGallery Connect. Create it first.",
        )?;
        app.wait_for("id:quality.remote-open-clouddev")?;
        let before = mock.remote_calls.load(Ordering::SeqCst);
        app.press("id:quality.remote-dialog-refresh")?;
        app.wait_for("Permission required")?;
        assert_eq!(mock.remote_calls.load(Ordering::SeqCst), before + 1);
        app.press("id:quality.remote-close")?;
        app.wait_for_gone(
            "id:quality.remote-dialog",
            std::time::Duration::from_secs(1),
        )?;

        // An unsupported provider is distinguished from an unconfigured one.
        mock.set_remote(Some(CloudTestState::Unavailable(
            open_deveco_core::CloudTestUnavailableReason::AdapterUnsupported,
        )));
        app.press("id:quality.remote-open")?;
        app.wait_for("The configured provider does not support remote real devices.")?;
        app.wait_for("id:quality.remote-configure")?;
        app.press_key("escape")?;
        app.wait_for_gone(
            "id:quality.remote-dialog",
            std::time::Duration::from_secs(1),
        )?;
        Ok(())
    }
}
