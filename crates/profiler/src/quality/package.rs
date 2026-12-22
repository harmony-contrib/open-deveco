use super::report::Run;
use open_deveco_core::{
    AppAnalyzerCategory::Compliance, AppQualityRequest, CoreError, CoreResult, QualityRule::*,
    QualitySource,
};
use serde_json::Value;
use std::{fs, io::Read, path::Path};

fn invalid(e: impl std::fmt::Display) -> CoreError {
    CoreError::InvalidInput(e.to_string())
}

fn config(
    root: &Path,
    path: &Path,
    marker: &str,
) -> CoreResult<(Option<Value>, Option<QualitySource>)> {
    if !path.try_exists().map_err(invalid)? {
        return Ok((None, None));
    }
    let path = path.canonicalize().map_err(invalid)?;
    let relative = path.strip_prefix(root).map_err(invalid)?.to_owned();
    let info = fs::metadata(&path).map_err(invalid)?;
    if !info.is_file() || info.len() > 4 * 1024 * 1024 {
        return Err(invalid("Invalid profile size"));
    }
    let raw = fs::read_to_string(&path).map_err(invalid)?;
    let value = json5::from_str(&raw)
        .map_err(|_| invalid(format!("Invalid JSON5 in {}", relative.display())))?;
    let line = raw.lines().position(|l| l.contains(marker)).unwrap_or(0) + 1;
    Ok((
        Some(value),
        Some(QualitySource {
            path: relative,
            line,
            column: 1,
        }),
    ))
}

fn check_hap(path: &Path, r: &AppQualityRequest) -> CoreResult<(f64, Option<f64>, Option<bool>)> {
    let file = fs::File::open(path).map_err(invalid)?;
    let metadata = file.metadata().map_err(invalid)?;
    if !metadata.is_file() || metadata.len() > 2 * 1024 * 1024 * 1024 {
        return Err(invalid("Invalid HAP size"));
    }
    let mut archive = zip::ZipArchive::new(file).map_err(invalid)?;
    let mut manifest = String::new();
    archive
        .by_name("module.json")
        .map_err(invalid)?
        .take(4 * 1024 * 1024)
        .read_to_string(&mut manifest)
        .map_err(invalid)?;
    let data: Value =
        serde_json::from_str(&manifest).map_err(|_| invalid("Invalid HAP manifest"))?;
    if data.pointer("/app/bundleName").and_then(Value::as_str) != Some(&r.launch.bundle_name)
        || data.pointer("/module/name").and_then(Value::as_str) != r.launch.module_name.as_deref()
    {
        return Err(invalid("HAP does not match the selected bundle and module"));
    }
    let debug = data.pointer("/app/debug").and_then(Value::as_bool);
    let mut compressed = None;
    for index in 0..archive.len() {
        let entry = archive.by_index(index).map_err(invalid)?;
        if entry.name().map_err(invalid)?.starts_with("resources/") && entry.size() > 0 {
            *compressed.get_or_insert(false) |=
                entry.compression() != zip::CompressionMethod::Stored;
        }
    }
    Ok((
        metadata.len() as f64 / 1048576.,
        compressed.map(|enabled| (!enabled) as u8 as f64),
        debug,
    ))
}

pub(super) fn inspect(r: &AppQualityRequest, run: &mut Run<'_>) -> CoreResult<()> {
    let root = r.project_root.canonicalize().map_err(invalid)?;
    let (profile, p_src) = config(
        &root,
        &r.module_root.join("build-profile.json5"),
        "obfuscation",
    )?;
    let (manifest, m_src) = config(
        &root,
        &r.module_root.join("src/main/module.json5"),
        "requestPermissions",
    )?;
    let (app, a_src) = config(&root, &root.join("AppScope/app.json5"), "debug")?;
    let archive = r.package.as_ref().map(|p| check_hap(p, r)).transpose()?;
    run.check(Compliance, PackageMiB, archive.map(|a| a.0), None);
    run.check(
        Compliance,
        Compression,
        archive.and_then(|a| a.1),
        p_src.clone(),
    );
    let obfuscation = profile.map(|p| {
        let key = "/arkOptions/obfuscation/ruleOptions/enable";
        let enabled = p
            .get("buildOptionSet")
            .and_then(Value::as_array)
            .and_then(|items| items.iter().find(|it| it["name"] == "release"))
            .and_then(|release| release.pointer(key))
            .or_else(|| p.get("buildOption")?.pointer(key))
            .and_then(Value::as_bool);
        f64::from(enabled != Some(true))
    });
    run.check(Compliance, Obfuscation, obfuscation, p_src);
    let debug = archive
        .and_then(|a| a.2)
        .or_else(|| app?.pointer("/app/debug")?.as_bool());
    run.check(Compliance, Debuggable, debug.map(f64::from), a_src);
    let missing = manifest.as_ref().and_then(|m| m.get("module")).map(|m| {
        m.get("requestPermissions")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter(|p| {
                p.get("usedScene").is_some()
                    && p["reason"].as_str().is_none_or(|s| s.trim().is_empty())
            })
            .count() as f64
    });
    run.check(Compliance, PermissionReason, missing, m_src);
    Ok(())
}

