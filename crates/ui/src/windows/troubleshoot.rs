//! Connection Assistant. Only an explicit confirmation can restart the server.
use super::{tool_window, window_title_bar};
use crate::{
    controls::{button, item_background, primary_button, secondary_button},
    i18n::{tr, tr_string},
    icons::Lucide,
    services::app_services,
    store,
};
use nsh_base::theme;
use nsh_core::{desktop::WindowKind, prelude::*};
use open_deveco_core::{DeviceState, HdcCheck, HdcStep, HealthStatus};
use std::{
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::Duration,
};

const STEPS: [(HdcStep, &str); 3] = [
    (HdcStep::Executable, "connection.client"),
    (HdcStep::Server, "connection.server"),
    (HdcStep::Targets, "connection.targets"),
];

#[derive(Default, Clone)]
struct Assistant {
    open: bool,
    checks: Vec<HdcCheck>,
    details: bool,
    confirm: bool,
    selection: Option<String>,
    task: Option<Rc<Task>>,
    failed: bool,
}

struct Task {
    stop: Arc<AtomicBool>,
    events: mpsc::Receiver<Event>,
}
impl Drop for Task {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
    }
}
enum Event {
    Result(HdcCheck),
    Finished,
    Failed,
}

fn state() -> Signal<Assistant> {
    crate::projects::local()
}
pub(crate) fn is_open() -> bool {
    state().with(|a| a.open)
}
fn busy() -> bool {
    state().with(|a| a.task.is_some())
}
fn close() {
    state().set(Assistant::default())
}
pub(crate) fn open() {
    if is_open() {
        return;
    }
    state().set(Assistant {
        open: true,
        ..Default::default()
    });
    start(false);
}

fn start(restart: bool) {
    if busy() || !is_open() {
        return;
    }
    let services = app_services();
    let tools = store::current_toolchain();
    let stop = Arc::new(AtomicBool::new(false));
    let (tx, events) = mpsc::channel();
    state().update(|s| {
        s.confirm = false;
        s.selection = None;
        s.failed = false;
        s.checks.clear();
        s.task = Some(Rc::new(Task {
            stop: stop.clone(),
            events,
        }));
    });
    std::thread::spawn(move || {
        let service = services.device;
        if restart {
            service.configure_toolchain(&tools);
            if stop.load(Ordering::Acquire) || service.restart_hdc().is_err() {
                let _ = tx.send(Event::Failed);
                return;
            }
        }
        for (step, _) in STEPS {
            if stop.load(Ordering::Acquire) {
                return;
            }
            let Ok(check) = service.check_hdc(&tools, step, &stop) else {
                let _ = tx.send(Event::Failed);
                return;
            };
            let passed = check.status == HealthStatus::Passed;
            if tx.send(Event::Result(check)).is_err() {
                return;
            }
            if !passed {
                break;
            }
        }
        let _ = tx.send(Event::Finished);
    });
}

fn targets_ready(checks: &[HdcCheck]) -> bool {
    checks.len() == STEPS.len()
        && checks.last().is_some_and(|check| {
            matches!(
                check.status,
                HealthStatus::Passed | HealthStatus::Missing | HealthStatus::Incomplete
            )
        })
}

fn poll() {
    let Some(task) = state().with_untracked(|s| s.task.clone()) else {
        return;
    };
    loop {
        let event = match task.events.try_recv() {
            Ok(e) => e,
            Err(mpsc::TryRecvError::Empty) => return,
            Err(mpsc::TryRecvError::Disconnected) => Event::Failed,
        };
        match event {
            Event::Result(check) => state().update(|s| s.checks.push(check)),
            Event::Finished | Event::Failed => {
                let ready = !matches!(event, Event::Failed)
                    && state().with_untracked(|s| targets_ready(&s.checks));
                state().update(|s| {
                    s.task = None;
                    s.failed = matches!(event, Event::Failed);
                    s.details |= !ready;
                });
                if ready {
                    store::refresh_devices()
                }
                return;
            }
        }
    }
}

