//! Code Linter reports and preflight choices live independently of Problems.
mod preflight;
use super::*;
use crate::store::{self, git};
use nsh_core::file_dialog::{FileFilter, OpenDialog};
use open_deveco_core::{LintFormat, LintRuleDocumentation};
pub(crate) use preflight::{Plan, cancel, setup, start};

#[derive(Default, Clone, PartialEq, Eq)]
pub(crate) enum Scope {
    #[default]
    Full,
    Incremental,
    Sarif(PathBuf),
}
#[derive(Default, Clone)]
pub(crate) struct Results {
    pub scope: Scope,
    pub plan: Plan,
    pub busy: bool,
    pub error: Option<String>,
    pub items: Option<Arc<Vec<Diagnostic>>>,
}

// A click updates the detail pane and row highlight without recreating the
// result tree, the export menu or the scene list.
#[derive(Default)]
pub(crate) struct Selection(pub Option<Diagnostic>);

/// Rule reference loaded alongside a lint report. Availability is explicit so
/// the detail pane can show a helpful state when a host has no catalog.
#[derive(Default, Clone)]
pub(crate) struct RuleDocs {
    pub loading: bool,
    pub loaded: bool,
    pub error: Option<String>,
    pub items: Vec<LintRuleDocumentation>,
}

pub(crate) fn docs() -> Signal<RuleDocs> {
    crate::projects::local::<RuleDocs>()
}

pub(crate) fn doc_for(code: &str) -> Option<LintRuleDocumentation> {
    docs().with(|state| {
        state
            .items
            .iter()
            .find(|doc| doc.matches_code(code))
            .cloned()
    })
}

pub(crate) fn selection() -> Signal<Selection> {
    crate::projects::local::<Selection>()
}

pub(crate) fn results() -> Signal<Results> {
    crate::projects::local::<Results>()
}
pub(super) fn reset() {
    Query::CodeLinter.cancel();
    cancel();
    selection().set(Selection::default());
    results().set(Results::default());
    docs().set(RuleDocs::default());
}
pub(crate) fn visible() -> bool {
    BottomTab::CodeLinter.visible()
        || results().with(|r| r.busy || r.error.is_some() || r.items.is_some())
}
pub(crate) fn git_available() -> bool {
    !git::roots().repos.is_empty()
}
pub(crate) fn full() {
    preflight::prepare(Scope::Full)
}
pub(crate) fn incremental() {
    if git_available() {
        preflight::prepare(Scope::Incremental)
    }
}
pub(crate) fn rerun() {
    let (scope, plan) = results().with_untracked(|r| (r.scope.clone(), r.plan.clone()));
    if scope == Scope::Incremental && !git_available() {
        return;
    }
    run(scope, plan);
}
pub(crate) fn stop() {
    Query::CodeLinter.cancel();
    results().update(|s| {
        s.busy = false;
        s.error = Some(nsh_core::t!("inspection.stopped").to_string());
    });
}

fn run(scope: Scope, plan: Plan) {
    // Dismissing the scope picker removes its button and its owner.
    crate::plugins::app_owner().run(move || inspect(scope, plan));
}

