use super::*;
use crate::ProjectDb;

#[test]
fn wizard_validates_cross_platform_fields_before_tool_discovery() {
    use open_deveco_core::{
        NewProjectConfig, ProjectInputError::*, ProjectService, ProjectTemplateKind,
    };

    let temp = tempfile::tempdir().unwrap();
    let service = crate::ProjectManager::with_db_path(temp.path().join("projects.db"));
    let mut config = NewProjectConfig {
        project_name: "Mobile App".into(),
        bundle_name: "com.example.App".into(),
        parent_dir: temp.path().to_owned(),
        template: ProjectTemplateKind::EmptyAbility,
        options: Default::default(),
    };
    config.options.compatible_sdk = "9".into();
    assert_eq!(service.project_input_error(&config), None);
    config.options.arkui_x = Some(Platforms::default());
    assert_eq!(service.project_input_error(&config), Some(Sdk));
    config.options.compatible_sdk = "10".into();
    assert_eq!(service.project_input_error(&config), None);
    config.options.arkui_x = Some(Platforms {
        android: false,
        ios: false,
        library: false,
    });
    assert_eq!(service.project_input_error(&config), Some(Devices));
    for library in [true, false] {
        let mut config = config.clone();
        if !library {
            config.template = ProjectTemplateKind::NativeCpp;
        }
        config.options.arkui_x = Some(Platforms {
            library,
            ..Default::default()
        });
        assert_eq!(service.project_input_error(&config), Some(Name));
        config.project_name = "Mobile_1".into();
        assert_eq!(service.project_input_error(&config), Some(Bundle));
        config.bundle_name.make_ascii_lowercase();
        config.options.module_name = "other".into();
        assert_eq!(service.project_input_error(&config), Some(Module));
        config.options.module_name = "entry".into();
        assert_eq!(service.project_input_error(&config), None);
    }
}

#[test]
fn cancellation_after_publishing_restores_binary_files_and_new_directories() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let created = root.join(".arkui-x/android/res/icon.png");
    let existing = root.join("source.bin");
    fs::write(&existing, [0xff, 0x00]).unwrap();
    let mut plan = crate::scaffold::plan::Plan::new(root);
    plan.stage(created.clone(), None, vec![3, 5], false)
        .unwrap();
    plan.stage(existing.clone(), Some(vec![0xff, 0x00]), vec![6, 9], false)
        .unwrap();
    let cancel = AtomicBool::new(false);
    let result = plan.commit_checked(created.clone(), || {
        if fs::read(&existing).unwrap() == [6, 9] && created.exists() {
            cancel.store(true, Ordering::Relaxed);
        }
        check(&cancel)
    });
    assert!(result.unwrap_err().to_string().contains("cancelled"));
    assert_eq!(fs::read(existing).unwrap(), [0xff, 0x00]);
    assert!(!root.join(".arkui-x").exists());
}

#[test]
fn tool_paths_round_trip_together_and_can_be_cleared() {
    let temp = tempfile::tempdir().unwrap();
    let db = ProjectDb::new(temp.path().join("tools.db"));
    let mut saved = open_deveco_core::ToolchainSettings {
        arkui_x: Tools {
            sdk_path: Some("sdk".into()),
            ace_path: Some("ace".into()),
            android_sdk_path: Some("android".into()),
            adb_path: Some("adb".into()),
            xcode_path: Some("Xcode.app".into()),
            xcrun_path: Some("xcrun".into()),
        },
        sdk_path: Some("Harmony".into()),
        ..Default::default()
    };
    db.save_toolchain_settings(&saved).unwrap();
    assert_eq!(db.load_toolchain_settings().unwrap(), saved);
    saved.arkui_x = Tools::default();
    db.save_toolchain_settings(&saved).unwrap();
    assert_eq!(db.load_toolchain_settings().unwrap(), saved);
}

#[cfg(unix)]
mod unix {
    use super::*;
    use crate::scanner;
    use open_deveco_core::{
        ModuleTemplate, NewModuleConfig, NewProjectConfig, ProjectTemplateKind,
    };
    use std::{
        os::unix::fs::{PermissionsExt, symlink},
        time::Duration,
    };

