//! Run the desktop build service with the node's tools. Never forward host
//! executable overrides, the tablet's environment, or signing credentials.
use super::operations::{Operation, endpoint_url, wire};
use super::*;
use open_deveco_core::{
    BuildArtifact, BuildMode, BuildReport, BuildRequest, BuildService, BuildTarget, BuildTask,
    Sanitizer, ToolchainSettings,
};
use open_deveco_core::{
    HotReloadPatch, HvigorDaemon, HvigorTask, OhpmOperation, PackageAnalysisReport, ReleaseArchive,
    ReleasePlan,
};
use serde::Deserialize;
use std::{
    collections::VecDeque,
    sync::atomic::{AtomicBool, Ordering},
};

#[derive(Serialize, Deserialize)]
pub(super) struct Build {
    #[serde(default)]
    extra_args: Vec<String>,
    #[serde(default)]
    environment: Vec<(String, String)>,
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

// CLI flags use camel case, dashes, dots and underscores depending on the
// tool. Validate both RPC directions, before serialization and before use.
fn sensitive(value: &str) -> bool {
    let value = value.to_ascii_uppercase();
    if value.contains(['\0', '\n', '\r'])
        || value.contains("BEARER ")
        || value.contains("BASIC ")
        || value.contains("GITHUB_PAT_")
        || value.contains("GHP_")
        || value.contains("-----BEGIN ")
        || value
            .split_once("://")
            .is_some_and(|(_, tail)| tail.contains(['@', '?', '#']))
    {
        return true;
    }
    let normalized: String = value.chars().filter(char::is_ascii_alphanumeric).collect();
    [
        "PASSWORD",
        "PASSWD",
        "TOKEN",
        "SECRET",
        "PRIVATEKEY",
        "CREDENTIAL",
        "KEYPASS",
        "KSPASS",
        "STOREPASS",
        "KEYSTORE",
        "AUTHORIZATION",
        "APIKEY",
        "ACCESSKEY",
        "CLIENTKEY",
        "COOKIE",
    ]
    .iter()
    .any(|key| normalized.contains(key))
        || value.split(['=', ':']).next().is_some_and(|key| {
            let key = key.trim_start_matches('-');
            matches!(key, "AUTH" | "PASS" | "PWD") || key.ends_with("_PASS")
        })
}

pub(super) fn validate(args: &[String], env: &[(String, String)]) -> CoreResult<()> {
    if args.iter().any(|arg| sensitive(arg))
        || env.iter().any(|(k, v)| {
            k.is_empty()
                || !k.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
                || sensitive(k)
                || sensitive(v)
                || matches!(
                    k.to_ascii_uppercase().as_str(),
                    "PATH"
                        | "HOME"
                        | "LD_PRELOAD"
                        | "DYLD_INSERT_LIBRARIES"
                        | "NODE_OPTIONS"
                        | "JAVA_TOOL_OPTIONS"
                        | "SHELL"
                )
        })
    {
        return Err(invalid(
            "Configure credentials and tool paths on the development node",
        ));
    }
    Ok(())
}

impl Build {
    fn prepare(
        conn: &Connection,
        req: &BuildRequest,
        sync: bool,
        reload: bool,
    ) -> CoreResult<Self> {
        if conn.root != req.workspace_root {
            return Err(invalid("Connect the active project before building"));
        }
        validate(&req.extra_args, &req.environment)?;
        Ok(Self {
            extra_args: req.extra_args.clone(),
            environment: req.environment.clone(),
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
        })
    }
    #[cfg(feature = "server")]
    pub(super) fn request(self, node: &Node) -> CoreResult<BuildRequest> {
        let r = self;
        validate(&r.extra_args, &r.environment)?;
        Ok(BuildRequest {
            extra_args: r.extra_args,
            environment: r.environment,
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
        })
    }
}

impl Client {
    fn execute(&self, req: &BuildRequest, sync: bool, reload: bool) -> CoreResult<BuildReport> {
        let conn = self.connection()?;
        let request = Build::prepare(&conn, req, sync, reload)?;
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
        let report: BuildReport = conn.call("build", &request)?;
        if stop.load(Ordering::Acquire) || !Arc::ptr_eq(&self.connection()?, conn) {
            return Err(failed("Build cancelled"));
        }
        Self::local_report(conn, report)
    }

