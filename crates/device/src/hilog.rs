//! `hdc shell hilog` 后台实时日志采集与结构化行解析。

use std::collections::VecDeque;
use std::io::{BufRead, BufReader, Read};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::thread;

use open_deveco_core::{
    CoreError, CoreResult, HiLogEntry, ToolchainSettings,
    hilog::{DEFAULT_CAPACITY, HiLogRecord},
};

use crate::hdc::resolve_hdc;

mod archive;
mod capture;
mod records;

pub(crate) use archive::{archives, read_archive};
pub(crate) use capture::{clear, open, processes};
const MAX_LINE: u64 = 128 * 1024;
const MAX_BYTES: usize = 32 * 1024 * 1024;

fn next_line(input: &mut impl BufRead, line: &mut Vec<u8>) -> std::io::Result<usize> {
    line.clear();
    let n = input.take(MAX_LINE + 1).read_until(b'\n', line)?;
    if n as u64 > MAX_LINE {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "HiLog line exceeds 128 KiB",
        ));
    }
    Ok(n)
}

/// 解析单行 HarmonyOS / OpenHarmony `hilog` 输出。
///
/// 典型格式：
/// `12-16 09:42:10.123  1234  5678 I A03d00/JSApp: Hello Open-DevEco`
pub fn parse_hilog_line(raw: &str) -> Option<HiLogEntry> {
    records::parse(raw).map(|r| r.entry)
}

#[derive(Default)]
struct Queue {
    generation: u64,
    entries: VecDeque<HiLogRecord>,
    bytes: usize,
    error: Option<String>,
    closed: bool,
}

impl Queue {
    fn push(&mut self, record: HiLogRecord, capacity: usize) {
        self.bytes += record.entry.raw.len();
        self.entries.push_back(record);
        while self.entries.len() > capacity || self.bytes > MAX_BYTES {
            if let Some(row) = self.entries.pop_front() {
                self.bytes -= row.entry.raw.len();
            }
        }
    }

    fn take(&mut self, count: usize) -> Vec<HiLogRecord> {
        let n = self.entries.len().min(count);
        let rows = self.entries.drain(..n).collect::<Vec<_>>();
        self.bytes -= rows.iter().map(|r| r.entry.raw.len()).sum::<usize>();
        rows
    }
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

