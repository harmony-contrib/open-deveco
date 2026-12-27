//! The tool window keeps its last scan while hidden. A project switch invalidates every ticket.
use super::{BottomTab, app_services, configurations, requests::Query, sdk, state};
use nsh_core::prelude::*;
use open_deveco_core::{
    ApiMigrationReport, ApiMigrationRequest, ProjectInfo,
    migration::{
        MigrationApplyReport, MigrationCategory, MigrationChange, MigrationPlan,
        MigrationPlanRequest, MigrationReportFormat,
    },
};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    sync::Arc,
};

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum MigrateGroup {
    #[default]
    Category,
    Severity,
}

#[derive(Clone, Default)]
pub(crate) struct Assistant {
    pub visible: bool,
    pub migrate_visible: bool,
    pub levels: BTreeMap<u32, String>,
    pub from: u32,
    pub to: u32,
    pub modules: Vec<String>,
    pub excluded: BTreeSet<String>,
    pub memory: u32,
    pub settings: bool,
    pub busy: bool,
    pub report: Option<Arc<ApiMigrationReport>>,
    pub error: Option<String>,
    pub migrate_step: u8,
    pub migrate_categories: BTreeSet<MigrationCategory>,
    pub migrate_plan: Option<Arc<MigrationPlan>>,
    pub migrate_selected: BTreeSet<String>,
    pub migrate_preview: Option<String>,
    pub migrate_unified: bool,
    pub migrate_group: MigrateGroup,
    pub migrate_confirm: bool,
    pub migrate_applying: bool,
    pub migrate_applied: BTreeSet<String>,
    pub migrate_error: Option<String>,
    pub migrate_note: Option<String>,
    pub model_hvigor: Option<String>,
    pub model_ohpm: Option<String>,
    pub model_targets: Vec<String>,
    pub model_target: Option<String>,
    pub model_plan: Option<Arc<MigrationPlan>>,
    pub model_busy: bool,
    pub model_applying: bool,
    pub model_confirm: bool,
    pub model_error: Option<String>,
    pub model_note: Option<String>,
    pub model_loaded: bool,
    pub model_compatible: bool,
    pub model_root: Option<PathBuf>,
    pub ohpm_needed: Option<bool>,
    pub ohpm_error: Option<String>,
}
impl Assistant {
    pub fn valid(&self) -> bool {
        self.has_version_pair() && self.modules.iter().any(|m| !self.excluded.contains(m))
    }
    pub fn has_version_pair(&self) -> bool {
        self.from > 0
            && self.from < self.to
            && self.levels.contains_key(&self.from)
            && self.levels.contains_key(&self.to)
    }
    fn sync_modules(&mut self, project: &ProjectInfo) {
        // An explicit empty selection must not silently start scanning new modules.
        let none =
            !self.modules.is_empty() && self.modules.iter().all(|m| self.excluded.contains(m));
        self.modules = project.modules.iter().map(|m| m.name.clone()).collect();
        if none {
            self.excluded = self.modules.iter().cloned().collect();
        } else {
            self.excluded.retain(|name| self.modules.contains(name));
        }
    }
    fn configure(&mut self, project: &ProjectInfo, product: &str) {
        let (min, target) = versions(project, product);
        self.sync_modules(project);
        if self.memory == 0 {
            self.memory = 3072;
        }
        if self.migrate_categories.is_empty() {
            self.migrate_categories = MigrationCategory::ALL.into_iter().collect();
        }
        for level in [min, target].into_iter().flatten() {
            self.levels
                .entry(level)
                .or_insert_with(|| format!("API {level}"));
        }
        self.to = target
            .filter(|to| self.levels.keys().any(|level| level < to))
            .or_else(|| self.levels.keys().next_back().copied())
            .unwrap_or_default();
        self.from = min
            .filter(|m| *m < self.to)
            .or_else(|| self.levels.keys().copied().find(|l| *l < self.to))
            .unwrap_or_default();
    }
}
fn versions(p: &ProjectInfo, name: &str) -> (Option<u32>, Option<u32>) {
    let Some(prod) = p
        .products
        .iter()
        .find(|p| p.name == name)
        .or_else(|| p.products.first())
    else {
        return (None, None);
    };
    let api = |value: &Option<String>| {
        value
            .as_deref()
            .and_then(sdk::extract_api_number)
            .and_then(|s| s.parse::<u32>().ok())
            .filter(|n| *n > 0)
    };
    (
        api(&prod.compatible_sdk_version),
        api(&prod.compile_sdk_version),
    )
}
pub(crate) fn assistant() -> Signal<Assistant> {
    crate::projects::local::<Assistant>()
}
pub(crate) fn visible() -> bool {
    assistant().with(|a| a.visible)
}
pub(crate) fn settings_open() -> bool {
    assistant().with(|a| a.settings)
}
pub(super) fn reset() {
    Query::Migration.cancel();
    Query::MigrationVersions.cancel();
    Query::MigrationProfile.cancel();
    Query::Migrate.cancel();
    Query::MigrateApply.cancel();
    Query::MigrateModel.cancel();
    Query::MigrateModelVersions.cancel();
    Query::MigrateModelApply.cancel();
    assistant().set(Assistant::default());
}

fn show() {
    state().update(|s| s.open_tool(BottomTab::ApiChange));
}

pub(crate) fn open() {
    show();
    super::dock::set_active_tool(Some(super::dock::Tool::Bottom(BottomTab::ApiChange)));
    prepare_api_toggle(true);
}

fn show_migrate() {
    state().update(|s| s.open_tool(BottomTab::MigrateAssistant));
}

pub(crate) fn open_migrate() {
    show_migrate();
    super::dock::set_active_tool(Some(super::dock::Tool::Bottom(BottomTab::MigrateAssistant)));
    prepare_migrate_toggle(true);
}

