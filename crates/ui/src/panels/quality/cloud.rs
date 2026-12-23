//! AppAnalyzer Cloud Testing. Preflight runs before any build; only a ready
//! confirmation can start the APP build and remote submission.
use super::*;
use crate::controls::{modal_backdrop, modal_shell, primary_button, spinner_icon};
use nsh_core::LineHeight;
use open_deveco_core::{
    CloudTestDevice, CloudTestPermissionIssue, CloudTestPreflight, CloudTestRequest,
    CloudTestScope, CloudTestState, CloudTestTask, CloudTestTaskStatus, CloudTestUnavailableReason,
};

#[derive(Clone, Default)]
pub(super) struct CloudUi {
    dialog: Option<CloudStep>,
    token: Option<Arc<AtomicBool>>,
    tasks: Vec<CloudTestTask>,
    opener: Option<ElementRef>,
}

#[derive(Clone)]
enum CloudStep {
    Loading,
    SigningIn,
    Preflight(CloudTestPreflight),
    Starting,
    Cancelling,
    Refreshing(CloudTestTask),
    Task(CloudTestTask),
    Error(String),
}

pub(super) fn cancel() {
    state().update(|s| {
        if let Some(token) = &s.cloud.token {
            token.store(true, Ordering::Release);
        }
    });
}

pub(super) fn dialog_open() -> bool {
    state().with(|s| s.cloud.dialog.is_some())
}

fn request() -> CloudTestRequest {
    let categories = state().with(|s| s.settings.categories.clone());
    config::cloud_test_request(categories, store::current_toolchain())
}

fn close() {
    let opener = state().with_untracked(|s| s.cloud.opener);
    state().update(|s| {
        if let Some(token) = &s.cloud.token {
            token.store(true, Ordering::Release);
        }
        s.cloud.token = None;
        s.cloud.dialog = None;
    });
    if let Some(opener) = opener {
        crate::projects::after_render(move || {
            eprintln!("DBG focus opener");
            opener.focus();
        });
    }
}

pub(super) fn open(opener: ElementRef) {
    if busy() {
        return;
    }
    spawn_preflight(false, Some(opener));
}

fn spawn_preflight(sign_in: bool, opener: Option<ElementRef>) {
    if busy() {
        return;
    }
    let project = store::project_info();
    let request = request();
    let services = app_services();
    let token = Arc::new(AtomicBool::new(false));
    let task = token.clone();
    let ui = state();
    ui.update(|s| {
        if let Some(opener) = opener {
            s.cloud.opener = Some(opener);
        }
        s.cloud.token = Some(token.clone());
        s.cloud.dialog = Some(if sign_in {
            CloudStep::SigningIn
        } else {
            CloudStep::Loading
        });
    });
    crate::plugins::background_task(
        move |_| {
            if sign_in {
                services
                    .tests
                    .cloud_test_sign_in(&task)
                    .map_err(|e| e.to_string())?;
            }
            if task.load(Ordering::Acquire) {
                return Err("cancelled".into());
            }
            services
                .tests
                .cloud_test_preflight(&project, &request, &task)
                .map_err(|e| e.to_string())
        },
        move |result| {
            ui.update(|s| {
                if !s
                    .cloud
                    .token
                    .as_ref()
                    .is_some_and(|current| Arc::ptr_eq(current, &token))
                {
                    return;
                }
                s.cloud.token = None;
                if token.load(Ordering::Acquire) {
                    return;
                }
                s.cloud.dialog = Some(match result {
                    Ok(preflight) => CloudStep::Preflight(preflight),
                    Err(error) => CloudStep::Error(error),
                });
            });
        },
    );
}

