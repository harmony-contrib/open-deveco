use super::*;
use crate::services::set_app_services;
use nsh_core::prelude::Appearance;
use nsh_engine::{EngineConfig, Size};
use nsh_testing::Headless;
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicUsize, Ordering},
};

static VERIFICATION_LOCK: Mutex<()> = Mutex::new(());

struct RestoreServices(AppServices);
impl Drop for RestoreServices {
    fn drop(&mut self) {
        set_app_services(self.0.clone());
        *TEST_STATE.lock().unwrap() = None;
    }
}

#[derive(Clone)]
enum MockResponse {
    Verify(Vec<(u32, bool, Option<String>)>),
    Reject(String),
}

struct MockVerificationDap {
    calls: AtomicUsize,
    next: Mutex<MockResponse>,
    sent_history: Mutex<Vec<Vec<SourceBreakpoint>>>,
    snapshot: Mutex<Option<DebugSessionSnapshot>>,
}

impl MockVerificationDap {
    fn new(snapshot: DebugSessionSnapshot, initial: MockResponse) -> Self {
        Self {
            calls: AtomicUsize::new(0),
            next: Mutex::new(initial),
            sent_history: Mutex::new(Vec::new()),
            snapshot: Mutex::new(Some(snapshot)),
        }
    }

    fn set_next(&self, next: MockResponse) {
        *self.next.lock().unwrap() = next;
    }

    fn call_count(&self) -> usize {
        self.calls.load(Ordering::SeqCst)
    }

    fn last_sent(&self) -> Vec<SourceBreakpoint> {
        self.sent_history
            .lock()
            .unwrap()
            .last()
            .cloned()
            .unwrap_or_default()
    }
}

impl DapService for MockVerificationDap {
    fn name(&self) -> &'static str {
        "mock-verification-dap"
    }

    fn start_session(&self, _: DebugSessionConfig) -> CoreResult<DebugSessionHandle> {
        Ok(DebugSessionHandle {
            session_id: "s-260".into(),
        })
    }

    fn stop_session(&self, _: &DebugSessionHandle) -> CoreResult<()> {
        *self.snapshot.lock().unwrap() = None;
        Ok(())
    }

    fn set_source_breakpoints(
        &self,
        _session_id: &str,
        _file: &Path,
        points: &[SourceBreakpoint],
    ) -> CoreResult<Vec<SourceBreakpoint>> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        self.sent_history.lock().unwrap().push(points.to_vec());
        let plan = self.next.lock().unwrap().clone();
        match plan {
            MockResponse::Reject(err) => Err(CoreError::ProcessFailed(err)),
            MockResponse::Verify(statuses) => {
                let mut out = Vec::with_capacity(points.len());
                for point in points {
                    let mut updated = point.clone();
                    if updated.enabled {
                        if let Some((_, verified, msg)) =
                            statuses.iter().find(|(line, _, _)| *line == updated.line)
                        {
                            updated.verified = *verified;
                            updated.verification_message =
                                if *verified { None } else { msg.clone() };
                        } else {
                            updated.verified = true;
                            updated.verification_message = None;
                        }
                    } else {
                        updated.verified = false;
                        updated.verification_message = None;
                    }
                    out.push(updated);
                }
                if let Some(snap) = self.snapshot.lock().unwrap().as_mut() {
                    snap.breakpoints = out.clone();
                }
                Ok(out)
            }
        }
    }

    fn snapshot(&self, id: &str) -> Option<DebugSessionSnapshot> {
        self.snapshot
            .lock()
            .unwrap()
            .clone()
            .filter(|s| s.session_id == id)
    }
}

struct VerificationCtx {
    root: PathBuf,
    file: PathBuf,
    appearance: Appearance,
    dap: Arc<MockVerificationDap>,
}

static TEST_STATE: Mutex<Option<VerificationCtx>> = Mutex::new(None);

