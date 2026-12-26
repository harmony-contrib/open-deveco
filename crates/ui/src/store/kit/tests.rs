use super::*;
use crate::{controls::primary_button, store};
use nsh_testing::Headless;
use open_deveco_core::{FileEdit, TextRange};

#[component]
fn Screen() -> impl IntoElement {
    crate::theme::apply_ide_theme();
    crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
    crate::plugins::initialize();
    store::seed_plugin_editor();
    state().update(|s| {
        s.project.root = "workspace".into();
        s.files.push(s.files[1].clone());
        s.open_tabs.push(2);
        for (file, name) in s
            .files
            .iter_mut()
            .zip(["Index.ets", "module.json5", "string.json"])
        {
            file.path = name.into();
            file.display_name = name.into();
            file.full_path = s.project.root.join(name);
        }
    });
    let target = target("Nearby stops".into()).unwrap();
    let mut plan = KitPlan::default();
    let mut files = vec![];
    for (path, content) in &target.open {
        plan.originals.insert(path.clone(), content.clone());
        plan.edit.file_edits.push(FileEdit {
            file: path.clone(),
            edits: vec![TextEdit {
                range: TextRange::default(),
                new_text: "X".into(),
            }],
        });
        files.push((path.display().to_string(), format!("X{content}")));
    }
    let generation = app_services().plugins.catalog().generation;
    state().update(|s| {
        s.kit.pending = Some(Arc::new(Preview {
            plan,
            target,
            files,
            generation,
            name: "Location".into(),
        }))
    });
    view()
        .size_full()
        .flex_col()
        .child(text(|| {
            state().with(|s| {
                let values = s
                    .files
                    .iter()
                    .map(|f| f.content.as_deref().unwrap())
                    .collect::<Vec<_>>()
                    .join(" ");
                format!(
                    "Buffers {values} / {} dirty",
                    s.files.iter().filter(|f| f.dirty).count()
                )
            })
        }))
        .child(text(|| notice().unwrap_or_default()))
        .child(text(store::status_message))
        .child(text(|| format!("Preview open {}", preview().is_some())))
        .child(primary_button("Insert", apply))
        .child(crate::panels::kit::undo_button())
        .child(primary_button("Inspect resource", || {
            state().update(|s| s.active_file_index = Some(2));
            assert!(store::editor_history_available(false));
        }))
        .child(primary_button("Edit resource", || {
            state().update(|s| s.files[2].content = Some("changed".into()))
        }))
}

#[test]
fn preview_and_undo_cover_all_three_buffers() -> Result<(), String> {
    let mut ui = Headless::start(nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<
        Screen,
    >()))
    .unwrap();
    ui.wait_for("Buffers abc abc abc / 0 dirty")?;
    ui.wait_for("Preview open true")?;
    ui.press("Insert")?;
    ui.wait_for("Buffers Xabc Xabc Xabc / 3 dirty")?;
    ui.wait_for("Snippet inserted. Review and save the changed files.")?;
    ui.wait_for("Preview open false")?;
    ui.press("Inspect resource")?;
    ui.press("id:kit-undo")?;
    ui.wait_for("Workspace edit undone")?;
    ui.wait_for("Preview open false")?;
    ui.wait_for("Buffers abc abc abc / 0 dirty")
}

#[test]
fn changing_one_preview_buffer_rejects_the_whole_edit() -> Result<(), String> {
    let mut ui = Headless::start(nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<
        Screen,
    >()))
    .unwrap();
    ui.wait_for("Buffers abc abc abc / 0 dirty")?;
    ui.press("Edit resource")?;
    ui.press("Insert")?;
    ui.wait_for("Files or project changed. Preview again.")?;
    ui.wait_for("Buffers abc abc changed / 0 dirty")
}

#[component]
fn ProjectActions() -> impl IntoElement {
    crate::projects::test_scope();
    crate::theme::apply_ide_theme();
    crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
    crate::plugins::initialize();
    store::seed_plugin_editor();
    view()
        .size_full()
        .flex_col()
        .child(primary_button("Search", crate::plugins::open_everywhere))
        .child(dynamic(|| {
            if busy() {
                return vec![text("Waiting for preview").into_element()];
            }
            if let Some(message) = notice() {
                return vec![text(SharedString::from(message)).into_element()];
            }
            vec![
                primary_button("Prepare", || prepare(KitSnippet::default(), String::new()))
                    .into_element(),
            ]
        }))
        .child(primary_button("Open SDK", open_partners))
        .child(when(partners, || {
            primary_button("Select dependency", || {
                store::add_partner(&PartnerSdk {
                    name: "Maps".into(),
                    publisher: "Example".into(),
                    package: "@example/maps".into(),
                    version: "1.0.0".into(),
                    registry: Some("https://packages.example.org/ohpm/".into()),
                    category: String::new(),
                    description: String::new(),
                    guide: String::new(),
                    permissions: vec![],
                    compatibility: String::new(),
                    api: String::new(),
                })
            })
        }))
        .child(text(|| {
            format!("OHPM {} / SDK {}", store::show_ohpm_window(), partners())
        }))
        .child(crate::plugins::plugin_window())
}

