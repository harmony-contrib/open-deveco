//! Project-local snapshots retain only test outcomes, never instrumentation
//! payloads, device captures or the rerun tree's results from earlier jobs.
use open_deveco_core::{TestId, TestResult, TestRunReport, TestStatus};
use regex::Regex;
use std::{
    collections::{BTreeMap, VecDeque},
    sync::{Arc, LazyLock},
};

const RUN_LIMIT: usize = 10;
const CASE_LIMIT: usize = 2048;
const BYTE_LIMIT: usize = 1024 * 1024;
const MESSAGE_LIMIT: usize = 8192;
pub(crate) const PAGE: usize = 24;

#[derive(Default, Clone)]
pub(crate) struct History {
    pub(crate) runs: VecDeque<Arc<Run>>,
    active: Option<Review>,
    sequence: u64,
}

pub(crate) struct Run {
    pub(crate) serial: u64,
    pub(crate) time: String,
    pub(crate) cancelled: bool,
    pub(crate) errors: String,
    pub(crate) truncated: bool,
    pub(crate) counts: [usize; 3],
    cases: Vec<TestResult>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Side {
    Baseline,
    Current,
}

#[derive(Clone, Copy, Default)]
pub(crate) struct Review {
    pub(crate) current: usize,
    pub(crate) baseline: Option<usize>,
    pub(crate) chooser: Option<Side>,
    pub(crate) changes: bool,
    pub(crate) selected: Option<usize>,
    pub(crate) page: usize,
}

#[derive(Clone, Copy)]
pub(crate) struct Pair<'a> {
    pub(crate) id: &'a TestId,
    pub(crate) ordinal: usize,
    pub(crate) before: Option<&'a TestResult>,
    pub(crate) after: Option<&'a TestResult>,
}

fn excerpt(text: &str, limit: usize) -> String {
    if limit < 3 {
        return text[..text.floor_char_boundary(limit.min(text.len()))].to_owned();
    }
    if text.len() <= limit {
        text.to_owned()
    } else {
        format!(
            "{}…",
            &text[..text.floor_char_boundary(limit.saturating_sub('…'.len_utf8()))]
        )
    }
}

impl History {
    pub(crate) fn push(&mut self, report: &TestRunReport) {
        let mut errors = String::new();
        for error in &report.errors {
            if !errors.is_empty() {
                errors.push('\n');
            }
            errors.push_str(&excerpt(error, MESSAGE_LIMIT.saturating_sub(errors.len())));
            if errors.len() >= MESSAGE_LIMIT {
                break;
            }
        }
        let mut counts = [0; 3];
        let mut cases = vec![];
        let mut remaining = BYTE_LIMIT;
        let mut truncated = false;
        for result in &report.results {
            counts[match result.status {
                TestStatus::Passed => 0,
                TestStatus::Failed => 1,
                TestStatus::Skipped => 2,
                TestStatus::Running => continue,
            }] += 1;
            let id = &result.id;
            let size = id.module.len() + id.suite.len() + id.case.as_ref().map_or(0, String::len);
            let cost = size + result.message.len().min(MESSAGE_LIMIT);
            if truncated || cases.len() >= CASE_LIMIT || cost > remaining {
                truncated = true;
                continue;
            }
            remaining -= cost;
            cases.push(TestResult {
                id: id.clone(),
                status: result.status,
                duration_ms: result.duration_ms,
                message: excerpt(&result.message, MESSAGE_LIMIT),
                location: None,
            });
        }
        if counts == [0; 3] && !report.cancelled && errors.is_empty() {
            return;
        }
        self.sequence += 1;
        self.runs.push_front(Arc::new(Run {
            serial: self.sequence,
            time: chrono::Local::now().format("%m-%d %H:%M:%S").to_string(),
            cancelled: report.cancelled,
            errors,
            truncated,
            counts,
            cases,
        }));
        self.runs.truncate(RUN_LIMIT);
        self.close();
    }

    pub(crate) fn is_open(&self) -> bool {
        self.active.is_some()
    }
    pub(crate) fn review(&self) -> Option<Review> {
        self.active
    }
    pub(crate) fn close(&mut self) {
        self.active = None;
    }
    pub(crate) fn toggle(&mut self) {
        self.active = (!self.is_open() && !self.runs.is_empty()).then(Review::default);
    }

