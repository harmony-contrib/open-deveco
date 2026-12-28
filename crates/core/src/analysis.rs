//! Read-only build and archive data shared with the workbench.
use crate::CertificateInfo;
use std::path::PathBuf;

/// Hvigor task outcome as reported by the profile or log stream.
#[derive(
    Debug,
    Clone,
    Copy,
    Default,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    serde::Serialize,
    serde::Deserialize,
)]
pub enum BuildTaskStatus {
    #[default]
    Executed,
    UpToDate,
    FromCache,
    Failed,
    Skipped,
}

impl BuildTaskStatus {
    pub fn is_cached(self) -> bool {
        matches!(self, Self::UpToDate | Self::FromCache)
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct BuildTaskTiming {
    pub module: String,
    pub task: String,
    pub category: String,
    pub elapsed_ms: u64,
    pub cached: bool,
    /// Absent for output which only reports a duration.
    pub start_ms: Option<u64>,
    pub thread: String,
    /// Worker spans are visible on the timeline but excluded from task totals.
    pub nested: bool,
    /// UP-TO-DATE / FROM-CACHE / EXECUTED / FAILED from the build profile.
    pub state: BuildTaskStatus,
    /// Plugin or owning task family shown in the Plugins view.
    pub plugin: String,
    /// Upstream task keys (`module:task` or `task`) reported by the profile.
    pub dependencies: Vec<String>,
    /// Why Hvigor executed the task instead of reusing cached outputs.
    pub cache_miss_reason: String,
    /// The profile marks this task as always executing on every build.
    pub always_run: bool,
    /// Indices into the owning report's `logs` slice attributed by the parser.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub log_indices: Vec<usize>,
}

impl BuildTaskTiming {
    /// Stable identity used by dependencies, insights and comparisons.
    pub fn key(&self) -> String {
        if self.module.is_empty() {
            self.task.clone()
        } else {
            format!("{}:{}", self.module, self.task)
        }
    }

    pub fn effective_status(&self) -> BuildTaskStatus {
        if self.state == BuildTaskStatus::Executed && self.cached {
            BuildTaskStatus::FromCache
        } else {
            self.state
        }
    }

    fn matches_dependency(&self, dependency: &str) -> bool {
        let dependency = dependency.trim().trim_start_matches(':');
        let (module, task) = dependency
            .split_once(':')
            .map_or(("", dependency), |(m, t)| (m, t.trim_start_matches(':')));
        if self.task != task {
            return false;
        }
        module.is_empty() || self.module == module
    }

    pub fn plugin_name(&self) -> &str {
        if !self.plugin.is_empty() {
            &self.plugin
        } else if !self.category.is_empty() {
            &self.category
        } else {
            ""
        }
    }

    /// Whether `line` explicitly mentions `:<module>:<task>` or `<module>:<task>`
    /// at task identifier boundaries (ignoring ANSI escape sequences).
    pub fn matches_qualified_log(&self, line: &str) -> bool {
        if self.module.is_empty() || self.task.is_empty() {
            return false;
        }
        let clean = strip_ansi(line);
        let needle = format!("{}:{}", self.module, self.task);
        let bytes = clean.as_bytes();
        let mut offset = 0;
        while let Some(rel) = clean[offset..].find(&needle) {
            let start = offset + rel;
            let end = start + needle.len();
            let left_ok = if start == 0 {
                true
            } else if bytes[start - 1] == b':' {
                start == 1 || !is_task_ident_byte(bytes[start - 2])
            } else {
                !is_task_ident_byte(bytes[start - 1]) && !matches!(bytes[start - 1], b'/' | b'\\')
            };
            let right_ok = end == bytes.len()
                || (!is_task_ident_byte(bytes[end]) && !matches!(bytes[end], b'/' | b'\\'));
            if left_ok && right_ok {
                return true;
            }
            offset = start + clean[start..].chars().next().map_or(1, char::len_utf8);
        }
        false
    }
}

fn strip_ansi(s: &str) -> std::borrow::Cow<'_, str> {
    if !s.contains('\x1b') {
        return std::borrow::Cow::Borrowed(s);
    }
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\x1b' && chars.peek() == Some(&'[') {
            chars.next();
            for next in chars.by_ref() {
                if next.is_ascii_alphabetic() {
                    break;
                }
            }
        } else {
            out.push(c);
        }
    }
    std::borrow::Cow::Owned(out)
}

fn is_task_ident_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'@')
}

fn contains_bounded_token(haystack: &str, token: &str, reject_slash: bool) -> bool {
    if token.is_empty() {
        return false;
    }
    let bytes = haystack.as_bytes();
    let mut offset = 0;
    while let Some(rel) = haystack[offset..].find(token) {
        let start = offset + rel;
        let end = start + token.len();
        let left_ok = start == 0 || {
            let b = bytes[start - 1];
            !is_task_ident_byte(b) && (!reject_slash || !matches!(b, b'/' | b'\\'))
        };
        let right_ok = end == bytes.len() || {
            let b = bytes[end];
            !is_task_ident_byte(b) && (!reject_slash || !matches!(b, b'/' | b'\\'))
        };
        if left_ok && right_ok {
            return true;
        }
        offset = start + haystack[start..].chars().next().map_or(1, char::len_utf8);
    }
    false
}

enum ArkdownStageLine<'a> {
    Start(&'a str),
    Done(&'a str),
}

fn is_step_ratio(step: &str) -> bool {
    let Some((a, b)) = step.split_once('/') else {
        return false;
    };
    !a.is_empty()
        && !b.is_empty()
        && a.bytes().all(|c| c.is_ascii_digit())
        && b.bytes().all(|c| c.is_ascii_digit())
}

fn parse_arkdown_stage_line(clean: &str) -> Option<ArkdownStageLine<'_>> {
    let trimmed = clean.trim();
    if let Some(rest) = trimmed.strip_prefix('✓') {
        let rest = rest.trim_start().strip_prefix('[')?;
        let (step, after_step) = rest.split_once(']')?;
        if !is_step_ratio(step) {
            return None;
        }
        let body = after_step.trim_start();
        let (task, dur) = body.rsplit_once(" (")?;
        let dur = dur.strip_suffix(')')?;
        if !(dur.ends_with("ms") || dur.ends_with('s')) || task.trim().is_empty() {
            return None;
        }
        return Some(ArkdownStageLine::Done(task.trim()));
    }
    let rest = trimmed.strip_prefix('[')?;
    let (step, after_step) = rest.split_once(']')?;
    if !is_step_ratio(step) {
        return None;
    }
    let body = after_step.trim();
    let task = body
        .strip_suffix("...")
        .or_else(|| body.strip_suffix('…'))
        .unwrap_or(body)
        .trim();
    if task.is_empty() {
        return None;
    }
    Some(ArkdownStageLine::Start(task))
}

