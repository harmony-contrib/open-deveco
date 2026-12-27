//! One foreground job owns the build service. A DAP session can outlive that job.
use super::{IdeState, StatusText, app_services, push_log, state};
use nsh_core::prelude::*;
use open_deveco_core::LanguageBuildAction;
use open_deveco_core::{BuildTask, DebugSessionHandle, DebugSessionSnapshot, DebugSessionStatus};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Activity {
    Sync,
    Packages,
    Build(BuildTask),
    Native(LanguageBuildAction),
    Run,
    Debug,
    Tests,
}

#[derive(Clone)]
pub(super) struct Job {
    kind: Activity,
    cancel: Cancellation,
    response: Option<std::rc::Rc<std::sync::mpsc::Receiver<super::BuildJobOutcome>>>,
}

#[derive(Clone)]
pub(super) struct Cancellation {
    flag: Arc<AtomicBool>,
    message: Arc<str>,
}

impl Cancellation {
    pub(super) fn owns_job(&self) -> bool {
        state().with_untracked(|s| {
            s.job
                .as_ref()
                .is_some_and(|j| Arc::ptr_eq(&self.flag, &j.cancel.flag))
        })
    }
    pub(super) fn flag(&self) -> &AtomicBool {
        &self.flag
    }
    pub(super) fn shared_flag(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.flag)
    }
    pub(super) fn requested(&self) -> bool {
        self.flag.load(Ordering::Acquire)
    }
    pub(super) fn cancel(&self) {
        self.flag.store(true, Ordering::Release);
    }
    pub(super) fn same(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.flag, &other.flag)
    }
    pub(super) fn check(&self) -> open_deveco_core::CoreResult<()> {
        if self.requested() {
            Err(open_deveco_core::CoreError::ProcessFailed(
                self.message.to_string(),
            ))
        } else {
            Ok(())
        }
    }
}

impl Job {
    pub(super) fn new(kind: Activity) -> Self {
        Self {
            kind,
            cancel: Cancellation {
                flag: Arc::default(),
                message: nsh_core::t!("failures.cancelled").into(),
            },
            response: None,
        }
    }
    // Publish the receiver together with the active job. A toolbar menu and
    // the workspace polling timer can run under different reactive owners.
    pub(super) fn channel(
        kind: Activity,
    ) -> (Self, std::sync::mpsc::Sender<super::BuildJobOutcome>) {
        let (tx, rx) = std::sync::mpsc::channel();
        let mut job = Self::new(kind);
        job.response = Some(std::rc::Rc::new(rx));
        (job, tx)
    }

    pub(super) fn result(
        &self,
    ) -> Option<Result<super::BuildJobOutcome, std::sync::mpsc::TryRecvError>> {
        self.response.as_ref().map(|rx| rx.try_recv())
    }

    pub(super) fn cancel_flag(&self) -> Arc<AtomicBool> {
        self.cancel.flag.clone()
    }
    pub(super) fn token(&self) -> Cancellation {
        self.cancel.clone()
    }
    pub(super) fn cancelling(&self) -> bool {
        self.cancel.requested()
    }
}

impl IdeState {
    pub(super) fn activity(&self) -> Option<Activity> {
        self.job
            .as_ref()
            .map(|j| j.kind)
            .or_else(|| self.native_job.as_ref().map(|j| Activity::Native(j.action)))
    }
}

pub(crate) fn activity() -> Option<Activity> {
    state().with(IdeState::activity)
}

pub fn build_busy() -> bool {
    activity().is_some()
}

pub(crate) fn cancelling() -> bool {
    state().with(|s| {
        s.job.as_ref().is_some_and(Job::cancelling)
            || s.native_job
                .as_ref()
                .is_some_and(|job| job.cancel.load(Ordering::Acquire))
    })
}

pub(crate) fn can_cancel() -> bool {
    build_busy() && !cancelling()
}

pub(crate) fn progress_label() -> SharedString {
    let key = if cancelling() {
        "status.build_cancelling"
    } else {
        match activity() {
            Some(Activity::Tests) => "testing.running",
            Some(Activity::Sync) => "status.syncing",
            Some(Activity::Packages) => "status.package_progress",
            Some(Activity::Run) => "status.run_progress",
            Some(Activity::Debug) => "status.debug_progress",
            Some(Activity::Build(BuildTask::HotReload)) => "run_config.hot_reload",
            Some(Activity::Native(LanguageBuildAction::GenerateBindings)) => {
                "menu.generate_bindings"
            }
            Some(Activity::Native(LanguageBuildAction::Test)) => "menu.native_test",
            Some(
                Activity::Build(BuildTask::Clean) | Activity::Native(LanguageBuildAction::Clean),
            ) => "run_config.clean",
            Some(Activity::Build(BuildTask::Rebuild)) => "run_config.rebuild",
            Some(
                Activity::Build(BuildTask::Build) | Activity::Native(LanguageBuildAction::Build),
            ) => "status.build_progress",
            None => return SharedString::default(),
        }
    };
    nsh_core::t!(key).into()
}

