//! AppAnalyzer remote real-device selection. The picker reads a host-owned
//! provider state and only offers devices returned by that provider. A remote
//! selection is private to AppAnalyzer and never changes the toolbar target.
use super::*;
use crate::{
    controls::{modal_backdrop, modal_shell, primary_button, spinner_icon, status_pill},
    i18n::tr_string,
};
use nsh_core::LineHeight;
use open_deveco_core::{
    CloudTestDevice, CloudTestPermissionIssue, CloudTestState, CloudTestUnavailableReason,
};

#[derive(Clone, Default)]
pub(super) struct RemoteUi {
    dialog: bool,
    token: Option<Arc<AtomicBool>>,
    signing_in: bool,
    state: Option<CloudTestState>,
    selected: Option<CloudTestDevice>,
    filter: String,
    error: Option<String>,
    opener: Option<ElementRef>,
}

pub(super) fn cancel() {
    state().update(|s| {
        if let Some(token) = &s.remote.token {
            token.store(true, Ordering::Release);
        }
    });
}

pub(super) fn dialog_open() -> bool {
    state().with(|s| s.remote.dialog)
}

pub(super) fn selected_device() -> Option<CloudTestDevice> {
    state().with(|s| s.remote.selected.clone())
}

fn refreshing() -> bool {
    state().with(|s| s.remote.token.is_some())
}

fn restore_focus(opener: Option<ElementRef>) {
    if let Some(opener) = opener {
        crate::projects::after_render(move || opener.focus());
    }
}

fn close() {
    let opener = state().with_untracked(|s| s.remote.opener);
    state().update(|s| {
        if let Some(token) = &s.remote.token {
            token.store(true, Ordering::Release);
        }
        s.remote.token = None;
        s.remote.signing_in = false;
        s.remote.dialog = false;
    });
    restore_focus(opener);
}

fn dismiss() {
    state().update(|s| {
        if let Some(token) = &s.remote.token {
            token.store(true, Ordering::Release);
        }
        s.remote.token = None;
        s.remote.signing_in = false;
        s.remote.dialog = false;
    });
}

fn configure() {
    dismiss();
    store::select_settings_page(store::SettingsPage::Build);
}

fn open_clouddev() {
    dismiss();
    store::dock::ensure_tool(store::LeftToolTab::Cloud);
}

fn apply_result(s: &mut State, token: &Arc<AtomicBool>, result: Result<CloudTestState, String>) {
    if !s
        .remote
        .token
        .as_ref()
        .is_some_and(|current| Arc::ptr_eq(current, token))
    {
        return;
    }
    let cancelled = token.load(Ordering::Acquire);
    s.remote.token = None;
    s.remote.signing_in = false;
    if cancelled {
        return;
    }
    match result {
        Ok(next) => {
            if let Some(selected) = &s.remote.selected {
                let available = match &next {
                    CloudTestState::Ready { devices, .. } => {
                        devices.iter().any(|device| device.id == selected.id)
                    }
                    _ => false,
                };
                if !available {
                    s.remote.selected = None;
                }
            }
            s.remote.state = Some(next);
            s.remote.error = None;
        }
        Err(error) => {
            s.remote.state = None;
            s.remote.error = Some(error);
        }
    }
}

fn fetch(open_dialog: bool, opener: Option<ElementRef>) {
    let current_token = state().with(|s| s.remote.token.clone());
    if current_token.is_some() {
        if open_dialog {
            state().update(|s| {
                if let Some(opener) = opener {
                    s.remote.opener = Some(opener);
                }
                s.remote.dialog = true;
            });
        }
        return;
    }
    if open_dialog && busy() {
        return;
    }
    let bundle = config::active_bundle_name();
    let services = app_services();
    let token = Arc::new(AtomicBool::new(false));
    let task = token.clone();
    let ui = state();
    ui.update(|s| {
        if let Some(opener) = opener {
            s.remote.opener = Some(opener);
        }
        if open_dialog {
            s.remote.dialog = true;
        }
        s.remote.token = Some(token.clone());
        s.remote.signing_in = false;
        s.remote.error = None;
    });
    crate::plugins::background_task(
        move |_| {
            services
                .tests
                .remote_real_device_state(&bundle, &task)
                .map_err(|error| error.to_string())
        },
        move |result| {
            ui.update(|s| apply_result(s, &token, result));
        },
    );
}

pub(super) fn open(opener: ElementRef) {
    fetch(true, Some(opener));
}