    fn local_report(conn: &Connection, mut report: BuildReport) -> CoreResult<BuildReport> {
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

impl Connection {
    fn operation<T: DeserializeOwned>(&self, op: Operation) -> CoreResult<T> {
        self.call("operations", &op)
    }
    fn operation_report(&self, op: Operation) -> CoreResult<BuildReport> {
        let report = self.operation(op)?;
        self.synchronize()?;
        Client::local_report(self, report)
    }
    fn patch(
        &self,
        req: &BuildRequest,
        installed: &Path,
        allow_unchanged: bool,
    ) -> CoreResult<Option<HotReloadPatch>> {
        let mut patch: Option<HotReloadPatch> = self.operation(Operation::Patch(
            Build::prepare(self, req, false, false)?,
            self.relative(installed)?,
            allow_unchanged,
        ))?;
        if let Some(p) = &mut patch {
            p.package = self.download(wire(&p.package)?)?;
        }
        Ok(patch)
    }
}

impl BuildService for Client {
    fn hvigor_tasks(
        &self,
        req: &BuildRequest,
        modules: &[(String, String)],
    ) -> CoreResult<Vec<HvigorTask>> {
        let c = self.project_connection(&req.workspace_root)?;
        c.operation(Operation::Tasks(
            Build::prepare(&c, req, false, false)?,
            modules.to_vec(),
        ))
    }
    fn run_hvigor_task(&self, req: &BuildRequest, task: &HvigorTask) -> CoreResult<BuildReport> {
        let c = self.project_connection(&req.workspace_root)?;
        c.operation_report(Operation::Task(
            Build::prepare(&c, req, false, false)?,
            task.clone(),
        ))
    }
    fn hvigor_daemon(&self, req: &BuildRequest, command: HvigorDaemon) -> CoreResult<BuildReport> {
        let c = self.project_connection(&req.workspace_root)?;
        c.operation_report(Operation::Daemon(
            Build::prepare(&c, req, false, false)?,
            command,
        ))
    }
    fn run_restool(
        &self,
        root: &Path,
        args: &[String],
        _: &ToolchainSettings,
    ) -> CoreResult<BuildReport> {
        validate(args, &[])?;
        let c = self.connection()?;
        let dir = c.relative(root)?;
        let args = args
            .iter()
            .map(|arg| {
                if Path::new(arg).is_absolute() {
                    Ok(format!("project:/{}", c.relative(Path::new(arg))?))
                } else {
                    Ok(arg.clone())
                }
            })
            .collect::<CoreResult<Vec<_>>>()?;
        c.synchronize()?;
        c.operation_report(Operation::Restool(dir, args))
    }
    fn run_ohpm_rs(
        &self,
        root: &Path,
        op: &OhpmOperation,
        reg: Option<&str>,
    ) -> CoreResult<BuildReport> {
        self.run_ohpm_with_proxy(root, op, reg, None)
    }
    fn run_ohpm_with_proxy(
        &self,
        root: &Path,
        op: &OhpmOperation,
        reg: Option<&str>,
        proxy: Option<&str>,
    ) -> CoreResult<BuildReport> {
        let c = self.connection()?;
        let dir = c.relative(root)?;
        c.synchronize()?;
        c.operation_report(Operation::Ohpm(
            dir,
            op.clone(),
            endpoint_url(reg)?,
            endpoint_url(proxy)?,
        ))
    }
    fn analyze_package(&self, path: &Path) -> CoreResult<PackageAnalysisReport> {
        let c = self.connection()?;
        sync::package_input(&c.relative(path)?, false)?;
        c.operation(Operation::Analyze(c.upload(path)?))
    }
    fn sign_hap(&self, root: &Path, product: &str, unsigned: &Path) -> CoreResult<BuildArtifact> {
        let c = self.connection()?;
        if c.root != root {
            return Err(invalid("Connect the active project first"));
        }
        sync::package_input(&c.relative(unsigned)?, true)?;
        c.synchronize()?;
        let mut signed: BuildArtifact =
            c.operation(Operation::Sign(product.to_owned(), c.upload(unsigned)?))?;
        signed.output_path = c.download(wire(&signed.output_path)?)?;
        Ok(signed)
    }
    fn release(
        &self,
        root: &Path,
        _: &ToolchainSettings,
        plans: &[ReleasePlan],
    ) -> CoreResult<Vec<ReleaseArchive>> {
        let c = self.project_connection(root)?;
        let mut plans = plans.to_vec();
        for m in plans.iter_mut().flat_map(|p| &mut p.modules) {
            m.directory = c.relative(&root.join(&m.directory))?.into();
        }
        let mut archives: Vec<ReleaseArchive> = c.operation(Operation::Release(plans))?;
        for a in &mut archives {
            a.directory = c.download_directory(wire(&a.directory)?)?;
        }
        Ok(archives)
    }
    fn build_patch(&self, req: &BuildRequest, installed: &Path) -> CoreResult<HotReloadPatch> {
        self.project_connection(&req.workspace_root)?
            .patch(req, installed, false)?
            .ok_or_else(|| failed("Missing remote patch"))
    }
    fn build_update(
        &self,
        req: &BuildRequest,
        installed: &Path,
    ) -> CoreResult<Option<HotReloadPatch>> {
        self.project_connection(&req.workspace_root)?
            .patch(req, installed, true)
    }
    fn patch_applied(&self, req: &BuildRequest, patch: &HotReloadPatch) -> CoreResult<()> {
        let c = self.project_connection(&req.workspace_root)?;
        let mut patch = patch.clone();
        patch.package = c.relative(&patch.package)?.into();
        c.operation(Operation::Applied(
            Build::prepare(&c, req, false, false)?,
            patch,
        ))
    }

    fn name(&self) -> &'static str {
        "harmonyos-companion"
    }
    fn companion(&self) -> Option<&dyn CompanionService> {
        Some(self)
    }
    fn sync_project(&self, workspace_root: &Path) -> CoreResult<()> {
        self.run_sync(workspace_root, &ToolchainSettings::default())
            .and_then(|r| {
                if r.success {
                    Ok(())
                } else {
                    Err(failed("Remote project synchronization failed"))
                }
            })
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
    let (sync, reload) = (r.sync, r.reload);
    let req = r.request(node)?;
    let report = if sync {
        service.run_sync_for(&req)
    } else if reload {
        service.run_reloadable(&req)
    } else {
        service.run_build(&req)
    }?;
    wire_report(node, report)
}

#[cfg(feature = "server")]
pub(super) fn wire_report(node: &Node, mut report: BuildReport) -> CoreResult<serde_json::Value> {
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

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn custom_build_arguments_cannot_forward_credentials_or_paths() {
        assert!(validate(&["--offline".into()], &[("CI".into(), "true".into())]).is_ok());
        for value in [
            "--password=test",
            "--api-key",
            "--key-pass",
            "--ks-pass",
            "-Papi.key=hidden",
            "ARKUIX_STORE_PASS=hidden",
            "https://user:pass@host/path",
            "https://registry.test/?k=hidden",
            "Authorization: Basic hidden",
            "Bearer hidden",
            "--auth",
        ] {
            assert!(validate(&[value.into()], &[]).is_err());
            assert!(validate(&[], &[("BUILD_MODE".into(), value.into())]).is_err());
        }
        assert!(
            validate(
                &[],
                &[(
                    "REGISTRY".into(),
                    "https://registry.example.test/repo".into()
                )]
            )
            .is_ok()
        );
        assert!(validate(&[], &[("ACCESS_TOKEN".into(), "key".into())]).is_err());
        assert!(validate(&[], &[("Path".into(), "tmp".into())]).is_err());
    }
}
