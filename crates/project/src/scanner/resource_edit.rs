use super::{
    changes::{Change, commit, invalid, io},
    resources::{directories, index_resources},
    search,
};
use open_deveco_core::{
    CoreResult, ProjectService, ResourceCatalog, ResourceEdit, ResourceThumbnail,
    WorkspaceSearchOptions,
};
use serde_json::{Value, json};
use std::{
    collections::BTreeSet,
    fs,
    path::{Path, PathBuf},
};

pub(crate) fn catalog(root: &Path) -> CoreResult<ResourceCatalog> {
    let root = root.canonicalize().map_err(io)?;
    let mut qualifiers = BTreeSet::from(["base".to_owned()]);
    let mut catalog = ResourceCatalog::default();
    for (_, dir) in directories(&root) {
        for entry in fs::read_dir(&dir).map_err(io)? {
            let entry = entry.map_err(io)?;
            let name = entry.file_name().to_string_lossy().to_string();
            if entry.file_type().map_err(io)?.is_dir()
                && valid_id(&name)
                && name != "rawfile"
                && name != "resfile"
            {
                qualifiers.insert(name);
            }
        }
        catalog.directories.push(dir);
    }
    catalog.qualifiers = qualifiers.into_iter().collect();
    let refs = regex::Regex::new(
        r#"(?:\bapp\.([\w]+)\.([\w.-]+)|\$(\w+):([\w.-]+)|\$rawfile\s*\(\s*['"]([^'"]+)['"])"#,
    )
    .map_err(invalid)?;
    let options = WorkspaceSearchOptions {
        include_globs: vec!["*.{ets,ts,js,json,json5,xml,cpp,h,rs,cj}".into()],
        ..Default::default()
    };
    for path in search::paths(&root, &options)? {
        let Some(text) = search::read(&path)? else {
            continue;
        };
        for caps in refs.captures_iter(&text) {
            let expr = if let Some(raw) = caps.get(5) {
                format!("$rawfile('{}')", raw.as_str())
            } else {
                let i = if caps.get(1).is_some() { 1 } else { 3 };
                format!("$r('app.{}.{}')", &caps[i], &caps[i + 1])
            };
            catalog.references.insert(expr);
        }
    }
    Ok(catalog)
}

