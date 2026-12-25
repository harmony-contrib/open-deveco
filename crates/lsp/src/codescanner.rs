//! Built-in CodeScanner static rules for ArkTS/HarmonyOS projects.
//!
//! Everything here is pure Rust and works without DevEco Studio or an SDK.
//! External SDK tools are represented only through the
//! `open_deveco_core::ExternalCodeScanner` boundary.
use crate::{
    LspManager, scan_support,
    scan_support::{Lines, Module},
};
use globset::{Glob, GlobSet, GlobSetBuilder};
use open_deveco_core::{
    CodeScanRequest, CodeScanRisk, CodeScannerAvailability, CodeScannerCategory,
    CodeScannerFinding, CodeScannerFix, CodeScannerFormat, CodeScannerReport, CoreError,
    CoreResult, LanguageId,
};
use oxc_allocator::Allocator;
use oxc_ast::{AstKind, ast::*};
use oxc_parser::{ParseOptions, Parser};
use oxc_semantic::{IsGlobalReference, SemanticBuilder};
use oxc_span::{GetSpan, Span};
use std::{
    collections::{BTreeSet, HashSet},
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
    time::Instant,
};
use walkdir::WalkDir;

struct Excludes {
    prefixes: Vec<String>,
    globs: GlobSet,
}

impl Excludes {
    fn new(patterns: &[String]) -> Self {
        let mut prefixes = Vec::new();
        let mut builder = GlobSetBuilder::new();
        for raw in patterns {
            let pattern = raw.trim().trim_start_matches("./").replace('\\', "/");
            if pattern.is_empty() {
                continue;
            }
            if pattern.contains(['*', '?', '[', '{']) {
                if let Ok(glob) = Glob::new(&pattern) {
                    builder.add(glob);
                }
            } else {
                prefixes.push(pattern);
            }
        }
        Self {
            prefixes,
            globs: builder.build().unwrap_or_else(|_| GlobSet::empty()),
        }
    }

    fn matches(&self, relative: &str) -> bool {
        self.prefixes.iter().any(|prefix| {
            relative == prefix
                || relative
                    .strip_prefix(prefix)
                    .is_some_and(|rest| rest.starts_with('/'))
        }) || self.globs.is_match(relative)
    }
}

struct PrivacyApi {
    objects: &'static [&'static str],
    member: &'static str,
    rule: &'static str,
    risk: CodeScanRisk,
    title: &'static str,
    message: &'static str,
    permissions: &'static [&'static str],
    reference: &'static str,
}

const PASTEBOARD: &[&str] = &["ohos.permission.READ_PASTEBOARD"];
const LOCATION: &[&str] = &[
    "ohos.permission.LOCATION",
    "ohos.permission.APPROXIMATELY_LOCATION",
];
const CONTACTS: &[&str] = &["ohos.permission.READ_CONTACTS"];
const CALENDAR: &[&str] = &["ohos.permission.READ_CALENDAR"];
const CAMERA: &[&str] = &["ohos.permission.CAMERA"];
const MICROPHONE: &[&str] = &["ohos.permission.MICROPHONE"];
const PHOTOS: &[&str] = &["ohos.permission.READ_IMAGEVIDEO"];
const CALL: &[&str] = &["ohos.permission.PLACE_CALL"];
const BLUETOOTH: &[&str] = &["ohos.permission.ACCESS_BLUETOOTH"];
const WIFI: &[&str] = &["ohos.permission.GET_WIFI_INFO"];

