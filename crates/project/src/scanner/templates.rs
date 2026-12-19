use std::fs;
use std::path::{Component, Path};

use open_deveco_core::{CoreError, CoreResult, NewProjectConfig, ProjectInfo, ProjectTemplateKind};

use super::detect::detect_project;

/// 根据模板配置在本地磁盘创建新的 HarmonyOS / OpenHarmony 工程骨架并返回解析后的 `ProjectInfo`。
pub fn create_project(config: &NewProjectConfig) -> CoreResult<ProjectInfo> {
    with_entry(config, None)
}
pub(crate) fn with_entry(
    config: &NewProjectConfig,
    source: Option<&str>,
) -> CoreResult<ProjectInfo> {
    if source.is_some_and(|s| {
        s.trim().is_empty()
            || s.len() > 128 * 1024
            || config.template != ProjectTemplateKind::EmptyAbility
    }) {
        return Err(CoreError::InvalidInput("Invalid custom entry".into()));
    }
    let project_name = config.project_name.trim();
    validate_project_name(project_name, &config.project_name)?;

    let bundle_name = config.bundle_name.trim();
    if !is_valid_bundle_name(bundle_name) {
        return Err(CoreError::InvalidInput(format!(
            "invalid bundle name (expected reverse-domain like 'com.example.app'): '{}'",
            config.bundle_name
        )));
    }

    if config.parent_dir.as_os_str().is_empty() {
        return Err(CoreError::InvalidInput(
            "parent directory cannot be empty".to_owned(),
        ));
    }
    if config.parent_dir.exists() && !config.parent_dir.is_dir() {
        return Err(CoreError::InvalidInput(format!(
            "parent path is not a directory: {}",
            config.parent_dir.display()
        )));
    }

    let target_dir = config.parent_dir.join(project_name);
    if target_dir.exists() {
        if !target_dir.is_dir() {
            return Err(CoreError::InvalidInput(format!(
                "target path already exists and is not a directory: {}",
                target_dir.display()
            )));
        }
        let mut entries = fs::read_dir(&target_dir).map_err(|err| {
            CoreError::ProcessFailed(format!(
                "cannot inspect target directory {}: {err}",
                target_dir.display()
            ))
        })?;
        if entries.next().is_some() {
            return Err(CoreError::InvalidInput(format!(
                "target directory already exists and is not empty: {}",
                target_dir.display()
            )));
        }
    }

    fs::create_dir_all(&target_dir).map_err(|err| {
        CoreError::ProcessFailed(format!(
            "failed to create project directory {}: {err}",
            target_dir.display()
        ))
    })?;

    scaffold_template_files(
        &target_dir,
        project_name,
        bundle_name,
        config.template,
        source,
    )?;
    detect_project(&target_dir)
}

fn validate_project_name(clean: &str, raw: &str) -> CoreResult<()> {
    if clean.is_empty()
        || clean == "."
        || clean.contains("..")
        || clean.contains('/')
        || clean.contains('\\')
        || clean.contains('\0')
        || clean.chars().any(|c| c.is_control() || c == ':')
    {
        return Err(CoreError::InvalidInput(format!(
            "invalid project name: '{raw}'"
        )));
    }
    let comps: Vec<_> = Path::new(clean).components().collect();
    if comps.len() != 1 || !matches!(comps[0], Component::Normal(_)) {
        return Err(CoreError::InvalidInput(format!(
            "invalid project name: '{raw}'"
        )));
    }
    Ok(())
}

fn is_valid_bundle_name(name: &str) -> bool {
    if name.is_empty() || name.len() > 128 {
        return false;
    }
    let segments: Vec<&str> = name.split('.').collect();
    if segments.len() < 2 {
        return false;
    }
    let Some((first, rest)) = segments.split_first() else {
        return false;
    };
    let valid_first = !first.is_empty()
        && first
            .bytes()
            .next()
            .is_some_and(|b| b.is_ascii_alphabetic())
        && first
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-');
    if !valid_first {
        return false;
    }
    rest.iter().all(|seg| {
        !seg.is_empty()
            && seg
                .bytes()
                .next()
                .is_some_and(|b| b.is_ascii_alphanumeric())
            && seg
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
    })
}

