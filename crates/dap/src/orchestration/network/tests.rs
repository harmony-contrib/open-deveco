use super::*;
use crate::cdp_bridge::{read_ws_frame, write_ws_frame};
use open_deveco_core::{DapService, DeviceInfo, DeviceProcessInfo};
use std::{
    io::{BufRead, BufReader, Write},
    net::{TcpListener, TcpStream},
    path::Path,
    thread,
};

const BUNDLE: &str = "org.example.app";

#[derive(Default)]
struct Device {
    release: bool,
    unsupported: bool,
    duplicate: bool,
    restarted: bool,
    calls: Mutex<Vec<String>>,
    server: Mutex<Option<thread::JoinHandle<()>>>,
}
impl Device {
    fn note(&self, s: &str) {
        self.calls.lock().unwrap().push(s.into());
    }
}
impl DeviceService for Device {
    fn name(&self) -> &'static str {
        "network test"
    }
    fn list_devices(&self) -> CoreResult<Vec<DeviceInfo>> {
        unreachable!()
    }
    fn install_package(&self, _: &str, _: &Path) -> CoreResult<()> {
        unreachable!()
    }
    fn list_processes(&self, id: &str) -> CoreResult<Vec<DeviceProcessInfo>> {
        assert_eq!(id, "test");
        let process = |pid, name: &str| DeviceProcessInfo {
            pid,
            bundle_name: name.into(),
            user: "test".into(),
        };
        let restarted = self.restarted && self.calls.lock().unwrap().iter().any(|s| s == "forward");
        let mut rows = vec![
            process(2, "org.example.app:other"),
            process(if restarted { 4 } else { 3 }, BUNDLE),
        ];
        if self.duplicate {
            rows.push(process(42, BUNDLE));
        }
        Ok(rows)
    }
    fn exec_shell(&self, id: &str, args: &[&str]) -> CoreResult<String> {
        assert_eq!(id, "test");
        if args == ["bm", "dump", "-n", BUNDLE] {
            return Ok(
                json!({"applicationInfo":{"bundleName": BUNDLE,"debug": !self.release}})
                    .to_string(),
            );
        }
        assert!(matches!(args, ["aa", "attach" | "detach", "-b", BUNDLE]));
        self.note(args[1]);
        Ok("success".into())
    }
    fn port_forward(&self, id: &str, local: &str, remote: &str) -> CoreResult<()> {
        assert_eq!(id, "test");
        assert_eq!(remote, "ark:3@Debugger");
        self.note("forward");
        if self.restarted {
            return Ok(());
        }
        let port = local.strip_prefix("tcp:").unwrap().parse::<u16>().unwrap();
        let listener = TcpListener::bind(("127.0.0.1", port)).unwrap();
        let unsupported = self.unsupported;
        *self.server.lock().unwrap() = Some(thread::spawn(move || {
            respond(listener.accept().unwrap().0, unsupported)
        }));
        Ok(())
    }
    fn remove_port_forward(&self, id: &str, _: &str, remote: &str) -> CoreResult<()> {
        assert_eq!(id, "test");
        assert_eq!(remote, "ark:3@Debugger");
        self.note("remove");
        Ok(())
    }
}