        self.spawn(toolchain, args, DEFAULT_CAPACITY)
    }

    fn spawn(
        &self,
        toolchain: &ToolchainSettings,
        args: Vec<String>,
        capacity: usize,
    ) -> CoreResult<()> {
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

        let generation = {
            let mut state = self.queue.lock().unwrap_or_else(|e| e.into_inner());
            *state = Queue {
                generation: state.generation.wrapping_add(1),
                ..Queue::default()
            };
            state.generation
        };
        if let Some(stderr) = child.stderr.take() {
            let queue = self.queue.clone();
            thread::spawn(move || {
                let mut reader = BufReader::new(stderr);
                let mut line = Vec::new();
                while let Ok(1..) = next_line(&mut reader, &mut line) {
                    let mut state = queue.lock().unwrap_or_else(|e| e.into_inner());
                    if state.generation != generation {
                        break;
                    }
                    state.error = Some(
                        String::from_utf8_lossy(&line)
                            .trim()
                            .chars()
                            .take(1024)
                            .collect(),
                    );
                }
            });
        }
        if let Some(stdout) = child.stdout.take() {
            let queue = self.queue.clone();
            thread::spawn(move || {
                let mut reader = BufReader::new(stdout);
                let mut line = Vec::new();
                loop {
                    let read = next_line(&mut reader, &mut line);
                    let row = records::parse(&String::from_utf8_lossy(&line));
                    let mut state = queue.lock().unwrap_or_else(|e| e.into_inner());
                    if state.generation != generation {
                        break;
                    }
                    match read {
                        Ok(0) => {
                            state.closed = true;
                            break;
                        }
                        Err(e) => {
                            state.error = Some(e.to_string());
                            state.closed = true;
                            break;
                        }
                        Ok(_) => {
                            if let Some(row) = row {
                                state.push(row, capacity);
                            }
                        }
                    }
                }
            });
        }
        *slot = Some(child);
        Ok(())
    }

    pub fn drain(&self) -> Vec<HiLogEntry> {
        self.queue
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take(usize::MAX)
            .into_iter()
            .map(|row| row.entry)
            .collect()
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

impl open_deveco_core::services::HiLogSession for HiLogStream {
    fn drain(&self) -> CoreResult<Vec<HiLogRecord>> {
        let (closed, error, batch) = {
            let mut state = self.queue.lock().unwrap_or_else(|e| e.into_inner());
            if state.closed && state.entries.is_empty() {
                (true, state.error.clone(), Vec::new())
            } else {
                (false, None, state.take(2048))
            }
        };
        if closed {
            // Respect lock ordering: never hold `self.queue` while locking `self.child`.
            let exit_status = {
                let mut child = self.child.lock().unwrap_or_else(|e| e.into_inner());
                if let Some(proc) = child.as_mut() {
                    match proc.try_wait() {
                        Ok(Some(status)) => {
                            child.take();
                            Some(status)
                        }
                        Ok(None) | Err(_) => None,
                    }
                } else {
                    None
                }
            };
            let message = match (error.filter(|s| !s.is_empty()), exit_status) {
                (Some(err), Some(status)) if !status.success() => format!("{err} ({status})"),
                (Some(err), _) => err,
                (None, Some(status)) => format!("hdc hilog exited ({status})"),
                (None, None) => "hdc hilog stream closed".into(),
            };
            return Err(CoreError::ProcessFailed(message));
        }
        Ok(batch)
    }
}

#[cfg(test)]
mod session_tests {
    use super::*;
    use open_deveco_core::services::HiLogSession;

    #[test]
    fn independent_streams_drain_before_exit_and_limit_memory() {
        let a = HiLogStream::new();
        let b = HiLogStream::new();
        let mut queue = a.queue.lock().unwrap();
        for message in ["old", "first", "second"] {
            queue.push(records::parse(message).unwrap(), 2);
        }
        queue.closed = true;
        assert_eq!(queue.bytes, 11);
        drop(queue);
        assert_eq!(HiLogSession::drain(&a).unwrap()[0].entry.message, "first");
        assert!(HiLogSession::drain(&a).is_err());
        assert!(HiLogSession::drain(&b).unwrap().is_empty());
        assert_eq!(a.queue.lock().unwrap().bytes, 0);
    }

    #[cfg(unix)]
    #[test]
    fn reports_nonzero_exit_status_after_draining_buffered_logs() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let hdc = dir.path().join("hdc");
        std::fs::write(
            &hdc,
            "#!/bin/sh\necho '12-25 12:00:00.000 100 100 I A03d00/JSAPP: hello'\necho 'device offline' >&2\nexit 7\n",
        )
        .unwrap();
        std::fs::set_permissions(&hdc, std::fs::Permissions::from_mode(0o700)).unwrap();

        let tc = ToolchainSettings {
            hdc_path: Some(hdc.display().to_string()),
            ..Default::default()
        };
        let stream = HiLogStream::new();
        stream.start(&tc, "dev-1", None).unwrap();

        let mut received = Vec::new();
        let mut err = None;
        for _ in 0..100 {
            match HiLogSession::drain(&stream) {
                Ok(batch) => received.extend(batch),
                Err(e) => {
                    err = Some(e.to_string());
                    break;
                }
            }
            thread::sleep(std::time::Duration::from_millis(20));
        }
        assert!(
            !received.is_empty(),
            "buffered log line must be drained first"
        );
        let msg = err.expect("expected process exit error");
        assert!(
            msg.contains("device offline") || msg.contains("7"),
            "unexpected diagnostic message: {msg}"
        );
    }
}