fn confirm() {
    if busy() || state().with(|s| s.cloud.token.is_some()) {
        return;
    }
    let preflight = state().with(|s| match &s.cloud.dialog {
        Some(CloudStep::Preflight(preflight)) => Some(preflight.clone()),
        _ => None,
    });
    let Some(preflight) = preflight else {
        return;
    };
    let Some(confirmation) = preflight.confirmation() else {
        return;
    };
    let project = store::project_info();
    let request = request();
    let services = app_services();
    let token = Arc::new(AtomicBool::new(false));
    let task = token.clone();
    let ui = state();
    ui.update(|s| {
        s.cloud.token = Some(token.clone());
        s.cloud.dialog = Some(CloudStep::Starting);
    });
    crate::plugins::background_task(
        move |_| {
            services
                .tests
                .cloud_test_start(&project, &request, &confirmation, &task)
                .map_err(|e| e.to_string())
        },
        move |result| {
            ui.update(|s| {
                if !s
                    .cloud
                    .token
                    .as_ref()
                    .is_some_and(|current| Arc::ptr_eq(current, &token))
                {
                    return;
                }
                let cancelled = token.load(Ordering::Acquire);
                s.cloud.token = None;
                match result {
                    Ok(task) => {
                        s.cloud.tasks.insert(0, task.clone());
                        s.cloud.tasks.truncate(5);
                        s.cloud.dialog = Some(CloudStep::Task(task));
                    }
                    Err(_) if cancelled => {
                        s.cloud.dialog =
                            Some(CloudStep::Error(nsh_core::t!("quality.cloud_cancelled")));
                    }
                    Err(error) => s.cloud.dialog = Some(CloudStep::Error(error)),
                }
            });
        },
    );
}

fn stop() {
    state().update(|s| {
        if let Some(token) = &s.cloud.token {
            token.store(true, Ordering::Release);
            if matches!(s.cloud.dialog, Some(CloudStep::Starting)) {
                s.cloud.dialog = Some(CloudStep::Cancelling);
            }
        }
    });
}

fn refresh(task: CloudTestTask) {
    if state().with(|s| s.cloud.token.is_some()) {
        return;
    }
    let project = store::project_info();
    let services = app_services();
    let token = Arc::new(AtomicBool::new(false));
    let task_token = token.clone();
    let ui = state();
    ui.update(|s| {
        s.cloud.token = Some(token.clone());
        s.cloud.dialog = Some(CloudStep::Refreshing(task.clone()));
    });
    crate::plugins::background_task(
        move |_| {
            services
                .tests
                .cloud_test_status(&project, &task, &task_token)
                .map_err(|e| e.to_string())
        },
        move |result| {
            ui.update(|s| {
                if !s
                    .cloud
                    .token
                    .as_ref()
                    .is_some_and(|current| Arc::ptr_eq(current, &token))
                {
                    return;
                }
                s.cloud.token = None;
                match result {
                    Ok(updated) => {
                        if let Some(slot) =
                            s.cloud.tasks.iter_mut().find(|task| task.id == updated.id)
                        {
                            *slot = updated.clone();
                        }
                        s.cloud.dialog = Some(CloudStep::Task(updated));
                    }
                    Err(error) => s.cloud.dialog = Some(CloudStep::Error(error)),
                }
            });
        },
    );
}

fn configure() {
    close();
    store::select_settings_page(store::SettingsPage::Build);
}

fn open_clouddev() {
    close();
    store::dock::ensure_tool(store::LeftToolTab::Cloud);
}

fn status_key(status: CloudTestTaskStatus) -> &'static str {
    match status {
        CloudTestTaskStatus::Queued => "quality.cloud_status_queued",
        CloudTestTaskStatus::Running => "quality.cloud_status_running",
        CloudTestTaskStatus::Completed => "quality.cloud_status_completed",
        CloudTestTaskStatus::Failed => "quality.cloud_status_failed",
        CloudTestTaskStatus::Cancelled => "quality.cloud_status_cancelled",
    }
}

fn device_label(device: &CloudTestDevice) -> String {
    let mut label = format!("{} ({})", device.name, device.id);
    if !device.device_type.trim().is_empty() {
        label.push_str(" · ");
        label.push_str(&device.device_type);
    }
    if let Some(api) = device.api {
        label.push_str(&format!(" · API {api}"));
    }
    label
}