fn sanitize_crate_name(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    for ch in name.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
        } else {
            out.push('_');
        }
    }
    let trimmed = out.trim_matches('_').to_owned();
    if trimmed.is_empty() {
        "ohos_native".to_owned()
    } else if trimmed.bytes().next().is_some_and(|b| b.is_ascii_digit()) {
        format!("app_{trimmed}")
    } else {
        trimmed
    }
}

fn write_template_file(root: &Path, rel: &str, content: &str) -> CoreResult<()> {
    let full = root.join(rel);
    if let Some(parent) = full.parent() {
        fs::create_dir_all(parent).map_err(|err| {
            CoreError::ProcessFailed(format!(
                "failed to create directory {}: {err}",
                parent.display()
            ))
        })?;
    }
    fs::write(&full, content).map_err(|err| {
        CoreError::ProcessFailed(format!("failed to write {}: {err}", full.display()))
    })
}

fn json_quoted(raw: &str) -> String {
    serde_json::to_string(raw).unwrap_or_else(|_| "\"app\"".to_owned())
}

fn scaffold_template_files(
    root: &Path,
    project_name: &str,
    bundle_name: &str,
    template: ProjectTemplateKind,
    source: Option<&str>,
) -> CoreResult<()> {
    let project_json = json_quoted(project_name);
    let bundle_json = json_quoted(bundle_name);

    write_template_file(
        root,
        "oh-package.json5",
        &format!(
            "{{\n  \"modelVersion\": \"5.0.0\",\n  \"name\": {project_json},\n  \"version\": \"1.0.0\",\n  \"description\": \"Open-DevEco HarmonyOS project\",\n  \"dependencies\": {{}},\n  \"devDependencies\": {{\n    \"@ohos/hypium\": \"1.0.19\"\n  }}\n}}\n"
        ),
    )?;

    write_template_file(
        root,
        "build-profile.json5",
        "{\n  \"app\": {\n    \"signingConfigs\": [],\n    \"products\": [\n      {\n        \"name\": \"default\",\n        \"compatibleSdkVersion\": \"5.0.0(12)\",\n        \"runtimeOS\": \"HarmonyOS\"\n      }\n    ]\n  },\n  \"modules\": [\n    {\n      \"name\": \"entry\",\n      \"srcPath\": \"./entry\",\n      \"targets\": [\n        {\n          \"name\": \"default\",\n          \"applyToProducts\": [\n            \"default\"\n          ]\n        }\n      ]\n    }\n  ]\n}\n",
    )?;

    let app_json = if template == ProjectTemplateKind::AtomicService {
        format!(
            "{{\n  \"app\": {{\n    \"bundleName\": {bundle_json},\n    \"bundleType\": \"atomicService\",\n    \"vendor\": \"example\",\n    \"versionCode\": 1000000,\n    \"versionName\": \"1.0.0\",\n    \"icon\": \"$media:app_icon\",\n    \"label\": \"$string:app_name\"\n  }}\n}}\n"
        )
    } else {
        format!(
            "{{\n  \"app\": {{\n    \"bundleName\": {bundle_json},\n    \"vendor\": \"example\",\n    \"versionCode\": 1000000,\n    \"versionName\": \"1.0.0\",\n    \"icon\": \"$media:app_icon\",\n    \"label\": \"$string:app_name\"\n  }}\n}}\n"
        )
    };
    write_template_file(root, "AppScope/app.json5", &app_json)?;
    write_template_file(
        root,
        "AppScope/resources/base/media/app_icon.svg",
        include_str!("../../../../assets/app-icon.svg"),
    )?;

    write_template_file(
        root,
        "AppScope/resources/base/element/string.json",
        &format!(
            "{{\n  \"string\": [\n    {{\n      \"name\": \"app_name\",\n      \"value\": {project_json}\n    }}\n  ]\n}}\n"
        ),
    )?;

    let entry_build_profile = if template == ProjectTemplateKind::NativeCpp {
        "{\n  \"apiType\": \"stageMode\",\n  \"buildOption\": {\n    \"externalNativeOptions\": {\n      \"path\": \"./src/main/cpp/CMakeLists.txt\",\n      \"arguments\": \"\",\n      \"cppFlags\": \"\",\n      \"abiFilters\": [\"arm64-v8a\"]\n    }\n  },\n  \"targets\": [\n    {\n      \"name\": \"default\"\n    }\n  ]\n}\n"
    } else {
        "{\n  \"apiType\": \"stageMode\",\n  \"buildOption\": {},\n  \"targets\": [\n    {\n      \"name\": \"default\"\n    }\n  ]\n}\n"
    };
    write_template_file(root, "entry/build-profile.json5", entry_build_profile)?;

    let entry_oh_package = if template == ProjectTemplateKind::NativeCpp {
        "{\n  \"name\": \"entry\",\n  \"version\": \"1.0.0\",\n  \"description\": \"Entry module with Native C++ NAPI\",\n  \"main\": \"\",\n  \"dependencies\": {\n    \"libentry.so\": \"file:./src/main/cpp/types/libentry\"\n  }\n}\n"
    } else {
        "{\n  \"name\": \"entry\",\n  \"version\": \"1.0.0\",\n  \"description\": \"Entry module\",\n  \"main\": \"\",\n  \"dependencies\": {}\n}\n"
    };
    write_template_file(root, "entry/oh-package.json5", entry_oh_package)?;

    write_template_file(
        root,
        "entry/src/main/resources/base/element/string.json",
        "{\n  \"string\": [\n    {\n      \"name\": \"module_desc\",\n      \"value\": \"entry module\"\n    },\n    {\n      \"name\": \"EntryAbility_desc\",\n      \"value\": \"Main ability\"\n    },\n    {\n      \"name\": \"EntryAbility_label\",\n      \"value\": \"Main\"\n    }\n  ]\n}\n",
    )?;

    write_template_file(
        root,
        "entry/src/main/resources/base/element/color.json",
        "{\n  \"color\": [\n    {\n      \"name\": \"start_window_background\",\n      \"value\": \"#FFFFFF\"\n    }\n  ]\n}\n",
    )?;

    write_template_file(
        root,
        "entry/src/main/resources/base/profile/main_pages.json",
        "{\n  \"src\": [\n    \"pages/Index\"\n  ]\n}\n",
    )?;

    write_template_file(
        root,
        "entry/src/main/ets/entryability/EntryAbility.ets",
        "import { AbilityConstant, UIAbility, Want } from '@kit.AbilityKit';\nimport { window } from '@kit.ArkUI';\n\nexport default class EntryAbility extends UIAbility {\n  onCreate(_want: Want, _launchParam: AbilityConstant.LaunchParam): void {}\n\n  onWindowStageCreate(windowStage: window.WindowStage): void {\n    windowStage.loadContent('pages/Index');\n  }\n}\n",
    )?;

    let module_json5 = if template == ProjectTemplateKind::AtomicService {
        "{\n  \"module\": {\n    \"name\": \"entry\",\n    \"type\": \"entry\",\n    \"description\": \"$string:module_desc\",\n    \"mainElement\": \"EntryAbility\",\n    \"deviceTypes\": [\n      \"phone\",\n      \"tablet\"\n    ],\n    \"deliveryWithInstall\": true,\n    \"installationFree\": true,\n    \"pages\": \"$profile:main_pages\",\n    \"abilities\": [\n      {\n        \"name\": \"EntryAbility\",\n        \"srcEntry\": \"./ets/entryability/EntryAbility.ets\",\n        \"description\": \"$string:EntryAbility_desc\",\n        \"label\": \"$string:EntryAbility_label\",\n        \"icon\": \"$media:app_icon\",\n        \"startWindowIcon\": \"$media:app_icon\",\n        \"startWindowBackground\": \"$color:start_window_background\",\n        \"exported\": true\n      }\n    ],\n    \"extensionAbilities\": [\n      {\n        \"name\": \"EntryFormAbility\",\n        \"srcEntry\": \"./ets/entryformability/EntryFormAbility.ets\",\n        \"label\": \"$string:EntryAbility_label\",\n        \"description\": \"$string:EntryAbility_desc\",\n        \"type\": \"form\",\n        \"metadata\": [\n          {\n            \"name\": \"ohos.extension.form\",\n            \"resource\": \"$profile:form_config\"\n          }\n        ]\n      }\n    ]\n  }\n}\n"
    } else {
        "{\n  \"module\": {\n    \"name\": \"entry\",\n    \"type\": \"entry\",\n    \"description\": \"$string:module_desc\",\n    \"mainElement\": \"EntryAbility\",\n    \"deviceTypes\": [\n      \"phone\",\n      \"tablet\"\n    ],\n    \"deliveryWithInstall\": true,\n    \"installationFree\": false,\n    \"pages\": \"$profile:main_pages\",\n    \"abilities\": [\n      {\n        \"name\": \"EntryAbility\",\n        \"srcEntry\": \"./ets/entryability/EntryAbility.ets\",\n        \"description\": \"$string:EntryAbility_desc\",\n        \"label\": \"$string:EntryAbility_label\",\n        \"icon\": \"$media:app_icon\",\n        \"startWindowIcon\": \"$media:app_icon\",\n        \"startWindowBackground\": \"$color:start_window_background\",\n        \"exported\": true\n      }\n    ]\n  }\n}\n"
    };
    write_template_file(root, "entry/src/main/module.json5", module_json5)?;

    match template {
        ProjectTemplateKind::EmptyAbility => {
            write_template_file(
                root,
                "entry/src/main/ets/pages/Index.ets",
                source.unwrap_or("@Entry\n@Component\nstruct Index {\n  @State message: string = 'Hello HarmonyOS';\n\n  build() {\n    Column({ space: 12 }) {\n      Text(this.message)\n        .fontSize(24)\n        .fontWeight(FontWeight.Bold)\n    }\n    .width('100%')\n    .height('100%')\n    .justifyContent(FlexAlign.Center)\n  }\n}\n"),
            )?;
        }
        ProjectTemplateKind::AtomicService => {
            write_template_file(
                root,
                "entry/src/main/resources/base/profile/form_config.json",
                "{\n  \"forms\": [\n    {\n      \"name\": \"widget\",\n      \"description\": \"Atomic service card\",\n      \"src\": \"./ets/widget/pages/WidgetCard.ets\",\n      \"uiSyntax\": \"arkts\",\n      \"window\": {\n        \"designWidth\": 720,\n        \"autoDesignWidth\": true\n      },\n      \"colorMode\": \"auto\",\n      \"isDefault\": true,\n      \"updateEnabled\": false,\n      \"scheduledUpdateTime\": \"10:30\",\n      \"updateDuration\": 1,\n      \"defaultDimension\": \"2*2\",\n      \"supportDimensions\": [\"2*2\"]\n    }\n  ]\n}\n",
            )?;
            write_template_file(
                root,
                "entry/src/main/ets/entryformability/EntryFormAbility.ets",
                "import { formBindingData, FormExtensionAbility, formInfo } from '@kit.FormKit';\nimport { Want } from '@kit.AbilityKit';\n\nexport default class EntryFormAbility extends FormExtensionAbility {\n  onAddForm(_want: Want): formBindingData.FormBindingData {\n    return formBindingData.createFormBindingData({});\n  }\n\n  onUpdateForm(_formId: string): void {}\n\n  onRemoveForm(_formId: string): void {}\n\n  onAcquireFormState(_want: Want): formInfo.FormState {\n    return formInfo.FormState.READY;\n  }\n}\n",
            )?;
            write_template_file(
                root,
                "entry/src/main/ets/widget/pages/WidgetCard.ets",
                "@Entry\n@Component\nstruct WidgetCard {\n  @State title: string = 'Atomic Service Card';\n\n  build() {\n    Column({ space: 8 }) {\n      Text(this.title)\n        .fontSize(16)\n        .fontWeight(FontWeight.Medium)\n    }\n    .width('100%')\n    .height('100%')\n    .justifyContent(FlexAlign.Center)\n  }\n}\n",
            )?;
            write_template_file(
                root,
                "entry/src/main/ets/pages/Index.ets",
                "@Entry\n@Component\nstruct Index {\n  @State message: string = 'Atomic Service Ready';\n\n  build() {\n    Column({ space: 12 }) {\n      Text(this.message)\n        .fontSize(22)\n        .fontWeight(FontWeight.Bold)\n    }\n    .width('100%')\n    .height('100%')\n    .justifyContent(FlexAlign.Center)\n  }\n}\n",
            )?;
        }
        ProjectTemplateKind::NativeCpp => {
            for (path, text) in native_sources("entry") {
                write_template_file(root, &format!("entry/{path}"), &text)?;
            }
            write_template_file(
                root,
                "entry/src/main/ets/pages/Index.ets",
                "import testNapi from 'libentry.so';\n\n@Entry\n@Component\nstruct Index {\n  @State message: string = 'Native C++ NAPI';\n\n  build() {\n    Column({ space: 12 }) {\n      Text(this.message)\n        .fontSize(24)\n        .fontWeight(FontWeight.Bold)\n        .onClick(() => {\n          this.message = `2 + 3 = ${testNapi.add(2, 3)}`;\n        })\n    }\n    .width('100%')\n    .height('100%')\n    .justifyContent(FlexAlign.Center)\n  }\n}\n",
            )?;
        }
        ProjectTemplateKind::RustNative => {
            let crate_name = sanitize_crate_name(project_name);
            write_template_file(
                root,
                "native/Cargo.toml",
                &format!(
                    "[package]\nname = \"{crate_name}_native\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[lib]\ncrate-type = [\"cdylib\"]\n\n[dependencies]\nnapi-ohos = \"1\"\nnapi-derive-ohos = \"1\"\n"
                ),
            )?;
            write_template_file(
                root,
                "native/src/lib.rs",
                "use napi_derive_ohos::napi;\n\n#[napi]\npub fn add(left: i32, right: i32) -> i32 {\n    left + right\n}\n",
            )?;
            write_template_file(
                root,
                "entry/src/main/ets/pages/Index.ets",
                "// Build native/ with `ohpm-rs build` to generate the OpenHarmony .so library\n@Entry\n@Component\nstruct Index {\n  @State message: string = 'Rust OHOS Native';\n\n  build() {\n    Column({ space: 12 }) {\n      Text(this.message)\n        .fontSize(24)\n        .fontWeight(FontWeight.Bold)\n    }\n    .width('100%')\n    .height('100%')\n    .justifyContent(FlexAlign.Center)\n  }\n}\n",
            )?;
        }
        ProjectTemplateKind::CangjieInterop => {
            write_template_file(
                root,
                "entry/src/main/cangjie/cjpm.toml",
                "[package]\n  cjc-version = \"0.53.13\"\n  name = \"ohos_app_cangjie_entry\"\n  version = \"1.0.0\"\n  output-type = \"dynamic\"\n\n[dependencies]\n",
            )?;
            write_template_file(
                root,
                "entry/src/main/cangjie/main.cj",
                "package ohos_app_cangjie_entry\n\nimport ohos.ark_interop.*\n\n@Interop[ArkTS]\npublic func addFromCangjie(a: Int32, b: Int32): Int32 {\n    return a + b\n}\n",
            )?;
            write_template_file(
                root,
                "entry/src/main/ets/pages/Index.ets",
                "@Entry\n@Component\nstruct Index {\n  @State message: string = 'Cangjie @Interop Ready';\n\n  build() {\n    Column({ space: 12 }) {\n      Text(this.message)\n        .fontSize(24)\n        .fontWeight(FontWeight.Bold)\n    }\n    .width('100%')\n    .height('100%')\n    .justifyContent(FlexAlign.Center)\n  }\n}\n",
            )?;
        }
    }

    Ok(())
}

