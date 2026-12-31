//! Task discovery is explicit. Simply restoring a tool window must never run
//! a project's TypeScript plugins, especially when using the Arkdown backend.
use super::*;
use open_deveco_core::{
    BuildMode, BuildRequest, BuildTask, HvigorTask, ModuleKind, ProjectInfo, RunConfiguration,
};

#[derive(Clone)]
pub(super) struct Listing {
    product: String,
    mode: BuildMode,
    tasks: Vec<HvigorTask>,
}

#[derive(Clone)]
pub(super) struct Pending {
    product: String,
    mode: BuildMode,
    cancel: execution::Cancellation,
    invalidated: bool,
}

fn modules(s: &IdeState) -> Vec<(String, String)> {
    modules_for(&s.project, &configurations::active(s).product_name)
}

fn modules_for(project: &ProjectInfo, product: &str) -> Vec<(String, String)> {
    project
        .modules
        .iter()
        .flat_map(|module| {
            module
                .targets
                .iter()
                .filter(|target| target.applies_to(product))
                .map(|target| (module.name.clone(), target.name.clone()))
        })
        .collect()
}

/// A module task is only legal while its target is still available for the
/// active product. Project tasks do not name a module target.
pub(super) fn task_applies_to(project: &ProjectInfo, product: &str, task: &HvigorTask) -> bool {
    match &task.module {
        None => true,
        Some((module_name, target_name)) => project
            .modules
            .iter()
            .find(|module| module.name == *module_name)
            .is_some_and(|module| {
                module
                    .targets
                    .iter()
                    .any(|target| target.name == *target_name && target.applies_to(product))
            }),
    }
}

#[cfg(test)]
fn task_request(s: &IdeState, task: &HvigorTask) -> Option<BuildRequest> {
    task_request_for(s, configurations::active(s), task)
}

fn task_request_for<S: configurations::WorkspaceView + ?Sized>(
    s: &S,
    config: &RunConfiguration,
    task: &HvigorTask,
) -> Option<BuildRequest> {
    if !task_applies_to(s.project(), &config.product_name, task) {
        return None;
    }
    let mut request = configurations::request_for(s, config, BuildTask::Build);
    if let Some((module_name, target_name)) = &task.module {
        let module = s
            .project()
            .modules
            .iter()
            .find(|module| module.name == *module_name)?;
        request.module_name.clone_from(module_name);
        request.target_name.clone_from(target_name);
        request.module_root = Some(module.root.clone());
        request.target = Some(match module.kind {
            ModuleKind::Har => open_deveco_core::BuildTarget::Har,
            ModuleKind::Hsp => open_deveco_core::BuildTarget::Hsp,
            _ => open_deveco_core::BuildTarget::Hap,
        });
    }
    Some(request)
}

/// Cached task discovery, a pending discovery and stored Hvigor reruns belong
/// to the product and build mode that produced them.
pub(super) fn context_changed() {
    let (listing_stale, pending_cancel, stale_tasks) = state().with_untracked(|s| {
        let active = configurations::active(s);
        let listing_stale = s.hvigor.as_ref().is_some_and(|listing| {
            listing.product != active.product_name || listing.mode != active.build_mode
        });
        let pending_cancel = s
            .hvigor_pending
            .as_ref()
            .filter(|pending| {
                !pending.invalidated
                    && (pending.product != active.product_name || pending.mode != active.build_mode)
            })
            .map(|pending| pending.cancel.clone());
        let stale_tasks = s
            .output
            .hvigor_reruns()
            .into_iter()
            .filter(|task| !task_applies_to(&s.project, &active.product_name, task))
            .collect::<Vec<_>>();
        (listing_stale, pending_cancel, stale_tasks)
    });
    if !listing_stale && pending_cancel.is_none() && stale_tasks.is_empty() {
        return;
    }
    if let Some(cancel) = &pending_cancel {
        cancel.cancel();
    }
    state().update(|s| {
        if listing_stale {
            s.hvigor = None;
        }
        if !stale_tasks.is_empty() {
            s.output.clear_hvigor_reruns(&stale_tasks);
        }
        if let Some(cancel) = &pending_cancel
            && let Some(pending) = s.hvigor_pending.as_mut()
            && pending.cancel.same(cancel)
        {
            pending.invalidated = true;
        }
        if pending_cancel.is_some() || !stale_tasks.is_empty() {
            s.status_message = StatusText::Key("hvigor.tasks_stale");
        }
    });
    if pending_cancel.is_some() {
        let _ = app_services().build.cancel_active();
    }
}

