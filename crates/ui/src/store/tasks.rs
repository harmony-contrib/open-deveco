//! Project-window background tasks. A shared execution slot owns build,
//! sync and package installs. Queries and transfers have distinct lifetimes.
use super::{Activity, emulator, inspection, requests::Query, sdk, state};
use crate::i18n::tr;
use nsh_core::prelude::*;
use open_deveco_core::plugin::host::PluginTaskUpdate;
use open_deveco_core::{EmulatorCommand, EmulatorStatus, SdkDownloadStage, TaskContext};
use std::{
    path::Path,
    sync::{Arc, atomic::AtomicBool},
};

// Keep the task's handle alive while a popup row refers to it. Reusing a
// build/SDK slot must never redirect an earlier row's click to the new job.
#[derive(Clone, Debug)]
pub(crate) struct Instance(Arc<AtomicBool>);

impl PartialEq for Instance {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}
impl Eq for Instance {}
impl std::hash::Hash for Instance {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        std::ptr::hash(Arc::as_ptr(&self.0), state);
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Id {
    Execution(Instance),
    Sdk(Instance),
    RegistrySearch,
    Devices,
    Emulator(String, Option<u32>),
    Image(u64),
    Worker(u64),
    Plugin(String, String),
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Task {
    pub id: Id,
    pub name: SharedString,
    pub detail: SharedString,
    pub progress: Option<f32>,
    pub cancellable: bool,
}

#[derive(Clone)]
enum Origin {
    Query(Query),
    Reindex,
    Remote {
        title: &'static str,
        repository: SharedString,
    },
}

#[derive(Clone)]
struct Worker {
    id: Id,
    source: Origin,
    task: TaskContext,
    units: Option<(usize, usize)>,
    cancellable: bool,
}

impl Worker {
    fn snapshot(&self) -> Task {
        let (key, mut detail) = match &self.source {
            Origin::Query(Query::Index) | Origin::Reindex => {
                ("status.indexing", SharedString::default())
            }
            Origin::Query(Query::Inspection) => ("inspection.running", SharedString::default()),
            Origin::Query(Query::CodeLinter) => {
                let key = inspection::linter::results().with(|s| match &s.scope {
                    inspection::linter::Scope::Full => "inspection.full",
                    inspection::linter::Scope::Incremental => "inspection.incremental",
                    inspection::linter::Scope::Sarif(_) => "inspection.import",
                });
                ("inspection.linter", tr(key)())
            }
            Origin::Remote { title, repository } => (*title, repository.clone()),
            Origin::Query(_) => unreachable!("untracked query"),
        };
        let progress = self.units.map(|(done, total)| {
            let count = format!("{done}/{total}");
            detail = if detail.is_empty() {
                count.into()
            } else {
                format!("{detail} · {count}").into()
            };
            done as f32 / total as f32
        });
        if self.task.cancelled() {
            detail = tr("status.build_cancelling")();
        }
        Task {
            id: self.id.clone(),
            name: tr(key)(),
            detail,
            progress,
            cancellable: self.cancellable,
        }
    }
}

#[derive(Default, Clone)]
struct Registry {
    serial: u64,
    workers: Vec<Worker>,
    plugin_tasks: Vec<Task>,
}

/// Upsert or remove a status-bar task reported by a plugin invocation.
pub(crate) fn plugin_update(update: PluginTaskUpdate) {
    let id = Id::Plugin(update.plugin_id, update.task_id.clone());
    registry().update(|r| {
        r.plugin_tasks.retain(|task| task.id != id);
        if update.active {
            r.plugin_tasks.push(Task {
                id,
                name: update.task_id.into(),
                detail: update.message.into(),
                progress: Some(update.fraction.clamp(0.0, 1.0)),
                cancellable: update.cancellable,
            });
        }
    });
}

pub(crate) fn clear_plugin_tasks() {
    registry().update(|r| r.plugin_tasks.clear());
}

fn registry() -> Signal<Registry> {
    crate::projects::local::<Registry>()
}

fn register(source: Origin, task: &TaskContext) -> Id {
    let mut id = Id::Worker(0);
    registry().update(|r| {
        if let Origin::Query(q) = &source {
            r.workers
                .retain(|w| !matches!(w.source,Origin::Query(prev) if prev == *q));
        }
        r.serial += 1;
        id = Id::Worker(r.serial);
        r.workers.push(Worker {
            id: id.clone(),
            source,
            task: task.clone(),
            units: task.progress(),
            cancellable: task.cancellable(),
        });
    });
    id
}

fn tracked(query: Query) -> bool {
    matches!(query, Query::Inspection | Query::CodeLinter | Query::Index)
}

pub(super) fn track(query: Query, task: &TaskContext) {
    if tracked(query) {
        register(Origin::Query(query), task);
    }
}

pub(super) fn forget(query: Query) {
    if tracked(query) {
        registry().update(|r| {
            r.workers
                .retain(|w| !matches!(w.source,Origin::Query(prev) if prev == query))
        });
    }
}

pub(super) fn clear_queries() {
    registry().update(|r| {
        r.workers.retain(|w| {
            if matches!(w.source, Origin::Reindex) {
                w.task.cancel();
            }
            matches!(w.source, Origin::Remote { .. })
        })
    });
}

pub(super) fn start_reindex() -> (Id, TaskContext) {
    let task = TaskContext::default();
    (register(Origin::Reindex, &task), task)
}

pub(crate) fn start_remote(title: &'static str, root: &Path) -> (Id, TaskContext) {
    let task = TaskContext::default();
    let repository = root
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
        .into();
    let id = register(Origin::Remote { title, repository }, &task);
    (id, task)
}

pub(crate) fn finish(id: Id) {
    registry().update(|r| r.workers.retain(|w| w.id != id));
}

// Coalesce worker updates on the existing UI pump, rather than enqueueing
// a GUI callback for every file in a large checkout.
pub(super) fn poll() {
    let registry = registry();
    if registry.with_untracked(|r| {
        r.workers
            .iter()
            .any(|w| w.units != w.task.progress() || w.cancellable != w.task.cancellable())
    }) {
        registry.update(|r| {
            for w in &mut r.workers {
                w.units = w.task.progress();
                w.cancellable = w.task.cancellable();
            }
        });
    }
}

fn fraction(done: u64, total: u64) -> Option<f32> {
    (total > 0).then(|| done.min(total) as f32 / total as f32)
}

pub(crate) fn pending() -> Vec<Task> {
    let mut tasks = Vec::new();
    if let Some((activity, handle)) = state().with(|s| {
        let handle = s
            .job
            .as_ref()
            .map(|j| j.cancel_flag())
            .or_else(|| s.native_job.as_ref().map(|j| j.cancel.clone()))?;
        Some((s.activity()?, Instance(handle)))
    }) {
        tasks.push(Task {
            id: Id::Execution(handle),
            name: super::progress_label(),
            detail: if activity == Activity::Packages {
                state().with(|s| s.ohpm_notice.clone().unwrap_or_default())
            } else {
                super::selected_module_label()
            },
            progress: None,
            cancellable: super::can_cancel(),
        });
    }
    if super::ohpm_busy() && super::activity() != Some(Activity::Packages) {
        tasks.push(Task {
            id: Id::RegistrySearch,
            name: tr("status.ohpm_searching")(),
            detail: super::ohpm_search_query().into(),
            progress: None,
            cancellable: false,
        });
    }
    if super::sdk_busy() {
        let progress = super::sdk_progress();
        let cancelling = sdk::sdk_cancelling();
        tasks.push(Task {
            id: Id::Sdk(Instance(sdk::sdk_cancel())),
            name: tr(if cancelling {
                "modals.sdk_cancelling"
            } else {
                "modals.sdk_busy"
            })(),
            detail: progress
                .as_ref()
                .map(|p| p.package_name.clone().into())
                .unwrap_or_default(),
            progress: progress
                .filter(|p| p.stage == SdkDownloadStage::Downloading)
                .and_then(|p| fraction(p.downloaded_bytes, p.total_bytes)),
            cancellable: state().with(|s| s.sdk_installing) && !cancelling,
        });
    }
    emulator::state().with(|s| {
        if s.downloading {
            let transfer = s.inventory.download.as_ref();
            tasks.push(Task {
                id: Id::Image(s.download_generation),
                name: tr("emulator.download")(),
                detail: transfer
                    .map(|d| d.image_id.clone().into())
                    .unwrap_or_else(|| tr("emulator.images")()),
                progress: transfer.and_then(|d| fraction(d.received, d.total)),
                cancellable: true,
            });
        }
        for item in &s.inventory.instances {
            let key = match item.status {
                EmulatorStatus::Starting => "emulator.starting",
                EmulatorStatus::Stopping => "emulator.stopping",
                _ => continue,
            };
            tasks.push(Task {
                id: Id::Emulator(item.id.clone(), item.pid),
                name: tr(key)(),
                detail: item.spec.name.clone().into(),
                progress: None,
                cancellable: !s.busy && item.status == EmulatorStatus::Starting,
            });
        }
    });
    if super::devices_refreshing() {
        tasks.push(Task {
            id: Id::Devices,
            name: tr("panels.refresh_devices")(),
            detail: SharedString::default(),
            progress: None,
            cancellable: false,
        });
    }
    registry().with(|r| {
        tasks.extend(r.workers.iter().map(Worker::snapshot));
        tasks.extend(r.plugin_tasks.iter().cloned());
    });
    tasks
}

pub(crate) fn has_cancellable() -> bool {
    pending().into_iter().any(|t| t.cancellable)
}

pub(crate) fn cancel_all() {
    for task in pending() {
        if task.cancellable {
            cancel(task.id);
        }
    }
}

pub(crate) fn cancel(id: Id) {
    if !untracked(pending)
        .iter()
        .any(|t| t.id == id && t.cancellable)
    {
        return;
    }
    match id {
        Id::Execution(_) => super::cancel_active_build(),
        Id::Sdk(_) => super::cancel_sdk_task(),
        Id::Emulator(device, _) => emulator::execute(EmulatorCommand::Stop(device)),
        Id::Image(_) => emulator::cancel(),
        Id::Worker(_) => {
            let active =
                registry().with_untracked(|r| r.workers.iter().find(|w| w.id == id).cloned());
            if let Some(worker) = active {
                match worker.source {
                    Origin::Query(Query::Inspection) => inspection::stop(),
                    Origin::Query(Query::CodeLinter) => inspection::linter::stop(),
                    Origin::Query(query) => query.cancel(),
                    Origin::Reindex | Origin::Remote { .. } => {
                        worker.task.cancel();
                        poll();
                    }
                }
            }
        }
        Id::Plugin(plugin_id, task_id) => {
            if crate::plugins::cancel_task(&plugin_id, &task_id) {
                registry().update(|r| {
                    if let Some(task) = r
                        .plugin_tasks
                        .iter_mut()
                        .find(|task| task.id == Id::Plugin(plugin_id.clone(), task_id.clone()))
                    {
                        task.cancellable = false;
                    }
                });
            }
        }
        Id::Devices | Id::RegistrySearch => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nsh_base::button;
    use open_deveco_core::SdkDownloadProgress;

    #[component]
    fn TaskHarness() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        crate::plugins::initialize();
        state().update(|s| {
            s.sdk_busy = true;
            s.sdk_installing = true;
            s.sdk_progress = Some(SdkDownloadProgress {
                package_name: "SDK 12".into(),
                downloaded_bytes: 30,
                total_bytes: 100,
                stage: SdkDownloadStage::Downloading,
                message: None,
            });
            s.job = Some(super::super::execution::Job::new(Activity::Packages));
            s.ohpm_busy = true;
        });
        let previous = pending()
            .into_iter()
            .find(|t| matches!(t.id, Id::Execution(_)))
            .unwrap()
            .id;
        state().update(|s| s.job = Some(super::super::execution::Job::new(Activity::Packages)));
        cancel(previous);
        assert!(super::super::can_cancel());
        let (old, _) = start_remote("vcs.pull", Path::new("old"));
        finish(old.clone());
        let (new, transfer) = start_remote("vcs.fetch", Path::new("current"));
        cancel(old);
        assert!(!transfer.cancelled());
        view()
            .size_full()
            .flex_col()
            .child(text(move || {
                let jobs = pending();
                let percent = jobs
                    .iter()
                    .find(|t| matches!(t.id, Id::Sdk(_)))
                    .and_then(|t| t.progress)
                    .unwrap_or_default()
                    * 100.;
                format!(
                    "{} tasks, {:.0}% SDK, Git stopped {}",
                    jobs.len(),
                    percent,
                    transfer.cancelled()
                )
            }))
            .child(
                button()
                    .on_press(move || cancel(new.clone()))
                    .child(text("Stop transfer")),
            )
            .child(text(|| {
                format!("SDK stopped {}", state().with(|_| sdk::sdk_cancelling()))
            }))
            .child(
                button()
                    .on_press(|| cancel(Id::Sdk(Instance(sdk::sdk_cancel()))))
                    .child(text("Stop SDK")),
            )
    }

    #[test]
    fn concurrent_tasks_use_distinct_cancellation_and_one_package_slot() -> Result<(), String> {
        let mut ui = nsh_testing::Headless::start(nsh_engine::EngineConfig::new(
            nsh_testing::windowed_root::<TaskHarness>(),
        ))
        .expect("background task list");
        ui.wait_for("3 tasks, 30% SDK, Git stopped false")?;
        ui.press("Stop transfer")?;
        ui.wait_for("3 tasks, 30% SDK, Git stopped true")?;
        ui.wait_for("SDK stopped false")?;
        ui.press("Stop SDK")?;
        ui.wait_for("SDK stopped true")
    }

    #[component]
    fn IndexHarness() -> impl IntoElement {
        use std::sync::atomic::Ordering;
        use std::time::{Duration, Instant};
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        crate::plugins::initialize();
        let stopped = Arc::new(AtomicBool::new(false));
        let worker = stopped.clone();
        let stopped_text = signal(false);
        let _poll = set_interval(Duration::from_millis(15), move || {
            poll();
            if stopped.load(Ordering::Acquire) {
                stopped_text.set(true);
            }
        });
        let (other_id, other) = start_remote("vcs.pull", Path::new("peer"));
        Query::Index.schedule(
            move |_, ticket| {
                ticket.report(3, 12).map_err(|e| e.to_string())?;
                let start = Instant::now();
                while !ticket.cancelled() && start.elapsed() < Duration::from_secs(5) {
                    std::thread::sleep(Duration::from_millis(5));
                }
                worker.store(ticket.cancelled(), Ordering::Release);
                Ok(())
            },
            |_| panic!("cancelled index must not publish a result"),
        );
        view()
            .size_full()
            .flex_col()
            .child(text(move || {
                let tasks = pending();
                let percent = tasks.iter().find_map(|t| t.progress).unwrap_or_default() * 100.;
                format!(
                    "{} jobs, {:.0}% index, stopped {}, Git stopped {}",
                    tasks.len(),
                    percent,
                    stopped_text.get(),
                    other.cancelled()
                )
            }))
            .child(
                button()
                    .on_press(move || {
                        let id = pending().into_iter().find(|t| t.id != other_id).unwrap().id;
                        cancel(id);
                    })
                    .child(text("Stop index")),
            )
    }

    #[test]
    fn progress_reaches_the_ui_and_only_the_selected_worker_stops() -> Result<(), String> {
        let mut ui = nsh_testing::Headless::start(nsh_engine::EngineConfig::new(
            nsh_testing::windowed_root::<IndexHarness>(),
        ))
        .expect("task query");
        ui.wait_for("2 jobs, 25% index, stopped false, Git stopped false")?;
        ui.press("Stop index")?;
        ui.wait_for("1 jobs, 0% index, stopped true, Git stopped false")
    }
}
