//! Explicitly authorized operations. Never infer a device from global UI focus.
use crate::workspace::{Workspace, err};
use open_deveco_core::path::canonicalize_clean;
use open_deveco_core::*;
use serde_json::{Value, json};
use std::{
    path::{Path, PathBuf},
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
            if tool == "get_ui_inspector" {
                let snapshot = self.services.device.capture_ui_inspector(id).map_err(err)?;
                let nodes=snapshot.nodes.iter().take(500).map(|n|json!({"type":n.widget_type,"depth":n.depth,"bounds":n.bounds,"clickable":n.clickable,"visible":n.visible})).collect::<Vec<_>>();
                return Ok(
                    json!({"nodes":nodes,"width":snapshot.screen_width,"height":snapshot.screen_height}),
                );
            }
            if tool == "get_hilog" {
                let limit = args["limit"].as_u64().unwrap_or(100).clamp(1, 1000) as usize;
                let snapshot = self
                    .services
                    .device
                    .exec_shell(id, &["hilog", "-x", "-z", &limit.to_string()])
                    .map_err(err)?;
                return Ok(
                    json!({"lines":snapshot.lines().filter(|line|matches_log(line,args)).take(limit).collect::<Vec<_>>()}),
                );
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
            || project_path(&self.project.root, &module.root)? != module.root
        {
            return Err("Module must be inside this project".into());
        }
        self.active(cancel)?;
        if tool == "run_tests" {
            let request = TestRunRequest {
                options: Default::default(),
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
        let launch = if run {
            let bundle = self
                .project
                .products
                .iter()
                .find(|p| p.name == config.product_name)
                .and_then(|p| p.bundle_name.as_deref())
                .or(self.project.bundle_name.as_deref());
            plan_launch(config, module, device.ok_or("Missing device")?, bundle)?
        } else {
            None
        };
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
                debug_line: config.debug_line
                    && config.supports_debug_line(toolchain.build_backend),
                toolchain: profile_toolchain(config, toolchain),
                environment: config.environment.clone(),
                extra_args: config.extra_args.clone(),
                sign: run || config.sign,
                sanitizer: config.sanitizer,
                black_coverage: config.black_coverage,
                binxo: config.binxo,
                ..Default::default()
            };
            let dependencies = if run && config.auto_dependencies {
                self.services
                    .project
                    .list_ohpm_modules(&self.project.root)
                    .map_err(err)?
            } else {
                Vec::new()
            };
            let additional = if run {
                deployment(&self.project.modules, config, &request, &dependencies)?
            } else {
                Vec::new()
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
                    project_path(&self.project.root, &a.output_path)
                        .ok()?
                        .strip_prefix(&self.project.root)
                        .ok()
                        .map(Path::to_owned)
                });
                return Ok(
                    json!({"success":report.success,"logs":logs,"artifact":artifact,"elapsedMs":report.elapsed_ms}),
                );
            }
            self.active(cancel)?;
            let path = report.artifact.ok_or("Missing build output")?.output_path;
            let mut packages = vec![project_path(&self.project.root, &path)?];
            for other in additional {
                self.active(cancel)?;
                let report = self.services.build.run_build(&other).map_err(err)?;
                logs.extend(tail(&report.logs));
                *self.logs.lock().unwrap() = logs.clone();
                if !report.success {
                    return Ok(json!({"success":false,"logs":logs}));
                }
                let path = report
                    .artifact
                    .ok_or("Missing module build output")?
                    .output_path;
                packages.push(project_path(&self.project.root, &path)?);
            }
            self.active(cancel)?;
            self.services
                .device
                .install_packages(
                    device.ok_or("Missing device")?,
                    &packages,
                    config.replace,
                    &config.install_args,
                )
                .map_err(err)?;
        }
        if let Some(launch) = launch {
            self.active(cancel)?;
            self.services.device.launch_ability(&launch).map_err(err)?;
        }
        Ok(json!({"success":true,"logs":logs}))
    }
}

fn matches_log(line: &str, args: &Value) -> bool {
    if args["query"].as_str().is_some_and(|q| !line.contains(q)) {
        return false;
    }
    if ["pid", "level", "tag"]
        .iter()
        .all(|key| args[*key].is_null())
    {
        return true;
    }
    let mut fields = line.split_whitespace().skip(2);
    let Some(pid) = fields.next().and_then(|p| p.parse::<u64>().ok()) else {
        return false;
    };
    if args["pid"].as_u64().is_some_and(|id| id != pid) {
        return false;
    }
    let Some(level) = fields
        .nth(1)
        .filter(|s| s.len() == 1)
        .and_then(|l| "DIWEF".find(l))
    else {
        return false;
    };
    if args["level"]
        .as_str()
        .and_then(|l| "DIWEF".find(l))
        .is_some_and(|min| level < min)
    {
        return false;
    }
    args["tag"].as_str().is_none_or(|tag| {
        fields
            .next()
            .is_some_and(|field| field.trim_end_matches(':').rsplit('/').next() == Some(tag))
    })
}

