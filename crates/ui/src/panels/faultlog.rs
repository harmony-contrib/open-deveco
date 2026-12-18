//! Shared FaultLog tool for Log and Profiler. Resolve only the selected record.
use crate::{
    controls::{badge_pill, icon_button, primary_button, scope_chip, secondary_button, text_field},
    i18n::{tr, tr_string},
    icons::Lucide,
    plugins::background_task,
    services::app_services,
    store,
};
use nsh_base::{button, theme};
use nsh_core::{
    file_dialog::{OpenDialog, SaveDialog},
    prelude::*,
};
use open_deveco_core::{
    CrashStackFrame, DeviceState, FaultLogOptions, FaultLogSummary, SymbolicatedFaultLog,
};
use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

#[derive(Clone, Default)]
struct State {
    root: PathBuf,
    device: String,
    query: String,
    kind: String,
    logs: Vec<FaultLogSummary>,
    selected: String,
    raw: Arc<str>,
    report: Option<Arc<SymbolicatedFaultLog>>,
    revision: u64,
    map: Option<PathBuf>,
    symbols: Option<PathBuf>,
    original: bool,
    paste: bool,
    pasted: String,
    error: String,
    job: Option<Arc<AtomicBool>>,
}

fn state() -> Signal<State> {
    global::<State>()
}
pub(super) fn busy() -> bool {
    state().with(|s| s.job.is_some())
}
fn device() -> String {
    store::selected_device_id()
        .or_else(|| {
            store::devices()
                .into_iter()
                .find(|d| d.state == DeviceState::Online)
                .map(|d| d.id)
        })
        .unwrap_or_default()
}

fn cancel() {
    state().update(|s| {
        if let Some(token) = s.job.take() {
            token.store(true, Ordering::Relaxed)
        }
    });
}

fn begin() -> Arc<AtomicBool> {
    cancel();
    let job = Arc::new(AtomicBool::default());
    state().update(|s| {
        s.error.clear();
        s.job = Some(job.clone());
    });
    job
}

fn finish(job: &Arc<AtomicBool>, result: Result<impl FnOnce(&mut State), String>) {
    if job.load(Ordering::Relaxed) {
        return;
    }
    let root = store::current_project_root();
    state().update(|s| {
        if !s.job.as_ref().is_some_and(|j| Arc::ptr_eq(j, job)) {
            return;
        }
        s.job = None;
        if s.root != root {
            return;
        }
        match result {
            Ok(apply) => apply(s),
            Err(err) => s.error = err,
        }
    })
}

pub(super) fn refresh() {
    let id = device();
    if id.is_empty() {
        state().update(|s| s.error = nsh_core::t!("status.no_hdc_device"));
        return;
    }
    let api = app_services().device;
    let tc = store::current_toolchain();
    let job = begin();
    let target = id.clone();
    background_task(
        move |_| {
            api.configure_toolchain(&tc);
            api.pull_fault_logs(&id, 50).map_err(|e| e.to_string())
        },
        move |result| {
            if target != device() {
                finish(&job, Ok(|_: &mut State| {}));
                return;
            }
            finish(
                &job,
                result.map(|logs| {
                    move |s: &mut State| {
                        s.logs = logs;
                        s.device = target;
                        s.selected.clear();
                        s.report = None;
                        s.raw = Arc::default();
                        s.paste = false;
                    }
                }),
            );
        },
    )
}

