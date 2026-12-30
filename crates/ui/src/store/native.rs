//! Native builds share the workspace output bar and stop button with Arkdown.
//! Each run owns a channel. Dropping it on workspace close invalidates late events.
use super::*;
use open_deveco_core::{
    CoreResult, LanguageBuildAction, LanguageBuildReport, LanguageBuildRequest,
};
use std::path::Path;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
    mpsc,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct NativeProject {
    pub language: LanguageId,
    pub label: SharedString,
    root: PathBuf,
}

impl NativeProject {
    pub(crate) fn actions(&self) -> impl Iterator<Item = (LanguageBuildAction, &'static str)> {
        use LanguageBuildAction::{Build, Clean, GenerateBindings, Test};
        [Build, Test, GenerateBindings, Clean]
            .into_iter()
            .map(move |action| (action, action_label(self.language, action)))
    }
}

#[cfg(test)]
pub(crate) fn test_cpp_project(root: PathBuf) -> NativeProject {
    NativeProject {
        language: LanguageId::Cpp,
        label: "CMakeLists.txt".into(),
        root,
    }
}

fn action_label(language: LanguageId, action: LanguageBuildAction) -> &'static str {
    match action {
        LanguageBuildAction::Build => "menu.native_build",
        LanguageBuildAction::Test if language == LanguageId::Rust => "rust_tests.run",
        LanguageBuildAction::Test => "menu.native_test",
        LanguageBuildAction::GenerateBindings => "menu.generate_bindings",
        LanguageBuildAction::Clean => "menu.native_clean",
    }
}

fn project(entry: &FileEntry) -> Option<NativeProject> {
    let language = match entry.full_path.file_name()?.to_str()? {
        "cjpm.toml" => LanguageId::Cangjie,
        "Cargo.toml" => LanguageId::Rust,
        "CMakeLists.txt" => LanguageId::Cpp,
        _ => return None,
    };
    Some(NativeProject {
        language,
        label: entry.path.clone(),
        root: entry.full_path.parent()?.to_owned(),
    })
}

pub(super) fn index(files: &[FileEntry]) -> Vec<NativeProject> {
    files.iter().filter_map(project).collect()
}

pub(crate) fn projects() -> Vec<NativeProject> {
    state().with(|s| s.native_projects.clone())
}

#[derive(Clone, Default)]
struct PrepareDeferred(bool);

fn set_prepare_deferred(value: bool) {
    let slot = crate::projects::local::<PrepareDeferred>();
    if slot.with_untracked(|current| current.0) != value {
        slot.set(PrepareDeferred(value));
    }
}

pub(super) fn resume_after_power_save() {
    let pending = crate::projects::local::<PrepareDeferred>().with_untracked(|deferred| deferred.0);
    if pending {
        set_prepare_deferred(false);
        prepare_async(false);
    }
    poll_configure();
}

pub(super) fn prepare(reload_cpp: bool) {
    if !reload_cpp && super::power_save::enabled() {
        set_prepare_deferred(true);
        return;
    }
    if !reload_cpp {
        set_prepare_deferred(false);
    }
    let (root, languages) = state().with_untracked(|s| {
        (
            s.project.root.clone(),
            s.native_projects
                .iter()
                .map(|p| p.language)
                .collect::<Vec<_>>(),
        )
    });
    app_services()
        .lsp
        .prepare_native(&root, &languages, reload_cpp);
}

/// Spawns native LSP preparation off the UI thread so starting clangd or
/// rust-analyzer never stalls user interaction after opening a project.
pub(super) fn prepare_async(reload_cpp: bool) {
    if !reload_cpp && super::power_save::enabled() {
        set_prepare_deferred(true);
        return;
    }
    if !reload_cpp {
        set_prepare_deferred(false);
    }
    let (root, languages) = state().with_untracked(|s| {
        (
            s.project.root.clone(),
            s.native_projects
                .iter()
                .map(|p| p.language)
                .collect::<Vec<_>>(),
        )
    });
    let lsp = app_services().lsp;
    std::thread::spawn(move || {
        lsp.prepare_native(&root, &languages, reload_cpp);
    });
}

enum Event {
    Line(String),
    Done(CoreResult<LanguageBuildReport>),
}

#[derive(Clone)]
pub(super) struct Job {
    pub(super) action: LanguageBuildAction,
    pub(super) cancel: Arc<AtomicBool>,
    events: Arc<Mutex<Receiver<Event>>>,
    language: LanguageId,
}

