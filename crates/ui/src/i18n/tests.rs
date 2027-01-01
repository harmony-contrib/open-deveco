//! Keep literal UI copy out of production view constructors. Device payloads,
//! file patterns, code samples and format names have to stay verbatim.
use super::*;
use regex::Regex;
use std::collections::{BTreeSet, HashMap};
use std::path::Path;

fn verbatim(value: &str) -> bool {
    matches!(
        value,
        "Markdown"
            | "SHA256withECDSA"
            | "base, zh_CN, en_US, dark, tablet"
            | "arkui, hvigor, ohpm"
            | "code-linter.json5"
            | "**/*.ets, **/*.rs"
            | "Open-DevEco {}"
            | "overrides  ·  {v}"
            | "Hello World"
            // Internal cancellation markers discarded by the request scheduler.
            | "superseded diagnostics"
            | "superseded folding"
    ) || value.starts_with("const message = ")
}

fn sources(path: &Path, visit: &mut impl FnMut(&Path)) {
    for entry in path.read_dir().unwrap() {
        let entry = entry.unwrap();
        let path = entry.path();
        let stem = path.file_stem().unwrap().to_string_lossy();
        if matches!(&*stem, "tests" | "test") || stem.ends_with("_tests") {
            continue;
        }
        if entry.file_type().unwrap().is_dir() {
            sources(&path, visit);
        } else if path.extension().is_some_and(|ext| ext == "rs") {
            visit(&path);
        }
    }
}

#[test]
fn visible_labels_and_action_errors_use_locale_keys() {
    let calls = Regex::new(r#"\b(?:text|badge_pill|scope_chip|(?:secondary|primary)_button|accessibility_label|tooltip|placeholder|CoreError::(?:ProcessFailed|InvalidInput|Internal))\(\s*(?:\|\|\s*)?(?:format!\(\s*)?"([^"\n]*)""#).unwrap();
    let words = Regex::new(r"\p{Han}|[a-z]{3}").unwrap();
    let interpolated = Regex::new(r"\{[^}]*\}").unwrap();
    let mut violations = Vec::new();
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    sources(&src, &mut |path| {
        let contents = std::fs::read_to_string(path).unwrap();
        let mut test_indent = None;
        let mut body = String::new();
        for line in contents.lines() {
            let trimmed = line.trim_start();
            let indent = line.len() - trimmed.len();
            if test_indent.is_none()
                && (trimmed.starts_with("#[cfg(test)]") || trimmed.starts_with("#[test]"))
            {
                test_indent = Some(indent);
            }
            if let Some(n) = test_indent {
                if indent == n && (trimmed == "}" || trimmed.ends_with(';')) {
                    test_indent = None;
                }
            } else if !trimmed.starts_with("//") {
                body.push_str(line);
            }
            body.push('\n');
        }
        for capture in calls.captures_iter(&body) {
            let value = &capture[1];
            if !verbatim(value) && words.is_match(&interpolated.replace_all(value, "")) {
                let line = body[..capture.get(0).unwrap().start()].lines().count();
                violations.push(format!(
                    "{}:{line} {value}",
                    path.strip_prefix(&src).unwrap().display()
                ));
            }
        }
    });
    violations.sort();
    assert!(violations.is_empty(), "{}", violations.join("\n"));
}

#[test]
fn startup_errors_follow_the_selected_language_before_mounting() {
    for (language, prefix) in [
        (LanguageOption::En, "Could not load recent projects"),
        (LanguageOption::Ru, "Не удалось загрузить недавние проекты"),
        (LanguageOption::ZhTw, "無法讀取最近專案"),
        (LanguageOption::ZhCn, "无法读取最近项目"),
    ] {
        assert_eq!(startup_message(language, "failures.recent"), prefix);
    }
}

#[test]
fn all_four_locale_yaml_files_parse_with_matching_keys() {
    let zh_cn = parse_yaml_translations(ZH_CN_YAML).expect("zh-CN.yaml must parse");
    assert!(!zh_cn.is_empty());
    let expected_keys: BTreeSet<&String> = zh_cn.keys().collect();
    let placeholder = Regex::new(r"%\{[a-zA-Z0-9_]+\}").unwrap();
    let variables = |text: &str| {
        placeholder
            .find_iter(text)
            .map(|m| m.as_str().to_owned())
            .collect::<BTreeSet<_>>()
    };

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
        for (key, value) in &map {
            assert_eq!(
                variables(&zh_cn[key]),
                variables(value),
                "placeholder mismatch at {key} in {}",
                lang.file_name()
            );
        }
    }
}

