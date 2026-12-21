//! Preflight state is separate from the last report. Cancelling a draft must
//! retain its selection, filters and repeatable inspection plan.
use super::*;

#[derive(Clone, Default)]
pub(crate) struct Plan {
    pub under: Option<PathBuf>,
    pub groups: Vec<String>,
}

#[derive(Default, Clone)]
pub(crate) struct Setup {
    pub open: bool,
    pub scope: Scope,
    pub active: Option<PathBuf>,
    pub under: Option<PathBuf>,
    pub groups: Vec<String>,
    pub selected: BTreeSet<String>,
    pub loading: bool,
    pub error: Option<String>,
    generation: Arc<()>,
}

impl Setup {
    pub(crate) fn runnable(&self) -> bool {
        self.open
            && !self.loading
            && self.error.is_none()
            && (self.groups.is_empty() || !self.selected.is_empty())
    }
    fn plan(&self) -> Plan {
        Plan {
            under: self.under.clone(),
            groups: if self.selected.len() == self.groups.len() {
                vec![]
            } else {
                self.selected.iter().cloned().collect()
            },
        }
    }
}

pub(crate) fn setup() -> Signal<Setup> {
    crate::projects::local::<Setup>()
}

pub(super) fn prepare(scope: Scope) {
    // Switching from the report disposes the originating toolbar. Resolve
    // project services and publish replies under the persistent host.
    crate::plugins::app_owner().run(move || open(scope));
}

fn open(scope: Scope) {
    if results().with_untracked(|s| s.busy) {
        return;
    }
    state().update(|s| s.open_tool(BottomTab::CodeLinter));
    let roots = if scope == Scope::Incremental {
        git::roots().repos
    } else {
        store::workspace_folders()
    };
    let active = active_file_snapshot()
        .map(|(path, _)| path)
        .filter(|p| roots.iter().any(|root| p.starts_with(root)));
    let generation = Arc::new(());
    setup().set(Setup {
        open: true,
        scope,
        active,
        loading: true,
        generation: generation.clone(),
        ..Default::default()
    });
    let lsp = app_services().lsp;
    crate::plugins::background_task(
        move |_| {
            let mut groups = BTreeSet::new();
            for root in roots {
                match lsp.load_lint_rules(&root) {
                    Ok(rules) => {
                        groups.extend(rules.into_iter().filter(|r| r.enabled).map(|r| r.group))
                    }
                    Err(open_deveco_core::CoreError::NotImplemented(_)) => break,
                    Err(e) => return Err(e.to_string()),
                }
            }
            Ok(groups)
        },
        move |reply| {
            setup().update(|draft| {
                if !Arc::ptr_eq(&draft.generation, &generation) {
                    return;
                }
                draft.loading = false;
                match reply {
                    Ok(groups) => {
                        draft.groups = groups.iter().cloned().collect();
                        draft.selected = groups;
                    }
                    Err(e) => draft.error = Some(e),
                }
            })
        },
    );
}

pub(crate) fn cancel() {
    setup().set(Setup::default());
}

pub(crate) fn start() {
    let draft = setup().get_untracked();
    if !draft.runnable() || results().with_untracked(|s| s.busy) {
        return;
    }
    if draft.scope == Scope::Incremental && !git_available() {
        setup().update(|s| s.error = Some(nsh_core::t!("inspection.changed").to_string()));
        return;
    }
    run(draft.scope.clone(), draft.plan());
}