const PRIVACY_APIS: &[PrivacyApi] = &[
    PrivacyApi {
        objects: &["pasteboard"],
        member: "getSystemPasteboard",
        rule: "privacy/clipboard-access",
        risk: CodeScanRisk::High,
        title: "Clipboard access",
        message: "Reads or writes the system clipboard, which can contain personal data.",
        permissions: PASTEBOARD,
        reference: "CWE-200",
    },
    PrivacyApi {
        objects: &["pasteboard"],
        member: "getData",
        rule: "privacy/clipboard-access",
        risk: CodeScanRisk::High,
        title: "Clipboard access",
        message: "Reads system clipboard content. Review the privacy purpose and user consent.",
        permissions: PASTEBOARD,
        reference: "CWE-200",
    },
    PrivacyApi {
        objects: &["geoLocationManager", "location"],
        member: "getCurrentLocation",
        rule: "privacy/location-access",
        risk: CodeScanRisk::High,
        title: "Location collection",
        message: "Collects the device location. Declare permissions and explain the purpose.",
        permissions: LOCATION,
        reference: "CWE-200",
    },
    PrivacyApi {
        objects: &["geoLocationManager", "location"],
        member: "getLastLocation",
        rule: "privacy/location-access",
        risk: CodeScanRisk::High,
        title: "Location collection",
        message: "Reads the last known location. Audit retention and sharing of location data.",
        permissions: LOCATION,
        reference: "CWE-200",
    },
    PrivacyApi {
        objects: &["geoLocationManager", "location"],
        member: "on",
        rule: "privacy/location-access",
        risk: CodeScanRisk::High,
        title: "Location tracking",
        message: "Subscribes to continuous location updates. Stop tracking when no longer needed.",
        permissions: LOCATION,
        reference: "CWE-200",
    },
    PrivacyApi {
        objects: &["contact", "contacts"],
        member: "selectContacts",
        rule: "privacy/contacts-access",
        risk: CodeScanRisk::High,
        title: "Contacts access",
        message: "Reads user contacts. Minimize collection and disclose the purpose.",
        permissions: CONTACTS,
        reference: "CWE-200",
    },
    PrivacyApi {
        objects: &["contact", "contacts"],
        member: "queryContacts",
        rule: "privacy/contacts-access",
        risk: CodeScanRisk::High,
        title: "Contacts access",
        message: "Queries user contacts. Avoid uploading raw contacts data.",
        permissions: CONTACTS,
        reference: "CWE-200",
    },
    PrivacyApi {
        objects: &["calendarManager"],
        member: "getCalendarManager",
        rule: "privacy/calendar-access",
        risk: CodeScanRisk::Medium,
        title: "Calendar access",
        message: "Accesses user calendar data. Check permissions and data minimization.",
        permissions: CALENDAR,
        reference: "CWE-200",
    },
    PrivacyApi {
        objects: &["camera"],
        member: "getCameraManager",
        rule: "privacy/camera-access",
        risk: CodeScanRisk::Medium,
        title: "Camera access",
        message: "Opens the camera. Request permission at the point of use.",
        permissions: CAMERA,
        reference: "CWE-200",
    },
    PrivacyApi {
        objects: &["audio"],
        member: "createAudioCapturer",
        rule: "privacy/microphone-access",
        risk: CodeScanRisk::High,
        title: "Microphone capture",
        message: "Creates an audio capturer. Show an indicator and request microphone permission.",
        permissions: MICROPHONE,
        reference: "CWE-200",
    },
    PrivacyApi {
        objects: &["photoAccessHelper", "mediaLibrary"],
        member: "getPhotoAccessHelper",
        rule: "privacy/media-access",
        risk: CodeScanRisk::High,
        title: "Photos access",
        message: "Accesses the photo library. Use a system picker when possible.",
        permissions: PHOTOS,
        reference: "CWE-200",
    },
    PrivacyApi {
        objects: &["photoAccessHelper", "mediaLibrary"],
        member: "getAssets",
        rule: "privacy/media-access",
        risk: CodeScanRisk::High,
        title: "Photos access",
        message: "Enumerates media assets. Avoid broad library scans.",
        permissions: PHOTOS,
        reference: "CWE-200",
    },
    PrivacyApi {
        objects: &["userFileManager"],
        member: "getUserFileManager",
        rule: "privacy/media-access",
        risk: CodeScanRisk::Medium,
        title: "User files access",
        message: "Accesses user files. Restrict selection to what the feature needs.",
        permissions: PHOTOS,
        reference: "CWE-200",
    },
    PrivacyApi {
        objects: &["call", "callManager"],
        member: "makeCall",
        rule: "privacy/call-access",
        risk: CodeScanRisk::High,
        title: "Phone call",
        message: "Places a phone call. Confirm explicit user intent.",
        permissions: CALL,
        reference: "CWE-200",
    },
    PrivacyApi {
        objects: &["bluetooth"],
        member: "startBluetoothDiscovery",
        rule: "privacy/bluetooth-scan",
        risk: CodeScanRisk::Medium,
        title: "Bluetooth discovery",
        message: "Scans nearby Bluetooth devices, which may reveal location information.",
        permissions: BLUETOOTH,
        reference: "CWE-200",
    },
    PrivacyApi {
        objects: &["wifiManager"],
        member: "getScanInfoList",
        rule: "privacy/wifi-scan",
        risk: CodeScanRisk::Medium,
        title: "Wi-Fi scan",
        message: "Reads nearby Wi-Fi scan results. Limit collection and retention.",
        permissions: WIFI,
        reference: "CWE-200",
    },
];

const DEVICE_ID_PROPERTIES: &[&str] = &[
    "udid",
    "odid",
    "serial",
    "deviceId",
    "oaid",
    "getUdid",
    "getSerial",
];

const DEPRECATED_IMPORTS: &[&str] = &[
    "@ohos.fileio",
    "@ohos.router",
    "@ohos.multimedia.mediaLibrary",
];

const SECRET_KEYS: &[&str] = &[
    "password",
    "passwd",
    "secret",
    "apikey",
    "api_key",
    "appsecret",
    "app_secret",
    "accesstoken",
    "access_token",
    "auth_token",
    "authtoken",
    "clientsecret",
    "client_secret",
    "privatekey",
    "private_key",
    "secretkey",
    "secret_key",
    "token",
    "db_password",
];

fn secret_key(key: &str) -> bool {
    let lower = key.to_ascii_lowercase();
    SECRET_KEYS.contains(&lower.as_str()) || lower.ends_with("_secret") || lower.ends_with("_token")
}

fn insecure_algorithm(algorithm: &str) -> Option<&'static str> {
    let upper = algorithm.to_ascii_uppercase();
    for part in upper.split(['|', '-', '_', '/']) {
        match part {
            "MD5" => return Some("MD5"),
            "SHA1" => return Some("SHA-1"),
            "DES" | "3DES" => return Some("DES/3DES"),
            "RC4" => return Some("RC4"),
            "ECB" => return Some("ECB"),
            _ => {}
        }
    }
    None
}

fn is_local_http(url: &str) -> bool {
    let lower = url.to_ascii_lowercase();
    lower.starts_with("http://localhost")
        || lower.starts_with("http://127.0.0.1")
        || lower.starts_with("http://www.w3.org/")
        || lower.starts_with("http://schemas.")
}

struct Draft {
    rule: String,
    category: CodeScannerCategory,
    risk: CodeScanRisk,
    title: String,
    message: String,
    file: PathBuf,
    line: usize,
    column: usize,
    end_line: usize,
    end_column: usize,
    module: Option<String>,
    snippet: String,
    fix: Option<CodeScannerFix>,
    reference: Option<String>,
}

struct FileScan<'a> {
    path: &'a Path,
    module: Option<&'a str>,
    source: &'a str,
    lines: Lines<'a>,
    drafts: Vec<Draft>,
    categories: &'a [CodeScannerCategory],
}

impl<'a> FileScan<'a> {
    fn new(
        path: &'a Path,
        module: Option<&'a str>,
        source: &'a str,
        categories: &'a [CodeScannerCategory],
    ) -> Self {
        Self {
            path,
            module,
            source,
            lines: Lines::new(source),
            drafts: Vec::new(),
            categories,
        }
    }

    fn enabled(&self, category: CodeScannerCategory) -> bool {
        self.categories.is_empty() || self.categories.contains(&category)
    }

