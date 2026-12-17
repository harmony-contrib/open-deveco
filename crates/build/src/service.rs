use std::path::Path;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use open_deveco_core::{
    BuildArtifact, BuildReport, BuildRequest, BuildService, BuildTarget, CoreError, CoreResult,
    ToolchainSettings,
};

use crate::build_runner::BuildRunner;
use crate::parser;
use crate::runner::{
    CommandSpec, push_stream_line, run_streaming_command, toolchain_env_and_paths,
};
use crate::signing;

impl BuildService for BuildRunner {
    fn name(&self) -> &'static str {
        "build-runner(ohpm+hvigor+sign)"
    }

    fn sync_project(&self, workspace_root: &Path) -> CoreResult<()> {
        let report = self.run_sync(workspace_root, &ToolchainSettings::default())?;
        if report.success {
            Ok(())
        } else {
            Err(CoreError::ProcessFailed(
                "hvigorw sync failed; see Build logs and Problems panel".to_owned(),
            ))
        }
    }

    fn build(
        &self,
        workspace_root: &Path,
        target: BuildTarget,
        sign: bool,
    ) -> CoreResult<BuildArtifact> {
        let report = self.run_build(&BuildRequest {
            workspace_root: workspace_root.to_path_buf(),
            module_name: "entry".to_owned(),
            product_name: "default".to_owned(),
            target: Some(target),
            sign,
            toolchain: ToolchainSettings::default(),
        })?;
        report.artifact.ok_or_else(|| {
            CoreError::ProcessFailed(
                "hvigorw build finished without producing an artifact".to_owned(),
            )
        })
    }

    fn run_sync(
        &self,
        workspace_root: &Path,
        toolchain: &ToolchainSettings,
    ) -> CoreResult<BuildReport> {
        self.cancel_flag.store(false, Ordering::SeqCst);
        let started = Instant::now();
        let (extra_env, extra_path_dirs) = toolchain_env_and_paths(toolchain);
        let mut all_lines = Vec::new();

        if workspace_root.join("oh-package.json5").is_file() {
            if let Some(ohpm) = Self::resolve_ohpm(toolchain, &extra_path_dirs) {
                log::info!("Running ohpm install in {}", workspace_root.display());
                let res = run_streaming_command(
                    &CommandSpec {
                        program: ohpm,
                        args: vec!["install".to_owned()],
                        cwd: workspace_root.to_path_buf(),
                        extra_env: extra_env.clone(),
                        extra_path_dirs: extra_path_dirs.clone(),
                        timeout: Duration::from_secs(300),
                    },
                    &self.stream_output,
                    &self.cancel_flag,
                )?;
                all_lines.extend(res.lines.iter().cloned());
                if !res.success() {
                    let diagnostics = parser::parse_diagnostics(workspace_root, &all_lines);
                    log::error!("ohpm install failed (exit {:?})", res.exit_code);
                    return Ok(BuildReport {
                        success: false,
                        artifact: None,
                        logs: all_lines,
                        diagnostics,
                        elapsed_ms: started.elapsed().as_millis() as u64,
                    });
                }
            } else {
                let msg = "[sync] ohpm not configured or found in PATH; skipping ohpm install";
                log::warn!("{msg}");
                push_stream_line(&self.stream_output, msg);
            }
        }

        let hvigorw = Self::resolve_hvigorw(workspace_root, toolchain, &extra_path_dirs)
            .inspect_err(|err| log::error!("Sync aborted: {err}"))?;
        log::info!("Running hvigorw --sync in {}", workspace_root.display());
        let res = run_streaming_command(
            &CommandSpec {
                program: hvigorw,
                args: vec!["--sync".to_owned(), "--no-daemon".to_owned()],
                cwd: workspace_root.to_path_buf(),
                extra_env,
                extra_path_dirs,
                timeout: Duration::from_secs(300),
            },
            &self.stream_output,
            &self.cancel_flag,
        )?;
        all_lines.extend(res.lines.iter().cloned());
        let diagnostics = parser::parse_diagnostics(workspace_root, &all_lines);

        if !res.success() {
            log::error!("hvigorw --sync failed (exit {:?})", res.exit_code);
        } else {
            log::info!("hvigorw --sync succeeded in {}ms", res.elapsed_ms);
        }

        Ok(BuildReport {
            success: res.success(),
            artifact: None,
            logs: all_lines,
            diagnostics,
            elapsed_ms: started.elapsed().as_millis() as u64,
        })
    }

    fn run_build(&self, req: &BuildRequest) -> CoreResult<BuildReport> {
        self.cancel_flag.store(false, Ordering::SeqCst);
        let started = Instant::now();
        let target = req.target.unwrap_or(BuildTarget::Hap);
        let module = if req.module_name.trim().is_empty() {
            "entry"
        } else {
            req.module_name.trim()
        };
        let product = if req.product_name.trim().is_empty() {
            "default"
        } else {
            req.product_name.trim()
        };

        let (extra_env, extra_path_dirs) = toolchain_env_and_paths(&req.toolchain);
        let hvigorw = Self::resolve_hvigorw(&req.workspace_root, &req.toolchain, &extra_path_dirs)
            .inspect_err(|err| log::error!("Build aborted: {err}"))?;

        let (task, mode_arg) = match target {
            BuildTarget::Hap => ("assembleHap", format!("{module}@default")),
            BuildTarget::Hsp => ("assembleHsp", format!("{module}@default")),
            BuildTarget::App => ("assembleApp", format!("{module}@default")),
        };

        let mut args = vec![
            task.to_owned(),
            "--mode".to_owned(),
            if target == BuildTarget::App {
                "project".to_owned()
            } else {
                "module".to_owned()
            },
            "-p".to_owned(),
            format!("product={product}"),
            "--no-daemon".to_owned(),
        ];
        if target != BuildTarget::App {
            args.push("-p".to_owned());
            args.push(format!("module={mode_arg}"));
        }

        log::info!(
            "Running hvigorw {task} for module '{module}' (product '{product}') in {}",
            req.workspace_root.display()
        );
        let res = run_streaming_command(
            &CommandSpec {
                program: hvigorw,
                args,
                cwd: req.workspace_root.clone(),
                extra_env,
                extra_path_dirs,
                timeout: Duration::from_secs(600),
            },
            &self.stream_output,
            &self.cancel_flag,
        )?;

        let diagnostics = parser::parse_diagnostics(&req.workspace_root, &res.lines);
        if !res.success() {
            log::error!(
                "hvigorw {task} failed (exit {:?}, {} diagnostics)",
                res.exit_code,
                diagnostics.len()
            );
            return Ok(BuildReport {
                success: false,
                artifact: None,
                logs: res.lines,
                diagnostics,
                elapsed_ms: started.elapsed().as_millis() as u64,
            });
        }

        let discovered = parser::discover_artifact(&req.workspace_root, module, product, target);
        let artifact = match discovered {
            Some(path) => {
                let already_signed = path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.contains("signed") && !n.contains("unsigned"));
                if req.sign && !already_signed {
                    match signing::sign_artifact(
                        &req.workspace_root,
                        &path,
                        target,
                        &req.toolchain,
                        &self.stream_output,
                        &self.cancel_flag,
                    ) {
                        Ok(signed_art) => Some(signed_art),
                        Err(err) => {
                            log::warn!(
                                "Artifact signing failed, falling back to unsigned output: {err}"
                            );
                            push_stream_line(
                                &self.stream_output,
                                format!("[sign] Signing skipped/failed: {err}"),
                            );
                            Some(BuildArtifact {
                                target,
                                output_path: path,
                                signed: false,
                            })
                        }
                    }
                } else {
                    Some(BuildArtifact {
                        target,
                        output_path: path,
                        signed: already_signed,
                    })
                }
            }
            None => {
                log::warn!(
                    "Build succeeded but no .{target:?} artifact was found under build/outputs"
                );
                None
            }
        };

        Ok(BuildReport {
            success: true,
            artifact,
            logs: res.lines,
            diagnostics,
            elapsed_ms: started.elapsed().as_millis() as u64,
        })
    }

    fn drain_output(&self) -> Vec<String> {
        let mut guard = self.stream_output.lock().unwrap_or_else(|e| e.into_inner());
        guard.drain(..).collect()
    }

    fn cancel_active(&self) -> CoreResult<()> {
        self.cancel_flag.store(true, Ordering::SeqCst);
        Ok(())
    }

    fn run_ohpm_install(
        &self,
        package_dir: &Path,
        toolchain: &ToolchainSettings,
    ) -> CoreResult<BuildReport> {
        self.cancel_flag.store(false, Ordering::SeqCst);
        let started = Instant::now();
        let (extra_env, extra_path_dirs) = toolchain_env_and_paths(toolchain);
        let ohpm = Self::resolve_ohpm(toolchain, &extra_path_dirs).ok_or_else(|| {
            CoreError::ProcessFailed(
                "ohpm / ohpm-rs executable not found (configure ohpm path in Toolchain Settings or install ohpm-rs)"
                    .to_owned(),
            )
        })?;
        log::info!(
            "Running {} install in {}",
            ohpm.display(),
            package_dir.display()
        );
        let res = run_streaming_command(
            &CommandSpec {
                program: ohpm,
                args: vec!["install".to_owned()],
                cwd: package_dir.to_path_buf(),
                extra_env,
                extra_path_dirs,
                timeout: Duration::from_secs(300),
            },
            &self.stream_output,
            &self.cancel_flag,
        )?;
        let diagnostics = parser::parse_diagnostics(package_dir, &res.lines);
        Ok(BuildReport {
            success: res.success(),
            artifact: None,
            logs: res.lines,
            diagnostics,
            elapsed_ms: started.elapsed().as_millis() as u64,
        })
    }
}
