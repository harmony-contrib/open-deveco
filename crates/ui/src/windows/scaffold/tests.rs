use super::*;
use nsh_engine::{EngineConfig, Size};
use nsh_testing::Headless;
use open_deveco_core::{ModuleInfo, ModuleTargetInfo, ProductInfo};
use std::time::Duration;

fn project() -> ProjectInfo {
    ProjectInfo {
        arkui_x: None,
        name: "demo".into(),
        root: "/project".into(),
        bundle_name: None,
        products: ["free", "pro"]
            .into_iter()
            .map(|name| ProductInfo {
                name: name.into(),
                ..Default::default()
            })
            .collect(),
        build_modes: vec![],
        modules: vec![ModuleInfo {
            name: "entry".into(),
            kind: ModuleKind::Entry,
            root: "/project/entry".into(),
            targets: vec![ModuleTargetInfo {
                name: "default".into(),
                apply_to_products: vec![],
            }],
            abilities: vec!["EntryAbility".into()],
            device_types: vec![],
        }],
    }
}

fn start(kind: Kind) {
    draft().set(Draft::start(
        kind,
        project(),
        Path::new("/project/entry/src/main/ets/shop"),
        "entry",
        true,
    ));
}

#[component]
fn Harness() -> impl IntoElement {
    crate::theme::apply_ide_theme();
    crate::i18n::init_i18n(crate::i18n::LanguageOption::ZhCn);
    view()
        .flex_col()
        .child(primary_button("Module", || start(Kind::Module)))
        .child(primary_button("Page", || start(Kind::Page)))
        .child(primary_button("Widget", || start(Kind::DynamicWidget)))
        .child(primary_button("Thread", || start(Kind::Worker)))
        .child(primary_button("Task", || start(Kind::Startup)))
        .child(primary_button("Intent", || start(Kind::Intent)))
        .child(primary_button("Extension", || start(Kind::Extension)))
        .child(module_window())
        .child(source_window())
}

fn start_harness() -> Headless {
    let mut config = EngineConfig::new(nsh_testing::windowed_root::<Harness>());
    config.viewport = Size::new(px(1080.), px(760.));
    Headless::start(config).unwrap()
}

#[test]
fn module_wizard_keeps_edits_between_steps_and_supports_har_search() -> Result<(), String> {
    let mut app = start_harness();
    app.wait_for("Module")?;
    app.press("Module")?;
    app.wait_for("id:scaffold-search")?;
    app.press("id:scaffold-advance")?;
    app.wait_for("id:scaffold.module_name")?;
    app.clear("id:scaffold.module_name")?;
    app.type_text("id:scaffold.module_name", "entry")?;
    app.wait_for("同名模块已存在。")?;
    app.clear("id:scaffold.module_name")?;
    app.type_text("id:scaffold.module_name", "shop")?;
    app.press("id:scaffold-advance")?;
    app.wait_for("ShopAbility")?;
    app.press("上一步")?;
    app.wait_for("shop")?;
    app.press("上一步")?;
    app.type_text("id:scaffold-search", "HAR")?;
    app.wait_for("id:scaffold.static")?;
    app.wait_for_gone("id:scaffold.shared", Duration::from_secs(1))?;
    app.press("id:scaffold-advance")?;
    app.wait_for("完成")?;
    app.wait_for("library")?;
    app.press_key("escape")?;
    app.wait_for_gone("id:scaffold.module_name", Duration::from_secs(1))
}

#[test]
fn source_wizard_previews_tree_directory_and_cancels_cleanly() -> Result<(), String> {
    let mut app = start_harness();
    app.wait_for("Page")?;
    app.press("Page")?;
    app.wait_for("id:run_config.name")?;
    app.clear("id:run_config.name")?;
    app.type_text("id:run_config.name", "Cart")?;
    app.wait_for("entry/src/main/ets/shop/Cart.ets")?;
    app.on_pick_paths(vec![PathBuf::from(
        "/project/entry/src/main/ets/pages/shop",
    )])?;
    app.press("id:scaffold.directory-browse")?;
    app.wait_for("entry/src/main/ets/pages/shop/Cart.ets")?;
    assert_eq!(
        app.screen().input_text("id:scaffold.directory")?,
        Some("pages/shop")
    );
    app.on_pick_paths(vec![PathBuf::from("/project/other/src/main/ets/pages")])?;
    app.press("id:scaffold.directory-browse")?;
    app.wait_for("/project/other/src/main/ets/pages")?;
    assert!(!app.screen().enabled("id:scaffold-advance")?);
    app.press_key("escape")?;
    app.wait_for_gone("id:run_config.name", Duration::from_secs(1))
}

#[test]
fn module_request_keeps_entry_type_product_filter_and_export_choice() {
    let mut d = Draft::start(
        Kind::Module,
        project(),
        Path::new("/project/libs"),
        "entry",
        true,
    );
    assert!(!d.entry);
    d.products.remove(0);
    d.exported = false;
    let Request::Module(c) = d.request() else {
        panic!()
    };
    assert_eq!(c.template, ModuleTemplate::FeatureAbility);
    assert_eq!(c.products, ["pro"]);
    assert_eq!(c.directory, Path::new("libs"));
    assert!(!c.exported);
}

#[test]
fn widget_wizard_filters_templates_and_keeps_sizes_between_steps() -> Result<(), String> {
    let mut app = start_harness();
    app.wait_for("Widget")?;
    app.press("Widget")?;
    app.wait_for("id:widget.hello")?;
    app.type_text("id:scaffold-search", "list")?;
    app.wait_for_gone("id:widget.hello", Duration::from_secs(1))?;
    app.press("id:widget.list")?;
    app.press("id:scaffold-advance")?;
    app.wait_for("id:widget.name")?;
    app.press("2*4")?;
    app.press("2*2")?;
    app.press("上一步")?;
    app.wait_for("id:widget.list")?;
    app.press("id:scaffold-advance")?;
    app.wait_for("id:widget-default")?;
    app.press("取消")?;
    app.wait_for_gone("id:widget.name", Duration::from_secs(1))
}

