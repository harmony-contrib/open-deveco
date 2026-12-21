mod element;
mod transfer;
use super::{
    changes::{Change, commit, invalid, io},
    resources::{directories, find_key_line, index_resources},
    search,
};
pub(crate) use element::valid_qualifier;
use open_deveco_core::{
    CoreResult, LayeredIconRequest, LayeredIconResult, MediaKind, MediaPreview, ProjectService,
    ResourceCatalog, ResourceDelete, ResourceEdit, ResourceTable, ResourceTableCell,
    ResourceTableRow, ResourceThumbnail, WorkspaceSearchOptions,
};
use serde_json::{Value, json};
use std::{
    collections::BTreeSet,
    fs,
    path::{Path, PathBuf},
};
pub(crate) use transfer::{add_qualifier, export_media, import_media};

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
        r#"(?:(?:\bapp|\[[^\]]+\])\.([\w]+)\.([\w.-]+)|\$(\w+):([\w.-]+)|\$rawfile\s*\(\s*['"]([^'"]+)['"])"#,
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
                if &caps[i] == "profile" {
                    format!("$profile:{}", &caps[i + 1])
                } else {
                    format!("$r('app.{}.{}')", &caps[i], &caps[i + 1])
                }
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

/// Patch only the requested value through the shared comment-preserving editor.
fn patch(text: &str, edit: &ResourceEdit, value: Value) -> CoreResult<String> {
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
            if matches.next().is_none()
                && row
                    .get("value")
                    .is_some_and(|v| element::display(v) == expected) =>
        {
            row["value"] = value;
        }
        (None, None) => list.push(json!({"name":edit.name,"value":value})),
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
    let change = prepare(&root, edit, true)?;
    let path = change.path.clone();
    commit(service, &root, &[change], "Edit Resource")?;
    Ok(path)
}

