//! Secondary Ark sockets are independent sessions. The parent group owns
//! their subscription, transports and forwards, never the application.
use super::{Config, DapManager, Forward, Group, Handle, ManagedDebugSession, Status, invalid};
use crate::manager::TransportHandle;
use open_deveco_core::{
    ArkDebugTarget as Target, ArkTargetMonitor, CoreError, CoreResult, DeviceService,
};
use std::{
    collections::BTreeMap,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread::{self, JoinHandle},
    time::Duration,
};

type Monitor = Box<dyn ArkTargetMonitor>;
type Key = (u32, Option<u32>);

fn endpoints(monitor: &dyn ArkTargetMonitor, pid: u32) -> CoreResult<BTreeMap<Key, Target>> {
    let mut entries = BTreeMap::new();
    for target in monitor.snapshot()? {
        let key = (target.pid, target.instance_id);
        if target.pid <= 1
            || target
                .instance_id
                .is_some_and(|t| t <= 1 || t == target.pid)
            || entries.insert(key, target).is_some()
        {
            return Err(invalid("Invalid or ambiguous Ark debug endpoint"));
        }
    }
    if !entries.contains_key(&(pid, None)) {
        return Err(invalid("The selected Ark process is no longer debuggable"));
    }
    if entries
        .keys()
        .any(|(owner, _)| !entries.contains_key(&(*owner, None)))
    {
        return Err(invalid("Ark instance has no debug process"));
    }
    Ok(entries)
}

pub(super) fn monitor(
    device: &Arc<dyn DeviceService>,
    config: &Config,
    pid: u32,
) -> CoreResult<Option<Monitor>> {
    match device.track_ark_targets(&config.device_id, &config.bundle_name, pid) {
        Ok(monitor) => {
            endpoints(&*monitor, pid)?;
            Ok(Some(monitor))
        }
        // A provider without monitoring can still supply a single pre-existing
        // debugger. Permission, identity and HDC failures must propagate.
        Err(CoreError::NotImplemented(_)) => Ok(None),
        Err(e) => Err(e),
    }
}

struct Attached {
    target: Target,
    handle: Handle,
    manager: Arc<DapManager>,
    _forward: Forward,
}
impl Drop for Attached {
    fn drop(&mut self) {
        self.manager.stop_engine(&self.handle);
    }
}

#[derive(Default)]
struct Catalog {
    open: BTreeMap<Key, Attached>,
    pending: Option<Key>,
    // Closed, unsupported and failed instances stay detached until the VM
    // actually disappears. A failed handshake must not loop on every poll.
    attempted: BTreeMap<Key, Target>,
}

impl Catalog {
    fn take_by_id(&mut self, id: &str) -> Option<Attached> {
        let key = self
            .open
            .iter()
            .find_map(|(k, a)| (a.handle.session_id == id).then_some(*k))?;
        self.open.remove(&key)
    }
}

pub(super) struct Targets {
    device_id: String,
    bundle: String,
    catalog: Arc<Mutex<Catalog>>,
    cancelled: Arc<AtomicBool>,
    thread: Option<JoinHandle<CoreResult<()>>>,
}

impl Targets {
    pub(super) fn start(
        manager: &DapManager,
        monitor: Option<Monitor>,
        config: Config,
        primary: &Handle,
    ) -> CoreResult<Self> {
        let mut targets = Self {
            device_id: config.device_id.clone(),
            bundle: config.bundle_name.clone(),
            catalog: Arc::default(),
            cancelled: Arc::default(),
            thread: None,
        };
        if let Some(monitor) = monitor {
            // Share only transport ownership and ID allocation. The worker
            // must never wait for the parent's group or lifecycle locks.
            let worker = Worker {
                manager: Arc::new(DapManager {
                    next_id: manager.next_id.clone(),
                    sessions: manager.sessions.clone(),
                    device: manager.device.clone(),
                    recordings: manager.recordings.clone(),
                    ..Default::default()
                }),
                monitor,
                primary: manager.get_session(&primary.session_id)?,
                catalog: targets.catalog.clone(),
                cancelled: targets.cancelled.clone(),
                anchor: config.pid.ok_or_else(|| invalid("Missing Ark process"))?,
                config,
            };
            targets.thread = Some(
                thread::Builder::new()
                    .name("ark-debug-targets".into())
                    .spawn(move || worker.run())
                    .map_err(|e| CoreError::ProcessFailed(e.to_string()))?,
            );
        }
        Ok(targets)
    }

    pub(super) fn matches(&self, device_id: &str, bundle: &str) -> bool {
        self.device_id == device_id && self.bundle == bundle
    }