fn advice(status: HealthStatus, index: usize) -> &'static str {
    match status {
        HealthStatus::Passed => "connection.passed",
        HealthStatus::InUse => "connection.port",
        HealthStatus::Unavailable => "connection.permission",
        HealthStatus::TimedOut => "connection.timeout",
        HealthStatus::Incomplete => "connection.authorize",
        _ if index == 0 => "connection.path",
        _ if index == 1 => "connection.restart_tip",
        HealthStatus::Missing => "connection.none",
        _ => "connection.failed",
    }
}
fn hint(key: &'static str) -> impl IntoElement {
    text(tr(key))
        .w_full()
        .text_size(px(12.))
        .text_color(|| theme().muted_foreground)
}
fn link(
    id: &'static str,
    key: &'static str,
    action: impl Fn() + 'static,
) -> nsh_base::ButtonElement {
    button()
        .test_id(id)
        .on_press(action)
        .h(px(23.))
        .px_1()
        .justify_center()
        .rounded(px(3.))
        .hover(|s| s.bg(|| theme().accent))
        .child(text(tr(key)).text_size(px(13.)).text_color(|| theme().ring))
}

fn list(s: &Assistant) -> View {
    let mut rows = view().w_full().flex_col();
    for (online, group) in [
        (true, "connection.available"),
        (false, "connection.unavailable"),
    ] {
        rows = rows.child(
            view()
                .w_full()
                .h(px(22.))
                .px_2()
                .justify_center()
                .bg(|| theme().sidebar)
                .child(
                    text(tr(group))
                        .text_size(px(12.))
                        .text_color(|| theme().muted_foreground),
                ),
        );
        let mut count = 0;
        for d in s
            .checks
            .iter()
            .flat_map(|c| &c.devices)
            .filter(|d| (d.state == DeviceState::Online) == online)
        {
            count += 1;
            let id = d.id.clone();
            let name = id.clone();
            let key = match d.state {
                DeviceState::Unauthorized => "connection.unauthorized",
                _ => "connection.offline",
            };
            rows = rows.child(
                button()
                    .w_full()
                    .h(px(20.))
                    .pl(px(20.))
                    .flex_row()
                    .gap_2()
                    .items_center()
                    .disabled(!online)
                    .bg(move || {
                        item_background(
                            state().with(|s| s.selection.as_ref() == Some(&name)),
                            false,
                        )
                    })
                    .hover(|s| s.bg(|| theme().accent))
                    .on_press(move || state().update(|s| s.selection = Some(id.clone())))
                    .child(text(d.name.clone()).text_size(px(13.)).truncate())
                    .child((!online).then(|| {
                        text(tr(key))
                            .text_size(px(12.))
                            .text_color(|| theme().muted_foreground)
                    })),
            );
        }
        if count == 0 && s.task.is_none() {
            rows = rows.child(
                view()
                    .pl(px(20.))
                    .h(px(20.))
                    .justify_center()
                    .child(hint("connection.none")),
            );
        }
    }
    rows
}

fn details(s: &Assistant) -> View {
    let mut rows = view().w_full().flex_col().gap_1().p_2();
    for (i, (_, key)) in STEPS.into_iter().enumerate() {
        rows = rows.child(
            text(tr(key))
                .text_size(px(13.))
                .font_weight(FontWeight::MEDIUM),
        );
        let Some(check) = s.checks.get(i) else {
            rows = rows.child(hint(
                if !s.failed && s.task.is_some() && i == s.checks.len() {
                    "connection.scanning"
                } else {
                    "connection.pending"
                },
            ));
            continue;
        };
        rows = rows.child(hint(advice(check.status, i)));
        if i == 0
            && let Some(path) = &check.path
        {
            rows = rows.child(text(path.display().to_string()).text_size(px(12.)).w_full());
        }
        if !check.detail.is_empty() {
            rows = rows.child(text(check.detail.clone()).w_full().text_size(px(12.)));
        }
    }
    rows.child(hint("connection.wifi"))
}

