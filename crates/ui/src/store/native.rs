//! Native builds share the workspace output bar and stop button with Arkdown.
//! Each run owns a channel. Dropping it on workspace close invalidates late events.
use super::*;
use open_deveco_core::{
    CoreResult, LanguageBuildAction, LanguageBuildReport, LanguageBuildRequest,
};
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

pub(super) fn prepare(reload_cpp: bool) {
    let (root, languages) = state().with(|s| {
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
    run(project, LanguageBuildAction::Build, true);
}

fn run(project: &NativeProject, action: LanguageBuildAction, refresh: bool) {
    let services = app_services();
    let tool = match project.language {
        LanguageId::Cangjie => services.cj.clone(),
        LanguageId::Cpp => services.cpp.clone(),
        LanguageId::Rust => services.rs.clone(),
        _ => return,
    };
    let Some(settings) = state().with(|s| {
        (s.activity().is_none() && s.native_projects.contains(project)).then(|| s.toolchain.clone())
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
                        || (project.language == LanguageId::Cangjie
                            && f.full_path.ends_with("oh-package.json5")
                            && f.full_path
                                .parent()
                                .is_some_and(|p| project.root.starts_with(p))))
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
                f.full_path.extension().and_then(|x| x.to_str()),
                Some("idl" | "taihe")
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
        let target = NativeProject {
            language: f.language,
            root: f.full_path.parent()?.to_owned(),
            label: f.path.clone(),
        };
        Some((target, f.full_path.clone(), s.toolchain.clone(), f.dirty))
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
        build_output::begin(s, rerun, true);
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

pub(super) fn poll() {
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
    use super::*;
    use nsh_testing::Headless;

    #[component]
    fn NativeScreen() -> impl IntoElement {
        crate::plugins::initialize();
        crate::store::seed_plugin_editor();
        let (tx, rx) = mpsc::channel();
        state().update(|s| {
            s.screen = AppScreen::Workspace;
            build_output::begin(s, None, true);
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