    pub(super) fn contains(&self, device_id: &str, pid: u32) -> bool {
        if self.device_id != device_id {
            return false;
        }
        let catalog = self.catalog.lock().unwrap();
        catalog.open.contains_key(&(pid, None)) || catalog.pending == Some((pid, None))
    }

    pub(super) fn stop(mut self) -> CoreResult<()> {
        self.shutdown()
    }

    fn shutdown(&mut self) -> CoreResult<()> {
        self.cancelled.store(true, Ordering::Release);
        if let Some(worker) = self.thread.take() {
            worker.thread().unpark();
            worker
                .join()
                .map_err(|_| invalid("Ark monitor thread failed"))??;
        }
        Ok(())
    }
}
impl Drop for Targets {
    fn drop(&mut self) {
        if let Err(e) = self.shutdown() {
            log::warn!("Cannot release Ark targets: {e}");
        }
    }
}

impl DapManager {
    pub(crate) fn ark_sessions(&self, id: &str) -> Vec<(Target, Handle)> {
        let groups = self.groups.lock().unwrap();
        let Some(targets) = groups.get(id).and_then(|g| g.targets.as_ref()) else {
            return Vec::new();
        };
        targets
            .catalog
            .lock()
            .unwrap()
            .open
            .values()
            .map(|a| (a.target.clone(), a.handle.clone()))
            .collect()
    }

    pub(super) fn close_ark_target(&self, id: &str) -> bool {
        let child = self
            .groups
            .lock()
            .unwrap()
            .values()
            .filter_map(|g| g.targets.as_ref())
            .find_map(|t| t.catalog.lock().unwrap().take_by_id(id));
        // Dropping the forward can invoke HDC; release the registry locks first.
        child.is_some()
    }
}

struct Worker {
    manager: Arc<DapManager>,
    primary: Arc<ManagedDebugSession>,
    anchor: u32,
    config: Config,
    monitor: Monitor,
    cancelled: Arc<AtomicBool>,
    catalog: Arc<Mutex<Catalog>>,
}

impl Worker {
    fn run(mut self) -> CoreResult<()> {
        while !self.cancelled.load(Ordering::Acquire) {
            if matches!(
                self.primary.snapshot.lock().unwrap().status,
                Status::Stopped | Status::Error(_)
            ) {
                break;
            }
            if let Err(e) = self.refresh() {
                // Lost authorization or tracker. A PID alone cannot authorize
                // the existing process connection after this point.
                if !self.cancelled.load(Ordering::Acquire) {
                    match &self.primary.transport {
                        TransportHandle::ArkCdp(c) => c.close(),
                        TransportHandle::Dap(d) => d.disconnect(),
                    }
                    let mut view = self.primary.snapshot.lock().unwrap();
                    view.status = Status::Error(e.to_string());
                    view.revision += 1;
                }
                break;
            }
            thread::park_timeout(Duration::from_millis(150));
        }
        let retired = std::mem::take(&mut *self.catalog.lock().unwrap());
        drop(retired);
        self.monitor.stop()
    }

    fn refresh(&self) -> CoreResult<()> {
        let mut incoming = endpoints(&*self.monitor, self.anchor)?;
        incoming.remove(&(self.anchor, None));
        let (retired, pending) = {
            let mut catalog = self.catalog.lock().unwrap();
            catalog.attempted.retain(|k, t| incoming.get(k) == Some(t));
            let mut retired = Vec::new();
            for (key, child) in std::mem::take(&mut catalog.open) {
                if incoming.get(&key) != Some(&child.target) || self.ended(&child.handle) {
                    retired.push(child);
                } else {
                    catalog.open.insert(key, child);
                }
            }
            let pending: Vec<_> = incoming
                .into_iter()
                .filter(|(k, _)| !catalog.attempted.contains_key(k))
                .take(32usize.saturating_sub(catalog.open.len()))
                .collect();
            (retired, pending)
        };
        drop(retired);
        for (key, target) in pending {
            if self.cancelled.load(Ordering::Acquire) {
                break;
            }
            {
                let mut catalog = self.catalog.lock().unwrap();
                catalog.attempted.insert(key, target.clone());
                catalog.pending = Some(key);
            }
            let result = self.attach(key, &target);
            let mut catalog = self.catalog.lock().unwrap();
            catalog.pending = None;
            match result {
                Ok(Some(attached)) => {
                    catalog.open.insert(key, attached);
                }
                Ok(None) => {}
                Err(e) => {
                    drop(catalog);
                    let mut view = self.primary.snapshot.lock().unwrap();
                    view.console_lines
                        .push(format!("[ark] {}: {e}", target.remote()));
                    if view.console_lines.len() > 1000 {
                        view.console_lines.remove(0);
                    }
                    view.revision += 1;
                }
            }
        }
        Ok(())
    }

