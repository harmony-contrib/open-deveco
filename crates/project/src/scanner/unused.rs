//! Saved-file inspection and recoverable cleanup. Treat ambiguous references as uses.
use super::{
    changes::{Change, commit, invalid, io},
    files::should_skip_entry,
    resources::index_resources,
};
use crate::ProjectManager;
use open_deveco_core::{CoreResult, UnusedResource};
use regex::Regex;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, HashSet},
    fs,
    path::{Path, PathBuf},
};

pub(crate) fn inspect(root: &Path) -> CoreResult<Vec<UnusedResource>> {
    let entries = index_resources(root)?;
    if entries.is_empty() {
        return Ok(Vec::new());
    }
    let root = root.canonicalize().map_err(io)?;
    let mut used = HashSet::new();
    let mut dynamic = HashSet::new();
    let refs = Regex::new(concat!(
        r"(?:\$(string|media|color|profile):|[a-zA-Z_0-9]+\.(string|media|color|profile)\.)",
        r"([a-zA-Z_0-9.-]+)"
    ))
    .unwrap();
    let calls = Regex::new(r#"\$(r|rawfile)\s*\(\s*([^)]*)"#).unwrap();
    let walker = ignore::WalkBuilder::new(&root)
        .standard_filters(false)
        .filter_entry(|e| {
            e.depth() == 0
                || !should_skip_entry(
                    &e.file_name().to_string_lossy(),
                    e.file_type().is_some_and(|t| t.is_dir()),
                )
        })
        .build();
    for e in walker {
        let entry = e.map_err(io)?;
        let path = entry.path();
        if !matches!(
            path.extension().and_then(|e| e.to_str()),
            Some(
                "ets"
                    | "ts"
                    | "js"
                    | "json5"
                    | "json"
                    | "jsonc"
                    | "xml"
                    | "cpp"
                    | "c"
                    | "h"
                    | "rs"
                    | "cj"
                    | "css"
                    | "html"
            )
        ) {
            continue;
        }
        if entry.file_type().is_some_and(|t| t.is_symlink()) {
            // A linked source may contain references that are not in the saved-file graph.
            return Ok(Vec::new());
        }
        if !entry.file_type().is_some_and(|t| t.is_file()) {
            continue;
        }
        let source = fs::read_to_string(path).map_err(io)?;
        if source.contains(r"\u0024") || source.contains(r"\x24") {
            return Ok(Vec::new());
        }
        for m in refs.captures_iter(&source) {
            let kind = m.get(1).or_else(|| m.get(2)).unwrap().as_str();
            if source[m.get(3).unwrap().end()..].starts_with(['$', '\\', '{']) {
                dynamic.extend(["string", "media", "color", "profile"]);
            }
            used.insert((kind.to_string(), m[3].to_string()));
        }
        for m in calls.captures_iter(&source) {
            let arg = m[2].split(',').next().unwrap_or_default().trim();
            let plain = arg.len() > 1
                && arg.starts_with(['"', '\'', '`'])
                && arg.as_bytes().first() == arg.as_bytes().last()
                && !arg.contains(['+', '\\', '$']);
            if &m[1] == "rawfile" {
                if plain {
                    used.insert(("rawfile".into(), arg[1..arg.len() - 1].to_string()));
                } else {
                    dynamic.insert("rawfile");
                }
            } else if !plain {
                dynamic.extend(["string", "media", "color", "profile"])
            }
        }
        if source.contains("getStringByName") || source.contains("getStringValueByName") {
            dynamic.insert("string");
        }
        if source.contains("getMedia") || source.contains("getDrawableDescriptorByName") {
            dynamic.insert("media");
        }
        if source.contains("getColorByName") {
            dynamic.insert("color");
        }
        if source.contains("getRawFile") || source.contains("rawfile/") {
            dynamic.insert("rawfile");
        }
    }
    let mut result = Vec::new();
    let mut revisions = BTreeMap::new();
    for entry in entries {
        let kind = entry.kind.as_str();
        if !matches!(kind, "string" | "color" | "profile" | "media" | "rawfile")
            || dynamic.contains(kind)
            || used.contains(&(entry.kind.clone(), entry.name.clone()))
        {
            continue;
        }
        // Some platform configurations are discovered by convention.
        if kind == "profile"
            && matches!(
                entry.name.as_str(),
                "backup_config"
                    | "easy_go"
                    | "insight_intent"
                    | "syscap"
                    | "pac"
                    | "custom_utds"
                    | "ark_data_schema"
                    | "agent_card"
                    | "theme_config"
            )
        {
            continue;
        }
        let file = entry.file_path;
        let revision = match revisions.entry(file.clone()) {
            std::collections::btree_map::Entry::Occupied(e) => *e.get(),
            std::collections::btree_map::Entry::Vacant(e) => {
                *e.insert(Sha256::digest(fs::read(&file).map_err(io)?).into())
            }
        };
        result.push(UnusedResource {
            file,
            kind: entry.kind,
            name: entry.name,
            line: entry.line,
            revision,
        });
    }
    Ok(result)
}

pub(crate) fn clean(
    project: &ProjectManager,
    root: &Path,
    selected: &[UnusedResource],
) -> CoreResult<PathBuf> {
    let root = root.canonicalize().map_err(io)?;
    let fresh = inspect(&root)?;
    if selected.is_empty() || selected.iter().any(|item| !fresh.contains(item)) {
        return Err(invalid(
            "Resource changed or is now in use. Inspect the project again.",
        ));
    }
    let mut files = BTreeMap::new();
    for item in selected {
        files.entry(&item.file).or_insert_with(Vec::new).push(item);
    }
    let parent = project
        .db_path()
        .parent()
        .ok_or_else(|| invalid("Missing recovery directory"))?
        .join("resource-backups");
    fs::create_dir_all(&parent).map_err(io)?;
    let backup = tempfile::Builder::new()
        .prefix("cleanup-")
        .tempdir_in(parent)
        .map_err(io)?;
    let mut changes = Vec::new();
    let mut assets = Vec::new();
    for (path, items) in files {
        let relative = path.strip_prefix(&root).map_err(invalid)?;
        let asset = items[0];
        let bytes = checked(path, asset)?;
        let copy = backup.path().join(relative);
        fs::create_dir_all(copy.parent().unwrap()).map_err(io)?;
        fs::write(&copy, &bytes).map_err(io)?;
        fs::set_permissions(&copy, path.metadata().map_err(io)?.permissions()).map_err(io)?;
        if matches!(asset.kind.as_str(), "string" | "color") {
            let text = String::from_utf8(bytes).map_err(invalid)?;
            let before: Value = json5::from_str(&text).map_err(invalid)?;
            let mut after = before.clone();
            for row in items {
                let list = after[&row.kind]
                    .as_array_mut()
                    .ok_or_else(|| invalid("Invalid resource list"))?;
                let old = list.len();
                list.retain(|v| v["name"] != row.name);
                if old != list.len() + 1 {
                    return Err(invalid("Missing or ambiguous resource"));
                }
            }
            let next = open_deveco_json5_edit::patch(&text, &before, &after).map_err(invalid)?;
            if serde_json::from_str::<Value>(&text).is_ok() {
                serde_json::from_str::<Value>(&next).map_err(invalid)?;
            }
            changes.push(Change {
                path: path.clone(),
                original: Some(text),
                next,
            });
        } else {
            assets.push((asset, relative.to_path_buf()));
        }
    }
    // Keep byte-for-byte copies of binary assets outside the workspace, even on failure.
    let recovery = backup.keep();
    let mut removed = Vec::new();
    let result = (|| {
        for (row, relative) in &assets {
            checked(&row.file, row)?;
            fs::remove_file(&row.file).map_err(io)?;
            removed.push(relative);
        }
        commit(project, &root, &changes, "Remove unused resources")
    })();
    if let Err(err) = result {
        let mut errors = vec![err.to_string(), format!("Backup: {}", recovery.display())];
        for relative in removed {
            if let Err(e) = restore(&recovery.join(relative), &root.join(relative)) {
                errors.push(e.to_string())
            }
        }
        return Err(io(errors.join("\n")));
    }
    Ok(recovery)
}

fn checked(path: &Path, row: &UnusedResource) -> CoreResult<Vec<u8>> {
    if path.canonicalize().map_err(io)? != path
        || !path.symlink_metadata().map_err(io)?.is_file()
        || path.metadata().map_err(io)?.permissions().readonly()
    {
        return Err(invalid("Unsafe resource path"));
    }
    let bytes = fs::read(path).map_err(io)?;
    if <[u8; 32]>::from(Sha256::digest(&bytes)) != row.revision {
        return Err(invalid("Resource revision changed"));
    }
    Ok(bytes)
}

fn restore(copy: &Path, target: &Path) -> std::io::Result<()> {
    let mut original = fs::File::open(copy)?;
    let mut file = fs::File::create_new(target)?;
    std::io::copy(&mut original, &mut file)?;
    file.set_permissions(original.metadata()?.permissions())
}

#[cfg(test)]
mod tests {
    use super::*;
    use open_deveco_core::ProjectService;
    fn file(root: &Path, relative: &str, text: &str) {
        let path = root.join(relative);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap()
    }
    #[test]
    fn cleanup_preserves_live_references_variants_comments_and_backups() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("project");
        let service = ProjectManager::with_db_path(temp.path().join("state.db"));
        let base = root.join("entry/src/main");
        file(
            &base,
            "module.json5",
            "{module:{icon:'$media:icon',pages:'$profile:routes'}}",
        );
        file(
            &base,
            "ets/page.ets",
            r#"$r("app.string.title"); $rawfile('images/use.png')"#,
        );
        file(
            &base,
            "resources/base/element/string.json",
            "{ string: [// keep me\n{name:'title',value:'$color:bg'},{name:'unused',value:'old'}]}",
        );
        file(
            &base,
            "resources/en/element/string.json",
            "{ string: [{name:'title',value:'Name'}]}",
        );
        file(
            &base,
            "resources/base/element/color.json",
            "{color:[{name:'bg',value:'#000'}]}",
        );
        for p in [
            "base/media/icon.png",
            "base/media/old.png",
            "base/profile/routes.json",
            "base/profile/stale.json",
            "rawfile/images/use.png",
        ] {
            file(&base.join("resources"), p, "{}")
        }
        let rows = service.unused_resources(&root).unwrap();
        assert_eq!(rows.len(), 3, "{rows:?}");
        let backup = service.clean_unused_resources(&root, &rows).unwrap();
        let relative = "entry/src/main/resources/base/media/old.png";
        assert!(!root.join(relative).exists());
        assert_eq!(fs::read(backup.join(relative)).unwrap(), b"{}");
        let updated = fs::read_to_string(base.join("resources/base/element/string.json")).unwrap();
        assert!(
            updated.contains("// keep me")
                && updated.contains("title")
                && !updated.contains("unused")
        );
        assert!(service.unused_resources(&root).unwrap().is_empty());
    }
    #[test]
    fn stale_batch_and_dynamic_lookups_never_delete_assets() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("project");
        let service = ProjectManager::with_db_path(temp.path().join("state.db"));
        let media = "entry/src/main/resources/base/media/photo.png";
        file(&root, media, "abc");
        file(
            &root,
            "entry/src/main/resources/base/profile/keep.json",
            "{}",
        );
        let rows = inspect(&root).unwrap();
        assert_eq!(rows.len(), 2);
        file(&root, media, "new");
        assert!(clean(&service, &root, &rows).is_err());
        assert_eq!(inspect(&root).unwrap().len(), 2);
        let rows = inspect(&root).unwrap();
        file(
            &root,
            "library/src/main/ets/Other.ets",
            "$r('app.media.photo')",
        );
        assert!(clean(&service, &root, &rows).is_err());
        assert_eq!(inspect(&root).unwrap().len(), 1);
        file(&root, "library/src/main/ets/Other.ets", "$r(variable)");
        assert!(inspect(&root).unwrap().is_empty());
        assert!(root.join(media).exists());
    }
}
