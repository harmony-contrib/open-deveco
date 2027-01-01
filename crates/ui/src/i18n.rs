//! 基于独立 YAML 语言包的多语言支持（简体中文 / 繁體中文 / English / Русский）。
//!
//! 仓库根目录 `locales/*.yaml` 每个语言对应一个独立 YAML 文件：
//! - `locales/zh-CN.yaml` (简体中文)
//! - `locales/zh-TW.yaml` (繁體中文)
//! - `locales/en.yaml` (English)
//! - `locales/ru.yaml` (Русский)

use std::collections::HashMap;
use std::fs;
use std::sync::atomic::{AtomicBool, Ordering};

static USE_SYSTEM_LANGUAGE: AtomicBool = AtomicBool::new(false);

/// Enables defaulting the UI language to the OS locale when no explicit
/// language setting is persisted. Desktop hosts enable this at startup;
/// headless tests keep the historical `zh-CN` default.
pub fn set_use_system_language(enabled: bool) {
    USE_SYSTEM_LANGUAGE.store(enabled, Ordering::Release);
}

pub(crate) fn default_language() -> LanguageOption {
    if USE_SYSTEM_LANGUAGE.load(Ordering::Acquire) {
        LanguageOption::system()
    } else {
        LanguageOption::ZhCn
    }
}

use nsh_core::platform::Locale;
use nsh_core::prelude::*;
use serde_json::Value;

const ZH_CN_YAML: &str = include_str!("../../../locales/zh-CN.yaml");
const ZH_TW_YAML: &str = include_str!("../../../locales/zh-TW.yaml");
const EN_YAML: &str = include_str!("../../../locales/en.yaml");
const RU_YAML: &str = include_str!("../../../locales/ru.yaml");

pub(crate) fn diagnostic_message(d: &open_deveco_core::Diagnostic) -> String {
    let key = match d.code.as_deref() {
        Some("@performance/prefer-array-literal") => "code_linter.array",
        Some("@performance/prefer-object-literal") => "code_linter.object",
        Some("@security/no-tls-verification-bypass") => "code_linter.verify",
        Some("@security/no-web-debugging") => "code_linter.debugging",
        Some("@security/no-wildcard-post-message") => "code_linter.origin",
        Some("@i18n/translation-not-provided") => "resource_checks.missing",
        Some("@i18n/redundant-translation") => "resource_checks.redundant",
        Some("@i18n/inconsistent-formatting-arguments") => "resource_checks.format",
        Some("@i18n/quantity-translation") => "resource_checks.quantity",
        Some("@i18n/inconsistent-array-length") => "resource_checks.length",
        Some("@i18n/hybrid-string") => "resource_checks.hybrid",
        Some("@i18n/left-right-attribute") => "resource_checks.direction",
        Some("@i18n/padding-margin-symmetry") => "resource_checks.symmetry",
        _ => return d.message.clone(),
    };
    let title = tr_string(key)();
    if let Some((_, detail)) = d.message.split_once(" · ") {
        format!("{title} · {detail}")
    } else {
        title
    }
}

pub(crate) fn include_error_message(error: &open_deveco_core::model::IncludeError) -> String {
    match error {
        open_deveco_core::model::IncludeError::Missing { include } => {
            nsh_core::t!("customization.missing_include", include = include)
        }
        open_deveco_core::model::IncludeError::Cyclic { path } => {
            nsh_core::t!("customization.cyclic_include", path = path.join(" -> "))
        }
    }
}

pub(crate) fn localize_build_error(raw: &str) -> String {
    let trimmed = raw.trim();
    let body = trimmed.strip_prefix("process failed: ").unwrap_or(trimmed);
    if let Some(rest) = body.strip_prefix("Arkdown did not report a .")
        && let Some((ext, dir)) = rest.split_once(" artifact in ")
    {
        return nsh_core::t!("build_sync.err_arkdown_no_artifact", ext = ext, dir = dir);
    }
    let lower = body.to_ascii_lowercase();
    if lower.starts_with("npm not found") {
        return tr_string("build_sync.err_npm_not_found")();
    }
    if lower.starts_with("cargo not found") {
        return tr_string("build_sync.err_cargo_not_found")();
    }
    if lower.starts_with("arkdown not found") || lower.starts_with("configured arkdown executable")
    {
        return tr_string("build_sync.failure_arkdown_missing")();
    }
    if lower.contains("ohpm-rs >= 0.7.0 required") {
        return tr_string("build_sync.failure_ohpm_rs_missing")();
    }
    if lower == "arkdown installation cancelled" {
        return tr_string("build_sync.err_arkdown_install_cancelled")();
    }
    if lower == "arkdown installation timed out" {
        return tr_string("build_sync.err_arkdown_install_timed_out")();
    }
    if lower.starts_with("arkdown installation could not be verified") {
        return tr_string("build_sync.err_arkdown_install_unverified")();
    }
    if lower == "ohpm-rs installation cancelled" {
        return tr_string("build_sync.err_ohpm_rs_install_cancelled")();
    }
    if lower == "ohpm-rs installation timed out" {
        return tr_string("build_sync.err_ohpm_rs_install_timed_out")();
    }
    if lower == "installer channel disconnected" {
        return tr_string("build_sync.err_installer_disconnected")();
    }
    body.to_owned()
}