fn panel() -> impl IntoElement {
    crate::modals::dismiss_on_escape(|| {
        if state().with_untracked(|s| s.confirm) {
            state().update(|s| s.confirm = false)
        } else {
            close()
        }
    });
    let _timer = set_interval(Duration::from_millis(80), poll);
    let scan = || start(false);
    let content = view()
        .w_full()
        .min_h(px(0.))
        .flex_1()
        .flex_col()
        .px(px(20.))
        .pb(px(12.))
        .pt_2()
        .child(
            view()
                .w_full()
                .flex_row()
                .items_center()
                .h(px(26.))
                .gap_2()
                .child(
                    text(tr("connection.list"))
                        .text_size(px(14.))
                        .font_weight(FontWeight::MEDIUM),
                )
                .child(when(busy, || {
                    text(tr("connection.scanning"))
                        .text_color(|| theme().muted_foreground)
                        .text_size(px(12.))
                }))
                .child(view().flex_1())
                .child(link("hdc-rescan", "connection.rescan", scan).disabled(busy)),
        )
        .child(
            view()
                .w_full()
                .flex_1()
                .min_h(px(0.))
                .border_1()
                .border_color(|| theme().border)
                .bg(|| theme().background)
                .flex_col()
                .child(scroll().w_full().min_h(px(0.)).flex_1().child(dynamic(|| {
                    state().with(|s| if s.details { details(s) } else { list(s) })
                })))
                .child(
                    view().w_full().p_2().child(
                        when(|| state().with(|s| s.failed), || hint("connection.failed"))
                            .otherwise(|| hint("connection.cable")),
                    ),
                ),
        )
        .child(
            when(
                || state().with(|s| s.confirm),
                || {
                    view()
                        .flex_row()
                        .w_full()
                        .items_center()
                        .gap_1()
                        .py_1()
                        .child(view().flex_1().child(hint("device_tools.restart_warning")))
                        .child(
                            secondary_button(tr("modals.cancel"), || {
                                state().update(|s| s.confirm = false)
                            })
                            .test_id("hdc-cancel-restart"),
                        )
                        .child(
                            primary_button(tr("device_tools.restart"), || start(true))
                                .test_id("hdc-confirm"),
                        )
                },
            )
            .otherwise(|| {
                view()
                    .w_full()
                    .flex_row()
                    .items_center()
                    .flex_wrap()
                    .gap_1()
                    .py_1()
                    .child(text(tr("connection.missing")).text_size(px(13.)))
                    .child(
                        link("hdc-restart", "connection.restart", || {
                            state().update(|s| s.confirm = true)
                        })
                        .disabled(busy),
                    )
                    .child(link("hdc-help", "connection.faq", || {
                        state().update(|s| s.details = !s.details)
                    }))
            }),
        )
        .child(
            view()
                .w_full()
                .flex_row()
                .items_center()
                .gap_2()
                .pt_1()
                .child(link("hdc-tools", "connection.tools", || {
                    close();
                    store::open_toolchain_settings();
                }))
                .child(link("hdc-diagnostics", "health.title", || {
                    close();
                    crate::welcome::show_diagnostics();
                }))
                .child(view().flex_1())
                .child(secondary_button(tr("modals.cancel"), close).min_w(px(72.)))
                .child(
                    primary_button(tr("modals.ok"), || {
                        if let Some(id) = state().with_untracked(|s| s.selection.clone()) {
                            store::select_device(id)
                        }
                        close()
                    })
                    .min_w(px(72.))
                    .test_id("hdc-ok"),
                ),
        );
    view()
        .size_full()
        .flex_col()
        .bg(|| theme().sidebar)
        .text_color(|| theme().foreground)
        .child(window_title_bar(
            Lucide::Wrench,
            tr("connection.title"),
            None,
        ))
        .child(content)
}

