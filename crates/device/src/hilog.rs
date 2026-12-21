//! `hdc shell hilog` 后台实时日志采集与结构化行解析。

use std::collections::VecDeque;
use std::io::{BufRead, BufReader};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::thread;

use open_deveco_core::{CoreError, CoreResult, HiLogEntry, HiLogLevel, ToolchainSettings};

use crate::hdc::resolve_hdc;

const MAX_HILOG_ENTRIES: usize = 2000;

/// 解析单行 HarmonyOS / OpenHarmony `hilog` 输出。
///
/// 典型格式：
/// `12-16 09:42:10.123  1234  5678 I A03d00/JSApp: Hello Open-DevEco`
pub fn parse_hilog_line(raw: &str) -> Option<HiLogEntry> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }

    let mut parts = trimmed.split_whitespace();
    let date = parts.next();
    let time = parts.next();
    let pid_str = parts.next();
    let tid_str = parts.next();
    let lvl_str = parts.next();
    let domain_tag = parts.next();

    if let (Some(d), Some(t), Some(ps), Some(ts), Some(ls), Some(dt)) =
        (date, time, pid_str, tid_str, lvl_str, domain_tag)
        && d.contains('-')
        && t.contains(':')
        && ls.len() == 1
        && let (Ok(pid), Ok(tid), Some(level)) = (
            ps.parse::<u32>(),
            ts.parse::<u32>(),
            ls.chars().next().and_then(HiLogLevel::parse_char),
        )
    {
        let msg = if let Some(pos) = trimmed.find(dt) {
            let after = &trimmed[pos + dt.len()..];
            after.trim_start_matches(':').trim_start().to_owned()
        } else {
            String::new()
        };
        let clean_dt = dt.trim_end_matches(':');
        let (domain, tag) = match clean_dt.split_once('/') {
            Some((dom, tg)) => (dom.to_owned(), tg.to_owned()),
            None => (String::new(), clean_dt.to_owned()),
        };
        return Some(HiLogEntry {
            timestamp: format!("{d} {t}"),
            pid,
            tid,
            level,
            domain,
            tag,
            message: msg,
            raw: trimmed.to_owned(),
        });
    }

    Some(HiLogEntry {
        timestamp: String::new(),
        pid: 0,
        tid: 0,
        level: HiLogLevel::Info,
        domain: String::new(),
        tag: "hilog".to_owned(),
        message: trimmed.to_owned(),
        raw: trimmed.to_owned(),
    })
}

#[derive(Default)]
struct Queue {
    generation: u64,
    entries: VecDeque<HiLogEntry>,
}

/// 后台 HiLog 流采集器。
pub struct HiLogStream {
    child: Mutex<Option<Child>>,
    queue: Arc<Mutex<Queue>>,
}

impl std::fmt::Debug for HiLogStream {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HiLogStream").finish()
    }
}

impl Default for HiLogStream {
    fn default() -> Self {
        Self::new()
    }
}

impl HiLogStream {
    pub fn new() -> Self {
        Self {
            child: Mutex::new(None),
            queue: Arc::default(),
        }
    }

    pub fn start(
        &self,
        toolchain: &ToolchainSettings,
        device_id: &str,
        pid_or_tag: Option<&str>,
    ) -> CoreResult<()> {
        let mut args = Vec::new();
        if !device_id.trim().is_empty() {
            crate::debug::device(device_id)?;
            args.push("-t".to_owned());
            args.push(device_id.trim().to_owned());
        }
        args.extend(["shell".to_owned(), "hilog".to_owned()]);
        if let Some(filter) = pid_or_tag.map(str::trim).filter(|s| !s.is_empty()) {
            if filter.chars().all(|c| c.is_ascii_digit()) {
                args.push("-P".to_owned());
                args.push(filter.to_owned());
            } else {
                if filter.starts_with('-')
                    || !filter
                        .chars()
                        .all(|c| c.is_alphanumeric() || "._-@".contains(c))
                {
                    return Err(CoreError::InvalidInput("Invalid HiLog tag".into()));
                }
                args.push("-T".to_owned());
                args.push(filter.to_owned());
            }
        }

        let hdc = resolve_hdc(toolchain)?;
        // Serialize concurrent start/stop requests from deployment and the
        // panel. A previous reader may still have buffered lines at EOF.
        let mut slot = self.child.lock().unwrap_or_else(|e| e.into_inner());
        Self::terminate(&mut slot);
        let mut child = Command::new(&hdc)
            .args(&args)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|err| {
                CoreError::ProcessFailed(format!(
                    "failed to start hdc hilog stream ({}): {err}",
                    hdc.display()
                ))
            })?;

        if let Some(stderr) = child.stderr.take() {
            thread::spawn(move || {
                for line in BufReader::new(stderr).lines().map_while(Result::ok) {
                    log::warn!("hdc hilog: {line}");
                }
            });
        }
        if let Some(stdout) = child.stdout.take() {
            let queue = Arc::clone(&self.queue);
            let generation = {
                let mut state = queue.lock().unwrap_or_else(|e| e.into_inner());
                state.entries.clear();
                state.generation += 1;
                state.generation
            };
            thread::spawn(move || {
                let reader = BufReader::new(stdout);
                for line in reader.lines().map_while(Result::ok) {
                    if let Some(entry) = parse_hilog_line(&line) {
                        let mut guard = queue.lock().unwrap_or_else(|e| e.into_inner());
                        if guard.generation != generation {
                            break;
                        }
                        if guard.entries.len() >= MAX_HILOG_ENTRIES {
                            guard.entries.pop_front();
                        }
                        guard.entries.push_back(entry);
                    }
                }
            });
        }

        *slot = Some(child);
        log::info!("Started HiLog stream for device '{device_id}'");
        Ok(())
    }

    pub fn drain(&self) -> Vec<HiLogEntry> {
        let mut guard = self.queue.lock().unwrap_or_else(|e| e.into_inner());
        guard.entries.drain(..).collect()
    }

    pub fn stop(&self) -> CoreResult<()> {
        let mut guard = self.child.lock().unwrap_or_else(|e| e.into_inner());
        Self::terminate(&mut guard);
        Ok(())
    }

    fn terminate(guard: &mut Option<Child>) {
        if let Some(mut child) = guard.take() {
            let _ = child.kill();
            let _ = child.wait();
            log::info!("Stopped HiLog stream");
        }
    }
}

impl Drop for HiLogStream {
    fn drop(&mut self) {
        let _ = self.stop();
    }
}

impl open_deveco_core::services::RunLogStream for HiLogStream {
    fn drain(&self) -> CoreResult<Vec<HiLogEntry>> {
        let entries = self.drain();
        if entries.is_empty() {
            let mut child = self.child.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(child) = child.as_mut()
                && let Some(status) = child
                    .try_wait()
                    .map_err(|e| CoreError::ProcessFailed(e.to_string()))?
            {
                return Err(CoreError::ProcessFailed(format!(
                    "hdc hilog exited ({status})"
                )));
            }
        }
        Ok(entries)
    }
}
