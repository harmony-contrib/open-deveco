mod formatting;

use super::Query;
use super::{AppScreen, active_file_snapshot, query_document, state};
use nsh_base::button;
use nsh_core::prelude::*;
use nsh_testing::Headless;
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};

#[component]
fn QueryScreen() -> impl IntoElement {
    crate::plugins::initialize();
    crate::store::seed_plugin_editor();
    state().update(|s| s.screen = AppScreen::Workspace);
    let answer = signal(String::from("Waiting"));
    let ui_thread = std::thread::current().id();
    view()
        .flex_col()
        .child(
            button()
                .on_press(move || {
                    let (path, text) = active_file_snapshot().unwrap();
                    let calls = Arc::new(AtomicUsize::new(0));
                    for index in 0..12 {
                        let calls = calls.clone();
                        query_document(
                            Query::Completion,
                            &path,
                            &text,
                            move |_, filename, content| {
                                let call = calls.fetch_add(1, Ordering::Relaxed) + 1;
                                assert_ne!(ui_thread, std::thread::current().id());
                                assert_eq!(filename.to_str(), Some("active.ets"));
                                assert_eq!(content, "abc");
                                Ok(format!("Reply {index} from call {call}"))
                            },
                            move |result| answer.set(result.unwrap()),
                        );
                    }
                })
                .child(text("Request completions")),
        )
        .child(text(move || answer.get()))
}

#[test]
fn builtin_document_queries_coalesce_and_run_off_the_engine_thread() -> Result<(), String> {
    let mut ui = Headless::start(nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<
        QueryScreen,
    >()))
    .expect("query queue");
    ui.wait_for("Waiting")?;
    ui.press("Request completions")?;
    ui.wait_for("Reply 11 from call 1")
}

mod refactoring {
    use crate::{
        i18n::{LanguageOption, init_i18n},
        services::{app_services, set_app_services},
        store,
    };
    use nsh_base::button;
    use nsh_core::prelude::*;
    use nsh_testing::Headless;
    use open_deveco_core::{
        AppServices, CoreResult, Diagnostic, FileEdit, LanguageId, LspService, TextEdit,
        TextPosition, TextRange, WorkspaceEdit, WorkspaceEditSnapshot,
        plugin::{Catalog, Extension, Language, PluginInfo, PluginService},
    };
    use std::{
        path::Path,
        sync::{
            Arc,
            atomic::{AtomicU64, Ordering},
        },
        time::Duration,
    };

    #[derive(Default)]
    struct Provider {
        generation: AtomicU64,
        hint_queries: AtomicU64,
    }

    impl PluginService for Provider {
        fn catalog(&self) -> Arc<Catalog> {
            Arc::new(Catalog {
                workspace_active: true,
                generation: self.generation.load(Ordering::Acquire),
                plugins: vec![PluginInfo {
                    id: "demo".into(),
                    enabled: true,
                    authorized: true,
                    ..Default::default()
                }],
                languages: vec![Language {
                    id: "demo.aux".into(),
                    plugin_id: "demo".into(),
                    targets: vec!["arkts".into(), "rust".into()],
                    ..Default::default()
                }],
                extensions: vec![Extension {
                    id: "demo.extract".into(),
                    point: "refactor.provider".into(),
                    executable: true,
                    version: 1,
                    plugin_id: "demo".into(),
                    config: serde_json::json!({"language":"demo.aux","kind":"extract","title":"Extract example"}),
                }],
                ..Default::default()
            })
        }
    }