fn start_project() -> Headless {
    let mut config = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<ProjectActions>());
    config.viewport = nsh_engine::Size::new(px(1100.), px(700.));
    Headless::start(config).unwrap()
}

#[test]
fn preview_completion_survives_disposal_of_the_snippet_row() -> Result<(), String> {
    let mut ui = start_project();
    ui.wait_for("Prepare")?;
    ui.press("Prepare")?;
    // Fallback services do not plan snippets. An error replaces the spinner.
    ui.wait_for("feature not implemented: Kit applicability")
}

#[test]
fn search_everywhere_opens_the_partner_picker_in_its_project() -> Result<(), String> {
    let mut ui = start_project();
    ui.wait_for("Search")?;
    ui.press("Search")?;
    ui.wait_for("id:workbench.query")?;
    ui.type_text("id:workbench.query", "/partner sdk")?;
    ui.wait_for("Partner SDK")?;
    ui.press("id:workbench.result-0")?;
    ui.wait_for("OHPM false / SDK true")
}

#[test]
fn partner_selection_routes_to_ohpm_after_the_picker_closes() -> Result<(), String> {
    let mut ui = start_project();
    ui.wait_for("Open SDK")?;
    ui.press("Open SDK")?;
    ui.wait_for("Select dependency")?;
    ui.press("Select dependency")?;
    ui.wait_for("OHPM true / SDK false")
}

fn init_catalog() {
    crate::theme::apply_ide_theme();
    crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
    crate::plugins::initialize();
    store::seed_plugin_editor();
    let source = catalog_source();
    state().update(|s| s.kit.source = Some(source));
}

#[component]
fn KitControls() -> impl IntoElement {
    init_catalog();
    let mut catalog = KitCatalog::default();
    let snippet = |name: &str, permission: &str| KitSnippet {
        kit: "Example".into(),
        name: name.into(),
        code: format!("let {name} = 1;"),
        permissions: vec![permission.into()],
        ..Default::default()
    };
    catalog.groups.push(KitGroup {
        name: "Example".into(),
        snippets: vec![
            snippet("Nearby", "ohos.permission.APPROXIMATELY_LOCATION"),
            snippet("Camera", "ohos.permission.CAMERA"),
            snippet("Recorder", "ohos.permission.MICROPHONE"),
        ],
        ..Default::default()
    });
    state().update(|s| s.kit.catalog = Arc::new(catalog));
    view()
        .size_full()
        .flex_col()
        .child(primary_button("Change product", || {
            state().update(|s| s.profiles.items[s.profiles.active].product_name = "custom".into())
        }))
        .child(primary_button("Change SDK", || {
            state().update(|s| s.toolchain.sdk_path = Some("updated-sdk".into()))
        }))
        .child(primary_button("Change project", || {
            state().update(|s| s.project.root = "next-project".into())
        }))
        .child(text(|| {
            state().with(|s| format!("Catalog {} ready {}", s.kit.revision, !s.kit.loading))
        }))
        .child(
            view()
                .w_full()
                .flex_1()
                .min_h(px(0.))
                .child(crate::panels::kit::panel()),
        )
}

#[test]
fn permission_reason_is_scoped_to_the_selected_snippet() -> Result<(), String> {
    let mut config = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<KitControls>());
    config.viewport = nsh_engine::Size::new(px(820.), px(680.));
    let mut app = Headless::start(config).unwrap();
    app.wait_for("id:kit-reason")?;
    assert_eq!(
        app.screen().input_text("id:kit-reason")?,
        Some("Use approximate location to show nearby results.")
    );
    app.press("Example")?;
    app.press("Camera")?;
    assert_eq!(app.screen().input_text("id:kit-reason")?, Some(""));
    assert!(!app.screen().enabled("id:kit-preview")?);
    app.type_text("id:kit-reason", "Take a photo")?;
    assert!(app.screen().enabled("id:kit-preview")?);
    app.press("Recorder")?;
    assert_eq!(app.screen().input_text("id:kit-reason")?, Some(""));
    assert!(!app.screen().enabled("id:kit-preview")?);
    app.press("Camera")?;
    assert_eq!(
        app.screen().input_text("id:kit-reason")?,
        Some("Take a photo")
    );
    Ok(())
}

