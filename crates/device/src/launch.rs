//! Per-device launch state and optional, time-limited WebView discovery.
use crate::hdc;
use open_deveco_core::{CoreError, CoreResult, LaunchConfig, ToolchainSettings};
use std::{
    collections::HashMap,
    net::TcpListener,
    sync::{
        Arc, Mutex, Weak,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

type Target = (String, String);

#[derive(Default, Debug)]
pub(super) struct Launches {
    sessions: Mutex<HashMap<Target, Session>>,
    operations: Mutex<HashMap<Target, Weak<Mutex<()>>>>,
    next: AtomicU64,
    messages: Arc<Mutex<Vec<String>>>,
}

#[derive(Debug)]
struct Session {
    pid: Option<u32>,
    identity: u64,
    _watch: Arc<()>,
}

impl Launches {
    pub(super) fn drain(&self) -> Vec<String> {
        std::mem::take(&mut *self.messages.lock().unwrap_or_else(|e| e.into_inner()))
    }

    // Serialize only operations on the same target. A replacement launch must
    // not slip between the final PID lookup and the bundle-wide stop command.
    fn gate(&self, key: &Target) -> Arc<Mutex<()>> {
        let mut operations = self.operations.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(gate) = operations.get(key).and_then(Weak::upgrade) {
            return gate;
        }
        operations.retain(|_, operation| operation.strong_count() != 0);
        let gate = Arc::new(Mutex::new(()));
        operations.insert(key.clone(), Arc::downgrade(&gate));
        gate
    }

    pub(super) fn should_forward_webview(config: &LaunchConfig) -> bool {
        config.auto_webview && !config.device_id.trim().is_empty()
    }

    pub(super) fn identity(&self, device: &str, bundle: &str, pid: u32) -> Option<u64> {
        self.sessions
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&(device.into(), bundle.into()))
            .filter(|session| session.pid == Some(pid) && pid != 0)
            .map(|session| session.identity)
    }

    pub(super) fn stop_current(
        &self,
        tools: &ToolchainSettings,
        device: &str,
        bundle: &str,
        pid: u32,
        identity: u64,
        cancelled: &AtomicBool,
    ) -> CoreResult<bool> {
        let key = (device.to_owned(), bundle.to_owned());
        let gate = self.gate(&key);
        let _guard = gate.lock().unwrap_or_else(|e| e.into_inner());
        if cancelled.load(Ordering::Acquire)
            || self.identity(device, bundle, pid) != Some(identity)
            || unique_pid(tools, device, bundle)? != Some(pid)
            || cancelled.load(Ordering::Acquire)
        {
            return Ok(false);
        }
        crate::management::force_stop(tools, device, bundle)?;
        self.sessions
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&key);
        Ok(true)
    }

    pub(super) fn start(&self, tools: &ToolchainSettings, c: &LaunchConfig) -> CoreResult<String> {
        hdc::validate_bundle(&c.bundle_name)?;
        let key = (c.device_id.clone(), c.bundle_name.clone());
        let gate = self.gate(&key);
        let _guard = gate.lock().unwrap_or_else(|e| e.into_inner());
        let previous = self
            .sessions
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&key)
            .and_then(|s| s.pid);
        // Never stop a pre-existing, replaced or multi-instance application.
        if !c.allow_multiple
            && let Some(pid) = previous
            && unique_pid(tools, &c.device_id, &c.bundle_name)? == Some(pid)
        {
            crate::management::force_stop(tools, &c.device_id, &c.bundle_name)?;
            self.sessions
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .remove(&key);
        }
        let output = hdc::launch_ability(tools, c)?;
        // aa start has already succeeded. An unavailable or ambiguous PID
        // must disable stop, not turn that launch into an installation error.
        let pid = if c.device_id.is_empty() {
            None
        } else {
            unique_pid(tools, &c.device_id, &c.bundle_name).unwrap_or_else(|err| {
                log::warn!("Unable to identify launched app: {err}");
                None
            })
        };
        let identity = self.next.fetch_add(1, Ordering::Relaxed);
        let watch = Arc::new(());
        if Self::should_forward_webview(c) {
            let owner = Arc::downgrade(&watch);
            let messages = Arc::clone(&self.messages);
            let tools = tools.clone();
            let (device, bundle) = key.clone();
            std::thread::spawn(move || {
                let result = forward_webview(&tools, &device, &bundle, owner.clone());
                if owner.strong_count() == 0 {
                    return;
                }
                let message = match result {
                    Ok(Some(port)) => format!("[{device}] [WebView] {bundle} 127.0.0.1:{port}"),
                    Ok(None) => return,
                    Err(e) => format!("[{device}] [WebView] {bundle} {e}"),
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
            .insert(
                key,
                Session {
                    pid,
                    identity,
                    _watch: watch,
                },
            );
        Ok(output)
    }
}

fn unique_pid(tools: &ToolchainSettings, device: &str, bundle: &str) -> CoreResult<Option<u32>> {
    crate::debug::device(device)?;
    hdc::validate_bundle(bundle)?;
    let output = hdc::run_hdc(
        tools,
        &[
            "-t".into(),
            device.into(),
            "shell".into(),
            "pidof".into(),
            bundle.into(),
        ],
    )?;
    single_pid(&output)
}

fn single_pid(output: &str) -> CoreResult<Option<u32>> {
    let mut words = output.split_whitespace();
    let Some(word) = words.next() else {
        return Ok(None);
    };
    if words.next().is_none()
        && word.bytes().all(|b| b.is_ascii_digit())
        && let Ok(pid) = word.parse::<u32>()
        && pid != 0
    {
        return Ok(Some(pid));
    }
    Err(CoreError::ProcessFailed(
        "Cannot identify a unique application process".into(),
    ))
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
    let mut cfg = LaunchConfig {
        device_id: "phone".into(),
        auto_webview: false,
        ..Default::default()
    };
    assert!(!Launches::should_forward_webview(&cfg));
    cfg.auto_webview = true;
    assert!(Launches::should_forward_webview(&cfg));
    cfg.device_id = "   ".into();
    assert!(!Launches::should_forward_webview(&cfg));
}

#[test]
fn stopping_requires_the_exact_launch_and_a_single_valid_process() {
    assert_eq!(single_pid(" 42\r\n").unwrap(), Some(42));
    assert_eq!(single_pid("").unwrap(), None);
    for value in ["0", "42 43", "error 42", "-42", "4294967296"] {
        assert!(single_pid(value).is_err());
    }
    let launches = Launches::default();
    let key = ("phone".to_owned(), "org.example".to_owned());
    let gate = launches.gate(&key);
    assert!(Arc::ptr_eq(&gate, &launches.gate(&key)));
    assert!(!Arc::ptr_eq(
        &gate,
        &launches.gate(&("tablet".into(), key.1.clone()))
    ));
    launches.sessions.lock().unwrap().insert(
        key,
        Session {
            identity: 7,
            pid: Some(42),
            _watch: Arc::new(()),
        },
    );
    assert_eq!(launches.identity("phone", "org.example", 42), Some(7));
    for (device, bundle, pid, identity, cancel) in [
        ("tablet", "org.example", 42, 7, false),
        ("phone", "org.other", 42, 7, false),
        ("phone", "org.example", 43, 7, false),
        ("phone", "org.example", 42, 6, false),
        ("phone", "org.example", 42, 7, true),
    ] {
        assert!(
            !launches
                .stop_current(
                    &ToolchainSettings::default(),
                    device,
                    bundle,
                    pid,
                    identity,
                    &AtomicBool::new(cancel)
                )
                .unwrap()
        );
    }
}
