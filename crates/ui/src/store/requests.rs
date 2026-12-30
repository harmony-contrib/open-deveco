//! Per-engine scheduling for independent syntax, editor and workspace queries. Keep one in-flight
//! call and the most recent pending call per operation. Never queue an unbounded
//! backlog of obsolete completions behind a slow native server.
use nsh_core::prelude::{Spawned, set_timeout};
pub(super) use open_deveco_core::TaskContext as Ticket;
use std::{cell::RefCell, collections::BTreeMap, time::Duration};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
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
    GutterPrimary,
    GutterSplit,
    InlayPrimary,
    InlaySplit,
    SemanticPrimary,
    SemanticSplit,
    ResolveCompletion,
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
    // Supersede a pending save only with another save of that same tab.
    Save(usize),
    AutoImport,
    Completion,
    Hover,
    HoverDocLink,
    QuickDoc,
    QuickDocLink,
    QuickDef,
    TypeInfo,
    Definition,
    DefinitionHover,
    Signature,
    References,
    Usages,
    Rename,
    Refactor,
    Transform,
    Hierarchy,
    JumpToSymbol,
    Api,
    ApiCompare,
    Migrate,
    MigrateApply,
    MigrateModel,
    MigrateModelVersions,
    MigrateModelApply,
    Documentation,
    Actions,
    Workspace,
    SearchText,
    SearchFiles,
    FaultTrace,
}

impl Query {
    /// Automatic background analysis that Power Save Mode defers. Explicit
    /// searches, inspections, builds, saves and formatting keep their own paths.
    pub(super) fn is_background_analysis(self) -> bool {
        matches!(
            self,
            Self::Analysis
                | Self::CompanionAnalysis
                | Self::Annotations
                | Self::Structure
                | Self::BreadcrumbPrimary
                | Self::BreadcrumbSplit
                | Self::VisionPrimary
                | Self::VisionSplit
                | Self::LensesPrimary
                | Self::LensesSplit
                | Self::LightbulbPrimary
                | Self::LightbulbSplit
                | Self::GutterPrimary
                | Self::GutterSplit
                | Self::InlayPrimary
                | Self::InlaySplit
                | Self::SemanticPrimary
                | Self::SemanticSplit
                | Self::GitRoots
                | Self::GitStatus
                | Self::GitPrimary
                | Self::GitSplit
                | Self::Index
        )
    }

    fn deferred_by_power_save(self) -> bool {
        self.is_background_analysis() && super::power_save::enabled()
    }

