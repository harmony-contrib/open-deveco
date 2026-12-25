use super::*;
use crate::ProjectManager;
use open_deveco_core::ProjectService;
use std::fs;

fn fixture() -> tempfile::TempDir {
    let tmp = tempfile::tempdir().unwrap();
    fs::write(tmp.path().join("build-profile.json5"),"{\r\n  // keep products\r\n  app:{products:[{name:'phone'},{name:'tablet'}]}, modules:[],\r\n}").unwrap();
    fs::write(
        tmp.path().join("oh-package.json5"),
        "{name:'demo', /* retain */ dependencies:{base:'^1.0.0'},}",
    )
    .unwrap();
    tmp
}

fn config(name: &str, template: ModuleTemplate) -> NewModuleConfig {
    NewModuleConfig {
        name: name.into(),
        template,
        ability_name: if template == ModuleTemplate::ArkUiWidget {
            "EntryFormAbility".into()
        } else {
            "DemoAbility".into()
        },
        exported: true,
        directory: "modules".into(),
        products: vec!["phone".into()],
        target: "lite".into(),
        device_types: vec!["phone".into()],
    }
}

fn read(path: PathBuf) -> Value {
    let text = fs::read_to_string(&path).unwrap();
    if path.extension().unwrap() == "json" {
        serde_json::from_str(&text).unwrap()
    } else {
        json5::from_str(&text).unwrap()
    }
}

#[test]
fn targets_without_products_are_only_allowed_in_productless_projects() {
    let tmp = fixture();
    let root = tmp.path();
    let manager = ProjectManager::with_db_path(root.join("app.db"));
    let mut cfg = config("library", ModuleTemplate::StaticLibrary);
    cfg.products.clear();
    assert!(manager.add_module(root, &cfg).is_err());
    let manifest = root.join("build-profile.json5");
    fs::write(&manifest, "{app:{products:[]},modules:[]}").unwrap();
    manager.add_module(root, &cfg).unwrap();
    cfg.name = "second".into();
    cfg.products.push("default".into());
    manager.add_module(root, &cfg).unwrap();
    let profile = read(manifest);
    for i in 0..2 {
        assert_eq!(
            profile["modules"][i]["targets"][0],
            serde_json::json!({"name":"lite"})
        );
    }
}

#[test]
fn creates_all_module_templates_and_keeps_lossless_root_registrations() {
    use ModuleTemplate::*;
    let tmp = fixture();
    let root = tmp.path();
    let manager = ProjectManager::with_db_path(root.join("app.db"));
    for (i, (template, kind)) in [
        (EmptyAbility, ModuleKind::Entry),
        (FeatureAbility, ModuleKind::Feature),
        (StaticLibrary, ModuleKind::Har),
        (SharedLibrary, ModuleKind::Hsp),
        (NativeCpp, ModuleKind::Har),
        (ArkUiWidget, ModuleKind::Feature),
    ]
    .into_iter()
    .enumerate()
    {
        let name = format!("demo{i}");
        let cfg = config(&name, template);
        let result = manager.add_module(root, &cfg).unwrap();
        assert!(result.file.exists());
        assert_eq!(result.project.modules.len(), i + 1);
        let module = &result.project.modules[i];
        assert_eq!(module.kind, kind);
        assert_eq!(module.targets.len(), 2);
        assert_eq!(module.targets[1].name, "ohosTest");
        let system = match kind {
            ModuleKind::Entry | ModuleKind::Feature => "hapTasks",
            ModuleKind::Har => "harTasks",
            ModuleKind::Hsp => "hspTasks",
        };
        let script = fs::read_to_string(module.root.join("hvigorfile.ts")).unwrap();
        assert!(script.contains(&format!("system: {system}")));
        let test = read(module.root.join("src/ohosTest/module.json5"));
        assert_eq!(test["module"]["name"], format!("{name}_test"));
        assert_eq!(test["module"]["deviceTypes"], json!(cfg.device_types));
        assert!(
            module
                .root
                .join("src/ohosTest/ets/test/List.test.ets")
                .is_file()
        );
        assert!(module.root.join(".gitignore").is_file());
        assert_eq!(module.targets[0].name, "lite");
        assert!(module.targets[0].applies_to("phone"));
        assert!(!module.targets[0].applies_to("tablet"));
        let pkg = read(root.join("oh-package.json5"));
        let key = if matches!(kind, ModuleKind::Har | ModuleKind::Hsp) {
            "dependencies"
        } else {
            "overrides"
        };
        assert_eq!(pkg[key][&name], format!("@module:{name}"));
        assert_eq!(pkg["dependencies"]["base"], "^1.0.0");
        let manifest = read(module.root.join("src/main/module.json5"));
        if matches!(kind, ModuleKind::Har | ModuleKind::Hsp) {
            assert!(
                manager.list_ohpm_modules(root).unwrap()[0]
                    .local_dependency_roots
                    .contains(&module.root)
            );
            assert!(
                module
                    .root
                    .join("src/main/resources/base/element/string.json")
                    .exists()
            );
            if kind == ModuleKind::Hsp {
                assert_eq!(manifest["module"]["deliveryWithInstall"], true);
                assert!(
                    fs::read_to_string(module.root.join("src/main/ets/components/Hello.ets"))
                        .unwrap()
                        .contains("build(): void")
                );
            }
        } else if template != ArkUiWidget {
            let launch = &manifest["module"]["abilities"][0];
            assert_eq!(launch["startWindowIcon"], "$media:demoability_start");
            assert_eq!(launch["startWindowBackground"], "$color:demoability_start");
            assert!(
                module
                    .root
                    .join("src/main/resources/base/media/demoability_start.svg")
                    .exists()
            );
        }
        if template == NativeCpp {
            assert!(
                fs::read_to_string(module.root.join("src/main/cpp/CMakeLists.txt"))
                    .unwrap()
                    .contains("add_library(demo4 SHARED")
            );
            assert_eq!(
                read(
                    module
                        .root
                        .join("src/main/cpp/types/libdemo4/oh-package.json5")
                )["name"],
                "libdemo4.so"
            );
        }
        if template == ArkUiWidget {
            assert!(
                module
                    .root
                    .join("src/main/resources/base/profile/form_config.json")
                    .exists()
            );
        }
        assert!(manager.add_module(root, &cfg).is_err());
    }
    assert!(
        fs::read_to_string(root.join("hvigorfile.ts"))
            .unwrap()
            .contains("system: appTasks")
    );
    assert!(root.join("hvigor/hvigor-config.json5").is_file());
    assert!(root.join(".gitignore").is_file());
    assert!(
        fs::read_to_string(root.join("build-profile.json5"))
            .unwrap()
            .contains("// keep products\r\n")
    );
    assert!(
        fs::read_to_string(root.join("oh-package.json5"))
            .unwrap()
            .contains("/* retain */")
    );
}

