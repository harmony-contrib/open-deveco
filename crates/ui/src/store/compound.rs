//! Sequential execution of compound run configurations.
//!
//! Each child is dispatched through the same path as a standalone run while the
//! active configuration stays on the compound entry. A plan is validated before
//! the first child starts so structural errors never fall back to a deployment.
use std::collections::VecDeque;

use open_deveco_core::{BuildTarget, RunConfiguration, RunConfigurationKind};

#[cfg(test)]
mod tests;

use super::{BuildJobKind, BuildJobOutcome, StatusText, push_log, state};
use crate::store::notices;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum ChildOutcome {
    Finished,
    Failed(String),
    Cancelled,
}

#[derive(Clone, Debug)]
struct Current {
    name: String,
}

#[derive(Clone)]
struct Plan {
    root: String,
    steps: VecDeque<RunConfiguration>,
    current: Option<Current>,
    outcome: Option<ChildOutcome>,
}

#[derive(Clone, Default)]
pub(super) struct State {
    plan: Option<Plan>,
}

impl State {
    pub(super) fn clear(&mut self) {
        self.plan = None;
    }
}

pub(crate) fn is_active() -> bool {
    state().with_untracked(|s| s.compound.plan.is_some())
}

fn report_message(message: String) {
    notices::post_in(
        notices::NotificationGroup::Debug,
        notices::Level::Error,
        message.clone(),
        Some(notices::Action::Output),
    );
    state().update(|s| {
        s.status_message = StatusText::Custom(message.clone().into());
        push_log(s, format!("[compound] {message}"));
    });
}

fn report_child_failure(root: &str, child: &str, error: &str) {
    let message = nsh_core::t!(
        "run_config.compound_failed",
        name = root.to_string(),
        child = child.to_string(),
        error = error.to_string()
    )
    .to_string();
    report_message(message);
}

fn expand(
    config: &RunConfiguration,
    items: &[RunConfiguration],
    stack: &mut Vec<String>,
    out: &mut VecDeque<RunConfiguration>,
) -> Result<(), String> {
    if config.compound_targets.is_empty() {
        return Err(
            nsh_core::t!("run_config.compound_empty", name = config.name.clone()).to_string(),
        );
    }
    for name in &config.compound_targets {
        if stack.contains(name) {
            let mut chain = stack.join(" -> ");
            chain.push_str(" -> ");
            chain.push_str(name);
            return Err(nsh_core::t!("run_config.compound_cycle", chain = chain).to_string());
        }
        let child = items
            .iter()
            .find(|item| item.name == *name)
            .ok_or_else(|| {
                nsh_core::t!(
                    "run_config.compound_missing",
                    name = config.name.clone(),
                    target = name.clone()
                )
                .to_string()
            })?;
        match child.kind {
            RunConfigurationKind::Compound => {
                stack.push(name.clone());
                expand(child, items, stack, out)?;
                stack.pop();
            }
            RunConfigurationKind::Attach => {
                let kind = nsh_core::t!(child.kind.label_key()).to_string();
                return Err(nsh_core::t!(
                    "run_config.compound_unsupported",
                    name = child.name.clone(),
                    kind = kind
                )
                .to_string());
            }
            _ => out.push_back(child.clone()),
        }
    }
    Ok(())
}

fn plan_steps(
    root: &RunConfiguration,
    items: &[RunConfiguration],
) -> Result<VecDeque<RunConfiguration>, String> {
    let mut out = VecDeque::new();
    let mut stack = vec![root.name.clone()];
    expand(root, items, &mut stack, &mut out)?;
    Ok(out)
}

fn dispatch(config: &RunConfiguration) -> Result<(), String> {
    match config.kind {
        RunConfigurationKind::App | RunConfigurationKind::Native => {
            super::debug::deploy_config(config.clone(), false)
        }
        RunConfigurationKind::HvigorTask => super::hvigor::run_configuration(config),
        RunConfigurationKind::OhosTest | RunConfigurationKind::LocalTest => {
            super::testing::run_all_for(config)
        }
        RunConfigurationKind::Plugin => super::build::trigger_plugin_execution(config, false),
        RunConfigurationKind::Attach => {
            let kind = nsh_core::t!(config.kind.label_key()).to_string();
            Err(nsh_core::t!(
                "run_config.compound_unsupported",
                name = config.name.clone(),
                kind = kind
            )
            .to_string())
        }
        RunConfigurationKind::Compound => Err(nsh_core::t!(
            "run_config.compound_unsupported",
            name = config.name.clone(),
            kind = nsh_core::t!(config.kind.label_key()).to_string()
        )
        .to_string()),
    }
}

/// Validate and start a compound configuration. Validation covers every
/// descendant before any child runs; the active configuration is untouched.
pub(crate) fn start(config: &RunConfiguration) -> Result<(), String> {
    if super::build_busy() || super::run_output::conflicting_busy() || is_active() {
        let message = nsh_core::t!("run_anything.busy").to_string();
        report_message(message.clone());
        return Err(message);
    }
    let items = state().with_untracked(|s| s.profiles.items.clone());
    let steps = match plan_steps(config, &items) {
        Ok(steps) => steps,
        Err(error) => {
            report_message(error.clone());
            return Err(error);
        }
    };
    if steps.is_empty() {
        let error =
            nsh_core::t!("run_config.compound_empty", name = config.name.clone()).to_string();
        report_message(error.clone());
        return Err(error);
    }
    state().update(|s| {
        s.compound.plan = Some(Plan {
            root: config.name.clone(),
            steps,
            current: None,
            outcome: None,
        });
    });
    tick();
    Ok(())
}