fn line_mentions_module(clean: &str, module: &str) -> bool {
    if module.is_empty() {
        return false;
    }
    if clean.contains(&format!("[{module}]"))
        || contains_bounded_token(clean, &format!("--module {module}"), false)
        || contains_bounded_token(clean, &format!("module={module}"), false)
    {
        return true;
    }
    let needle = format!("{module}:");
    let bytes = clean.as_bytes();
    let mut offset = 0;
    while let Some(rel) = clean[offset..].find(&needle) {
        let start = offset + rel;
        let end = start + needle.len();
        let left_ok = if start == 0 {
            true
        } else if bytes[start - 1] == b':' {
            start == 1 || !is_task_ident_byte(bytes[start - 2])
        } else {
            !is_task_ident_byte(bytes[start - 1]) && !matches!(bytes[start - 1], b'/' | b'\\')
        };
        let right_ok = bytes.get(end).copied().is_some_and(is_task_ident_byte);
        if left_ok && right_ok {
            return true;
        }
        offset = start + clean[start..].chars().next().map_or(1, char::len_utf8);
    }
    false
}

fn bare_task_matches(clean: &str, target: &BuildTaskTiming) -> bool {
    let bytes = clean.as_bytes();
    let token = target.task.as_str();
    let mut offset = 0;
    while let Some(rel) = clean[offset..].find(token) {
        let start = offset + rel;
        let end = start + token.len();
        let left_ok = start == 0
            || (!is_task_ident_byte(bytes[start - 1]) && !matches!(bytes[start - 1], b'/' | b'\\'));
        let right_ok = end == bytes.len()
            || (!is_task_ident_byte(bytes[end]) && !matches!(bytes[end], b'/' | b'\\'));
        if left_ok && right_ok {
            // Avoid matching `<other_module>:<task>` when `target.task` is bare.
            let prefixed_by_other_module = start >= 2
                && bytes[start - 1] == b':'
                && is_task_ident_byte(bytes[start - 2])
                && (target.module.is_empty()
                    || !clean[..start - 1].ends_with(&target.module)
                    || bytes[..start - 1 - target.module.len()]
                        .last()
                        .copied()
                        .is_some_and(is_task_ident_byte));
            if !prefixed_by_other_module {
                return true;
            }
        }
        offset = start + clean[start..].chars().next().map_or(1, char::len_utf8);
    }
    false
}

fn line_looks_like_other_task_header(clean: &str, current_task: &str) -> bool {
    let upper = clean.trim_start().to_ascii_uppercase();
    for prefix in [
        "FINISHED :",
        "UP-TO-DATE :",
        "FROM-CACHE :",
        "CACHED :",
        "EXECUTED :",
        "FAILED :",
        "SKIPPED :",
    ] {
        if let Some(idx) = upper.find(prefix) {
            let rest = &clean.trim_start()[idx + prefix.len()..];
            if !contains_bounded_token(rest, current_task, true) {
                return true;
            }
        }
    }
    false
}

/// Share of build time attributed to a plugin, task category or task family.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct BuildPluginShare {
    pub name: String,
    pub elapsed_ms: u64,
    pub tasks: u32,
    pub share: f32,
}

#[derive(
    Debug,
    Clone,
    Copy,
    Default,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    serde::Serialize,
    serde::Deserialize,
)]
pub enum BuildInsightKind {
    FailedTask,
    CacheMiss,
    AlwaysRun,
    DaemonMemory,
    SlowTask,
    PluginShare,
    CacheHit,
    #[default]
    Other,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct BuildInsight {
    pub kind: BuildInsightKind,
    /// Task key for task-specific insights; empty for build-wide insights.
    pub task: String,
    pub module: String,
    /// Plugin/category for plugin share insights or the task's plugin.
    pub plugin: String,
    /// Task duration, or daemon memory usage in MiB for memory insights.
    pub elapsed_ms: u64,
    /// Total build task time used as the insight baseline.
    pub total_ms: u64,
    /// Estimated time that could be saved by fixing this issue.
    pub saved_ms: u64,
    /// Number of tasks covered by the insight.
    pub count: u32,
    /// Profile-reported cache miss reason, if any.
    pub reason: String,
    /// Daemon memory usage in MiB.
    pub memory_mb: Option<u64>,
    pub memory_limit_mb: Option<u64>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct BuildTaskDelta {
    pub task: String,
    pub module: String,
    pub old_ms: Option<u64>,
    pub new_ms: Option<u64>,
    pub delta_ms: i64,
    pub old_status: BuildTaskStatus,
    pub new_status: BuildTaskStatus,
}

impl BuildTaskDelta {
    pub fn key(&self) -> String {
        if self.module.is_empty() {
            self.task.clone()
        } else {
            format!("{}:{}", self.module, self.task)
        }
    }

    pub fn percent_change(&self) -> Option<f64> {
        let old = self.old_ms?;
        (old > 0).then(|| self.delta_ms as f64 * 100.0 / old as f64)
    }
}

/// Difference between two analyzed builds, largest absolute change first.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct BuildComparison {
    pub old_name: String,
    pub new_name: String,
    pub old_elapsed_ms: u64,
    pub new_elapsed_ms: u64,
    pub tasks: Vec<BuildTaskDelta>,
}

impl BuildComparison {
    pub fn between(old: &BuildAnalysis, new: &BuildAnalysis) -> Self {
        fn insert<'a>(
            map: &mut std::collections::BTreeMap<String, &'a BuildTaskTiming>,
            task: &'a BuildTaskTiming,
        ) {
            map.entry(task.key()).or_insert(task);
        }
        let mut old_tasks = std::collections::BTreeMap::new();
        let mut new_tasks = std::collections::BTreeMap::new();
        for task in old.tasks.iter().filter(|t| !t.nested) {
            insert(&mut old_tasks, task);
        }
        if old_tasks.is_empty() {
            for task in &old.tasks {
                insert(&mut old_tasks, task);
            }
        }
        for task in new.tasks.iter().filter(|t| !t.nested) {
            insert(&mut new_tasks, task);
        }
        if new_tasks.is_empty() {
            for task in &new.tasks {
                insert(&mut new_tasks, task);
            }
        }
        let mut keys = old_tasks
            .keys()
            .chain(new_tasks.keys())
            .cloned()
            .collect::<Vec<_>>();
        keys.sort();
        keys.dedup();
        let mut tasks = keys
            .into_iter()
            .map(|key| {
                let old = old_tasks.get(&key).copied();
                let new = new_tasks.get(&key).copied();
                let sample = new.or(old).cloned().unwrap_or_default();
                BuildTaskDelta {
                    task: sample.task,
                    module: sample.module,
                    old_ms: old.map(|t| t.elapsed_ms),
                    new_ms: new.map(|t| t.elapsed_ms),
                    delta_ms: new.map_or(0, |t| t.elapsed_ms as i64)
                        - old.map_or(0, |t| t.elapsed_ms as i64),
                    old_status: old
                        .map_or(BuildTaskStatus::Skipped, |task| task.effective_status()),
                    new_status: new
                        .map_or(BuildTaskStatus::Skipped, |task| task.effective_status()),
                }
            })
            .collect::<Vec<_>>();
        tasks.sort_by(|a, b| {
            b.delta_ms
                .abs()
                .cmp(&a.delta_ms.abs())
                .then_with(|| a.key().cmp(&b.key()))
        });
        Self {
            old_name: old.name.clone(),
            new_name: new.name.clone(),
            old_elapsed_ms: old.elapsed_ms,
            new_elapsed_ms: new.elapsed_ms,
            tasks,
        }
    }

