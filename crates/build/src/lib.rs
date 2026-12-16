//! `open-deveco-build` 独立构建与签名流水线模块。
//!
//! 统一封装 `ohpm`、`hvigorw`、`restool` 外部进程调度与基于 `hapsigner` 的纯 Rust 签名流水线，
//! 支持流式输出采集、结构化诊断解析、取消与超时控制。

pub mod parser;
mod runner;
pub mod signing;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use open_deveco_core::{
    BuildArtifact, BuildReport, BuildRequest, BuildService, BuildTarget, CoreError, CoreResult,
    ToolchainSettings,
};

use runner::{
    CommandSpec, push_stream_line, resolve_executable, run_streaming_command,
    toolchain_env_and_paths,
};

/// 构建与签名流水线运行器。
#[derive(Debug, Default)]
pub struct BuildRunner {
    stream_output: Arc<Mutex<Vec<String>>>,
    cancel_flag: Arc<AtomicBool>,
}

impl BuildRunner {
    pub fn new() -> Self {
        Self {
            stream_output: Arc::new(Mutex::new(Vec::new())),
            cancel_flag: Arc::new(AtomicBool::new(false)),
        }
    }

    fn resolve_hvigorw(
        workspace_root: &Path,
        toolchain: &ToolchainSettings,
        extra_path_dirs: &[PathBuf],
    ) -> CoreResult<PathBuf> {
        let local_candidates = if cfg!(target_os = "windows") {
            vec![
                workspace_root.join("hvigorw.bat"),
                workspace_root.join("hvigorw.cmd"),
                workspace_root.join("hvigorw"),
            ]
        } else {
            vec![workspace_root.join("hvigorw")]
        };
        for candidate in local_candidates {
            if candidate.is_file() {
                return Ok(candidate);
            }
        }

        let names = if cfg!(target_os = "windows") {
            &["hvigorw.bat", "hvigorw.cmd", "hvigorw"][..]
        } else {
            &["hvigorw"][..]
        };
        resolve_executable(toolchain.hvigorw_path.as_deref(), names, extra_path_dirs).ok_or_else(
            || {
                CoreError::ProcessFailed(
                    "hvigorw not found in workspace root, configured Toolchain Settings, or PATH"
                        .to_owned(),
                )
            },
        )
    }

    fn resolve_ohpm(toolchain: &ToolchainSettings, extra_path_dirs: &[PathBuf]) -> Option<PathBuf> {
        let names = if cfg!(target_os = "windows") {
            &["ohpm.bat", "ohpm.cmd", "ohpm", "ohpm-rs.exe", "ohpm-rs"][..]
        } else {
            &["ohpm", "ohpm-rs"][..]
        };
        resolve_executable(toolchain.ohpm_path.as_deref(), names, extra_path_dirs)
    }
}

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
                            log::warn!("Artifact signing failed, falling back to unsigned output: {err}");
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
                log::warn!("Build succeeded but no .{target:?} artifact was found under build/outputs");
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

#[cfg(test)]
mod tests {
    use std::fs;
    use std::time::{SystemTime, UNIX_EPOCH};

    use open_deveco_core::DiagnosticSeverity;

    use super::*;

    fn temp_workspace(tag: &str) -> PathBuf {
        let uniq = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("open_deveco_build_{tag}_{uniq}"));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn parses_hvigor_arkts_and_tsc_diagnostics() {
        let root = Path::new("/workspace/MyApp");
        let lines = vec![
            "ERROR: ArkTS:ERROR File: entry/src/main/ets/pages/Index.ets:12:5".to_owned(),
            " Property 'unknownProp' does not exist on type 'Index'.".to_owned(),
            "/workspace/MyApp/entry/src/main/ets/entryability/EntryAbility.ets(8,3): error TS2304: Cannot find name 'badVar'".to_owned(),
            "WARN: ArkTS:WARN File: entry/src/main/ets/pages/Index.ets:4:1: Unused import".to_owned(),
        ];
        let diags = parser::parse_diagnostics(root, &lines);
        assert_eq!(diags.len(), 3);
        assert_eq!(
            diags[0].file,
            PathBuf::from("/workspace/MyApp/entry/src/main/ets/pages/Index.ets")
        );
        assert_eq!(diags[0].line, 12);
        assert_eq!(diags[0].column, 5);
        assert_eq!(diags[0].severity, DiagnosticSeverity::Error);
        assert!(diags[0].message.contains("unknownProp"));

        assert_eq!(diags[1].line, 8);
        assert_eq!(diags[1].column, 3);
        assert_eq!(diags[1].code.as_deref(), Some("TS2304"));

        assert_eq!(diags[2].severity, DiagnosticSeverity::Warning);
        assert_eq!(diags[2].line, 4);
    }

    #[test]
    fn parses_signing_configs_and_discovers_artifacts() {
        let root = temp_workspace("sign_art");
        fs::write(
            root.join("build-profile.json5"),
            r#"{
              "app": {
                "signingConfigs": [
                  {
                    "name": "default",
                    "type": "HarmonyOS",
                    "material": {
                      "storeFile": "sign/app.p12",
                      "keyAlias": "debugKey",
                      "signAlg": "SHA256withECDSA",
                      "profile": "sign/app.p7b",
                      "certpath": "sign/app.cer"
                    }
                  }
                ]
              }
            }"#,
        )
        .unwrap();
        let cfgs = signing::parse_signing_configs(&root).unwrap();
        assert_eq!(cfgs.len(), 1);
        assert_eq!(cfgs[0].name, "default");
        assert_eq!(cfgs[0].key_alias.as_deref(), Some("debugKey"));
        assert_eq!(cfgs[0].store_file.as_ref().unwrap(), &root.join("sign/app.p12"));

        let out_dir = root.join("entry/build/default/outputs/default");
        fs::create_dir_all(&out_dir).unwrap();
        let unsigned = out_dir.join("entry-default-unsigned.hap");
        let signed = out_dir.join("entry-default-signed.hap");
        fs::write(&unsigned, b"unsigned").unwrap();
        assert_eq!(
            parser::discover_artifact(&root, "entry", "default", BuildTarget::Hap),
            Some(unsigned.clone())
        );
        fs::write(&signed, b"signed").unwrap();
        assert_eq!(
            parser::discover_artifact(&root, "entry", "default", BuildTarget::Hap),
            Some(signed)
        );

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn missing_hvigorw_returns_clear_process_error() {
        let root = temp_workspace("missing");
        let runner = BuildRunner::new();
        let err = runner
            .run_build(&BuildRequest {
                workspace_root: root.clone(),
                module_name: "entry".to_owned(),
                product_name: "default".to_owned(),
                target: Some(BuildTarget::Hap),
                sign: false,
                toolchain: ToolchainSettings::default(),
            })
            .expect_err("missing hvigorw should return descriptive error");
        assert!(matches!(err, CoreError::ProcessFailed(_)));
        let _ = fs::remove_dir_all(&root);
    }
}
