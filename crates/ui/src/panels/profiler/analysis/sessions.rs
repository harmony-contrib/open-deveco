use super::*;
use crate::controls::secondary_button;
use open_deveco_core::FaultLogOptions;

pub(super) fn remember(s: &mut State, report: Arc<ProfileReport>) {
    s.kind = report.kind;
    s.report = Some(report.clone());
    s.show_live = false;
    if let Some(index) = s.compare {
        s.compare = Some(index.saturating_add(1));
    }
    s.sessions.insert(0, report);
    let mut bytes = 0usize;
    let mut count = 0;
    for report in s.sessions.iter().take(12) {
        bytes = report
            .artifacts
            .iter()
            .fold(bytes, |n, a| n.saturating_add(a.data.len()));
        if count > 0 && bytes > 256 * 1024 * 1024 {
            break;
        }
        count += 1;
    }
    s.sessions.truncate(count);
}

fn show(index: usize) {
    if locked() {
        return;
    }
    charts::reset();
    state().update(|s| {
        if let Some(report) = s.sessions.get(index) {
            s.kind = report.kind;
            s.report = Some(report.clone());
            s.show_live = false;
            s.error = None;
            if s.compare == Some(index) {
                s.compare = None;
            }
        }
    });
}

pub(super) fn from_selection() {
    let Some((a, b)) = charts::active_window() else {
        return;
    };
    let Some(current) = state().get_untracked().report else {
        return;
    };
    let monitor = current
        .monitor
        .iter()
        .filter(|s| (a..=b).contains(&s.time_ms))
        .map(|s| {
            let mut sample = *s;
            sample.time_ms -= a;
            sample
        })
        .collect::<Vec<_>>();
    if monitor.is_empty() {
        error(tr("profile_view.no_samples")());
        return;
    }
    let selected = Arc::new(ProfileReport {
        monitor,
        duration_ms: (b - a).ceil() as u64,
        kind: Some(Kind::Realtime),
        ..Default::default()
    });
    charts::reset();
    state().update(|s| remember(s, selected));
}

fn export(ext: &'static str) {
    let Some(report) = state().get_untracked().report else {
        return;
    };
    let services = app_services();
    let root = store::current_project_root();
    spawn(async move {
        let dialog = nsh_core::file_dialog::SaveDialog::new()
            .directory(root)
            .file_name(format!("session.{ext}"))
            .title(nsh_core::t!("profile_view.export"))
            .filter(FileFilter::new(format!(".{ext}"), [ext]));
        match pick_save_path(dialog).await {
            Ok(Some(path)) => crate::plugins::background_task(
                move |_| {
                    services
                        .profiler
                        .export_profile(&report, &path)
                        .map_err(|e| e.to_string())?;
                    Ok(path)
                },
                |result| match result {
                    Ok(path) => store::set_status_custom(format!(
                        "{} · {}",
                        tr("inspection.exported")(),
                        path.display()
                    )),
                    Err(e) => error(e),
                },
            ),
            Err(e) => error(e),
            _ => {}
        }
    });
}

fn symbolize(options: FaultLogOptions) {
    let Some(report) = state().get_untracked().report else {
        return;
    };
    if locked() {
        return;
    }
    let root = store::current_project_root();
    let tools = store::current_toolchain();
    let services = app_services();
    state().update(|s| {
        s.busy = true;
        s.error = None;
    });
    crate::plugins::background_task(
        move |_| {
            let mut resolved = (*report).clone();
            services
                .profiler
                .symbolize_profile(&mut resolved, &root, &tools, &options)
                .map_err(|e| e.to_string())?;
            Ok(Arc::new(resolved))
        },
        |outcome| {
            state().update(|s| {
                s.busy = false;
                match outcome {
                    Ok(report) => {
                        if let Some(slot) = s
                            .sessions
                            .iter_mut()
                            .find(|r| s.report.as_ref().is_some_and(|prev| Arc::ptr_eq(prev, r)))
                        {
                            *slot = report.clone();
                        }
                        s.report = Some(report);
                    }
                    Err(e) => s.error = Some(e.into()),
                }
            })
        },
    );
}

fn choose_symbols(native: bool) {
    spawn(async move {
        let dialog = if native {
            OpenDialog::folders()
        } else {
            OpenDialog::files()
                .multiple(true)
                .filter(FileFilter::new("Source Map / nameCache", ["map", "json"]))
        };
        match pick_paths(dialog.title(nsh_core::t!("profile_view.symbols"))).await {
            Ok(Some(files)) if !locked() && !files.is_empty() => {
                let mut options = FaultLogOptions::default();
                for path in files {
                    if native {
                        options.symbol_dir = Some(path)
                    } else if path
                        .file_name()
                        .is_some_and(|s| s.eq_ignore_ascii_case("nameCache.json"))
                    {
                        options.name_cache = Some(path)
                    } else {
                        options.source_map = Some(path)
                    }
                }
                symbolize(options);
            }
            Err(e) => error(e),
            _ => {}
        }
    });
}

