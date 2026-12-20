//! Run the desktop build service with the node's tools. Never forward host
//! executable overrides, the tablet's environment, or signing credentials.
use super::*;
use open_deveco_core::{
    BuildArtifact, BuildMode, BuildReport, BuildRequest, BuildService, BuildTarget, BuildTask,
    Sanitizer, ToolchainSettings,
};
use serde::Deserialize;
use std::{
    collections::VecDeque,
    sync::atomic::{AtomicBool, Ordering},
};

#[derive(Serialize, Deserialize)]
struct Build {
    sync: bool,
    reload: bool,
    module: String,
    product: String,
    target: Option<BuildTarget>,
    task: BuildTask,
    folder: Option<String>,
    target_name: String,
    mode: BuildMode,
    sign: bool,
    sanitizer: Option<Sanitizer>,
    #[serde(default)]
    debug_line: bool,
    black_coverage: bool,
    binxo: bool,
}

#[derive(Default)]
pub(crate) struct Builds {
    active: Mutex<Option<Arc<AtomicBool>>>,
    lines: Mutex<VecDeque<String>>,
}

impl Client {
    fn execute(&self, req: &BuildRequest, sync: bool, reload: bool) -> CoreResult<BuildReport> {
        let conn = self.connection()?;
        if conn.root != req.workspace_root {
            return Err(invalid("Connect the active project before building"));
        }
        if !req.extra_args.is_empty() || !req.environment.is_empty() {
            return Err(invalid(
                "Use node build settings instead of local arguments or environment variables",
            ));
        }
        let request = Build {
            sync,
            reload,
            module: req.module_name.clone(),
            product: req.product_name.clone(),
            target: req.target,
            task: req.task,
            folder: req
                .module_root
                .as_ref()
                .map(|p| conn.relative(p))
                .transpose()?,
            target_name: req.target_name.clone(),
            mode: req.build_mode.clone(),
            sign: req.sign,
            sanitizer: req.sanitizer,
            debug_line: req.debug_line,
            black_coverage: req.black_coverage,
            binxo: req.binxo,
        };
        let stop = Arc::new(AtomicBool::new(false));
        {
            let mut slot = self.builds.active.lock().unwrap_or_else(|e| e.into_inner());
            if slot.is_some() {
                return Err(failed("Another remote build is active"));
            }
            *slot = Some(stop.clone());
        }
        self.builds
            .lines
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clear();
        let result = self.perform(&conn, request, &stop);
        stop.store(true, Ordering::Release);
        self.builds
            .active
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take();
        result
    }

    fn perform(
        &self,
        conn: &Arc<Connection>,
        request: Build,
        stop: &Arc<AtomicBool>,
    ) -> CoreResult<BuildReport> {
        conn.synchronize()?;
        if stop.load(Ordering::Acquire) || !Arc::ptr_eq(&self.connection()?, conn) {
            return Err(failed("Build cancelled"));
        }
        let builds = self.builds.clone();
        let node = conn.clone();
        let done = stop.clone();
        std::thread::spawn(move || {
            while !done.load(Ordering::Acquire) {
                std::thread::sleep(Duration::from_millis(200));
                if done.load(Ordering::Acquire) {
                    break;
                }
                let Ok(lines) = node.call::<Vec<String>>("output", &()) else {
                    break;
                };
                let mut output = builds.lines.lock().unwrap_or_else(|e| e.into_inner());
                if done.load(Ordering::Acquire) {
                    break;
                }
                output.extend(lines);
                let excess = output.len().saturating_sub(4000);
                output.drain(..excess);
            }
        });
        let mut report: BuildReport = conn.call("build", &request)?;
        if stop.load(Ordering::Acquire) || !Arc::ptr_eq(&self.connection()?, conn) {
            return Err(failed("Build cancelled"));
        }
        if let Some(artifact) = &mut report.artifact {
            artifact.output_path = conn.download(
                artifact
                    .output_path
                    .to_str()
                    .ok_or_else(|| invalid("Bad artifact path"))?,
            )?;
        }
        for diagnostic in &mut report.diagnostics {
            diagnostic.file = join(
                &conn.root,
                diagnostic
                    .file
                    .to_str()
                    .ok_or_else(|| invalid("Bad diagnostic path"))?,
            )?;
        }
        Ok(report)
    }
}

