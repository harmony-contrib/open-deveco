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

    pub(super) fn select(&mut self, index: usize, compare: bool) {
        if index == self.current || index >= self.reports.len() {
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
    let bundle = state().with_untracked(|s| {
        s.bundle
            .trim()
            .split(':')
            .next()
            .unwrap_or_default()
            .to_owned()
    });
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
        let mut row = view().flex_row().gap_1().items_center();
        for (i, (name, report)) in history.reports.into_iter().enumerate() {
            let bytes = report.heap.as_ref().map_or(0, |h| h.shallow_bytes);
            row = row.child(
                scope_chip(
                    format!("{name} · {:.1} KiB", bytes as f64 / 1024.),
                    move || i == history.current,
                    move || dispatch(Action::Select(i, false)),
                )
                .disabled(locked),
            );
        }
        view()
            .w_full()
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
                            || {
                                if !locked() {
                                    state().update(|s| {
                                        s.report = None;
                                        s.history = History::default()
                                    });
                                    charts::reset();
                                }
                            },
                        )
                        .disabled(locked),
                    ),
            )
            .into_element()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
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
