//! Shared FaultLog tool for Log and Profiler. Resolve only the selected record.
use super::console::selection::Selection;
use crate::{
    controls::{
        badge_pill, button, config_menu, icon_button, menu_action, primary_button, scope_chip,
        secondary_button, text_field, text_field_with_ref,
    },
    i18n::{tr, tr_string},
    icons::Lucide,
    plugins::background_task,
    services::app_services,
    store,
};
use nsh_base::{h_resizable, resizable_panel, theme};
use nsh_core::{
    file_dialog::{OpenDialog, SaveDialog},
    prelude::*,
};
use open_deveco_core::{
    ArchivedRelease, CrashStackFrame, FaultLogOptions, FaultLogSummary, SymbolicatedFaultLog,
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
    active: Report,
    inactive: Report,
    cache: Option<PathBuf>,
    paste: bool,
    pasted: String,
    error: String,
    job: Option<Job>,
    device_error: bool,
    revision: u64,
    map: Option<PathBuf>,
    symbols: Option<PathBuf>,
    releases: Vec<ArchivedRelease>,
    releases_loaded: bool,
    selected_release: Option<PathBuf>,
}

#[derive(Clone)]
struct Job {
    cancel: Arc<AtomicBool>,
    device_bound: bool,
}

#[derive(Clone, Default)]
struct Report {
    device_record: bool,
    selected: String,
    raw: Arc<str>,
    report: Option<Arc<SymbolicatedFaultLog>>,
    original: bool,
}

fn switch_tab(paste: bool) {
    if state().with_untracked(|s| s.paste == paste) {
        return;
    }
    cancel();
    state().update(|s| {
        s.paste = paste;
        s.error.clear();
        std::mem::swap(&mut s.active, &mut s.inactive);
        s.revision = s.revision.wrapping_add(1);
    });
}

fn state() -> Signal<State> {
    crate::projects::local::<State>()
}
fn busy() -> bool {
    state().with(|s| s.job.is_some())
}
fn device() -> String {
    store::selected_online_device().unwrap_or_default()
}

impl State {
    fn switch_device(&mut self, id: String) {
        self.device = id;
        self.logs.clear();
        if self.job.as_ref().is_some_and(|job| job.device_bound)
            && let Some(job) = self.job.take()
        {
            job.cancel.store(true, Ordering::Release);
        }
        if self.device_error {
            self.error.clear();
            self.device_error = false;
        }
        // The tab holding device records can be behind Analyze Stack Trace.
        for report in [&mut self.active, &mut self.inactive] {
            if report.device_record {
                *report = Report::default();
            }
        }
    }
}

fn sync_target() {
    let root = store::current_project_root();
    let id = device();
    if state().with_untracked(|s| s.root != root) {
        cancel();
        state().set(State {
            root,
            device: id,
            ..Default::default()
        });
    } else if state().with_untracked(|s| s.device != id) {
        state().update(|s| s.switch_device(id));
    }
}

fn cancel() {
    state().update(|s| {
        if let Some(job) = s.job.take() {
            job.cancel.store(true, Ordering::Release)
        }
    });
}

fn begin(device_bound: bool) -> Arc<AtomicBool> {
    cancel();
    let job = Arc::new(AtomicBool::default());
    state().update(|s| {
        s.error.clear();
        s.job = Some(Job {
            cancel: job.clone(),
            device_bound,
        });
        s.device_error = false;
    });
    job
}

fn finish(job: &Arc<AtomicBool>, result: Result<impl FnOnce(&mut State), String>) {
    if job.load(Ordering::Relaxed) {
        return;
    }
    let root = store::current_project_root();
    state().update(|s| {
        let Some(running) = s.job.as_ref().filter(|j| Arc::ptr_eq(&j.cancel, job)) else {
            return;
        };
        let device_bound = running.device_bound;
        s.job = None;
        if s.root != root {
            return;
        }
        match result {
            Ok(apply) => apply(s),
            Err(err) => {
                s.device_error = device_bound;
                s.error = err
            }
        }
    })
}

