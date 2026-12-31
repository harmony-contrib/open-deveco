//! Orchestrate the independent plugin host and debugger through a trusted user profile.
use open_deveco_core::{
    DapService, DebugSessionConfig, DebugSessionHandle, ProjectService,
    plugin::{
        Catalog, Extension, PluginService, Request, ToolAction, ToolRequest, ToolResult,
        ToolService,
    },
};
use open_deveco_dap::DapManager;
use open_deveco_plugin::{
    PluginHost,
    tools::{
        DEBUG, Format, Output, Profiles, validate_operation, validate_report, validate_result,
        validate_selection,
    },
};
use std::{
    path::Path,
    sync::{Arc, Mutex, RwLock, atomic::Ordering},
    time::{Duration, Instant},
};

mod external;

struct Session {
    profile: String,
    handle: DebugSessionHandle,
}

pub(super) struct Tools {
    profiles: RwLock<Arc<Profiles>>,
    project: Arc<dyn ProjectService>,
    host: Arc<PluginHost>,
    dap: Arc<DapManager>,
    debug: Mutex<Option<Session>>,
}

pub(super) fn config_path() -> std::path::PathBuf {
    open_deveco_core::AppPaths::discover()
        .config_dir
        .join("plugin-tools.toml")
}

fn load() -> Result<Profiles, String> {
    let path = config_path();
    match std::fs::read(&path) {
        Ok(bytes) => Profiles::parse(&bytes),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Profiles::default()),
        Err(e) => Err(format!("{}: {e}", path.display())),
    }
}

impl Tools {
    pub(super) fn new(
        host: Arc<PluginHost>,
        dap: Arc<DapManager>,
        project: Arc<dyn ProjectService>,
    ) -> Arc<Self> {
        let profiles = load().unwrap_or_else(|err| {
            log::error!("Plugin tools disabled: {err}");
            Profiles::default()
        });
        dap.set_plugin_bridge(host.clone(), host.clone());
        Arc::new(Self {
            profiles: RwLock::new(Arc::new(profiles)),
            project,
            host,
            dap,
            debug: Mutex::default(),
        })
    }

    fn profiles(&self) -> Arc<Profiles> {
        self.profiles
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    /// Re-read `plugin-tools.toml` without restarting the IDE. Invalid edits
    /// keep the last valid profile set.
    pub(super) fn reload(&self) -> Result<(), String> {
        let next = load()?;
        *self.profiles.write().unwrap_or_else(|e| e.into_inner()) = Arc::new(next);
        Ok(())
    }

    pub(super) fn retire(&self) {
        let profiles = self.profiles();
        let mut active = self.debug.lock().unwrap_or_else(|e| e.into_inner());
        let generation = self.host.catalog().generation;
        if let Some(session) =
            active.take_if(|s| !self.host.tool_available(&profiles, &s.profile, generation))
        {
            let dap = self.dap.clone();
            std::thread::spawn(move || {
                if let Err(error) = dap.stop_session(&session.handle) {
                    log::warn!("Cannot stop retired plugin debugger: {error}");
                }
            });
        }
        drop(active);
        self.dap.notify_plugin_changed();
    }
}

fn guest_actions(catalog: &Catalog) -> impl Iterator<Item = &Extension> {
    catalog.extensions.iter().filter(|entry| {
        catalog.workspace_active
            && entry.executable
            && entry.version == 1
            && matches!(
                entry.point.as_str(),
                "test.runner" | "vcs.action" | "run.task"
            )
            && catalog.has_permission(&entry.plugin_id, &format!("extension.{}", entry.point))
    })
}

fn supports_coverage(entry: &Extension) -> bool {
    entry.point == "test.runner" && entry.config["coverage"] == true
}

fn supports_cases(entry: &Extension) -> bool {
    entry.point == "test.runner" && entry.config["cases"] == true
}

fn discovery_events(catalog: &Catalog, runner: &Extension) -> Vec<String> {
    if !supports_cases(runner) || !catalog.has_permission(&runner.plugin_id, "extension.ide.events")
    {
        return vec![];
    }
    catalog
        .contributions("ide.events", 1)
        .filter(|ext| {
            ext.plugin_id == runner.plugin_id
                && ext.executable
                && ext.config["events"]
                    .as_array()
                    .is_some_and(|events| events.iter().any(|event| event == "document.saved"))
        })
        .map(|ext| ext.id.clone())
        .collect()
}

impl ToolService for Tools {
    fn vcs(
        &self,
        workspace: &Path,
        request: open_deveco_core::plugin::vcs::Request,
    ) -> Result<open_deveco_core::plugin::vcs::Response, String> {
        crate::vcs::execute(
            self.host.as_ref(),
            self.project.as_ref(),
            workspace,
            request,
        )
    }
    fn actions(&self, workspace: &Path) -> Vec<ToolAction> {
        let catalog = self.host.catalog();
        let profiles = self.profiles();
        let external = self
            .project
            .load_preferences()
            .map(|prefs| prefs.developer_tools.external_tools)
            .unwrap_or_default()
            .into_iter()
            .filter(|tool| tool.workspace == workspace)
            .map(|tool| tool.action());
        profiles
            .available(&catalog, workspace)
            .map(|tool| ToolAction {
                id: tool.id.clone(),
                title: tool.title.clone(),
                point: tool.point.clone(),
                generation: catalog.generation,
                debugger: tool.point == DEBUG,
                test_cases: tool.test_cases,
                test_coverage: tool.test_coverage || tool.format == Format::Lcov,
                coverage_only: tool.format == Format::Lcov,
                test_debug: tool.test_debug.clone(),
                discovery_events: Vec::new(),
            })
            .chain(guest_actions(&catalog).map(|entry| {
                ToolAction {
                    id: format!("wasm:{}", entry.id),
                    title: entry.config["title"]
                        .as_str()
                        .filter(|s| {
                            !s.trim().is_empty()
                                && !s.chars().any(char::is_control)
                                && s.len() <= 128
                        })
                        .unwrap_or(&entry.id)
                        .to_owned(),
                    point: entry.point.clone(),
                    generation: catalog.generation,
                    debugger: false,
                    test_cases: supports_cases(entry),
                    test_coverage: supports_coverage(entry),
                    coverage_only: false,
                    test_debug: None,
                    discovery_events: discovery_events(&catalog, entry),
                }
            }))
            .chain(external)
            .collect()
    }