#[test]
fn widget_configuration_tracks_a_supported_default_and_module_provider() {
    let mut d = Draft {
        kind: Kind::StaticWidget,
        module: "entry".into(),
        ..Default::default()
    };
    d.init_widget("Daily news".to_owned());
    d.step = Step::Source;
    assert_eq!(d.widget.dimensions, ["2*4"]);
    d.dimension("2*4", false);
    d.dimension("6*4", true);
    assert_eq!(d.widget.dimensions, ["2*4"]);
    d.select_widget(open_deveco_core::WidgetTemplate::HelloWorld);
    assert_eq!(d.widget.default_dimension, "2*2");
    d.dimension("2*2", false);
    assert_eq!(d.error_key(), None);
    d.dimension("6*4", true);
    d.dimension("2*2", false);
    let Request::Widget(c) = d.request() else {
        panic!("Expected widget")
    };
    assert_eq!(c.ability, "EntryFormAbility");
    assert_eq!(c.default_dimension, "6*4");
    assert_eq!(c.dimensions, ["6*4"]);
    assert!(!c.dynamic);
}

#[test]
fn stage_wizards_validate_and_cancel_from_each_source_form() -> Result<(), String> {
    let mut app = start_harness();
    app.wait_for("Thread")?;
    app.press("Thread")?;
    app.wait_for("id:scaffold.worker_name")?;
    app.wait_for("entry/src/main/ets/workers/Worker.ets")?;
    app.clear("id:scaffold.worker_name")?;
    app.type_text("id:scaffold.worker_name", "1bad")?;
    app.wait_for(
        "Worker 名称须为 1 至 31 个字符，以英文字母开头，只能包含英文字母、数字和下划线。",
    )?;
    app.press_key("escape")?;
    app.wait_for_gone("id:scaffold.worker_name", Duration::from_secs(1))?;
    app.press("Task")?;
    app.wait_for("entry/src/main/ets/startup/AppStartupTask.ets")?;
    app.press_key("escape")?;
    app.wait_for_gone("id:scaffold.task_name", Duration::from_secs(1))?;
    app.press("Intent")?;
    app.wait_for("EntryAbility")?;
    app.wait_for("entry/src/main/ets/insightintent/OpenPage/IntentExecutorImpl.ets")?;
    app.press_key("escape")?;
    app.wait_for_gone("id:scaffold.intent_name", Duration::from_secs(1))?;
    app.press("Extension")?;
    app.wait_for("id:scaffold.type")?;
    app.press("id:scaffold.type")?;
    app.press("BackupExtensionAbility")?;
    app.wait_for("MyBackupExtensionAbility")?;
    app.press_key("escape")?;
    app.wait_for_gone("id:scaffold.type", Duration::from_secs(1))
}

#[test]
fn stage_requests_preserve_user_edits_and_validate_payloads() {
    let start = |kind| {
        Draft::start(
            kind,
            project(),
            Path::new("/project/entry/src/main/ets"),
            "entry",
            true,
        )
    };
    let mut worker = start(Kind::Worker);
    assert!(matches!(worker.request(),Request::Worker(c) if c.name=="Worker"));
    worker.name = "a".repeat(32);
    assert_eq!(worker.error_key(), Some("scaffold.invalid_worker"));
    let mut intent = start(Kind::Intent);
    intent.inputs = "[1]".into();
    assert_eq!(intent.error_key(), Some("scaffold.invalid_params"));
    intent.inputs = r#"[{"name":"query"}]"#.into();
    assert!(
        matches!(intent.request(),Request::Intent(c) if c.input_params[0]["name"]=="query" && c.ability=="EntryAbility")
    );
    let mut extension = start(Kind::Extension);
    extension.name = "CustomName".into();
    extension.select_extension(Extension::Backup);
    assert!(
        matches!(extension.request(),Request::Ability(c) if c.name=="CustomName" && c.kind==AbilityKind::Extension(Extension::Backup) && !c.exported)
    );
    let task = start(Kind::Startup);
    assert!(
        matches!(task.request(),Request::Startup(c) if c.wait_on_main_thread&&!c.exclude_from_auto_start)
    );
}

#[test]
fn selected_module_owns_the_relative_directory_and_stale_picks_are_ignored() {
    let mut p = project();
    let mut other = p.modules[0].clone();
    other.name = "feature".into();
    other.root = "/project/feature".into();
    p.modules.push(other);
    for kind in [
        Kind::Page,
        Kind::Component,
        Kind::Ability,
        Kind::Form,
        Kind::Extension,
    ] {
        let mut d = Draft::start(kind, p.clone(), &p.root, "entry", false);
        let initial = d.directory_root().unwrap();
        d.select_module("feature");
        let base = d.directory_root().unwrap();
        assert_eq!(base, Path::new("/project/feature/src/main/ets"));
        d.choose_directory(&base, &base.join("pages/shop"));
        d.choose_directory(&initial, &initial.join("wrong"));
        assert_eq!(d.directory, "pages/shop");
        let path = match d.request() {
            Request::Page(c) => c.directory,
            Request::Ability(c) => c.directory,
            _ => panic!("unexpected source request"),
        };
        assert_eq!(path, Path::new("pages/shop"));
    }
    let mut module = Draft::start(Kind::Module, p.clone(), &p.root, "entry", false);
    assert_eq!(module.directory_root().as_deref(), Some(p.root.as_path()));
    module.choose_directory(&p.root, &p.root.join("sub"));
    assert_eq!(module.directory, "sub");
}

#[test]
fn modules_can_omit_products_only_when_the_project_has_none() {
    let mut p = project();
    let mut module = Draft::start(Kind::Module, p.clone(), &p.root, "entry", false);
    module.step = Step::Module;
    module.products.clear();
    assert_eq!(module.error_key(), Some("scaffold.required"));
    p.products.clear();
    let mut module = Draft::start(Kind::Module, p.clone(), &p.root, "entry", false);
    module.step = Step::Module;
    assert_eq!(module.error_key(), None);
    assert!(matches!(module.request(), Request::Module(c) if c.products.is_empty()));
}