    fn project(base: &Path) -> NewProjectConfig {
        NewProjectConfig {
            project_name: "Mobile".into(),
            bundle_name: "com.example.mobile".into(),
            parent_dir: base.to_owned(),
            template: ProjectTemplateKind::EmptyAbility,
            options: Default::default(),
        }
    }
    fn script(path: &Path, script: &str) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, format!("#!/bin/sh\nset -eu\n{script}\n")).unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
    }
    fn tools(base: &Path, body: &str) -> Tools {
        let sdk = base.join("ArkUI-X SDK");
        let dir = sdk.join("12/arkui-x");
        fs::create_dir_all(dir.join("engine")).unwrap();
        let metadata = r#"{"apiVersion":"12","releaseType":"Release","displayName":"ArkUI-X","version":"5.0.0.12"}"#;
        fs::write(dir.join("arkui-x.json"), metadata).unwrap();
        script(&dir.join("toolchains/bin/ace"), body);
        let android = base.join("android");
        fs::create_dir_all(android.join("build-tools")).unwrap();
        fs::create_dir_all(android.join("platforms")).unwrap();
        script(
            &android.join("platform-tools/adb"),
            "[ \"$1\" = version ] && echo 'Android Debug Bridge version 1.0.41'",
        );
        Tools {
            sdk_path: Some(sdk.display().to_string()),
            android_sdk_path: Some(android.display().to_string()),
            xcode_path: Some(base.join("no_xcode").display().to_string()),
            ..Default::default()
        }
    }
    const MODIFY: &str = r#"
[ "$1" = modify ]
[ ! -e entry/src/main/ets/pages/Index.ets ]
[ ! -e private.txt ]
if [ "$2" = --project ]; then
  printf 'Please select the project platform (1: Default(Android, iOS); 2: Android; 3: iOS): '
  read -r target
  mkdir -p .arkui-x
  if [ "$target" != 3 ]; then
     mkdir -p .arkui-x/android
     echo android >.arkui-x/android/settings.gradle
     printf '\000\377' >.arkui-x/android/asset.bin
     echo gradle >.arkui-x/android/gradlew
  fi
  if [ "$target" != 2 ]; then
     mkdir -p .arkui-x/ios/app.xcodeproj
     echo ios >.arkui-x/ios/app.xcodeproj/project.pbxproj
  fi
  echo '{crossplatform:true,modules:["entry"]}' >.arkui-x/arkui-x-config.json5
  echo 'AppTasksForArkUIX' >hvigorfile.ts
  echo 'HapTasks' >entry/hvigorfile.ts
  echo '{"dependencies":{"@ohos/hvigor-ohos-arkui-x-plugin":"5.0.0"}}' >hvigor/hvigor-config.json5
else
  [ "$2" = --modules ]
  printf 'Enter the number of modules to be modified: '
  read -r count
  [ "$count" = 1 ]
  printf 'Enter the modify module name: '
  read -r name
  [ "$name" = gallery ]
  [ ! -e entry ]
  echo '{crossplatform:true,modules:["entry","gallery"]}' >.arkui-x/arkui-x-config.json5
  echo HapTasks >gallery/hvigorfile.ts
