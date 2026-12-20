//! Per-engine scheduling for independent syntax, editor and workspace queries. Keep one in-flight
//! call and the most recent pending call per operation. Never queue an unbounded
//! backlog of obsolete completions behind a slow native server.
use nsh_core::prelude::{Spawned, set_timeout};
pub(super) use open_deveco_core::TaskContext as Ticket;
use std::{cell::RefCell, collections::BTreeMap, time::Duration};

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Query {
    Analysis,
    CompanionAnalysis,
    Annotations,
    GitRoots,
    GitStatus,
    Structure,
    BreadcrumbPrimary,
    BreadcrumbSplit,
    VisionPrimary,
    VisionSplit,
    LensesPrimary,
    LensesSplit,
    LightbulbPrimary,
    LightbulbSplit,
    InlayPrimary,
    InlaySplit,
    GitPrimary,
    GitSplit,
    Lint,
    Inspection,
    Index,
    Migration,
    MigrationVersions,
    MigrationProfile,
    CodeLinter,
    FixDocument,
    Format,
    Completion,
    Hover,
    Definition,
    DefinitionHover,
    Signature,
    References,
    Rename,
    Refactor,
    Transform,
    Hierarchy,
    Api,
    Documentation,
    Actions,
    Workspace,
    SearchText,
}

impl Query {
    fn debounce(self) -> Option<Duration> {
        let ms = match self {
            Self::Structure
            | Self::BreadcrumbPrimary
            | Self::BreadcrumbSplit
            | Self::VisionPrimary
            | Self::VisionSplit => 120,
            Self::LensesPrimary | Self::LensesSplit => 250,
            Self::LightbulbPrimary | Self::LightbulbSplit => 180,
            Self::Analysis | Self::CompanionAnalysis | Self::Annotations => 90,
            Self::Workspace | Self::Api => 70,
            Self::Inspection | Self::SearchText => 150,
            Self::InlayPrimary | Self::InlaySplit | Self::GitPrimary | Self::GitSplit => 180,
            Self::GitStatus | Self::GitRoots => 100,
            Self::Hover | Self::DefinitionHover => 45,
            Self::Signature | Self::Completion => 20,
            _ => return None,
        };
        Some(Duration::from_millis(ms))
    }
}

#[derive(Default)]
struct Lane {
    running: bool,
    ticket: Ticket,
    timer: Option<Spawned<()>>,
    pending: Option<Box<dyn FnOnce()>>,
}

impl Lane {
    fn reset(&mut self) {
        self.ticket.cancel();
        self.pending = None;
        if let Some(timer) = self.timer.take() {
            timer.cancel();
        }
    }
    fn ready(&mut self) -> Option<Box<dyn FnOnce()>> {
        if self.running || self.timer.is_some() {
            return None;
        }
        let job = self.pending.take()?;
        self.running = true;
        Some(job)
    }
}

type Queues = RefCell<BTreeMap<Query, Lane>>;

impl Query {
    fn lane<R>(self, change: impl FnOnce(&mut Lane) -> R) -> R {
        crate::projects::local::<Queues>()
            .with_untracked(|queues| change(queues.borrow_mut().entry(self).or_default()))
    }
    pub(super) fn cancel(self) {
        self.lane(Lane::reset);
        super::tasks::forget(self);
    }
    fn start(self) {
        if let Some(job) = self.lane(Lane::ready) {
            job();
        }
    }

    pub(super) fn schedule<T: Send + 'static>(
        self,
        run: impl FnOnce(&dyn open_deveco_core::plugin::PluginService, Ticket) -> Result<T, String>
        + Send
        + 'static,
        finish: impl FnOnce(Result<T, String>) + 'static,
    ) {
        let ticket = Ticket::default();
        super::tasks::track(self, &ticket);
        self.lane(|lane| {
            lane.reset();
            lane.ticket = ticket.clone();
            if let Some(delay) = self.debounce() {
                lane.timer = Some(crate::plugins::app_owner().run(move || {
                    set_timeout(delay, move || {
                        self.lane(|lane| lane.timer = None);
                        self.start();
                    })
                }));
            }
            lane.pending = Some(Box::new(move || {
                let worker = ticket.clone();
                crate::plugins::background_task(
                    move |plugins| {
                        if worker.cancelled() {
                            return Err("superseded query".into());
                        }
                        run(plugins, worker)
                    },
                    move |result| {
                        self.lane(|lane| lane.running = false);
                        if !ticket.cancelled() {
                            super::tasks::forget(self);
                            finish(result);
                        }
                        self.start();
                    },
                );
            }));
        });
        self.start();
    }
}

pub(super) fn cancel_all() {
    super::tasks::clear_queries();
    crate::projects::local::<Queues>().with_untracked(|queues| {
        for lane in queues.borrow_mut().values_mut() {
            lane.reset();
        }
    });
}

pub(crate) fn request_annotations<T: Send + 'static>(
    query: impl FnOnce(&dyn open_deveco_core::plugin::PluginService) -> Result<T, String>
    + Send
    + 'static,
    finish: impl FnOnce(Result<T, String>) + 'static,
) {
    Query::Annotations.schedule(move |plugins, _| query(plugins), finish);
}

pub(crate) fn cancel_annotations() {
    Query::Annotations.cancel();
}
