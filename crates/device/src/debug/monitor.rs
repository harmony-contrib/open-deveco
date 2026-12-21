//! HDC publishes complete snapshots, not per-PID add/remove records. Keep the
//! subscription bound to the selected process even when its PID is recycled.
use super::{device, instances::Instances, invalid};
use crate::hdc;
use open_deveco_core::{
    ArkDebugTarget, ArkTargetMonitor, CoreError, CoreResult, ToolchainSettings,
};
use std::{
    collections::{BTreeMap, HashSet},
    io::{BufReader, Read},
    process::{Child, Command, Stdio},
    sync::{Arc, Mutex, mpsc},
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

fn failed(reason: impl std::fmt::Display) -> CoreError {
    CoreError::ProcessFailed(format!("HDC track-jpid: {reason}"))
}

fn byte(input: &mut impl Read) -> CoreResult<u8> {
    let mut b = [0];
    input.read_exact(&mut b).map_err(failed)?;
    Ok(b[0])
}

// HdcJdwp::JdwpProcessListMsg encodes a four-digit hexadecimal byte count
// and LF. A Windows console can expand LF to CRLF after framing.
fn frame(input: &mut impl Read) -> CoreResult<String> {
    let mut header = [0; 4];
    input.read_exact(&mut header).map_err(failed)?;
    let length =
        u16::from_str_radix(std::str::from_utf8(&header).map_err(failed)?, 16).map_err(failed)?;
    let mut eol = byte(input)?;
    if eol == b'\r' {
        eol = byte(input)?;
    }
    if eol != b'\n' || !header.iter().all(u8::is_ascii_hexdigit) {
        return Err(failed("invalid snapshot header"));
    }
    let mut data = Vec::with_capacity(length.into());
    while data.len() < length as usize {
        let mut c = byte(input)?;
        if c == b'\r' {
            c = byte(input)?;
            if c != b'\n' {
                return Err(failed("invalid snapshot line ending"));
            }
        }
        data.push(c);
    }
    if !data.is_empty() && data.last() != Some(&b'\n') {
        return Err(failed("incomplete process list"));
    }
    String::from_utf8(data).map_err(failed)
}

fn authorized(text: &str, bundle: &str, anchor: u32) -> CoreResult<BTreeMap<u32, String>> {
    let mut seen = HashSet::new();
    let mut entries = BTreeMap::new();
    for line in text.lines() {
        let mut fields = line.split_ascii_whitespace();
        let Some(pid) = fields.next().and_then(|s| s.parse::<u32>().ok()) else {
            return Err(failed("invalid process id"));
        };
        if !seen.insert(pid) {
            return Err(failed("ambiguous process identity"));
        }
        let Some(package) = fields.next() else {
            continue;
        };
        if pid <= 1 || fields.next() != Some("debug") || fields.next().is_some() {
            continue;
        }
        // The first field in bundle/process is assigned by the runtime.
        // A common prefix, process name or ':suffix' alone is not proof.
        let (owner, name) = package.split_once('/').unwrap_or((package, package));
        if owner == bundle
            && !name.is_empty()
            && name.len() <= 256
            && name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"_.:-".contains(&b))
        {
            entries.insert(pid, name.to_owned());
        }
    }
    if !entries.contains_key(&anchor) {
        return Err(failed(
            "selected PID is not a debug process of the selected application",
        ));
    }
    Ok(entries)
}

struct Process {
    endpoint: ArkDebugTarget,
    instances: Arc<Instances>,
}

#[derive(Default)]
struct State {
    processes: BTreeMap<u32, Process>,
    error: Option<String>,
}

impl State {
    fn invalidate(&mut self, error: String) {
        self.processes.clear();
        self.error.get_or_insert(error);
    }

    fn update(&mut self, frame: &str, bundle: &str, anchor: u32) -> CoreResult<Vec<u32>> {
        if self.error.is_some() {
            return Err(failed("monitor stopped"));
        }
        let incoming = authorized(frame, bundle, anchor)?;
        if let Some(previous) = self.processes.get(&anchor)
            && incoming[&anchor] != previous.endpoint.process_name
        {
            return Err(failed("selected process changed"));
        }
        // Dropping an Arc revokes just that process's instance subscription.
        self.processes
            .retain(|pid, p| incoming.get(pid) == Some(&p.endpoint.process_name));
        let mut added = Vec::new();
        for (pid, process_name) in incoming {
            self.processes.entry(pid).or_insert_with(|| {
                added.push(pid);
                let kind = if process_name == bundle {
                    "main"
                } else {
                    "extension"
                };
                Process {
                    endpoint: ArkDebugTarget {
                        pid,
                        process_name,
                        instance_id: None,
                        kind: kind.into(),
                    },
                    instances: Arc::default(),
                }
            });
        }
        Ok(added)
    }
}

struct Monitor {
    anchor: u32,
    child: Child,
    reader: Option<JoinHandle<()>>,
    state: Arc<Mutex<State>>,
}

impl ArkTargetMonitor for Monitor {
    fn snapshot(&self) -> CoreResult<Vec<ArkDebugTarget>> {
        let state = self.state.lock().unwrap();
        if let Some(reason) = state.error.as_ref() {
            return Err(CoreError::ProcessFailed(reason.clone()));
        }
        let mut targets = Vec::new();
        for p in state.processes.values() {
            targets.push(p.endpoint.clone());
            p.instances.extend(&p.endpoint, &mut targets);
        }
        targets.sort_by_key(|t| (t.pid != self.anchor, t.pid, t.instance_id));
        Ok(targets)
    }