// Resolve and validate every target before building, then install once.
fn deployment(
    modules: &[ModuleInfo],
    config: &RunConfiguration,
    base: &BuildRequest,
    deps: &[OhpmModuleDeps],
) -> Result<Vec<BuildRequest>, String> {
    let mut selected = std::collections::VecDeque::from([config.module_name.clone()]);
    if config.multi_deploy {
        selected.extend(config.deploy_modules.iter().cloned());
    }
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    while let Some(name) = selected.pop_front() {
        if !seen.insert(name.clone()) {
            continue;
        }
        let module = modules
            .iter()
            .find(|m| m.name == name && m.kind != ModuleKind::Har)
            .ok_or("Unknown or non-deployable module")?;
        if project_path(&base.workspace_root, &module.root)? != module.root {
            return Err("Invalid module root".into());
        }
        if name != config.module_name {
            let target_name = if module.targets.is_empty() {
                "default".to_owned()
            } else {
                module
                    .targets
                    .iter()
                    .filter(|t| t.applies_to(&config.product_name))
                    .min_by_key(|t| t.name != config.target_name)
                    .ok_or("No compatible module target")?
                    .name
                    .clone()
            };
            out.push(BuildRequest {
                module_name: name,
                module_root: Some(module.root.clone()),
                target: Some(if module.kind == ModuleKind::Hsp {
                    BuildTarget::Hsp
                } else {
                    BuildTarget::Hap
                }),
                target_name,
                task: BuildTask::Build,
                ..base.clone()
            });
        }
        if config.auto_dependencies
            && let Some(local) = deps.iter().find(|d| d.package_dir == module.root)
        {
            selected.extend(
                modules
                    .iter()
                    .filter(|m| {
                        m.kind == ModuleKind::Hsp && local.local_dependency_roots.contains(&m.root)
                    })
                    .map(|m| m.name.clone()),
            );
        }
    }
    Ok(out)
}

// The project scanner stores normalized roots. Resolve existing files in
// the same namespace while still rejecting symlinks that leave the project.
fn project_path(root: &Path, path: &Path) -> Result<PathBuf, String> {
    let resolved = canonicalize_clean(path).map_err(|e| e.to_string())?;
    if !resolved.starts_with(root) {
        return Err("Path outside workspace".into());
    }
    Ok(resolved)
}

fn profile_toolchain(config: &RunConfiguration, mut tools: ToolchainSettings) -> ToolchainSettings {
    if let Some(backend) = config.build_backend {
        tools.build_backend = backend;
    }
    tools
}

// Validate the entire requested deployment before building or installing a package.
fn plan_launch(
    config: &RunConfiguration,
    module: &ModuleInfo,
    device: &str,
    bundle: Option<&str>,
) -> Result<Option<LaunchConfig>, String> {
    if config.deployment != Deployment::LaunchOnly && config.target != BuildTarget::Hap {
        return Err("Select a HAP target for installation".into());
    }
    if config.deployment == Deployment::InstallOnly {
        return Ok(None);
    }
    let bundle = bundle
        .filter(|name| !name.trim().is_empty())
        .ok_or("Missing bundle name")?;
    let ability = if config.specified_ability {
        &config.ability_name
    } else {
        module.abilities.first().unwrap_or(&config.ability_name)
    };
    if ability.trim().is_empty() {
        return Err("Missing ability name".into());
    }
    let mut launch_args = config.launch_args.clone();
    for (enabled, flag) in [
        (config.multi_thread_check, "-R"),
        (config.enhanced_error, "-E"),
        (config.sanitizer == Some(Sanitizer::Address), "-C"),
    ] {
        if enabled && !launch_args.iter().any(|arg| arg == flag) {
            launch_args.push(flag.into());
        }
    }
    Ok(Some(LaunchConfig {
        device_id: device.into(),
        bundle_name: bundle.into(),
        module_name: Some(module.name.clone()),
        ability_name: ability.clone(),
        launch_args,
        allow_multiple: config.allow_multiple,
        auto_webview: config.effective_auto_webview(),
        ..Default::default()
    }))
}

