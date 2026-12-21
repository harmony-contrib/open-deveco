//! UiTest has a recorder and an input injector, but no native playback command.
//! The only replayable value is a session-local token for checked gestures.
mod gestures;
mod session;
#[cfg(test)]
mod tests;

use crate::{hdc, quality};
use gestures::Gesture;
use open_deveco_core::{CoreError, CoreResult, ToolchainSettings};
use std::{
    collections::VecDeque,
    path::PathBuf,
    sync::{
        Arc, Mutex, MutexGuard,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

const REQUEST: Duration = Duration::from_secs(5);
const SESSION: Duration = Duration::from_secs(300);
const CANCELLED: &str = "UI test cancelled";

fn failed(message: &str) -> CoreError {
    CoreError::ProcessFailed(message.into())
}
fn invalid(message: &str) -> CoreError {
    CoreError::InvalidInput(message.into())
}

fn check(cancel: &AtomicBool, start: Instant) -> CoreResult<()> {
    if cancel.load(Ordering::Acquire) {
        return Err(failed(CANCELLED));
    }
    if start.elapsed() >= SESSION {
        return Err(failed("UI test timed out"));
    }
    Ok(())
}

struct Device<'a> {
    hdc: PathBuf,
    id: &'a str,
}
impl<'a> Device<'a> {
    fn new(tc: &ToolchainSettings, id: &'a str) -> CoreResult<Self> {
        crate::debug::device(id)?;
        if matches!(id, "any" | "all")
            || !id
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || "_-.:[]".contains(c))
        {
            return Err(invalid("Invalid UI test device"));
        }
        Ok(Self {
            hdc: hdc::resolve_hdc(tc)?,
            id,
        })
    }
    fn shell(&self, args: &[&str], timeout: Duration, cancel: &AtomicBool) -> CoreResult<String> {
        let full = ["-t", self.id, "shell"]
            .into_iter()
            .chain(args.iter().copied())
            .map(str::to_owned)
            .collect::<Vec<_>>();
        let result = hdc::execute(&self.hdc, &full, timeout, Some(cancel)).map_err(|e| {
            if cancel.load(Ordering::Acquire) {
                failed(CANCELLED)
            } else if e.kind() == std::io::ErrorKind::TimedOut {
                failed("UI test device request timed out")
            } else {
                failed("Cannot communicate with the UI test device")
            }
        })?;
        let raw =
            String::from_utf8(result.stdout).map_err(|_| failed("Invalid UI test response"))?;
        // The remote report may contain labels or keyboard events. Do not
        // interpolate device output into errors, diagnostics or history.
        if !result.status.success()
            || raw.trim_start().starts_with("[Fail]")
            || hdc::check_hdc_output_error("", &String::from_utf8_lossy(&result.stderr)).is_some()
        {
            return Err(failed("UI test device request failed"));
        }
        Ok(raw)
    }
    fn target(&self, cancel: &AtomicBool) -> CoreResult<Target> {
        let raw = self.shell(
            &["hidumper", "-s", "DisplayManagerService", "-a", "-a"],
            REQUEST,
            cancel,
        )?;
        let field = |name| {
            raw.lines().find_map(|s| {
                let (key, val) = s.split_once(':')?;
                if key.trim() != name {
                    return None;
                }
                val.trim().parse::<u32>().ok()
            })
        };
        let dimension = |display, virtual_size| {
            field(display)
                .or_else(|| field(virtual_size))
                .filter(|n| (1..=16384).contains(n))
                .ok_or_else(|| failed("Cannot verify UI test display size"))
        };
        let width = dimension("Width", "VirtualWidth")?;
        let height = dimension("Height", "VirtualHeight")?;
        let rotation = field("Rotation")
            .filter(|v| matches!(v, 0..=3 | 90 | 180 | 270))
            .ok_or_else(|| failed("Cannot verify UI test display rotation"))?;
        let bundle = quality::foreground(&self.shell(&["aa", "dump", "-a"], REQUEST, cancel)?)?;
        Ok(Target {
            width,
            height,
            rotation,
            bundle,
        })
    }
}

#[derive(PartialEq, Eq)]
struct Target {
    width: u32,
    height: u32,
    rotation: u32,
    bundle: String,
}

struct Recording {
    hdc: PathBuf,
    device: String,
    scope: String,
    token: String,
    target: Target,
    steps: Vec<Gesture>,
}

