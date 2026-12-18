//! Built-in HarmonyOS JSON5 configuration schemas.
//! Each schema carries field descriptions and enums so validation, completion
//! and hover share one source of truth.

use serde_json::Value;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SchemaKind {
    App,
    Module,
    BuildProfileRoot,
    BuildProfileModule,
    OhPackage,
    HvigorConfig,
    CodeLinter,
    MainPages,
    FormConfig,
    RouterMap,
    Syscap,
}

impl SchemaKind {
    pub(crate) fn id(self) -> &'static str {
        match self {
            Self::App => "app",
            Self::Module => "module",
            Self::BuildProfileRoot => "build-profile-root",
            Self::BuildProfileModule => "build-profile-module",
            Self::OhPackage => "oh-package",
            Self::HvigorConfig => "hvigor-config",
            Self::CodeLinter => "code-linter",
            Self::MainPages => "main_pages",
            Self::FormConfig => "form_config",
            Self::RouterMap => "router_map",
            Self::Syscap => "syscap",
        }
    }

    pub(crate) fn diagnostic_code(self) -> &'static str {
        match self {
            Self::App => "ohos-app-schema",
            Self::Module => "ohos-module-schema",
            Self::BuildProfileRoot | Self::BuildProfileModule => "ohos-build-profile-schema",
            Self::OhPackage => "ohos-ohpm-schema",
            Self::HvigorConfig => "ohos-hvigor-schema",
            Self::CodeLinter => "ohos-codelinter-schema",
            Self::MainPages => "ohos-main-pages-schema",
            Self::FormConfig => "ohos-form-config-schema",
            Self::RouterMap => "ohos-router-map-schema",
            Self::Syscap => "ohos-syscap-schema",
        }
    }

    /// File names used to look up SDK-provided schema overrides.
    pub(crate) fn override_names(self) -> &'static [&'static str] {
        match self {
            Self::App => &["app.json5.schema.json", "app.schema.json"],
            Self::Module => &["module.json5.schema.json", "module.schema.json"],
            Self::BuildProfileRoot => &[
                "build-profile.json5.schema.json",
                "build-profile.schema.json",
            ],
            Self::BuildProfileModule => &[
                "build-profile.module.schema.json",
                "build-profile-module.schema.json",
                "module-build-profile.schema.json",
            ],
            Self::OhPackage => &["oh-package.json5.schema.json", "oh-package.schema.json"],
            Self::HvigorConfig => &[
                "hvigor-config.json5.schema.json",
                "hvigor-config.schema.json",
            ],
            Self::CodeLinter => &["code-linter.json5.schema.json", "code-linter.schema.json"],
            Self::MainPages => &["main_pages.schema.json", "main_pages.json.schema.json"],
            Self::FormConfig => &["form_config.schema.json", "form_config.json.schema.json"],
            Self::RouterMap => &["router_map.schema.json", "router_map.json.schema.json"],
            Self::Syscap => &["syscap.schema.json", "sysCapSchema.json"],
        }
    }
}

/// Determine which schema applies from the file name and path/context.
pub(crate) fn schema_kind_for_path(path: &std::path::Path, content: &str) -> Option<SchemaKind> {
    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    match file_name.as_str() {
        "app.json5" => Some(SchemaKind::App),
        "module.json5" => Some(SchemaKind::Module),
        "build-profile.json5" => Some(classify_build_profile(path, content)),
        "oh-package.json5" => Some(SchemaKind::OhPackage),
        "hvigor-config.json5" => Some(SchemaKind::HvigorConfig),
        "code-linter.json5" => Some(SchemaKind::CodeLinter),
        "main_pages.json" => Some(SchemaKind::MainPages),
        "form_config.json" => Some(SchemaKind::FormConfig),
        "router_map.json" => Some(SchemaKind::RouterMap),
        "syscap.json" => Some(SchemaKind::Syscap),
        _ => None,
    }
}