    impl LspService for Provider {
        fn name(&self) -> &'static str {
            "test refactorings"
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
        fn inlay_hints(
            &self,
            _: &Path,
            _: &str,
            _: TextRange,
        ) -> CoreResult<Vec<open_deveco_core::InlayHint>> {
            Ok(vec![open_deveco_core::InlayHint {
                label: format!(
                    "resource query {}",
                    self.hint_queries.fetch_add(1, Ordering::SeqCst)
                ),
                kind: None,
                position: Default::default(),
            }])
        }
        fn refactor(
            &self,
            path: &Path,
            content: &str,
            provider: &str,
            _: TextRange,
            _: &str,
        ) -> CoreResult<WorkspaceEdit> {
            assert_eq!(provider, "demo.extract");
            let root = path.parent().unwrap();
            let next = if content == "abc" { "first" } else { "second" };
            let mut snapshot = WorkspaceEditSnapshot {
                root: Some(root.to_owned()),
                generation: self.generation.load(Ordering::Acquire),
                inventory_revision: None,
                documents: Default::default(),
            };
            let mut file_edits = vec![];
            for name in ["active.ets", "inactive.rs"] {
                let file = root.join(name);
                snapshot.documents.insert(file.clone(), (1, content.into()));
                file_edits.push(FileEdit {
                    file,
                    edits: vec![TextEdit {
                        range: TextRange {
                            start: TextPosition { line: 0, column: 0 },
                            end: TextPosition {
                                line: 0,
                                column: content.encode_utf16().count() as u32,
                            },
                        },
                        new_text: next.into(),
                    }],
                });
            }
            Ok(WorkspaceEdit {
                snapshot: Some(Arc::new(snapshot)),
                file_edits,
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
    fn ResourceHints() -> impl IntoElement {
        crate::plugins::initialize();
        store::seed_plugin_editor_arkts("Text($r('app.string.title'))");
        store::state().update(|s| s.preferences.inlay_hints = true);
        store::watch_inlay_hints(false);
        view()
            .flex_col()
            .child(
                button()
                    .on_press(|| {
                        store::state().update(|s| {
                            store::project::replace_resources(
                                s,
                                vec![open_deveco_core::ResourceEntry {
                                    module_name: "entry".into(),
                                    kind: "string".into(),
                                    name: "title".into(),
                                    resource_expr: "app.string.title".into(),
                                    value: "Updated".into(),
                                    qualifier: "base".into(),
                                    file_path: "string.json".into(),
                                    line: 1,
                                }],
                            );
                        })
                    })
                    .child(text("Publish resource index")),
            )
            .child(text(|| {
                store::inlay_hints(false)
                    .into_iter()
                    .next()
                    .map(|h| h.label)
                    .unwrap_or_default()
            }))
    }

    #[test]
    fn resource_changes_requery_hints_without_switching_tabs() -> Result<(), String> {
        let original = app_services();
        let _restore = Restore(original.clone());
        set_app_services(AppServices {
            lsp: Arc::new(Provider::default()),
            ..original
        });
        let mut ui = Headless::start(nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<
            ResourceHints,
        >()))
        .unwrap();
        ui.wait_for("resource query 0")?;
        ui.press("Publish resource index")?;
        ui.wait_for("resource query 1")
    }

    #[component]
    fn Workspace() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        init_i18n(LanguageOption::En);
        crate::plugins::initialize();
        store::seed_plugin_editor();
        store::state().update(|s| {
            s.project.root = "workspace".into();
            for file in &mut s.files {
                file.full_path = s.project.root.join(file.path.as_str());
            }
            s.files[1].language = LanguageId::Rust;
        });
        view()
            .size_full()
            .flex_col()
            .child(text(|| {
                store::state().with(|s| {
                    format!(
                        "Buffers {} {}",
                        s.files[0].content.as_deref().unwrap(),
                        s.files[1].content.as_deref().unwrap()
                    )
                })
            }))
            .child(
                button()
                    .on_press(|| store::update_active_content("edited".into()))
                    .child(text("Change source")),
            )
            .child(crate::workspace::workspace_shell())
    }

    fn menu(ui: &mut Headless, item: &str) -> Result<(), String> {
        ui.press("Refactor")?;
        ui.wait_for(item)?;
        ui.press(item)?;
        // The buffer can change before the popup overlay retires. A stable
        // sibling identifies the popup even when the chosen action vanishes.
        ui.wait_for_gone("Rename Symbol", Duration::from_secs(1))
    }
    fn preview(ui: &mut Headless) -> Result<(), String> {
        menu(ui, "Plugin Refactorings")?;
        ui.wait_for("Extract example")?;
        ui.press("Extract example")?;
        ui.wait_for("Do Refactor")
    }

    #[test]
    fn refactor_menu_previews_multi_file_changes_and_replays_only_current_history()
    -> Result<(), String> {
        let service = Arc::new(Provider {
            generation: AtomicU64::new(1),
            ..Default::default()
        });
        let original = app_services();
        let _restore = Restore(original.clone());
        set_app_services(AppServices {
            plugins: service.clone(),
            lsp: service.clone(),
            ..original
        });
        // Reserve room for both the full toolbar and the expanded in-window menu.
        let mut config = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<Workspace>());
        config.environment.os = nsh_core::platform::Os::Linux;
        config.viewport = nsh_engine::Size::new(px(1970.), px(920.));
        let mut ui = Headless::start(config).expect("workspace");
        ui.wait_for("Buffers abc abc")?;
        preview(&mut ui)?;
        ui.wait_for("Buffers abc abc")?;
        ui.press("Cancel")?;
        ui.wait_for_gone("Do Refactor", Duration::from_secs(1))?;
        for (before, after) in [("abc", "first"), ("first", "second")] {
            preview(&mut ui)?;
            ui.wait_for(&format!("Buffers {before} {before}"))?;
            ui.press("Do Refactor")?;
            ui.wait_for(&format!("Buffers {after} {after}"))?;
        }
        for (action, expected) in [
            ("Undo Plugin Changes", "first"),
            ("Undo Plugin Changes", "abc"),
            ("Redo Plugin Changes", "first"),
            ("Redo Plugin Changes", "second"),
            ("Undo Plugin Changes", "first"),
        ] {
            menu(&mut ui, action)?;
            if action == "Undo Plugin Changes" {
                ui.wait_for("Undo Extract example across 2 files?")?;
                ui.press("id:undo.confirm")?;
            }
            ui.wait_for(&format!("Buffers {expected} {expected}"))?;
        }

        // A changed authorization generation retires a pending preview.
        preview(&mut ui)?;
        service.generation.store(2, Ordering::Release);
        ui.press("Do Refactor")?;
        ui.wait_for("The files or plugins changed. Preview again.")?;
        ui.wait_for("Buffers first first")?;
        ui.press("Cancel")?;
        ui.wait_for_gone("Do Refactor", Duration::from_secs(1))?;
        ui.press("Change source")?;
        ui.wait_for("Buffers edited first")?;
        ui.press("Refactor")?;
        ui.wait_for("Plugin Refactorings")?;
        ui.wait_for_gone("Redo Plugin Changes", Duration::from_secs(1))?;
        // One participating buffer changed; the other remains undoable and
        // the prompt reports the conflicting file after the partial undo.
        ui.press("Undo Plugin Changes")?;
        ui.wait_for("Undo Extract example across 2 files?")?;
        ui.press("id:undo.confirm")?;
        ui.wait_for("Buffers edited abc")?;
        ui.wait_for("id:undo.close")?;
        ui.press("id:undo.close")?;
        ui.wait_for_gone("id:undo.close", Duration::from_secs(1))
    }
}

#[component]
fn BindingScreen() -> impl IntoElement {
    crate::plugins::initialize();
    crate::store::seed_plugin_editor();
    let done = signal(false);
    view()
        .flex_col()
        .child(
            button()
                .on_press(move || {
                    let path = std::path::PathBuf::from("napi_init.cpp");
                    state().update(|s| {
                        s.files[1].full_path = path.clone();
                        s.files[1].language = open_deveco_core::LanguageId::Cpp;
                        s.files[1].dirty = true;
                    });
                    let mut edit = open_deveco_core::BindingEdit {
                        file: path,
                        before: "old".into(),
                        after: "abc new".into(),
                        cursor: Default::default(),
                    };
                    assert!(!super::apply_binding(edit.clone()));
                    edit.before = "abc".into();
                    assert!(super::apply_binding(edit));
                    assert_eq!(crate::store::active_content().as_str(), "abc new");
                    assert!(crate::store::undo_plugin_workspace_edit());
                    assert_eq!(crate::store::active_content().as_str(), "abc");
                    assert!(state().with_untracked(|s| s.files[1].dirty));
                    assert!(crate::store::redo_plugin_workspace_edit());
                    assert_eq!(crate::store::active_content().as_str(), "abc new");
                    done.set(true);
                })
                .child(text("Apply binding")),
        )
        .child(text(move || {
            if done.get() {
                "Binding verified"
            } else {
                "Waiting"
            }
        }))
}

#[test]
fn binding_edits_reject_stale_snapshots_and_preserve_history() -> Result<(), String> {
    let mut ui = Headless::start(nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<
        BindingScreen,
    >()))
    .expect("binding actions");
    ui.wait_for("Waiting")?;
    ui.press("Apply binding")?;
    ui.wait_for("Binding verified")
}