#[derive(Default)]
struct State {
    active: Vec<(String, String)>,
    latest: VecDeque<Arc<Recording>>,
}

#[derive(Default)]
pub(super) struct Recordings(Mutex<State>);

impl std::fmt::Debug for Recordings {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Recordings").finish_non_exhaustive()
    }
}

struct Lease<'a> {
    owner: &'a Recordings,
    device: &'a str,
}
impl Drop for Lease<'_> {
    fn drop(&mut self) {
        self.owner.lock().active.retain(|(id, _)| id != self.device);
    }
}

impl Recordings {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }
    // A second window cannot record its own replay or inject a gesture into
    // another recorder. Never hold this lock while waiting for the device.
    fn lease<'a>(&'a self, id: &'a str, scope: &str, record: bool) -> CoreResult<Lease<'a>> {
        if scope.trim().is_empty() {
            return Err(invalid("UI test scope is missing"));
        }
        let mut state = self.lock();
        if state
            .active
            .iter()
            .any(|(device, owner)| device == id || owner == scope)
        {
            return Err(invalid(
                "A UI test is already active in this scope or on this device",
            ));
        }
        if record {
            state.latest.retain(|v| v.scope != scope && v.device != id);
        }
        state.active.push((id.into(), scope.into()));
        Ok(Lease {
            owner: self,
            device: id,
        })
    }
    pub(super) fn record(
        &self,
        tc: &ToolchainSettings,
        id: &str,
        scope: &str,
        stop: &AtomicBool,
        cancel: &AtomicBool,
        started: &mut dyn FnMut(),
    ) -> CoreResult<(String, usize)> {
        let _lease = self.lease(id, scope, true)?;
        let now = Instant::now();
        check(cancel, now)?;
        if stop.load(Ordering::Acquire) {
            return Err(failed("UI recording stopped before startup"));
        }
        let device = Device::new(tc, id)?;
        let target = device.target(cancel)?;
        let token = uuid::Uuid::new_v4().simple().to_string();
        let data = session::record(&device, &target, stop, cancel, started)?;
        check(cancel, now)?;
        let steps = gestures::parse(&data, &target)?;
        let count = steps.len();
        if device.target(cancel)? != target {
            return Err(failed("Foreground app or display changed while recording"));
        }
        check(cancel, now)?;
        let recording = Recording {
            hdc: device.hdc,
            device: id.into(),
            scope: scope.into(),
            token: token.clone(),
            target,
            steps,
        };
        let mut state = self.lock();
        if state.latest.len() >= 16 {
            state.latest.pop_front();
        }
        state.latest.push_back(Arc::new(recording));
        Ok((token, count))
    }
    pub(super) fn replay(
        &self,
        tc: &ToolchainSettings,
        id: &str,
        scope: &str,
        token: &str,
        cancel: &AtomicBool,
    ) -> CoreResult<()> {
        let _lease = self.lease(id, scope, false)?;
        let item = self
            .lock()
            .latest
            .iter()
            .find(|v| v.scope == scope && v.device == id && v.token == token)
            .cloned()
            .ok_or_else(|| {
                invalid("Record a UI test in this scope on the selected device first")
            })?;
        let now = Instant::now();
        check(cancel, now)?;
        let device = Device::new(tc, id)?;
        if device.hdc != item.hdc {
            return Err(invalid("The UI test device toolchain has changed"));
        }
        for (index, gesture) in item.steps.iter().enumerate() {
            if index > 0 {
                // uiRecord has no inter-action timestamps. Let UI transitions
                // settle between actions and remain responsive to cancellation.
                for _ in 0..10 {
                    check(cancel, now)?;
                    thread::sleep(Duration::from_millis(25));
                }
            }
            check(cancel, now)?;
            if device.target(cancel)? != item.target {
                return Err(failed(
                    "Foreground app or display differs from the recording",
                ));
            }
            check(cancel, now)?;
            let cmd = format!("uitest uiInput {} && echo ODE_INPUT_OK", gesture.args());
            let response = device.shell(&[&cmd], Duration::from_secs(20), cancel)?;
            if !response.trim_end().ends_with("ODE_INPUT_OK")
                || hdc::check_hdc_output_error(&response, "").is_some()
            {
                return Err(failed("The device rejected a UI test action"));
            }
        }
        check(cancel, now)
    }
}
