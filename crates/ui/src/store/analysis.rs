use super::*;
use nsh_core::file_dialog::{FileFilter, OpenDialog};
use open_deveco_core::{BuildAnalysis, BuildOutcome};
use std::{path::Path, sync::Arc};

#[derive(Clone, Default)]
pub(super) struct History {
    live: Vec<Arc<BuildAnalysis>>,
    selected: bool,
    open: bool,
}

impl History {
    pub(super) fn select_output(&mut self) {
        self.selected = false;
    }

    pub(super) fn record(&mut self, report: &BuildReport) {
        let artifact = report.artifact.as_ref().map(|a| a.output_path.clone());
        let name = artifact
            .as_ref()
            .and_then(|p| p.file_name())
            .map(|n| n.to_string_lossy().into_owned())
            .or_else(|| report.task_timings.last().map(|t| t.task.clone()))
            .unwrap_or_else(|| nsh_core::t!("tabs.build").to_string());
        self.live.insert(
            0,
            Arc::new(BuildAnalysis {
                name,
                artifact,
                elapsed_ms: report.elapsed_ms,
                outcome: BuildOutcome::from_success(report.success),
                tasks: report.task_timings.clone(),
                logs: report
                    .logs
                    .iter()
                    .take(5000)
                    .map(|line| {
                        let lower = line.to_ascii_lowercase();
                        let level = if lower.contains("error") {
                            "error"
                        } else if lower.contains("warn") {
                            "warn"
                        } else if lower.contains("debug") {
                            "debug"
                        } else {
                            "info"
                        };
                        (level.into(), line.chars().take(1024).collect())
                    })
                    .collect(),
                ..Default::default()
            }),
        );
        self.live.truncate(20);
    }
}
pub(crate) fn history() -> Vec<Arc<BuildAnalysis>> {
    state().with(|s| s.analysis.live.clone())
}
pub(crate) fn artifact() -> Option<PathBuf> {
    state().with(|s| s.analysis.live.first().and_then(|a| a.artifact.clone()))
}
pub(crate) fn visible() -> bool {
    state().with(|s| s.analysis.selected)
}
pub(crate) fn opened() -> bool {
    state().with(|s| s.analysis.open)
}
pub(crate) fn hide(close: bool) {
    state().update(|s| {
        s.analysis.selected = false;
        if close {
            s.analysis.open = false;
        }
    })
}
pub(crate) fn show() {
    state().update(|s| {
        s.analysis.selected = true;
        s.analysis.open = true;
        s.open_tool(BottomTab::BuildOutput);
    });
}

pub(crate) fn is_package(path: &Path) -> bool {
    path.extension().and_then(|e| e.to_str()).is_some_and(|e| {
        ["hap", "hsp", "har", "app", "hqf"]
            .iter()
            .any(|x| e.eq_ignore_ascii_case(x))
    })
}

pub(crate) fn choose_package() {
    let root = current_project_root();
    crate::plugins::app_owner().run(move || {
        spawn(async move {
            let dialog = OpenDialog::files()
                .title(nsh_core::t!("analysis.package"))
                .filter(FileFilter::new(
                    "HAP / HSP / HAR / APP / HQF",
                    ["hap", "hsp", "har", "app", "hqf"],
                ));
            let result = pick_paths(dialog).await;
            if root != current_project_root() {
                return;
            }
            match result {
                Ok(Some(paths)) => {
                    if let Some(path) = paths.into_iter().next() {
                        open_package(path)
                    }
                }
                Ok(None) => {}
                Err(e) => {
                    state().update(|s| s.status_message = StatusText::Custom(e.to_string().into()))
                }
            }
        });
    });
}

pub(crate) fn open_package(path: PathBuf) {
    if !is_package(&path) {
        return;
    }
    let idx = state()
        .with_untracked(|s| s.files.iter().position(|f| f.full_path == path))
        .unwrap_or_else(|| {
            let idx = state().with_untracked(|s| s.files.len());
            state().update(|s| {
                let display_name = path
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned();
                let rel = path
                    .strip_prefix(&s.project.root)
                    .unwrap_or(&path)
                    .to_string_lossy()
                    .replace('\\', "/");
                s.files.push(FileEntry {
                    full_path: path,
                    path: rel.into(),
                    display_name: display_name.into(),
                    language: LanguageId::PlainText,
                    content: None,
                    dirty: false,
                    pinned: false,
                });
            });
            idx
        });
    select_file(idx);
}

#[cfg(test)]
mod tests {
    use super::*;
    use open_deveco_core::{BuildTaskStatus, BuildTaskTiming};
    #[test]
    fn hqf_routes_to_the_package_editor_only_for_a_complete_extension() {
        assert!(is_package(Path::new("feature.HQF")));
        assert!(!is_package(Path::new("feature.hqf.json")));
    }

    #[test]
    fn recorded_live_builds_preserve_explicit_outcomes() {
        let mut history = History::default();
        history.record(&BuildReport {
            success: true,
            elapsed_ms: 120,
            task_timings: vec![BuildTaskTiming {
                task: "assembleHap".into(),
                elapsed_ms: 120,
                ..Default::default()
            }],
            ..Default::default()
        });
        history.record(&BuildReport {
            success: false,
            elapsed_ms: 45,
            task_timings: vec![BuildTaskTiming {
                task: "assembleHap".into(),
                elapsed_ms: 45,
                state: BuildTaskStatus::Failed,
                ..Default::default()
            }],
            ..Default::default()
        });
        assert_eq!(history.live.len(), 2);
        assert_eq!(history.live[0].outcome, BuildOutcome::Failed);
        assert_eq!(history.live[1].outcome, BuildOutcome::Succeeded);
    }
}