fn classify_build_profile(path: &std::path::Path, content: &str) -> SchemaKind {
    if let Ok(value) = json5::from_str::<Value>(content)
        && let Some(obj) = value.as_object()
    {
        if obj.contains_key("app") || obj.contains_key("modules") {
            return SchemaKind::BuildProfileRoot;
        }
        if obj.contains_key("apiType")
            || obj.contains_key("targets")
            || obj.contains_key("buildOption")
        {
            return SchemaKind::BuildProfileModule;
        }
    }
    if content.contains("\"app\"") || content.contains("modules") {
        return SchemaKind::BuildProfileRoot;
    }
    if content.contains("apiType")
        || content.contains("buildOption")
        || content.contains("\"targets\"")
    {
        return SchemaKind::BuildProfileModule;
    }
    let parent = path
        .parent()
        .and_then(|p| p.file_name())
        .and_then(|n| n.to_str())
        .unwrap_or_default();
    if parent != "src" && !parent.is_empty() && path.components().count() > 2 {
        SchemaKind::BuildProfileModule
    } else {
        SchemaKind::BuildProfileRoot
    }
}

pub(crate) fn schema_for_with_sdk(kind: SchemaKind, sdk_root: Option<&std::path::Path>) -> Value {
    if let Some(root) = sdk_root
        && let Some(override_schema) = load_sdk_schema(root, kind)
    {
        return override_schema;
    }
    schema_for(kind)
}

fn load_sdk_schema(root: &std::path::Path, kind: SchemaKind) -> Option<Value> {
    let candidates = [
        root.join("schemas"),
        root.join("schema"),
        root.to_path_buf(),
        root.join("default").join("openharmony").join("schemas"),
        root.join("toolchains").join("schemas"),
        root.join("toolchains").join("schema"),
    ];
    for dir in candidates {
        for name in kind.override_names() {
            let path = dir.join(name);
            if let Ok(raw) = std::fs::read_to_string(&path)
                && let Ok(value) = serde_json::from_str::<Value>(&raw)
                && value.is_object()
            {
                return Some(value);
            }
        }
    }
    None
}

fn schema_for(kind: SchemaKind) -> Value {
    match kind {
        SchemaKind::App => app_schema(),
        SchemaKind::Module => module_schema(),
        SchemaKind::BuildProfileRoot => build_profile_root_schema(),
        SchemaKind::BuildProfileModule => build_profile_module_schema(),
        SchemaKind::OhPackage => oh_package_schema(),
        SchemaKind::HvigorConfig => hvigor_config_schema(),
        SchemaKind::CodeLinter => code_linter_schema(),
        SchemaKind::MainPages => main_pages_schema(),
        SchemaKind::FormConfig => form_config_schema(),
        SchemaKind::RouterMap => router_map_schema(),
        SchemaKind::Syscap => syscap_schema(),
    }
}

fn app_schema() -> Value {
    serde_json::from_str(r#"{
        "$schema": "http://json-schema.org/draft-07/schema#",
        "title": "HarmonyOS app.json5",
        "type": "object",
        "additionalProperties": false,
        "required": ["app"],
        "properties": {
            "app": {
                "type": "object",
                "description": "Global application configuration.",
                "additionalProperties": false,
                "required": ["bundleName", "versionCode", "versionName"],
                "properties": {
                    "bundleName": {"type": "string", "description": "Unique application bundle identifier, e.g. com.example.app.", "pattern": "^[A-Za-z][A-Za-z0-9_]*(\\.[A-Za-z0-9_]+)+$"},
                    "bundleType": {"type": "string", "description": "Application bundle type.", "enum": ["app", "atomicService", "shared"]},
                    "vendor": {"type": "string", "description": "Application vendor name."},
                    "versionCode": {"type": "integer", "minimum": 0, "description": "Integer application version code."},
                    "versionName": {"type": "string", "description": "Semantic display version string."},
                    "icon": {"type": "string", "description": "Resource reference to the application icon ($media:app_icon)."},
                    "label": {"type": "string", "description": "Resource reference to the application label ($string:app_name)."},
                    "description": {"type": "string", "description": "Application description resource."},
                    "minAPIVersion": {"type": ["integer", "string"], "description": "Minimum API version supported by the application."},
                    "targetAPIVersion": {"type": ["integer", "string"], "description": "Target API version of the application."},
                    "apiReleaseType": {"type": "string", "description": "API release type such as Release or Beta."},
                    "debug": {"type": "boolean", "description": "Whether the application is debuggable."},
                    "appEnvironments": {"type": "array", "items": {"type": "object"}, "description": "Custom application environment variables."},
                    "multiAppMode": {"type": "object", "description": "Multi-instance application mode configuration."},
                    "configuration": {"type": "string", "description": "Application configuration profile resource."},
                    "windowSize": {"type": "object", "description": "Default window size configuration."},
                    "startWindow": {"type": "string", "description": "Start window configuration resource."},
                    "storeMode": {"type": "string", "description": "Application storage mode."},
                    "accessTokenId": {"type": "integer", "description": "Reserved access token identifier."}
                }
            }
        }
    }"#).expect("valid built-in schema")
}