#[component]
fn NarrowGallery() -> impl IntoElement {
    crate::theme::apply_ide_theme();
    crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
    start(Kind::StaticWidget);
    view()
        .w(px(548.))
        .h(px(610.))
        .flex_col()
        .child(primary_button("Modules", || start(Kind::Module)))
        .child(primary_button("No modules", || {
            let mut p = project();
            p.modules.clear();
            draft().set(Draft::start(
                Kind::Page,
                p,
                Path::new("/project"),
                "",
                false,
            ));
        }))
        .child(dynamic(|| match draft().with(|d| d.kind) {
            Kind::Module => gallery::gallery().into_element(),
            Kind::Page => form::fields(Step::Source).into_element(),
            _ => widget::gallery().into_element(),
        }))
}

#[test]
fn narrow_galleries_wrap_and_empty_module_pick_lists_are_disabled() -> Result<(), String> {
    let mut app = Headless::start(EngineConfig::new(
        nsh_testing::windowed_root::<NarrowGallery>(),
    ))
    .unwrap();
    for (first, last) in [
        ("id:widget.buttons", "id:widget.full"),
        ("id:scaffold.empty", "id:scaffold.widget"),
    ] {
        app.wait_for(first)?;
        app.wait_for(last)?;
        let a = app.screen().layout(first)?.unwrap().bounds;
        let b = app.screen().layout(last)?.unwrap().bounds;
        assert!(
            a.size.width >= px(146.) && b.origin.y >= a.bottom(),
            "{a:?} {b:?}"
        );
        if first == "id:widget.buttons" {
            app.press("Modules")?;
        }
    }
    app.press("No modules")?;
    app.wait_for("id:scaffold-module-picker")?;
    assert!(!app.screen().enabled("id:scaffold-module-picker")?);
    assert!(!app.screen().enabled("id:scaffold.directory-browse")?);
    Ok(())
}

#[test]
fn module_device_defaults_and_native_roles_follow_the_chosen_products() {
    let mut p = project();
    p.modules[0].device_types = vec!["phone".into()];
    p.modules[0].targets[0].apply_to_products = vec!["free".into()];
    let mut d = Draft::start(Kind::Module, p, Path::new("/project"), "entry", false);
    d.choose(gallery::Tile::Native);
    d.step = Step::Module;
    assert_eq!(d.next(), Some(Step::Ability));
    assert_eq!(d.devices, ["phone"]);
    assert_eq!(d.name, "application");
    assert_eq!(d.ability_name, "ApplicationAbility");
    assert!(
        matches!(d.request(),Request::Module(c) if c.template==ModuleTemplate::NativeFeature(0))
    );
    d.entry = true;
    d.cpp_std = 14;
    d.reset_devices();
    assert_eq!(d.devices, ["tablet"]);
    assert!(
        matches!(d.request(),Request::Module(c) if c.template==ModuleTemplate::NativeEntry(14))
    );
    d.products = vec!["pro".into()];
    assert!(d.device_available("phone"));
    d.choose(gallery::Tile::Shared);
    assert!(d.next().is_none());
    assert_eq!(d.name, "library");
    d.native = true;
    d.cpp_std = 11;
    assert!(matches!(d.request(),Request::Module(c) if c.template==ModuleTemplate::NativeHsp(11)));
    d.native = false;
    assert!(matches!(d.request(),Request::Module(c) if c.template==ModuleTemplate::SharedLibrary));
}

#[test]
fn destination_stage_and_task_forms_produce_distinct_validated_requests() {
    let start = |kind| {
        Draft::start(
            kind,
            project(),
            Path::new("/project/entry/src/main/ets/pages"),
            "entry",
            true,
        )
    };
    let mut dest = start(Kind::Navigation);
    assert!(matches!(dest.request(),Request::Page(c) if c.kind==PageKind::Navigation));
    dest.existing_pages
        .push("/project/entry/src/main/ets/pages/nested/Destination.ets".into());
    assert_eq!(dest.error_key(), Some("project_wizard.duplicate_page"));
    dest.name = "Latest".into();
    dest.project.as_mut().unwrap().products[0].compatible_sdk_version = Some("11".into());
    assert_eq!(dest.error_key(), Some("project_wizard.navigation_api"));
    assert!(
        matches!(start(Kind::AbilityStage).request(),Request::Ability(c) if c.kind==AbilityKind::Stage&&!c.exported)
    );
    let mut task = start(Kind::Startup);
    task.dependencies = "A, B, A".into();
    assert_eq!(
        task.error_key(),
        Some("project_wizard.invalid_dependencies")
    );
    task.dependencies = "A, B".into();
    task.task_pool = true;
    assert!(
        matches!(task.request(),Request::Startup(c) if c.run_on_task_pool && c.dependencies==["A","B"])
    );
}

#[test]
fn native_configuration_survives_previous_and_task_pool_choices_are_keyboard_dismissible()
-> Result<(), String> {
    let mut app = start_harness();
    app.wait_for("Module")?;
    app.press("Module")?;
    app.press("id:scaffold.native")?;
    app.press("id:scaffold-advance")?;
    app.wait_for("id:wizard.cpp_std")?;
    app.press("id:wizard.cpp_std")?;
    app.press("C++14")?;
    app.press("id:scaffold-advance")?;
    app.wait_for("ApplicationAbility")?;
    app.press("上一步")?;
    app.wait_for("C++14")?;
    app.press_key("escape")?;
    app.wait_for_gone("id:scaffold.module_name", Duration::from_secs(1))?;
    app.press("Task")?;
    app.press("id:project_wizard.run_on")?;
    app.wait_for("任务池")?;
    app.press_key("escape")?;
    app.wait_for_gone("任务池", Duration::from_secs(1))?;
    app.type_text("id:project_wizard.dependencies", "Launch, Launch")?;
    assert!(!app.screen().enabled("id:scaffold-advance")?);
    app.press_key("escape")?;
    app.wait_for_gone("id:scaffold.task_name", Duration::from_secs(1))
}