pub(super) fn refresh() {
    fetch(false, None);
}

fn sign_in() {
    if state().with(|s| s.remote.token.is_some()) {
        return;
    }
    let bundle = config::active_bundle_name();
    let services = app_services();
    let token = Arc::new(AtomicBool::new(false));
    let task = token.clone();
    let ui = state();
    ui.update(|s| {
        s.remote.token = Some(token.clone());
        s.remote.signing_in = true;
        s.remote.error = None;
    });
    crate::plugins::background_task(
        move |_| {
            services
                .tests
                .remote_real_device_sign_in(&task)
                .map_err(|error| error.to_string())?;
            if task.load(Ordering::Acquire) {
                return Err(String::new());
            }
            services
                .tests
                .remote_real_device_state(&bundle, &task)
                .map_err(|error| error.to_string())
        },
        move |result| {
            ui.update(|s| apply_result(s, &token, result));
        },
    );
}

fn select(device: CloudTestDevice) {
    let opener = state().with_untracked(|s| s.remote.opener);
    state().update(|s| {
        s.remote.selected = Some(device);
        s.remote.dialog = false;
        s.remote.error = None;
    });
    restore_focus(opener);
}

pub(super) fn clear_selection() {
    state().update(|s| s.remote.selected = None);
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

fn matches_filter(device: &CloudTestDevice, query: &str) -> bool {
    let query = query.trim().to_lowercase();
    if query.is_empty() {
        return true;
    }
    device.name.to_lowercase().contains(&query)
        || device.id.to_lowercase().contains(&query)
        || device.device_type.to_lowercase().contains(&query)
        || device
            .api
            .is_some_and(|api| api.to_string().contains(&query))
}

fn trigger_label() -> SharedString {
    state().with(|s| {
        let remote = &s.remote;
        if let Some(device) = &remote.selected {
            let label = device_label(device);
            return nsh_core::t!("quality.remote_label_selected", device = label.as_str()).into();
        }
        match &remote.state {
            Some(CloudTestState::Ready { devices, .. }) if devices.is_empty() => {
                nsh_core::t!("quality.remote_label_none").into()
            }
            Some(CloudTestState::Ready { devices, .. }) => {
                nsh_core::t!("quality.remote_label_ready", count = devices.len()).into()
            }
            Some(CloudTestState::SignedOut) => {
                nsh_core::t!("quality.remote_label_signed_out").into()
            }
            Some(CloudTestState::PermissionDenied(_)) => {
                nsh_core::t!("quality.remote_label_permission").into()
            }
            Some(CloudTestState::Unavailable(CloudTestUnavailableReason::NotConfigured)) => {
                nsh_core::t!("quality.remote_label_unconfigured").into()
            }
            Some(CloudTestState::Unavailable(_)) => {
                nsh_core::t!("quality.remote_label_unavailable").into()
            }
            None => nsh_core::t!("quality.remote_device").into(),
        }
    })
}

pub(super) fn selector() -> impl IntoElement {
    let opener = element_ref();
    column()
        .w_full()
        .gap_1()
        .child(
            row()
                .child(
                    secondary_icon_button(Lucide::Cloud, trigger_label, move || open(opener))
                        .element_ref(&opener)
                        .test_id("quality.remote-open"),
                )
                .child(
                    icon_button(
                        Lucide::RefreshCw,
                        tr("quality.remote_refresh"),
                        refreshing,
                        refresh,
                    )
                    .test_id("quality.remote-refresh"),
                )
                .child(when(
                    || state().with(|s| s.remote.selected.is_some()),
                    || {
                        icon_button(
                            Lucide::X,
                            tr("quality.remote_clear"),
                            || false,
                            clear_selection,
                        )
                        .test_id("quality.remote-clear")
                    },
                )),
        )
        .child(when(
            || state().with(|s| s.remote.selected.is_some()),
            || hint("quality.remote_selected_hint"),
        ))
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

fn unavailable_detail(reason: &CloudTestUnavailableReason) -> String {
    match reason {
        CloudTestUnavailableReason::NotConfigured => nsh_core::t!("quality.remote_unconfigured"),
        CloudTestUnavailableReason::AdapterUnsupported => {
            nsh_core::t!("quality.remote_adapter_unsupported")
        }
        CloudTestUnavailableReason::NoDevices => nsh_core::t!("quality.remote_empty"),
        _ => nsh_core::t!("quality.remote_unavailable"),
    }
}

fn permission_detail(issue: &CloudTestPermissionIssue) -> String {
    match issue {
        CloudTestPermissionIssue::AppNotRegistered { bundle } => {
            nsh_core::t!("quality.remote_permission_app", bundle = bundle.as_str())
        }
        CloudTestPermissionIssue::MissingPermission { app_id } => {
            nsh_core::t!("quality.remote_permission_missing", app = app_id.as_str())
        }
    }
}

fn loading_body(signing_in: bool) -> View {
    let key = if signing_in {
        "quality.remote_signing_in"
    } else {
        "quality.remote_loading"
    };
    column()
        .w_full()
        .gap_3()
        .test_id("quality.remote-loading")
        .child(
            row()
                .w_full()
                .items_center()
                .gap_2()
                .child(spinner_icon(14., || color(theme().ring)))
                .child(hint(key)),
        )
        .child(
            row().w_full().justify_end().gap_2().child(
                secondary_button(tr("modals.cancel"), close).test_id("quality.remote-cancel"),
            ),
        )
}

fn error_body(message: String) -> View {
    column()
        .w_full()
        .gap_3()
        .test_id("quality.remote-error")
        .child(
            text(SharedString::from(nsh_core::t!(
                "quality.remote_query_failed",
                error = message.as_str()
            )))
            .w_full()
            .text_size(px(12.))
            .line_height(LineHeight::Normal)
            .text_color(|| theme().destructive),
        )
        .child(
            row()
                .w_full()
                .justify_end()
                .gap_2()
                .child(
                    secondary_button(tr("modals.cancel"), close).test_id("quality.remote-cancel"),
                )
                .child(
                    primary_button(tr("quality.remote_refresh"), refresh)
                        .test_id("quality.remote-dialog-refresh"),
                ),
        )
}

fn ready_device_list() -> AnyElement {
    dynamic(|| {
        let (current, filter, selected) = state().with(|s| {
            (
                s.remote.state.clone(),
                s.remote.filter.clone(),
                s.remote.selected.clone(),
            )
        });
        let devices = match current {
            Some(CloudTestState::Ready { devices, .. }) => devices,
            _ => Vec::new(),
        };
        let filtered: Vec<CloudTestDevice> = devices
            .iter()
            .filter(|device| matches_filter(device, &filter))
            .cloned()
            .collect();
        if devices.is_empty() {
            return notice(
                "quality.remote-empty",
                nsh_core::t!("quality.remote_empty_title").into(),
                nsh_core::t!("quality.remote_empty").into(),
            )
            .into_element();
        }
        if filtered.is_empty() {
            return text(SharedString::from(nsh_core::t!(
                "quality.remote_no_match",
                query = filter.trim()
            )))
            .test_id("quality.remote-no-match")
            .w_full()
            .text_size(px(12.))
            .text_color(|| theme().muted_foreground)
            .into_element();
        }
        let mut list = column().w_full().gap_1().test_id("quality.remote-list");
        for device in filtered {
            let label = device_label(&device);
            let test_id = format!("quality.remote-device-{}", device.id);
            let next = device.clone();
            let is_selected = selected
                .as_ref()
                .is_some_and(|selected| selected.id == device.id);
            list = list.child(
                button()
                    .w_full()
                    .px_2()
                    .py_1p5()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .rounded(px(4.))
                    .border_1()
                    .border_color(|| theme().border)
                    .bg(|| theme().card)
                    .hover(|s| s.bg(|| theme().accent))
                    .on_press(move || select(next.clone()))
                    .test_id(&test_id)
                    .child(
                        text(SharedString::from(label))
                            .flex_1()
                            .min_w(px(0.))
                            .truncate()
                            .text_size(px(12.5))
                            .text_color(|| theme().foreground),
                    )
                    .child(
                        text(tr(if is_selected {
                            "quality.remote_status_selected"
                        } else {
                            "quality.remote_status_remote"
                        }))
                        .flex_shrink_0()
                        .text_size(px(11.5))
                        .text_color(|| theme().muted_foreground),
                    ),
            );
        }
        list.into_element()
    })
}

fn ready_region() -> impl IntoElement {
    column()
        .w_full()
        .gap_3()
        .test_id("quality.remote-ready")
        .child(
            row()
                .w_full()
                .items_center()
                .gap_1()
                .child(status_pill(tr("quality.remote_status_remote")))
                .child(status_pill(tr("quality.remote_status_connected")))
                .child(
                    text(|| {
                        SharedString::from(state().with(|s| match &s.remote.state {
                            Some(CloudTestState::Ready { account, .. }) => {
                                nsh_core::t!("quality.remote_account", account = account.as_str())
                            }
                            _ => String::new(),
                        }))
                    })
                    .flex_1()
                    .min_w(px(0.))
                    .truncate()
                    .text_size(px(12.))
                    .text_color(|| theme().muted_foreground)
                    .test_id("quality.remote-account"),
                ),
        )
        .child(
            text_field()
                .w_full()
                .test_id("quality.remote-filter")
                .placeholder(tr_string("quality.remote_filter"))
                .value(move || state().with(|s| s.remote.filter.clone()))
                .on_change(|value: &str| {
                    state().update(|s| s.remote.filter = value.to_owned());
                }),
        )
        .child(dynamic(|| {
            let selected = state().with(|s| s.remote.selected.clone());
            let Some(selected) = selected else {
                return view().into_element();
            };
            let label = device_label(&selected);
            row()
                .w_full()
                .items_center()
                .gap_2()
                .p_2()
                .rounded(px(4.))
                .border_1()
                .border_color(|| theme().primary)
                .bg(|| theme().muted)
                .test_id("quality.remote-selected")
                .child(
                    text(SharedString::from(nsh_core::t!(
                        "quality.remote_selected",
                        device = label.as_str()
                    )))
                    .flex_1()
                    .min_w(px(0.))
                    .truncate()
                    .text_size(px(12.))
                    .text_color(|| theme().foreground),
                )
                .child(
                    secondary_button(tr("quality.remote_clear"), clear_selection)
                        .test_id("quality.remote-dialog-clear"),
                )
                .into_element()
        }))
        .child(ready_device_list())
        .child(when(
            || state().with(|s| s.remote.selected.is_some()),
            || hint("quality.remote_selected_hint"),
        ))
        .child(
            row()
                .w_full()
                .justify_end()
                .gap_2()
                .child(
                    secondary_button(tr("modals.cancel"), close).test_id("quality.remote-cancel"),
                )
                .child(
                    secondary_button(tr("quality.remote_refresh"), refresh)
                        .test_id("quality.remote-dialog-refresh"),
                ),
        )
}

fn signed_out_region() -> impl IntoElement {
    column()
        .w_full()
        .gap_3()
        .test_id("quality.remote-signed-out")
        .child(
            row()
                .w_full()
                .items_center()
                .gap_1()
                .child(status_pill(tr("quality.remote_status_remote")))
                .child(status_pill(tr("quality.remote_status_auth"))),
        )
        .child(notice(
            "quality.remote-signed-out",
            nsh_core::t!("quality.remote_signed_out_title").into(),
            nsh_core::t!("quality.remote_signed_out").into(),
        ))
        .child(
            row()
                .w_full()
                .justify_end()
                .gap_2()
                .child(
                    secondary_button(tr("modals.cancel"), close).test_id("quality.remote-cancel"),
                )
                .child(
                    primary_button(tr("quality.remote_sign_in"), sign_in)
                        .test_id("quality.remote-sign-in"),
                ),
        )
}

fn permission_region() -> impl IntoElement {
    dynamic(|| {
        let issue = state().with(|s| match &s.remote.state {
            Some(CloudTestState::PermissionDenied(issue)) => Some(issue.clone()),
            _ => None,
        });
        let Some(issue) = issue else {
            return view().into_element();
        };
        column()
            .w_full()
            .gap_3()
            .child(
                row()
                    .w_full()
                    .items_center()
                    .gap_1()
                    .child(status_pill(tr("quality.remote_status_remote")))
                    .child(status_pill(tr("quality.remote_status_auth"))),
            )
            .child(notice(
                "quality.remote-permission",
                nsh_core::t!("quality.remote_permission_title").into(),
                permission_detail(&issue).into(),
            ))
            .child(
                row()
                    .w_full()
                    .justify_end()
                    .gap_2()
                    .child(
                        secondary_button(tr("modals.cancel"), close)
                            .test_id("quality.remote-cancel"),
                    )
                    .child(
                        secondary_button(tr("quality.remote_open_clouddev"), open_clouddev)
                            .test_id("quality.remote-open-clouddev"),
                    )
                    .child(
                        secondary_button(tr("quality.remote_refresh"), refresh)
                            .test_id("quality.remote-dialog-refresh"),
                    ),
            )
            .into_element()
    })
}

fn unavailable_region() -> impl IntoElement {
    dynamic(|| {
        let reason = state().with(|s| match &s.remote.state {
            Some(CloudTestState::Unavailable(reason)) => Some(reason.clone()),
            _ => None,
        });
        let Some(reason) = reason else {
            return view().into_element();
        };
        let title = match reason {
            CloudTestUnavailableReason::NotConfigured => {
                nsh_core::t!("quality.remote_unconfigured_title")
            }
            _ => nsh_core::t!("quality.remote_unavailable_title"),
        };
        let mut footer =
            row().w_full().justify_end().gap_2().child(
                secondary_button(tr("modals.cancel"), close).test_id("quality.remote-cancel"),
            );
        match reason {
            CloudTestUnavailableReason::NotConfigured => {
                footer = footer.child(
                    primary_button(tr("quality.remote_configure"), configure)
                        .test_id("quality.remote-configure"),
                );
            }
            CloudTestUnavailableReason::AdapterUnsupported => {
                footer = footer
                    .child(
                        secondary_button(tr("quality.remote_configure"), configure)
                            .test_id("quality.remote-configure"),
                    )
                    .child(
                        secondary_button(tr("quality.remote_refresh"), refresh)
                            .test_id("quality.remote-dialog-refresh"),
                    );
            }
            _ => {
                footer = footer.child(
                    secondary_button(tr("quality.remote_refresh"), refresh)
                        .test_id("quality.remote-dialog-refresh"),
                );
            }
        }
        column()
            .w_full()
            .gap_3()
            .child(notice(
                "quality.remote-unavailable",
                title.into(),
                unavailable_detail(&reason).into(),
            ))
            .child(footer)
            .into_element()
    })
}

fn loading_region() -> impl IntoElement {
    dynamic(|| loading_body(state().with(|s| s.remote.signing_in)).into_element())
}

fn error_region() -> impl IntoElement {
    dynamic(|| {
        let error = state().with(|s| s.remote.error.clone()).unwrap_or_default();
        error_body(error).into_element()
    })
}

fn is_loading() -> bool {
    state().with(|s| {
        s.remote.token.is_some() || (s.remote.error.is_none() && s.remote.state.is_none())
    })
}

fn is_error() -> bool {
    state().with(|s| s.remote.token.is_none() && s.remote.error.is_some())
}

fn is_ready() -> bool {
    state().with(|s| {
        s.remote.token.is_none()
            && s.remote.error.is_none()
            && matches!(s.remote.state, Some(CloudTestState::Ready { .. }))
    })
}

fn is_signed_out() -> bool {
    state().with(|s| {
        s.remote.token.is_none()
            && s.remote.error.is_none()
            && matches!(s.remote.state, Some(CloudTestState::SignedOut))
    })
}

fn is_permission_denied() -> bool {
    state().with(|s| {
        s.remote.token.is_none()
            && s.remote.error.is_none()
            && matches!(s.remote.state, Some(CloudTestState::PermissionDenied(_)))
    })
}

fn is_unavailable() -> bool {
    state().with(|s| {
        s.remote.token.is_none()
            && s.remote.error.is_none()
            && matches!(s.remote.state, Some(CloudTestState::Unavailable(_)))
    })
}

pub(super) fn dialog() -> impl IntoElement {
    crate::modals::dismiss_on_escape(close);
    modal_backdrop(
        tr("quality.remote_title"),
        modal_shell(540.)
            .test_id("quality.remote-dialog")
            .child(
                row()
                    .w_full()
                    .items_center()
                    .gap_2()
                    .child(lucide_icon(Lucide::Cloud, 16., || color(theme().primary)))
                    .child(
                        text(tr("quality.remote_title"))
                            .flex_1()
                            .text_size(px(14.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(|| theme().foreground),
                    )
                    .child(
                        icon_button(Lucide::X, tr("tab_menu.close"), || false, close)
                            .test_id("quality.remote-close"),
                    ),
            )
            .child(hint("quality.remote_description"))
            .child(when(is_loading, loading_region))
            .child(when(is_error, error_region))
            .child(when(is_ready, ready_region))
            .child(when(is_signed_out, signed_out_region))
            .child(when(is_permission_denied, permission_region))
            .child(when(is_unavailable, unavailable_region)),
    )
}
