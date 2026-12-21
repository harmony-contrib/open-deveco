//! Secondary devices share the primary build, never its DAP handle.
use super::*;
use std::sync::Arc;

pub(crate) struct Peer {
    device: String,
    dap: Arc<dyn DapService>,
    result: Option<Result<DebugSessionSnapshot, String>>,
}

impl Drop for Peer {
    fn drop(&mut self) {
        // A cancellation, disconnected completion channel or replaced workspace
        // must not leave a successfully started secondary adapter running.
        if let Some(Ok(snapshot)) = self.result.take() {
            cleanup(self.dap.clone(), vec![snapshot.session_id]);
        }
    }
}

pub(in crate::store) fn deploy_peers(
    services: &AppServices,
    targets: &[String],
    settings: &DebugSessionConfig,
    cancel: &execution::Cancellation,
    deploy: &(impl Fn(&str) -> Result<String, String> + Sync),
    missing: &str,
    no_process: &str,
) -> Vec<Peer> {
    let start_peer = |id: &str| -> Result<DebugSessionSnapshot, String> {
        deploy(id)?;
        let mut cfg = settings.clone();
        cfg.device_id = id.into();
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            cancel.check().map_err(|e| e.to_string())?;
            let pid = services
                .device
                .resolve_pid(id, &cfg.bundle_name)
                .map_err(|e| e.to_string())?;
            if let Some(pid) = pid.filter(|p| *p > 0) {
                cfg.pid = Some(pid);
                break;
            }
            if Instant::now() >= deadline {
                return Err(format!("{no_process}: {}", cfg.bundle_name));
            }
            std::thread::sleep(Duration::from_millis(150));
        }
        cancel.check().map_err(|e| e.to_string())?;
        super::super::start(services, cfg, missing).map_err(|err| err.to_string())
    };
    let mut peers = Vec::new();
    for group in targets.chunks(8) {
        if cancel.requested() {
            break;
        }
        std::thread::scope(|scope| {
            let jobs = group
                .iter()
                .filter(|device| *device != &settings.device_id)
                .map(|id| (id, scope.spawn(|| start_peer(id))))
                .collect::<Vec<_>>();
            for (id, job) in jobs {
                peers.push(Peer {
                    device: id.clone(),
                    dap: services.dap.clone(),
                    result: Some(job.join().unwrap_or_else(|_| Err(missing.to_owned()))),
                });
            }
        });
    }
    peers
}

pub(in crate::store) fn failed(peers: &[Peer]) -> bool {
    peers.iter().any(|p| matches!(p.result, Some(Err(_))))
}

pub(in crate::store) fn register_peers(s: &mut IdeState, peers: Vec<Peer>) {
    let Some(target) = s.debug_tabs.current().and_then(|t| t.launch.clone()) else {
        return;
    };
    if !peers.is_empty() {
        s.open_tool(BottomTab::Debug);
    }
    for mut peer in peers {
        let mut target = target.clone();
        target.device.clone_from(&peer.device);
        let mut tab = Tab::deployment(target);
        match peer.result.take() {
            Some(Ok(snapshot)) => {
                append_delta(&mut tab.content.logs, &[], &snapshot.console_lines);
                tab.content.snapshot = Some(snapshot);
            }
            Some(Err(err)) => {
                let line: SharedString = format!("[{}] {err}", peer.device).into();
                tab.content.logs.push(line.clone());
                s.debug_console_logs.push(line);
            }
            None => continue,
        }
        s.debug_tabs.add(tab);
    }
}