#[test]
fn kit_detail_copies_highlighted_code_and_offers_editor_actions() -> Result<(), String> {
    let mut config = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<KitControls>());
    config.viewport = nsh_engine::Size::new(px(820.), px(680.));
    let mut app = Headless::start(config).unwrap();
    app.wait_for("id:kit-snippet-code")?;
    app.wait_for("id:kit-copy")?;
    app.wait_for("id:kit-insert-now")?;
    app.press("id:kit-copy")?;
    assert_eq!(app.screen().clipboard(), Some("let Nearby = 1;"));
    Ok(())
}

#[test]
fn kit_preview_renders_split_and_unified_diff_previews() -> Result<(), String> {
    let mut config = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<LockedScreen>());
    config.viewport = nsh_engine::Size::new(px(900.), px(600.));
    let mut ui = Headless::start(config).unwrap();
    ui.wait_for("id:kit-preview-file.0")?;
    ui.wait_for("id:kit-diff")?;
    assert!(ui.screen().matches("id:kit-diff-split")?);
    assert!(ui.screen().matches("id:kit-diff-unified")?);
    ui.press("id:kit-diff-unified")?;
    ui.wait_for("id:kit-diff")?;
    Ok(())
}

#[test]
fn kit_source_changes_replace_the_catalog_and_reject_stale_completions() -> Result<(), String> {
    let mut config = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<KitControls>());
    config.viewport = nsh_engine::Size::new(px(820.), px(680.));
    let mut app = Headless::start(config).unwrap();
    app.wait_for("Catalog 0 ready true")?;
    app.press("Change product")?;
    app.wait_for("Catalog 1 ready true")?;
    assert!(!app.screen().matches("id:kit-reason")?);
    app.press("Change SDK")?;
    app.press("Change project")?;
    app.wait_for("Catalog 3 ready true")
}

#[component]
fn PartnerBrowser() -> impl IntoElement {
    init_catalog();
    let mut catalog = KitCatalog::default();
    for i in 0..40 {
        catalog.partners.push(PartnerSdk {
            name: format!("SDK {i}"),
            package: format!("@example/sdk-{i}"),
            publisher: "Example".into(),
            version: "1.0.0".into(),
            category: "Maps".into(),
            description: format!("Description {i}"),
            guide: format!("Guide {i}"),
            permissions: vec![format!("Permission {i}")],
            compatibility: String::new(),
            api: String::new(),
            registry: None,
        });
    }
    state().update(|s| s.kit.catalog = Arc::new(catalog));
    view()
        .size_full()
        .flex_col()
        .child(primary_button("Add stale module", || {
            state().update(|s| {
                s.ohpm_modules = vec![OhpmModuleDeps {
                    module_name: "stale".into(),
                    ..Default::default()
                }]
            })
        }))
        .child(text(|| format!("Modules {}", store::ohpm_modules().len())))
        .child(
            view()
                .w_full()
                .flex_1()
                .min_h(px(0.))
                .child(crate::panels::kit::partner_body()),
        )
}

#[test]
fn partner_list_keeps_scroll_across_selection_and_tabs_and_refresh_reloads_modules()
-> Result<(), String> {
    let mut config = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<PartnerBrowser>());
    config.viewport = nsh_engine::Size::new(px(1150.), px(705.));
    let mut app = Headless::start(config).unwrap();
    app.wait_for("id:partner-list")?;
    app.scroll("id:partner-list", px(100_000.))?;
    let last = "id:partner-item-39";
    let location = |app: &Headless| -> Result<_, String> {
        Ok(app.screen().layout(last)?.unwrap().bounds.origin.y)
    };
    let y = location(&app)?;
    app.press(last)?;
    assert_eq!(location(&app)?, y);
    app.press("Privacy & Permissions")?;
    app.wait_for("Permission 39")?;
    assert_eq!(location(&app)?, y);
    app.press("Usage Guide")?;
    app.wait_for("Guide 39")?;
    assert_eq!(location(&app)?, y);
    app.press("Add stale module")?;
    app.wait_for("Modules 1")?;
    app.press("id:partner-refresh")?;
    app.wait_for("Modules 0")
}