pub(crate) fn localize_resource_action(action: &mut open_deveco_core::CodeAction) {
    if action.kind.as_deref() == Some("quickfix.suppress")
        && let Some(rule) = action.title.strip_prefix("Suppress ")
    {
        action.title = format!("{} · {rule}", tr_string("code_linter.suppress")());
        return;
    }
    if action.kind.as_deref() == Some("quickfix")
        && let Some((verb, at)) = action.title.rsplit_once(" (")
        && let Some(key) = match verb {
            "Use an array literal" => Some("code_linter.array_fix"),
            "Use an object literal" => Some("code_linter.object_fix"),
            "Enable TLS certificate verification" => Some("code_linter.verify_fix"),
            "Disable WebView debugging" => Some("code_linter.debugging_fix"),
            "Use logical alignment" => Some("code_linter.direction_fix"),
            _ => None,
        }
    {
        action.title = format!("{} ({at}", tr_string(key)());
        return;
    }
    let Some((verb, name)) = action.title.split_once(" · ") else {
        return;
    };
    let key = match verb {
        "Create translation" => "resource_checks.create",
        "Insert placeholder translation" => "resource_checks.insert",
        "Remove redundant translation" => "resource_checks.remove",
        "Add missing plural categories" => "resource_checks.fill",
        _ => return,
    };
    action.title = format!("{} · {name}", tr_string(key)());
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LanguageOption {
    ZhCn,
    ZhTw,
    En,
    Ru,
}

impl LanguageOption {
    pub const ALL: [Self; 4] = [Self::ZhCn, Self::ZhTw, Self::En, Self::Ru];

    pub fn tag(self) -> &'static str {
        match self {
            Self::ZhCn => "zh-CN",
            Self::ZhTw => "zh-TW",
            Self::En => "en",
            Self::Ru => "ru",
        }
    }

    pub fn file_name(self) -> &'static str {
        match self {
            Self::ZhCn => "zh-CN.yaml",
            Self::ZhTw => "zh-TW.yaml",
            Self::En => "en.yaml",
            Self::Ru => "ru.yaml",
        }
    }

    pub fn native_name(self) -> &'static str {
        match self {
            Self::ZhCn => "简体中文",
            Self::ZhTw => "繁體中文",
            Self::En => "English",
            Self::Ru => "Русский",
        }
    }

    pub fn short_code(self) -> &'static str {
        match self {
            Self::ZhCn => "简",
            Self::ZhTw => "繁",
            Self::En => "EN",
            Self::Ru => "RU",
        }
    }

    pub fn from_tag(raw: &str) -> Option<Self> {
        let base = raw
            .trim()
            .split(['.', '@'])
            .next()
            .unwrap_or_default()
            .replace('_', "-")
            .to_ascii_lowercase();
        if base.is_empty() || base == "c" || base == "posix" {
            return None;
        }
        match base.as_str() {
            "zh" | "zh-cn" | "zh-sg" => Some(Self::ZhCn),
            "zh-tw" | "zh-hk" | "zh-mo" => Some(Self::ZhTw),
            tag if tag.starts_with("zh-hans") => Some(Self::ZhCn),
            tag if tag.starts_with("zh-hant") => Some(Self::ZhTw),
            tag if tag == "en" || tag.starts_with("en-") => Some(Self::En),
            tag if tag == "ru" || tag.starts_with("ru-") => Some(Self::Ru),
            _ => None,
        }
    }

    /// Detect the user's preferred UI language from the OS locale environment,
    /// falling back to English when unset or unsupported.
    pub fn system() -> Self {
        for var in ["LC_ALL", "LC_MESSAGES", "LANG"] {
            if let Ok(val) = std::env::var(var)
                && let Some(lang) = Self::from_tag(&val)
            {
                return lang;
            }
        }
        if let Ok(list) = std::env::var("LANGUAGE") {
            for item in list.split(':') {
                if let Some(lang) = Self::from_tag(item) {
                    return lang;
                }
            }
        }
        Self::En
    }

    fn embedded_yaml(self) -> &'static str {
        match self {
            Self::ZhCn => ZH_CN_YAML,
            Self::ZhTw => ZH_TW_YAML,
            Self::En => EN_YAML,
            Self::Ru => RU_YAML,
        }
    }
}