pub(crate) fn close_migrate() {
    let tool = super::dock::Tool::Bottom(BottomTab::MigrateAssistant);
    super::dock::clear_active_tool(tool);
    state().update(|s| s.hide_tool(tool));
    prepare_migrate_toggle(false);
}

pub(super) fn prepare_api_toggle(opening: bool) {
    if opening {
        assistant().update(|a| a.visible = true);
        configure();
    } else {
        Query::Migration.cancel();
        assistant().update(|a| {
            a.visible = false;
            a.busy = false;
        });
    }
}

pub(super) fn prepare_migrate_toggle(opening: bool) {
    if opening {
        assistant().update(|a| a.migrate_visible = true);
        configure();
    } else {
        Query::MigrateModel.cancel();
        Query::MigrateModelVersions.cancel();
        assistant().update(|a| {
            a.migrate_visible = false;
            a.model_busy = false;
            a.model_confirm = false;
            a.migrate_confirm = false;
        });
    }
}

pub(super) fn on_removed(tool: super::dock::Tool) {
    match tool {
        super::dock::Tool::Bottom(BottomTab::ApiChange) => prepare_api_toggle(false),
        super::dock::Tool::Bottom(BottomTab::MigrateAssistant) => prepare_migrate_toggle(false),
        _ => {}
    }
}

pub(crate) fn migrate_visible() -> bool {
    assistant().with(|a| a.migrate_visible)
}

// Product and SDK changes do not edit the buffer. Revoke pending
// diagnostics and fixes explicitly, even when the active file did not change.
pub(super) fn product_changed(previous: &str) {
    super::hvigor::context_changed();
    let product = configurations::active_product();
    if product == previous {
        modules_changed();
        return;
    }
    let services = app_services();
    services
        .lsp
        .set_workspace_product(&super::current_project_root(), &product);
    inputs_changed();
}

pub(super) fn inputs_changed() {
    if super::current_screen() != super::AppScreen::Workspace {
        return;
    }
    let services = app_services();
    Query::Lint.cancel();
    super::lsp::close_code_actions();
    state().update(|s| super::lsp::refresh_active_lsp_analysis(&services, s));
    super::inspection::changed();
    if retire_scan() || assistant().with_untracked(|a| a.migrate_visible) {
        configure();
    }
    ensure_model_versions();
}

// Keep user choices but discard the old SDK catalog, results and pending requests.
fn retire_scan() -> bool {
    Query::Migration.cancel();
    Query::MigrationVersions.cancel();
    Query::MigrateModel.cancel();
    Query::MigrateModelVersions.cancel();
    let old = assistant().get_untracked();
    assistant().set(Assistant {
        memory: old.memory,
        modules: old.modules,
        excluded: old.excluded,
        settings: old.settings,
        migrate_visible: old.migrate_visible,
        migrate_categories: old.migrate_categories,
        model_target: old.model_target,
        ..Default::default()
    });
    old.visible
}

fn configure() {
    let product = configurations::active_product();
    modules_changed();
    let project = state().with_untracked(|s| s.project.clone());
    assistant().update(|a| {
        if !a.has_version_pair() || (a.modules.is_empty() && !project.modules.is_empty()) {
            a.configure(&project, &product);
        } else if a.memory == 0 {
            a.memory = 3072;
        }
        if a.migrate_categories.is_empty() {
            a.migrate_categories = MigrationCategory::ALL.into_iter().collect();
        }
    });
    let lsp = app_services().lsp;
    Query::MigrationVersions.schedule(
        move |_, _| Ok(lsp.api_versions()),
        move |reply| {
            let project = state().with_untracked(|s| s.project.clone());
            assistant().update(|a| match reply {
                Ok(versions) => {
                    a.levels.extend(versions);
                    if !a.has_version_pair() && !a.busy {
                        a.configure(&project, &product);
                    }
                }
                Err(err) => a.error = Some(err),
            });
        },
    );
    ensure_model_versions();
}

// Scaffolding and profile edits can add/remove modules without changing the
// product or its SDK levels. Keep a manually selected version pair intact.
fn modules_changed() {
    state().with_untracked(|s| {
        if assistant().with_untracked(|a| {
            (a.visible || a.migrate_visible)
                && a.modules
                    .iter()
                    .ne(s.project.modules.iter().map(|m| &m.name))
        }) {
            Query::Migration.cancel();
            assistant().update(|a| {
                a.sync_modules(&s.project);
                a.busy = false;
                a.error = None;
                a.report = None;
                a.migrate_plan = None;
                a.migrate_selected.clear();
                a.migrate_preview = None;
                a.migrate_applied.clear();
            });
        }
    });
}

// Only a changed API pair starts a scan. File saves and watcher notifications can coalesce.
pub(super) fn profile_changed() {
    let root = super::current_project_root();
    let project = app_services().project;
    Query::MigrationProfile.schedule(
        move |_, _| project.detect_project(&root).map_err(|e| e.to_string()),
        move |reply| {
            let Ok(updated) = reply else { return };
            let product = configurations::active_product();
            let old = state().with_untracked(|s| versions(&s.project, &product));
            let new = versions(&updated, &product);
            if updated.root != super::current_project_root() {
                return;
            }
            if old == new {
                if state().with_untracked(|s| {
                    s.project.products != updated.products || s.project.modules != updated.modules
                }) {
                    state().update(|s| {
                        s.project.products = updated.products;
                        s.project.modules = updated.modules;
                    });
                    modules_changed();
                }
                if assistant().with_untracked(|a| a.migrate_visible) {
                    assistant().update(|a| a.model_loaded = false);
                }
                ensure_model_versions();
                return;
            }
            state().update(|s| s.project = updated);
            rescan_changed_levels(old, new);
        },
    );
}

type Levels = (Option<u32>, Option<u32>);

pub(super) fn active_levels() -> Levels {
    state().with_untracked(|s| versions(&s.project, &configurations::active(s).product_name))
}