#[test]
fn adding_a_module_preserves_existing_build_scripts_and_legacy_configuration() {
    for legacy in [false, true] {
        let tmp = fixture();
        let root = tmp.path();
        let script = if legacy {
            "hvigorfile.js"
        } else {
            "hvigorfile.ts"
        };
        let settings = if legacy {
            "hvigor-config.json5"
        } else {
            "hvigor/hvigor-config.json5"
        };
        fs::create_dir_all(root.join(settings).parent().unwrap()).unwrap();
        let files = [
            (script, "// custom plugin"),
            (settings, "{modelVersion:'6.1.0'}"),
            (".gitignore", "/custom/"),
        ];
        for (path, contents) in files {
            fs::write(root.join(path), contents).unwrap();
        }
        add_module(root, &config("secondary", ModuleTemplate::FeatureAbility)).unwrap();
        for (path, contents) in files {
            assert_eq!(fs::read_to_string(root.join(path)).unwrap(), contents);
        }
        assert_eq!(root.join("hvigorfile.ts").exists(), !legacy);
        assert_eq!(root.join("hvigor/hvigor-config.json5").exists(), !legacy);
    }
}

#[test]
fn pages_components_and_abilities_register_their_own_resources() {
    let tmp = fixture();
    let root = tmp.path();
    let manager = ProjectManager::with_db_path(root.join("app.db"));
    let result = manager
        .add_module(root, &config("demo", ModuleTemplate::FeatureAbility))
        .unwrap();
    let main = result.project.modules[0].root.join("src/main");
    let pages = main.join("resources/base/profile/main_pages.json");
    let mut page = NewPageConfig {
        name: "Detail".into(),
        module: "demo".into(),
        kind: PageKind::Page,
        directory: "pages/shop".into(),
    };
    let r = manager.add_page(root, &page).unwrap();
    assert!(
        fs::read_to_string(r.file)
            .unwrap()
            .starts_with("@Entry\n@Component\nstruct Detail")
    );
    assert!(manager.add_page(root, &page).is_err());
    page.kind = PageKind::Component;
    page.name = "Price".into();
    let r = manager.add_page(root, &page).unwrap();
    assert!(
        fs::read_to_string(r.file)
            .unwrap()
            .contains("export struct Price")
    );
    assert_eq!(
        read(pages.clone())["src"],
        json!(["pages/Index", "pages/shop/Detail"])
    );
    let mut ability = NewAbilityConfig {
        name: "ShopAbility".into(),
        module: "demo".into(),
        kind: AbilityKind::Ui,
        directory: "shop".into(),
        exported: false,
    };
    let r = manager.add_ability(root, &ability).unwrap();
    assert_eq!(
        r.project.modules[0].abilities,
        ["DemoAbility", "ShopAbility"]
    );
    assert_eq!(read(pages)["src"][2], "pages/ShopAbilityPage");
    assert!(main.join("ets/pages/ShopAbilityPage.ets").exists());
    ability.kind = AbilityKind::Form;
    ability.directory = "widget".into();
    assert!(manager.add_ability(root, &ability).is_err());
    assert!(!main.join("ets/widget").exists());
    ability.name = "ShopForm".into();
    manager.add_ability(root, &ability).unwrap();
    let doc = read(main.join("module.json5"));
    assert_eq!(doc["module"]["abilities"][1]["exported"], false);
    let form = &doc["module"]["extensionAbilities"][0];
    assert_eq!(form["type"], "form");
    assert_eq!(form["srcEntry"], "./ets/widget/ShopForm.ets");
    let resource = form["metadata"][0]["resource"]
        .as_str()
        .unwrap()
        .strip_prefix("$profile:")
        .unwrap();
    let profile = read(main.join(format!("resources/base/profile/{resource}.json")));
    assert!(
        main.join(profile["forms"][0]["src"].as_str().unwrap())
            .exists()
    );
}

#[test]
fn refuses_unsafe_paths_malformed_profiles_and_package_collisions_before_writing() {
    let tmp = fixture();
    let root = tmp.path();
    let mut c = config("base", ModuleTemplate::StaticLibrary);
    let original = fs::read(root.join("build-profile.json5")).unwrap();
    assert!(add_module(root, &c).is_err());
    c.name = "valid".into();
    c.directory = "../outside".into();
    assert!(add_module(root, &c).is_err());
    c.directory = "modules".into();
    c.target = "ohosTest".into();
    assert!(add_module(root, &c).is_err());
    c.target = "lite".into();
    c.products = vec!["unknown".into()];
    assert!(add_module(root, &c).is_err());
    assert!(!root.join("modules").exists());
    assert_eq!(
        fs::read(root.join("build-profile.json5")).unwrap(),
        original
    );
    add_module(root, &config("demo", ModuleTemplate::EmptyAbility)).unwrap();
    let main = root.join("modules/demo/src/main");
    let profile = main.join("resources/base/profile/main_pages.json");
    fs::write(&profile, "{ bad").unwrap();
    let mut page = NewPageConfig {
        name: "Cart".into(),
        module: "demo".into(),
        kind: PageKind::Page,
        directory: "pages".into(),
    };
    assert!(add_page(root, &page).is_err());
    assert!(!main.join("ets/pages/Cart.ets").exists());
    assert_eq!(fs::read_to_string(&profile).unwrap(), "{ bad");
    fs::write(
        main.join("module.json5"),
        "{module:{pages:'$profile:custom', /* keep */ other:42}}",
    )
    .unwrap();
    add_page(root, &page).unwrap();
    assert_eq!(
        read(main.join("resources/base/profile/custom.json"))["src"],
        json!(["pages/Cart"])
    );
    page.directory = "/tmp".into();
    assert!(add_page(root, &page).is_err());
    #[cfg(unix)]
    {
        let outside = tempfile::tempdir().unwrap();
        std::os::unix::fs::symlink(outside.path(), main.join("ets/link")).unwrap();
        page.directory = "link".into();
        assert!(add_page(root, &page).is_err());
        assert!(!outside.path().join("Cart.ets").exists());
    }
}