    #[allow(clippy::too_many_arguments)]
    fn emit(
        &mut self,
        span: Span,
        rule: &str,
        category: CodeScannerCategory,
        risk: CodeScanRisk,
        title: &str,
        message: impl Into<String>,
        reference: Option<&str>,
        fix: Option<CodeScannerFix>,
    ) {
        if !self.enabled(category) {
            return;
        }
        let (line, column) = self.lines.position(span.start as usize);
        let (end_line, end_column) = self.lines.position(span.end as usize);
        self.drafts.push(Draft {
            rule: rule.into(),
            category,
            risk,
            title: title.into(),
            message: message.into(),
            file: self.path.to_path_buf(),
            line,
            column,
            end_line,
            end_column,
            module: self.module.map(str::to_owned),
            snippet: self.lines.snippet(line),
            fix,
            reference: reference.map(str::to_owned),
        });
    }

    fn require_permission(
        &mut self,
        span: Span,
        api: &str,
        permissions: &[&'static str],
        declared: Option<&BTreeSet<String>>,
    ) {
        if permissions.is_empty() {
            return;
        }
        let Some(declared) = declared else {
            return;
        };
        if permissions.iter().any(|name| declared.contains(*name)) {
            return;
        }
        let required = permissions.join(" or ");
        self.emit(
            span,
            "api/undeclared-permission",
            CodeScannerCategory::ApiCompliance,
            CodeScanRisk::High,
            "Permission not declared",
            format!("Calling {api} requires {required} in module.json5."),
            Some("CWE-862"),
            None,
        );
    }

    fn fix_range(
        &self,
        start: usize,
        end: usize,
        replacement: &str,
        title: &str,
        auto: bool,
    ) -> CodeScannerFix {
        let (start_line, start_column) = self.lines.position(start);
        let (end_line, end_column) = self.lines.position(end);
        CodeScannerFix {
            title: title.into(),
            start_line,
            start_column,
            end_line,
            end_column,
            replacement: replacement.into(),
            automatic: auto,
        }
    }

    fn check_named_secret(&mut self, name: &str, value: Option<&Expression<'_>>, span: Span) {
        if !secret_key(name) {
            return;
        }
        let Some(value) = value.and_then(|value| literal_value(value, self.source)) else {
            return;
        };
        if value.trim().is_empty() || value.starts_with("$r(") {
            return;
        }
        self.emit(
            span,
            "security/hardcoded-secret",
            CodeScannerCategory::Security,
            CodeScanRisk::Critical,
            "Hardcoded credential",
            format!("The value assigned to '{name}' looks like a hardcoded secret."),
            Some("CWE-798"),
            None,
        );
    }

    fn check_http(&mut self, literal: &StringLiteral<'_>) {
        let Some(value) = literal.value.as_str() else {
            return;
        };
        if !value.to_ascii_lowercase().starts_with("http://") || is_local_http(value) {
            return;
        }
        let raw = literal.span.source_text(self.source);
        let Some(offset) = raw.to_ascii_lowercase().find("http://") else {
            return;
        };
        let start = literal.span.start as usize + offset;
        let fix = self.fix_range(start, start + 7, "https://", "Use HTTPS", true);
        self.emit(
            literal.span,
            "security/plaintext-http",
            CodeScannerCategory::Security,
            CodeScanRisk::High,
            "Plaintext HTTP endpoint",
            format!("Use HTTPS instead of plaintext HTTP: {value}"),
            Some("CWE-319"),
            Some(fix),
        );
    }

    fn check_call(
        &mut self,
        call: &CallExpression<'_>,
        declared: Option<&BTreeSet<String>>,
        scoping: &oxc_semantic::Scoping,
    ) {
        let callee = &call.callee;
        if callee.is_specific_id("eval") && callee.is_global_reference(scoping) {
            self.emit(
                callee.span(),
                "security/dynamic-code-execution",
                CodeScannerCategory::Security,
                CodeScanRisk::High,
                "Dynamic code execution",
                "Avoid eval(); execute fixed logic instead.",
                Some("CWE-95"),
                None,
            );
        }
        if let Expression::StaticMemberExpression(member) = callee {
            let prop = member.property.name.as_str();
            let object = match &member.object {
                Expression::Identifier(id) => Some(id.name.as_str()),
                _ => None,
            };
            if prop == "eval" && object == Some("window") {
                self.emit(
                    callee.span(),
                    "security/dynamic-code-execution",
                    CodeScannerCategory::Security,
                    CodeScanRisk::High,
                    "Dynamic code execution",
                    "Avoid window.eval(); execute fixed logic instead.",
                    Some("CWE-95"),
                    None,
                );
            }
            if let Some(object) = object {
                for api in PRIVACY_APIS {
                    if api.objects.contains(&object) && api.member == prop {
                        let name = format!("{object}.{prop}");
                        self.emit(
                            callee.span(),
                            api.rule,
                            CodeScannerCategory::PrivacyCompliance,
                            api.risk,
                            api.title,
                            api.message,
                            Some(api.reference),
                            None,
                        );
                        self.require_permission(callee.span(), &name, api.permissions, declared);
                    }
                }
            }
            if matches!(
                prop,
                "createMd"
                    | "createHash"
                    | "createCipher"
                    | "createMac"
                    | "createSign"
                    | "createVerify"
                    | "digest"
            ) && let Some(algorithm) = call
                .arguments
                .iter()
                .filter_map(Argument::as_expression)
                .filter_map(|expr| match expr {
                    Expression::StringLiteral(literal) => literal.value.as_str(),
                    _ => None,
                })
                .find_map(insecure_algorithm)
            {
                self.emit(
                    callee.span(),
                    "security/insecure-crypto",
                    CodeScannerCategory::Security,
                    CodeScanRisk::High,
                    "Insecure cryptographic algorithm",
                    format!("Replace deprecated or insecure algorithm {algorithm} with a modern primitive."),
                    Some("CWE-327"),
                    None,
                );
            }
            if prop == "registerJavaScriptProxy" || prop == "javaScriptProxy" {
                self.emit(
                    callee.span(),
                    "security/unsafe-webview-bridge",
                    CodeScannerCategory::Security,
                    CodeScanRisk::High,
                    "WebView JavaScript bridge",
                    "Registering a JavaScript bridge exposes native methods to web content.",
                    Some("CWE-749"),
                    None,
                );
            }
            if prop == "javaScriptAccess"
                && let Some(Argument::BooleanLiteral(enabled)) = call.arguments.first()
                && enabled.value
            {
                let fix = self.fix_range(
                    enabled.span.start as usize,
                    enabled.span.end as usize,
                    "false",
                    "Disable JavaScript access",
                    false,
                );
                self.emit(
                    callee.span(),
                    "security/webview-javascript-access",
                    CodeScannerCategory::Security,
                    CodeScanRisk::Medium,
                    "WebView JavaScript enabled",
                    "Disable JavaScript access unless the page strictly requires it.",
                    Some("CWE-749"),
                    Some(fix),
                );
            }
            if prop == "setWebDebuggingAccess"
                && let Some(Argument::BooleanLiteral(enabled)) = call.arguments.first()
                && enabled.value
            {
                let fix = self.fix_range(
                    enabled.span.start as usize,
                    enabled.span.end as usize,
                    "false",
                    "Disable WebView debugging",
                    true,
                );
                self.emit(
                    callee.span(),
                    "security/webview-debugging",
                    CodeScannerCategory::Security,
                    CodeScanRisk::Medium,
                    "WebView debugging enabled",
                    "Disable WebView debugging for release builds.",
                    Some("CWE-489"),
                    Some(fix),
                );
            }
            if object == Some("router") && matches!(prop, "push" | "replace") {
                self.emit(
                    callee.span(),
                    "api/deprecated-api",
                    CodeScannerCategory::ApiCompliance,
                    CodeScanRisk::Low,
                    "Deprecated router API",
                    "Prefer router.pushUrl()/replaceUrl() or Navigation/NavPathStack.",
                    Some("HarmonyOS API compatibility"),
                    None,
                );
            }
        }
    }

    fn ast(&mut self, declared: Option<&BTreeSet<String>>) {
        let Some(kind) = LanguageId::builtin(self.path) else {
            return;
        };
        if !matches!(kind, LanguageId::ArkTs | LanguageId::TypeScript) {
            return;
        }
        let allocator = Allocator::default();
        let parsed = Parser::new(
            &allocator,
            self.source,
            crate::oxc_engine::source_type(self.path, kind),
        )
        .with_options(ParseOptions {
            parse_regular_expression: true,
            ..Default::default()
        })
        .parse();
        if parsed.fatal_error {
            return;
        }
        let semantic = SemanticBuilder::new()
            .with_build_nodes(true)
            .build(&parsed.program)
            .semantic;
        let scoping = semantic.scoping();
        for node in semantic.nodes().iter() {
            match node.kind() {
                AstKind::ImportDeclaration(import) => {
                    let Some(spec) = import.source.value.as_str() else {
                        continue;
                    };
                    if DEPRECATED_IMPORTS.contains(&spec) {
                        self.emit(
                            import.source.span,
                            "api/deprecated-api",
                            CodeScannerCategory::ApiCompliance,
                            CodeScanRisk::Medium,
                            "Deprecated HarmonyOS API",
                            format!("Replace deprecated module import '{spec}' with the current kit API."),
                            Some("HarmonyOS API compatibility"),
                            None,
                        );
                    }
                }
                AstKind::CallExpression(call) => self.check_call(call, declared, scoping),
                AstKind::StaticMemberExpression(member) => {
                    if let Expression::Identifier(object) = &member.object
                        && object.name.as_str() == "deviceInfo"
                        && DEVICE_ID_PROPERTIES.contains(&member.property.name.as_str())
                    {
                        self.emit(
                            member.property.span,
                            "privacy/device-identifier",
                            CodeScannerCategory::PrivacyCompliance,
                            CodeScanRisk::High,
                            "Device identifier access",
                            format!(
                                "Reading deviceInfo.{} may identify a user device. Avoid persistent tracking.",
                                member.property.name
                            ),
                            Some("CWE-200"),
                            None,
                        );
                    }
                }
                AstKind::StringLiteral(literal) => self.check_http(literal),
                AstKind::ObjectProperty(property) if !property.computed => {
                    let key_name = property
                        .key
                        .static_name()
                        .and_then(|name| name.into_cow_str());
                    if let Some(key_name) = key_name
                        && secret_key(&key_name)
                        && let Some(value) = literal_value(&property.value, self.source)
                        && !value.trim().is_empty()
                        && !value.starts_with("$r(")
                    {
                        let span = property.key.span();
                        let name = key_name.into_owned();
                        self.emit(
                            span,
                            "security/hardcoded-secret",
                            CodeScannerCategory::Security,
                            CodeScanRisk::Critical,
                            "Hardcoded credential",
                            format!(
                                "The value assigned to '{name}' looks like a hardcoded secret."
                            ),
                            Some("CWE-798"),
                            None,
                        );
                    }
                    if property.key.is_specific_static_name("rejectUnauthorized")
                        && let Expression::BooleanLiteral(enabled) = &property.value
                        && !enabled.value
                    {
                        let fix = self.fix_range(
                            enabled.span.start as usize,
                            enabled.span.end as usize,
                            "true",
                            "Enable TLS certificate verification",
                            true,
                        );
                        self.emit(
                            property.key.span(),
                            "security/tls-verification-bypass",
                            CodeScannerCategory::Security,
                            CodeScanRisk::High,
                            "TLS verification disabled",
                            "Verify the server certificate before connecting.",
                            Some("CWE-295"),
                            Some(fix),
                        );
                    }
                }
                AstKind::PropertyDefinition(property) if !property.computed => {
                    if let Some(key) = property
                        .key
                        .static_name()
                        .and_then(|name| name.into_cow_str())
                    {
                        self.check_named_secret(&key, property.value.as_ref(), property.key.span());
                    }
                }
                AstKind::VariableDeclarator(decl) => {
                    if let Some(id) = decl.id.get_binding_identifier() {
                        self.check_named_secret(id.name.as_str(), decl.init.as_ref(), id.span);
                    }
                }
                AstKind::AssignmentExpression(assignment) => {
                    if let AssignmentTarget::StaticMemberExpression(member) = &assignment.left
                        && secret_key(member.property.name.as_str())
                        && let Some(value) = literal_value(&assignment.right, self.source)
                        && !value.trim().is_empty()
                    {
                        self.emit(
                            member.property.span,
                            "security/hardcoded-secret",
                            CodeScannerCategory::Security,
                            CodeScanRisk::Critical,
                            "Hardcoded credential",
                            format!(
                                "The value assigned to '{}' looks like a hardcoded secret.",
                                member.property.name
                            ),
                            Some("CWE-798"),
                            None,
                        );
                    }
                }
                AstKind::NewExpression(expression)
                    if expression.callee.is_specific_id("Function")
                        && expression.callee.is_global_reference(scoping) =>
                {
                    self.emit(
                        expression.span,
                        "security/dynamic-code-execution",
                        CodeScannerCategory::Security,
                        CodeScanRisk::High,
                        "Dynamic code execution",
                        "Avoid constructing functions from strings.",
                        Some("CWE-95"),
                        None,
                    );
                }
                _ => {}
            }
        }
    }
}

fn literal_value<'a>(expr: &'a Expression<'_>, source: &'a str) -> Option<&'a str> {
    match expr {
        Expression::StringLiteral(value) => value.value.as_str(),
        Expression::TemplateLiteral(value) if value.expressions.is_empty() => {
            let raw = value.span.source_text(source);
            raw.strip_prefix('`').and_then(|raw| raw.strip_suffix('`'))
        }
        _ => None,
    }
}

