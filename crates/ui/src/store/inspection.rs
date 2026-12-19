//! Workspace reports stay separate from active editor and build diagnostics.
use super::{
    BottomTab, active_file_snapshot, app_services, requests::Query, set_status_custom, state,
};
use nsh_core::{file_dialog::SaveDialog, prelude::*};
use open_deveco_core::{Diagnostic, LanguageId, TextEdit};
use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
    sync::Arc,
};

#[derive(Clone, Default)]
pub(crate) struct Report {
    pub workspace: bool,
    pub busy: bool,
    pub items: Option<Arc<Vec<Diagnostic>>>,
    pub error: Option<String>,
}
pub(crate) fn report() -> Signal<Report> {
    global::<Report>()
}

pub(super) fn reset() {
    Query::Inspection.cancel();
    Query::FixDocument.cancel();
    report().set(Report::default());
}

pub(crate) fn show_current() {
    report().update(|s| s.workspace = false);
}
pub(crate) fn show_workspace() {
    if report().with_untracked(|s| s.items.is_none() && !s.busy) {
        start();
    } else {
        report().update(|s| s.workspace = true);
    }
}
pub(crate) fn start() {
    state().update(|s| {
        s.show_bottom_panel = true;
        s.active_bottom_tab = BottomTab::Problems;
    });
    report().update(|s| s.workspace = true);
    scan();
}
pub(super) fn changed() {
    if report().with_untracked(|s| s.workspace || s.busy || s.items.is_some()) {
        scan();
    }
}
pub(crate) fn stop() {
    Query::Inspection.cancel();
    report().update(|s| {
        s.busy = false;
        s.error = Some(nsh_core::t!("inspection.stopped").to_string());
    });
}

fn scan() {
    let lsp = app_services().lsp;
    let roots = state().with_untracked(|s| {
        if s.folders.is_empty() {
            vec![s.project.root.clone()]
        } else {
            s.folders.clone()
        }
    });
    report().update(|s| {
        s.busy = true;
        s.error = None;
    });
    Query::Inspection.schedule(
        move |_, ticket| {
            let mut rows = Vec::new();
            for root in roots {
                if ticket.cancelled() {
                    break;
                }
                rows.extend(lsp.lint_workspace(&root).map_err(|e| e.to_string())?);
            }
            rows.sort_by(|a, b| {
                (&a.file, a.line, a.column, &a.code).cmp(&(&b.file, b.line, b.column, &b.code))
            });
            rows.dedup();
            Ok(rows)
        },
        |reply| {
            report().update(|s| {
                s.busy = false;
                match reply {
                    Ok(rows) => s.items = Some(Arc::new(rows)),
                    Err(e) => {
                        s.items = None;
                        s.error = Some(e);
                    }
                }
            })
        },
    );
}

pub(crate) fn fixable(path: &Path) -> bool {
    matches!(
        LanguageId::builtin(path),
        Some(LanguageId::ArkTs | LanguageId::TypeScript)
    ) || (matches!(
        path.extension().and_then(|s| s.to_str()),
        Some("json" | "json5")
    ) && path.parent().is_some_and(|p| p.ends_with("element"))
        && path
            .ancestors()
            .nth(3)
            .is_some_and(|p| p.ends_with("resources")))
}
pub(crate) fn fix_file(path: &Path) {
    super::open_tab_by_path(path);
    if active_file_snapshot().is_some_and(|(active, _)| active == path) {
        fix_current();
    }
}

pub(crate) fn fix_current() {
    if let Some((path, _)) = active_file_snapshot()
        && fixable(&path)
    {
        fix([path].into());
    }
}

pub(crate) fn fix_project() {
    let files = report().with_untracked(|r| {
        r.items
            .iter()
            .flat_map(|ds| ds.iter())
            .filter(|d| fixable(&d.file))
            .map(|d| d.file.clone())
            .collect()
    });
    fix(files);
}