#[test]
fn stale_manifest_rolls_back_new_sources_and_earlier_edits() {
    let tmp = fixture();
    let root = tmp.path();
    let mut plan = Plan::new(root);
    let file = root.join("lib/src/Hello.ets");
    plan.create(file.clone(), "created").unwrap();
    let pkg = root.join("oh-package.json5");
    let original = fs::read(&pkg).unwrap();
    for path in [pkg.clone(), root.join("build-profile.json5")] {
        plan.edit(path, None, |doc| {
            doc["extra"] = json!(1);
            Ok(())
        })
        .unwrap();
    }
    fs::write(root.join("build-profile.json5"), "{}").unwrap();
    assert!(plan.commit(file).is_err());
    assert!(!root.join("lib").exists());
    assert_eq!(fs::read(pkg).unwrap(), original);
    assert_eq!(
        fs::read_to_string(root.join("build-profile.json5")).unwrap(),
        "{}"
    );
}

fn widget(name: &str) -> open_deveco_core::NewWidgetConfig {
    open_deveco_core::NewWidgetConfig {
        module: "entry".into(),
        name: name.into(),
        display_name: "Today".into(),
        description: "A small card".into(),
        ability: "EntryFormAbility".into(),
        dimensions: open_deveco_core::NewWidgetConfig::DIMENSIONS
            .map(String::from)
            .into(),
        default_dimension: "2*4".into(),
        ..Default::default()
    }
}
#[test]
fn widgets_share_one_extension_and_keep_existing_form_settings() {
    let tmp = fixture();
    let root = tmp.path();
    let manager = ProjectManager::with_db_path(root.join("app.db"));
    manager
        .add_module(root, &config("entry", ModuleTemplate::EmptyAbility))
        .unwrap();
    let main = root.join("modules/entry/src/main");
    let module = main.join("module.json5");
    fs::write(
        &module,
        format!("// Keep me\n{}", fs::read_to_string(&module).unwrap()),
    )
    .unwrap();
    let profile = main.join("resources/base/profile/form_config.json");
    manager.add_widget(root, &widget("demo")).unwrap();
    let mut other = widget("playlist");
    other.dynamic = true;
    other.template = open_deveco_core::WidgetTemplate::List;
    manager.add_widget(root, &other).unwrap();
    assert!(
        fs::read_to_string(&module)
            .unwrap()
            .starts_with("// Keep me")
    );
    let manifest = read(module);
    let entries = manifest["module"]["extensionAbilities"].as_array().unwrap();
    assert_eq!(entries.len(), 1);
    assert_eq!(
        entries[0]["metadata"][0]["resource"],
        "$profile:form_config"
    );
    assert!(main.join(entries[0]["srcEntry"].as_str().unwrap()).exists());
    let data = read(profile.clone());
    assert_eq!(data["forms"][0]["defaultDimension"], "2*4");
    assert_eq!(
        data["forms"][0]["supportDimensions"]
            .as_array()
            .unwrap()
            .len(),
        5
    );
    assert_eq!(data["forms"][0]["isDynamic"], false);
    assert_eq!(data["forms"][1]["isDynamic"], true);
    assert_eq!(data["forms"][1]["isDefault"], false);
    let src = main.join(data["forms"][1]["src"].as_str().unwrap());
    assert!(fs::read_to_string(src).unwrap().contains("Tomorrow"));
    assert!(manager.add_widget(root, &other).is_err());
    other.name = "bad".into();
    other.default_dimension = "1*1".into();
    assert!(manager.add_widget(root, &other).is_err());
    assert!(!main.join("ets/bad").exists());
    assert_eq!(read(profile), data);
}
#[test]
fn hml_widgets_require_dynamic_mode_and_create_assets() {
    let tmp = fixture();
    let root = tmp.path();
    let manager = ProjectManager::with_db_path(root.join("app.db"));
    manager
        .add_module(root, &config("entry", ModuleTemplate::EmptyAbility))
        .unwrap();
    let mut c = widget("photos");
    c.javascript = true;
    c.template = open_deveco_core::WidgetTemplate::Image;
    assert!(manager.add_widget(root, &c).is_err());
    c.dynamic = true;
    manager.add_widget(root, &c).unwrap();
    let folder = root.join("modules/entry/src/main/js/photos");
    for path in [
        "pages/index/index.hml",
        "pages/index/index.json",
        "pages/index/index.css",
        "common/picture.svg",
    ] {
        assert!(folder.join(path).is_file());
    }
}

fn stage_fixture() -> tempfile::TempDir {
    let tmp = fixture();
    add_module(tmp.path(), &config("entry", ModuleTemplate::EmptyAbility)).unwrap();
    tmp
}

#[test]
fn worker_registration_preserves_build_options_and_is_atomic() {
    use open_deveco_core::NewWorkerConfig;
    let tmp = stage_fixture();
    let root = tmp.path();
    let module = open_deveco_core::path::normalize_workspace_path(root).join("modules/entry");
    let profile = module.join("build-profile.json5");
    fs::write(&profile,"{ // keep\n apiType:'stageMode',buildOption:{sourceOption:{workers:['./old.ets'],extra:true}}}").unwrap();
    let worker = |name: &str| {
        add_worker(
            root,
            &NewWorkerConfig {
                module: "entry".into(),
                name: name.into(),
            },
        )
    };
    let result = worker("worker").unwrap();
    assert_eq!(result.file, module.join("src/main/ets/workers/worker.ets"));
    assert!(
        fs::read_to_string(&result.file)
            .unwrap()
            .contains("ThreadWorkerGlobalScope")
    );
    let source = read(profile.clone())["buildOption"]["sourceOption"].clone();
    assert_eq!(
        source,
        json!({"workers":["./old.ets","./src/main/ets/workers/worker.ets"],"extra":true})
    );
    assert!(fs::read_to_string(&profile).unwrap().contains("// keep"));
    for invalid in [
        "worker",
        "WORKER",
        "../bad",
        "1task",
        "12345678901234567890123456789012",
        "",
    ] {
        assert!(worker(invalid).is_err());
    }
    fs::remove_file(&result.file).unwrap();
    assert!(worker("worker").is_err());
    fs::write(&profile, "{buildOption:{sourceOption:null}}").unwrap();
    assert!(worker("worker").is_err());
    assert!(!result.file.exists());
}