#[test]
fn partner_tabs_form_keyboard_tab_lists_and_keep_focus_across_content_rebuilds()
-> Result<(), String> {
    use nsh_core::platform::{Idiom, Os};
    use nsh_core::prelude::AccessibilityRole;
    use std::time::Duration;

    let mut config = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<PartnerBrowser>());
    config.environment.os = Os::MacOs;
    config.environment.idiom = Idiom::Desktop;
    config.viewport = nsh_engine::Size::new(px(1150.), px(705.));
    let mut app = Headless::start(config).unwrap();
    app.wait_for("Description 0")?;
    let tab_list = |app: &Headless, id: &str| -> Result<(usize, Vec<String>), String> {
        let node = app
            .screen()
            .accessibility(Some(id))?
            .ok_or_else(|| format!("missing {id}"))?;
        assert_eq!(node.role, Some(AccessibilityRole::Tablist));
        let tabs = node
            .children
            .iter()
            .filter(|child| child.role == Some(AccessibilityRole::Tab))
            .collect::<Vec<_>>();
        assert!(
            tabs.iter().all(|tab| tab.name != "Refresh catalog"),
            "toolbar buttons stay outside the tab list"
        );
        Ok((
            tabs.len(),
            tabs.into_iter().map(|tab| tab.name.clone()).collect(),
        ))
    };
    assert_eq!(
        tab_list(&app, "id:partner-tabs")?,
        (2, vec!["Partner SDK".to_owned(), "Added".to_owned()])
    );
    assert_eq!(
        tab_list(&app, "id:partner-detail-tabs")?,
        (
            6,
            [
                "SDK Details",
                "Privacy & Permissions",
                "Compatibility",
                "Usage Guide",
                "API Doc",
                "SDK Versions",
            ]
            .into_iter()
            .map(str::to_owned)
            .collect()
        )
    );
    let selected = |app: &mut Headless, name: &str| -> Result<(), String> {
        let selector = format!("role:tab[{name}]");
        app.wait_until(
            &format!("`{name}` selected"),
            Duration::from_secs(2),
            |screen| screen.selected(&selector) == Ok(true),
        )
    };
    app.press("role:tab[Privacy & Permissions]")?;
    app.wait_for("Permission 0")?;
    selected(&mut app, "Privacy & Permissions")?;
    app.press_key("right")?;
    app.wait_for("No data")?;
    selected(&mut app, "Compatibility")?;
    app.press_key("right")?;
    app.wait_for("Guide 0")?;
    selected(&mut app, "Usage Guide")?;
    app.press_key("end")?;
    app.wait_for("text:/@example\\/sdk-0/")?;
    selected(&mut app, "SDK Versions")?;
    app.press_key("home")?;
    app.wait_for("Description 0")?;
    selected(&mut app, "SDK Details")?;
    // The content changed and was rebuilt; focus stayed on the selected tab.
    app.press_key("left")?;
    app.wait_for("text:/@example\\/sdk-0/")?;
    selected(&mut app, "SDK Versions")?;
    // The top partner tabs are their own group, separate from the toolbar.
    app.press("role:tab[Partner SDK]")?;
    app.wait_for("Description 0")?;
    app.press_key("right")?;
    selected(&mut app, "Added")?;
    app.wait_for("No matching entries")?;
    app.press_key("left")?;
    app.wait_for("Description 0")?;
    selected(&mut app, "Partner SDK")?;
    // Escape leaves the selection alone and stays available to the window.
    app.press_key("escape")?;
    app.wait_for("Description 0")?;
    selected(&mut app, "Partner SDK")?;
    Ok(())
}

