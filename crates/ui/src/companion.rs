//! Connection controls are only mounted by hosts exposing a pairing service.
use crate::{
    controls::{
        hint_tooltip, lucide_icon, modal_backdrop, modal_shell, primary_button, secondary_button,
        spinner_icon, text_field, tool_title,
    },
    i18n::{tr, tr_string},
    icons::Lucide,
    services::app_services,
    store,
};
use nsh_base::theme;
use nsh_core::{LineHeight, prelude::*};
use open_deveco_core::CoreError;
use std::{
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver},
    },
    time::Duration,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PairingFailure {
    Endpoint,
    Code,
    Project,
    Connection,
}

impl PairingFailure {
    fn log_tag(self) -> &'static str {
        match self {
            Self::Endpoint => "endpoint",
            Self::Code => "code",
            Self::Project => "project",
            Self::Connection => "connection",
        }
    }

    fn message_key(self) -> &'static str {
        match self {
            Self::Endpoint => "companion.error_endpoint",
            Self::Code => "companion.error_code",
            Self::Project => "companion.error_project",
            Self::Connection => "companion.error_connection",
        }
    }
}

#[derive(Default)]
struct AttemptBookkeeping {
    next_seq: u64,
    in_flight_id: Option<u64>,
    connected_owner: Option<u64>,
    cancelled_running: usize,
    pending_cleanup: bool,
}

struct PairingAttempt {
    id: u64,
    cancelled: Arc<AtomicBool>,
    rx: Receiver<Result<(), PairingFailure>>,
}

#[derive(Clone, Default)]
struct Pairing {
    open: bool,
    endpoint: String,
    key: String,
    paired: Option<PathBuf>,
    attempt: Option<std::rc::Rc<PairingAttempt>>,
    bookkeeping: Arc<Mutex<AttemptBookkeeping>>,
    failure: Option<PairingFailure>,
    failure_seq: u64,
    #[cfg(test)]
    last_focus_for_test: Option<&'static str>,
    #[cfg(test)]
    logged_failures_for_test: Vec<String>,
}

fn state() -> Signal<Pairing> {
    crate::projects::local()
}
pub(crate) fn supported() -> bool {
    app_services().build.companion().is_some()
}
pub(crate) fn visible() -> bool {
    crate::projects::try_local::<Pairing>().is_some_and(|s| s.with(|p| p.open))
}
fn busy() -> bool {
    state().with(|s| s.attempt.is_some())
}
fn busy_untracked() -> bool {
    state().with_untracked(|s| s.attempt.is_some())
}
fn suppress_transient_root(bookkeeping: &Mutex<AttemptBookkeeping>) -> bool {
    let bk = bookkeeping.lock().unwrap_or_else(|e| e.into_inner());
    bk.cancelled_running > 0 || bk.in_flight_id.is_some()
}
fn paired() -> bool {
    state().with(|s| s.paired.is_some())
}
fn can_submit() -> bool {
    paired() || state().with(|s| !s.endpoint.trim().is_empty() && !s.key.trim().is_empty())
}

fn contains_any(haystack: &str, needles: &[&str]) -> bool {
    needles.iter().any(|needle| haystack.contains(needle))
}

fn has_code_word(haystack: &str) -> bool {
    haystack
        .split(|c: char| !c.is_ascii_alphanumeric())
        .any(|part| matches!(part, "code" | "key" | "token"))
}

fn classify_error(err: &CoreError) -> PairingFailure {
    match err {
        CoreError::InvalidInput(msg) => {
            let lower = msg.to_ascii_lowercase();
            if contains_any(
                &lower,
                &[
                    "endpoint",
                    "address",
                    "url",
                    "https",
                    "loopback",
                    "tunnel",
                    "host",
                    "credential",
                ],
            ) {
                PairingFailure::Endpoint
            } else if contains_any(
                &lower,
                &[
                    "pairing code",
                    "pairing key",
                    "one-time code",
                    "unauthorized",
                    "expired",
                    "401",
                    "403",
                ],
            ) {
                PairingFailure::Code
            } else if contains_any(
                &lower,
                &[
                    "project",
                    "workspace",
                    "relative path",
                    "symlink",
                    "linked path",
                    "utf-8",
                    "directory",
                ],
            ) {
                PairingFailure::Project
            } else if has_code_word(&lower) {
                PairingFailure::Code
            } else {
                PairingFailure::Connection
            }
        }
        CoreError::ProcessFailed(msg) => {
            let lower = msg.to_ascii_lowercase();
            if contains_any(
                &lower,
                &["unauthorized", "401", "403", "expired", "pairing code"],
            ) {
                PairingFailure::Code
            } else {
                PairingFailure::Connection
            }
        }
        _ => PairingFailure::Connection,
    }
}