fn scan_native(scan: &mut FileScan<'_>) {
    if !scan.enabled(CodeScannerCategory::Security) {
        return;
    }
    for (index, line) in scan.source.lines().enumerate() {
        let line_number = index + 1;
        let lower = line.to_ascii_lowercase();
        if let Some(offset) = lower.find("http://") {
            let url_start = offset;
            let rest = &line[url_start..];
            if !is_local_http(rest.trim_start_matches(['"', '\''])) && !lower.contains("w3.org") {
                let column = line[..url_start].chars().count() + 1;
                let end_column = column + 7;
                scan.drafts.push(Draft {
                    rule: "security/plaintext-http".into(),
                    category: CodeScannerCategory::Security,
                    risk: CodeScanRisk::High,
                    title: "Plaintext HTTP endpoint".into(),
                    message: "Use HTTPS instead of plaintext HTTP.".into(),
                    file: scan.path.to_path_buf(),
                    line: line_number,
                    column,
                    end_line: line_number,
                    end_column,
                    module: scan.module.map(str::to_owned),
                    snippet: line.trim().chars().take(200).collect(),
                    fix: Some(CodeScannerFix {
                        title: "Use HTTPS".into(),
                        start_line: line_number,
                        start_column: column,
                        end_line: line_number,
                        end_column,
                        replacement: "https://".into(),
                        automatic: true,
                    }),
                    reference: Some("CWE-319".into()),
                });
            }
        }
    }
}