fn api(value: &Value) -> Option<u64> {
    value.as_u64().or_else(|| {
        let text = value.as_str()?;
        text.strip_suffix(')')
            .and_then(|v| v.rsplit_once('('))
            .map_or(text, |(_, n)| n)
            .parse()
            .ok()
    })
}

fn exposed(item: &Value) -> bool {
    item["exported"] == true
        && item["permissions"].as_array().is_none_or(Vec::is_empty)
        && !item["skills"].as_array().is_some_and(|skills| {
            !skills.is_empty()
                && skills.iter().all(|skill| {
                    skill["permissions"]
                        .as_array()
                        .is_some_and(|p| !p.is_empty())
                })
        })
}

pub(super) fn inspect_manifest(r: &AppQualityRequest, run: &mut Run<'_>) -> CoreResult<()> {
    use open_deveco_core::AppAnalyzerCategory::{Compatibility, Security};
    let root = r.project_root.canonicalize().map_err(invalid)?;
    let (manifest, source) = config(
        &root,
        &r.module_root.join("src/main/module.json5"),
        "abilities",
    )?;
    let module = manifest.as_ref().and_then(|m| m.get("module"));
    let abilities = module.and_then(|m| m["abilities"].as_array());
    if run.settings.categories.contains(&Compatibility) {
        run.check(
            Compatibility,
            DeviceTypes,
            module.map(|m| {
                f64::from(m["deviceTypes"].as_array().is_none_or(|types| {
                    types.is_empty()
                        || types
                            .iter()
                            .any(|v| v.as_str().is_none_or(|s| s.trim().is_empty()))
                }))
            }),
            source.clone(),
        );
        let constrained = abilities.map(|entries| {
            entries
                .iter()
                .filter(|ability| {
                    matches!(
                        ability["orientation"].as_str(),
                        Some(
                            "portrait"
                                | "landscape"
                                | "portrait_inverted"
                                | "landscape_inverted"
                                | "locked"
                        )
                    ) || ability["supportWindowMode"]
                        .as_array()
                        .is_some_and(|modes| modes.len() == 1 && modes[0] == "fullscreen")
                })
                .count() as f64
        });
        run.check(Compatibility, FoldableLayout, constrained, source.clone());
        let (project, product_source) = config(
            &root,
            &root.join("build-profile.json5"),
            "compatibleSdkVersion",
        )?;
        let invalid_api = project
            .as_ref()
            .and_then(|p| {
                p.pointer("/app/products")?
                    .as_array()?
                    .iter()
                    .find(|p| p["name"] == r.product)
            })
            .and_then(|p| {
                let min = api(&p["compatibleSdkVersion"])?;
                let target =
                    api(&p["targetSdkVersion"]).or_else(|| api(&p["compileSdkVersion"]))?;
                Some(f64::from(min == 0 || min > target))
            });
        run.check(Compatibility, ApiRange, invalid_api, product_source);
    }
    if run.settings.categories.contains(&Security) {
        let unprotected = abilities.map(|entries| {
            entries
                .iter()
                .filter(|ability| {
                    exposed(ability)
                        && !ability["skills"].as_array().is_some_and(|skills| {
                            skills.len() == 1
                                && skills[0]["actions"].as_array().is_some_and(|actions| {
                                    actions.len() == 1 && actions[0] == "ohos.want.action.home"
                                })
                        })
                })
                .count() as f64
        });
        run.check(Security, UnprotectedAbilities, unprotected, source.clone());
        let extensions = module.map(|m| {
            m["extensionAbilities"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|e| exposed(e))
                .count() as f64
        });
        run.check(Security, UnprotectedExtensions, extensions, source);
    }
    Ok(())
}
