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