fn module_schema() -> Value {
    serde_json::from_str(r#"{
        "$schema": "http://json-schema.org/draft-07/schema#",
        "title": "HarmonyOS module.json5",
        "type": "object",
        "additionalProperties": false,
        "required": ["module"],
        "properties": {
            "module": {
                "type": "object",
                "description": "Module configuration.",
                "additionalProperties": false,
                "required": ["name", "type"],
                "properties": {
                    "name": {"type": "string", "description": "Module identifier name."},
                    "type": {
                        "type": "string",
                        "description": "Module type: entry, feature, har, hsp or shared.",
                        "enum": ["entry", "feature", "har", "hsp", "shared"]
                    },
                    "description": {"type": "string", "description": "Module description resource ($string:...)."},
                    "mainElement": {"type": "string", "description": "Default entry ability name."},
                    "deviceTypes": {
                        "type": "array",
                        "description": "Supported device types.",
                        "items": {
                            "type": "string",
                            "enum": ["phone", "tablet", "2in1", "wearable", "car", "tv", "smartVision", "router", "liteWearable"]
                        }
                    },
                    "deliveryWithInstall": {"type": "boolean", "description": "Whether the module is installed with the application."},
                    "installationFree": {"type": "boolean", "description": "Whether the module supports installation-free atomic service delivery."},
                    "pages": {"type": "string", "description": "Page profile resource ($profile:main_pages)."},
                    "abilities": {
                        "type": "array",
                        "description": "List of UIAbility entries.",
                        "items": {
                            "type": "object",
                            "additionalProperties": false,
                            "required": ["name", "srcEntry"],
                            "properties": {
                                "name": {"type": "string", "description": "Ability name."},
                                "srcEntry": {"type": "string", "description": "Relative path to the ability entry source file."},
                                "description": {"type": "string", "description": "Ability description resource."},
                                "label": {"type": "string", "description": "Ability label resource."},
                                "icon": {"type": "string", "description": "Ability icon resource."},
                                "exported": {"type": "boolean", "description": "Whether other applications can start this ability."},
                                "launchType": {"type": "string", "description": "Ability launch mode.", "enum": ["singleton", "multiton", "specified"]},
                                "skills": {"type": "array", "items": {"type": "object"}, "description": "Intent filters supported by the ability."},
                                "metadata": {"type": "array", "items": {"type": "object"}, "description": "Metadata entries."},
                                "startWindowIcon": {"type": "string", "description": "Start window icon resource."},
                                "startWindowBackground": {"type": "string", "description": "Start window background resource."},
                                "orientation": {"type": "string", "description": "Default orientation.", "enum": ["unspecified", "landscape", "portrait", "follow_recent", "landscape_inverted", "portrait_inverted", "auto_rotation", "auto_rotation_landscape", "auto_rotation_portrait", "auto_rotation_restricted", "auto_rotation_landscape_restricted", "auto_rotation_portrait_restricted", "locked", "auto_rotation_unspecified", "follow_desktop"]},
                                "supportWindowMode": {"type": "array", "items": {"type": "string", "enum": ["fullscreen", "split", "floating"]}, "description": "Supported window modes."},
                                "visible": {"type": "boolean", "description": "Whether the ability can be started by other applications."}
                            }
                        }
                    },
                    "extensionAbilities": {
                        "type": "array",
                        "description": "List of ExtensionAbility entries.",
                        "items": {
                            "type": "object",
                            "additionalProperties": true,
                            "required": ["name", "srcEntry", "type"],
                            "properties": {
                                "name": {"type": "string", "description": "Extension ability name."},
                                "srcEntry": {"type": "string", "description": "Relative path to the extension entry source file."},
                                "type": {"type": "string", "description": "Extension ability type, e.g. form, service, dataShare.", "enum": ["form", "workScheduler", "inputMethod", "service", "accessibility", "dataShare", "fileShare", "staticSubscriber", "wallpaper", "backup", "window", "thumbnail", "preview", "push", "driver", "ads", "autoFill"]},
                                "description": {"type": "string", "description": "Extension description resource."},
                                "label": {"type": "string", "description": "Extension label resource."},
                                "icon": {"type": "string", "description": "Extension icon resource."},
                                "exported": {"type": "boolean", "description": "Whether the extension can be started by other applications."},
                                "metadata": {"type": "array", "items": {"type": "object"}, "description": "Metadata entries."}
                            }
                        }
                    },
                    "requestPermissions": {
                        "type": "array",
                        "description": "System permissions requested by the module.",
                        "items": {
                            "type": "object",
                            "additionalProperties": true,
                            "required": ["name"],
                            "properties": {
                                "name": {
                                    "type": "string",
                                    "description": "System permission name.",
                                    "pattern": "^ohos\\.permission\\.[A-Z0-9_]+$"
                                },
                                "reason": {"type": "string", "description": "Reason message resource ($string:...)."},
                                "usedScene": {"type": "object", "description": "Abilities and modes that use the permission."}
                            }
                        }
                    },
                    "metadata": {"type": "array", "items": {"type": "object"}, "description": "Module metadata entries."},
                    "dependencies": {"type": "array", "items": {"type": "object"}, "description": "Module dependencies."},
                    "targetModule": {"type": "string", "description": "Target module name for this module."},
                    "routerMap": {"type": "string", "description": "Router map resource ($profile:router_map)."},
                    "appEnvironments": {"type": "array", "items": {"type": "object"}, "description": "Module environment variables."},
                    "shared": {"type": "boolean", "description": "Reserved shared module flag."},
                    "isolationMode": {"type": "string", "description": "Module isolation mode.", "enum": ["nonisolated", "isolated"]},
                    "virtualMachine": {"type": "string", "description": "Runtime virtual machine.", "enum": ["ark", "js"]},
                    "fileContextMenu": {"type": "string", "description": "File context menu resource."},
                    "compressedSizeLimit": {"type": "integer", "minimum": 0, "description": "Maximum compressed module size."}
                }
            }
        }
    }"#).expect("valid built-in schema")
}

