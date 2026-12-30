//! Workspace reports stay separate from active editor and build diagnostics.
pub(crate) mod linter;
use super::{
    BottomTab, active_file_snapshot, app_services, requests::Query, set_status_custom, state,
};
use nsh_core::{file_dialog::SaveDialog, prelude::*};
use open_deveco_core::{Diagnostic, DiagnosticSeverity, LanguageId, TextEdit, UnusedResource};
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
    pub unused: Arc<Vec<UnusedResource>>,
    pub pending: Vec<UnusedResource>,
    pub cleaning: bool,
    pub editor_actions: Vec<(usize, UnusedResource)>,
}
pub(crate) fn report() -> Signal<Report> {
    crate::projects::local::<Report>()
}

pub(super) fn reset() {
    linter::reset();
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
    state().update(|s| s.open_tool(BottomTab::Problems));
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
    let services = app_services();
    let primary = super::current_project_root();
    let saved = !super::has_dirty_path(|p| p.starts_with(&primary));
    let label = nsh_core::t!("inspection.unused").to_string();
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
            let mut unused = Vec::new();
            for root in roots {
                if ticket.cancelled() {
                    break;
                }
                rows.extend(
                    services
                        .lsp
                        .lint_workspace_with_progress(&root, &ticket)
                        .map_err(|e| e.to_string())?,
                );
                if saved && root == primary && !ticket.cancelled() {
                    unused = services
                        .project
                        .unused_resources_with_progress(&root, &ticket)
                        .map_err(|e| e.to_string())?;
                    rows.extend(unused.iter().map(|r| finding(r, &label)));
                }
            }
            rows.sort_by(|a, b| {
                (&a.file, a.line, a.column, &a.code).cmp(&(&b.file, b.line, b.column, &b.code))
            });
            rows.dedup();
            Ok((rows, unused))
        },
        |reply| {
            report().update(|s| {
                s.busy = false;
                match reply {
                    Ok((rows, unused)) => {
                        s.items = Some(Arc::new(rows));
                        s.unused = Arc::new(unused);
                    }
                    Err(e) => {
                        s.items = None;
                        s.unused = Arc::default();
                        s.error = Some(e);
                    }
                }
            })
        },
    );
}

pub(crate) fn fixable(path: &Path) -> bool {
    path.ends_with("module.json5")
        || matches!(
            LanguageId::builtin(path),
            Some(LanguageId::ArkTs | LanguageId::TypeScript | LanguageId::Cpp)
        )
        || (matches!(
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
    fix_batch(files, None);
}

fn fix_batch(
    files: BTreeSet<PathBuf>,
    selected: Option<std::collections::BTreeMap<PathBuf, Vec<Diagnostic>>>,
) {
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
    let linter_edit = selected.is_some();
    let query = if linter_edit {
        linter::results().update(|s| {
            s.busy = true;
            s.error = None
        });
        Query::CodeLinter
    } else {
        Query::FixDocument
    };
    query.schedule(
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
                let edits = if let Some(selected) = &selected {
                    services
                        .lsp
                        .fix_lint_findings(&input.path, &before, &selected[&input.path])
                } else {
                    services.lsp.fix_document(&input.path, &before)
                }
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
                    disk: false,
                });
            }
            Ok((changes, count))
        },
        move |result| {
            if linter_edit {
                linter::results().update(|s| s.busy = false);
            }
            match result {
                Ok((_, 0)) => set_status_custom(nsh_core::t!("inspection.no_fixes").to_string()),
                Ok((changes, n)) => {
                    if super::lsp::apply_inspection(changes) {
                        set_status_custom(format!("{} · {n}", nsh_core::t!("inspection.applied")));
                        if linter_edit {
                            linter::after_edit();
                        }
                    } else {
                        set_status_custom(nsh_core::t!("inspection.changed").to_string());
                    }
                }
                Err(e) => set_status_custom(format!(
                    "{} · {e}",
                    nsh_core::t!("status.code_action_failed")
                )),
            }
        },
    );
}

fn finding(resource: &UnusedResource, label: &str) -> Diagnostic {
    Diagnostic {
        file: resource.file.clone(),
        line: resource.line,
        column: 1,
        severity: DiagnosticSeverity::Warning,
        code: Some("ohos-unused-resource".into()),
        message: format!("{label} · {}.{}", resource.kind, resource.name),
        range: None,
    }
}