    pub fn elapsed_delta_ms(&self) -> i64 {
        self.new_elapsed_ms as i64 - self.old_elapsed_ms as i64
    }
}

/// Fractional time window over a Gantt chart timeline. Kept in core so
/// drag-zoom, pan and box-select navigation share one clamped implementation.
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct GanttWindow {
    pub start: f32,
    pub end: f32,
}

impl Default for GanttWindow {
    fn default() -> Self {
        Self {
            start: 0.0,
            end: 1.0,
        }
    }
}

impl GanttWindow {
    pub const MIN_SPAN: f32 = 0.02;

    pub fn new(start: f32, end: f32) -> Self {
        let start = if start.is_finite() {
            start.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let end = if end.is_finite() {
            end.clamp(0.0, 1.0)
        } else {
            1.0
        };
        if end - start < Self::MIN_SPAN {
            let center = (start + end) / 2.0;
            let start = (center - Self::MIN_SPAN / 2.0).clamp(0.0, 1.0 - Self::MIN_SPAN);
            return Self {
                start,
                end: start + Self::MIN_SPAN,
            };
        }
        Self { start, end }
    }

    pub fn span(self) -> f32 {
        (self.end - self.start).max(Self::MIN_SPAN)
    }

    /// `factor < 1` zooms in, `factor > 1` zooms out; `anchor` is the fraction
    /// of the visible window kept fixed (for wheel zoom it is the cursor).
    pub fn zoomed(self, factor: f32, anchor: f32) -> Self {
        let anchor = anchor.clamp(0.0, 1.0);
        let anchor_time = self.start + self.span() * anchor;
        let span = (self.span() * factor).clamp(Self::MIN_SPAN, 1.0);
        let start = anchor_time - span * anchor;
        let start = start.clamp(0.0, 1.0 - span);
        Self {
            start,
            end: start + span,
        }
    }

    /// Pan by `delta` of the full timeline, keeping the visible span.
    pub fn panned(self, delta: f32) -> Self {
        let span = self.span().min(1.0);
        let start = (self.start + delta).clamp(0.0, 1.0 - span);
        Self {
            start,
            end: start + span,
        }
    }

    /// Box-select a range expressed in full-timeline fractions.
    pub fn selected(self, a: f32, b: f32) -> Self {
        let (a, b) = if a <= b { (a, b) } else { (b, a) };
        Self::new(a, b)
    }

    pub fn is_full(self) -> bool {
        self.start <= 0.0001 && self.end >= 0.9999
    }

    /// Map a full-timeline fraction to the fraction inside this window.
    pub fn project(self, fraction: f32) -> f32 {
        (fraction - self.start) / self.span()
    }

    pub fn visible_ms(self, total_ms: u64) -> (u64, u64) {
        let total = total_ms.max(1) as f32;
        let start = (self.start * total).round() as u64;
        let end = (self.end * total).round().max(start as f32) as u64;
        (start.min(total_ms), end.min(total_ms.max(1)))
    }

    /// Whether a task span overlaps the visible time window.
    pub fn overlaps(self, start_ms: u64, elapsed_ms: u64, total_ms: u64) -> bool {
        if self.is_full() || total_ms == 0 {
            return true;
        }
        let total = total_ms as f32;
        let a = start_ms as f32 / total;
        let b = (start_ms.saturating_add(elapsed_ms.max(1))) as f32 / total;
        b > self.start && a < self.end
    }
}

/// Overall build result recorded when explicit outcome evidence is present.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum BuildOutcome {
    Succeeded,
    Failed,
    #[default]
    Unknown,
}

