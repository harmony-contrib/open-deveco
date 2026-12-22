//! Preserve raw reports rather than comparing against a previous delta.
use super::*;
use open_deveco_core::{CoreError, DeviceService};
use std::sync::atomic::AtomicBool;

pub(super) const LIMIT: usize = 10;

#[derive(Clone, Default)]
pub(super) struct History {
    reports: Vec<(String, Arc<ProfileReport>)>,
    current: usize,
    pub(super) baseline: Option<usize>,
}

impl History {
    pub(super) fn choices(&self) -> Vec<(usize, String)> {
        self.reports
            .iter()
            .enumerate()
            .filter(|(i, _)| *i != self.current)
            .map(|(i, (name, _))| (i, name.clone()))
            .collect()
    }

    pub(super) fn push(&mut self, name: String, report: ProfileReport) {
        if self.reports.len() == LIMIT {
            self.reports.remove(0);
        }
        self.current = self.reports.len();
        self.baseline = self.current.checked_sub(1);
        self.reports.push((name, Arc::new(report)));
    }

    pub(super) fn can_select(&self, index: usize, compare: bool, displayed: bool) -> bool {
        index < self.reports.len()
            && if compare {
                index != self.current && self.baseline != Some(index)
            } else {
                index != self.current || !displayed
            }
    }

    pub(super) fn select(&mut self, index: usize, compare: bool) {
        if !self.can_select(index, compare, true) {
            return;
        }
        if !compare {
            if self.baseline == Some(index) {
                self.baseline = Some(self.current);
            }
            self.current = index;
        } else {
            self.baseline = Some(index);
        }
    }

    pub(super) fn display(self, profiler: &dyn ProfilerService) -> CoreResult<ResultView> {
        let current = &self.reports[self.current].1;
        let display = if let Some(before) = self.baseline {
            let mut report = (**current).clone();
            let old = self.reports[before].1.heap.as_ref().expect("heap history");
            let after = report.heap.as_ref().expect("heap history");
            report.heap = Some(profiler.compare_heap(old, after)?);
            Arc::new(report)
        } else {
            current.clone()
        };
        Ok(ResultView::Heap(self, display))
    }

    pub(super) fn load(
        mut self,
        profiler: &dyn ProfilerService,
        paths: Vec<PathBuf>,
        invalid: String,
    ) -> CoreResult<ResultView> {
        if paths.is_empty() || paths.len() > LIMIT {
            return Err(CoreError::InvalidInput(invalid));
        }
        let batch = paths.len() > 1;
        for path in paths {
            let report = profiler.import_profile(&path)?;
            if report.heap.is_none() {
                if batch {
                    return Err(CoreError::InvalidInput(invalid));
                }
                return Ok(ResultView::Report(Arc::new(report)));
            }
            let name = path
                .file_stem()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned();
            self.push(name, report);
        }
        self.display(profiler)
    }
}

pub(super) fn fetch(
    device: &dyn DeviceService,
    profiler: &dyn ProfilerService,
    id: &str,
    bundle: &str,
    cancel: &AtomicBool,
) -> CoreResult<ProfileReport> {
    let temp = tempfile::tempdir().map_err(|e| CoreError::Internal(e.to_string()))?;
    let path = temp.path().join("latest.rawheap");
    device.pull_latest_rawheap(id, bundle, &path, cancel)?;
    let mut report = profiler.import_profile(&path)?;
    report.device_id = id.to_owned();
    if report.heap.is_none() {
        return Err(CoreError::InvalidInput(bundle.to_owned()));
    }
    Ok(report)
}

pub(super) fn pull() {
    if locked() {
        return;
    }
    let Some(id) = device() else {
        error(tr("panels.profiler_no_device")());
        return;
    };
    let bundle = bundle()
        .split(':')
        .next()
        .unwrap_or_default()
        .trim()
        .to_owned();
    if bundle.is_empty() {
        error(tr("panels.profiler_target")());
        return;
    }
    let cancel = Arc::new(AtomicBool::new(false));
    state().update(|s| s.download = Some(cancel.clone()));
    dispatch(Action::Pull(id, bundle, cancel));
}