    fn ended(&self, handle: &Handle) -> bool {
        self.manager
            .sessions
            .lock()
            .unwrap()
            .get(&handle.session_id)
            .is_none_or(|s| {
                matches!(
                    s.snapshot.lock().unwrap().status,
                    Status::Stopped | Status::Error(_)
                )
            })
    }

    fn attach(&self, key: Key, target: &Target) -> CoreResult<Option<Attached>> {
        let device = self
            .manager
            .device
            .as_ref()
            .ok_or_else(|| invalid("No device service"))?;
        let id = &self.config.device_id;
        let current = || -> CoreResult<bool> {
            Ok(!self.cancelled.load(Ordering::Acquire)
                && endpoints(&*self.monitor, self.anchor)?.get(&key) == Some(target))
        };
        self.manager.ensure_free(id, target.pid)?;
        if !current()? {
            return Ok(None);
        }
        let mut group = Group::default();
        let port = group.forward(device, id, target.remote())?;
        if !current()? {
            return Ok(None);
        }
        let mut child = self.config.clone();
        child.pid = Some(target.pid);
        child.local_debug_port = Some(port);
        child.enable_native_lldb = false;
        child.dual_mode = false;
        {
            let view = self.primary.snapshot.lock().unwrap();
            child.initial_breakpoints.clone_from(&view.breakpoints);
            child.watches = view.watches.iter().map(|w| w.name.clone()).collect();
            child.exceptions = view.exception_mode;
        }
        // Address the verified socket directly. A PID-only adapter would
        // reconnect to the process's main debugger instead of this VM.
        let n = self.manager.next_id.fetch_add(1, Ordering::Relaxed) + 1;
        let handle = self
            .manager
            .start_cdp_session(format!("dap-{n}"), port, &child, None)?;
        let attached = Attached {
            target: target.clone(),
            handle,
            manager: self.manager.clone(),
            _forward: group.forwards.pop().expect("forward registered"),
        };
        Ok(current()?.then_some(attached))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use open_deveco_core::{DapService, DeviceInfo};
    use serde_json::{Value, json};
    use std::{
        io::{BufRead, BufReader, Write},
        net::TcpListener,
        path::Path,
        time::Instant,
    };

    fn target(pid: u32, instance_id: Option<u32>) -> Target {
        Target {
            pid,
            instance_id,
            process_name: if pid == 10 {
                "org.demo"
            } else {
                "org.demo:extension"
            }
            .into(),
            kind: if instance_id.is_some() {
                "worker"
            } else if pid == 10 {
                "main"
            } else {
                "extension"
            }
            .into(),
        }
    }

    #[derive(Clone, Default)]
    struct Tracker {
        live: Arc<Mutex<Vec<Target>>>,
        stopped: Arc<AtomicBool>,
    }
    impl ArkTargetMonitor for Tracker {
        fn snapshot(&self) -> CoreResult<Vec<Target>> {
            Ok(self.live.lock().unwrap().clone())
        }
        fn stop(&mut self) -> CoreResult<()> {
            self.stopped.store(true, Ordering::Release);
            Ok(())
        }
    }

    #[derive(Default)]
    struct Service {
        monitor: Tracker,
        events: Mutex<Vec<String>>,
    }

    impl DeviceService for Service {
        fn name(&self) -> &'static str {
            "test"
        }
        fn list_devices(&self) -> CoreResult<Vec<DeviceInfo>> {
            unreachable!()
        }
        fn install_package(&self, _: &str, _: &Path) -> CoreResult<()> {
            unreachable!()
        }
        fn track_ark_targets(&self, id: &str, bundle: &str, pid: u32) -> CoreResult<Monitor> {
            assert_eq!((id, bundle, pid), ("phone", "org.demo", 10));
            Ok(Box::new(self.monitor.clone()))
        }
        fn port_forward(&self, id: &str, local: &str, remote: &str) -> CoreResult<()> {
            assert_eq!(id, "phone");
            self.events.lock().unwrap().push(format!("+{remote}"));
            let port: u16 = local.strip_prefix("tcp:").unwrap().parse().unwrap();
            let listener = TcpListener::bind(("127.0.0.1", port)).unwrap();
            thread::spawn(move || {
                let (mut stream, _) = listener.accept().unwrap();
                let mut input = BufReader::new(stream.try_clone().unwrap());
                loop {
                    let mut line = String::new();
                    if input.read_line(&mut line).unwrap() == 0 || line == "\r\n" {
                        break;
                    }
                }
                stream.write_all(b"HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n\r\n").unwrap();
                while let Ok(Some((1, payload))) = crate::cdp_bridge::read_ws_frame(&mut input) {
                    let request: Value = serde_json::from_slice(&payload).unwrap();
                    let reply =
                        serde_json::to_vec(&json!({"id": request["id"], "result": {}})).unwrap();
                    assert!(reply.len() < 126);
                    stream.write_all(&[0x81, reply.len() as u8]).unwrap();
                    stream.write_all(&reply).unwrap();
                }
            });
            Ok(())
        }
        fn remove_port_forward(&self, _: &str, _: &str, remote: &str) -> CoreResult<()> {
            self.events.lock().unwrap().push(format!("-{remote}"));
            Ok(())
        }
    }

