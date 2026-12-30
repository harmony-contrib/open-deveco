//! Cross-file checks share the exact JSON5 spans used by completion and editor actions.
use super::{
    locate::{self, Segment, ValueLocation},
    schema::SchemaKind,
    sdk,
};
use open_deveco_core::{
    CodeAction, Diagnostic, DiagnosticSeverity, FileEdit, TextEdit, TextRange, WorkspaceEdit,
};
use serde_json::{Value, json};
use std::path::Path;

struct Check<'a> {
    path: &'a Path,
    text: &'a str,
    locations: &'a [ValueLocation],
    out: &'a mut Vec<Diagnostic>,
}
impl Check<'_> {
    fn warn(&mut self, pointer: &str, code: &str, message: String) {
        let path = locate::parse_pointer(pointer);
        let span = self
            .locations
            .iter()
            .find(|l| l.path == path)
            .map(|l| &l.value);
        let (line, column) = span.map_or((1, 1), |r| locate::line_col_1based(self.text, r.start));
        self.out.push(Diagnostic {
            file: self.path.into(),
            line,
            column,
            severity: DiagnosticSeverity::Warning,
            code: Some(code.into()),
            message,
            range: span.map(|r| locate::range_of(self.text, r)),
        });
    }
    fn sources(&mut self, kind: SchemaKind, value: &Value) {
        let Some(parent) = self.path.parent() else {
            return;
        };
        let base = parent
            .ancestors()
            .find(|p| p.ends_with("resources"))
            .and_then(Path::parent)
            .unwrap_or(parent);
        for location in self.locations {
            let Some(Segment::Key(key)) = location.path.last() else {
                continue;
            };
            let page = matches!(key.as_str(), "pageSourceFile" | "pagePath");
            if !page
                && !matches!(
                    key.as_str(),
                    "srcEntry" | "insightIntentsSrcEntry" | "configEntry" | "src"
                )
            {
                continue;
            }
            let Some(src) = self
                .text
                .get(location.value.clone())
                .and_then(|t| json5::from_str::<String>(t).ok())
            else {
                continue;
            };
            if src.is_empty()
                || src.contains([':', '{'])
                || (key == "src" && !src.ends_with(".ets"))
            {
                continue;
            }
            if !source_exists(base, &src) {
                let pointer = location
                    .path
                    .iter()
                    .map(|segment| match segment {
                        Segment::Index(i) => format!("/{i}"),
                        Segment::Key(k) => format!("/{k}"),
                    })
                    .collect::<String>();
                self.warn(
                    &pointer,
                    if page {
                        "ohos-page-not-found"
                    } else {
                        "ohos-src-entry-missing"
                    },
                    format!("Cannot resolve {key} '{src}' in this module."),
                );
            }
        }
        if kind == SchemaKind::MainPages
            && let Some(pages) = value["src"].as_array()
        {
            for (i, page) in pages.iter().enumerate() {
                if let Some(page) = page.as_str()
                    && !source_exists(base, page)
                {
                    self.warn(
                        &format!("/src/{i}"),
                        "ohos-page-not-found",
                        format!("Page '{page}' was not found under the module ets directory."),
                    );
                }
            }
        }
    }
    fn permissions(&mut self, module: &Value, sdk_root: Option<&Path>, root: Option<&Path>) {
        let Some(requests) = module["requestPermissions"].as_array() else {
            return;
        };
        let table = sdk::permissions(sdk_root, self.path);
        let profile = std::cell::OnceCell::new();
        for (i, req) in requests.iter().enumerate() {
            let Some(name) = req["name"].as_str() else {
                continue;
            };
            let meta = table
                .as_deref()
                .and_then(|p| p.get(name))
                .unwrap_or(&Value::Null);
            let pointer = format!("/module/requestPermissions/{i}");
            if let Some(level) = level(name, meta)
                && !profile
                    .get_or_init(|| root.and_then(acl_profile))
                    .as_ref()
                    .is_some_and(|v| allows(v, name))
            {
                self.warn(&format!("{pointer}/name"),"ohos-permission-acl",format!("{name} ({level}) requires ACL authorization in the matching signing profile."));
            }
            if let Some(since) = meta.get("deprecated").filter(|v| {
                matches!(v, Value::Number(_)) || v.as_str().is_some_and(|s| !s.is_empty())
            }) {
                self.warn(
                    &format!("{pointer}/name"),
                    "ohos-permission-deprecated",
                    format!("{name} is deprecated since {since}."),
                );
            }
            if user_grant(name, meta) {
                let (reason, scene) = missing(req);
                for (invalid, key, code, hint) in [
                    (
                        reason,
                        "reason",
                        "ohos-permission-reason",
                        "a reason referencing $string:<name>",
                    ),
                    (
                        scene,
                        "usedScene",
                        "ohos-permission-scene",
                        "usedScene with abilities and when (inuse or always)",
                    ),
                ] {
                    if invalid {
                        let field = if req.get(key).is_some() { key } else { "name" };
                        self.warn(
                            &format!("{pointer}/{field}"),
                            code,
                            format!("{name} is user_grant and needs {hint}."),
                        );
                    }
                }
            }
        }
    }
    fn atomic(&mut self, module: &Value, root: &Path) {
        if !sdk::json(&root.join("AppScope/app.json5"))
            .is_some_and(|v| v["app"]["bundleType"] == "atomicService")
        {
            return;
        }
        if module["installationFree"] != true && module["type"] != "har" {
            self.warn(
                if module.get("installationFree").is_some() {
                    "/module/installationFree"
                } else {
                    "/module/name"
                },
                "ohos-atomic-installation",
                "Atomic service modules require installationFree to be true.".into(),
            );
        }
        for (i, ability) in module["extensionAbilities"]
            .as_array()
            .into_iter()
            .flatten()
            .enumerate()
        {
            if let Some(ty) = ability["type"].as_str()
                && matches!(
                    ty,
                    "service"
                        | "dataShare"
                        | "driver"
                        | "inputMethod"
                        | "wallpaper"
                        | "accessibility"
                        | "staticSubscriber"
                )
            {
                self.warn(
                    &format!("/module/extensionAbilities/{i}/type"),
                    "ohos-atomic-extension",
                    format!("Extension type '{ty}' is not supported by atomic services."),
                );
            }
        }
    }
    fn package(&mut self, package: &Value, root: &Path) {
        let build = sdk::json(&root.join("build-profile.json5")).unwrap_or_default();
        let product = sdk::product(&build).unwrap_or(&Value::Null);
        for section in ["dependencies", "devDependencies", "dynamicDependencies"] {
            for (name, dep) in package[section].as_object().into_iter().flatten() {
                let Some(spec) = dep.as_str() else { continue };
                let pointer = format!("/{section}/{}", name.replace('~', "~0").replace('/', "~1"));
                let target = if let Some(file) = spec.strip_prefix("file:") {
                    self.path.parent().map(|d| d.join(file))
                } else if let Some(id) = spec.strip_prefix("@module:") {
                    build["modules"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .find(|v| v["name"] == id)
                        .and_then(|v| v["srcPath"].as_str())
                        .map(|s| root.join(s))
                } else {
                    continue;
                };
                let Some(dir) = target.filter(|p| p.exists()) else {
                    self.warn(
                        &pointer,
                        "ohos-dependency-missing",
                        format!("Cannot resolve local dependency '{spec}'."),
                    );
                    continue;
                };
                if let Some(obj) = sdk::json(&dir.join("oh-package.json5"))
                    && let Some(required) = sdk::api(&obj["compatibleSdkVersion"])
                        .or_else(|| sdk::api(&obj["compatibleSdkVersionStage"]))
                    && let Some(minimum) = sdk::api(&product["compatibleSdkVersion"])
                    && required > minimum
                {
                    self.warn(&pointer,"ohos-dependency-sdk",format!("{name} requires API {required}, above the project's compatible SDK {minimum}."));
                }
            }
        }
    }
}