enum Source {
    Device(String, String),
    File(PathBuf),
    Text(String, Arc<str>),
}
fn analyze(input: Source) {
    let svc = app_services();
    let root = store::current_project_root();
    let tc = store::current_toolchain();
    let job = begin();
    let mut opts = state().with_untracked(|s| FaultLogOptions {
        source_map: s.map.clone(),
        symbol_dir: s.symbols.clone(),
        cancel: job.clone(),
        ..Default::default()
    });
    background_task(
        move |_| {
            let (name, raw) = match input {
                Source::Device(id, name) => {
                    svc.device.configure_toolchain(&tc);
                    let data = svc
                        .device
                        .read_fault_log_full(&id, &name)
                        .map_err(|e| e.to_string())?;
                    (name, Arc::<str>::from(data))
                }
                Source::File(file) => {
                    let text = svc
                        .project
                        .read_project_file(&file)
                        .map_err(|e| e.to_string())?;
                    (
                        file.file_name()
                            .unwrap_or_default()
                            .to_string_lossy()
                            .into_owned(),
                        text.into(),
                    )
                }
                Source::Text(name, text) => (name, text),
            };
            opts.file_name = name;
            let report = svc
                .profiler
                .symbolicate_faultlog_with_options(&raw, &root, &tc, &opts)
                .map_err(|e| e.to_string())?;
            Ok((raw, Arc::new(report)))
        },
        move |result| {
            finish(
                &job,
                result.map(|(raw, report)| {
                    move |s: &mut State| {
                        s.selected = report.summary.name.clone();
                        s.original = report.frames.is_empty();
                        s.paste = false;
                        s.pasted.clear();
                        s.raw = raw;
                        s.revision = s.revision.wrapping_add(1);
                        s.report = Some(report);
                    }
                }),
            );
        },
    )
}

#[derive(Clone, Copy)]
enum Pick {
    Log,
    Map,
    Symbols,
}
fn choose(which: Pick) {
    let root = store::current_project_root();
    spawn(async move {
        let dialog = match which {
            Pick::Log => OpenDialog::files().title(nsh_core::t!("fault.import")),
            Pick::Map => OpenDialog::files().title(nsh_core::t!("fault.map")),
            Pick::Symbols => OpenDialog::folders().title(nsh_core::t!("fault.symbols")),
        };
        let picked = pick_paths(dialog).await;
        if root != store::current_project_root() {
            return;
        }
        match picked {
            Ok(Some(paths)) => {
                if let Some(path) = paths.into_iter().next() {
                    match which {
                        Pick::Log => analyze(Source::File(path)),
                        Pick::Map | Pick::Symbols => set_override(which, Some(path)),
                    }
                }
            }
            Ok(None) => {}
            Err(e) => state().update(|s| s.error = e.to_string()),
        }
    });
}
fn set_override(which: Pick, value: Option<PathBuf>) {
    state().update(|s| match which {
        Pick::Map => s.map = value,
        Pick::Symbols => s.symbols = value,
        Pick::Log => unreachable!(),
    });
    if let Some(input) = state().with_untracked(|s| {
        (!s.raw.is_empty() && !s.paste).then(|| Source::Text(s.selected.clone(), s.raw.clone()))
    }) {
        analyze(input)
    }
}
fn export() {
    let text = state().with_untracked(|s| s.raw.clone());
    if text.is_empty() {
        return;
    }
    let project = app_services().project;
    spawn(async move {
        match pick_save_path(
            SaveDialog::new()
                .file_name("faultlog.txt")
                .title(nsh_core::t!("fault.export")),
        )
        .await
        {
            Ok(Some(path)) => background_task(
                move |_| {
                    project
                        .write_project_file(&path, &text)
                        .map_err(|e| e.to_string())
                },
                |result| {
                    if let Err(e) = result {
                        state().update(|s| s.error = e)
                    }
                },
            ),
            Err(e) => state().update(|s| s.error = e.to_string()),
            Ok(None) => {}
        }
    });
}

