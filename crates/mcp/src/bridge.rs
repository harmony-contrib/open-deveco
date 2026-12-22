//! Exchange immutable snapshots and one-shot approvals with the owning window.
use open_deveco_core::mcp::{Approval, Audit, EditorHandler, EditorRequest, Outcome, View};
use serde_json::Value;
use std::sync::{
    Mutex,
    atomic::{AtomicBool, AtomicU64, Ordering},
    mpsc::{self, RecvTimeoutError, Sender},
};
use std::{
    collections::VecDeque,
    time::{Duration, Instant},
};

#[derive(Default)]
struct Inbox {
    audit: VecDeque<Audit>,
    pending: Option<(Approval, Sender<bool>)>,
    requests: VecDeque<Sender<View>>,
    editor: Option<(EditorRequest, Sender<Result<String, String>>)>,
}
#[derive(Default)]
pub(crate) struct Bridge {
    pub interactive: bool,
    pub stopped: AtomicBool,
    inbox: Mutex<Inbox>,
}

impl Bridge {
    pub fn interactive() -> Self {
        Self {
            interactive: true,
            ..Self::default()
        }
    }
    pub fn stop(&self) {
        self.stopped.store(true, Ordering::Release);
        let mut box_ = self.inbox.lock().unwrap();
        box_.pending = None;
        box_.requests.clear();
        box_.editor = None;
    }
    pub fn poll(&self, mut view: impl FnMut() -> View) -> (Option<Approval>, Vec<Audit>) {
        let mut inbox = self.inbox.lock().unwrap();
        let pending = inbox.pending.as_ref().map(|(p, _)| p.clone());
        let audit = inbox.audit.drain(..).collect();
        let requests = std::mem::take(&mut inbox.requests);
        drop(inbox);
        for sender in requests {
            let _ = sender.send(view());
        }
        (pending, audit)
    }
    pub fn poll_editor(&self, handle: &mut EditorHandler<'_>) {
        let job = self.inbox.lock().unwrap().editor.take();
        if let Some((request, tx)) = job
            && !self.stopped.load(Ordering::Acquire)
        {
            let _ = tx.send(handle(request));
        }
    }

    // Approved writes are serialized by Server::action. Cancel by taking
    // the pending request back before the UI can observe it. Once the UI
    // claims a write, wait for its definitive result instead of retrying it.
    pub fn editor(&self, request: EditorRequest, cancel: &AtomicBool) -> Result<String, String> {
        let (tx, rx) = mpsc::channel();
        {
            let mut inbox = self.inbox.lock().unwrap();
            if !self.interactive
                || self.stopped.load(Ordering::Acquire)
                || cancel.load(Ordering::Acquire)
                || inbox.editor.is_some()
            {
                return Err("Editor unavailable".into());
            }
            inbox.editor = Some((request, tx));
        }
        let start = Instant::now();
        loop {
            match rx.recv_timeout(Duration::from_millis(50)) {
                Ok(value) => return value,
                Err(RecvTimeoutError::Disconnected) => return Err("Editor disconnected".into()),
                Err(RecvTimeoutError::Timeout) => {}
            }
            if (cancel.load(Ordering::Acquire) || start.elapsed() > Duration::from_secs(3))
                && self.inbox.lock().unwrap().editor.take().is_some()
            {
                return Err("Editor request cancelled or timed out".into());
            }
        }
    }

    pub fn decide(&self, id: u64, permit: bool) {
        let mut inbox = self.inbox.lock().unwrap();
        if inbox.pending.as_ref().is_some_and(|(p, _)| p.id == id)
            && let Some((_, sender)) = inbox.pending.take()
        {
            let _ = sender.send(permit);
        }
    }
    pub fn ask(&self, tool: &'static str, args: &Value, cancel: &AtomicBool) -> bool {
        if !self.interactive {
            return false;
        }
        let (tx, rx) = mpsc::channel();
        // A late button click must never approve another window or a restarted server.
        static NEXT_APPROVAL: AtomicU64 = AtomicU64::new(1);
        let id = NEXT_APPROVAL.fetch_add(1, Ordering::Relaxed);
        {
            let mut inbox = self.inbox.lock().unwrap();
            if inbox.pending.is_some() || self.stopped.load(Ordering::Acquire) {
                return false;
            }
            // Never truncate preview text. Escape controls and direction overrides.
            let details = args
                .to_string()
                .chars()
                .flat_map(|ch| match ch {
                    '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{200b}'..='\u{200f}' => {
                        ch.escape_unicode().collect::<Vec<_>>()
                    }
                    _ => vec![ch],
                })
                .collect();
            inbox.pending = Some((Approval { id, tool, details }, tx));
        }
        let started = Instant::now();
        while started.elapsed() < Duration::from_secs(60) && !cancel.load(Ordering::Acquire) {
            match rx.recv_timeout(Duration::from_millis(100)) {
                Ok(answer) => return answer,
                Err(RecvTimeoutError::Disconnected) => return false,
                Err(RecvTimeoutError::Timeout) => {}
            }
        }
        self.decide(id, false);
        false
    }
    pub fn snapshot(&self) -> Result<View, String> {
        if !self.interactive {
            return Ok(View::default());
        }
        let (tx, rx) = mpsc::channel();
        {
            let mut inbox = self.inbox.lock().unwrap();
            if self.stopped.load(Ordering::Acquire) || inbox.requests.len() >= 8 {
                return Err("Workspace unavailable".into());
            }
            inbox.requests.push_back(tx);
        }
        rx.recv_timeout(Duration::from_secs(3))
            .map_err(|_| "IDE did not provide a current workspace snapshot".into())
    }
    pub fn audit(&self, tool: &'static str, args: &Value, elapsed: Duration, outcome: Outcome) {
        // Record only schema keys and byte counts, never client strings, command output or source.
        let arguments = args
            .as_object()
            .into_iter()
            .flatten()
            .filter(|(k, _)| crate::catalog::find(tool).is_some_and(|spec| spec.known(k)))
            .map(|(key, v)| format!("{key} ({} B)", v.to_string().len()))
            .collect::<Vec<_>>()
            .join(", ");
        let elapsed_ms = elapsed.as_millis() as u64;
        log::info!("MCP {tool} ({arguments}) {outcome:?}, {elapsed_ms} ms");
        if self.interactive {
            let mut inbox = self.inbox.lock().unwrap();
            if inbox.audit.len() >= 100 {
                inbox.audit.pop_front();
            }
            inbox.audit.push_back(Audit {
                tool,
                arguments,
                elapsed_ms,
                outcome,
            });
        }
    }
}