pub(crate) fn common_permissions() -> &'static [&'static str] {
    &[
        "ohos.permission.INTERNET",
        "ohos.permission.GET_NETWORK_INFO",
        "ohos.permission.CAMERA",
        "ohos.permission.MICROPHONE",
        "ohos.permission.LOCATION",
        "ohos.permission.APPROXIMATELY_LOCATION",
        "ohos.permission.LOCATION_IN_BACKGROUND",
        "ohos.permission.READ_MEDIA",
        "ohos.permission.WRITE_MEDIA",
        "ohos.permission.READ_IMAGEVIDEO",
        "ohos.permission.WRITE_IMAGEVIDEO",
        "ohos.permission.READ_AUDIO",
        "ohos.permission.READ_CALENDAR",
        "ohos.permission.WRITE_CALENDAR",
        "ohos.permission.READ_CONTACTS",
        "ohos.permission.WRITE_CONTACTS",
        "ohos.permission.DISTRIBUTED_DATASYNC",
        "ohos.permission.NOTIFICATION_CONTROLLER",
        "ohos.permission.KEEP_BACKGROUND_RUNNING",
        "ohos.permission.VIBRATE",
        "ohos.permission.USE_BLUETOOTH",
        "ohos.permission.DISCOVER_BLUETOOTH",
        "ohos.permission.ACCESS_WIFI_STATE",
        "ohos.permission.SET_WIFI_INFO",
        "ohos.permission.GET_WIFI_INFO",
        "ohos.permission.READ_PASTEBOARD",
        "ohos.permission.WRITE_PASTEBOARD",
        "ohos.permission.READ_SMS",
        "ohos.permission.SEND_MESSAGES",
        "ohos.permission.GET_BUNDLE_INFO_PRIVILEGED",
        "ohos.permission.MANAGE_DISPOSED_APP_STATUS",
        "ohos.permission.SYSTEM_FLOAT_WINDOW",
        "ohos.permission.BLUETOOTH_ADVERTISE",
        "ohos.permission.BLUETOOTH_CONNECT",
        "ohos.permission.BLUETOOTH_SCAN",
        "ohos.permission.ACCESS_FINE_LOCATION",
        "ohos.permission.ACCESS_COARSE_LOCATION",
        "ohos.permission.ACTIVITY_MOTION",
        "ohos.permission.READ_HEALTH_DATA",
        "ohos.permission.HEALTH_DATA",
    ]
}

