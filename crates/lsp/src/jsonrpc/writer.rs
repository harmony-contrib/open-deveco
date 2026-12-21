//! One bounded FIFO per subprocess. A stopped reader cannot block document
//! edits, hold up server replies, or accumulate unbounded revisions.
use std::process::ChildStdin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::thread;

use open_deveco_core::{CoreError, CoreResult};
use serde_json::Value;

use super::{Pending, events::Notification, write_lsp_frame};

enum Message {
    Frame(Value),
    Notify(Notification),
}

#[derive(Clone)]
pub(super) struct Writer {
    queue: mpsc::SyncSender<Message>,
    closed: Arc<AtomicBool>,
}

impl Writer {
    pub(super) fn new(mut stdin: ChildStdin, pending: Pending) -> Self {
        let (queue, messages) = mpsc::sync_channel(128);
        let closed = Arc::new(AtomicBool::new(false));
        let stopped = Arc::clone(&closed);
        thread::spawn(move || {
            for message in messages {
                if stopped.load(Ordering::Acquire) {
                    break;
                }
                let result = match message {
                    Message::Frame(frame) => write_lsp_frame(&mut stdin, &frame),
                    Message::Notify(job) => job.write(&mut stdin),
                };
                if let Err(err) = result {
                    log::warn!("LSP writer error: {err}");
                    break;
                }
            }
            stopped.store(true, Ordering::Release);
            pending.lock().unwrap_or_else(|e| e.into_inner()).clear();
        });
        Self { queue, closed }
    }

    pub(super) fn send(&self, message: Value) -> CoreResult<()> {
        self.enqueue(Message::Frame(message))
    }

    pub(super) fn notify(&self, notification: Notification) -> CoreResult<()> {
        self.enqueue(Message::Notify(notification))
    }

    fn enqueue(&self, message: Message) -> CoreResult<()> {
        if self.closed.load(Ordering::Acquire) {
            return Err(CoreError::ProcessFailed("LSP connection closed".into()));
        }
        if let Err(err) = self.queue.try_send(message) {
            // Dropping an incremental edit invalidates all later ranges. Retire
            // this transport instead of sending further edits against stale text.
            self.close();
            return Err(CoreError::ProcessFailed(format!("LSP output queue: {err}")));
        }
        Ok(())
    }

    pub(super) fn close(&self) {
        self.closed.store(true, Ordering::Release);
    }
}