    #[test]
    fn ambiguous_and_orphan_instances_do_not_authorize_debugging() {
        let m = Tracker::default();
        for list in [
            vec![target(10, None), target(10, None)],
            vec![target(10, Some(11))],
            vec![target(10, None), target(12, Some(13))],
            vec![target(10, None), target(10, Some(10))],
        ] {
            *m.live.lock().unwrap() = list;
            assert!(endpoints(&m, 10).is_err());
        }
    }

    fn until(mut condition: impl FnMut() -> bool) {
        let limit = Instant::now() + Duration::from_secs(5);
        while !condition() {
            assert!(Instant::now() < limit, "Ark session update timed out");
            thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn workers_have_independent_sessions_and_close_without_reappearing() {
        let mock = Arc::new(Service::default());
        let device: Arc<dyn DeviceService> = mock.clone();
        let manager = DapManager::with_device(device.clone());
        let cfg = Config {
            device_id: "phone".into(),
            bundle_name: "org.demo".into(),
            pid: Some(10),
            ..Default::default()
        };
        let main = target(10, None);
        let worker = target(10, Some(12));
        let ext = target(25, None);
        let update = |items: Vec<Target>| {
            *mock.monitor.live.lock().unwrap() = items;
        };
        update(vec![main.clone(), worker.clone()]);
        let mut group = Group::default();
        let monitor = monitor(&device, &cfg, 10).unwrap();
        let port = group.forward(&device, "phone", main.remote()).unwrap();
        // Select the loopback transport regardless of any host SDK settings.
        let primary = manager
            .start_cdp_session("main".into(), port, &cfg, None)
            .unwrap();
        group.targets = Some(Targets::start(&manager, monitor, cfg, &primary).unwrap());
        group.ark = Some(primary.clone());
        manager
            .groups
            .lock()
            .unwrap()
            .insert("parent".into(), group);

        until(|| manager.ark_sessions("parent").len() == 1);
        let (target, child) = manager.ark_sessions("parent").pop().unwrap();
        assert_eq!(target, worker);
        assert_ne!(child, primary);
        assert!(manager.snapshot(&child.session_id).is_some());
        manager.stop_session(&child).unwrap();
        assert!(manager.snapshot(&child.session_id).is_none());
        assert!(manager.snapshot("parent").is_some());

        update(vec![main.clone(), worker, ext.clone()]);
        until(|| {
            manager
                .ark_sessions("parent")
                .iter()
                .any(|(t, _)| t == &ext)
        });
        assert_eq!(manager.ark_sessions("parent").len(), 1);
        let (_, first) = manager.ark_sessions("parent").pop().unwrap();
        update(vec![main.clone()]);
        until(|| manager.snapshot(&first.session_id).is_none());
        update(vec![main, ext]);
        until(|| manager.ark_sessions("parent").len() == 1);
        assert_ne!(first, manager.ark_sessions("parent")[0].1);
        manager
            .stop_session(&Handle {
                session_id: "parent".into(),
            })
            .unwrap();
        assert!(mock.monitor.stopped.load(Ordering::Acquire));
        assert!(manager.sessions.lock().unwrap().is_empty());
        assert_eq!(
            *mock.events.lock().unwrap(),
            [
                "+ark:10@Debugger",
                "+ark:10@12@Debugger",
                "-ark:10@12@Debugger",
                "+ark:25@Debugger",
                "-ark:25@Debugger",
                "+ark:25@Debugger",
                "-ark:25@Debugger",
                "-ark:10@Debugger"
            ]
        );
    }
}