fn build_profile_root_schema() -> Value {
    serde_json::from_str(r#"{
        "$schema": "http://json-schema.org/draft-07/schema#",
        "title": "HarmonyOS build-profile.json5 (project)",
        "type": "object",
        "additionalProperties": false,
        "properties": {
            "app": {
                "type": "object",
                "description": "Project-level signing and product configuration.",
                "additionalProperties": false,
                "properties": {
                    "signingConfigs": {
                        "type": "array",
                        "description": "Signing configurations for products.",
                        "items": {
                            "type": "object",
                            "additionalProperties": true,
                            "required": ["name"],
                            "properties": {
                                "name": {"type": "string", "description": "Signing configuration name."},
                                "type": {"type": "string", "description": "Signing type.", "enum": ["HarmonyOS", "OpenHarmony"]},
                                "material": {
                                    "type": "object",
                                    "additionalProperties": true,
                                    "description": "Signing material paths and passwords.",
                                    "properties": {
                                        "certpath": {"type": "string", "description": "Certificate file path."},
                                        "storePassword": {"type": "string", "description": "Encrypted keystore password."},
                                        "keyAlias": {"type": "string", "description": "Keystore key alias."},
                                        "keyPassword": {"type": "string", "description": "Encrypted key password."},
                                        "profile": {"type": "string", "description": "Provisioning profile path."},
                                        "signAlg": {"type": "string", "description": "Signature algorithm.", "enum": ["SHA256withECDSA", "SHA384withECDSA", "SHA256withRSA", "SHA384withRSA", "SHA512withRSA"]},
                                        "storeFile": {"type": "string", "description": "Keystore file path."}
                                    }
                                }
                            }
                        }
                    },
                    "products": {
                        "type": "array",
                        "description": "Build product variants.",
                        "items": {
                            "type": "object",
                            "additionalProperties": true,
                            "required": ["name"],
                            "properties": {
                                "name": {"type": "string", "description": "Product name."},
                                "signingConfig": {"type": "string", "description": "Signing configuration name."},
                                "compatibleSdkVersion": {"type": ["string", "integer"], "description": "Minimum compatible SDK version, e.g. 5.0.0(12)."},
                                "runtimeOS": {"type": "string", "description": "Runtime operating system.", "enum": ["HarmonyOS", "OpenHarmony"]},
                                "compileSdkVersion": {"type": ["string", "integer"], "description": "Compile SDK version, e.g. 5.0.0(12)."},
                                "targetSdkVersion": {"type": ["string", "integer"], "description": "Target SDK version."},
                                "bundleName": {"type": "string", "description": "Overrides the application bundle name."},
                                "bundleType": {"type": "string", "description": "Application bundle type.", "enum": ["app", "atomicService", "shared"]},
                                "buildOption": {"type": "object", "description": "Per-product build options."},
                                "output": {"type": "object", "description": "Output configuration."},
                                "arkOptions": {"type": "object", "description": "Ark compiler options."}
                            }
                        }
                    },
                    "buildModeSet": {"type": "array", "description": "Available build modes.", "items": {"type": "object"}},
                    "environment": {"type": "object", "description": "Environment variable configuration."}
                }
            },
            "modules": {
                "type": "array",
                "description": "Registered Hvigor modules.",
                "items": {
                    "type": "object",
                    "additionalProperties": true,
                    "required": ["name", "srcPath"],
                    "properties": {
                        "name": {"type": "string", "description": "Module name."},
                        "srcPath": {"type": "string", "description": "Relative path to the module directory."},
                        "targets": {
                            "type": "array",
                            "description": "Module targets.",
                            "items": {
                                "type": "object",
                                "additionalProperties": true,
                                "properties": {
                                    "name": {"type": "string", "description": "Target name."},
                                    "applyToProducts": {"type": "array", "items": {"type": "string"}, "description": "Products that include this target."}
                                }
                            }
                        }
                    }
                }
            }
        }
    }"#).expect("valid built-in schema")
}