pub(super) fn reset(s: &mut IdeState) {
    if let Some(job) = s.native_job.take() {
        job.cancel.store(true, Ordering::Release);
    }
    s.cmake_queue.clear();
    s.native_projects.clear();
    cpp::reset(s);
    s.native_diagnostics.clear();
}

pub(crate) fn start(project: &NativeProject, action: LanguageBuildAction) {
    run(project, action, false);
}

pub(crate) fn refresh(project: &NativeProject) {
    if project.language != LanguageId::Cpp {
        return;
    }
    if state().with(|s| {
        s.files
            .iter()
            .any(|f| f.dirty && f.full_path == project.root.join("CMakeLists.txt"))
    }) {
        set_status_custom(nsh_core::t!("scaffold.save_first"));
        return;
    }
    state().update(|s| {
        s.cmake_changes
            .retain(|path| !path.starts_with(&project.root));
    });
    run(project, LanguageBuildAction::Build, true);
}

/// Nearest configured CMake project root containing `path`.
pub(super) fn cmake_root_for(s: &IdeState, path: &Path) -> Option<PathBuf> {
    s.native_projects
        .iter()
        .filter(|project| project.language == LanguageId::Cpp && path.starts_with(&project.root))
        .min_by_key(|project| project.root.components().count())
        .map(|project| project.root.clone())
        .or_else(|| path.parent().map(Path::to_path_buf))
}

/// Reload the CMake project containing `path` after a build file edit.
/// Missing projects are not invented from an arbitrary file path.
pub(crate) fn reload_cmake(path: &Path) -> bool {
    if super::trust::safe_mode_active() {
        return false;
    }
    let project = state().with_untracked(|s| {
        s.native_projects
            .iter()
            .filter(|p| p.language == LanguageId::Cpp && path.starts_with(&p.root))
            .min_by_key(|p| p.root.components().count())
            .cloned()
    });
    let Some(project) = project else {
        return false;
    };
    refresh(&project);
    true
}

fn run(project: &NativeProject, action: LanguageBuildAction, refresh: bool) {
    if super::trust::safe_mode_active() {
        super::trust::report_blocked();
        return;
    }
    let services = app_services();
    let tool = match project.language {
        LanguageId::Cangjie => services.cj.clone(),
        LanguageId::Cpp => services.cpp.clone(),
        LanguageId::Rust => services.rs.clone(),
        _ => return,
    };
    let Some(settings) = state().with(|s| {
        (s.activity().is_none() && s.native_projects.contains(project)).then(|| {
            let mut settings = s.toolchain.clone();
            settings.native_workspace = Some(s.project.root.clone());
            settings.native_profile = s
                .profiles
                .items
                .get(s.profiles.active)
                .map(|c| (c.build_mode.as_str().to_owned(), c.target_name.clone()));
            settings
        })
    }) else {
        return;
    };
    if project.language == LanguageId::Rust
        && action == LanguageBuildAction::Test
        && has_dirty_path(|path| {
            path.starts_with(&project.root)
                && (path.extension().is_some_and(|e| e == "rs")
                    || path.ends_with("Cargo.toml")
                    || path.ends_with("Cargo.lock"))
        })
    {
        set_status_custom(nsh_core::t!("testing.save"));
        return;
    }
    if action == LanguageBuildAction::GenerateBindings
        && state().with_untracked(|s| {
            s.files.iter().any(|f| {
                f.dirty
                    && (f.full_path.starts_with(&project.root)
                        || (matches!(project.language, LanguageId::Cangjie | LanguageId::Rust)
                            && project
                                .root
                                .ancestors()
                                .take_while(|d| d.starts_with(&s.project.root))
                                .any(|d| {
                                    f.full_path == d.join("oh-package.json5")
                                        || f.full_path == d.join("build-profile.json5")
                                        || f.full_path.starts_with(d.join("libs"))
                                        || f.full_path.starts_with(d.join("types"))
                                })))
            })
        })
    {
        state().update(|s| s.status_message = StatusText::Key("status.bindings_save"));
        return;
    }
    launch(
        project,
        action,
        settings,
        Some(if refresh {
            build_output::Rerun::RefreshCpp(project.clone())
        } else {
            build_output::Rerun::Native(project.clone(), action)
        }),
        move |job| {
            if refresh {
                tool.cpp_assistant()
                    .ok_or(open_deveco_core::CoreError::NotImplemented("CMake"))
                    .and_then(|cpp| cpp.refresh(job))
            } else {
                tool.run(action, job)
            }
        },
    );
}