fn refresh() {
    switch_tab(false);
    let id = device();
    if id.is_empty() {
        state().update(|s| {
            s.device_error = true;
            s.error = nsh_core::t!("status.no_hdc_device");
        });
        return;
    }
    let api = app_services().device;
    let tc = store::current_toolchain();
    let job = begin(true);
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
                        if s.active.device_record {
                            s.active = Report::default();
                        }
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
    let device_record = match &input {
        Source::Device(id, _) if id.is_empty() || *id != device() => return,
        Source::Device(..) => true,
        Source::Text(name, _) if !name.is_empty() => {
            state().with_untracked(|s| s.active.device_record)
        }
        _ => false,
    };
    let job = begin(device_record);
    let mut opts = state().with_untracked(|s| FaultLogOptions {
        file_name: String::new(),
        source_map: s.map.clone(),
        name_cache: s.cache.clone(),
        symbol_dir: s.symbols.clone(),
        cancel: job.clone(),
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
                        s.active.device_record = device_record;
                        s.active.selected = report.summary.name.clone();
                        s.active.original = report.frames.is_empty();
                        s.active.raw = raw;
                        s.revision = s.revision.wrapping_add(1);
                        s.active.report = Some(report);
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
    Cache,
    Symbols,
}
fn choose(which: Pick) {
    let root = store::current_project_root();
    spawn(async move {
        let dialog = match which {
            Pick::Log => OpenDialog::files().title(nsh_core::t!("fault.import")),
            Pick::Cache => OpenDialog::files().title(nsh_core::t!("fault.cache")),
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
                        Pick::Map | Pick::Cache | Pick::Symbols => set_override(which, Some(path)),
                    }
                }
            }
            Ok(None) => {}
            Err(e) => state().update(|s| s.error = e.to_string()),
        }
    });
}
fn set_override(which: Pick, value: Option<PathBuf>) {
    state().update(|s| {
        match which {
            Pick::Cache => s.cache = value,
            Pick::Map => s.map = value,
            Pick::Symbols => s.symbols = value,
            Pick::Log => unreachable!(),
        }
        s.selected_release = None;
    });
    if let Some(input) = state().with_untracked(|s| {
        (!s.active.raw.is_empty())
            .then(|| Source::Text(s.active.selected.clone(), s.active.raw.clone()))
    }) {
        analyze(input)
    }
}
fn bind_release_paths(s: &mut State, directory: &std::path::Path, symbols: Option<PathBuf>) {
    s.map = Some(directory.join("sourceMaps.map"));
    s.cache = Some(directory.join("nameCache.json"));
    s.symbols = symbols;
    s.error.clear();
    s.revision = s.revision.wrapping_add(1);
    if s.paste {
        s.active = Report::default();
    }
}
fn apply_archive(s: &mut State, release: &ArchivedRelease) -> Option<(String, Arc<str>)> {
    s.map = release.source_map.clone();
    s.cache = release.name_cache.clone();
    s.symbols = release.symbols.clone();
    s.selected_release = Some(release.directory.clone());
    s.error.clear();
    (!s.active.raw.is_empty()).then(|| (s.active.selected.clone(), s.active.raw.clone()))
}
fn select_release(index: usize) {
    let Some(release) = state().with_untracked(|s| s.releases.get(index).cloned()) else {
        return;
    };
    let mut input = None;
    state().update(|s| {
        input = apply_archive(s, &release);
    });
    if let Some((name, raw)) = input {
        analyze(Source::Text(name, raw));
    }
}
fn load_releases_effect() {
    let root = state().with(|s| s.root.clone());
    let loaded = state().with(|s| s.releases_loaded);
    if root.as_os_str().is_empty() || root != store::current_project_root() {
        return;
    }
    if loaded {
        return;
    }
    let releases = app_services()
        .project
        .archived_releases(&root)
        .unwrap_or_default();
    state().update(|s| {
        if s.root == root {
            s.releases = releases;
            s.releases_loaded = true;
        }
    });
}
fn archived_label() -> SharedString {
    state().with(|s| {
        let Some(selected) = &s.selected_release else {
            return nsh_core::t!("fault.release_none").into();
        };
        if let Some(release) = s.releases.iter().find(|r| &r.directory == selected) {
            return format!("{}/{}/{}", release.batch, release.product, release.module).into();
        }
        selected
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default()
            .into()
    })
}
fn archived_releases_row() -> impl IntoElement {
    let releases = state().with(|s| s.releases.clone());
    let mut items = Vec::new();
    if releases.is_empty() {
        items.push(
            menu_action(tr("fault.no_release"), || {})
                .disabled(|| true)
                .into_element(),
        );
    } else {
        for (index, release) in releases.into_iter().enumerate() {
            let label = format!("{}/{}/{}", release.batch, release.product, release.module);
            items.push(menu_action(label, move || select_release(index)).into_element());
        }
    }
    row()
        .w_full()
        .child(
            text(tr("fault.release"))
                .w(px(92.))
                .text_size(px(11.5))
                .text_color(|| theme().muted_foreground),
        )
        .child(view().flex_1().min_w(px(0.)).child(config_menu(
            Lucide::Package,
            archived_label,
            || px(260.),
            items,
        )))
}
fn export() {
    let text = state().with_untracked(|s| s.active.raw.clone());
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
                column().child(each(
                    filtered,
                    |r| (r.name.clone(), r.summary.clone()),
                    |item, _| {
                        let record = item.get_untracked();
                        let name = record.name;
                        let key = name.clone();
                        let active = move || {
                            state().with(|s| s.active.device_record && s.active.selected == key)
                        };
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
                ))
            },
        ))
}