fn row() -> View {
    view()
        .w_full()
        .min_w(px(0.))
        .flex_row()
        .items_center()
        .gap_1()
        .flex_wrap()
}
fn column() -> View {
    view().w_full().min_w(px(0.)).flex_col().gap_1()
}
fn filtered() -> Vec<FaultLogSummary> {
    state().with(|s| {
        let q = s.query.trim().to_lowercase();
        s.logs
            .iter()
            .filter(|log| {
                (s.kind.is_empty() || s.kind == log.kind)
                    && (q.is_empty()
                        || [&log.name, &log.summary, &log.raw_excerpt]
                            .iter()
                            .any(|v| v.to_lowercase().contains(&q)))
            })
            .cloned()
            .collect()
    })
}
fn records() -> impl IntoElement {
    column()
        .child(
            text_field()
                .w_full()
                .test_id("fault.filter")
                .placeholder(tr_string("fault.filter"))
                .value(|| state().with(|s| s.query.clone()))
                .on_change(|v: &str| state().update(|s| s.query = v.into())),
        )
        .child(
            row().children(
                [
                    ("", "fault.all"),
                    ("jscrash", "fault.js"),
                    ("cppcrash", "fault.native"),
                    ("appfreeze", "fault.freeze"),
                ]
                .map(|(kind, label)| {
                    scope_chip(
                        tr(label),
                        move || state().with(|s| s.kind == kind),
                        move || state().update(|s| s.kind = kind.into()),
                    )
                }),
            ),
        )
        .child(when(
            || filtered().is_empty(),
            || {
                text(tr("fault.empty"))
                    .text_size(px(12.))
                    .text_color(|| theme().muted_foreground)
            },
        ))
        .child(when(
            || !filtered().is_empty(),
            || {
                scroll().h(px(126.)).w_full().child(column().child(each(
                    filtered,
                    |r| (r.name.clone(), r.summary.clone()),
                    |item, _| {
                        let record = item.get_untracked();
                        let name = record.name;
                        let key = name.clone();
                        let active = move || state().with(|s| s.selected == key);
                        button()
                            .w_full()
                            .items_start()
                            .px_1()
                            .py_1()
                            .rounded(px(4.))
                            .style_when(active, |s| s.bg(|| theme().accent))
                            .hover(|s| s.bg(|| theme().sidebar_accent))
                            .on_press(move || {
                                analyze(Source::Device(
                                    state().with_untracked(|s| s.device.clone()),
                                    name.clone(),
                                ))
                            })
                            .child(
                                column()
                                    .child(
                                        row()
                                            .child(badge_pill(record.kind, || theme().destructive))
                                            .child(text(record.timestamp).text_size(px(11.))),
                                    )
                                    .child(
                                        text(record.summary).w_full().truncate().text_size(px(12.)),
                                    ),
                            )
                    },
                )))
            },
        ))
}

fn frame_row(frame: CrashStackFrame, index: usize) -> impl IntoElement {
    let file = frame.file.clone();
    let line = frame.line.unwrap_or(1);
    let col = frame.column.unwrap_or(1);
    let root = store::current_project_root();
    let location = file
        .as_ref()
        .map(|p| {
            format!(
                "{}:{line}:{col}",
                p.strip_prefix(&root).unwrap_or(p).display()
            )
        })
        .unwrap_or(frame.module);
    let title = frame.symbol.unwrap_or(frame.raw);
    let link = frame.in_project;
    button()
        .test_id(&format!("fault.frame.{index}"))
        .w_full()
        .px_2()
        .py_1()
        .rounded(px(4.))
        .hover(|s| s.bg(|| theme().sidebar_accent))
        .disabled(!link)
        .on_press(move || {
            if link
                && store::current_project_root() == root
                && let Some(path) = &file
            {
                store::open_diagnostic_location(path.clone(), line, col)
            }
        })
        .child(
            column()
                .child(
                    text(format!("#{index:02}   {title}"))
                        .w_full()
                        .truncate()
                        .text_size(px(12.))
                        .text_color(move || {
                            if link {
                                theme().primary
                            } else {
                                theme().foreground
                            }
                        }),
                )
                .child(
                    text(location)
                        .w_full()
                        .text_size(px(11.))
                        .text_color(|| theme().muted_foreground),
                ),
        )
}

