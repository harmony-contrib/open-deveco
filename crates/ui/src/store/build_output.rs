//! The selected tab is independent of the job owning the output stream.
use super::*;
use open_deveco_core::{BuildRequest, BuildTaskTiming, HvigorTask, LanguageBuildAction};
use std::{collections::VecDeque, sync::Arc};

const MAX_LINES: usize = 10_000;

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub(crate) enum Page {
    #[default]
    Build,
    Sync,
    Tools,
}

#[derive(Clone)]
pub(super) enum Rerun {
    Sync,
    Task(Arc<BuildRequest>),
    Hvigor(HvigorTask),
    Daemon(open_deveco_core::HvigorDaemon),
    Refresh,
    RefreshCpp(native::NativeProject),
    Native(native::NativeProject, LanguageBuildAction),
}

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub(crate) enum Status {
    #[default]
    Idle,
    Running,
    Success,
    Failed,
    Cancelled,
}

#[derive(Clone, Default, PartialEq, Eq)]
pub(crate) struct Summary {
    pub status: Status,
    pub elapsed_ms: Option<u64>,
    pub tasks: Vec<BuildTaskTiming>,
    pub diagnostics: Vec<Diagnostic>,
    pub sync: Option<open_deveco_core::BuildSyncReport>,
}

#[derive(Clone, Default)]
struct Output {
    open: bool,
    rerun: Option<Rerun>,
    summary: Arc<Summary>,
    lines: VecDeque<SharedString>,
    // A completed report is a fallback only for services that did not stream.
    streamed: bool,
    version: u64,
}

impl Output {
    fn push(&mut self, line: SharedString) {
        if self.lines.len() == MAX_LINES {
            self.lines.pop_front();
        }
        self.lines.push_back(line);
        self.version += 1;
    }
}

#[derive(Clone, Default)]
pub(super) struct Outputs {
    selected: Page,
    build: Output,
    sync: Output,
    tools: Output,
    history: VecDeque<(String, Arc<Summary>, VecDeque<SharedString>)>,
    revision: u64,
}

impl Outputs {
    fn get(&self, page: Page) -> &Output {
        match page {
            Page::Build => &self.build,
            Page::Sync => &self.sync,
            Page::Tools => &self.tools,
        }
    }

    fn get_mut(&mut self, page: Page) -> &mut Output {
        match page {
            Page::Build => &mut self.build,
            Page::Sync => &mut self.sync,
            Page::Tools => &mut self.tools,
        }
    }

    fn receiving(&mut self) -> &mut Output {
        if self.sync.summary.status == Status::Running {
            &mut self.sync
        } else {
            &mut self.build
        }
    }

    pub(super) fn push(&mut self, line: SharedString) {
        self.receiving().push(line);
    }

    pub(super) fn stream(&mut self, lines: Vec<String>) {
        let out = self.receiving();
        for line in lines {
            out.streamed = true;
            out.push(line.into());
        }
    }

    pub(super) fn finish_native(
        &mut self,
        success: bool,
        cancelled: bool,
        diagnostics: &[Diagnostic],
    ) {
        self.finish(success, cancelled, None);
        Arc::make_mut(&mut self.build.summary).diagnostics = diagnostics.to_vec();
    }

    pub(super) fn hvigor_reruns(&self) -> Vec<HvigorTask> {
        [Page::Build, Page::Sync, Page::Tools]
            .into_iter()
            .filter_map(|page| match &self.get(page).rerun {
                Some(Rerun::Hvigor(task)) => Some(task.clone()),
                _ => None,
            })
            .collect()
    }

    pub(super) fn clear_hvigor_reruns(&mut self, stale: &[HvigorTask]) -> bool {
        let mut cleared = false;
        for page in [Page::Build, Page::Sync, Page::Tools] {
            let stale_page = matches!(
                &self.get(page).rerun,
                Some(Rerun::Hvigor(task)) if stale.contains(task)
            );
            if stale_page {
                self.get_mut(page).rerun = None;
                cleared = true;
            }
        }
        cleared
    }

    pub(super) fn finish(&mut self, success: bool, cancelled: bool, report: Option<&BuildReport>) {
        let out = self.receiving();
        let mut result = Summary {
            status: if cancelled {
                Status::Cancelled
            } else if success {
                Status::Success
            } else {
                Status::Failed
            },
            ..Default::default()
        };
        if let Some(rep) = report {
            result.elapsed_ms = Some(rep.elapsed_ms);
            result.diagnostics.clone_from(&rep.diagnostics);
            result.sync = rep.sync.clone();
            result.tasks = rep
                .task_timings
                .iter()
                .filter(|t| !t.nested)
                .cloned()
                .collect();
            if !out.streamed {
                for line in rep
                    .logs
                    .iter()
                    .skip(rep.logs.len().saturating_sub(MAX_LINES))
                {
                    out.push(line.clone().into());
                }
            }
        }
        out.summary = Arc::new(result);
    }
}

pub(crate) fn history() -> Vec<(usize, String, Status, Option<u64>)> {
    state().with(|s| {
        s.output
            .history
            .iter()
            .enumerate()
            .map(|(i, (label, summary, _))| (i, label.clone(), summary.status, summary.elapsed_ms))
            .collect()
    })
}

