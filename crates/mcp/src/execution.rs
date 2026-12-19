//! Explicitly authorized operations. Never infer a device from global UI focus.
use crate::workspace::{Workspace, err};
use open_deveco_core::*;
use serde_json::{Value, json};
use std::{
    sync::atomic::AtomicBool,
    time::{Duration, Instant},
};

impl Workspace {
    pub(super) fn terminal(&self, command: &str, cancel: &AtomicBool) -> Result<Value, String> {
        let terminal = &self.services.terminal;
        let toolchain = self
            .services
            .project
            .load_toolchain_settings()
            .map_err(err)?;
        let id = terminal
            .open_terminal(TerminalLaunch {
                cwd: &self.project.root,
                target: TerminalTarget::Local(None),
                environment: &Default::default(),
                toolchain: &toolchain,
                cols: 120,
                rows: 40,
            })
            .map_err(err)?;
        let result = (|| {
            self.active(cancel)?;
            // This is the entire command approved in the UI, with no other
            // arguments or user-provided shell fragments interpolated.
            terminal.write_input(id, command.as_bytes()).map_err(err)?;
            terminal.write_input(id, b"\rexit\r").map_err(err)?;
            let mut buf = Vec::new();
            let started = Instant::now();
            while let Some(chunk) = terminal.drain_output(id).map_err(err)? {
                self.active(cancel)?;
                if started.elapsed() > Duration::from_secs(30) {
                    return Err("Terminal operation timed out".into());
                }
                if buf.len() + chunk.len() > 64 * 1024 {
                    return Err("Terminal output exceeded 64 KiB".into());
                }
                if chunk.is_empty() {
                    std::thread::sleep(Duration::from_millis(25))
                }
                buf.extend(chunk);
            }
            Ok(json!({"output":String::from_utf8_lossy(&buf)}))
        })();
        terminal.close_session(id).map_err(err)?;
        result
    }