impl BuildOutcome {
    /// Converts a known boolean build status into an explicit [`BuildOutcome`].
    pub fn from_success(success: bool) -> Self {
        if success {
            Self::Succeeded
        } else {
            Self::Failed
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BuildAnalysis {
    pub name: String,
    pub finished: String,
    pub command: String,
    pub versions: Vec<(String, String)>,
    pub outcome: BuildOutcome,
    pub elapsed_ms: u64,
    pub tasks: Vec<BuildTaskTiming>,
    pub logs: Vec<(String, String)>,
    pub artifact: Option<PathBuf>,
    /// Hvigor daemon memory usage and ceiling parsed from the build profile.
    pub daemon_memory_mb: Option<u64>,
    pub daemon_memory_limit_mb: Option<u64>,
}

impl BuildAnalysis {
    fn included_tasks(&self) -> Vec<usize> {
        let main = self
            .tasks
            .iter()
            .enumerate()
            .filter(|(_, t)| !t.nested)
            .map(|(i, _)| i)
            .collect::<Vec<_>>();
        if main.is_empty() {
            (0..self.tasks.len()).collect()
        } else {
            main
        }
    }

    fn resolve_edge(&self, source: usize, dependency: &str, allowed: &[usize]) -> Option<usize> {
        let exact = dependency.trim().trim_start_matches(':');
        if let Some(&index) = allowed.iter().find(|&&i| {
            let key = self.tasks[i].key();
            key == exact
                || key.trim_start_matches(':') == exact
                || format!(":{}", key) == dependency.trim()
        }) {
            return Some(index);
        }
        let task_index = self.tasks[source].module.is_empty();
        let matches = allowed
            .iter()
            .copied()
            .filter(|&i| i != source && self.tasks[i].matches_dependency(dependency))
            .collect::<Vec<_>>();
        match matches.as_slice() {
            [single] => Some(*single),
            _ if task_index => matches.first().copied(),
            _ => matches
                .into_iter()
                .find(|&i| self.tasks[i].module == self.tasks[source].module),
        }
    }

    /// Upstream dependency indices for every task (empty when not reported).
    pub fn dependency_edges(&self) -> Vec<Vec<usize>> {
        let allowed = self.included_tasks();
        let mut edges = vec![Vec::new(); self.tasks.len()];
        for &i in &allowed {
            for dep in &self.tasks[i].dependencies {
                if let Some(source) = self.resolve_edge(i, dep, &allowed)
                    && !edges[i].contains(&source)
                {
                    edges[i].push(source);
                }
            }
        }
        edges
    }

    /// Upstream tasks and downstream dependents for one task index.
    pub fn task_links(&self, index: usize) -> (Vec<usize>, Vec<usize>) {
        let edges = self.dependency_edges();
        let upstream = edges.get(index).cloned().unwrap_or_default();
        let downstream = (0..edges.len())
            .filter(|&i| edges[i].contains(&index))
            .collect();
        (upstream, downstream)
    }

    /// Longest weighted dependency chain from a root task to a leaf task.
    /// Ties resolve to the earlier task index and cycles cannot recurse forever.
    pub fn critical_path(&self) -> Vec<usize> {
        let allowed = self.included_tasks();
        if allowed.is_empty() {
            return Vec::new();
        }
        let edges = self.dependency_edges();
        let mut memo = vec![None::<u64>; self.tasks.len()];
        let mut next = vec![None::<usize>; self.tasks.len()];
        fn visit(
            task: usize,
            tasks: &[BuildTaskTiming],
            edges: &[Vec<usize>],
            visiting: &mut Vec<bool>,
            memo: &mut [Option<u64>],
            next: &mut [Option<usize>],
        ) -> u64 {
            if let Some(value) = memo[task] {
                return value;
            }
            if visiting[task] {
                return 0;
            }
            visiting[task] = true;
            let mut best_upstream: Option<(usize, u64)> = None;
            for &upstream in &edges[task] {
                let value = visit(upstream, tasks, edges, visiting, memo, next);
                if best_upstream.is_none_or(|(_, best)| value > best) {
                    best_upstream = Some((upstream, value));
                }
            }
            visiting[task] = false;
            let elapsed = tasks[task].elapsed_ms;
            let total = elapsed.saturating_add(best_upstream.map_or(0, |(_, v)| v));
            memo[task] = Some(total);
            next[task] = best_upstream.map(|(upstream, _)| upstream);
            total
        }
        let mut visiting = vec![false; self.tasks.len()];
        let mut best_end = allowed[0];
        let mut best_total = 0;
        for &index in &allowed {
            let total = visit(
                index,
                &self.tasks,
                &edges,
                &mut visiting,
                &mut memo,
                &mut next,
            );
            if total > best_total {
                best_total = total;
                best_end = index;
            }
        }
        let mut path = vec![best_end];
        let mut cursor = best_end;
        while let Some(previous) = next[cursor] {
            if path.contains(&previous) {
                break;
            }
            path.push(previous);
            cursor = previous;
        }
        path.reverse();
        path
    }

    fn share_breakdown<F: Fn(&BuildTaskTiming) -> String>(&self, name: F) -> Vec<BuildPluginShare> {
        let tasks = self.included_tasks();
        let total = tasks
            .iter()
            .map(|&i| self.tasks[i].elapsed_ms)
            .sum::<u64>()
            .max(1);
        let mut groups = std::collections::BTreeMap::<String, (u64, u32)>::new();
        for &i in &tasks {
            let task = &self.tasks[i];
            let key = name(task);
            let entry = groups.entry(key).or_default();
            entry.0 = entry.0.saturating_add(task.elapsed_ms);
            entry.1 += 1;
        }
        let mut result = groups
            .into_iter()
            .map(|(name, (elapsed_ms, count))| BuildPluginShare {
                name,
                elapsed_ms,
                tasks: count,
                share: elapsed_ms as f32 / total as f32,
            })
            .collect::<Vec<_>>();
        result.sort_by(|a, b| {
            b.elapsed_ms
                .cmp(&a.elapsed_ms)
                .then_with(|| a.name.cmp(&b.name))
        });
        result
    }

    pub fn plugin_breakdown(&self) -> Vec<BuildPluginShare> {
        self.share_breakdown(|task| task.plugin_name().to_owned())
    }

    pub fn category_breakdown(&self) -> Vec<BuildPluginShare> {
        self.share_breakdown(|task| {
            if !task.category.is_empty() {
                task.category.clone()
            } else {
                task.task.clone()
            }
        })
    }

    /// Optimization insights derived from task status, dependencies and
    /// profile metadata. Deterministic ordering keeps tests and UI stable.
    pub fn insights(&self) -> Vec<BuildInsight> {
        let tasks = self.included_tasks();
        let total_ms = tasks
            .iter()
            .map(|&i| self.tasks[i].elapsed_ms)
            .sum::<u64>()
            .max(1);
        let mut insights = Vec::new();
        let mut cache_hits = 0u32;
        let mut cache_saved = 0u64;
        let mut plugin_counts = std::collections::BTreeMap::<String, (u64, u32)>::new();
        for &i in &tasks {
            let task = &self.tasks[i];
            let status = task.effective_status();
            let key = task.key();
            let plugin = task.plugin_name();
            if !plugin.is_empty() {
                let entry = plugin_counts.entry(plugin.to_owned()).or_default();
                entry.0 = entry.0.saturating_add(task.elapsed_ms);
                entry.1 += 1;
            }
            match status {
                BuildTaskStatus::Failed => insights.push(BuildInsight {
                    kind: BuildInsightKind::FailedTask,
                    task: key,
                    module: task.module.clone(),
                    plugin: plugin.to_owned(),
                    elapsed_ms: task.elapsed_ms,
                    total_ms,
                    saved_ms: 0,
                    count: 1,
                    reason: task.cache_miss_reason.clone(),
                    memory_mb: None,
                    memory_limit_mb: None,
                }),
                BuildTaskStatus::UpToDate | BuildTaskStatus::FromCache => {
                    cache_hits += 1;
                    cache_saved = cache_saved.saturating_add(task.elapsed_ms);
                }
                BuildTaskStatus::Executed if task.elapsed_ms > 0 => {
                    let saved_ms = task.elapsed_ms;
                    insights.push(BuildInsight {
                        kind: BuildInsightKind::CacheMiss,
                        task: key.clone(),
                        module: task.module.clone(),
                        plugin: plugin.to_owned(),
                        elapsed_ms: task.elapsed_ms,
                        total_ms,
                        saved_ms,
                        count: 1,
                        reason: task.cache_miss_reason.clone(),
                        memory_mb: None,
                        memory_limit_mb: None,
                    });
                    if task.always_run {
                        insights.push(BuildInsight {
                            kind: BuildInsightKind::AlwaysRun,
                            task: key,
                            module: task.module.clone(),
                            plugin: plugin.to_owned(),
                            elapsed_ms: task.elapsed_ms,
                            total_ms,
                            saved_ms: task.elapsed_ms,
                            count: 1,
                            reason: task.cache_miss_reason.clone(),
                            memory_mb: None,
                            memory_limit_mb: None,
                        });
                    }
                }
                _ => {}
            }
        }
        if let Some((task, saved)) = tasks
            .iter()
            .map(|&i| &self.tasks[i])
            .filter(|task| task.effective_status() == BuildTaskStatus::Executed)
            .map(|task| (task, task.elapsed_ms))
            .max_by(|a, b| a.1.cmp(&b.1).then_with(|| a.0.key().cmp(&b.0.key())))
            && saved > 0
            && saved * 5 >= total_ms
        {
            insights.push(BuildInsight {
                kind: BuildInsightKind::SlowTask,
                task: task.key(),
                module: task.module.clone(),
                plugin: task.plugin_name().to_owned(),
                elapsed_ms: task.elapsed_ms,
                total_ms,
                saved_ms: 0,
                count: 1,
                reason: task.cache_miss_reason.clone(),
                memory_mb: None,
                memory_limit_mb: None,
            });
        }
        if cache_hits > 0 {
            insights.push(BuildInsight {
                kind: BuildInsightKind::CacheHit,
                task: String::new(),
                module: String::new(),
                plugin: String::new(),
                elapsed_ms: cache_saved,
                total_ms,
                saved_ms: cache_saved,
                count: cache_hits,
                reason: String::new(),
                memory_mb: None,
                memory_limit_mb: None,
            });
        }
        if let (Some(used), Some(limit)) = (self.daemon_memory_mb, self.daemon_memory_limit_mb)
            && limit > 0
            && used.saturating_mul(100) >= limit.saturating_mul(75)
        {
            insights.push(BuildInsight {
                kind: BuildInsightKind::DaemonMemory,
                task: String::new(),
                module: String::new(),
                plugin: String::new(),
                elapsed_ms: used,
                total_ms,
                saved_ms: 0,
                count: 1,
                reason: String::new(),
                memory_mb: Some(used),
                memory_limit_mb: Some(limit),
            });
        }
        for (plugin, (elapsed_ms, count)) in plugin_counts {
            let share = elapsed_ms as f32 / total_ms as f32;
            if share >= 0.30 && elapsed_ms > 0 {
                insights.push(BuildInsight {
                    kind: BuildInsightKind::PluginShare,
                    task: String::new(),
                    module: String::new(),
                    plugin,
                    elapsed_ms,
                    total_ms,
                    saved_ms: 0,
                    count,
                    reason: String::new(),
                    memory_mb: None,
                    memory_limit_mb: None,
                });
            }
        }
        insights.sort_by(|a, b| {
            b.saved_ms
                .cmp(&a.saved_ms)
                .then_with(|| b.elapsed_ms.cmp(&a.elapsed_ms))
                .then_with(|| a.kind.cmp(&b.kind))
                .then_with(|| a.task.cmp(&b.task))
                .then_with(|| a.plugin.cmp(&b.plugin))
        });
        insights
    }

    /// Resolve 0-based indices into `self.logs` belonging to `self.tasks[task_index]`.
    /// Uses parser-recorded `log_indices` when present on the report and falls back
    /// to module-aware matching for legacy or hand-built traces.
    pub fn task_log_indices(&self, task_index: usize) -> Vec<usize> {
        let Some(target) = self.tasks.get(task_index) else {
            return Vec::new();
        };
        if self.tasks.iter().any(|task| !task.log_indices.is_empty()) {
            let mut indices: Vec<usize> = target
                .log_indices
                .iter()
                .copied()
                .filter(|&idx| idx < self.logs.len())
                .collect();
            indices.sort_unstable();
            indices.dedup();
            return indices;
        }
        self.fallback_task_log_indices(target)
    }

    fn fallback_task_log_indices(&self, target: &BuildTaskTiming) -> Vec<usize> {
        if target.task.is_empty() {
            return Vec::new();
        }
        let mut known_modules = Vec::new();
        let mut duplicate_task_across_modules = false;
        for other in &self.tasks {
            if !other.module.is_empty()
                && other.module != target.module
                && !known_modules.contains(&other.module.as_str())
            {
                known_modules.push(other.module.as_str());
            }
            if !other.nested && other.task == target.task && other.module != target.module {
                duplicate_task_across_modules = true;
            }
        }
        let has_conflicting_module = |clean: &str| -> bool {
            known_modules
                .iter()
                .any(|other| line_mentions_module(clean, other))
        };
        let mut matched = Vec::new();
        let mut in_stage = false;
        for (idx, (_, raw_line)) in self.logs.iter().enumerate() {
            let clean = strip_ansi(raw_line);
            if !target.module.is_empty() && target.matches_qualified_log(&clean) {
                matched.push(idx);
                in_stage = false;
                continue;
            }
            if has_conflicting_module(&clean) {
                in_stage = false;
                continue;
            }
            let allow_bare = !duplicate_task_across_modules
                || (!target.module.is_empty() && line_mentions_module(&clean, &target.module));
            if let Some(stage) = parse_arkdown_stage_line(&clean) {
                let stage_matches = match stage {
                    ArkdownStageLine::Start(task) | ArkdownStageLine::Done(task) => {
                        task == target.task
                    }
                };
                if stage_matches && allow_bare {
                    matched.push(idx);
                    in_stage = matches!(stage, ArkdownStageLine::Start(_));
                } else {
                    in_stage = false;
                }
                continue;
            }
            if in_stage {
                if clean.trim_start().starts_with("✓ built in ")
                    || line_looks_like_other_task_header(&clean, &target.task)
                {
                    in_stage = false;
                } else {
                    matched.push(idx);
                    continue;
                }
            }
            if allow_bare && bare_task_matches(&clean, target) {
                matched.push(idx);
            }
        }
        matched
    }
}

/// Build Sync phase identity so the UI can localize the phase heading.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum BuildSyncPhaseKind {
    OhpmInstall,
    HvigorInit,
    HvigorCheck,
    ModuleSync,
    CmakeConfigure,
    #[default]
    Other,
}

#[derive(
    Debug,
    Clone,
    Copy,
    Default,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    serde::Serialize,
    serde::Deserialize,
)]
pub enum BuildSyncStatus {
    #[default]
    Success,
    Warning,
    Failed,
    Cancelled,
    Pending,
}

