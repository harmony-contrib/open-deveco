use super::{Call, Check, catalog::Api};
use crate::json5_validator::sdk;
use regex::Regex;
use std::{
    path::{Path, PathBuf},
    sync::LazyLock,
};

static INCLUDE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"(?m)^\s*#\s*include\s*[<"]([\w./-]+)[>"]"#).unwrap());
static CALL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?m)\b([A-Za-z_]\w*)\s*\(").unwrap());
static LIBRARY: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"@library\s+lib([\w.-]+)\.so").unwrap());
static TRIVIA: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?s)/\*.*?\*/|//[^\n]*|"(?:\\.|[^"\\])*"|'(?:\\.|[^'\\])*'"#).unwrap()
});

fn header(dirs: &[PathBuf], include: &str) -> Option<PathBuf> {
    if Path::new(include)
        .components()
        .any(|c| !matches!(c, std::path::Component::Normal(_)))
    {
        return None;
    }
    dirs.iter()
        .flat_map(|d| {
            ["native/sysroot/usr/include", "native/include"].map(|p| d.join(p).join(include))
        })
        .find(|p| p.is_file())
}

fn capability(dirs: &[PathBuf], include: &str, path: Option<&Path>) -> Option<String> {
    let library = path
        .and_then(|p| std::fs::read_to_string(p).ok())
        .and_then(|s| LIBRARY.captures(&s).map(|m| m[1].to_string()));
    let stem = Path::new(include).file_stem()?.to_str()?;
    for d in dirs {
        let native = d.join("native");
        if let Some(v) = sdk::json(&native.join("nativeapi_syscap_config.json"))
            && let Some((name, _)) = v
                .as_object()?
                .iter()
                .find(|(_, a)| a.as_array().is_some_and(|a| a.iter().any(|h| h == include)))
        {
            return Some(name.clone());
        }
        if let Some(v) = sdk::json(&native.join("ndk_system_capability.json"))
            && let Some(cap) = v[library.as_deref().unwrap_or(stem)].as_str()
        {
            return Some(cap.to_owned());
        }
    }
    None
}

pub(super) fn inspect(check: &mut Check<'_>) {
    let source = check.source;
    let comments = TRIVIA
        .find_iter(source)
        .map(|m| m.range())
        .collect::<Vec<_>>();
    let ignored = |start: usize| {
        comments
            .get(comments.partition_point(|r| r.end <= start))
            .is_some_and(|r| r.contains(&start))
    };
    for include in INCLUDE.captures_iter(source) {
        if ignored(include.get(0).unwrap().start()) {
            continue;
        }
        let m = include.get(1).unwrap();
        let name = m.as_str();
        let path = header(&check.env.dirs, name);
        let cap = capability(&check.env.dirs, name, path.as_deref());
        let old_path = header(&check.env.previous, name);
        let old_cap = capability(&check.env.previous, name, old_path.as_deref());
        let mut matched = false;
        if path.is_some() || old_path.is_some() {
            for candidate in CALL.captures_iter(source) {
                let token = candidate.get(1).unwrap();
                if ignored(token.start()) {
                    continue;
                }
                let old = old_path
                    .as_ref()
                    .and_then(|file| check.catalog.native(file, token.as_str()));
                let Some(mut api) = path
                    .as_ref()
                    .and_then(|p| check.catalog.native(p, token.as_str()))
                else {
                    if old.is_some() && check.env.exact {
                        check.missing(token.as_str(), token.range());
                    }
                    continue;
                };
                matched = true;
                api.cap = api.cap.or_else(|| cap.clone());
                check.call(Call {
                    symbol: token.as_str(),
                    span: token.range(),
                    statement: None,
                    safe: false,
                    api,
                    old,
                });
            }
        }
        if !matched && cap.is_some() {
            check.call(Call {
                symbol: name,
                span: m.range(),
                statement: None,
                safe: false,
                api: Api {
                    cap: cap.clone(),
                    ..Default::default()
                },
                old: None,
            });
        }
        if let (Some(old), Some(now)) = (old_cap, cap)
            && old != now
        {
            check.push(
                name,
                m.range(),
                "ohos-native-syscap-change",
                format!("{name} requires {now} instead of {old} in the target SDK."),
            );
        }
    }
}