fn collect_permissions(
    module: &Module,
    profile_path: Option<&Path>,
    text: Option<&str>,
    lines: Option<&Lines<'_>>,
    out: &mut Vec<Draft>,
) -> Option<BTreeSet<String>> {
    let value = text.and_then(|text| json5::from_str::<serde_json::Value>(text).ok())?;
    let mut declared = BTreeSet::new();
    let items = value["module"]["requestPermissions"].as_array();
    for item in items.into_iter().flatten() {
        let Some(name) = item["name"].as_str() else {
            continue;
        };
        declared.insert(name.to_owned());
        let missing_reason = item["reason"]
            .as_str()
            .is_none_or(|reason| reason.trim().is_empty());
        let missing_scene = item["usedScene"]
            .as_object()
            .is_none_or(|scene| scene.is_empty());
        if missing_reason || missing_scene {
            let line = lines
                .zip(profile_path)
                .map_or(1, |(lines, _)| lines.find_line(name));
            let file = profile_path
                .map(Path::to_path_buf)
                .unwrap_or_else(|| module.root.join("src/main/module.json5"));
            let snippet = lines
                .map(|lines| lines.snippet(line))
                .unwrap_or_else(|| text.unwrap_or_default().trim().to_owned());
            out.push(Draft {
                rule: "api/missing-permission-reason".into(),
                category: CodeScannerCategory::ApiCompliance,
                risk: CodeScanRisk::Medium,
                title: "Permission reason missing".into(),
                message: format!(
                    "Permission {name} must declare a user-facing reason and usedScene."
                ),
                file,
                line,
                column: 1,
                end_line: line,
                end_column: 1,
                module: Some(module.name.clone()),
                snippet,
                fix: None,
                reference: Some("HarmonyOS privacy compliance".into()),
            });
        }
    }
    Some(declared)
}

pub(crate) fn status(manager: &LspManager) -> CodeScannerAvailability {
    let sdk_root = manager.sdk_root_snapshot();
    let sdk_available = sdk_root.is_some();
    let external_tool = ["OPEN_DEVECO_CODESCANNER", "CODESCANNER_CLI"]
        .into_iter()
        .find_map(std::env::var_os)
        .map(PathBuf::from)
        .filter(|path| path.is_file());
    let mut warnings = Vec::new();
    if !sdk_available {
        warnings.push(
            "HarmonyOS SDK is not configured. API compliance checks use built-in rules only."
                .into(),
        );
    }
    CodeScannerAvailability {
        builtin_available: true,
        sdk_available,
        sdk_root,
        external_available: external_tool.is_some(),
        external_tool,
        warnings,
    }
}