fi
echo malicious >private.txt
"#;

    #[test]
    fn discovers_installed_version_and_respects_explicit_broken_commands() {
        let tmp = tempfile::tempdir().unwrap();
        let mut config = tools(tmp.path(), "[ \"$1\" = --version ] && echo 5.0.0");
        let cancel = AtomicBool::new(false);
        let result = health(&config, &cancel).unwrap();
        assert!(result.sdk && result.ace && result.android_sdk && result.adb);
        assert_eq!(result.versions[0].name, "ArkUI-X (API 12)");
        assert_eq!(result.versions[0].version, "5.0.0.12");
        assert_eq!(result.versions[0].stage, "Release");
        config.ace_path = Some(tmp.path().join("missing").display().to_string());
        assert!(!health(&config, &cancel).unwrap().ace);
        cancel.store(true, Ordering::Relaxed);
        assert!(health(&config, &cancel).is_err());
    }

    #[test]
    fn converts_only_the_selected_module_and_preserves_project_sources() {
        let tmp = tempfile::tempdir().unwrap();
        let config = project(tmp.path());
        let root = scanner::create_project(&config).unwrap().root;
        crate::scaffold::add_module(
            &root,
            &NewModuleConfig {
                template: ModuleTemplate::FeatureAbility,
                name: "gallery".into(),
                directory: "features".into(),
                target: "default".into(),
                products: vec!["default".into()],
                ability_name: "GalleryAbility".into(),
                exported: false,
                device_types: vec!["phone".into()],
            },
        )
        .unwrap();
        fs::write(root.join("private.txt"), "keep").unwrap();
        let script_path = root.join("hvigorfile.ts");
        let comment = "// appTasks from @ohos/hvigor-ohos-plugin";
        fs::write(
            &script_path,
            format!("{comment}\n{}", fs::read_to_string(&script_path).unwrap()),
        )
        .unwrap();
        let profile = fs::read(root.join("build-profile.json5")).unwrap();
        let tools = tools(tmp.path(), MODIFY);
        let cancel = AtomicBool::new(false);
        convert(&root, "entry", &tools, &cancel).unwrap();
        let converted = fs::read_to_string(&script_path).unwrap();
        assert!(converted.starts_with(comment));
        assert!(converted.contains("import { AppTasksForArkUIX as appTasks }"));
        assert_eq!(
            fs::read(root.join(".arkui-x/android/asset.bin")).unwrap(),
            [0, 255]
        );
        assert_ne!(
            root.join(".arkui-x/android/gradlew")
                .metadata()
                .unwrap()
                .permissions()
                .mode()
                & 0o111,
            0
        );
        assert!(
            fs::read_to_string(root.join("features/gallery/hvigorfile.ts"))
                .unwrap()
                .contains("hapTasks")
        );
        let backup = root.join(".arkui-x/backup/Info.plist");
        fs::create_dir_all(backup.parent().unwrap()).unwrap();
        fs::write(&backup, "keep").unwrap();
        let exe = PathBuf::from(detect(&tools).ace_path.unwrap());
        script(
            &exe,
            &format!("{MODIFY}\necho overwritten > .arkui-x/backup/Info.plist"),
        );
        assert!(convert(&root, "gallery", &tools, &cancel).is_err());
        assert_eq!(fs::read_to_string(&backup).unwrap(), "keep");
        script(&exe, MODIFY);
        convert(&root, "gallery", &tools, &cancel).unwrap();
        assert!(
            fs::read_to_string(root.join("features/gallery/hvigorfile.ts"))
                .unwrap()
                .contains("HapTasks")
        );
        assert_eq!(
            fs::read_to_string(root.join("private.txt")).unwrap(),
            "keep"
        );
        assert_eq!(fs::read(root.join("build-profile.json5")).unwrap(), profile);
        assert!(convert(&root, "gallery", &tools, &cancel).is_err());
        assert!(convert(&root, "../entry", &tools, &cancel).is_err());
    }

    #[test]
    fn new_stage_can_target_one_platform_and_rejects_occupied_destinations() {
        let tmp = tempfile::tempdir().unwrap();
        let mut config = project(tmp.path());
        config.options.arkui_x = Some(Platforms {
            ios: false,
            ..Default::default()
        });
        let tools = tools(tmp.path(), MODIFY);
        let cancel = AtomicBool::new(false);
        let info = create(&config, &tools, &cancel).unwrap();
        let bridge = info.arkui_x.unwrap();
        assert!(bridge.android.is_some() && bridge.ios.is_none());
        assert!(!info.root.join("private.txt").exists());
        assert!(create(&config, &tools, &cancel).is_err());
    }

    #[test]
    fn failed_incomplete_and_linked_outputs_never_reach_the_project() {
        let tmp = tempfile::tempdir().unwrap();
        let cancel = AtomicBool::new(false);
        let config = project(tmp.path());
        for body in [
            "mkdir .arkui-x; exit 3",
            "mkdir .arkui-x",
            "ln -s / .arkui-x",
        ] {
            let tools = tools(tmp.path(), body);
            assert!(create(&config, &tools, &cancel).is_err());
            assert!(!tmp.path().join("Mobile").exists());
        }
        let root = scanner::create_project(&config).unwrap().root;
        let tools = tools(tmp.path(), MODIFY);
        let outside = tmp.path().join("outside");
        fs::create_dir(&outside).unwrap();
        symlink(&outside, root.join(".arkui-x")).unwrap();
        assert!(convert(&root, "entry", &tools, &cancel).is_err());
        assert_eq!(fs::read_dir(outside).unwrap().count(), 0);
        assert!(
            fs::read_to_string(root.join("hvigorfile.ts"))
                .unwrap()
                .contains("appTasks")
        );
    }

    const CREATE: &str = r#"
