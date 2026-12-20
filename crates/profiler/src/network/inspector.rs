//! Assemble ArkJS Network domain notifications without blocking the UI or
//! exposing protocol payloads beyond the capture worker.
use super::{number, preview, url};
use open_deveco_core::{
    CoreError, CoreResult, InspectorNetwork, InspectorPacket, NetworkCapture,
    NetworkCaptureEntry as Entry, NetworkPhase as Phase, NetworkPhaseKind as Kind,
};
use serde_json::Value;
use std::{
    collections::{BTreeMap, VecDeque},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread,
};

mod timing;

const MAX_REQUESTS: usize = 256;

#[derive(Default)]
struct Inbox {
    changes: BTreeMap<u64, Entry>,
    failure: Option<CoreError>,
}

struct Capture {
    inbox: Arc<Mutex<Inbox>>,
    cancel: Arc<AtomicBool>,
}
impl Drop for Capture {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Release);
    }
}
impl NetworkCapture for Capture {
    fn drain(&self) -> CoreResult<Vec<Entry>> {
        let mut state = self.inbox.lock().unwrap();
        if state.changes.is_empty()
            && let Some(e) = state.failure.take()
        {
            return Err(e);
        }
        Ok(std::mem::take(&mut state.changes).into_values().collect())
    }
}

pub(crate) fn capture(
    mut transport: Box<dyn InspectorNetwork>,
    cancel: Arc<AtomicBool>,
) -> CoreResult<Arc<dyn NetworkCapture>> {
    let inbox = Arc::new(Mutex::new(Inbox::default()));
    let handle = Arc::new(Capture {
        inbox: inbox.clone(),
        cancel: cancel.clone(),
    });
    thread::Builder::new()
        .name("arkjs-network".into())
        .spawn(move || {
            let mut session = Session::default();
            while !cancel.load(Ordering::Acquire) {
                let result = transport.poll().and_then(|packet| {
                    if let Some(packet) = packet {
                        session.apply(packet, &mut *transport, &mut |id, entry| {
                            let mut inbox = inbox.lock().unwrap();
                            inbox.changes.insert(id, entry.clone());
                            if inbox.changes.len() > MAX_REQUESTS {
                                inbox.changes.pop_first();
                            }
                        })?;
                    }
                    Ok(())
                });
                if let Err(e) = result {
                    inbox.lock().unwrap().failure = Some(e);
                    break;
                }
            }
            // All socket, device and forwarding cleanup happens on this worker.
        })
        .map_err(|e| CoreError::ProcessFailed(e.to_string()))?;
    Ok(handle)
}

struct Request {
    id: u64,
    remote: String,
    entry: Entry,
    received: Option<u64>,
}

impl Request {
    fn new(id: u64, remote: String, at: u64, request: &Value) -> Option<Self> {
        let method = request["method"].as_str()?.to_ascii_uppercase();
        if method.is_empty()
            || method.len() > 24
            || !method.bytes().all(|c| c.is_ascii_uppercase() || c == b'-')
        {
            return None;
        }
        let raw = request["url"].as_str()?;
        if raw.len() > 16 * 1024 {
            return None;
        }
        let entry = Entry {
            request_id: Some(id),
            start_ms: at,
            method,
            url: url(raw)?,
            request_headers: preview(&request["headers"], true),
            request_body: preview(&request["postData"], false),
            ..Default::default()
        };
        Some(Self {
            id,
            remote,
            entry,
            received: None,
        })
    }

    fn elapsed(&mut self, at: u64) {
        let duration = at.saturating_sub(self.entry.start_ms);
        let e = &mut self.entry;
        e.duration_ms = e.duration_ms.max(duration);
        if let Some(start) = self.received {
            e.phases.retain(|p| p.kind != Kind::Download);
            timing::push(&mut e.phases, Kind::Download, start, e.duration_ms);
        }
    }

    fn response(&mut self, response: &Value, at: u64) {
        self.elapsed(at);
        let e = &mut self.entry;
        if let Some(status) = status(&response["status"]) {
            e.status = status;
        }
        if !response["headers"].is_null() && e.response_headers.is_empty() {
            e.response_headers = preview(&response["headers"], true);
        }
        if !response["requestHeaders"].is_null() {
            e.request_headers = preview(&response["requestHeaders"], true);
        }
        self.received = Some(timing::response(e, &response["timing"]));
        self.elapsed(at);
    }
}