pub(crate) fn scan(
    manager: &LspManager,
    request: &CodeScanRequest,
    cancel: &AtomicBool,
) -> CoreResult<CodeScannerReport> {
    let root = &request.root;
    if !root.is_dir() {
        return Err(CoreError::InvalidInput(format!(
            "Not a project directory: {}",
            root.display()
        )));
    }
    let started = Instant::now();
    let modules = scan_support::discover_modules(root);
    let selected_modules = &request.config.modules;
    let excludes = Excludes::new(&request.config.exclude);
    let mut drafts = Vec::new();
    let mut scanned_files = 0usize;
    let mut warnings = Vec::new();
    if manager.sdk_root_snapshot().is_none() {
        warnings.push(
            "HarmonyOS SDK is not configured. API compliance checks use built-in rules only."
                .into(),
        );
    }

    for module in &modules {
        if !selected_modules.is_empty() && !selected_modules.contains(&module.name) {
            continue;
        }
        if cancel.load(Ordering::Acquire) {
            return Err(CoreError::ProcessFailed("CodeScanner cancelled".into()));
        }
        let profile = scan_support::module_profile(&module.root);
        let profile_text = profile.as_ref().map(|(_, text, _)| text.as_str());
        let lines = profile_text.map(Lines::new);
        let declared = collect_permissions(
            module,
            profile.as_ref().map(|(path, _, _)| path.as_path()),
            profile_text,
            lines.as_ref(),
            &mut drafts,
        );
        for entry in WalkDir::new(&module.root)
            .sort_by_file_name()
            .into_iter()
            .filter_entry(|entry| {
                entry.depth() == 0
                    || !entry.file_type().is_dir()
                    || entry
                        .file_name()
                        .to_str()
                        .is_none_or(|name| !scan_support::default_ignored_dir(name))
            })
            .flatten()
        {
            if cancel.load(Ordering::Acquire) {
                return Err(CoreError::ProcessFailed("CodeScanner cancelled".into()));
            }
            if !entry.file_type().is_file() {
                continue;
            }
            let path = entry.path();
            let Ok(relative) = path.strip_prefix(root) else {
                continue;
            };
            let relative = scan_support::relative_text(relative);
            if excludes.matches(&relative) {
                continue;
            }
            let Some(kind) = LanguageId::builtin(path) else {
                continue;
            };
            let native = kind == LanguageId::Cpp;
            if native && !request.config.include_native {
                continue;
            }
            if !native && !matches!(kind, LanguageId::ArkTs | LanguageId::TypeScript) {
                continue;
            }
            let Some(source) = scan_support::read_source(manager, path) else {
                continue;
            };
            scanned_files += 1;
            if native {
                let mut scan = FileScan::new(
                    path,
                    Some(module.name.as_str()),
                    &source,
                    &request.config.categories,
                );
                scan_native(&mut scan);
                drafts.extend(scan.drafts);
            } else {
                let mut scan = FileScan::new(
                    path,
                    Some(module.name.as_str()),
                    &source,
                    &request.config.categories,
                );
                scan.ast(declared.as_ref());
                drafts.extend(scan.drafts);
            }
        }
    }

    if selected_modules.is_empty() && modules.is_empty() {
        warnings.push("No HarmonyOS modules were detected; scanned project files only.".into());
    }
    let mut findings: Vec<CodeScannerFinding> = drafts
        .into_iter()
        .map(|draft| CodeScannerFinding {
            rule: draft.rule,
            category: draft.category,
            risk: draft.risk,
            title: draft.title,
            message: draft.message,
            file: draft.file,
            line: draft.line,
            column: draft.column,
            end_line: draft.end_line,
            end_column: draft.end_column,
            module: draft.module,
            snippet: draft.snippet,
            fix: draft.fix,
            reference: draft.reference,
            execution_trace: None,
        })
        .collect();
    findings.sort_by(|a, b| {
        (a.risk, a.category, &a.file, a.line, a.column, &a.rule)
            .cmp(&(b.risk, b.category, &b.file, b.line, b.column, &b.rule))
    });
    let mut seen = HashSet::new();
    findings
        .retain(|finding| seen.insert((finding.rule.clone(), finding.file.clone(), finding.line)));
    Ok(CodeScannerReport {
        root: root.to_path_buf(),
        engine: "built-in-static".into(),
        scanned_files,
        duration_ms: started.elapsed().as_millis() as u64,
        config: request.config.clone(),
        findings,
        warnings,
    })
}

pub(crate) fn render_report(
    root: &Path,
    report: &CodeScannerReport,
    format: CodeScannerFormat,
) -> CoreResult<String> {
    let mut portable = report.clone();
    portable.root = PathBuf::new();
    for finding in &mut portable.findings {
        if let Ok(relative) = finding.file.strip_prefix(root) {
            finding.file = relative.to_path_buf();
        }
        if let Some(trace) = finding.execution_trace.as_mut() {
            for step in &mut trace.steps {
                if let Ok(relative) = step.file.strip_prefix(root) {
                    step.file = relative.to_path_buf();
                }
            }
        }
    }
    match format {
        CodeScannerFormat::Json => serde_json::to_string_pretty(&portable)
            .map_err(|error| CoreError::Internal(error.to_string())),
        CodeScannerFormat::Sarif => render_sarif(&portable),
        CodeScannerFormat::Html => Ok(render_html(&portable)),
        CodeScannerFormat::Markdown => Ok(render_markdown(&portable)),
    }
}

fn path_text(path: &Path) -> String {
    scan_support::relative_text(path)
}

fn risk_level(risk: CodeScanRisk) -> &'static str {
    match risk {
        CodeScanRisk::Critical | CodeScanRisk::High => "error",
        CodeScanRisk::Medium => "warning",
        CodeScanRisk::Low => "note",
    }
}