pub(crate) fn show() {
    let services = app_services();
    let Some(node) = services.build.companion() else {
        return;
    };
    let suppress_root = state().with_untracked(|s| suppress_transient_root(&s.bookkeeping));
    state().update(|s| {
        s.paired = if suppress_root {
            None
        } else {
            node.connected_root()
        };
        s.open = true;
        s.failure = None;
        #[cfg(test)]
        {
            s.last_focus_for_test = None;
        }
    });
}
fn close() {
    let active = state().with_untracked(|s| {
        s.attempt
            .as_ref()
            .map(|attempt| (attempt.id, attempt.cancelled.clone(), s.bookkeeping.clone()))
    });
    let cancelled_busy = if let Some((id, flag, bk_handle)) = active {
        if !flag.swap(true, Ordering::AcqRel) {
            let mut bk = bk_handle.lock().unwrap_or_else(|e| e.into_inner());
            if bk.in_flight_id == Some(id) {
                bk.in_flight_id = None;
                bk.cancelled_running += 1;
                bk.pending_cleanup = false;
            } else if bk.connected_owner == Some(id) {
                bk.connected_owner = None;
                bk.pending_cleanup = false;
            }
        }
        true
    } else {
        false
    };
    state().update(|s| {
        s.open = false;
        s.key.clear();
        s.failure = None;
        if cancelled_busy {
            s.attempt = None;
            s.paired = None;
        }
    });
    if cancelled_busy && let Some(node) = app_services().build.companion() {
        node.disconnect();
    }
}

/// Do not submit a build or deploy from another project to a paired node.
pub(crate) fn needs_node() -> bool {
    let services = app_services();
    let Some(node) = services.build.companion() else {
        return false;
    };
    let suppress_root = state().with_untracked(|s| suppress_transient_root(&s.bookkeeping));
    if !suppress_root
        && node.connected_root().as_deref() == Some(store::current_project_root().as_path())
    {
        return false;
    }
    show();
    true
}

fn record_failure(kind: PairingFailure) {
    // Log only the coarse failure category so credentials or endpoints are never written to logs.
    let log_line = format!("Companion pairing failed ({})", kind.log_tag());
    log::warn!("{log_line}");
    state().update(|s| {
        s.attempt = None;
        s.failure = Some(kind);
        s.failure_seq = s.failure_seq.wrapping_add(1);
        s.open = true;
        #[cfg(test)]
        s.logged_failures_for_test.push(log_line);
    });
}

fn submit_from_input() {
    if busy_untracked() || state().with_untracked(|s| s.paired.is_some()) {
        return;
    }
    let (empty_endpoint, empty_key) =
        state().with_untracked(|s| (s.endpoint.trim().is_empty(), s.key.trim().is_empty()));
    if empty_endpoint {
        record_failure(PairingFailure::Endpoint);
        return;
    }
    if empty_key {
        record_failure(PairingFailure::Code);
        return;
    }
    connect();
}

fn connect() {
    if busy_untracked() {
        return;
    }
    let services = app_services();
    let Some(node) = services.build.companion() else {
        return;
    };
    let bk_handle = state().with_untracked(|s| s.bookkeeping.clone());
    let suppress_disconnect = suppress_transient_root(&bk_handle);
    if !suppress_disconnect && node.connected_root().is_some() {
        {
            let mut bk = bk_handle.lock().unwrap_or_else(|e| e.into_inner());
            bk.connected_owner = None;
            bk.in_flight_id = None;
            bk.pending_cleanup = false;
        }
        node.disconnect();
        state().update(|s| {
            s.paired = None;
            s.key.clear();
            s.failure = None;
        });
        store::refresh_devices();
        store::testing::refresh();
        return;
    }
    let root = store::current_project_root();
    let (tx, rx) = mpsc::channel();
    let (url, key) = state().with_untracked(|s| (s.endpoint.clone(), s.key.clone()));
    let id = {
        let mut bk = bk_handle.lock().unwrap_or_else(|e| e.into_inner());
        bk.next_seq = bk.next_seq.wrapping_add(1).max(1);
        let id = bk.next_seq;
        bk.in_flight_id = Some(id);
        bk.connected_owner = None;
        id
    };
    let cancelled = Arc::new(AtomicBool::new(false));
    let worker_cancelled = cancelled.clone();
    let worker_bk = bk_handle;
    state().update(|s| {
        s.attempt = Some(std::rc::Rc::new(PairingAttempt { id, cancelled, rx }));
        s.failure = None;
    });
    std::thread::spawn(move || {
        let outcome = match services.build.companion() {
            Some(node) => node
                .connect(&root, &url, &key)
                .map_err(|err| classify_error(&err)),
            None => Err(PairingFailure::Connection),
        };
        let (was_cancelled, should_disconnect, should_decrement_cancelled) = {
            let mut bk = worker_bk.lock().unwrap_or_else(|e| e.into_inner());
            let cancelled_now =
                worker_cancelled.load(Ordering::Acquire) || bk.in_flight_id != Some(id);
            if bk.in_flight_id == Some(id) {
                bk.in_flight_id = None;
            }
            if cancelled_now {
                let disconnect_now = if outcome.is_ok() || bk.pending_cleanup {
                    if bk.in_flight_id.is_none() && bk.connected_owner.is_none() {
                        bk.pending_cleanup = false;
                        true
                    } else {
                        if bk.connected_owner.is_none() {
                            bk.pending_cleanup = true;
                        }
                        false
                    }
                } else {
                    false
                };
                (true, disconnect_now, true)
            } else if outcome.is_ok() {
                bk.connected_owner = Some(id);
                bk.pending_cleanup = false;
                (false, false, false)
            } else {
                let disconnect_pending = bk.pending_cleanup && bk.connected_owner.is_none();
                bk.pending_cleanup = false;
                (false, disconnect_pending, false)
            }
        };
        if should_disconnect && let Some(node) = services.build.companion() {
            node.disconnect();
        }
        if should_decrement_cancelled {
            let mut bk = worker_bk.lock().unwrap_or_else(|e| e.into_inner());
            bk.cancelled_running = bk.cancelled_running.saturating_sub(1);
        }
        if was_cancelled {
            return;
        }
        let _ = tx.send(outcome);
    });
}

