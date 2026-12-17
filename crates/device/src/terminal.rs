//! 基于 `portable-pty` 的跨平台伪终端（PTY）会话管理器。

use std::collections::HashMap;
use std::io::{Read, Write};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;

use open_deveco_core::{CoreError, CoreResult, TerminalService};
use portable_pty::{Child, CommandBuilder, MasterPty, PtySize, native_pty_system};

const MAX_PENDING_BYTES: usize = 1024 * 1024;

struct PtySession {
    master: Box<dyn MasterPty + Send>,
    writer: Box<dyn Write + Send>,
    child: Box<dyn Child + Send>,
    output: Arc<Mutex<Vec<u8>>>,
}

/// 跨平台（Linux / macOS / Windows ConPTY）终端会话管理实现。
pub struct PtyTerminalManager {
    next_id: AtomicU64,
    sessions: Mutex<HashMap<u64, Arc<Mutex<PtySession>>>>,
}

impl std::fmt::Debug for PtyTerminalManager {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PtyTerminalManager")
            .field("next_id", &self.next_id.load(Ordering::Relaxed))
            .finish()
    }
}

impl Default for PtyTerminalManager {
    fn default() -> Self {
        Self::new()
    }
}

impl PtyTerminalManager {
    pub fn new() -> Self {
        Self {
            next_id: AtomicU64::new(1),
            sessions: Mutex::new(HashMap::new()),
        }
    }
}

impl TerminalService for PtyTerminalManager {
    fn name(&self) -> &'static str {
        "terminal-pty(portable-pty)"
    }

    fn open_session(&self, cwd: &Path, cols: u16, rows: u16) -> CoreResult<u64> {
        let pty_system = native_pty_system();
        let pair = pty_system
            .openpty(PtySize {
                rows: rows.max(4),
                cols: cols.max(20),
                pixel_width: 0,
                pixel_height: 0,
            })
            .map_err(|err| {
                log::error!("Failed to open PTY: {err}");
                CoreError::ProcessFailed(format!("failed to open pty: {err}"))
            })?;

        let shell = detect_default_shell();
        let mut cmd = CommandBuilder::new(&shell);
        if cwd.is_dir() {
            cmd.cwd(cwd);
        }
        cmd.env("TERM", "xterm-256color");
        cmd.env("COLORTERM", "truecolor");

        let child = pair.slave.spawn_command(cmd).map_err(|err| {
            log::error!("Failed to spawn PTY shell {shell}: {err}");
            CoreError::ProcessFailed(format!("failed to spawn {shell}: {err}"))
        })?;
        drop(pair.slave);

        let mut reader = pair.master.try_clone_reader().map_err(|err| {
            CoreError::ProcessFailed(format!("failed to clone pty reader: {err}"))
        })?;
        let writer = pair
            .master
            .take_writer()
            .map_err(|err| CoreError::ProcessFailed(format!("failed to take pty writer: {err}")))?;

        let output = Arc::new(Mutex::new(Vec::new()));
        let reader_buf = output.clone();
        thread::spawn(move || {
            let mut chunk = [0u8; 4096];
            loop {
                match reader.read(&mut chunk) {
                    Ok(0) => break,
                    Ok(n) => {
                        let mut guard = reader_buf.lock().unwrap_or_else(|e| e.into_inner());
                        if guard.len() + n > MAX_PENDING_BYTES {
                            let drop_len = (guard.len() + n) - MAX_PENDING_BYTES;
                            let drain_to = drop_len.min(guard.len());
                            guard.drain(0..drain_to);
                        }
                        guard.extend_from_slice(&chunk[..n]);
                    }
                    Err(_) => break,
                }
            }
        });

        let session_id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let session = Arc::new(Mutex::new(PtySession {
            master: pair.master,
            writer,
            child,
            output,
        }));
        self.sessions
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(session_id, session);
        log::info!(
            "Opened PTY session #{session_id} ({shell}) at {}",
            cwd.display()
        );
        Ok(session_id)
    }

    fn write_input(&self, session_id: u64, data: &[u8]) -> CoreResult<()> {
        let session = {
            let guard = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
            guard.get(&session_id).cloned()
        }
        .ok_or_else(|| {
            CoreError::InvalidInput(format!("terminal session {session_id} not found"))
        })?;

        let mut guard = session.lock().unwrap_or_else(|e| e.into_inner());
        guard
            .writer
            .write_all(data)
            .and_then(|_| guard.writer.flush())
            .map_err(|err| {
                log::error!("PTY #{session_id} write failed: {err}");
                CoreError::ProcessFailed(format!("pty write failed: {err}"))
            })
    }

    fn resize_session(&self, session_id: u64, cols: u16, rows: u16) -> CoreResult<()> {
        let session = {
            let guard = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
            guard.get(&session_id).cloned()
        }
        .ok_or_else(|| {
            CoreError::InvalidInput(format!("terminal session {session_id} not found"))
        })?;

        let guard = session.lock().unwrap_or_else(|e| e.into_inner());
        guard
            .master
            .resize(PtySize {
                rows: rows.max(4),
                cols: cols.max(20),
                pixel_width: 0,
                pixel_height: 0,
            })
            .map_err(|err| CoreError::ProcessFailed(format!("pty resize failed: {err}")))
    }

    fn drain_output(&self, session_id: u64) -> CoreResult<Vec<u8>> {
        let output = {
            let guard = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
            let Some(sess) = guard.get(&session_id) else {
                return Ok(Vec::new());
            };
            sess.lock()
                .unwrap_or_else(|e| e.into_inner())
                .output
                .clone()
        };
        let mut out_guard = output.lock().unwrap_or_else(|e| e.into_inner());
        Ok(std::mem::take(&mut *out_guard))
    }

    fn close_session(&self, session_id: u64) -> CoreResult<()> {
        let removed = self
            .sessions
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&session_id);
        if let Some(sess) = removed {
            let mut guard = sess.lock().unwrap_or_else(|e| e.into_inner());
            let _ = guard.child.kill();
        }
        Ok(())
    }
}

fn detect_default_shell() -> String {
    #[cfg(target_os = "windows")]
    {
        if let Ok(comspec) = std::env::var("COMSPEC") {
            if !comspec.trim().is_empty() {
                return comspec;
            }
        }
        "powershell.exe".to_owned()
    }
    #[cfg(not(target_os = "windows"))]
    {
        std::env::var("SHELL")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| "/bin/sh".to_owned())
    }
}