fn field_row(key: &'static str, value: String) -> View {
    row()
        .w_full()
        .items_start()
        .gap_2()
        .child(
            text(tr(key))
                .w(px(104.))
                .flex_shrink_0()
                .text_size(px(12.))
                .text_color(|| theme().muted_foreground),
        )
        .child(
            text(SharedString::from(value))
                .flex_1()
                .min_w(px(0.))
                .text_size(px(12.))
                .line_height(LineHeight::Normal)
                .text_color(|| theme().foreground),
        )
}

fn notice(test_id: &'static str, title: SharedString, detail: SharedString) -> View {
    column()
        .w_full()
        .p_2()
        .gap_1()
        .rounded(px(4.))
        .border_1()
        .border_color(|| theme().border)
        .bg(|| theme().muted)
        .test_id(test_id)
        .child(
            text(title)
                .w_full()
                .text_size(px(12.5))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(|| theme().foreground),
        )
        .child(
            text(detail)
                .w_full()
                .text_size(px(12.))
                .line_height(LineHeight::Normal)
                .text_color(|| theme().muted_foreground),
        )
}

fn scope_view(scope: &CloudTestScope) -> View {
    let package = nsh_core::t!(
        "quality.cloud_package_value",
        bundle = scope.bundle.as_str(),
        product = scope.product.as_str(),
        module = scope.module.as_str(),
        mode = scope.build_mode.as_str()
    );
    let sdk = if scope.compatible_sdk.trim().is_empty() {
        nsh_core::t!("quality.cloud_sdk_unknown")
    } else {
        scope.compatible_sdk.clone()
    };
    let devices = if !scope.devices.is_empty() {
        scope
            .devices
            .iter()
            .map(device_label)
            .collect::<Vec<_>>()
            .join(" · ")
    } else if !scope.device_types.is_empty() {
        scope.device_types.join(" · ")
    } else {
        nsh_core::t!("quality.cloud_device_types_unknown")
    };
    let checks = if scope.categories.is_empty() {
        nsh_core::t!("quality.cloud_checks_required")
    } else {
        scope
            .categories
            .iter()
            .map(|category| nsh_core::t!(super::results::category_key(*category)))
            .collect::<Vec<_>>()
            .join(" · ")
    };
    column()
        .w_full()
        .gap_1()
        .test_id("quality.cloud-scope")
        .child(heading("quality.cloud_scope"))
        .child(field_row("quality.cloud_package", package))
        .child(field_row("quality.cloud_compatible_sdk", sdk))
        .child(field_row("quality.cloud_devices", devices))
        .child(field_row("quality.cloud_checks", checks))
}

fn task_fields(task: &CloudTestTask) -> View {
    let package = nsh_core::t!(
        "quality.cloud_package_value",
        bundle = task.bundle.as_str(),
        product = task.product.as_str(),
        module = task.module.as_str(),
        mode = task.build_mode.as_str()
    );
    let devices = task
        .devices
        .iter()
        .map(device_label)
        .collect::<Vec<_>>()
        .join(" · ");
    let devices = if devices.is_empty() {
        nsh_core::t!("quality.cloud_device_types_unknown")
    } else {
        devices
    };
    let checks = task
        .categories
        .iter()
        .map(|category| nsh_core::t!(super::results::category_key(*category)))
        .collect::<Vec<_>>()
        .join(" · ");
    let mut fields = column()
        .w_full()
        .gap_1()
        .child(field_row("quality.cloud_task_id_label", task.id.clone()))
        .child(field_row(
            "quality.cloud_task_status_label",
            nsh_core::t!(status_key(task.status)),
        ))
        .child(field_row("quality.cloud_package", package))
        .child(field_row("quality.cloud_devices", devices));
    if !checks.is_empty() {
        fields = fields.child(field_row("quality.cloud_checks", checks));
    }
    if !task.message.trim().is_empty() {
        fields = fields.child(
            text(SharedString::from(task.message.clone()))
                .w_full()
                .text_size(px(12.))
                .line_height(LineHeight::Normal)
                .text_color(|| theme().muted_foreground),
        );
    }
    fields
}

