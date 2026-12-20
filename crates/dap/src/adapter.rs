//! User-configured native DAP sidecars. No shell, PATH lookup or workspace adapter discovery.
use std::{
    collections::BTreeMap,
    path::Path,
    sync::{atomic::Ordering, mpsc},
    time::{Duration, Instant},
};

use open_deveco_core::{
    CoreError, CoreResult, DebugBackendKind, DebugSessionConfig, DebugSessionHandle,
    DebugSessionSnapshot, DebugSessionStatus, SourceBreakpoint,
};
use serde_json::{Value, json};

use crate::{
    DapManager,
    dap_client::{DapClient, Pending},
};

const START_TIMEOUT: Duration = Duration::from_secs(12);
const CANCEL_POLL: Duration = Duration::from_millis(20);

/// The deadline covers the entire handshake, including all breakpoint groups.
pub(super) struct Startup<'a> {
    deadline: Instant,
    cancelled: &'a dyn Fn() -> bool,
}

impl Startup<'_> {
    pub(super) fn attach() -> Self {
        Self {
            deadline: Instant::now() + START_TIMEOUT,
            cancelled: &|| false,
        }
    }

    fn interval(&self, phase: &str) -> CoreResult<Duration> {
        if (self.cancelled)() {
            return Err(CoreError::ProcessFailed(format!("DAP {phase} cancelled")));
        }
        let remaining = self.deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err(CoreError::ProcessFailed(format!("DAP {phase} timed out")));
        }
        Ok(remaining.min(CANCEL_POLL))
    }

    fn response(&self, phase: &str, request: Pending<'_>) -> CoreResult<Value> {
        loop {
            match request.response.recv_timeout(self.interval(phase)?) {
                Ok(result) => return result,
                Err(mpsc::RecvTimeoutError::Timeout) => continue,
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    return Err(CoreError::ProcessFailed(format!(
                        "DAP {phase} disconnected"
                    )));
                }
            }
        }
    }

    fn request(&self, client: &DapClient, phase: &str, arguments: Value) -> CoreResult<Value> {
        self.interval(phase)?;
        self.response(phase, client.begin(phase, arguments)?)
    }

    /// DAP can deliver the launch response either before initialized or only
    /// after configurationDone. Don't block sending configuration on that reply.
    pub(super) fn configure(
        &self,
        client: &DapClient,
        events: &mpsc::Receiver<Value>,
        method: &str,
        params: Value,
        done_supported: bool,
        config: &DebugSessionConfig,
    ) -> CoreResult<(
        Vec<Value>,
        Vec<SourceBreakpoint>,
        open_deveco_core::ExceptionBreakpoints,
    )> {
        self.interval(method)?;
        let request = client.begin(method, params)?;
        let mut replied = false;
        let mut buffered = Vec::new();
        let initial = &config.initial_breakpoints;
        let exceptions = if config.core_dump.is_some() {
            Default::default()
        } else {
            config.exceptions
        };
        if done_supported || !initial.is_empty() || client.initial_exceptions(exceptions).is_some()
        {
            loop {
                if !replied {
                    match request.response.try_recv() {
                        Ok(result) => {
                            result?;
                            replied = true;
                        }
                        Err(mpsc::TryRecvError::Empty) => {}
                        Err(mpsc::TryRecvError::Disconnected) => {
                            return Err(CoreError::ProcessFailed(
                                "DAP adapter disconnected".into(),
                            ));
                        }
                    }
                }
                match events.recv_timeout(self.interval("initialized")?) {
                    Ok(event) => match event["event"].as_str() {
                        Some("initialized") => break,
                        Some("capabilities") => {
                            client.update_capabilities(&event["body"]["capabilities"]);
                        }
                        Some("terminated" | "exited") => {
                            return Err(CoreError::ProcessFailed(
                                "DAP adapter terminated during startup".into(),
                            ));
                        }
                        _ if buffered.len() >= 512 => {
                            return Err(CoreError::ProcessFailed(
                                "Too many DAP events before initialized".into(),
                            ));
                        }
                        _ => buffered.push(event),
                    },
                    Err(mpsc::RecvTimeoutError::Timeout) => continue,
                    Err(mpsc::RecvTimeoutError::Disconnected) => {
                        return Err(CoreError::ProcessFailed(
                            "DAP adapter exited before initialized".into(),
                        ));
                    }
                }
            }
        }
        let mut grouped = BTreeMap::<&Path, Vec<&SourceBreakpoint>>::new();
        for bp in initial {
            grouped.entry(&bp.file).or_default().push(bp);
        }
        let mut applied = Vec::new();
        for (path, points) in grouped {
            let requested: Vec<_> = points
                .iter()
                .filter(|bp| bp.enabled)
                .map(|bp| DapClient::point(bp))
                .collect();
            let source_name = path.file_name().unwrap_or_default().to_string_lossy();
            let body = self.request(
                client,
                "setBreakpoints",
                json!({
                    "source": {"path": path.to_string_lossy(), "name": source_name},
                    "breakpoints": requested,
                    "sourceModified": false
                }),
            )?;
            let mut i = 0;
            for bp in points {
                if !bp.enabled {
                    applied.push(bp.clone());
                    continue;
                }
                let confirmed = &body["breakpoints"][i];
                i += 1;
                applied.push(SourceBreakpoint {
                    line: confirmed["line"]
                        .as_u64()
                        .and_then(|line| u32::try_from(line).ok())
                        .unwrap_or(bp.line),
                    verified: confirmed["verified"].as_bool().unwrap_or_default(),
                    ..bp.clone()
                });
            }
        }
        let applied_mode = if let Some(args) = client.initial_exceptions(exceptions) {
            self.request(client, "setExceptionBreakpoints", args)?;
            exceptions
        } else {
            Default::default()
        };
        if done_supported {
            self.request(client, "configurationDone", json!({}))?;
        }
        if !replied {
            self.response(method, request)?;
        }
        self.interval(method)?;
        Ok((buffered, applied, applied_mode))
    }
}