pub(crate) fn dialog() -> impl IntoElement {
    tool_window(
        "open-deveco-connection-assistant",
        WindowKind::Dialog,
        (600., 450.),
        tr_string("connection.title"),
        is_open,
        |open| {
            if !open {
                close()
            }
        },
        panel,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use nsh_engine::{EngineConfig, Size};
    use nsh_testing::Headless;
    use open_deveco_core::DeviceInfo;

    #[component]
    fn Harness() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        let checks = STEPS
            .iter()
            .map(|(step, _)| {
                let mut check = HdcCheck {
                    status: HealthStatus::Passed,
                    path: None,
                    detail: String::new(),
                    devices: Vec::new(),
                };
                if *step == HdcStep::Targets {
                    check.status = HealthStatus::Incomplete;
                    for (name, state) in [
                        ("Phone", DeviceState::Online),
                        ("Tablet", DeviceState::Unauthorized),
                    ] {
                        check.devices.push(DeviceInfo {
                            id: name.into(),
                            name: name.into(),
                            state,
                            is_emulator: false,
                        });
                    }
                }
                check
            })
            .collect();
        state().set(Assistant {
            open: true,
            checks,
            ..Default::default()
        });
        when(is_open, panel)
    }

    #[test]
    fn hdc_assistant_groups_targets_and_requires_restart_confirmation() -> Result<(), String> {
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<Harness>());
        config.viewport = Size::new(px(600.), px(450.));
        let mut app = Headless::start(config).unwrap();
        for label in [
            "Available Devices",
            "Phone",
            "Unavailable Devices",
            "Tablet",
            "Unauthorized",
        ] {
            app.wait_for(label)?;
        }
        app.press("id:hdc-restart")?;
        app.wait_for("id:hdc-confirm")?;
        app.press("id:hdc-cancel-restart")?;
        app.wait_for_gone("id:hdc-confirm", Duration::from_secs(1))?;
        app.press("id:hdc-help")?;
        app.wait_for("1. hdc executable")?;
        app.wait_for("Check authorization on the device. Reconnect offline targets.")?;
        let cable = concat!(
            "Check the USB cable and port, enable developer mode and confirm ",
            "the debugging prompt on the unlocked device."
        );
        assert_eq!(app.screen().count(cable)?, 1);
        app.press("id:hdc-help")?;
        app.wait_for("Phone")?;
        app.press("id:hdc-ok")?;
        app.wait_for_gone("id:hdc-ok", Duration::from_secs(1))?;
        Ok(())
    }

    #[test]
    fn a_failed_target_query_opens_diagnostics_instead_of_an_empty_list() {
        let mut checks = STEPS.map(|_| HdcCheck {
            status: HealthStatus::Passed,
            path: None,
            detail: String::new(),
            devices: Vec::new(),
        });
        assert!(!targets_ready(&checks[..2]));
        for (status, ready) in [
            (HealthStatus::Passed, true),
            (HealthStatus::Incomplete, true),
            (HealthStatus::Missing, true),
            (HealthStatus::Unavailable, false),
            (HealthStatus::TimedOut, false),
            (HealthStatus::Failed, false),
        ] {
            checks[2].status = status;
            assert_eq!(targets_ready(&checks), ready);
        }
    }

    #[test]
    fn connection_advice_distinguishes_service_and_path_failures() {
        assert_eq!(advice(HealthStatus::InUse, 1), "connection.port");
        assert_eq!(advice(HealthStatus::Missing, 0), "connection.path");
        assert_eq!(advice(HealthStatus::Missing, 2), "connection.none");
        assert_eq!(advice(HealthStatus::Failed, 2), "connection.failed");
        assert_eq!(
            advice(HealthStatus::Unavailable, 0),
            "connection.permission"
        );
        assert_eq!(advice(HealthStatus::Failed, 1), "connection.restart_tip");
        assert_eq!(advice(HealthStatus::TimedOut, 2), "connection.timeout");
    }
}