#[component]
fn LockedScreen() -> impl IntoElement {
    crate::theme::apply_ide_theme();
    crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
    crate::plugins::initialize();
    store::seed_plugin_editor();
    state().update(|s| {
        s.project.root = "workspace".into();
        s.files.push(s.files[1].clone());
        s.open_tabs.push(2);
        for (file, name) in s
            .files
            .iter_mut()
            .zip(["Index.ets", "module.json5", "string.json"])
        {
            file.path = name.into();
            file.display_name = name.into();
            file.full_path = s.project.root.join(name);
        }
    });
    let target = target("Nearby stops".into()).unwrap();
    let mut plan = KitPlan::default();
    let mut files = vec![];
    for (path, content) in &target.open {
        plan.originals.insert(path.clone(), content.clone());
        plan.edit.file_edits.push(FileEdit {
            file: path.clone(),
            edits: vec![TextEdit {
                range: TextRange::default(),
                new_text: "X".into(),
            }],
        });
        let rel = path.strip_prefix(&target.project.root).unwrap();
        files.push((rel.to_string_lossy().into_owned(), format!("X{content}")));
    }
    let generation = app_services().plugins.catalog().generation;
    let source = catalog_source();
    state().update(|s| {
        s.kit.source = Some(source);
        s.kit.pending = Some(Arc::new(Preview {
            plan,
            target,
            files,
            generation,
            name: "ListItemComponent".into(),
        }))
    });
    let toggle = |idx: usize| {
        let prev = state().with_untracked(|s| s.active_file_index);
        state().update(|s| s.active_file_index = Some(idx));
        super::format::toggle_lock();
        state().update(|s| s.active_file_index = prev);
    };
    view()
        .size_full()
        .flex_col()
        .child(text(|| {
            state().with(|s| {
                let values = s
                    .files
                    .iter()
                    .map(|f| f.content.as_deref().unwrap())
                    .collect::<Vec<_>>()
                    .join(" ");
                format!(
                    "Buffers {values} / {} dirty",
                    s.files.iter().filter(|f| f.dirty).count()
                )
            })
        }))
        .child(text(|| format!("Notice {}", notice().unwrap_or_default())))
        .child(primary_button("Toggle main lock", move || toggle(0)))
        .child(primary_button("Toggle resource lock", move || toggle(2)))
        .child(primary_button("Direct apply", apply))
        .child(
            view()
                .w_full()
                .flex_1()
                .min_h(px(0.))
                .child(crate::panels::kit::panel()),
        )
}

#[test]
fn locking_any_target_blocks_kit_preview_insert_and_apply() -> Result<(), String> {
    let mut config = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<LockedScreen>());
    config.viewport = nsh_engine::Size::new(px(900.), px(600.));
    let mut ui = Headless::start(config).unwrap();
    ui.wait_for("Buffers abc abc abc / 0 dirty")?;
    ui.wait_for("id:kit-insert")?;
    assert!(ui.screen().enabled("id:kit-insert")?);

    // Locking the main .ets file disables Insert and blocks apply.
    ui.press("Toggle main lock")?;
    ui.wait_for("File is read-only (locked): Index.ets")?;
    ui.wait_for("This template cannot be inserted here")?;
    assert!(!ui.screen().enabled("id:kit-insert")?);
    ui.press("Direct apply")?;
    ui.wait_for("Notice File is read-only (locked): Index.ets")?;
    ui.wait_for("Buffers abc abc abc / 0 dirty")?;
    ui.press("Toggle main lock")?;
    ui.wait_for("Review all edits before inserting. Undo reverts the whole group.")?;
    assert!(ui.screen().enabled("id:kit-insert")?);

    // Locking a resource file after preview disables Insert and blocks the whole batch.
    ui.press("Toggle resource lock")?;
    ui.wait_for("File is read-only (locked): string.json")?;
    ui.wait_for("This template cannot be inserted here")?;
    assert!(!ui.screen().enabled("id:kit-insert")?);
    ui.press("Direct apply")?;
    ui.wait_for("Notice File is read-only (locked): string.json")?;
    ui.wait_for("Buffers abc abc abc / 0 dirty")?;

    // Unlocking restores Insert and commits all three buffers together.
    ui.press("Toggle resource lock")?;
    ui.wait_for("Review all edits before inserting. Undo reverts the whole group.")?;
    assert!(ui.screen().enabled("id:kit-insert")?);
    ui.press("id:kit-insert")?;
    ui.wait_for("Buffers Xabc Xabc Xabc / 3 dirty")
}

