//! AST-based compliance rules for `@security`, `@previewer`, and `@compatibility`.
use super::*;

const SENSITIVE_PROXY_OBJECTS: &[&str] = &[
    "auth",
    "token",
    "secret",
    "credential",
    "password",
    "storage",
    "preferences",
    "rdb",
    "db",
    "database",
    "fs",
    "fileio",
    "bridge",
    "context",
    "globalThis",
];

const SENSITIVE_PROXY_METHODS: &[&str] = &[
    "exec",
    "eval",
    "runscript",
    "read",
    "readtext",
    "readsync",
    "write",
    "writesync",
    "delete",
    "remove",
    "unlink",
    "gettoken",
    "getpassword",
    "getsecret",
    "getcookie",
];

const PRIVACY_CALLS: &[(&str, &str)] = &[
    ("pasteboard", "getSystemPasteboard"),
    ("pasteboard", "getData"),
    ("geoLocationManager", "getCurrentLocation"),
    ("geoLocationManager", "on"),
    ("camera", "getCameraManager"),
    ("contact", "selectContacts"),
    ("contact", "queryContacts"),
    ("calendarManager", "getCalendarManager"),
    ("call", "makeCall"),
];

const PREVIEWER_SIDE_EFFECT_MODULES: &[&str] = &[
    "fs",
    "fileIo",
    "http",
    "relationalStore",
    "preferences",
    "camera",
    "geoLocationManager",
    "pasteboard",
    "sensor",
    "bluetooth",
    "wifiManager",
    "abilityAccessCtrl",
];

const COMPAT_GUARDED_CALLS: &[(&str, &str)] = &[
    ("vibrator", "startVibration"),
    ("userAuth", "getUserAuthInstance"),
    ("nfcController", "openNfc"),
    ("ble", "startBLEScan"),
];

pub(super) mod guards;
use guards::Guard;

fn is_top_level(sem: &Semantic<'_>, node_id: oxc_semantic::NodeId) -> bool {
    !sem.nodes().ancestor_kinds(node_id).any(|kind| {
        matches!(
            kind,
            AstKind::Function(_)
                | AstKind::ArrowFunctionExpression(_)
                | AstKind::MethodDefinition(_)
                | AstKind::Class(_)
                | AstKind::StructStatement(_)
        )
    })
}

fn in_preview_struct(sem: &Semantic<'_>, node_id: oxc_semantic::NodeId) -> bool {
    sem.nodes().ancestor_kinds(node_id).any(|kind| {
        matches!(
            kind,
            AstKind::StructStatement(st)
                if st.decorators.iter().any(|d| d.expression.is_specific_id("Preview")
                    || matches!(&d.expression, Expression::CallExpression(c) if c.callee.is_specific_id("Preview")))
        )
    })
}

