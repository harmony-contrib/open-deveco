//! Workspace-scoped cloud operations. The visible analyzer loads reports only
//! after the user connects an account and an application is selected.
#[cfg(test)]
mod tests;
use super::{requests::Query, *};
use open_deveco_core::{
    AppServices, CoreError, CoreResult, DebugSessionConfig, SymbolicatedFaultLog,
    cloud::{Resource, *},
};
use std::{
    collections::BTreeMap,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
};

const RANGE_DAYS: [u16; 3] = [1, 7, 30];

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct ReportKey {
    app_id: String,
    days: u16,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct ReportTarget {
    app_id: String,
    days: u16,
    metrics: bool,
}

#[derive(Clone)]
pub(crate) enum Action {
    Deploy(Resource),
    Sync,
    Mapping(PathBuf),
}

#[derive(Default, Clone)]
pub(crate) enum Report<T> {
    #[default]
    Unrequested,
    Loading,
    Ready(Vec<T>),
    Failed(String),
}

impl<T> Report<T> {
    pub fn rows(&self) -> &[T] {
        match self {
            Self::Ready(rows) => rows,
            _ => &[],
        }
    }
}

#[derive(Default, Clone)]
pub(crate) enum Trace {
    #[default]
    Idle,
    Loading(Arc<AtomicBool>),
    Ready(Box<SymbolicatedFaultLog>),
    Failed(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum RequestorNotice {
    FunctionReset { missing: String, target: String },
    FunctionMissing { missing: String },
}

impl RequestorNotice {
    pub fn message(&self) -> String {
        match self {
            Self::FunctionReset { missing, target } => {
                nsh_core::t!("cloud.function_reset", name = missing, target = target)
            }
            Self::FunctionMissing { missing } => {
                nsh_core::t!("cloud.function_missing", name = missing)
            }
        }
    }
}

#[derive(Default, Clone)]
pub(crate) struct State {
    pub files: Inventory,
    pub selected: Option<Resource>,
    pub draft: Option<Kind>,
    pub draft_error: String,
    pub name: String,
    pub definition: String,
    pub function: String,
    pub body: String,
    pub response: String,
    pub requestor_notice: Option<RequestorNotice>,
    pub requestor_error: Option<String>,
    pub account: Option<String>,
    pub account_error: Option<String>,
    pub apps: Vec<App>,
    pub app: Option<App>,
    pub category: usize,
    pub filters: [String; 5],
    fault_range: usize,
    metric_range: usize,
    pub search: String,
    pub faults: Report<Fault>,
    pub metrics: Report<Metric>,
    fault_cache: BTreeMap<ReportKey, Report<Fault>>,
    metric_cache: BTreeMap<ReportKey, Report<Metric>>,
    pub selected_fault: Option<usize>,
    pub trace: Trace,
    pub mapping: Option<PathBuf>,
    pub symbolicated: bool,
    pub auto_upload: bool,
    release: Option<ReleaseTarget>,
    pub pending: Option<Action>,
    pub status: String,
    loaded: bool,
    session_id: Option<String>,
    operation: Option<Operation>,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum AccountStatus {
    Unconfigured,
    Disconnected {
        endpoint: Option<String>,
    },
    Connected {
        account: String,
        endpoint: Option<String>,
    },
    ExpiredOrFailed {
        account: Option<String>,
        endpoint: Option<String>,
        reason: String,
    },
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Job {
    Local,
    Create,
    Account,
    AccountCheck,
    Disconnect,
    Report,
    Debug,
    AutomaticMapping,
}
#[derive(Clone)]
struct Operation {
    kind: Job,
    receiver: Arc<Mutex<mpsc::Receiver<Event>>>,
    cancel: Arc<AtomicBool>,
    report: Option<ReportTarget>,
}
enum Event {
    Interrupted,
    MissingArchive,
    Debug(Box<DebugSessionSnapshot>),
    Connected(String, Vec<App>),
    AccountVerified(String),
    SignedOut,
    DisconnectedChecked,
    Files(Inventory, Vec<PathBuf>),
    Published(Inventory),
    Response(String, Result<String, String>),
    Faults(ReportKey, Vec<Fault>),
    Metrics(ReportKey, Vec<Metric>),
    Note(String),
    Done,
    Failed(String),
}
pub(crate) fn get<T>(read: impl FnOnce(&State) -> T) -> T {
    state().with(|s| read(&s.cloud))
}
pub(crate) fn edit(write: impl FnOnce(&mut State)) {
    state().update(|s| write(&mut s.cloud));
}
pub(crate) fn busy() -> bool {
    get(|s| s.operation.is_some())
}
/// Every project has its own BuildService. Prepare all replacements before
/// saving global settings so neither a rejected project root nor a failed
/// preferences write can leave an adapter active in only some windows.
pub(super) fn configure_adapter(
    path: &str,
    persist: impl FnOnce() -> CoreResult<()>,
) -> CoreResult<()> {
    let hosts = std::cell::RefCell::new(Vec::new());
    let collect = || {
        hosts
            .borrow_mut()
            .push((app_services().build, current_project_root()))
    };
    collect();
    crate::projects::other_windows(collect);
    apply_adapters(path, &hosts.into_inner(), || {
        persist()?;
        // Cancel work tied to the old account before exposing a new provider.
        adapter_changed();
        crate::projects::other_windows(adapter_changed);
        Ok(())
    })
}

fn apply_adapters(
    path: &str,
    hosts: &[(Arc<dyn open_deveco_core::BuildService>, PathBuf)],
    persist: impl FnOnce() -> CoreResult<()>,
) -> CoreResult<()> {
    let updates = hosts
        .iter()
        .map(|(build, root)| {
            build
                .agc_adapter()
                .ok_or(CoreError::NotImplemented("AGC adapter"))?
                .prepare(path, root)
        })
        .collect::<CoreResult<Vec<_>>>()?;
    if updates.windows(2).any(|pair| pair[0].path != pair[1].path) {
        return Err(CoreError::InvalidInput(nsh_core::t!("agc.conflict")));
    }
    persist()?;
    for update in updates {
        (update.apply)();
    }
    Ok(())
}

fn adapter_changed() {
    edit(State::adapter_changed);
}

#[cfg(test)]
pub(crate) fn seed_adapter_for_test(active_path: &str, saved_pref: &str) {
    let _ = configure_adapter(active_path, || {
        state().update(|s| s.preferences.agc_cli = saved_pref.to_owned());
        Ok(())
    });
}

pub(crate) fn has_adapter_slot() -> bool {
    app_services().build.agc_adapter().is_some()
}

pub(crate) fn account_status() -> AccountStatus {
    let services = app_services();
    let provider_ready = services
        .build
        .cloud_runtime()
        .and_then(|runtime| runtime.provider())
        .is_some();
    let active_endpoint = services
        .build
        .agc_adapter()
        .and_then(|adapter| adapter.active_path())
        .map(|path| open_deveco_core::path::display_path(&path));
    state().with(|s| {
        let saved_cli = s.preferences.agc_cli.trim();
        let account = s.cloud.account.clone();
        let account_error = s.cloud.account_error.clone();
        let endpoint = active_endpoint.or_else(|| {
            (!saved_cli.is_empty())
                .then(|| open_deveco_core::path::display_path(std::path::Path::new(saved_cli)))
        });
        if !provider_ready {
            if let Some(reason) = account_error {
                return AccountStatus::ExpiredOrFailed {
                    account,
                    endpoint,
                    reason,
                };
            }
            if !saved_cli.is_empty() {
                return AccountStatus::ExpiredOrFailed {
                    account: None,
                    endpoint,
                    reason: nsh_core::t!("agc.invalid"),
                };
            }
            return AccountStatus::Unconfigured;
        }
        if let Some(reason) = account_error {
            return AccountStatus::ExpiredOrFailed {
                account,
                endpoint,
                reason,
            };
        }
        match account {
            Some(account) => AccountStatus::Connected { account, endpoint },
            None => AccountStatus::Disconnected { endpoint },
        }
    })
}

pub(crate) fn configured() -> bool {
    // The provider itself is held by the host, outside NSH's reactive state.
    state().with(|_| {
        app_services()
            .build
            .cloud_runtime()
            .and_then(|r| r.provider())
            .is_some()
    })
}
pub(crate) fn cancel() {
    get(|s| {
        if let Some(op) = &s.operation {
            op.cancel.store(true, Ordering::Release)
        }
    })
}
pub(super) fn cancel_debug() {
    get(|s| s.cancel_job(Job::Debug));
}
pub(super) fn reset() {
    cancel();
    edit(|s| {
        s.clear_detail();
        *s = State::default();
    });
}
fn start(
    kind: Job,
    work: impl FnOnce(AppServices, Arc<AtomicBool>, &mpsc::Sender<Event>) -> CoreResult<Event>
    + Send
    + 'static,
) {
    start_with_report(kind, None, work);
}
fn start_with_report(
    kind: Job,
    report: Option<ReportTarget>,
    work: impl FnOnce(AppServices, Arc<AtomicBool>, &mpsc::Sender<Event>) -> CoreResult<Event>
    + Send
    + 'static,
) {
    if busy() {
        return;
    }
    let services = app_services();
    let (tx, rx) = mpsc::channel();
    let cancel = Arc::new(AtomicBool::new(false));
    edit(|s| {
        s.status.clear();
        s.operation = Some(Operation {
            kind,
            receiver: Arc::new(Mutex::new(rx)),
            cancel: cancel.clone(),
            report,
        });
    });
    std::thread::spawn(move || {
        let result = work(services, cancel, &tx);
        let _ = tx.send(result.unwrap_or_else(|e| Event::Failed(e.to_string())));
    });
}
impl State {
    fn adapter_changed(&mut self) {
        // Discard callbacks carrying the previous account. Local function
        // requests, inventory scans and debugging have no AGC dependency.
        if self.operation.as_ref().is_some_and(|op| {
            matches!(
                op.kind,
                Job::Account
                    | Job::AccountCheck
                    | Job::Disconnect
                    | Job::Report
                    | Job::AutomaticMapping
            )
        }) && let Some(op) = self.operation.take()
        {
            op.cancel.store(true, Ordering::Release);
        }
        self.account = None;
        self.account_error = None;
        self.apps.clear();
        self.select_app(None);
        self.select_mapping(None);
    }

    fn cancel_job(&self, kind: Job) {
        if let Some(op) = &self.operation
            && op.kind == kind
        {
            op.cancel.store(true, Ordering::Release);
        }
    }
    fn allow_upload(&mut self, value: bool) {
        self.auto_upload = value;
        if !value {
            self.release = None;
            self.cancel_job(Job::AutomaticMapping);
        }
    }
    fn missing_archive(&mut self) {
        self.status = nsh_core::t!("cloud.missing");
        notices::post(notices::Level::Warning, self.status.clone(), None);
    }
    pub(crate) fn has_functions(&self) -> bool {
        self.files
            .resources
            .iter()
            .any(|r| r.kind == Kind::Function)
    }

    fn update_inventory(
        &mut self,
        files: Inventory,
        first: Option<&PathBuf>,
    ) -> Option<RequestorNotice> {
        let created = first.and_then(|p| {
            files
                .resources
                .iter()
                .find(|r| p == &r.path || p.parent() == Some(&r.path))
                .cloned()
        });
        self.selected = created
            .clone()
            .or_else(|| self.selected.take().filter(|r| files.resources.contains(r)));
        if self
            .mapping
            .as_ref()
            .is_some_and(|p| !files.archives.contains(p))
        {
            self.select_mapping(None);
        } else if self.files.archives.is_empty() && self.mapping.is_none() {
            // Preselect the upload target without changing the raw stack view.
            self.mapping = files.archives.first().cloned();
        }
        if first.is_some() {
            self.draft = None;
        }
        let mut notice = None;
        if let Some(created_fn) = created.as_ref().filter(|r| r.kind == Kind::Function) {
            if self.function != created_fn.name {
                self.function.clone_from(&created_fn.name);
                self.response.clear();
                self.requestor_error = None;
            }
            self.requestor_notice = None;
        } else {
            let exists = !self.function.is_empty()
                && files
                    .resources
                    .iter()
                    .any(|r| r.kind == Kind::Function && r.name == self.function);
            if !exists {
                let fallback = self
                    .selected
                    .as_ref()
                    .filter(|r| r.kind == Kind::Function)
                    .map(|r| r.name.clone())
                    .or_else(|| {
                        files
                            .resources
                            .iter()
                            .find(|r| r.kind == Kind::Function)
                            .map(|r| r.name.clone())
                    })
                    .unwrap_or_default();
                let previous = std::mem::replace(&mut self.function, fallback);
                self.response.clear();
                self.requestor_error = None;
                if !previous.is_empty() {
                    let next_notice = if self.function.is_empty() {
                        RequestorNotice::FunctionMissing { missing: previous }
                    } else {
                        RequestorNotice::FunctionReset {
                            missing: previous,
                            target: self.function.clone(),
                        }
                    };
                    self.requestor_notice = Some(next_notice.clone());
                    notice = Some(next_notice);
                }
            }
        }
        if self.body.is_empty() {
            self.body = "{}".into()
        }
        self.files = files;
        notice
    }
    pub fn showing_metrics(&self) -> bool {
        self.category == 4
    }
    pub fn range(&self) -> usize {
        if self.showing_metrics() {
            self.metric_range
        } else {
            self.fault_range
        }
    }
    fn report_key(&self, metrics: bool) -> Option<ReportKey> {
        let app = self.app.as_ref()?;
        let range = if metrics {
            self.metric_range
        } else {
            self.fault_range
        };
        Some(ReportKey {
            app_id: app.id.clone(),
            days: RANGE_DAYS[range],
        })
    }
    fn cached_faults(&self) -> Report<Fault> {
        self.report_key(false)
            .and_then(|key| self.fault_cache.get(&key))
            .cloned()
            .unwrap_or(Report::Unrequested)
    }
    fn cached_metrics(&self) -> Report<Metric> {
        self.report_key(true)
            .and_then(|key| self.metric_cache.get(&key))
            .cloned()
            .unwrap_or(Report::Unrequested)
    }
    fn clear_loading_report(&mut self, target: &ReportTarget) {
        let key = ReportKey {
            app_id: target.app_id.clone(),
            days: target.days,
        };
        if target.metrics {
            if matches!(self.metric_cache.get(&key), Some(Report::Loading)) {
                self.metric_cache.remove(&key);
            }
            if self.report_key(true).as_ref() == Some(&key)
                && matches!(self.metrics, Report::Loading)
            {
                self.metrics = Report::Unrequested;
            }
        } else {
            if matches!(self.fault_cache.get(&key), Some(Report::Loading)) {
                self.fault_cache.remove(&key);
            }
            if self.report_key(false).as_ref() == Some(&key)
                && matches!(self.faults, Report::Loading)
            {
                self.faults = Report::Unrequested;
            }
        }
    }
    pub fn set_range(&mut self, range: usize) {
        if self.range() == range {
            return;
        }
        // Only the visible page's own query can be superseded. During a
        // different job, poll will start the new range once the slot is free.
        let metrics = self.showing_metrics();
        let loading = if metrics {
            matches!(self.metrics, Report::Loading)
        } else {
            matches!(self.faults, Report::Loading)
        };
        if loading && let Some(op) = self.operation.take() {
            op.cancel.store(true, Ordering::Release);
            if let Some(target) = op.report {
                self.clear_loading_report(&target);
            }
        }
        if metrics {
            self.metric_range = range;
            self.metrics = self.cached_metrics();
        } else {
            self.fault_range = range;
            self.faults = self.cached_faults();
            self.select_first_fault();
        }
    }
    fn needs_report(&self) -> bool {
        let metrics = self.showing_metrics();
        let Some(key) = self.report_key(metrics) else {
            return false;
        };
        if metrics {
            matches!(self.metrics, Report::Unrequested) && !self.metric_cache.contains_key(&key)
        } else {
            matches!(self.faults, Report::Unrequested) && !self.fault_cache.contains_key(&key)
        }
    }
    pub fn can_choose_app(&self) -> bool {
        !self.apps.is_empty()
            && self
                .operation
                .as_ref()
                .is_none_or(|op| op.kind == Job::Report)
    }
    pub fn choose_app(&mut self, app: &App) {
        if !self.can_choose_app() || self.app.as_ref() == Some(app) || !self.apps.contains(app) {
            return;
        }
        // Retire the receiver as well as cancelling the provider. A late
        // success or failure belongs to the old application.
        if let Some(op) = self.operation.take() {
            op.cancel.store(true, Ordering::Release);
        }
        self.select_app(Some(app.clone()));
    }
    fn select_app(&mut self, app: Option<App>) {
        self.app = app;
        // DevEco resets the Reports search to Last Week on app change.
        // Metrics has its own time filter and retains it across apps.
        self.fault_cache.clear();
        self.metric_cache.clear();
        self.faults = Report::Unrequested;
        self.metrics = Report::Unrequested;
        self.clear_detail();
        self.search.clear();
        self.filters = Default::default();
        self.fault_range = 1;
        if self.app.is_none() {
            self.metric_range = 0;
        }
        self.allow_upload(false);
        self.pending = None;
        self.status.clear();
    }
    fn clear_trace(&mut self) {
        if let Trace::Loading(cancel) = &self.trace {
            cancel.store(true, Ordering::Release);
        }
        self.trace = Trace::Idle;
    }
    fn clear_detail(&mut self) {
        self.clear_trace();
        self.selected_fault = None;
    }
    pub fn select_mapping(&mut self, path: Option<PathBuf>) {
        // The menu may unmount as its label changes. Invalidate the old
        // result and publish the new target in the same update.
        self.clear_trace();
        self.symbolicated = path.is_some();
        self.mapping = path;
    }
    pub fn show_stack(&mut self, symbolicated: bool) {
        self.clear_trace();
        self.symbolicated = symbolicated;
        if symbolicated && self.mapping.is_none() {
            self.mapping = self.files.archives.first().cloned();
        }
    }
    pub fn select_first_fault(&mut self) {
        self.clear_detail();
        self.selected_fault = self.faults.rows().iter().position(|f| self.matches(f));
    }
    pub fn matches(&self, f: &Fault) -> bool {
        let category = match f.kind.to_ascii_lowercase().as_str() {
            "oom" => 1,
            "anr" | "freeze" | "app freeze" | "appfreeze" => 2,
            "leak" | "resource leak" => 3,
            _ => 0,
        };
        self.category == category
            && f.fingerprint
                .to_lowercase()
                .contains(&self.search.to_lowercase())
            && self
                .filters
                .iter()
                .zip(properties(f))
                .all(|(expected, actual)| expected.is_empty() || expected == actual)
    }
}
pub(crate) fn properties(f: &Fault) -> [&str; 5] {
    [
        &f.app_version,
        &f.system_version,
        &f.model,
        &f.phone_version,
        &f.release_type,
    ]
}

pub(super) fn poll() {
    poll_trace();
    if state().with_untracked(|s| {
        s.screen == AppScreen::Workspace
            && !s.cloud.loaded
            && (s.tool_visible(LeftToolTab::Cloud)
                || s.tool_visible(BottomTab::Operation)
                || s.tool_visible(BottomTab::Requestor))
    }) && !busy()
    {
        refresh();
    }
    let Some(op) = get(|s| s.operation.clone()) else {
        // App selection is shared with CloudDev. Defer a hidden page until
        // it is visible, and never retry empty or failed responses on a tick.
        if state().with_untracked(|s| {
            s.screen == AppScreen::Workspace
                && s.tool_visible(BottomTab::Operation)
                && s.cloud.needs_report()
        }) {
            reports();
        }
        return;
    };
    let event = match op
        .receiver
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .try_recv()
    {
        Ok(event) => event,
        Err(mpsc::TryRecvError::Empty) => return,
        Err(mpsc::TryRecvError::Disconnected) => Event::Failed(nsh_core::t!("cloud.interrupted")),
    };
    if let Event::Debug(snapshot) = event {
        if op.cancel.load(Ordering::Acquire) || debug_active() || build_busy() {
            cancel();
            return;
        }
        state().update(|s| {
            s.cloud.session_id = Some(snapshot.session_id.clone());
            s.record_session(*snapshot);
            s.open_tool(BottomTab::Debug);
        });
        return;
    }
    let mut open = None;
    let mut notice = None;
    let bundle = state().with(configurations::active_bundle);
    state().update(|s| {
        if let Some(sid) = s.cloud.session_id.take()
            && s.debug_snapshot
                .as_ref()
                .is_some_and(|d| d.session_id == sid)
        {
            s.clear_debug_session();
            if s.tool_visible(BottomTab::Debug) {
                s.open_tool(BottomTab::Requestor);
            }
        }
        let c = &mut s.cloud;
        c.operation = None;
        // Providers may return a successful response after cancellation.
        let event = if op.cancel.load(Ordering::Acquire) && !matches!(event, Event::SignedOut) {
            match op.kind {
                Job::Report => Event::Failed(nsh_core::t!("cloud.interrupted")),
                Job::Local | Job::Debug => Event::Interrupted,
                Job::Account
                | Job::AccountCheck
                | Job::Disconnect
                | Job::Create
                | Job::AutomaticMapping => event,
            }
        } else {
            event
        };
        match event {
            Event::Interrupted => c.status = nsh_core::t!("cloud.interrupted"),
            Event::MissingArchive => c.missing_archive(),
            Event::Connected(account, apps) => {
                c.account = Some(account);
                c.account_error = None;
                c.select_app(apps.iter().find(|app| app.bundle == bundle).cloned());
                c.apps = apps;
            }
            Event::AccountVerified(account) => {
                c.account = Some(account);
                c.account_error = None;
            }
            Event::SignedOut => {
                c.account = None;
                c.apps.clear();
                c.select_app(None);
                if op.kind == Job::Disconnect {
                    c.account_error = None;
                } else {
                    let message = nsh_core::t!("cloud.account_expired");
                    c.account_error = Some(message.clone());
                    c.status = message;
                }
            }
            Event::DisconnectedChecked => {
                c.account = None;
                c.account_error = None;
            }
            Event::Published(files) => {
                notice = c.update_inventory(files, None);
                c.status = nsh_core::t!("cloud.done");
            }
            Event::Files(files, created) => {
                open = created.into_iter().next();
                notice = c.update_inventory(files, open.as_ref());
            }
            Event::Response(function, result) => {
                if c.function == function {
                    match result {
                        Ok(value) => {
                            c.response = value;
                            c.requestor_error = None;
                        }
                        Err(message) => c.requestor_error = Some(message),
                    }
                }
            }
            Event::Faults(key, faults) => {
                if c.app.as_ref().is_some_and(|a| a.id == key.app_id) {
                    c.fault_cache
                        .insert(key.clone(), Report::Ready(faults.clone()));
                    if c.report_key(false).as_ref() == Some(&key) {
                        c.faults = Report::Ready(faults);
                        c.select_first_fault();
                    }
                }
            }
            Event::Metrics(key, metrics) => {
                if c.app.as_ref().is_some_and(|a| a.id == key.app_id) {
                    c.metric_cache
                        .insert(key.clone(), Report::Ready(metrics.clone()));
                    if c.report_key(true).as_ref() == Some(&key) {
                        c.metrics = Report::Ready(metrics);
                    }
                }
            }
            Event::Failed(note) if op.kind == Job::Report => {
                if let Some(target) = op.report.as_ref() {
                    if c.app.as_ref().is_some_and(|a| a.id == target.app_id) {
                        let key = ReportKey {
                            app_id: target.app_id.clone(),
                            days: target.days,
                        };
                        if target.metrics {
                            c.metric_cache
                                .insert(key.clone(), Report::Failed(note.clone()));
                            if c.report_key(true).as_ref() == Some(&key) {
                                c.metrics = Report::Failed(note);
                            }
                        } else {
                            c.fault_cache
                                .insert(key.clone(), Report::Failed(note.clone()));
                            if c.report_key(false).as_ref() == Some(&key) {
                                c.faults = Report::Failed(note);
                            }
                        }
                    }
                } else if matches!(c.faults, Report::Loading) {
                    c.faults = Report::Failed(note);
                } else if matches!(c.metrics, Report::Loading) {
                    c.metrics = Report::Failed(note);
                }
            }
            Event::Failed(message) if op.kind == Job::Create => c.draft_error = message,
            Event::Failed(message)
                if matches!(op.kind, Job::Account | Job::AccountCheck | Job::Disconnect) =>
            {
                c.account_error = Some(message.clone());
                c.status = message;
            }
            Event::Note(note) | Event::Failed(note) => c.status = note,
            Event::Done => c.status = nsh_core::t!("cloud.done"),
            Event::Debug(_) => unreachable!(),
        }
    });
    if let Some(notice) = notice {
        notices::post(notices::Level::Warning, notice.message(), None);
    }
    if let Some(file) = open {
        refresh_workspace_tree();
        open_diagnostic_location(file, 1, 1);
    }
}

pub(crate) fn refresh() {
    scan(None)
}
pub(crate) fn creating() -> bool {
    get(|s| {
        s.operation
            .as_ref()
            .is_some_and(|op| op.kind == Job::Create)
    })
}

pub(crate) fn cancel_draft() {
    if !creating() {
        edit(|s| s.draft = None);
    }
}

pub(crate) fn can_create() -> bool {
    get(|s| {
        s.operation.is_none()
            && s.draft
                .is_some_and(|kind| kind == Kind::Program || !s.name.trim().is_empty())
    })
}

/// Open the CloudDev draft form for a resource kind from `New` menus.
pub(crate) fn begin_draft(kind: Kind) {
    edit(|s| {
        s.pending = None;
        s.draft = Some(kind);
        s.draft_error.clear();
        s.name = s
            .selected
            .as_ref()
            .filter(|r| {
                matches!(
                    (kind, r.kind),
                    (Kind::InvokeInterface, Kind::Function) | (Kind::DataEntry, Kind::ObjectType)
                )
            })
            .map(|r| r.name.clone())
            .unwrap_or_default();
        s.definition = match kind {
            Kind::DataEntry => r#"[{"id":1,"name":"Alice"}]"#,
            Kind::ObjectType => {
                r#"{"fields":[{"name":"id","type":"number","primaryKey":true,"notNull":true,"encrypted":false,"indexed":true},{"name":"name","type":"string","primaryKey":false,"notNull":false,"encrypted":false,"indexed":false}],"indexes":[],"permissions":[{"role":"owner","read":true,"write":true,"create":true,"delete":true},{"role":"authenticated","read":true,"write":true,"create":false,"delete":false},{"role":"everyone","read":true,"write":false,"create":false,"delete":false}]}"#
            }
            Kind::ArkDataUtd => r#"{"description":"","filenameExtensions":[]}"#,
            _ => "",
        }
        .into()
    });
    show_cloud_tab();
}

pub(crate) fn open_panel() {
    show_cloud_tab();
}

pub(crate) fn open_settings() {
    crate::store::select_settings_page(crate::store::SettingsPage::Build);
}

fn show_cloud_tab() {
    state().update(|s| s.open_tool(LeftToolTab::Cloud));
}

/// Context action for a CloudProgram resource. The confirmation sheet still
/// requires a connected AGC account and selected application.
pub(crate) fn deploy(resource: Resource) {
    edit(|s| {
        s.selected = Some(resource.clone());
        s.pending = Some(Action::Deploy(resource));
    });
    show_cloud_tab();
}

pub(crate) fn sync_schema() {
    edit(|s| s.pending = Some(Action::Sync));
    show_cloud_tab();
}

pub(crate) fn deploy_arkdata() {
    let root = current_project_root();
    let fallback = Resource {
        kind: Kind::ArkDataUtd,
        name: "ArkData".into(),
        path: root.join("CloudProgram/arkdata"),
    };
    let resource = get(|s| {
        s.selected
            .clone()
            .filter(|r| r.kind == Kind::ArkDataUtd)
            .or_else(|| {
                s.files
                    .resources
                    .iter()
                    .find(|r| r.kind == Kind::ArkDataUtd)
                    .cloned()
            })
            .unwrap_or(fallback)
    });
    deploy(resource);
}

/// Regenerate server and client models from the existing object types.
pub(crate) fn generate_models() {
    let root = current_project_root();
    let module = state().with(|s| configurations::active(s).module_name.clone());
    let service = app_services().project;
    let work_root = root.clone();
    let work_module = module.clone();
    crate::plugins::app_owner().run(|| {
        spawn(async move {
            let result = blocking(move || -> Result<Vec<PathBuf>, String> {
                let cloud = service
                    .cloud_project()
                    .ok_or_else(|| "CloudProgram".to_owned())?;
                cloud
                    .generate_models(&work_root, &work_module)
                    .map_err(|e| e.to_string())
            })
            .await;
            if current_project_root() != root || current_screen() != AppScreen::Workspace {
                return;
            }
            match result {
                Ok(Ok(files)) => {
                    super::refresh_workspace_tree();
                    edit(|s| s.status = nsh_core::t!("cloud.models_done"));
                    if let Some(file) = files
                        .iter()
                        .find(|p| p.extension().is_some_and(|e| e == "ets"))
                        .or_else(|| files.first())
                    {
                        super::open_diagnostic_location(file.clone(), 1, 1);
                    }
                }
                Ok(Err(e)) => edit(|s| s.status = e),
                Err(e) => edit(|s| s.status = e.to_string()),
            }
        });
    });
}

pub(crate) fn create() {
    if !can_create() {
        return;
    }
    let request = state().with(|s| {
        s.cloud.draft.map(|kind| Scaffold {
            kind,
            name: s.cloud.name.trim().to_owned(),
            definition: s.cloud.definition.clone(),
            module: configurations::active(s).module_name.clone(),
        })
    });
    if request.is_some() {
        scan(request)
    }
}
fn scan(request: Option<Scaffold>) {
    if busy() {
        return;
    }
    let root = current_project_root();
    edit(|s| {
        if !s.loaded {
            s.fault_range = 1
        }
        s.loaded = true
    });
    let job = if request.is_some() {
        edit(|s| s.draft_error.clear());
        Job::Create
    } else {
        Job::Local
    };
    start(job, move |svc, _, _| {
        let project = svc
            .project
            .cloud_project()
            .ok_or(CoreError::NotImplemented("CloudProgram"))?;
        let created = if let Some(req) = request {
            project.create(&root, &req)?
        } else {
            vec![]
        };
        Ok(Event::Files(project.inventory(&root)?, created))
    });
}
fn select_function(s: &mut IdeState, function: String) {
    s.cloud.requestor_notice = None;
    if s.cloud.function != function {
        s.cloud.function = function;
        s.cloud.response.clear();
        s.cloud.requestor_error = None;
    }
    s.open_tool(BottomTab::Requestor);
}
pub(crate) fn request(function: String) {
    state().update(|s| select_function(s, function))
}

pub(crate) fn open_resource(resource: Resource, preview: bool) {
    let path = match resource.kind {
        Kind::Program => None,
        Kind::Function => Some(resource.path.join("index.js")),
        _ => Some(resource.path.clone()),
    };
    // Selecting a resource rebuilds the row. Route the editor action
    // through the project owner before that row leaves the tree.
    if let Some(path) = path {
        crate::projects::after_render(move || {
            if let Some(index) = editor::indexed_file(&path) {
                if preview {
                    preview_file(index);
                } else {
                    keep_tab(focused_group(), index);
                    crate::editor::activate_file(index);
                }
            } else {
                open_diagnostic_location(path, 1, 1);
            }
        });
    }
    state().update(|s| {
        if resource.kind == Kind::Function {
            select_function(s, resource.name.clone());
        }
        s.cloud.selected = Some(resource);
    });
}
pub(crate) fn invoke(debug: bool) {
    if busy() || (debug && (build_busy() || debug_active())) {
        return;
    }
    let function = get(|s| s.function.clone());
    if function.is_empty() {
        return;
    }
    let default_folder = current_project_root()
        .join("CloudProgram/cloudfunctions")
        .join(&function);
    let resource_folder = get(|s| {
        s.files
            .resources
            .iter()
            .find(|r| r.kind == Kind::Function && r.name == function)
            .map(|r| r.path.clone())
    });
    if has_dirty_path(|p| {
        p.starts_with(&default_folder) || resource_folder.as_ref().is_some_and(|f| p.starts_with(f))
    }) {
        edit(|s| s.requestor_error = Some(nsh_core::t!("cloud.save")));
        return;
    }
    let (inv, config) = state().with(|s| {
        (
            Invocation {
                root: s.project.root.clone(),
                function: s.cloud.function.clone(),
                body: s.cloud.body.clone(),
                toolchain: s.toolchain.clone(),
                debug,
            },
            DebugSessionConfig {
                workspace_root: Some(s.project.root.clone()),
                toolchain: Some(s.toolchain.clone()),
                initial_breakpoints: s.breakpoints.clone(),
                watches: s.watches.clone(),
                exceptions: s.exceptions,
                ..Default::default()
            },
        )
    });
    edit(|s| {
        s.response.clear();
        s.requestor_error = None;
        s.requestor_notice = None;
    });
    let kind = if debug { Job::Debug } else { Job::Local };
    let missing = nsh_core::t!("failures.snapshot");
    let closed = nsh_core::t!("failures.workspace_closed");
    start(kind, move |svc, cancel, tx| {
        let runtime = svc
            .build
            .cloud_runtime()
            .ok_or(CoreError::NotImplemented("Node.js"))?;
        let mut handle = None;
        let output = runtime.invoke(&inv, cancel, &mut |info| {
            let h = svc.dap.attach_node(&info, config.clone())?;
            let snap = svc.dap.snapshot(&h.session_id);
            handle = Some(h);
            let snap = snap.ok_or_else(|| CoreError::ProcessFailed(missing.clone()))?;
            tx.send(Event::Debug(Box::new(snap)))
                .map_err(|_| CoreError::ProcessFailed(closed.clone()))
        });
        if let Some(handle) = handle
            && let Err(err) = svc.dap.stop_session(&handle)
        {
            log::warn!("Cloud debug session ended: {err}")
        }
        Ok(Event::Response(
            inv.function,
            output.map_err(|e| e.to_string()),
        ))
    })
}

fn remote(
    kind: Job,
    work: impl FnOnce(&dyn Agc, &AtomicBool) -> CoreResult<Event> + Send + 'static,
) {
    remote_with_report(kind, None, work);
}
fn remote_with_report(
    kind: Job,
    report: Option<ReportTarget>,
    work: impl FnOnce(&dyn Agc, &AtomicBool) -> CoreResult<Event> + Send + 'static,
) {
    if !configured() {
        edit(|s| s.status = nsh_core::t!("cloud.setup"));
        return;
    }
    let account = get(|s| s.account.clone());
    start_with_report(kind, report, move |svc, cancel, _| {
        let provider = svc
            .build
            .cloud_runtime()
            .and_then(|r| r.provider())
            .ok_or(CoreError::NotImplemented("AGC"))?;
        // A different workspace can sign out or switch the adapter account.
        if account.is_some() && provider.account(&cancel)? != account {
            return Ok(Event::SignedOut);
        }
        work(provider, &cancel)
    })
}
pub(crate) fn connect() {
    if !configured() {
        edit(|s| s.status = nsh_core::t!("cloud.setup"));
        return;
    }
    // `connect()` must not abort via `remote`'s stale-account check when the
    // cached UI account is stale/expired and `provider.account()` now returns `None`,
    // so Reconnect calls `provider.sign_in()` in one click.
    start_with_report(Job::Account, None, move |svc, cancel, _| {
        let provider = svc
            .build
            .cloud_runtime()
            .and_then(|r| r.provider())
            .ok_or(CoreError::NotImplemented("AGC"))?;
        let account = match provider.account(&cancel)? {
            Some(name) => name,
            None => provider.sign_in(&cancel)?,
        };
        Ok(Event::Connected(account, provider.projects(&cancel)?))
    })
}
pub(crate) fn disconnect() {
    remote(Job::Disconnect, |provider, cancel| {
        provider.sign_out(cancel).map(|()| Event::SignedOut)
    })
}

pub(crate) fn refresh_account() {
    if !configured() {
        edit(|s| s.account = None);
        return;
    }
    let previous = get(|s| s.account.clone());
    start_with_report(Job::AccountCheck, None, move |svc, cancel, _| {
        let provider = svc
            .build
            .cloud_runtime()
            .and_then(|r| r.provider())
            .ok_or(CoreError::NotImplemented("AGC"))?;
        match provider.account(&cancel)? {
            Some(account) => {
                if previous.as_ref() == Some(&account) {
                    Ok(Event::AccountVerified(account))
                } else {
                    Ok(Event::Connected(account, provider.projects(&cancel)?))
                }
            }
            None => {
                if previous.is_some() {
                    Ok(Event::SignedOut)
                } else {
                    Ok(Event::DisconnectedChecked)
                }
            }
        }
    });
}
pub(crate) fn reports() {
    if busy() {
        return;
    }
    let (Some(app), days, metrics) =
        get(|s| (s.app.clone(), RANGE_DAYS[s.range()], s.showing_metrics()))
    else {
        return;
    };
    let target = ReportTarget {
        app_id: app.id.clone(),
        days,
        metrics,
    };
    let key = ReportKey {
        app_id: app.id.clone(),
        days,
    };
    edit(|s| {
        if metrics {
            s.metric_cache.insert(key, Report::Loading);
            s.metrics = Report::Loading;
        } else {
            s.fault_cache.insert(key, Report::Loading);
            s.faults = Report::Loading;
            s.clear_detail();
        }
    });
    let report_key = ReportKey {
        app_id: app.id.clone(),
        days,
    };
    remote_with_report(Job::Report, Some(target), move |provider, cancel| {
        if metrics {
            provider
                .metrics(&app, days, cancel)
                .map(|rows| Event::Metrics(report_key, rows))
        } else {
            provider
                .faults(&app, days, cancel)
                .map(|rows| Event::Faults(report_key, rows))
        }
    })
}
pub(crate) fn inspect(index: usize) {
    edit(|s| {
        if s.faults.rows().get(index).is_some_and(|f| s.matches(f)) {
            s.clear_detail();
            s.selected_fault = Some(index);
        }
    });
}

pub(crate) fn cancel_trace() {
    Query::FaultTrace.cancel();
    edit(|s| {
        if let Trace::Loading(cancel) = &s.trace {
            cancel.store(true, Ordering::Release);
            s.trace = Trace::Failed(nsh_core::t!("cloud.interrupted"));
        }
    });
}

// Use the per-window query queue so a slow map reader cannot block account
// actions. Only the latest selection waits behind the running reader.
fn poll_trace() {
    let Some((fault, root, archive, tools)) = state().with_untracked(|s| {
        let cloud = &s.cloud;
        if !cloud.symbolicated || !matches!(cloud.trace, Trace::Idle) {
            return None;
        }
        let fault = cloud.faults.rows().get(cloud.selected_fault?)?;
        if fault.stack.trim().is_empty() {
            return None;
        }
        Some((
            fault.clone(),
            s.project.root.clone(),
            cloud.mapping.clone()?,
            s.toolchain.clone(),
        ))
    }) else {
        return;
    };
    let profiler = app_services().profiler;
    let cancel = Arc::new(AtomicBool::new(false));
    edit(|s| s.trace = Trace::Loading(cancel.clone()));
    let worker = cancel.clone();
    Query::FaultTrace.schedule(
        move |_, _| {
            profiler
                .symbolicate_cloud_fault(&fault, &root, Some(&archive), &tools, worker)
                .map_err(|e| e.to_string())
        },
        move |result| {
            // An app, category or filter can invalidate the selection without
            // scheduling a replacement, even if the profiler returned success.
            if !cancel.load(Ordering::Acquire) {
                edit(|s| {
                    s.trace = match result {
                        Ok(trace) => Trace::Ready(Box::new(trace)),
                        Err(message) => Trace::Failed(message),
                    }
                });
            }
        },
    );
}

pub(crate) fn review() {
    let Some(app) = get(|s| s.app.clone()) else {
        return;
    };
    remote(Job::Account, move |p, c| {
        p.review_status(&app, c).map(Event::Note)
    })
}
pub(crate) fn confirm() {
    if busy() {
        return;
    }
    let (Some(action), Some(app)) = get(|s| (s.pending.clone(), s.app.clone())) else {
        return;
    };
    let root = current_project_root();
    if has_dirty_path(|p| p.starts_with(root.join("CloudProgram"))) {
        edit(|s| s.status = nsh_core::t!("cloud.save"));
        return;
    }
    edit(|s| s.pending = None);
    remote(Job::Account, move |p, c| {
        match action {
            Action::Deploy(resource) => p.deploy(&app, &root, &resource, c)?,
            Action::Sync => p.sync_schema(&app, &root, c)?,
            Action::Mapping(path) => p.upload_mapping(&app, &path, c)?,
        }
        Ok(Event::Done)
    })
}

/// Capture the exact workspace, account and application before building.
/// Switching apps or revoking the opt-in also invalidates in-flight grants.
#[derive(Clone, PartialEq, Eq)]
struct ReleaseTarget {
    root: PathBuf,
    account: String,
    app: App,
    product: String,
}
pub(crate) fn allow_upload(value: bool) {
    edit(|s| s.allow_upload(value));
}
fn release_target() -> Option<ReleaseTarget> {
    state().with(|s| {
        let app = s.cloud.app.as_ref()?;
        if !s.cloud.auto_upload
            || app.bundle.is_empty()
            || app.bundle != configurations::active_bundle(s)
        {
            return None;
        }
        Some(ReleaseTarget {
            root: s.project.root.clone(),
            account: s.cloud.account.clone()?,
            app: app.clone(),
            product: configurations::active(s).product_name.clone(),
        })
    })
}
pub(super) fn discard_release() {
    edit(|s| s.release = None);
}
pub(super) fn begin_release() {
    let target = release_target();
    edit(|s| s.release = target)
}
pub(super) fn package_built(package: Option<&open_deveco_core::BuildArtifact>) {
    let mut release = None;
    edit(|s| release = s.release.take());
    let (Some(target), Some(artifact)) = (release, package) else {
        return;
    };
    if let Some(dir) = artifact.output_path.parent() {
        upload_release(target, dir.to_owned());
    }
}
pub(super) fn archives_built(archives: &[open_deveco_core::ReleaseArchive]) {
    let mut release = None;
    edit(|s| release = s.release.take());
    let Some(target) = release else { return };
    if let Some(archive) = archives
        .iter()
        .find(|r| r.product == target.product && r.bundle == target.app.bundle)
    {
        upload_release(target, archive.directory.clone());
    }
}
fn upload_release(target: ReleaseTarget, dir: PathBuf) {
    if release_target().as_ref() != Some(&target) {
        return;
    }
    if !target.matches(&dir) {
        // An ordinary APP build writes to build/outputs. Never substitute
        // a mapping from a different release or a previous archive.
        edit(State::missing_archive);
        return;
    }
    if busy() {
        edit(|s| s.status = nsh_core::t!("cloud.waiting"));
        return;
    }
    start(Job::AutomaticMapping, move |svc, cancel, _| {
        let files = svc
            .project
            .cloud_project()
            .ok_or(CoreError::NotImplemented("CloudProgram"))?
            .inventory(&target.root)?;
        let provider = svc
            .build
            .cloud_runtime()
            .and_then(|r| r.provider())
            .ok_or(CoreError::NotImplemented("AGC"))?;
        send_mappings(provider, &target, &dir, files, &cancel)
    });
}

fn send_mappings(
    provider: &dyn Agc,
    target: &ReleaseTarget,
    dir: &std::path::Path,
    files: Inventory,
    cancel: &AtomicBool,
) -> CoreResult<Event> {
    if cancel.load(Ordering::Acquire) {
        return Ok(Event::Interrupted);
    }
    if provider.account(cancel)?.as_ref() != Some(&target.account) {
        return Ok(Event::SignedOut);
    }
    let mut uploaded = false;
    for module in files.archives.iter().filter(|p| p.parent() == Some(dir)) {
        // Account and upload calls may block. A provider can finish a request
        // already in flight, but a revoked grant must not start another one.
        if cancel.load(Ordering::Acquire) {
            return Ok(Event::Interrupted);
        }
        provider.upload_mapping(&target.app, module, cancel)?;
        uploaded = true;
    }
    if !uploaded {
        return Ok(Event::MissingArchive);
    }
    Ok(Event::Published(files))
}
impl ReleaseTarget {
    fn matches(&self, dir: &std::path::Path) -> bool {
        dir.file_name().is_some_and(|n| n == self.product.as_str())
            && dir
                .parent()
                .and_then(|batch| batch.parent())
                .is_some_and(|base| {
                    open_deveco_core::path::to_posix_rel_path(&self.root, base).as_deref()
                        == Some("build/releases")
                })
    }
}