pub(super) fn markers() -> impl IntoElement {
    dynamic(|| {
        let history = state().with(|s| s.history.clone());
        if history.reports.is_empty() {
            return view().into_element();
        }
        let confirming = signal(false);
        let displaying_heap = state().with(|s| s.report.as_ref().is_some_and(|r| r.heap.is_some()));
        let mut row = view().flex_row().gap_1().items_center();
        for (i, (name, report)) in history.reports.into_iter().enumerate() {
            let bytes = report.heap.as_ref().map_or(0, |h| h.shallow_bytes);
            row = row.child(
                scope_chip(
                    format!("{name} · {:.2} KB", bytes as f64 / 1024.),
                    move || displaying_heap && i == history.current,
                    move || dispatch(Action::Select(i, false)),
                )
                .test_id(&format!("profiler.snapshot-{i}"))
                .disabled(locked),
            );
        }
        view()
            .w_full()
            .flex_shrink_0()
            .flex_col()
            .gap_1()
            .child(
                text(tr("profile_view.markers"))
                    .text_size(px(12.))
                    .text_color(|| theme().muted_foreground),
            )
            .child(
                view()
                    .w_full()
                    .h(px(40.))
                    .items_center()
                    .flex_row()
                    .gap_2()
                    .child(text(tr("profile_view.arkts")).text_size(px(12.)))
                    .child(
                        scroll()
                            .horizontal()
                            .flex_1()
                            .min_w(px(0.))
                            .h(px(32.))
                            .child(row),
                    )
                    .child(
                        icon_button(
                            Lucide::X,
                            tr("profile_view.clear"),
                            || false,
                            move || confirming.set(true),
                        )
                        .test_id("profiler.snapshots-clear")
                        .disabled(move || locked() || confirming.get()),
                    ),
            )
            .child(when(
                move || confirming.get(),
                move || {
                    crate::controls::popup_key("escape", move || confirming.set(false));
                    view()
                        .w_full()
                        .flex_row()
                        .items_center()
                        .flex_wrap()
                        .gap_2()
                        .child(text(tr("profile_view.clear_confirm")).text_size(px(12.)))
                        .child(
                            crate::controls::secondary_button(tr("modals.cancel"), move || {
                                confirming.set(false)
                            })
                            .test_id("profiler.snapshots-cancel"),
                        )
                        .child(
                            crate::controls::primary_button(tr("profile_view.clear"), move || {
                                if !locked() {
                                    state().update(|s| {
                                        if displaying_heap {
                                            s.report = None;
                                        }
                                        s.history = History::default()
                                    });
                                    if displaying_heap {
                                        charts::reset();
                                    }
                                }
                            })
                            .test_id("profiler.snapshots-confirm")
                            .disabled(locked),
                        )
                },
            ))
            .into_element()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use nsh_engine::{EngineConfig, Size};

    #[component]
    fn SnapshotSession() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        state().update(|s| {
            let report = ProfileReport {
                kind: Some(Kind::Heap),
                heap: Some(Default::default()),
                ..Default::default()
            };
            s.history.push("demo".into(), report.clone());
            s.kind = Some(Kind::Heap);
            s.report = Some(Arc::new(report));
        });
        view().size_full().flex_col().child(body(signal(false)))
    }

    #[test]
    fn switching_templates_keeps_the_active_heap_and_clearing_requires_confirmation()
    -> Result<(), String> {
        let mut app = nsh_testing::Headless::start(EngineConfig {
            viewport: Size::new(px(1250.), px(685.)),
            ..EngineConfig::new(nsh_testing::windowed_root::<SnapshotSession>())
        })
        .unwrap();
        app.wait_for("id:heap-grid")?;
        let grid = app.screen().id("id:heap-grid")?;
        app.press("id:profiler.snapshot-0")?;
        assert_eq!(app.screen().id("id:heap-grid")?, grid);
        app.press("id:energy_view.title")?;
        app.wait_for("id:energy_view.title")?;
        assert_eq!(app.screen().id("id:heap-grid")?, grid);
        app.press("id:panels.profiler_network")?;
        app.wait_for("id:panels.profiler_network")?;
        assert_eq!(app.screen().id("id:heap-grid")?, grid);
        app.press("id:energy_view.title")?;
        app.press("id:profiler.snapshots-clear")?;
        app.press("id:profiler.snapshots-cancel")?;
        app.wait_for("id:profiler.snapshot-0")?;
        app.press("id:profiler.snapshots-clear")?;
        app.press_key("escape")?;
        assert!(!app.screen().matches("id:profiler.snapshots-confirm")?);
        app.press("id:profiler.snapshots-clear")?;
        app.press("id:profiler.snapshots-confirm")?;
        assert!(!app.screen().matches("id:profiler.snapshot-0")?);
        assert!(!app.screen().matches("id:heap-grid")?);
        Ok(())
    }

    #[test]
    fn changing_the_snapshot_keeps_a_distinct_baseline_and_evicts_old_reports() {
        let mut h = History::default();
        for i in 0..12 {
            h.push(
                i.to_string(),
                ProfileReport {
                    heap: Some(Default::default()),
                    ..Default::default()
                },
            );
        }
        assert_eq!(h.choices().len(), 9);
        assert_eq!(h.choices()[0], (0, "2".to_owned()));
        assert_eq!(h.baseline, Some(8));
        h.select(8, false);
        assert_eq!(h.baseline, Some(9));
        h.select(3, true);
        h.select(8, true);
        assert_eq!((h.current, h.baseline), (8, Some(3)));
    }
}