pub(crate) fn restore_history(index: usize) {
    state().update(|s| {
        if let Some((_, summary, lines)) = s.output.history.get(index).cloned() {
            s.output.build.summary = summary;
            s.output.build.lines = lines;
            s.output.build.version += 1;
            s.output.selected = Page::Build;
        }
    });
}

pub(super) fn begin(s: &mut IdeState, rerun: Option<Rerun>, activation: OutputActivation) {
    let page = if matches!(rerun, Some(Rerun::Sync)) {
        Page::Sync
    } else {
        Page::Build
    };
    let output = &mut s.output;
    if page == Page::Build && output.build.summary.status != Status::Idle {
        let label = format!(
            "#{} · {:?}",
            output.history.len() + 1,
            output.build.summary.status
        );
        if output.history.len() == 10 {
            output.history.pop_back();
        }
        output.history.push_front((
            label,
            output.build.summary.clone(),
            output.build.lines.clone(),
        ));
    }
    output.revision += 1;
    *output.get_mut(page) = Output {
        open: true,
        rerun,
        summary: Arc::new(Summary {
            status: Status::Running,
            ..Default::default()
        }),
        ..Default::default()
    };
    if activation.show() {
        output.selected = page;
        s.analysis.select_output();
        s.reveal_output(BottomTab::BuildOutput, activation);
    }
}

pub(super) fn append_tool(
    s: &mut IdeState,
    lines: impl IntoIterator<Item = String>,
    activate: bool,
) {
    let output = &mut s.output.tools;
    output.open = true;
    for line in lines {
        output.push(line.into());
    }
    if activate {
        s.output.selected = Page::Tools;
        s.analysis.select_output();
        s.open_tool(BottomTab::BuildOutput);
    }
}

pub(crate) fn selected() -> Page {
    state().with(|s| s.output.selected)
}

pub(crate) fn revision() -> u64 {
    state().with(|s| s.output.revision)
}

pub(crate) fn opened(page: Page) -> bool {
    let fallback = page == Page::Build && !analysis::visible();
    state().with(|s| s.output.get(page).open || (fallback && !s.output.sync.open))
}

/// Tabs offered by the Build tool window, in header order.
pub(crate) fn tab_count() -> usize {
    let analysis_visible = analysis::visible();
    let pages = state().with(|s| {
        [Page::Sync, Page::Build, Page::Tools]
            .into_iter()
            .filter(|&page| {
                let fallback = page == Page::Build && !analysis_visible;
                s.output.get(page).open || (fallback && !s.output.sync.open)
            })
            .count()
    });
    pages + usize::from(analysis::opened())
}

pub(crate) fn select(page: Page) {
    state().update(|s| {
        s.output.selected = page;
        s.analysis.select_output();
    })
}

pub(crate) fn close(page: Page) {
    state().update(|s| {
        if s.output.get(page).summary.status == Status::Running {
            return;
        }
        reset_page(s, page);
    })
}

/// Close a tab after the user explicitly confirmed the running job warning.
pub(crate) fn force_close(page: Page) {
    state().update(|s| reset_page(s, page))
}

fn reset_page(s: &mut IdeState, page: Page) {
    *s.output.get_mut(page) = Output::default();
    if s.output.selected == page {
        s.output.selected = if s.output.sync.open {
            Page::Sync
        } else {
            Page::Build
        };
    }
}

pub(crate) fn summary(page: Page) -> Arc<Summary> {
    state().with(|s| s.output.get(page).summary.clone())
}

pub(crate) fn version(page: Page) -> u64 {
    state().with(|s| s.output.get(page).version)
}

pub(crate) fn lines(page: Page) -> Vec<SharedString> {
    state().with(|s| s.output.get(page).lines.iter().cloned().collect())
}

pub(crate) fn clear(page: Page) {
    state().update(|s| {
        let out = s.output.get_mut(page);
        out.lines.clear();
        out.version += 1;
        out.streamed = true;
    });
}

pub(crate) fn can_rerun() -> bool {
    state().with(|s| {
        s.activity().is_none()
            && s.output
                .get(s.output.selected)
                .rerun
                .as_ref()
                .is_some_and(|rerun| match rerun {
                    Rerun::Hvigor(task) => {
                        let active = configurations::active(s);
                        super::hvigor::task_applies_to(&s.project, &active.product_name, task)
                    }
                    _ => true,
                })
    })
}

pub(crate) fn rerun() {
    let action = state().with_untracked(|s| s.output.get(s.output.selected).rerun.clone());
    match action {
        Some(Rerun::Sync) => trigger_sync(),
        Some(Rerun::Task(req)) => build::start_request(req),
        Some(Rerun::Hvigor(task)) => hvigor::run(task),
        Some(Rerun::Daemon(action)) => hvigor::daemon(action),
        Some(Rerun::RefreshCpp(project)) => native::refresh(&project),
        Some(Rerun::Refresh) => hvigor::refresh(),
        Some(Rerun::Native(project, action)) => native::start(&project, action),
        None => {}
    }
}

#[cfg(test)]
pub(crate) fn test_start_running_sync() {
    state().update(|s| begin(s, Some(Rerun::Sync), OutputActivation::Show));
}

#[cfg(test)]
mod tests;