#[component]
fn BindingPopupScreen() -> impl IntoElement {
    crate::plugins::initialize();
    crate::store::seed_plugin_editor();
    let file = state().with_untracked(|s| s.files[1].full_path.clone());
    super::publish_actions(
        vec![open_deveco_core::CodeAction {
            title: "Other fix".into(),
            kind: Some("quickfix.other".into()),
            edit: None,
            is_preferred: true,
        }],
        Some(open_deveco_core::BindingEdit {
            file,
            before: "abc".into(),
            after: "Generated binding".into(),
            cursor: Default::default(),
        }),
        Vec::new(),
        true,
    );
    view()
        .child(text(crate::store::active_content))
        .child(when(super::showing_actions, crate::modals::actions_popup))
}

#[test]
fn return_applies_the_binding_before_other_preferred_quick_fixes() -> Result<(), String> {
    let mut ui = Headless::start(nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<
        BindingPopupScreen,
    >()))
    .expect("binding popup");
    ui.wait_for("Other fix")?;
    ui.press_key("f1")?;
    ui.wait_for("id:editor-action-preview")?;
    ui.press_key("down")?;
    ui.press_key("up")?;
    ui.press_key("f1")?;
    ui.wait_for_gone(
        "id:editor-action-preview",
        std::time::Duration::from_secs(1),
    )?;
    ui.press_key("enter")?;
    ui.wait_for("Generated binding")
}

