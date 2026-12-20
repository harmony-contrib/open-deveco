//! UI drains are memory-only. Replace both the source and its pending rows
//! when the user changes the active HiLog device.
use super::*;
use std::{
    collections::VecDeque,
    sync::{Arc, Mutex, MutexGuard},
    time::{Duration, Instant},
};

// Count and byte caps are independent: a hidden pane receiving long lines
// must not accumulate a message-sized allocation for each row in the ring.
fn keep_latest<T>(queue: &mut VecDeque<T>, rows: usize, size: impl Fn(&T) -> usize) {
    let mut bytes = 0;
    let keep = queue
        .iter()
        .rev()
        .take(rows)
        .take_while(|item| {
            bytes += size(item);
            bytes <= crate::MAX_MESSAGE as usize
        })
        .count();
    queue.drain(..queue.len() - keep);
}

#[derive(Default)]
struct Inbox {
    epoch: u64,
    stream: Option<u64>,
    webview_until: Option<Instant>,
    polling: bool,
    logs: VecDeque<HiLogEntry>,
    messages: VecDeque<String>,
}

impl Inbox {
    fn receive(&mut self, stream: Option<u64>, batch: Batch) {
        if stream.is_some() && self.stream == stream {
            self.logs.extend(batch.logs);
            keep_latest(&mut self.logs, 2000, |entry| {
                entry.raw.len()
                    + entry.tag.len()
                    + entry.message.len()
                    + entry.domain.len()
                    + entry.timestamp.len()
            });
        }
        self.messages.extend(batch.messages);
        keep_latest(&mut self.messages, 128, String::len);
    }

    fn reset(&mut self) {
        *self = Self {
            epoch: self.epoch.wrapping_add(1),
            ..Default::default()
        };
    }
}

#[derive(Default)]
pub(crate) struct Devices {
    // Serialize start/stop calls on their background jobs. Never hold this
    // lock for a UI drain or for a disconnect.
    control: Mutex<()>,
    inbox: Arc<Mutex<Inbox>>,
}

impl Devices {
    fn lock(&self) -> MutexGuard<'_, Inbox> {
        self.inbox.lock().unwrap_or_else(|e| e.into_inner())
    }
    pub(super) fn control(&self) -> MutexGuard<'_, ()> {
        self.control.lock().unwrap_or_else(|e| e.into_inner())
    }
    pub(super) fn epoch(&self) -> u64 {
        self.lock().epoch
    }
    pub(super) fn active(&self) -> Option<(u64, u64)> {
        let inbox = self.lock();
        inbox.stream.map(|stream| (inbox.epoch, stream))
    }
    pub(super) fn stopped(&self, epoch: u64) {
        let mut state = self.lock();
        if state.epoch == epoch {
            state.stream = None;
            state.logs.clear();
        }
    }
    pub(crate) fn disconnect(&self) {
        self.lock().reset()
    }
    pub(super) fn logs(&self) -> Vec<HiLogEntry> {
        self.lock().logs.drain(..).collect()
    }
    pub(super) fn messages(&self) -> Vec<String> {
        self.lock().messages.drain(..).collect()
    }

    pub(super) fn read(
        &self,
        connection: &Arc<Connection>,
        epoch: u64,
        stream: Option<u64>,
    ) -> CoreResult<()> {
        let mut state = self.lock();
        if state.epoch != epoch {
            return Err(failed("Development node changed"));
        }
        if let Some(stream) = stream {
            state.stream = Some(stream);
            state.logs.clear();
        } else {
            // Match the desktop's bounded WebView launch discovery.
            state.webview_until = Some(Instant::now() + Duration::from_secs(120));
        }
        if state.polling {
            return Ok(());
        }
        let source = Arc::downgrade(&self.inbox);
        let node = Arc::downgrade(connection);
        std::thread::Builder::new()
            .name("companion-hilog".into())
            .spawn(move || {
                while let (Some(inbox), Some(connection)) = (source.upgrade(), node.upgrade()) {
                    let stream = {
                        let mut current = inbox.lock().unwrap_or_else(|e| e.into_inner());
                        if current.epoch != epoch {
                            break;
                        }
                        if current.stream.is_none()
                            && current
                                .webview_until
                                .is_none_or(|end| Instant::now() >= end)
                        {
                            current.polling = false;
                            break;
                        }
                        current.stream
                    };
                    let result = connection.device_request::<Batch>(&Request::Poll { stream });
                    let mut current = inbox.lock().unwrap_or_else(|e| e.into_inner());
                    if current.epoch != epoch {
                        break;
                    }
                    match result {
                        Ok(data) => current.receive(stream, data),
                        Err(_) if current.stream != stream => continue,
                        Err(_) => {
                            current
                                .messages
                                .push_back("Companion device stream disconnected".into());
                            current.polling = false;
                            break;
                        }
                    }
                    drop(current);
                    std::thread::sleep(Duration::from_millis(if stream.is_some() {
                        100
                    } else {
                        500
                    }));
                }
            })
            .map_err(|_| {
                state.stream = None;
                failed("Cannot start companion device reader")
            })?;
        state.polling = true;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use open_deveco_core::HiLogLevel;

    #[test]
    fn hidden_panes_keep_complete_recent_entries_within_both_limits() {
        let limit = crate::MAX_MESSAGE as usize;
        let mut lengths = VecDeque::from([2, limit - 1, 1]);
        keep_latest(&mut lengths, 3, |len| *len);
        assert_eq!(lengths, [limit - 1, 1]);
        keep_latest(&mut lengths, 1, |len| *len);
        assert_eq!(lengths, [1]);
    }

    #[test]
    fn old_poll_results_cannot_be_misattributed_to_another_device() {
        let devices = Devices::default();
        devices.lock().stream = Some(2);
        let batch = || Batch {
            logs: vec![HiLogEntry {
                timestamp: String::new(),
                pid: 123,
                tid: 456,
                level: HiLogLevel::Info,
                domain: String::new(),
                tag: "test".into(),
                message: "event".into(),
                raw: "raw".into(),
            }],
            messages: Vec::new(),
        };
        devices.lock().receive(Some(1), batch());
        assert!(devices.logs().is_empty());
        devices.lock().receive(Some(2), batch());
        assert_eq!(devices.logs()[0].pid, 123);
        assert!(devices.logs().is_empty());
        let epoch = devices.epoch();
        devices.lock().receive(Some(2), batch());
        devices.disconnect();
        assert_ne!(epoch, devices.epoch());
        assert!(devices.active().is_none());
        assert!(devices.logs().is_empty());
    }
}