fn project_with_libraries() -> ProjectInfo {
    let mut p = project();
    for (name, kind) in [("book", ModuleKind::Har), ("shared", ModuleKind::Hsp)] {
        p.modules.push(ModuleInfo {
            name: name.into(),
            kind,
            root: PathBuf::from(format!("/project/{name}")),
            targets: vec![],
            abilities: vec![],
            device_types: vec![],
        });
    }
    p
}

#[test]
fn library_contexts_unblock_ability_extension_shared_page_and_package_requests() {
    use open_deveco_core::{ExtensionAbilityTemplateKind as Extension, KitTemplateKind};
    let p = project_with_libraries();
    let har = p.root.join("book");
    let hsp = p.root.join("shared");

    assert!(Kind::Ability.can_use(ModuleKind::Har));
    assert!(Kind::Ability.can_use(ModuleKind::Hsp));
    assert!(Kind::Extension.can_use(ModuleKind::Har));
    assert!(!Kind::Form.can_use(ModuleKind::Har));

    let extension = Draft::start(Kind::Extension, p.clone(), &har, "entry", true);
    assert_eq!(extension.module, "book");
    let Request::Ability(config) = extension.request() else {
        panic!("expected extension request")
    };
    assert_eq!(config.module, "book");
    assert_eq!(config.kind, AbilityKind::Extension(Extension::EmbeddedUi));

    let mut work_scheduler = Draft::start(Kind::Extension, p.clone(), &har, "entry", true);
    work_scheduler.select_extension(Extension::WorkScheduler);
    assert!(matches!(
        work_scheduler.request(),
        Request::Ability(c)
            if c.kind == AbilityKind::Extension(Extension::WorkScheduler) && c.module == "book"
    ));

    let ability = Draft::start(Kind::Ability, p.clone(), &har, "entry", true);
    assert_eq!(ability.module, "book");
    assert!(matches!(
        ability.request(),
        Request::Ability(c) if c.kind == AbilityKind::Ui && c.module == "book"
    ));

    let shared = Draft::start(Kind::SharedPage, p.clone(), &hsp, "entry", true);
    assert_eq!(shared.module, "shared");
    shared_check(&shared);
    let package = Draft::start(Kind::PagePackage, p.clone(), &har, "entry", true);
    assert!(matches!(
        package.request(),
        Request::Page(c) if c.kind == PageKind::Package && c.module == "book"
    ));
    let map = Draft::start(
        Kind::MapPage,
        p.clone(),
        &p.root.join("entry"),
        "entry",
        true,
    );
    assert!(matches!(
        map.request(),
        Request::Page(c) if c.kind == PageKind::Map && c.module == "entry"
    ));

    let napi = Draft::start(Kind::Napi, p.clone(), &p.root.join("entry"), "entry", true);
    assert!(matches!(
        napi.request(),
        Request::Napi(c) if c.module == "entry" && c.name == "entry"
    ));
    let kit = Draft::start(
        Kind::AvSession,
        p.clone(),
        &p.root.join("entry"),
        "entry",
        true,
    );
    assert!(matches!(
        kit.request(),
        Request::Kit(c)
            if c.module == "entry"
                && c.name == "AvSessionKit"
                && c.template == KitTemplateKind::AvSession
    ));
}

fn shared_check(d: &Draft) {
    assert!(matches!(
        d.request(),
        Request::Page(c) if c.kind == PageKind::Shared && c.module == "shared"
    ));
}

#[component]
fn StandaloneWidgetFixture() -> impl IntoElement {
    crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
    let p = project_with_libraries();
    let mut d = Draft::start(
        Kind::StandaloneDynamicWidget,
        p,
        Path::new("/project/shared"),
        "entry",
        true,
    );
    assert_eq!(d.module, "shared");
    d.step = Step::Source;
    let Request::Widget(config) = d.request() else {
        panic!("expected widget request")
    };
    assert!(config.standalone);
    assert!(config.dynamic);
    assert_eq!(config.module, "shared");
    assert_eq!(config.host_module.as_deref(), Some("entry"));
    text("standalone widget ok")
}

#[test]
fn standalone_widget_drafts_use_shared_library_and_host_module() -> Result<(), String> {
    let config = EngineConfig::new(nsh_testing::windowed_root::<StandaloneWidgetFixture>());
    Headless::start(config)
        .unwrap()
        .wait_for("standalone widget ok")
}

#[test]
fn module_templates_that_need_cmake_sync_are_identified() {
    assert!(crate::store::scaffold::module_needs_cmake(
        ModuleTemplate::NativeCpp
    ));
    assert!(crate::store::scaffold::module_needs_cmake(
        ModuleTemplate::NativeEntry(17)
    ));
    assert!(crate::store::scaffold::module_needs_cmake(
        ModuleTemplate::NativeHsp(14)
    ));
    assert!(!crate::store::scaffold::module_needs_cmake(
        ModuleTemplate::EmptyAbility
    ));
    assert!(!crate::store::scaffold::module_needs_cmake(
        ModuleTemplate::StaticLibrary
    ));
}