mod usage_workbench {
    use crate::{
        i18n::{LanguageOption, init_i18n},
        services::{app_services, set_app_services},
        store,
    };
    use nsh_base::button;
    use nsh_core::prelude::*;
    use nsh_testing::Headless;
    use open_deveco_core::{
        AppServices, CoreResult, Diagnostic, LanguageId, LspService, ReferenceUsage, TextPosition,
        TextRange, UsageKind,
    };
    use std::{path::Path, sync::Arc, time::Duration};

    struct UsageService;
    fn range(line: u32, start: u32, end: u32) -> TextRange {
        TextRange {
            start: TextPosition {
                line,
                column: start,
            },
            end: TextPosition { line, column: end },
        }
    }
    impl LspService for UsageService {
        fn name(&self) -> &'static str {
            "usage-fixture"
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
        fn reference_usages(
            &self,
            _path: &Path,
            _content: &str,
            _pos: TextPosition,
            _include_declaration: bool,
        ) -> CoreResult<Vec<ReferenceUsage>> {
            let entry = std::path::PathBuf::from("workspace/entry/src/Index.ets");
            let feature = std::path::PathBuf::from("workspace/feature/src/Helper.ets");
            let entry_src = "const greet = 1;\nreturn greet;\n";
            let feature_src = "export function greet() {}\nreturn greet;\n";
            Ok(vec![
                ReferenceUsage::new(
                    entry.clone(),
                    range(0, 6, 11),
                    UsageKind::Declaration,
                    Some(entry_src),
                ),
                ReferenceUsage::new(
                    entry.clone(),
                    range(1, 7, 12),
                    UsageKind::Read,
                    Some(entry_src),
                ),
                ReferenceUsage::new(
                    feature.clone(),
                    range(0, 16, 21),
                    UsageKind::Declaration,
                    Some(feature_src),
                ),
                ReferenceUsage::new(
                    feature,
                    range(1, 7, 12),
                    UsageKind::Write,
                    Some(feature_src),
                ),
            ])
        }
    }

