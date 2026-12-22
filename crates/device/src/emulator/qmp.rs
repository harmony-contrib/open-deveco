//! QEMU connects to a short-lived loopback listener. There is never an
//! unauthenticated monitor listening for other processes to send commands.
use super::*;
use open_deveco_core::EmulatorKey;
use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader},
    net::{Ipv4Addr, TcpListener, TcpStream},
    process::Command,
    time::{Duration, Instant},
};

pub(super) fn listen(cmd: &mut Command) -> CoreResult<TcpListener> {
    let socket = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).map_err(failed)?;
    socket.set_nonblocking(true).map_err(failed)?;
    let address = socket.local_addr().map_err(failed)?;
    cmd.args(["-qmp", &format!("tcp:{address},server=off")]);
    Ok(socket)
}

#[derive(Debug)]
pub(super) struct Monitor {
    socket: BufReader<TcpStream>,
    serial: u64,
}

impl Monitor {
    pub(super) fn accept(listener: TcpListener, stopped: impl Fn() -> bool) -> CoreResult<Self> {
        let start = Instant::now();
        let stream = loop {
            if stopped() || start.elapsed() > Duration::from_secs(10) {
                return Err(failed("QEMU did not start its monitor"));
            }
            match listener.accept() {
                Ok((stream, _)) => break stream,
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    std::thread::sleep(Duration::from_millis(20))
                }
                Err(e) => return Err(failed(e)),
            }
        };
        drop(listener);
        // Darwin inherits O_NONBLOCK from the listening socket. Wait for
        // each frame up to its deadline on every platform.
        stream.set_nonblocking(false).map_err(failed)?;
        stream
            .set_write_timeout(Some(Duration::from_secs(5)))
            .map_err(failed)?;
        let mut monitor = Self {
            socket: BufReader::new(stream),
            serial: 0,
        };
        if monitor
            .read(Instant::now() + Duration::from_secs(5))?
            .get("QMP")
            .is_none()
        {
            return Err(failed("Missing QMP greeting"));
        }
        monitor.request("qmp_capabilities", json!({}))?;
        Ok(monitor)
    }

    fn read(&mut self, deadline: Instant) -> CoreResult<Value> {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err(failed("QMP response timed out"));
        }
        self.socket
            .get_ref()
            .set_read_timeout(Some(remaining))
            .map_err(failed)?;
        let mut line = Vec::new();
        self.socket
            .by_ref()
            .take(1 << 20)
            .read_until(b'\n', &mut line)
            .map_err(failed)?;
        if !line.ends_with(b"\n") {
            return Err(failed("Invalid QMP response length"));
        }
        serde_json::from_slice(&line).map_err(failed)
    }

    fn request(&mut self, name: &str, args: Value) -> CoreResult<Value> {
        self.serial += 1;
        let payload = json!({"execute":name,"arguments":args,"id":self.serial});
        writeln!(self.socket.get_mut(), "{payload}").map_err(failed)?;
        let deadline = Instant::now()
            + Duration::from_secs(if name == "human-monitor-command" {
                120
            } else {
                5
            });
        loop {
            let frame = self.read(deadline)?;
            if frame.get("event").is_some() {
                continue;
            }
            if frame["id"].as_u64() != Some(self.serial) {
                return Err(failed("Unexpected QMP response"));
            }
            if let Some(error) = frame.get("error") {
                return Err(failed(
                    error["desc"].as_str().unwrap_or("QMP command failed"),
                ));
            }
            return frame
                .get("return")
                .cloned()
                .ok_or_else(|| failed("Missing QMP result"));
        }
    }

    pub(super) fn network(&mut self, online: bool) -> CoreResult<()> {
        self.request("set_link", json!({"name":"net0","up":online}))
            .map(|_| ())
    }
    pub(super) fn key(&mut self, key: EmulatorKey) -> CoreResult<()> {
        let code = match key {
            EmulatorKey::VolumeUp => "volumeup",
            EmulatorKey::VolumeDown => "volumedown",
            EmulatorKey::Power => "power",
            _ => return Err(invalid("Unsupported QEMU key")),
        };
        self.request("send-key", json!({"keys":[{"type":"qcode","data":code}]}))
            .map(|_| ())
    }
    pub(super) fn snapshot(&mut self, save: bool) -> CoreResult<()> {
        self.checkpoint(if save { "savevm" } else { "loadvm" }, "ode")
    }
    pub(super) fn checkpoint(&mut self, action: &str, key: &str) -> CoreResult<()> {
        if !matches!(action, "savevm" | "loadvm" | "delvm")
            || !key.starts_with("ode")
            || !key.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
        {
            return Err(invalid("Invalid checkpoint command"));
        }
        let command = format!("{action} {key}");
        let reply = self.request("human-monitor-command", json!({"command-line":command}))?;
        let message = reply
            .as_str()
            .ok_or_else(|| failed("Invalid snapshot result"))?
            .trim();
        if !message.is_empty() {
            return Err(failed(message));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn qmp_matches_replies_around_events_and_surfaces_monitor_errors() {
        let listener = listen(&mut Command::new("qemu")).unwrap();
        let addr = listener.local_addr().unwrap();
        assert!(addr.ip().is_loopback());
        let worker = std::thread::spawn(move || {
            let mut peer = BufReader::new(TcpStream::connect(addr).unwrap());
            writeln!(peer.get_mut(), "{}", json!({"QMP":{}})).unwrap();
            for (i, ex) in [
                "qmp_capabilities",
                "set_link",
                "send-key",
                "human-monitor-command",
                "human-monitor-command",
                "human-monitor-command",
                "human-monitor-command",
                "human-monitor-command",
            ]
            .iter()
            .enumerate()
            {
                let mut line = String::new();
                peer.read_line(&mut line).unwrap();
                let request: Value = serde_json::from_str(&line).unwrap();
                assert_eq!(request["execute"], *ex);
                let args = &request["arguments"];
                let value = match i {
                    1 => {
                        assert_eq!(args, &json!({"name":"net0","up":false}));
                        json!({})
                    }
                    2 => {
                        assert_eq!(args["keys"][0]["data"], "volumeup");
                        json!({})
                    }
                    3 => {
                        assert_eq!(args["command-line"], "savevm ode");
                        json!("")
                    }
                    4 => {
                        assert_eq!(args["command-line"], "loadvm ode");
                        json!("Error: no matching snapshot")
                    }
                    5..=7 => {
                        let action = ["savevm", "loadvm", "delvm"][i - 5];
                        assert_eq!(args["command-line"], format!("{action} ode_78"));
                        json!("")
                    }
                    _ => json!({}),
                };
                writeln!(peer.get_mut(), "{}", json!({"event":"RESUME"})).unwrap();
                writeln!(
                    peer.get_mut(),
                    "{}",
                    json!({"return":value,"id":request["id"]})
                )
                .unwrap();
            }
        });
        let mut m = Monitor::accept(listener, || false).unwrap();
        m.network(false).unwrap();
        m.key(EmulatorKey::VolumeUp).unwrap();
        m.snapshot(true).unwrap();
        assert!(m.snapshot(false).is_err());
        assert!(m.checkpoint("delvm", "ode; quit").is_err());
        for verb in ["savevm", "loadvm", "delvm"] {
            m.checkpoint(verb, "ode_78").unwrap();
        }
        worker.join().unwrap();
    }
}
