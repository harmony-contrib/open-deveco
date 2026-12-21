//! The tool window keeps its last scan while hidden. A project switch invalidates every ticket.
use super::{BottomTab, app_services, configurations, requests::Query, sdk, state};
use nsh_core::prelude::*;
use open_deveco_core::{ApiMigrationReport, ApiMigrationRequest, ProjectInfo};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

#[derive(Clone, Default)]
pub(crate) struct Assistant {
    pub visible: bool,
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
        self.visible = true;
        self.sync_modules(project);
        if self.memory == 0 {
            self.memory = 3072;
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
    assistant().set(Assistant::default());
}

fn show() {
    state().update(|s| s.open_tool(BottomTab::ApiChange));
}

pub(crate) fn open() {
    show();
    configure();
}

// Product and SDK changes do not edit the buffer. Revoke pending
// diagnostics and fixes explicitly, even when the active file did not change.
pub(super) fn product_changed(previous: &str) {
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
    if retire_scan() {
        configure();
    }
}

// Keep user choices but discard the old SDK catalog, results and pending requests.
fn retire_scan() -> bool {
    Query::Migration.cancel();
    Query::MigrationVersions.cancel();
    let old = assistant().get_untracked();
    assistant().set(Assistant {
        memory: old.memory,
        modules: old.modules,
        excluded: old.excluded,
        settings: old.settings,
        ..Default::default()
    });
    old.visible
}

fn configure() {
    let product = configurations::active_product();
    modules_changed();
    assistant().update(|a| {
        if !a.visible || !a.has_version_pair() {
            state().with_untracked(|s| a.configure(&s.project, &product))
        }
    });
    let lsp = app_services().lsp;
    Query::MigrationVersions.schedule(
        move |_, _| Ok(lsp.api_versions()),
        move |reply| {
            assistant().update(|a| match reply {
                Ok(versions) => {
                    a.levels.extend(versions);
                    if !a.has_version_pair() && !a.busy {
                        state().with_untracked(|s| a.configure(&s.project, &product))
                    }
                }
                Err(err) => a.error = Some(err),
            })
        },
    );
}

// Scaffolding and profile edits can add/remove modules without changing the
// product or its SDK levels. Keep a manually selected version pair intact.
fn modules_changed() {
    state().with_untracked(|s| {
        if assistant().with_untracked(|a| {
            a.visible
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
        open();
        assistant().update(|s| {
            for n in [from, to] {
                s.levels.entry(n).or_insert_with(|| format!("API {n}"));
            }
            s.from = from;
            s.to = to;
        });
        scan();
    } else if visible {
        configure();
    }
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
}