struct Input {
    path: PathBuf,
    index: usize,
    text: Option<SharedString>,
    dirty: bool,
    open: bool,
}

fn fix(files: BTreeSet<PathBuf>) {
    let services = app_services();
    let inputs = state().with_untracked(|s| {
        s.files
            .iter()
            .enumerate()
            .filter(|(_, file)| files.contains(&file.full_path))
            .map(|(index, file)| Input {
                path: file.full_path.clone(),
                index,
                text: file.content.clone(),
                dirty: file.dirty,
                open: s.open_tabs.contains(&index),
            })
            .collect::<Vec<_>>()
    });
    if inputs.len() != files.len() {
        set_status_custom(nsh_core::t!("inspection.changed").to_string());
        return;
    }
    Query::FixDocument.schedule(
        move |_, ticket| {
            let mut changes = Vec::new();
            let mut count = 0;
            for input in inputs {
                if ticket.cancelled() {
                    break;
                }
                let before = match input.text {
                    Some(text) => text,
                    None => SharedString::from(
                        services
                            .project
                            .read_project_file(&input.path)
                            .map_err(|e| e.to_string())?,
                    ),
                };
                let edits = services
                    .lsp
                    .fix_document(&input.path, &before)
                    .map_err(|e| e.to_string())?;
                if edits.is_empty() {
                    continue;
                }
                count += edits.len();
                let after = TextEdit::apply_all(&before, &edits).map_err(|e| e.to_string())?;
                changes.push(super::lsp::PluginBuffer {
                    index: input.index,
                    path: input.path,
                    before,
                    after: after.into(),
                    was_dirty: input.dirty,
                    after_dirty: true,
                    was_open: input.open,
                });
            }
            Ok((changes, count))
        },
        |result| match result {
            Ok((_, 0)) => set_status_custom(nsh_core::t!("inspection.no_fixes").to_string()),
            Ok((changes, n)) => {
                if super::lsp::apply_inspection(changes) {
                    set_status_custom(format!("{} · {n}", nsh_core::t!("inspection.applied")));
                } else {
                    set_status_custom(nsh_core::t!("inspection.changed").to_string());
                }
            }
            Err(e) => set_status_custom(format!(
                "{} · {e}",
                nsh_core::t!("status.code_action_failed")
            )),
        },
    );
}

pub(crate) fn rows() -> Arc<Vec<Diagnostic>> {
    report().with(|r| {
        if r.workspace {
            r.items.clone().unwrap_or_default()
        } else {
            Arc::new(super::diagnostics())
        }
    })
}

pub(crate) fn export() {
    let rows = rows();
    let root = super::current_project_root();
    let project = app_services().project;
    spawn(async move {
        let dialog = SaveDialog::new()
            .file_name("inspection-report.json")
            .directory(root.clone())
            .title(nsh_core::t!("inspection.export"));
        match pick_save_path(dialog).await {
            Ok(Some(file)) => crate::plugins::background_task(
                move |_| {
                    let json = serialize(&root, &rows)?;
                    project
                        .write_project_file(&file, &json)
                        .map_err(|e| e.to_string())?;
                    Ok(file)
                },
                |result| match result {
                    Ok(path) => set_status_custom(format!(
                        "{} · {}",
                        nsh_core::t!("inspection.exported"),
                        path.display()
                    )),
                    Err(e) => set_status_custom(format!(
                        "{} · {e}",
                        nsh_core::t!("status.save_file_failed")
                    )),
                },
            ),
            Ok(None) => {}
            Err(e) => set_status_custom(e),
        }
    });
}

