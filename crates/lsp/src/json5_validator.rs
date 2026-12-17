//! HarmonyOS JSON5 配置文件语法校验、Schema 检查、格式化与键名补全模块。

use std::path::Path;

use open_deveco_core::{
    CompletionItem, CompletionKind, CoreError, CoreResult, Diagnostic, DiagnosticSeverity,
    TextPosition,
};
use serde_json::Value;

/// 校验 JSON5 语法及 HarmonyOS 常见工程配置文件结构（`app.json5`、`module.json5`、`build-profile.json5`、`oh-package.json5`）。
pub fn lint_json5(path: &Path, content: &str) -> Vec<Diagnostic> {
    let mut diags = Vec::new();
    let parsed: Value = match json5::from_str(content) {
        Ok(v) => v,
        Err(err) => {
            let (line, column) = extract_json5_error_pos(&err.to_string());
            diags.push(Diagnostic {
                file: path.to_path_buf(),
                line,
                column,
                severity: DiagnosticSeverity::Error,
                code: Some("json5-syntax".to_owned()),
                message: err.to_string(),
                range: None,
            });
            return diags;
        }
    };

    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();

    match file_name.as_str() {
        "app.json5" => validate_app_json5(path, &parsed, &mut diags),
        "module.json5" => validate_module_json5(path, &parsed, &mut diags),
        "build-profile.json5" => validate_build_profile_json5(path, &parsed, &mut diags),
        "oh-package.json5" => validate_oh_package_json5(path, &parsed, &mut diags),
        _ => {}
    }

    diags
}

pub fn format_json5(content: &str) -> CoreResult<String> {
    let value: Value = json5::from_str(content)
        .map_err(|err| CoreError::InvalidInput(format!("invalid JSON5: {err}")))?;
    let mut formatted = serde_json::to_string_pretty(&value)
        .map_err(|err| CoreError::Internal(format!("failed to format JSON5: {err}")))?;
    formatted.push('\n');
    Ok(formatted)
}

pub fn complete_json5(path: &Path, content: &str, pos: TextPosition) -> Vec<CompletionItem> {
    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();

    let keys: &[(&str, &str)] = match file_name.as_str() {
        "app.json5" => &[
            (
                "bundleName",
                "Unique application bundle identifier (e.g. com.example.app)",
            ),
            ("vendor", "Application vendor name"),
            ("versionCode", "Integer application version code"),
            ("versionName", "Semantic display version string"),
            ("icon", "Resource reference to app icon ($media:app_icon)"),
            (
                "label",
                "Resource reference to app label ($string:app_name)",
            ),
        ],
        "module.json5" => &[
            ("name", "Module identifier name"),
            ("type", "Module type: entry | feature | har | hsp | shared"),
            ("description", "Module description resource"),
            ("mainElement", "Default entry ability name"),
            (
                "deviceTypes",
                "Supported device types (phone, tablet, 2in1, wearable)",
            ),
            ("pages", "Page profile resource ($profile:main_pages)"),
            ("abilities", "List of UIAbility / ExtensionAbility entries"),
            ("requestPermissions", "Required system permissions"),
        ],
        "build-profile.json5" => &[
            ("app", "Project-level signingConfigs and products"),
            ("products", "Build product variants"),
            (
                "signingConfigs",
                "Local or AGC signing material configurations",
            ),
            ("modules", "Registered Hvigor modules and targets"),
            ("buildOption", "ArkTS / native compiler build options"),
        ],
        "oh-package.json5" => &[
            ("modelVersion", "OHPM model version (e.g. 5.0.0)"),
            ("name", "Package name"),
            ("version", "Package semantic version"),
            ("description", "Package summary"),
            ("dependencies", "Runtime HAR/HSP dependencies"),
            ("devDependencies", "Development-only dependencies"),
        ],
        _ => &[],
    };

    let prefix = content
        .lines()
        .nth(pos.line as usize)
        .map(|l| {
            let end = (pos.column as usize).min(l.len());
            l[..end]
                .trim_start()
                .trim_start_matches('"')
                .to_ascii_lowercase()
        })
        .unwrap_or_default();

    keys.iter()
        .filter(|(k, _)| prefix.is_empty() || k.to_ascii_lowercase().contains(&prefix))
        .map(|(k, doc)| CompletionItem {
            label: (*k).to_owned(),
            kind: CompletionKind::Property,
            detail: Some(file_name.clone()),
            documentation: Some((*doc).to_owned()),
            insert_text: Some(format!("\"{k}\": ")),
            range: None,
            filter_text: None,
            sort_text: None,
        })
        .collect()
}