fn builtin_tasks(s: &IdeState, scopes: &[(String, String)]) -> Vec<HvigorTask> {
    let mut rows = Vec::new();
    let mut add =
        |module: Option<(String, String)>, name: &str, group: &str, description: &'static str| {
            rows.push(HvigorTask {
                module,
                group: group.into(),
                name: name.into(),
                description: nsh_core::t!(description),
            });
        };
    add(None, "assembleApp", "build", "hvigor.task_assemble_app");
    add(None, "clean", "build", "hvigor.task_clean");
    add(None, "tasks", "help", "hvigor.task_tasks");
    add(None, "taskTree", "help", "hvigor.task_task_tree");
    for scope in scopes {
        let kind = s
            .project
            .modules
            .iter()
            .find(|m| m.name == scope.0)
            .map(|m| &m.kind);
        let (name, description) = match kind {
            Some(ModuleKind::Har) => ("assembleHar", "hvigor.task_assemble_har"),
            Some(ModuleKind::Hsp) => ("assembleHsp", "hvigor.task_assemble_hsp"),
            _ => ("assembleHap", "hvigor.task_assemble_hap"),
        };
        add(Some(scope.clone()), name, "build", description);
        add(Some(scope.clone()), "tasks", "help", "hvigor.task_tasks");
    }
    rows
}

/// Task identity excludes discovery details so refreshed metadata still matches
/// the selected row while each module and target keeps its own task.
pub(crate) fn same_task(left: &HvigorTask, right: &HvigorTask) -> bool {
    left.module == right.module && left.name == right.name
}

fn merge_task(default: HvigorTask, discovered: HvigorTask) -> HvigorTask {
    let mut task = discovered;
    if task.group.is_empty() {
        task.group = default.group;
    }
    if task.description.is_empty() {
        task.description = default.description;
    }
    task
}

/// Real discovered metadata replaces matching built-in defaults; built-ins
/// remain for tasks the project did not report and as the safe fallback when
/// no discovery result is available.
fn merge_tasks(defaults: Vec<HvigorTask>, discovered: Vec<HvigorTask>) -> Vec<HvigorTask> {
    let mut rows = Vec::with_capacity(defaults.len().max(discovered.len()));
    let mut matched = vec![false; discovered.len()];
    for default in defaults {
        if let Some(index) = discovered.iter().position(|task| same_task(&default, task)) {
            matched[index] = true;
            rows.push(merge_task(default, discovered[index].clone()));
        } else {
            rows.push(default);
        }
    }
    for (index, task) in discovered.into_iter().enumerate() {
        if !matched[index] && !rows.iter().any(|row| same_task(row, &task)) {
            rows.push(task);
        }
    }
    rows
}

fn tasks_for_state(s: &IdeState, config: &RunConfiguration) -> Vec<HvigorTask> {
    let scopes = modules_for(&s.project, &config.product_name);
    let defaults = builtin_tasks(s, &scopes);
    match &s.hvigor {
        Some(list) if list.product == config.product_name && list.mode == config.build_mode => {
            let discovered = list
                .tasks
                .iter()
                .filter(|task| {
                    task.module
                        .as_ref()
                        .is_none_or(|pair| scopes.contains(pair))
                })
                .cloned()
                .collect();
            merge_tasks(defaults, discovered)
        }
        _ => defaults,
    }
}

/// Available tasks for a configuration's product and build mode. Used by the
/// Before-Launch chooser so editing another configuration does not depend on
/// the toolbar's active product.
pub(crate) fn tasks_for(config: &RunConfiguration) -> Vec<HvigorTask> {
    state().with(|s| tasks_for_state(s, config))
}

pub(crate) fn tasks() -> (String, Vec<HvigorTask>) {
    state().with(|s| {
        let active = configurations::active(s);
        (s.project.name.clone(), tasks_for_state(s, active))
    })
}

pub(crate) fn modes() -> (String, Vec<String>) {
    configurations::modes()
}

pub(crate) fn change_product(product: &str) {
    let mut profiles = state().with_untracked(|s| s.profiles.clone());
    state().with_untracked(|s| {
        configurations::choose_product(&s.project, &mut profiles.items[profiles.active], product)
    });
    configurations::persist(profiles);
}

fn start(
    request: BuildRequest,
    rerun: build_output::Rerun,
    job: execution::Job,
) -> (BuildRequest, execution::Cancellation) {
    let token = job.token();
    state().update(|s| {
        s.job = Some(job);
        build_output::begin(s, Some(rerun), OutputActivation::Show);
        s.status_message = StatusText::Key("status.build_progress");
    });
    crate::plugins::build_started("hvigor");
    (request, token)
}

