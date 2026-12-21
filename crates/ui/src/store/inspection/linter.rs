//! Read-only Code Linter snapshots live independently of Problems / Fix All.
use super::*;
use crate::store::{self, git};
use nsh_core::file_dialog::{FileFilter, OpenDialog};
use open_deveco_core::LintFormat;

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
    pub busy: bool,
    pub error: Option<String>,
    pub items: Option<Arc<Vec<Diagnostic>>>,
}

// A click updates the detail pane and row highlight without recreating the
// result tree, the export menu or the scene list.
#[derive(Default)]
pub(crate) struct Selection(pub Option<Diagnostic>);

pub(crate) fn selection() -> Signal<Selection> {
    crate::projects::local::<Selection>()
}

pub(crate) fn results() -> Signal<Results> {
    crate::projects::local::<Results>()
}
pub(super) fn reset() {
    Query::CodeLinter.cancel();
    selection().set(Selection::default());
    results().set(Results::default());
}
pub(crate) fn visible() -> bool {
    BottomTab::CodeLinter.visible()
        || results().with(|r| r.busy || r.error.is_some() || r.items.is_some())
}
pub(crate) fn git_available() -> bool {
    !git::roots().repos.is_empty()
}
pub(crate) fn full() {
    run(Scope::Full)
}
pub(crate) fn incremental() {
    if git_available() {
        run(Scope::Incremental)
    }
}
pub(crate) fn rerun() {
    let scope = results().with_untracked(|r| r.scope.clone());
    run(scope);
}
pub(crate) fn stop() {
    Query::CodeLinter.cancel();
    results().update(|s| {
        s.busy = false;
        s.error = Some(nsh_core::t!("inspection.stopped").to_string());
    });
}

fn run(scope: Scope) {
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
        busy: true,
        ..Default::default()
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
                    let findings = if scope == Scope::Incremental {
                        let changes = services
                            .project
                            .git_lint_changes(&root)
                            .map_err(|e| e.to_string())?;
                        if ticket.cancelled() {
                            break;
                        }
                        services
                            .lsp
                            .lint_changes_with_progress(&root, &changes, &ticket)
                    } else {
                        services.lsp.lint_workspace_with_progress(&root, &ticket)
                    };
                    rows.extend(findings.map_err(|e| e.to_string())?);
                }
            }
            rows.sort_by(|a, b| {
                (&a.file, a.line, a.column, &a.code).cmp(&(&b.file, b.line, b.column, &b.code))
            });
            rows.dedup();
            Ok(rows)
        },
        |reply| {
            results().update(|s| {
                s.busy = false;
                match reply {
                    Ok(rows) => s.items = Some(Arc::new(rows)),
                    Err(e) => s.error = Some(e),
                }
            })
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
                        run(Scope::Sarif(path))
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
