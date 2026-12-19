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
    app: Option<&'a Instrument>,
    pub port: Option<u16>,
    forward: Option<(String, String)>,
    handle: Option<DebugSessionHandle>,
}

impl<'a> Session<'a> {
    pub fn new(runner: &'a HypiumRunner, app: &'a Instrument) -> Self {
        Self {
            runner,
            app: Some(app),
            port: None,
            forward: None,
            handle: None,
        }
    }

    pub fn local(runner: &'a HypiumRunner) -> CoreResult<Self> {
        let port = TcpListener::bind(("127.0.0.1", 0))
            .and_then(|l| l.local_addr())
            .map_err(failure)?
            .port();
        Ok(Self {
            runner,
            app: None,
            port: Some(port),
            handle: None,
            forward: None,
        })
    }
    pub fn attached(&self) -> bool {
        self.handle.is_some()
    }

    pub fn ready(
        &self,
        req: &TestRunRequest,
        module: &open_deveco_core::ModuleInfo,
        started: std::time::SystemTime,
        event: &super::process::Event,
    ) -> CoreResult<bool> {
        if self.attached() {
            return Ok(false);
        }
        let Some(port) = self.port else {
            return Ok(matches!(event, super::process::Event::Spawned));
        };
        if !matches!(event, super::process::Event::Idle) {
            return Ok(false);
        }
        let log = module
            .root
            .join(".test")
            .join(&req.product)
            .join("intermediates/test/coverage_data/coverage.log");
        if !super::fresh(
            &log,
            &req.project.root.canonicalize().map_err(failure)?,
            started,
        ) {
            return Ok(false);
        }
        // Previewer writes this after binding the test listener. A probe connection
        // would consume its single debugger socket before the CDP handshake.
        use std::io::{Read, Seek, SeekFrom};
        let mut f = std::fs::File::open(&log).map_err(failure)?;
        let offset = f
            .metadata()
            .map_err(failure)?
            .len()
            .saturating_sub(64 * 1024);
        f.seek(SeekFrom::Start(offset)).map_err(failure)?;
        let mut bytes = vec![];
        f.take(64 * 1024).read_to_end(&mut bytes).map_err(failure)?;
        let marker = format!("Init tcp websocket {port}");
        Ok(String::from_utf8_lossy(&bytes)
            .lines()
            .any(|s| s.trim_end().ends_with(&marker)))
    }

    pub fn attach(
        &mut self,
        req: &TestRunRequest,
        settings: &DebugSessionConfig,
        cancel: &AtomicBool,
    ) -> CoreResult<DebugSessionHandle> {
        let Some(app) = self.app else {
            let handle = self.runner.dap.start_session(DebugSessionConfig {
                local_test: true,
                local_debug_port: self.port,
                workspace_root: Some(req.project.root.clone()),
                product: Some(req.product.clone()),
                toolchain: Some(req.toolchain.clone()),
                initial_breakpoints: settings.initial_breakpoints.clone(),
                watches: settings.watches.clone(),
                exceptions: settings.exceptions,
                ..Default::default()
            })?;
            self.handle = Some(handle.clone());
            return Ok(handle);
        };
        // The HDC client starts before the device process is registered.
        let deadline = Instant::now() + Duration::from_secs(10);
        let pid = loop {
            if cancel.load(Ordering::Acquire) {
                return Err(failure("Test cancelled"));
            }
            if let Some(pid) = self.runner.device.resolve_pid(&app.device, &app.bundle)? {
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
            .port_forward(&app.device, &local, &remote)?;
        self.forward = Some((local, remote));
        let handle = self.runner.dap.start_session(DebugSessionConfig {
            device_id: app.device.clone(),
            bundle_name: app.bundle.clone(),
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
            .zip(self.app)
            .map(|((local, remote), app)| {
                self.runner
                    .device
                    .remove_port_forward(&app.device, &local, &remote)
            })
            .transpose();
        stopped?;
        removed?;
        Ok(())
    }
}
