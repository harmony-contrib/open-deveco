//! Persistent PreviewerLog state shared by the Previewer and its tool window.
//!
//! The right-hand Previewer is mounted and disposed with its slot. Its logs,
//! failure reason and retry target therefore live in the project scope so
//! hiding the Previewer or switching right tools never discards them.
use super::*;
use open_deveco_core::PreviewTarget;
use open_deveco_core::{PreviewEntryProblem, PreviewFailure, PreviewFailureKind};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};

const MAX_ROWS: usize = 2000;

#[derive(Clone, Default)]
pub(crate) struct LogState {
    rows: Vec<SharedString>,
    failure: Option<PreviewFailure>,
}

impl LogState {
    fn push(&mut self, viewport: usize, line: String) {
        if self.rows.len() >= MAX_ROWS {
            self.rows.drain(..128);
        }
        self.rows.push(format!("[{}] {line}", viewport + 1).into());
    }
}

fn log_state() -> Signal<LogState> {
    crate::projects::local::<LogState>()
}

#[derive(Clone, Default)]
struct Pending(Option<(PathBuf, Option<SharedString>)>);

fn pending() -> Signal<Pending> {
    crate::projects::local::<Pending>()
}

pub(crate) fn rows() -> Vec<SharedString> {
    log_state().with(|state| state.rows.clone())
}

pub(crate) fn failure() -> Option<PreviewFailure> {
    log_state().with(|state| state.failure.clone())
}

pub(crate) fn has_output() -> bool {
    log_state().with(|state| !state.rows.is_empty() || state.failure.is_some())
}

pub(crate) fn append(viewport: usize, line: impl Into<String>) {
    let line = line.into();
    log_state().update(|state| state.push(viewport, line));
}

pub(crate) fn clear() {
    log_state().update(|state| state.rows.clear());
}

pub(crate) fn clear_failure() {
    if log_state().with_untracked(|state| state.failure.is_some()) {
        log_state().update(|state| state.failure = None);
    }
}

pub(crate) fn record_failure(failure: PreviewFailure) {
    log_state().update(|state| state.failure = Some(failure));
}

pub(crate) fn failure_title_key(kind: PreviewFailureKind) -> &'static str {
    match kind {
        PreviewFailureKind::NotModuleFile => "panels.preview_failure_not_module",
        PreviewFailureKind::UnsupportedFile => "panels.preview_failure_unsupported",
        PreviewFailureKind::Compile => "panels.preview_failure_compile",
        PreviewFailureKind::Runtime => "panels.preview_failure_runtime",
        PreviewFailureKind::SdkUnavailable => "panels.preview_failure_sdk",
        PreviewFailureKind::Other => "panels.preview_failure_other",
    }
}

pub(crate) fn failure_hint_key(kind: PreviewFailureKind) -> Option<&'static str> {
    match kind {
        PreviewFailureKind::NotModuleFile | PreviewFailureKind::UnsupportedFile => {
            Some("panels.preview_error_not_module_hint")
        }
        PreviewFailureKind::Compile => Some("panels.preview_error_compile_hint"),
        PreviewFailureKind::SdkUnavailable => Some("panels.preview_error_sdk_hint"),
        _ => None,
    }
}

fn display_entry(path: &Path) -> String {
    let root = state().with_untracked(|state| state.project.root.clone());
    open_deveco_core::path::to_posix_rel_path(&root, path)
        .unwrap_or_else(|| open_deveco_core::path::display_path(path))
}

pub(crate) fn failure_reason(failure: &PreviewFailure) -> SharedString {
    let file = failure
        .entry_file
        .as_deref()
        .map(display_entry)
        .unwrap_or_default();
    match failure.kind {
        PreviewFailureKind::NotModuleFile => {
            nsh_core::t!("panels.preview_error_not_module", file = file.as_str()).into()
        }
        PreviewFailureKind::UnsupportedFile => {
            nsh_core::t!("panels.preview_error_unsupported", file = file.as_str()).into()
        }
        _ if !failure.message.is_empty() => failure.message.clone().into(),
        PreviewFailureKind::Compile => nsh_core::t!("panels.preview_failure_compile").into(),
        PreviewFailureKind::Runtime => nsh_core::t!("panels.preview_failure_runtime").into(),
        PreviewFailureKind::SdkUnavailable => nsh_core::t!("panels.preview_failure_sdk").into(),
        PreviewFailureKind::Other => nsh_core::t!("panels.preview_failure_other").into(),
    }
}

pub(crate) fn failure_summary(failure: &PreviewFailure) -> String {
    let mut out = format!(
        "{}: {}",
        nsh_core::t!(failure_title_key(failure.kind)),
        failure_reason(failure)
    );
    for detail in &failure.details {
        if !detail.trim().is_empty() {
            out.push('\n');
            out.push_str(detail);
        }
    }
    out
}

pub(crate) fn record_entry_failure(path: &Path, problem: PreviewEntryProblem) -> PreviewFailure {
    let kind = match problem {
        PreviewEntryProblem::NotModuleFile => PreviewFailureKind::NotModuleFile,
        PreviewEntryProblem::UnsupportedFile => PreviewFailureKind::UnsupportedFile,
    };
    let failure = PreviewFailure {
        kind,
        message: String::new(),
        entry_file: Some(path.to_path_buf()),
        details: Vec::new(),
    };
    let changed = log_state().with_untracked(|state| state.failure.as_ref() != Some(&failure));
    record_failure(failure.clone());
    if changed {
        append(0, failure_reason(&failure).to_string());
    }
    failure
}

