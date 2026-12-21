//! Background ownership of each private log stream and checked stop request.
use super::*;
use std::time::{Duration, Instant};

pub(super) enum Update {
    Lines(Vec<String>),
    Replaced,
    Error(String),
}

pub(super) struct Stream {
    cancel: mpsc::Sender<()>,
    events: mpsc::Receiver<Update>,
}

impl Stream {
    pub(super) fn open(
        service: Arc<dyn DeviceService>,
        device: String,
        bundle: String,
        pid: u32,
        identity: u64,
    ) -> Self {
        let (cancel, stop) = mpsc::channel();
        // Limit the backlog if a project's UI is hidden. Dropping the receiver
        // releases a blocked sender and the worker's child process together.
        let (send, events) = mpsc::sync_channel(4);
        std::thread::spawn(move || {
            let stream = match service.open_run_log(&device, pid) {
                Ok(stream) => stream,
                Err(error) => {
                    let _ = send.send(Update::Error(error.to_string()));
                    return;
                }
            };
            let mut checked = Instant::now();
            loop {
                if service.run_identity(&device, &bundle, pid) != Some(identity) {
                    let _ = send.send(Update::Replaced);
                    return;
                }
                if checked.elapsed() >= Duration::from_secs(5) {
                    match service.resolve_pid(&device, &bundle) {
                        Ok(Some(current)) if current == pid => checked = Instant::now(),
                        Ok(_) => {
                            let _ = send.send(Update::Replaced);
                            return;
                        }
                        Err(error) => {
                            let _ = send.send(Update::Error(error.to_string()));
                            return;
                        }
                    }
                }
                match stream.drain() {
                    Ok(entries) => {
                        let lines = entries
                            .into_iter()
                            .filter(|entry| entry.pid == pid)
                            .map(|entry| entry.raw)
                            .collect::<Vec<_>>();
                        if !lines.is_empty() && send.send(Update::Lines(lines)).is_err() {
                            return;
                        }
                    }
                    Err(error) => {
                        let _ = send.send(Update::Error(error.to_string()));
                        return;
                    }
                }
                if !matches!(
                    stop.recv_timeout(Duration::from_millis(100)),
                    Err(mpsc::RecvTimeoutError::Timeout)
                ) {
                    return;
                }
            }
        });
        Self { cancel, events }
    }

    pub(super) fn drain(&self) -> Vec<Update> {
        self.events.try_iter().take(4).collect()
    }
}

impl Drop for Stream {
    fn drop(&mut self) {
        let _ = self.cancel.send(());
    }
}

pub(super) fn receive(run: &mut Run, updates: Vec<Update>) {
    for update in updates {
        match update {
            Update::Lines(lines) => {
                for line in lines {
                    run.append(&line);
                }
            }
            Update::Replaced => {
                run.stream = None;
                // A successful stop also revokes this lease. Let its own
                // callback finish, including the requested tab close.
                if run.stopping.is_none() {
                    run.release();
                    run.append(&nsh_core::t!("run_tabs.replaced"));
                }
            }
            Update::Error(error) => {
                run.stream = None;
                run.append(&format!("[HiLog] {error}"));
            }
        }
    }
}

fn owns_stop(s: &Sessions, id: u64, token: &Arc<AtomicBool>) -> bool {
    s.get(id)
        .and_then(|r| r.stopping.as_ref())
        .is_some_and(|t| Arc::ptr_eq(token, t))
}

pub(super) fn stop(id: u64, timeout: Duration) {
    let token = Arc::new(AtomicBool::new(false));
    let Some((device, bundle, pid, identity)) = change(|s| {
        let run = s.get_mut(id)?;
        let (pid, identity) = (run.pid?, run.identity?);
        if run.stopping.is_some() {
            return None;
        }
        run.stopping = Some(token.clone());
        Some((run.device.clone(), run.bundle.clone(), pid, identity))
    }) else {
        return;
    };
    let timer_token = token.clone();
    let target = format!("[{device}] {bundle}");
    let timeout_target = target.clone();
    crate::plugins::app_owner().run(|| {
        nsh_core::prelude::set_timeout(timeout, move || {
            if !peek(|s| owns_stop(s, id, &timer_token)) {
                return;
            }
            timer_token.store(true, Ordering::Release);
            let notice = format!(
                "{timeout_target} · {}",
                nsh_core::t!("run_output.stop_timeout")
            );
            change(|s| {
                if let Some(run) = s.get_mut(id) {
                    run.stopping = None;
                    run.close_after_stop = false;
                    run.append(&notice);
                }
            });
            if !build_busy() && selected() == Some(id) {
                set_status_custom(notice);
            }
        });
    });
    let service = app_services().device;
    let worker_token = token.clone();
    let endpoint = (device.clone(), bundle.clone());
    crate::plugins::background_task(
        move |_| {
            service
                .stop_run_if_current(&endpoint.0, &endpoint.1, pid, identity, &worker_token)
                .map_err(|error| error.to_string())
        },
        move |answer| {
            if !peek(|s| owns_stop(s, id, &token)) {
                return;
            }
            if matches!(answer, Ok(true)) {
                super::super::build::stopped(&device, &bundle);
            }
            let status = match &answer {
                Err(error) => format!("{} · {error}", nsh_core::t!("health.failed")),
                Ok(true) => format!("aa force-stop · {}", nsh_core::t!("debugger.stopped")),
                Ok(false) => nsh_core::t!("run_tabs.replaced"),
            };
            let notice = format!("{target} · {status}");
            let visible = change(|s| {
                let visible = s.active == Some(id);
                let Some(run) = s.get_mut(id) else {
                    return false;
                };
                run.stopping = None;
                run.append(&notice);
                let close = std::mem::take(&mut run.close_after_stop);
                if answer.is_ok() {
                    run.release();
                    if close {
                        s.remove(id);
                    }
                }
                s.trim();
                visible
            });
            if !build_busy() && visible {
                set_status_custom(notice);
            }
        },
    );
}