    struct Restore(AppServices);
    impl Drop for Restore {
        fn drop(&mut self) {
            set_app_services(self.0.clone());
        }
    }

    fn seed() {
        crate::plugins::initialize();
        store::state().update(|s| {
            s.screen = store::AppScreen::Workspace;
            s.project.root = "workspace".into();
            s.reference_workspace.clear();
            s.reference_results.clear();
            s.reference_symbol = SharedString::default();
            s.files = vec![
                store::FileEntry {
                    full_path: "workspace/entry/src/Index.ets".into(),
                    path: "entry/src/Index.ets".into(),
                    display_name: "Index.ets".into(),
                    language: LanguageId::ArkTs,
                    content: Some("const greet = 1;\nreturn greet;\n".into()),
                    dirty: false,
                    pinned: false,
                },
                store::FileEntry {
                    full_path: "workspace/feature/src/Helper.ets".into(),
                    path: "feature/src/Helper.ets".into(),
                    display_name: "Helper.ets".into(),
                    language: LanguageId::ArkTs,
                    content: Some("export function greet() {}\nreturn greet;\n".into()),
                    dirty: false,
                    pinned: false,
                },
            ];
            s.open_tabs = vec![0, 1];
            s.active_file_index = Some(0);
        });
    }

    #[component]
    fn ReferencesScreen() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        init_i18n(LanguageOption::En);
        seed();
        view()
            .size_full()
            .flex_col()
            .child(
                button()
                    .test_id("test.search")
                    .on_press(|| store::find_references(0, 7))
                    .child(text("Search")),
            )
            .child(
                button()
                    .test_id("test.only_write")
                    .on_press(|| store::toggle_reference_kind(UsageKind::Write))
                    .child(text("Only Write")),
            )
            .child(
                button()
                    .test_id("test.clear_filters")
                    .on_press(store::clear_reference_filters)
                    .child(text("Clear Filters")),
            )
            .child(
                button()
                    .test_id("test.exclude_entry")
                    .on_press(|| {
                        store::exclude_reference_file("workspace/entry/src/Index.ets".into())
                    })
                    .child(text("Exclude Entry")),
            )
            .child(
                button()
                    .test_id("test.pin")
                    .on_press(store::pin_reference_session)
                    .child(text("Pin")),
            )
            .child(
                button()
                    .test_id("test.select_file")
                    .on_press(|| {
                        store::set_reference_group_selected_by_id(
                            "file:workspace/entry/src/Index.ets",
                            true,
                        );
                    })
                    .child(text("Select File")),
            )
            .child(text(|| {
                let session = store::active_reference_session();
                let sessions = store::reference_sessions().len();
                let selected = session
                    .as_ref()
                    .map(|session| session.selected.selected.len())
                    .unwrap_or(0);
                let flat = session.as_ref().is_some_and(|session| {
                    session.view_mode == open_deveco_core::ReferenceViewMode::Flat
                });
                format!("Sessions {sessions} Selected {selected} Flat {flat}")
            }))
            .child(
                view()
                    .flex_1()
                    .min_h(px(0.))
                    .w_full()
                    .child(crate::panels::references_panel()),
            )
    }

    #[test]
    fn find_usages_tree_filters_excludes_previews_and_keeps_pinned_tabs() -> Result<(), String> {
        let original = app_services();
        let _restore = Restore(original.clone());
        set_app_services(AppServices {
            lsp: Arc::new(UsageService),
            ..original
        });
        let mut config =
            nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<ReferencesScreen>());
        config.viewport = nsh_engine::Size::new(px(1100.), px(700.));
        let mut ui = Headless::start(config).expect("references workspace");
        ui.wait_for("Sessions 0 Selected 0 Flat false")?;
        ui.press("id:test.search")?;
        ui.wait_for("Find Usages 'greet' (4)")?;
        ui.wait_for("id:references.usage.0")?;
        ui.wait_for("id:references.preview")?;
        assert!(ui.screen().matches("Module entry")?);
        assert!(ui.screen().matches("Module feature")?);

        ui.press("id:references.usage.1")?;
        ui.wait_for("id:references.preview.current")?;
        ui.wait_for("const greet = 1;")?;

        ui.press("id:references.check.1")?;
        ui.wait_for("Sessions 1 Selected 1 Flat false")?;
        ui.press("id:test.select_file")?;
        ui.wait_for("Sessions 1 Selected 2 Flat false")?;

        ui.press("id:test.only_write")?;
        ui.wait_for("Find Usages 'greet' (1)")?;
        ui.wait_for_gone("id:references.usage.0", Duration::from_secs(1))?;
        ui.press("id:test.clear_filters")?;
        ui.wait_for("Find Usages 'greet' (4)")?;

        ui.press("id:references.collapse_all")?;
        ui.wait_for_gone("id:references.usage.1", Duration::from_secs(1))?;
        ui.press("id:references.expand_all")?;
        ui.wait_for("id:references.usage.1")?;

        ui.press("id:references.view_mode")?;
        ui.wait_for("Sessions 1 Selected 2 Flat true")?;
        ui.wait_for_gone("Module entry", Duration::from_secs(1))?;

        ui.press("id:test.exclude_entry")?;
        ui.wait_for("Find Usages 'greet' (2)")?;
        ui.wait_for_gone("id:references.usage.1", Duration::from_secs(1))?;

        ui.press("id:test.pin")?;
        ui.press("id:test.search")?;
        ui.wait_for("Sessions 2 Selected 0 Flat false")?;
        ui.wait_for("id:references.tab.0")?;
        ui.wait_for("id:references.tab.1")?;
        ui.press("id:references.tab.0")?;
        ui.wait_for("Find Usages 'greet' (2)")?;
        Ok(())
    }
}