// Project Structure replaces the model before the file watcher runs. Compare
// to its original levels here and supersede any stale detection already in flight.
pub(super) fn structure_saved(previous: &str, old: Levels) {
    Query::MigrationProfile.cancel();
    super::hvigor::context_changed();
    if configurations::active_product() == previous {
        rescan_changed_levels(old, active_levels());
    } else {
        product_changed(previous);
    }
}

fn rescan_changed_levels(old: Levels, new: Levels) {
    if old == new {
        modules_changed();
        return;
    }
    let visible = retire_scan();
    let range = [(old.1, new.1), (old.0, new.0), (new.0, new.1)]
        .into_iter()
        .find_map(|(a, b)| {
            let (a, b) = (a?, b?);
            (a != b).then_some((a.min(b), a.max(b)))
        });
    if let Some((from, to)) = range {
        if visible || !assistant().with_untracked(|a| a.migrate_visible) {
            open();
            assistant().update(|s| {
                for n in [from, to] {
                    s.levels.entry(n).or_insert_with(|| format!("API {n}"));
                }
                s.from = from;
                s.to = to;
            });
            scan();
        } else {
            configure();
            assistant().update(|s| {
                for n in [from, to] {
                    s.levels.entry(n).or_insert_with(|| format!("API {n}"));
                }
                s.from = from;
                s.to = to;
            });
        }
    } else if visible || assistant().with_untracked(|a| a.migrate_visible) {
        configure();
    }
    ensure_model_versions();
}

pub(crate) fn cancel() {
    Query::Migration.cancel();
    assistant().update(|s| {
        s.busy = false;
        s.error = Some(nsh_core::t!("inspection.stopped").to_string());
    });
}

pub(crate) fn scan() {
    let settings = assistant().get_untracked();
    if settings.busy || !settings.valid() {
        return;
    }
    let request = state().with_untracked(|s| ApiMigrationRequest {
        product_name: configurations::active(s).product_name.clone(),
        root: s.project.root.clone(),
        modules: s
            .project
            .modules
            .iter()
            .filter(|m| !settings.excluded.contains(&m.name))
            .cloned()
            .collect(),
        from_api: settings.from,
        to_api: settings.to,
        memory_mb: settings.memory,
    });
    let lsp = app_services().lsp;
    assistant().update(|s| {
        s.busy = true;
        s.error = None;
        s.report = None;
    });
    Query::Migration.schedule(
        move |_, ticket| {
            lsp.api_migration(&request, ticket.flag())
                .map_err(|e| e.to_string())
        },
        |result| {
            assistant().update(|s| {
                s.busy = false;
                match result {
                    Ok(report) => s.report = Some(Arc::new(report)),
                    Err(e) => s.error = Some(e),
                }
            })
        },
    );
}

pub(crate) fn migrate_scan() {
    let settings = assistant().get_untracked();
    if settings.busy || settings.migrate_applying {
        return;
    }
    let state_project = state().with_untracked(|s| {
        (
            s.project.root.clone(),
            s.project.modules.clone(),
            configurations::active(s).product_name.clone(),
        )
    });
    let (root, all_modules, product_name) = state_project;
    let modules: Vec<open_deveco_core::ModuleInfo> = all_modules
        .into_iter()
        .filter(|m| !settings.excluded.contains(&m.name))
        .collect();
    if !settings.has_version_pair() || modules.is_empty() {
        return;
    }
    let request = MigrationPlanRequest {
        root: root.clone(),
        product_name: product_name.clone(),
        modules: modules.clone(),
        from_api: settings.from,
        to_api: settings.to,
        memory_mb: settings.memory.max(1),
        categories: settings.migrate_categories.iter().copied().collect(),
        to_model_version: settings.model_target.clone().unwrap_or_default(),
    };
    let api_request = ApiMigrationRequest {
        product_name,
        root,
        modules,
        from_api: settings.from,
        to_api: settings.to,
        memory_mb: settings.memory.max(1),
    };
    let project = app_services().project;
    let lsp = app_services().lsp;
    assistant().update(|s| {
        s.busy = true;
        s.error = None;
        s.migrate_error = None;
        s.migrate_note = None;
        s.migrate_plan = None;
        s.migrate_selected.clear();
        s.migrate_preview = None;
        s.migrate_applied.clear();
        s.migrate_confirm = false;
    });
    Query::Migrate.schedule(
        move |_, ticket| {
            let mut plan = project
                .plan_migration(&request)
                .map_err(|e| e.to_string())?;
            let api = lsp.api_migration(&api_request, ticket.flag());
            let api_error = match api {
                Ok(report) => {
                    plan.changes.extend(report.changes);
                    None
                }
                Err(error) => Some(error.to_string()),
            };
            let mut seen = BTreeSet::new();
            plan.changes.retain(|change| seen.insert(change.id.clone()));
            plan.changes.sort_by(|a, b| {
                let rank = |c: MigrationCategory| {
                    MigrationCategory::ALL
                        .iter()
                        .position(|v| *v == c)
                        .unwrap_or(usize::MAX)
                };
                rank(a.category)
                    .cmp(&rank(b.category))
                    .then_with(|| a.module.cmp(&b.module))
                    .then_with(|| a.file.cmp(&b.file))
            });
            plan.files = plan
                .changes
                .iter()
                .map(|change| change.file.clone())
                .collect::<BTreeSet<_>>()
                .len();
            Ok((plan, api_error))
        },
        |result| {
            assistant().update(|s| {
                s.busy = false;
                match result {
                    Ok((mut plan, api_error)) => {
                        if let Some(error) = api_error {
                            plan.notes.push(format!(
                                "{}: {error}",
                                nsh_core::t!("migration.api_scan_skipped")
                            ));
                        }
                        s.migrate_selected = plan
                            .changes
                            .iter()
                            .filter(|change| change.applicable())
                            .map(|change| change.id.clone())
                            .collect();
                        s.migrate_preview = plan
                            .changes
                            .iter()
                            .find(|change| change.applicable())
                            .or_else(|| plan.changes.first())
                            .map(|change| change.id.clone());
                        s.migrate_plan = Some(Arc::new(plan));
                        s.migrate_step = 1;
                    }
                    Err(error) => s.error = Some(error),
                }
            });
        },
    );
}

