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