impl Checker<'_> {
    pub(super) fn check_compliance_call(&mut self, sem: &Semantic<'_>, call: &CallExpression<'_>) {
        let callee = &call.callee;

        // @security/validate-want-parameters: JSON.parse(want.parameters[...]) / eval / Object.assign
        if callee.is_specific_member_access("JSON", "parse")
            || callee.is_specific_member_access("Object", "assign")
        {
            let reads_want_params = call
                .arguments
                .iter()
                .filter_map(Argument::as_expression)
                .any(guards::reads_want);
            if reads_want_params {
                self.emit(
                    Rule::WantDeserialization,
                    call.span,
                    "Validate want.parameters keys and types before deserializing or merging.",
                    None,
                );
            }
        }

        // @compatibility/no-deprecated-api: escape() / unescape()
        if (callee.is_specific_id("escape") || callee.is_specific_id("unescape"))
            && callee.is_global_reference(sem.scoping())
        {
            self.emit(
                Rule::CompatDeprecatedApi,
                callee.span(),
                "Avoid deprecated global escape()/unescape(); use encodeURIComponent()/decodeURIComponent().",
                None,
            );
        }

        // @previewer/no-unsupported-native-import: process.exit inside @Preview struct
        if self.ark
            && callee.is_specific_member_access("process", "exit")
            && in_preview_struct(sem, call.node_id.get())
        {
            self.emit(
                Rule::PreviewerUnsupportedApi,
                call.span,
                "Avoid runtime-only APIs such as process.exit() inside @Preview components.",
                None,
            );
        }

        let Expression::StaticMemberExpression(member) = callee else {
            return;
        };
        let prop = member.property.name.as_str();
        let obj_name = match &member.object {
            Expression::Identifier(id) => Some(id.name.as_str()),
            _ => None,
        };

        // @security/no-unsafe-js-proxy: controller.registerJavaScriptProxy(...)
        if prop == "registerJavaScriptProxy" || prop == "javaScriptProxy" {
            self.check_js_proxy_args(call.callee.span(), &call.arguments);
        }

        if prop == "postMessage"
            && matches!(obj_name, Some("window" | "parent" | "opener"))
            && let Some(Argument::StringLiteral(origin)) = call.arguments.get(1)
            && origin.value.as_str() == Some("*")
        {
            self.emit(
                Rule::WildcardMessage,
                origin.span,
                "Specify an explicit target origin for postMessage.",
                None,
            );
        }
        if prop == "setWebDebuggingAccess"
            && (obj_name == Some("WebviewController")
                || member
                    .object
                    .is_specific_member_access("webview", "WebviewController"))
            && let Some(Argument::BooleanLiteral(enabled)) = call.arguments.first()
            && enabled.value
        {
            self.emit(
                Rule::WebDebugging,
                enabled.span,
                "Disable WebView debugging in distributed builds.",
                Some(("Disable WebView debugging", "false", true)),
            );
        }
        // @security/check-privacy-permission
        if let Some(obj) = obj_name
            && PRIVACY_CALLS.iter().any(|&(m, f)| m == obj && f == prop)
            && !Guard::Permission(obj).covers(sem, call)
        {
            self.emit(
                Rule::PrivacyApi,
                callee.span(),
                "Guard privacy-sensitive API calls with permission checks (checkAccessToken / requestPermissionsFromUser).",
                None,
            );
        }

        // @previewer/no-top-level-side-effect
        if self.ark
            && let Some(obj) = obj_name
            && PREVIEWER_SIDE_EFFECT_MODULES.contains(&obj)
            && is_top_level(sem, call.node_id.get())
        {
            self.emit(
                Rule::PreviewerTopLevelSideEffect,
                call.span,
                "Move top-level runtime API calls into lifecycle hooks so Previewer can load this file.",
                None,
            );
        }

        // @compatibility/no-deprecated-api: router.push / router.replace / document.write
        if let Some(obj) = obj_name {
            if obj == "router" && matches!(prop, "push" | "replace") {
                self.emit(
                    Rule::CompatDeprecatedApi,
                    callee.span(),
                    "Prefer router.pushUrl()/replaceUrl() or NavPathStack over deprecated router.push()/replace().",
                    None,
                );
            }
            if obj == "document" && prop == "write" {
                self.emit(
                    Rule::CompatDeprecatedApi,
                    callee.span(),
                    "Avoid deprecated document.write().",
                    None,
                );
            }
            // @compatibility/check-device-api
            if COMPAT_GUARDED_CALLS
                .iter()
                .any(|&(m, f)| m == obj && f == prop)
                && !Guard::Capability(obj).covers(sem, call)
            {
                self.emit(
                    Rule::CompatApiGuard,
                    callee.span(),
                    "Guard device-dependent API calls with canIUse() or deviceInfo.sdkApiVersion checks.",
                    None,
                );
            }
        }
    }

    pub(super) fn check_js_proxy_args(&mut self, span: Span, args: &[Argument<'_>]) {
        if let Some(Argument::ObjectExpression(obj)) = args.first() {
            let mut exposes_sensitive = false;
            for prop in &obj.properties {
                let ObjectPropertyKind::ObjectProperty(prop) = prop else {
                    continue;
                };
                let Some(key) = prop.key.static_name() else {
                    continue;
                };
                match key.as_str() {
                    Some("object") => {
                        let raw = prop.value.span().source_text(self.text);
                        let lower = raw.to_ascii_lowercase();
                        if matches!(prop.value, Expression::ThisExpression(_))
                            || SENSITIVE_PROXY_OBJECTS
                                .iter()
                                .any(|tok| lower.contains(&tok.to_ascii_lowercase()))
                        {
                            exposes_sensitive = true;
                        }
                    }
                    Some("methodList") => {
                        if let Expression::ArrayExpression(arr) = &prop.value {
                            for el in &arr.elements {
                                let raw = el.span().source_text(self.text).to_ascii_lowercase();
                                let trimmed = raw.trim_matches(|c| matches!(c, '\'' | '"'));
                                if SENSITIVE_PROXY_METHODS.contains(&trimmed) {
                                    exposes_sensitive = true;
                                }
                            }
                        }
                    }
                    _ => {}
                }
            }
            if exposes_sensitive {
                self.emit(
                    Rule::WebJsProxy,
                    span,
                    "Avoid exposing sensitive objects or privileged methods through WebView javaScriptProxy.",
                    None,
                );
            }
            return;
        }
        // registerJavaScriptProxy(object, name, methodList)
        if let Some(first) = args.first() {
            let raw = first.span().source_text(self.text).to_ascii_lowercase();
            let is_this = matches!(first, Argument::ThisExpression(_));
            if is_this
                || SENSITIVE_PROXY_OBJECTS
                    .iter()
                    .any(|tok| raw.contains(&tok.to_ascii_lowercase()))
            {
                self.emit(
                    Rule::WebJsProxy,
                    span,
                    "Avoid exposing sensitive objects or privileged methods through registerJavaScriptProxy.",
                    None,
                );
            }
        }
    }

    pub(super) fn check_compliance_import(&mut self, import: &ImportDeclaration<'_>) {
        let Some(spec) = import.source.value.as_str() else {
            return;
        };
        if spec == "@ohos.fileio" {
            self.emit(
                Rule::CompatDeprecatedApi,
                import.source.span,
                "Replace deprecated '@ohos.fileio' with '@ohos.file.fs' or '@kit.CoreFileKit'.",
                None,
            );
        }
        if spec == "@ohos.router" {
            self.emit(
                Rule::CompatDeprecatedApi,
                import.source.span,
                "Consider migrating from legacy '@ohos.router' to Navigation / NavPathStack.",
                None,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::oxc_engine::policy::Policy;

    fn codes(src: &str) -> Vec<String> {
        inspect(
            Path::new("Index.ets"),
            LanguageId::ArkTs,
            src,
            &Policy::default(),
            false,
        )
        .diagnostics
        .into_iter()
        .filter_map(|d| d.code)
        .collect()
    }

    #[test]
    fn flags_security_previewer_and_compatibility_rules() {
        let src = r#"
import fileio from '@ohos.fileio';
const top = fs.openSync('/tmp/a');
function handleWant(want: ESObject) {
  const payload = JSON.parse(want.parameters['data']);
  pasteboard.getSystemPasteboard();
  vibrator.startVibration({ type: 'time', duration: 100 });
  return payload;
}
@Preview
@Component
struct Demo {
  build() {
    Column() {
      Web({ src: 'https://example.com', controller: this.ctrl })
        .javaScriptProxy({ object: this, name: 'bridge', methodList: ['getToken'], controller: this.ctrl })
    }
    .onClick(() => { process.exit(1); })
  }
}
"#;
        let found = codes(src);
        assert!(
            found.iter().any(|c| c == "@security/no-unsafe-js-proxy"),
            "{found:?}"
        );
        assert!(
            found
                .iter()
                .any(|c| c == "@security/validate-want-parameters"),
            "{found:?}"
        );
        assert!(
            found
                .iter()
                .any(|c| c == "@security/check-privacy-permission"),
            "{found:?}"
        );
        assert!(
            found
                .iter()
                .any(|c| c == "@previewer/no-top-level-side-effect"),
            "{found:?}"
        );
        assert!(
            found
                .iter()
                .any(|c| c == "@previewer/no-unsupported-native-import"),
            "{found:?}"
        );
        assert!(
            found
                .iter()
                .any(|c| c == "@compatibility/no-deprecated-api"),
            "{found:?}"
        );
        assert!(
            found.iter().any(|c| c == "@compatibility/check-device-api"),
            "{found:?}"
        );

        let guarded = r#"
function safe() {
  if (canIUse('SystemCapability.Sensors.MiscDevice')) {
    vibrator.startVibration({ type: 'time', duration: 100 });
  }
  atManager.checkAccessToken(tokenId, 'ohos.permission.READ_PASTEBOARD');
  pasteboard.getSystemPasteboard();
}
"#;
        let guarded_codes = codes(guarded);
        assert!(
            !guarded_codes
                .iter()
                .any(|c| c == "@compatibility/check-device-api")
        );
        assert!(
            !guarded_codes
                .iter()
                .any(|c| c == "@security/check-privacy-permission")
        );
    }
}