fn loading_body(key: &'static str) -> View {
    column()
        .w_full()
        .gap_3()
        .test_id("quality.cloud-loading")
        .child(
            row()
                .w_full()
                .items_center()
                .gap_2()
                .child(spinner_icon(14., || color(theme().ring)))
                .child(hint(key)),
        )
        .child(
            row().w_full().justify_end().child(
                secondary_button(tr("modals.cancel"), close).test_id("quality.cloud-cancel"),
            ),
        )
}

fn starting_body() -> View {
    column()
        .w_full()
        .gap_3()
        .test_id("quality.cloud-starting")
        .child(
            row()
                .w_full()
                .items_center()
                .gap_2()
                .child(spinner_icon(14., || color(theme().ring)))
                .child(hint("quality.cloud_starting")),
        )
        .child(
            row().w_full().justify_end().child(
                secondary_icon_button(Lucide::Square, tr("quality.stop"), stop)
                    .test_id("quality.cloud-stop"),
            ),
        )
}

fn cancelling_body() -> View {
    column()
        .w_full()
        .gap_3()
        .test_id("quality.cloud-cancelling")
        .child(
            row()
                .w_full()
                .items_center()
                .gap_2()
                .child(spinner_icon(14., || color(theme().ring)))
                .child(hint("quality.cloud_cancelling")),
        )
        .child(
            row().w_full().justify_end().child(
                secondary_button(tr("quality.stop"), stop)
                    .disabled(|| true)
                    .test_id("quality.cloud-stop"),
            ),
        )
}

fn refreshing_body(task: &CloudTestTask) -> View {
    column()
        .w_full()
        .gap_3()
        .test_id("quality.cloud-refreshing")
        .child(task_fields(task))
        .child(
            row()
                .w_full()
                .items_center()
                .gap_2()
                .child(spinner_icon(14., || color(theme().ring)))
                .child(hint("quality.cloud_refreshing")),
        )
        .child(
            row().w_full().justify_end().child(
                secondary_button(tr("modals.close"), close).test_id("quality.cloud-close-task"),
            ),
        )
}

fn task_body(task: &CloudTestTask) -> View {
    let refresh_task = task.clone();
    column()
        .w_full()
        .gap_3()
        .test_id("quality.cloud-task")
        .child(heading("quality.cloud_task_title"))
        .child(task_fields(task))
        .child(
            row()
                .w_full()
                .justify_end()
                .gap_2()
                .child(
                    secondary_button(tr("quality.cloud_refresh_status"), move || {
                        refresh(refresh_task.clone())
                    })
                    .test_id("quality.cloud-refresh"),
                )
                .child(
                    primary_button(tr("modals.close"), close).test_id("quality.cloud-close-task"),
                ),
        )
}

fn error_body(message: String) -> View {
    column()
        .w_full()
        .gap_3()
        .test_id("quality.cloud-error")
        .child(
            text(SharedString::from(message))
                .w_full()
                .text_size(px(12.))
                .line_height(LineHeight::Normal)
                .text_color(|| theme().destructive),
        )
        .child(
            row().w_full().justify_end().child(
                secondary_button(tr("modals.close"), close).test_id("quality.cloud-close-task"),
            ),
        )
}

fn unavailable_detail(reason: &CloudTestUnavailableReason) -> String {
    match reason {
        CloudTestUnavailableReason::NotConfigured => {
            nsh_core::t!("quality.cloud_unconfigured")
        }
        CloudTestUnavailableReason::AdapterUnsupported => {
            nsh_core::t!("quality.cloud_adapter_unsupported")
        }
        CloudTestUnavailableReason::CompatibleSdkTooNew { version, maximum } => {
            nsh_core::t!(
                "quality.cloud_sdk_unsupported",
                version = version.as_str(),
                maximum = *maximum
            )
        }
        CloudTestUnavailableReason::UnsupportedMode { mode } => {
            nsh_core::t!("quality.mode_unsupported", mode = mode.as_str())
        }
        CloudTestUnavailableReason::InvalidTarget => {
            nsh_core::t!("quality.cloud_target_unsupported")
        }
        CloudTestUnavailableReason::NoChecks => nsh_core::t!("quality.cloud_checks_required"),
        CloudTestUnavailableReason::NoDevices => nsh_core::t!("quality.cloud_no_devices"),
    }
}