fn tail(lines: &[String]) -> Vec<String> {
    lines[lines.len().saturating_sub(100)..]
        .iter()
        .map(|l| l.chars().take(800).collect())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hilog_filters_require_matching_structured_fields() {
        let line = "12-16 09:42:10.123  1234  5678 W A03d00/JSApp: hello";
        assert!(matches_log(
            line,
            &json!({"pid":1234,"level":"I","tag":"JSApp","query":"hello"})
        ));
        for args in [
            json!({"level":"E"}),
            json!({"tag":"JS"}),
            json!({"pid":5678}),
            json!({"query":"other"}),
        ] {
            assert!(!matches_log(line, &args));
        }
    }

    #[test]
    fn additional_modules_are_signed_deduplicated_and_validated() {
        let temp = tempfile::tempdir().unwrap();
        let root = canonicalize_clean(temp.path()).unwrap();
        let mut modules = vec![
            entry(),
            ModuleInfo {
                name: "shared".into(),
                kind: ModuleKind::Hsp,
                ..entry()
            },
        ];
        for module in &mut modules {
            module.root = root.join(&module.name);
            std::fs::create_dir(&module.root).unwrap();
        }
        let config = RunConfiguration {
            module_name: "entry".into(),
            multi_deploy: true,
            deploy_modules: vec!["shared".into(), "shared".into()],
            ..Default::default()
        };
        let base = BuildRequest {
            workspace_root: root,
            sign: true,
            ..Default::default()
        };
        let plans = deployment(&modules, &config, &base, &[]).unwrap();
        assert_eq!(plans.len(), 1);
        assert!(plans[0].sign);
        assert_eq!(plans[0].target, Some(BuildTarget::Hsp));
        modules[1].kind = ModuleKind::Har;
        assert!(deployment(&modules, &config, &base, &[]).is_err());
    }

    fn entry() -> ModuleInfo {
        ModuleInfo {
            name: "entry".into(),
            kind: ModuleKind::Entry,
            root: "entry".into(),
            targets: vec![],
            abilities: vec!["ActualAbility".into()],
            device_types: vec![],
        }
    }

    #[test]
    fn execution_accepts_normalized_module_and_package_paths_only_inside_the_project() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path().join("project");
        std::fs::create_dir_all(dir.join("entry")).unwrap();
        let root = open_deveco_core::path::normalize_workspace_path(&dir);
        let module = root.join("entry");
        assert_eq!(project_path(&root, &module).unwrap(), module);
        let package = module.join("entry.hap");
        std::fs::write(&package, []).unwrap();
        assert_eq!(
            project_path(&root, &package.canonicalize().unwrap()).unwrap(),
            package
        );
        assert!(project_path(&root, temp.path()).is_err());
        assert!(project_path(&root, &module.join("missing.hap")).is_err());
    }

    #[test]
    fn profile_backend_overrides_only_the_selected_toolchain() {
        let tools = ToolchainSettings {
            build_backend: BuildBackend::Hvigor,
            ..Default::default()
        };
        let mut config = RunConfiguration::default();
        assert_eq!(
            profile_toolchain(&config, tools.clone()).build_backend,
            BuildBackend::Hvigor
        );
        config.build_backend = Some(BuildBackend::Arkdown);
        assert_eq!(
            profile_toolchain(&config, tools.clone()).build_backend,
            BuildBackend::Arkdown
        );
        assert_eq!(tools.build_backend, BuildBackend::Hvigor);
    }

    #[test]
    fn launch_resolves_the_module_ability_and_merges_diagnostic_flags() {
        let mut config = RunConfiguration {
            ability_name: "CustomAbility".into(),
            multi_thread_check: true,
            enhanced_error: true,
            sanitizer: Some(Sanitizer::Address),
            launch_args: vec!["-R".into()],
            ..Default::default()
        };
        let launch = |c: &RunConfiguration| {
            plan_launch(c, &entry(), "sim", Some("org.demo"))
                .unwrap()
                .unwrap()
        };
        let actual = launch(&config);
        assert_eq!(actual.ability_name, "ActualAbility");
        assert_eq!(actual.launch_args, ["-R", "-E", "-C"]);
        config.specified_ability = true;
        assert_eq!(launch(&config).ability_name, "CustomAbility");
        config.ability_name.clear();
        assert!(plan_launch(&config, &entry(), "sim", Some("org.demo")).is_err());
    }

    #[test]
    fn deployment_is_validated_before_install() {
        let mut config = RunConfiguration {
            target: BuildTarget::App,
            auto_webview: true,
            ..Default::default()
        };
        assert!(plan_launch(&config, &entry(), "sim", Some("org.demo")).is_err());
        config.deployment = Deployment::LaunchOnly;
        let planned = plan_launch(&config, &entry(), "sim", Some("org.demo"))
            .unwrap()
            .unwrap();
        assert!(!planned.auto_webview);
        assert!(plan_launch(&config, &entry(), "sim", None).is_err());
        config.deployment = Deployment::InstallOnly;
        assert!(plan_launch(&config, &entry(), "sim", None).is_err());
        config.target = BuildTarget::Hap;
        assert!(
            plan_launch(&config, &entry(), "sim", None)
                .unwrap()
                .is_none()
        );
        config.deployment = Deployment::LaunchOnly;
        let hap_launch = plan_launch(&config, &entry(), "sim", Some("org.demo"))
            .unwrap()
            .unwrap();
        assert!(hap_launch.auto_webview);
    }
}
