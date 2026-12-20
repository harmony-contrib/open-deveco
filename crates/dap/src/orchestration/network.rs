//! A dedicated, read-only Network domain on one debuggable application.
//! The Inspector port is exclusive with CPU, heap and interactive debugging.
use super::{DapManager, DeviceService, Group, invalid};
use crate::cdp_bridge::CdpClient;
use base64::{Engine, engine::general_purpose::STANDARD};
use open_deveco_core::{CoreError, CoreResult, InspectorNetwork, InspectorPacket};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};

type Key = (String, u32);

struct Recording {
    client: Arc<CdpClient>,
    network: bool,
    _resources: Group,
}
impl Drop for Recording {
    fn drop(&mut self) {
        if self.network {
            // On a disconnected or unsupported target there may never be a
            // reply. Send disable before the close frame without waiting.
            if let Ok((id, _)) = self.client.dispatch(1, "Network.disable", json!({})) {
                self.client.discard(id);
            }
        }
        self.client.close();
    }
}

#[derive(Default, Clone)]
pub(crate) struct Recordings(Arc<Mutex<HashMap<Key, Recording>>>);
pub(super) struct Reservation {
    registry: Recordings,
    key: Key,
}
impl Drop for Reservation {
    fn drop(&mut self) {
        let mut recordings = self.registry.0.lock().unwrap();
        // Keep the key locked until detach has completed.
        drop(recordings.remove(&self.key));
    }
}
impl Recordings {
    pub(super) fn close(&self) {
        self.0.lock().unwrap().clear();
    }
    pub(super) fn bind(
        &self,
        id: &str,
        pid: u32,
        client: Arc<CdpClient>,
        resources: Group,
        network: bool,
    ) -> Reservation {
        let key = (id.to_owned(), pid);
        self.0.lock().unwrap().insert(
            key.clone(),
            Recording {
                client,
                network,
                _resources: resources,
            },
        );
        Reservation {
            registry: self.clone(),
            key,
        }
    }
}

fn check(cancel: &AtomicBool) -> CoreResult<()> {
    if cancel.load(Ordering::Acquire) {
        return Err(invalid("Network inspection cancelled"));
    }
    Ok(())
}

fn running(device: &dyn DeviceService, id: &str, bundle: &str) -> CoreResult<u32> {
    let mut matches = device
        .list_processes(id)?
        .into_iter()
        .filter(|p| p.pid > 1 && p.bundle_name == bundle);
    match (matches.next(), matches.next()) {
        (Some(p), None) => Ok(p.pid),
        (None, _) => Err(invalid("Start the selected application before recording")),
        _ => Err(invalid("Multiple processes match the selected application")),
    }
}

fn verify(device: &dyn DeviceService, id: &str, bundle: &str) -> CoreResult<()> {
    if id.is_empty()
        || id.starts_with('-')
        || id.contains(char::is_whitespace)
        || !bundle.contains('.')
        || !bundle.starts_with(|c: char| c.is_ascii_alphabetic())
        || !bundle
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
    {
        return Err(invalid("Select a device and application bundle"));
    }
    let raw = device.exec_shell(id, &["bm", "dump", "-n", bundle])?;
    let info = raw
        .find('{')
        .and_then(|start| serde_json::from_str::<Value>(&raw[start..]).ok());
    if !info.is_some_and(|v| {
        v["applicationInfo"]["debug"] == true && v["applicationInfo"]["bundleName"] == bundle
    }) {
        return Err(invalid("Select a debuggable application"));
    }
    Ok(())
}