fn poll() {
    let (attempt, bk_handle) =
        state().with_untracked(|s| (s.attempt.clone(), s.bookkeeping.clone()));
    let result = attempt.as_ref().and_then(|active| {
        if active.cancelled.load(Ordering::Acquire) {
            return None;
        }
        match active.rx.try_recv() {
            Ok(outcome) => Some((active.id, outcome)),
            Err(mpsc::TryRecvError::Disconnected) => {
                Some((active.id, Err(PairingFailure::Connection)))
            }
            Err(mpsc::TryRecvError::Empty) => None,
        }
    });
    let suppress_root_sync = suppress_transient_root(&bk_handle);
    let root = if suppress_root_sync && result.is_none() {
        state().with_untracked(|s| s.paired.clone())
    } else {
        app_services()
            .build
            .companion()
            .and_then(|node| node.connected_root())
    };
    if result.is_none() && state().with_untracked(|s| s.paired == root) {
        return;
    }
    let mut failed_kind = None;
    let mut applied_outcome = false;
    state().update(|s| {
        if let Some((result_id, outcome)) = result {
            let current_match = s
                .attempt
                .as_ref()
                .is_some_and(|a| a.id == result_id && !a.cancelled.load(Ordering::Acquire));
            if current_match {
                applied_outcome = true;
                s.attempt = None;
                match outcome {
                    Ok(()) => {
                        s.paired = root;
                        s.failure = None;
                        s.key.clear();
                        s.open = false;
                    }
                    Err(kind) => {
                        s.paired = None;
                        s.failure = Some(kind);
                        s.failure_seq = s.failure_seq.wrapping_add(1);
                        s.open = true;
                        failed_kind = Some(kind);
                    }
                }
            }
        } else if !suppress_root_sync {
            s.paired = root;
        }
    });
    if let Some(kind) = failed_kind {
        let log_line = format!("Companion pairing failed ({})", kind.log_tag());
        log::warn!("{log_line}");
        #[cfg(test)]
        state().update(|s| s.logged_failures_for_test.push(log_line));
    }
    if applied_outcome || !suppress_root_sync {
        store::refresh_devices();
        store::testing::refresh();
    }
}

pub(crate) fn layer() -> impl IntoElement {
    when(supported, || {
        poll();
        let _poll = set_interval(Duration::from_millis(400), poll);
        when(visible, dialog)
    })
}

