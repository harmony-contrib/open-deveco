//! Keep gesture recording and replay tied to the initiating project and target.
use super::*;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum Phase {
    #[default]
    Idle,
    Starting,
    Recording,
    Stopping,
    Playing,
}

enum Message {
    Started,
    Finished(CoreResult<Option<(String, usize)>>),
}

#[derive(Clone, Default)]
struct Session {
    phase: Phase,
    target: String,
    scope: String,
    token: Option<(String, usize)>,
    cancel: Arc<AtomicBool>,
    stop: Arc<AtomicBool>,
    events: Option<std::rc::Rc<RecordStream>>,
}

// Signal updates can briefly keep two copies of the session alive.
struct RecordStream {
    rx: mpsc::Receiver<Message>,
    cancel: Arc<AtomicBool>,
}

impl Drop for RecordStream {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Release);
    }
}

fn local() -> Signal<Session> {
    crate::projects::local()
}
pub(crate) fn phase() -> Phase {
    local().with(|s| s.phase)
}
pub(crate) fn busy() -> bool {
    phase() != Phase::Idle
}
pub(crate) fn count() -> usize {
    local().with(|s| s.token.as_ref().map_or(0, |(_, n)| *n))
}
pub(super) fn reset() {
    local().set(Session::default());
}
fn target() -> Option<(String, String)> {
    state().with(|s| {
        s.selected_device_id
            .clone()
            .filter(|id| !id.is_empty())
            .map(|id| {
                (
                    id,
                    format!(
                        "{}:{}",
                        crate::projects::child_id("ui-test"),
                        s.project.root.display()
                    ),
                )
            })
    })
}
pub(crate) fn available() -> bool {
    target().is_some() && !super::super::build_busy() && !super::super::debug_active() && !busy()
}
pub(crate) fn stop() {
    local().update(|s| {
        match s.phase {
            Phase::Recording => s.stop.store(true, Ordering::Release),
            Phase::Starting | Phase::Playing => s.cancel.store(true, Ordering::Release),
            _ => return,
        }
        s.phase = Phase::Stopping;
    });
}
pub(crate) fn start(play: bool) {
    if !available() {
        return;
    }
    let Some((id, scope)) = target() else {
        return;
    };
    let token = if play {
        let Some((value, _)) = local().with_untracked(|s| {
            (s.target == id && s.scope == scope)
                .then(|| s.token.clone())
                .flatten()
        }) else {
            return;
        };
        Some(value)
    } else {
        None
    };
    let (tx, rx) = mpsc::channel();
    let device = app_services().device;
    let config = state().with_untracked(|s| s.toolchain.clone());
    let stop: Arc<AtomicBool> = Arc::default();
    let cancel: Arc<AtomicBool> = Arc::default();
    let previous = if play {
        local().with_untracked(|s| s.token.clone())
    } else {
        None
    };
    local().set(Session {
        phase: if play {
            Phase::Playing
        } else {
            Phase::Starting
        },
        target: id.clone(),
        scope: scope.clone(),
        token: previous,
        events: Some(std::rc::Rc::new(RecordStream {
            rx,
            cancel: cancel.clone(),
        })),
        stop: stop.clone(),
        cancel: cancel.clone(),
    });
    tree().update(|t| t.error.clear());
    std::thread::spawn(move || {
        device.configure_toolchain(&config);
        let outcome = if let Some(value) = token {
            device
                .replay_ui_test(&id, &scope, &value, &cancel)
                .map(|_| None)
        } else {
            device
                .record_ui_test(&id, &scope, &stop, &cancel, &mut || {
                    let _ = tx.send(Message::Started);
                })
                .map(Some)
        };
        let _ = tx.send(Message::Finished(outcome));
    });
}
pub(super) fn poll() {
    if local().with_untracked(|s| s.target.is_empty()) {
        return;
    }
    let current = target();
    if !local().with_untracked(|s| {
        current
            .as_ref()
            .is_some_and(|(id, scope)| s.target == *id && s.scope == *scope)
    }) {
        reset();
        return;
    }
    let result = local().with_untracked(|s| s.events.as_ref().map(|stream| stream.rx.try_recv()));
    match result {
        Some(Ok(Message::Started)) => local().update(|s| {
            if s.phase == Phase::Starting {
                s.phase = Phase::Recording
            }
        }),
        Some(Ok(Message::Finished(result))) => local().update(|s| {
            s.phase = Phase::Idle;
            s.events = None;
            match result {
                Ok(Some(token)) => s.token = Some(token),
                Ok(None) => (),
                Err(e) => tree().update(|t| t.error = e.to_string()),
            }
        }),
        Some(Err(mpsc::TryRecvError::Disconnected)) => {
            reset();
            tree().update(|t| t.error = nsh_core::t!("status.task_lost"))
        }
        _ => (),
    }
}
