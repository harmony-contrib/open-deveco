//! User-configured native DAP sidecars. No shell, PATH lookup or workspace adapter discovery.
use std::{
    path::{Path, PathBuf},
    sync::{atomic::Ordering, mpsc},
    time::{Duration, Instant},
};

use open_deveco_core::{
    CoreError, CoreResult, DebugBackendKind, DebugSessionConfig, DebugSessionHandle,
    DebugSessionSnapshot, DebugSessionStatus, PluginDebugLaunchRequest, PluginDebugStartRequest,
    PluginDebugTaskDefinition, SourceBreakpoint, validate_loopback_host,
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
        let cpp = (config.enable_native_lldb
            && config.core_dump.is_none()
            && config.native_exceptions != (false, false))
            .then(|| client.cpp_filters(config.native_exceptions))
            .transpose()?;
        if cpp.is_some()
            || done_supported
            || !initial.is_empty()
            || client.initial_exceptions(exceptions).is_some()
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
        let mut applied = Vec::new();
        for (path, points) in crate::manager::group_breakpoints(initial) {
            applied.extend(
                client
                    .replace_points(&path, &points, |cmd, args| self.request(client, cmd, args))?,
            );
        }
        let applied_mode = if let Some(args) = cpp {
            self.request(client, "setExceptionBreakpoints", args)?;
            Default::default()
        } else if let Some(args) = client.initial_exceptions(exceptions) {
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

    /// Resolve, schema-validate, and launch a plugin/Zed DAP adapter using
    /// either stdio pipes or strictly loopback TCP transport.
    pub fn start_plugin_adapter(
        &self,
        request: &PluginDebugLaunchRequest,
        config: DebugSessionConfig,
        cancelled: impl Fn() -> bool,
    ) -> CoreResult<DebugSessionHandle> {
        if request.plugin_id.trim().is_empty() || request.adapter_name.trim().is_empty() {
            return Err(CoreError::InvalidInput(
                "Plugin ID and debug adapter name are required".into(),
            ));
        }
        let workspace_root = config
            .workspace_root
            .as_deref()
            .filter(|root| root.is_dir())
            .ok_or_else(|| {
                CoreError::InvalidInput(
                    "An existing workspace directory is required for DAP".into(),
                )
            })?;
        let provider = self
            .plugin_provider_opt()
            .ok_or(CoreError::NotImplemented("plugin debug adapter provider"))?;
        let schema = provider
            .debug_adapter_schema(&request.plugin_id, &request.adapter_name)
            .map_err(CoreError::InvalidInput)?;

        let label = if request.label.trim().is_empty() {
            request.adapter_name.clone()
        } else {
            request.label.clone()
        };
        let task_def = PluginDebugTaskDefinition {
            label: label.clone(),
            adapter: request.adapter_name.clone(),
            config: request.config.clone(),
            tcp_connection: request.tcp_connection.clone(),
        };

        let startup = Startup {
            deadline: Instant::now() + START_TIMEOUT,
            cancelled: &cancelled,
        };
        startup.interval("resolve")?;

        let binary = provider
            .get_dap_binary(
                &request.plugin_id,
                &request.adapter_name,
                &task_def,
                request.user_installed_path.as_deref(),
                workspace_root,
            )
            .map_err(CoreError::ProcessFailed)?;

        let launch_params: Value = serde_json::from_str(&binary.request_args.configuration)
            .map_err(|e| {
                CoreError::InvalidInput(format!("Invalid debug adapter JSON configuration: {e}"))
            })?;
        if !launch_params.is_object() {
            return Err(CoreError::InvalidInput(
                "Debug adapter configuration must be a JSON object".into(),
            ));
        }
        if let Some(schema_doc) = schema.as_ref() {
            crate::schema::validate(schema_doc, &launch_params)?;
        }

        let method = match binary.request_args.request {
            PluginDebugStartRequest::Launch => "launch",
            PluginDebugStartRequest::Attach => "attach",
        };
        for key in binary.envs.keys() {
            if key.is_empty() || key.contains(['=', '\0']) {
                return Err(CoreError::InvalidInput(format!(
                    "Invalid DAP environment variable name '{key}'"
                )));
            }
        }
        let env_pairs: Vec<(&str, &str)> = binary
            .envs
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_str()))
            .collect();
        let cwd: Option<PathBuf> = match binary
            .cwd
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            Some(raw) => {
                let p = Path::new(raw);
                let resolved = if p.is_absolute() {
                    p.to_path_buf()
                } else {
                    workspace_root.join(p)
                };
                if !resolved.is_dir() {
                    return Err(CoreError::InvalidInput(format!(
                        "DAP working directory does not exist: {}",
                        resolved.display()
                    )));
                }
                Some(resolved)
            }
            None => Some(workspace_root.to_path_buf()),
        };

        startup.interval("spawn")?;
        let argv: Vec<&str> = binary.arguments.iter().map(String::as_str).collect();
        let (client, events) = if let Some(tcp) = &binary.connection {
            let host_str = tcp.host.to_string();
            let addrs =
                validate_loopback_host(&host_str, tcp.port).map_err(CoreError::InvalidInput)?;
            let timeout = tcp
                .timeout_ms
                .map(Duration::from_millis)
                .unwrap_or(START_TIMEOUT)
                .clamp(Duration::from_millis(200), Duration::from_secs(30));
            if let Some(cmd_raw) = binary.command.as_deref() {
                let executable = Path::new(cmd_raw);
                if !executable.is_absolute() || !executable.is_file() {
                    return Err(CoreError::InvalidInput(format!(
                        "Resolved DAP executable is missing or not absolute: {cmd_raw}"
                    )));
                }
                DapClient::spawn_tcp_adapter(
                    executable,
                    &argv,
                    &env_pairs,
                    cwd.as_deref(),
                    &host_str,
                    tcp.port,
                    timeout,
                    method == "launch",
                    &cancelled,
                )?
            } else {
                DapClient::connect_tcp_loopback(
                    &addrs,
                    timeout,
                    method == "launch",
                    None,
                    &cancelled,
                )?
            }
        } else if let Some(cmd_raw) = binary.command.as_deref() {
            let executable = Path::new(cmd_raw);
            if !executable.is_absolute() || !executable.is_file() {
                return Err(CoreError::InvalidInput(format!(
                    "Resolved DAP executable is missing or not absolute: {cmd_raw}"
                )));
            }
            DapClient::spawn_process_with_env(
                executable,
                &argv,
                &env_pairs,
                cwd.as_deref(),
                method == "launch",
            )?
        } else {
            return Err(CoreError::InvalidInput(
                "Plugin DAP adapter returned neither command nor TCP connection".into(),
            ));
        };

        let capabilities = startup.request(
            &client,
            "initialize",
            DapClient::initialize_args(&request.adapter_name),
        )?;
        client.update_capabilities(&capabilities);
        let done_supported = capabilities["supportsConfigurationDoneRequest"]
            .as_bool()
            .unwrap_or(false);
        let (buffered, breakpoints, exception_mode) = startup.configure(
            &client,
            &events,
            method,
            launch_params,
            done_supported,
            &config,
        )?;
        let id = self.next_id.fetch_add(1, Ordering::Relaxed) + 1;
        let transport_note = binary.connection.as_ref().map_or_else(
            || "stdio".to_owned(),
            |c| format!("tcp:{}:{}", c.host, c.port),
        );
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
                console_lines: vec![format!(
                    "[dap] {method} via {} ({transport_note})",
                    request.adapter_name
                )],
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