pub(super) fn frame_row(frame: CrashStackFrame, index: usize) -> impl IntoElement {
    let selection = Selection::new();
    selection
        .area(column())
        .child(frame_item(frame, index, selection))
}

fn frame_item(frame: CrashStackFrame, index: usize, selection: Selection) -> impl IntoElement {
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
    let value = format!("{location}  {title}");
    column()
        .on_context_menu(selection.menu("context.copy_message_location", move || value.clone()))
        .child(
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
                                        crate::theme::link()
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
                ),
        )
}

fn report() -> impl IntoElement {
    let get = || state().with(|s| s.active.report.clone());
    let selection = Selection::new();
    selection
        .area(column())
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
            when(
                || state().with(|s| s.active.original),
                move || {
                    column()
                        .test_id("fault.raw")
                        .on_context_menu(selection.menu("build_view.copy", || {
                            state().with_untracked(|s| s.active.raw.to_string())
                        }))
                        .child(
                            text(|| state().with(|s| s.active.raw.to_string()))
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
                                let Some(report) = &s.active.report else {
                                    return Vec::new();
                                };
                                (0..report.frames.len())
                                    .map(|i| (s.revision, i, report.clone()))
                                    .collect()
                            })
                        },
                        |(revision, idx, _)| (*revision, *idx),
                        move |it, _| {
                            let (_, idx, report) = it.get_untracked();
                            frame_item(report.frames[idx].clone(), idx, selection)
                        },
                    ))
            }),
        )
}