#[component]
fn VerificationHarness() -> impl IntoElement {
    let ctx = TEST_STATE.lock().unwrap();
    let (root, file, appearance, initial_snap) = match ctx.as_ref() {
        Some(ctx) => (
            ctx.root.clone(),
            ctx.file.clone(),
            ctx.appearance,
            ctx.dap.snapshot("s-260"),
        ),
        None => unreachable!("verification test context missing"),
    };
    drop(ctx);

    crate::theme::apply_ide_theme();
    nsh_core::element::set_color_scheme(appearance);
    crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
    crate::plugins::initialize();

    let points = vec![
        SourceBreakpoint {
            file: file.clone(),
            line: 2,
            enabled: true,
            ..Default::default()
        },
        SourceBreakpoint {
            file: file.clone(),
            line: 4,
            enabled: true,
            ..Default::default()
        },
        SourceBreakpoint {
            file: file.clone(),
            line: 6,
            condition: Some("c > 1".into()),
            enabled: false,
            ..Default::default()
        },
    ];
    seed_breakpoint_migration_fixture(
        root,
        vec![(
            file,
            "// header\nlet a = 1;\n// gap\n// comment\nlet b = 2;\nlet c = 3;\n",
        )],
        points,
        initial_snap,
    );

    view()
        .size_full()
        .flex_col()
        .child(
            view()
                .flex_row()
                .gap_2()
                .child(crate::controls::secondary_button(
                    "View Breakpoints",
                    crate::windows::breakpoints::open,
                ))
                .child(crate::controls::secondary_button("Stop Debug", debug_stop)),
        )
        .child(text(|| {
            let pts = all_breakpoints();
            let statuses: Vec<String> = pts
                .iter()
                .map(|p| {
                    format!(
                        "{}:{}:{:?}",
                        p.line,
                        p.enabled,
                        breakpoint_runtime_status(p)
                    )
                })
                .collect();
            format!("State {}", statuses.join(" | "))
        }))
        .child(crate::editor::editor_pane())
        .child(crate::windows::breakpoints::window())
}