pub(crate) fn migrate_set_step(step: u8) {
    assistant().update(|s| {
        s.migrate_step = step;
        s.migrate_confirm = false;
        s.migrate_error = None;
    });
}

pub(crate) fn migrate_toggle_category(category: MigrationCategory) {
    assistant().update(|s| {
        if !s.migrate_categories.remove(&category) {
            s.migrate_categories.insert(category);
        }
        s.migrate_plan = None;
        s.migrate_step = 0;
    });
}

pub(crate) fn migrate_set_group(group: MigrateGroup) {
    assistant().update(|s| s.migrate_group = group);
}

pub(crate) fn migrate_set_unified(unified: bool) {
    assistant().update(|s| s.migrate_unified = unified);
}

pub(crate) fn migrate_toggle_change(id: String) {
    assistant().update(|s| {
        if let Some(plan) = &s.migrate_plan {
            let Some(change) = plan.changes.iter().find(|c| c.id == id) else {
                return;
            };
            if !change.applicable() {
                return;
            }
        }
        if !s.migrate_selected.remove(&id) {
            s.migrate_selected.insert(id.clone());
        }
        s.migrate_preview = Some(id);
        s.migrate_error = None;
    });
}

pub(crate) fn migrate_preview_change(id: String) {
    assistant().update(|s| s.migrate_preview = Some(id));
}

pub(crate) fn migrate_select_all(selected: bool) {
    assistant().update(|s| {
        if let Some(plan) = &s.migrate_plan {
            if selected {
                s.migrate_selected = plan
                    .changes
                    .iter()
                    .filter(|c| c.applicable())
                    .map(|c| c.id.clone())
                    .collect();
            } else {
                s.migrate_selected.clear();
            }
        }
    });
}

pub(crate) fn migrate_request_confirm() {
    let ready = assistant().with(|s| {
        !s.busy
            && !s.migrate_applying
            && s.migrate_plan.as_ref().is_some_and(|plan| {
                plan.changes
                    .iter()
                    .any(|c| s.migrate_selected.contains(&c.id))
            })
    });
    if ready {
        assistant().update(|s| {
            s.migrate_confirm = true;
            s.migrate_error = None;
        });
    }
}

pub(crate) fn migrate_cancel_confirm() {
    assistant().update(|s| s.migrate_confirm = false);
}

pub(crate) fn migrate_apply() {
    let (plan, selected) = assistant().get_untracked().parts();
    assist_migrate_apply(plan, selected);
}

impl Assistant {
    fn parts(&self) -> (Option<Arc<MigrationPlan>>, BTreeSet<String>) {
        (self.migrate_plan.clone(), self.migrate_selected.clone())
    }
}

fn assist_migrate_apply(plan: Option<Arc<MigrationPlan>>, selected: BTreeSet<String>) {
    let Some(plan) = plan else {
        return;
    };
    let changes: Vec<MigrationChange> = plan
        .changes
        .iter()
        .filter(|change| selected.contains(&change.id) && change.applicable())
        .cloned()
        .collect();
    if changes.is_empty() {
        assistant().update(|s| {
            s.migrate_confirm = false;
            s.migrate_error = Some(nsh_core::t!("migration.no_selected"));
        });
        return;
    }
    if let Some(files) = dirty_change_files(&changes) {
        assistant().update(|s| {
            s.migrate_confirm = false;
            s.migrate_error =
                Some(nsh_core::t!("migration.unsaved_files", files = files).to_string());
        });
        return;
    }
    let root = state().with_untracked(|s| s.project.root.clone());
    let project = app_services().project;
    assistant().update(|s| {
        s.migrate_confirm = false;
        s.migrate_applying = true;
        s.migrate_error = None;
        s.migrate_note = None;
    });
    Query::MigrateApply.schedule(
        move |_, _| {
            project
                .apply_migration(&root, &changes)
                .map_err(|e| e.to_string())
        },
        |result| {
            let files = match &result {
                Ok(report) => Some(report.files.clone()),
                Err(_) => None,
            };
            assistant().update(|s| {
                s.migrate_applying = false;
                match result {
                    Ok(report) => {
                        apply_report(s, report);
                    }
                    Err(error) => s.migrate_error = Some(error),
                }
            });
            if let Some(files) = files {
                super::files_written(&files);
            }
        },
    );
}

fn apply_report(s: &mut Assistant, report: MigrationApplyReport) {
    s.migrate_applied.extend(report.applied);
    s.migrate_step = 2;
    s.migrate_note = Some(nsh_core::t!(
        "migration.applied_summary",
        files = report.files.len()
    ));
}

fn change_matches(change: &Path, dirty: &Path, root: &Path) -> bool {
    if change == dirty {
        return true;
    }
    if let (Ok(change), Ok(dirty)) = (change.canonicalize(), dirty.canonicalize())
        && change == dirty
    {
        return true;
    }
    match (change.strip_prefix(root), dirty.strip_prefix(root)) {
        (Ok(change), Ok(dirty)) if !change.as_os_str().is_empty() => change == dirty,
        _ => dirty.is_relative() && change.ends_with(dirty),
    }
}

