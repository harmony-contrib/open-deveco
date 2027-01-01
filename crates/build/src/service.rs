use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant, SystemTime};

use open_deveco_core::{
    BuildArtifact, BuildBackend, BuildReport, BuildRequest, BuildService, BuildTarget, BuildTask,
    CoreError, CoreResult, HvigorTask, OhpmOperation, SigningProvider, ToolchainSettings,
};

use crate::runner::{
    CommandSpec, resolve_executable, run_streaming_command, toolchain_env_and_paths,
};
use crate::{BuildRunner, arkdown, hvigor, parser, signing};

impl BuildRunner {
    pub(super) fn check_build_before(&self, req: &BuildRequest, operation: &str) -> CoreResult<()> {
        let Some(plugins) = &self.plugins else {
            return Ok(());
        };
        let input = open_deveco_core::plugin::BuildBeforeInput {
            operation: operation.to_owned(),
            module_name: req.module_name.clone(),
            product_name: req.product_name.clone(),
            target_name: req.target_name.clone(),
            build_mode: req.build_mode.as_str().to_owned(),
            target: req.target.unwrap_or_default().as_str().to_owned(),
            workspace_root: req.workspace_root.to_string_lossy().into_owned(),
        };
        let outcome = open_deveco_core::plugin::invoke_build_before(
            plugins,
            &input,
            Some(self.cancel_flag.as_ref()),
        );
        for warning in &outcome.warnings {
            if let Ok(mut out) = self.stream_output.lock() {
                out.push(format!("[build.before warning] {warning}"));
            }
        }
        if !outcome.allowed {
            let reason = outcome
                .reason
                .unwrap_or_else(|| "Blocked by build.before plugin".into());
            if let Ok(mut out) = self.stream_output.lock() {
                out.push(format!("[build.before] {reason}"));
            }
            return Err(CoreError::InvalidInput(format!(
                "build.before blocked build: {reason}"
            )));
        }
        Ok(())
    }

    pub(super) fn execute(
        &self,
        root: &Path,
        tools: &ToolchainSettings,
        commands: Vec<(PathBuf, Vec<String>)>,
        environment: &[(String, String)],
    ) -> CoreResult<BuildReport> {
        self.execute_with_outputs(root, tools, commands, environment)
            .map(|(report, _, _)| report)
    }

    fn execute_with_outputs(
        &self,
        root: &Path,
        tools: &ToolchainSettings,
        commands: Vec<(PathBuf, Vec<String>)>,
        environment: &[(String, String)],
    ) -> CoreResult<(BuildReport, Vec<String>, Option<i32>)> {
        let mut exit = None;
        let mut outputs = Vec::new();
        let started = Instant::now();
        let mut logs = Vec::new();
        let mut task_timings = Vec::new();
        let mut success = false;
        for (program, args) in commands {
            if self.cancel_flag.load(Ordering::SeqCst) {
                return Err(CoreError::ProcessFailed("build cancelled".into()));
            }
            let (mut extra_env, extra_path_dirs) = toolchain_env_and_paths(tools);
            crate::runner::extend_environment(&mut extra_env, environment)?;
            // Hvigor reads the JVM daemon limit from Xmx for daemon children.
            if let Some(xmx) = args
                .windows(2)
                .find(|pair| pair[0] == "--Xmx")
                .map(|pair| pair[1].clone())
            {
                extra_env.push(("Xmx".to_owned(), xmx));
            }
            let watching = args.ends_with(&["--action".to_owned(), "hot-reload-build".to_owned()]);
            let initial_compile_only =
                args.ends_with(&["--action".into(), "hot-reload-compile".into()]);
            let timeout = Duration::from_secs(if watching {
                3600
            } else if args.first().is_some_and(|a| a == "build") {
                600
            } else {
                300
            });
            // Hvigor wrappers place the task after --mode and all options.
            // Other backends, including Arkdown, lead with the subcommand.
            let step = if args.first().is_some_and(|a| a == "--mode") {
                args.last()
            } else {
                args.first()
            }
            .cloned()
            .unwrap_or_default();
            let module = args
                .windows(2)
                .find(|pair| pair[0] == "--module")
                .map(|p| p[1].clone())
                .unwrap_or_default();
            let offset = started.elapsed().as_millis() as u64;
            let result = run_streaming_command(
                &CommandSpec {
                    program,
                    args,
                    cwd: root.to_owned(),
                    extra_env,
                    extra_path_dirs,
                    timeout,
                    initial_compile_only,
                },
                &self.stream_output,
                &self.cancel_flag,
            )?;
            exit = result.exit_code;
            success = result.success() || (watching && result.cancelled);
            log::info!(
                "Build step exited {:?} in {} ms",
                result.exit_code,
                result.elapsed_ms
            );
            let log_base = logs.len();
            let mut parsed = parser::task_timings(&result.lines, &module);
            if parsed.is_empty() {
                task_timings.push(open_deveco_core::BuildTaskTiming {
                    task: step,
                    module,
                    elapsed_ms: result.elapsed_ms,
                    start_ms: Some(offset),
                    thread: "Main Thread".into(),
                    log_indices: (log_base..log_base + result.lines.len()).collect(),
                    ..Default::default()
                });
            } else {
                for item in &mut parsed {
                    for idx in &mut item.log_indices {
                        *idx += log_base;
                    }
                }
                task_timings.extend(parsed);
            }
            logs.extend(result.lines);
            outputs = result.outputs;
            if !success {
                break;
            }
        }
        let report = BuildReport {
            reload_ready: false,
            task_timings,
            success,
            diagnostics: parser::parse_diagnostics(root, &logs),
            logs,
            elapsed_ms: started.elapsed().as_millis() as u64,
            artifact: None,
            ..Default::default()
        };
        Ok((report, outputs, exit))
    }
}