fn status(v: &Value) -> Option<u16> {
    u16::try_from(number(v)?)
        .ok()
        .filter(|s| (100..600).contains(s))
}

#[derive(Default)]
struct Session {
    next: u64,
    rows: VecDeque<Request>,
    // CDP permits ExtraInfo to precede the corresponding request event.
    early: BTreeMap<String, String>,
}

impl Session {
    fn apply(
        &mut self,
        packet: InspectorPacket,
        transport: &mut dyn InspectorNetwork,
        publish: &mut dyn FnMut(u64, &Entry),
    ) -> CoreResult<()> {
        let event = match packet {
            InspectorPacket::Event(v) => v,
            InspectorPacket::Body {
                request_id,
                response,
                content,
            } => {
                if let Some(row) = self.rows.iter_mut().find(|r| r.id == request_id) {
                    let body = preview(&Value::String(content), false);
                    if response {
                        row.entry.response_body = body;
                    } else {
                        row.entry.request_body = body;
                    }
                    publish(row.id, &row.entry);
                }
                return Ok(());
            }
        };
        let method = event["method"].as_str().unwrap_or_default();
        let p = &event["params"];
        let id = match &p["requestId"] {
            Value::String(v) if !v.is_empty() && v.len() <= 256 => v.clone(),
            Value::Number(n) => n.to_string(),
            _ => return Ok(()),
        };
        let timestamp = timing::millis(&p["timestamp"]);
        let previous = self.rows.iter_mut().rev().find(|r| r.remote == id);
        if method == "Network.requestWillBeSent" {
            let Some(at) = timestamp else { return Ok(()) };
            if let Some(row) = previous {
                if !row.entry.complete {
                    if p["redirectResponse"].is_object() {
                        row.response(&p["redirectResponse"], at);
                    } else {
                        row.elapsed(at);
                    }
                    row.entry.complete = true;
                    publish(row.id, &row.entry);
                }
                // Redirect hops reuse requestId. A late body still references
                // its original local row and cannot overwrite the new one.
                row.remote.clear();
            }
            self.next += 1;
            let request = &p["request"];
            let extra = self.early.remove(&id);
            let Some(mut row) = Request::new(self.next, id.clone(), at, request) else {
                return Ok(());
            };
            if let Some(headers) = extra {
                row.entry.request_headers = headers;
            }
            publish(row.id, &row.entry);
            if request["hasPostData"] == true && request["postData"].is_null() {
                transport.fetch_body(&id, row.id, false)?;
            }
            self.rows.push_back(row);
            if self.rows.len() > MAX_REQUESTS {
                self.rows.pop_front();
            }
            return Ok(());
        }
        let Some(row) = previous else {
            if method == "Network.requestWillBeSentExtraInfo" {
                self.early.insert(id, preview(&p["headers"], true));
                if self.early.len() > MAX_REQUESTS {
                    self.early.pop_first();
                }
            }
            return Ok(());
        };
        let at =
            timestamp.unwrap_or_else(|| row.entry.start_ms.saturating_add(row.entry.duration_ms));
        match method {
            "Network.requestWillBeSentExtraInfo" => {
                row.entry.request_headers = preview(&p["headers"], true)
            }
            "Network.responseReceivedExtraInfo" => {
                row.entry.response_headers = preview(&p["headers"], true);
                if let Some(code) = status(&p["statusCode"]) {
                    row.entry.status = code;
                }
            }
            _ if row.entry.complete => return Ok(()),
            "Network.responseReceived" => row.response(&p["response"], at),
            "Network.dataReceived" => row.elapsed(at),
            "Network.loadingFinished" | "Network.loadingFailed" => {
                row.elapsed(at);
                row.entry.complete = true;
                if method == "Network.loadingFailed" {
                    // Do not echo arbitrary failure messages containing private URLs.
                    row.entry.error = p["errorText"]
                        .as_str()
                        .filter(|s| {
                            !s.is_empty()
                                && s.len() < 128
                                && s.bytes()
                                    .all(|c| c.is_ascii_alphanumeric() || b"._:-".contains(&c))
                        })
                        .unwrap_or("ERR_FAILED")
                        .into();
                } else if row.entry.method != "HEAD" && !matches!(row.entry.status, 204 | 205 | 304)
                {
                    transport.fetch_body(&id, row.id, true)?;
                }
            }
            _ => return Ok(()),
        }
        publish(row.id, &row.entry);
        Ok(())
    }
}

#[cfg(test)]
mod tests;