    pub(super) fn execute(
        &self,
        tool: &str,
        args: &Value,
        cancel: &AtomicBool,
    ) -> Result<Value, String> {
        let mut view = self.bridge.snapshot()?;
        let device = args["device"].as_str();
        if let Some(id) = device {
            if !self
                .services
                .device
                .list_devices()
                .map_err(err)?
                .iter()
                .any(|d| d.id == id && d.state == DeviceState::Online)
            {
                return Err("Select an online device".into());
            }
            self.active(cancel)?;
            if tool == "get_hilog" {
                let snapshot = self
                    .services
                    .device
                    .exec_shell(id, &["hilog", "-x", "-z", "100"])
                    .map_err(err)?;
                return Ok(json!({"lines":snapshot.lines().take(100).collect::<Vec<_>>()}));
            }
        }
        if view.busy {
            return Err("Another build, run or test is active".into());
        }
        let profiles = self.profiles(&mut view)?;
        let config = if let Some(name) = args["configuration"].as_str() {
            profiles
                .items
                .iter()
                .find(|p| p.name == name)
                .ok_or("Unknown run configuration")?
        } else {
            &profiles.items[profiles.active]
        };
        let toolchain = self
            .services
            .project
            .load_toolchain_settings()
            .map_err(err)?;
        let module_name = args["module"].as_str().unwrap_or(&config.module_name);
        let module = self
            .project
            .modules
            .iter()
            .find(|m| m.name == module_name)
            .ok_or("Unknown module")?;
        if !module.root.starts_with(&self.project.root)
            || module.root.canonicalize().ok().as_ref() != Some(&module.root)
        {
            return Err("Module must be inside this project".into());
        }
        self.active(cancel)?;
        if tool == "run_tests" {
            let request = TestRunRequest {
                project: self.project.clone(),
                product: config.product_name.clone(),
                toolchain,
                device_id: device.map(str::to_owned),
                group: Some((
                    module_name.to_owned(),
                    if device.is_some() {
                        TestKind::OhosInstrumentTest
                    } else {
                        TestKind::LocalTest
                    },
                )),
                targets: vec![],
                coverage: false,
                debug: None,
            };
            let report = self
                .services
                .tests
                .run(&request, cancel, &mut |_| {})
                .map_err(err)?;
            let ok = !report.cancelled
                && report.errors.is_empty()
                && !report.results.is_empty()
                && report
                    .results
                    .iter()
                    .all(|r| matches!(r.status, TestStatus::Passed | TestStatus::Skipped));
            let cases=report.results.iter().take(250).map(|r|json!({"suite":r.id.suite,"case":r.id.case,"status":format!("{:?}",r.status),"durationMs":r.duration_ms})).collect::<Vec<_>>();
            return Ok(json!({"success":ok,"errors":report.errors,"tests":cases}));
        }

        let run = tool == "execute_run_configuration";
        if run && config.multi_deploy {
            return Err("Choose a single-module run configuration".into());
        }
        let mut logs = Vec::new();
        if !run || config.deployment != Deployment::LaunchOnly {
            let mut request = BuildRequest {
                workspace_root: self.project.root.clone(),
                module_name: module.name.clone(),
                module_root: Some(module.root.clone()),
                product_name: config.product_name.clone(),
                target_name: config.target_name.clone(),
                build_mode: config.build_mode.clone(),
                target: Some(config.target),
                toolchain,
                environment: config.environment.clone(),
                extra_args: config.extra_args.clone(),
                sign: config.sign,
                sanitizer: config.sanitizer,
                black_coverage: config.black_coverage,
                binxo: config.binxo,
                ..Default::default()
            };
            if config.sync_before_build {
                let sync = self.services.build.run_sync_for(&request).map_err(err)?;
                if !sync.success {
                    return Ok(json!({"success":false,"logs":tail(&sync.logs)}));
                }
            }
            self.active(cancel)?;
            if config.clean_before_build {
                request.task = BuildTask::Rebuild;
            }
            let report = self.services.build.run_build(&request).map_err(err)?;
            logs = tail(&report.logs);
            *self.logs.lock().unwrap() = logs.clone();
            if !report.success || !run {
                let artifact = report.artifact.and_then(|a| {
                    a.output_path
                        .strip_prefix(&self.project.root)
                        .ok()
                        .map(std::path::Path::to_owned)
                });
                return Ok(
                    json!({"success":report.success,"logs":logs,"artifact":artifact,"elapsedMs":report.elapsed_ms}),
                );
            }
            self.active(cancel)?;
            let path = report.artifact.ok_or("Missing build output")?.output_path;
            let path = path.canonicalize().map_err(|e| e.to_string())?;
            if !path.starts_with(&self.project.root) {
                return Err("Package outside workspace".into());
            }
            self.services
                .device
                .install_packages(
                    device.ok_or("Missing device")?,
                    &[path],
                    config.replace,
                    &config.install_args,
                )
                .map_err(err)?;
        }
        if config.deployment != Deployment::InstallOnly {
            self.active(cancel)?;
            let bundle_name = self
                .project
                .products
                .iter()
                .find(|p| p.name == config.product_name)
                .and_then(|p| p.bundle_name.clone())
                .or_else(|| self.project.bundle_name.clone())
                .ok_or("Missing bundle name")?;
            let launch = LaunchConfig {
                device_id: device.ok_or("Missing device")?.into(),
                bundle_name,
                module_name: Some(module.name.clone()),
                ability_name: config.ability_name.clone(),
                launch_args: config.launch_args.clone(),
                allow_multiple: config.allow_multiple,
                auto_webview: config.auto_webview,
                ..Default::default()
            };
            self.services.device.launch_ability(&launch).map_err(err)?;
        }
        Ok(json!({"success":true,"logs":logs}))
    }
}

fn tail(lines: &[String]) -> Vec<String> {
    lines[lines.len().saturating_sub(100)..]
        .iter()
        .map(|l| l.chars().take(800).collect())
        .collect()
}
