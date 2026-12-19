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
        self.from > 0
            && self.from < self.to
            && self.modules.iter().any(|m| !self.excluded.contains(m))
    }
    fn configure(&mut self, project: &ProjectInfo, product: &str) {
        let (min, target) = versions(project, product);
        self.visible = true;
        self.modules = project.modules.iter().map(|m| m.name.clone()).collect();
        self.excluded.retain(|name| self.modules.contains(name));
        if self.memory == 0 {
            self.memory = 3072;
        }
        for level in [min, target].into_iter().flatten() {
            self.levels
                .entry(level)
                .or_insert_with(|| format!("API {level}"));
        }
        self.to = target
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
    global::<Assistant>()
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
    state().update(|s| {
        s.active_bottom_tab = BottomTab::ApiChange;
        s.show_bottom_panel = true;
        s.maximized_bottom_tab = None;
    });
}

pub(crate) fn open() {
    show();
    let product = configurations::active_product();
    let project = state().with_untracked(|s| s.project.clone());
    assistant().update(|a| {
        if !a.visible || !a.valid() {
            a.configure(&project, &product)
        }
    });
    let lsp = app_services().lsp;
    Query::MigrationVersions.schedule(
        move |_, _| Ok(lsp.api_versions()),
        move |reply| {
            assistant().update(|a| match reply {
                Ok(versions) => {
                    a.levels.extend(versions);
                    if !a.valid() && !a.busy {
                        a.configure(&project, &product)
                    }
                }
                Err(err) => a.error = Some(err),
            })
        },
    );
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
            if old == new || updated.root != super::current_project_root() {
                return;
            }
            let range = [(old.1, new.1), (old.0, new.0), (new.0, new.1)]
                .into_iter()
                .find_map(|(a, b)| {
                    let (a, b) = (a?, b?);
                    (a != b).then_some((a.min(b), a.max(b)))
                });
            state().update(|s| s.project = updated.clone());
            if let Some((from, to)) = range {
                cancel();
                open();
                assistant().update(|s| {
                    s.configure(&updated, &product);
                    s.excluded.clear();
                    for n in [from, to] {
                        s.levels.entry(n).or_insert_with(|| format!("API {n}"));
                    }
                    s.from = from;
                    s.to = to;
                });
                scan();
            }
        },
    );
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
    struct Stub;
    impl LspService for Stub {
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
    #[component]
    fn Screen() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        crate::plugins::initialize();
        store::seed_plugin_editor();
        state().update(|s| {
            s.project.root = "workspace".into();
            s.project.products = vec![ProductInfo {
                compile_sdk_version: Some("26.0.0(26)".into()),
                compatible_sdk_version: Some("12".into()),
                ..Default::default()
            }];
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
        view()
            .size_full()
            .flex_col()
            .child(text(|| {
                state().with(|s| format!("Active {}", s.active_file_index.unwrap()))
            }))
            .child(crate::panels::migration::panel())
            .child(when(settings_open, crate::panels::migration::settings))
    }
    #[test]
    fn scan_filters_settings_collapse_and_jump() -> Result<(), String> {
        let original = app_services();
        let _restore = Restore(original.clone());
        set_app_services(AppServices {
            lsp: Arc::new(Stub),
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
        ui.press("id:migration.start")?;
        let result = "Scan 18 to 26 in 1 modules with 3072 MB";
        ui.wait_for(result)?;
        ui.press("id:migration.group")?;
        ui.wait_for_gone(result, Duration::from_secs(1))?;
        ui.press("id:migration.group")?;
        ui.press("id:migration.result")?;
        ui.wait_for("Active 1")?;
        Ok(())
    }
}
