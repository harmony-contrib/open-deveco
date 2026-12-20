use super::*;
use std::{sync::Condvar, time::Duration};

const MAX_IDLE: Duration = Duration::from_millis(250);

#[derive(Default)]
struct Buffers {
    input: Vec<u8>,
    resize: Option<Size>,
    output: Vec<u8>,
    finished: bool,
    failed: bool,
}

#[derive(Default)]
pub(super) struct Pipe {
    buffers: Mutex<Buffers>,
    wake: Condvar,
}

impl Pipe {
    fn lock(&self) -> std::sync::MutexGuard<'_, Buffers> {
        self.buffers.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub(super) fn write(&self, bytes: &[u8]) -> CoreResult<()> {
        let mut state = self.lock();
        if state.finished {
            return Err(disconnected());
        }
        if bytes.len() > MAX_BYTES - state.input.len() {
            return Err(invalid("Terminal input buffer full"));
        }
        state.input.extend_from_slice(bytes);
        self.wake.notify_one();
        Ok(())
    }

    pub(super) fn resize(&self, size: Size) -> CoreResult<()> {
        let mut state = self.lock();
        if state.finished {
            return Err(disconnected());
        }
        state.resize = Some(size);
        self.wake.notify_one();
        Ok(())
    }

    pub(super) fn drain(&self) -> CoreResult<Option<Vec<u8>>> {
        let mut state = self.lock();
        if !state.output.is_empty() {
            self.wake.notify_one();
            return Ok(Some(std::mem::take(&mut state.output)));
        }
        if state.failed {
            return Err(disconnected());
        }
        Ok((!state.finished).then(Vec::new))
    }

    pub(super) fn stop(&self) {
        *self.lock() = Buffers {
            finished: true,
            ..Default::default()
        };
        self.wake.notify_one();
    }

    fn stream(
        &self,
        id: u64,
        call: &mut impl FnMut(Request) -> CoreResult<Reply>,
    ) -> CoreResult<()> {
        let mut idle = Duration::ZERO;
        for sequence in 1.. {
            let (input, resize) = {
                let mut state = self.lock();
                // Backpressure rather than clipping partial escape sequences.
                // At most one extra response can arrive past this threshold.
                while !state.finished && state.output.len() >= MAX_BYTES {
                    state = self.wake.wait(state).unwrap_or_else(|e| e.into_inner());
                }
                if !idle.is_zero() {
                    state = self
                        .wake
                        .wait_timeout_while(state, idle, |s| {
                            !s.finished && s.input.is_empty() && s.resize.is_none()
                        })
                        .unwrap_or_else(|e| e.into_inner())
                        .0;
                }
                if state.finished {
                    return Ok(());
                }
                (std::mem::take(&mut state.input), state.resize.take())
            };
            if !input.is_empty() || resize.is_some() {
                idle = Duration::ZERO;
            }
            let response = call(Request::Pump {
                id,
                sequence,
                input: BASE64_STANDARD.encode(input),
                resize,
            })?;
            let Reply::Output(data) = response else {
                return Err(disconnected());
            };
            let Some(encoded) = data else {
                return Ok(());
            };
            if encoded.is_empty() {
                // Idle tabs back off. Input and resize always wake the worker.
                idle = (idle * 2 + Duration::from_millis(20)).min(MAX_IDLE);
            } else {
                idle = Duration::ZERO;
                let bytes = decode(&encoded)?;
                let mut state = self.lock();
                if !state.finished {
                    state.output.extend_from_slice(&bytes);
                }
            }
        }
        Err(disconnected())
    }

    fn run(
        &self,
        open: Open,
        mut call: impl FnMut(Request) -> CoreResult<Reply>,
    ) -> CoreResult<()> {
        if self.lock().finished {
            return Ok(());
        }
        let Reply::Opened(id) = call(Request::Open(open))? else {
            return Err(disconnected());
        };
        let result = self.stream(id, &mut call);
        // Never retry a write after a timeout. The node owns any PTY that
        // outlives this final request until the connection is released.
        let close = call(Request::Close { id });
        result?;
        if !matches!(close, Ok(Reply::Closed)) {
            return Err(disconnected());
        }
        Ok(())
    }
}

pub(super) fn start(
    open: Open,
    call: impl FnMut(Request) -> CoreResult<Reply> + Send + 'static,
) -> CoreResult<Arc<Pipe>> {
    let pipe = Arc::new(Pipe::default());
    let worker = pipe.clone();
    std::thread::Builder::new()
        .name("companion-pty".into())
        .spawn(move || {
            let result = worker.run(open, call);
            let mut state = worker.lock();
            // Do not retain request bodies or transport error strings. They can
            // contain echoed keystrokes, paths, or secrets from the shell.
            state.failed = result.is_err() && !state.finished;
            state.finished = true;
        })
        .map_err(|_| CoreError::Internal("Cannot start terminal worker".into()))?;
    Ok(pipe)
}