fn permission_detail(issue: &CloudTestPermissionIssue) -> String {
    match issue {
        CloudTestPermissionIssue::AppNotRegistered { bundle } => {
            nsh_core::t!("quality.cloud_app_missing", bundle = bundle.as_str())
        }
        CloudTestPermissionIssue::MissingPermission { app_id } => {
            nsh_core::t!("quality.cloud_permission_missing", app = app_id.as_str())
        }
    }
}

fn preflight_body(preflight: &CloudTestPreflight) -> View {
    let mut body = column()
        .w_full()
        .gap_2()
        .test_id("quality.cloud-preflight")
        .child(scope_view(&preflight.scope));
    let mut footer = row()
        .w_full()
        .justify_end()
        .gap_2()
        .child(secondary_button(tr("modals.cancel"), close).test_id("quality.cloud-cancel"));
    match &preflight.state {
        CloudTestState::Ready { account, app, .. } => {
            body = body
                .child(notice(
                    "quality.cloud-ready",
                    nsh_core::t!("quality.cloud_account", account = account.as_str()).into(),
                    nsh_core::t!(
                        "quality.cloud_app",
                        app = format!("{} ({})", app.name, app.id)
                    )
                    .into(),
                ))
                .child(
                    text(tr("quality.cloud_confirm_notice"))
                        .test_id("quality.cloud-confirm-notice")
                        .w_full()
                        .text_size(px(11.5))
                        .line_height(LineHeight::Normal)
                        .text_color(|| theme().muted_foreground),
                );
            footer = footer.child(
                primary_icon_button(Lucide::Upload, tr("quality.cloud_confirm"), confirm)
                    .test_id("quality.cloud-confirm"),
            );
        }
        CloudTestState::SignedOut => {
            body = body.child(notice(
                "quality.cloud-signed-out",
                nsh_core::t!("quality.cloud_signed_out_title").into(),
                nsh_core::t!("quality.cloud_signed_out").into(),
            ));
            footer = footer.child(
                primary_button(tr("quality.cloud_sign_in"), || spawn_preflight(true, None))
                    .test_id("quality.cloud-sign-in"),
            );
        }
        CloudTestState::PermissionDenied(issue) => {
            body = body.child(notice(
                "quality.cloud-permission",
                nsh_core::t!("quality.cloud_permission_title").into(),
                permission_detail(issue).into(),
            ));
            footer = footer
                .child(
                    secondary_button(tr("quality.cloud_open_clouddev"), open_clouddev)
                        .test_id("quality.cloud-open-clouddev"),
                )
                .child(
                    secondary_button(tr("quality.cloud_refresh"), || spawn_preflight(false, None))
                        .test_id("quality.cloud-refresh-state"),
                );
        }
        CloudTestState::Unavailable(reason) => {
            let title = match reason {
                CloudTestUnavailableReason::NotConfigured => {
                    nsh_core::t!("quality.cloud_unconfigured_title")
                }
                _ => nsh_core::t!("quality.cloud_unavailable_title"),
            };
            body = body.child(notice(
                "quality.cloud-unavailable",
                title.into(),
                unavailable_detail(reason).into(),
            ));
            match reason {
                CloudTestUnavailableReason::NotConfigured => {
                    footer = footer.child(
                        primary_button(tr("quality.cloud_configure"), configure)
                            .test_id("quality.cloud-configure"),
                    );
                }
                CloudTestUnavailableReason::AdapterUnsupported => {
                    footer = footer
                        .child(
                            secondary_button(tr("quality.cloud_configure"), configure)
                                .test_id("quality.cloud-configure"),
                        )
                        .child(
                            secondary_button(tr("quality.cloud_refresh"), || {
                                spawn_preflight(false, None)
                            })
                            .test_id("quality.cloud-refresh-state"),
                        );
                }
                CloudTestUnavailableReason::NoDevices => {
                    footer = footer.child(
                        secondary_button(tr("quality.cloud_refresh"), || {
                            spawn_preflight(false, None)
                        })
                        .test_id("quality.cloud-refresh-state"),
                    );
                }
                CloudTestUnavailableReason::CompatibleSdkTooNew { .. }
                | CloudTestUnavailableReason::UnsupportedMode { .. }
                | CloudTestUnavailableReason::InvalidTarget
                | CloudTestUnavailableReason::NoChecks => {}
            }
        }
    }
    body.child(footer)
}