#[test]
fn reserved_keywords_and_template_conflicts_are_flagged_across_scaffold_forms() {
    let start_kind = |kind| {
        Draft::start(
            kind,
            project(),
            Path::new("/project/entry/src/main/ets"),
            "entry",
            true,
        )
    };

    for kind in [
        Kind::Page,
        Kind::Component,
        Kind::Ability,
        Kind::Form,
        Kind::Napi,
        Kind::AvSession,
    ] {
        let mut d = start_kind(kind);
        for reserved in ["class", "Component", "Entry", "default", "UIAbility"] {
            d.name = reserved.into();
            assert_eq!(
                d.error_key(),
                Some("scaffold.reserved_name"),
                "expected reserved rejection for {kind:?} name={reserved}"
            );
            let field = match kind {
                Kind::Ability | Kind::Form => "scaffold.ability_name",
                Kind::Napi => "new_menu.napi_name",
                Kind::AvSession => "new_menu.avsession_name",
                _ => "run_config.name",
            };
            assert!(d.field_invalid(field));
        }
        d.name = "1invalid".into();
        assert_eq!(d.error_key(), Some("scaffold.invalid_name"));
        d.name = "CheckoutItem".into();
        assert_eq!(d.error_key(), None);
        assert!(!d.field_invalid("run_config.name"));
    }

    let mut nav = start_kind(Kind::Navigation);
    nav.name = "Builder".into();
    assert_eq!(nav.error_key(), Some("scaffold.reserved_name"));
    nav.name = "OrderDetail".into();
    assert_eq!(nav.error_key(), None);

    let mut ext = start_kind(Kind::Extension);
    ext.name = "Want".into();
    assert_eq!(ext.error_key(), Some("scaffold.reserved_name"));
    ext.name = ext.extension.class_name().into();
    assert_eq!(ext.error_key(), Some("scaffold.reserved_name"));
    ext.name = "CustomEmbeddedExt".into();
    assert_eq!(ext.error_key(), None);

    let mut startup = start_kind(Kind::Startup);
    startup.name = "Promise".into();
    assert_eq!(startup.error_key(), Some("scaffold.reserved_name"));
    startup.name = "A".into();
    assert_eq!(startup.error_key(), Some("scaffold.invalid_name"));
    startup.name = "InitAnalytics".into();
    assert_eq!(startup.error_key(), None);

    let mut module = start_kind(Kind::Module);
    module.step = Step::Module;
    module.name = "class".into();
    assert_eq!(module.error_key(), Some("scaffold.reserved_name"));
    assert!(module.field_invalid("scaffold.module_name"));
    module.name = "checkout".into();
    assert_eq!(module.error_key(), None);
    module.step = Step::Ability;
    module.ability_name = "UIAbility".into();
    assert_eq!(module.error_key(), Some("scaffold.reserved_name"));
    assert!(module.field_invalid("scaffold.ability_name"));
    module.ability_name = "CheckoutAbility".into();
    assert_eq!(module.error_key(), None);

    let mut card = Draft {
        kind: Kind::StaticWidget,
        module: "entry".into(),
        ..Default::default()
    };
    card.init_widget("Weather".into());
    card.step = Step::Source;
    card.name = "Component".into();
    assert_eq!(card.error_key(), Some("scaffold.reserved_name"));
    assert!(card.field_invalid("widget.name"));
    card.name = "WeatherCard".into();
    card.ability_name = "FormExtensionAbility".into();
    assert_eq!(card.error_key(), Some("scaffold.reserved_name"));
    assert!(card.field_invalid("scaffold.ability_name"));
    card.ability_name = "WeatherFormAbility".into();
    assert_eq!(card.error_key(), None);
}

struct SpyProject {
    pages: std::sync::Arc<std::sync::Mutex<Vec<NewPageConfig>>>,
    modules: std::sync::Arc<std::sync::Mutex<Vec<NewModuleConfig>>>,
}

impl open_deveco_core::ProjectService for SpyProject {
    fn name(&self) -> &'static str {
        "spy-project"
    }
    fn detect_project(&self, _: &Path) -> open_deveco_core::CoreResult<ProjectInfo> {
        Ok(project())
    }
    fn list_recent_projects(
        &self,
    ) -> open_deveco_core::CoreResult<Vec<open_deveco_core::RecentProjectRecord>> {
        Ok(Vec::new())
    }
    fn save_recent_project(&self, _: &ProjectInfo) -> open_deveco_core::CoreResult<()> {
        Ok(())
    }
    fn list_project_files(
        &self,
        _: &Path,
    ) -> open_deveco_core::CoreResult<Vec<open_deveco_core::ProjectTreeItem>> {
        Ok(Vec::new())
    }
    fn read_project_file(&self, _: &Path) -> open_deveco_core::CoreResult<String> {
        Ok(String::new())
    }
    fn write_project_file(&self, _: &Path, _: &str) -> open_deveco_core::CoreResult<()> {
        Ok(())
    }
    fn rename_project_file(&self, _: &Path, _: &Path) -> open_deveco_core::CoreResult<()> {
        Ok(())
    }
    fn create_project_entry(
        &self,
        _: &Path,
        _: &Path,
        _: bool,
    ) -> open_deveco_core::CoreResult<()> {
        Ok(())
    }
    fn delete_project_entry(&self, _: &Path, _: &Path) -> open_deveco_core::CoreResult<()> {
        Ok(())
    }
    fn index_resources(
        &self,
        _: &Path,
    ) -> open_deveco_core::CoreResult<Vec<open_deveco_core::ResourceEntry>> {
        Ok(Vec::new())
    }
    fn extract_outline(
        &self,
        _: &Path,
        _: &str,
    ) -> open_deveco_core::CoreResult<Vec<open_deveco_core::OutlineSymbol>> {
        Ok(Vec::new())
    }
    fn load_toolchain_settings(
        &self,
    ) -> open_deveco_core::CoreResult<open_deveco_core::ToolchainSettings> {
        Ok(open_deveco_core::ToolchainSettings::default())
    }
    fn save_toolchain_settings(
        &self,
        _: &open_deveco_core::ToolchainSettings,
    ) -> open_deveco_core::CoreResult<()> {
        Ok(())
    }
    fn load_ui_locale(&self) -> open_deveco_core::CoreResult<Option<String>> {
        Ok(None)
    }
    fn save_ui_locale(&self, _: Option<&str>) -> open_deveco_core::CoreResult<()> {
        Ok(())
    }
    fn load_log_level(&self) -> open_deveco_core::CoreResult<Option<String>> {
        Ok(None)
    }
    fn save_log_level(
        &self,
        _: open_deveco_core::LogRecordLevel,
    ) -> open_deveco_core::CoreResult<()> {
        Ok(())
    }
    fn detect_toolchain_settings(
        &self,
    ) -> open_deveco_core::CoreResult<open_deveco_core::ToolchainSettings> {
        Ok(open_deveco_core::ToolchainSettings::default())
    }
    fn watch_workspace(&self, _: &Path) -> open_deveco_core::CoreResult<()> {
        Ok(())
    }
    fn take_workspace_changed(&self) -> bool {
        false
    }
    fn resolve_resource(&self, _: &Path, _: &str) -> open_deveco_core::CoreResult<Option<String>> {
        Ok(None)
    }
    fn add_module(
        &self,
        root: &Path,
        config: &NewModuleConfig,
    ) -> open_deveco_core::CoreResult<open_deveco_core::ScaffoldResult> {
        self.modules.lock().unwrap().push(config.clone());
        Ok(open_deveco_core::ScaffoldResult {
            project: project(),
            file: root
                .join(&config.directory)
                .join(&config.name)
                .join("Index.ets"),
            changed_files: Vec::new(),
        })
    }
    fn add_page(
        &self,
        root: &Path,
        config: &NewPageConfig,
    ) -> open_deveco_core::CoreResult<open_deveco_core::ScaffoldResult> {
        self.pages.lock().unwrap().push(config.clone());
        Ok(open_deveco_core::ScaffoldResult {
            project: project(),
            file: root
                .join("entry/src/main/ets")
                .join(&config.directory)
                .join(format!("{}.ets", config.name)),
            changed_files: Vec::new(),
        })
    }
}