fn verify_breakpoint_flow(appearance: Appearance) -> Result<(), String> {
    let _guard = VERIFICATION_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let original = app_services();
    let _restore = RestoreServices(original.clone());

    let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
    let root = open_deveco_core::path::normalize_workspace_path(dir.path());
    let file = root.join("Main.ets");
    std::fs::write(
        &file,
        "// header\nlet a = 1;\n// gap\n// comment\nlet b = 2;\nlet c = 3;\n",
    )
    .map_err(|e| e.to_string())?;

    let initial_snap = DebugSessionSnapshot {
        session_id: "s-260".into(),
        status: DebugSessionStatus::Running,
        breakpoints: vec![
            SourceBreakpoint {
                file: file.clone(),
                line: 2,
                enabled: true,
                verified: true,
                ..Default::default()
            },
            SourceBreakpoint {
                file: file.clone(),
                line: 4,
                enabled: true,
                verified: false,
                verification_message: Some("No executable code at line 4".into()),
                ..Default::default()
            },
            SourceBreakpoint {
                file: file.clone(),
                line: 6,
                condition: Some("c > 1".into()),
                enabled: false,
                verified: false,
                ..Default::default()
            },
        ],
        ..Default::default()
    };
    let dap = Arc::new(MockVerificationDap::new(
        initial_snap,
        MockResponse::Verify(vec![
            (2, true, None),
            (4, false, Some("No executable code at line 4".into())),
        ]),
    ));
    set_app_services(AppServices {
        dap: dap.clone(),
        ..original
    });

    *TEST_STATE.lock().unwrap() = Some(VerificationCtx {
        root: root.clone(),
        file: file.clone(),
        appearance,
        dap: dap.clone(),
    });

    // Verify decoration classes clearly distinguish states from solid normal markers.
    let verified_cls = crate::editor::pane::breakpoint_decoration_class(
        &SourceBreakpoint::default(),
        &BreakpointRuntimeStatus::Verified {
            resolved_line: None,
        },
    );
    let unverified_cls = crate::editor::pane::breakpoint_decoration_class(
        &SourceBreakpoint::default(),
        &BreakpointRuntimeStatus::Unverified { message: None },
    );
    let failed_cls = crate::editor::pane::breakpoint_decoration_class(
        &SourceBreakpoint::default(),
        &BreakpointRuntimeStatus::Failed {
            message: "rejected".into(),
        },
    );
    let pending_cls = crate::editor::pane::breakpoint_decoration_class(
        &SourceBreakpoint::default(),
        &BreakpointRuntimeStatus::Pending,
    );
    let disabled_cls = crate::editor::pane::breakpoint_decoration_class(
        &SourceBreakpoint {
            enabled: false,
            ..Default::default()
        },
        &BreakpointRuntimeStatus::Disabled,
    );
    assert_eq!(verified_cls, "bg-red-500");
    assert_ne!(unverified_cls, "bg-red-500");
    assert_ne!(failed_cls, "bg-red-500");
    assert_ne!(pending_cls, "bg-red-500");
    assert_eq!(disabled_cls, "bg-gray-400");

    let mut cfg = EngineConfig::new(nsh_testing::windowed_root::<VerificationHarness>());
    cfg.environment.os = nsh_core::platform::Os::MacOs;
    cfg.environment.color_scheme = match appearance {
        Appearance::Dark => nsh_core::platform::ColorScheme::Dark,
        Appearance::Light | Appearance::System => nsh_core::platform::ColorScheme::Light,
    };
    cfg.viewport = Size::new(px(1200.), px(780.));
    let mut ui = Headless::start(cfg).unwrap();
    let gone = std::time::Duration::from_secs(2);

    // 1. Check initial editor gutter markers & accessibility labels for Verified, Unverified, Disabled.
    ui.wait_for("id:gutter-breakpoint-2")?;
    ui.wait_for("id:gutter-breakpoint-4")?;
    ui.wait_for("id:gutter-breakpoint-6")?;

    let gutter2 = ui
        .screen()
        .accessibility(Some("id:gutter-breakpoint-2"))?
        .and_then(|n| n.label)
        .unwrap_or_default();
    let gutter4 = ui
        .screen()
        .accessibility(Some("id:gutter-breakpoint-4"))?
        .and_then(|n| n.label)
        .unwrap_or_default();
    let gutter6 = ui
        .screen()
        .accessibility(Some("id:gutter-breakpoint-6"))?
        .and_then(|n| n.label)
        .unwrap_or_default();
    assert!(gutter2.contains("Bound"), "{gutter2}");
    assert!(
        gutter4.contains("Unverified") && gutter4.contains("No executable code at line 4"),
        "{gutter4}"
    );
    assert!(gutter6.contains("Disabled"), "{gutter6}");

    // 2. Check Breakpoints window displays distinct badges, reason, Locate & Retry.
    ui.press("View Breakpoints")?;
    ui.wait_for("id:debugger.point-0")?;
    ui.wait_for("id:debugger.cancel")?;
    ui.wait_for("id:debugger.done")?;
    ui.wait_for("id:debugger.point-status-0")?;
    ui.wait_for("id:debugger.point-status-1")?;
    ui.press("id:debugger.point-1")?;
    ui.wait_for("id:debugger.runtime_status")?;
    ui.wait_for("No executable code at line 4")?;
    ui.wait_for("id:debugger.locate_breakpoint")?;
    ui.wait_for("id:debugger.retry_breakpoint")?;

    // 3. Adapter rejects next update -> explicit Failed status & reason in dialog and gutter.
    dap.set_next(MockResponse::Reject(
        "adapter rejected breakpoint update".into(),
    ));
    ui.press("id:debugger.retry_breakpoint")?;
    ui.wait_for("Update Failed")?;
    ui.wait_for("process failed: adapter rejected breakpoint update")?;
    assert_eq!(dap.call_count(), 1);
    ui.press("id:debugger.cancel")?;
    ui.wait_for_gone("id:debugger.done", gone)?;
    ui.wait_for("id:gutter-breakpoint-4")?;
    let gutter4_failed = ui
        .screen()
        .accessibility(Some("id:gutter-breakpoint-4"))?
        .and_then(|n| n.label)
        .unwrap_or_default();
    assert!(
        gutter4_failed.contains("Update Failed")
            && gutter4_failed.contains("adapter rejected breakpoint update"),
        "{gutter4_failed}"
    );

    // 4. Close dialog with Done WITHOUT changing parameters while a file error exists ->
    // commit_breakpoints must still re-dispatch and apply the retry result.
    ui.press("View Breakpoints")?;
    ui.wait_for("id:debugger.point-1")?;
    ui.press("id:debugger.point-1")?;
    ui.wait_for("process failed: adapter rejected breakpoint update")?;
    dap.set_next(MockResponse::Verify(vec![
        (2, true, None),
        (4, false, Some("Retry unverified reason".into())),
    ]));
    ui.press("id:debugger.done")?;
    ui.wait_for_gone("id:debugger.done", gone)?;
    ui.wait_for("State 2:true:Verified { resolved_line: None } | 4:true:Unverified { message: Some(\"Retry unverified reason\") } | 6:false:Disabled")?;
    assert_eq!(dap.call_count(), 2);
    let gutter4_retry = ui
        .screen()
        .accessibility(Some("id:gutter-breakpoint-4"))?
        .and_then(|n| n.label)
        .unwrap_or_default();
    assert!(
        gutter4_retry.contains("Unverified") && gutter4_retry.contains("Retry unverified reason"),
        "{gutter4_retry}"
    );

    // 5. Unverified breakpoint can be located from Breakpoints window.
    ui.press("View Breakpoints")?;
    ui.wait_for("id:debugger.point-1")?;
    ui.press("id:debugger.point-1")?;
    ui.wait_for("id:debugger.locate_breakpoint")?;
    ui.press("id:debugger.locate_breakpoint")?;
    ui.wait_for_gone("id:debugger.done", gone)?;
    assert_eq!(dap.call_count(), 2);

    // 6. Retry with IDENTICAL parameters via Retry button -> clears unverified reason -> Bound.
    ui.press("View Breakpoints")?;
    ui.wait_for("id:debugger.point-1")?;
    ui.press("id:debugger.point-1")?;
    ui.wait_for("id:debugger.retry_breakpoint")?;
    dap.set_next(MockResponse::Verify(vec![(2, true, None), (4, true, None)]));
    ui.press("id:debugger.retry_breakpoint")?;
    ui.wait_for_gone("Retry unverified reason", gone)?;
    ui.wait_for_gone("id:debugger.retry_breakpoint", gone)?;
    ui.wait_for_gone("id:debugger.locate_breakpoint", gone)?;
    ui.wait_for("State 2:true:Verified { resolved_line: None } | 4:true:Verified { resolved_line: None } | 6:false:Disabled")?;
    let point1_label = ui
        .screen()
        .accessibility(Some("id:debugger.point-1"))?
        .and_then(|n| n.label)
        .unwrap_or_default();
    assert!(point1_label.contains("Bound"), "{point1_label}");
    assert_eq!(dap.call_count(), 3);
    assert_eq!(
        dap.last_sent()
            .iter()
            .map(|p| (p.line, p.enabled))
            .collect::<Vec<_>>(),
        vec![(2, true), (4, true), (6, false)]
    );
    ui.press("id:debugger.done")?;
    ui.wait_for_gone("id:debugger.done", gone)?;
    assert_eq!(dap.call_count(), 3);

    // 7. Stop debug session -> clears ALL runtime states while preserving enabled & conditions.
    ui.press("Stop Debug")?;
    ui.wait_for("State 2:true:Idle | 4:true:Idle | 6:false:Disabled")?;
    let gutter4_idle = ui
        .screen()
        .accessibility(Some("id:gutter-breakpoint-4"))?
        .and_then(|n| n.label)
        .unwrap_or_default();
    assert!(
        !gutter4_idle.contains("Unverified")
            && !gutter4_idle.contains("Bound")
            && !gutter4_idle.contains("Update Failed"),
        "{gutter4_idle}"
    );
    ui.press("View Breakpoints")?;
    ui.wait_for("id:debugger.point-0")?;
    ui.press("id:debugger.point-0")?;
    ui.wait_for_gone("id:debugger.point-status-0", gone)?;
    ui.wait_for_gone("id:debugger.runtime_status", gone)?;
    ui.press("id:debugger.point-2")?;
    ui.wait_for("id:debugger.condition")?;
    assert_eq!(
        ui.screen().input_text("id:debugger.condition")?,
        Some("c > 1")
    );
    ui.wait_for("Disabled by breakpoint configuration.")?;
    ui.press("id:debugger.cancel")?;
    ui.wait_for_gone("id:debugger.done", gone)?;
    Ok(())
}