pub(crate) fn interface_file(index: usize) -> bool {
    state().with(|s| {
        s.files.get(index).is_some_and(|f| {
            matches!(
                LanguageId::builtin(&f.full_path),
                Some(LanguageId::Idl | LanguageId::Taihe)
            )
        })
    })
}

pub(crate) fn generate_interface(index: usize) {
    if !interface_file(index) {
        return;
    }
    let Some((target, file, settings, dirty)) = state().with_untracked(|s| {
        if s.activity().is_some() {
            return None;
        }
        let f = s.files.get(index)?;
        let language = LanguageId::builtin(&f.full_path)?;
        let root = &s.project.root;
        if !f.full_path.starts_with(root) {
            return None;
        }
        let target = NativeProject {
            language,
            root: root.clone(),
            label: f.path.clone(),
        };
        let dirty = s.files.iter().any(|entry| {
            entry.dirty
                && entry.full_path.starts_with(root)
                && LanguageId::builtin(&entry.full_path) == Some(language)
        });
        Some((target, f.full_path.clone(), s.toolchain.clone(), dirty))
    }) else {
        return;
    };
    if dirty {
        state().update(|s| s.status_message = StatusText::Key("status.bindings_save"));
        return;
    }
    let lsp = app_services().lsp.clone();
    launch(
        &target,
        LanguageBuildAction::GenerateBindings,
        settings,
        None,
        move |job| lsp.generate_interfaces(&file, job),
    );
}