struct RestoreServices(open_deveco_core::AppServices);
impl Drop for RestoreServices {
    fn drop(&mut self) {
        crate::services::set_app_services(self.0.clone());
    }
}

#[test]
fn source_wizard_blocks_reserved_keywords_and_allows_valid_page_and_component() -> Result<(), String>
{
    use crate::services::{app_services, set_app_services};
    use open_deveco_core::AppServices;
    use std::sync::{Arc, Mutex};

    #[component]
    fn PageValidationHarness() -> impl IntoElement {
        untracked(|| {
            crate::theme::apply_ide_theme();
            crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
            crate::plugins::initialize();
            crate::store::seed_project_root(PathBuf::from("/project"));
        });
        view()
            .flex_col()
            .child(primary_button("Open Page", || start(Kind::Page)))
            .child(primary_button("Open Component", || start(Kind::Component)))
            .child(source_window())
    }

    let pages = Arc::new(Mutex::new(Vec::new()));
    let old = app_services();
    set_app_services(AppServices {
        project: Arc::new(SpyProject {
            pages: Arc::clone(&pages),
            modules: Arc::new(Mutex::new(Vec::new())),
        }),
        ..old.clone()
    });
    let _guard = RestoreServices(old);

    let mut config = EngineConfig::new(nsh_testing::windowed_root::<PageValidationHarness>());
    config.viewport = Size::new(px(1080.), px(760.));
    let mut app = Headless::start(config).unwrap();
    let gone = Duration::from_secs(2);

    app.wait_for("Open Page")?;
    app.press("Open Page")?;
    app.wait_for("id:run_config.name")?;

    let valid_border = app
        .screen()
        .view_style("id:run_config.name")?
        .unwrap()
        .border_colors;
    assert!(app.screen().enabled("id:scaffold-advance")?);

    for reserved in ["class", "Component"] {
        app.clear("id:run_config.name")?;
        app.type_text("id:run_config.name", reserved)?;
        app.wait_for("id:scaffold-error")?;
        app.wait_for("Cannot use a reserved keyword or framework symbol as the identifier.")?;
        assert!(!app.screen().enabled("id:scaffold-advance")?);
        let invalid_border = app
            .screen()
            .view_style("id:run_config.name")?
            .unwrap()
            .border_colors;
        assert_ne!(invalid_border, valid_border);
        app.press_key("enter")?;
        assert!(app.screen().matches("id:run_config.name")?);
        assert!(pages.lock().unwrap().is_empty());
    }

    app.clear("id:run_config.name")?;
    app.type_text("id:run_config.name", "CheckoutPage")?;
    app.wait_for_gone("id:scaffold-error", gone)?;
    assert!(app.screen().enabled("id:scaffold-advance")?);
    assert_eq!(
        app.screen()
            .view_style("id:run_config.name")?
            .unwrap()
            .border_colors,
        valid_border
    );
    app.press_key("enter")?;
    app.wait_for_gone("id:run_config.name", gone)?;

    app.press("Open Component")?;
    app.wait_for("id:run_config.name")?;
    app.type_text("id:run_config.name", "Component")?;
    app.wait_for("id:scaffold-error")?;
    assert!(!app.screen().enabled("id:scaffold-advance")?);
    app.press_key("enter")?;
    assert!(app.screen().matches("id:run_config.name")?);
    assert_eq!(pages.lock().unwrap().len(), 1);

    app.clear("id:run_config.name")?;
    app.type_text("id:run_config.name", "UserBadge")?;
    app.wait_for_gone("id:scaffold-error", gone)?;
    assert!(app.screen().enabled("id:scaffold-advance")?);
    app.press("id:scaffold-advance")?;
    app.wait_for_gone("id:run_config.name", gone)?;

    let created = pages.lock().unwrap();
    assert_eq!(created.len(), 2);
    assert_eq!(created[0].kind, PageKind::Page);
    assert_eq!(created[0].name, "CheckoutPage");
    assert_eq!(created[1].kind, PageKind::Component);
    assert_eq!(created[1].name, "UserBadge");
    Ok(())
}