fn inspect(scope: Scope, plan: Plan) {
    cancel();
    let services = app_services();
    let project = store::current_project_root();
    let roots = if scope == Scope::Incremental {
        git::roots().repos
    } else {
        store::workspace_folders()
    };
    state().update(|s| s.open_tool(BottomTab::CodeLinter));
    selection().set(Selection::default());
    results().set(Results {
        scope: scope.clone(),
        plan: plan.clone(),
        busy: true,
        ..Default::default()
    });
    docs().update(|docs| {
        docs.loading = true;
        docs.error = None;
    });
    Query::CodeLinter.schedule(
        move |_, ticket| {
            let mut rows = Vec::new();
            if let Scope::Sarif(path) = scope {
                let text = services
                    .project
                    .read_project_file(&path)
                    .map_err(|e| e.to_string())?;
                rows = services
                    .lsp
                    .import_sarif(&project, &text)
                    .map_err(|e| e.to_string())?;
            } else {
                for root in roots {
                    if ticket.cancelled() {
                        break;
                    }
                    if plan.under.as_ref().is_some_and(|p| !p.starts_with(&root)) {
                        continue;
                    }
                    let changes = if scope == Scope::Incremental {
                        let changes = services
                            .project
                            .git_lint_changes(&root)
                            .map_err(|e| e.to_string())?;
                        if ticket.cancelled() {
                            break;
                        }
                        Some(changes)
                    } else {
                        None
                    };
                    let findings = services.lsp.lint_selection(
                        &root,
                        plan.under.as_deref(),
                        &plan.groups,
                        changes.as_deref(),
                        &ticket,
                    );
                    rows.extend(findings.map_err(|e| e.to_string())?);
                }
            }
            rows.sort_by(|a, b| {
                (&a.file, a.line, a.column, &a.code).cmp(&(&b.file, b.line, b.column, &b.code))
            });
            rows.dedup();
            let (docs, docs_error) = match services.lsp.lint_rule_docs() {
                Ok(docs) => (docs, None),
                Err(error) => (Vec::new(), Some(error.to_string())),
            };
            Ok((rows, docs, docs_error))
        },
        |reply| {
            docs().update(|docs| {
                docs.loading = false;
                docs.loaded = true;
                match &reply {
                    Ok((_, items, error)) => {
                        docs.items = items.clone();
                        docs.error = error.clone();
                    }
                    Err(e) => docs.error = Some(e.clone()),
                }
            });
            results().update(|s| {
                s.busy = false;
                match reply {
                    Ok((rows, _, _)) => s.items = Some(Arc::new(rows)),
                    Err(e) => s.error = Some(e),
                }
            });
        },
    );
}

pub(crate) fn generate() {
    let root = store::current_project_root();
    let expected = root.clone();
    let lsp = app_services().lsp;
    crate::plugins::background_task(
        move |_| lsp.generate_lint_config(&root).map_err(|e| e.to_string()),
        move |reply| {
            if expected != store::current_project_root() {
                return;
            }
            match reply {
                Ok(file) => {
                    store::refresh_workspace_tree();
                    store::open_tab_by_path(&file);
                    set_status_custom(format!(
                        "{} · {}",
                        nsh_core::t!("inspection.generated"),
                        file.display()
                    ));
                }
                Err(e) => {
                    set_status_custom(format!("{} · {e}", nsh_core::t!("status.save_file_failed")))
                }
            }
        },
    );
}

pub(crate) fn import() {
    let root = store::current_project_root();
    crate::plugins::app_owner().run(move || {
        spawn(async move {
            let dialog = OpenDialog::files()
                .title(nsh_core::t!("inspection.import"))
                .filter(FileFilter::new("SARIF", ["sarif", "json"]));
            match pick_paths(dialog).await {
                Ok(Some(paths)) if root == store::current_project_root() => {
                    if let Some(path) = paths.into_iter().next() {
                        run(Scope::Sarif(path), Plan::default())
                    }
                }
                Err(e) => set_status_custom(e),
                _ => {}
            }
        });
    });
}

pub(crate) fn export(format: Option<LintFormat>) {
    if let Some(rows) = results().with_untracked(|r| r.items.clone())
        && !rows.is_empty()
    {
        super::export_rows(rows, format);
    }
}

pub(crate) fn editable() -> bool {
    results().with(|s| !s.busy && !matches!(s.scope, Scope::Sarif(_)) && s.items.is_some())
}

pub(crate) fn fix(rows: Vec<Diagnostic>) {
    if !editable() {
        return;
    }
    let mut by_file = std::collections::BTreeMap::<PathBuf, Vec<Diagnostic>>::new();
    for d in rows.into_iter().filter(|d| super::fixable(&d.file)) {
        by_file.entry(d.file.clone()).or_default().push(d);
    }
    if by_file.is_empty() {
        return;
    }
    if results().with_untracked(|r| r.scope == Scope::Incremental)
        && store::has_dirty_path(|p| by_file.contains_key(p))
    {
        set_status_custom(nsh_core::t!("inspection.save_first").to_string());
        return;
    }
    super::fix_batch(by_file.keys().cloned().collect(), Some(by_file));
}

pub(crate) fn after_edit() {
    if results().with_untracked(|r| r.scope == Scope::Incremental) {
        selection().set(Selection::default());
        results().update(|s| {
            s.items = None;
            s.error = Some(nsh_core::t!("code_linter.saved_ranges").to_string());
        })
    } else {
        rerun();
    }
}

pub(crate) fn undo() {
    if !results().with_untracked(|s| s.busy) && store::undo_plugin_workspace_edit() {
        set_status_custom(nsh_core::t!("inspection.undone").to_string());
        after_edit();
    }
}