#[component]
fn PartnerIsolationScreen() -> impl IntoElement {
    crate::theme::apply_ide_theme();
    crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
    crate::plugins::initialize();
    store::seed_plugin_editor();
    state().update(|s| {
        s.project.root = "workspace".into();
        for (file, name) in s.files.iter_mut().zip(["Index.ets", "module.json5"]) {
            file.path = name.into();
            file.display_name = name.into();
            file.full_path = s.project.root.join(name);
        }
    });
    let target = target("Nearby stops".into()).unwrap();
    let source = catalog_source();
    let generation = app_services().plugins.catalog().generation;
    state().update(|s| {
        s.kit.source = Some(source);
        s.kit.pending = Some(Arc::new(Preview {
            plan: KitPlan::default(),
            target,
            files: vec![],
            generation,
            name: "Location".into(),
        }));
    });
    let status = signal(String::from("ready"));
    view()
        .size_full()
        .flex_col()
        .child(text(move || status.get()))
        .child(primary_button("Open close partner", move || {
            let preview_rev = state().with_untracked(|s| s.kit.preview_revision);
            open_partners();
            assert!(partners());
            assert!(preview().is_some());
            set_partners(false);
            assert!(!partners());
            assert!(preview().is_some());
            assert_eq!(
                state().with_untracked(|s| s.kit.preview_revision),
                preview_rev
            );
            status.set("open-close-ok".into());
        }))
        .child(primary_button("Refresh same source", move || {
            let preview_rev = state().with_untracked(|s| s.kit.preview_revision);
            let catalog_rev = state().with_untracked(|s| s.kit.revision);
            let source = catalog_source();
            let refreshed_rev = begin_catalog(&source);
            assert!(refreshed_rev > catalog_rev);
            assert!(preview().is_some());
            assert_eq!(
                state().with_untracked(|s| s.kit.preview_revision),
                preview_rev
            );
            status.set("refresh-ok".into());
        }))
        .child(primary_button("Run async isolation", move || {
            let source = catalog_source();
            let cat_rev = begin_catalog(&source);
            let pre_rev = begin_preview();
            assert!(loading());
            assert!(busy());

            state().update(|s| {
                assert_eq!(s.kit.revision, cat_rev);
                s.kit.loading = false;
                s.kit.catalog_notice = Some("catalog failed".into());
            });
            assert_eq!(catalog_notice().as_deref(), Some("catalog failed"));
            assert!(busy());

            state().update(|s| {
                assert_eq!(s.kit.preview_revision, pre_rev);
                s.kit.preview_busy = false;
                s.kit.preview_notice = Some("preview failed".into());
            });
            assert_eq!(catalog_notice().as_deref(), Some("catalog failed"));
            assert_eq!(notice().as_deref(), Some("preview failed"));

            let cat_rev_2 = begin_catalog(&source);
            assert!(cat_rev_2 > cat_rev);
            assert_eq!(catalog_notice(), None);
            assert_eq!(notice().as_deref(), Some("preview failed"));

            let mut other = source;
            other.sdk = "other-sdk".into();
            let _ = begin_catalog(&other);
            assert_eq!(
                state().with_untracked(|s| s.kit.preview_revision),
                pre_rev + 1
            );
            assert_eq!(
                state().with_untracked(|s| s.kit.preview_notice.clone()),
                None
            );
            assert!(preview().is_none());
            status.set("isolation-ok".into());
        }))
}

#[test]
fn partner_open_close_and_refresh_keep_pending_kit_preview() -> Result<(), String> {
    let mut ui = Headless::start(nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<
        PartnerIsolationScreen,
    >()))
    .unwrap();
    ui.wait_for("ready")?;
    ui.press("Open close partner")?;
    ui.wait_for("open-close-ok")?;
    ui.press("Refresh same source")?;
    ui.wait_for("refresh-ok")
}

#[test]
fn catalog_and_preview_requests_keep_independent_revisions_and_notices() -> Result<(), String> {
    let mut ui = Headless::start(nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<
        PartnerIsolationScreen,
    >()))
    .unwrap();
    ui.wait_for("ready")?;
    ui.press("Run async isolation")?;
    ui.wait_for("isolation-ok")
}