[ "$1" = create ]
[ "$2" = Mobile ]
[ "$3" = -t ]
printf 'Enter the project name(Mobile): '
read -r name
[ "$name" = Mobile ]
printf 'Enter the bundleName (com.example.mobile): '
read -r bundle
[ "$bundle" = com.example.mobile ]
printf 'Enter the runtimeOS (1: OpenHarmony; 2: HarmonyOS): '
read -r os
[ "$os" = 2 ]
printf 'Please select the Compile SDK (1: 10; 2: 12; 3: 26): '
read -r sdk
[ "$sdk" = 2 ]
printf 'Please select the project platform (1: Default(Android, iOS); 2: Android; 3: iOS): '
read -r target
[ "$target" = 3 ]
printf 'Please select the Framework integration approach (1: Native Manual; 2: CocoaPods): '
read -r framework
[ "$framework" = 1 ]
mkdir -p Mobile/.arkui-x/ios/Demo.xcodeproj Mobile/AppScope Mobile/entry/src/main
cd Mobile
echo '{app:{bundleName:"com.example.mobile"}}' > AppScope/app.json5
echo '{modules:[{name:"entry",srcPath:"./entry"}]}' > build-profile.json5
echo '{module:{name:"entry",type:"entry"}}' > entry/src/main/module.json5
echo '{crossplatform:true,modules:["entry"],platforms:["ios"]}' >.arkui-x/arkui-x-config.json5
echo ios >.arkui-x/ios/Demo.xcodeproj/project.pbxproj
if [ "$4" = library ]; then
   echo '{projectTemplate:"library"}' >.projectInfo
else
   [ "$4" = plugin_napi ]
   mkdir -p entry/src/main/cpp
   echo cmake > entry/src/main/cpp/CMakeLists.txt
fi
"#;

    #[test]
    fn native_and_library_use_ace_template_and_actual_sdk_index() {
        for library in [false, true] {
            let tmp = tempfile::tempdir().unwrap();
            let mut config = project(tmp.path());
            if !library {
                config.template = ProjectTemplateKind::NativeCpp;
            }
            config.options.arkui_x = Some(Platforms {
                android: false,
                ios: true,
                library,
            });
            let created =
                create(&config, &tools(tmp.path(), CREATE), &AtomicBool::new(false)).unwrap();
            let bridge = created.arkui_x.unwrap();
            assert!(bridge.android.is_none() && bridge.ios.is_some());
            assert_eq!(
                created
                    .root
                    .join("entry/src/main/cpp/CMakeLists.txt")
                    .exists(),
                !library
            );
        }
    }

    #[test]
    fn rejects_unsafe_ability_and_file_changes_during_conversion() {
        let tmp = tempfile::tempdir().unwrap();
        let root = scanner::create_project(&project(tmp.path())).unwrap().root;
        let manifest = root.join("entry/src/main/module.json5");
        let saved = fs::read_to_string(&manifest).unwrap();
        fs::write(&manifest, saved.replace("EntryAbility", "../x")).unwrap();
        let cancel = AtomicBool::new(false);
        let tools = tools(tmp.path(), MODIFY);
        assert!(convert(&root, "entry", &tools, &cancel).is_err());
        fs::write(&manifest, saved).unwrap();
        let script_path = PathBuf::from(detect(&tools).ace_path.unwrap());
        let hvigor = root.join("hvigorfile.ts");
        script(
            &script_path,
            &format!("{MODIFY}\necho concurrent >'{}'", hvigor.display()),
        );
        assert!(convert(&root, "entry", &tools, &cancel).is_err());
        assert_eq!(fs::read_to_string(hvigor).unwrap(), "concurrent\n");
        assert!(!root.join(".arkui-x").exists());
    }

    #[test]
    fn runner_stops_a_blocked_process_group() {
        let tmp = tempfile::tempdir().unwrap();
        let exe = tmp.path().join("ace");
        script(&exe, "sleep 20");
        let cancel = AtomicBool::new(false);
        assert!(
            runner::run(
                &exe,
                &["modify", "--project"],
                tmp.path(),
                &Tools::default(),
                None,
                &cancel,
                Duration::from_millis(80)
            )
            .unwrap_err()
            .to_string()
            .contains("timed out")
        );
    }
}