fn respond(socket: TcpStream, unsupported: bool) {
    socket
        .set_read_timeout(Some(Duration::from_secs(3)))
        .unwrap();
    let mut reader = BufReader::new(socket);
    loop {
        let mut line = String::new();
        assert!(reader.read_line(&mut line).unwrap() > 0);
        if line == "\r\n" {
            break;
        }
    }
    reader
        .get_mut()
        .write_all(b"HTTP/1.1 101 Switching Protocols\r\n\r\n")
        .unwrap();
    for method in [
        "Network.enable",
        "Network.getResponseBody",
        "Network.disable",
    ] {
        if unsupported && method == "Network.getResponseBody" {
            continue;
        }
        let (opcode, data) = read_ws_frame(&mut reader).unwrap().unwrap();
        assert_eq!(opcode, 1);
        let msg: Value = serde_json::from_slice(&data).unwrap();
        assert_eq!(msg["method"], method);
        let result = match method {
            "Network.enable" if unsupported => {
                let error =
                    json!({"id":msg["id"],"error":{"message":"unknown method","code":-32601}});
                write_ws_frame(reader.get_mut(), 1, &serde_json::to_vec(&error).unwrap()).unwrap();
                continue;
            }
            "Network.enable" => {
                // Event and command replies share one socket and may interleave.
                for notification in ["Debugger.paused", "Network.loadingFinished"] {
                    let event = json!({"method":notification,"params":{"requestId":"abc"}});
                    write_ws_frame(reader.get_mut(), 1, &serde_json::to_vec(&event).unwrap())
                        .unwrap();
                }
                json!({})
            }
            "Network.getResponseBody" => {
                assert_eq!(msg["params"]["requestId"], "abc");
                json!({"base64Encoded":true,"body":STANDARD.encode("hello")})
            }
            _ => return,
        };
        let reply = json!({"id":msg["id"],"result":result});
        write_ws_frame(reader.get_mut(), 1, &serde_json::to_vec(&reply).unwrap()).unwrap();
    }
}

#[test]
fn network_enables_only_the_selected_process_and_releases_it_on_cancel() {
    let device = Arc::new(Device::default());
    let manager = DapManager::with_device(device.clone());
    let cancel = Arc::new(AtomicBool::new(false));
    assert!(
        manager
            .subscribe_network("test", BUNDLE, Some(8), cancel.clone())
            .is_err()
    );
    let mut session = manager
        .subscribe_network("test", BUNDLE, Some(3), cancel.clone())
        .unwrap();
    assert!(
        manager
            .subscribe_network("test", BUNDLE, None, cancel.clone())
            .is_err()
    );
    assert!(
        matches!(session.poll().unwrap(), Some(InspectorPacket::Event(v)) if v["method"] == "Network.loadingFinished")
    );
    session.fetch_body("abc", 7, true).unwrap();
    let start = Instant::now();
    loop {
        if let Some(packet) = session.poll().unwrap() {
            assert!(
                matches!(packet, InspectorPacket::Body { request_id:7,response:true,content } if content == "hello")
            );
            break;
        }
        assert!(start.elapsed() < Duration::from_secs(3));
    }
    cancel.store(true, Ordering::Release);
    assert!(session.poll().is_err());
    drop(session);
    device
        .server
        .lock()
        .unwrap()
        .take()
        .unwrap()
        .join()
        .unwrap();
    assert_eq!(
        *device.calls.lock().unwrap(),
        ["attach", "forward", "remove", "detach"]
    );
}

#[test]
fn release_ambiguous_and_restarted_targets_never_receive_network_enable() {
    for flags in [
        (true, false, false),
        (false, true, false),
        (false, false, true),
    ] {
        let device = Arc::new(Device {
            release: flags.0,
            duplicate: flags.1,
            restarted: flags.2,
            ..Device::default()
        });
        let manager = DapManager::with_device(device.clone());
        let cancel = Arc::new(AtomicBool::new(false));
        assert!(
            manager
                .subscribe_network("test", "org.example;bad", None, cancel.clone())
                .is_err()
        );
        assert!(
            manager
                .subscribe_network("test", BUNDLE, None, cancel)
                .is_err()
        );
        if device.restarted {
            assert_eq!(
                *device.calls.lock().unwrap(),
                ["attach", "forward", "remove", "detach"]
            );
        } else {
            assert!(device.calls.lock().unwrap().is_empty());
        }
    }
}

#[test]
fn unsupported_network_domain_reports_hilog_option_and_releases_the_attachment() {
    let device = Arc::new(Device {
        unsupported: true,
        ..Default::default()
    });
    let manager = DapManager::with_device(device.clone());
    let result = manager.subscribe_network("test", BUNDLE, None, Arc::new(AtomicBool::new(false)));
    assert!(matches!(result, Err(CoreError::ProcessFailed(msg)) if msg.contains("HiLog")));
    device
        .server
        .lock()
        .unwrap()
        .take()
        .unwrap()
        .join()
        .unwrap();
    assert_eq!(
        *device.calls.lock().unwrap(),
        ["attach", "forward", "remove", "detach"]
    );
}
