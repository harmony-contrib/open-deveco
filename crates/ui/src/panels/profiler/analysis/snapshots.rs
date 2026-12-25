//! Preserve raw reports rather than comparing against a previous delta.
use super::*;
use open_deveco_core::{CoreError, DeviceService};
use std::sync::atomic::AtomicBool;

pub(super) const LIMIT: usize = 10;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Origin {
    Captured { device_id: String, bundle: String },
    PulledOom { device_id: String, bundle: String },
    Imported { path: PathBuf },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct SnapshotChoice {
    pub(super) id: u64,
    pub(super) label: String,
    pub(super) detail: String,
    pub(super) tooltip: String,
    pub(super) shallow_bytes: u64,
    pub(super) objects: u64,
}

#[derive(Clone)]
struct Snapshot {
    id: u64,
    title: String,
    captured_at: String,
    origin: Origin,
    report: Arc<ProfileReport>,
}

impl Snapshot {
    fn imported_title(path: &std::path::Path) -> String {
        let stem = path
            .file_stem()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        let parent = path
            .parent()
            .and_then(|dir| dir.file_name())
            .map(|name| name.to_string_lossy().into_owned())
            .filter(|name| !name.is_empty());
        match (parent, stem.is_empty()) {
            (Some(dir), false) => format!("{dir}/{stem}"),
            (_, false) => stem,
            (_, true) => path
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default(),
        }
    }

    fn shallow_bytes(&self) -> u64 {
        self.report.heap.as_ref().map_or(0, |h| h.shallow_bytes)
    }

    fn objects(&self) -> u64 {
        self.report.heap.as_ref().map_or(0, |h| h.objects)
    }

    fn label(&self) -> String {
        match &self.origin {
            Origin::Imported { .. } => format!("#{} · {}", self.id, self.title),
            Origin::Captured { .. } | Origin::PulledOom { .. } => {
                format!("#{} · {} · {}", self.id, self.title, self.captured_at)
            }
        }
    }

    fn detail(&self) -> String {
        let size = format!("{:.2} KB", self.shallow_bytes() as f64 / 1024.);
        match &self.origin {
            Origin::Imported { path } => {
                format!("{} · {} · {}", path.display(), self.captured_at, size)
            }
            Origin::Captured { device_id, bundle } | Origin::PulledOom { device_id, bundle } => {
                let mut parts = Vec::new();
                if !bundle.is_empty() {
                    parts.push(bundle.as_str());
                }
                if !device_id.is_empty() {
                    parts.push(device_id.as_str());
                }
                if !self.captured_at.is_empty() {
                    parts.push(self.captured_at.as_str());
                }
                parts.push(size.as_str());
                parts.join(" · ")
            }
        }
    }

    fn tooltip(&self) -> String {
        format!("{}\n{}", self.label(), self.detail())
    }

    fn as_choice(&self) -> SnapshotChoice {
        SnapshotChoice {
            id: self.id,
            label: self.label(),
            detail: self.detail(),
            tooltip: self.tooltip(),
            shallow_bytes: self.shallow_bytes(),
            objects: self.objects(),
        }
    }
}

#[derive(Clone, Default)]
pub(super) struct History {
    reports: Vec<Snapshot>,
    next_id: u64,
    current: Option<u64>,
    pub(super) baseline: Option<u64>,
}

impl History {
    fn timestamp() -> String {
        chrono::Local::now().format("%H:%M:%S").to_string()
    }

    fn find(&self, id: u64) -> Option<&Snapshot> {
        self.reports.iter().find(|entry| entry.id == id)
    }

    pub(super) fn choices(&self) -> Vec<SnapshotChoice> {
        self.reports
            .iter()
            .filter(|entry| Some(entry.id) != self.current)
            .map(Snapshot::as_choice)
            .collect()
    }

    pub(super) fn active(&self) -> Option<SnapshotChoice> {
        self.current
            .and_then(|id| self.find(id))
            .map(Snapshot::as_choice)
    }

    fn push_entry(
        &mut self,
        title: String,
        origin: Origin,
        captured_at: String,
        report: ProfileReport,
    ) -> u64 {
        if self.reports.len() == LIMIT {
            self.reports.remove(0);
        }
        self.next_id += 1;
        let id = self.next_id;
        let previous = self.reports.last().map(|entry| entry.id);
        self.current = Some(id);
        self.baseline = previous;
        self.reports.push(Snapshot {
            id,
            title,
            captured_at,
            origin,
            report: Arc::new(report),
        });
        id
    }

    #[cfg(test)]
    pub(super) fn push(&mut self, name: String, report: ProfileReport) -> u64 {
        self.push_captured(name, String::new(), String::new(), report)
    }

    pub(super) fn push_captured(
        &mut self,
        name: String,
        device_id: String,
        bundle: String,
        report: ProfileReport,
    ) -> u64 {
        self.push_entry(
            name,
            Origin::Captured { device_id, bundle },
            Self::timestamp(),
            report,
        )
    }

    pub(super) fn push_pulled(
        &mut self,
        device_id: String,
        bundle: String,
        report: ProfileReport,
    ) -> u64 {
        self.push_entry(
            format!("{bundle} · OOM"),
            Origin::PulledOom { device_id, bundle },
            Self::timestamp(),
            report,
        )
    }

    pub(super) fn can_select(&self, id: u64, compare: bool, displayed: bool) -> bool {
        self.find(id).is_some()
            && if compare {
                self.current != Some(id) && self.baseline != Some(id)
            } else {
                self.current != Some(id) || !displayed
            }
    }

    pub(super) fn select(&mut self, id: u64, compare: bool) {
        if !self.can_select(id, compare, true) {
            return;
        }
        if !compare {
            if self.baseline == Some(id) {
                self.baseline = self.current;
            }
            self.current = Some(id);
        } else {
            self.baseline = Some(id);
        }
    }

    pub(super) fn display(
        self,
        profiler: &dyn ProfilerService,
        missing: &str,
    ) -> CoreResult<ResultView> {
        let current = self
            .current
            .and_then(|id| self.find(id))
            .map(|entry| entry.report.clone())
            .ok_or_else(|| CoreError::Internal(missing.to_owned()))?;
        let display = if let Some(before) = self
            .baseline
            .and_then(|id| self.find(id))
            .and_then(|entry| entry.report.heap.as_ref())
        {
            let mut report = (*current).clone();
            let after = report
                .heap
                .as_ref()
                .ok_or_else(|| CoreError::Internal(missing.to_owned()))?;
            report.heap = Some(profiler.compare_heap(before, after)?);
            Arc::new(report)
        } else {
            current
        };
        Ok(ResultView::Heap(self, display))
    }

    pub(super) fn load(
        mut self,
        profiler: &dyn ProfilerService,
        paths: Vec<PathBuf>,
        invalid: &str,
        missing: &str,
    ) -> CoreResult<ResultView> {
        if paths.is_empty() || paths.len() > LIMIT {
            return Err(CoreError::InvalidInput(invalid.to_owned()));
        }
        let batch = paths.len() > 1;
        for path in paths {
            let report = profiler.import_profile(&path)?;
            if report.heap.is_none() {
                if batch {
                    return Err(CoreError::InvalidInput(invalid.to_owned()));
                }
                return Ok(ResultView::Report(Arc::new(report)));
            }
            let title = Snapshot::imported_title(&path);
            self.push_entry(title, Origin::Imported { path }, Self::timestamp(), report);
        }
        self.display(profiler, missing)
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
        for (i, snapshot) in history.reports.iter().enumerate() {
            let id = snapshot.id;
            let bytes = snapshot.shallow_bytes();
            let label = format!("{} · {:.2} KB", snapshot.label(), bytes as f64 / 1024.);
            let tip = snapshot.tooltip();
            row = row.child(
                scope_chip(
                    label,
                    move || displaying_heap && history.current == Some(id),
                    move || dispatch(Action::Select(id, false)),
                )
                .test_id(&format!("profiler.snapshot-{i}"))
                .tooltip(crate::controls::hint_tooltip(tip))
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
        for i in 0..10 {
            h.push(
                i.to_string(),
                ProfileReport {
                    heap: Some(Default::default()),
                    ..Default::default()
                },
            );
        }
        let retained_before = h
            .choices()
            .into_iter()
            .find(|choice| choice.id == 3)
            .expect("snapshot #3 present before eviction");
        for i in 10..12 {
            h.push(
                i.to_string(),
                ProfileReport {
                    heap: Some(Default::default()),
                    ..Default::default()
                },
            );
        }
        let choices = h.choices();
        assert_eq!(choices.len(), 9);
        assert_eq!(
            choices.iter().map(|c| c.id).collect::<Vec<_>>(),
            (3..=11).collect::<Vec<_>>()
        );
        assert_eq!(choices[0], retained_before);
        assert!(choices[0].label.starts_with("#3 · 2 · "));
        assert_eq!(h.baseline, Some(11));
        assert_eq!(h.current, Some(12));
        h.select(11, false);
        assert_eq!(h.baseline, Some(12));
        h.select(5, true);
        h.select(11, true);
        h.select(1, true);
        h.select(2, false);
        assert_eq!((h.current, h.baseline), (Some(11), Some(5)));
    }

    struct RestoreServices(open_deveco_core::AppServices);
    impl Drop for RestoreServices {
        fn drop(&mut self) {
            crate::services::set_app_services(self.0.clone());
        }
    }

    struct MockHeapProfiler {
        capture_seq: std::sync::atomic::AtomicU64,
        latest: std::sync::Mutex<Option<ProfileReport>>,
    }

    impl MockHeapProfiler {
        fn new() -> Self {
            Self {
                capture_seq: std::sync::atomic::AtomicU64::new(0),
                latest: std::sync::Mutex::new(None),
            }
        }

        fn heap_report(class_bytes: u64, objects: u64) -> ProfileReport {
            let heap = open_deveco_core::HeapSnapshotReport {
                objects,
                shallow_bytes: class_bytes,
                classes: vec![open_deveco_core::HeapClass {
                    name: "LeakItem".into(),
                    count: objects,
                    shallow_bytes: class_bytes,
                    retained_bytes: class_bytes,
                    ..Default::default()
                }],
                ..Default::default()
            };
            ProfileReport {
                kind: Some(Kind::Heap),
                heap: Some(heap),
                ..Default::default()
            }
        }
    }

    impl ProfilerService for MockHeapProfiler {
        fn name(&self) -> &'static str {
            "mock-heap-profiler"
        }

        fn start_capture(&self, _device_id: &str, _kind: Kind) -> CoreResult<()> {
            let seq = self
                .capture_seq
                .fetch_add(1, std::sync::atomic::Ordering::SeqCst)
                + 1;
            let report = Self::heap_report(seq * 1000, seq * 10);
            *self.latest.lock().unwrap_or_else(|e| e.into_inner()) = Some(report);
            Ok(())
        }

        fn stop_capture(&self, _device_id: &str) -> CoreResult<()> {
            Ok(())
        }

        fn latest_report(&self) -> Option<ProfileReport> {
            self.latest
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .clone()
        }

        fn import_profile(&self, path: &std::path::Path) -> CoreResult<ProfileReport> {
            let raw = path.to_string_lossy();
            let (bytes, objects) = if raw.contains("alpha") {
                (100, 1)
            } else if raw.contains("beta") {
                (200, 2)
            } else if raw.contains("gamma") {
                (400, 4)
            } else {
                (800, 8)
            };
            Ok(Self::heap_report(bytes, objects))
        }

        fn compare_heap(
            &self,
            before: &open_deveco_core::HeapSnapshotReport,
            after: &open_deveco_core::HeapSnapshotReport,
        ) -> CoreResult<open_deveco_core::HeapSnapshotReport> {
            let mut compared = after.clone();
            compared.compared = true;
            if let Some(cls) = compared.classes.first_mut() {
                let old_cls = before.classes.first().cloned().unwrap_or_default();
                cls.count_delta = cls.count as i64 - old_cls.count as i64;
                cls.shallow_delta = cls.shallow_bytes as i64 - old_cls.shallow_bytes as i64;
                cls.retained_delta = cls.retained_bytes as i64 - old_cls.retained_bytes as i64;
            }
            Ok(compared)
        }
    }

    #[test]
    fn imported_same_name_snapshots_and_consecutive_captures_are_distinguishable() {
        let profiler = MockHeapProfiler::new();
        let paths = vec![
            PathBuf::from("/runs/alpha/snapshot.heapsnapshot"),
            PathBuf::from("/runs/beta/snapshot.heapsnapshot"),
            PathBuf::from("/runs/gamma/snapshot.heapsnapshot"),
        ];
        let ResultView::Heap(mut history, _) = History::default()
            .load(&profiler, paths, "invalid", "missing")
            .expect("import three same-named snapshots")
        else {
            panic!("expected heap result");
        };
        history.push_captured(
            "Snapshot".into(),
            "dev-1".into(),
            "com.example.heap".into(),
            MockHeapProfiler::heap_report(500, 5),
        );
        history.push_captured(
            "Snapshot".into(),
            "dev-1".into(),
            "com.example.heap".into(),
            MockHeapProfiler::heap_report(600, 6),
        );
        history.push_captured(
            "Snapshot".into(),
            "dev-1".into(),
            "com.example.heap".into(),
            MockHeapProfiler::heap_report(700, 7),
        );

        let choices = history.choices();
        let active = history.active().expect("active snapshot");
        assert_eq!(choices.len(), 5);
        assert_eq!(choices[0].label, "#1 · alpha/snapshot");
        assert_eq!(choices[1].label, "#2 · beta/snapshot");
        assert_eq!(choices[2].label, "#3 · gamma/snapshot");
        assert!(
            choices[0]
                .detail
                .contains("/runs/alpha/snapshot.heapsnapshot")
        );
        assert!(
            choices[1]
                .detail
                .contains("/runs/beta/snapshot.heapsnapshot")
        );
        assert!(
            choices[2]
                .detail
                .contains("/runs/gamma/snapshot.heapsnapshot")
        );
        assert!(choices[3].label.starts_with("#4 · Snapshot · "));
        assert!(choices[4].label.starts_with("#5 · Snapshot · "));
        assert!(active.label.starts_with("#6 · Snapshot · "));
        assert!(active.detail.contains("com.example.heap · dev-1"));
        assert!(active.tooltip.contains(&active.label));
        assert!(active.tooltip.contains(&active.detail));

        let unique_labels: std::collections::HashSet<&str> = choices
            .iter()
            .map(|c| c.label.as_str())
            .chain(std::iter::once(active.label.as_str()))
            .collect();
        assert_eq!(unique_labels.len(), 6);

        history.select(1, true);
        let ResultView::Heap(_, compared_to_alpha) = history
            .clone()
            .display(&profiler, "missing")
            .expect("compare to #1")
        else {
            panic!("expected heap comparison");
        };
        assert_eq!(
            compared_to_alpha.heap.as_ref().unwrap().classes[0].retained_delta,
            600
        );

        history.select(2, true);
        let ResultView::Heap(_, compared_to_beta) = history
            .display(&profiler, "missing")
            .expect("compare to #2")
        else {
            panic!("expected heap comparison");
        };
        assert_eq!(
            compared_to_beta.heap.as_ref().unwrap().classes[0].retained_delta,
            500
        );
    }

    #[component]
    fn MultiSnapshotSession() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        state().update(|s| {
            s.kind = Some(Kind::Heap);
            s.history = History::default();
            s.report = None;
        });
        dispatch(Action::Import(vec![
            PathBuf::from("/tmp/alpha/snapshot.heapsnapshot"),
            PathBuf::from("/tmp/beta/snapshot.heapsnapshot"),
            PathBuf::from("/tmp/gamma/snapshot.heapsnapshot"),
        ]));
        view()
            .size_full()
            .flex_col()
            .child(body(signal(false)))
            .child(
                crate::controls::secondary_button("test-capture", || {
                    dispatch(Action::Start(ProfileTarget {
                        device_id: "dev-1".into(),
                        bundle_name: "com.example.heap".into(),
                        kind: Kind::Heap,
                        pid: None,
                    }));
                })
                .test_id("test-capture"),
            )
    }

    #[test]
    fn baseline_menu_and_comparison_distinguish_same_name_imports_and_captures()
    -> Result<(), String> {
        let _restore = RestoreServices(crate::services::default_services());
        let mut services = crate::services::test_services();
        services.profiler = Arc::new(MockHeapProfiler::new());
        crate::services::set_app_services(services);

        let mut app = nsh_testing::Headless::start(EngineConfig {
            viewport: Size::new(px(1250.), px(685.)),
            ..EngineConfig::new(nsh_testing::windowed_root::<MultiSnapshotSession>())
        })
        .unwrap();

        app.wait_for("id:profiler.snapshot-2")?;
        app.wait_for("id:heap-grid")?;
        app.wait_for("#1 · alpha/snapshot · 0.10 KB")?;
        app.wait_for("#2 · beta/snapshot · 0.20 KB")?;
        app.wait_for("#3 · gamma/snapshot · 0.39 KB")?;

        app.press("id:heap_view.comparison")?;
        app.wait_for("id:heap-baseline")?;
        app.wait_for("id:heap-compare-summary")?;
        app.wait_for("#2 · beta/snapshot")?;
        app.wait_for(r"text:/#3 · gamma\/snapshot vs #2 · beta\/snapshot/")?;
        app.wait_for("+200 B")?;

        app.press("id:heap-baseline")?;
        app.wait_for("role:menuitemradio[#1 · alpha/snapshot]")?;
        app.wait_for("role:menuitemradio[#2 · beta/snapshot]")?;
        app.wait_for(r"text:/\/tmp\/alpha\/snapshot\.heapsnapshot/")?;
        app.wait_for(r"text:/\/tmp\/beta\/snapshot\.heapsnapshot/")?;

        app.press_key("escape")?;
        assert!(
            !app.screen()
                .matches("role:menuitemradio[#1 · alpha/snapshot]")?
        );

        app.press("id:heap-baseline")?;
        app.wait_for("role:menuitemradio[#1 · alpha/snapshot]")?;
        app.press("role:menuitemradio[#1 · alpha/snapshot]")?;
        app.wait_for("#1 · alpha/snapshot")?;
        app.wait_for(r"text:/#3 · gamma\/snapshot vs #1 · alpha\/snapshot/")?;
        app.wait_for("+300 B")?;

        app.press("id:profiler.snapshot-0")?;
        app.wait_for("id:heap-grid")?;
        app.press("id:heap_view.comparison")?;
        app.wait_for(r"text:/#1 · alpha\/snapshot vs #3 · gamma\/snapshot/")?;
        app.wait_for("-300 B")?;

        for slot in 3..=11 {
            let expected_id = slot + 1;
            app.press("id:test-capture")?;
            app.wait_for(&format!(r"text:/#{expected_id} · Snapshot · /"))?;
        }

        app.wait_for("id:profiler.snapshot-9")?;
        assert!(!app.screen().matches(r"text:/#1 · alpha\/snapshot/")?);
        assert!(!app.screen().matches(r"text:/#2 · beta\/snapshot/")?);
        app.wait_for("#3 · gamma/snapshot · 0.39 KB")?;
        app.press("id:heap_view.comparison")?;
        app.wait_for(r"text:/#12 · Snapshot · .* vs #11 · Snapshot · /")?;
        app.press("id:heap-baseline")?;
        app.wait_for(r"text:/com\.example\.heap · dev-1/")?;
        app.press_key("escape")?;
        Ok(())
    }
}