pub(crate) fn native_sources(name: &str) -> Vec<(String, String)> {
    [
        ("src/main/cpp/CMakeLists.txt", "cmake_minimum_required(VERSION 3.16)\nproject(entry)\n\nset(NATIVERENDER_ROOT_PATH ${CMAKE_CURRENT_SOURCE_DIR})\ninclude_directories(${NATIVERENDER_ROOT_PATH})\n\nadd_library(entry SHARED napi_init.cpp)\ntarget_link_libraries(entry PUBLIC libace_napi.z.so)\n"),
        ("src/main/cpp/napi_init.cpp", "#include \"napi/native_api.h\"\n\nstatic napi_value Add(napi_env env, napi_callback_info info) {\n    size_t argc = 2;\n    napi_value args[2] = {nullptr};\n    napi_get_cb_info(env, info, &argc, args, nullptr, nullptr);\n\n    double value0 = 0.0;\n    double value1 = 0.0;\n    napi_get_value_double(env, args[0], &value0);\n    napi_get_value_double(env, args[1], &value1);\n\n    napi_value sum = nullptr;\n    napi_create_double(env, value0 + value1, &sum);\n    return sum;\n}\n\nEXTERN_C_START\nstatic napi_value Init(napi_env env, napi_value exports) {\n    napi_property_descriptor desc[] = {\n        {\"add\", nullptr, Add, nullptr, nullptr, nullptr, napi_default, nullptr}\n    };\n    napi_define_properties(env, exports, sizeof(desc) / sizeof(desc[0]), desc);\n    return exports;\n}\nEXTERN_C_END\n\nstatic napi_module demoModule = {\n    .nm_version = 1,\n    .nm_flags = 0,\n    .nm_filename = nullptr,\n    .nm_register_func = Init,\n    .nm_modname = \"entry\",\n    .nm_priv = ((void*)0),\n    .reserved = {0},\n};\n\nextern \"C\" __attribute__((constructor)) void RegisterEntryModule(void) {\n    napi_module_register(&demoModule);\n}\n"),
        ("src/main/cpp/types/libentry/index.d.ts", "export const add: (a: number, b: number) => number;\n"),
        ("src/main/cpp/types/libentry/oh-package.json5", "{\n  \"name\": \"libentry.so\",\n  \"types\": \"./index.d.ts\",\n  \"version\": \"1.0.0\",\n  \"description\": \"Native C++ NAPI declarations\"\n}\n"),
    ].into_iter().map(|(path,text)| (path.replace("entry", name), text.replace("entry", name))).collect()
}

#[test]
fn custom_template_keeps_the_entry_inside_the_generated_module() {
    let parent = tempfile::tempdir().unwrap();
    let cfg = NewProjectConfig {
        project_name: "Atlas".into(),
        parent_dir: parent.path().to_owned(),
        template: ProjectTemplateKind::EmptyAbility,
        bundle_name: "org.example.atlas".into(),
    };
    let entry = "@Entry\n@Component\nstruct Index { build(){ Text('Atlas') } }";
    let info = with_entry(&cfg, Some(entry)).unwrap();
    assert_eq!(
        fs::read_to_string(info.root.join("entry/src/main/ets/pages/Index.ets")).unwrap(),
        entry
    );
    assert!(with_entry(&cfg, Some("replacement")).is_err());
}