fn report() -> impl IntoElement {
    let get = || state().with(|s| s.report.clone());
    column()
        .child(
            row()
                .child(badge_pill(
                    move || get().map(|r| r.summary.kind.clone()).unwrap_or_default(),
                    || theme().destructive,
                ))
                .child(
                    text(move || get().map(|r| r.process.clone()).unwrap_or_default())
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_size(px(12.)),
                ),
        )
        .child(
            text(move || get().map(|r| r.summary.summary.clone()).unwrap_or_default())
                .text_size(px(12.))
                .w_full(),
        )
        .child(when(
            move || get().is_some_and(|r| !r.warnings.is_empty()),
            move || {
                super::error_banner(move || {
                    get()
                        .map(|r| r.warnings.join("\n"))
                        .unwrap_or_default()
                        .into()
                })
            },
        ))
        .child(
            row()
                .child(scope_chip(
                    tr("fault.info"),
                    || state().with(|s| s.original),
                    || state().update(|s| s.original = true),
                ))
                .child(scope_chip(
                    tr("fault.analysis"),
                    || state().with(|s| !s.original),
                    || state().update(|s| s.original = false),
                ))
                .child(icon_button(
                    Lucide::Download,
                    tr("fault.export"),
                    || false,
                    export,
                )),
        )
        .child(
            when(
                || state().with(|s| s.original),
                || {
                    scroll().w_full().h(px(260.)).child(
                        text(|| state().with(|s| s.raw.to_string()))
                            .text_size(px(12.))
                            .w_full(),
                    )
                },
            )
            .otherwise(move || {
                column()
                    .child(when(
                        move || get().is_some_and(|r| r.frames.is_empty()),
                        || text(tr("fault.no_frames")).text_size(px(12.)),
                    ))
                    .child(each(
                        || {
                            state().with(|s| {
                                let Some(report) = &s.report else {
                                    return Vec::new();
                                };
                                (0..report.frames.len())
                                    .map(|i| (s.revision, i, report.clone()))
                                    .collect()
                            })
                        },
                        |(revision, idx, _)| (*revision, *idx),
                        |it, _| {
                            let (_, idx, report) = it.get_untracked();
                            frame_row(report.frames[idx].clone(), idx)
                        },
                    ))
            }),
        )
}

fn option_row(which: Pick, key: &'static str) -> impl IntoElement {
    let path = move || {
        state().with(|s| match which {
            Pick::Map => s.map.clone(),
            _ => s.symbols.clone(),
        })
    };
    row()
        .child(secondary_button(tr(key), move || choose(which)))
        .child(
            text(move || {
                path()
                    .map(|p| p.display().to_string())
                    .unwrap_or_else(|| nsh_core::t!("fault.auto"))
            })
            .flex_1()
            .min_w(px(0.))
            .truncate()
            .text_size(px(11.))
            .text_color(|| theme().muted_foreground),
        )
        .child(when(
            move || path().is_some(),
            move || {
                icon_button(
                    Lucide::X,
                    tr("fault.reset"),
                    || false,
                    move || set_override(which, None),
                )
            },
        ))
}

pub(super) fn section() -> impl IntoElement {
    effect(|| {
        let root = store::current_project_root();
        let id = device();
        if state().with_untracked(|s| s.root != root || s.device != id) {
            cancel();
            state().set(State {
                root,
                device: id,
                ..Default::default()
            });
        }
    });
    column()
        .gap_2()
        .child(
            row()
                .child(
                    text(tr("panels.profiler_faultlogs_title"))
                        .flex_1()
                        .text_size(px(13.))
                        .font_weight(FontWeight::SEMIBOLD),
                )
                .child(icon_button(
                    Lucide::RefreshCw,
                    tr("fault.refresh"),
                    || false,
                    refresh,
                ))
                .child(icon_button(
                    Lucide::FolderOpen,
                    tr("fault.import"),
                    || false,
                    || choose(Pick::Log),
                )),
        )
        .child(records())
        .child(
            row()
                .child(secondary_button(tr("fault.import"), || choose(Pick::Log)))
                .child(
                    secondary_button(tr("fault.analyze"), || {
                        state().update(|s| s.paste = !s.paste)
                    })
                    .test_id("fault.paste"),
                ),
        )
        .child(when(
            || state().with(|s| s.paste),
            || {
                column()
                    .child(
                        text_field()
                            .multiline(true)
                            .max_length(1024 * 1024)
                            .test_id("fault.input")
                            .w_full()
                            .h(px(98.))
                            .placeholder(tr_string("fault.placeholder"))
                            .value(|| state().with(|s| s.pasted.clone()))
                            .on_change(|v: &str| state().update(|s| s.pasted = v.into())),
                    )
                    .child(
                        primary_button(tr("fault.start"), || {
                            analyze(Source::Text(
                                String::new(),
                                state().with_untracked(|s| s.pasted.clone().into()),
                            ))
                        })
                        .test_id("fault.go")
                        .disabled(|| busy() || state().with(|s| s.pasted.trim().is_empty())),
                    )
            },
        ))
        .child(option_row(Pick::Map, "fault.map"))
        .child(option_row(Pick::Symbols, "fault.symbols"))
        .child(when(busy, || {
            row()
                .child(crate::controls::spinner_icon(14., || {
                    color(theme().primary)
                }))
                .child(secondary_button(tr("modals.cancel"), cancel))
        }))
        .child(when(
            || state().with(|s| !s.error.is_empty()),
            || super::error_banner(|| state().with(|s| s.error.clone().into())),
        ))
        .child(when(
            || state().with(|s| s.report.is_some() && !s.paste),
            report,
        ))
}

