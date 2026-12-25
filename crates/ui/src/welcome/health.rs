use crate::{
    controls::{lucide_icon, scope_chip, secondary_button, spinner_icon},
    i18n::tr,
    icons::Lucide,
    services::app_services,
    store,
};
use nsh_base::{button, theme};
use nsh_core::{LineHeight, file_dialog::SaveDialog, prelude::*};
use open_deveco_core::{
    CheckGroup as Group, EnvironmentCheck as Check, EnvironmentReport as Report,
    HealthAction as Action, HealthStatus as Status,
};
use std::path::PathBuf;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

#[derive(Default, Clone)]
struct State {
    running: Option<Arc<AtomicBool>>,
    report: Option<Arc<Report>>,
    selected: Option<usize>,
    message: Option<Result<PathBuf, String>>,
    exporting: bool,
}
fn state() -> Signal<State> {
    crate::projects::local::<State>()
}
fn busy() -> bool {
    state().with(|s| s.running.is_some())
}
fn cancel() {
    state().update(|s| {
        if let Some(flag) = s.running.take() {
            flag.store(true, Ordering::Relaxed);
        }
    })
}
fn scan() {
    if state().with_untracked(|s| s.exporting) {
        return;
    }
    if busy() {
        cancel();
        return;
    }
    let _ = store::recent_templates();
    let project = app_services().project;
    let sdk = app_services().sdk;
    let settings = store::current_toolchain();
    let registry = store::ohpm_use_custom_host().then(store::ohpm_custom_host);
    let token = Arc::new(AtomicBool::new(false));
    let task = token.clone();
    state().update(|s| {
        s.running = Some(token.clone());
        s.selected = None;
        s.message = None;
    });
    crate::plugins::background_task(
        move |_| {
            let proxy = sdk
                .load_sdk_manager_config()
                .map_err(|e| e.to_string())?
                .proxy_url;
            project
                .diagnose_environment(&settings, registry.as_deref(), proxy.as_deref(), &task)
                .map_err(|e| e.to_string())
        },
        move |result| {
            if token.load(Ordering::Relaxed) {
                return;
            }
            state().update(|s| {
                s.running = None;
                match result {
                    Ok(report) => s.report = Some(Arc::new(report)),
                    Err(e) => s.message = Some(Err(e)),
                }
            });
        },
    );
}

fn export() {
    let Some(report) = state().with_untracked(|s| {
        s.report
            .clone()
            .filter(|_| !s.exporting && s.running.is_none())
    }) else {
        return;
    };
    state().update(|s| {
        s.exporting = true;
        s.message = None;
    });
    // The save panel and archive belong to the project, even when the user
    // switches welcome tabs or closes the diagnostics tool in the meantime.
    crate::plugins::app_owner().run(|| {
        spawn(async move {
            let result = save_report(report).await;
            state().update(|s| {
                s.exporting = false;
                s.message = result.transpose();
            });
        });
    });
}

async fn save_report(report: Arc<Report>) -> Result<Option<PathBuf>, String> {
    let dialog = SaveDialog::new()
        .file_name("open-deveco-diagnostics.zip")
        .title(nsh_core::t!("health.export"));
    let Some(path) = pick_save_path(dialog).await? else {
        return Ok(None);
    };
    let services = app_services();
    blocking(move || {
        let logs = services.log.recent_lines(200).map_err(|e| e.to_string())?;
        services
            .project
            .export_diagnostics(&report, &logs, &path)
            .map_err(|e| e.to_string())?;
        Ok(Some(path))
    })
    .await
    .map_err(|e| e.to_string())?
}

fn label(item: &Check) -> SharedString {
    match item.name.as_str() {
        "os" => tr("health.os")(),
        "ram" => tr("health.ram")(),
        "sdk" => tr("health.sdk")(),
        "registry" => tr("health.registry")(),
        "port" => tr("health.port")(),
        "proxy" => tr("health.proxy")(),
        _ => item.name.clone().into(),
    }
}
fn status_key(status: Status) -> &'static str {
    match status {
        Status::Passed => "health.ok",
        Status::Failed => "health.failed",
        Status::Disabled => "health.disabled",
        Status::Missing => "health.missing",
        Status::Incomplete => "health.incomplete",
        Status::Unavailable => "health.unavailable",
        Status::TimedOut => "health.timeout",
        Status::InUse => "health.occupied",
    }
}
fn advice(item: &Check) -> &'static str {
    match item.action {
        Action::Toolchains => "health.fix_tools",
        Action::Registry => "health.fix_registry",
        Action::Proxy => "health.fix_proxy",
        Action::Sdk => "health.fix_sdk",
        Action::None if item.name == "port" => "health.fix_port",
        _ => "health.fix_os",
    }
}
fn fix(action: Action, page: store::SettingsPage) {
    match action {
        Action::Toolchains => store::select_settings_page(page),
        Action::Sdk | Action::Proxy => store::open_sdk_settings(),
        Action::Registry => store::select_settings_page(store::SettingsPage::Ohpm),
        Action::None => {}
    }
}
pub(super) fn repair(
    id: &str,
    label: &'static str,
    run: impl Fn() + 'static,
) -> nsh_base::ButtonElement {
    button()
        .test_id(id)
        .accessibility_label(tr(label))
        .cursor_pointer()
        .flex_shrink_0()
        .min_h(px(28.))
        .px_2()
        .items_center()
        .justify_center()
        .rounded(px(4.))
        .hover(|s| s.bg(|| theme().accent))
        .active(|s| s.opacity(0.84))
        .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
        .on_press(run)
        .child(
            text(tr(label))
                .text_size(px(12.))
                .text_color(|| theme().ring),
        )
}