fn dirty_change_files(changes: &[MigrationChange]) -> Option<String> {
    let root = state().with_untracked(|s| s.project.root.clone());
    state().with_untracked(|s| {
        let mut files = Vec::new();
        for file in s.files.iter().filter(|file| file.dirty) {
            if changes
                .iter()
                .any(|change| change_matches(&change.file, &file.full_path, &root))
            {
                let label = file
                    .full_path
                    .strip_prefix(&root)
                    .unwrap_or(&file.full_path)
                    .display()
                    .to_string();
                if !files.contains(&label) {
                    files.push(label);
                }
            }
        }
        (!files.is_empty()).then(|| files.join(", "))
    })
}

struct PrecheckResult {
    compatible: bool,
    model: Result<open_deveco_core::migration::MigrationModelVersions, String>,
    ohpm: Result<bool, String>,
}

fn ensure_model_versions() {
    let (root, has_project_metadata) = state().with_untracked(|s| {
        (
            s.project.root.clone(),
            !s.project.modules.is_empty() || !s.project.products.is_empty(),
        )
    });
    let (visible, loaded, current_root) =
        assistant().with_untracked(|a| (a.migrate_visible, a.model_loaded, a.model_root.clone()));
    if !visible || (loaded && current_root.as_ref() == Some(&root)) {
        return;
    }
    if root.as_os_str().is_empty() {
        assistant().update(|a| {
            a.model_loaded = true;
            a.model_compatible = false;
            a.model_root = Some(root);
            a.model_hvigor = None;
            a.model_ohpm = None;
            a.model_targets.clear();
            a.model_target = None;
            a.model_plan = None;
            a.model_error = None;
            a.ohpm_needed = None;
            a.ohpm_error = None;
        });
        return;
    }
    let has_markers = has_project_metadata
        || root.join("build-profile.json5").is_file()
        || root.join("hvigorfile.ts").is_file()
        || root.join("hvigorfile.js").is_file()
        || root.join("hvigor/hvigor-config.json5").is_file()
        || root.join("hvigor-config.json5").is_file()
        || root.join("oh-package.json5").is_file();
    let query_root = root.clone();
    let finish_root = root;
    let project = app_services().project;
    assistant().update(|a| {
        a.model_error = None;
        a.ohpm_error = None;
    });
    Query::MigrateModelVersions.schedule(
        move |_, _| {
            let model = project
                .migration_model_versions(&query_root)
                .map_err(|error| error.to_string());
            let ohpm = project
                .needs_ohpm_migration(&query_root)
                .map_err(|error| error.to_string());
            let compatible = has_markers
                || model
                    .as_ref()
                    .is_ok_and(|info| info.hvigor.is_some() || info.ohpm.is_some())
                || matches!(ohpm, Ok(true));
            Ok(PrecheckResult {
                compatible,
                model,
                ohpm,
            })
        },
        move |result| {
            let Ok(precheck) = result else { return };
            let mut refresh_preview = false;
            assistant().update(|a| {
                a.model_compatible = precheck.compatible;
                match precheck.ohpm {
                    Ok(needed) => {
                        a.ohpm_needed = Some(needed);
                        a.ohpm_error = None;
                    }
                    Err(err) => {
                        a.ohpm_needed = None;
                        a.ohpm_error = Some(err);
                    }
                }
                if !precheck.compatible {
                    a.model_loaded = true;
                    a.model_root = Some(finish_root.clone());
                    a.model_hvigor = None;
                    a.model_ohpm = None;
                    a.model_targets.clear();
                    a.model_target = None;
                    a.model_plan = None;
                    a.model_error = None;
                    return;
                }
                match precheck.model {
                    Ok(info) => {
                        a.model_hvigor = info.hvigor;
                        a.model_ohpm = info.ohpm;
                        a.model_targets = info.targets;
                        a.model_loaded = true;
                        a.model_root = Some(finish_root.clone());
                        a.model_error = None;
                        if !a
                            .model_target
                            .as_ref()
                            .is_some_and(|target| a.model_targets.contains(target))
                        {
                            a.model_target = a.model_targets.first().cloned();
                        }
                        a.model_plan = None;
                        refresh_preview = true;
                    }
                    Err(error) => {
                        a.model_loaded = true;
                        a.model_root = Some(finish_root.clone());
                        a.model_hvigor = None;
                        a.model_ohpm = None;
                        a.model_targets.clear();
                        a.model_target = None;
                        a.model_plan = None;
                        a.model_error = Some(error);
                    }
                }
            });
            if refresh_preview {
                refresh_model_preview();
            }
        },
    );
}

fn refresh_model_preview() {
    let settings = assistant().get_untracked();
    if settings.model_busy || settings.model_applying || !settings.migrate_visible {
        return;
    }
    if !settings.model_compatible {
        assistant().update(|a| a.model_plan = None);
        return;
    }
    let Some(target) = settings.model_target.clone() else {
        assistant().update(|a| a.model_plan = None);
        return;
    };
    if !settings.model_targets.contains(&target) {
        let error = nsh_core::t!(
            "migration.model_unsupported_target",
            target = target.as_str()
        )
        .to_string();
        assistant().update(|a| {
            a.model_plan = None;
            a.model_error = Some(error);
        });
        return;
    }
    let (root, product_name) = state().with_untracked(|s| {
        (
            s.project.root.clone(),
            configurations::active(s).product_name.clone(),
        )
    });
    let request = MigrationPlanRequest {
        root,
        product_name,
        modules: Vec::new(),
        from_api: 0,
        to_api: 0,
        memory_mb: settings.memory.max(1),
        categories: vec![MigrationCategory::Configuration],
        to_model_version: target,
    };
    let project = app_services().project;
    assistant().update(|a| {
        a.model_busy = true;
        a.model_error = None;
        a.model_plan = None;
        a.model_confirm = false;
    });
    Query::MigrateModel.schedule(
        move |_, _| {
            project
                .plan_migration(&request)
                .map_err(|error| error.to_string())
        },
        |result| {
            assistant().update(|a| {
                a.model_busy = false;
                match result {
                    Ok(plan) => {
                        a.model_plan = Some(Arc::new(plan));
                    }
                    Err(error) => {
                        a.model_plan = None;
                        a.model_error = Some(error);
                    }
                }
            });
        },
    );
}