pub fn cancel_active_build() {
    if !can_cancel() {
        return;
    }
    state().update(|s| {
        if let Some(job) = &s.job {
            job.cancel.flag.store(true, Ordering::Release);
        } else if let Some(job) = &s.native_job {
            job.cancel.store(true, Ordering::Release);
        }
        s.status_message = StatusText::Key("status.build_cancelling");
    });
    let cancel_build = match activity() {
        Some(Activity::Native(_) | Activity::Tests) => false,
        Some(Activity::Run) => !super::run_output::launch_only(),
        _ => true,
    };
    if cancel_build && let Err(e) = app_services().build.cancel_active() {
        state().update(|s| push_log(s, format!("[build] {e}")));
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DebugControls {
    Idle,
    Connecting,
    Running,
    Paused,
}

impl IdeState {
    fn session_controls(&self) -> DebugControls {
        match self
            .debug_snapshot
            .as_ref()
            .map(|snapshot| &snapshot.status)
        {
            Some(DebugSessionStatus::Running) => DebugControls::Running,
            Some(DebugSessionStatus::Paused { .. }) => DebugControls::Paused,
            Some(DebugSessionStatus::Starting) => DebugControls::Connecting,
            _ => DebugControls::Idle,
        }
    }

    // Keep final console output available without treating a closed session as live.
    pub(super) fn live_session_id(&self) -> Option<&str> {
        self.debug_snapshot
            .as_ref()
            .filter(|_| self.session_controls() != DebugControls::Idle)
            .map(|snap| snap.session_id.as_str())
    }

    pub(super) fn clear_debug_session(&mut self) {
        self.debug_snapshot = None;
        self.last_paused_location = None;
        self.breakpoint_runtime.clear();
    }

    pub(super) fn record_session(&mut self, snapshot: DebugSessionSnapshot) {
        if !snapshot.consumed_breakpoints.is_empty() {
            let before = self.breakpoints.len();
            self.breakpoints.retain(|bp| {
                !bp.temporary
                    || !snapshot
                        .consumed_breakpoints
                        .iter()
                        .any(|p| p.same_location(bp))
            });
            if self.breakpoints.len() != before {
                super::debug::clear_dangling_dependencies(&mut self.breakpoints);
                if let Some(err) = super::debug::persist_breakpoints_result(
                    &self.project.root,
                    &super::debug::snapshot_from_state(self),
                ) {
                    self.status_message = StatusText::DebugNotice(err.clone().into());
                    self.debug_console_logs.push(format!("[dap] {err}").into());
                }
            }
        }
        if matches!(
            snapshot.status,
            DebugSessionStatus::Stopped | DebugSessionStatus::Error(_)
        ) {
            self.last_paused_location = None;
            self.breakpoint_runtime.clear();
            self.status_message = match &snapshot.status {
                DebugSessionStatus::Error(err) => StatusText::Custom(err.clone().into()),
                _ => StatusText::Key("status.debug_stopped"),
            };
            // Disconnecting an adapter can block. Release its registry entry outside the UI.
            let dap = app_services().dap;
            let handle = DebugSessionHandle {
                session_id: snapshot.session_id.clone(),
            };
            std::thread::spawn(move || {
                if let Err(error) = dap.stop_session(&handle) {
                    log::warn!("Could not release completed debug session: {error}");
                }
            });
        } else {
            let prev = self.debug_snapshot.as_ref();
            self.breakpoint_runtime
                .absorb_snapshot_changes(prev, &snapshot);
        }
        self.debug_snapshot = Some(snapshot);
    }
}

pub(crate) fn debug_controls() -> DebugControls {
    state().with(|s| {
        if s.job.as_ref().is_some_and(|j| j.kind == Activity::Debug) {
            DebugControls::Connecting
        } else {
            s.session_controls()
        }
    })
}

pub(crate) fn debug_active() -> bool {
    debug_controls() != DebugControls::Idle
}
pub(crate) fn can_pause() -> bool {
    debug_controls() == DebugControls::Running
}
pub(crate) fn can_resume() -> bool {
    debug_controls() == DebugControls::Paused
        && !super::read_debug(|s| s.offline).unwrap_or_default()
}

pub(crate) fn can_stop_debugging() -> bool {
    debug_active()
        && !super::debug_sessions::stopping()
        && !(activity() == Some(Activity::Debug) && cancelling())
}

pub(crate) fn stop_debugging() {
    if activity() == Some(Activity::Debug) || super::testing::debugging() {
        cancel_active_build()
    } else if debug_active() {
        super::debug_stop()
    }
}

#[cfg(test)]
pub(crate) fn simulate(kind: Option<Activity>, debug: Option<DebugSessionStatus>) {
    state().update(|s| {
        s.job = kind.map(Job::new);
        s.breakpoint_runtime.clear();
        s.debug_snapshot = debug.map(|status| open_deveco_core::DebugSessionSnapshot {
            status,
            session_id: "debug-harness".into(),
            ..Default::default()
        });
    });
}
