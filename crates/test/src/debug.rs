//! Attach to the test process without launching the application's normal ability.
use super::{HypiumRunner, Instrument, failure};
use open_deveco_core::{CoreResult, DebugSessionConfig, DebugSessionHandle, TestRunRequest};
use std::{
    net::TcpListener,
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};

pub(super) struct Session<'a> {
    pub runner: &'a HypiumRunner,
    pub app: &'a Instrument,
    forward: Option<(String, String)>,
    handle: Option<DebugSessionHandle>,
}

impl<'a> Session<'a> {
    pub fn new(runner: &'a HypiumRunner, app: &'a Instrument) -> Self {
        Self {
            runner,
            app,
            forward: None,
            handle: None,
        }
    }

    pub fn attach(
        &mut self,
        req: &TestRunRequest,
        settings: &DebugSessionConfig,
        cancel: &AtomicBool,
    ) -> CoreResult<DebugSessionHandle> {
        // The HDC client starts before the device process is registered.
        let deadline = Instant::now() + Duration::from_secs(10);
        let pid = loop {
            if cancel.load(Ordering::Acquire) {
                return Err(failure("Test cancelled"));
            }
            if let Some(pid) = self
                .runner
                .device
                .resolve_pid(&self.app.device, &self.app.bundle)?
            {
                break pid;
            }
            if Instant::now() >= deadline {
                return Err(failure("Timed out waiting for the test process"));
            }
            std::thread::sleep(Duration::from_millis(150));
        };
        let port = TcpListener::bind(("127.0.0.1", 0))
            .and_then(|l| l.local_addr())
            .map_err(failure)?
            .port();
        let local = format!("tcp:{port}");
        let remote = format!("ark:{pid}@Debugger");
        self.runner
            .device
            .port_forward(&self.app.device, &local, &remote)?;
        self.forward = Some((local, remote));
        let handle = self.runner.dap.start_session(DebugSessionConfig {
            device_id: self.app.device.clone(),
            bundle_name: self.app.bundle.clone(),
            workspace_root: Some(req.project.root.clone()),
            pid: Some(pid),
            local_debug_port: Some(port),
            product: Some(req.product.clone()),
            toolchain: Some(req.toolchain.clone()),
            initial_breakpoints: settings.initial_breakpoints.clone(),
            watches: settings.watches.clone(),
            exceptions: settings.exceptions,
            show_globals: settings.show_globals,
            ..Default::default()
        })?;
        self.handle = Some(handle.clone());
        Ok(handle)
    }

    pub fn close(self) -> CoreResult<()> {
        let stopped = self
            .handle
            .map(|handle| self.runner.dap.stop_session(&handle))
            .transpose();
        let removed = self
            .forward
            .map(|(local, remote)| {
                self.runner
                    .device
                    .remove_port_forward(&self.app.device, &local, &remote)
            })
            .transpose();
        stopped?;
        removed?;
        Ok(())
    }
}