fn build_profile_module_schema() -> Value {
    serde_json::from_str(r#"{
        "$schema": "http://json-schema.org/draft-07/schema#",
        "title": "HarmonyOS build-profile.json5 (module)",
        "type": "object",
        "additionalProperties": false,
        "properties": {
            "apiType": {"type": "string", "description": "Application model type.", "enum": ["stageMode", "FA"]},
            "buildOption": {
                "type": "object",
                "description": "Module compiler and native build options.",
                "additionalProperties": true,
                "properties": {
                    "arkOptions": {"type": "object", "description": "Ark compiler options."},
                    "externalNativeOptions": {
                        "type": "object",
                        "additionalProperties": true,
                        "description": "Native C++ build configuration.",
                        "properties": {
                            "path": {"type": "string", "description": "CMakeLists.txt path."},
                            "arguments": {"type": "string", "description": "Extra CMake arguments."},
                            "cppFlags": {"type": "string", "description": "Extra C++ compiler flags."},
                            "abiFilters": {"type": "array", "items": {"type": "string", "enum": ["arm64-v8a", "armeabi-v7a", "x86_64"]}, "description": "Target ABIs."},
                            "nativeLib": {"type": "object", "description": "Native library packaging config."}
                        }
                    },
                    "strictMode": {"type": "object", "description": "Strict mode options."},
                    "sourceOption": {"type": "object", "description": "Source set options."},
                    "resOptions": {"type": "object", "description": "Resource compilation options."}
                }
            },
            "targets": {
                "type": "array",
                "description": "Module build targets.",
                "items": {
                    "type": "object",
                    "additionalProperties": true,
                    "required": ["name"],
                    "properties": {
                        "name": {"type": "string", "description": "Target name."},
                        "runtimeOS": {"type": "string", "description": "Runtime operating system.", "enum": ["HarmonyOS", "OpenHarmony"]},
                        "config": {"type": "object", "description": "Target configuration."}
                    }
                }
            }
        }
    }"#).expect("valid built-in schema")
}

fn oh_package_schema() -> Value {
    serde_json::from_str(r#"{
        "$schema": "http://json-schema.org/draft-07/schema#",
        "title": "HarmonyOS oh-package.json5",
        "type": "object",
        "additionalProperties": true,
        "properties": {
            "modelVersion": {"type": "string", "description": "OHPM model version, e.g. 5.0.0."},
            "name": {"type": "string", "description": "Package name."},
            "version": {"type": "string", "description": "Package semantic version."},
            "description": {"type": "string", "description": "Package summary."},
            "main": {"type": "string", "description": "Entry module relative path."},
            "types": {"type": "string", "description": "Type declaration path."},
            "author": {"type": ["string", "object"], "description": "Package author."},
            "license": {"type": "string", "description": "Package license identifier."},
            "homepage": {"type": "string", "description": "Package homepage URL."},
            "repository": {"type": "string", "description": "Source repository URL."},
            "keywords": {"type": "array", "items": {"type": "string"}, "description": "Package keywords."},
            "dependencies": {"type": "object", "additionalProperties": {"type": "string"}, "description": "Runtime HAR/HSP dependencies."},
            "devDependencies": {"type": "object", "additionalProperties": {"type": "string"}, "description": "Development-only dependencies."},
            "dynamicDependencies": {"type": "object", "additionalProperties": {"type": "string"}, "description": "Dynamic dependencies."},
            "overrides": {"type": "object", "additionalProperties": {"type": "string"}, "description": "Dependency version overrides."},
            "scripts": {"type": "object", "additionalProperties": {"type": "string"}, "description": "Script shortcuts."},
            "exports": {"type": ["string", "object"], "description": "Exported entry points."},
            "targets": {"type": "object", "description": "OHPM target configuration."}
        }
    }"#).expect("valid built-in schema")
}