impl BuildService for BuildRunner {
    fn arkdown_version(&self, toolchain: &ToolchainSettings) -> CoreResult<Option<String>> {
        self.detect_arkdown_version(toolchain)
    }
    fn arkdown_install_plan(
        &self,
        toolchain: &ToolchainSettings,
    ) -> open_deveco_core::ToolInstallPlan {
        Self::plan_arkdown_install(toolchain)
    }
    fn install_arkdown(
        &self,
        toolchain: &ToolchainSettings,
        on_log: &mut (dyn FnMut(String) + Send),
    ) -> CoreResult<Option<PathBuf>> {
        self.install_arkdown_cli(toolchain, on_log)
    }
    fn install_ohpm_rs(
        &self,
        toolchain: &ToolchainSettings,
        on_log: &mut (dyn FnMut(String) + Send),
    ) -> CoreResult<Option<PathBuf>> {
        self.install_ohpm_rs_cli(toolchain, on_log)
    }
    fn cancel_tool_installs(&self) -> CoreResult<()> {
        self.install_control.cancel(true, true);
        Ok(())
    }
    fn hvigor_tasks(
        &self,
        req: &BuildRequest,
        modules: &[(String, String)],
    ) -> CoreResult<Vec<HvigorTask>> {
        hvigor::list(self, req, modules)
    }
    fn hvigor_daemon(
        &self,
        req: &BuildRequest,
        command: open_deveco_core::HvigorDaemon,
    ) -> CoreResult<BuildReport> {
        use open_deveco_core::HvigorDaemon;
        self.cancel_flag.store(false, Ordering::SeqCst);
        let flag = match command {
            HvigorDaemon::Status => "--status-daemon",
            HvigorDaemon::Stop => "--stop-daemon",
        };
        self.execute(
            &req.workspace_root,
            &req.toolchain,
            vec![(hvigor::wrapper(req)?, vec![flag.into()])],
            &req.environment,
        )
    }

    fn run_hvigor_task(&self, req: &BuildRequest, task: &HvigorTask) -> CoreResult<BuildReport> {
        self.check_build_before(req, "task")?;
        hvigor::run(self, req, task)
    }