#[test]
fn startup_and_intents_keep_existing_registrations_and_reject_invalid_bindings() {
    use open_deveco_core::{InsightIntentMode, NewInsightIntentConfig, NewStartupTaskConfig};
    let tmp = stage_fixture();
    let root = tmp.path();
    let main = root.join("modules/entry/src/main");
    let profiles = main.join("resources/base/profile");
    let startup = |name: &str| {
        add_startup_task(
            root,
            &NewStartupTaskConfig {
                module: "entry".into(),
                name: name.into(),
                run_on_task_pool: false,
                dependencies: vec![],
                wait_on_main_thread: false,
                exclude_from_auto_start: true,
            },
        )
    };
    startup("LoadData").unwrap();
    startup("LoadTheme").unwrap();
    assert!(startup("LoadData").is_err());
    let manifest = read(main.join("module.json5"));
    assert_eq!(manifest["module"]["appStartup"], "$profile:startup_config");
    let profile = read(profiles.join("startup_config.json"));
    assert!(
        main.join(profile["configEntry"].as_str().unwrap())
            .is_file()
    );
    assert_eq!(profile["startupTasks"][0]["excludeFromAutoStart"], true);
    assert_eq!(profile["startupTasks"][1]["name"], "LoadTheme");
    let mut intent = NewInsightIntentConfig {
        module: "entry".into(),
        name: "ReadData".into(),
        version: "1.0.0".into(),
        domain: "app".into(),
        ability: "Missing".into(),
        mode: InsightIntentMode::Foreground,
        input_params: vec![json!({"name":"title","type":"string"})],
        output_params: vec![],
    };
    assert!(add_insight_intent(root, &intent).is_err());
    assert_eq!(read(main.join("module.json5")), manifest);
    intent.ability = "DemoAbility".into();
    let result = add_insight_intent(root, &intent).unwrap();
    assert!(result.file.ends_with("ReadData/IntentExecutorImpl.ets"));
    assert!(
        fs::read_to_string(&result.file)
            .unwrap()
            .contains("window.WindowStage")
    );
    assert!(add_insight_intent(root, &intent).is_err());
    intent.name = "SyncData".into();
    intent.mode = InsightIntentMode::Background;
    add_insight_intent(root, &intent).unwrap();
    let profile = read(profiles.join("insight_intent.json"));
    assert_eq!(
        profile["insightIntents"][0]["inputParams"][0]["name"],
        "title"
    );
    assert_eq!(
        profile["insightIntents"][1]["uiAbility"]["executeMode"][0],
        "background"
    );
    let manifest = read(main.join("module.json5"));
    let refs = manifest["module"]["metadata"].as_array().unwrap();
    assert_eq!(
        refs.iter()
            .filter(|m| m["resource"] == "$profile:insight_intent")
            .count(),
        1
    );
}

#[test]
fn extension_matrix_registers_sources_and_binds_ui_intents() {
    use open_deveco_core::{
        ExtensionAbilityTemplateKind as Extension, InsightIntentMode, NewInsightIntentConfig,
    };
    let tmp = stage_fixture();
    let root = tmp.path();
    let main = root.join("modules/entry/src/main");
    for kind in Extension::ALL {
        let template = NewAbilityConfig {
            module: "entry".into(),
            kind: AbilityKind::Extension(kind),
            name: format!("My{}", kind.class_name()),
            directory: "extensions".into(),
            exported: false,
        };
        let result = add_ability(root, &template).unwrap();
        let source = fs::read_to_string(&result.file).unwrap();
        assert!(source.contains(&format!("extends {}", kind.class_name())));
        assert!(add_ability(root, &template).is_err());
    }
    let manifest = read(main.join("module.json5"));
    let entries = manifest["module"]["extensionAbilities"].as_array().unwrap();
    assert_eq!(entries.len(), Extension::ALL.len());
    assert!(
        entries
            .iter()
            .all(|e| main.join(e["srcEntry"].as_str().unwrap()).is_file())
    );
    let backup = entries.iter().find(|e| e["type"] == "backup").unwrap();
    assert_eq!(backup["metadata"][0]["resource"], "$profile:backup_config");
    assert_eq!(
        read(main.join("resources/base/profile/backup_config.json"))["allowToBackupRestore"],
        true
    );
    assert!(
        entries
            .iter()
            .any(|e| e["type"] == "dataShare" && e["uri"].is_string())
    );
    let intent = NewInsightIntentConfig {
        module: "entry".into(),
        name: "ShowData".into(),
        domain: "app".into(),
        version: "1.0.0".into(),
        ability: "MyUIExtensionAbility".into(),
        mode: InsightIntentMode::UiExtension,
        input_params: vec![],
        output_params: vec![],
    };
    add_insight_intent(root, &intent).unwrap();
    let profile = read(main.join("resources/base/profile/insight_intent.json"));
    assert_eq!(
        profile["insightIntents"][0]["uiExtension"]["ability"],
        "MyUIExtensionAbility"
    );
}

#[test]
fn arkui_x_discovery_accepts_config_or_bridge_without_changing_modules() {
    let tmp = stage_fixture();
    let root = tmp.path();
    let original = scanner::detect_project(root).unwrap();
    assert!(original.arkui_x.is_none());
    fs::write(root.join("arkui-x-config.json5"), "{}").unwrap();
    assert!(
        scanner::detect_project(root)
            .unwrap()
            .arkui_x
            .unwrap()
            .config
            .is_some()
    );
    let bridge = original.root.join(".arkui-x");
    fs::create_dir_all(bridge.join("android")).unwrap();
    fs::create_dir_all(bridge.join("ios")).unwrap();
    let project = scanner::detect_project(root).unwrap();
    let cross = project.arkui_x.unwrap();
    assert_eq!(cross.android, Some(bridge.join("android")));
    assert_eq!(cross.ios, Some(bridge.join("ios")));
    assert_eq!(project.modules, original.modules);
}

