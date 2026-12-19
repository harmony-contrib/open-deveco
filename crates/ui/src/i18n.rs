//! 基于独立 YAML 语言包的多语言支持（简体中文 / 繁體中文 / English / Русский）。
//!
//! 仓库根目录 `locales/*.yaml` 每个语言对应一个独立 YAML 文件：
//! - `locales/zh-CN.yaml` (简体中文)
//! - `locales/zh-TW.yaml` (繁體中文)
//! - `locales/en.yaml` (English)
//! - `locales/ru.yaml` (Русский)

use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;

use nsh_core::platform::Locale;
use nsh_core::prelude::*;
use serde_json::Value;

const ZH_CN_YAML: &str = include_str!("../../../locales/zh-CN.yaml");
const ZH_TW_YAML: &str = include_str!("../../../locales/zh-TW.yaml");
const EN_YAML: &str = include_str!("../../../locales/en.yaml");
const RU_YAML: &str = include_str!("../../../locales/ru.yaml");

pub(crate) fn diagnostic_message(d: &open_deveco_core::Diagnostic) -> String {
    let key = match d.code.as_deref() {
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

pub(crate) fn localize_resource_action(action: &mut open_deveco_core::CodeAction) {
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
        let norm = raw.trim().to_ascii_lowercase();
        match norm.as_str() {
            "zh" | "zh-cn" | "zh_cn" | "zh-hans" => Some(Self::ZhCn),
            "zh-tw" | "zh_tw" | "zh-hk" | "zh-hant" | "zh_hant" => Some(Self::ZhTw),
            "en" | "en-us" | "en-gb" => Some(Self::En),
            "ru" | "ru-ru" => Some(Self::Ru),
            _ => None,
        }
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

fn candidate_locale_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Ok(cwd) = std::env::current_dir() {
        dirs.push(cwd.join("locales"));
    }
    if let Ok(exe) = std::env::current_exe()
        && let Some(parent) = exe.parent()
    {
        dirs.push(parent.join("locales"));
        if let Some(grandparent) = parent.parent() {
            dirs.push(grandparent.join("locales"));
        }
    }
    dirs
}

fn load_language_entries(lang: LanguageOption) -> HashMap<String, String> {
    let mut entries = parse_yaml_translations(lang.embedded_yaml()).unwrap_or_else(|err| {
        log::error!("Failed to parse embedded {}: {err}", lang.file_name());
        HashMap::new()
    });

    // 若磁盘 `locales/<lang>.yaml` 存在（开发环境或外部定制语言包），允许热覆盖内置条目。
    for dir in candidate_locale_dirs() {
        let path = dir.join(lang.file_name());
        if path.is_file() {
            match fs::read_to_string(&path) {
                Ok(raw) => match parse_yaml_translations(&raw) {
                    Ok(disk_entries) => {
                        entries.extend(disk_entries);
                        break;
                    }
                    Err(err) => {
                        log::warn!("Ignoring invalid locale YAML {}: {err}", path.display());
                    }
                },
                Err(err) => {
                    log::warn!("Failed to read locale YAML {}: {err}", path.display());
                }
            }
        }
    }

    entries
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
mod tests {
    use std::collections::BTreeSet;

    use super::*;

    #[test]
    fn all_four_locale_yaml_files_parse_with_matching_keys() {
        let zh_cn = parse_yaml_translations(ZH_CN_YAML).expect("zh-CN.yaml must parse");
        assert!(!zh_cn.is_empty());
        let expected_keys: BTreeSet<&String> = zh_cn.keys().collect();

        for lang in [LanguageOption::ZhTw, LanguageOption::En, LanguageOption::Ru] {
            let map = parse_yaml_translations(lang.embedded_yaml())
                .unwrap_or_else(|e| panic!("{} failed to parse: {e}", lang.file_name()));
            let actual_keys: BTreeSet<&String> = map.keys().collect();
            assert_eq!(
                actual_keys,
                expected_keys,
                "key mismatch between zh-CN.yaml and {}",
                lang.file_name()
            );
        }
    }
}