#[test]
fn module_target_ohos_test_and_whitespace_variants_report_reserved_error() {
    let mut module = Draft::start(
        Kind::Module,
        project(),
        Path::new("/project"),
        "entry",
        false,
    );
    module.choose(gallery::Tile::Static);
    module.step = Step::Module;
    assert_eq!(module.error_key(), None);

    for reserved in ["ohosTest", "  ohosTest  ", "\tohosTest\n"] {
        module.target = reserved.into();
        assert_eq!(module.error_key(), Some("scaffold.reserved_target"));
        assert!(module.field_invalid("run_config.target"));
    }

    module.target = "   ".into();
    assert_eq!(module.error_key(), Some("scaffold.required"));
    assert!(module.field_invalid("run_config.target"));

    module.target = "bad target".into();
    assert_eq!(module.error_key(), Some("scaffold.required"));
    assert!(module.field_invalid("run_config.target"));

    module.target = "lite".into();
    assert_eq!(module.error_key(), None);
    assert!(!module.field_invalid("run_config.target"));
}

#[test]
fn module_wizard_blocks_reserved_ohos_test_target_and_allows_custom_target() -> Result<(), String> {
    use crate::services::{app_services, set_app_services};
    use open_deveco_core::AppServices;
    use std::sync::{Arc, Mutex};

    #[component]
    fn ModuleTargetHarness() -> impl IntoElement {
        untracked(|| {
            crate::theme::apply_ide_theme();
            crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
            crate::plugins::initialize();
            crate::store::seed_project_root(PathBuf::from("/project"));
        });
        view()
            .flex_col()
            .child(primary_button("Open Module", || start(Kind::Module)))
            .child(module_window())
    }

    let modules = Arc::new(Mutex::new(Vec::new()));
    let old = app_services();
    set_app_services(AppServices {
        project: Arc::new(SpyProject {
            pages: Arc::new(Mutex::new(Vec::new())),
            modules: Arc::clone(&modules),
        }),
        ..old.clone()
    });
    let _guard = RestoreServices(old);

    let mut config = EngineConfig::new(nsh_testing::windowed_root::<ModuleTargetHarness>());
    config.viewport = Size::new(px(1080.), px(760.));
    let mut app = Headless::start(config).unwrap();
    let gone = Duration::from_secs(2);

    app.wait_for("Open Module")?;
    app.press("Open Module")?;
    app.wait_for("id:scaffold.static")?;
    app.press("id:scaffold.static")?;
    app.press("id:scaffold-advance")?;
    app.wait_for("id:run_config.target")?;

    let unfocused_valid_border = app
        .screen()
        .view_style("id:run_config.target")?
        .unwrap()
        .border_colors;
    assert!(app.screen().enabled("id:scaffold-advance")?);

    let mut invalid_border = [0; 4];
    for bad_target in ["ohosTest", "  ohosTest  "] {
        app.clear("id:run_config.target")?;
        app.type_text("id:run_config.target", bad_target)?;
        app.wait_for("id:scaffold-error")?;
        app.wait_for("ohosTest is reserved for test targets. Enter another target name.")?;
        assert!(!app.screen().enabled("id:scaffold-advance")?);
        invalid_border = app
            .screen()
            .view_style("id:run_config.target")?
            .unwrap()
            .border_colors;
        assert_ne!(invalid_border, unfocused_valid_border);
        app.press_key("enter")?;
        assert!(app.screen().matches("id:run_config.target")?);
        assert!(modules.lock().unwrap().is_empty());
    }

    app.clear("id:run_config.target")?;
    app.type_text("id:run_config.target", "lite")?;
    app.wait_for_gone("id:scaffold-error", gone)?;
    assert!(app.screen().enabled("id:scaffold-advance")?);
    let focused_valid_border = app
        .screen()
        .view_style("id:run_config.target")?
        .unwrap()
        .border_colors;
    assert_ne!(focused_valid_border, invalid_border);
    assert_ne!(focused_valid_border, unfocused_valid_border);
    app.press("id:scaffold-advance")?;
    app.wait_for_gone("id:run_config.target", gone)?;

    let created = modules.lock().unwrap();
    assert_eq!(created.len(), 1);
    assert_eq!(created[0].target, "lite");
    Ok(())
}

#[test]
fn directory_validation_matches_backend_rules_across_hidden_whitespace_quotes_and_multilevel_paths()
{
    let mut page = Draft::start(
        Kind::Page,
        project(),
        Path::new("/project/entry/src/main/ets"),
        "entry",
        false,
    );
    for (bad, expected_key) in [
        (".private", "scaffold.invalid_dir_hidden"),
        ("pages/.tmp", "scaffold.invalid_dir_hidden"),
        (" pages", "scaffold.invalid_dir_whitespace"),
        ("pages ", "scaffold.invalid_dir_whitespace"),
        ("pages /sub", "scaffold.invalid_dir_whitespace"),
        ("pages/ ", "scaffold.invalid_dir_whitespace"),
        ("\"pages\"", "scaffold.invalid_dir_chars"),
        ("'pages'", "scaffold.invalid_dir_chars"),
        ("pages:sub", "scaffold.invalid_dir_chars"),
        ("pages\\sub", "scaffold.invalid_dir_chars"),
        (".", "scaffold.invalid_dir"),
        ("./pages", "scaffold.invalid_dir"),
        ("pages/.", "scaffold.invalid_dir"),
        ("../outside", "scaffold.invalid_dir"),
    ] {
        page.directory = bad.into();
        assert_eq!(
            page.error_key(),
            Some(expected_key),
            "unexpected error key for page directory {bad:?}"
        );
        assert!(page.field_invalid("scaffold.directory"));
    }

    for good in ["", "pages", "pages/shop/checkout", "v1.0/pages"] {
        page.directory = good.into();
        assert_eq!(
            page.error_key(),
            None,
            "expected valid page directory {good:?}"
        );
        assert!(!page.field_invalid("scaffold.directory"));
    }

    let mut ability = Draft::start(
        Kind::Ability,
        project(),
        Path::new("/project"),
        "entry",
        false,
    );
    assert!(ability.name.is_empty());
    assert!(!ability.field_invalid("scaffold.directory"));
    ability.directory = ".private".into();
    assert!(ability.field_invalid("scaffold.directory"));

    let mut module = Draft::start(
        Kind::Module,
        project(),
        Path::new("/project"),
        "entry",
        false,
    );
    module.step = Step::Module;
    module.directory = "pages/.tmp".into();
    assert_eq!(module.error_key(), Some("scaffold.invalid_dir_hidden"));
    assert!(module.field_invalid("scaffold.parent"));
    module.directory = "modules/features".into();
    assert_eq!(module.error_key(), None);
    assert!(!module.field_invalid("scaffold.parent"));
}

