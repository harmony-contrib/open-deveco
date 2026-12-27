//! Per-pane plugin top-of-editor banners (`ui.editorBanner`).
//! Evaluates open split editor buffers asynchronously off the UI thread and merges
//! validated plugin banners into the shared `editor::banner` / `store::banners` stack.
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

use nsh_core::prelude::*;
use open_deveco_core::plugin::{
    Catalog, Request, Response,
    host::PluginEditorBannerUpdate,
    ui::{
        BannerSeverity, EditorBannerConfig, EditorBannerInput, EditorBannerItem, EditorBannerOutput,
    },
};
use serde_json::Value;

use super::{
    Target,
    commands::dispatch,
    controller::{background_task, catalog, generation_is_current},
};
use crate::store::{self, GroupId};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ResolvedPluginBanner {
    pub plugin_id: String,
    pub extension_id: String,
    pub id: String,
    pub message: String,
    pub severity: BannerSeverity,
    pub dismissible: bool,
    pub persistent_dismiss: bool,
    pub priority: i32,
    pub actions: Vec<ResolvedBannerAction>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ResolvedBannerAction {
    pub label: String,
    pub command: String,
    pub primary: bool,
}

type BannerPushKey = (String, String, Option<String>);
type BannerPushEntry = (u64, Vec<EditorBannerItem>);

#[derive(Clone, Default)]
struct Store {
    panes: BTreeMap<GroupId, PaneEntry>,
    pushed: BTreeMap<BannerPushKey, BannerPushEntry>,
    watched_groups: BTreeSet<GroupId>,
}

#[derive(Clone, Default)]
struct PaneEntry {
    serial: u64,
    path: Option<PathBuf>,
    banners: Vec<ResolvedPluginBanner>,
}

fn store_signal() -> Signal<Store> {
    crate::projects::local::<Store>()
}

fn sanitize_items(
    plugin_id: &str,
    extension_id: &str,
    priority: i32,
    items: Vec<EditorBannerItem>,
    snapshot: &Catalog,
) -> Vec<ResolvedPluginBanner> {
    items
        .into_iter()
        .take(8)
        .filter(|item| item.validate().is_ok())
        .map(|item| {
            let actions = item
                .actions
                .into_iter()
                .filter(|a| {
                    snapshot
                        .commands
                        .iter()
                        .any(|c| c.plugin_id == plugin_id && c.id == a.command)
                })
                .map(|a| ResolvedBannerAction {
                    label: a.label,
                    command: a.command,
                    primary: a.primary,
                })
                .collect();
            ResolvedPluginBanner {
                plugin_id: plugin_id.to_owned(),
                extension_id: extension_id.to_owned(),
                id: format!("plugin:{plugin_id}:{extension_id}:{}", item.id),
                message: item.message,
                severity: item.severity,
                dismissible: item.dismissible,
                persistent_dismiss: item.persistent_dismiss,
                priority,
                actions,
            }
        })
        .collect()
}

pub(crate) fn sync_catalog(snapshot: &Catalog) {
    let valid_exts: BTreeSet<(&str, &str)> = snapshot
        .extensions
        .iter()
        .filter(|ext| ext.point == "ui.editorBanner" && ext.version == 1)
        .map(|ext| (ext.plugin_id.as_str(), ext.id.as_str()))
        .collect();
    store_signal().update(|s| {
        s.pushed.retain(|(pid, eid, _), (generation, _)| {
            *generation == snapshot.generation && valid_exts.contains(&(pid.as_str(), eid.as_str()))
        });
        for pane in s.panes.values_mut() {
            pane.serial += 1;
            pane.banners
                .retain(|b| valid_exts.contains(&(b.plugin_id.as_str(), b.extension_id.as_str())));
        }
    });
    refresh_watched();
}

pub(crate) fn retire_all() {
    store_signal().set(Store::default());
}

pub(crate) fn apply_live_update(update: PluginEditorBannerUpdate) {
    let snapshot = catalog();
    if update.generation != snapshot.generation {
        return;
    }
    let valid = snapshot.extensions.iter().any(|ext| {
        ext.plugin_id == update.plugin_id
            && ext.point == "ui.editorBanner"
            && ext.id == update.extension_id
    });
    if !valid {
        return;
    }
    store_signal().update(|s| {
        if update.banners.is_empty() {
            s.pushed
                .remove(&(update.plugin_id, update.extension_id, update.path));
        } else {
            s.pushed.insert(
                (update.plugin_id, update.extension_id, update.path),
                (update.generation, update.banners),
            );
        }
    });
}

pub(crate) fn apply_command_response(plugin_id: &str, response: &Response) {
    if let Some(raw) = response
        .data
        .get("editor_banners")
        .filter(|v| v.is_object())
        && let Some(ext_id) = raw.get("extension_id").and_then(Value::as_str)
        && let Ok(out) = serde_json::from_value::<EditorBannerOutput>(raw.clone())
    {
        let snapshot = catalog();
        let valid = snapshot.extensions.iter().any(|ext| {
            ext.plugin_id == plugin_id && ext.point == "ui.editorBanner" && ext.id == ext_id
        });
        if valid {
            let path = raw.get("path").and_then(Value::as_str).map(str::to_owned);
            store_signal().update(|s| {
                s.pushed.insert(
                    (plugin_id.to_owned(), ext_id.to_owned(), path),
                    (snapshot.generation, out.accepted()),
                );
            });
            refresh_watched();
        }
    }
}

fn pane_snapshot(group: GroupId) -> Option<(PathBuf, String, u32, bool, bool)> {
    let idx = store::pane_file_index(group)?;
    let file = store::plugin_file(idx)?;
    let line_count = file.content.as_ref().map_or(0, |c| {
        c.lines().count().max(usize::from(!c.is_empty())) as u32
    });
    let read_only = store::format::locked(group);
    let lang = store::pane_language(group).to_string();
    Some((file.full_path, lang, line_count, read_only, file.dirty))
}

pub(crate) fn refresh_pane(group: GroupId) {
    let snapshot = catalog();
    let Some((full_path, language, line_count, read_only, dirty)) = pane_snapshot(group) else {
        store_signal().update(|s| {
            let entry = s.panes.entry(group).or_default();
            entry.serial += 1;
            entry.path = None;
            entry.banners.clear();
        });
        return;
    };

    let rel_path = full_path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or_default()
        .to_owned();
    let locale = store::ui_language().tag().to_owned();
    let generation = snapshot.generation;

    let matching: Vec<(String, String, i32)> = snapshot
        .contributions("ui.editorBanner", 1)
        .filter(|ext| ext.executable)
        .filter_map(|ext| {
            let cfg: EditorBannerConfig = serde_json::from_value(ext.config.clone()).ok()?;
            cfg.validate().ok()?;
            cfg.matches(&rel_path, &language)
                .then(|| (ext.id.clone(), ext.plugin_id.clone(), cfg.priority))
        })
        .collect();

    let mut next_serial = 0;
    store_signal().update(|s| {
        let entry = s.panes.entry(group).or_default();
        entry.serial += 1;
        if entry.path.as_ref() != Some(&full_path) {
            entry.path = Some(full_path.clone());
            entry.banners.clear();
        }
        if matching.is_empty() {
            entry.banners.clear();
        }
        next_serial = entry.serial;
    });

    if matching.is_empty() {
        return;
    }

    let reqs: Vec<(String, String, i32, Request)> = matching
        .into_iter()
        .map(|(ext_id, plugin_id, priority)| {
            let input = EditorBannerInput {
                point: "ui.editorBanner".into(),
                path: rel_path.clone(),
                language: language.clone(),
                line_count,
                read_only,
                dirty,
                locale: locale.clone(),
            };
            let req = Request {
                generation,
                kind: "extension".into(),
                command: ext_id.clone(),
                data: serde_json::to_value(input).unwrap_or(Value::Null),
                ..Default::default()
            };
            (ext_id, plugin_id, priority, req)
        })
        .collect();

    background_task(
        move |service| {
            let mut collected = Vec::new();
            for (ext_id, plugin_id, priority, req) in reqs {
                if let Ok(resp) = service.invoke_background(req)
                    && let Ok(parsed) = serde_json::from_value::<EditorBannerOutput>(resp.data)
                {
                    collected.push((ext_id, plugin_id, priority, parsed.accepted()));
                }
            }
            Ok(collected)
        },
        move |result| {
            if !generation_is_current(generation) {
                return;
            }
            let Ok(items_by_ext) = result else {
                return;
            };
            let snapshot = catalog();
            let mut merged = Vec::new();
            for (ext_id, plugin_id, priority, items) in items_by_ext {
                merged.extend(sanitize_items(
                    &plugin_id, &ext_id, priority, items, &snapshot,
                ));
            }
            store_signal().update(|s| {
                let Some(entry) = s.panes.get_mut(&group) else {
                    return;
                };
                if entry.serial != next_serial || entry.path.as_ref() != Some(&full_path) {
                    return;
                }
                entry.banners = merged;
            });
        },
    );
}

pub(crate) fn refresh_watched() {
    let groups: Vec<GroupId> = store_signal().with_untracked(|s| {
        if s.watched_groups.is_empty() {
            s.panes.keys().copied().collect()
        } else {
            s.watched_groups.iter().copied().collect()
        }
    });
    for group in groups {
        refresh_pane(group);
    }
}

pub(crate) fn watch_pane(group: GroupId) {
    store_signal().update(|s| {
        s.watched_groups.insert(group);
    });
    let doc = computed(move || {
        let snap = pane_snapshot(group);
        let generation = catalog().generation;
        let locale = store::ui_language().tag();
        (generation, locale, snap)
    });
    effect(move || {
        let _ = doc.get();
        untracked(|| refresh_pane(group));
    });
}

pub(crate) fn for_pane(group: GroupId, path: Option<&Path>) -> Vec<ResolvedPluginBanner> {
    let snapshot = catalog();
    let rel_name = path
        .and_then(|p| p.file_name().and_then(|s| s.to_str()))
        .unwrap_or_default();
    store_signal().with(|s| {
        let mut out = Vec::new();
        if let Some(entry) = s.panes.get(&group)
            && entry.path.as_deref() == path
        {
            out.extend(entry.banners.iter().cloned());
        }
        for ((plugin_id, ext_id, target_path), (generation, items)) in &s.pushed {
            if *generation != snapshot.generation {
                continue;
            }
            if let Some(expected) = target_path.as_deref()
                && expected != rel_name
                && path.is_none_or(|p| !p.ends_with(expected))
            {
                continue;
            }
            out.extend(sanitize_items(
                plugin_id,
                ext_id,
                0,
                items.clone(),
                &snapshot,
            ));
        }
        out.sort_by(|a, b| b.priority.cmp(&a.priority).then_with(|| a.id.cmp(&b.id)));
        out
    })
}

pub(crate) fn invoke_banner_action(group: GroupId, plugin_id: &str, command: &str) {
    let current = catalog();
    if !current
        .commands
        .iter()
        .any(|c| c.plugin_id == plugin_id && c.id == command)
    {
        return;
    }
    store::focus_group(group);
    dispatch("commandPalette", &Target::focused(), command);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::{LanguageOption, init_i18n};
    use nsh_core::platform::ColorScheme;
    use nsh_engine::{EngineConfig, Size};
    use nsh_testing::{Headless, windowed_root};
    use open_deveco_core::plugin::{
        Command, Extension, PluginInfo, PluginService, ui::EditorBannerAction,
    };
    use std::{
        sync::{Arc, Mutex},
        time::Duration,
    };

    struct BannerService {
        catalog: Mutex<Catalog>,
        invoked: Mutex<Vec<String>>,
    }

    impl BannerService {
        fn new(catalog: Catalog) -> Self {
            Self {
                catalog: Mutex::new(catalog),
                invoked: Mutex::new(Vec::new()),
            }
        }
    }

    impl PluginService for BannerService {
        fn catalog(&self) -> Arc<Catalog> {
            Arc::new(self.catalog.lock().unwrap().clone())
        }

        fn invoke_background(&self, req: Request) -> Result<Response, String> {
            if req.kind == "extension" && req.command == "demo.banner" {
                let path = req.data["path"].as_str().unwrap_or_default().to_owned();
                let mut items = Vec::new();
                if path.ends_with(".ets") {
                    items.push(EditorBannerItem {
                        id: "lint-notice".into(),
                        message: "ArkTS lint rule upgrade available".into(),
                        severity: BannerSeverity::Warning,
                        dismissible: true,
                        persistent_dismiss: false,
                        actions: vec![
                            EditorBannerAction {
                                label: "Upgrade Rules".into(),
                                command: "demo.upgrade".into(),
                                primary: true,
                                ..Default::default()
                            },
                            EditorBannerAction {
                                label: "Spoofed".into(),
                                command: "other.forged".into(),
                                primary: false,
                                ..Default::default()
                            },
                        ],
                    });
                }
                return Ok(Response {
                    data: serde_json::json!({ "banners": items }),
                    ..Default::default()
                });
            }
            if req.kind == "command" {
                self.invoked.lock().unwrap().push(req.command.clone());
                return Ok(Response {
                    message: Some(format!("Executed {}", req.command)),
                    ..Default::default()
                });
            }
            Ok(Response::default())
        }
    }

    fn banner_catalog() -> Catalog {
        Catalog {
            generation: 1,
            workspace_active: true,
            plugins: vec![PluginInfo {
                id: "demo".into(),
                name: "Demo".into(),
                enabled: true,
                authorized: true,
                global_authorized: true,
                ..Default::default()
            }],
            commands: vec![Command {
                id: "demo.upgrade".into(),
                plugin_id: "demo".into(),
                title: "Upgrade".into(),
                ..Default::default()
            }],
            extensions: vec![Extension {
                id: "demo.banner".into(),
                plugin_id: "demo".into(),
                point: "ui.editorBanner".into(),
                version: 1,
                executable: true,
                config: serde_json::json!({
                    "extensions": ["ets"],
                    "priority": 10
                }),
            }],
            ..Default::default()
        }
    }

    #[test]
    fn banner_filtering_priority_action_validation_and_live_push() -> Result<(), String> {
        #[component]
        fn UnitHost() -> impl IntoElement {
            crate::projects::test_scope();
            init_i18n(LanguageOption::En);
            let svc = Arc::new(BannerService::new(banner_catalog()));
            super::super::controller::set_test_service(svc);

            // Live pushed banners filter by extension + strip unowned commands
            apply_live_update(PluginEditorBannerUpdate {
                plugin_id: "demo".into(),
                extension_id: "demo.banner".into(),
                generation: 1,
                path: Some("Index.ets".into()),
                banners: vec![EditorBannerItem {
                    id: "critical".into(),
                    message: "Strict mode required".into(),
                    severity: BannerSeverity::Error,
                    dismissible: false,
                    persistent_dismiss: false,
                    actions: vec![
                        EditorBannerAction {
                            label: "Fix Now".into(),
                            command: "demo.upgrade".into(),
                            primary: true,
                            ..Default::default()
                        },
                        EditorBannerAction {
                            label: "Bad".into(),
                            command: "evil.cmd".into(),
                            primary: false,
                            ..Default::default()
                        },
                    ],
                }],
            });

            let matched = for_pane(GroupId::PRIMARY, Some(Path::new("/proj/Index.ets")));
            assert_eq!(matched.len(), 1);
            assert_eq!(matched[0].id, "plugin:demo:demo.banner:critical");
            assert_eq!(matched[0].actions.len(), 1);
            assert_eq!(matched[0].actions[0].command, "demo.upgrade");
            assert!(!matched[0].dismissible);

            let unmatched = for_pane(GroupId::PRIMARY, Some(Path::new("/proj/main.rs")));
            assert!(unmatched.is_empty());

            retire_all();
            assert!(for_pane(GroupId::PRIMARY, Some(Path::new("/proj/Index.ets"))).is_empty());
            view().child(nsh_core::prelude::text("BANNER_UNIT_OK"))
        }
        let mut app = Headless::start(EngineConfig::new(windowed_root::<UnitHost>())).unwrap();
        app.wait_for("BANNER_UNIT_OK")
    }

    static BANNER_SVC: Mutex<Option<Arc<BannerService>>> = Mutex::new(None);

    #[component]
    fn BannerSplitHarness() -> impl IntoElement {
        crate::projects::test_scope();
        crate::theme::apply_ide_theme();
        init_i18n(LanguageOption::En);
        crate::plugins::initialize();
        let svc = BANNER_SVC.lock().unwrap().as_ref().unwrap().clone();
        super::super::controller::set_test_service(svc.clone());
        store::banners::seed_editor_document("/proj/entry/Index.ets", "let a = 1;");
        store::split_tab(0, store::SplitDirection::Right);
        watch_pane(GroupId::PRIMARY);
        watch_pane(GroupId::SPLIT);
        view()
            .size_full()
            .flex_col()
            .gap_2()
            .child(
                view()
                    .flex_row()
                    .gap_2()
                    .child(crate::controls::secondary_button("Add Lock Banner", || {
                        store::banners::seed_sdk("/Sdk/ets", "18");
                        store::banners::seed_editor_document(
                            "/Sdk/ets/api/ReadOnly.ets",
                            "export const X = 1;",
                        );
                        store::split_tab(0, store::SplitDirection::Right);
                    }))
                    .child(crate::controls::secondary_button(
                        "Push Error Banner",
                        || {
                            apply_live_update(PluginEditorBannerUpdate {
                                plugin_id: "demo".into(),
                                extension_id: "demo.banner".into(),
                                generation: 1,
                                path: None,
                                banners: vec![EditorBannerItem {
                                    id: "locked-banner".into(),
                                    message: "Non-dismissible critical policy".into(),
                                    severity: BannerSeverity::Error,
                                    dismissible: false,
                                    persistent_dismiss: false,
                                    actions: vec![EditorBannerAction {
                                        label: "Apply Policy".into(),
                                        command: "demo.upgrade".into(),
                                        primary: true,
                                        ..Default::default()
                                    }],
                                }],
                            });
                        },
                    )),
            )
            .child(crate::editor::banner::slot(GroupId::PRIMARY))
            .child(crate::editor::banner::slot(GroupId::SPLIT))
    }

    #[test]
    fn plugin_banners_render_across_split_panes_with_actions_and_coexistence() -> Result<(), String>
    {
        let mut light_bg = None;
        let mut dark_bg = None;
        for scheme in [ColorScheme::Light, ColorScheme::Dark] {
            let svc = Arc::new(BannerService::new(banner_catalog()));
            *BANNER_SVC.lock().unwrap() = Some(svc.clone());
            let mut config = EngineConfig::new(windowed_root::<BannerSplitHarness>());
            config.environment.os = nsh_core::platform::Os::MacOs;
            config.environment.color_scheme = scheme;
            config.viewport = Size::new(px(1100.), px(520.));
            let mut app = Headless::start(config).unwrap();

            // Primary and split panes both receive the evaluated plugin banner & strip unowned actions
            app.wait_for("id:editor-banners >> id:editor-banner.plugin")?;
            app.wait_for("id:editor-banners.split >> id:editor-banner.plugin")?;
            app.wait_for("ArkTS lint rule upgrade available")?;
            app.wait_for("id:editor-banners >> id:editor-banner.plugin.demo.upgrade")?;
            assert!(
                !app.screen()
                    .matches("id:editor-banner.plugin.other.forged")?
            );

            let bg = app
                .screen()
                .view_style("id:editor-banners >> id:editor-banner.plugin")?
                .and_then(|s| s.background_color);
            assert!(bg.is_some());
            if scheme == ColorScheme::Light {
                light_bg = bg;
            } else {
                dark_bg = bg;
            }

            // Clicking action dispatches the plugin command and clears cleanly when dismissed
            app.press("id:editor-banners >> id:editor-banner.plugin.demo.upgrade")?;
            app.wait_until(
                "plugin banner command invoked",
                Duration::from_secs(2),
                |_| svc.invoked.lock().unwrap().as_slice() == ["demo.upgrade"],
            )?;

            app.press("id:editor-banners >> id:editor-banner.plugin.dismiss")?;
            app.wait_for_gone("id:editor-banner.plugin", Duration::from_secs(1))?;

            // Built-in banner coexists with non-dismissible pushed plugin error banner
            app.press("Add Lock Banner")?;
            app.wait_for("id:editor-banners >> id:editor-banner.sdk-file")?;
            app.press("Push Error Banner")?;
            app.wait_for("Non-dismissible critical policy")?;
            app.wait_for("id:editor-banners >> id:editor-banner.sdk-file")?;
            assert!(!app.screen().matches("id:editor-banner.plugin.dismiss")?);
        }
        assert_ne!(light_bg, dark_bg);
        Ok(())
    }
}