fn dialog() -> impl IntoElement {
    crate::modals::dismiss_on_escape(close);
    let owner = Owner::current();
    let endpoint_ref = element_ref();
    let key_ref = element_ref();
    let retry_ref = element_ref();
    let cancel_ref = element_ref();
    #[cfg(test)]
    {
        endpoint_ref.on_focus_in(|| {
            state().update(|s| s.last_focus_for_test = Some("endpoint"));
        });
        key_ref.on_focus_in(|| {
            state().update(|s| s.last_focus_for_test = Some("key"));
        });
        retry_ref.on_focus_in(|| {
            state().update(|s| s.last_focus_for_test = Some("retry"));
        });
        cancel_ref.on_focus_in(|| {
            state().update(|s| s.last_focus_for_test = Some("cancel"));
        });
    }
    let seen_failure_seq = signal(state().with_untracked(|s| s.failure_seq));
    effect(move || {
        let seq = state().with(|s| s.failure_seq);
        if seq != seen_failure_seq.get_untracked() {
            seen_failure_seq.set(seq);
            if let Some(kind) = state().with_untracked(|s| s.failure) {
                nsh_core::element::after_render(move || {
                    if !owner.is_live() {
                        return;
                    }
                    owner.run(|| {
                        if state().with_untracked(|s| s.failure == Some(kind)) {
                            match kind {
                                PairingFailure::Endpoint => endpoint_ref.focus(),
                                PairingFailure::Code => key_ref.focus(),
                                PairingFailure::Project | PairingFailure::Connection => {
                                    retry_ref.focus()
                                }
                            }
                        }
                    });
                });
            }
        }
    });

    let fields = move || {
        view()
            .w_full()
            .flex_col()
            .gap_2()
            .child(text(tr("companion.endpoint")))
            .child(
                text_field()
                    .element_ref(&endpoint_ref)
                    .test_id("node-endpoint")
                    .label(tr("companion.endpoint"))
                    .w_full()
                    .disabled(busy)
                    .disabled_style(|s| s.opacity(0.55))
                    .tooltip(hint_tooltip(tr("companion.example")))
                    .border_color(move || {
                        if state().with(|s| s.failure == Some(PairingFailure::Endpoint)) {
                            theme().destructive
                        } else {
                            theme().input
                        }
                    })
                    .hover(|s| s.border_color(move || theme().ring.opacity(0.65)))
                    .focus(|s| {
                        s.border_color(move || {
                            if state().with(|s| s.failure == Some(PairingFailure::Endpoint)) {
                                theme().destructive
                            } else {
                                theme().ring
                            }
                        })
                    })
                    .placeholder(tr_string("companion.example"))
                    .value(|| state().with(|s| s.endpoint.clone()))
                    .on_change(|value: &str| state().update(|s| s.endpoint = value.to_owned()))
                    .on_submit(|value: &str| {
                        state().update(|s| s.endpoint = value.to_owned());
                        submit_from_input();
                    }),
            )
            .child(text(tr("companion.code")))
            .child(
                text_field()
                    .element_ref(&key_ref)
                    .test_id("node-key")
                    .label(tr("companion.code"))
                    .w_full()
                    .masked(true)
                    .disabled(busy)
                    .disabled_style(|s| s.opacity(0.55))
                    .tooltip(hint_tooltip(tr("companion.code_hint")))
                    .border_color(move || {
                        if state().with(|s| s.failure == Some(PairingFailure::Code)) {
                            theme().destructive
                        } else {
                            theme().input
                        }
                    })
                    .hover(|s| s.border_color(move || theme().ring.opacity(0.65)))
                    .focus(|s| {
                        s.border_color(move || {
                            if state().with(|s| s.failure == Some(PairingFailure::Code)) {
                                theme().destructive
                            } else {
                                theme().ring
                            }
                        })
                    })
                    .value(|| state().with(|s| s.key.clone()))
                    .on_change(|value: &str| state().update(|s| s.key = value.to_owned()))
                    .on_submit(|value: &str| {
                        state().update(|s| s.key = value.to_owned());
                        submit_from_input();
                    }),
            )
    };
    modal_backdrop(
        tr("companion.title"),
        modal_shell(540.)
            .p_4()
            .gap_3()
            .child(tool_title(Lucide::Laptop, tr("companion.title")))
            .child(text(tr("companion.guide")).w_full().text_size(px(13.)))
            .child(
                text(tr("companion.trust"))
                    .w_full()
                    .text_size(px(12.))
                    .text_color(|| theme().muted_foreground),
            )
            .child(when(paired, || {
                text(|| {
                    state().with(|s| {
                        s.paired
                            .as_ref()
                            .map(|p| p.display().to_string())
                            .unwrap_or_default()
                    })
                })
                .w_full()
                .truncate()
            }))
            .child(when(|| !paired(), fields))
            .child(when(busy, move || {
                view()
                    .test_id("node-connecting")
                    .w_full()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .child(spinner_icon(14., || color(theme().muted_foreground)))
                    .child(
                        text(tr("companion.connecting"))
                            .text_size(px(12.))
                            .text_color(|| theme().muted_foreground),
                    )
            }))
            .child(when(
                || !busy() && state().with(|s| s.failure.is_some()),
                move || {
                    view()
                        .test_id("node-failed")
                        .w_full()
                        .min_w(px(0.))
                        .p_2p5()
                        .rounded(move || theme().radius)
                        .bg(move || theme().destructive.opacity(0.10))
                        .border_1()
                        .border_color(move || theme().destructive.opacity(0.45))
                        .flex_row()
                        .items_start()
                        .gap_2()
                        .child(lucide_icon(Lucide::TriangleExclamationPoint, 14., || {
                            color(theme().destructive)
                        }))
                        .child(
                            text(|| {
                                state()
                                    .with(|s| s.failure)
                                    .map_or_else(SharedString::default, |kind| {
                                        nsh_core::t!(kind.message_key()).into()
                                    })
                            })
                            .test_id("node-failed-message")
                            .flex_1()
                            .min_w(px(0.))
                            .whitespace_normal()
                            .text_size(px(12.))
                            .line_height(LineHeight::Normal)
                            .text_color(|| theme().foreground),
                        )
                        .child(
                            secondary_button(tr("companion.retry"), connect)
                                .element_ref(&retry_ref)
                                .test_id("node-retry")
                                .tooltip(hint_tooltip(tr("companion.retry_hint")))
                                .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
                                .disabled(|| busy() || !can_submit()),
                        )
                },
            ))
            .child(
                view()
                    .w_full()
                    .flex_row()
                    .justify_end()
                    .gap_2()
                    .child(
                        secondary_button(tr("modals.cancel"), close)
                            .element_ref(&cancel_ref)
                            .test_id("node-cancel")
                            .tooltip(hint_tooltip(|| {
                                if busy() {
                                    tr("companion.cancel_hint")()
                                } else {
                                    tr("modals.cancel")()
                                }
                            }))
                            .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring)),
                    )
                    .child(
                        primary_button(
                            || {
                                if paired() {
                                    tr("companion.disconnect")()
                                } else {
                                    tr("companion.connect")()
                                }
                            },
                            connect,
                        )
                        .test_id("node-connect")
                        .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
                        .disabled(|| busy() || !can_submit()),
                    ),
            ),
    )
}

