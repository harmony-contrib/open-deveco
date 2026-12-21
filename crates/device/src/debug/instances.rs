//! Worker VMs share the process PID. Only the process's Ark Connect Server
//! can advertise their thread ids; track-jpid does not contain thread data.
use crate::hdc;
use open_deveco_core::{ArkDebugTarget, CoreError, CoreResult, ToolchainSettings};
use serde::Deserialize;
use std::{
    collections::BTreeMap,
    io::ErrorKind,
    net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream},
    sync::{Arc, Mutex, Weak, atomic::AtomicBool},
    thread::{self, JoinHandle},
    time::Duration,
};
use tokio_tungstenite::tungstenite::{
    Error, Message, client::client_with_config, protocol::WebSocketConfig,
};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Notification {
    #[serde(rename = "type")]
    event: String,
    instance_id: u32,
    tid: u32,
    name: String,
    language: Option<String>,
    pid: Option<u32>,
}

#[derive(Default)]
pub(super) struct Instances(Mutex<BTreeMap<u32, (u32, &'static str)>>);

impl Instances {
    fn receive(&self, pid: u32, message: &str) {
        let Ok(event) = serde_json::from_str::<Notification>(message) else {
            return;
        };
        if event.pid.is_some_and(|n| n != pid)
            || event.language.is_some_and(|s| s != "ets")
            || event.tid <= 1
            || event.tid == pid
            || event.tid > i32::MAX as u32
        {
            return;
        }
        let mut entries = self.0.lock().unwrap();
        match event.event.as_str() {
            "addInstance" => {
                let name = event.name.to_ascii_lowercase();
                let role = if name.contains("taskpool") {
                    "taskpool"
                } else if name.contains("worker") {
                    "worker"
                } else {
                    "instance"
                };
                // An old destroy notification must not evict a new VM on a reused TID.
                entries.retain(|_, (tid, _)| *tid != event.tid);
                if entries.len() < 256 || entries.contains_key(&event.instance_id) {
                    entries.insert(event.instance_id, (event.tid, role));
                }
            }
            "destroyInstance"
                if entries
                    .get(&event.instance_id)
                    .is_some_and(|(tid, _)| *tid == event.tid) =>
            {
                entries.remove(&event.instance_id);
            }
            _ => {}
        }
    }

    pub(super) fn extend(&self, process: &ArkDebugTarget, targets: &mut Vec<ArkDebugTarget>) {
        targets.extend(
            self.0
                .lock()
                .unwrap()
                .values()
                .map(|&(tid, role)| ArkDebugTarget {
                    pid: process.pid,
                    instance_id: Some(tid),
                    process_name: process.process_name.clone(),
                    kind: role.into(),
                }),
        );
    }

    pub(super) fn watch(
        self: &Arc<Self>,
        tc: ToolchainSettings,
        id: String,
        pid: u32,
    ) -> CoreResult<JoinHandle<()>> {
        let live = Arc::downgrade(self);
        thread::Builder::new()
            .name("ark-instances".into())
            .spawn(move || {
                let outcome = observe(&tc, &id, pid, &live);
                if let Some(store) = live.upgrade() {
                    store.0.lock().unwrap().clear();
                    if let Err(e) = outcome {
                        // The process debugger is still available on older runtimes.
                        log::warn!("Ark instance discovery unavailable for PID {pid}: {e}");
                    }
                }
            })
            .map_err(failed)
    }
}

fn failed(reason: impl std::fmt::Display) -> CoreError {
    CoreError::ProcessFailed(format!("Ark Connect Server: {reason}"))
}

fn observe(tc: &ToolchainSettings, id: &str, pid: u32, live: &Weak<Instances>) -> CoreResult<()> {
    let address = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
        .and_then(|s| s.local_addr())
        .map_err(failed)?;
    let local = format!("tcp:{}", address.port());
    let remote = format!("ark:{pid}@arkchannel");
    if live.strong_count() == 0 {
        return Ok(());
    }
    let run = |args: &[&str]| {
        hdc::run_cancellable(
            tc,
            id,
            args,
            &AtomicBool::new(false),
            Duration::from_secs(2),
        )
    };
    run(&["fport", &local, &remote])?;
    let result = stream(address, pid, live);
    if let Some(store) = live.upgrade() {
        store.0.lock().unwrap().clear();
    }
    if let Err(e) = run(&["fport", "rm", &local, &remote]) {
        log::warn!("Cannot release Ark Connect Server forward: {e}");
    }
    result
}

fn stream(address: SocketAddr, pid: u32, live: &Weak<Instances>) -> CoreResult<()> {
    if live.strong_count() == 0 {
        return Ok(());
    }
    let timeout = Duration::from_secs(1);
    let tcp = TcpStream::connect_timeout(&address, timeout).map_err(failed)?;
    tcp.set_read_timeout(Some(timeout)).map_err(failed)?;
    tcp.set_write_timeout(Some(timeout)).map_err(failed)?;
    let config = WebSocketConfig::default()
        .max_message_size(Some(65536))
        .max_frame_size(Some(65536));
    let (mut socket, _) =
        client_with_config(format!("ws://{address}/"), tcp, Some(config)).map_err(failed)?;
    socket
        .get_mut()
        .set_read_timeout(Some(Duration::from_millis(100)))
        .map_err(failed)?;
    if live.strong_count() > 0 {
        socket
            .send(Message::Text("connected".into()))
            .map_err(failed)?;
    }
    while live.strong_count() > 0 {
        match socket.read() {
            Ok(Message::Text(payload)) => {
                if let Some(store) = live.upgrade() {
                    store.receive(pid, &payload);
                }
            }
            Ok(Message::Close(_)) | Err(Error::ConnectionClosed) => break,
            Ok(_) => {}
            Err(Error::Io(e))
                if matches!(e.kind(), ErrorKind::TimedOut | ErrorKind::WouldBlock) => {}
            Err(e) => return Err(failed(e)),
        }
    }
    let _ = socket.close(None);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn connect_server_events_use_thread_not_instance_id() {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let address = listener.local_addr().unwrap();
        let server = thread::spawn(move || {
            let (tcp, _) = listener.accept().unwrap();
            let mut peer = tokio_tungstenite::tungstenite::accept(tcp).unwrap();
            assert_eq!(peer.read().unwrap(), Message::Text("connected".into()));
            for event in [
                r#"{"type":"addInstance","tid":10,"instanceId":0,"name":"PandaDebugger"}"#,
                r#"{"type":"addInstance","tid":12,"instanceId":3,"name":"Worker","language":"ets"}"#,
                r#"{"type":"addInstance","tid":12,"instanceId":7,"name":"Worker"}"#,
                r#"{"type":"destroyInstance","tid":12,"instanceId":3,"name":"Worker"}"#,
                r#"{"type":"addInstance","tid":11,"instanceId":9,"name":"TaskPool"}"#,
                r#"{"type":"addInstance","tid":16,"instanceId":10,"name":"Worker","pid":900}"#,
                r#"{"type":"addInstance","tid":17,"instanceId":16,"name":"Worker","language":"cj"}"#,
                r#"{"type":"addInstance","instanceId":1,"name":"Worker"}"#,
            ] {
                peer.send(Message::Text(event.into())).unwrap();
            }
            peer.close(None).unwrap();
        });
        let store = Arc::new(Instances::default());
        stream(address, 10, &Arc::downgrade(&store)).unwrap();
        server.join().unwrap();
        let p = ArkDebugTarget {
            pid: 10,
            instance_id: None,
            process_name: "org.app".into(),
            kind: "main".into(),
        };
        let mut targets = Vec::new();
        store.extend(&p, &mut targets);
        assert_eq!(targets.len(), 2);
        assert_eq!(targets[0].remote(), "ark:10@12@Debugger");
        assert_eq!(targets[0].kind, "worker");
        assert_eq!(targets[1].kind, "taskpool");
        store.receive(
            10,
            r#"{"type":"destroyInstance","tid":12,"instanceId":7,"name":"Worker"}"#,
        );
        assert_eq!(store.0.lock().unwrap().len(), 1);
    }
}