pub(crate) fn refresh() {
    if build_busy() || crate::companion::needs_node() {
        return;
    }
    let job = execution::Job::new(Activity::Build(BuildTask::Build));
    let owner = job.token();
    let request = state().with_untracked(|s| configurations::request(s, BuildTask::Build));
    let (mut request, _) = start(request, build_output::Rerun::Refresh, job);
    let scopes = state().with_untracked(modules);
    // These flags belong to the instrumentation settings of Arkdown,
    // not the wrapper's introspection command.
    request.sanitizer = None;
    request.binxo = false;
    request.black_coverage = false;
    request.extra_args.clear();
    let service = app_services().build;
    let root = request.workspace_root.clone();
    let product = request.product_name.clone();
    let mode = request.build_mode.clone();
    state().update(|s| {
        s.hvigor_pending = Some(Pending {
            product: product.clone(),
            mode: mode.clone(),
            cancel: owner.clone(),
            invalidated: false,
        })
    });
    crate::plugins::app_owner().run(move || {
        spawn(async move {
            let result = blocking(move || service.hvigor_tasks(&request, &scopes))
                .await
                .map_err(|e| e.to_string())
                .and_then(|res| res.map_err(|e| e.to_string()));
            if !owner.owns_job() {
                return;
            }
            let cancelled = owner.requested();
            let (stale, pending_matches) = state().with_untracked(|s| {
                let active = configurations::active(s);
                let pending_matches = s
                    .hvigor_pending
                    .as_ref()
                    .is_some_and(|pending| pending.cancel.same(&owner));
                let stale = !pending_matches
                    || s.hvigor_pending
                        .as_ref()
                        .is_some_and(|pending| pending.invalidated)
                    || s.project.root != root
                    || active.product_name != product
                    || active.build_mode != mode;
                (stale, pending_matches)
            });
            crate::plugins::build_finished(result.is_ok() && !cancelled && !stale, false);
            state().update(|s| {
                if pending_matches
                    && s.hvigor_pending
                        .as_ref()
                        .is_some_and(|pending| pending.cancel.same(&owner))
                {
                    s.hvigor_pending = None;
                }
                s.job = None;
                s.output.finish(
                    result.is_ok() && !cancelled && !stale,
                    cancelled || stale,
                    None,
                );
                if s.project.root != root {
                    s.status_message = StatusText::Key("status.build_cancelled");
                    return;
                }
                if stale {
                    s.hvigor = None;
                    s.status_message = StatusText::Key("hvigor.tasks_stale");
                    return;
                }
                if cancelled {
                    s.status_message = StatusText::Key("status.build_cancelled");
                    return;
                }
                match result {
                    Ok(tasks) => {
                        s.hvigor = Some(Listing {
                            product,
                            mode,
                            tasks,
                        });
                        s.status_message = StatusText::Key("hvigor.loaded");
                    }
                    Err(e) => {
                        push_log(s, format!("[hvigor] {e}"));
                        s.status_message = StatusText::Custom(e.into());
                    }
                }
            });
        })
    });
}

pub(crate) fn daemon(command: open_deveco_core::HvigorDaemon) {
    if build_busy() {
        return;
    }
    let config = state().with_untracked(|s| configurations::active(s).clone());
    daemon_for(&config, command);
}

