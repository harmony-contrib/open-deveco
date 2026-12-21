//! Sequential row IDs survive filter and bookmark changes. Only the viewport
//! asks for formatted strings. Trimming a full buffer never shifts a vector.
use super::*;
use regex::{Regex, RegexBuilder};
use std::collections::{BTreeMap, VecDeque};

const MAX_BYTES: usize = 32 * 1024 * 1024;

#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub(crate) enum Process {
    #[default]
    All,
    Current(String),
    Package(String),
    Pid(u32, String),
}

#[derive(Clone)]
pub(crate) struct Filters {
    pub criteria: HiLogPreset,
    pub process: Process,
    pub marked: bool,
    expression: Option<Result<Regex, String>>,
    pub(super) parsed: query::ParsedQuery,
    pub(super) mine: String,
    highlight: Option<Regex>,
}

impl Default for Filters {
    fn default() -> Self {
        Self {
            criteria: HiLogPreset {
                query: String::new(),
                min_level: HiLogLevel::Debug,
                domain: String::new(),
                tag: String::new(),
                highlight: String::new(),
                regex: false,
            },
            process: Process::All,
            marked: false,
            expression: None,
            parsed: Default::default(),
            mine: String::new(),
            highlight: None,
        }
    }
}

impl Filters {
    pub(super) fn compile(&mut self) {
        let p = &self.criteria;
        self.parsed = if p.regex {
            Default::default()
        } else {
            query::parse_query(&p.query)
        };
        self.expression = (p.regex && !p.query.is_empty()).then(|| {
            RegexBuilder::new(&p.query)
                .size_limit(2 * 1024 * 1024)
                .build()
                .map_err(|e| e.to_string())
        });
        let term = if !p.highlight.trim().is_empty() {
            Some(p.highlight.trim())
        } else {
            self.parsed.terms.first().map(String::as_str)
        };
        self.highlight = term.and_then(|word| {
            RegexBuilder::new(&regex::escape(word))
                .case_insensitive(true)
                .size_limit(2 * 1024 * 1024)
                .build()
                .ok()
        });
    }
    pub(crate) fn invalid(&self) -> bool {
        self.expression.as_ref().is_some_and(Result::is_err)
            || (!self.criteria.highlight.trim().is_empty() && self.highlight.is_none())
    }
    fn accepts(&self, row: &Row) -> bool {
        let e = &row.record.entry;
        let include = match &self.process {
            Process::All => true,
            Process::Current(name) | Process::Package(name) => {
                !name.is_empty() && row.package() == Some(name.as_str())
            }
            Process::Pid(pid, name) => {
                *pid == e.pid && row.record.process.as_deref().unwrap_or_default() == name
            }
        };
        include
            && (!self.marked || row.marked)
            && e.level >= self.criteria.min_level
            && matches_field(&self.criteria.domain, &e.domain)
            && matches_field(&self.criteria.tag, &e.tag)
            && query::accepts_query(e, &self.parsed, row.package(), &self.mine)
            && self
                .expression
                .as_ref()
                .is_none_or(|result| result.as_ref().is_ok_and(|re| re.is_match(&e.raw)))
    }
    pub(crate) fn hit(&self, text: &str) -> Option<std::ops::Range<usize>> {
        self.highlight
            .as_ref()
            .or_else(|| self.expression.as_ref()?.as_ref().ok())?
            .find(text)
            .filter(|hit| !hit.is_empty())
            .map(|hit| hit.range())
    }
}

fn matches_field(input: &str, value: &str) -> bool {
    input.trim().is_empty()
        || input
            .split(',')
            .any(|s| !s.trim().is_empty() && value.eq_ignore_ascii_case(s.trim()))
}