pub(crate) fn unused_entry(d: &Diagnostic) -> Option<UnusedResource> {
    if d.code.as_deref() != Some("ohos-unused-resource")
        || d.column != 1
        || d.range.is_some()
        || d.severity != DiagnosticSeverity::Warning
    {
        return None;
    }
    // The report may have started in a different locale. Match its stable
    // resource key and source location, never the translated display prefix.
    let (_, key) = d.message.rsplit_once(" · ")?;
    let (kind, name) = key.split_once('.')?;
    report().with_untracked(|s| {
        s.unused
            .iter()
            .find(|r| r.file == d.file && r.line == d.line && r.kind == kind && r.name == name)
            .cloned()
    })
}

pub(crate) fn prepare_cleanup(selected: Vec<UnusedResource>) {
    if selected.is_empty() {
        return;
    }
    state().update(|s| s.open_tool(BottomTab::Problems));
    report().update(|s| {
        if !s.cleaning {
            s.pending = selected
        }
    });
}
pub(crate) fn cancel_cleanup() {
    report().update(|s| s.pending.clear());
}

pub(crate) fn clean() {
    let root = super::current_project_root();
    if super::has_dirty_path(|p| p.starts_with(&root)) {
        set_status_custom(nsh_core::t!("inspection.save_first").to_string());
        return;
    }
    let rows = report().with_untracked(|s| s.pending.clone());
    if rows.is_empty() {
        return;
    }
    report().update(|s| {
        s.pending.clear();
        s.cleaning = true;
    });
    let original = root.clone();
    let project = app_services().project;
    let elements = rows
        .iter()
        .filter(|r| matches!(r.kind.as_str(), "string" | "color"))
        .map(|r| r.file.clone())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect::<Vec<_>>();
    crate::plugins::background_task(
        move |_| {
            project
                .clean_unused_resources(&root, &rows)
                .map_err(|e| e.to_string())
        },
        move |result| {
            if original != super::current_project_root() {
                return;
            }
            report().update(|s| s.cleaning = false);
            match result {
                Ok(backup) => {
                    super::files_written(&elements);
                    super::refresh_workspace_tree();
                    set_status_custom(format!(
                        "{} · {}",
                        nsh_core::t!("inspection.recovery"),
                        backup.display()
                    ));
                }
                Err(e) => {
                    set_status_custom(e);
                    scan();
                }
            }
        },
    );
}

pub(crate) fn rows() -> Arc<Vec<Diagnostic>> {
    report().with(|r| {
        if r.workspace {
            r.items.clone().unwrap_or_default()
        } else {
            let mut rows = super::diagnostics();
            if let Some((file, _)) = active_file_snapshot() {
                let label = nsh_core::t!("inspection.unused");
                rows.extend(
                    r.unused
                        .iter()
                        .filter(|r| r.file == file)
                        .map(|r| finding(r, &label)),
                );
            }
            Arc::new(rows)
        }
    })
}

pub(crate) fn export() {
    export_rows(rows(), None)
}