fn option_row(which: Pick, key: &'static str) -> impl IntoElement {
    let path = move || {
        state().with(|s| match which {
            Pick::Map => s.map.clone(),
            Pick::Cache => s.cache.clone(),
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

fn paste_mode() -> bool {
    state().with(|s| s.paste)
}

#[derive(Default, Clone)]
struct FocusStackInput(bool);

fn focus_stack_input() -> Signal<FocusStackInput> {
    crate::projects::local::<FocusStackInput>()
}

fn targets_analyze_stack_input() -> bool {
    match use_context::<store::dock::Tool>() {
        Some(store::dock::Tool::Bottom(tab)) => tab == store::BottomTab::HiLog,
        Some(_) => false,
        None => true,
    }
}

fn inputs() -> impl IntoElement {
    column()
        .p_2()
        .child(
            when(paste_mode, || {
                let field = element_ref();
                let pending = focus_stack_input();
                let targets_input = targets_analyze_stack_input();
                effect(move || {
                    if targets_input && pending.with(|f| f.0) {
                        pending.update(|f| f.0 = false);
                        nsh_core::element::after_render(move || field.focus());
                    }
                });
                column()
                    .child(
                        text_field_with_ref(field)
                            .multiline(true)
                            .max_length(1024 * 1024)
                            .test_id("fault.input")
                            .w_full()
                            .h(px(94.))
                            .placeholder(tr_string("fault.placeholder"))
                            .value(|| state().with(|s| s.pasted.clone()))
                            .on_change(|v: &str| state().update(|s| s.pasted = v.into())),
                    )
                    .child(
                        row()
                            .child(
                                text(tr("fault.placeholder"))
                                    .text_size(px(12.))
                                    .flex_1()
                                    .min_w(px(0.)),
                            )
                            .child(
                                primary_button(tr("fault.start"), || {
                                    analyze(Source::Text(
                                        String::new(),
                                        state().with_untracked(|s| s.pasted.clone().into()),
                                    ))
                                })
                                .test_id("fault.go")
                                .disabled(|| {
                                    busy() || state().with(|s| s.pasted.trim().is_empty())
                                }),
                            ),
                    )
            })
            .otherwise(|| {
                column()
                    .child(crate::workspace::device_menu(|| px(300.)))
                    .child(records())
            }),
        )
        .child(archived_releases_row())
        .child(option_row(Pick::Map, "fault.map"))
        .child(option_row(Pick::Symbols, "fault.symbols"))
        .child(option_row(Pick::Cache, "fault.cache"))
}

fn details() -> impl IntoElement {
    view()
        .flex_col()
        .min_w(px(0.))
        .size_full()
        .child(
            row()
                .border_b_1()
                .border_color(|| theme().border)
                .child(super::tool_tab(
                    "fault.info",
                    || state().with(|s| s.active.original),
                    || state().update(|s| s.active.original = true),
                ))
                .child(super::tool_tab(
                    "fault.analysis",
                    || state().with(|s| !s.active.original),
                    || state().update(|s| s.active.original = false),
                ))
                .child(view().flex_1())
                .child(
                    icon_button(Lucide::Download, tr("fault.export"), || false, export)
                        .disabled(|| state().with(|s| s.active.raw.is_empty())),
                ),
        )
        .child(
            scroll().flex_1().w_full().min_h(px(0.)).child(
                column()
                    .p_2()
                    .child(when(busy, || {
                        row()
                            .child(crate::controls::spinner_icon(14., || {
                                color(crate::theme::link())
                            }))
                            .child(secondary_button(tr("modals.cancel"), cancel))
                    }))
                    .child(when(
                        || state().with(|s| !s.error.is_empty()),
                        || super::error_banner(|| state().with(|s| s.error.clone().into())),
                    ))
                    .child(when(|| state().with(|s| s.active.report.is_some()), report)),
            ),
        )
}

pub(super) fn panes() -> impl IntoElement {
    effect(load_releases_effect);
    view()
        .flex_row()
        .w_full()
        .min_h(px(0.))
        .flex_1()
        .child(when(
            || !paste_mode(),
            || {
                view()
                    .flex_col()
                    .pt_1()
                    .px_1()
                    .child(
                        icon_button(Lucide::RefreshCw, tr("fault.refresh"), || false, refresh)
                            .disabled(busy),
                    )
                    .child(icon_button(
                        Lucide::FolderOpen,
                        tr("fault.import"),
                        || false,
                        || choose(Pick::Log),
                    ))
            },
        ))
        .child(
            view().flex_1().min_w(px(0.)).h_full().child(
                h_resizable()
                    .handle_class("bg-border group-hover:bg-primary group-active:bg-primary")
                    .child(
                        resizable_panel()
                            .size(Some(px(352.)))
                            .min_size(px(190.))
                            .child(scroll().size_full().child(inputs())),
                    )
                    .child(
                        resizable_panel()
                            .size(Some(px(448.)))
                            .min_size(px(180.))
                            .child(details()),
                    ),
            ),
        )
}

pub(super) fn from_hilog(stack: String) {
    if stack.trim().is_empty() {
        return;
    }
    cancel();
    sync_target();
    switch_tab(true);
    state().update(|s| {
        if s.pasted.trim().is_empty() {
            s.pasted = stack.clone();
        }
        s.active = Report::default();
    });
    analyze(Source::Text(String::new(), stack.into()));
    crate::projects::local::<OpenArchive>().update(|s| s.0 = true);
}

pub(crate) fn open_thread_dump(text: String) {
    if text.trim().is_empty() {
        return;
    }
    cancel();
    sync_target();
    switch_tab(true);
    state().update(|s| {
        s.pasted = text.clone();
        s.error.clear();
        s.active = Report::default();
    });
    analyze(Source::Text(String::new(), text.into()));
    crate::projects::local::<OpenArchive>().update(|s| s.0 = true);
}

pub(crate) fn open_file(path: PathBuf) {
    sync_target();
    if !store::BottomTab::HiLog.visible() {
        store::select_bottom_stripe_tab(store::BottomTab::HiLog);
    }
    crate::projects::local::<OpenArchive>().update(|s| s.0 = true);
    analyze(Source::File(path));
}

pub(crate) fn use_release(directory: PathBuf) {
    cancel();
    sync_target();
    let root = store::current_project_root();
    let service = app_services().project;
    let symbols = service.release_symbol_dir(&root, &directory);
    let releases = service.archived_releases(&root).unwrap_or_default();
    state().update(|s| {
        bind_release_paths(s, &directory, symbols);
        if !releases.is_empty() {
            s.releases = releases;
            s.releases_loaded = true;
        }
        s.selected_release = s
            .releases
            .iter()
            .find(|release| release.directory == directory)
            .map(|release| release.directory.clone());
    });
    if !store::BottomTab::HiLog.visible() {
        store::select_bottom_stripe_tab(store::BottomTab::HiLog);
    }
    crate::projects::local::<OpenArchive>().update(|s| s.0 = true);
}

#[derive(Default, Clone)]
struct OpenArchive(bool);

/// Open the shared AnalyzeStackTrace page with its input focused, keeping any
/// existing draft. Used by Code > Analyze Stack Trace or Thread Dump.
pub(crate) fn open_stack_trace() {
    sync_target();
    switch_tab(true);
    focus_stack_input().set(FocusStackInput(true));
    crate::projects::local::<OpenArchive>().update(|s| s.0 = true);
    store::focus_hilog_panel();
}

pub(super) fn tabs(primary: Signal<bool>) -> impl IntoElement {
    effect(sync_target);
    view()
        .flex_row()
        .flex_shrink_0()
        .items_center()
        .child(
            super::tool_tab(
                "fault.title",
                move || !primary.get() && !paste_mode(),
                move || {
                    switch_tab(false);
                    primary.set(false)
                },
            )
            .test_id("fault.records"),
        )
        .child(
            super::tool_tab(
                "fault.analyze",
                move || !primary.get() && paste_mode(),
                move || {
                    switch_tab(true);
                    primary.set(false)
                },
            )
            .test_id("fault.paste"),
        )
}

pub(crate) fn log_panel() -> impl IntoElement {
    let hilog = signal(true);
    effect(move || {
        let pending = crate::projects::local::<OpenArchive>();
        if pending.with(|s| s.0) {
            pending.set(OpenArchive(false));
            hilog.set(false);
        }
    });
    column()
        .flex_1()
        .min_h(px(0.))
        .h_full()
        .child(
            super::tool_header()
                .border_b_1()
                .border_color(|| theme().border)
                .child(
                    text(tr("fault.log"))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_size(px(13.))
                        .mr_2(),
                )
                .child(
                    scroll()
                        .horizontal()
                        .flex_1()
                        .min_w(px(0.))
                        .h(px(32.))
                        .child(
                            view()
                                .flex_row()
                                .items_center()
                                .child(super::hilog::tabs(hilog))
                                .child(tabs(hilog)),
                        ),
                )
                .child(super::hide_tool()),
        )
        .child(when(move || hilog.get(), super::hilog::hilog_panel).otherwise(panes))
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
            if raw.starts_with("Thread ") {
                return Ok(SymbolicatedFaultLog {
                    summary: FaultLogSummary {
                        kind: "thread".into(),
                        summary: "Thread dump".into(),
                        ..Default::default()
                    },
                    frames: Vec::new(),
                    ..Default::default()
                });
            }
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
            .h_full()
            .child(text(|| format!("active={:?}", store::active_file_index())))
            .child(tabs(signal(false)))
            .child(panes())
            .child(crate::controls::floating_context_menu_layer())
    }
    #[test]
    fn switching_device_preserves_imported_and_pasted_work_but_cancels_live_reads() {
        let cancel = Arc::new(AtomicBool::new(false));
        let mut s = State {
            paste: true,
            pasted: "unsaved input".into(),
            map: Some("source.map".into()),
            symbols: Some("debug".into()),
            cache: Some("names".into()),
            active: Report {
                raw: "stack".into(),
                ..Default::default()
            },
            inactive: Report {
                raw: "local.log".into(),
                ..Default::default()
            },
            job: Some(Job {
                cancel: cancel.clone(),
                device_bound: false,
            }),
            ..Default::default()
        };
        s.switch_device("target".into());
        assert!(!cancel.load(Ordering::Acquire) && s.job.is_some());
        assert!(s.paste && s.pasted == "unsaved input");
        assert_eq!(s.active.raw.as_ref(), "stack");
        assert_eq!(s.inactive.raw.as_ref(), "local.log");
        assert!(s.map.is_some() && s.cache.is_some() && s.symbols.is_some());
        s.inactive.device_record = true;
        s.job.as_mut().unwrap().device_bound = true;
        s.switch_device(String::new());
        assert!(cancel.load(Ordering::Acquire) && s.job.is_none());
        assert_eq!(s.active.raw.as_ref(), "stack");
        assert!(s.inactive.raw.is_empty());
    }

    #[component]
    fn ThreadDumpHarness() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        crate::plugins::initialize();
        store::seed_plugin_editor();
        column()
            .h_full()
            .child(crate::controls::secondary_button(
                "Open Thread Dump",
                || open_thread_dump("Thread 7 \"main\"\n    <no stack frames>".into()),
            ))
            .child(tabs(signal(false)))
            .child(panes())
    }

    #[test]
    fn debug_thread_dump_reuses_stack_trace_analysis_tab() -> Result<(), String> {
        let mut services = app_services();
        let _restore = Restore(services.clone());
        services.profiler = Arc::new(Stub);
        set_app_services(services);
        let mut cfg =
            nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<ThreadDumpHarness>());
        cfg.environment.os = nsh_core::platform::Os::MacOs;
        cfg.viewport = nsh_engine::Size::new(px(1024.), px(400.));
        let mut ui = nsh_testing::Headless::start(cfg).unwrap();
        ui.wait_for("Open Thread Dump")?;
        ui.press("Open Thread Dump")?;
        ui.wait_for("id:fault.input")?;
        assert_eq!(
            ui.screen().input_text("id:fault.input")?,
            Some("Thread 7 \"main\"\n    <no stack frames>")
        );
        Ok(())
    }

    #[test]
    fn paste_switch_views_and_open_verified_frame() -> Result<(), String> {
        let mut services = app_services();
        let _restore = Restore(services.clone());
        services.profiler = Arc::new(Stub);
        set_app_services(services);
        let mut cfg = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<FaultHarness>());
        cfg.environment.os = nsh_core::platform::Os::MacOs;
        cfg.viewport = nsh_engine::Size::new(px(1024.), px(400.));
        let mut ui = nsh_testing::Headless::start(cfg).unwrap();
        ui.wait_for("id:fault.paste")?;
        ui.press("id:fault.paste")?;
        ui.wait_for("id:fault.input")?;
        ui.type_text("id:fault.input", "at render (a.js:3:2)")?;
        ui.press("id:fault.go")?;
        ui.wait_for("inactive.rs:3:2")?;
        ui.press("id:fault.records")?;
        ui.wait_for("id:fault.filter")?;
        ui.wait_for("role:adjustable")?;
        let initial = ui.screen().layout("id:fault.filter")?.unwrap().bounds;
        ui.drag(
            "role:adjustable",
            nsh_core::geometry::point(px(35.), px(0.)),
            Default::default(),
        )?;
        let resized = ui.screen().layout("id:fault.filter")?.unwrap().bounds;
        assert!(resized.size.width > initial.size.width);
        ui.press("id:fault.paste")?;
        ui.wait_for("inactive.rs:3:2")?;
        ui.press("Fault Info")?;
        ui.wait_for("at render (a.js:3:2)")?;
        ui.right_click("id:fault.raw")?;
        ui.press("Copy Visible Output")?;
        assert_eq!(ui.screen().clipboard(), Some("at render (a.js:3:2)"));
        ui.press("Fault Analysis")?;
        ui.press("id:fault.frame.0")?;
        ui.wait_for("active=Some(1)")?;
        Ok(())
    }
    #[test]
    fn release_binding_keeps_the_current_tab_and_sets_native_symbols() {
        let directory = PathBuf::from("/tmp/release/default/entry");
        let symbols = Some(PathBuf::from("/tmp/release/default/symbols"));
        for paste in [false, true] {
            let mut s = State {
                paste,
                pasted: "pasted stack".into(),
                active: Report {
                    raw: "stack".into(),
                    selected: "record".into(),
                    ..Default::default()
                },
                ..Default::default()
            };
            bind_release_paths(&mut s, &directory, symbols.clone());
            assert_eq!(s.paste, paste);
            assert_eq!(s.pasted, "pasted stack");
            assert_eq!(s.map, Some(directory.join("sourceMaps.map")));
            assert_eq!(s.cache, Some(directory.join("nameCache.json")));
            assert_eq!(s.symbols, symbols);
            if paste {
                assert!(s.active.raw.is_empty());
            } else {
                assert_eq!(s.active.raw.as_ref(), "stack");
                assert_eq!(s.active.selected, "record");
            }
        }
    }

    #[test]
    fn archived_release_selection_binds_map_cache_and_symbols() {
        let release = ArchivedRelease {
            batch: "2026-01".into(),
            product: "default".into(),
            module: "entry".into(),
            directory: PathBuf::from("/tmp/release/2026-01/default/entry"),
            source_map: Some(PathBuf::from(
                "/tmp/release/2026-01/default/entry/sourceMaps.map",
            )),
            name_cache: Some(PathBuf::from(
                "/tmp/release/2026-01/default/entry/nameCache.json",
            )),
            symbols: Some(PathBuf::from("/tmp/release/2026-01/default/symbols")),
            modified: 1,
        };
        let mut s = State {
            active: Report {
                raw: "Thread 1".into(),
                selected: "crash.txt".into(),
                ..Default::default()
            },
            ..Default::default()
        };
        let input = apply_archive(&mut s, &release).unwrap();
        assert_eq!(input.0, "crash.txt");
        assert_eq!(input.1.as_ref(), "Thread 1");
        assert_eq!(s.map, release.source_map);
        assert_eq!(s.cache, release.name_cache);
        assert_eq!(s.symbols, release.symbols);
        assert_eq!(s.selected_release, Some(release.directory.clone()));
        let empty = State::default();
        assert!(apply_archive(&mut State::default(), &release).is_none());
        assert!(empty.map.is_none());
    }

    #[component]
    fn ArchivedReleaseHarness() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        crate::plugins::initialize();
        store::seed_plugin_editor();
        let root = store::current_project_root();
        state().set(State {
            root,
            paste: true,
            releases_loaded: true,
            releases: vec![ArchivedRelease {
                batch: "batch".into(),
                product: "default".into(),
                module: "entry".into(),
                directory: PathBuf::from("/tmp/archive/entry"),
                source_map: Some(PathBuf::from("/tmp/archive/entry/sourceMaps.map")),
                name_cache: Some(PathBuf::from("/tmp/archive/entry/nameCache.json")),
                symbols: Some(PathBuf::from("/tmp/archive/symbols")),
                modified: 1,
            }],
            ..Default::default()
        });
        column()
            .h_full()
            .child(tabs(signal(false)))
            .child(panes())
            .child(text(move || {
                state().with(|s| {
                    format!(
                        "map={:?} cache={:?} symbols={:?} paste={}",
                        s.map, s.cache, s.symbols, s.paste
                    )
                })
            }))
    }

    #[test]
    fn archived_release_menu_binds_all_mapping_paths() -> Result<(), String> {
        let mut cfg =
            nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<ArchivedReleaseHarness>());
        cfg.environment.os = nsh_core::platform::Os::MacOs;
        cfg.viewport = nsh_engine::Size::new(px(1024.), px(500.));
        let mut ui = nsh_testing::Headless::start(cfg).unwrap();
        ui.wait_for("Choose archived release")?;
        ui.press("Choose archived release")?;
        ui.wait_for("batch/default/entry")?;
        ui.press("batch/default/entry")?;
        ui.wait_for(
            r#"map=Some("/tmp/archive/entry/sourceMaps.map") cache=Some("/tmp/archive/entry/nameCache.json") symbols=Some("/tmp/archive/symbols") paste=true"#,
        )?;
        Ok(())
    }

    #[component]
    fn AnalyzeStackMenuHarness() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        crate::plugins::initialize();
        store::seed_plugin_editor();
        crate::workbench::apply_keymap(Default::default());
        view()
            .size_full()
            .flex_col()
            .child(crate::app_menu::expanded_menu())
            .child(
                row()
                    .child(
                        crate::controls::secondary_button("Open HiLog", store::focus_hilog_panel)
                            .test_id("test.open_hilog"),
                    )
                    .child(
                        crate::controls::secondary_button("Seed Draft", || {
                            sync_target();
                            state().update(|s| s.pasted = "existing stack draft".into());
                        })
                        .test_id("test.seed_draft"),
                    ),
            )
            .child(text(|| format!("devices={}", store::devices().len())).test_id("test.devices"))
            .child(view().flex_1().min_w(px(0.)).min_h(px(0.)).child(when(
                || store::BottomTab::HiLog.visible(),
                || view().size_full().child(log_panel()),
            )))
            .child(crate::controls::floating_context_menu_layer())
    }

    #[test]
    fn analyze_stack_trace_menu_opens_focused_input_from_initial_hilog_and_faultlog()
    -> Result<(), String> {
        for panel in ["initial", "hilog", "faultlog"] {
            let mut services = app_services();
            let _restore = Restore(services.clone());
            services.profiler = Arc::new(Stub);
            set_app_services(services);
            let mut cfg = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<
                AnalyzeStackMenuHarness,
            >());
            cfg.environment.os = nsh_core::platform::Os::MacOs;
            cfg.viewport = nsh_engine::Size::new(px(1024.), px(520.));
            let mut ui = nsh_testing::Headless::start(cfg).unwrap();
            ui.wait_for("id:test.devices")?;
            ui.wait_for("devices=0")?;
            match panel {
                "initial" => assert!(!ui.screen().matches("id:hilog.query")?),
                "hilog" => {
                    ui.press("id:test.open_hilog")?;
                    ui.wait_for("id:hilog.query")?;
                }
                "faultlog" => {
                    ui.press("id:test.open_hilog")?;
                    ui.wait_for("id:hilog.query")?;
                    ui.press("id:fault.records")?;
                    ui.wait_for("id:fault.filter")?;
                }
                _ => unreachable!(),
            }
            ui.press("Code")?;
            ui.wait_for("Analyze Stack Trace or Thread Dump…")?;
            ui.press("Analyze Stack Trace or Thread Dump…")?;
            ui.wait_for("id:fault.input")?;
            ui.settle();
            assert!(
                !ui.screen().matches("id:hilog.query")?,
                "{panel}: AnalyzeStackTrace replaced the HiLog page"
            );
            assert_eq!(
                ui.screen()
                    .input_text("id:fault.input")?
                    .unwrap_or_default(),
                "",
                "{panel}: existing input was not empty"
            );
            // The stack input receives typing without a click.
            ui.press_keys(&["a", "t"])?;
            assert_eq!(
                ui.screen().input_text("id:fault.input")?,
                Some("at"),
                "{panel}: the stack input did not take keyboard focus"
            );
            // Pasting and analyzing work with no connected device.
            ui.clear("id:fault.input")?;
            ui.paste(
                "id:fault.input",
                &nsh_core::PasteEvent::new("at render (a.js:3:2)"),
            )?;
            assert_eq!(
                ui.screen().input_text("id:fault.input")?,
                Some("at render (a.js:3:2)"),
                "{panel}: pasted stack was not kept"
            );
            ui.press("id:fault.go")?;
            ui.wait_for("inactive.rs:3:2")?;
        }
        Ok(())
    }

    #[test]
    fn analyze_stack_trace_menu_keeps_draft_when_opened_from_faultlog() -> Result<(), String> {
        let mut services = app_services();
        let _restore = Restore(services.clone());
        services.profiler = Arc::new(Stub);
        set_app_services(services);
        let mut cfg =
            nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<AnalyzeStackMenuHarness>());
        cfg.environment.os = nsh_core::platform::Os::MacOs;
        cfg.viewport = nsh_engine::Size::new(px(1024.), px(520.));
        let mut ui = nsh_testing::Headless::start(cfg).unwrap();
        ui.wait_for("id:test.seed_draft")?;
        ui.press("id:test.seed_draft")?;
        ui.press("id:test.open_hilog")?;
        ui.wait_for("id:hilog.query")?;
        ui.press("id:fault.records")?;
        ui.wait_for("id:fault.filter")?;
        assert!(!ui.screen().matches("id:fault.input")?);
        ui.press("Code")?;
        ui.wait_for("Analyze Stack Trace or Thread Dump…")?;
        ui.press("Analyze Stack Trace or Thread Dump…")?;
        ui.wait_for("id:fault.input")?;
        ui.settle();
        assert_eq!(
            ui.screen().input_text("id:fault.input")?,
            Some("existing stack draft")
        );
        Ok(())
    }
}
