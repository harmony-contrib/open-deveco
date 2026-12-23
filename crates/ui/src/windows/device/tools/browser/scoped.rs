//! All debug operations take the exact product and target that owns the
//! visible tree. There is no fallback to an unscoped device path.
use super::*;
use open_deveco_core::{CoreError, DEBUG_FILES_ROOT as ROOT, DebugFiles, TaskContext};
use std::{path::Path, sync::Arc};

#[derive(Clone, PartialEq, Eq)]
pub(super) struct Scope {
    id: String,
    project: PathBuf,
    product: String,
    bundle: String,
}

impl Scope {
    fn selected() -> Self {
        Self {
            id: id(),
            project: store::current_project_root(),
            product: store::active_product(),
            bundle: store::hilog::active_bundle(),
        }
    }
}

fn close() {
    Files::state().with_untracked(|s| s.page.task.cancel());
    Files::close();
}

pub(super) fn mount() {
    cleanup(close);
    let selection = computed(Scope::selected);
    effect(move || {
        let target = selection.get();
        untracked(move || {
            let (changed, scoped) = Files::state().with_untracked(|s| {
                (
                    s.device != target.id
                        || s.page.scope.as_ref().is_some_and(|old| *old != target),
                    s.page.scope.is_some(),
                )
            });
            if !changed {
                return;
            }
            close();
            Files::state().update(|s| {
                s.device.clone_from(&target.id);
                if scoped {
                    // Do not load either a different application's data or
                    // the public device root as a side effect of switching.
                    s.page.scope = Some(target.clone());
                    s.page.address = ROOT.into();
                    s.message = nsh_core::t!("file_tools.changed");
                }
            });
            if !scoped && !target.id.is_empty() {
                root("/".into());
            }
        });
    });
    untracked(|| {
        if store::devices().is_empty() {
            store::refresh_devices();
        }
    });
}

pub(super) fn active() -> bool {
    Files::state().with(|s| s.page.scope.is_some())
}
pub(super) fn label() -> String {
    Files::state().with(|s| {
        s.page
            .scope
            .as_ref()
            .map(|v| v.bundle.clone())
            .unwrap_or_default()
    })
}
pub(super) fn up_disabled() -> bool {
    Files::unavailable()
        || Files::state().with(|s| {
            s.page.root.is_empty()
                || s.page.root == "/"
                || s.page.scope.is_some() && s.page.root == ROOT
        })
}
pub(super) fn sandbox() {
    let target = Scope::selected();
    if !Files::unavailable() && !target.bundle.is_empty() {
        navigate(ROOT.into(), Some(target))
    }
}
pub(super) fn navigate(path: String, scope: Option<Scope>) {
    if Files::unavailable() || preview_open() || Files::confirming() {
        return;
    }
    let path = match path.trim_end_matches('/') {
        "" => "/".to_owned(),
        p => p.to_owned(),
    };
    if scope.is_some()
        && !(path == ROOT || path.strip_prefix(ROOT).is_some_and(|s| s.starts_with('/')))
    {
        Files::message(nsh_core::t!("file_tools.outside"));
        return;
    }
    Files::state().update(|s| {
        // Invalidate pending file pickers as well as asynchronous replies.
        s.epoch = s.epoch.wrapping_add(1);
        s.message.clear();
        s.page = Browser {
            root: path.clone(),
            address: path.clone(),
            scope,
            ..Default::default()
        }
    });
    load(path);
}

pub(super) enum Route<'a> {
    Normal(&'a dyn DeviceService, &'a str),
    Debug(Arc<dyn DebugFiles>),
}

impl Route<'_> {
    pub(super) fn list(&self, dir: &str) -> CoreResult<Vec<Entry>> {
        match self {
            Self::Normal(d, id) => d.list_device_files(id, dir),
            Self::Debug(files) => files.list(dir),
        }
    }
    pub(super) fn pull(&self, item: &Entry, path: &Path) -> CoreResult<()> {
        match self {
            Self::Normal(d, id) if item.is_dir => d.pull_device_directory(id, &item.path, path),
            Self::Normal(d, id) => d.pull_device_file(id, &item.path, path),
            Self::Debug(files) => files.download(&item.path, path, item.is_dir),
        }
    }
    pub(super) fn mkdir(&self, path: &str) -> CoreResult<()> {
        match self {
            Self::Normal(d, id) => d.create_device_directory(id, path),
            Self::Debug(files) => files.mkdir(path),
        }
    }
    pub(super) fn delete(&self, path: &str, recursive: bool) -> CoreResult<()> {
        match self {
            Self::Normal(d, id) => d.delete_device_file(id, path),
            Self::Debug(files) => files.delete(path, recursive),
        }
    }
    pub(super) fn preview(&self, path: &str) -> CoreResult<Preview> {
        match self {
            Self::Normal(d, id) => d.preview_device_file(id, path),
            Self::Debug(files) => files.preview(path),
        }
    }
}