fn export_rows(rows: Arc<Vec<Diagnostic>>, format: Option<open_deveco_core::LintFormat>) {
    use open_deveco_core::LintFormat;
    let name = match format {
        Some(LintFormat::Html) => "inspection-report.html",
        Some(LintFormat::Checkstyle) => "checkstyle.xml",
        Some(LintFormat::Sarif) => "inspection-report.sarif",
        Some(LintFormat::Junit) => "junit.xml",
        None => "inspection-report.json",
    };
    let root = super::current_project_root();
    let services = app_services();
    let project = services.project;
    crate::plugins::app_owner().run(move || {
        spawn(async move {
            let dialog = SaveDialog::new()
                .file_name(name)
                .directory(root.clone())
                .title(nsh_core::t!("inspection.export"));
            match pick_save_path(dialog).await {
                Ok(Some(file)) => crate::plugins::background_task(
                    move |_| {
                        let text = match format {
                            Some(format) => services
                                .lsp
                                .export_lint(&root, &rows, format)
                                .map_err(|e| e.to_string())?,
                            None => serialize(&root, &rows)?,
                        };
                        project
                            .write_project_file(&file, &text)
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
        fn load_lint_rules(&self, _: &Path) -> CoreResult<Vec<open_deveco_core::LintRuleInfo>> {
            Ok([
                ("no-var", "ArkTS Recommended"),
                ("@arkui/foreach-key", "Performance"),
            ]
            .into_iter()
            .map(|(code, group)| open_deveco_core::LintRuleInfo {
                code: code.to_owned(),
                group: group.to_owned(),
                enabled: true,
                severity: DiagnosticSeverity::Warning,
                default_enabled: true,
                default_severity: DiagnosticSeverity::Warning,
                scopes: Vec::new(),
            })
            .collect())
        }
        fn fix_lint_findings(
            &self,
            path: &Path,
            content: &str,
            rows: &[Diagnostic],
        ) -> CoreResult<Vec<TextEdit>> {
            assert_eq!(rows.len(), 1);
            assert_eq!(rows[0].file, path);
            self.fix_document(path, content)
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
            .child(when(
                || !BottomTab::CodeLinter.visible(),
                crate::panels::problems_panel,
            ))
            .child(when(
                || BottomTab::CodeLinter.visible(),
                crate::panels::problems::linter::panel,
            ))
            .child(crate::controls::floating_context_menu_layer())
    }

    fn copy_finding(ui: &mut Headless, target: &str) -> Result<(), String> {
        ui.right_click(target)?;
        ui.press("Copy Message and Location")?;
        let file = Path::new("workspace").join("next.ets");
        let expected = format!("{}:1:1  Use a key", file.display());
        assert_eq!(ui.screen().clipboard(), Some(expected.as_str()));
        Ok(())
    }

    fn start_report() -> Headless {
        let mut cfg = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<Screen>());
        cfg.environment.os = nsh_core::platform::Os::MacOs;
        Headless::start(cfg).unwrap()
    }

    #[test]
    fn project_report_filters_navigates_and_undoes_batch() -> Result<(), String> {
        let original = app_services();
        let _restore = Restore(original.clone());
        set_app_services(AppServices {
            lsp: Arc::new(Inspector),
            ..original
        });
        let mut ui = start_report();
        ui.wait_for("Buffers abc abc")?;
        ui.press("id:inspection.run")?;
        ui.wait_for("Avoid var")?;
        ui.wait_for("Use a key")?;
        ui.press("id:panels.sev_err")?;
        ui.wait_for_gone("Use a key", Duration::from_secs(2))?;
        ui.press("id:inspection.clear")?;
        ui.type_text("id:inspection.filter", "arkui")?;
        ui.wait_for_gone("Avoid var", Duration::from_secs(2))?;
        copy_finding(&mut ui, "Use a key")?;
        ui.press("Use a key")?;
        ui.wait_for("Active 1")?;
        ui.press("id:inspection.clear")?;
        ui.wait_for("Avoid var")?;
        ui.press("id:inspection.fix_project")?;
        ui.wait_for("Buffers xyz xyz")?;
        ui.wait_for("id:inspection.undo")?;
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
            s.files[1].dirty = true;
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
            .child(when(store::showing_actions, crate::modals::actions_popup))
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
        ui.wait_for("id:editor-actions")?;
        ui.press_key("enter")?;
        ui.wait_for("Resource buffer placeholder-abc")?;
        ui.wait_for_gone(
            "Translation not provided · en_US · string.label",
            Duration::from_secs(2),
        )?;
        ui.press("id:inspection.undo")?;
        ui.wait_for("Resource buffer abc")
    }

    #[component]
    fn CleanupScreen() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        crate::plugins::initialize();
        store::seed_plugin_editor();
        let entries = ["old_caption", "old_label"]
            .into_iter()
            .enumerate()
            .map(|(i, name)| UnusedResource {
                file: "workspace/entry/src/main/resources/base/element/string.json".into(),
                line: i as u32 + 1,
                kind: "string".into(),
                name: name.into(),
                revision: [0; 32],
            })
            .collect::<Vec<_>>();
        let items = entries
            .iter()
            .map(|r| finding(r, &nsh_core::t!("inspection.unused")))
            .collect();
        report().set(Report {
            workspace: true,
            items: Some(Arc::new(items)),
            unused: Arc::new(entries),
            ..Report::default()
        });
        crate::panels::problems_panel()
    }
    #[test]
    fn resource_preview_obeys_filters_and_cancel_leaves_the_report_intact() -> Result<(), String> {
        let mut ui = Headless::start(nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<
            CleanupScreen,
        >()))
        .unwrap();
        ui.wait_for("Unused resource · string.old_label")?;
        ui.press("id:inspection.remove_all")?;
        ui.wait_for("Back up and remove these resources? Check for dynamic references first. (2)")?;
        ui.press("id:inspection.cancel_cleanup")?;
        ui.type_text("id:inspection.filter", "old_caption")?;
        ui.wait_for_gone("Unused resource · string.old_label", Duration::from_secs(2))?;
        ui.press("id:inspection.remove_all")?;
        ui.wait_for("Back up and remove these resources? Check for dynamic references first. (1)")?;
        ui.press("id:inspection.cancel_cleanup")?;
        ui.press("id:inspection.clear")?;
        ui.wait_for("Unused resource · string.old_label")
    }

    #[test]
    fn code_linter_search_description_and_jump_are_read_only() -> Result<(), String> {
        let original = app_services();
        let _restore = Restore(original.clone());
        set_app_services(AppServices {
            lsp: Arc::new(Inspector),
            ..original
        });
        let mut ui = start_report();
        ui.wait_for("Buffers abc abc")?;
        ui.press("id:inspection.linter")?;
        ui.wait_for("ArkTS Recommended")?;
        ui.press("id:linter.run")?;
        ui.wait_for("Defect Description")?;
        ui.wait_for("Avoid var")?;
        ui.type_text("id:linter.search", "use a key")?;
        ui.wait_for_gone("Avoid var", Duration::from_secs(2))?;
        ui.press("id:inspection.case")?;
        ui.wait_for("No problems match the filters")?;
        ui.press("id:linter.clear")?;
        ui.wait_for("Avoid var")?;
        ui.wait_for("@arkui/foreach-key")?;
        ui.press("@arkui/foreach-key")?;
        ui.wait_for("Active 1")?;
        ui.wait_for("Use a key")?;
        ui.wait_for("next.ets:1:1")?;
        copy_finding(&mut ui, "next.ets:1:1")?;
        ui.wait_for("Buffers abc abc")
    }

    #[test]
    fn code_linter_short_dock_keeps_setup_commands_in_view() -> Result<(), String> {
        let original = app_services();
        let _restore = Restore(original.clone());
        set_app_services(AppServices {
            lsp: Arc::new(Inspector),
            ..original
        });
        let mut cfg = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<Screen>());
        cfg.viewport = nsh_engine::Size::new(px(520.), px(180.));
        let mut ui = Headless::start(cfg).unwrap();
        ui.wait_for("Buffers abc abc")?;
        ui.press("id:inspection.linter")?;
        ui.wait_for("id:linter.run")?;
        for id in ["id:linter.run", "id:linter.cancel"] {
            let el = ui.screen().layout(id)?.unwrap();
            assert!(!el.hidden && !el.clipped && el.bounds.bottom() <= px(180.));
        }
        ui.press("id:linter.cancel")?;
        ui.wait_for("id:inspection.full")
    }

    #[test]
    fn code_linter_preflight_scopes_cancel_and_filtered_batch_undo() -> Result<(), String> {
        let original = app_services();
        let _restore = Restore(original.clone());
        set_app_services(AppServices {
            lsp: Arc::new(Inspector),
            ..original
        });
        let mut ui = start_report();
        ui.wait_for("Buffers abc abc")?;
        ui.press("id:inspection.linter")?;
        ui.wait_for("ArkTS Recommended")?;
        ui.press("id:code_linter.current")?;
        ui.press("id:linter.run")?;
        ui.wait_for("Avoid var")?;
        assert_eq!(ui.screen().count("Use a key")?, 0);
        ui.press("id:inspection.full")?;
        ui.wait_for("Performance")?;
        ui.press("id:linter.cancel")?;
        ui.wait_for("Avoid var")?;
        assert_eq!(ui.screen().count("Use a key")?, 0);
        ui.press("id:inspection.full")?;
        ui.wait_for("Performance")?;
        ui.press("ArkTS Recommended")?;
        ui.press("id:linter.run")?;
        ui.wait_for("@arkui/foreach-key")?;
        assert_eq!(ui.screen().count("no-var")?, 0);
        ui.press("@arkui/foreach-key")?;
        ui.wait_for("Use a key")?;
        assert_eq!(ui.screen().count("Avoid var")?, 0);
        ui.press("id:inspection.full")?;
        ui.wait_for("Performance")?;
        ui.press("id:linter.run")?;
        ui.wait_for("Avoid var")?;
        ui.press("id:linter.more_filters")?;
        ui.wait_for("id:linter.rule_id")?;
        ui.type_text("id:linter.rule_id", "foreach-key")?;
        ui.wait_for("Defects(1/2):")?;
        ui.press("id:linter.fix_visible")?;
        ui.wait_for("Buffers abc xyz")?;
        ui.wait_for("id:inspection.undo")?;
        ui.wait_for("Defects(1/2):")?;
        ui.press("id:inspection.undo")?;
        ui.wait_for("Buffers abc abc")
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