    fn run(&self, request: ToolRequest) -> Result<ToolResult, String> {
        if request
            .id
            .starts_with(open_deveco_core::model::developer_tools::ExternalTool::PREFIX)
        {
            let saved = self.project.load_preferences().map_err(|e| e.to_string())?;
            return external::run(request, &saved.developer_tools.external_tools);
        }
        let catalog = self.host.catalog();
        if let Some(id) = request.id.strip_prefix("wasm:") {
            let action = guest_actions(&catalog)
                .find(|e| e.id == id)
                .ok_or("Unavailable Wasm action")?;
            if request.cancelled.load(Ordering::Acquire) || catalog.generation != request.generation
            {
                return Err("Expired Wasm action".into());
            }
            validate_selection(
                supports_cases(action),
                supports_coverage(action),
                &request.operation,
            )?;
            let result = self.host.invoke(Request {
                generation: request.generation,
                kind: "extension".into(),
                command: id.to_owned(),
                data: serde_json::to_value(&request.operation).map_err(|e| e.to_string())?,
                ..Default::default()
            })?;
            if action.point == "run.task" {
                return result
                    .data
                    .as_str()
                    .map(|s| ToolResult::Output(s.to_owned()))
                    .ok_or_else(|| "Expected task output".to_owned());
            }
            let report = serde_json::from_value(result.data).map_err(|e| e.to_string())?;
            let report = validate_report(&action.point, report)?;
            validate_result(supports_cases(action), &request.operation, &report)?;
            return Ok(ToolResult::Report(report));
        }
        let current_profiles = self.profiles();
        let profile = current_profiles
            .available(&catalog, &request.workspace)
            .find(|p| p.id == request.id)
            .ok_or("Unknown or unapproved plugin tool")?;
        let deadline = Instant::now() + Duration::from_secs(profile.timeout_secs);
        let cancelled = || {
            request.cancelled.load(Ordering::Acquire)
                || !self
                    .host
                    .tool_available(&self.profiles(), &request.id, request.generation)
        };
        if cancelled() {
            return Err("Stale plugin tool request".into());
        }
        if profile.point != DEBUG {
            return profile.run_operation(&request.operation, cancelled).map(
                |output| match output {
                    Output::Text(text) => ToolResult::Output(text),
                    Output::Report(report) => ToolResult::Report(report),
                },
            );
        }
        validate_operation(false, &request.operation)?;
        let handle = self
            .dap
            .start_adapter(
                &profile.executable,
                &profile.args,
                &profile.adapter,
                &profile.method,
                serde_json::Value::Object(profile.params.clone()),
                DebugSessionConfig {
                    workspace_root: Some(profile.workspace.clone()),
                    initial_breakpoints: request.breakpoints,
                    ..Default::default()
                },
                || cancelled() || Instant::now() >= deadline,
            )
            .map_err(|e| e.to_string())?;
        let mut active = self.debug.lock().unwrap_or_else(|e| e.into_inner());
        if !cancelled()
            && let Some(snapshot) = self.dap.snapshot(&handle.session_id)
            && active
                .as_ref()
                .is_none_or(|s| self.dap.snapshot(&s.handle.session_id).is_none())
        {
            *active = Some(Session {
                profile: profile.id.clone(),
                handle,
            });
            return Ok(ToolResult::Debug(Box::new(snapshot)));
        }
        drop(active);
        self.dap.stop_session(&handle).map_err(|e| e.to_string())?;
        Err("Plugin debug session expired or already running".into())
    }
}
