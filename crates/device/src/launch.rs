//! Per-device launch state and optional, time-limited WebView discovery.
use crate::hdc;
use open_deveco_core::{CoreError, CoreResult, LaunchConfig, ToolchainSettings};
use std::{
    collections::HashMap,
    net::TcpListener,
    sync::{Arc, Mutex, Weak},
    time::{Duration, Instant},
};

#[derive(Default, Debug)]
pub(super) struct Launches {
    sessions: Mutex<HashMap<(String, String), Session>>,
    messages: Arc<Mutex<Vec<String>>>,
}

#[derive(Debug)]
struct Session {
    pid: Option<u32>,
    _watch: Arc<()>,
}

impl Launches {
    pub(super) fn drain(&self) -> Vec<String> {
        std::mem::take(&mut *self.messages.lock().unwrap_or_else(|e| e.into_inner()))
    }

    pub(super) fn start(&self, tools: &ToolchainSettings, c: &LaunchConfig) -> CoreResult<String> {
        hdc::validate_bundle(&c.bundle_name)?;
        let key = (c.device_id.clone(), c.bundle_name.clone());
        let previous = self
            .sessions
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&key);
        // Only restart the same process started by this IDE. Never stop a
        // pre-existing app on first launch, a new PID or a different device.
        if !c.allow_multiple
            && let Some(pid) = previous.and_then(|s| s.pid)
            && hdc::resolve_pid(tools, &c.device_id, &c.bundle_name)? == Some(pid)
        {
            hdc::run_hdc(
                tools,
                &[
                    "-t".into(),
                    c.device_id.clone(),
                    "shell".into(),
                    "aa".into(),
                    "force-stop".into(),
                    c.bundle_name.clone(),
                ],
            )?;
        }
        let output = hdc::launch_ability(tools, c)?;
        let pid = hdc::resolve_pid(tools, &c.device_id, &c.bundle_name)?;
        let watch = Arc::new(());
        if c.auto_webview {
            let owner = Arc::downgrade(&watch);
            let messages = Arc::clone(&self.messages);
            let tools = tools.clone();
            let (device, bundle) = key.clone();
            std::thread::spawn(move || {
                let result = forward_webview(&tools, &device, &bundle, owner);
                let message = match result {
                    Ok(Some(port)) => format!("[WebView] {bundle} 127.0.0.1:{port}"),
                    Ok(None) => return,
                    Err(e) => format!("[WebView] {bundle} {e}"),
                };
                messages
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .push(message);
            });
        }
        self.sessions
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(key, Session { pid, _watch: watch });
        Ok(output)
    }
}

fn forward_webview(
    tools: &ToolchainSettings,
    device: &str,
    bundle: &str,
    owner: Weak<()>,
) -> CoreResult<Option<u16>> {
    let deadline = Instant::now() + Duration::from_secs(120);
    while owner.strong_count() > 0 && Instant::now() < deadline {
        if let Some(pid) = hdc::resolve_pid(tools, device, bundle)? {
            let socket = format!("webview_devtools_remote_{pid}");
            let sockets = hdc::run_hdc(
                tools,
                &[
                    "-t".into(),
                    device.into(),
                    "shell".into(),
                    "cat".into(),
                    "/proc/net/unix".into(),
                ],
            )?;
            if has_socket(&sockets, &socket) && owner.strong_count() > 0 {
                let port = TcpListener::bind(("127.0.0.1", 0))
                    .and_then(|s| s.local_addr())
                    .map_err(|e| CoreError::ProcessFailed(e.to_string()))?
                    .port();
                hdc::port_forward(
                    tools,
                    device,
                    &format!("tcp:{port}"),
                    &format!("localabstract:{socket}"),
                )?;
                return Ok(Some(port));
            }
        }
        std::thread::sleep(Duration::from_secs(1));
    }
    if owner.strong_count() == 0 {
        Ok(None)
    } else {
        Err(CoreError::ProcessFailed(
            "No debuggable WebView within 120s".into(),
        ))
    }
}

fn has_socket(lines: &str, socket: &str) -> bool {
    lines.lines().any(|l| {
        l.split_whitespace()
            .last()
            .is_some_and(|s| s.trim_start_matches('@') == socket)
    })
}

#[test]
fn webview_port_is_scoped_to_the_exact_process() {
    let sample = "0000 02 00 @webview_devtools_remote_1234";
    assert!(has_socket(sample, "webview_devtools_remote_1234"));
    assert!(!has_socket(sample, "webview_devtools_remote_123"));
}
