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

pub(crate) fn artifact_supported(path: Option<&Path>) -> bool {
    path.is_some_and(is_package)
}

pub(crate) fn unsupported_artifact_reason(path: &Path) -> Option<String> {
    if is_package(path) {
        return None;
    }
    Some(
        match path
            .extension()
            .and_then(|e| e.to_str())
            .filter(|e| !e.is_empty())
        {
            Some(ext) => {
                let format = format!(".{ext}");
                nsh_core::t!("analysis.unsupported_format", format = format)
            }
            None => nsh_core::t!("analysis.unsupported_artifact"),
        },
    )
}

#[cfg(test)]
pub(crate) fn record_for_test(report: &BuildReport) {
    state().update(|s| s.analysis.record(report));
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
    if let Some(reason) = unsupported_artifact_reason(&path) {
        log::warn!("{reason}");
        set_status_custom(reason);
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

    #[nsh_core::prelude::component]
    fn VerifyArtifactSupportAndFeedback() -> impl nsh_core::prelude::IntoElement {
        use nsh_core::prelude::*;
        use open_deveco_core::{BuildArtifact, BuildTarget, arkui_x::ArkUiXTarget};

        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::LanguageOption::En);
        let root = std::env::temp_dir().join("open-deveco-analysis-test");

        for (name, target) in [
            ("entry.hap", BuildTarget::Hap),
            ("shared.HSP", BuildTarget::Hsp),
            ("lib.har", BuildTarget::Har),
            ("release.app", BuildTarget::App),
            ("patch.hqf", BuildTarget::Hap),
        ] {
            let path = root.join(name);
            assert!(is_package(&path), "{name}");
            assert!(artifact_supported(Some(&path)), "{name}");
            assert_eq!(unsupported_artifact_reason(&path), None, "{name}");

            record_for_test(&BuildReport {
                success: true,
                artifact: Some(BuildArtifact {
                    target,
                    output_path: path.clone(),
                    signed: false,
                }),
                ..Default::default()
            });
            assert_eq!(artifact().as_deref(), Some(path.as_path()));
            assert!(artifact_supported(artifact().as_deref()));

            open_package(path.clone());
            let active = state()
                .with_untracked(|s| s.active_file_index.and_then(|i| s.files.get(i).cloned()));
            assert_eq!(
                active.as_ref().map(|f| f.full_path.as_path()),
                Some(path.as_path())
            );
        }

        assert!(!artifact_supported(None));
        let before_files = state().with_untracked(|s| s.files.len());
        for (name, target) in [
            (
                "app-debug.apk",
                BuildTarget::ArkUiX(ArkUiXTarget::AndroidApk),
            ),
            (
                "app-release.aab",
                BuildTarget::ArkUiX(ArkUiXTarget::AndroidAab),
            ),
            (
                "ArkUI.framework",
                BuildTarget::ArkUiX(ArkUiXTarget::IosFramework),
            ),
        ] {
            let path = root.join(name);
            assert!(!is_package(&path), "{name}");
            assert!(!artifact_supported(Some(&path)), "{name}");
            let reason = unsupported_artifact_reason(&path).expect("unsupported reason");
            assert!(
                reason.contains(path.extension().unwrap().to_str().unwrap()),
                "{reason}"
            );

            record_for_test(&BuildReport {
                success: true,
                artifact: Some(BuildArtifact {
                    target,
                    output_path: path.clone(),
                    signed: false,
                }),
                ..Default::default()
            });
            assert_eq!(artifact().as_deref(), Some(path.as_path()));
            assert!(!artifact_supported(artifact().as_deref()));

            open_package(path);
            assert_eq!(state().with_untracked(|s| s.files.len()), before_files);
            let msg = status_message();
            assert!(msg.contains("unsupported"), "status={msg}");
        }

        let no_ext = root.join("artifact");
        let reason = unsupported_artifact_reason(&no_ext).expect("no-ext reason");
        assert!(reason.contains(".hap"), "{reason}");

        nsh_core::prelude::view()
            .size_full()
            .child(nsh_core::prelude::text("analysis-support-ok"))
    }

    #[test]
    fn unsupported_arkui_x_artifacts_are_rejected_with_feedback_while_packages_open()
    -> Result<(), String> {
        let mut cfg = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<
            VerifyArtifactSupportAndFeedback,
        >());
        cfg.viewport =
            nsh_engine::Size::new(nsh_core::prelude::px(600.), nsh_core::prelude::px(400.));
        let mut ui = nsh_testing::Headless::start(cfg).unwrap();
        ui.wait_for("analysis-support-ok")
    }
}