    fn stop(&mut self) -> CoreResult<()> {
        self.state
            .lock()
            .unwrap()
            .invalidate("Ark debug monitor stopped".into());
        if self.child.try_wait().map_err(failed)?.is_none() {
            self.child.kill().map_err(failed)?;
            self.child.wait().map_err(failed)?;
        }
        if let Some(reader) = self.reader.take() {
            let until = Instant::now() + Duration::from_secs(6);
            while !reader.is_finished() {
                if Instant::now() >= until {
                    return Err(failed("timed out releasing debug channels"));
                }
                thread::sleep(Duration::from_millis(10));
            }
            reader
                .join()
                .map_err(|_| failed("process monitor failed"))?;
        }
        Ok(())
    }
}

impl Drop for Monitor {
    fn drop(&mut self) {
        if let Err(e) = self.stop() {
            log::warn!("{e}");
        }
    }
}

pub(crate) fn track(
    tc: ToolchainSettings,
    device_id: &str,
    bundle: &str,
    anchor: u32,
    watch_instances: bool,
) -> CoreResult<Box<dyn ArkTargetMonitor>> {
    device(device_id)?;
    hdc::validate_bundle(bundle)?;
    if anchor <= 1 || !bundle.contains('.') || bundle.split('.').any(str::is_empty) {
        return Err(invalid("Invalid debug application or PID"));
    }
    let mut child = Command::new(hdc::resolve_hdc(&tc)?)
        .args(["-t", device_id, "track-jpid", "-a"])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .stdout(Stdio::piped())
        .spawn()
        .map_err(failed)?;
    let mut input = BufReader::new(child.stdout.take().unwrap());
    let state = Arc::new(Mutex::new(State::default()));
    let mut monitor = Monitor {
        anchor,
        child,
        reader: None,
        state: state.clone(),
    };
    let (tx, rx) = mpsc::sync_channel(1);
    let id = device_id.to_owned();
    let bundle = bundle.to_owned();
    monitor.reader = Some(
        thread::Builder::new()
            .name("ark-targets".into())
            .spawn(move || {
                let mut first = Some(tx);
                let mut workers: Vec<JoinHandle<()>> = Vec::new();
                let result: CoreResult<()> = (|| loop {
                    let text = frame(&mut input)?;
                    let mut state = state.lock().unwrap();
                    let new = state.update(&text, &bundle, anchor)?;
                    if watch_instances {
                        workers.retain(|t| !t.is_finished());
                        for pid in new {
                            if workers.len() >= 32 {
                                log::warn!("Ark instance channel limit reached");
                                break;
                            }
                            let instances = &state.processes[&pid].instances;
                            workers.push(Instances::watch(instances, tc.clone(), id.clone(), pid)?);
                        }
                    }
                    if let Some(first) = first.take() {
                        let _ = first.send(());
                    }
                })();
                if let Err(e) = result {
                    state.lock().unwrap().invalidate(e.to_string());
                }
                drop(first);
                for worker in workers {
                    if worker.join().is_err() {
                        log::warn!("Ark instance watcher failed");
                    }
                }
            })
            .map_err(failed)?,
    );
    if let Err(e) = rx.recv_timeout(Duration::from_secs(4)) {
        if let Some(reason) = monitor.state.lock().unwrap().error.clone() {
            return Err(CoreError::ProcessFailed(reason));
        }
        return Err(failed(e));
    }
    monitor.snapshot()?;
    Ok(Box::new(monitor))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frame_length_and_process_ownership_are_required() {
        let a = "81 org.app debug\n60 org.app/PrintExtension debug\n";
        let b = "81 org.app debug\n";
        let wire = format!("{:04x}\n{a}{:04x}\n{b}0000\n", a.len(), b.len()).replace('\n', "\r\n");
        let mut input = wire.as_bytes();
        let mut state = State::default();
        assert_eq!(
            state
                .update(&frame(&mut input).unwrap(), "org.app", 81)
                .unwrap(),
            [60, 81]
        );
        let extension = Arc::downgrade(&state.processes[&60].instances);
        assert_eq!(state.processes[&60].endpoint.kind, "extension");
        assert!(
            state
                .update(&frame(&mut input).unwrap(), "org.app", 81)
                .unwrap()
                .is_empty()
        );
        assert!(extension.upgrade().is_none());
        assert!(
            state
                .update(&frame(&mut input).unwrap(), "org.app", 81)
                .is_err()
        );
        for bad in ["0001\na", "xxxx\n", "0002\nx", "[Fail]"] {
            assert!(frame(&mut bad.as_bytes()).is_err());
        }
        for bad in [
            "81 org.app.release debug",
            "81 org.app:other debug",
            "81 evil.app/org.app debug",
            "81 org.app release",
            "81 org.app",
            "81 org.app debug\n81 org.app release",
            "81 org.app debug\n81 other.bundle debug",
            "81 org.app/foo/other.app debug",
            "81 org.app debug extra",
        ] {
            assert!(authorized(bad, "org.app", 81).is_err(), "{bad}");
        }
    }

    #[test]
    fn snapshot_rejects_pid_replacement_and_foreign_apps() {
        let mut state = State::default();
        assert_eq!(
            state
                .update(
                    "81 org.app debug\n82 other.app debug\n83 org.app release\n",
                    "org.app",
                    81
                )
                .unwrap(),
            [81]
        );
        assert_eq!(state.processes[&81].endpoint.remote(), "ark:81@Debugger");
        assert!(
            state
                .update("81 org.app/other debug\n", "org.app", 81)
                .is_err()
        );
    }
}