fn table(report: &Report) -> View {
    let mut list = view()
        .w_full()
        .min_w(px(0.))
        .flex_col()
        .border_1()
        .border_color(|| theme().border)
        .child(
            view()
                .w_full()
                .h(px(30.))
                .px_2()
                .flex_row()
                .items_center()
                .bg(|| theme().muted)
                .gap_2()
                .child(
                    text(tr("health.item"))
                        .pl_5()
                        .w(px(145.))
                        .text_size(px(12.))
                        .text_color(|| theme().muted_foreground),
                )
                .child(
                    text(tr("health.result"))
                        .w(px(84.))
                        .text_size(px(12.))
                        .text_color(|| theme().muted_foreground),
                )
                .child(
                    text(tr("health.suggestion"))
                        .flex_1()
                        .text_size(px(12.))
                        .text_color(|| theme().muted_foreground)
                        .truncate(),
                ),
        );
    for (group, key) in [
        (Group::Computer, "health.computer"),
        (Group::Network, "health.network"),
        (Group::Tools, "health.tools"),
        (Group::Sdk, "health.components"),
        (Group::Languages, "health.languages"),
    ] {
        list = list.child(
            text(tr(key))
                .px_2()
                .pt_2()
                .pb_1()
                .text_size(px(13.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(|| theme().foreground),
        );
        for (index, item) in report
            .checks
            .iter()
            .enumerate()
            .filter(|(_, c)| c.group == group)
        {
            let status = item.status;
            let action = item.action;
            let page = match item.name.as_str() {
                "Git" => store::SettingsPage::Git,
                "ArkUI-X SDK" | "ace" | "Android SDK" | "adb" | "Xcode" | "simctl" => {
                    store::SettingsPage::ArkUiX
                }
                "Rust" | "Cangjie" | "NDK" => store::SettingsPage::Languages,
                _ => store::SettingsPage::Toolchains,
            };
            let suggestion = item
                .suggested_path
                .clone()
                .map(|p| (item.name.clone(), p.to_string_lossy().into_owned()));
            let bad = !matches!(status, Status::Passed | Status::Disabled);
            let selected = move || state().with(|s| s.selected == Some(index));
            let hint = if suggestion.is_some() {
                "health.available"
            } else {
                advice(item)
            };
            let detail = if bad {
                format!("{}  {}", item.detail, tr(hint)()).trim().to_owned()
            } else {
                item.detail.clone()
            };
            let full = detail.clone();
            let mut line = view()
                .w_full()
                .min_w(px(0.))
                .flex_row()
                .items_center()
                .child(
                    button()
                        .test_id(&format!("health.row.{index}"))
                        .selected(selected)
                        .expanded(move || Some(selected()))
                        .cursor_pointer()
                        .flex_1()
                        .min_w(px(0.))
                        .min_h(px(31.))
                        .px_2()
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .rounded(px(4.))
                        .hover(|s| s.bg(|| theme().accent))
                        .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
                        .bg(move || {
                            if selected() {
                                theme().muted
                            } else {
                                theme().card
                            }
                        })
                        .on_press(move || {
                            state().update(|s| {
                                s.selected = if s.selected == Some(index) {
                                    None
                                } else {
                                    Some(index)
                                }
                            })
                        })
                        .child(lucide_icon(
                            move || {
                                if selected() {
                                    Lucide::ChevronDown
                                } else {
                                    Lucide::ChevronRight
                                }
                            },
                            13.,
                            || color(theme().muted_foreground),
                        ))
                        .child(
                            text(label(item))
                                .text_size(px(12.))
                                .text_color(|| theme().foreground)
                                .w(px(124.))
                                .truncate(),
                        )
                        .child(
                            view()
                                .w(px(84.))
                                .flex_row()
                                .items_center()
                                .gap_1()
                                .child(crate::controls::lucide_icon(
                                    if bad {
                                        Lucide::X
                                    } else if status == Status::Disabled {
                                        Lucide::Minus
                                    } else {
                                        Lucide::Check
                                    },
                                    14.,
                                    move || {
                                        color(if bad {
                                            theme().destructive
                                        } else if status == Status::Disabled {
                                            theme().muted_foreground
                                        } else {
                                            crate::theme::success()
                                        })
                                    },
                                ))
                                .child(
                                    text(tr(status_key(status)))
                                        .text_size(px(11.))
                                        .text_color(|| theme().foreground)
                                        .truncate(),
                                ),
                        )
                        .child(
                            text(detail)
                                .flex_1()
                                .min_w(px(0.))
                                .truncate()
                                .text_size(px(12.))
                                .text_color(move || {
                                    if bad {
                                        theme().destructive
                                    } else {
                                        theme().muted_foreground
                                    }
                                }),
                        ),
                );
            let configure = match action {
                Action::Sdk | Action::Proxy => "health.sdk_manager",
                Action::Registry => "health.ohpm",
                _ => "welcome.configure_action",
            };
            if bad && action != Action::None {
                line = line.child(repair(
                    &format!("health.repair.{index}"),
                    configure,
                    move || fix(action, page),
                ));
            }
            list = list.child(line).child(when(selected, move || {
                let mut row = view()
                    .w_full()
                    .min_w(px(0.))
                    .flex_row()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .px_2()
                    .py_1p5()
                    .bg(|| theme().muted)
                    .child(
                        text(full.clone())
                            .flex_1()
                            .min_w(px(0.))
                            .whitespace_normal()
                            .line_height(LineHeight::Normal)
                            .text_size(px(12.))
                            .text_color(|| theme().foreground),
                    );
                if let Some((name, path)) = suggestion.clone() {
                    row = row.child(secondary_button(tr("health.use"), move || {
                        store::open_toolchain_settings();
                        match name.as_str() {
                            "Node.js" => store::set_draft_node_path(path.clone()),
                            "HDC" => store::set_draft_hdc_path(path.clone()),
                            "Hvigor" => store::set_draft_hvigorw_path(path.clone()),
                            _ => {}
                        }
                    }));
                }
                if !bad && action != Action::None {
                    row = row.child(secondary_button(tr(configure), move || fix(action, page)));
                }
                if action == Action::Registry {
                    row = row.child(
                        secondary_button(tr("tabs.ohpm"), store::open_ohpm_window)
                            .test_id("health.open_ohpm"),
                    );
                }
                row
            }));
        }
    }
    list
}

fn compatibility() -> impl IntoElement {
    dynamic(|| {
        let mut section = view()
            .w_full()
            .min_w(px(0.))
            .flex_col()
            .gap_1()
            .child(text(tr("developer.compatibility")).font_weight(FontWeight::SEMIBOLD));
        let mut count = 0;
        for project in store::recent_for_diagnosis() {
            let Some(summary) = store::recent_summary(project.path.as_str()) else {
                continue;
            };
            if summary.apis.is_empty() {
                continue;
            }
            let missing = summary.missing();
            let repairable = missing || summary.apis.iter().any(|(_, ok)| ok.is_none());
            let mut row = view()
                .w_full()
                .min_w(px(0.))
                .items_center()
                .flex_row()
                .gap_2()
                .child(
                    text(project.name)
                        .min_w(px(60.))
                        .flex_1()
                        .truncate()
                        .text_size(px(12.)),
                )
                .child(
                    text(super::api_status(&summary))
                        .min_w(px(0.))
                        .text_size(px(12.))
                        .text_color(move || {
                            if missing {
                                theme().destructive
                            } else {
                                theme().muted_foreground
                            }
                        }),
                );
            if repairable {
                row = row.child(repair(
                    &format!("health.repair-project.{count}"),
                    "health.sdk_manager",
                    store::open_sdk_settings,
                ));
            }
            section = section.child(row);
            count += 1;
        }
        (count > 0).then_some(section)
    })
}

pub(super) fn panel() -> impl IntoElement {
    if state().with_untracked(|s| s.report.is_none() && s.running.is_none()) {
        scan()
    }
    cleanup(cancel);
    let report = computed(|| state().with(|s| s.report.clone()));
    view()
        .w_full()
        .min_w(px(0.))
        .flex_col()
        .gap_2()
        .text_color(|| theme().foreground)
        .child(
            text(tr("health.title"))
                .text_size(px(16.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(|| theme().foreground),
        )
        .child(
            text(tr("health.intro"))
                .text_size(px(12.))
                .text_color(|| theme().muted_foreground),
        )
        .child(
            view()
                .w_full()
                .flex_row()
                .flex_wrap()
                .items_center()
                .gap_2()
                .child(
                    text(format!("Open-DevEco {}", env!("CARGO_PKG_VERSION")))
                        .text_size(px(12.))
                        .text_color(|| theme().muted_foreground),
                )
                .child(view().flex_1())
                .child(when(
                    move || busy() && report.get().is_some(),
                    || {
                        text(tr("health.checking"))
                            .text_size(px(12.))
                            .text_color(|| theme().muted_foreground)
                    },
                ))
                .child(
                    secondary_button(tr("health.export"), export)
                        .test_id("health.export")
                        .disabled(|| busy() || state().with(|s| s.exporting || s.report.is_none())),
                )
                .child(
                    scope_chip(
                        || {
                            if busy() {
                                tr("health.cancel")()
                            } else {
                                tr("health.again")()
                            }
                        },
                        busy,
                        scan,
                    )
                    .test_id("health.scan")
                    .disabled(|| state().with(|s| s.exporting)),
                ),
        )
        .child(when(
            move || busy() && report.get().is_none(),
            || {
                view()
                    .test_id("health.loading")
                    .w_full()
                    .py_4()
                    .flex_row()
                    .items_center()
                    .justify_center()
                    .gap_2()
                    .child(spinner_icon(14., || color(theme().ring)))
                    .child(
                        text(tr("health.checking"))
                            .text_size(px(13.))
                            .text_color(|| theme().muted_foreground),
                    )
            },
        ))
        .child(dynamic(|| {
            state()
                .with(|s| s.message.clone())
                .map(|result| match result {
                    Ok(path) => view()
                        .w_full()
                        .min_w(px(0.))
                        .px_3()
                        .py_2()
                        .rounded(move || theme().radius)
                        .bg(|| theme().muted)
                        .border_1()
                        .border_color(|| theme().border)
                        .flex_row()
                        .items_start()
                        .gap_2()
                        .child(lucide_icon(Lucide::CircleCheck, 14., || {
                            color(crate::theme::success())
                        }))
                        .child(
                            text(move || format!("{}  {}", tr("health.saved")(), path.display()))
                                .flex_1()
                                .min_w(px(0.))
                                .whitespace_normal()
                                .line_height(LineHeight::Normal)
                                .text_size(px(12.))
                                .text_color(|| theme().foreground),
                        ),
                    Err(error) => view()
                        .test_id("health.error")
                        .w_full()
                        .min_w(px(0.))
                        .px_3()
                        .py_2()
                        .rounded(move || theme().radius)
                        .bg(|| theme().destructive.opacity(0.08))
                        .border_1()
                        .border_color(|| theme().destructive.opacity(0.45))
                        .flex_row()
                        .items_start()
                        .gap_2()
                        .child(lucide_icon(Lucide::CircleExclamationPoint, 14., || {
                            color(theme().destructive)
                        }))
                        .child(
                            text(error)
                                .flex_1()
                                .min_w(px(0.))
                                .whitespace_normal()
                                .line_height(LineHeight::Normal)
                                .text_color(|| theme().destructive)
                                .text_size(px(12.)),
                        ),
                })
        }))
        .child(dynamic(move || {
            report.get().map(|r| table(&r)).unwrap_or_else(view)
        }))
        .child(compatibility())
}

#[cfg(test)]
mod tests {
    use super::*;
    use nsh_engine::{EngineConfig, Root};

    #[component]
    fn HealthFixture() -> impl IntoElement {
        crate::i18n::init_i18n(crate::LanguageOption::En);
        crate::theme::apply_ide_theme();
        crate::plugins::initialize();
        state().update(|s| {
            s.report = Some(Arc::new(Report {
                checks: vec![Check {
                    group: Group::Sdk,
                    name: "sdk".into(),
                    status: Status::Missing,
                    detail: String::new(),
                    action: Action::Sdk,
                    suggested_path: None,
                }],
                ..Report::default()
            }))
        });
        view()
            .size_full()
            .flex_col()
            .child(super::super::diagnose_panel())
            .child(when(store::show_settings_modal, || {
                text(|| format!("{:?} open", store::settings_page()))
            }))
    }

    #[component]
    fn ExportFixture() -> impl IntoElement {
        crate::i18n::init_i18n(crate::LanguageOption::En);
        crate::theme::apply_ide_theme();
        crate::plugins::initialize();
        state().update(|s| s.report = Some(Arc::new(Report::default())));
        let mounted = signal(true);
        view()
            .size_full()
            .flex_col()
            .child(
                when(
                    move || mounted.get(),
                    move || {
                        secondary_button("Export twice then leave", move || {
                            export();
                            export();
                            mounted.set(false);
                        })
                    },
                )
                .otherwise(move || secondary_button("Return", move || mounted.set(true))),
            )
            .child(when(
                move || !mounted.get() && !state().with(|s| s.exporting),
                || {
                    text(|| {
                        if state().with(|s| s.message.as_ref().is_some_and(Result::is_err)) {
                            "Export failed"
                        } else {
                            "Export cancelled"
                        }
                    })
                },
            ))
    }

    #[test]
    fn export_dialog_is_exclusive_and_releases_on_cancel_or_failure_after_unmount()
    -> Result<(), String> {
        let mut app = nsh_testing::Headless::start(nsh_engine::EngineConfig::new(
            nsh_testing::windowed_root::<ExportFixture>(),
        ))
        .expect("Export");
        app.on_pick_save_path(None)?;
        app.wait_for("Export twice then leave")?;
        app.press("Export twice then leave")?;
        app.wait_for("Export cancelled")?;
        assert_eq!(app.screen().file_requests().len(), 1);
        app.press("Return")?;
        app.on_pick_save_path(Some(std::env::temp_dir().join("diagnostics.zip")))?;
        app.press("Export twice then leave")?;
        app.wait_for("Export failed")?;
        assert_eq!(app.screen().file_requests().len(), 2);
        Ok(())
    }

    #[test]
    fn failed_rows_expose_repairs_without_opening_details_and_the_last_row_has_space()
    -> Result<(), String> {
        let mut app = nsh_testing::Headless::start(nsh_engine::EngineConfig {
            viewport: nsh_engine::Size::new(px(570.), px(490.)),
            ..nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<HealthFixture>())
        })
        .expect("Diagnose");
        app.wait_for("id:health.repair.0")?;
        let check = "id:health.row.0";
        assert_eq!(
            app.screen().accessibility_state(check)?.expanded,
            Some(false)
        );
        app.press(check)?;
        let opened = app.screen().accessibility_state(check)?;
        assert_eq!(opened.expanded, Some(true));
        assert!(opened.selected);
        app.press(check)?;
        assert!(!app.screen().selected(check)?);
        app.press("id:health.repair.0")?;
        app.wait_for("Sdk open")?;
        app.scroll("id:welcome.diagnostics", px(5000.))?;
        let area = app
            .screen()
            .layout("id:welcome.diagnostics")?
            .unwrap()
            .bounds;
        let row = app
            .screen()
            .layout("id:diagnostic.interaction.diag_cpp")?
            .unwrap()
            .bounds;
        assert!(
            row.top() > area.top() && row.bottom() + px(12.) <= area.bottom(),
            "{row:?} in {area:?}"
        );
        app.press("id:diagnostic.interaction.diag_cj")?;
        app.wait_for("id:detail.interaction.diag_cj")?;
        app.press("id:repair.interaction.diag_cj")?;
        app.wait_for("Languages open")
    }

    struct RestoreServices(open_deveco_core::AppServices);
    impl Drop for RestoreServices {
        fn drop(&mut self) {
            crate::services::set_app_services(self.0.clone());
        }
    }

    enum MockSearchStep {
        Ok(Vec<open_deveco_core::OhpmRegistryPackage>),
        Err(&'static str),
        Gated {
            entered: Arc<(std::sync::Mutex<bool>, std::sync::Condvar)>,
            release: Arc<(std::sync::Mutex<bool>, std::sync::Condvar)>,
            result: Result<Vec<open_deveco_core::OhpmRegistryPackage>, &'static str>,
        },
    }

    struct WelcomeOhpmState {
        fallback: Arc<dyn open_deveco_core::ProjectService>,
        categories: std::sync::Mutex<
            std::collections::VecDeque<Result<open_deveco_core::OhpmCategoryCatalog, &'static str>>,
        >,
        searches: std::sync::Mutex<std::collections::VecDeque<MockSearchStep>>,
        recorded_queries: std::sync::Mutex<Vec<(String, Option<String>, u32)>>,
    }

    #[derive(Clone)]
    struct WelcomeOhpmProjectService(Arc<WelcomeOhpmState>);

    impl WelcomeOhpmProjectService {
        fn new(
            categories: Vec<Result<open_deveco_core::OhpmCategoryCatalog, &'static str>>,
            searches: Vec<MockSearchStep>,
        ) -> Self {
            Self(Arc::new(WelcomeOhpmState {
                fallback: crate::services::test_services().project,
                categories: std::sync::Mutex::new(categories.into()),
                searches: std::sync::Mutex::new(searches.into()),
                recorded_queries: std::sync::Mutex::new(Vec::new()),
            }))
        }

        fn queries(&self) -> Vec<(String, Option<String>, u32)> {
            self.0.recorded_queries.lock().unwrap().clone()
        }
    }

    impl open_deveco_core::ProjectService for WelcomeOhpmProjectService {
        fn name(&self) -> &'static str {
            "welcome-ohpm-mock"
        }
        fn detect_project(
            &self,
            workspace_root: &std::path::Path,
        ) -> open_deveco_core::CoreResult<open_deveco_core::ProjectInfo> {
            self.0.fallback.detect_project(workspace_root)
        }
        fn list_recent_projects(
            &self,
        ) -> open_deveco_core::CoreResult<Vec<open_deveco_core::RecentProjectRecord>> {
            self.0.fallback.list_recent_projects()
        }
        fn save_recent_project(
            &self,
            project: &open_deveco_core::ProjectInfo,
        ) -> open_deveco_core::CoreResult<()> {
            self.0.fallback.save_recent_project(project)
        }
        fn load_watches(
            &self,
            root: &std::path::Path,
        ) -> open_deveco_core::CoreResult<Vec<String>> {
            self.0.fallback.load_watches(root)
        }
        fn save_watches(
            &self,
            root: &std::path::Path,
            watches: &[String],
        ) -> open_deveco_core::CoreResult<()> {
            self.0.fallback.save_watches(root, watches)
        }
        fn list_project_files(
            &self,
            workspace_root: &std::path::Path,
        ) -> open_deveco_core::CoreResult<Vec<open_deveco_core::ProjectTreeItem>> {
            self.0.fallback.list_project_files(workspace_root)
        }
        fn read_project_file(
            &self,
            path: &std::path::Path,
        ) -> open_deveco_core::CoreResult<String> {
            self.0.fallback.read_project_file(path)
        }
        fn write_project_file(
            &self,
            path: &std::path::Path,
            content: &str,
        ) -> open_deveco_core::CoreResult<()> {
            self.0.fallback.write_project_file(path, content)
        }
        fn rename_project_file(
            &self,
            from: &std::path::Path,
            to: &std::path::Path,
        ) -> open_deveco_core::CoreResult<()> {
            self.0.fallback.rename_project_file(from, to)
        }
        fn create_project_entry(
            &self,
            root: &std::path::Path,
            path: &std::path::Path,
            is_dir: bool,
        ) -> open_deveco_core::CoreResult<()> {
            self.0.fallback.create_project_entry(root, path, is_dir)
        }
        fn delete_project_entry(
            &self,
            root: &std::path::Path,
            path: &std::path::Path,
        ) -> open_deveco_core::CoreResult<()> {
            self.0.fallback.delete_project_entry(root, path)
        }
        fn index_resources(
            &self,
            root: &std::path::Path,
        ) -> open_deveco_core::CoreResult<Vec<open_deveco_core::ResourceEntry>> {
            self.0.fallback.index_resources(root)
        }
        fn extract_outline(
            &self,
            path: &std::path::Path,
            content: &str,
        ) -> open_deveco_core::CoreResult<Vec<open_deveco_core::OutlineSymbol>> {
            self.0.fallback.extract_outline(path, content)
        }
        fn load_toolchain_settings(
            &self,
        ) -> open_deveco_core::CoreResult<open_deveco_core::ToolchainSettings> {
            self.0.fallback.load_toolchain_settings()
        }
        fn load_layouts(
            &self,
        ) -> open_deveco_core::CoreResult<Option<open_deveco_core::LayoutSettings>> {
            self.0.fallback.load_layouts()
        }
        fn save_layouts(
            &self,
            settings: &open_deveco_core::LayoutSettings,
        ) -> open_deveco_core::CoreResult<Option<open_deveco_core::LayoutSettings>> {
            self.0.fallback.save_layouts(settings)
        }
        fn save_preferences(
            &self,
            prefs: &open_deveco_core::IdePreferences,
        ) -> open_deveco_core::CoreResult<()> {
            self.0.fallback.save_preferences(prefs)
        }
        fn load_bookmarks(
            &self,
            root: &std::path::Path,
        ) -> open_deveco_core::CoreResult<Vec<open_deveco_core::Bookmark>> {
            self.0.fallback.load_bookmarks(root)
        }
        fn save_bookmarks(
            &self,
            root: &std::path::Path,
            bookmarks: &[open_deveco_core::Bookmark],
        ) -> open_deveco_core::CoreResult<()> {
            self.0.fallback.save_bookmarks(root, bookmarks)
        }
        fn save_toolchain_settings(
            &self,
            settings: &open_deveco_core::ToolchainSettings,
        ) -> open_deveco_core::CoreResult<()> {
            self.0.fallback.save_toolchain_settings(settings)
        }
        fn load_ui_locale(&self) -> open_deveco_core::CoreResult<Option<String>> {
            self.0.fallback.load_ui_locale()
        }
        fn save_ui_locale(&self, locale: Option<&str>) -> open_deveco_core::CoreResult<()> {
            self.0.fallback.save_ui_locale(locale)
        }
        fn load_log_level(&self) -> open_deveco_core::CoreResult<Option<String>> {
            self.0.fallback.load_log_level()
        }
        fn save_log_level(
            &self,
            level: open_deveco_core::LogRecordLevel,
        ) -> open_deveco_core::CoreResult<()> {
            self.0.fallback.save_log_level(level)
        }
        fn detect_toolchain_settings(
            &self,
        ) -> open_deveco_core::CoreResult<open_deveco_core::ToolchainSettings> {
            self.0.fallback.detect_toolchain_settings()
        }
        fn watch_workspace(&self, root: &std::path::Path) -> open_deveco_core::CoreResult<()> {
            self.0.fallback.watch_workspace(root)
        }
        fn watch_folders(&self, folders: &[PathBuf]) -> open_deveco_core::CoreResult<()> {
            self.0.fallback.watch_folders(folders)
        }
        fn take_workspace_changed(&self) -> bool {
            self.0.fallback.take_workspace_changed()
        }
        fn resolve_resource(
            &self,
            root: &std::path::Path,
            key: &str,
        ) -> open_deveco_core::CoreResult<Option<String>> {
            self.0.fallback.resolve_resource(root, key)
        }
        fn diagnose_environment(
            &self,
            _settings: &open_deveco_core::ToolchainSettings,
            _registry: Option<&str>,
            _proxy: Option<&str>,
            _cancel: &AtomicBool,
        ) -> open_deveco_core::CoreResult<Report> {
            Ok(Report {
                checks: vec![Check {
                    group: Group::Network,
                    name: "registry".into(),
                    status: Status::Failed,
                    detail: "registry unreachable".into(),
                    action: Action::Registry,
                    suggested_path: None,
                }],
                ..Report::default()
            })
        }
        fn fetch_ohpm_categories(
            &self,
            _dir: &std::path::Path,
            _custom_host: Option<&str>,
        ) -> open_deveco_core::CoreResult<open_deveco_core::OhpmCategoryCatalog> {
            match self.0.categories.lock().unwrap().pop_front() {
                Some(Ok(catalog)) => Ok(catalog),
                Some(Err(err)) => Err(open_deveco_core::CoreError::ProcessFailed(err.into())),
                None => Ok(Default::default()),
            }
        }
        fn search_ohpm_registry_in(
            &self,
            _dir: &std::path::Path,
            custom_host: Option<&str>,
            keywords: &str,
            page: u32,
        ) -> open_deveco_core::CoreResult<open_deveco_core::OhpmSearchResult> {
            self.0.recorded_queries.lock().unwrap().push((
                keywords.to_owned(),
                custom_host.map(str::to_owned),
                page,
            ));
            let step = self
                .0
                .searches
                .lock()
                .unwrap()
                .pop_front()
                .unwrap_or(MockSearchStep::Ok(Vec::new()));
            let rows = match step {
                MockSearchStep::Ok(rows) => Ok(rows),
                MockSearchStep::Err(err) => Err(err),
                MockSearchStep::Gated {
                    entered,
                    release,
                    result,
                } => {
                    {
                        let (lock, cvar) = &*entered;
                        let mut flag = lock.lock().unwrap();
                        *flag = true;
                        cvar.notify_all();
                    }
                    {
                        let (lock, cvar) = &*release;
                        let mut ready = lock.lock().unwrap();
                        while !*ready {
                            ready = cvar.wait(ready).unwrap();
                        }
                    }
                    result
                }
            };
            match rows {
                Ok(rows) => Ok(open_deveco_core::OhpmSearchResult {
                    page,
                    total: rows.len(),
                    pages: 1,
                    registry: custom_host.map(str::to_owned),
                    rows,
                }),
                Err(err) => Err(open_deveco_core::CoreError::ProcessFailed(err.into())),
            }
        }
    }

    fn mock_pkg(name: &str, version: &str) -> open_deveco_core::OhpmRegistryPackage {
        open_deveco_core::OhpmRegistryPackage {
            id: Some(name.into()),
            name: name.into(),
            description: format!("Package {name}"),
            org: Some("ohos".into()),
            author_name: String::new(),
            latest_version: version.into(),
            license: "Apache-2.0".into(),
            keywords: vec!["harmony".into()],
            likes: 10,
            popularity: 100,
        }
    }

    fn reveal_in_diagnostics(app: &mut nsh_testing::Headless, id: &str) -> Result<(), String> {
        let panel = "id:welcome.diagnostics";
        let area = app.screen().layout(panel)?.unwrap().bounds;
        let before = app.screen().layout(id)?.unwrap().bounds;
        if before.bottom() > area.bottom() {
            app.scroll(panel, before.bottom() - area.bottom() + px(12.))?;
        }
        Ok(())
    }

    #[test]
    fn welcome_diagnostics_opens_ohpm_recovers_from_failure_retries_and_survives_reopen()
    -> Result<(), String> {
        let previous = crate::services::default_services();
        let _restore = RestoreServices(previous);
        let mock = WelcomeOhpmProjectService::new(
            vec![Err("categories offline"), Ok(Default::default())],
            vec![
                MockSearchStep::Err("registry unreachable"),
                MockSearchStep::Ok(vec![mock_pkg("@ohos/axios", "2.2.0")]),
                MockSearchStep::Ok(vec![mock_pkg("@ohos/lottie", "2.0.10")]),
            ],
        );
        let mut services = crate::services::test_services();
        services.project = Arc::new(mock.clone());
        crate::services::set_app_services(services);

        let mut config = EngineConfig::new(Root::of::<crate::App>());
        config.environment.os = nsh_core::platform::Os::MacOs;
        config.viewport = nsh_core::geometry::Size::new(
            nsh_core::geometry::Points(1120.),
            nsh_core::geometry::Points(780.),
        );
        let mut app = nsh_testing::Headless::start(config).expect("start desktop app");
        app.wait_for("id:welcome.diagnose")?;
        app.press("id:welcome.diagnose")?;
        app.wait_for("id:health.row.0")?;
        app.wait_for("id:health.repair.0")?;
        reveal_in_diagnostics(&mut app, "id:health.row.0")?;
        app.press("id:health.row.0")?;
        app.wait_for("id:health.open_ohpm")?;
        assert!(app.screen().layout("id:health.repair.0")?.is_some());
        reveal_in_diagnostics(&mut app, "id:health.open_ohpm")?;
        app.press("id:health.open_ohpm")?;

        app.wait_for("id:ohpm.window")?;
        assert_eq!(app.window_ids()?, ["main", "open-deveco-ohpm"]);
        assert!(app.screen().layout("id:ohpm.dock")?.is_none());
        assert!(app.screen().layout("id:ohpm.options")?.is_none());

        // Initial auto-search completes cleanly on Welcome even when the registry fails.
        app.wait_for("id:ohpm.error")?;
        app.wait_for("id:ohpm.retry")?;
        app.wait_for("id:ohpm.empty-error")?;
        app.wait_for("text:/registry unreachable/")?;
        assert!(app.screen().enabled("id:ohpm.search")?);
        assert!(app.screen().enabled("id:ohpm.query")?);

        // Retry completes on Welcome and clears the error banner.
        app.press("id:ohpm.retry")?;
        app.wait_for("id:ohpm.result.@ohos/axios")?;
        app.wait_for_gone("id:ohpm.error", std::time::Duration::from_secs(2))?;
        assert!(app.screen().enabled("id:ohpm.search")?);

        // Close and reopen OHPM window from Welcome diagnostics, then run a new search.
        app.press("id:ohpm.hide")?;
        app.wait_for_gone("id:ohpm.window", std::time::Duration::from_secs(2))?;
        assert_eq!(app.window_ids()?, ["main"]);

        app.press("id:health.open_ohpm")?;
        app.wait_for("id:ohpm.window")?;
        app.wait_for("id:ohpm.result.@ohos/axios")?;
        app.type_text("id:ohpm.query", "lottie")?;
        app.press("id:ohpm.search")?;
        app.wait_for("id:ohpm.result.@ohos/lottie")?;
        assert!(app.screen().enabled("id:ohpm.search")?);

        let recorded = mock.queries();
        assert_eq!(recorded.len(), 3);
        assert_eq!(recorded[0].0, "");
        assert_eq!(recorded[1].0, "");
        assert_eq!(recorded[2].0, "lottie");
        Ok(())
    }

    #[test]
    fn welcome_ohpm_auto_retries_after_error_close_and_completes_when_closed_inflight()
    -> Result<(), String> {
        let entered = Arc::new((std::sync::Mutex::new(false), std::sync::Condvar::new()));
        let release = Arc::new((std::sync::Mutex::new(false), std::sync::Condvar::new()));
        let previous = crate::services::default_services();
        let _restore = RestoreServices(previous);
        let mock = WelcomeOhpmProjectService::new(
            Vec::new(),
            vec![
                MockSearchStep::Err("first attempt failed"),
                MockSearchStep::Ok(vec![mock_pkg("@ohos/axios", "2.2.0")]),
                MockSearchStep::Gated {
                    entered: entered.clone(),
                    release: release.clone(),
                    result: Ok(vec![mock_pkg("@ohos/lottie", "2.0.10")]),
                },
            ],
        );
        let mut services = crate::services::test_services();
        services.project = Arc::new(mock.clone());
        crate::services::set_app_services(services);

        let mut config = EngineConfig::new(Root::of::<crate::App>());
        config.environment.os = nsh_core::platform::Os::Android;
        config.viewport = nsh_core::geometry::Size::new(
            nsh_core::geometry::Points(1120.),
            nsh_core::geometry::Points(780.),
        );
        let mut app = nsh_testing::Headless::start(config).expect("start inline app");
        app.wait_for("id:welcome.diagnose")?;
        app.press("id:welcome.diagnose")?;
        app.wait_for("id:health.row.0")?;
        reveal_in_diagnostics(&mut app, "id:health.row.0")?;
        app.press("id:health.row.0")?;
        app.wait_for("id:health.open_ohpm")?;
        reveal_in_diagnostics(&mut app, "id:health.open_ohpm")?;
        app.press("id:health.open_ohpm")?;

        // First open fails -> Escape closes the inline OHPM window -> reopen automatically retries.
        app.wait_for("id:ohpm.window")?;
        app.wait_for("id:ohpm.error")?;
        assert!(app.screen().enabled("id:ohpm.search")?);
        app.press_key("escape")?;
        app.wait_for_gone("id:ohpm.window", std::time::Duration::from_secs(2))?;

        app.press("id:health.open_ohpm")?;
        app.wait_for("id:ohpm.window")?;
        app.wait_for("id:ohpm.result.@ohos/axios")?;
        app.wait_for_gone("id:ohpm.error", std::time::Duration::from_secs(2))?;

        // Trigger a search, close while it is still in-flight, release backend, then reopen.
        app.type_text("id:ohpm.query", "lottie")?;
        app.press("id:ohpm.search")?;
        {
            let (lock, cvar) = &*entered;
            let mut started = lock.lock().unwrap();
            while !*started {
                started = cvar.wait(started).unwrap();
            }
        }
        assert!(!app.screen().enabled("id:ohpm.search")?);
        app.press("id:ohpm.hide")?;
        app.wait_for_gone("id:ohpm.window", std::time::Duration::from_secs(2))?;

        {
            let (lock, cvar) = &*release;
            let mut ready = lock.lock().unwrap();
            *ready = true;
            cvar.notify_all();
        }
        app.press("id:health.open_ohpm")?;
        app.wait_for("id:ohpm.window")?;
        app.wait_for("id:ohpm.result.@ohos/lottie")?;
        assert!(app.screen().enabled("id:ohpm.search")?);
        Ok(())
    }

    #[test]
    fn welcome_health_and_ohpm_error_contrast_hold_in_light_and_dark_themes() -> Result<(), String>
    {
        let mut err_bgs = Vec::new();
        let mut err_fgs = Vec::new();
        let mut row_fgs = Vec::new();
        for scheme in [
            nsh_core::platform::ColorScheme::Light,
            nsh_core::platform::ColorScheme::Dark,
        ] {
            let previous = crate::services::default_services();
            let _restore = RestoreServices(previous);
            let mock = WelcomeOhpmProjectService::new(
                Vec::new(),
                vec![MockSearchStep::Err("registry unreachable")],
            );
            let mut services = crate::services::test_services();
            services.project = Arc::new(mock);
            crate::services::set_app_services(services);

            let mut config = EngineConfig::new(Root::of::<crate::App>());
            config.environment.os = nsh_core::platform::Os::Android;
            config.environment.color_scheme = scheme;
            config.viewport = nsh_core::geometry::Size::new(
                nsh_core::geometry::Points(1120.),
                nsh_core::geometry::Points(780.),
            );
            let mut app = nsh_testing::Headless::start(config).expect("start themed app");
            app.wait_for("id:welcome.diagnose")?;
            app.press("id:welcome.diagnose")?;
            app.wait_for("id:health.row.0")?;
            row_fgs.push(
                app.screen()
                    .span_style("id:health.row.0 >> text:/.+/ >> nth=0")?
                    .color,
            );

            let repair_layout = app.screen().layout("id:health.repair.0")?.unwrap();
            assert!(!repair_layout.hidden && !repair_layout.clipped);
            let repair_bg = app
                .screen()
                .view_style("id:health.repair.0")?
                .unwrap()
                .background_color;
            app.hover("id:health.repair.0")?;
            assert_ne!(
                repair_bg,
                app.screen()
                    .view_style("id:health.repair.0")?
                    .unwrap()
                    .background_color
            );

            reveal_in_diagnostics(&mut app, "id:health.row.0")?;
            app.press("id:health.row.0")?;
            app.wait_for("id:health.open_ohpm")?;
            let open_ohpm = app.screen().layout("id:health.open_ohpm")?.unwrap();
            assert!(!open_ohpm.hidden && !open_ohpm.clipped);

            reveal_in_diagnostics(&mut app, "id:health.open_ohpm")?;
            app.press("id:health.open_ohpm")?;
            app.wait_for("id:ohpm.window")?;
            app.wait_for("id:ohpm.error")?;
            app.wait_for("id:ohpm.retry")?;
            app.wait_for("id:ohpm.empty-error")?;

            let err_layout = app.screen().layout("id:ohpm.error")?.unwrap();
            assert!(
                !err_layout.hidden && !err_layout.clipped && err_layout.bounds.size.height > px(0.)
            );
            let err_bg = app
                .screen()
                .view_style("id:ohpm.error")?
                .unwrap()
                .background_color;
            assert!(err_bg.is_some());
            err_bgs.push(err_bg);
            err_fgs.push(
                app.screen()
                    .span_style("id:ohpm.error >> text:/registry unreachable/")?
                    .color,
            );
        }
        assert_ne!(row_fgs[0], row_fgs[1]);
        assert_ne!(err_bgs[0], err_bgs[1]);
        assert_ne!(err_fgs[0], err_fgs[1]);
        Ok(())
    }
}