fn launch(
    project: &NativeProject,
    action: LanguageBuildAction,
    settings: open_deveco_core::ToolchainSettings,
    rerun: Option<build_output::Rerun>,
    run: impl FnOnce(&mut LanguageBuildRequest<'_>) -> CoreResult<LanguageBuildReport> + Send + 'static,
) {
    let cancel = Arc::new(AtomicBool::new(false));
    let (tx, rx) = mpsc::sync_channel(512);
    let root = project.root.clone();
    state().update(|s| {
        s.native_job = Some(Job {
            action,
            cancel: cancel.clone(),
            events: Arc::new(Mutex::new(rx)),
            language: project.language,
        });
        s.native_diagnostics.clear();
        build_output::begin(s, rerun, OutputActivation::Show);
        s.status_message = StatusText::Custom(
            format!("{}{}", nsh_core::t!("status.building"), project.label).into(),
        );
        push_log(
            s,
            format!(
                "[{}] {}",
                nsh_core::t!(action_label(project.language, action)),
                root.display()
            ),
        );
    });
    crate::plugins::build_started("build");
    std::thread::spawn(move || {
        let mut job = LanguageBuildRequest {
            root: &root,
            toolchain: &settings,
            cancel: &cancel,
            output: &mut |line| {
                let _ = tx.send(Event::Line(line));
            },
        };
        let result = run(&mut job);
        let _ = tx.send(Event::Done(result));
    });
}

// Only schedule explicitly trusted workspaces. Subdirectories belong to
// the outer CMake project and must not be configured independently.
fn configure_roots(
    root: &Path,
    projects: &[NativeProject],
    changed: Option<&[PathBuf]>,
) -> Vec<NativeProject> {
    let cpp = projects
        .iter()
        .filter(|p| {
            p.language == LanguageId::Cpp
                && p.root.starts_with(root)
                && !p
                    .root
                    .components()
                    .any(|c| c == std::path::Component::ParentDir)
        })
        .collect::<Vec<_>>();
    cpp.iter()
        .copied()
        .filter(|p| {
            !cpp.iter()
                .any(|other| other.root != p.root && p.root.starts_with(&other.root))
                && changed.is_none_or(|paths| {
                    paths.iter().any(|file| {
                        file.starts_with(&p.root)
                            && (file.ends_with("CMakeLists.txt")
                                || file.extension().is_some_and(|e| e == "cmake"))
                            && file.strip_prefix(&p.root).ok().is_some_and(|relative| {
                                !relative.components().any(|c| {
                                    matches!(
                                        c.as_os_str().to_str(),
                                        Some("build" | ".cxx" | "oh_modules")
                                    )
                                })
                            })
                    })
                })
        })
        .cloned()
        .collect()
}

/// Configure native C++ projects produced by the creation wizard even when the
/// opt-in workspace preference has not been granted yet. The user initiated
/// the creation, so the generated CMake trees can be configured immediately.
pub(crate) fn configure_after_create(root: &Path) {
    if super::trust::safe_mode_active() {
        return;
    }
    let projects = state().with_untracked(|s| {
        if s.screen != AppScreen::Workspace || s.project.root != root {
            return Vec::new();
        }
        configure_roots(&s.project.root, &s.native_projects, None)
    });
    for project in projects {
        if s_activity_idle() {
            refresh(&project);
        }
    }
}

fn s_activity_idle() -> bool {
    state().with_untracked(|s| s.activity().is_none())
}

pub(super) fn queue_configure(changed: Option<&[PathBuf]>) {
    if super::trust::safe_mode_active() {
        return;
    }
    let pending = state().with_untracked(|s| {
        let root = &s.project.root;
        if !root.is_absolute() || !s.preferences.developer_tools.cmake_sync.contains(root) {
            return Vec::new();
        }
        configure_roots(root, &s.native_projects, changed)
    });
    if !pending.is_empty() {
        state().update(|s| {
            for project in pending {
                if !s.cmake_queue.contains(&project) {
                    s.cmake_queue.push(project);
                }
            }
        });
    }
}

fn poll_configure() {
    if super::power_save::enabled() {
        return;
    }
    if super::trust::safe_mode_active() {
        // Safe mode must not notify observers every polling tick when the
        // queue is already empty; only clear when something was queued.
        if !state().with_untracked(|s| s.cmake_queue.is_empty()) {
            state().update(|s| s.cmake_queue.clear());
        }
        return;
    }
    if !state().with_untracked(|s| !s.cmake_queue.is_empty() && s.activity().is_none()) {
        return;
    }
    let mut next = None;
    state().update(|s| {
        if s.screen != AppScreen::Workspace
            || !s
                .preferences
                .developer_tools
                .cmake_sync
                .contains(&s.project.root)
        {
            s.cmake_queue.clear();
        } else if let Some(p) = s.cmake_queue.pop()
            && s.native_projects.contains(&p)
        {
            next = Some(p);
        }
    });
    if let Some(project) = next {
        refresh(&project);
    }
}

pub(super) fn poll() {
    poll_configure();
    let Some(job) = state().with(|s| s.native_job.clone()) else {
        return;
    };
    let mut lines = Vec::new();
    let mut finished = None;
    let rx = job.events.lock().unwrap_or_else(|e| e.into_inner());
    for _ in 0..256 {
        match rx.try_recv() {
            Ok(Event::Line(line)) => lines.push(line),
            Ok(Event::Done(result)) => {
                finished = Some(result);
                break;
            }
            Err(mpsc::TryRecvError::Empty) => break,
            Err(mpsc::TryRecvError::Disconnected) => {
                finished = Some(Err(open_deveco_core::CoreError::Internal(nsh_core::t!(
                    "status.task_lost"
                ))));
                break;
            }
        }
    }
    drop(rx);
    if lines.is_empty() && finished.is_none() {
        return;
    }
    if let Some(result) = &finished {
        crate::plugins::build_finished(
            !job.cancel.load(Ordering::Acquire) && result.as_ref().is_ok_and(|r| r.success),
            false,
        );
        if job.action == LanguageBuildAction::GenerateBindings
            && let Ok(report) = result
            && report.success
        {
            super::project::files_written(&report.artifacts);
        }
        if job.language == LanguageId::Cpp
            && !job.cancel.load(Ordering::Acquire)
            && result.as_ref().is_ok_and(|r| r.success)
        {
            prepare(true);
        }
    }
    state().update(|s| {
        for line in lines {
            push_log(s, line);
        }
        let Some(result) = finished else { return };
        s.native_job = None;
        let success = result.as_ref().is_ok_and(|r| r.success);
        let cancelled = job.cancel.load(Ordering::Acquire);
        if cancelled {
            s.cmake_queue.clear();
        }
        s.output.finish_native(
            success,
            cancelled,
            result.as_ref().map_or(&[], |r| &r.diagnostics),
        );
        let testing = job.action == LanguageBuildAction::Test;
        s.status_message = StatusText::Key(match (testing, cancelled, success) {
            (true, true, _) => "testing.cancelled",
            (true, false, true) => "testing.done",
            (true, false, false) => "testing.failed",
            (false, true, _) => "status.build_cancelled",
            (false, false, true) => "status.build_finished",
            (false, false, false) => "status.build_failed",
        });
        super::notices::job(success, cancelled, s.status_message.resolve());
        match result {
            Ok(report) => {
                for file in report.artifacts {
                    push_log(
                        s,
                        format!(
                            "{}{}",
                            nsh_core::t!("status.built_artifact"),
                            file.display()
                        ),
                    );
                }
                s.native_diagnostics = report.diagnostics;
            }
            Err(err) => push_log(s, format!("[build] {err}")),
        }
    });
}

#[cfg(test)]
mod rust_tests;

#[cfg(test)]
mod tests {
    #[test]
    fn changes_only_schedule_the_owning_native_project() {
        let root = Path::new("/demo");
        let projects =
            ["entry/cpp", "entry/cpp/tools", "other/cpp", "/outside"].map(|dir| NativeProject {
                language: LanguageId::Cpp,
                root: root.join(dir),
                label: dir.to_string().into(),
            });
        assert_eq!(
            configure_roots(root, &projects, None),
            [projects[0].clone(), projects[2].clone()]
        );
        let paths = [
            root.join("entry/cpp/tools/CMakeLists.txt"),
            root.join("other/cpp/build/cache.cmake"),
        ];
        assert_eq!(
            configure_roots(root, &projects, Some(&paths)),
            [projects[0].clone()]
        );
    }
    use super::*;
    use nsh_testing::Headless;

    #[component]
    fn NativeScreen() -> impl IntoElement {
        crate::plugins::initialize();
        crate::store::seed_plugin_editor();
        let (tx, rx) = mpsc::channel();
        state().update(|s| {
            s.screen = AppScreen::Workspace;
            build_output::begin(s, None, OutputActivation::Show);
            s.native_job = Some(Job {
                action: LanguageBuildAction::Build,
                cancel: Default::default(),
                events: Arc::new(Mutex::new(rx)),
                language: LanguageId::Rust,
            });
        });
        view()
            .flex_col()
            .child(
                nsh_base::button()
                    .on_press(move || {
                        tx.send(Event::Line("Compiling demo".into())).unwrap();
                        poll();
                        assert_eq!(
                            activity(),
                            Some(Activity::Native(LanguageBuildAction::Build))
                        );
                        assert!(can_cancel());
                        assert_eq!(output_logs().last().unwrap().as_str(), "Compiling demo");
                        let d = Diagnostic {
                            file: "active.ets".into(),
                            line: 2,
                            column: 5,
                            code: None,
                            severity: DiagnosticSeverity::Error,
                            message: "invalid symbol".into(),
                            range: None,
                        };
                        tx.send(Event::Done(Ok(LanguageBuildReport {
                            diagnostics: vec![d],
                            ..Default::default()
                        })))
                        .unwrap();
                        poll();
                        assert!(!build_busy());
                        assert!(BottomTab::BuildOutput.visible());
                        assert_eq!(
                            build_output::summary(build_output::Page::Build).diagnostics,
                            diagnostics()
                        );
                        state().update(|s| s.diagnostics.clear());
                    })
                    .child(text("Finish build")),
            )
            .child(
                nsh_base::button()
                    .on_press(move || {
                        assert!(can_cancel());
                        cancel_active_build();
                        assert!(build_busy());
                        assert!(cancelling());
                        assert!(!can_cancel());
                        assert!(state().with(|s| {
                            s.native_job
                                .as_ref()
                                .unwrap()
                                .cancel
                                .load(Ordering::Acquire)
                        }));
                    })
                    .child(text("Cancel build")),
            )
            .child(text(|| {
                diagnostics()
                    .first()
                    .map(|d| d.message.clone())
                    .unwrap_or_default()
            }))
    }

    #[test]
    fn cancellation_reaches_the_native_child_and_waits_for_completion() -> Result<(), String> {
        let mut ui = Headless::start(nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<
            NativeScreen,
        >()))
        .expect("native build");
        ui.wait_for("Cancel build")?;
        ui.press("Cancel build")
    }

    #[test]
    fn live_output_precedes_persistent_build_problems() -> Result<(), String> {
        let mut ui = Headless::start(nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<
            NativeScreen,
        >()))
        .expect("native build");
        ui.wait_for("Finish build")?;
        ui.press("Finish build")?;
        ui.wait_for("invalid symbol")
    }
}