fn hvigor_config_schema() -> Value {
    serde_json::from_str(r#"{
        "$schema": "http://json-schema.org/draft-07/schema#",
        "title": "HarmonyOS hvigor-config.json5",
        "type": "object",
        "additionalProperties": true,
        "properties": {
            "modelVersion": {"type": "string", "description": "Hvigor model version, e.g. 5.0.0."},
            "dependencies": {"type": "object", "additionalProperties": {"type": "string"}, "description": "Hvigor plugin dependencies."},
            "execution": {"type": "object", "description": "Execution options such as daemon and analyze."},
            "logging": {"type": "object", "description": "Logging levels and paths."},
            "debugging": {"type": "object", "description": "Debugging options."},
            "properties": {"type": "object", "description": "Custom Hvigor properties."}
        }
    }"#).expect("valid built-in schema")
}

fn code_linter_schema() -> Value {
    serde_json::from_str(r#"{
        "$schema": "http://json-schema.org/draft-07/schema#",
        "title": "HarmonyOS code-linter.json5",
        "type": "object",
        "additionalProperties": true,
        "properties": {
            "files": {"type": "array", "items": {"type": "string"}, "description": "File glob patterns to lint."},
            "ignore": {"type": "array", "items": {"type": "string"}, "description": "File glob patterns to ignore."},
            "ruleSet": {"type": "array", "items": {"type": "string", "enum": ["plugin:@typescript-eslint/recommended", "plugin:@performance/recommended", "plugin:@security/recommended", "plugin:@typescript-eslint/all", "plugin:@performance/all", "plugin:@security/all"]}, "description": "Preset rule sets."},
            "rules": {"type": "object", "additionalProperties": {"type": ["string", "array"]}, "description": "Per-rule severity overrides."}
        }
    }"#).expect("valid built-in schema")
}

fn main_pages_schema() -> Value {
    serde_json::from_str(r#"{
        "$schema": "http://json-schema.org/draft-07/schema#",
        "title": "HarmonyOS main_pages.json",
        "type": "object",
        "additionalProperties": false,
        "required": ["src"],
        "properties": {
            "src": {
                "type": "array",
                "description": "Page paths relative to the module ets directory.",
                "minItems": 1,
                "items": {"type": "string", "pattern": "^[A-Za-z0-9_./-]+$", "description": "Page path without file extension, e.g. pages/Index."}
            }
        }
    }"#).expect("valid built-in schema")
}