    fn agc_adapter(&self) -> Option<&dyn open_deveco_core::cloud::AgcAdapter> {
        Some(self)
    }
    fn cloud_runtime(&self) -> Option<&dyn open_deveco_core::cloud::CloudRuntime> {
        Some(self)
    }
    fn analyze_package(&self, path: &Path) -> CoreResult<open_deveco_core::PackageAnalysisReport> {
        crate::analyzer::analyze(path)
    }
    fn compare_packages(
        &self,
        base: &Path,
        target: &Path,
    ) -> CoreResult<open_deveco_core::PackageComparison> {
        crate::analyzer::compare(base, target)
    }
    fn extract_package_entry(
        &self,
        archive: &Path,
        entry: &str,
        destination: &Path,
    ) -> CoreResult<u64> {
        crate::analyzer::extract(archive, entry, destination)
    }
    fn analyze_trace(&self, path: &Path) -> CoreResult<open_deveco_core::BuildAnalysis> {
        parser::trace(path)
    }
    fn build_history(&self, root: &Path) -> CoreResult<Vec<open_deveco_core::BuildAnalysis>> {
        parser::history(root)
    }

    fn release(
        &self,
        root: &Path,
        tools: &ToolchainSettings,
        plans: &[open_deveco_core::ReleasePlan],
    ) -> CoreResult<Vec<open_deveco_core::ReleaseArchive>> {
        self.publish_local(
            root,
            tools,
            plans,
            &open_deveco_core::model::MemorySettings::default(),
        )
    }
    fn release_with_memory(
        &self,
        root: &Path,
        tools: &ToolchainSettings,
        plans: &[open_deveco_core::ReleasePlan],
        memory: &open_deveco_core::model::MemorySettings,
    ) -> CoreResult<Vec<open_deveco_core::ReleaseArchive>> {
        self.publish_local(root, tools, plans, memory)
    }
    fn apply_whitescan_rules(
        &self,
        root: &Path,
        module: &str,
        mode: &str,
        entries: &[open_deveco_core::WhiteScanEntry],
    ) -> CoreResult<PathBuf> {
        crate::whitescan::apply_entries(root, module, mode, entries)
    }

    fn signing_provider(&self) -> Option<&dyn SigningProvider> {
        Some(self)
    }