#[test]
fn navigation_registers_the_builder_in_the_selected_profile_and_stage_is_unique() {
    let temp = stage_fixture();
    let root = temp.path();
    let main = root.join("modules/entry/src/main");
    let manifest = main.join("module.json5");
    let profile = main.join("resources/base/profile");
    let pages = fs::read(profile.join("main_pages.json")).unwrap();
    let mut doc = read(manifest.clone());
    doc["module"]["routerMap"] = json!("$profile:shop_routes");
    fs::write(&manifest, doc.to_string()).unwrap();
    let mut page = NewPageConfig {
        module: "entry".into(),
        name: "Details".into(),
        kind: PageKind::Navigation,
        directory: "pages/shop".into(),
    };
    let result = add_page(root, &page).unwrap();
    let source = fs::read_to_string(&result.file).unwrap();
    assert!(
        source.contains("NavDestination()") && source.contains("export function DetailsBuilder(")
    );
    assert!(!source.contains("@Entry"));
    assert_eq!(fs::read(profile.join("main_pages.json")).unwrap(), pages);
    let custom = profile.join("shop_routes.json");
    let routes = read(custom.clone());
    assert_eq!(
        routes["routerMap"][0],
        json!({"name":"Details","pageSourceFile":"src/main/ets/pages/shop/Details.ets","buildFunction":"DetailsBuilder"})
    );
    page.directory = "pages/other".into();
    assert!(add_page(root, &page).is_err());
    assert_eq!(read(custom), routes);
    assert!(!main.join("ets/pages/other/Details.ets").exists());

    let mut stage = NewAbilityConfig {
        module: "entry".into(),
        name: "MyStage".into(),
        kind: AbilityKind::Stage,
        directory: "stage".into(),
        exported: false,
    };
    let file = add_ability(root, &stage).unwrap().file;
    assert!(
        fs::read_to_string(file)
            .unwrap()
            .contains("extends AbilityStage")
    );
    let staged = read(manifest.clone());
    assert_eq!(staged["module"]["srcEntry"], "./ets/stage/MyStage.ets");
    assert_eq!(staged["module"]["abilities"], doc["module"]["abilities"]);
    stage.name = "OtherStage".into();
    assert!(add_ability(root, &stage).is_err());
    assert!(!main.join("ets/stage/OtherStage.ets").exists());
    assert_eq!(read(manifest), staged);
}

#[test]
fn navigation_respects_product_api_and_confines_custom_routes() {
    let temp = stage_fixture();
    let root = temp.path();
    let main = root.join("modules/entry/src/main");
    let manifest = main.join("module.json5");
    let build = root.join("build-profile.json5");
    let mut app = read(build.clone());
    app["app"]["products"][0]["compatibleSdkVersion"] = json!(11);
    app["app"]["products"][1]["compatibleSdkVersion"] = json!("4.0.0(10)");
    fs::write(&build, app.to_string()).unwrap();
    let page = NewPageConfig {
        module: "entry".into(),
        name: "Welcome".into(),
        kind: PageKind::Navigation,
        directory: "pages".into(),
    };
    let before = read(manifest.clone());
    assert!(add_page(root, &page).is_err());
    assert_eq!(read(manifest.clone()), before);
    app["app"]["products"][0]["compatibleSdkVersion"] = json!(12);
    fs::write(&build, app.to_string()).unwrap();
    let mut invalid = before.clone();
    invalid["module"]["routerMap"] = json!("$profile:../../outside");
    fs::write(&manifest, invalid.to_string()).unwrap();
    assert!(add_page(root, &page).is_err());
    assert!(!main.join("ets/pages/Welcome.ets").exists());
    fs::write(&manifest, before.to_string()).unwrap();
    add_page(root, &page).unwrap();
    assert_eq!(read(manifest)["module"]["routerMap"], "$profile:router_map");
    assert!(
        main.join("resources/base/profile/router_map.json")
            .is_file()
    );
}

#[test]
fn startup_pool_depends_on_existing_tasks_and_invalid_changes_are_atomic() {
    let temp = stage_fixture();
    let root = temp.path();
    let main = root.join("modules/entry/src/main");
    let profile = main.join("resources/base/profile/startup_config.json");
    let mut task = open_deveco_core::NewStartupTaskConfig {
        module: "entry".into(),
        name: "Warmup".into(),
        run_on_task_pool: false,
        dependencies: vec![],
        wait_on_main_thread: true,
        exclude_from_auto_start: false,
    };
    add_startup_task(root, &task).unwrap();
    let before = read(profile.clone());
    task.name = "Initialize".into();
    task.run_on_task_pool = true;
    for deps in [
        vec!["Missing"],
        vec!["Warmup", "Warmup"],
        vec!["Initialize"],
    ] {
        task.dependencies = deps.into_iter().map(str::to_owned).collect();
        assert!(add_startup_task(root, &task).is_err());
        assert_eq!(read(profile.clone()), before);
        assert!(!main.join("ets/startup/Initialize.ets").exists());
    }
    task.dependencies = vec!["Warmup".into()];
    add_startup_task(root, &task).unwrap();
    let after = read(profile);
    assert_eq!(after["startupTasks"][1]["runOnThread"], "taskPool");
    assert_eq!(after["startupTasks"][1]["dependencies"], json!(["Warmup"]));
}

#[test]
fn native_roles_and_languages_create_matching_sources_and_tasks() {
    use ModuleTemplate::*;
    let temp = fixture();
    let root = temp.path();
    for (name, template, kind, task) in [
        ("nativeEntry", NativeEntry(14), "entry", "hapTasks"),
        ("featureCpp", NativeFeature(14), "feature", "hapTasks"),
        ("libCpp", NativeHar(14), "har", "harTasks"),
        ("sharedCpp", NativeHsp(14), "shared", "hspTasks"),
    ] {
        add_module(root, &config(name, template)).unwrap();
        let module = root.join("modules").join(name);
        let main = module.join("src/main");
        let doc = read(main.join("module.json5"));
        assert_eq!(doc["module"]["type"], kind);
        assert!(
            fs::read_to_string(module.join("hvigorfile.ts"))
                .unwrap()
                .contains(task)
        );
        assert!(
            fs::read_to_string(main.join("cpp/CMakeLists.txt"))
                .unwrap()
                .contains("CMAKE_CXX_STANDARD 14")
        );
        let lib = format!("lib{name}.so");
        assert_eq!(
            read(module.join("oh-package.json5"))["dependencies"][&lib],
            format!("file:./src/main/cpp/types/lib{name}")
        );
        let source = if task == "hapTasks" {
            main.join("ets/pages/Index.ets")
        } else {
            module.join("Index.ets")
        };
        assert!(fs::read_to_string(source).unwrap().contains(&lib));
    }
    assert!(add_module(root, &config("badcpp", NativeHsp(99))).is_err());
    assert!(!root.join("modules/badcpp").exists());
    add_module(root, &config("myRust", RustNative)).unwrap();
    let rust = root.join("modules/myRust");
    assert!(
        fs::read_to_string(rust.join("native/Cargo.toml"))
            .unwrap()
            .contains("myrust_native")
    );
    assert!(
        fs::read_to_string(rust.join("native/src/lib.rs"))
            .unwrap()
            .contains("#[napi]")
    );
    assert!(
        fs::read_to_string(rust.join("Index.ets"))
            .unwrap()
            .contains("libmyrust_native.so")
    );
    add_module(root, &config("demoCj", CangjieInterop)).unwrap();
    let cj = root.join("modules/demoCj");
    assert!(
        fs::read_to_string(cj.join("src/main/cangjie/main.cj"))
            .unwrap()
            .contains("@Interop[ArkTS]")
    );
    assert!(
        fs::read_to_string(cj.join("Index.ets"))
            .unwrap()
            .contains("libohos_app_cangjie_demoCj.so")
    );
}