fn form_config_schema() -> Value {
    serde_json::from_str(r#"{
        "$schema": "http://json-schema.org/draft-07/schema#",
        "title": "HarmonyOS form_config.json",
        "type": "object",
        "additionalProperties": false,
        "required": ["forms"],
        "properties": {
            "forms": {
                "type": "array",
                "description": "Atomic service card definitions.",
                "minItems": 1,
                "items": {
                    "type": "object",
                    "additionalProperties": false,
                    "required": ["name", "src"],
                    "properties": {
                        "name": {"type": "string", "description": "Form name."},
                        "description": {"type": "string", "description": "Form description."},
                        "src": {"type": "string", "description": "Relative path to the form ArkTS source file."},
                        "uiSyntax": {"type": "string", "description": "Form UI syntax.", "enum": ["arkts", "hml", "js"]},
                        "window": {
                            "type": "object",
                            "additionalProperties": false,
                            "description": "Form window design settings.",
                            "properties": {
                                "designWidth": {"type": "integer", "minimum": 1, "description": "Design width in vp."},
                                "autoDesignWidth": {"type": "boolean", "description": "Whether design width scales automatically."}
                            }
                        },
                        "colorMode": {"type": "string", "description": "Form color mode.", "enum": ["auto", "dark", "light"]},
                        "isDefault": {"type": "boolean", "description": "Whether this is the default form."},
                        "updateEnabled": {"type": "boolean", "description": "Whether periodic updates are enabled."},
                        "scheduledUpdateTime": {"type": "string", "description": "Scheduled update time in HH:MM.", "pattern": "^([01][0-9]|2[0-3]):[0-5][0-9]$"},
                        "updateDuration": {"type": "integer", "minimum": 0, "description": "Update interval in 30-minute units."},
                        "defaultDimension": {"type": "string", "description": "Default card size, e.g. 2*2."},
                        "supportDimensions": {"type": "array", "items": {"type": "string"}, "description": "Supported card sizes."},
                        "metadata": {"type": "array", "items": {"type": "object"}, "description": "Form metadata."},
                        "formConfigAbility": {"type": "string", "description": "Ability used to configure the form."},
                        "formVisibleNotify": {"type": "boolean", "description": "Whether to notify form visibility changes."}
                    }
                }
            }
        }
    }"#).expect("valid built-in schema")
}

fn router_map_schema() -> Value {
    serde_json::from_str(r#"{
        "$schema": "http://json-schema.org/draft-07/schema#",
        "title": "HarmonyOS router_map.json",
        "type": "object",
        "additionalProperties": false,
        "required": ["routerMap"],
        "properties": {
            "routerMap": {
                "type": "array",
                "description": "Named page routes.",
                "items": {
                    "type": "object",
                    "additionalProperties": true,
                    "required": ["name", "pageSourceFile", "buildFunction"],
                    "properties": {
                        "name": {"type": "string", "description": "Route name."},
                        "pageSourceFile": {"type": "string", "description": "Relative path to the page source file."},
                        "buildFunction": {"type": "string", "description": "Builder function exported by the page."},
                        "data": {"type": "object", "description": "Extra route metadata."}
                    }
                }
            }
        }
    }"#).expect("valid built-in schema")
}

fn syscap_schema() -> Value {
    serde_json::from_str(r#"{
        "$schema": "http://json-schema.org/draft-07/schema#",
        "title": "HarmonyOS syscap.json",
        "type": "object",
        "additionalProperties": false,
        "required": ["devices"],
        "properties": {
            "devices": {
                "type": "object",
                "description": "Target device system capabilities.",
                "additionalProperties": true,
                "properties": {
                    "general": {
                        "type": "array",
                        "description": "Predefined device types.",
                        "items": {"type": "string", "enum": ["default", "tv", "tablet", "wearable", "liteWearable", "car", "smartVision", "router"]}
                    },
                    "custom": {"type": "object", "description": "Custom device capabilities."}
                }
            },
            "development": {
                "type": "object",
                "additionalProperties": true,
                "description": "Extra system capabilities for development.",
                "properties": {
                    "addedSysCaps": {"type": "array", "items": {"type": "string", "pattern": "^SystemCapability(?:\\.[A-Za-z0-9]+)+$"}, "description": "Additional SystemCapability names."}
                }
            },
            "production": {
                "type": "object",
                "additionalProperties": true,
                "description": "System capabilities used for production signing.",
                "properties": {
                    "addedSysCaps": {"type": "array", "items": {"type": "string", "pattern": "^SystemCapability(?:\\.[A-Za-z0-9]+)+$"}, "description": "Additional SystemCapability names."},
                    "removedSysCaps": {"type": "array", "items": {"type": "string", "pattern": "^SystemCapability(?:\\.[A-Za-z0-9]+)+$"}, "description": "Removed SystemCapability names."}
                }
            }
        }
    }"#).expect("valid built-in schema")
}
