use crate::{
    controls::{lucide_icon, scope_chip, secondary_button},
    i18n::tr,
    icons::Lucide,
    services::app_services,
    store,
};
use nsh_base::{button, theme};
use nsh_core::{file_dialog::SaveDialog, prelude::*};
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
                        .text_size(px(12.)),
                )
                .child(text(tr("health.result")).w(px(84.)).text_size(px(12.)))
                .child(
                    text(tr("health.suggestion"))
                        .flex_1()
                        .text_size(px(12.))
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
                .font_weight(FontWeight::SEMIBOLD),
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
                        .child(text(label(item)).text_size(px(12.)).w(px(124.)).truncate())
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
                                .child(text(tr(status_key(status))).text_size(px(11.)).truncate()),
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
                    .flex_row()
                    .items_center()
                    .gap_1()
                    .px_2()
                    .py_1()
                    .bg(|| theme().muted)
                    .child(text(full.clone()).flex_1().min_w(px(0.)).text_size(px(12.)));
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
        .child(
            text(tr("health.title"))
                .text_size(px(16.))
                .font_weight(FontWeight::SEMIBOLD),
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
                    || text(tr("health.checking")).text_size(px(12.)),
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
                    .disabled(|| state().with(|s| s.exporting)),
                ),
        )
        .child(when(
            move || busy() && report.get().is_none(),
            || {
                text(tr("health.checking"))
                    .test_id("health.loading")
                    .w_full()
                    .text_center()
                    .py_4()
                    .text_size(px(13.))
                    .text_color(|| theme().muted_foreground)
            },
        ))
        .child(dynamic(|| {
            state()
                .with(|s| s.message.clone())
                .map(|result| match result {
                    Ok(path) => {
                        text(move || format!("{}  {}", tr("health.saved")(), path.display()))
                            .text_size(px(12.))
                    }
                    Err(error) => text(error)
                        .test_id("health.error")
                        .text_color(|| theme().destructive)
                        .text_size(px(12.)),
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
}