fn daemon_for(config: &RunConfiguration, command: open_deveco_core::HvigorDaemon) {
    if build_busy() {
        return;
    }
    let (job, tx) = execution::Job::channel(Activity::Build(BuildTask::Build));
    let request =
        state().with_untracked(|s| configurations::request_for(s, config, BuildTask::Build));
    let (request, cancel) = start(request, build_output::Rerun::Daemon(command), job);
    let services = app_services();
    std::thread::spawn(move || {
        let report = cancel
            .check()
            .and_then(|_| services.build.hvigor_daemon(&request, command))
            .map_err(|e| e.to_string());
        let _ = tx.send(BuildJobOutcome {
            kind: BuildJobKind::Build,
            report,
            deploy_note: None,
            started_hilog: false,
            debug_session: None,
        });
    });
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ParsedCommand {
    Daemon(open_deveco_core::HvigorDaemon),
    Task(HvigorTask),
}

fn strip_command_prefix(input: &str) -> Option<&str> {
    let trimmed = input.trim();
    for prefix in ["./hvigorw", "hvigorw.bat", "hvigorw", "hvigor"] {
        if trimmed.eq_ignore_ascii_case(prefix) {
            return Some("");
        }
        if let Some((head, rest)) = trimmed.get(..prefix.len()).zip(trimmed.get(prefix.len()..))
            && head.eq_ignore_ascii_case(prefix)
            && rest.chars().next().is_some_and(char::is_whitespace)
        {
            return Some(rest.trim());
        }
    }
    None
}

pub(crate) fn is_explicit_command(input: &str) -> bool {
    strip_command_prefix(input).is_some()
}

pub(crate) fn parse_command(input: &str) -> Option<ParsedCommand> {
    state().with_untracked(|s| {
        let config = configurations::active(s);
        parse_command_for(s, config, input)
    })
}

pub(super) fn parse_command_for<S: configurations::WorkspaceView + ?Sized>(
    s: &S,
    config: &RunConfiguration,
    input: &str,
) -> Option<ParsedCommand> {
    let rest = strip_command_prefix(input).unwrap_or_else(|| input.trim());
    if rest.is_empty() {
        return None;
    }
    if let Some(command) = match rest {
        "--status-daemon" => Some(open_deveco_core::HvigorDaemon::Status),
        "--stop-daemon" => Some(open_deveco_core::HvigorDaemon::Stop),
        _ => None,
    } {
        return Some(ParsedCommand::Daemon(command));
    }
    let mut task = HvigorTask::default();
    let name = if let Some((module, name)) = rest.trim_start_matches(':').split_once(':') {
        let scopes = modules_for(s.project(), &config.product_name);
        task.module = scopes
            .iter()
            .filter(|(m, t)| m == module || format!("{m}@{t}") == module)
            .min_by_key(|(_, t)| t != &config.target_name)
            .cloned();
        task.module.as_ref()?;
        name
    } else {
        rest
    };
    if name.is_empty() || name.starts_with('-') || name.contains(char::is_whitespace) {
        return None;
    }
    task.name = name.into();
    Some(ParsedCommand::Task(task))
}

pub(crate) fn run(task: HvigorTask) {
    let _ = try_run(task);
}

pub(crate) fn try_run(task: HvigorTask) -> Result<(), String> {
    let config = state().with_untracked(|s| configurations::active(s).clone());
    try_run_for(&config, task)
}

fn try_run_for(config: &RunConfiguration, task: HvigorTask) -> Result<(), String> {
    if super::trust::safe_mode_active() {
        return Err(nsh_core::t!("trust.safe_mode_blocked").to_string());
    }
    if build_busy() {
        return Err(nsh_core::t!("run_anything.busy"));
    }
    if crate::companion::needs_node() {
        return Err(nsh_core::t!("run_anything.node_required"));
    }
    let request = state().with_untracked(|s| task_request_for(s, config, &task));
    let Some(request) = request else {
        state().update(|s| {
            s.output.clear_hvigor_reruns(std::slice::from_ref(&task));
            s.status_message = StatusText::Key("hvigor.tasks_stale");
        });
        return Err(nsh_core::t!("hvigor.tasks_stale"));
    };
    let (job, tx) = execution::Job::channel(Activity::Build(BuildTask::Build));
    let (mut request, cancel) = start(request, build_output::Rerun::Hvigor(task.clone()), job);
    state().update(|s| s.reload = None);
    let services = app_services();
    std::thread::spawn(move || {
        let report = cancel
            .check()
            .and_then(|_| {
                if let Some(target) = task.assembly_target() {
                    request.target = Some(target);
                    services.project.validate_syscap(&request, cancel.flag())?;
                }
                cancel.check()?;
                services.build.run_hvigor_task(&request, &task)
            })
            .map_err(|e| e.to_string());
        let _ = tx.send(BuildJobOutcome {
            kind: BuildJobKind::Build,
            report,
            deploy_note: None,
            started_hilog: false,
            debug_session: None,
        });
    });
    Ok(())
}

/// Run a saved Hvigor task configuration to completion for a Before-Launch
/// `Run Another Configuration` step. Returns its logs and propagates failures
/// and cancellation without taking over the active run configuration or UI job.
pub(super) fn run_configuration_blocking(
    services: &open_deveco_core::AppServices,
    root: &std::path::Path,
    config: &RunConfiguration,
    cancel: &execution::Cancellation,
    workspace: &configurations::WorkspaceSnapshot,
) -> Result<Vec<String>, String> {
    if cancel.requested() {
        return Err("Before-Launch cancelled".into());
    }
    let cmd = if config.hvigor_task.trim().is_empty() {
        "assembleApp"
    } else {
        config.hvigor_task.trim()
    };
    let parsed = parse_command_for(workspace, config, cmd)
        .ok_or_else(|| workspace.messages().hvigor_invalid.clone())?;
    match parsed {
        ParsedCommand::Daemon(command) => {
            let mut request = configurations::request_for(workspace, config, BuildTask::Build);
            request.workspace_root = root.to_owned();
            if cancel.requested() {
                return Err("Before-Launch cancelled".into());
            }
            let report = services
                .build
                .hvigor_daemon(&request, command)
                .map_err(|e| {
                    format!("Before-Launch configuration '{}' failed: {e}", config.name)
                })?;
            if cancel.requested() {
                return Err("Before-Launch cancelled".into());
            }
            if !report.success {
                return Err(format!(
                    "Before-Launch configuration '{}' failed",
                    config.name
                ));
            }
            Ok(report.logs)
        }
        ParsedCommand::Task(task) => {
            let mut request = task_request_for(workspace, config, &task)
                .ok_or_else(|| workspace.messages().hvigor_tasks_stale.clone())?;
            request.workspace_root = root.to_owned();
            if let Some(target) = task.assembly_target() {
                request.target = Some(target);
                services
                    .project
                    .validate_syscap(&request, cancel.flag())
                    .map_err(|e| e.to_string())?;
            }
            if cancel.requested() {
                return Err("Before-Launch cancelled".into());
            }
            let report = services
                .build
                .run_hvigor_task(&request, &task)
                .map_err(|e| {
                    format!("Before-Launch configuration '{}' failed: {e}", config.name)
                })?;
            if cancel.requested() {
                return Err("Before-Launch cancelled".into());
            }
            if !report.success {
                let detail = report
                    .logs
                    .iter()
                    .rev()
                    .find(|line| !line.trim().is_empty())
                    .cloned();
                return Err(match detail {
                    Some(detail) => format!(
                        "Before-Launch configuration '{}' failed: {detail}",
                        config.name
                    ),
                    None => format!("Before-Launch configuration '{}' failed", config.name),
                });
            }
            Ok(report.logs)
        }
    }
}

/// Start a saved Hvigor task configuration using its own product and target
/// without changing the active run configuration.
pub(super) fn run_configuration(config: &RunConfiguration) -> Result<(), String> {
    if super::trust::safe_mode_active() {
        return Err(nsh_core::t!("trust.safe_mode_blocked").to_string());
    }
    if build_busy() {
        return Err(nsh_core::t!("run_anything.busy"));
    }
    if crate::companion::needs_node() {
        return Err(nsh_core::t!("run_anything.node_required"));
    }
    let cmd = if config.hvigor_task.trim().is_empty() {
        "assembleApp"
    } else {
        config.hvigor_task.trim()
    };
    let parsed = state()
        .with_untracked(|s| parse_command_for(s, config, cmd))
        .ok_or_else(|| nsh_core::t!("hvigor.invalid").to_string())?;
    match parsed {
        ParsedCommand::Daemon(command) => {
            daemon_for(config, command);
            Ok(())
        }
        ParsedCommand::Task(task) => try_run_for(config, task),
    }
}

pub(crate) fn try_command(input: &str) -> Result<(), String> {
    if super::trust::safe_mode_active() {
        return Err(nsh_core::t!("trust.safe_mode_blocked").to_string());
    }
    match parse_command(input) {
        Some(ParsedCommand::Daemon(cmd)) => {
            if build_busy() {
                return Err(nsh_core::t!("run_anything.busy"));
            }
            if crate::companion::needs_node() {
                return Err(nsh_core::t!("run_anything.node_required"));
            }
            daemon(cmd);
            Ok(())
        }
        Some(ParsedCommand::Task(task)) => try_run(task),
        None => Err(nsh_core::t!("hvigor.invalid")),
    }
}

pub(crate) fn command(input: &str) -> bool {
    match parse_command(input) {
        Some(ParsedCommand::Daemon(cmd)) => {
            daemon(cmd);
            true
        }
        Some(ParsedCommand::Task(task)) => {
            run(task);
            true
        }
        None => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nsh_testing::Headless;
    use open_deveco_core::{RunConfiguration, RunConfigurationKind, RunConfigurations};
    use std::time::Duration;

    fn task(
        module: Option<(&str, &str)>,
        group: &str,
        name: &str,
        description: &str,
    ) -> HvigorTask {
        HvigorTask {
            module: module.map(|(module, target)| (module.into(), target.into())),
            group: group.into(),
            name: name.into(),
            description: description.into(),
        }
    }

    #[test]
    fn merge_prefers_discovered_metadata_and_keeps_defaults_as_fallback() {
        let defaults = vec![
            task(None, "build", "assembleApp", "Default app description"),
            task(None, "build", "clean", "Default clean description"),
        ];
        let discovered = vec![
            task(None, "customize", "assembleApp", "Project app description"),
            task(None, "build", "clean", ""),
        ];
        let rows = merge_tasks(defaults, discovered);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].name, "assembleApp");
        assert_eq!(rows[0].group, "customize");
        assert_eq!(rows[0].description, "Project app description");
        assert_eq!(rows[1].name, "clean");
        assert_eq!(rows[1].description, "Default clean description");
    }

    fn find<'a>(
        rows: &'a [HvigorTask],
        module: Option<(&str, &str)>,
        name: &str,
    ) -> &'a HvigorTask {
        let module = module.map(|(module, target)| (module.to_owned(), target.to_owned()));
        rows.iter()
            .find(|task| task.module == module && task.name == name)
            .expect("task row")
    }

    #[test]
    fn merge_keeps_user_tasks_and_distinct_cross_module_descriptions() {
        let defaults = vec![
            task(None, "build", "assembleApp", "Default app"),
            task(
                Some(("entry", "default")),
                "build",
                "assembleHap",
                "Default hap",
            ),
            task(
                Some(("shared", "default")),
                "build",
                "assembleHap",
                "Default hap",
            ),
        ];
        let discovered = vec![
            task(None, "build", "assembleApp", "Project app"),
            task(
                Some(("entry", "default")),
                "build",
                "assembleHap",
                "Entry HAP",
            ),
            task(
                Some(("shared", "default")),
                "build",
                "assembleHap",
                "Shared HAP",
            ),
            task(None, "customize", "greetAtlas", "Custom greeting"),
            task(
                Some(("entry", "default")),
                "customize",
                "compileNative",
                "Entry native",
            ),
            task(
                Some(("shared", "default")),
                "customize",
                "compileNative",
                "Shared native",
            ),
            task(None, "customize", "greetAtlas", "Duplicate greeting"),
        ];
        let rows = merge_tasks(defaults, discovered);
        assert_eq!(rows.len(), 6);
        assert_eq!(find(&rows, None, "assembleApp").description, "Project app");
        assert_eq!(
            find(&rows, Some(("entry", "default")), "assembleHap").description,
            "Entry HAP"
        );
        assert_eq!(
            find(&rows, Some(("shared", "default")), "assembleHap").description,
            "Shared HAP"
        );
        assert_eq!(
            find(&rows, None, "greetAtlas").description,
            "Custom greeting"
        );
        assert_eq!(
            find(&rows, Some(("entry", "default")), "compileNative").description,
            "Entry native"
        );
        assert_eq!(
            find(&rows, Some(("shared", "default")), "compileNative").description,
            "Shared native"
        );
    }

    #[test]
    fn merge_without_discovery_keeps_builtin_defaults() {
        let defaults = vec![
            task(None, "build", "assembleApp", "Default app"),
            task(None, "help", "tasks", "Default tasks"),
        ];
        assert_eq!(merge_tasks(defaults.clone(), Vec::new()), defaults);
    }

    #[component]
    fn BusyPanel() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::LanguageOption::En);
        crate::plugins::initialize();
        crate::store::seed_plugin_editor();
        assert!(!command("hvigor "));
        state().update(|s| {
            s.job = Some(execution::Job::new(Activity::Packages));
            s.status_message = StatusText::Custom("Packages active".into());
        });
        view()
            .size_full()
            .flex_col()
            .child(text(|| {
                state().with(|s| match &s.status_message {
                    StatusText::Custom(value) => value.clone(),
                    _ => SharedString::default(),
                })
            }))
            .child(
                view()
                    .flex_1()
                    .min_h(px(0.))
                    .child(crate::panels::hvigor::panel()),
            )
    }

    fn seed_configs(s: &mut crate::store::IdeState, with_task: bool) {
        s.project.root = "demo".into();
        s.project.name = "Atlas".into();
        let mut items = vec![
            RunConfiguration {
                name: "entry".into(),
                kind: RunConfigurationKind::App,
                ..Default::default()
            },
            RunConfiguration {
                name: "second".into(),
                kind: RunConfigurationKind::App,
                ..Default::default()
            },
        ];
        if with_task {
            items.push(RunConfiguration {
                name: "Build Atlas".into(),
                kind: RunConfigurationKind::HvigorTask,
                hvigor_task: "entry:assembleHap".into(),
                module_name: "entry".into(),
                target_name: "default".into(),
                ..Default::default()
            });
        }
        s.profiles = RunConfigurations { items, active: 0 };
    }

    fn config_harness(with_task: bool) -> impl IntoElement {
        crate::projects::test_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::LanguageOption::En);
        crate::plugins::initialize();
        crate::store::seed_plugin_editor();
        state().update(|s| seed_configs(s, with_task));
        view()
            .size_full()
            .flex_col()
            .child(view().test_id("active-profile").child(text(move || {
                format!("active={}", state().with(|s| s.profiles.active))
            })))
            .child(
                view()
                    .flex_1()
                    .min_h(px(0.))
                    .child(crate::panels::hvigor::panel()),
            )
            .child(crate::windows::configurations::window())
    }

    #[component]
    fn EmptyConfigsPanel() -> impl IntoElement {
        config_harness(false)
    }

    #[component]
    fn HvigorConfigsPanel() -> impl IntoElement {
        config_harness(true)
    }

    #[test]
    fn hvigor_configurations_list_only_task_configs_and_show_empty_state() -> Result<(), String> {
        let mut cfg =
            nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<EmptyConfigsPanel>());
        cfg.environment.os = nsh_core::platform::Os::MacOs;
        cfg.environment.idiom = nsh_core::platform::Idiom::Desktop;
        cfg.viewport = nsh_engine::Size::new(px(900.), px(760.));
        let mut ui = Headless::start(cfg).unwrap();
        ui.wait_for("id:hvigor.folder:/configs")?;
        ui.press("id:hvigor.folder:/configs")?;
        ui.press_key("right")?;
        ui.wait_for("id:hvigor.configs.empty")?;
        ui.wait_for("No Hvigor task configurations")?;
        assert!(!ui.screen().matches("second")?);
        Ok(())
    }

    #[test]
    fn hvigor_task_configs_open_editor_without_changing_active_target() -> Result<(), String> {
        let mut cfg =
            nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<HvigorConfigsPanel>());
        cfg.environment.os = nsh_core::platform::Os::MacOs;
        cfg.environment.idiom = nsh_core::platform::Idiom::Desktop;
        cfg.viewport = nsh_engine::Size::new(px(900.), px(760.));
        let mut ui = Headless::start(cfg).unwrap();
        ui.wait_for("id:hvigor.folder:/configs")?;
        ui.press("id:hvigor.folder:/configs")?;
        ui.press_key("right")?;
        ui.wait_for("id:hvigor.config:2")?;
        assert!(!ui.screen().matches("second")?);

        // Keyboard entry selects the configuration locally without changing the
        // toolbar target, and the context menu opens the editor at it.
        ui.press_key("down")?;
        ui.wait_for("active=0")?;
        assert!(ui.screen().selected("id:hvigor.config:2")?);
        let open_editor = |ui: &mut Headless| -> Result<(), String> {
            ui.right_click("Build Atlas")?;
            ui.wait_for("Edit Configurations…")?;
            ui.press("Edit Configurations…")?;
            ui.wait_for("id:configuration-name")
        };
        open_editor(&mut ui)?;
        assert_eq!(
            ui.screen().input_text("id:configuration-name")?,
            Some("Build Atlas")
        );
        assert_eq!(
            ui.screen().input_text("id:run-config-hvigor-task")?,
            Some("entry:assembleHap")
        );
        ui.clear("id:run-config-hvigor-task")?;
        ui.type_text("id:run-config-hvigor-task", "assembleApp")?;
        assert_eq!(
            ui.screen().input_text("id:run-config-hvigor-task")?,
            Some("assembleApp")
        );

        // Escape discards the draft and reopens at the saved task value.
        ui.press_key("escape")?;
        ui.wait_for_gone("id:configuration-name", Duration::from_secs(1))?;
        ui.wait_for("active=0")?;
        open_editor(&mut ui)?;
        assert_eq!(
            ui.screen().input_text("id:run-config-hvigor-task")?,
            Some("entry:assembleHap")
        );

        // Cancel also closes the editor without changing the active target.
        ui.press("Cancel")?;
        ui.wait_for_gone("id:configuration-name", Duration::from_secs(1))?;
        ui.wait_for("active=0")?;
        open_editor(&mut ui)?;
        ui.press_key("escape")?;
        ui.wait_for_gone("id:configuration-name", Duration::from_secs(1))?;

        // A pointer click also only selects the node locally.
        ui.press("id:hvigor.config:2")?;
        ui.wait_for("active=0")?;
        assert!(ui.screen().selected("id:hvigor.config:2")?);
        Ok(())
    }

    #[test]
    fn busy_return_does_not_warn_or_launch_and_escape_closes_command() -> Result<(), String> {
        let mut cfg = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<BusyPanel>());
        cfg.environment.os = nsh_core::platform::Os::MacOs;
        cfg.environment.idiom = nsh_core::platform::Idiom::Desktop;
        let mut ui = Headless::start(cfg).unwrap();
        ui.wait_for("Packages active")?;
        ui.press("id:hvigor.command")?;
        ui.type_text("id:hvigor.input", "assembleApp")?;
        assert!(!ui.screen().enabled("id:hvigor.submit")?);
        ui.submit("id:hvigor.input")?;
        ui.wait_for("Packages active")?;
        ui.press_key("escape")?;
        ui.wait_for_gone("id:hvigor.input", Duration::from_secs(1))
    }

    #[test]
    fn hvigor_task_requests_follow_active_product_target_and_mode() {
        let module = |name: &str, kind, targets: &[(&str, &[&str])]| open_deveco_core::ModuleInfo {
            name: name.into(),
            kind,
            root: format!("demo/{name}").into(),
            targets: targets
                .iter()
                .map(|(name, products)| open_deveco_core::ModuleTargetInfo {
                    name: (*name).into(),
                    apply_to_products: products.iter().map(|p| (*p).into()).collect(),
                })
                .collect(),
            abilities: vec![],
            device_types: vec![],
        };
        let mut s = IdeState::default();
        s.project.root = "demo".into();
        s.project.products = ["free", "paid"]
            .into_iter()
            .map(|name| open_deveco_core::ProductInfo {
                name: name.into(),
                ..Default::default()
            })
            .collect();
        s.project.modules = vec![
            module(
                "entry",
                open_deveco_core::ModuleKind::Entry,
                &[("lite", &["free"]), ("pro", &["paid"])],
            ),
            module(
                "shared",
                open_deveco_core::ModuleKind::Hsp,
                &[("default", &[])],
            ),
        ];
        s.profiles = RunConfigurations {
            items: vec![RunConfiguration {
                name: "entry".into(),
                module_name: "entry".into(),
                product_name: "free".into(),
                target_name: "lite".into(),
                build_mode: BuildMode::Debug,
                target: open_deveco_core::BuildTarget::Hap,
                ..Default::default()
            }],
            active: 0,
        };
        let lite = HvigorTask {
            module: Some(("entry".into(), "lite".into())),
            name: "assembleHap".into(),
            ..Default::default()
        };
        let request = task_request(&s, &lite).unwrap();
        assert_eq!(request.product_name, "free");
        assert_eq!(request.module_name, "entry");
        assert_eq!(request.target_name, "lite");
        assert_eq!(
            request.module_root.as_deref(),
            Some(std::path::Path::new("demo/entry"))
        );
        assert_eq!(request.build_mode, BuildMode::Debug);
        assert_eq!(request.target, Some(open_deveco_core::BuildTarget::Hap));
        assert!(task_applies_to(&s.project, "free", &lite));
        assert!(!task_applies_to(&s.project, "paid", &lite));

        // Selecting the other product updates the config target; the old task
        // is rejected instead of being combined with the new product.
        configurations::choose_product(&s.project, &mut s.profiles.items[0], "paid");
        assert_eq!(configurations::active(&s).target_name, "pro");
        assert!(task_request(&s, &lite).is_none());

        s.profiles.items[0].build_mode = BuildMode::Release;
        let pro = HvigorTask {
            module: Some(("entry".into(), "pro".into())),
            name: "assembleHap".into(),
            ..Default::default()
        };
        let request = task_request(&s, &pro).unwrap();
        assert_eq!(request.product_name, "paid");
        assert_eq!(request.target_name, "pro");
        assert_eq!(request.build_mode, BuildMode::Release);

        let project_task = HvigorTask {
            name: "assembleApp".into(),
            ..Default::default()
        };
        let request = task_request(&s, &project_task).unwrap();
        assert_eq!(request.product_name, "paid");
        assert_eq!(request.build_mode, BuildMode::Release);

        let hsp = HvigorTask {
            module: Some(("shared".into(), "default".into())),
            name: "assembleHsp".into(),
            ..Default::default()
        };
        let request = task_request(&s, &hsp).unwrap();
        assert_eq!(request.target, Some(open_deveco_core::BuildTarget::Hsp));
        assert_eq!(request.module_name, "shared");
    }
}
