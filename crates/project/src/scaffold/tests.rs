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
        assert_eq!(module.targets.len(), 1);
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