fn valid_id(s: &str) -> bool {
    !s.is_empty()
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

/// Patch only the requested scalar through the shared comment-preserving editor.
fn patch(text: &str, edit: &ResourceEdit) -> CoreResult<String> {
    let old: Value = json5::from_str(text).map_err(invalid)?;
    let mut doc = old.clone();
    let list = doc
        .as_object_mut()
        .ok_or_else(|| invalid("Expected an element object"))?
        .entry(edit.kind.clone())
        .or_insert_with(|| json!([]))
        .as_array_mut()
        .ok_or_else(|| invalid("Expected a resource array"))?;
    let mut matches = list
        .iter_mut()
        .filter(|v| v["name"].as_str() == Some(&edit.name));
    match (matches.next(), edit.expected.as_deref()) {
        (Some(row), Some(expected))
            if matches.next().is_none() && row["value"].as_str() == Some(expected) =>
        {
            row["value"] = json!(edit.value);
        }
        (None, None) => list.push(json!({"name":edit.name,"value":edit.value})),
        _ => {
            return Err(invalid(
                "Resource changed or is ambiguous. Refresh and try again.",
            ));
        }
    }
    open_deveco_json5_edit::patch(text, &old, &doc).map_err(invalid)
}

pub(crate) fn upsert(
    service: &dyn ProjectService,
    root: &Path,
    edit: &ResourceEdit,
) -> CoreResult<PathBuf> {
    let root = root.canonicalize().map_err(io)?;
    if !directories(&root).iter().any(|(_, p)| *p == edit.directory)
        || !valid_id(&edit.qualifier)
        || matches!(edit.qualifier.as_str(), "rawfile" | "resfile")
        || !matches!(edit.kind.as_str(), "string" | "color" | "float")
        || !valid_id(&edit.name)
    {
        return Err(invalid("Invalid resource target"));
    }
    let mut dir = edit.directory.clone();
    for component in [&edit.qualifier, "element"] {
        dir.push(component);
        if dir.is_symlink() {
            return Err(invalid("Symlinked resource directory"));
        }
        if !dir.try_exists().map_err(io)? {
            if edit.expected.is_some() {
                return Err(invalid("Missing resource directory"));
            }
            fs::create_dir(&dir).map_err(io)?;
        }
        if !dir.is_dir() || dir.canonicalize().map_err(io)? != dir {
            return Err(invalid("Invalid resource path"));
        }
    }
    let mut existing = index_resources(&root)?.into_iter().filter(|r| {
        r.file_path.parent() == Some(dir.as_path()) && r.name == edit.name && r.kind == edit.kind
    });
    let path = if let Some(entry) = existing.next() {
        if existing.next().is_some() {
            return Err(invalid("Duplicate resource name"));
        }
        entry.file_path
    } else {
        let json = dir.join(format!("{}.json", edit.kind));
        let json5 = dir.join(format!("{}.json5", edit.kind));
        if !json.exists() && json5.exists() {
            json5
        } else {
            json
        }
    };
    if path.is_symlink() {
        return Err(invalid("Symlinked resource file"));
    }
    let original = path
        .try_exists()
        .map_err(io)?
        .then(|| super::files::read_project_file(&path))
        .transpose()?;
    let next = patch(original.as_deref().unwrap_or("{\n}\n"), edit)?;
    commit(
        service,
        &root,
        &[Change {
            path: path.clone(),
            original,
            next,
        }],
        "Edit Resource",
    )?;
    Ok(path)
}

/// The editor can propose a missing resource file. Only accept one translatable
/// record in a known language directory and use the same no-clobber commit as upsert.
pub(crate) fn create_translation(
    service: &dyn ProjectService,
    root: &Path,
    path: &Path,
    contents: &str,
) -> CoreResult<()> {
    let root = root.canonicalize().map_err(io)?;
    let Some(dir) = path.parent().filter(|p| p.ends_with("element")) else {
        return Err(invalid("Expected element directory"));
    };
    let Some(language) = dir.parent() else {
        return Err(invalid("Expected language directory"));
    };
    let Some(kind @ ("string" | "plural" | "strarray")) = path.file_stem().and_then(|s| s.to_str())
    else {
        return Err(invalid("Invalid translation kind"));
    };
    if path.extension().is_none_or(|ext| ext != "json")
        || !directories(&root)
            .iter()
            .any(|(_, p)| Some(p.as_path()) == language.parent())
        || language
            .file_name()
            .and_then(|s| s.to_str())
            .is_none_or(|s| !valid_id(s) || matches!(s, "base" | "rawfile" | "resfile"))
        || language.canonicalize().map_err(io)? != language
    {
        return Err(invalid("Invalid translation target"));
    }
    let data: Value = serde_json::from_str(contents).map_err(invalid)?;
    let row = &data[kind][0];
    let Some(name) = row["name"].as_str().filter(|name| valid_id(name)) else {
        return Err(invalid("Invalid resource name"));
    };
    if data.as_object().is_none_or(|o| o.len() != 1)
        || data[kind].as_array().is_none_or(|items| items.len() != 1)
        || (kind == "string" && !row["value"].is_string())
        || (kind != "string" && !row["value"].is_array())
        || index_resources(&root)?
            .iter()
            .any(|r| r.file_path.parent() == Some(dir) && r.kind == kind && r.name == name)
    {
        return Err(invalid("Invalid or duplicate translation"));
    }
    if !dir.try_exists().map_err(io)? {
        fs::create_dir(dir).map_err(io)?;
    }
    commit(
        service,
        &root,
        &[Change {
            path: path.into(),
            original: None,
            next: contents.into(),
        }],
        "Create translation",
    )
}

pub(crate) fn thumbnail(root: &Path, path: &Path) -> CoreResult<ResourceThumbnail> {
    let root = root.canonicalize().map_err(io)?;
    if path.canonicalize().map_err(io)? != path
        || !directories(&root).iter().any(|(_, dir)| {
            let Ok(relative) = path.strip_prefix(dir) else {
                return false;
            };
            relative.iter().nth(1).is_some_and(|c| c == "media")
        })
        || !path.is_file()
        || path.metadata().map_err(io)?.len() > 16 * 1024 * 1024
    {
        return Err(invalid("Invalid media resource"));
    }
    let mut reader = image::ImageReader::open(path)
        .map_err(io)?
        .with_guessed_format()
        .map_err(io)?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(8192);
    limits.max_image_height = Some(8192);
    limits.max_alloc = Some(96 * 1024 * 1024);
    reader.limits(limits);
    let img = reader
        .decode()
        .map_err(invalid)?
        .thumbnail(160, 100)
        .into_rgba8();
    Ok(ResourceThumbnail {
        width: img.width(),
        height: img.height(),
        rgba: img.into_raw(),
    })
}