impl BuildService for Client {
    fn name(&self) -> &'static str {
        "harmonyos-companion"
    }
    fn companion(&self) -> Option<&dyn CompanionService> {
        Some(self)
    }
    fn sync_project(&self, workspace_root: &Path) -> CoreResult<()> {
        self.run_sync(workspace_root, &ToolchainSettings::default())
            .map(|_| ())
    }
    fn run_sync(&self, workspace_root: &Path, _: &ToolchainSettings) -> CoreResult<BuildReport> {
        self.run_sync_for(&BuildRequest {
            workspace_root: workspace_root.to_path_buf(),
            ..Default::default()
        })
    }
    fn run_sync_for(&self, req: &BuildRequest) -> CoreResult<BuildReport> {
        self.execute(req, true, false)
    }
    fn build(
        &self,
        workspace_root: &Path,
        target: BuildTarget,
        sign: bool,
    ) -> CoreResult<BuildArtifact> {
        self.run_build(&BuildRequest {
            workspace_root: workspace_root.to_path_buf(),
            target: Some(target),
            sign,
            ..Default::default()
        })?
        .artifact
        .ok_or_else(|| failed("The remote build did not produce an artifact"))
    }
    fn run_build(&self, req: &BuildRequest) -> CoreResult<BuildReport> {
        self.execute(req, false, false)
    }
    fn run_reloadable(&self, req: &BuildRequest) -> CoreResult<BuildReport> {
        self.execute(req, false, true)
    }
    fn drain_output(&self) -> Vec<String> {
        self.builds
            .lines
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .drain(..)
            .collect()
    }
    fn cancel_active(&self) -> CoreResult<()> {
        if let Some(stop) = self
            .builds
            .active
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
        {
            stop.store(true, Ordering::Release);
            let conn = self.connection()?;
            std::thread::spawn(move || {
                let _ = conn.call::<()>("cancel", &());
            });
        }
        Ok(())
    }
}

#[cfg(feature = "server")]
pub(crate) fn handle(
    node: &Node,
    method: &str,
    args: serde_json::Value,
) -> CoreResult<serde_json::Value> {
    let service = &node.services.build;
    match method {
        "cancel" => {
            service.cancel_active()?;
            return Ok(serde_json::Value::Null);
        }
        "output" => return serde_json::to_value(service.drain_output()).map_err(failed),
        _ => {}
    }
    let _guard = node
        .building
        .try_lock()
        .map_err(|_| failed("Another build is running"))?;
    let r: Build = serde_json::from_value(args).map_err(invalid)?;
    let req = BuildRequest {
        workspace_root: node.root.clone(),
        module_name: r.module,
        product_name: r.product,
        target: r.target,
        task: r.task,
        module_root: r.folder.as_deref().map(|p| node.resolve(p)).transpose()?,
        target_name: r.target_name,
        build_mode: r.mode,
        sign: r.sign,
        toolchain: node.toolchain(),
        sanitizer: r.sanitizer,
        debug_line: r.debug_line,
        black_coverage: r.black_coverage,
        binxo: r.binxo,
        ..Default::default()
    };
    let mut report = if r.sync {
        service.run_sync_for(&req)
    } else if r.reload {
        service.run_reloadable(&req)
    } else {
        service.run_build(&req)
    }?;
    if let Some(artifact) = &mut report.artifact {
        artifact.output_path = relative(&node.root, &artifact.output_path)?.into();
    }
    for diagnostic in &mut report.diagnostics {
        if diagnostic.file.is_absolute() {
            diagnostic.file = relative(&node.root, &diagnostic.file)
                .unwrap_or_default()
                .into();
        } else if cfg!(windows) {
            diagnostic.file = diagnostic.file.to_string_lossy().replace('\\', "/").into();
        }
    }
    serde_json::to_value(report).map_err(failed)
}