fn serialize(root: &Path, rows: &[Diagnostic]) -> Result<String, String> {
    let items = rows
        .iter()
        .map(|d| {
            let relative = d.file.strip_prefix(root).unwrap_or(&d.file);
            serde_json::json!({
                "file": relative.to_string_lossy(),
                "line": d.line,
                "column": d.column,
                "severity": format!("{:?}", d.severity).to_ascii_lowercase(),
                "rule": d.code,
                "message": d.message,
            })
        })
        .collect::<Vec<_>>();
    serde_json::to_string_pretty(&items).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        services::{app_services, set_app_services},
        store,
    };
    use nsh_testing::Headless;
    use open_deveco_core::{
        AppServices, CoreResult, DiagnosticSeverity, LspService, TextPosition, TextRange,
    };
    use std::time::Duration;

    struct Inspector;
    impl LspService for Inspector {
        fn name(&self) -> &'static str {
            "Inspections"
        }
        fn open_document(&self, _: &Path, _: LanguageId, _: &str) -> CoreResult<()> {
            Ok(())
        }
        fn format_document(&self, _: &Path, s: &str) -> CoreResult<String> {
            Ok(s.to_owned())
        }
        fn lint_document(&self, _: &Path, _: &str) -> CoreResult<Vec<Diagnostic>> {
            Ok(vec![])
        }
        fn lint_workspace(&self, root: &Path) -> CoreResult<Vec<Diagnostic>> {
            Ok([
                (
                    "active.ets",
                    "Avoid var",
                    "no-var",
                    DiagnosticSeverity::Error,
                ),
                (
                    "next.ets",
                    "Use a key",
                    "@arkui/foreach-key",
                    DiagnosticSeverity::Warning,
                ),
            ]
            .into_iter()
            .map(|(name, msg, rule, severity)| Diagnostic {
                file: root.join(name),
                line: 1,
                column: 1,
                severity,
                code: Some(rule.into()),
                message: msg.into(),
                range: None,
            })
            .collect())
        }
        fn code_actions(
            &self,
            path: &Path,
            _: &str,
            _: TextRange,
        ) -> CoreResult<Vec<open_deveco_core::CodeAction>> {
            Ok(vec![open_deveco_core::CodeAction {
                title: "Insert placeholder translation · label".into(),
                kind: Some("quickfix.i18n".into()),
                edit: Some(open_deveco_core::WorkspaceEdit {
                    file_edits: vec![open_deveco_core::FileEdit {
                        file: path.to_owned(),
                        edits: vec![TextEdit {
                            range: TextRange::default(),
                            new_text: "placeholder-".into(),
                        }],
                    }],
                    ..Default::default()
                }),
                is_preferred: true,
            }])
        }
        fn fix_document(&self, _: &Path, content: &str) -> CoreResult<Vec<TextEdit>> {
            Ok(if content == "abc" {
                vec![TextEdit {
                    range: TextRange {
                        start: TextPosition::default(),
                        end: TextPosition { line: 0, column: 3 },
                    },
                    new_text: "xyz".into(),
                }]
            } else {
                Vec::new()
            })
        }
    }

    struct Restore(AppServices);
    impl Drop for Restore {
        fn drop(&mut self) {
            set_app_services(self.0.clone());
        }
    }

    #[component]
    fn Screen() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        crate::plugins::initialize();
        store::seed_plugin_editor();
        state().update(|s| {
            s.project.root = "workspace".into();
            s.files[1].path = "next.ets".into();
            s.files[1].display_name = "next.ets".into();
            for f in &mut s.files {
                f.full_path = s.project.root.join(f.path.as_str());
            }
        });
        view()
            .size_full()
            .flex_col()
            .child(text(|| {
                state().with(|s| {
                    format!(
                        "Buffers {} {}",
                        s.files[0].content.as_deref().unwrap(),
                        s.files[1].content.as_deref().unwrap()
                    )
                })
            }))
            .child(text(|| {
                state().with(|s| format!("Active {}", s.active_file_index.unwrap()))
            }))
            .child(crate::panels::problems_panel())
    }

    #[test]
    fn project_report_filters_navigates_and_undoes_batch() -> Result<(), String> {
        let original = app_services();
        let _restore = Restore(original.clone());
        set_app_services(AppServices {
            lsp: Arc::new(Inspector),
            ..original
        });
        let mut ui = Headless::start(nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<
            Screen,
        >()))
        .unwrap();
        ui.wait_for("Buffers abc abc")?;
        ui.press("id:inspection.run")?;
        ui.wait_for("Avoid var")?;
        ui.wait_for("Use a key")?;
        ui.press("id:panels.sev_err")?;
        ui.wait_for_gone("Use a key", Duration::from_secs(2))?;
        ui.press("id:inspection.clear")?;
        ui.type_text("id:inspection.filter", "arkui")?;
        ui.wait_for_gone("Avoid var", Duration::from_secs(2))?;
        ui.press("Use a key")?;
        ui.wait_for("Active 1")?;
        ui.press("id:inspection.clear")?;
        ui.wait_for("Avoid var")?;
        ui.press("id:inspection.fix_project")?;
        ui.wait_for("Buffers xyz xyz")?;
        ui.press("id:inspection.undo")?;
        ui.wait_for("Buffers abc abc")
    }

    #[component]
    fn ResourceScreen() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        crate::plugins::initialize();
        store::seed_plugin_editor();
        let relative = "entry/src/main/resources/en_US/element/string.json";
        let file = Path::new("workspace").join(relative);
        state().update(|s| {
            s.project.root = "workspace".into();
            s.files[1].path = relative.into();
            s.files[1].full_path = file.clone();
            s.files[1].display_name = "string.json".into();
        });
        report().set(Report {
            workspace: true,
            items: Some(Arc::new(vec![Diagnostic {
                file,
                line: 1,
                column: 1,
                code: Some("@i18n/translation-not-provided".into()),
                message: "Translation not provided · en_US · string.label".into(),
                severity: DiagnosticSeverity::Warning,
                range: Some(TextRange::default()),
            }])),
            ..Default::default()
        });
        view()
            .size_full()
            .flex_col()
            .child(text(|| {
                state().with(|s| format!("Active {}", s.active_file_index.unwrap()))
            }))
            .child(text(|| {
                state()
                    .with(|s| format!("Resource buffer {}", s.files[1].content.as_deref().unwrap()))
            }))
            .child(crate::panels::problems_panel())
            .child(when(
                store::show_code_actions_modal,
                crate::modals::code_actions_modal,
            ))
    }

    #[test]
    fn resource_control_applies_a_quick_fix_refreshes_the_report_and_undoes() -> Result<(), String>
    {
        assert!(!fixable(Path::new("AppScope/app.json5")));
        assert!(fixable(Path::new(
            "entry/src/main/resources/ar/element/plural.json"
        )));
        let original = app_services();
        let _restore = Restore(original.clone());
        set_app_services(AppServices {
            lsp: Arc::new(Inspector),
            ..original
        });
        let mut ui = Headless::start(nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<
            ResourceScreen,
        >()))
        .unwrap();
        ui.wait_for("Translation not provided · en_US · string.label")?;
        ui.press("id:resource-check.quick")?;
        ui.wait_for("Active 1")?;
        ui.wait_for("Insert placeholder translation · label")?;
        ui.press("Insert placeholder translation · label")?;
        ui.wait_for("Resource buffer placeholder-abc")?;
        ui.wait_for_gone(
            "Translation not provided · en_US · string.label",
            Duration::from_secs(2),
        )?;
        ui.press("id:inspection.undo")?;
        ui.wait_for("Resource buffer abc")
    }

    #[test]
    fn exported_locations_are_project_relative() {
        let rows = Inspector.lint_workspace(Path::new("workspace")).unwrap();
        let json: serde_json::Value =
            serde_json::from_str(&serialize(Path::new("workspace"), &rows).unwrap()).unwrap();
        assert_eq!(json[0]["file"], "active.ets");
        assert_eq!(json[1]["rule"], "@arkui/foreach-key");
    }
}