fn source_exists(base: &Path, src: &str) -> bool {
    [base.to_owned(), base.join("ets")].iter().any(|dir| {
        let file = dir.join(src);
        file.is_file()
            || (file.extension().is_none()
                && ["ets", "ts"]
                    .iter()
                    .any(|e| file.with_extension(e).is_file()))
    })
}

fn acl_profile(root: &Path) -> Option<Value> {
    let build = sdk::json(&root.join("build-profile.json5"))?;
    let product = sdk::product(&build)?;
    let selected = product["signingConfig"].as_str()?;
    let config = build["app"]["signingConfigs"]
        .as_array()?
        .iter()
        .find(|v| v["name"] == selected)?;
    let file = root.join(config["material"]["profile"].as_str()?);
    if file.metadata().ok()?.len() > 8 * 1024 * 1024 {
        return None;
    }
    let bytes = std::fs::read(file).ok()?;
    let doc: Value = if bytes.first() == Some(&b'{') {
        serde_json::from_slice(&bytes).ok()?
    } else {
        serde_json::from_slice(&hapsigner::ProfileVerifier::verify(&bytes).ok()?.content).ok()?
    };
    if let Some(id) = doc["bundle-info"]["bundle-name"].as_str()
        && sdk::json(&root.join("AppScope/app.json5"))?["app"]["bundleName"] != id
    {
        return None;
    }
    Some(doc)
}
fn allows(doc: &Value, name: &str) -> bool {
    ["/acls/allowed-acls", "/permissions/restricted-permissions"]
        .iter()
        .any(|p| {
            doc.pointer(p)
                .and_then(Value::as_array)
                .is_some_and(|a| a.iter().any(|v| v == name))
        })
}
fn level<'a>(name: &str, meta: &'a Value) -> Option<&'a str> {
    match meta["availableLevel"].as_str() {
        Some(v @ ("system_basic" | "system_core")) => Some(v),
        None => match name {
            "ohos.permission.READ_CONTACTS"
            | "ohos.permission.WRITE_CONTACTS"
            | "ohos.permission.MANAGE_LOCAL_ACCOUNTS"
            | "ohos.permission.READ_IMAGEVIDEO"
            | "ohos.permission.WRITE_IMAGEVIDEO" => Some("system_basic"),
            "ohos.permission.CAMERA_SHARED" | "ohos.permission.INSTALL_BUNDLE" => {
                Some("system_core")
            }
            _ => None,
        },
        _ => None,
    }
}
fn user_grant(name: &str, meta: &Value) -> bool {
    meta["grantMode"].as_str().map_or_else(
        || {
            matches!(
                name.strip_prefix("ohos.permission."),
                Some(
                    "CAMERA"
                        | "MICROPHONE"
                        | "LOCATION"
                        | "APPROXIMATELY_LOCATION"
                        | "READ_IMAGEVIDEO"
                        | "WRITE_IMAGEVIDEO"
                        | "READ_CONTACTS"
                        | "WRITE_CONTACTS"
                        | "READ_CALENDAR"
                        | "WRITE_CALENDAR"
                        | "ACTIVITY_MOTION"
                        | "APP_TRACKING_CONSENT"
                )
            )
        },
        |v| v == "user_grant",
    )
}
fn valid_abilities(scene: &Value) -> bool {
    scene["abilities"].as_array().is_some_and(|a| {
        !a.is_empty()
            && a.iter()
                .all(|v| v.as_str().is_some_and(|s| !s.trim().is_empty()))
    })
}
fn missing(req: &Value) -> (bool, bool) {
    let reason = req["reason"]
        .as_str()
        .and_then(|s| s.strip_prefix("$string:"))
        .is_some_and(|s| {
            !s.is_empty()
                && s.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.'))
        });
    let scene = &req["usedScene"];
    let valid =
        valid_abilities(scene) && matches!(scene["when"].as_str(), Some("inuse" | "always"));
    (!reason, !valid)
}