pub(crate) struct Row {
    pub seq: u64,
    pub record: HiLogRecord,
    pub marked: bool,
    pub json: Option<String>,
}
impl Row {
    pub(crate) fn package(&self) -> Option<&str> {
        self.record
            .bundle
            .as_deref()
            .or_else(|| self.record.process.as_deref()?.split(':').next())
    }
    pub(crate) fn location(&self, rendered: &str) -> Option<(std::ops::Range<usize>, Link)> {
        let msg = self.json.as_deref().unwrap_or(&self.record.entry.message);
        let offset = rendered.strip_suffix(msg)?.len();
        let (range, link) = location_range(msg)?;
        Some((range.start + offset..range.end + offset, link))
    }
    pub(super) fn render(&self, format: Option<&ViewFormat>) -> SharedString {
        if let Some(format) = format {
            let mut entry = self.record.entry.clone();
            if let Some(text) = self.json.as_ref() {
                entry.raw.clone_from(text);
                entry.message.clone_from(text);
            }
            let rendered = format.format_entry(&entry);
            return if self.marked {
                format!("★ {rendered}").into()
            } else {
                rendered
            };
        }
        self.display()
    }
    pub(crate) fn display(&self) -> SharedString {
        let e = &self.record.entry;
        let message = self.json.as_deref().unwrap_or(&e.message);
        let mark = if self.marked { "★ " } else { "" };
        if e.timestamp.is_empty() {
            return format!("{mark}{}", self.json.as_deref().unwrap_or(&e.raw)).into();
        }
        let qualified = match &self.record.process {
            Some(name) => format!("{}/{name}/{}", e.domain, e.tag),
            None => format!("{}/{}", e.domain, e.tag),
        };
        format!(
            "{mark}{} {}-{} {} {} {} {}",
            e.timestamp,
            e.pid,
            e.tid,
            qualified,
            self.package()
                .filter(|name| name.contains('.'))
                .unwrap_or("-"),
            e.level.as_char(),
            message
        )
        .into()
    }
}

#[derive(Default)]
pub(super) struct Rows {
    entries: VecDeque<Row>,
    visible: VecDeque<u64>,
    seq: u64,
    bytes: usize,
    live: BTreeMap<u32, String>,
    recent: VecDeque<(u32, String)>,
}