#[test]
fn partner_sdk_preserves_in_flight_load_and_selection_across_reopen_and_resets_on_source_change()
-> Result<(), String> {
    use crate::services::set_app_services;
    use open_deveco_core::{AppServices, CoreResult, ProjectInfo, ProjectTreeItem};
    use std::path::Path;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::mpsc;
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    struct CountingCatalogProject {
        calls: Arc<AtomicUsize>,
        gate: Mutex<Option<mpsc::Receiver<()>>>,
        catalog: KitCatalog,
    }

    impl open_deveco_core::ProjectService for CountingCatalogProject {
        fn name(&self) -> &'static str {
            "counting-kit-catalog-project"
        }
        fn detect_project(&self, root: &Path) -> CoreResult<ProjectInfo> {
            Ok(ProjectInfo {
                arkui_x: None,
                name: "partner-test".into(),
                root: root.to_path_buf(),
                bundle_name: None,
                modules: Vec::new(),
                products: Vec::new(),
                build_modes: Vec::new(),
            })
        }
        fn list_recent_projects(&self) -> CoreResult<Vec<open_deveco_core::RecentProjectRecord>> {
            Ok(Vec::new())
        }
        fn save_recent_project(&self, _: &ProjectInfo) -> CoreResult<()> {
            Ok(())
        }
        fn list_project_files(&self, _: &Path) -> CoreResult<Vec<ProjectTreeItem>> {
            Ok(Vec::new())
        }
        fn read_project_file(&self, _: &Path) -> CoreResult<String> {
            Ok(String::new())
        }
        fn write_project_file(&self, _: &Path, _: &str) -> CoreResult<()> {
            Ok(())
        }
        fn rename_project_file(&self, _: &Path, _: &Path) -> CoreResult<()> {
            Ok(())
        }
        fn create_project_entry(&self, _: &Path, _: &Path, _: bool) -> CoreResult<()> {
            Ok(())
        }
        fn delete_project_entry(&self, _: &Path, _: &Path) -> CoreResult<()> {
            Ok(())
        }
        fn index_resources(&self, _: &Path) -> CoreResult<Vec<open_deveco_core::ResourceEntry>> {
            Ok(Vec::new())
        }
        fn extract_outline(
            &self,
            _: &Path,
            _: &str,
        ) -> CoreResult<Vec<open_deveco_core::OutlineSymbol>> {
            Ok(Vec::new())
        }
        fn load_toolchain_settings(&self) -> CoreResult<open_deveco_core::ToolchainSettings> {
            Ok(Default::default())
        }
        fn save_toolchain_settings(
            &self,
            _: &open_deveco_core::ToolchainSettings,
        ) -> CoreResult<()> {
            Ok(())
        }
        fn load_ui_locale(&self) -> CoreResult<Option<String>> {
            Ok(None)
        }
        fn save_ui_locale(&self, _: Option<&str>) -> CoreResult<()> {
            Ok(())
        }
        fn load_log_level(&self) -> CoreResult<Option<String>> {
            Ok(None)
        }
        fn save_log_level(&self, _: open_deveco_core::LogRecordLevel) -> CoreResult<()> {
            Ok(())
        }
        fn detect_toolchain_settings(&self) -> CoreResult<open_deveco_core::ToolchainSettings> {
            Ok(Default::default())
        }
        fn watch_workspace(&self, _: &Path) -> CoreResult<()> {
            Ok(())
        }
        fn take_workspace_changed(&self) -> bool {
            false
        }
        fn resolve_resource(&self, _: &Path, _: &str) -> CoreResult<Option<String>> {
            Ok(None)
        }
        fn kit_catalog(&self, _sdk: &Path) -> CoreResult<KitCatalog> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            if let Some(rx) = self.gate.lock().unwrap().take() {
                let _ = rx.recv_timeout(Duration::from_secs(5));
            }
            Ok(self.catalog.clone())
        }
    }

    struct Restore(AppServices);
    impl Drop for Restore {
        fn drop(&mut self) {
            set_app_services(self.0.clone());
        }
    }

    let original = app_services();
    let _restore = Restore(original.clone());
    let calls = Arc::new(AtomicUsize::new(0));
    let (tx, rx) = mpsc::channel();
    let partner = |name: &str, pkg: &str, category: &str, permission: &str| PartnerSdk {
        name: name.into(),
        package: pkg.into(),
        publisher: "Example".into(),
        version: "1.0.0".into(),
        category: category.into(),
        description: format!("{name} summary"),
        guide: format!("{name} guide"),
        permissions: vec![permission.into()],
        compatibility: String::new(),
        api: String::new(),
        registry: None,
    };
    let catalog = KitCatalog {
        partners: vec![
            partner("Maps SDK", "@example/maps", "Maps", "Maps permission"),
            partner(
                "Push Basic",
                "@example/push-a",
                "Notifications",
                "Push basic permission",
            ),
            partner(
                "Push Pro",
                "@example/push-b",
                "Notifications",
                "Push pro permission",
            ),
        ],
        ..Default::default()
    };
    let project = Arc::new(CountingCatalogProject {
        calls: Arc::clone(&calls),
        gate: Mutex::new(Some(rx)),
        catalog,
    });
    set_app_services(AppServices {
        project,
        ..original
    });

    #[component]
    fn PartnerLifecycleHarness() -> impl IntoElement {
        crate::projects::test_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        crate::plugins::initialize();
        store::seed_plugin_editor();
        state().update(|s| {
            s.project.root = "partner-workspace".into();
        });
        view()
            .size_full()
            .flex_col()
            .child(
                view()
                    .flex_row()
                    .gap_1()
                    .child(primary_button("Open Partner", || set_partners(true)))
                    .child(primary_button("Close Partner", || set_partners(false)))
                    .child(primary_button("Switch SDK", || {
                        state().update(|s| s.toolchain.sdk_path = Some("updated-sdk".into()))
                    }))
                    .child(primary_button("Reset Project State", || {
                        state().update(|s| s.kit.reset())
                    })),
            )
            .child(text(|| format!("PartnerOpen:{}", partners())))
            .child(text(|| format!("CatalogLoading:{}", loading())))
            .child(crate::panels::kit::partners_window())
    }

    let timeout = Duration::from_secs(2);
    let mut config =
        nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<PartnerLifecycleHarness>());
    config.environment.os = nsh_core::platform::Os::MacOs;
    config.viewport = nsh_engine::Size::new(px(1150.), px(760.));
    let mut app = Headless::start(config).expect("partner sdk lifecycle harness");

    // 1. Initial open begins one in-flight kit_catalog request; closing & reopening while
    // loading preserves in-progress filter/tab state without issuing a duplicate request.
    app.wait_for("Open Partner")?;
    app.press("Open Partner")?;
    app.wait_for("id:partner-body")?;
    app.wait_for("CatalogLoading:true")?;
    app.wait_until("single in-flight kit_catalog call", timeout, |_| {
        calls.load(Ordering::SeqCst) == 1
    })?;
    app.type_text("id:partner-search", "Push")?;
    app.press("role:tab[Added]")?;
    app.wait_until("Added selected", timeout, |screen| {
        screen.selected("role:tab[Added]") == Ok(true)
    })?;
    app.press("Close Partner")?;
    app.wait_for_gone("id:partner-body", timeout)?;
    assert_eq!(calls.load(Ordering::SeqCst), 1);

    app.press("Open Partner")?;
    app.wait_for("id:partner-body")?;
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert_eq!(app.screen().input_text("id:partner-search")?, Some("Push"));
    assert!(app.screen().selected("role:tab[Added]")?);

    // Release the in-flight load and switch back to the full Partner SDK tab.
    let _ = tx.send(());
    app.wait_for("CatalogLoading:false")?;
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    app.press("role:tab[Partner SDK]")?;
    app.wait_for("id:partner-item-1")?;

    // 2. Select category, search query, second item and detail tab, dismiss with Escape,
    // and reopen: query, category, selection, detail tab, and load count all persist.
    app.press("Notifications")?;
    app.wait_for("id:partner-item-2")?;
    assert!(app.screen().layout("id:partner-item-0")?.is_none());
    app.press("id:partner-item-2")?;
    app.press("role:tab[Privacy & Permissions]")?;
    app.wait_for("Push pro permission")?;

    app.press_key("escape")?;
    app.wait_for_gone("id:partner-body", timeout)?;
    app.wait_for("PartnerOpen:false")?;
    assert_eq!(calls.load(Ordering::SeqCst), 1);

    app.press("Open Partner")?;
    app.wait_for("id:partner-body")?;
    app.wait_for("Push pro permission")?;
    assert_eq!(app.screen().input_text("id:partner-search")?, Some("Push"));
    assert!(app.screen().layout("id:partner-item-0")?.is_none());
    assert!(app.screen().selected("id:partner-item-2")?);
    assert!(app.screen().selected("role:tab[Privacy & Permissions]")?);
    assert_eq!(calls.load(Ordering::SeqCst), 1);

    // 3. Changing SDK source resets selection/category/detail tab and triggers exactly one reload.
    app.press("Switch SDK")?;
    app.wait_until("SDK switch triggered reload", timeout, |_| {
        calls.load(Ordering::SeqCst) == 2
    })?;
    app.wait_for("CatalogLoading:false")?;
    app.wait_for("Push Basic summary")?;
    assert!(app.screen().selected("role:tab[SDK Details]")?);

    // 4. Full project state reset clears query on reopen as well and reloads cleanly.
    app.press("Reset Project State")?;
    app.wait_for("PartnerOpen:false")?;
    app.wait_for_gone("id:partner-body", timeout)?;
    assert_eq!(calls.load(Ordering::SeqCst), 2);
    app.press("Open Partner")?;
    app.wait_for("id:partner-body")?;
    app.wait_until("project reset triggered reload", timeout, |_| {
        calls.load(Ordering::SeqCst) == 3
    })?;
    app.wait_for("CatalogLoading:false")?;
    app.wait_for("Maps SDK summary")?;
    assert_eq!(app.screen().input_text("id:partner-search")?, Some(""));
    Ok(())
}
