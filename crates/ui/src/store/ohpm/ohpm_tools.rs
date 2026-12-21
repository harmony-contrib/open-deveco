//! Project-scoped package tool drafts. Only an unchanged reviewed request can be executed.
use super::*;
use open_deveco_core::{
    BuildReport,
    ohpm::{Plan, Tool, ToolRequest},
};

#[derive(Clone, Default)]
pub(crate) struct Draft {
    pub visible: bool,
    pub selected: Option<Tool>,
    pub file: String,
    pub registry: String,
    pub tag: String,
    pub plan: Option<Plan>,
    pub output: Vec<String>,
    pub generation: u64,
}
impl Draft {
    pub fn tool(&self) -> Tool {
        self.selected.unwrap_or(Tool::Pack)
    }
}
pub(crate) fn draft() -> Signal<Draft> {
    crate::projects::local::<Draft>()
}
pub(crate) fn invalidate() {
    draft().update(|d| {
        d.generation = d.generation.wrapping_add(1);
        d.plan = None;
        d.output.clear()
    });
}
pub(crate) fn reset() {
    draft().update(|d| {
        *d = Draft {
            generation: d.generation.wrapping_add(1),
            ..Default::default()
        }
    })
}
pub(crate) fn select(tool: Tool) {
    if !ohpm_busy() {
        draft().update(|d| {
            *d = Draft {
                selected: Some(tool),
                visible: true,
                tag: "latest".into(),
                generation: d.generation.wrapping_add(1),
                ..Default::default()
            };
        })
    }
}
pub(crate) fn progress(lines: &[String]) {
    if let Some(line) = lines.last() {
        state().update(|s| s.ohpm_notice = Some(line.clone().into()));
        draft().update(|d| {
            if d.visible {
                d.output.extend(lines.iter().cloned());
                let excess = d.output.len().saturating_sub(100);
                d.output.drain(..excess);
            }
        });
    }
}
pub(crate) fn unavailable() -> bool {
    ohpm_busy()
        || build_busy()
        || pending_registry().is_some()
        || draft().with(|d| {
            (d.tool() != Tool::CacheClean && ohpm_active_module().is_none())
                || (matches!(d.tool(), Tool::Publish | Tool::Audit) && d.file.trim().is_empty())
                || (d.tool() == Tool::Publish
                    && (!d.registry.starts_with("https://") || d.tag.trim().is_empty()))
        })
}
fn request() -> ToolRequest {
    let root = current_project_root();
    let (cli, proxy) = state().with(|s| {
        (
            s.toolchain.ohpm_path.clone().map(PathBuf::from),
            super::proxy(s),
        )
    });
    let module = ohpm_active_module()
        .map(|m| m.package_dir)
        .unwrap_or_else(|| root.clone());
    draft().with_untracked(|d| ToolRequest {
        workspace: root,
        module,
        tool: d.tool(),
        file: (!d.file.trim().is_empty()).then(|| d.file.trim().into()),
        registry: (d.tool() == Tool::Publish).then(|| d.registry.trim().to_owned()),
        tag: d.tag.trim().to_owned(),
        proxy,
        cli,
    })
}
pub(crate) fn notice(message: String) {
    state().update(|s| {
        s.ohpm_notice = Some(message.clone().into());
        s.status_message = StatusText::Custom(message.into());
    })
}

enum Outcome {
    Review(Plan),
    Finished(BuildReport),
}

pub(crate) fn submit(confirm: bool) {
    if unavailable() {
        return;
    }
    let req = request();
    if req.tool != Tool::CacheClean
        && has_dirty_path(|path| {
            path.starts_with(&req.module)
                || path == req.workspace.join(".ohpmrc")
                || path == req.workspace.join("oh-package.json5")
                || path == req.workspace.join("oh-package-lock.json5")
                || req.file.as_deref() == Some(path)
        })
    {
        notice(nsh_core::t!("ohpm_tools.dirty"));
        invalidate();
        return;
    }
    let plan = draft().with_untracked(|d| d.plan.clone());
    if confirm != plan.is_some() || plan.as_ref().is_some_and(|p| p.request != req) {
        notice(nsh_core::t!("ohpm_tools.changed"));
        invalidate();
        return;
    }
    // Dismissing the review removes its button and the associated owner.
    // Start the job under the initiating project before dropping that owner.
    let generation = draft().with_untracked(|d| d.generation.wrapping_add(1));
    let job = execution::Job::new(Activity::Packages);
    let token = job.token();
    let gate = token.clone();
    let build = app_services().build;
    let service = build.clone();
    let task = req.clone();
    state().update(|s| {
        s.ohpm_busy = true;
        s.job = Some(job)
    });
    notice(if confirm {
        nsh_core::t!("status.package_progress")
    } else {
        nsh_core::t!("ohpm_tools.checking")
    });
    crate::plugins::background_task(
        move |_| {
            token.check().map_err(|e| e.to_string())?;
            if let Some(plan) = plan {
                service.run_ohpm_tool(&plan).map(Outcome::Finished)
            } else {
                service.prepare_ohpm_tool(&task).map(Outcome::Review)
            }
            .map_err(|e| e.to_string())
        },
        move |result| {
            if !gate.owns_job() || req.workspace != current_project_root() {
                return;
            }
            let lines = build.drain_output();
            progress(&lines);
            state().update(|s| {
                for line in lines {
                    push_log(s, line);
                }
                s.job = None;
                s.ohpm_busy = false;
            });
            let current = draft().with_untracked(|d| d.visible && d.generation == generation)
                && req == request();
            match result {
                Ok(Outcome::Review(plan)) if current && !gate.requested() => {
                    draft().update(|d| d.plan = Some(plan));
                    notice(nsh_core::t!("ohpm_tools.reviewed"));
                }
                Ok(Outcome::Review(_)) => notice(nsh_core::t!("ohpm_tools.changed")),
                Ok(Outcome::Finished(report)) => {
                    if current {
                        draft().update(|d| d.output.extend(report.logs.clone()));
                    }
                    let message = if report.success {
                        nsh_core::t!("ohpm_tools.done")
                    } else {
                        nsh_core::t!("ohpm_tools.findings")
                    };
                    state().update(|s| {
                        for line in report.logs {
                            push_log(s, line);
                        }
                    });
                    notices::job(report.success, false, message.clone().into());
                    notice(message);
                    if req.tool == Tool::Frozen {
                        refresh_ohpm_modules();
                    }
                }
                Err(err) => {
                    notices::job(false, gate.requested(), err.clone().into());
                    notice(err);
                }
            }
        },
    );
    invalidate();
}