pub(super) fn prepare(root: &Path, edit: &ResourceEdit, create: bool) -> CoreResult<Change> {
    let root = root.canonicalize().map_err(io)?;
    // An otherwise valid Stage module may not have created its first
    // resource directory yet. Only preview may defer its creation to commit.
    let initial = !create
        && !edit.directory.exists()
        && !edit.directory.is_symlink()
        && edit.directory.starts_with(&root)
        && edit.directory.ends_with("src/main/resources")
        && edit.directory.parent().is_some_and(|p| {
            p.join("module.json5").is_file() && p.canonicalize().as_deref().ok() == Some(p)
        });
    if !(initial || directories(&root).iter().any(|(_, p)| *p == edit.directory))
        || !valid_qualifier(&edit.qualifier)
        || !ResourceEdit::KINDS.contains(&edit.kind.as_str())
        || !valid_id(&edit.name)
    {
        return Err(invalid("Invalid resource target"));
    }
    let value = element::parse(edit)?;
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
            if !create {
                continue;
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
    let next = patch(original.as_deref().unwrap_or("{\n}\n"), edit, value)?;
    Ok(Change {
        path,
        original,
        next,
    })
}

/// The editor can propose a missing resource file. Only accept one translatable
/// record in a known language directory and use the same no-clobber commit as upsert.
pub(crate) fn create_translation(
    service: &dyn ProjectService,
    root: &Path,
    path: &Path,
    contents: &str,
) -> CoreResult<()> {
    // The LSP proposes a path in the editor's workspace namespace. The file
    // may not exist yet, so translate only its verified relative components.
    let native = root.canonicalize().map_err(io)?;
    let relative = path
        .strip_prefix(root)
        .or_else(|_| path.strip_prefix(&native))
        .map_err(invalid)?;
    if !relative
        .components()
        .all(|part| matches!(part, std::path::Component::Normal(_)))
    {
        return Err(invalid("Invalid translation target"));
    }
    let root = native;
    let path = root.join(relative);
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
            .is_none_or(|s| !valid_qualifier(s) || s == "base")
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
            path,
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
    let bytes = fs::read(path).map_err(io)?;
    if path
        .extension()
        .is_some_and(|e| e == "json" || e == "json5")
    {
        return transfer::layered_thumbnail(path, &bytes);
    }
    image_thumbnail(path, &bytes)
}

fn image_thumbnail(path: &Path, bytes: &[u8]) -> CoreResult<ResourceThumbnail> {
    let png;
    let bytes = if path
        .extension()
        .is_some_and(|x| x.eq_ignore_ascii_case("svg"))
    {
        png = rasterize_svg(std::str::from_utf8(bytes).map_err(invalid)?, 160)?;
        png.as_slice()
    } else {
        bytes
    };
    let mut reader = image::ImageReader::new(std::io::Cursor::new(bytes))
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

pub(crate) fn delete(
    service: &dyn ProjectService,
    root: &Path,
    req: &ResourceDelete,
) -> CoreResult<PathBuf> {
    let root = root.canonicalize().map_err(io)?;
    if !directories(&root).iter().any(|(_, p)| *p == req.directory)
        || !valid_qualifier(&req.qualifier)
        || !valid_id(&req.name)
        || !ResourceEdit::KINDS.contains(&req.kind.as_str())
    {
        return Err(invalid("Invalid resource target"));
    }
    let dir = req.directory.join(&req.qualifier).join("element");
    if dir.is_symlink() || !dir.is_dir() {
        return Err(invalid("Missing resource directory"));
    }
    let mut existing = index_resources(&root)?.into_iter().filter(|r| {
        r.file_path.parent() == Some(dir.as_path()) && r.name == req.name && r.kind == req.kind
    });
    let entry = existing
        .next()
        .ok_or_else(|| invalid("Resource not found"))?;
    if existing.next().is_some() {
        return Err(invalid("Duplicate resource name"));
    }
    if entry.file_path.is_symlink() {
        return Err(invalid("Symlinked resource file"));
    }
    if let Some(expected) = req.expected.as_deref()
        && entry.value != expected
    {
        return Err(invalid("Resource changed. Refresh and try again."));
    }
    let original = super::files::read_project_file(&entry.file_path)?;
    let old: Value = json5::from_str(&original).map_err(invalid)?;
    let mut doc = old.clone();
    let list = doc
        .as_object_mut()
        .ok_or_else(|| invalid("Expected an element object"))?
        .get_mut(&req.kind)
        .and_then(Value::as_array_mut)
        .ok_or_else(|| invalid("Expected a resource array"))?;
    if list
        .iter()
        .filter(|v| {
            v["name"].as_str() == Some(req.name.as_str())
                && v.get("value")
                    .is_some_and(|value| element::display(value) == entry.value)
        })
        .count()
        != 1
    {
        return Err(invalid("Resource changed. Refresh and try again."));
    }
    let before = list.len();
    list.retain(|v| v["name"].as_str() != Some(req.name.as_str()));
    if list.len() + 1 != before {
        return Err(invalid("Resource not found"));
    }
    let next = open_deveco_json5_edit::patch(&original, &old, &doc).map_err(invalid)?;
    commit(
        service,
        &root,
        &[Change {
            path: entry.file_path.clone(),
            original: Some(original),
            next,
        }],
        "Delete Resource",
    )?;
    Ok(entry.file_path)
}

pub(crate) fn table(root: &Path, directory: &Path, kind: &str) -> CoreResult<ResourceTable> {
    let root = root.canonicalize().map_err(io)?;
    if !ResourceEdit::KINDS.contains(&kind) {
        return Err(invalid("Unsupported resource table kind"));
    }
    let directory = directory.canonicalize().map_err(io)?;
    if !directories(&root).iter().any(|(_, p)| *p == directory) {
        return Err(invalid("Unknown resource directory"));
    }
    let mut qualifiers = BTreeSet::from(["base".to_owned()]);
    let mut rows = std::collections::BTreeMap::<String, Vec<ResourceTableCell>>::new();
    for entry in fs::read_dir(&directory).map_err(io)? {
        let entry = entry.map_err(io)?;
        let qualifier = entry.file_name().to_string_lossy().to_string();
        if !entry.file_type().map_err(io)?.is_dir()
            || !valid_id(&qualifier)
            || matches!(qualifier.as_str(), "resfile" | "rawfile")
        {
            continue;
        }
        qualifiers.insert(qualifier.clone());
        let dir = entry.path().join("element");
        if dir.is_symlink() || !dir.is_dir() {
            continue;
        }
        for file in fs::read_dir(dir).map_err(io)? {
            let file = file.map_err(io)?;
            let path = file.path();
            if !file.file_type().map_err(io)?.is_file()
                || !matches!(
                    path.extension().and_then(|x| x.to_str()),
                    Some("json" | "json5")
                )
            {
                continue;
            }
            let raw = super::files::read_project_file(&path)?;
            let data: Value =
                json5::from_str(&raw).map_err(|e| invalid(format!("{}: {e}", path.display())))?;
            let Some(list) = data.get(kind) else { continue };
            for item in list
                .as_array()
                .ok_or_else(|| invalid("Expected a resource array"))?
            {
                let name = item["name"]
                    .as_str()
                    .ok_or_else(|| invalid("Missing resource name"))?;
                let cells = rows.entry(name.to_owned()).or_default();
                if cells.iter().any(|c| c.qualifier == qualifier) {
                    return Err(invalid(format!(
                        "Duplicate {kind} resource: {qualifier}/{name}"
                    )));
                }
                cells.push(ResourceTableCell {
                    qualifier: qualifier.clone(),
                    value: item.get("value").map(element::display),
                    file_path: Some(path.clone()),
                    line: find_key_line(&raw, name),
                });
            }
        }
    }
    let mut qualifiers: Vec<String> = qualifiers.into_iter().collect();
    qualifiers.sort_by_key(|q| q != "base");
    let mut rows = rows
        .into_iter()
        .map(|(name, cells)| {
            let mut full = Vec::with_capacity(qualifiers.len());
            for q in &qualifiers {
                if let Some(cell) = cells.iter().find(|c| &c.qualifier == q) {
                    full.push(cell.clone());
                } else {
                    full.push(ResourceTableCell {
                        qualifier: q.clone(),
                        value: None,
                        file_path: None,
                        line: 0,
                    });
                }
            }
            ResourceTableRow { name, cells: full }
        })
        .collect::<Vec<_>>();
    rows.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(ResourceTable {
        directory,
        kind: kind.to_owned(),
        qualifiers,
        rows,
    })
}

pub(crate) fn read_media_preview(root: &Path, file: &Path) -> CoreResult<MediaPreview> {
    let root = root.canonicalize().map_err(io)?;
    let file = file.canonicalize().map_err(io)?;
    if !file.starts_with(&root) || !file.is_file() {
        return Err(invalid("Invalid media file"));
    }
    let kind = MediaKind::from_path(&file).ok_or_else(|| invalid("Unsupported media type"))?;
    let meta = fs::metadata(&file).map_err(io)?;
    if meta.len() > 64 * 1024 * 1024 {
        return Err(invalid("Media file is too large"));
    }
    let byte_len = meta.len();
    match kind {
        MediaKind::Svg => {
            let text = super::files::read_project_file(&file)?;
            let (width, height) = svg_dimensions(&text);
            Ok(MediaPreview {
                kind,
                width,
                height,
                byte_len,
                rgba: None,
                svg: Some(text),
            })
        }
        MediaKind::Raster => {
            let mut reader = image::ImageReader::open(&file)
                .map_err(io)?
                .with_guessed_format()
                .map_err(io)?;
            let mut limits = image::Limits::default();
            limits.max_image_width = Some(16384);
            limits.max_image_height = Some(16384);
            limits.max_alloc = Some(256 * 1024 * 1024);
            reader.limits(limits);
            let decoded = reader.decode().map_err(invalid)?.into_rgba8();
            let (width, height) = (decoded.width(), decoded.height());
            Ok(MediaPreview {
                kind,
                width,
                height,
                byte_len,
                rgba: Some(decoded.into_raw()),
                svg: None,
            })
        }
    }
}

fn svg_dimensions(svg: &str) -> (u32, u32) {
    let parse_attr = |name: &str| -> Option<f32> {
        let idx = svg.find(&format!("{name}="))?;
        let rest = &svg[idx + name.len() + 1..];
        let quote = rest.chars().next()?;
        let end = rest[1..].find(quote)?;
        let raw = &rest[1..1 + end];
        let number: String = raw
            .trim()
            .chars()
            .take_while(|c| c.is_ascii_digit() || *c == '.')
            .collect();
        number.parse::<f32>().ok().filter(|v| *v > 0.0)
    };
    if let (Some(w), Some(h)) = (parse_attr("width"), parse_attr("height")) {
        return (w.round() as u32, h.round() as u32);
    }
    if let Some(idx) = svg.find("viewBox=") {
        let rest = &svg[idx + "viewBox=".len()..];
        let quote = rest.chars().find(|c| *c == '"' || *c == '\'');
        if let Some(q) = quote
            && let Some(end) = rest.find(q).and_then(|start| rest[start + 1..].find(q))
        {
            let parts: Vec<f32> = rest[1..1 + end]
                .split(|c: char| c.is_whitespace() || c == ',')
                .filter_map(|p| p.parse().ok())
                .collect();
            if parts.len() == 4 && parts[2] > 0.0 && parts[3] > 0.0 {
                return (parts[2].round() as u32, parts[3].round() as u32);
            }
            if parts.len() == 2 {
                return (parts[0].round() as u32, parts[1].round() as u32);
            }
        }
    }
    (300, 150)
}

fn rasterize_svg(svg: &str, size: u32) -> CoreResult<Vec<u8>> {
    let mut options = resvg::usvg::Options::default();
    options.image_href_resolver.resolve_string = Box::new(|_, _| None);
    let tree = resvg::usvg::Tree::from_str(svg, &options).map_err(invalid)?;
    let base = tree.size();
    let (w, h) = (base.width().max(1.0), base.height().max(1.0));
    let scale = size as f32 / w.max(h);
    let (pw, ph) = (
        ((w * scale).ceil() as u32).max(1),
        ((h * scale).ceil() as u32).max(1),
    );
    let mut pixmap = resvg::tiny_skia::Pixmap::new(pw, ph)
        .ok_or_else(|| invalid("Failed to allocate icon pixmap"))?;
    resvg::render(
        &tree,
        resvg::tiny_skia::Transform::from_scale(scale, scale),
        &mut pixmap.as_mut(),
    );
    let raw = pixmap.take_demultiplied();
    let img = image::RgbaImage::from_raw(pw, ph, raw)
        .ok_or_else(|| invalid("Failed to build icon image"))?;
    let mut png = Vec::new();
    img.write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
        .map_err(invalid)?;
    Ok(png)
}

fn rasterize_media(path: &Path, ext: &str, size: u32) -> CoreResult<Vec<u8>> {
    if ext == "svg" {
        let text = super::files::read_project_file(path)?;
        return rasterize_svg(&text, size);
    }
    let mut reader = image::ImageReader::open(path)
        .map_err(io)?
        .with_guessed_format()
        .map_err(io)?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(8192);
    limits.max_image_height = Some(8192);
    limits.max_alloc = Some(128 * 1024 * 1024);
    reader.limits(limits);
    let img = reader
        .decode()
        .map_err(invalid)?
        .thumbnail(size, size)
        .into_rgba8();
    let mut png = Vec::new();
    img.write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
        .map_err(invalid)?;
    Ok(png)
}

fn solid_png(color: &str, size: u32) -> CoreResult<Vec<u8>> {
    let hex = color.trim().trim_start_matches('#');
    if hex.len() != 6 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(invalid("Background color must be #RRGGBB"));
    }
    let r = u8::from_str_radix(&hex[0..2], 16).map_err(invalid)?;
    let g = u8::from_str_radix(&hex[2..4], 16).map_err(invalid)?;
    let b = u8::from_str_radix(&hex[4..6], 16).map_err(invalid)?;
    let img = image::RgbaImage::from_pixel(size, size, image::Rgba([r, g, b, 255]));
    let mut png = Vec::new();
    img.write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
        .map_err(invalid)?;
    Ok(png)
}

const LAYERED_ICON_SIZE: u32 = 512;

pub(crate) fn layered_icon(
    service: &dyn ProjectService,
    root: &Path,
    req: &LayeredIconRequest,
) -> CoreResult<LayeredIconResult> {
    let root = root.canonicalize().map_err(io)?;
    if !valid_id(&req.name) {
        return Err(invalid("Invalid icon name"));
    }
    let media_dir = req.media_dir.canonicalize().map_err(io)?;
    let resources_dir = media_dir
        .parent()
        .and_then(|qualifier| qualifier.parent())
        .map(Path::to_path_buf);
    if !media_dir.starts_with(&root)
        || media_dir.file_name().and_then(|n| n.to_str()) != Some("media")
        || !media_dir
            .parent()
            .and_then(|q| q.file_name())
            .and_then(|n| n.to_str())
            .is_some_and(valid_qualifier)
        || !resources_dir
            .as_ref()
            .is_some_and(|dir| directories(&root).iter().any(|(_, known)| known == dir))
    {
        return Err(invalid("Invalid media directory"));
    }
    let foreground = req.foreground.canonicalize().map_err(io)?;
    if !foreground.starts_with(&root) || !foreground.is_file() {
        return Err(invalid("Invalid foreground image"));
    }
    let fg_ext = foreground
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if !matches!(fg_ext.as_str(), "svg" | "png" | "jpg" | "jpeg" | "webp") {
        return Err(invalid("Unsupported foreground format"));
    }

    let base = req
        .name
        .strip_suffix("_layered_image")
        .filter(|s| !s.is_empty())
        .unwrap_or(&req.name);
    let fg_name = format!("{base}_foreground.png");
    let bg_name = format!("{base}_background.png");
    let fg_path = media_dir.join(&fg_name);
    let bg_path = media_dir.join(&bg_name);
    let config_name = if req.name.ends_with("_layered_image") {
        format!("{}.json", req.name)
    } else {
        format!("{}_layered_image.json", req.name)
    };
    let config_path = media_dir.join(config_name);

    let fg_png = rasterize_media(&foreground, &fg_ext, LAYERED_ICON_SIZE)?;
    let bg_png = match &req.background {
        Some(bg) => {
            let bg = bg.canonicalize().map_err(io)?;
            if !bg.starts_with(&root) || !bg.is_file() {
                return Err(invalid("Invalid background image"));
            }
            let ext = bg
                .extension()
                .and_then(|e| e.to_str())
                .unwrap_or("")
                .to_ascii_lowercase();
            if !matches!(ext.as_str(), "svg" | "png" | "jpg" | "jpeg" | "webp") {
                return Err(invalid("Unsupported background format"));
            }
            rasterize_media(&bg, &ext, LAYERED_ICON_SIZE)?
        }
        None => {
            let color = req.background_color.as_deref().unwrap_or("#FFFFFF");
            solid_png(color, LAYERED_ICON_SIZE)?
        }
    };

    let config_text = format!(
        "{{\n  \"layered-image\": {{\n    \"background\": \"$media:{}\",\n    \"foreground\": \"$media:{}\"\n  }}\n}}\n",
        bg_name.trim_end_matches(".png"),
        fg_name.trim_end_matches(".png")
    );

    let mut binary = Vec::new();
    for (path, next) in [(&fg_path, fg_png), (&bg_path, bg_png)] {
        if path.is_symlink() {
            return Err(invalid("Invalid media directory"));
        }
        let original = path
            .exists()
            .then(|| fs::read(path).map_err(io))
            .transpose()?;
        binary.push(super::changes::BinaryChange {
            path: path.clone(),
            original,
            next,
        });
    }
    super::changes::commit_bytes(&root, &binary)?;

    // The config file is text and goes through the comment-aware path as well.
    let original = config_path
        .exists()
        .then(|| super::files::read_project_file(&config_path))
        .transpose()?;
    commit(
        service,
        &root,
        &[Change {
            path: config_path.clone(),
            original,
            next: config_text,
        }],
        "Generate Layered Icon",
    )?;

    let mut files = vec![fg_path, bg_path];
    files.push(config_path.clone());
    Ok(LayeredIconResult { config_path, files })
}