impl DapManager {
    pub(super) fn ensure_free(&self, id: &str, pid: u32) -> CoreResult<()> {
        if self
            .recordings
            .0
            .lock()
            .unwrap()
            .contains_key(&(id.to_owned(), pid))
        {
            return Err(invalid(
                "Stop the current ArkJS recording for this process first",
            ));
        }
        Ok(())
    }
    pub(crate) fn ark_network(
        &self,
        id: &str,
        bundle: &str,
        pid: Option<u32>,
        cancel: Arc<AtomicBool>,
    ) -> CoreResult<Box<dyn InspectorNetwork>> {
        check(&cancel)?;
        let shutdown = self.shutting_down.lock().unwrap();
        if *shutdown {
            return Err(invalid("Device debugger is shutting down"));
        }
        let device = self
            .device
            .as_ref()
            .ok_or_else(|| invalid("Device service required"))?;
        let app = bundle.split(':').next().unwrap_or_default();
        verify(&**device, id, app)?;
        check(&cancel)?;
        let current = running(&**device, id, bundle)?;
        if pid.is_some_and(|selected| selected != current) {
            return Err(invalid(
                "The selected process has changed. Select it again.",
            ));
        }
        let pid = current;
        let remote = self.profile_port(id, pid)?;
        check(&cancel)?;
        let mut group = Group::default();
        group.attach_ark(device, id, app.into())?;
        check(&cancel)?;
        let port = group.forward(device, id, remote)?;
        check(&cancel)?;
        if running(&**device, id, bundle)? != pid {
            return Err(invalid("The selected process restarted before recording"));
        }
        let (client, events) = CdpClient::connect_network(port)?;
        let reservation = self.recordings.bind(id, pid, client.clone(), group, true);
        check(&cancel)?;
        let (_, rx) = client.dispatch(
            1,
            "Network.enable",
            json!({
                "maxTotalBufferSize": 4 * 1024 * 1024,
                "maxResourceBufferSize": 64 * 1024,
                "maxPostDataSize": 64 * 1024
            }),
        )?;
        let start = Instant::now();
        loop {
            check(&cancel)?;
            match rx.recv_timeout(Duration::from_millis(50)) {
                Ok(Ok(_)) => break,
                Err(mpsc::RecvTimeoutError::Timeout)
                    if start.elapsed() < Duration::from_secs(5) =>
                {
                    continue;
                }
                _ => {
                    return Err(CoreError::ProcessFailed(
                        "ArkJS Inspector Network.enable unavailable. Use HiLog for instrumented applications.".into(),
                    ));
                }
            }
        }
        check(&cancel)?;
        Ok(Box::new(Subscription {
            client,
            events,
            pending: vec![],
            cancel,
            _reservation: reservation,
        }))
    }
}

struct Pending {
    id: i64,
    local: u64,
    response: bool,
    started: Instant,
    rx: mpsc::Receiver<CoreResult<Value>>,
}

struct Subscription {
    client: Arc<CdpClient>,
    events: mpsc::Receiver<Value>,
    pending: Vec<Pending>,
    cancel: Arc<AtomicBool>,
    _reservation: Reservation,
}

fn text(payload: &Value, response: bool) -> Option<String> {
    let content = payload[if response { "body" } else { "postData" }].as_str()?;
    let text = if payload["base64Encoded"] == true {
        String::from_utf8(STANDARD.decode(content).ok()?).ok()?
    } else {
        content.to_owned()
    };
    (!text
        .chars()
        .any(|c| c.is_control() && !c.is_ascii_whitespace()))
    .then_some(text)
}

impl InspectorNetwork for Subscription {
    fn poll(&mut self) -> CoreResult<Option<InspectorPacket>> {
        check(&self.cancel)?;
        for i in (0..self.pending.len()).rev() {
            let request = &self.pending[i];
            let result = match request.rx.try_recv() {
                Err(mpsc::TryRecvError::Empty)
                    if request.started.elapsed() < Duration::from_secs(3) =>
                {
                    continue;
                }
                Ok(Ok(v)) => text(&v, request.response),
                _ => None, // Body retrieval is optional (cache, CORS, unsupported method).
            };
            let req = self.pending.swap_remove(i);
            self.client.discard(req.id);
            if let Some(content) = result {
                return Ok(Some(InspectorPacket::Body {
                    request_id: req.local,
                    response: req.response,
                    content,
                }));
            }
        }
        match self.events.recv_timeout(Duration::from_millis(40)) {
            Ok(event) => Ok(Some(InspectorPacket::Event(event))),
            Err(mpsc::RecvTimeoutError::Timeout) => Ok(None),
            Err(mpsc::RecvTimeoutError::Disconnected) => Err(CoreError::ProcessFailed(
                "ArkJS Network stream closed or exceeded the capture limit".into(),
            )),
        }
    }
    fn fetch_body(&mut self, id: &str, request_id: u64, response: bool) -> CoreResult<()> {
        check(&self.cancel)?;
        if self.pending.len() >= 16 {
            // Keep events flowing when a backend doesn't implement body retrieval.
            return Ok(());
        }
        let method = if response {
            "Network.getResponseBody"
        } else {
            "Network.getRequestPostData"
        };
        let (id, rx) = self.client.dispatch(1, method, json!({"requestId":id}))?;
        self.pending.push(Pending {
            id,
            local: request_id,
            response,
            started: Instant::now(),
            rx,
        });
        Ok(())
    }
}

#[cfg(test)]
mod tests;