mod rename_review {
    use crate::{
        i18n::{LanguageOption, init_i18n},
        services::{app_services, set_app_services},
        store,
    };
    use nsh_base::button;
    use nsh_core::prelude::*;
    use nsh_testing::Headless;
    use open_deveco_core::{
        AppServices, CoreResult, Diagnostic, FileEdit, LanguageId, LspService, RenameOptions,
        TextEdit, TextPosition, TextRange, WorkspaceEdit,
    };
    use std::{
        path::Path,
        sync::{Arc, Mutex},
        time::Duration,
    };

    struct RenameService {
        options: Mutex<Option<RenameOptions>>,
    }
    impl LspService for RenameService {
        fn name(&self) -> &'static str {
            "rename-fixture"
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
        fn rename_with_options(
            &self,
            path: &Path,
            _content: &str,
            _pos: TextPosition,
            new_name: &str,
            options: RenameOptions,
        ) -> CoreResult<Option<WorkspaceEdit>> {
            *self.options.lock().unwrap() = Some(options);
            let root = path.parent().unwrap_or(path);
            let files = ["a.ets", "b.ets", "c.ets", "d.ets", "e.ets"]
                .into_iter()
                .map(|name| FileEdit {
                    file: root.join(name),
                    edits: vec![TextEdit {
                        range: TextRange {
                            start: TextPosition { line: 0, column: 0 },
                            end: TextPosition { line: 0, column: 3 },
                        },
                        new_text: new_name.to_owned(),
                    }],
                })
                .collect();
            Ok(Some(WorkspaceEdit {
                file_edits: files,
                snapshot: None,
            }))
        }
    }