    pub(crate) fn compare(&mut self) {
        if let Some(active) = self.active.as_mut()
            && self.runs.len() > 1
        {
            active.baseline = if active.baseline.is_some() {
                None
            } else if active.current + 1 < self.runs.len() {
                Some(active.current + 1)
            } else {
                Some(active.current - 1)
            };
            active.changes = false;
            active.reset();
        }
    }

    pub(crate) fn choose(&mut self, side: Side) {
        if let Some(active) = self.active.as_mut() {
            active.chooser = (active.chooser != Some(side)).then_some(side);
        }
    }

    pub(crate) fn select(&mut self, index: usize) {
        if let Some(active) = self.active.as_mut()
            && index < self.runs.len()
        {
            match active.chooser {
                Some(Side::Baseline) => {
                    let Some(previous) = active.baseline else {
                        return;
                    };
                    if index == active.current {
                        active.current = previous;
                    }
                    active.baseline = Some(index);
                }
                Some(Side::Current) => {
                    if active.baseline == Some(index) {
                        active.baseline = Some(active.current);
                    }
                    active.current = index;
                }
                _ => return,
            }
            active.reset();
        }
    }

    pub(crate) fn filter(&mut self) {
        if let Some(active) = self.active.as_mut()
            && active.baseline.is_some()
        {
            active.changes = !active.changes;
            active.reset();
        }
    }

    pub(crate) fn page(&mut self, index: usize) {
        if let Some(active) = self.active.as_mut() {
            active.page = index;
            active.selected = None;
        }
    }

    pub(crate) fn inspect(&mut self, index: usize) {
        if let Some(active) = self.active.as_mut() {
            active.selected = (active.selected != Some(index)).then_some(index);
        }
    }
}

impl Review {
    fn reset(&mut self) {
        self.page = 0;
        self.selected = None;
        self.chooser = None;
    }

    pub(crate) fn rows(self, history: &History) -> Vec<Pair<'_>> {
        let mut groups = BTreeMap::new();
        for (baseline, run) in [(false, Some(self.current)), (true, self.baseline)] {
            let Some(run) = run.and_then(|i| history.runs.get(i)) else {
                continue;
            };
            // Preserve repeated stress-test attempts in their reported order.
            let mut attempts = BTreeMap::<&TestId, usize>::new();
            for result in &run.cases {
                let count = attempts.entry(&result.id).or_default();
                *count += 1;
                let row = groups.entry((&result.id, *count)).or_insert(Pair {
                    id: &result.id,
                    ordinal: *count,
                    before: None,
                    after: None,
                });
                if baseline {
                    row.before = Some(result);
                } else {
                    row.after = Some(result);
                }
            }
        }
        let baseline_truncated = self.baseline.is_some_and(|i| history.runs[i].truncated);
        let current_truncated = history.runs[self.current].truncated;
        groups
            .into_values()
            .filter(|row| {
                !self.changes
                    || ((row.before.is_some() || !baseline_truncated)
                        && (row.after.is_some() || !current_truncated)
                        && row.before.map(|r| r.status) != row.after.map(|r| r.status))
            })
            .collect()
    }
}