fn render_sarif(report: &CodeScannerReport) -> CoreResult<String> {
    let mut rule_ids = BTreeSet::new();
    for finding in &report.findings {
        rule_ids.insert(finding.rule.clone());
    }
    let rules: Vec<_> = rule_ids
        .into_iter()
        .map(|id| serde_json::json!({ "id": id }))
        .collect();
    let results: Vec<_> = report
        .findings
        .iter()
        .map(|finding| {
            let mut result = serde_json::json!({
                "ruleId": finding.rule,
                "level": risk_level(finding.risk),
                "message": { "text": format!("{}: {}", finding.title, finding.message) },
                "locations": [{
                    "physicalLocation": {
                        "artifactLocation": { "uri": path_text(&finding.file) },
                        "region": {
                            "startLine": finding.line.max(1),
                            "startColumn": finding.column.max(1),
                            "endLine": finding.end_line.max(finding.line),
                            "endColumn": finding.end_column.max(finding.column)
                        }
                    }
                }],
                "properties": {
                    "category": finding.category.id(),
                    "risk": finding.risk.id(),
                    "module": finding.module,
                    "reference": finding.reference,
                    "snippet": finding.snippet,
                    "recommendedFix": finding.fix.as_ref().map(|fix| fix.title.clone())
                }
            });
            if let Some(trace) = finding.reported_trace() {
                let locations: Vec<_> = trace
                    .steps
                    .iter()
                    .map(|step| {
                        serde_json::json!({
                            "location": {
                                "physicalLocation": {
                                    "artifactLocation": { "uri": path_text(&step.file) },
                                    "region": {
                                        "startLine": step.line.max(1),
                                        "startColumn": step.column.max(1),
                                        "message": { "text": step.message }
                                    }
                                },
                                "message": { "text": step.message }
                            }
                        })
                    })
                    .collect();
                let mut flow = serde_json::Map::new();
                if let Some(message) = trace.message.as_deref().filter(|text| !text.is_empty()) {
                    flow.insert("message".into(), serde_json::json!({ "text": message }));
                }
                flow.insert(
                    "threadFlows".into(),
                    serde_json::json!([{ "locations": locations }]),
                );
                if let Some(object) = result.as_object_mut() {
                    object.insert(
                        "codeFlows".into(),
                        serde_json::json!([serde_json::Value::Object(flow)]),
                    );
                }
            }
            result
        })
        .collect();
    serde_json::to_string_pretty(&serde_json::json!({
        "$schema": "https://json.schemastore.org/sarif-2.1.0.json",
        "version": "2.1.0",
        "runs": [{
            "tool": {
                "driver": {
                    "name": "Open-DevEco CodeScanner",
                    "rules": rules
                }
            },
            "results": results
        }]
    }))
    .map_err(|error| CoreError::Internal(error.to_string()))
}

fn escape_html(value: &str) -> String {
    let mut out = String::new();
    for ch in value.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            '\0'..='\u{1f}' => out.push('\u{fffd}'),
            _ => out.push(ch),
        }
    }
    out
}

fn render_html(report: &CodeScannerReport) -> String {
    let mut out = String::from(
        "<!doctype html><meta charset=\"utf-8\"><title>CodeScanner Report</title>\
         <table><thead><tr><th>Risk</th><th>Category</th><th>Rule</th><th>Location</th>\
         <th>Message</th></tr></thead><tbody>",
    );
    for finding in &report.findings {
        out.push_str(&format!(
            "<tr><td>{}</td><td>{}</td><td>{}</td><td>{}:{}:{}</td><td>{}</td></tr>",
            escape_html(finding.risk.id()),
            escape_html(finding.category.id()),
            escape_html(&finding.rule),
            escape_html(&path_text(&finding.file)),
            finding.line,
            finding.column,
            escape_html(&finding.message),
        ));
    }
    out.push_str("</tbody></table>");
    out
}

