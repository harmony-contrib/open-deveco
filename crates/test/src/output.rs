//! Report protocols use one-based source locations. Only resolve frames inside the project.
use crate::failure;
use open_deveco_core::{CoreResult, TestId, TestKind, TestResult, TestStatus};
use std::{
    path::{Path, PathBuf},
    time::Instant,
};

pub(super) fn clean(line: &str) -> String {
    let mut out = String::new();
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\x1b' && chars.peek() == Some(&'[') {
            chars.next();
            for ch in chars.by_ref() {
                if ('@'..='~').contains(&ch) {
                    break;
                }
            }
        } else {
            out.push(c);
        }
    }
    out
}

fn resolve_file(root: &Path, module_root: &Path, raw: &str) -> Option<PathBuf> {
    let file = raw.rsplit('|').next()?;
    if file.contains("oh_modules/") {
        return None;
    }
    if !matches!(Path::new(file).extension()?.to_str()?, "ets" | "ts" | "js") {
        return None;
    }
    let path = [root, module_root]
        .into_iter()
        .map(|dir| dir.join(file))
        .chain(
            file.strip_suffix(".ts")
                .into_iter()
                .flat_map(|stem| [root, module_root].map(|dir| dir.join(format!("{stem}.ets")))),
        )
        .find(|path| path.is_file())?
        .canonicalize()
        .ok()?;
    path.strip_prefix(root).ok().map(Path::to_path_buf)
}

fn frame(root: &Path, module_root: &Path, stack: &str) -> Option<(PathBuf, u32, u32)> {
    stack.lines().find_map(|line| {
        let raw = line.trim().trim_end_matches(')');
        let raw = raw
            .rsplit_once('(')
            .map_or(raw, |(_, tail)| tail)
            .trim_start_matches("at ")
            .trim_start_matches("file://");
        let (left, n) = raw.rsplit_once(':')?;
        let n = n.parse::<u32>().ok()?;
        let (file, row, col) = if let Some((file, row)) = left.rsplit_once(':')
            && let Ok(row) = row.parse::<u32>()
        {
            (file, row, n)
        } else {
            (left, n, 1)
        };
        if row == 0 {
            return None;
        }
        Some((resolve_file(root, module_root, file)?, row, col.max(1)))
    })
}

pub(super) struct Parser<'a> {
    pub root: &'a Path,
    pub module_root: &'a Path,
    previous: Option<TestResult>,
    module: &'a str,
    kind: TestKind,
    file: Option<PathBuf>,
    suite: String,
    test: String,
    message: String,
    duration: Option<u64>,
    start: Option<Instant>,
}

impl<'a> Parser<'a> {
    pub fn new(root: &'a Path, module: &'a str, kind: TestKind) -> Self {
        Self {
            root,
            module_root: root,
            previous: None,
            module,
            kind,
            file: None,
            suite: String::new(),
            test: String::new(),
            message: String::new(),
            duration: None,
            start: None,
        }
    }

    fn item(&self, status: TestStatus) -> Option<TestResult> {
        if self.test.is_empty() || self.suite.is_empty() {
            return None;
        }
        let location = frame(self.root, self.module_root, &self.message);
        let file = self
            .file
            .clone()
            .or_else(|| location.as_ref().map(|(path, _, _)| path.clone()))
            .unwrap_or_default();
        Some(TestResult {
            id: TestId {
                kind: self.kind,
                module: self.module.into(),
                file,
                suite: self.suite.clone(),
                case: Some(self.test.clone()),
                line: None,
            },
            status,
            duration_ms: self
                .duration
                .or_else(|| self.start.map(|t| t.elapsed().as_millis() as u64)),
            message: self.message.clone(),
            location,
        })
    }

    fn finish(&mut self, status: TestStatus) -> Option<TestResult> {
        let item = self.item(status);
        self.previous = item.clone();
        self.file = None;
        self.message.clear();
        self.duration = None;
        self.start = None;
        self.test.clear();
        item
    }