    struct Restore(AppServices);
    impl Drop for Restore {
        fn drop(&mut self) {
            set_app_services(self.0.clone());
        }
    }

    fn seed() {
        crate::plugins::initialize();
        store::state().update(|s| {
            s.screen = store::AppScreen::Workspace;
            s.project.root = "workspace".into();
            s.plugin_undo = None;
            s.refactor_preview = None;
            s.undo_prompt = None;
            s.refactoring = None;
            s.plugin_preview = None;
            s.editing_symbol = false;
            s.reference_workspace.clear();
            s.reference_results.clear();
            s.files = ["a.ets", "b.ets", "c.ets", "d.ets", "e.ets"]
                .iter()
                .map(|name| store::FileEntry {
                    full_path: format!("workspace/{name}").into(),
                    path: (*name).into(),
                    display_name: (*name).into(),
                    language: LanguageId::ArkTs,
                    content: Some("foo();".into()),
                    dirty: false,
                    pinned: false,
                })
                .collect();
            s.open_tabs = (0..5).collect();
            s.active_file_index = Some(0);
        });
    }

    #[component]
    fn RenameScreen() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        init_i18n(LanguageOption::En);
        seed();
        view()
            .size_full()
            .flex_col()
            .child(
                button()
                    .test_id("test.start")
                    .on_press(|| {
                        store::begin_rename_symbol(0, 1);
                        store::set_rename_symbol_new_name("bar".into());
                    })
                    .child(text("Start")),
            )
            .child(
                button()
                    .test_id("test.undo")
                    .on_press(store::request_undo_plugin_workspace_edit)
                    .child(text("Undo")),
            )
            .child(text(|| {
                let (changed, original) = store::state().with(|s| {
                    let changed = s
                        .files
                        .iter()
                        .filter(|f| f.content.as_deref() == Some("bar();"))
                        .count();
                    (changed, s.files.len() - changed)
                });
                let third = store::state().with(|s| s.files[2].content.clone().unwrap_or_default());
                format!("Changed {changed} Original {original} Third {third}")
            }))
            .child(
                view()
                    .flex_1()
                    .min_h(px(0.))
                    .child(crate::workspace::workspace_shell()),
            )
    }

    #[test]
    fn rename_preview_applies_checked_files_and_prompts_for_undo() -> Result<(), String> {
        let original = app_services();
        let _restore = Restore(original.clone());
        let service = Arc::new(RenameService {
            options: Mutex::new(None),
        });
        set_app_services(AppServices {
            lsp: service.clone(),
            ..original
        });
        let mut config =
            nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<RenameScreen>());
        config.environment.os = nsh_core::platform::Os::Linux;
        config.viewport = nsh_engine::Size::new(px(1300.), px(820.));
        let mut ui = Headless::start(config).expect("rename workspace");
        ui.wait_for("Changed 0 Original 5 Third foo();")?;
        ui.press("id:test.start")?;
        ui.wait_for("id:symbol-edit")?;
        ui.wait_for("id:rename.search_comments")?;
        ui.press("id:rename.search_comments")?;
        ui.press("id:rename.search_text")?;
        ui.press("id:rename.preview")?;
        ui.wait_for("Refactoring Preview")?;
        ui.wait_for("id:refactor.file.0")?;
        ui.wait_for("id:refactor.file.4")?;
        let options = (*service.options.lock().unwrap()).expect("rename options");
        assert!(options.search_comments_and_strings);
        assert!(options.search_text_occurrences);
        ui.press("id:refactor.file.checkbox.2")?;
        ui.wait_for("4 files selected")?;
        ui.press("id:refactor.do")?;
        ui.wait_for("Changed 4 Original 1 Third foo();")?;
        ui.press("id:test.undo")?;
        ui.wait_for("Undo Rename foo to bar across 4 files?")?;
        ui.press("id:undo.confirm")?;
        ui.wait_for("Changed 0 Original 5 Third foo();")?;
        ui.wait_for_gone("id:undo.confirm", Duration::from_secs(1))
    }
}