pub(crate) fn migrate_model_set_target(target: String) {
    let current = assistant().get_untracked();
    if current.model_busy || current.model_applying {
        return;
    }
    if !current.model_targets.contains(&target) {
        let error = nsh_core::t!(
            "migration.model_unsupported_target",
            target = target.as_str()
        )
        .to_string();
        assistant().update(|a| {
            a.model_plan = None;
            a.model_error = Some(error);
        });
        return;
    }
    assistant().update(|a| {
        a.model_target = Some(target);
        a.model_plan = None;
        a.model_error = None;
        a.model_note = None;
        a.model_confirm = false;
    });
    refresh_model_preview();
}

pub(crate) fn migrate_model_request_confirm() {
    let ready = assistant().with_untracked(|a| {
        !a.model_busy
            && !a.model_applying
            && a.model_target.is_some()
            && a.model_plan
                .as_ref()
                .is_some_and(|plan| plan.changes.iter().any(|change| change.applicable()))
    });
    if ready {
        assistant().update(|a| {
            a.model_confirm = true;
            a.model_error = None;
        });
    }
}

pub(crate) fn migrate_model_cancel_confirm() {
    assistant().update(|a| a.model_confirm = false);
}

pub(crate) fn migrate_model_apply() {
    let current = assistant().get_untracked();
    let Some(plan) = current.model_plan else {
        return;
    };
    let changes: Vec<MigrationChange> = plan
        .changes
        .iter()
        .filter(|change| change.applicable())
        .cloned()
        .collect();
    if changes.is_empty() {
        assistant().update(|s| {
            s.model_confirm = false;
            s.model_error = Some(nsh_core::t!("migration.model_up_to_date").to_string());
        });
        return;
    }
    if let Some(files) = dirty_change_files(&changes) {
        assistant().update(|s| {
            s.model_confirm = false;
            s.model_error =
                Some(nsh_core::t!("migration.unsaved_files", files = files).to_string());
        });
        return;
    }
    let root = state().with_untracked(|s| s.project.root.clone());
    let project = app_services().project;
    assistant().update(|s| {
        s.model_confirm = false;
        s.model_applying = true;
        s.model_error = None;
        s.model_note = None;
    });
    Query::MigrateModelApply.schedule(
        move |_, _| {
            project
                .apply_migration(&root, &changes)
                .map_err(|error| error.to_string())
        },
        |result| {
            let files = match &result {
                Ok(report) => Some(report.files.clone()),
                Err(_) => None,
            };
            assistant().update(|s| {
                s.model_applying = false;
                match result {
                    Ok(report) => {
                        s.model_loaded = false;
                        s.model_plan = None;
                        s.model_note = Some(
                            nsh_core::t!("migration.applied_summary", files = report.files.len())
                                .to_string(),
                        );
                    }
                    Err(error) => s.model_error = Some(error),
                }
            });
            if let Some(files) = files {
                super::files_written(&files);
                ensure_model_versions();
            }
        },
    );
}