pub(crate) fn record_update_failure(
    entry: Option<PathBuf>,
    error: Option<String>,
    failure: Option<PreviewFailure>,
    logs: &[String],
) {
    let error_text = error.clone();
    let failure = match failure {
        Some(failure) => failure,
        None => {
            let Some(error) = error else {
                return;
            };
            PreviewFailure::from_output(&error, entry, logs)
        }
    };
    let already_logged = error_text
        .as_deref()
        .is_some_and(|error| logs.iter().any(|line| line.contains(error)))
        || logs
            .iter()
            .any(|line| line.contains(failure.message.as_str()));
    record_failure(failure.clone());
    if !already_logged && !failure.message.is_empty() {
        append(0, failure.message);
    }
}

pub(crate) fn can_retry() -> bool {
    failure().and_then(|failure| failure.entry_file).is_some()
}

pub(crate) fn can_open_source() -> bool {
    failure().and_then(|failure| failure.entry_file).is_some()
}

pub(crate) fn open_source() {
    let Some(path) = failure().and_then(|failure| failure.entry_file) else {
        return;
    };
    super::editor::open_diagnostic_location(path, 1, 1);
}

pub(crate) fn request(entry: Option<(PathBuf, Option<SharedString>)>) {
    pending().set(Pending(entry));
}

pub(crate) fn take_request() -> Option<(PathBuf, Option<SharedString>)> {
    let signal = pending();
    let request = signal.with_untracked(|pending| pending.0.clone());
    if request.is_some() {
        signal.set(Pending(None));
    }
    request
}

pub(crate) fn open_tool() {
    super::dock::ensure_tool(super::BottomTab::PreviewerLog);
}

pub(crate) fn retry() {
    let Some(path) = failure().and_then(|failure| failure.entry_file) else {
        return;
    };
    let content = super::project::search_content(&path).or_else(|| {
        path.is_file()
            .then(|| {
                crate::services::app_services()
                    .project
                    .read_project_file(&path)
                    .ok()
                    .map(SharedString::from)
            })
            .flatten()
    });
    request(Some((path, content)));
    super::build::open_previewer();
}

pub(crate) fn reset() {
    log_state().set(LogState::default());
    pending().set(Pending(None));
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct TargetRequest {
    pub nonce: u64,
    pub path: PathBuf,
    pub component: Option<String>,
    pub title: String,
    pub card: bool,
}

static NEXT: AtomicU64 = AtomicU64::new(1);

pub(crate) fn target_request() -> Signal<Option<TargetRequest>> {
    crate::projects::local::<Option<TargetRequest>>()
}

pub(crate) fn request_target(path: PathBuf, component: String, title: String, card: bool) {
    let nonce = NEXT.fetch_add(1, Ordering::Relaxed);
    target_request().set(Some(TargetRequest {
        nonce,
        path,
        component: (!component.trim().is_empty()).then_some(component),
        title,
        card,
    }));
    super::dock::ensure_tool(super::RightPanelTab::Previewer);
}

pub(crate) fn consume(nonce: u64) {
    let signal = target_request();
    if signal.with_untracked(|current| {
        current
            .as_ref()
            .is_some_and(|request| request.nonce == nonce)
    }) {
        signal.set(None);
    }
}

pub(crate) fn matching_target<'a>(
    targets: &'a [PreviewTarget],
    request: &TargetRequest,
) -> Option<&'a PreviewTarget> {
    if let Some(component) = request.component.as_deref() {
        if let Some(target) = targets.iter().find(|target| {
            target.component.as_deref() == Some(component)
                && (request.title.is_empty() || target.title == request.title)
        }) {
            return Some(target);
        }
        if let Some(target) = targets
            .iter()
            .find(|target| target.component.as_deref() == Some(component))
        {
            return Some(target);
        }
    }
    targets
        .iter()
        .find(|target| !request.title.is_empty() && target.title == request.title)
        .or_else(|| {
            targets
                .iter()
                .find(|target| (request.card && target.card) || target.title == request.title)
                .or_else(|| targets.first())
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use open_deveco_core::PreviewDeviceProfile;

    #[test]
    fn matching_target_prefers_component_and_title_over_default() {
        let entry = PreviewTarget {
            title: "Index".into(),
            ..Default::default()
        };
        let preview = PreviewTarget {
            title: "Dark".into(),
            component: Some("Card".into()),
            card: false,
            profile: PreviewDeviceProfile::default(),
        };
        let request = TargetRequest {
            nonce: 1,
            path: "Page.ets".into(),
            component: Some("Card".into()),
            title: "Dark".into(),
            card: false,
        };
        let targets = [entry, preview.clone()];
        assert_eq!(matching_target(&targets, &request), Some(&preview));
        let fallback = TargetRequest {
            title: "Missing".into(),
            component: None,
            ..request
        };
        assert_eq!(matching_target(&targets, &fallback), Some(&targets[0]));
    }
}