pub(super) fn toolbar() -> impl IntoElement {
    dynamic(|| {
        let (reports, current) = state().with(|s| (s.sessions.clone(), s.report.clone()));
        let mut tools = view()
            .flex_row()
            .flex_wrap()
            .items_center()
            .gap_1()
            .w_full();
        if !reports.is_empty() {
            let choices = reports
                .iter()
                .enumerate()
                .map(|(index, report)| {
                    let label = SCENES
                        .iter()
                        .find(|e| Some(e.0) == report.kind)
                        .map_or("panels.profiler_realtime", |e| e.1);
                    menu_action(
                        format!(
                            "#{} · {} · {} ms",
                            reports.len() - index,
                            tr(label)(),
                            report.duration_ms
                        ),
                        move || show(index),
                    )
                    .disabled(locked)
                    .into_element()
                })
                .collect();
            tools = tools.child(config_menu(
                Lucide::Clock,
                tr("profile_view.sessions"),
                || px(150.),
                choices,
            ));
            let current_index = state().with(|s| {
                s.report
                    .as_ref()
                    .and_then(|current| reports.iter().position(|r| Arc::ptr_eq(r, current)))
            });
            let selected = state().with(|s| s.compare);
            let mut compare_choices = vec![
                menu_action(tr("profile_view.compare_off"), || set_compare(None)).into_element(),
            ];
            for (index, report) in reports.iter().enumerate() {
                if Some(index) == current_index {
                    continue;
                }
                let label = SCENES
                    .iter()
                    .find(|e| Some(e.0) == report.kind)
                    .map_or("panels.profiler_realtime", |e| e.1);
                let name = format!(
                    "#{} · {} · {} ms",
                    reports.len() - index,
                    tr(label)(),
                    report.duration_ms
                );
                compare_choices.push(
                    menu_action(name, move || set_compare(Some(index)))
                        .disabled(locked)
                        .into_element(),
                );
            }
            let active = selected.and_then(|i| reports.get(i)).is_some();
            tools = tools.child(view().test_id("profiler.compare-menu").child(config_menu(
                Lucide::GitCompareArrows,
                move || {
                    if active {
                        tr("profile_view.comparing")()
                    } else {
                        tr("profile_view.compare")()
                    }
                },
                || px(150.),
                compare_choices,
            )));
        }
        if let Some(r) = current {
            if !r.artifacts.is_empty()
                || !r.monitor.is_empty()
                || !r.energy.is_empty()
                || !r.timeline.is_empty()
            {
                let mut choices =
                    vec![menu_action(".insight", || export("insight")).into_element()];
                for entry in &r.artifacts {
                    let ext = entry.extension;
                    choices
                        .push(menu_action(format!(".{ext}"), move || export(ext)).into_element());
                }
                tools = tools.child(config_menu(
                    Lucide::ArrowDownToLine,
                    tr("profile_view.export"),
                    || px(145.),
                    choices,
                ));
            }
            if !r.flame_nodes.is_empty() {
                let native = r.kind != Some(Kind::Cpu);
                tools = tools.child(config_menu(
                    Lucide::SquareCode,
                    tr("profile_view.symbols"),
                    || px(156.),
                    vec![
                        menu_action(tr("profile_view.auto_symbols"), || {
                            symbolize(FaultLogOptions::default())
                        })
                        .disabled(locked)
                        .into_element(),
                        menu_action(
                            if native {
                                ".so"
                            } else {
                                "Source Map / nameCache"
                            },
                            move || choose_symbols(native),
                        )
                        .disabled(locked)
                        .into_element(),
                    ],
                ));
            }
            if !r.monitor.is_empty() && charts::active_window().is_some() {
                tools = tools.child(
                    secondary_button(tr("profile_view.selection"), from_selection)
                        .test_id("profiler.create-selection")
                        .disabled(busy),
                );
            }
        }
        tools.into_element()
    })
}

#[test]
fn keeps_a_bounded_list_of_previous_sessions() {
    let mut state = State::default();
    for n in 0..20 {
        remember(
            &mut state,
            Arc::new(ProfileReport {
                kind: Some(Kind::Trace),
                duration_ms: n,
                ..Default::default()
            }),
        );
    }
    assert_eq!(state.sessions.len(), 12);
    assert_eq!(state.sessions[0].duration_ms, 19);
    assert_eq!(state.sessions[11].duration_ms, 8);
}