#[test]
fn breakpoint_verification_states_retry_and_cleanup_light_theme() -> Result<(), String> {
    verify_breakpoint_flow(Appearance::Light)
}

#[test]
fn breakpoint_verification_states_retry_and_cleanup_dark_theme() -> Result<(), String> {
    verify_breakpoint_flow(Appearance::Dark)
}

#[test]
fn breakpoint_event_and_stopped_snapshot_update_and_clear_runtime_state() {
    let file = std::env::temp_dir()
        .join("bp-260-event-test")
        .join("Main.ets");
    let bp = SourceBreakpoint {
        file: file.clone(),
        line: 5,
        enabled: true,
        ..Default::default()
    };
    let disabled_bp = SourceBreakpoint {
        file: file.clone(),
        line: 9,
        enabled: false,
        ..Default::default()
    };
    let mut ide = IdeState {
        breakpoints: vec![bp.clone(), disabled_bp.clone()],
        ..Default::default()
    };
    assert_eq!(
        breakpoint_runtime_status_in(&ide, &bp),
        BreakpointRuntimeStatus::Idle
    );
    assert_eq!(
        breakpoint_runtime_status_in(&ide, &disabled_bp),
        BreakpointRuntimeStatus::Disabled
    );

    ide.record_session(DebugSessionSnapshot {
        session_id: "s-evt".into(),
        status: DebugSessionStatus::Running,
        breakpoints: vec![SourceBreakpoint {
            file: file.clone(),
            line: 5,
            enabled: true,
            verified: false,
            verification_message: Some("Pending module".into()),
            ..Default::default()
        }],
        ..Default::default()
    });
    assert_eq!(
        breakpoint_runtime_status_in(&ide, &bp),
        BreakpointRuntimeStatus::Unverified {
            message: Some("Pending module".into()),
        }
    );

    // Simulate a DAP `breakpoint` change event updating verified -> true.
    ide.record_session(DebugSessionSnapshot {
        session_id: "s-evt".into(),
        status: DebugSessionStatus::Running,
        breakpoints: vec![SourceBreakpoint {
            file: file.clone(),
            line: 5,
            enabled: true,
            verified: true,
            ..Default::default()
        }],
        ..Default::default()
    });
    assert_eq!(
        breakpoint_runtime_status_in(&ide, &bp),
        BreakpointRuntimeStatus::Verified {
            resolved_line: None,
        }
    );

    // Simulate transient error then session stop -> runtime error/verification must clear.
    ide.breakpoint_runtime
        .file_errors
        .insert(file_group_key(&file), "adapter failure".into());
    assert_eq!(
        breakpoint_runtime_status_in(&ide, &bp),
        BreakpointRuntimeStatus::Failed {
            message: "adapter failure".into(),
        }
    );

    ide.record_session(DebugSessionSnapshot {
        session_id: "s-evt".into(),
        status: DebugSessionStatus::Stopped,
        ..Default::default()
    });
    assert!(ide.breakpoint_runtime.file_errors.is_empty());
    assert_eq!(
        breakpoint_runtime_status_in(&ide, &bp),
        BreakpointRuntimeStatus::Idle
    );
    assert_eq!(
        breakpoint_runtime_status_in(&ide, &disabled_bp),
        BreakpointRuntimeStatus::Disabled
    );
    assert!(ide.breakpoints[0].enabled);
    assert!(!ide.breakpoints[1].enabled);
}