#[test]
fn atomic_feature_does_not_convert_a_regular_app() {
    let temp = fixture();
    let root = temp.path();
    fs::create_dir_all(root.join("AppScope")).unwrap();
    let scope = root.join("AppScope/app.json5");
    fs::write(&scope, "{app:{bundleName:'com.example.demo'}}").unwrap();
    let cfg = config("instant", ModuleTemplate::AtomicService);
    assert!(add_module(root, &cfg).is_err());
    assert!(!root.join("modules/instant").exists());
    let source = "{app:{bundleName:'com.example.demo',bundleType:'atomicService'}}";
    fs::write(&scope, source).unwrap();
    add_module(root, &cfg).unwrap();
    assert_eq!(fs::read_to_string(scope).unwrap(), source);
    let doc = read(root.join("modules/instant/src/main/module.json5"));
    assert_eq!(doc["module"]["type"], "feature");
    assert_eq!(doc["module"]["installationFree"], true);
    assert_eq!(doc["module"]["extensionAbilities"][0]["type"], "form");
}

#[test]
fn resource_creation_is_scoped_to_a_real_module_or_appscope() {
    let tmp = stage_fixture();
    let root = tmp.path();
    let path = Path::new("modules/entry/src/main/resources/zh_CN/element/labels.json");
    create_resource_file(root, path, r#"{"string":[]}"#).unwrap();
    assert!(create_resource_file(root, path, "{}").is_err());
    assert_eq!(read(root.join(path)), json!({"string":[]}));
    create_resource_file(
        root,
        Path::new("AppScope/resources/base/profile/links.json"),
        "{}",
    )
    .unwrap();
    for invalid in [
        "../outside.json",
        "src/main/resources/base/profile/test.json",
        "AppScope/resources/base/profile/../other.json",
        "modules/entry/src/main/resources/base/element/x.ets",
        "modules/other/src/main/resources/base/profile/other.json",
    ] {
        assert!(create_resource_file(root, Path::new(invalid), "{}").is_err());
    }
    #[cfg(unix)]
    {
        let outside = tempfile::tempdir().unwrap();
        std::os::unix::fs::symlink(outside.path(), root.join("AppScope/resources/base/element"))
            .unwrap();
        assert!(
            create_resource_file(
                root,
                Path::new("AppScope/resources/base/element/external.json"),
                "{}"
            )
            .is_err()
        );
        assert!(!outside.path().join("external.json").exists());
    }
}

#[test]
fn route_source_aliases_do_not_register_twice_and_builder_names_cannot_shadow_components() {
    let tmp = stage_fixture();
    let root = tmp.path();
    let main = root.join("modules/entry/src/main");
    let profile = main.join("resources/base/profile/router_map.json");
    let original = json!({"routerMap":[{"name":"Earlier","pageSourceFile":"./src/main/ets/pages/Other.ets","buildFunction":"EarlierBuilder"}]});
    fs::write(&profile, original.to_string()).unwrap();
    let mut page = NewPageConfig {
        module: "entry".into(),
        name: "Other".into(),
        kind: PageKind::Navigation,
        directory: "pages".into(),
    };
    assert!(add_page(root, &page).is_err());
    assert_eq!(read(profile), original);
    assert!(read(main.join("module.json5"))["module"]["routerMap"].is_null());
    assert!(!main.join("ets/pages/Other.ets").exists());
    for symbol in ["Builder", "Object", "Text", "NavDestination"] {
        page.name = symbol.into();
        assert!(add_page(root, &page).is_err());
        assert!(!main.join(format!("ets/pages/{symbol}.ets")).exists());
    }
    page.name = "name".into();
    let source = fs::read_to_string(add_page(root, &page).unwrap().file).unwrap();
    assert!(!source.contains("nameBuilder(name:"));
    assert!(source.contains("name()"));
}

#[test]
fn cpp11_native_modules_do_not_depend_on_designated_initializer_extensions() {
    let tmp = fixture();
    let root = tmp.path();
    add_module(root, &config("native11", ModuleTemplate::NativeFeature(11))).unwrap();
    let cpp = root.join("modules/native11/src/main/cpp");
    let source = fs::read_to_string(cpp.join("napi_init.cpp")).unwrap();
    assert!(source.contains("demoModule.nm_modname = \"native11\""));
    assert!(!source.contains("\n    .nm_version"));
    assert!(
        fs::read_to_string(cpp.join("CMakeLists.txt"))
            .unwrap()
            .contains("CMAKE_CXX_STANDARD 11")
    );
}

#[test]
fn har_and_hsp_allow_abilities_shared_pages_page_packages_and_library_extensions() {
    use open_deveco_core::{
        ExtensionAbilityTemplateKind as Extension, NewAbilityConfig, NewPageConfig, PageKind,
        ProjectService,
    };
    let tmp = fixture();
    let root = tmp.path();
    let manager = ProjectManager::with_db_path(root.join("app.db"));
    manager
        .add_module(root, &config("libhar", ModuleTemplate::StaticLibrary))
        .unwrap();
    manager
        .add_module(root, &config("libhsp", ModuleTemplate::SharedLibrary))
        .unwrap();

    let ability = NewAbilityConfig {
        module: "libhar".into(),
        name: "LibraryAbility".into(),
        kind: AbilityKind::Ui,
        directory: "ability".into(),
        exported: true,
    };
    let result = manager.add_ability(root, &ability).unwrap();
    assert!(
        fs::read_to_string(&result.file)
            .unwrap()
            .contains("extends UIAbility")
    );
    let har_manifest = read(root.join("modules/libhar/src/main/module.json5"));
    assert_eq!(
        har_manifest["module"]["abilities"][0]["name"],
        "LibraryAbility"
    );

    for (kind, extension_type) in [
        (Extension::EmbeddedUi, "embeddedUI"),
        (Extension::WorkScheduler, "workScheduler"),
    ] {
        let extension = NewAbilityConfig {
            module: "libhar".into(),
            name: format!("Har{}", kind.class_name()),
            kind: AbilityKind::Extension(kind),
            directory: "extensions".into(),
            exported: false,
        };
        manager.add_ability(root, &extension).unwrap();
        let manifest = read(root.join("modules/libhar/src/main/module.json5"));
        assert!(
            manifest["module"]["extensionAbilities"]
                .as_array()
                .unwrap()
                .iter()
                .any(|entry| entry["type"] == extension_type)
        );
    }
    let agent = NewAbilityConfig {
        module: "libhar".into(),
        name: "HarAgent".into(),
        kind: AbilityKind::Extension(Extension::Agent),
        directory: "extensions".into(),
        exported: false,
    };
    assert!(manager.add_ability(root, &agent).is_err());

    let package = NewPageConfig {
        module: "libhar".into(),
        name: "Card".into(),
        kind: PageKind::Package,
        directory: "components".into(),
    };
    let result = manager.add_page(root, &package).unwrap();
    let source = fs::read_to_string(&result.file).unwrap();
    assert!(source.contains("@Component") && source.contains("export struct Card"));
    assert!(
        !read(root.join("modules/libhar/src/main/module.json5"))["module"]["pages"].is_string()
    );
    let shared_on_har = NewPageConfig {
        module: "libhar".into(),
        name: "Shared".into(),
        kind: PageKind::Shared,
        directory: "pages".into(),
    };
    assert!(manager.add_page(root, &shared_on_har).is_err());

    let shared = NewPageConfig {
        module: "libhsp".into(),
        name: "Shared".into(),
        kind: PageKind::Shared,
        directory: "pages".into(),
    };
    let result = manager.add_page(root, &shared).unwrap();
    assert!(fs::read_to_string(&result.file).unwrap().contains("@Entry"));
    assert_eq!(
        read(root.join("modules/libhsp/src/main/resources/base/profile/main_pages.json"))["src"],
        json!(["pages/Shared"])
    );
    let hsp_ability = NewAbilityConfig {
        module: "libhsp".into(),
        name: "SharedAbility".into(),
        kind: AbilityKind::Ui,
        directory: "ability".into(),
        exported: false,
    };
    manager.add_ability(root, &hsp_ability).unwrap();
    let package_on_hsp = NewPageConfig {
        module: "libhsp".into(),
        name: "Card".into(),
        kind: PageKind::Package,
        directory: "components".into(),
    };
    assert!(manager.add_page(root, &package_on_hsp).is_err());
}

#[test]
fn standalone_widget_links_host_and_shared_library_modules() {
    use open_deveco_core::{ProjectService, WidgetTemplate};
    let tmp = stage_fixture();
    let root = tmp.path();
    let manager = ProjectManager::with_db_path(root.join("app.db"));
    manager
        .add_module(root, &config("widgets", ModuleTemplate::SharedLibrary))
        .unwrap();
    let mut standalone = widget("forecast");
    standalone.module = "widgets".into();
    standalone.host_module = Some("entry".into());
    standalone.standalone = true;
    standalone.dynamic = true;
    standalone.template = WidgetTemplate::HelloWorld;
    let result = manager.add_widget(root, &standalone).unwrap();
    assert!(result.file.is_file());
    let library = read(root.join("modules/widgets/src/main/module.json5"));
    assert_eq!(library["module"]["formExtensionModule"], "entry");
    assert!(
        library["module"]["extensionAbilities"]
            .as_array()
            .is_some_and(|items| items.iter().any(|item| item["type"] == "form"))
    );
    let host = read(root.join("modules/entry/src/main/module.json5"));
    assert_eq!(host["module"]["formWidgetModule"], "widgets");
    assert!(
        root.join("modules/widgets/src/main/resources/base/profile/form_config.json")
            .is_file()
    );
    let mut embedded = widget("embedded");
    embedded.module = "widgets".into();
    assert!(manager.add_widget(root, &embedded).is_err());
}

#[test]
fn kit_avsession_and_napi_templates_generate_declarations_and_build_entries() {
    use open_deveco_core::{KitTemplateKind, NewKitConfig, NewNapiConfig, ProjectService};
    let tmp = stage_fixture();
    let root = tmp.path();
    let manager = ProjectManager::with_db_path(root.join("app.db"));
    let kit = NewKitConfig {
        module: "entry".into(),
        name: "AvSessionKit".into(),
        template: KitTemplateKind::AvSession,
        directory: "".into(),
    };
    let result = manager.add_kit(root, &kit).unwrap();
    assert!(
        result
            .file
            .ends_with("modules/entry/src/main/ets/AvSessionKit.ets")
    );
    assert!(
        fs::read_to_string(&result.file)
            .unwrap()
            .contains("createAVSession")
    );
    assert!(manager.add_kit(root, &kit).is_err());

    let napi = NewNapiConfig {
        module: "entry".into(),
        name: "hello".into(),
    };
    let result = manager.add_napi(root, &napi).unwrap();
    assert!(result.file.ends_with("src/main/cpp/napi_init.cpp"));
    let main = root.join("modules/entry/src/main");
    assert!(
        fs::read_to_string(main.join("cpp/CMakeLists.txt"))
            .unwrap()
            .contains("add_library(hello SHARED napi_init.cpp)")
    );
    assert_eq!(
        read(main.join("cpp/types/libhello/oh-package.json5"))["name"],
        "libhello.so"
    );
    assert!(
        read(root.join("modules/entry/oh-package.json5"))["dependencies"]["libhello.so"]
            .as_str()
            .unwrap()
            .ends_with("src/main/cpp/types/libhello")
    );
    assert_eq!(
        read(root.join("modules/entry/build-profile.json5"))["buildOption"]["externalNativeOptions"]
            ["path"],
        "./src/main/cpp/CMakeLists.txt"
    );
    assert!(manager.add_napi(root, &napi).is_err());
    let second = NewNapiConfig {
        module: "entry".into(),
        name: "second".into(),
    };
    manager.add_napi(root, &second).unwrap();
    let cmake = fs::read_to_string(main.join("cpp/CMakeLists.txt")).unwrap();
    assert!(cmake.contains("add_library(second SHARED second_napi.cpp)"));
}

#[test]
fn agent_and_agent_ui_extensions_register_profiles_and_pages() {
    use open_deveco_core::{
        ExtensionAbilityTemplateKind as Extension, NewAbilityConfig, ProjectService,
    };
    let tmp = stage_fixture();
    let root = tmp.path();
    let manager = ProjectManager::with_db_path(root.join("app.db"));
    let agent = NewAbilityConfig {
        module: "entry".into(),
        name: "WeatherAgent".into(),
        kind: AbilityKind::Extension(Extension::Agent),
        directory: "extensions".into(),
        exported: true,
    };
    manager.add_ability(root, &agent).unwrap();
    let agent_ui = NewAbilityConfig {
        module: "entry".into(),
        name: "WeatherAgentUI".into(),
        kind: AbilityKind::Extension(Extension::AgentUi),
        directory: "extensions".into(),
        exported: true,
    };
    manager.add_ability(root, &agent_ui).unwrap();
    let manifest = read(root.join("modules/entry/src/main/module.json5"));
    let extensions = manifest["module"]["extensionAbilities"].as_array().unwrap();
    let agent = extensions
        .iter()
        .find(|e| e["name"] == "WeatherAgent")
        .unwrap();
    assert_eq!(agent["type"], "agent");
    assert_eq!(agent["metadata"][0]["resource"], "$profile:agent_config");
    assert!(
        root.join("modules/entry/src/main/resources/base/profile/agent_config.json")
            .is_file()
    );
    let agent_ui = extensions
        .iter()
        .find(|e| e["name"] == "WeatherAgentUI")
        .unwrap();
    assert_eq!(agent_ui["type"], "agentUI");
    let pages = read(root.join("modules/entry/src/main/resources/base/profile/main_pages.json"));
    assert!(
        pages["src"]
            .as_array()
            .unwrap()
            .iter()
            .any(|src| src == "extensions/pages/WeatherAgentUIPage")
    );
}

#[test]
fn reserved_scaffold_identifiers_are_rejected_and_valid_names_succeed() {
    let tmp = stage_fixture();
    let root = tmp.path();
    let manager = ProjectManager::with_db_path(root.join("app.db"));

    for bad in ["class", "Component", "Entry", "default", "UIAbility"] {
        let page = NewPageConfig {
            module: "entry".into(),
            kind: PageKind::Page,
            name: bad.into(),
            directory: "pages".into(),
        };
        assert!(
            manager.add_page(root, &page).is_err(),
            "expected reserved identifier rejection for page {bad}"
        );
        let component = NewPageConfig {
            kind: PageKind::Component,
            directory: "components".into(),
            ..page
        };
        assert!(
            manager.add_page(root, &component).is_err(),
            "expected reserved identifier rejection for component {bad}"
        );
    }

    let builder_nav = NewPageConfig {
        module: "entry".into(),
        kind: PageKind::Navigation,
        name: "Builder".into(),
        directory: "pages".into(),
    };
    assert!(manager.add_page(root, &builder_nav).is_err());

    let valid_page = NewPageConfig {
        module: "entry".into(),
        kind: PageKind::Page,
        name: "CheckoutPage".into(),
        directory: "pages".into(),
    };
    let created_page = manager.add_page(root, &valid_page).unwrap();
    assert!(created_page.file.is_file());

    let valid_component = NewPageConfig {
        module: "entry".into(),
        kind: PageKind::Component,
        name: "UserBadge".into(),
        directory: "components".into(),
    };
    let created_component = manager.add_page(root, &valid_component).unwrap();
    assert!(created_component.file.is_file());
}

#[test]
fn module_creation_rejects_ohos_test_target_and_accepts_custom_target() {
    let tmp = fixture();
    let root = tmp.path();
    let manager = ProjectManager::with_db_path(root.join("app.db"));

    for bad_target in ["ohosTest", " ohosTest "] {
        let mut cfg = config("library", ModuleTemplate::StaticLibrary);
        cfg.target = bad_target.into();
        let err = manager.add_module(root, &cfg).unwrap_err();
        assert!(err.to_string().contains("Invalid module target"));
        assert!(!root.join("modules").exists());
    }

    let valid = config("library", ModuleTemplate::StaticLibrary);
    let created = manager.add_module(root, &valid).unwrap();
    assert!(created.file.is_file());
    assert_eq!(created.project.modules[0].targets[0].name, "lite");
}

#[test]
fn refuses_hidden_whitespace_quoted_directories_and_allows_multilevel_paths() {
    let tmp = fixture();
    let root = tmp.path();
    add_module(root, &config("entry", ModuleTemplate::EmptyAbility)).unwrap();

    for bad_dir in [
        ".private",
        "pages/.tmp",
        " pages",
        "pages ",
        "pages /sub",
        "\"pages\"",
        "'pages'",
        "pages:sub",
        "../outside",
    ] {
        let page = NewPageConfig {
            name: "Cart".into(),
            module: "entry".into(),
            kind: PageKind::Page,
            directory: bad_dir.into(),
        };
        assert!(
            add_page(root, &page).is_err(),
            "expected page scaffold failure for directory {bad_dir:?}"
        );
        let mut module_cfg = config("libmod", ModuleTemplate::StaticLibrary);
        module_cfg.directory = bad_dir.into();
        module_cfg.target = "default".into();
        assert!(
            add_module(root, &module_cfg).is_err(),
            "expected module scaffold failure for directory {bad_dir:?}"
        );
    }

    assert!(!root.join("modules/entry/src/main/ets/.private").exists());
    assert!(!root.join("modules/entry/src/main/ets/pages/.tmp").exists());
    assert!(!root.join(".private").exists());

    let valid_page = NewPageConfig {
        name: "Checkout".into(),
        module: "entry".into(),
        kind: PageKind::Page,
        directory: "pages/shop/checkout".into(),
    };
    let page_result = add_page(root, &valid_page).unwrap();
    assert!(page_result.file.is_file());
    assert_eq!(
        read(root.join("modules/entry/src/main/resources/base/profile/main_pages.json"))["src"],
        json!(["pages/Index", "pages/shop/checkout/Checkout"])
    );

    let mut valid_module = config("feature_sub", ModuleTemplate::StaticLibrary);
    valid_module.directory = "modules/features".into();
    valid_module.target = "default".into();
    let module_result = add_module(root, &valid_module).unwrap();
    assert!(module_result.file.is_file());
    assert!(
        root.join("modules/features/feature_sub/src/main/module.json5")
            .is_file()
    );
}