pub(super) fn record_outcome(outcome: ChildOutcome) {
    state().update(|s| {
        if let Some(plan) = s.compound.plan.as_mut()
            && plan.current.is_some()
        {
            plan.outcome = Some(outcome);
        }
    });
}

fn failure_detail(report: &open_deveco_core::BuildReport) -> String {
    report
        .diagnostics
        .iter()
        .find(|d| d.severity == open_deveco_core::DiagnosticSeverity::Error)
        .map(|d| d.message.clone())
        .or_else(|| report.logs.last().cloned())
        .filter(|line| !line.trim().is_empty())
        .unwrap_or_else(|| nsh_core::t!("status.build_failed").to_string())
}

/// Translate a completed background job into a compound child result.
/// ArkUiX success is deferred until its deployment stream finishes.
pub(super) fn outcome_from_job(outcome: &BuildJobOutcome, cancelled: bool) -> Option<ChildOutcome> {
    if cancelled {
        return Some(ChildOutcome::Cancelled);
    }
    match &outcome.report {
        Ok(report) if report.success => {}
        Ok(report) => return Some(ChildOutcome::Failed(failure_detail(report))),
        Err(error) => return Some(ChildOutcome::Failed(error.clone())),
    }
    match &outcome.kind {
        BuildJobKind::Build | BuildJobKind::Sync => Some(ChildOutcome::Finished),
        BuildJobKind::Run { request, .. } => match &outcome.deploy_note {
            Some(Ok(_)) if matches!(request.target, Some(BuildTarget::ArkUiX(_))) => None,
            Some(Ok(_)) => Some(ChildOutcome::Finished),
            Some(Err(error)) => Some(ChildOutcome::Failed(error.clone())),
            None => Some(ChildOutcome::Failed(
                nsh_core::t!("status.run_aborted").to_string(),
            )),
        },
        BuildJobKind::Debug { peers, .. } => {
            if let Some(Err(error)) = &outcome.deploy_note {
                return Some(ChildOutcome::Failed(error.clone()));
            }
            if super::debug_sessions::failed(peers) {
                return Some(ChildOutcome::Failed(
                    nsh_core::t!("run_tabs.debug_conflict").to_string(),
                ));
            }
            match &outcome.debug_session {
                Some(Ok(_)) => Some(ChildOutcome::Finished),
                Some(Err(error)) => Some(ChildOutcome::Failed(error.clone())),
                None => Some(ChildOutcome::Failed(
                    nsh_core::t!("status.run_aborted").to_string(),
                )),
            }
        }
    }
}

/// Advance the compound plan on the UI thread after a child job finishes.
pub(super) fn tick() {
    loop {
        let Some(plan) = state().with_untracked(|s| s.compound.plan.clone()) else {
            return;
        };
        if let Some(outcome) = plan.outcome {
            let child = plan
                .current
                .as_ref()
                .map(|current| current.name.clone())
                .unwrap_or_default();
            match outcome {
                ChildOutcome::Finished => {
                    state().update(|s| {
                        if let Some(plan) = s.compound.plan.as_mut() {
                            plan.outcome = None;
                            plan.current = None;
                        }
                    });
                    continue;
                }
                ChildOutcome::Cancelled => {
                    let message =
                        nsh_core::t!("run_config.compound_stopped", name = plan.root.clone())
                            .to_string();
                    state().update(|s| {
                        s.compound.clear();
                        push_log(s, format!("[compound] {message}"));
                    });
                    return;
                }
                ChildOutcome::Failed(error) => {
                    state().update(|s| s.compound.clear());
                    report_child_failure(&plan.root, &child, &error);
                    return;
                }
            }
        }
        if let Some(current) = &plan.current {
            let waiting = state().with_untracked(|s| s.job.is_some()) || super::arkui_x::running();
            if waiting {
                return;
            }
            let error = nsh_core::t!("status.task_lost").to_string();
            state().update(|s| s.compound.clear());
            report_child_failure(&plan.root, &current.name, &error);
            return;
        }
        let Some(next) = plan.steps.front().cloned() else {
            state().update(|s| s.compound.clear());
            return;
        };
        state().update(|s| {
            if let Some(plan) = s.compound.plan.as_mut() {
                plan.steps.pop_front();
                plan.current = Some(Current {
                    name: next.name.clone(),
                });
                plan.outcome = None;
            }
        });
        if let Err(error) = dispatch(&next) {
            state().update(|s| s.compound.clear());
            report_child_failure(&plan.root, &next.name, &error);
            return;
        }
        if !super::build_busy() && !super::arkui_x::running() {
            let error = nsh_core::t!("status.task_lost").to_string();
            state().update(|s| s.compound.clear());
            report_child_failure(&plan.root, &next.name, &error);
            return;
        }
        return;
    }
}