#[test]
fn arkdown_messages_render_interpolated_values_in_all_locales() {
    let current = "0.1.9";
    let min = "0.1.10";
    let ext = "hap";
    let dir = "/tmp/arkdown-out";
    for lang in LanguageOption::ALL {
        let entries = parse_yaml_translations(lang.embedded_yaml())
            .unwrap_or_else(|e| panic!("{} failed to parse: {e}", lang.file_name()));
        let translations = nsh_core::i18n::Translations::from_map(HashMap::from([(
            lang.tag().to_owned(),
            entries,
        )]));

        let upgrade = translations.translate(
            lang.tag(),
            "build_sync.upgrading_arkdown",
            &[("current", current.to_owned()), ("min", min.to_owned())],
        );
        assert!(upgrade.contains(current), "{}: {upgrade}", lang.tag());
        assert!(upgrade.contains(min), "{}: {upgrade}", lang.tag());
        assert!(
            !upgrade.contains('{') && !upgrade.contains('}'),
            "{}: unresolved placeholder in {upgrade}",
            lang.tag()
        );

        let no_artifact = translations.translate(
            lang.tag(),
            "build_sync.err_arkdown_no_artifact",
            &[("ext", ext.to_owned()), ("dir", dir.to_owned())],
        );
        assert!(
            no_artifact.contains(&format!(".{ext}")),
            "{}: {no_artifact}",
            lang.tag()
        );
        assert!(no_artifact.contains(dir), "{}: {no_artifact}", lang.tag());
        assert!(
            !no_artifact.contains('{') && !no_artifact.contains('}'),
            "{}: unresolved placeholder in {no_artifact}",
            lang.tag()
        );
    }
}

#[test]
fn language_preferences_recognize_platform_and_script_tags() {
    for (tag, locale) in [
        (" en_US ", LanguageOption::En),
        ("RU_ru", LanguageOption::Ru),
        ("zh_Hans", LanguageOption::ZhCn),
        ("zh-Hans_CN", LanguageOption::ZhCn),
        ("zh_HANT_TW", LanguageOption::ZhTw),
        ("zh_HK", LanguageOption::ZhTw),
    ] {
        assert_eq!(LanguageOption::from_tag(tag), Some(locale));
    }
    assert_eq!(LanguageOption::from_tag("zh_unknown"), None);
}

#[test]
fn arkdown_update_messages_interpolate_versions_in_all_four_locales() {
    for lang in [
        LanguageOption::ZhCn,
        LanguageOption::ZhTw,
        LanguageOption::En,
        LanguageOption::Ru,
    ] {
        let map = parse_yaml_translations(lang.embedded_yaml())
            .unwrap_or_else(|error| panic!("{} failed to parse: {error}", lang.file_name()));
        for key in [
            "build_sync.upgrading_arkdown",
            "build_sync.arkdown_update_message",
            "build_sync.arkdown_update_deferred",
            "build_sync.arkdown_update_cancelled",
        ] {
            let template = map
                .get(key)
                .unwrap_or_else(|| panic!("{} is missing {key}", lang.file_name()));
            assert!(
                template.contains("%{current}") && template.contains("%{min}"),
                "{} {key} must use %{{current}} and %{{min}}: {template}",
                lang.file_name()
            );
            let rendered = template
                .replace("%{current}", "0.1.9")
                .replace("%{min}", "0.1.10");
            assert!(
                rendered.contains("0.1.9") && rendered.contains("0.1.10"),
                "{} {key} lost versions: {rendered}",
                lang.file_name()
            );
            assert!(
                !rendered.contains("%{")
                    && !rendered.contains("{current}")
                    && !rendered.contains("{min}"),
                "{} {key} left a placeholder: {rendered}",
                lang.file_name()
            );
        }
        for key in [
            "build_sync.arkdown_update_title",
            "build_sync.arkdown_update_current",
            "build_sync.arkdown_update_required",
            "build_sync.arkdown_update_command",
            "build_sync.arkdown_update_target",
            "build_sync.arkdown_update_consent",
            "build_sync.arkdown_update_defer",
            "build_sync.arkdown_update_cancel",
            "build_sync.arkdown_update_confirm",
        ] {
            assert!(
                map.contains_key(key),
                "{} is missing {key}",
                lang.file_name()
            );
        }
    }
}