/// 响应式读取翻译文本（用于 `text(...)`、`button` 标签与 `accessibility_label`）。
pub fn tr(key: &'static str) -> impl Fn() -> SharedString + Copy + 'static {
    move || SharedString::from(nsh_core::t!(key))
}

/// 响应式读取 `String` 形式翻译文本（用于 `input().placeholder(...)`）。
pub fn tr_string(key: &'static str) -> impl Fn() -> String + Copy + 'static {
    move || nsh_core::t!(key)
}

/// 解析单个 YAML 文件为 NSH `add_translations` 所需的扁平化 `section.key -> value` 映射。
pub fn parse_yaml_translations(yaml: &str) -> Result<HashMap<String, String>, String> {
    let root: Value =
        serde_saphyr::from_str(yaml).map_err(|err| format!("YAML parse error: {err}"))?;
    let mut out = HashMap::new();
    flatten_value(None, &root, &mut out);
    Ok(out)
}

fn flatten_value(prefix: Option<&str>, value: &Value, out: &mut HashMap<String, String>) {
    match value {
        Value::Object(map) => {
            for (k, v) in map {
                let next_key = match prefix {
                    Some(p) => format!("{p}.{k}"),
                    None => k.clone(),
                };
                flatten_value(Some(&next_key), v, out);
            }
        }
        Value::String(s) => {
            if let Some(key) = prefix {
                out.insert(key.to_owned(), s.clone());
            }
        }
        Value::Number(n) => {
            if let Some(key) = prefix {
                out.insert(key.to_owned(), n.to_string());
            }
        }
        Value::Bool(b) => {
            if let Some(key) = prefix {
                out.insert(key.to_owned(), b.to_string());
            }
        }
        Value::Null | Value::Array(_) => {}
    }
}

fn load_language_entries(lang: LanguageOption) -> HashMap<String, String> {
    let mut entries = parse_yaml_translations(lang.embedded_yaml()).unwrap_or_else(|err| {
        log::error!("Failed to parse embedded {}: {err}", lang.file_name());
        HashMap::new()
    });

    // 若磁盘 `locales/<lang>.yaml` 存在（开发环境或外部定制语言包），允许热覆盖内置条目。
    let path = open_deveco_core::AppPaths::discover()
        .resource_dir
        .join("locales")
        .join(lang.file_name());
    match fs::read_to_string(&path) {
        Ok(raw) => match parse_yaml_translations(&raw) {
            Ok(disk_entries) => entries.extend(disk_entries),
            Err(err) => log::warn!("Ignoring invalid locale YAML {}: {err}", path.display()),
        },
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
        Err(err) => log::warn!("Failed to read locale YAML {}: {err}", path.display()),
    }

    entries
}

/// Read the selected language before the app has initialized NSH's bundle.
pub(crate) fn startup_message(lang: LanguageOption, key: &'static str) -> String {
    load_language_entries(lang)
        .remove(key)
        .unwrap_or_else(|| key.to_owned())
}

/// 加载全部 4 份 YAML 语言包并初始化当前语言（需在 `App()` 组件内调用）。
pub fn init_i18n(initial: LanguageOption) {
    let mut bundles: HashMap<String, HashMap<String, String>> = HashMap::new();

    let zh_cn = load_language_entries(LanguageOption::ZhCn);
    bundles.insert("zh-CN".to_owned(), zh_cn.clone());
    bundles.insert("zh".to_owned(), zh_cn);

    let zh_tw = load_language_entries(LanguageOption::ZhTw);
    bundles.insert("zh-TW".to_owned(), zh_tw.clone());
    bundles.insert("zh-Hant".to_owned(), zh_tw);

    bundles.insert("en".to_owned(), load_language_entries(LanguageOption::En));
    bundles.insert("ru".to_owned(), load_language_entries(LanguageOption::Ru));

    add_translations(bundles);
    apply_locale(initial);
}

/// 立即切换 NSH 运行时语言（所有 `tr(...)` / `t!(...)` 绑定自动实时重绘）。
pub fn apply_locale(lang: LanguageOption) {
    match Locale::parse(lang.tag()) {
        Some(locale) => set_locale(Some(locale)),
        None => log::warn!("Invalid locale tag {}", lang.tag()),
    }
}

#[cfg(test)]
mod tests;