pub(super) fn inspect(
    path: &Path,
    text: &str,
    value: &Value,
    locations: &[ValueLocation],
    root: Option<&Path>,
    sdk_root: Option<&Path>,
    out: &mut Vec<Diagnostic>,
) {
    let mut check = Check {
        path,
        text,
        locations,
        out,
    };
    let Some(kind) = super::schema_kind_for_path(path, text) else {
        return;
    };
    if root.is_some()
        && matches!(
            kind,
            SchemaKind::Module
                | SchemaKind::MainPages
                | SchemaKind::RouterMap
                | SchemaKind::FormConfig
                | SchemaKind::Profile(_)
        )
    {
        check.sources(kind, value);
    }
    match kind {
        SchemaKind::Module => {
            check.permissions(&value["module"], sdk_root, root);
            if let Some(root) = root {
                check.atomic(&value["module"], root)
            }
        }
        SchemaKind::BuildProfileRoot => {
            let app = &value["app"];
            let mut warned = Vec::new();
            for (i, p) in app["products"].as_array().into_iter().flatten().enumerate() {
                let Some(compile) = sdk::api(&p["compileSdkVersion"])
                    .or_else(|| sdk::api(&app["compileSdkVersion"]))
                else {
                    continue;
                };
                let compatible = sdk::api(&p["compatibleSdkVersion"])
                    .map(|api| (api, format!("/app/products/{i}/compatibleSdkVersion")))
                    .or_else(|| {
                        sdk::api(&app["compatibleSdkVersion"])
                            .map(|api| (api, "/app/compatibleSdkVersion".to_owned()))
                    });
                let Some((min, pointer)) = compatible else {
                    continue;
                };
                if min > compile && !warned.contains(&pointer) {
                    warned.push(pointer.clone());
                    check.warn(
                        &pointer,
                        "ohos-sdk-version",
                        format!("Compatible API {min} exceeds compile API {compile}."),
                    );
                }
            }
        }
        SchemaKind::OhPackage => {
            if let Some(root) = root {
                check.package(value, root)
            }
        }
        _ => {}
    }
}