    fn name(&self) -> &'static str {
        "build-runner(ohpm-core+arkdown+hvigor+sign)"
    }

    fn sync_project(&self, root: &Path) -> CoreResult<()> {
        if self.run_sync(root, &ToolchainSettings::default())?.success {
            Ok(())
        } else {
            Err(CoreError::ProcessFailed(
                "project sync failed. See Build output".into(),
            ))
        }
    }

    fn build(
        &self,
        workspace_root: &Path,
        target: BuildTarget,
        sign: bool,
    ) -> CoreResult<BuildArtifact> {
        self.run_build(&BuildRequest {
            workspace_root: workspace_root.to_owned(),
            target: Some(target),
            sign,
            ..Default::default()
        })?
        .artifact
        .ok_or_else(|| {
            CoreError::ProcessFailed(format!(
                "Build did not produce the requested {} artifact",
                target.as_str()
            ))
        })
    }

    fn run_sync(&self, root: &Path, tools: &ToolchainSettings) -> CoreResult<BuildReport> {
        self.run_sync_for(&BuildRequest {
            workspace_root: root.to_owned(),
            toolchain: tools.clone(),
            ..Default::default()
        })
    }

    fn run_sync_for(&self, req: &BuildRequest) -> CoreResult<BuildReport> {
        self.cancel_flag.store(false, Ordering::SeqCst);
        self.check_build_before(req, "sync")?;
        if let Some(BuildTarget::ArkUiX(target)) = req.target {
            return crate::arkui_x::sync(self, req, target);
        }
        let mut report = BuildReport::default();
        let mut ohpm_report = None;
        let mut ohpm_error = None;
        if req.workspace_root.join("oh-package.json5").is_file() {
            match crate::ohpm_rs::run(
                self,
                &req.workspace_root,
                &OhpmOperation::InstallAll,
                req.package_registry.as_deref(),
                req.package_proxy.as_deref(),
            ) {
                Ok(parsed) => {
                    report.success = parsed.success;
                    report.logs.extend(parsed.logs.iter().cloned());
                    report
                        .diagnostics
                        .extend(parsed.diagnostics.iter().cloned());
                    report.append_timings(parsed.task_timings.clone(), parsed.elapsed_ms);
                    ohpm_report = Some(parsed);
                }
                Err(error) => {
                    let message = error.to_string();
                    report.logs.push(format!("[ohpm-core] {message}"));
                    ohpm_error = Some(message);
                }
            }
        }
        let mut check_report = None;
        let mut check_error = None;
        let mut check_ran = false;
        let ohpm_failed = !report.success
            && (ohpm_error.is_some() || ohpm_report.as_ref().is_some_and(|r| !r.success));
        let mut cancelled = self.cancel_flag.load(Ordering::SeqCst);
        let mut success = ohpm_error.is_none() && ohpm_report.as_ref().is_none_or(|r| r.success);
        if !ohpm_failed {
            let command = if req.toolchain.build_backend == BuildBackend::Hvigor {
                hvigor::wrapper(req)
                    .and_then(|wrapper| hvigor::args(req, None, "init").map(|args| (wrapper, args)))
            } else {
                Self::resolve_arkdown(&req.toolchain, &toolchain_env_and_paths(&req.toolchain).1)
                    .and_then(|arkdown| arkdown::check_args(req).map(|args| (arkdown, args)))
            };
            match command {
                Ok((program, args)) => {
                    check_ran = true;
                    match self.execute(
                        &req.workspace_root,
                        &req.toolchain,
                        vec![(program, args)],
                        &req.environment,
                    ) {
                        Ok(parsed) => {
                            report.logs.extend(parsed.logs.iter().cloned());
                            report
                                .diagnostics
                                .extend(parsed.diagnostics.iter().cloned());
                            report.append_timings(parsed.task_timings.clone(), parsed.elapsed_ms);
                            success &= parsed.success;
                            check_report = Some(parsed);
                        }
                        Err(error) => {
                            cancelled = self.cancel_flag.load(Ordering::SeqCst);
                            let message = error.to_string();
                            if !message.is_empty() {
                                report.logs.push(message.clone());
                            }
                            check_error = Some(message);
                            success = false;
                        }
                    }
                }
                Err(error) => {
                    check_ran = true;
                    cancelled = self.cancel_flag.load(Ordering::SeqCst);
                    check_error = Some(error.to_string());
                    success = false;
                }
            }
        }
        if cancelled {
            success = false;
        }
        report.success = success;
        if report.elapsed_ms == 0 {
            report.elapsed_ms = ohpm_report
                .as_ref()
                .map_or(0, |r| r.elapsed_ms)
                .saturating_add(check_report.as_ref().map_or(0, |r| r.elapsed_ms));
        }
        report.sync = Some(crate::sync::report(
            &req.workspace_root,
            &req.module_name,
            ohpm_report.as_ref(),
            ohpm_error.as_deref(),
            check_report.as_ref(),
            check_error.as_deref(),
            check_ran,
            cancelled,
        ));
        Ok(report)
    }

    fn sign_hap(
        &self,
        root: &std::path::Path,
        product: &str,
        unsigned: &std::path::Path,
    ) -> CoreResult<BuildArtifact> {
        self.cancel_flag.store(false, Ordering::SeqCst);
        let cfg = self.product_config(root, product)?;
        self.sign_artifact(cfg, unsigned, BuildTarget::Hap)
    }

    fn run_reloadable(&self, req: &BuildRequest) -> CoreResult<BuildReport> {
        crate::reload::baseline(self, req)
    }

    fn build_patch(
        &self,
        req: &BuildRequest,
        installed: &Path,
    ) -> CoreResult<open_deveco_core::HotReloadPatch> {
        crate::reload::patch(self, req, installed)
    }

    fn build_update(
        &self,
        req: &BuildRequest,
        installed: &Path,
    ) -> CoreResult<Option<open_deveco_core::HotReloadPatch>> {
        crate::reload::update(self, req, installed)
    }

    fn patch_applied(
        &self,
        req: &BuildRequest,
        patch: &open_deveco_core::HotReloadPatch,
    ) -> CoreResult<()> {
        crate::reload::applied(req, patch)
    }

    fn run_build(&self, req: &BuildRequest) -> CoreResult<BuildReport> {
        self.cancel_flag.store(false, Ordering::SeqCst);
        let op = match req.task {
            open_deveco_core::BuildTask::HotReload => "hot-reload",
            open_deveco_core::BuildTask::Rebuild => "rebuild",
            open_deveco_core::BuildTask::Clean => "clean",
            open_deveco_core::BuildTask::Build => "build",
        };
        self.check_build_before(req, op)?;
        if let Some(BuildTarget::ArkUiX(target)) = req.target {
            return crate::arkui_x::run(self, req, target);
        }
        let mut req = req.clone();
        for (name, fallback) in [
            (&mut req.module_name, "entry"),
            (&mut req.product_name, "default"),
        ] {
            if name.is_empty() {
                *name = fallback.into();
            }
        }
        let target = req.target.unwrap_or_default();
        if req.target_name.is_empty() {
            req.target_name = if target == BuildTarget::App || req.task == BuildTask::Clean {
                "default".into()
            } else {
                signing::module_target(&req.workspace_root, &req.module_name, &req.product_name)?
            };
        }
        let mut dynamic_signing = false;
        let config = if matches!(req.task, BuildTask::Build | BuildTask::Rebuild)
            && (req.sign
                || (matches!(
                    target,
                    BuildTarget::Hap | BuildTarget::Hsp | BuildTarget::App
                ) && signing::has_dynamic_signing_script(&req.workspace_root)))
        {
            match self.product_config(&req.workspace_root, &req.product_name) {
                Ok(cfg) if req.sign => Some(cfg),
                Ok(_) => None,
                Err(CoreError::InvalidInput(msg))
                    if msg == signing::MISSING_SIGNING_CONFIG
                        && signing::has_dynamic_signing_script(&req.workspace_root) =>
                {
                    dynamic_signing = true;
                    req.sign = true;
                    None
                }
                Err(err) if req.sign => return Err(err),
                Err(_) => None,
            }
        } else {
            None
        };
        let wrapper = req.toolchain.build_backend == BuildBackend::Hvigor;
        if target == BuildTarget::App && req.task != BuildTask::Clean {
            crate::paccheck::project(&req)?;
        }
        if req.task == BuildTask::HotReload {
            let (_patch, program, args) = crate::hot_reload::command(&req)?;
            return self.execute(
                &req.workspace_root,
                &req.toolchain,
                vec![(program, args)],
                &req.environment,
            );
        }
        let local = wrapper
            && config
                .as_ref()
                .is_some_and(|cfg| hvigor::vault_profile(&req, cfg));
        if local {
            req.toolchain.disable_build_cache = true;
        }
        let staging = (local && matches!(target, BuildTarget::App | BuildTarget::Har))
            .then(|| hvigor::StagedBuild::prepare(self, &mut req))
            .transpose()?;
        let program = if wrapper {
            hvigor::wrapper(&req)?
        } else {
            Self::resolve_arkdown(&req.toolchain, &toolchain_env_and_paths(&req.toolchain).1)?
        };
        let mut steps = Vec::new();
        if matches!(req.task, BuildTask::Clean | BuildTask::Rebuild) {
            steps.push((
                program.clone(),
                if wrapper {
                    hvigor::args(&req, None, "clean")?
                } else {
                    vec!["clean".into(), "--project".into(), ".".into()]
                },
            ));
        }
        if req.task != BuildTask::Clean {
            // Validate arguments before a rebuild removes the previous outputs.
            let args = if wrapper {
                hvigor::assembly(&req)?
            } else {
                let mut args = arkdown::build_args(&req)?;
                if dynamic_signing
                    && matches!(
                        target,
                        BuildTarget::Hap | BuildTarget::Hsp | BuildTarget::App
                    )
                {
                    args.push("--sign".into());
                }
                args
            };
            steps.push((program, args));
        }
        let started = SystemTime::now();
        let (mut report, outputs, exit) = self.execute_with_outputs(
            &req.workspace_root,
            &req.toolchain,
            steps,
            &req.environment,
        )?;
        let sign_local = |report: &mut BuildReport, cfg, path: &Path| {
            let start = Instant::now();
            let mut artifact = self.sign_artifact(cfg, path, target)?;
            if let Some(staging) = &staging {
                artifact.output_path = staging.publish(&req, &artifact.output_path)?;
            }
            let elapsed_ms = start.elapsed().as_millis() as u64;
            report.append_timings(
                vec![open_deveco_core::BuildTaskTiming {
                    module: req.module_name.clone(),
                    task: format!(
                        "Sign{}",
                        match target {
                            BuildTarget::Hap => "Hap",
                            BuildTarget::App => "App",
                            BuildTarget::Hsp => "Hsp",
                            BuildTarget::Har => "Har",
                            BuildTarget::ArkUiX(_) => unreachable!("ACE handles platform signing"),
                        }
                    ),
                    category: "Sign".into(),
                    elapsed_ms,
                    start_ms: Some(0),
                    thread: "Main Thread".into(),
                    ..Default::default()
                }],
                elapsed_ms,
            );
            Ok::<_, CoreError>(artifact)
        };
        // Hvigor rejects the empty password fields of a vault-backed profile.
        // Never turn other script, packaging, cancellation or signing errors into success.
        if wrapper
            && !report.success
            // Hvigor reports -1 (255 when truncated to a POSIX status).
            && matches!(exit, Some(-1 | 255))
            && let Some(cfg) = config.as_ref()
            && hvigor::local_signing_required(&req, &report, cfg)
            && !self.cancel_flag.load(Ordering::SeqCst)
        {
            let path = hvigor::artifact(&req, &report, started, true)?;
            report.artifact = Some(sign_local(&mut report, cfg.clone(), &path)?);
            report.success = true;
            crate::runner::push_stream_line(
                &self.stream_output,
                "[sign] Signed the Hvigor package with the local product identity.",
            );
            return Ok(report);
        }
        // Arkdown can package a valid HAP but fail to read a locally stored
        // signing password. Only recover this specific final-stage failure.
        if !wrapper
            && !report.success
            && let Some(cfg) = config.as_ref()
            && target == BuildTarget::Hap
            && report
                .logs
                .iter()
                .any(|line| line.contains("hap packaging completed"))
            && report
                .logs
                .iter()
                .any(|line| line == crate::runner::LOCAL_SIGNING_REQUIRED)
            && !self.cancel_flag.load(Ordering::SeqCst)
        {
            let mut unsigned = req.clone();
            unsigned.sign = false;
            if let Some(path) = parser::discover_artifact(&unsigned, &[], started)
                && !parser::signed(&path)
            {
                let cfg = cfg.clone();
                report.artifact = Some(sign_local(&mut report, cfg, &path)?);
                report.success = true;
                crate::runner::push_stream_line(
                    &self.stream_output,
                    "[sign] Signed the packaged HAP with the local product identity.",
                );
                return Ok(report);
            }
        }
        if !report.success || req.task == BuildTask::Clean {
            return Ok(report);
        }
        let path = if wrapper {
            hvigor::artifact(&req, &report, started, false)?
        } else {
            parser::discover_artifact(&req, &outputs, started).ok_or_else(|| {
                CoreError::ProcessFailed(format!(
                    "Arkdown did not report a .{} artifact in {}",
                    target.as_str(),
                    parser::output_dir(&req).display()
                ))
            })?
        };
        if target == BuildTarget::App {
            crate::paccheck::archive(&path, config.as_ref())?
        }
        let signed = parser::signed(&path);
        if staging.is_some() && signed {
            return Err(CoreError::InvalidInput(
                "Expected an unsigned staged package".into(),
            ));
        }
        report.artifact = Some(match config {
            Some(cfg) if !signed => sign_local(&mut report, cfg, &path)?,
            Some(cfg) => {
                let expected = self.certificate(
                    cfg.certpath
                        .as_deref()
                        .ok_or_else(|| CoreError::InvalidInput("Missing certpath".into()))?,
                )?;
                if self.verify(&path)?.certificate.sha256 != expected.sha256 {
                    return Err(CoreError::InvalidInput("Unexpected product signer".into()));
                }
                BuildArtifact {
                    target,
                    output_path: path,
                    signed: true,
                }
            }
            None if dynamic_signing => {
                if !signed {
                    return Err(CoreError::ProcessFailed(
                        "Dynamic signing script in hvigorfile/hvigorconfig did not produce a signed package. Upgrade @ohos-rs/arkdown to 0.1.10+ or check your signing hook.".into(),
                    ));
                }
                self.verify(&path)?;
                BuildArtifact {
                    target,
                    output_path: path,
                    signed: true,
                }
            }
            None => BuildArtifact {
                target,
                signed: signed && self.verify(&path).is_ok(),
                output_path: path,
            },
        });
        Ok(report)
    }

    fn drain_output(&self) -> Vec<String> {
        std::mem::take(&mut *self.stream_output.lock().unwrap_or_else(|e| e.into_inner()))
    }

    fn cancel_active(&self) -> CoreResult<()> {
        self.cancel_flag.store(true, Ordering::SeqCst);
        self.install_control.cancel(false, false);
        Ok(())
    }

    fn run_ohpm_rs(
        &self,
        root: &Path,
        operation: &OhpmOperation,
        registry: Option<&str>,
    ) -> CoreResult<BuildReport> {
        self.cancel_flag.store(false, Ordering::SeqCst);
        crate::ohpm_rs::run(self, root, operation, registry, None)
    }
    fn run_ohpm_with_proxy(
        &self,
        package_dir: &Path,
        operation: &OhpmOperation,
        registry: Option<&str>,
        proxy: Option<&str>,
    ) -> CoreResult<BuildReport> {
        self.cancel_flag.store(false, Ordering::SeqCst);
        crate::ohpm_rs::run(self, package_dir, operation, registry, proxy)
    }
    fn prepare_ohpm_tool(
        &self,
        request: &open_deveco_core::ohpm::ToolRequest,
    ) -> CoreResult<open_deveco_core::ohpm::Plan> {
        crate::ohpm_rs::tools::prepare(request)
    }
    fn run_ohpm_tool(&self, plan: &open_deveco_core::ohpm::Plan) -> CoreResult<BuildReport> {
        self.cancel_flag.store(false, Ordering::SeqCst);
        crate::ohpm_rs::tools::run(self, plan)
    }

    fn run_restool(
        &self,
        root: &Path,
        args: &[String],
        tools: &ToolchainSettings,
    ) -> CoreResult<BuildReport> {
        self.cancel_flag.store(false, Ordering::SeqCst);
        let names = if cfg!(windows) {
            &["restool.exe"]
        } else {
            &["restool"]
        };
        let program = resolve_executable(None, names, &toolchain_env_and_paths(tools).1)
            .ok_or_else(|| {
                CoreError::ProcessFailed(
                    "restool not found. Configure the SDK in Toolchains".into(),
                )
            })?;
        self.execute(root, tools, vec![(program, args.to_vec())], &[])
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn execute_with_outputs_offsets_per_module_arkdown_log_indices() {
        let dir = tempfile::tempdir().unwrap();
        let script = dir.path().join("mock-arkdown.sh");
        std::fs::write(
            &script,
            "#!/bin/sh\necho \"[1/2] Preparing project...\"\necho \"✓ [1/2] Preparing project (100ms)\"\nif [ \"$2\" = \"entry\" ]; then\n  echo \"entry stage details\"\n  echo \"✓ [2/2] Bundling (820ms)\"\nelse\n  echo \"feature stage details\"\n  echo \"✓ [2/2] Bundling (410ms)\"\nfi\n",
        )
        .unwrap();
        let mut perms = std::fs::metadata(&script).unwrap().permissions();
        perms.set_mode(0o755);
        std::fs::set_permissions(&script, perms).unwrap();

        let runner = BuildRunner::new();
        let report = runner
            .execute(
                dir.path(),
                &ToolchainSettings::default(),
                vec![
                    (script.clone(), vec!["--module".into(), "entry".into()]),
                    (script, vec!["--module".into(), "feature".into()]),
                ],
                &[],
            )
            .unwrap();
        assert!(report.success);
        assert_eq!(report.task_timings.len(), 4);
        assert_eq!(report.task_timings[1].key(), "entry:Bundling");
        assert_eq!(report.task_timings[1].log_indices, vec![3]);
        assert_eq!(report.task_timings[3].key(), "feature:Bundling");
        assert_eq!(report.task_timings[3].log_indices, vec![7]);
    }
}