fn validate_app_json5(path: &Path, val: &Value, out: &mut Vec<Diagnostic>) {
    let Some(app) = val.get("app").and_then(Value::as_object) else {
        out.push(Diagnostic {
            file: path.to_path_buf(),
            line: 1,
            column: 1,
            severity: DiagnosticSeverity::Error,
            code: Some("ohos-app-schema".to_owned()),
            message: "app.json5 must contain a top-level 'app' object.".to_owned(),
            range: None,
        });
        return;
    };
    for required in ["bundleName", "versionCode", "versionName"] {
        if !app.contains_key(required) {
            out.push(Diagnostic {
                file: path.to_path_buf(),
                line: 1,
                column: 1,
                severity: DiagnosticSeverity::Warning,
                code: Some("ohos-app-schema".to_owned()),
                message: format!("app.json5 'app' is missing recommended field '{required}'."),
                range: None,
            });
        }
    }
}

fn validate_module_json5(path: &Path, val: &Value, out: &mut Vec<Diagnostic>) {
    let Some(module) = val.get("module").and_then(Value::as_object) else {
        out.push(Diagnostic {
            file: path.to_path_buf(),
            line: 1,
            column: 1,
            severity: DiagnosticSeverity::Error,
            code: Some("ohos-module-schema".to_owned()),
            message: "module.json5 must contain a top-level 'module' object.".to_owned(),
            range: None,
        });
        return;
    };
    for required in ["name", "type"] {
        if !module.contains_key(required) {
            out.push(Diagnostic {
                file: path.to_path_buf(),
                line: 1,
                column: 1,
                severity: DiagnosticSeverity::Error,
                code: Some("ohos-module-schema".to_owned()),
                message: format!("module.json5 'module' is missing required field '{required}'."),
                range: None,
            });
        }
    }
    if let Some(mtype) = module.get("type").and_then(Value::as_str) {
        if !matches!(mtype, "entry" | "feature" | "har" | "hsp" | "shared") {
            out.push(Diagnostic {
                file: path.to_path_buf(),
                line: 1,
                column: 1,
                severity: DiagnosticSeverity::Error,
                code: Some("ohos-module-type".to_owned()),
                message: format!(
                    "Unsupported module.type '{mtype}' (expected entry, feature, har, hsp, or shared)."
                ),
                range: None,
            });
        }
    }
}

fn validate_build_profile_json5(path: &Path, val: &Value, out: &mut Vec<Diagnostic>) {
    if val.get("app").is_none() && val.get("modules").is_none() {
        out.push(Diagnostic {
            file: path.to_path_buf(),
            line: 1,
            column: 1,
            severity: DiagnosticSeverity::Warning,
            code: Some("ohos-build-profile-schema".to_owned()),
            message: "build-profile.json5 usually defines 'app' or 'modules'.".to_owned(),
            range: None,
        });
    }
}

fn validate_oh_package_json5(path: &Path, val: &Value, out: &mut Vec<Diagnostic>) {
    for required in ["name", "version"] {
        if val.get(required).is_none() {
            out.push(Diagnostic {
                file: path.to_path_buf(),
                line: 1,
                column: 1,
                severity: DiagnosticSeverity::Warning,
                code: Some("ohos-ohpm-schema".to_owned()),
                message: format!("oh-package.json5 is missing '{required}'."),
                range: None,
            });
        }
    }
}

fn extract_json5_error_pos(msg: &str) -> (u32, u32) {
    // `json5` errors commonly include `line <N> column <M>`
    let mut line = 1u32;
    let mut col = 1u32;
    if let Some(lpos) = msg.find("line ") {
        let rest = &msg[lpos + 5..];
        let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
        if let Ok(n) = digits.parse::<u32>() {
            line = n.max(1);
        }
    }
    if let Some(cpos) = msg.find("column ") {
        let rest = &msg[cpos + 7..];
        let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
        if let Ok(n) = digits.parse::<u32>() {
            col = n.max(1);
        }
    }
    (line, col)
}