fn binding() -> Option<(Option<Scope>, TaskContext)> {
    if Files::unavailable() {
        return None;
    }
    let (scope, task) =
        Files::state().with_untracked(|s| (s.page.scope.clone(), s.page.task.clone()));
    if scope
        .as_ref()
        .is_some_and(|s| s != &Scope::selected() || s.bundle.is_empty())
    {
        Files::message(nsh_core::t!("file_tools.changed"));
        return None;
    }
    Some((scope, task))
}

pub(super) fn prepare_download(entries: Vec<Entry>, destination: PathBuf) {
    if preview_open() || Files::confirming() {
        return;
    }
    let Some((scope, task)) = binding() else {
        return;
    };
    super::queue_downloads(&entries);
    Files::run(
        move |d, id| {
            d.prepare_device_download(
                id,
                scope.as_ref().map(|s| s.bundle.as_str()),
                &entries,
                &destination,
                &task,
            )
        },
        |plan| {
            if plan.conflicts().is_empty() {
                save_download(plan, DownloadChoice::Skip);
            } else {
                dialogs::ask(dialogs::Prompt::Download(plan), String::new());
            }
        },
    );
}

pub(super) fn save_download(plan: Arc<dyn DeviceDownload>, choice: DownloadChoice) {
    if binding().is_none() {
        return;
    }
    Files::run(
        move |_, _| plan.save(choice),
        |report| {
            super::finish_downloads(
                (!report.failures.is_empty()).then(|| report.failures.join("\n")),
            );
            let mut message = format!(
                "{} {} · {} {} · {} {} · {} {}",
                nsh_core::t!("device_tools.saved"),
                report.saved,
                nsh_core::t!("file_tools.skipped"),
                report.skipped,
                nsh_core::t!("file_tools.renamed"),
                report.renamed.len(),
                nsh_core::t!("file_tools.failed"),
                report.failures.len(),
            );
            for path in &report.renamed {
                message.push_str(&format!("\n{}", path.display()));
            }
            if !report.failures.is_empty() {
                store::notices::post(
                    store::notices::Level::Error,
                    format!(
                        "{}\n{}",
                        nsh_core::t!("file_tools.failed"),
                        report.failures.join("\n")
                    ),
                    None,
                );
            }
            Files::message(message);
        },
    );
}

pub(super) fn run<T: Send + 'static>(
    job: impl FnOnce(Route<'_>) -> CoreResult<T> + Send + 'static,
    finish: impl FnOnce(T) + 'static,
) {
    let Some((scope, task)) = binding() else {
        return;
    };
    Files::run(
        move |d, id| match scope {
            Some(scope) => job(Route::Debug(d.open_debug_files(
                id,
                &scope.bundle,
                &task,
            )?)),
            None => job(Route::Normal(d, id)),
        },
        finish,
    )
}

pub(super) fn run_debug<T: Send + 'static>(
    job: impl FnOnce(&dyn DebugFiles) -> CoreResult<T> + Send + 'static,
    finish: impl FnOnce(T) + 'static,
) {
    run(
        move |route| match route {
            Route::Debug(files) => job(&*files),
            Route::Normal(_, _) => Err(CoreError::InvalidInput(nsh_core::t!("file_tools.changed"))),
        },
        finish,
    );
}

#[derive(Clone)]
pub(super) struct Upload {
    local: PathBuf,
    remote: String,
    version: Option<String>,
}
impl Upload {
    pub(super) fn replacement(&self) -> Option<&str> {
        self.version.as_ref().map(|_| self.remote.as_str())
    }
}

pub(super) fn upload(targets: Vec<(PathBuf, String, bool)>, dir: String) {
    let invalid = nsh_core::t!("device_tools.invalid");
    run_debug(
        move |files| {
            let mut distinct = BTreeSet::new();
            let mut items = Vec::new();
            for (local, remote, directory) in targets {
                if !distinct.insert(remote.clone()) {
                    return Err(CoreError::InvalidInput(invalid));
                }
                let version = files.version(&remote)?;
                if directory && version.is_some() {
                    return Err(CoreError::InvalidInput(invalid));
                }
                items.push(Upload {
                    local,
                    remote,
                    version,
                });
            }
            Ok(items)
        },
        move |items| {
            if items.iter().any(|item| item.version.is_some()) {
                dialogs::ask(dialogs::Prompt::Replace(dir, items), String::new());
            } else {
                send(dir, items);
            }
        },
    );
}

pub(super) fn send(dir: String, items: Vec<Upload>) {
    let queued = items
        .iter()
        .map(|item| {
            (
                item.remote.clone(),
                std::fs::metadata(&item.local).map(|m| m.len()).unwrap_or(0),
            )
        })
        .collect::<Vec<_>>();
    super::queue_uploads(queued);
    run_debug(
        move |files| {
            let mut count = 0;
            for item in items {
                if let Err(err) = files.upload(&item.local, &item.remote, item.version.as_deref()) {
                    return Ok((count, Some(err.to_string())));
                }
                count += 1;
            }
            Ok((count, None))
        },
        move |(count, error)| {
            super::finish_uploads(error.clone());
            load(dir);
            Files::message(
                error.unwrap_or_else(|| {
                    format!("{} · {count}", nsh_core::t!("device_tools.uploaded"))
                }),
            );
        },
    );
}