impl BuildSyncStatus {
    pub fn is_issue(self) -> bool {
        matches!(self, Self::Warning | Self::Failed | Self::Cancelled)
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum BuildSyncFailure {
    SdkMissing,
    ArkdownMissing,
    OhpmRsMissing,
    SigningMissing,
    DependenciesMissing,
    CmakeConfig,
    HvigorConfig,
    #[default]
    Other,
}

#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize,
)]
pub enum BuildSyncRepair {
    #[default]
    InstallSdk,
    InstallArkdown,
    InstallOhpmRs,
    ConfigureSigning,
    InstallDependencies,
    ConfigureCmake,
    OpenHvigorfile,
    OpenBuildProfile,
    OpenOhPackage,
    OpenModuleBuildProfile,
}

impl BuildSyncRepair {
    pub fn test_slug(self) -> &'static str {
        match self {
            Self::InstallSdk => "install-sdk",
            Self::InstallArkdown => "install-arkdown",
            Self::InstallOhpmRs => "install-ohpm-rs",
            Self::ConfigureSigning => "configure-signing",
            Self::InstallDependencies => "install-dependencies",
            Self::ConfigureCmake => "configure-cmake",
            Self::OpenHvigorfile => "open-hvigorfile",
            Self::OpenBuildProfile => "open-build-profile",
            Self::OpenOhPackage => "open-oh-package",
            Self::OpenModuleBuildProfile => "open-module-build-profile",
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct BuildSyncLocation {
    pub file: PathBuf,
    pub line: u32,
    pub column: u32,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct BuildSyncAction {
    pub kind: BuildSyncRepair,
    pub module: String,
    pub location: Option<BuildSyncLocation>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct BuildSyncPhase {
    pub id: String,
    pub kind: BuildSyncPhaseKind,
    pub module: String,
    pub status: BuildSyncStatus,
    pub elapsed_ms: u64,
    /// Raw error or warning line explaining the phase state.
    pub detail: String,
    pub failure: Option<BuildSyncFailure>,
    pub location: Option<BuildSyncLocation>,
    pub repairs: Vec<BuildSyncAction>,
    pub children: Vec<BuildSyncPhase>,
}

impl BuildSyncPhase {
    pub fn has_issue(&self) -> bool {
        self.status.is_issue() || self.children.iter().any(Self::has_issue)
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct BuildSyncReport {
    pub phases: Vec<BuildSyncPhase>,
    /// Overall failure summary from the build backend.
    pub message: String,
}

impl BuildSyncReport {
    pub fn has_issue(&self) -> bool {
        self.phases.iter().any(BuildSyncPhase::has_issue)
    }

    /// Flattened phases with their nesting depth for tree and detail views.
    pub fn flattened(&self) -> Vec<(usize, &BuildSyncPhase)> {
        fn visit<'a>(
            phases: &'a [BuildSyncPhase],
            depth: usize,
            out: &mut Vec<(usize, &'a BuildSyncPhase)>,
        ) {
            for phase in phases {
                out.push((depth, phase));
                visit(&phase.children, depth + 1, out);
            }
        }
        let mut out = Vec::new();
        visit(&self.phases, 0, &mut out);
        out
    }

    pub fn modules(&self) -> Vec<String> {
        let mut modules = self
            .flattened()
            .into_iter()
            .map(|(_, phase)| phase.module.clone())
            .filter(|module| !module.is_empty())
            .collect::<Vec<_>>();
        modules.sort();
        modules.dedup();
        modules
    }

    pub fn repairs(&self) -> Vec<BuildSyncAction> {
        let mut repairs = Vec::new();
        for (_, phase) in self.flattened() {
            if phase.status.is_issue() {
                for action in &phase.repairs {
                    if !repairs.iter().any(|existing: &BuildSyncAction| {
                        existing.kind == action.kind
                            && existing.module == action.module
                            && existing.location == action.location
                    }) {
                        repairs.push(action.clone());
                    }
                }
            }
        }
        repairs
    }
}

mod base64_opt {
    use base64::Engine as _;
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(
        value: &Option<Vec<u8>>,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        match value {
            Some(bytes) => {
                serializer.serialize_some(&base64::engine::general_purpose::STANDARD.encode(bytes))
            }
            None => serializer.serialize_none(),
        }
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Option<Vec<u8>>, D::Error> {
        match Option::<String>::deserialize(deserializer)? {
            Some(text) => base64::engine::general_purpose::STANDARD
                .decode(text.as_bytes())
                .map(Some)
                .map_err(serde::de::Error::custom),
            None => Ok(None),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct PackageEntry {
    pub name: String,
    pub size: u64,
    /// Solid archives such as gzip-compressed HAR have no per-file packed size.
    pub compressed: Option<u64>,
    pub children: Vec<PackageEntry>,
    pub preview: Option<String>,
    /// Decoded pixels or SVG markup for an image leaf in the archive.
    pub image: Option<Box<PackageImage>>,
    /// Non-overlapping ranges of an ABC or resources.index leaf. These are
    /// parts of this file, not child entries in the enclosing archive.
    pub binary: Option<Box<PackageBinary>>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct PackageImage {
    pub width: u32,
    pub height: u32,
    /// Straight RGBA pixels for raster images, base64 encoded on the wire.
    #[serde(with = "base64_opt")]
    pub rgba: Option<Vec<u8>>,
    pub svg: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum PackageDiffKind {
    Added,
    Removed,
    Grown,
    Shrunk,
    Unchanged,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct PackageDiffEntry {
    /// Archive path, including a nested module package prefix in an APP.
    pub path: String,
    pub old_size: Option<u64>,
    pub new_size: Option<u64>,
    pub old_compressed: Option<u64>,
    pub new_compressed: Option<u64>,
}

impl PackageDiffEntry {
    pub fn delta(&self) -> i64 {
        self.new_size.unwrap_or(0) as i64 - self.old_size.unwrap_or(0) as i64
    }

    pub fn kind(&self) -> PackageDiffKind {
        match (self.old_size, self.new_size) {
            (None, Some(_)) => PackageDiffKind::Added,
            (Some(_), None) => PackageDiffKind::Removed,
            (Some(old), Some(new)) if new > old => PackageDiffKind::Grown,
            (Some(old), Some(new)) if new < old => PackageDiffKind::Shrunk,
            _ => PackageDiffKind::Unchanged,
        }
    }

    /// Percentage change against the old file size; new files have no baseline.
    pub fn percent_change(&self) -> Option<f64> {
        let old = self.old_size?;
        (old > 0).then(|| self.delta() as f64 * 100.0 / old as f64)
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct PackageComparison {
    pub old_name: String,
    pub new_name: String,
    pub old_archive_bytes: u64,
    pub new_archive_bytes: u64,
    pub entries: Vec<PackageDiffEntry>,
}

impl PackageComparison {
    /// Diff every leaf by archive path, sorted by size change from largest
    /// growth to largest reduction.
    pub fn between(old: &PackageAnalysisReport, new: &PackageAnalysisReport) -> Self {
        fn collect(
            entry: &PackageEntry,
            prefix: &str,
            out: &mut std::collections::BTreeMap<String, (u64, Option<u64>)>,
        ) {
            for child in &entry.children {
                let path = if prefix.is_empty() {
                    child.name.clone()
                } else {
                    format!("{prefix}/{}", child.name)
                };
                if child.children.is_empty() {
                    out.insert(path, (child.size, child.compressed));
                } else {
                    collect(child, &path, out);
                }
            }
        }
        let mut old_files = std::collections::BTreeMap::new();
        let mut new_files = std::collections::BTreeMap::new();
        collect(&old.root, "", &mut old_files);
        collect(&new.root, "", &mut new_files);
        let mut paths = old_files
            .keys()
            .chain(new_files.keys())
            .cloned()
            .collect::<Vec<_>>();
        paths.sort();
        paths.dedup();
        let mut entries = paths
            .into_iter()
            .map(|path| {
                let old = old_files.get(&path).copied();
                let new = new_files.get(&path).copied();
                PackageDiffEntry {
                    path,
                    old_size: old.map(|(size, _)| size),
                    new_size: new.map(|(size, _)| size),
                    old_compressed: old.and_then(|(_, packed)| packed),
                    new_compressed: new.and_then(|(_, packed)| packed),
                }
            })
            .collect::<Vec<_>>();
        entries.sort_by(|a, b| b.delta().cmp(&a.delta()).then_with(|| a.path.cmp(&b.path)));
        Self {
            old_name: old.root.name.clone(),
            new_name: new.root.name.clone(),
            old_archive_bytes: old.archive_bytes,
            new_archive_bytes: new.archive_bytes,
            entries,
        }
    }

    /// The largest growing `.abc` or `.so`; falls back to any growing entry.
    pub fn largest_growth(&self) -> Option<&PackageDiffEntry> {
        fn pick(entries: &[PackageDiffEntry], code_only: bool) -> Option<&PackageDiffEntry> {
            let mut best: Option<&PackageDiffEntry> = None;
            for entry in entries {
                if entry.delta() <= 0 {
                    continue;
                }
                if code_only {
                    let path = entry.path.to_ascii_lowercase();
                    if !path.ends_with(".abc") && !path.ends_with(".so") {
                        continue;
                    }
                }
                if best.is_none_or(|current| {
                    entry.delta() > current.delta()
                        || (entry.delta() == current.delta() && entry.path < current.path)
                }) {
                    best = Some(entry);
                }
            }
            best
        }
        pick(&self.entries, true).or_else(|| pick(&self.entries, false))
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct PackageProfile {
    /// The embedded profile CMS signature verified.
    pub signed: bool,
    pub profile_type: String,
    pub distribution_type: String,
    pub bundle_name: String,
    pub developer_id: String,
    pub app_identifier: String,
    pub apl: String,
    pub app_feature: String,
    pub issuer: String,
    pub uuid: String,
    pub version_name: String,
    pub version_code: Option<u64>,
    pub not_before: Option<u64>,
    pub not_after: Option<u64>,
    pub certificate: Option<CertificateInfo>,
    pub allowed_acls: Vec<String>,
    pub restricted_permissions: Vec<String>,
    pub capabilities: Vec<String>,
    pub device_id_type: String,
    pub device_ids: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum PackageBinary {
    Layout {
        version: String,
        sections: Vec<PackageSection>,
    },
    UnsupportedOrMalformed,
    InspectionLimit,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct PackageSection {
    pub kind: PackageSectionKind,
    pub bytes: u64,
    pub records: Option<u64>,
}

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize,
)]
pub enum PackageSectionKind {
    Header,
    ClassIndex,
    LineNumberIndex,
    LiteralIndex,
    RegionHeaders,
    SymbolIndexes,
    Foreign,
    BytecodeAndData,
    Qualifiers,
    ResourceIds,
    ResourceOffsets,
    ResourceValues,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ModuleSummary {
    pub name: String,
    pub bundle: String,
    pub devices: Vec<String>,
    pub abilities: Vec<String>,
    pub permissions: Vec<String>,
    pub min_api: Option<u64>,
    pub patch_version: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum PackageSignature {
    Unsigned,
    Invalid(String),
    Verified {
        version: u32,
        algorithm: String,
        certificates: Vec<CertificateInfo>,
        profile: Option<Box<PackageProfile>>,
    },
}

#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct PackageAnalysisReport {
    pub archive_bytes: u64,
    pub root: PackageEntry,
    /// Uncompressed leaf bytes grouped across modules.
    pub categories: std::collections::BTreeMap<String, u64>,
    pub modules: Vec<ModuleSummary>,
    pub signatures: Vec<(String, PackageSignature)>,
    pub warnings: Vec<String>,
}

#[cfg(test)]
mod build_analysis_tests {
    use super::*;

    fn task(module: &str, task: &str, ms: u64) -> BuildTaskTiming {
        BuildTaskTiming {
            module: module.into(),
            task: task.into(),
            elapsed_ms: ms,
            ..Default::default()
        }
    }

    #[test]
    fn critical_path_follows_dependencies_and_ignores_worker_spans() {
        let mut analysis = BuildAnalysis {
            elapsed_ms: 200,
            tasks: vec![
                task("entry", "assembleHap", 10),
                task("entry", "CompileArkTS", 90),
                task("entry", "PackageHap", 20),
                task("lib", "CompileArkTS", 40),
                BuildTaskTiming {
                    module: "entry".into(),
                    task: "worker".into(),
                    elapsed_ms: 500,
                    nested: true,
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        analysis.tasks[1].dependencies = vec!["lib:CompileArkTS".into()];
        analysis.tasks[0].dependencies = vec!["entry:CompileArkTS".into()];
        analysis.tasks[2].dependencies = vec!["entry:CompileArkTS".into()];
        let path = analysis.critical_path();
        assert_eq!(path, vec![3, 1, 2]);
        let (upstream, downstream) = analysis.task_links(1);
        assert_eq!(upstream, vec![3]);
        assert_eq!(downstream, vec![0, 2]);
        assert_eq!(analysis.task_links(0).0, vec![1]);
    }

    #[test]
    fn insights_cover_cache_misses_always_run_memory_and_plugins() {
        let mut analysis = BuildAnalysis {
            elapsed_ms: 400,
            daemon_memory_mb: Some(1800),
            daemon_memory_limit_mb: Some(2048),
            tasks: vec![
                BuildTaskTiming {
                    module: "entry".into(),
                    task: "CompileArkTS".into(),
                    category: "ArkTS".into(),
                    plugin: "ArkTS".into(),
                    elapsed_ms: 300,
                    state: BuildTaskStatus::Executed,
                    cache_miss_reason: "source changed".into(),
                    always_run: true,
                    ..Default::default()
                },
                BuildTaskTiming {
                    module: "entry".into(),
                    task: "PreBuild".into(),
                    category: "Build".into(),
                    plugin: "Build".into(),
                    elapsed_ms: 50,
                    state: BuildTaskStatus::UpToDate,
                    cached: true,
                    ..Default::default()
                },
                BuildTaskTiming {
                    module: "entry".into(),
                    task: "PackageHap".into(),
                    category: "Build".into(),
                    plugin: "Build".into(),
                    elapsed_ms: 50,
                    state: BuildTaskStatus::FromCache,
                    cached: true,
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        let insights = analysis.insights();
        assert!(
            insights
                .iter()
                .any(|i| i.kind == BuildInsightKind::CacheMiss
                    && i.task == "entry:CompileArkTS"
                    && i.saved_ms == 300)
        );
        assert!(
            insights
                .iter()
                .any(|i| i.kind == BuildInsightKind::AlwaysRun)
        );
        assert!(
            insights
                .iter()
                .any(|i| i.kind == BuildInsightKind::SlowTask)
        );
        assert!(
            insights
                .iter()
                .any(|i| i.kind == BuildInsightKind::DaemonMemory && i.memory_mb == Some(1800))
        );
        assert!(
            insights
                .iter()
                .any(|i| i.kind == BuildInsightKind::PluginShare && i.plugin == "ArkTS")
        );
        assert!(
            insights
                .iter()
                .any(|i| i.kind == BuildInsightKind::CacheHit && i.count == 2)
        );
        let plugins = analysis.plugin_breakdown();
        assert_eq!(plugins[0].name, "ArkTS");
        assert_eq!(plugins[0].elapsed_ms, 300);
        // Categories remain available for the overview donut.
        analysis.tasks[0].category = "Compile".into();
        assert!(
            analysis
                .category_breakdown()
                .iter()
                .any(|c| c.name == "Compile")
        );
    }

    #[test]
    fn build_comparison_reports_added_removed_and_speedups() {
        let old = BuildAnalysis {
            name: "old".into(),
            elapsed_ms: 500,
            tasks: vec![
                task("entry", "CompileArkTS", 300),
                task("entry", "PackageHap", 100),
            ],
            ..Default::default()
        };
        let new = BuildAnalysis {
            name: "new".into(),
            elapsed_ms: 450,
            tasks: vec![
                task("entry", "CompileArkTS", 200),
                task("entry", "SignHap", 150),
            ],
            ..Default::default()
        };
        let diff = BuildComparison::between(&old, &new);
        assert_eq!(diff.elapsed_delta_ms(), -50);
        let compile = diff
            .tasks
            .iter()
            .find(|task| task.task == "CompileArkTS")
            .unwrap();
        assert_eq!(compile.key(), "entry:CompileArkTS");
        assert_eq!(compile.delta_ms, -100);
        assert_eq!(compile.percent_change(), Some(-100.0 / 3.0));
        let sign = diff.tasks.iter().find(|t| t.task == "SignHap").unwrap();
        assert_eq!(sign.old_ms, None);
        assert_eq!(sign.new_ms, Some(150));
        assert_eq!(sign.old_status, BuildTaskStatus::Skipped);
        let package = diff.tasks.iter().find(|t| t.task == "PackageHap").unwrap();
        assert_eq!(package.new_status, BuildTaskStatus::Skipped);
    }

    #[test]
    fn gantt_window_zoom_pan_and_selection_stay_clamped() {
        let full = GanttWindow::default();
        assert!(full.is_full());
        let zoomed = full.zoomed(0.5, 0.5);
        assert!((zoomed.start - 0.25).abs() < 1e-6);
        assert!((zoomed.end - 0.75).abs() < 1e-6);
        let anchored = full.zoomed(0.5, 0.0);
        assert!((anchored.start - 0.0).abs() < 1e-6);
        assert!((anchored.end - 0.5).abs() < 1e-6);
        let panned = anchored.panned(0.25);
        assert!((panned.start - 0.25).abs() < 1e-6);
        assert!((panned.end - 0.75).abs() < 1e-6);
        let clamped = panned.panned(5.0);
        assert!((clamped.end - 1.0).abs() < 1e-6);
        assert!((clamped.start - 0.5).abs() < 1e-6);
        let selected = full.selected(0.6, 0.2);
        assert!((selected.start - 0.2).abs() < 1e-6);
        assert!((selected.end - 0.6).abs() < 1e-6);
        let tiny = full.selected(0.5, 0.5);
        assert!((tiny.span() - GanttWindow::MIN_SPAN).abs() < 1e-6);
        let clamped_min = full.zoomed(0.0001, 0.5);
        assert!(clamped_min.span() >= GanttWindow::MIN_SPAN - 1e-6);
        assert_eq!(zoomed.visible_ms(1000), (250, 750));
        assert!(zoomed.overlaps(200, 100, 1000));
        assert!(!zoomed.overlaps(0, 100, 1000));
        assert!((zoomed.project(0.5) - 0.5).abs() < 1e-6);
    }

    #[test]
    fn sync_report_helpers_flatten_modules_and_deduplicate_repairs() {
        let location = BuildSyncLocation {
            file: PathBuf::from("/ws/build-profile.json5"),
            line: 4,
            column: 2,
        };
        let action = BuildSyncAction {
            kind: BuildSyncRepair::OpenBuildProfile,
            module: String::new(),
            location: Some(location.clone()),
        };
        let report = BuildSyncReport {
            message: "failed".into(),
            phases: vec![BuildSyncPhase {
                id: "root".into(),
                kind: BuildSyncPhaseKind::HvigorCheck,
                module: String::new(),
                status: BuildSyncStatus::Failed,
                detail: "signing".into(),
                failure: Some(BuildSyncFailure::SigningMissing),
                repairs: vec![action.clone()],
                children: vec![BuildSyncPhase {
                    id: "module-entry".into(),
                    kind: BuildSyncPhaseKind::ModuleSync,
                    module: "entry".into(),
                    status: BuildSyncStatus::Warning,
                    repairs: vec![action.clone()],
                    ..Default::default()
                }],
                ..Default::default()
            }],
        };
        assert!(report.has_issue());
        assert_eq!(report.modules(), vec!["entry".to_owned()]);
        assert_eq!(report.flattened().len(), 2);
        assert_eq!(report.flattened()[1].0, 1);
        assert_eq!(report.repairs().len(), 1);
    }

    #[test]
    fn task_timing_serialization_is_backward_compatible_with_log_indices() {
        let legacy_json = r#"{"module":"demo","task":"Bundling","category":"","elapsed_ms":1150,"cached":false,"start_ms":null,"thread":"","nested":false,"state":"Executed","plugin":"","dependencies":[],"cache_miss_reason":"","always_run":false}"#;
        let decoded: BuildTaskTiming = serde_json::from_str(legacy_json).unwrap();
        assert!(decoded.log_indices.is_empty());

        let encoded = serde_json::to_string(&decoded).unwrap();
        assert!(!encoded.contains("log_indices"));

        let mut with_logs = decoded;
        with_logs.log_indices = vec![2, 3];
        let encoded_with_logs = serde_json::to_string(&with_logs).unwrap();
        let roundtrip: BuildTaskTiming = serde_json::from_str(&encoded_with_logs).unwrap();
        assert_eq!(roundtrip.log_indices, vec![2, 3]);
    }

    #[test]
    fn task_log_indices_prefers_attributed_logs_and_isolates_modules_in_fallback() {
        let mut attributed = BuildAnalysis {
            tasks: vec![
                BuildTaskTiming {
                    module: "entry".into(),
                    task: "Bundling".into(),
                    log_indices: vec![1, 1, 99],
                    ..Default::default()
                },
                BuildTaskTiming {
                    module: "feature".into(),
                    task: "Bundling".into(),
                    log_indices: vec![3],
                    ..Default::default()
                },
                BuildTaskTiming {
                    module: "entry".into(),
                    task: "SignHap".into(),
                    ..Default::default()
                },
            ],
            logs: vec![
                ("info".into(), "[2/3] Bundling...".into()),
                ("info".into(), "✓ [2/3] Bundling (1.15s)".into()),
                ("info".into(), "✓ [1/2] Preparing project (100ms)".into()),
                ("info".into(), "✓ [2/2] Bundling (400ms)".into()),
            ],
            ..Default::default()
        };
        assert_eq!(attributed.task_log_indices(0), vec![1]);
        assert_eq!(attributed.task_log_indices(1), vec![3]);
        assert!(attributed.task_log_indices(2).is_empty());

        // Legacy report without parser-populated `log_indices`: single-module Arkdown works.
        for task in &mut attributed.tasks {
            task.log_indices.clear();
        }
        let arkdown_legacy = BuildAnalysis {
            tasks: vec![
                task("demo", "Preparing project", 370),
                task("demo", "Bundling", 1150),
            ],
            logs: vec![
                ("info".into(), "[1/3] Preparing project...".into()),
                ("info".into(), "✓ [1/3] Preparing project (370ms)".into()),
                ("info".into(), "[2/3] Bundling...".into()),
                ("warn".into(), "Bundled demo helper with deprecation".into()),
                ("info".into(), "✓ [2/3] Bundling (1.15s)".into()),
                ("info".into(), "✓ built in 1.52s".into()),
            ],
            ..Default::default()
        };
        assert_eq!(arkdown_legacy.task_log_indices(1), vec![2, 3, 4]);

        // Legacy multi-module report never leaks `feature` into `entry` for same-named tasks.
        let multi_module_legacy = BuildAnalysis {
            tasks: vec![
                task("entry", "default@CompileArkTS", 900),
                task("feature", "default@CompileArkTS", 300),
                task("entry", "Bundling", 800),
                task("feature", "Bundling", 400),
            ],
            logs: vec![
                (
                    "info".into(),
                    "> hvigor Finished :entry:default@CompileArkTS... after 900 ms".into(),
                ),
                (
                    "error".into(),
                    "> hvigor ERROR: :feature:default@CompileArkTS failed".into(),
                ),
                (
                    "info".into(),
                    "> hvigor Finished :entry:default@CompileArkTSWorker... after 50 ms".into(),
                ),
                ("info".into(), "✓ [2/3] Bundling (800ms)".into()),
                ("info".into(), "[feature] ✓ [2/3] Bundling (400ms)".into()),
            ],
            ..Default::default()
        };
        assert_eq!(multi_module_legacy.task_log_indices(0), vec![0]);
        assert_eq!(multi_module_legacy.task_log_indices(1), vec![1]);
        assert!(multi_module_legacy.task_log_indices(2).is_empty());
        assert_eq!(multi_module_legacy.task_log_indices(3), vec![4]);
    }
}