impl DapManager {
    /// Starts a DAP adapter selected by trusted host configuration. The caller
    /// supplies all process arguments and native launch/attach parameters.
    #[allow(clippy::too_many_arguments)]
    pub fn start_adapter(
        &self,
        executable: &Path,
        args: &[String],
        adapter_id: &str,
        method: &str,
        params: Value,
        config: DebugSessionConfig,
        cancelled: impl Fn() -> bool,
    ) -> CoreResult<DebugSessionHandle> {
        if !executable.is_absolute() || !executable.is_file() {
            return Err(CoreError::InvalidInput(
                "An absolute DAP executable path is required".into(),
            ));
        }
        if !matches!(method, "launch" | "attach")
            || adapter_id.trim().is_empty()
            || !params.is_object()
        {
            return Err(CoreError::InvalidInput(
                "Expected an adapter ID, launch or attach, and object parameters".into(),
            ));
        }
        let startup = Startup {
            deadline: Instant::now() + START_TIMEOUT,
            cancelled: &cancelled,
        };
        startup.interval("spawn")?;
        let argv = args.iter().map(String::as_str).collect::<Vec<_>>();
        let (client, events) = DapClient::spawn_process(
            executable,
            &argv,
            config.workspace_root.as_deref(),
            method == "launch",
        )?;
        let capabilities = startup.request(
            &client,
            "initialize",
            DapClient::initialize_args(adapter_id),
        )?;
        client.update_capabilities(&capabilities);
        let done_supported = capabilities["supportsConfigurationDoneRequest"]
            .as_bool()
            .unwrap_or(false);
        let (buffered, breakpoints, exception_mode) =
            startup.configure(&client, &events, method, params, done_supported, &config)?;
        let id = self.next_id.fetch_add(1, Ordering::Relaxed) + 1;
        self.publish_dap(
            client,
            events,
            buffered,
            DebugSessionSnapshot {
                session_id: format!("dap-{id}"),
                backend: DebugBackendKind::Plugin,
                watches: crate::inspection::pending(&config.watches),
                status: DebugSessionStatus::Running,
                breakpoints,
                exception_mode,
                console_lines: vec![format!("[dap] {method} via {adapter_id}")],
                ..Default::default()
            },
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dap_client::read_dap_frame;
    use std::io::Cursor;

    #[test]
    fn cancellation_and_deadlines_fail_at_every_startup_phase() {
        let expired = Startup {
            deadline: Instant::now(),
            cancelled: &|| false,
        };
        let cancelled = Startup {
            deadline: Instant::now() + START_TIMEOUT,
            cancelled: &|| true,
        };
        for phase in [
            "initialize",
            "attach",
            "launch",
            "initialized",
            "setBreakpoints",
            "configurationDone",
        ] {
            assert!(
                expired
                    .interval(phase)
                    .unwrap_err()
                    .to_string()
                    .contains("timed out")
            );
            assert!(
                cancelled
                    .interval(phase)
                    .unwrap_err()
                    .to_string()
                    .contains("cancelled")
            );
        }
    }

    #[test]
    fn oversized_and_ambiguous_dap_frames_are_rejected_before_allocating_the_body() {
        for header in [
            "Content-Length: 18446744073709551615\r\n\r\n".to_string(),
            "Content-Length: 1\r\nContent-Length: 2\r\n\r\n{}".to_string(),
            "a".repeat(8193),
        ] {
            assert!(read_dap_frame(&mut Cursor::new(header)).is_err());
        }
    }
}