    fn debounce(self) -> Option<Duration> {
        let ms = match self {
            Self::Structure
            | Self::SemanticPrimary
            | Self::SemanticSplit
            | Self::BreadcrumbPrimary
            | Self::BreadcrumbSplit
            | Self::VisionPrimary
            | Self::VisionSplit => 120,
            Self::LensesPrimary | Self::LensesSplit => 250,
            Self::GutterPrimary | Self::GutterSplit => 60,
            Self::LightbulbPrimary | Self::LightbulbSplit => 180,
            Self::Analysis | Self::CompanionAnalysis | Self::Annotations => 90,
            Self::Workspace
            | Self::Api
            | Self::ApiCompare
            | Self::Migrate
            | Self::MigrateApply
            | Self::MigrateModel
            | Self::MigrateModelApply => 70,
            Self::Inspection | Self::SearchText => 150,
            Self::SearchFiles => 50,
            Self::InlayPrimary | Self::InlaySplit | Self::GitPrimary | Self::GitSplit => 180,
            Self::GitStatus | Self::GitRoots => 100,
            Self::Hover | Self::DefinitionHover => 45,
            Self::Signature | Self::Completion => 20,
            Self::AutoImport => 350,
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
    fn suspend(&mut self) {
        if let Some(timer) = self.timer.take() {
            timer.cancel();
        }
    }
    fn ready(&mut self) -> Option<(Box<dyn FnOnce()>, Ticket)> {
        if self.running || self.timer.is_some() {
            return None;
        }
        let job = self.pending.take()?;
        self.running = true;
        Some((job, self.ticket.clone()))
    }
}

type Queues = RefCell<BTreeMap<Query, Lane>>;

/// Access the per-window queue map without requiring a focus registration;
/// model tests and the first headless query may only have the global scope.
fn queues() -> Option<nsh_core::prelude::Signal<Queues>> {
    if crate::projects::scope().is_some() {
        Some(crate::projects::local::<Queues>())
    } else {
        nsh_core::prelude::try_global::<Queues>()
    }
}

impl Query {
    fn lane<R>(self, change: impl FnOnce(&mut Lane) -> R) -> R {
        crate::projects::local::<Queues>()
            .with_untracked(|queues| change(queues.borrow_mut().entry(self).or_default()))
    }
    pub(super) fn cancel(self) {
        self.lane(Lane::reset);
        super::tasks::forget(self);
    }

    /// True when a coalesced request is waiting to run for this lane.
    pub(super) fn has_pending(self) -> bool {
        queues().is_some_and(|queues| {
            queues.with_untracked(|queues| {
                queues
                    .borrow()
                    .get(&self)
                    .is_some_and(|lane| lane.pending.is_some())
            })
        })
    }

    fn start(self) {
        if self.deferred_by_power_save() {
            return;
        }
        let Some((job, ticket)) = self.lane(Lane::ready) else {
            return;
        };
        super::tasks::track(self, &ticket);
        job();
    }

    pub(super) fn schedule<T: Send + 'static>(
        self,
        run: impl FnOnce(&dyn open_deveco_core::plugin::PluginService, Ticket) -> Result<T, String>
        + Send
        + 'static,
        finish: impl FnOnce(Result<T, String>) + 'static,
    ) {
        let ticket = Ticket::default();
        let deferred = self.deferred_by_power_save();
        self.lane(|lane| {
            lane.reset();
            lane.ticket = ticket.clone();
            if !deferred && let Some(delay) = self.debounce() {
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
        // A replaced or deferred request must not keep the previous worker row.
        super::tasks::forget(self);
        self.start();
    }
}

// A synchronous write or closing the last copy of this tab also supersedes
// its background formatter. Other open documents keep their own saves.
pub(super) fn cancel_save(index: usize) {
    if let Some(queues) = crate::projects::try_local::<Queues>() {
        queues.with_untracked(|queues| {
            if let Some(lane) = queues.borrow_mut().get_mut(&Query::Save(index)) {
                lane.reset();
            }
        });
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

/// Stop pending debounce timers for automatic analysis while keeping the
/// latest coalesced request for Power Save Mode exit.
pub(super) fn suspend_background() {
    let Some(queues) = queues() else {
        return;
    };
    queues.with_untracked(|queues| {
        for (query, lane) in queues.borrow_mut().iter_mut() {
            if query.is_background_analysis() {
                lane.suspend();
            }
        }
    });
}

/// Run at most one coalesced request per automatic analysis lane after Power
/// Save Mode exits, so stale edits never replay as a backlog.
pub(super) fn resume_background() {
    let Some(queues) = queues() else {
        return;
    };
    let queries: Vec<Query> =
        queues.with_untracked(|queues| queues.borrow().keys().copied().collect());
    for query in queries {
        if query.is_background_analysis() {
            query.start();
        }
    }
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store;
    use nsh_core::prelude::*;

    #[component]
    fn PendingSaves() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        crate::plugins::initialize();
        store::seed_plugin_editor();
        let first = Query::Save(0).lane(|lane| lane.ticket.clone());
        let second = Query::Save(1).lane(|lane| lane.ticket.clone());
        // The first save is superseded by a direct write before its
        // formatter answers. Only closing the second file retires its save.
        store::save_active_file();
        assert!(first.cancelled());
        assert!(!second.cancelled());
        store::split_tab(1, store::SplitDirection::Right);
        store::close_tab(1);
        assert!(!second.cancelled());
        store::focus_group(true);
        store::close_tab(1);
        assert!(second.cancelled());
        text("Saves retired")
    }

    #[test]
    fn power_save_defers_only_automatic_background_analysis_queries() {
        for query in [
            Query::Analysis,
            Query::CompanionAnalysis,
            Query::Annotations,
            Query::Structure,
            Query::BreadcrumbPrimary,
            Query::BreadcrumbSplit,
            Query::VisionPrimary,
            Query::VisionSplit,
            Query::LensesPrimary,
            Query::LensesSplit,
            Query::LightbulbPrimary,
            Query::LightbulbSplit,
            Query::GutterPrimary,
            Query::GutterSplit,
            Query::InlayPrimary,
            Query::InlaySplit,
            Query::SemanticPrimary,
            Query::SemanticSplit,
            Query::GitRoots,
            Query::GitStatus,
            Query::GitPrimary,
            Query::GitSplit,
            Query::Index,
        ] {
            assert!(query.is_background_analysis(), "{query:?}");
        }
        for query in [
            Query::Inspection,
            Query::CodeLinter,
            Query::Lint,
            Query::FixDocument,
            Query::SearchText,
            Query::SearchFiles,
            Query::Format,
            Query::Save(0),
            Query::Completion,
            Query::Hover,
            Query::Definition,
            Query::References,
            Query::Workspace,
            Query::Api,
        ] {
            assert!(!query.is_background_analysis(), "{query:?}");
        }
    }

    #[test]
    fn a_direct_write_or_closing_the_last_view_supersedes_only_its_own_save() -> Result<(), String>
    {
        let config = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<PendingSaves>());
        nsh_testing::Headless::start(config)
            .unwrap()
            .wait_for("Saves retired")
    }
}
