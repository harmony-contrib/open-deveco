//! Built-in HarmonyOS JSON5 configuration schemas.
//! Each schema carries field descriptions and enums so validation, completion
//! and hover share one source of truth.

use serde_json::Value;
use std::sync::OnceLock;

use super::permissions;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SchemaKind {
    App,
    Module,
    BuildProfileRoot,
    BuildProfileModule,
    OhPackage,
    OhPackageLock,
    MockConfig,
    HvigorConfig,
    CodeLinter,
    MainPages,
    FormConfig,
    RouterMap,
    Syscap,
    Profile(&'static str),
    LayeredIcon,
    ElementString,
    ElementColor,
    ElementFloat,
    ElementPlural,
}

impl SchemaKind {
    pub(crate) fn id(self) -> &'static str {
        match self {
            Self::App => "app",
            Self::Module => "module",
            Self::BuildProfileRoot => "build-profile-root",
            Self::BuildProfileModule => "build-profile-module",
            Self::OhPackage => "oh-package",
            Self::OhPackageLock => "oh-package-lock",
            Self::MockConfig => "mock-config",
            Self::HvigorConfig => "hvigor-config",
            Self::CodeLinter => "code-linter",
            Self::MainPages => "main_pages",
            Self::FormConfig => "form_config",
            Self::RouterMap => "router_map",
            Self::Syscap => "syscap",
            Self::Profile(id) => id,
            Self::LayeredIcon => "layered-icon",
            Self::ElementString => "element-string",
            Self::ElementColor => "element-color",
            Self::ElementFloat => "element-float",
            Self::ElementPlural => "element-plural",
        }
    }

    pub(crate) fn diagnostic_code(self) -> &'static str {
        match self {
            Self::App => "ohos-app-schema",
            Self::Module => "ohos-module-schema",
            Self::BuildProfileRoot | Self::BuildProfileModule => "ohos-build-profile-schema",
            Self::OhPackage => "ohos-ohpm-schema",
            Self::OhPackageLock => "ohos-ohpm-lock-schema",
            Self::MockConfig => "ohos-mock-schema",
            Self::HvigorConfig => "ohos-hvigor-schema",
            Self::CodeLinter => "ohos-codelinter-schema",
            Self::MainPages => "ohos-main-pages-schema",
            Self::FormConfig => "ohos-form-config-schema",
            Self::RouterMap => "ohos-router-map-schema",
            Self::Syscap => "ohos-syscap-schema",
            Self::Profile(_) | Self::LayeredIcon => "ohos-profile-schema",
            Self::ElementString => "ohos-element-string-schema",
            Self::ElementColor => "ohos-element-color-schema",
            Self::ElementFloat => "ohos-element-float-schema",
            Self::ElementPlural => "ohos-element-plural-schema",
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
            Self::OhPackageLock => &[
                "oh-package-lock.json5.schema.json",
                "oh-package-lock.schema.json",
            ],
            Self::MockConfig => &["mock-config.json5.schema.json", "mock-config.schema.json"],
            Self::HvigorConfig => &[
                "hvigor-config.json5.schema.json",
                "hvigor-config.schema.json",
            ],
            Self::CodeLinter => &["code-linter.json5.schema.json", "code-linter.schema.json"],
            Self::MainPages => &["main_pages.schema.json", "main_pages.json.schema.json"],
            Self::FormConfig => &["form_config.schema.json", "form_config.json.schema.json"],
            Self::RouterMap => &["router_map.schema.json", "router_map.json.schema.json"],
            Self::Syscap => &["syscap.schema.json", "sysCapSchema.json"],
            Self::Profile(_) => &[],
            Self::LayeredIcon => &["layered_icon_schema.json"],
            Self::ElementString => &["string.json.schema.json", "element-string.schema.json"],
            Self::ElementColor => &["color.json.schema.json", "element-color.schema.json"],
            Self::ElementFloat => &["float.json.schema.json", "element-float.schema.json"],
            Self::ElementPlural => &["plural.json.schema.json", "element-plural.schema.json"],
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
    if path.parent().is_some_and(|p| p.ends_with("profile"))
        && let Some(kind) = super::profiles::binding(path)
    {
        return Some(kind);
    }
    match file_name.as_str() {
        "app.json5" => Some(SchemaKind::App),
        "module.json5" => Some(SchemaKind::Module),
        "build-profile.json5" => Some(classify_build_profile(path, content)),
        "oh-package.json5" => Some(SchemaKind::OhPackage),
        "oh-package-lock.json5" => Some(SchemaKind::OhPackageLock),
        "mock-config.json5" => Some(SchemaKind::MockConfig),
        "hvigor-config.json5" => Some(SchemaKind::HvigorConfig),
        "code-linter.json5" => Some(SchemaKind::CodeLinter),
        "main_pages.json" => Some(SchemaKind::MainPages),
        "form_config.json" => Some(SchemaKind::FormConfig),
        "router_map.json" => Some(SchemaKind::RouterMap),
        "syscap.json" => Some(SchemaKind::Syscap),
        "config.json"
            if path.parent().is_some_and(|p| p.ends_with("main"))
                || content.contains("deviceConfig")
                || content.contains("module") =>
        {
            let lite = json5::from_str::<Value>(content).ok().is_some_and(|v| {
                v.pointer("/module/deviceType")
                    .and_then(Value::as_array)
                    .is_some_and(|a| {
                        a.iter()
                            .any(|v| matches!(v.as_str(), Some("liteWearable" | "smartVision")))
                    })
            });
            Some(SchemaKind::Profile(if lite {
                "configcheck/configSchema_lite"
            } else {
                "configcheck/configSchema_rich"
            }))
        }
        "layered_image.json" | "layered_icon.json" => Some(SchemaKind::LayeredIcon),
        _ => {
            element_kind_for_path(path, &file_name).or_else(|| super::profiles::by_name(&file_name))
        }
    }
}

fn element_kind_for_path(path: &std::path::Path, file_name: &str) -> Option<SchemaKind> {
    let parent_is_element = path
        .parent()
        .and_then(|p| p.file_name())
        .and_then(|n| n.to_str())
        .is_some_and(|n| n.eq_ignore_ascii_case("element"));
    if !parent_is_element {
        return None;
    }
    match file_name {
        "string.json" => Some(SchemaKind::ElementString),
        "color.json" => Some(SchemaKind::ElementColor),
        "float.json" => Some(SchemaKind::ElementFloat),
        "plural.json" => Some(SchemaKind::ElementPlural),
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

pub(super) fn schema_for_with_sdk(
    kind: SchemaKind,
    path: &std::path::Path,
    sdk_root: Option<&std::path::Path>,
) -> std::sync::Arc<super::sdk::Schema> {
    if let Some(root) = sdk_root
        && let Some(schema) = super::sdk::load_sdk_schema(root, path, kind)
    {
        return schema;
    }
    static BUILTIN: OnceLock<
        std::sync::Mutex<
            std::collections::HashMap<&'static str, std::sync::Arc<super::sdk::Schema>>,
        >,
    > = OnceLock::new();
    let mut cache = BUILTIN
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    cache
        .entry(kind.id())
        .or_insert_with(|| {
            std::sync::Arc::new(
                super::sdk::Schema::compile(schema_for(kind).clone())
                    .expect("valid internal schema"),
            )
        })
        .clone()
}

fn schema_for(kind: SchemaKind) -> &'static Value {
    match kind {
        SchemaKind::App => app_schema(),
        SchemaKind::Module => module_schema(),
        SchemaKind::BuildProfileRoot => build_profile_root_schema(),
        SchemaKind::BuildProfileModule => build_profile_module_schema(),
        SchemaKind::OhPackage => oh_package_schema(),
        SchemaKind::OhPackageLock => lock_schema(),
        SchemaKind::MockConfig => mock_schema(),
        SchemaKind::HvigorConfig => hvigor_config_schema(),
        SchemaKind::CodeLinter => code_linter_schema(),
        SchemaKind::MainPages => main_pages_schema(),
        SchemaKind::FormConfig => form_config_schema(),
        SchemaKind::RouterMap => router_map_schema(),
        SchemaKind::Syscap => syscap_schema(),
        SchemaKind::Profile(_) => {
            static EMPTY: OnceLock<Value> = OnceLock::new();
            EMPTY.get_or_init(|| serde_json::json!({"type":"object"}))
        }
        SchemaKind::LayeredIcon => {
            static ICON: OnceLock<Value> = OnceLock::new();
            ICON.get_or_init(||serde_json::json!({
            "type":"object","required":["layered-image"],"properties":{"layered-image":{
                "type":"object","required":["background","foreground"],"properties":{
                    "background":{"type":"string"},"foreground":{"type":"string"},"mask":{"type":"string"}
                }
            }}}))
        }

        SchemaKind::ElementString => element_string_schema(),
        SchemaKind::ElementColor => element_color_schema(),
        SchemaKind::ElementFloat => element_float_schema(),
        SchemaKind::ElementPlural => element_plural_schema(),
    }
}

fn app_schema() -> &'static Value {
    static VALUE: OnceLock<Value> = OnceLock::new();
    VALUE.get_or_init(|| serde_json::from_str::<Value>(r#"{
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
    }"#).expect("valid built-in schema"))
}

fn module_schema() -> &'static Value {
    static VALUE: OnceLock<Value> = OnceLock::new();
    VALUE.get_or_init(|| serde_json::from_str::<Value>(r#"{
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
                    "appStartup": {"type": "string", "description": "Startup task profile.", "pattern": "^[$]profile:[0-9a-zA-Z_.]+$"},
                    "extensionAbilities": {
                        "type": "array",
                        "description": "List of ExtensionAbility entries.",
                        "items": {
                            "type": "object",
                            "additionalProperties": true,
                            "required": ["name", "srcEntry", "type"],
                            "properties": {
                                "name": {"type": "string", "description": "Extension ability name."},
                                "uri": {"type":"string", "description":"DataShare provider URI."},
                                "srcEntry": {"type": "string", "description": "Relative path to the extension entry source file."},
                                "type": {"type": "string", "description": "Extension ability type, e.g. form, service, dataShare.", "enum": ["form", "workScheduler", "inputMethod", "service", "accessibility", "dataShare", "fileShare", "staticSubscriber", "wallpaper", "backup", "window", "thumbnail", "preview", "push", "driver", "ads", "autoFill", "embeddedUI", "sys/commonUI", "remoteNotification", "agent", "agentUI"]},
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
                                    "enum": ["ohos.permission.ABILITY_BACKGROUND_COMMUNICATION", "ohos.permission.ACCELEROMETER", "ohos.permission.ACCESSIBILITY_EXTENSION_ABILITY", "ohos.permission.ACCESS_ACCOUNT_KIT_SERVICE", "ohos.permission.ACCESS_ACCOUNT_KIT_UI", "ohos.permission.ACCESS_ACCOUNT_RECOMMENDATION_DATA", "ohos.permission.ACCESS_ACCOUNT_SERVICE_EXTENSION_ABILITY", "ohos.permission.ACCESS_ADVANCED_SECURITY_MODE", "ohos.permission.ACCESS_AI_ABILITY", "ohos.permission.ACCESS_ANALYTICS", "ohos.permission.ACCESS_ANCO_APP_DATA", "ohos.permission.ACCESS_APP_CLONE_DIR", "ohos.permission.ACCESS_APP_INSTALL_DIR", "ohos.permission.ACCESS_APP_LOCK", "ohos.permission.ACCESS_APP_SINGLE_PERMISSION_MANAGEMENT", "ohos.permission.ACCESS_ASSOCIATE_ASSISTANT", "ohos.permission.ACCESS_AUTH_RESPOOL", "ohos.permission.ACCESS_BBOX_DIR", "ohos.permission.ACCESS_BIOMETRIC", "ohos.permission.ACCESS_BLUETOOTH", "ohos.permission.ACCESS_BOARD_INFO", "ohos.permission.ACCESS_BOOSTER_SERVICE", "ohos.permission.ACCESS_BUNDLE_DIR", "ohos.permission.ACCESS_CALENDARDATA_FOR_BROKER", "ohos.permission.ACCESS_CAMERA_SCENARIOS_CARD", "ohos.permission.ACCESS_CAR_AUDIO", "ohos.permission.ACCESS_CAR_CONTROL", "ohos.permission.ACCESS_CAR_DISTRIBUTED_ENGINE", "ohos.permission.ACCESS_CAST_ENGINE_MIRROR", "ohos.permission.ACCESS_CAST_ENGINE_STREAM", "ohos.permission.ACCESS_CERT_MANAGER", "ohos.permission.ACCESS_CERT_MANAGER_INTERNAL", "ohos.permission.ACCESS_CLOUD_DISK_INFO", "ohos.permission.ACCESS_CMAP_SERVICE", "ohos.permission.ACCESS_COARSE_LOCATION", "ohos.permission.ACCESS_CONFIDENTIAL_COMPUTING_ZONE", "ohos.permission.ACCESS_CUSTOM_RINGTONE", "ohos.permission.ACCESS_DDK_DRIVERS", "ohos.permission.ACCESS_DDK_HID", "ohos.permission.ACCESS_DDK_SCSI_PERIPHERAL", "ohos.permission.ACCESS_DDK_USB", "ohos.permission.ACCESS_DDK_USB_SERIAL", "ohos.permission.ACCESS_DEVAUTH_CRED_AUTH", "ohos.permission.ACCESS_DEVAUTH_CRED_MGR", "ohos.permission.ACCESS_DEVAUTH_CRED_PRIVILEGE", "ohos.permission.ACCESS_DEVELOPER_PCAP_SWITCH", "ohos.permission.ACCESS_DEVICE_COLLABORATION_PRIVATE_ABILITY", "ohos.permission.ACCESS_DEVICE_COLLABORATION_SERVICE", "ohos.permission.ACCESS_DEVICE_INTERCONNECTIVITY", "ohos.permission.ACCESS_DFX_LOG_DIR", "ohos.permission.ACCESS_DIGITAL_IDENTITY", "ohos.permission.ACCESS_DIGITAL_IDENTITY_ABILITY", "ohos.permission.ACCESS_DISK_PHY_INFO", "ohos.permission.ACCESS_DISTRIBUTED_HARDWARE", "ohos.permission.ACCESS_DISTRIBUTED_KEY_STORE", "ohos.permission.ACCESS_DISTRIBUTED_MODEM", "ohos.permission.ACCESS_DLP_FILE", "ohos.permission.ACCESS_DLP_HIDE_INFO", "ohos.permission.ACCESS_DLP_SERVICE", "ohos.permission.ACCESS_DYNAMIC_ICON", "ohos.permission.ACCESS_ENTERPRISE_USER_TRUSTED_CERT", "ohos.permission.ACCESS_EXTENSIONAL_DEVICE_DRIVER", "ohos.permission.ACCESS_FACTORY_OTA_DIR", "ohos.permission.ACCESS_FIDO2_ONLINEAUTH", "ohos.permission.ACCESS_FIDO2_ONLINEAUTH_PRIVILEGE", "ohos.permission.ACCESS_FILE_CONTENT_SHARE", "ohos.permission.ACCESS_FINDDEVICE", "ohos.permission.ACCESS_FINE_LOCATION", "ohos.permission.ACCESS_FUNCTION", "ohos.permission.ACCESS_FUSION_AWARENESS_DATA", "ohos.permission.ACCESS_FUSION_MANAGER", "ohos.permission.ACCESS_GAME_BUDDY_SERVICE", "ohos.permission.ACCESS_HIVIEWCARE", "ohos.permission.ACCESS_HIVIEWX", "ohos.permission.ACCESS_IDM_WIDGET", "ohos.permission.ACCESS_IDS", "ohos.permission.ACCESS_INSTANTSHARE_PRIVATE_ABILITY", "ohos.permission.ACCESS_INSTANTSHARE_SERVICE", "ohos.permission.ACCESS_INTIMATE_RELATION_INFO", "ohos.permission.ACCESS_LEARN_MORE_DIALOG", "ohos.permission.ACCESS_LOCAL_BACKUP", "ohos.permission.ACCESS_LOCAL_THEME", "ohos.permission.ACCESS_LOWPOWER_MANAGER", "ohos.permission.ACCESS_MAPDATA_DIR", "ohos.permission.ACCESS_MCP_AUTHORIZATION", "ohos.permission.ACCESS_MEDIALIB_RESTORE", "ohos.permission.ACCESS_MEDIALIB_THUMB_DB", "ohos.permission.ACCESS_MINI_SYSTEM", "ohos.permission.ACCESS_MISSIONS", "ohos.permission.ACCESS_MULTICORE_HYBRID_ABILITY", "ohos.permission.ACCESS_NEARLINK", "ohos.permission.ACCESS_NET_TRACE_INFO", "ohos.permission.ACCESS_NOTIFICATION_POLICY", "ohos.permission.ACCESS_OUC", "ohos.permission.ACCESS_PASSWORDVAULT_ABILITY", "ohos.permission.ACCESS_PICKER_SHIELD_ANIMATE", "ohos.permission.ACCESS_PIN_AUTH", "ohos.permission.ACCESS_PRIVATE_SPACE_MANAGER", "ohos.permission.ACCESS_PRIVATE_SPACE_PASSWORD_PROTECT", "ohos.permission.ACCESS_PROTOCOL_DFX_DATA", "ohos.permission.ACCESS_PROTOCOL_DFX_STATE", "ohos.permission.ACCESS_PUSH_SERVICE", "ohos.permission.ACCESS_RINGTONE_RESOURCE", "ohos.permission.ACCESS_SCAN_SERVICE", "ohos.permission.ACCESS_SCREEN_LOCK", "ohos.permission.ACCESS_SCREEN_LOCK_ALL_DATA", "ohos.permission.ACCESS_SCREEN_LOCK_INNER", "ohos.permission.ACCESS_SCREEN_LOCK_MEDIA_DATA", "ohos.permission.ACCESS_SEARCH_SERVICE", "ohos.permission.ACCESS_SECURE_FENCE", "ohos.permission.ACCESS_SECURITY_PRIVACY_CENTER", "ohos.permission.ACCESS_SENSING_WITH_ULTRASOUND", "ohos.permission.ACCESS_SERVICE_DM", "ohos.permission.ACCESS_SERVICE_NAVIGATION_INFO", "ohos.permission.ACCESS_SERVICE_NAVIGATION_PRIVATE_DATA", "ohos.permission.ACCESS_SE_KEY", "ohos.permission.ACCESS_SHADER_CACHE_DIR", "ohos.permission.ACCESS_SHARED_FILE", "ohos.permission.ACCESS_SOFTBUS_SYS_HAP", "ohos.permission.ACCESS_SPAMSHIELD_SERVICE", "ohos.permission.ACCESS_STANDBY", "ohos.permission.ACCESS_STARTUPGUIDE", "ohos.permission.ACCESS_STATUSBAR_ICON", "ohos.permission.ACCESS_SUBSCRIPTION_CAPSULE_DATA", "ohos.permission.ACCESS_SUPER_HUB", "ohos.permission.ACCESS_SUPPORT_FEEDBACK", "ohos.permission.ACCESS_SUPPORT_HELP", "ohos.permission.ACCESS_SYSTEM_APP_CERT", "ohos.permission.ACCESS_SYSTEM_SETTINGS", "ohos.permission.ACCESS_TEXTAUTOFILL_ABILITY", "ohos.permission.ACCESS_TRUST_LIST_OOBE_MANAGER", "ohos.permission.ACCESS_TVCOOPERATION", "ohos.permission.ACCESS_USER_ACCOUNT_INFO", "ohos.permission.ACCESS_USER_AUTH_INTERNAL", "ohos.permission.ACCESS_USER_FULL_DISK", "ohos.permission.ACCESS_USER_PASSIVE_RECOGNITION", "ohos.permission.ACCESS_USER_TRUSTED_CERT", "ohos.permission.ACCESS_VIRTUAL_KEYBOARD", "ohos.permission.ACCESS_VIRTUAL_SCREEN", "ohos.permission.ACCESS_VIRUS_PROTECTION", "ohos.permission.ACCESS_WIFI_STATE", "ohos.permission.ACCESS_XR_GLASSES", "ohos.permission.ACQUIRE_LOCAL_ACCOUNT_AUTHORIZATION", "ohos.permission.ACTIVATE_DEVICE_PSI", "ohos.permission.ACTIVATE_THEME_PACKAGE", "ohos.permission.ACTIVITY_MOTION", "ohos.permission.AGENT_FILE_ACCESS", "ohos.permission.AGENT_REQUIRE_FORM", "ohos.permission.ALLOW_ACCESSORY_ACCESS", "ohos.permission.ALLOW_ACCESS_TIPS", "ohos.permission.ALLOW_CONNECT_CAR", "ohos.permission.ALLOW_COREDUMP", "ohos.permission.ALLOW_EXTERNAL_NATIVE_CODE", "ohos.permission.ALLOW_INSTALL_DEBUG_HAP", "ohos.permission.ALLOW_IOURING", "ohos.permission.ALLOW_SHOW_NON_SECURE_WINDOWS", "ohos.permission.ALLOW_TIPS_ACCESS", "ohos.permission.ALLOW_UPGRADE_GUIDE_ACCESS", "ohos.permission.ALLOW_USE_BM", "ohos.permission.ANSWER_CALL", "ohos.permission.ANTIFRAUD_DETECT", "ohos.permission.ANTIFRAUD_MODEL_DOWNLOAD", "ohos.permission.ANTIFRAUD_PICTURE_DETECT", "ohos.permission.ANTIFRAUD_VOICE_DETECT", "ohos.permission.ANTI_FRAUD", "ohos.permission.APPEND_SIGN_CONTENT_TRUST", "ohos.permission.APPROXIMATELY_LOCATION", "ohos.permission.APP_TRACKING_CONSENT", "ohos.permission.ARKWEBCORE_SYS_CAP", "ohos.permission.ASSESSMENT_CONFIGURATION", "ohos.permission.ASSET_CACHE_MANAGER", "ohos.permission.ASSIST_DEVICE_UPDATE", "ohos.permission.ATTEST_KEY", "ohos.permission.AUTH_MODEL_DOWNLOAD", "ohos.permission.AUTO_RESTORE_MAIN_WINDOW", "ohos.permission.BACKGROUND_MANAGER_POWER_SAVE_MODE", "ohos.permission.BACKUP", "ohos.permission.BLUETOOTH_ADVERTISE", "ohos.permission.BLUETOOTH_CONNECT", "ohos.permission.BLUETOOTH_SCAN", "ohos.permission.BUNDLE_ACTIVE_INFO", "ohos.permission.CALLED_BELOW_LOCK_SCREEN", "ohos.permission.CALLED_TRANSITION_ON_LOCK_SCREEN", "ohos.permission.CALLED_UIEXTENSION_ON_LOCK_SCREEN", "ohos.permission.CALL_TPM_CMD", "ohos.permission.CAMERA", "ohos.permission.CAMERA_BACKGROUND", "ohos.permission.CAMERA_CONTROL", "ohos.permission.CAMERA_DRIVER_MONITOR", "ohos.permission.CAMERA_SHARED", "ohos.permission.CAPTURE_PLAYBACK", "ohos.permission.CAPTURE_PLAYBACK_DOWNLINK", "ohos.permission.CAPTURE_SCREEN", "ohos.permission.CAPTURE_SCREEN_ALL", "ohos.permission.CAPTURE_VOICE_DOWNLINK_AUDIO", "ohos.permission.CAST_AUDIO_OUTPUT", "ohos.permission.CHANGE_ABILITY_ENABLED_STATE", "ohos.permission.CHANGE_BUNDLE_UNINSTALL_STATE", "ohos.permission.CHANGE_DEFAULT_APPLICATION", "ohos.permission.CHANGE_DISPLAYMODE", "ohos.permission.CHANGE_OVERLAY_ENABLED_STATE", "ohos.permission.CHECK_CALL_LOG", "ohos.permission.CHECK_QUICKFIX_RESULT", "ohos.permission.CHECK_SANDBOX_POLICY", "ohos.permission.CLEAN_APPLICATION_DATA", "ohos.permission.CLEAN_BACKGROUND_PROCESSES", "ohos.permission.CLEAR_RECYCLEBIN", "ohos.permission.CLI_MANAGE_WEB_SANDBOX", "ohos.permission.CLOUDDATA_CONFIG", "ohos.permission.CLOUDFILE_SYNC", "ohos.permission.CLOUDFILE_SYNC_MANAGER", "ohos.permission.CLOUD_ROM_UPDATE", "ohos.permission.COLLECT_ACCESSORY_LOG", "ohos.permission.COLLECT_SECURITY_EVENT", "ohos.permission.COMMONEVENT_STICKY", "ohos.permission.CONNECTIVITY_INTERNAL", "ohos.permission.CONNECTIVITY_USE_RESTRICTED_NETWORKS", "ohos.permission.CONNECT_AGENT", "ohos.permission.CONNECT_CELLULAR_CALL_SERVICE", "ohos.permission.CONNECT_GAME_ACCELERATION", "ohos.permission.CONNECT_IME_ABILITY", "ohos.permission.CONNECT_IMS_SERVICE", "ohos.permission.CONNECT_MECHANIC_HARDWARE", "ohos.permission.CONNECT_OBJECTEDITOR_EXTENSION", "ohos.permission.CONNECT_SCREEN_SAVER_ABILITY", "ohos.permission.CONTROL_DEVICE", "ohos.permission.CONTROL_IMAGEVIDEO_ANALYSIS", "ohos.permission.CONTROL_LOCATION_SWITCH", "ohos.permission.CONTROL_TASK_SYNC_ANIMATOR", "ohos.permission.COOPERATE_MANAGER", "ohos.permission.CREATE_SIGN_CONTENT_TRUST", "ohos.permission.CROSS_OS_INTERCONNECT", "ohos.permission.CRYPTO_EXTENSION_REGISTER", "ohos.permission.CUSTOMIZE_MENU_ICON", "ohos.permission.CUSTOMIZE_SAVE_BUTTON", "ohos.permission.CUSTOM_SANDBOX", "ohos.permission.CUSTOM_SCREEN_CAPTURE", "ohos.permission.CUSTOM_SCREEN_RECORDING", "ohos.permission.DATACLONE_ACCESS_FILE_MANAGER", "ohos.permission.DATA_IDENTIFY_ANONYMIZE", "ohos.permission.DCAS_OTA_PERMISSION", "ohos.permission.DCAS_RUN_MODEL", "ohos.permission.DEFAULT_WEB_BROWSER", "ohos.permission.DETECT_DEVICE", "ohos.permission.DETECT_GESTURE", "ohos.permission.DEVICE_STANDBY_EXEMPTION", "ohos.permission.DIRECT_CALL", "ohos.permission.DISABLE_PERMISSION_DIALOG", "ohos.permission.DISCOVER_BLUETOOTH", "ohos.permission.DISTRIBUTED_DATASYNC", "ohos.permission.DISTRIBUTED_SOFTBUS_CENTER", "ohos.permission.DLP_GET_HIDE_STATUS", "ohos.permission.DLP_POLICY_MANAGER", "ohos.permission.DOWNLOAD_POLICY_FILE", "ohos.permission.DOWNLOAD_SESSION_MANAGER", "ohos.permission.DUMP", "ohos.permission.DUMP_AUDIO", "ohos.permission.ENABLE_AGENT_PERMISSION_MGR", "ohos.permission.ENABLE_DISTRIBUTED_HARDWARE", "ohos.permission.ENABLE_EXPERIENCE_HBM", "ohos.permission.ENABLE_PROFILER", "ohos.permission.ENFORCE_USER_IDM", "ohos.permission.ENTERPRISE_ACCESS_DLP_FILE", "ohos.permission.ENTERPRISE_ACTIVATE_DEVICE_ADMIN", "ohos.permission.ENTERPRISE_ADMIN_MANAGE", "ohos.permission.ENTERPRISE_CONFIG", "ohos.permission.ENTERPRISE_DATA_IDENTIFY_FILE", "ohos.permission.ENTERPRISE_DEACTIVATE_DEVICE_ADMIN", "ohos.permission.ENTERPRISE_ENCRYPT_BLOCK_DEVICE", "ohos.permission.ENTERPRISE_EXTERNAL_READ", "ohos.permission.ENTERPRISE_FILE_TRANSFER_AUDIT_POLICY_MANAGEMENT", "ohos.permission.ENTERPRISE_GET_ALL_BUNDLE_INFO", "ohos.permission.ENTERPRISE_GET_DEVICE_INFO", "ohos.permission.ENTERPRISE_GET_INSTALLED_BUNDLE_LIST", "ohos.permission.ENTERPRISE_GET_NETWORK_INFO", "ohos.permission.ENTERPRISE_GET_SETTINGS", "ohos.permission.ENTERPRISE_INSTALL_BUNDLE", "ohos.permission.ENTERPRISE_INTERACT_ACROSS_LOCAL_ACCOUNTS", "ohos.permission.ENTERPRISE_LOCK_DEVICE", "ohos.permission.ENTERPRISE_MANAGE_APN", "ohos.permission.ENTERPRISE_MANAGE_APPLICATION", "ohos.permission.ENTERPRISE_MANAGE_BACKUP", "ohos.permission.ENTERPRISE_MANAGE_BLUETOOTH", "ohos.permission.ENTERPRISE_MANAGE_CERTIFICATE", "ohos.permission.ENTERPRISE_MANAGE_DELEGATED_POLICY", "ohos.permission.ENTERPRISE_MANAGE_DEVICE_ADMIN", "ohos.permission.ENTERPRISE_MANAGE_EAP", "ohos.permission.ENTERPRISE_MANAGE_LOCAL_ACCOUNTS", "ohos.permission.ENTERPRISE_MANAGE_LOCAL_PUBLICSPACES", "ohos.permission.ENTERPRISE_MANAGE_LOCATION", "ohos.permission.ENTERPRISE_MANAGE_NETWORK", "ohos.permission.ENTERPRISE_MANAGE_PRINT", "ohos.permission.ENTERPRISE_MANAGE_RESTRICTIONS", "ohos.permission.ENTERPRISE_MANAGE_SECURITY", "ohos.permission.ENTERPRISE_MANAGE_SETTINGS", "ohos.permission.ENTERPRISE_MANAGE_SET_APP_RUNNING_POLICY", "ohos.permission.ENTERPRISE_MANAGE_SYSTEM", "ohos.permission.ENTERPRISE_MANAGE_TELEPHONY", "ohos.permission.ENTERPRISE_MANAGE_USB", "ohos.permission.ENTERPRISE_MANAGE_USER_GRANT_PERMISSION", "ohos.permission.ENTERPRISE_MANAGE_WIFI", "ohos.permission.ENTERPRISE_OPERATE_DEVICE", "ohos.permission.ENTERPRISE_READ_LOG", "ohos.permission.ENTERPRISE_REBOOT", "ohos.permission.ENTERPRISE_RECOVERY_KEY", "ohos.permission.ENTERPRISE_REQUEST_PUBLISH_FORM", "ohos.permission.ENTERPRISE_RESET_DEVICE", "ohos.permission.ENTERPRISE_RESTRICT_POLICY", "ohos.permission.ENTERPRISE_SET_ACCOUNT_POLICY", "ohos.permission.ENTERPRISE_SET_BROWSER_POLICY", "ohos.permission.ENTERPRISE_SET_BUNDLE_INSTALL_POLICY", "ohos.permission.ENTERPRISE_SET_DATETIME", "ohos.permission.ENTERPRISE_SET_KIOSK", "ohos.permission.ENTERPRISE_SET_NETWORK", "ohos.permission.ENTERPRISE_SET_SCREENOFF_TIME", "ohos.permission.ENTERPRISE_SET_USER_RESTRICTION", "ohos.permission.ENTERPRISE_SET_WALLPAPER", "ohos.permission.ENTERPRISE_SET_WIFI", "ohos.permission.ENTERPRISE_SPACE_FILE_TRANSFER_DATA_ACCESS", "ohos.permission.ENTERPRISE_START_ABILITIES", "ohos.permission.ENTERPRISE_SUBSCRIBE_MANAGED_EVENT", "ohos.permission.ENTERPRISE_VPN", "ohos.permission.ENTERPRISE_WORKSPACES_EVENT_SUBSCRIBE", "ohos.permission.EXECUTE_DISTRIBUTED_INTENT", "ohos.permission.EXECUTE_INSIGHT_INTENT", "ohos.permission.EXEC_CLI_TOOL", "ohos.permission.EXEC_PUBLIC_CLI_TOOL", "ohos.permission.EXEMPT_CAMERA_PRIVACY_INDICATOR", "ohos.permission.EXEMPT_CAPTURE_SCREEN_AUTHORIZE", "ohos.permission.EXEMPT_LOCATION_PRIVACY_INDICATOR", "ohos.permission.EXEMPT_MICROPHONE_PRIVACY_INDICATOR", "ohos.permission.EXEMPT_MOTION_SENSORS_RESTRICTION", "ohos.permission.EXEMPT_PRIVACY_INDICATOR", "ohos.permission.EXEMPT_PRIVACY_SECURITY_CENTER", "ohos.permission.FACTORY_RESET", "ohos.permission.FILE_ACCESS_FOR_PRIVATE_SPACE", "ohos.permission.FILE_ACCESS_MANAGER", "ohos.permission.FILE_ACCESS_PERSIST", "ohos.permission.FILE_GUARD_FILE_WRITE", "ohos.permission.FILE_GUARD_MANAGER", "ohos.permission.FILE_MANAGER_SERVICE_ACCESS", "ohos.permission.FILE_MANAGER_SERVICE_DATA_ACCESS", "ohos.permission.FILE_MANAGER_SERVICE_SMART_FILE_ACCESS", "ohos.permission.FILE_TRANSFER_INFO_QUERY", "ohos.permission.FILE_TRANSFER_OPERATION", "ohos.permission.FILTER_INPUT_EVENT", "ohos.permission.FLOAT_VIEW", "ohos.permission.FORCE_FACTORY_RESET", "ohos.permission.FOWNER", "ohos.permission.GET_ABILITY_INFO", "ohos.permission.GET_ACCOUNT_MINORS_INFO", "ohos.permission.GET_AGENT_CARD", "ohos.permission.GET_ALL_APP_ACCOUNTS", "ohos.permission.GET_ALL_BUNDLE_INFO", "ohos.permission.GET_ALL_PROCESSES", "ohos.permission.GET_ANIM_POLICY", "ohos.permission.GET_APP_ACCOUNTS", "ohos.permission.GET_APP_DOMAIN_BUNDLE_INFO", "ohos.permission.GET_BACKGROUND_TASK_INFO", "ohos.permission.GET_BLUETOOTH_LOCAL_MAC", "ohos.permission.GET_BLUETOOTH_PEERS_MAC", "ohos.permission.GET_BUNDLE_INFO", "ohos.permission.GET_BUNDLE_INFO_PRIVILEGED", "ohos.permission.GET_BUNDLE_RESOURCES", "ohos.permission.GET_CALL_TRANSFER_INFO", "ohos.permission.GET_DEFAULT_APPLICATION", "ohos.permission.GET_DEVICE_INDEPENDENT_BINARY_CERT", "ohos.permission.GET_DISPOSED_APP_STATUS", "ohos.permission.GET_DISTRIBUTED_ACCOUNTS", "ohos.permission.GET_DOMAIN_ACCOUNTS", "ohos.permission.GET_DOMAIN_ACCOUNT_SERVER_CONFIGS", "ohos.permission.GET_DONOTDISTURB_STATE", "ohos.permission.GET_EDM_CONFIG", "ohos.permission.GET_ENTERPRISE_CONFIG", "ohos.permission.GET_ENTERPRISE_UNLOCK_CONFIGS", "ohos.permission.GET_ETHERNET_LOCAL_MAC", "ohos.permission.GET_FAMILY_INFO", "ohos.permission.GET_FILE_ACCESS_PERSIST", "ohos.permission.GET_FILE_ICON", "ohos.permission.GET_FILE_THUMBNAIL", "ohos.permission.GET_INSTALLED_BUNDLE_LIST", "ohos.permission.GET_IP_MAC_INFO", "ohos.permission.GET_LOCAL_ACCOUNTS", "ohos.permission.GET_LOCAL_ACCOUNT_IDENTIFIERS", "ohos.permission.GET_NEARLINK_LOCAL_MAC", "ohos.permission.GET_NEARLINK_PEER_MAC", "ohos.permission.GET_NETWORK_INFO", "ohos.permission.GET_NETWORK_STATS", "ohos.permission.GET_NET_FIREWALL", "ohos.permission.GET_PAGE_INFO", "ohos.permission.GET_PHONE_NUMBERS", "ohos.permission.GET_PRIVACY_INDICATOR", "ohos.permission.GET_RECOVERY_KEY_BRIEF_INFORMATION", "ohos.permission.GET_RUNNING_INFO", "ohos.permission.GET_SCENE_CODE", "ohos.permission.GET_SCREEN_CONTENT", "ohos.permission.GET_SECURITY_PRIVACY_ADVICE", "ohos.permission.GET_SENSITIVE_PERMISSIONS", "ohos.permission.GET_SIGNATURE_INFO", "ohos.permission.GET_STORAGE_VOLUME_INFO", "ohos.permission.GET_SUPER_PRIVACY", "ohos.permission.GET_TELEPHONY_ESIM_STATE", "ohos.permission.GET_TELEPHONY_STATE", "ohos.permission.GET_TICKET_INFO", "ohos.permission.GET_WALLPAPER", "ohos.permission.GET_WIFI_CONFIG", "ohos.permission.GET_WIFI_INFO", "ohos.permission.GET_WIFI_INFO_INTERNAL", "ohos.permission.GET_WIFI_LOCAL_MAC", "ohos.permission.GET_WIFI_PEERS_MAC", "ohos.permission.GRANT_SENSITIVE_PERMISSIONS", "ohos.permission.GRANT_SHORT_TERM_WRITE_MEDIAVIDEO", "ohos.permission.GRANT_URI_PERMISSION_AS_CALLER", "ohos.permission.GYROSCOPE", "ohos.permission.HDC_REPORT_INFO", "ohos.permission.HDR_BRIGHTNESS", "ohos.permission.HEALTH_DATA", "ohos.permission.HEART_RATE", "ohos.permission.HIDDEN_CAMERA_DETECTION", "ohos.permission.HIVIEW_TRACE_MANAGE", "ohos.permission.HOOK_KEY_EVENT", "ohos.permission.INHERIT_PARENT_PERMISSION", "ohos.permission.INJECT_INPUT_EVENT", "ohos.permission.INJECT_PLAYBACK_TO_AUDIO_CAPTURE", "ohos.permission.INPUT_CONTROL_DISPATCHING", "ohos.permission.INPUT_DEVICE_CONFIGURATOR", "ohos.permission.INPUT_DEVICE_CONTROLLER", "ohos.permission.INPUT_KEYBOARD_CONTROLLER", "ohos.permission.INPUT_MONITORING", "ohos.permission.INSTALL_ALLOW_DOWNGRADE", "ohos.permission.INSTALL_BUNDLE", "ohos.permission.INSTALL_CLONE_BUNDLE", "ohos.permission.INSTALL_DEVELOPER_ID_BUNDLE", "ohos.permission.INSTALL_ENTERPRISE_BUNDLE", "ohos.permission.INSTALL_ENTERPRISE_MDM_BUNDLE", "ohos.permission.INSTALL_ENTERPRISE_NORMAL_BUNDLE", "ohos.permission.INSTALL_INTERNALTESTING_BUNDLE", "ohos.permission.INSTALL_PLUGIN_BUNDLE", "ohos.permission.INSTALL_SELF_BUNDLE", "ohos.permission.INSTANTSHARE_SWITCH_CONTROL", "ohos.permission.INTERACT_ACROSS_LOCAL_ACCOUNTS", "ohos.permission.INTERACT_ACROSS_LOCAL_ACCOUNTS_AS_USER", "ohos.permission.INTERACT_ACROSS_LOCAL_ACCOUNTS_EXTENSION", "ohos.permission.INTERCEPT_INPUT_EVENT", "ohos.permission.INTERNET", "ohos.permission.KEEP_BACKGROUND_RUNNING", "ohos.permission.KEEP_BACKGROUND_RUNNING_SPECIAL_SCENARIO", "ohos.permission.KEEP_BACKGROUND_RUNNING_SYSTEM", "ohos.permission.KILL_APP_PROCESSES", "ohos.permission.KNOCK_COLLABORATION", "ohos.permission.LAUNCH_DATA_PRIVACY_CENTER", "ohos.permission.LAUNCH_SPAMSHIELD_PAGE", "ohos.permission.LINKTURBO", "ohos.permission.LISTEN_BUNDLE_CHANGE", "ohos.permission.LOAD_NATIVE_LIBRARY", "ohos.permission.LOCAL_DEBUG_OTHER_APPS", "ohos.permission.LOCATION", "ohos.permission.LOCATION_IN_BACKGROUND", "ohos.permission.LOCATION_SWITCH_IGNORED", "ohos.permission.LOCK_WINDOW_CURSOR", "ohos.permission.MANAGER_SWING_MOTION", "ohos.permission.MANAGE_ACCESSORY", "ohos.permission.MANAGE_ACTIVATION_LOCK", "ohos.permission.MANAGE_ANTIVIRUS", "ohos.permission.MANAGE_AOD", "ohos.permission.MANAGE_APN_SETTING", "ohos.permission.MANAGE_APP_BOOT", "ohos.permission.MANAGE_APP_INSTALL_INFO", "ohos.permission.MANAGE_APP_KEEP_ALIVE", "ohos.permission.MANAGE_APP_UNINSTALL", "ohos.permission.MANAGE_AUDIO_ACCESSORY", "ohos.permission.MANAGE_AUDIO_CONFIG", "ohos.permission.MANAGE_BLUETOOTH", "ohos.permission.MANAGE_BLUETOOTH_ADVERTISER_NAME", "ohos.permission.MANAGE_CALL_FOR_DEVICES", "ohos.permission.MANAGE_CAMERA_CONFIG", "ohos.permission.MANAGE_CLONE_BUNDLE_PREFERENCES", "ohos.permission.MANAGE_CLOUD_DATA_SERVICE", "ohos.permission.MANAGE_CLOUD_SYNC_CONFIG", "ohos.permission.MANAGE_DEVICE_AUTH_CRED", "ohos.permission.MANAGE_DISPOSED_APP_STATUS", "ohos.permission.MANAGE_DISTRIBUTED_ACCOUNTS", "ohos.permission.MANAGE_DOMAIN_ACCOUNTS", "ohos.permission.MANAGE_DOMAIN_ACCOUNT_SERVER_CONFIGS", "ohos.permission.MANAGE_DYNAMIC_UTD_TYPE", "ohos.permission.MANAGE_ECOLOGICAL_RULE", "ohos.permission.MANAGE_ENTERPRISE_DEVICE_ADMIN", "ohos.permission.MANAGE_ENTERPRISE_UNLOCK_CONFIGS", "ohos.permission.MANAGE_ENTERPRISE_WIFI_CONNECTION", "ohos.permission.MANAGE_FILE_ENCRYPTION", "ohos.permission.MANAGE_FINDNETWORK", "ohos.permission.MANAGE_FINDSERVICE", "ohos.permission.MANAGE_FINGERPRINT_AUTH", "ohos.permission.MANAGE_INPUT_INFRARED_EMITTER", "ohos.permission.MANAGE_INTELLIGENT_VOICE", "ohos.permission.MANAGE_LOCAL_ACCOUNTS", "ohos.permission.MANAGE_LOCAL_EDUCATION_SPACES", "ohos.permission.MANAGE_LOCAL_WORKSPACES", "ohos.permission.MANAGE_LOH", "ohos.permission.MANAGE_LOH_PTY", "ohos.permission.MANAGE_LOH_PTY_ROOT", "ohos.permission.MANAGE_MEDIA_RESOURCES", "ohos.permission.MANAGE_MEDIA_RESOURCES_FOR_PUBLIC", "ohos.permission.MANAGE_MEDIA_SHARED_RESOURCE", "ohos.permission.MANAGE_MISSIONS", "ohos.permission.MANAGE_MOUSE_CURSOR", "ohos.permission.MANAGE_NEARLINK", "ohos.permission.MANAGE_NET_FIREWALL", "ohos.permission.MANAGE_NET_STRATEGY", "ohos.permission.MANAGE_PASTEBOARD_APP_SHARE_OPTION", "ohos.permission.MANAGE_PREINSTALLED_ANTIVIRUS", "ohos.permission.MANAGE_PRINT_JOB", "ohos.permission.MANAGE_PRIVATE_PHOTOS", "ohos.permission.MANAGE_RECENT_SNAPSHOT", "ohos.permission.MANAGE_RECOVERY_KEY", "ohos.permission.MANAGE_RGM", "ohos.permission.MANAGE_RISK_PHOTOS", "ohos.permission.MANAGE_SANDBOX_BUNDLE", "ohos.permission.MANAGE_SCREEN_TIME_GUARD", "ohos.permission.MANAGE_SECURE_SETTINGS", "ohos.permission.MANAGE_SECURITY_GUARD_CONFIG", "ohos.permission.MANAGE_SELF_SKILLS", "ohos.permission.MANAGE_SENSOR", "ohos.permission.MANAGE_SETTINGS", "ohos.permission.MANAGE_SHARE_PHOTO", "ohos.permission.MANAGE_SHORTCUTS", "ohos.permission.MANAGE_SHUTDOWN_FINDNETWORK", "ohos.permission.MANAGE_SKILL", "ohos.permission.MANAGE_SKILL_PRIVILEGE", "ohos.permission.MANAGE_STANDBY", "ohos.permission.MANAGE_STYLUS_EVENT", "ohos.permission.MANAGE_SYSTEM_AUDIO_EFFECTS", "ohos.permission.MANAGE_TOOL_RUNTIME_PERMISSIONS", "ohos.permission.MANAGE_TRUSTED_RING", "ohos.permission.MANAGE_UDMF_APP_SHARE_OPTION", "ohos.permission.MANAGE_USB_CONFIG", "ohos.permission.MANAGE_USER_ACCOUNT_INFO", "ohos.permission.MANAGE_USER_IDM", "ohos.permission.MANAGE_UWB", "ohos.permission.MANAGE_VM", "ohos.permission.MANAGE_VM_EXTENDED", "ohos.permission.MANAGE_VOICEMAIL", "ohos.permission.MANAGE_VOLUME_ENCRYPTION_POLICY", "ohos.permission.MANAGE_VPN", "ohos.permission.MANAGE_WIFI_CONNECTION", "ohos.permission.MANAGE_WIFI_HOTSPOT", "ohos.permission.MANAGE_WIFI_HOTSPOT_EXT", "ohos.permission.MEDIA_LOCATION", "ohos.permission.MEMOSPACE_SYNC", "ohos.permission.MICROPHONE", "ohos.permission.MICROPHONE_BACKGROUND", "ohos.permission.MICROPHONE_CONTROL", "ohos.permission.MIGRATE_DATA", "ohos.permission.MINORS_PROTECTION_UI", "ohos.permission.MOCK_LOCATION", "ohos.permission.MODIFY_AGENT_CARD", "ohos.permission.MODIFY_AUDIO_SETTINGS", "ohos.permission.MOUNT_FORMAT_MANAGER", "ohos.permission.MOUNT_HDCDEBUG_PATH", "ohos.permission.MOUNT_UNMOUNT_MANAGER", "ohos.permission.MULTI_SCREEN_MANAGER", "ohos.permission.MUTE_VOIP_CAPTURE", "ohos.permission.MUTE_VOIP_PLAYBACK", "ohos.permission.NDK_START_SELF_UI_ABILITY", "ohos.permission.NETSYS_INTERNAL", "ohos.permission.NETWORK_DHCP", "ohos.permission.NETWORK_SIMULATE", "ohos.permission.NFC_CARD_EMULATION", "ohos.permission.NFC_NOTIFICATION", "ohos.permission.NFC_TAG", "ohos.permission.NOTIFICATION_AGENT_CONTROLLER", "ohos.permission.NOTIFICATION_CONTROLLER", "ohos.permission.NOTIFICATION_SYSTEM_SUBSCRIBER", "ohos.permission.NOTIFY_DEBUG_ASSERT_RESULT", "ohos.permission.NOTIFY_DHA", "ohos.permission.NOTIFY_VIRUS_PROTECTION", "ohos.permission.OBSERVE_FORM_RUNNING", "ohos.permission.ONSCREEN_AWARENESS", "ohos.permission.OPEN_FILE", "ohos.permission.OPERATE_FINDNETWORK", "ohos.permission.PARENT_CONTROL_SERVICE", "ohos.permission.PARENT_CONTROL_UI", "ohos.permission.PERCEIVE_SMART_POWER_SCENARIO", "ohos.permission.PERCEIVE_TRAIL", "ohos.permission.PERMISSION_RECORD_TOGGLE", "ohos.permission.PERMISSION_USED_STATS", "ohos.permission.PERSISTENT_BLUETOOTH_PEERS_MAC", "ohos.permission.PERSONAL_MANAGE_RESTRICTIONS", "ohos.permission.PLACE_CALL", "ohos.permission.PLUGIN_UPDATE", "ohos.permission.POWER_CONFIG", "ohos.permission.POWER_MANAGER", "ohos.permission.POWER_OPTIMIZATION", "ohos.permission.PRELOAD_APPLICATION", "ohos.permission.PRELOAD_FILE", "ohos.permission.PRELOAD_UI_EXTENSION_ABILITY", "ohos.permission.PREPARE_APP_TERMINATE", "ohos.permission.PRE_START_ATOMIC_SERVICE", "ohos.permission.PRINT", "ohos.permission.PRINTER_DRIVER", "ohos.permission.PRIVACY_WINDOW", "ohos.permission.PROCESS_FILE_COPY_PASTE", "ohos.permission.PROTECT_SCREEN_LOCK_DATA", "ohos.permission.PROVISIONING_MESSAGE", "ohos.permission.PROXY_AUTHORIZATION_URI", "ohos.permission.PROXY_MESSAGE_AUTH", "ohos.permission.PUBLISH_AGENT_REMINDER", "ohos.permission.PUBLISH_CAST_PLUGGED_EVENT", "ohos.permission.PUBLISH_DISPLAY_ROTATION_EVENT", "ohos.permission.PUBLISH_FORM_CROSS_BUNDLE", "ohos.permission.PUBLISH_FORM_CROSS_BUNDLE_CONTROL", "ohos.permission.PUBLISH_LOCATION_EVENT", "ohos.permission.PUBLISH_SYSTEM_COMMON_EVENT", "ohos.permission.QUERY_ACCESSIBILITY_ELEMENT", "ohos.permission.QUERY_AUDIT_EVENT", "ohos.permission.QUERY_CLI_TOOL", "ohos.permission.QUERY_FINDNETWORK_LOCATION", "ohos.permission.QUERY_LOCAL_EDUCATION_SPACES", "ohos.permission.QUERY_LOCAL_WORKSPACES", "ohos.permission.QUERY_PASSWORD_VAULT_DATA", "ohos.permission.QUERY_PUBLIC_CLI_TOOL", "ohos.permission.QUERY_SECURITY_EVENT", "ohos.permission.QUERY_SECURITY_MODEL_RESULT", "ohos.permission.QUERY_SECURITY_POLICY_FROM_CLOUD", "ohos.permission.QUERY_SPACE_OPTIMIZATION", "ohos.permission.QUERY_TOOL_PERMISSIONS", "ohos.permission.QUERY_VOLUME_ENCRYPTION_STATUS", "ohos.permission.READ_ACCESSIBILITY_CONFIG", "ohos.permission.READ_ACCOUNT_LOGIN_STATE", "ohos.permission.READ_APP_LOCK", "ohos.permission.READ_APP_PROTECTION_RECORD", "ohos.permission.READ_APP_PUSH_DATA", "ohos.permission.READ_AUDIO", "ohos.permission.READ_CALENDAR", "ohos.permission.READ_CALL_LOG", "ohos.permission.READ_CELL_MESSAGES", "ohos.permission.READ_CLOUD_IMAGEVIDEO", "ohos.permission.READ_CLOUD_SYNC_CONFIG", "ohos.permission.READ_CONTACTS", "ohos.permission.READ_DFX_SYSEVENT", "ohos.permission.READ_DFX_XPOWER", "ohos.permission.READ_DHA", "ohos.permission.READ_DIAGNOSTIC_LOGS", "ohos.permission.READ_DLP_HIDE_SWITCH", "ohos.permission.READ_DOCUMENT", "ohos.permission.READ_FINDSERVICE", "ohos.permission.READ_GTOKEN_POLICY", "ohos.permission.READ_HEALTH_DATA", "ohos.permission.READ_HEALTH_MOTION", "ohos.permission.READ_HIVIEW_SYSTEM", "ohos.permission.READ_IMAGEVIDEO", "ohos.permission.READ_IOT_DEVICE_BASIC_DATA", "ohos.permission.READ_IOT_DEVICE_PRIVATE_DATA", "ohos.permission.READ_LOCAL_DEVICE_NAME", "ohos.permission.READ_MEDIA", "ohos.permission.READ_MESSAGES", "ohos.permission.READ_PARENT_CONTROL_DATA", "ohos.permission.READ_PASTEBOARD", "ohos.permission.READ_PRIVACY_PUSH_DATA", "ohos.permission.READ_PROTECTION_ADVICE_POLICY", "ohos.permission.READ_SCREEN_SAVER", "ohos.permission.READ_SMS", "ohos.permission.READ_SPAM_SHIELD_SETTING", "ohos.permission.READ_WEATHER_DATA", "ohos.permission.READ_WHOLE_CALENDAR", "ohos.permission.READ_WRITE_DESKTOP_DIRECTORY", "ohos.permission.READ_WRITE_DOCUMENTS_DIRECTORY", "ohos.permission.READ_WRITE_DOWNLOAD_DIRECTORY", "ohos.permission.READ_WRITE_USB_DEV", "ohos.permission.READ_WRITE_USER_FILE", "ohos.permission.REBOOT", "ohos.permission.REBOOT_RECOVERY", "ohos.permission.RECEIVER_STARTUP_COMPLETED", "ohos.permission.RECEIVE_APP_INSTALL_INFO_CHANGE", "ohos.permission.RECEIVE_BMS_BROKER_MESSAGES", "ohos.permission.RECEIVE_ENTERPRISE_POLICY_EVENT", "ohos.permission.RECEIVE_FUSION_MESSAGES", "ohos.permission.RECEIVE_MMS", "ohos.permission.RECEIVE_SMS", "ohos.permission.RECEIVE_UPDATE_MESSAGE", "ohos.permission.RECEIVE_WAP_MESSAGES", "ohos.permission.RECORD_VOICE_CALL", "ohos.permission.RECOVER_BUNDLE", "ohos.permission.REFRESH_USER_ACTION", "ohos.permission.REGISTER_AGENT_HOOK", "ohos.permission.REGISTER_ANTIVIRUS", "ohos.permission.REGISTER_FINDNETWORK_ACCESSORY", "ohos.permission.REGISTER_OBJECTEDITOR_EXTENSION", "ohos.permission.REMOVE_CACHE_FILES", "ohos.permission.REPORT_POWER_SCENE_EVENT", "ohos.permission.REPORT_SECURITY_EVENT", "ohos.permission.REPORT_SECURITY_EVENT_TO_CLOUD", "ohos.permission.REQUEST_ANONYMOUS_ATTEST", "ohos.permission.REQUEST_DISABLE_NOTIFICATION", "ohos.permission.REQUEST_LOCAL_ACCOUNT_AUTHORIZATION", "ohos.permission.REQUIRE_FORM", "ohos.permission.RESTORE_APP", "ohos.permission.RESTORE_END_NOTIFICATION", "ohos.permission.RESTRICT_APPLICATION_ACTIVE", "ohos.permission.REVOKE_FILE_ACCESS_PERSIST", "ohos.permission.REVOKE_SENSITIVE_PERMISSIONS", "ohos.permission.RUNNING_LOCK", "ohos.permission.RUNNING_STATE_OBSERVER", "ohos.permission.RUN_ANY_CODE", "ohos.permission.RUN_DYN_CODE", "ohos.permission.SAMBA_CLIENT_ACCESS", "ohos.permission.SANDBOX_ACCESS_MANAGER", "ohos.permission.SANDBOX_ACCESS_MANAGER_EXT", "ohos.permission.SCAN_REMEDIATE_VIRUS", "ohos.permission.SECURE_PASTE", "ohos.permission.SEND_MESSAGES", "ohos.permission.SEND_NOTIFICATION_CROSS_USER", "ohos.permission.SEND_TASK_COMPLETE_EVENT", "ohos.permission.SET_ABILITY_CONTROLLER", "ohos.permission.SET_ABILITY_INSTANCE_INFO", "ohos.permission.SET_ADVANCED_SECURITY_MODE", "ohos.permission.SET_BACKGROUND_TASK_STATE", "ohos.permission.SET_CODE_PROTECT_INFO", "ohos.permission.SET_DEFAULT_APPLICATION", "ohos.permission.SET_DEVELOPER_MODE", "ohos.permission.SET_DEVICE_INDEPENDENT_BINARY_CERT_STATUS", "ohos.permission.SET_DSL_MODE", "ohos.permission.SET_ENTERPRISE_INFO", "ohos.permission.SET_FILE_GUARD_POLICY", "ohos.permission.SET_LAUNCH_REASON_MESSAGE", "ohos.permission.SET_NETWORK_INFO", "ohos.permission.SET_NET_EXT_ATTRIBUTE", "ohos.permission.SET_PAC_URL", "ohos.permission.SET_PRIVACY_INDICATOR", "ohos.permission.SET_PROCESS_CACHE_STATE", "ohos.permission.SET_SANDBOX_POLICY", "ohos.permission.SET_SECURITY_PRIVACY_ADVICE", "ohos.permission.SET_SUPER_PRIVACY", "ohos.permission.SET_SYSTEMSHARE_APPLAUNCHTRUSTLIST", "ohos.permission.SET_TELEPHONY_ESIM_STATE", "ohos.permission.SET_TELEPHONY_ESIM_STATE_OPEN", "ohos.permission.SET_TELEPHONY_STATE", "ohos.permission.SET_TIME", "ohos.permission.SET_TIME_ZONE", "ohos.permission.SET_UNREMOVABLE_NOTIFICATION", "ohos.permission.SET_WALLPAPER", "ohos.permission.SET_WIFI_CONFIG", "ohos.permission.SET_WIFI_INFO", "ohos.permission.SET_WINDOW_ALPHA", "ohos.permission.SET_WINDOW_TOUCH_AREAS", "ohos.permission.SET_WINDOW_TRANSPARENT", "ohos.permission.SHORT_TERM_WRITE_IMAGEVIDEO", "ohos.permission.SIMULATE_USER_INPUT", "ohos.permission.SKIP_ENTERPRISE_RESIGN_VERIFY", "ohos.permission.SOFTBUS_MANAGER_RESOURCE", "ohos.permission.START_ABILIIES_FROM_BACKGROUND", "ohos.permission.START_ABILITIES_FROM_BACKGROUND", "ohos.permission.START_ABILITY_TO_PAGE", "ohos.permission.START_DESKTOP_UI_COMPONENT", "ohos.permission.START_DLP_CRED", "ohos.permission.START_INVISIBLE_ABILITY", "ohos.permission.START_PROVISIONING_MESSAGE", "ohos.permission.START_RECENT_ABILITY", "ohos.permission.START_RESTORE_NOTIFICATION", "ohos.permission.START_SHORTCUT", "ohos.permission.START_SYSTEM_DIALOG", "ohos.permission.START_WINDOW_BELOW_LOCK_SCREEN", "ohos.permission.STORAGE_MANAGER", "ohos.permission.STORAGE_MANAGER_CRYPT", "ohos.permission.STORE_PERSISTENT_DATA", "ohos.permission.STYLUS_FRAME_BOOST", "ohos.permission.SUBSCRIBE_NOTIFICATION", "ohos.permission.SUBSCRIBE_NOTIFICATION_WINDOW_STATE", "ohos.permission.SUBSCRIBE_OUTDOOR_EXPLORATION_SERVICE", "ohos.permission.SUBSCRIBE_SWING_ABILITY", "ohos.permission.SUPPORT_APP_SERVICE_EXTENSION", "ohos.permission.SUPPORT_CROSS_APP_EMBED_FOR_OA", "ohos.permission.SUPPORT_INSTALL_ON_U1", "ohos.permission.SUPPORT_NP_PLUGIN_FOR_WEB", "ohos.permission.SUPPORT_USER_AUTH", "ohos.permission.SWITCH_MULTI_MODE_BUNDLE", "ohos.permission.SYNC_ASSET_BETWEEN_TRUSTED_ACCOUNT", "ohos.permission.SYNC_ROOT_MANAGER", "ohos.permission.SYSTEM_FLOAT_WINDOW", "ohos.permission.SYSTEM_LIGHT_CONTROL", "ohos.permission.THEME_SKIN", "ohos.permission.TIMEOUT_SCREENOFF_DISABLE_LOCK", "ohos.permission.TRIGGER_ACTIVATIONLOCK", "ohos.permission.TRIGGER_LOCAL_WANTAGENT", "ohos.permission.TRUSTED_RING_HASH_DATA_PERMISSION", "ohos.permission.TV_ACCESSORY_MANAGE", "ohos.permission.TV_ACCESS_PROJECTION", "ohos.permission.TV_CAMERA_AI", "ohos.permission.TV_DIAGNOSIS", "ohos.permission.TV_GET_AUDIO_DEVICE_INFO", "ohos.permission.TV_MANAGE_AI_AQ", "ohos.permission.TV_MANAGE_CEC", "ohos.permission.TV_MANAGE_LOGSYNC", "ohos.permission.TV_MANAGE_PICTURE_QUALITY", "ohos.permission.TV_MANAGE_SOUND_EFFECT", "ohos.permission.TV_MANAGE_SOURCE", "ohos.permission.TV_SET_AUDIO_DEVICE_INFO", "ohos.permission.UNINSTALL_BUNDLE", "ohos.permission.UNINSTALL_CLONE_BUNDLE", "ohos.permission.UNINSTALL_PLUGIN_BUNDLE", "ohos.permission.UNLOCK_DEVELOPER_MODE", "ohos.permission.UPDATE_CONFIGURATION", "ohos.permission.UPDATE_FONT", "ohos.permission.UPDATE_FORM_CROSS_BUNDLE", "ohos.permission.UPDATE_MIGRATE", "ohos.permission.UPDATE_SCOPE_FONT", "ohos.permission.UPDATE_SYSTEM", "ohos.permission.UPDATE_TIPS_STATUS", "ohos.permission.UPLOAD_SAMPLE_FILE", "ohos.permission.UPLOAD_SESSION_MANAGER", "ohos.permission.USER_AUTH_FROM_BACKGROUND", "ohos.permission.USE_BLUETOOTH", "ohos.permission.USE_CLOUD_BACKUP_SERVICE", "ohos.permission.USE_CLOUD_COMMON_SERVICE", "ohos.permission.USE_CLOUD_DRIVE_SERVICE", "ohos.permission.USE_FLOAT_BALL", "ohos.permission.USE_FRAUD_APP_PICKER", "ohos.permission.USE_FRAUD_CALL_LOG_PICKER", "ohos.permission.USE_FRAUD_MESSAGES_PICKER", "ohos.permission.USE_SECURITY_PRIVACY_MESSAGER", "ohos.permission.USE_TRUSTED_RING", "ohos.permission.USE_USER_ACCESS_MANAGER", "ohos.permission.USE_USER_IDM", "ohos.permission.USE_UWB_RANGING", "ohos.permission.UTILIZE_RECOVERY_KEY", "ohos.permission.VERIFY_ACTIVATION_LOCK", "ohos.permission.VIBRATE", "ohos.permission.VIRTUAL_KEYBOARD_WINDOW", "ohos.permission.VIRUS_PROTECTION_SERVICE", "ohos.permission.VISIBLE_WINDOW_INFO", "ohos.permission.VOIP_CAPTURE_CONCURRENCY", "ohos.permission.WAKEUP_VISION", "ohos.permission.WAKEUP_VOICE", "ohos.permission.WATCH_READ_EMERGENCY_INFO", "ohos.permission.WATCH_START_SOS_SERVICE", "ohos.permission.WATCH_WRITE_EMERGENCY_INFO", "ohos.permission.WEB_NATIVE_MESSAGING", "ohos.permission.WINDOW_TOPMOST", "ohos.permission.WRITE_ACCESSIBILITY_CONFIG", "ohos.permission.WRITE_ACCOUNT_LOGIN_STATE", "ohos.permission.WRITE_APP_LOCK", "ohos.permission.WRITE_APP_PROTECTION_RECORD", "ohos.permission.WRITE_APP_PUSH_DATA", "ohos.permission.WRITE_AUDIO", "ohos.permission.WRITE_CALENDAR", "ohos.permission.WRITE_CALL_LOG", "ohos.permission.WRITE_CONTACTS", "ohos.permission.WRITE_DHA", "ohos.permission.WRITE_DLP_HIDE_SWITCH", "ohos.permission.WRITE_DOCUMENT", "ohos.permission.WRITE_GTOKEN_POLICY", "ohos.permission.WRITE_HIVIEW_SYSTEM", "ohos.permission.WRITE_IMAGEVIDEO", "ohos.permission.WRITE_MEDIA", "ohos.permission.WRITE_PARENT_CONTROL_DATA", "ohos.permission.WRITE_PASTEBOARD", "ohos.permission.WRITE_PRIVACY_PUSH_DATA", "ohos.permission.WRITE_PROTECTION_ADVICE_POLICY", "ohos.permission.WRITE_RINGTONE", "ohos.permission.WRITE_SCREEN_SAVER", "ohos.permission.WRITE_SPAM_SHIELD_SETTING", "ohos.permission.WRITE_WHOLE_CALENDAR"]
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
    }"#).expect("valid built-in schema"))
}

pub(crate) fn common_permissions() -> &'static [&'static str] {
    permissions::all_permissions()
}

fn build_profile_root_schema() -> &'static Value {
    static VALUE: OnceLock<Value> = OnceLock::new();
    VALUE.get_or_init(|| serde_json::from_str::<Value>(r#"{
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
    }"#).expect("valid built-in schema"))
}

fn build_profile_module_schema() -> &'static Value {
    static VALUE: OnceLock<Value> = OnceLock::new();
    VALUE.get_or_init(|| serde_json::from_str::<Value>(r#"{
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
                    "sourceOption": {"type": "object", "description": "Source set options.", "properties":{"workers":{"type":"array", "items":{"type":"string"}, "uniqueItems":true}}},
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
    }"#).expect("valid built-in schema"))
}

fn oh_package_schema() -> &'static Value {
    static VALUE: OnceLock<Value> = OnceLock::new();
    VALUE.get_or_init(|| serde_json::from_str::<Value>(r#"{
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
    }"#).expect("valid built-in schema"))
}

fn hvigor_config_schema() -> &'static Value {
    static VALUE: OnceLock<Value> = OnceLock::new();
    VALUE.get_or_init(|| serde_json::from_str::<Value>(r#"{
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
    }"#).expect("valid built-in schema"))
}

fn code_linter_schema() -> &'static Value {
    static VALUE: OnceLock<Value> = OnceLock::new();
    VALUE.get_or_init(|| serde_json::from_str::<Value>(r#"{
        "$schema": "http://json-schema.org/draft-07/schema#",
        "title": "HarmonyOS code-linter.json5",
        "type": "object",
        "additionalProperties": true,
        "properties": {
            "files": {"type": "array", "items": {"type": "string"}, "description": "File glob patterns to lint."},
            "ignore": {"type": "array", "items": {"type": "string"}, "description": "File glob patterns to ignore."},
            "ruleSet": {"type": "array", "items": {"type": "string", "pattern": "^(i18n|recommended|strict|performance|security|correctness|cross-device-app-dev|hw-stylistic|cppaudit|plugin:@(i18n|arkts|typescript-eslint|correctness|performance|security|cross-device-app-dev|hw-stylistic|cppaudit|compatibility|previewer|private)/[a-zA-Z0-9_.-]+)$"}, "description": "Preset rule sets."},
            "formatter": {"type":"object","properties":{"indentWidth":{"type":"integer","minimum":1},"quoteStyle":{"enum":["single","double"]},"trailingComma":{"enum":["all","es5","none"]},"semi":{"type":"boolean"},"lineWidth":{"type":"integer","minimum":1}}},
            "rules": {"type": "object", "additionalProperties": {"type": ["string", "array", "integer", "boolean"]}, "description": "Per-rule severity overrides."},
            "overrides": {
                "type": "array",
                "description": "Rule overrides applied only to files matching each scope's glob patterns.",
                "items": {
                    "type": "object",
                    "additionalProperties": true,
                    "required": ["files"],
                    "properties": {
                        "files": {"type": "array", "items": {"type": "string"}, "minItems": 1, "description": "Project-relative glob patterns for this scope."},
                        "excluded": {"type": "array", "items": {"type": "string"}, "description": "Glob patterns excluded from this scope."},
                        "rules": {"type": "object", "additionalProperties": {"type": ["string", "array", "integer", "boolean"]}, "description": "Per-rule severity overrides for this scope."}
                    }
                }
            }
        }
    }"#).expect("valid built-in schema"))
}

fn main_pages_schema() -> &'static Value {
    static VALUE: OnceLock<Value> = OnceLock::new();
    VALUE.get_or_init(|| serde_json::from_str::<Value>(r#"{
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
    }"#).expect("valid built-in schema"))
}

fn form_config_schema() -> &'static Value {
    static VALUE: OnceLock<Value> = OnceLock::new();
    VALUE.get_or_init(|| serde_json::from_str::<Value>(r#"{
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
    }"#).expect("valid built-in schema"))
}

fn router_map_schema() -> &'static Value {
    static VALUE: OnceLock<Value> = OnceLock::new();
    VALUE.get_or_init(|| serde_json::from_str::<Value>(r#"{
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
    }"#).expect("valid built-in schema"))
}

fn syscap_schema() -> &'static Value {
    static VALUE: OnceLock<Value> = OnceLock::new();
    VALUE.get_or_init(|| serde_json::from_str::<Value>(r#"{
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
    }"#).expect("valid built-in schema"))
}

fn element_string_schema() -> &'static Value {
    static VALUE: OnceLock<Value> = OnceLock::new();
    VALUE.get_or_init(|| serde_json::from_str::<Value>(r#"{
        "$schema": "http://json-schema.org/draft-07/schema#",
        "title": "HarmonyOS resource string.json",
        "type": "object",
        "additionalProperties": false,
        "required": ["string"],
        "properties": {
            "string": {
                "type": "array",
                "description": "String resources.",
                "items": {
                    "type": "object",
                    "additionalProperties": false,
                    "required": ["name", "value"],
                    "properties": {
                        "name": {"type": "string", "description": "Resource name.", "pattern": "^[A-Za-z_][A-Za-z0-9_]*$"},
                        "value": {"type": "string", "description": "String value or another $string reference."},
                        "comment": {"type": "string", "description": "Optional resource comment."}
                    }
                }
            }
        }
    }"#).expect("valid built-in schema"))
}

fn element_color_schema() -> &'static Value {
    static VALUE: OnceLock<Value> = OnceLock::new();
    VALUE.get_or_init(|| serde_json::from_str::<Value>(r#"{
        "$schema": "http://json-schema.org/draft-07/schema#",
        "title": "HarmonyOS resource color.json",
        "type": "object",
        "additionalProperties": false,
        "required": ["color"],
        "properties": {
            "color": {
                "type": "array",
                "description": "Color resources.",
                "items": {
                    "type": "object",
                    "additionalProperties": false,
                    "required": ["name", "value"],
                    "properties": {
                        "name": {"type": "string", "description": "Resource name.", "pattern": "^[A-Za-z_][A-Za-z0-9_]*$"},
                        "value": {"type": "string", "description": "Color value such as #RRGGBB, #AARRGGBB or $color reference.", "pattern": "^(#[0-9A-Fa-f]{6}|#[0-9A-Fa-f]{8}|\\$color:.+|start_window_background|auto)$"},
                        "comment": {"type": "string", "description": "Optional resource comment."}
                    }
                }
            }
        }
    }"#).expect("valid built-in schema"))
}

fn element_float_schema() -> &'static Value {
    static VALUE: OnceLock<Value> = OnceLock::new();
    VALUE.get_or_init(|| serde_json::from_str::<Value>(r#"{
        "$schema": "http://json-schema.org/draft-07/schema#",
        "title": "HarmonyOS resource float.json",
        "type": "object",
        "additionalProperties": false,
        "required": ["float"],
        "properties": {
            "float": {
                "type": "array",
                "description": "Float resources.",
                "items": {
                    "type": "object",
                    "additionalProperties": false,
                    "required": ["name", "value"],
                    "properties": {
                        "name": {"type": "string", "description": "Resource name.", "pattern": "^[A-Za-z_][A-Za-z0-9_]*$"},
                        "value": {"type": ["number", "string"], "description": "Float value with optional unit suffix such as 12vp or 16fp."},
                        "comment": {"type": "string", "description": "Optional resource comment."}
                    }
                }
            }
        }
    }"#).expect("valid built-in schema"))
}

fn element_plural_schema() -> &'static Value {
    static VALUE: OnceLock<Value> = OnceLock::new();
    VALUE.get_or_init(|| serde_json::from_str::<Value>(r#"{
        "$schema": "http://json-schema.org/draft-07/schema#",
        "title": "HarmonyOS resource plural.json",
        "type": "object",
        "additionalProperties": false,
        "required": ["plural"],
        "properties": {
            "plural": {
                "type": "array",
                "description": "Plural resources.",
                "items": {
                    "type": "object",
                    "additionalProperties": false,
                    "required": ["name", "value"],
                    "properties": {
                        "name": {"type": "string", "description": "Resource name.", "pattern": "^[A-Za-z_][A-Za-z0-9_]*$"},
                        "value": {
                            "type": "array",
                            "description": "Quantity variants.",
                            "minItems": 1,
                            "items": {
                                "type": "object",
                                "additionalProperties": false,
                                "required": ["quantity", "value"],
                                "properties": {
                                    "quantity": {"type": "string", "description": "Plural category.", "enum": ["zero", "one", "two", "few", "many", "other"]},
                                    "value": {"type": "string", "description": "Localized plural string, may include %d placeholders."}
                                }
                            }
                        }
                    }
                }
            }
        }
    }"#).expect("valid built-in schema"))
}

fn mock_schema() -> &'static Value {
    static SCHEMA: OnceLock<Value> = OnceLock::new();
    SCHEMA.get_or_init(|| serde_json::json!({
        "type":"object", "title":"HarmonyOS mock-config.json5",
        "additionalProperties":{
            "type":"object","required":["source"],
            "properties":{"source":{"type":"string","minLength":1,"description":"Path to a mock implementation relative to this module."}}
        }
    }))
}

fn lock_schema() -> &'static Value {
    static SCHEMA: OnceLock<Value> = OnceLock::new();
    SCHEMA.get_or_init(|| serde_json::json!({
        "type":"object", "title":"OHPM oh-package-lock.json5",
        "properties":{
            "lockfileVersion":{"type":["string","integer"], "description":"Lock file format version."},
            "specifiers":{"type":"object","additionalProperties":{"type":"string"}},
            "settings":{"type":"object"},
            "packages":{"type":"object","additionalProperties":{
                "type":"object","properties":{
                    "name":{"type":"string"},"version":{"type":"string"},
                    "integrity":{"type":"string"},"resolved":{"type":"string"},
                    "dependencies":{"type":"object"},"devDependencies":{"type":"object"}
                }
            }}
        }
    }))
}