#[test]
fn source_and_module_wizards_reject_hidden_whitespace_and_quoted_directories_before_submit()
-> Result<(), String> {
    use crate::services::{app_services, set_app_services};
    use open_deveco_core::AppServices;
    use std::sync::{Arc, Mutex};

    #[component]
    fn DirectoryValidationHarness() -> impl IntoElement {
        untracked(|| {
            crate::theme::apply_ide_theme();
            crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
            crate::plugins::initialize();
            crate::store::seed_project_root(PathBuf::from("/project"));
        });
        view()
            .flex_col()
            .child(primary_button("Open Page", || start(Kind::Page)))
            .child(primary_button("Open Module", || start(Kind::Module)))
            .child(module_window())
            .child(source_window())
    }

    let pages = Arc::new(Mutex::new(Vec::new()));
    let modules = Arc::new(Mutex::new(Vec::new()));
    let old = app_services();
    set_app_services(AppServices {
        project: Arc::new(SpyProject {
            pages: Arc::clone(&pages),
            modules: Arc::clone(&modules),
        }),
        ..old.clone()
    });
    let _guard = RestoreServices(old);

    let mut config = EngineConfig::new(nsh_testing::windowed_root::<DirectoryValidationHarness>());
    config.viewport = Size::new(px(1080.), px(760.));
    let mut app = Headless::start(config).unwrap();
    let gone = Duration::from_secs(2);

    app.wait_for("Open Page")?;
    app.press("Open Page")?;
    app.wait_for("id:scaffold.directory")?;

    let valid_border = app
        .screen()
        .view_style("id:scaffold.directory")?
        .unwrap()
        .border_colors;
    assert!(app.screen().enabled("id:scaffold-advance")?);

    for (bad_dir, expected_error) in [
        (
            ".private",
            "Directory segments cannot start with a dot (.).",
        ),
        (
            "pages/.tmp",
            "Directory segments cannot start with a dot (.).",
        ),
        (
            "  pages  ",
            "Directory segments cannot start or end with whitespace.",
        ),
        (
            "\"pages\"",
            "Directory cannot contain quotes, colons, backslashes, or line breaks.",
        ),
    ] {
        app.clear("id:scaffold.directory")?;
        app.type_text("id:scaffold.directory", bad_dir)?;
        app.wait_for("id:scaffold-error")?;
        app.wait_for(expected_error)?;
        assert!(!app.screen().enabled("id:scaffold-advance")?);
        let invalid_border = app
            .screen()
            .view_style("id:scaffold.directory")?
            .unwrap()
            .border_colors;
        assert_ne!(invalid_border, valid_border);
        app.press_key("enter")?;
        assert!(app.screen().matches("id:scaffold.directory")?);
        assert!(pages.lock().unwrap().is_empty());
    }

    app.clear("id:scaffold.directory")?;
    app.type_text("id:scaffold.directory", "pages/shop/checkout")?;
    app.wait_for_gone("id:scaffold-error", gone)?;
    assert!(app.screen().enabled("id:scaffold-advance")?);
    app.press("id:scaffold-advance")?;
    app.wait_for_gone("id:scaffold.directory", gone)?;

    app.press("Open Page")?;
    app.wait_for("id:scaffold.directory")?;
    app.clear("id:scaffold.directory")?;
    app.type_text("id:scaffold.directory", ".private")?;
    app.wait_for("id:scaffold-error")?;
    app.press_key("escape")?;
    app.wait_for_gone("id:scaffold.directory", gone)?;

    app.press("Open Module")?;
    app.wait_for("id:scaffold.static")?;
    app.press("id:scaffold.static")?;
    app.press("id:scaffold-advance")?;
    app.wait_for("id:scaffold.parent")?;

    for (bad_parent, expected_error) in [
        (
            ".private",
            "Directory segments cannot start with a dot (.).",
        ),
        (
            "modules/.tmp",
            "Directory segments cannot start with a dot (.).",
        ),
        (
            "../outside",
            "Enter a relative directory without parent references.",
        ),
    ] {
        app.clear("id:scaffold.parent")?;
        app.type_text("id:scaffold.parent", bad_parent)?;
        app.wait_for("id:scaffold-error")?;
        app.wait_for(expected_error)?;
        assert!(!app.screen().enabled("id:scaffold-advance")?);
        app.press_key("enter")?;
        assert!(app.screen().matches("id:scaffold.parent")?);
        assert!(modules.lock().unwrap().is_empty());
    }

    app.clear("id:scaffold.parent")?;
    app.type_text("id:scaffold.parent", "modules/features")?;
    app.wait_for_gone("id:scaffold-error", gone)?;
    assert!(app.screen().enabled("id:scaffold-advance")?);
    app.press("id:scaffold-advance")?;
    app.wait_for_gone("id:scaffold.parent", gone)?;

    let created_pages = pages.lock().unwrap();
    assert_eq!(created_pages.len(), 1);
    assert_eq!(created_pages[0].directory, Path::new("pages/shop/checkout"));

    let created_modules = modules.lock().unwrap();
    assert_eq!(created_modules.len(), 1);
    assert_eq!(created_modules[0].directory, Path::new("modules/features"));
    Ok(())
}