#[cfg(feature = "terminal")]
pub(crate) fn terminal_unavailable() -> bool {
    let services = app_services();
    services.build.companion().is_some_and(|node| {
        if node.has_local_terminal() {
            return false;
        }
        state().with(|s| s.paired.as_deref() != Some(store::current_project_root().as_path()))
    })
}

#[cfg(feature = "terminal")]
pub(crate) fn guide() -> impl IntoElement {
    view()
        .flex_1()
        .w_full()
        .p_4()
        .gap_2()
        .flex_col()
        .items_center()
        .justify_center()
        .child(
            text(tr("companion.sandbox"))
                .text_size(px(13.))
                .text_color(|| theme().muted_foreground),
        )
        .child(primary_button(tr("companion.title"), show).test_id("companion-guide"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use nsh_engine::{EngineConfig, Points, Size};
    use nsh_testing::Headless;
    use open_deveco_core::{
        AppServices, BuildArtifact, BuildService, BuildTarget, CompanionService, CoreResult,
    };
    use std::{
        collections::VecDeque,
        path::Path,
        sync::{Arc, Mutex},
    };

    type OutcomeQueue = Arc<Mutex<VecDeque<CoreResult<()>>>>;
    type PairingAttempts = Arc<Mutex<Vec<(String, String)>>>;
    type GateQueue = Arc<Mutex<VecDeque<Option<ConnectGate>>>>;

    fn wait_background_condition(
        what: &str,
        timeout: Duration,
        mut pred: impl FnMut() -> bool,
    ) -> Result<(), String> {
        let deadline = std::time::Instant::now() + timeout;
        while !pred() {
            if std::time::Instant::now() >= deadline {
                return Err(format!("{what} never happened within {timeout:?}"));
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        Ok(())
    }

    #[derive(Clone)]
    struct ConnectGate {
        entered: Arc<AtomicBool>,
        release: Arc<AtomicBool>,
    }

    #[derive(Clone, Default)]
    struct StubState {
        outcomes: OutcomeQueue,
        attempts: PairingAttempts,
        gates: GateQueue,
        disconnects: Arc<std::sync::atomic::AtomicUsize>,
        paired: Arc<Mutex<Option<PathBuf>>>,
    }

    impl CompanionService for StubState {
        fn connect(&self, root: &Path, endpoint: &str, key: &str) -> CoreResult<()> {
            self.attempts
                .lock()
                .unwrap()
                .push((endpoint.to_owned(), key.to_owned()));
            let next_gate = self.gates.lock().unwrap().pop_front().flatten();
            if let Some(gate) = next_gate {
                gate.entered.store(true, Ordering::Release);
                let deadline = std::time::Instant::now() + Duration::from_secs(10);
                while !gate.release.load(Ordering::Acquire) && std::time::Instant::now() < deadline
                {
                    std::thread::sleep(Duration::from_millis(2));
                }
            }
            let next = self
                .outcomes
                .lock()
                .unwrap()
                .pop_front()
                .unwrap_or_else(|| Err(CoreError::ProcessFailed("unreachable".into())));
            if next.is_ok() {
                *self.paired.lock().unwrap() = Some(root.to_path_buf());
            }
            next
        }
        fn disconnect(&self) {
            *self.paired.lock().unwrap() = None;
            self.disconnects.fetch_add(1, Ordering::AcqRel);
        }
        fn connected_root(&self) -> Option<PathBuf> {
            self.paired.lock().unwrap().clone()
        }
        fn has_local_terminal(&self) -> bool {
            false
        }
    }

    struct CompanionBuildStub(StubState);
    impl BuildService for CompanionBuildStub {
        fn name(&self) -> &'static str {
            "companion-test-build"
        }
        fn sync_project(&self, _: &Path) -> CoreResult<()> {
            Ok(())
        }
        fn build(&self, _: &Path, _: BuildTarget, _: bool) -> CoreResult<BuildArtifact> {
            Err(CoreError::NotImplemented("build"))
        }
        fn companion(&self) -> Option<&dyn CompanionService> {
            Some(&self.0)
        }
    }

    struct RestoreCompanionServices(AppServices);
    impl Drop for RestoreCompanionServices {
        fn drop(&mut self) {
            crate::services::set_app_services(self.0.clone());
        }
    }

    #[component]
    fn CompanionDialogHarness() -> impl IntoElement {
        untracked(|| {
            crate::projects::test_scope();
            crate::theme::apply_ide_theme();
            crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
            state().update(|s| {
                s.endpoint.clear();
                s.key.clear();
                s.paired = None;
                s.attempt = None;
                s.failure = None;
                s.logged_failures_for_test.clear();
                *s.bookkeeping.lock().unwrap() = AttemptBookkeeping::default();
            });
            show();
        });
        let _poll = set_interval(Duration::from_millis(15), poll);
        view()
            .size_full()
            .flex_col()
            .child(text(|| {
                let focus = state().with(|s| s.last_focus_for_test.unwrap_or("none"));
                let kind = state().with(|s| s.failure.map_or("none", PairingFailure::log_tag));
                format!(
                    "open={} focus={focus} kind={kind} busy={}",
                    visible(),
                    busy()
                )
            }))
            .child(text(|| format!("paired={}", paired())))
            .child(text(|| {
                let logs = state().with(|s| s.logged_failures_for_test.join("|"));
                format!("logs={logs}")
            }))
            .child(when(
                || !visible(),
                || primary_button(tr("companion.title"), show).test_id("harness-open-companion"),
            ))
            .child(when(visible, dialog))
    }

    #[test]
    fn classifies_all_failure_domains_without_echoing_secrets() {
        let secret = "SecretTokenValue_0123456789";
        let endpoint = CoreError::InvalidInput(format!("Invalid companion endpoint: {secret}"));
        let code_syntax = CoreError::InvalidInput(format!("Invalid pairing code: {secret}"));
        let code_rejected =
            CoreError::ProcessFailed(format!("401 Unauthorized pairing code {secret}"));
        let project = CoreError::InvalidInput(format!("Open a project before pairing: {secret}"));
        let network = CoreError::ProcessFailed(format!("Connection refused for {secret}"));

        assert_eq!(classify_error(&endpoint), PairingFailure::Endpoint);
        assert_eq!(classify_error(&code_syntax), PairingFailure::Code);
        assert_eq!(classify_error(&code_rejected), PairingFailure::Code);
        assert_eq!(classify_error(&project), PairingFailure::Project);
        assert_eq!(classify_error(&network), PairingFailure::Connection);
        assert_ne!(
            PairingFailure::Endpoint.message_key(),
            PairingFailure::Code.message_key()
        );
        assert_ne!(
            PairingFailure::Code.message_key(),
            PairingFailure::Project.message_key()
        );
        assert_ne!(
            PairingFailure::Project.message_key(),
            PairingFailure::Connection.message_key()
        );
    }

    #[test]
    fn companion_errors_distinguish_causes_focus_target_and_retry_without_leaking_secrets()
    -> Result<(), String> {
        let original = app_services();
        let _restore = RestoreCompanionServices(original.clone());
        let stub = StubState::default();
        let secret_url =
            "https://user:secret-password-99@node.example.test/?token=leaked-url-token";
        let secret_code = "SECRET-PAIRING-CODE-DO-NOT-ECHO-1234567890A";
        *stub.outcomes.lock().unwrap() = VecDeque::from([
            Err(CoreError::InvalidInput(format!(
                "Invalid companion endpoint {secret_url}"
            ))),
            Err(CoreError::InvalidInput(format!(
                "Invalid pairing code {secret_code}"
            ))),
            Err(CoreError::InvalidInput(format!(
                "Open a project before pairing {secret_code}"
            ))),
            Err(CoreError::ProcessFailed(format!(
                "Could not reach development node {secret_url} with {secret_code}"
            ))),
            Ok(()),
        ]);
        crate::services::set_app_services(AppServices {
            build: Arc::new(CompanionBuildStub(stub.clone())),
            ..original
        });

        let mut config = EngineConfig::new(nsh_testing::windowed_root::<CompanionDialogHarness>());
        config.viewport = Size::new(Points(900.), Points(700.));
        config.environment.os = nsh_core::platform::Os::MacOs;
        config.environment.idiom = nsh_core::platform::Idiom::Desktop;
        let mut app = Headless::start(config).unwrap();

        app.wait_for("open=true focus=endpoint kind=none busy=false")?;
        app.wait_for("id:node-endpoint")?;
        app.type_text("id:node-endpoint", secret_url)?;
        app.type_text("id:node-key", secret_code)?;

        // 1. Address failure highlights & focuses node-endpoint and hides raw endpoint/secret.
        app.press("id:node-connect")?;
        app.wait_for("open=true focus=endpoint kind=endpoint busy=false")?;
        app.wait_for("id:node-failed")?;
        app.wait_for("text:/Check the node address/")?;
        let non_input_texts = app
            .screen()
            .texts()
            .into_iter()
            .filter(|t| *t != secret_url)
            .collect::<Vec<_>>()
            .join("\n");
        for leak in ["secret-password-99", "leaked-url-token", secret_code] {
            assert!(
                !non_input_texts.contains(leak),
                "leaked `{leak}` in endpoint error"
            );
        }

        // Fix endpoint while pairing code stays intact, then trigger code rejection -> focuses node-key.
        app.clear("id:node-endpoint")?;
        app.type_text("id:node-endpoint", "http://127.0.0.1:8831")?;
        app.press("id:node-retry")?;
        app.wait_for("open=true focus=key kind=code busy=false")?;
        app.wait_for("text:/Check the pairing code/")?;
        let code_texts = app.screen().texts().join("\n");
        assert!(!code_texts.contains(secret_code));

        // 3. Project error focuses Retry entry and explains workspace requirement cleanly.
        app.press("id:node-connect")?;
        app.wait_for("open=true focus=retry kind=project busy=false")?;
        app.wait_for("text:/Check the current project/")?;
        assert!(!app.screen().texts().join("\n").contains(secret_code));

        // 4. Connection failure focuses Retry entry (`id:node-retry`) so pressing Return retries & succeeds.
        app.press("id:node-retry")?;
        app.wait_for("open=true focus=retry kind=connection busy=false")?;
        app.wait_for("text:/Could not reach or sync with the development node/")?;
        assert!(!app.screen().texts().join("\n").contains(secret_code));
        assert!(
            !app.screen()
                .texts()
                .join("\n")
                .contains("secret-password-99")
        );

        app.press_key("return")?;
        app.wait_for("open=false focus=retry kind=none busy=false")?;
        let attempts = stub.attempts.lock().unwrap().clone();
        assert_eq!(attempts.len(), 5);
        assert!(stub.connected_root().is_some());
        Ok(())
    }

    #[test]
    fn pairing_failure_logs_include_only_coarse_categories_without_secrets() -> Result<(), String> {
        let original = app_services();
        let _restore = RestoreCompanionServices(original.clone());
        let stub = StubState::default();
        let secret_url =
            "https://user:secret-password-99@node.example.test/?token=leaked-url-token";
        let secret_code = "SECRET-PAIRING-CODE-DO-NOT-ECHO-1234567890A";
        *stub.outcomes.lock().unwrap() = VecDeque::from([
            Err(CoreError::InvalidInput(format!(
                "Invalid companion endpoint {secret_url}"
            ))),
            Err(CoreError::InvalidInput(format!(
                "Invalid pairing code {secret_code}"
            ))),
        ]);
        crate::services::set_app_services(AppServices {
            build: Arc::new(CompanionBuildStub(stub)),
            ..original
        });
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<CompanionDialogHarness>());
        config.viewport = Size::new(Points(900.), Points(700.));
        config.environment.os = nsh_core::platform::Os::MacOs;
        config.environment.idiom = nsh_core::platform::Idiom::Desktop;
        let mut app = Headless::start(config).unwrap();
        app.wait_for("id:node-endpoint")?;
        app.type_text("id:node-endpoint", secret_url)?;
        app.type_text("id:node-key", secret_code)?;
        app.press("id:node-connect")?;
        app.wait_for("open=true focus=endpoint kind=endpoint busy=false")?;
        app.press("id:node-retry")?;
        app.wait_for("open=true focus=key kind=code busy=false")?;
        app.wait_for("logs=Companion pairing failed (endpoint)|Companion pairing failed (code)")?;
        let text_dump = app
            .screen()
            .texts()
            .into_iter()
            .filter(|t| *t != secret_url)
            .collect::<Vec<_>>()
            .join("\n");
        for leak in ["secret-password-99", "leaked-url-token", secret_code] {
            assert!(!text_dump.contains(leak), "leaked `{leak}` into log output");
        }
        Ok(())
    }

    #[test]
    fn cancel_and_escape_abort_in_flight_pairing_ignore_late_success_and_allow_re_pair()
    -> Result<(), String> {
        use nsh_core::platform::ColorScheme;

        for scheme in [ColorScheme::Light, ColorScheme::Dark] {
            let original = app_services();
            let _restore = RestoreCompanionServices(original.clone());
            let stub = StubState::default();

            let entered1 = Arc::new(AtomicBool::new(false));
            let release1 = Arc::new(AtomicBool::new(false));
            let entered2 = Arc::new(AtomicBool::new(false));
            let release2 = Arc::new(AtomicBool::new(false));

            *stub.gates.lock().unwrap() = VecDeque::from([
                Some(ConnectGate {
                    entered: entered1.clone(),
                    release: release1.clone(),
                }),
                Some(ConnectGate {
                    entered: entered2.clone(),
                    release: release2.clone(),
                }),
                None,
            ]);
            *stub.outcomes.lock().unwrap() = VecDeque::from([Ok(()), Ok(()), Ok(())]);

            crate::services::set_app_services(AppServices {
                build: Arc::new(CompanionBuildStub(stub.clone())),
                ..original
            });

            let mut config =
                EngineConfig::new(nsh_testing::windowed_root::<CompanionDialogHarness>());
            config.viewport = Size::new(Points(900.), Points(700.));
            config.environment.os = nsh_core::platform::Os::MacOs;
            config.environment.idiom = nsh_core::platform::Idiom::Desktop;
            config.environment.color_scheme = scheme;
            let mut app = Headless::start(config).unwrap();

            // 1. Start attempt #1 -> Cancel button stays enabled and aborts immediately.
            app.wait_for("open=true focus=endpoint kind=none busy=false")?;
            app.wait_for("paired=false")?;
            app.type_text("id:node-endpoint", "https://slow-cancel.example")?;
            app.type_text("id:node-key", "KEY-CANCEL-00000000000000000000000000000001")?;
            app.press("id:node-connect")?;
            app.wait_for("id:node-connecting")?;
            app.wait_for("text:/open=true .* kind=none busy=true/")?;
            wait_background_condition(
                "attempt 1 reached companion service",
                Duration::from_secs(2),
                || entered1.load(Ordering::Acquire),
            )?;
            assert!(app.screen().enabled("id:node-cancel")?);
            assert!(!app.screen().enabled("id:node-endpoint")?);
            assert!(!app.screen().enabled("id:node-key")?);
            assert!(!app.screen().enabled("id:node-connect")?);

            app.press_key("tab")?;
            app.wait_for("open=true focus=cancel kind=none busy=true")?;
            app.press("id:node-cancel")?;
            app.wait_for("id:harness-open-companion")?;
            app.wait_for("text:/open=false .* kind=none busy=false/")?;
            app.wait_for("paired=false")?;
            assert!(stub.connected_root().is_none());

            // 2. Re-open immediately while #1 is still blocked -> start #2 -> press Esc to cancel.
            app.press("id:harness-open-companion")?;
            app.wait_for("open=true focus=endpoint kind=none busy=false")?;
            assert_eq!(app.screen().input_text("id:node-key")?, Some(""));
            app.clear("id:node-endpoint")?;
            app.type_text("id:node-endpoint", "https://slow-esc.example")?;
            app.type_text("id:node-key", "KEY-ESCAPE-00000000000000000000000000000002")?;
            app.press("id:node-connect")?;
            app.wait_for("id:node-connecting")?;
            app.wait_for("text:/open=true .* kind=none busy=true/")?;
            wait_background_condition(
                "attempt 2 reached companion service",
                Duration::from_secs(2),
                || entered2.load(Ordering::Acquire),
            )?;
            assert!(app.screen().enabled("id:node-cancel")?);

            app.press_key("escape")?;
            app.wait_for("id:harness-open-companion")?;
            app.wait_for("text:/open=false .* kind=none busy=false/")?;
            app.wait_for("paired=false")?;
            assert!(stub.connected_root().is_none());

            // 3. Re-open and type attempt #3, then release BOTH late Ok(()) attempts.
            app.press("id:harness-open-companion")?;
            app.wait_for("id:node-endpoint")?;
            app.clear("id:node-endpoint")?;
            app.type_text("id:node-endpoint", "https://fresh-node.example")?;
            app.type_text("id:node-key", "KEY-FRESH-000000000000000000000000000000003")?;

            release1.store(true, Ordering::Release);
            release2.store(true, Ordering::Release);
            wait_background_condition(
                "late cancelled sessions cleaned up",
                Duration::from_secs(3),
                || stub.disconnects.load(Ordering::Acquire) >= 4 && stub.connected_root().is_none(),
            )?;
            std::thread::sleep(Duration::from_millis(50));

            // Late cancelled Ok(()) completions never overwrite form edits, fail, or pair.
            app.wait_for("text:/open=true .* kind=none busy=false/")?;
            app.wait_for("paired=false")?;
            assert_eq!(app.screen().count("id:node-failed")?, 0);
            assert_eq!(
                app.screen().input_text("id:node-endpoint")?,
                Some("https://fresh-node.example")
            );
            assert!(stub.connected_root().is_none());

            // 4. Submitting attempt #3 pairs cleanly.
            app.press("id:node-connect")?;
            app.wait_for("text:/open=false .* kind=none busy=false/")?;
            app.wait_for("paired=true")?;
            assert!(stub.connected_root().is_some());
            let attempts = stub.attempts.lock().unwrap().clone();
            assert_eq!(attempts.len(), 3);
            assert_eq!(attempts[2].0, "https://fresh-node.example");
        }
        Ok(())
    }
}