    pub fn line(&mut self, raw: &str) -> Option<TestResult> {
        let line = raw.trim();
        if let Some((_, code)) = line.split_once("OHOS_REPORT_STATUS_CODE:") {
            let status = match code.trim().parse::<i32>().ok()? {
                1 => {
                    self.start = Some(Instant::now());
                    return self.item(TestStatus::Running);
                }
                0 => TestStatus::Passed,
                -3 | -4 => TestStatus::Skipped,
                -1 | -2 => TestStatus::Failed,
                _ => return None,
            };
            return self.finish(status);
        }
        let value = line
            .split_once("OHOS_REPORT_STATUS:")
            .map_or(line, |(_, tail)| tail.trim());
        if let Some((key, text)) = value.split_once('=') {
            let text = text.trim();
            match key.trim() {
                "class" => {
                    self.suite = text.into();
                    return None;
                }
                "test" => {
                    self.test = text.into();
                    return None;
                }
                "consuming" => {
                    // Hypium emits the elapsed time *after* the terminal status.
                    let mut item = self.previous.take()?;
                    item.duration_ms = Some(text.trim_end_matches("ms").trim().parse().ok()?);
                    return Some(item);
                }
                "time" | "duration" => {
                    self.duration = text.trim_end_matches("ms").trim().parse().ok();
                    return None;
                }
                "result" => {
                    return self.finish(match text.to_ascii_lowercase().as_str() {
                        "success" | "pass" | "passed" => TestStatus::Passed,
                        "failure" | "failed" | "fail" | "error" => TestStatus::Failed,
                        "ignore" | "ignored" | "skip" | "skipped" => TestStatus::Skipped,
                        _ => return None,
                    });
                }
                "stack" | "stream" | "message" => {
                    self.push(text);
                    return None;
                }
                _ if line.contains("OHOS_REPORT_STATUS:") => return None,
                _ => {}
            }
        }
        if let Some(rest) = line.strip_prefix("[")
            && let Some((status, title)) = rest.split_once(']')
        {
            let status = match status.trim().to_ascii_uppercase().as_str() {
                "RUN" => TestStatus::Running,
                "PASS" | "PASSED" | "OK" => TestStatus::Passed,
                "FAIL" | "FAILED" => TestStatus::Failed,
                "SKIP" | "SKIPPED" => TestStatus::Skipped,
                _ => return None,
            };
            // Parenthesized data and test names do not denote durations.
            let (name, time) = title
                .trim()
                .rsplit_once(" (")
                .and_then(|(label, tail)| {
                    Some((label, tail.strip_suffix("ms)")?.trim().parse::<u64>().ok()?))
                })
                .map_or((title.trim(), None), |(name, duration)| {
                    (name, Some(duration))
                });
            let (suite, test) = name.split_once('#').or_else(|| name.rsplit_once('.'))?;
            self.suite = suite.into();
            self.test = test.into();
            self.duration = time;
            if status == TestStatus::Running {
                self.start = Some(Instant::now());
                return self.item(status);
            }
            return self.finish(status);
        }
        if !self.test.is_empty() {
            self.push(line);
        }
        None
    }

    fn push(&mut self, text: &str) {
        if self.message.len() < 32768 && !text.is_empty() {
            if !self.message.is_empty() {
                self.message.push('\n');
            }
            self.message.push_str(text);
        }
    }

    pub fn junit(&mut self, text: &str) -> CoreResult<Vec<TestResult>> {
        let doc = roxmltree::Document::parse(text).map_err(failure)?;
        let mut rows = vec![];
        for node in doc.descendants().filter(|n| n.has_tag_name("testcase")) {
            self.suite = node
                .attribute("classname")
                .or_else(|| node.parent()?.attribute("name"))
                .unwrap_or_default()
                .into();
            self.test = node.attribute("name").unwrap_or_default().into();
            self.duration = node
                .attribute("time")
                .and_then(|s| s.parse::<f64>().ok())
                .filter(|s| s.is_finite() && *s >= 0.)
                .map(|v| (v * 1000.).round() as u64);
            let source_file = node
                .attribute("file")
                .or_else(|| node.parent()?.attribute("file"));
            self.file =
                source_file.and_then(|file| resolve_file(self.root, self.module_root, file));
            let mut status = TestStatus::Passed;
            for detail in node.children().filter(|n| n.is_element()) {
                match detail.tag_name().name() {
                    "failure" | "error" => status = TestStatus::Failed,
                    "skipped" => status = TestStatus::Skipped,
                    "system-out" | "system-err" => {}
                    _ => continue,
                }
                self.push(detail.attribute("message").unwrap_or_default());
                self.push(detail.text().unwrap_or_default());
            }
            if let Some(mut item) = self.finish(status) {
                if item.location.is_none()
                    && let (Some(file), Some(line)) = (source_file, node.attribute("line"))
                {
                    item.location = frame(self.root, self.module_root, &format!("{file}:{line}:1"));
                }
                if item.id.file.as_os_str().is_empty()
                    && let Some((path, _, _)) = &item.location
                {
                    item.id.file.clone_from(path);
                }
                rows.push(item);
            }
        }
        Ok(rows)
    }
}