pub(crate) fn log_panel() -> impl IntoElement {
    let faults = signal(false);
    column()
        .flex_1()
        .min_h(px(0.))
        .h_full()
        .child(
            row()
                .child(scope_chip(
                    tr("tabs.hilog"),
                    move || !faults.get(),
                    move || faults.set(false),
                ))
                .child(scope_chip(
                    tr("fault.title"),
                    move || faults.get(),
                    move || faults.set(true),
                )),
        )
        .child(
            when(
                move || faults.get(),
                || {
                    scroll()
                        .flex_1()
                        .min_h(px(0.))
                        .w_full()
                        .child(column().p_2().child(section()))
                },
            )
            .otherwise(super::hilog::hilog_panel),
        )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::set_app_services;
    use open_deveco_core::{
        AppServices, CoreResult, ProfileSampleKind, ProfilerService, ToolchainSettings,
    };

    struct Stub;
    impl ProfilerService for Stub {
        fn name(&self) -> &'static str {
            "fixture"
        }
        fn start_capture(&self, _: &str, _: ProfileSampleKind) -> CoreResult<()> {
            unreachable!()
        }
        fn stop_capture(&self, _: &str) -> CoreResult<()> {
            unreachable!()
        }
        fn symbolicate_faultlog_with_options(
            &self,
            raw: &str,
            _: &std::path::Path,
            _: &ToolchainSettings,
            _: &FaultLogOptions,
        ) -> CoreResult<SymbolicatedFaultLog> {
            assert_eq!(raw, "at render (a.js:3:2)");
            Ok(SymbolicatedFaultLog {
                summary: FaultLogSummary {
                    kind: "jscrash".into(),
                    summary: "RangeError".into(),
                    ..Default::default()
                },
                frames: vec![CrashStackFrame {
                    symbol: Some("render".into()),
                    file: Some("inactive.rs".into()),
                    in_project: true,
                    line: Some(3),
                    column: Some(2),
                    ..Default::default()
                }],
                ..Default::default()
            })
        }
    }
    struct Restore(AppServices);
    impl Drop for Restore {
        fn drop(&mut self) {
            set_app_services(self.0.clone())
        }
    }
    #[component]
    fn FaultHarness() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        crate::plugins::initialize();
        store::seed_plugin_editor();
        column()
            .child(text(|| format!("active={:?}", store::active_file_index())))
            .child(section())
    }
    #[test]
    fn paste_switch_views_and_open_verified_frame() -> Result<(), String> {
        let mut services = app_services();
        let _restore = Restore(services.clone());
        services.profiler = Arc::new(Stub);
        set_app_services(services);
        let mut cfg = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<FaultHarness>());
        cfg.viewport = nsh_engine::Size::new(px(480.), px(900.));
        let mut ui = nsh_testing::Headless::start(cfg).unwrap();
        ui.wait_for("id:fault.paste")?;
        ui.press("id:fault.paste")?;
        ui.wait_for("id:fault.input")?;
        ui.type_text("id:fault.input", "at render (a.js:3:2)")?;
        ui.press("id:fault.go")?;
        ui.wait_for("inactive.rs:3:2")?;
        ui.press("Fault Info")?;
        ui.wait_for("at render (a.js:3:2)")?;
        ui.press("Fault Analysis")?;
        ui.press("id:fault.frame.0")?;
        ui.wait_for("active=Some(1)")?;
        Ok(())
    }
}