// Native Hypium says "expect <actual> equals <expected>". JUnit and many
// user assertions put the expected operand first. Preserve the original
// message in either case, and leave unknown assertions alone.
pub(crate) fn assertion(result: &TestResult) -> Option<(&str, &str)> {
    if result.status != TestStatus::Failed || result.message.len() > 128 * 1024 {
        return None;
    }
    static EXPECTED: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
        r"(?is)\bexpected(?:\s*[:=]\s*|\s+)(.+?)(?:\s*,\s*|\s+)(?:but\s+)?(?:was|got|actual(?:value)?)(?:\s*[:=]\s*|\s+)(.+)"
    ).unwrap()
    });
    static HYPIUM: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)\bexpect\s+(.+?)\s+equals\s+(.+)").unwrap());
    static SIMPLE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)\bexpect\s+(.+?)\s*,\s*actualValue\s+is\s+(.+)").unwrap()
    });
    let mut msg = result.message.as_str();
    for (at, _) in msg.match_indices('\n') {
        let line = msg[at + 1..].trim_start_matches([' ', '\t']);
        if line.starts_with("at ") || line.starts_with("at\t") {
            msg = &msg[..at];
            break;
        }
    }
    let (captures, reverse) = if let Some(values) = EXPECTED.captures(msg) {
        (values, false)
    } else if let Some(values) = SIMPLE.captures(msg) {
        (values, false)
    } else {
        (HYPIUM.captures(msg)?, true)
    };
    let first = captures.get(1)?.as_str().trim();
    let second = captures
        .get(2)?
        .as_str()
        .trim()
        .trim_end_matches("strict mode inspect type")
        .trim_end();
    if first.is_empty() || second.is_empty() {
        return None;
    }
    Some(if reverse {
        (second, first)
    } else {
        (first, second)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use open_deveco_core::TestKind;

    fn item(status: TestStatus, message: &str) -> TestResult {
        TestResult {
            id: TestId {
                kind: TestKind::LocalTest,
                module: "entry".into(),
                suite: "math".into(),
                case: Some("sum(1,2)".into()),
                ..Default::default()
            },
            status,
            duration_ms: Some(8),
            message: message.into(),
            location: None,
        }
    }

    fn report(results: Vec<TestResult>) -> TestRunReport {
        TestRunReport {
            results,
            ..Default::default()
        }
    }

    #[test]
    fn parses_hypium_actual_first_junit_and_multiline_errors_without_stack_frames() {
        for (line, expected, actual) in [
            ("expect 😕 equals 🙂", "🙂", "😕"),
            (
                "assertEqual failed: expect 3[Number] equals 3[String]strict mode inspect type",
                "3[String]",
                "3[Number]",
            ),
            ("expect true, actualValue is false", "true", "false"),
            ("expected 4, got 5", "4", "5"),
            ("ComparisonFailure: expected:<a> but was:<b>", "<a>", "<b>"),
            (
                "Expected: one, two\nActual: two, one\n    at method(src.ets:10:3)",
                "one, two",
                "two, one",
            ),
            (
                "Expected:\nhello\nworld\nActual:\n你好\n世界",
                "hello\nworld",
                "你好\n世界",
            ),
        ] {
            let result = item(TestStatus::Failed, line);
            assert_eq!(assertion(&result), Some((expected, actual)), "{line}");
            assert!(assertion(&item(TestStatus::Passed, line)).is_none());
        }
        assert!(assertion(&item(TestStatus::Failed, "Unexpected disconnect")).is_none());
    }

    #[test]
    fn snapshots_keep_exact_source_set_and_attempts_without_merging_filtered_runs() {
        let mut h = History::default();
        let mut instrument = item(TestStatus::Failed, "device");
        instrument.id.kind = TestKind::OhosInstrumentTest;
        h.push(&report(vec![
            instrument,
            item(TestStatus::Passed, "one"),
            item(TestStatus::Failed, "two"),
        ]));
        h.push(&report(vec![
            item(TestStatus::Passed, "new"),
            item(TestStatus::Passed, "retry"),
            item(TestStatus::Running, "partial"),
        ]));
        h.toggle();
        h.compare();
        let rows = h.review().unwrap().rows(&h);
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0].before.unwrap().message, "one");
        assert_eq!(rows[1].after.unwrap().message, "retry");
        assert!(rows[2].after.is_none());
        h.filter();
        let changed = h.review().unwrap().rows(&h);
        assert_eq!(changed.len(), 2);
        assert_eq!(changed[0].ordinal, 2);
        h.choose(Side::Current);
        h.select(1);
        let r = h.review().unwrap();
        assert_eq!(r.baseline, Some(0));
        assert_eq!(r.current, 1);
        assert!(r.rows(&h)[1].before.is_none());
        h.close();
        assert!(!h.is_open());
    }

    #[test]
    fn recording_is_bounded_and_never_keeps_coverage_console_or_live_selection() {
        let mut h = History::default();
        h.push(&TestRunReport::default());
        h.toggle();
        assert!(!h.is_open());
        for _ in 0..=RUN_LIMIT {
            h.push(&report(vec![item(TestStatus::Passed, "ok")]));
        }
        h.toggle();
        h.push(&TestRunReport {
            cancelled: true,
            errors: vec!["中".repeat(MESSAGE_LIMIT)],
            results: vec![item(TestStatus::Skipped, ""); CASE_LIMIT + 1],
            ..Default::default()
        });
        assert!(!h.is_open());
        assert_eq!(h.runs.len(), RUN_LIMIT);
        let latest = &h.runs[0];
        assert_eq!(latest.cases.len(), CASE_LIMIT);
        assert!(latest.truncated && latest.cancelled && latest.errors.ends_with('…'));
        assert_eq!(latest.counts, [0, 0, CASE_LIMIT + 1]);
        assert!(latest.errors.len() <= MESSAGE_LIMIT);
    }
}