fn render_markdown(report: &CodeScannerReport) -> String {
    let mut out = String::from("# CodeScanner Report\n\n");
    out.push_str(&format!(
        "Scanned {} files in {} ms. {} findings.\n\n",
        report.scanned_files,
        report.duration_ms,
        report.findings.len()
    ));
    for risk in CodeScanRisk::ALL {
        let rows: Vec<_> = report
            .findings
            .iter()
            .filter(|finding| finding.risk == risk)
            .collect();
        if rows.is_empty() {
            continue;
        }
        out.push_str(&format!("## {} ({})\n\n", risk.id(), rows.len()));
        for finding in rows {
            out.push_str(&format!(
                "- **{}** (`{}`, {}) — `{}:{}:{}` — {}\n",
                finding.title,
                finding.rule,
                finding.category.id(),
                path_text(&finding.file),
                finding.line,
                finding.column,
                finding.message.replace('\n', " "),
            ));
        }
        out.push('\n');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use open_deveco_core::{CodeScannerConfig, LspService};
    use std::{fs, sync::atomic::AtomicBool};

    fn fixture() -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_path_buf();
        fs::write(
            root.join("build-profile.json5"),
            "{ modules: [{ name: 'entry', srcPath: './entry' }] }",
        )
        .unwrap();
        let module = root.join("entry");
        fs::create_dir_all(module.join("src/main/ets/pages")).unwrap();
        fs::write(
            module.join("src/main/module.json5"),
            "{ module: { name: 'entry', type: 'entry', requestPermissions: [{ name: 'ohos.permission.CAMERA', reason: '$string:camera_reason', usedScene: { abilities: ['EntryAbility'], when: 'inuse' } }] } }",
        )
        .unwrap();
        fs::write(
            module.join("src/main/ets/pages/Index.ets"),
            r#"
import fileio from '@ohos.fileio';
const apiKey = 'super-secret-token';
const endpoint = 'http://example.com/api';
function copy() {
  const pb = pasteboard.getSystemPasteboard();
  pb.getData();
  cryptoFramework.createCipher('AES128|ECB|NoPadding');
  WebviewController.setWebDebuggingAccess(true);
  const deviceId = deviceInfo.udid;
}
"#,
        )
        .unwrap();
        (dir, root)
    }

    #[test]
    fn scans_privacy_security_and_api_rules_with_fixes() -> CoreResult<()> {
        let (_dir, root) = fixture();
        let lsp = LspManager::in_process();
        let report = lsp.scan_code(
            &CodeScanRequest {
                root: root.clone(),
                config: CodeScannerConfig::default(),
            },
            &AtomicBool::new(false),
        )?;
        let rules: BTreeSet<_> = report.findings.iter().map(|f| f.rule.as_str()).collect();
        for expected in [
            "privacy/clipboard-access",
            "privacy/device-identifier",
            "security/hardcoded-secret",
            "security/plaintext-http",
            "security/insecure-crypto",
            "security/webview-debugging",
            "api/deprecated-api",
        ] {
            assert!(rules.contains(expected), "missing {expected}: {rules:?}");
        }
        let http = report
            .findings
            .iter()
            .find(|f| f.rule == "security/plaintext-http")
            .unwrap();
        let fix = http.fix.as_ref().expect("http fix");
        assert!(fix.automatic);
        assert_eq!(fix.replacement, "https://");
        assert_eq!(http.module.as_deref(), Some("entry"));
        assert!(report.scanned_files >= 1);

        let status = lsp.code_scanner_status();
        assert!(status.builtin_available);
        Ok(())
    }

    #[test]
    fn respects_category_module_and_exclude_configuration() -> CoreResult<()> {
        let (_dir, root) = fixture();
        fs::create_dir_all(root.join("entry/src/main/ets/generated")).unwrap();
        fs::write(
            root.join("entry/src/main/ets/generated/Bad.ets"),
            "const key = 'http://ignored.example.com';\n",
        )
        .unwrap();
        let lsp = LspManager::in_process();
        let report = lsp.scan_code(
            &CodeScanRequest {
                root: root.clone(),
                config: CodeScannerConfig {
                    modules: vec!["entry".into()],
                    categories: vec![CodeScannerCategory::Security],
                    exclude: vec!["entry/src/main/ets/generated".into()],
                    include_native: false,
                },
            },
            &AtomicBool::new(false),
        )?;
        assert!(
            report
                .findings
                .iter()
                .all(|f| f.category == CodeScannerCategory::Security)
        );
        assert!(
            report
                .findings
                .iter()
                .all(|f| !f.file.to_string_lossy().contains("generated"))
        );
        let other = LspManager::in_process().scan_code(
            &CodeScanRequest {
                root,
                config: CodeScannerConfig {
                    modules: vec!["missing".into()],
                    ..Default::default()
                },
            },
            &AtomicBool::new(false),
        )?;
        assert!(other.findings.is_empty());
        Ok(())
    }

    #[test]
    fn reports_undeclared_permission_for_sensitive_api() -> CoreResult<()> {
        let (_dir, root) = fixture();
        let lsp = LspManager::in_process();
        let report = lsp.scan_code(
            &CodeScanRequest {
                root,
                config: CodeScannerConfig::default(),
            },
            &AtomicBool::new(false),
        )?;
        assert!(
            report
                .findings
                .iter()
                .any(|f| f.rule == "api/undeclared-permission")
        );
        Ok(())
    }

    #[test]
    fn exports_portable_reports_without_absolute_paths() -> CoreResult<()> {
        let (_dir, root) = fixture();
        let lsp = LspManager::in_process();
        let report = lsp.scan_code(
            &CodeScanRequest {
                root: root.clone(),
                config: CodeScannerConfig::default(),
            },
            &AtomicBool::new(false),
        )?;
        for format in CodeScannerFormat::ALL {
            let text = lsp.export_code_scan(&root, &report, format)?;
            assert!(
                !text.contains(root.to_string_lossy().as_ref()),
                "{format:?}"
            );
            if format == CodeScannerFormat::Sarif {
                let value: serde_json::Value = serde_json::from_str(&text).unwrap();
                assert_eq!(value["version"], "2.1.0");
            }
        }
        Ok(())
    }

    #[test]
    fn exports_engine_trace_steps_as_sarif_code_flows() -> CoreResult<()> {
        let (_dir, root) = fixture();
        let lsp = LspManager::in_process();
        let mut report = lsp.scan_code(
            &CodeScanRequest {
                root: root.clone(),
                config: CodeScannerConfig::default(),
            },
            &AtomicBool::new(false),
        )?;
        let index = report
            .findings
            .iter()
            .position(|finding| finding.rule == "security/plaintext-http")
            .expect("plaintext HTTP finding");
        let sink_file = report.findings[index].file.clone();
        let sink_line = report.findings[index].line;
        let sink_column = report.findings[index].column;
        report.findings[index].execution_trace = Some(open_deveco_core::CodeScannerTrace {
            message: Some("Reported call chain".into()),
            steps: vec![
                open_deveco_core::CodeScannerTraceStep {
                    message: "Source".into(),
                    file: root.join("entry/src/main/ets/pages/Source.ets"),
                    line: 12,
                    column: 3,
                },
                open_deveco_core::CodeScannerTraceStep {
                    message: "Sink".into(),
                    file: sink_file,
                    line: sink_line,
                    column: sink_column,
                },
            ],
        });
        let text = lsp.export_code_scan(&root, &report, CodeScannerFormat::Sarif)?;
        assert!(!text.contains(root.to_string_lossy().as_ref()));
        let value: serde_json::Value = serde_json::from_str(&text).unwrap();
        let result = value["runs"][0]["results"]
            .as_array()
            .unwrap()
            .iter()
            .find(|result| result["ruleId"] == "security/plaintext-http")
            .unwrap();
        assert_eq!(
            result["codeFlows"][0]["message"]["text"],
            "Reported call chain"
        );
        let locations = result["codeFlows"][0]["threadFlows"][0]["locations"]
            .as_array()
            .unwrap();
        assert_eq!(locations.len(), 2);
        assert_eq!(
            locations[0]["location"]["physicalLocation"]["artifactLocation"]["uri"],
            "entry/src/main/ets/pages/Source.ets"
        );
        assert_eq!(
            locations[1]["location"]["physicalLocation"]["region"]["message"]["text"],
            "Sink"
        );
        Ok(())
    }

    #[test]
    fn cancellation_returns_clear_error() {
        let (_dir, root) = fixture();
        let cancel = AtomicBool::new(true);
        let error = LspManager::in_process()
            .scan_code(
                &CodeScanRequest {
                    root,
                    config: CodeScannerConfig::default(),
                },
                &cancel,
            )
            .unwrap_err();
        assert!(error.to_string().contains("cancelled"));
    }
}