impl Rows {
    pub(super) fn clear(&mut self) {
        self.entries.clear();
        self.visible.clear();
        self.bytes = 0;
    }
    pub(super) fn empty(&self) -> bool {
        self.entries.is_empty()
    }
    pub(super) fn len(&self) -> usize {
        self.visible.len()
    }
    fn index(&self, seq: u64) -> Option<usize> {
        usize::try_from(seq.checked_sub(self.entries.front()?.seq)?).ok()
    }
    pub(super) fn at(&self, index: usize) -> Option<&Row> {
        self.entries.get(self.index(*self.visible.get(index)?)?)
    }
    pub(super) fn json(&mut self, seq: u64) {
        if let Some(i) = self.index(seq)
            && let Some(row) = self.entries.get_mut(i)
            && row.json.take().is_none()
        {
            row.json = serde_json::from_str::<serde_json::Value>(&row.record.entry.message)
                .ok()
                .and_then(|v| serde_json::to_string_pretty(&v).ok());
        }
    }
    pub(super) fn bookmark(&mut self, seq: u64, filters: &Filters) {
        if let Some(i) = self.index(seq)
            && let Some(row) = self.entries.get_mut(i)
        {
            row.marked = !row.marked;
            if filters.marked {
                self.refresh(filters);
            }
        }
    }
    pub(super) fn push(
        &mut self,
        records: impl IntoIterator<Item = HiLogRecord>,
        capacity: usize,
        filters: &Filters,
    ) {
        for mut record in records {
            if record.entry.pid == 0
                && record.entry.timestamp.is_empty()
                && ["at ", "#", "Caused by:"]
                    .iter()
                    .any(|s| record.entry.message.trim_start().starts_with(s))
                && let Some(previous) = self.entries.back()
            {
                let from = &previous.record.entry;
                record.entry.pid = from.pid;
                record.entry.tid = from.tid;
                record.entry.level = from.level;
                record.entry.domain = from.domain.clone();
                record.entry.tag = from.tag.clone();
                record.process = previous.record.process.clone();
                record.bundle = previous.record.bundle.clone();
            }
            let pid = record.entry.pid;
            if record.process.is_none() {
                record.process = self.live.get(&pid).cloned();
            }
            self.seq += 1;
            self.bytes += record.entry.raw.len();
            let row = Row {
                record,
                seq: self.seq,
                marked: false,
                json: None,
            };
            if filters.accepts(&row) {
                self.visible.push_back(row.seq);
            }
            self.entries.push_back(row);
        }
        self.trim(capacity);
    }
    pub(super) fn trim(&mut self, capacity: usize) {
        while self.entries.len() > capacity || self.bytes > MAX_BYTES {
            let Some(row) = self.entries.pop_front() else {
                break;
            };
            self.bytes -= row.record.entry.raw.len();
            if self.visible.front() == Some(&row.seq) {
                self.visible.pop_front();
            }
        }
    }
    pub(super) fn refresh(&mut self, filters: &Filters) {
        self.visible.clear();
        self.visible.extend(
            self.entries
                .iter()
                .filter(|row| filters.accepts(row))
                .map(|row| row.seq),
        );
    }
    pub(super) fn processes(
        &mut self,
        list: Vec<open_deveco_core::DeviceProcessInfo>,
        filters: &Filters,
    ) {
        let next = list
            .into_iter()
            .map(|p| (p.pid, p.bundle_name))
            .collect::<BTreeMap<_, _>>();
        if next == self.live {
            return;
        }
        for (&pid, name) in &self.live {
            if next.get(&pid) != Some(name) {
                self.recent.push_front((pid, name.clone()));
            }
        }
        self.recent.truncate(1024);
        self.live = next;
        // Only associate previously unidentified rows. A recycled PID
        // must not relabel earlier rows with a different process.
        let mut changed = false;
        for row in &mut self.entries {
            if row.record.process.is_none()
                && let Some(name) = self.live.get(&row.record.entry.pid)
            {
                row.record.process = Some(name.clone());
                changed = true;
            }
        }
        if changed {
            self.refresh(filters);
        }
    }
    pub(super) fn choices(&self) -> Vec<(Process, bool)> {
        use std::collections::BTreeSet;
        let mut packages = BTreeSet::new();
        let mut pids = BTreeSet::new();
        for (pid, name) in self
            .live
            .iter()
            .chain(self.recent.iter().map(|(p, n)| (p, n)))
        {
            pids.insert((name.as_str(), *pid));
            if let Some(p) = name.split(':').next().filter(|s| s.contains('.')) {
                packages.insert(p);
            }
        }
        for row in &self.entries {
            if let Some(p) = row.package().filter(|s| s.contains('.')) {
                packages.insert(p);
            }
            let pid = row.record.entry.pid;
            if pid != 0 {
                pids.insert((row.record.process.as_deref().unwrap_or_default(), pid));
            }
        }
        let mut result = packages
            .into_iter()
            .map(|name| (Process::Package(name.to_owned()), false))
            .collect::<Vec<_>>();
        result.extend(pids.into_iter().map(|(name, pid)| {
            let historical = self.live.get(&pid).map(String::as_str) != Some(name);
            (Process::Pid(pid, name.to_owned()), historical)
        }));
        result.sort_by_key(|(_, historical)| *historical);
        result
    }
    pub(super) fn stack(&self, seq: u64) -> String {
        let Some(i) = self.index(seq) else {
            return String::new();
        };
        let Some(start) = self.entries.get(i) else {
            return String::new();
        };
        // Include the selected physical line, continuation lines and related
        // frames, never surrounding output from a different process.
        let mut result = String::new();
        for row in self.entries.iter().skip(i).take(100) {
            let e = &row.record.entry;
            if row.seq != seq
                && ((e.pid != 0 && e.pid != start.record.entry.pid)
                    || !(["at ", "#", "Caused by:"]
                        .iter()
                        .any(|s| e.message.trim_start().starts_with(s))
                        || location_range(&e.message).is_some()))
            {
                break;
            }
            result.push_str(&e.message);
            result.push('\n');
            if result.len() >= 256 * 1024 {
                break;
            }
        }
        result
    }
}