pub(crate) fn migrate_export(format: MigrationReportFormat, ext: &'static str) {
    let (plan, applied) = assistant().with_untracked(|s| {
        (
            s.migrate_plan.clone(),
            s.migrate_applied.iter().cloned().collect::<Vec<_>>(),
        )
    });
    let Some(plan) = plan else {
        return;
    };
    let root = state().with_untracked(|s| s.project.root.clone());
    let project = app_services().project;
    spawn(async move {
        let dialog = nsh_core::file_dialog::SaveDialog::new()
            .directory(root.clone())
            .file_name(format!("migration-summary.{ext}"))
            .title(nsh_core::t!("migration.export"));
        match pick_save_path(dialog).await {
            Ok(Some(path)) => crate::plugins::background_task(
                move |_| {
                    let text = plan.render_report(&applied, format);
                    project
                        .write_project_file(&path, &text)
                        .map_err(|e| e.to_string())?;
                    Ok(path)
                },
                |result| match result {
                    Ok(path) => crate::store::set_status_custom(format!(
                        "{} · {}",
                        nsh_core::t!("migration.exported"),
                        path.display()
                    )),
                    Err(error) => crate::store::set_status_custom(error),
                },
            ),
            Ok(None) => {}
            Err(error) => crate::store::set_status_custom(error),
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{services::set_app_services, store};
    use nsh_testing::Headless;
    use open_deveco_core::{
        AppServices, CoreResult, Diagnostic, DiagnosticSeverity, LanguageId, LspService,
        ModuleInfo, ModuleKind, ProductInfo, SysCapDiagnostic,
    };
    use std::{path::Path, sync::atomic::AtomicBool, time::Duration};
    #[derive(Default)]
    struct Stub {
        alternate_sdk: AtomicBool,
    }
    impl LspService for Stub {
        fn configure_workspace(&self, _: &Path, tools: &open_deveco_core::ToolchainSettings) {
            self.alternate_sdk.store(
                tools.sdk_path.is_some(),
                std::sync::atomic::Ordering::Release,
            );
        }
        fn name(&self) -> &'static str {
            "API scan"
        }
        fn open_document(&self, _: &Path, _: LanguageId, _: &str) -> CoreResult<()> {
            Ok(())
        }
        fn format_document(&self, _: &Path, text: &str) -> CoreResult<String> {
            Ok(text.into())
        }
        fn lint_document(&self, _: &Path, _: &str) -> CoreResult<Vec<Diagnostic>> {
            Ok(vec![])
        }
        fn api_versions(&self) -> Vec<(u32, String)> {
            if self
                .alternate_sdk
                .load(std::sync::atomic::Ordering::Acquire)
            {
                return vec![(20, "API 20".into())];
            }
            vec![
                (12, "API 12".into()),
                (18, "API 18".into()),
                (26, "API 26".into()),
            ]
        }
        fn api_migration(
            &self,
            req: &ApiMigrationRequest,
            _: &AtomicBool,
        ) -> CoreResult<ApiMigrationReport> {
            let message = format!(
                "Scan {} to {} in {} modules with {} MB",
                req.from_api,
                req.to_api,
                req.modules.len(),
                req.memory_mb
            );
            Ok(ApiMigrationReport {
                files: 1,
                changes: vec![],
                findings: vec![SysCapDiagnostic {
                    symbol: "capture".into(),
                    module: "entry".into(),
                    diagnostic: Diagnostic {
                        message,
                        file: req.root.join("inactive.rs"),
                        line: 1,
                        column: 2,
                        range: None,
                        code: None,
                        severity: DiagnosticSeverity::Warning,
                    },
                }],
            })
        }
    }
    struct Restore(AppServices);
    impl Drop for Restore {
        fn drop(&mut self) {
            set_app_services(self.0.clone());
        }
    }
    fn seed() {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        crate::plugins::initialize();
        store::seed_plugin_editor();
        state().update(|s| {
            s.project.root = "workspace".into();
            s.project.products = vec![
                ProductInfo {
                    name: "default".into(),
                    compile_sdk_version: Some("26.0.0(26)".into()),
                    compatible_sdk_version: Some("12".into()),
                    ..Default::default()
                },
                ProductInfo {
                    name: "pro".into(),
                    compile_sdk_version: Some("18".into()),
                    compatible_sdk_version: Some("12".into()),
                    ..Default::default()
                },
            ];
            s.project.modules = ["entry", "shared"]
                .into_iter()
                .map(|name| ModuleInfo {
                    name: name.into(),
                    root: s.project.root.join(name),
                    kind: ModuleKind::Entry,
                    targets: vec![],
                    abilities: vec![],
                    device_types: vec![],
                })
                .collect();
            for f in &mut s.files {
                f.full_path = s.project.root.join(f.path.as_str());
            }
        });
        open();
    }

    #[component]
    fn Screen() -> impl IntoElement {
        seed();
        view()
            .size_full()
            .flex_col()
            .child(text(|| {
                state().with(|s| format!("Active {}", s.active_file_index.unwrap()))
            }))
            .child(
                nsh_base::button()
                    .on_press(|| {
                        let previous = configurations::active_product();
                        state().update(|s| {
                            s.profiles.items[s.profiles.active].product_name = "pro".into()
                        });
                        product_changed(&previous);
                    })
                    .child(text("Switch product")),
            )
            .child(crate::panels::migration::panel())
            .child(when(settings_open, crate::panels::migration::settings))
    }
    #[component]
    fn LevelsScreen() -> impl IntoElement {
        seed();
        assistant().update(|a| {
            a.memory = 4096;
            a.excluded.insert("shared".into());
        });
        view()
            .size_full()
            .flex_col()
            .child(
                nsh_base::button()
                    .on_press(|| {
                        let mut next = state().with_untracked(|s| s.project.clone());
                        next.products[0].compile_sdk_version = Some("30".into());
                        store::refresh_structure(next);
                    })
                    .child(text("Save profile")),
            )
            .child(
                nsh_base::button()
                    .on_press(|| {
                        store::set_draft_sdk_path("different-sdk".into());
                        store::apply_toolchain_draft();
                    })
                    .child(text("Switch SDK")),
            )
            .child(text(|| {
                assistant().with(|a| format!("Levels {:?}", a.levels.keys().collect::<Vec<_>>()))
            }))
            .child(crate::panels::migration::panel())
    }

    #[component]
    fn ModuleScreen() -> impl IntoElement {
        seed();
        view()
            .size_full()
            .flex_col()
            .child(
                nsh_base::button()
                    .on_press(|| {
                        let mut next = state().with_untracked(|s| s.project.clone());
                        next.modules[1].name = "feature".into();
                        next.modules[1].root = next.root.join("feature");
                        store::refresh_structure(next);
                    })
                    .child(text("Rename module")),
            )
            .child(
                nsh_base::button()
                    .on_press(|| {
                        state().update(|s| s.project.products.clear());
                        store::set_draft_sdk_path("single-sdk".into());
                        store::apply_toolchain_draft();
                    })
                    .child(text("Single SDK")),
            )
            .child(crate::panels::migration::panel())
    }

    #[test]
    fn empty_selection_has_a_label_and_profile_changes_update_modules_without_resetting_versions()
    -> Result<(), String> {
        let original = app_services();
        let _restore = Restore(original.clone());
        set_app_services(AppServices {
            lsp: Arc::new(Stub::default()),
            ..original
        });
        let mut config =
            nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<ModuleScreen>());
        config.viewport = nsh_engine::Size::new(px(1150.), px(550.));
        let mut ui = Headless::start(config).unwrap();
        ui.wait_for("id:migration.from")?;
        ui.press("id:migration.from")?;
        ui.wait_for("id:migration.from.18")?;
        ui.press("id:migration.from.18")?;
        ui.press("id:migration.modules")?;
        ui.press("id:migration.module.0")?;
        ui.press_key("escape")?;
        ui.wait_for("Select modules")?;
        assert!(!ui.screen().enabled("id:migration.start")?);
        ui.press("Rename module")?;
        ui.wait_for("Select modules")?;
        ui.press("id:migration.modules")?;
        ui.wait_for("role:menuitemcheckbox[feature]")?;
        ui.press("id:migration.module.2")?;
        ui.press_key("escape")?;
        ui.wait_for("feature")?;
        ui.press("id:migration.start")?;
        ui.wait_for("Scan 18 to 26 in 1 modules with 3072 MB")?;
        ui.press("Single SDK")?;
        ui.wait_for("No SDK available")?;
        ui.wait_for("API 20")?;
        assert!(!ui.screen().enabled("id:migration.from")?);
        assert!(!ui.screen().enabled("id:migration.to")?);
        assert!(!ui.screen().enabled("id:migration.start")?);
        Ok(())
    }

    #[test]
    fn structure_save_scans_same_product_and_sdk_switch_replaces_levels() -> Result<(), String> {
        let original = app_services();
        let _restore = Restore(original.clone());
        set_app_services(AppServices {
            lsp: Arc::new(Stub::default()),
            ..original
        });
        let mut config =
            nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<LevelsScreen>());
        config.viewport = nsh_engine::Size::new(px(1150.), px(550.));
        let mut ui = Headless::start(config).unwrap();
        ui.wait_for("Levels [12, 18, 26]")?;
        ui.press("Save profile")?;
        let scan = "Scan 26 to 30 in 1 modules with 4096 MB";
        ui.wait_for(scan)?;
        ui.press("Switch SDK")?;
        ui.wait_for("Levels [12, 20, 30]")?;
        ui.wait_for_gone(scan, Duration::from_secs(1))?;
        ui.press("id:migration.start")?;
        ui.wait_for("Scan 12 to 30 in 1 modules with 4096 MB")
    }

    #[test]
    fn scan_filters_settings_collapse_and_jump() -> Result<(), String> {
        let original = app_services();
        let _restore = Restore(original.clone());
        set_app_services(AppServices {
            lsp: Arc::new(Stub::default()),
            ..original
        });
        let mut config = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<Screen>());
        config.viewport = nsh_engine::Size::new(px(1150.), px(550.));
        let mut ui = Headless::start(config).unwrap();
        ui.wait_for("Active 0")?;
        ui.press("id:migration.settings")?;
        ui.wait_for("Maximum memory (MB)")?;
        ui.press("id:migration.dismiss")?;
        ui.wait_for_gone("id:migration.dialog", Duration::from_secs(1))?;
        ui.press("id:migration.from")?;
        ui.press("id:migration.from.18")?;
        ui.press("id:migration.modules")?;
        ui.press("id:migration.module.2")?;
        ui.press_key("escape")?;
        ui.wait_for_gone("id:migration.module.2", Duration::from_secs(1))?;
        ui.press("id:migration.start")?;
        let result = "Scan 18 to 26 in 1 modules with 3072 MB";
        ui.wait_for(result)?;
        ui.press("id:migration.group")?;
        ui.wait_for_gone(result, Duration::from_secs(1))?;
        ui.press("id:migration.group")?;
        ui.press("id:migration.result")?;
        ui.wait_for("Active 1")?;
        ui.press("Switch product")?;
        ui.wait_for_gone(result, Duration::from_secs(1))?;
        ui.press("id:migration.start")?;
        ui.wait_for("Scan 12 to 18 in 1 modules with 3072 MB")?;
        Ok(())
    }

    #[component]
    fn MigrateOnlyInputsScreen() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        crate::plugins::initialize();
        store::seed_plugin_editor();
        state().update(|s| {
            s.project.root = "workspace".into();
            s.project.products = vec![
                ProductInfo {
                    name: "default".into(),
                    compile_sdk_version: Some("26.0.0(26)".into()),
                    compatible_sdk_version: Some("12".into()),
                    ..Default::default()
                },
                ProductInfo {
                    name: "pro".into(),
                    compile_sdk_version: Some("18".into()),
                    compatible_sdk_version: Some("12".into()),
                    ..Default::default()
                },
            ];
            s.project.modules = vec![ModuleInfo {
                name: "entry".into(),
                root: s.project.root.join("entry"),
                kind: ModuleKind::Entry,
                targets: vec![],
                abilities: vec![],
                device_types: vec![],
            }];
        });
        open_migrate();
        view()
            .size_full()
            .flex_col()
            .child(
                nsh_base::button()
                    .on_press(|| {
                        let previous = configurations::active_product();
                        state().update(|s| {
                            s.profiles.items[s.profiles.active].product_name = "pro".into()
                        });
                        product_changed(&previous);
                    })
                    .child(text("Switch migrate product")),
            )
            .child(
                nsh_base::button()
                    .on_press(|| {
                        store::set_draft_sdk_path("migrate-sdk".into());
                        store::apply_toolchain_draft();
                    })
                    .child(text("Switch migrate SDK")),
            )
            .child(text(|| {
                assistant().with(|a| {
                    format!(
                        "MigReady {} {} {}..{} {} {:?}",
                        a.migrate_visible,
                        a.visible,
                        a.from,
                        a.to,
                        a.migrate_categories.len(),
                        a.levels.keys().collect::<Vec<_>>()
                    )
                })
            }))
            .child(crate::panels::migration::migrate_panel())
    }

    #[test]
    fn product_and_sdk_changes_reconfigure_migrate_assistant_without_opening_api_change()
    -> Result<(), String> {
        let original = app_services();
        let _restore = Restore(original.clone());
        set_app_services(AppServices {
            lsp: Arc::new(Stub::default()),
            ..original
        });
        let mut config =
            nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<MigrateOnlyInputsScreen>());
        config.viewport = nsh_engine::Size::new(px(1150.), px(720.));
        let mut ui = Headless::start(config).unwrap();
        ui.wait_for("MigReady true false 12..26 5 [12, 18, 26]")?;
        ui.press("Switch migrate product")?;
        ui.wait_for("MigReady true false 12..18 5 [12, 18, 26]")?;
        assert!(ui.screen().enabled("id:migration.migrate.start")?);

        ui.press("Switch migrate SDK")?;
        ui.wait_for("MigReady true false 12..18 5 [12, 18, 20]")?;
        assert!(ui.screen().enabled("id:migration.migrate.start")?);
        Ok(())
    }
}