pub(super) fn home() -> impl IntoElement {
    let opener = element_ref();
    dynamic(move || {
        let latest = state().with(|s| s.cloud.tasks.first().cloned());
        let mut card = column()
            .w_full()
            .p_2()
            .gap_1()
            .rounded(px(6.))
            .border_1()
            .border_color(|| theme().border)
            .bg(|| theme().card)
            .test_id("quality.cloud-card")
            .child(
                row()
                    .w_full()
                    .justify_between()
                    .child(heading("quality.cloud_title"))
                    .child(lucide_icon(Lucide::Cloud, 16., || {
                        color(theme().muted_foreground)
                    })),
            )
            .child(hint("quality.cloud_description"))
            .child(
                row().w_full().child(
                    primary_icon_button(Lucide::Cloud, tr("quality.cloud_action"), move || {
                        open(opener)
                    })
                    .element_ref(&opener)
                    .disabled(busy)
                    .test_id("quality.cloud-open"),
                ),
            );
        if let Some(task) = latest {
            let view_task = task.clone();
            let status = nsh_core::t!(status_key(task.status));
            let label = nsh_core::t!(
                "quality.cloud_latest",
                id = task.id.as_str(),
                status = status.as_str()
            );
            card = card.child(
                row()
                    .w_full()
                    .items_center()
                    .gap_2()
                    .test_id("quality.cloud-latest")
                    .child(
                        text(SharedString::from(label))
                            .flex_1()
                            .min_w(px(0.))
                            .truncate()
                            .text_size(px(12.))
                            .text_color(|| theme().muted_foreground),
                    )
                    .child(
                        secondary_button(tr("quality.cloud_view_status"), move || {
                            state().update(|s| {
                                s.cloud.dialog = Some(CloudStep::Task(view_task.clone()));
                            });
                        })
                        .test_id("quality.cloud-view-status"),
                    ),
            );
        }
        card.into_element()
    })
}

pub(super) fn dialog() -> impl IntoElement {
    crate::modals::dismiss_on_escape(close);
    modal_backdrop(
        tr("quality.cloud_title"),
        modal_shell(560.)
            .test_id("quality.cloud-dialog")
            .child(
                row()
                    .w_full()
                    .items_center()
                    .gap_2()
                    .child(lucide_icon(Lucide::Cloud, 16., || color(theme().primary)))
                    .child(
                        text(tr("quality.cloud_title"))
                            .flex_1()
                            .text_size(px(14.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(|| theme().foreground),
                    )
                    .child(
                        icon_button(Lucide::X, tr("tab_menu.close"), || false, close)
                            .test_id("quality.cloud-close"),
                    ),
            )
            .child(dynamic(|| {
                let step = state().with(|s| s.cloud.dialog.clone());
                match step {
                    None => view().into_element(),
                    Some(CloudStep::Loading) => {
                        loading_body("quality.cloud_checking").into_element()
                    }
                    Some(CloudStep::SigningIn) => {
                        loading_body("quality.cloud_signing_in").into_element()
                    }
                    Some(CloudStep::Preflight(preflight)) => {
                        preflight_body(&preflight).into_element()
                    }
                    Some(CloudStep::Starting) => starting_body().into_element(),
                    Some(CloudStep::Cancelling) => cancelling_body().into_element(),
                    Some(CloudStep::Refreshing(task)) => refreshing_body(&task).into_element(),
                    Some(CloudStep::Task(task)) => task_body(&task).into_element(),
                    Some(CloudStep::Error(message)) => error_body(message).into_element(),
                }
            })),
    )
}