pub(crate) fn permission_actions(
    path: &Path,
    text: &str,
    sdk_root: Option<&Path>,
    selection: Option<TextRange>,
) -> Vec<CodeAction> {
    if !path.ends_with("module.json5") {
        return vec![];
    }
    let Ok(parsed) = json5::from_str::<Value>(text) else {
        return vec![];
    };
    let module = &parsed["module"];
    let Some(requests) = module["requestPermissions"].as_array() else {
        return vec![];
    };
    let table = sdk::permissions(sdk_root, path);
    let ability = module["mainElement"]
        .as_str()
        .or_else(|| module.pointer("/abilities/0/name").and_then(Value::as_str))
        .unwrap_or("EntryAbility");
    let spans = locate::scan_objects(text);
    requests
        .iter()
        .enumerate()
        .filter_map(|(i, req)| {
            let name = req["name"].as_str()?;
            if !user_grant(
                name,
                table
                    .as_deref()
                    .and_then(|p| p.get(name))
                    .unwrap_or(&Value::Null),
            ) {
                return None;
            }
            let (reason, scene) = missing(req);
            if !reason && !scene {
                return None;
            }
            let pointer = locate::parse_pointer(&format!("/module/requestPermissions/{i}"));
            let span = &spans.iter().find(|loc| loc.path == pointer)?.value;
            let range = locate::range_of(text, span);
            if let Some(sel) = selection {
                let start = (sel.start.line, sel.start.column);
                let end = (sel.end.line, sel.end.column);
                if end < (range.start.line, range.start.column)
                    || start > (range.end.line, range.end.column)
                {
                    return None;
                }
            }
            let mut fixed = req.clone();
            if reason {
                let id = name.rsplit('.').next()?.to_ascii_lowercase();
                fixed["reason"] = json!(format!("$string:permission_{id}_reason"));
            }
            if scene {
                let used = &mut fixed["usedScene"];
                if !used.is_object() {
                    *used = json!({})
                }
                if !matches!(used["when"].as_str(), Some("inuse" | "always")) {
                    used["when"] = json!("inuse")
                }
                if !valid_abilities(used) {
                    used["abilities"] = json!([ability]);
                }
            }
            let new_text = open_deveco_json5_edit::patch(&text[span.clone()], req, &fixed).ok()?;
            Some(CodeAction {
                title: format!("Complete reason and usedScene for {name}"),
                kind: Some("quickfix.ohos.permission".into()),
                is_preferred: true,
                edit: Some(WorkspaceEdit {
                    snapshot: None,
                    file_edits: vec![FileEdit {
                        file: path.into(),
                        edits: vec![TextEdit { range, new_text }],
                    }],
                }),
            })
        })
        .collect()
}
