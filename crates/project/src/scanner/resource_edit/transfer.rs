use super::{
    CoreResult, Path, PathBuf, directories, fs, image_thumbnail, invalid, io, valid_id,
    valid_qualifier,
};
use crate::scanner::changes::{BinaryChange, commit_bytes};

fn checked_directory(root: &Path, directory: &Path, q: &str) -> CoreResult<PathBuf> {
    let root = root.canonicalize().map_err(io)?;
    if !valid_qualifier(q) || !directories(&root).iter().any(|(_, p)| p == directory) {
        return Err(invalid("Invalid resource directory or qualifier"));
    }
    Ok(root)
}
pub(crate) fn add_qualifier(root: &Path, directory: &Path, qualifier: &str) -> CoreResult<PathBuf> {
    checked_directory(root, directory, qualifier)?;
    let target = directory.join(qualifier);
    if qualifier == "base" || target.is_symlink() || target.try_exists().map_err(io)? {
        return Err(invalid("Resource qualifier already exists"));
    }
    fs::create_dir(&target).map_err(io)?;
    Ok(target)
}
fn media_bytes(path: &Path) -> CoreResult<Vec<u8>> {
    if path.is_symlink() || !path.is_file() || path.metadata().map_err(io)?.len() > 16 * 1024 * 1024
    {
        return Err(invalid("Invalid media resource"));
    }
    fs::read(path).map_err(io)
}
pub(crate) fn import_media(
    root: &Path,
    directory: &Path,
    q: &str,
    source: &Path,
) -> CoreResult<PathBuf> {
    let root = checked_directory(root, directory, q)?;
    let name = source
        .file_stem()
        .and_then(|s| s.to_str())
        .filter(|s| valid_id(s))
        .ok_or_else(|| invalid("Invalid image name"))?;
    let extension = source
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    let bytes = media_bytes(source)?;
    if extension != "svg"
        && !matches!(
            (extension.as_str(), image::guess_format(&bytes)),
            ("png", Ok(image::ImageFormat::Png))
                | ("jpg" | "jpeg", Ok(image::ImageFormat::Jpeg))
                | ("webp", Ok(image::ImageFormat::WebP))
                | ("gif", Ok(image::ImageFormat::Gif))
        )
    {
        return Err(invalid("Unsupported image or incorrect extension"));
    }
    image_thumbnail(source, &bytes)?;
    let mut dir = directory.to_owned();
    for part in [q, "media"] {
        dir.push(part);
        if dir.is_symlink() {
            return Err(invalid("Symlinked resource directory"));
        }
        if !dir.try_exists().map_err(io)? {
            fs::create_dir(&dir).map_err(io)?;
        }
        if !dir.is_dir() || dir.canonicalize().map_err(io)? != dir {
            return Err(invalid("Invalid media directory"));
        }
    }
    for entry in fs::read_dir(&dir).map_err(io)? {
        if entry
            .map_err(io)?
            .path()
            .file_stem()
            .is_some_and(|s| s.eq_ignore_ascii_case(name))
        {
            return Err(invalid("Media resource already exists"));
        }
    }
    let target = dir.join(format!("{name}.{extension}"));
    commit_bytes(
        &root,
        &[BinaryChange {
            path: target.clone(),
            original: None,
            next: bytes,
        }],
    )?;
    Ok(target)
}
pub(crate) fn export_media(root: &Path, file: &Path, destination: &Path) -> CoreResult<()> {
    let root = root.canonicalize().map_err(io)?;
    if !destination.is_absolute()
        || file.canonicalize().map_err(io)? != file
        || !directories(&root).iter().any(|(_, d)| {
            file.strip_prefix(d).is_ok_and(|p| {
                let mut parts = p.iter();
                parts
                    .next()
                    .and_then(|p| p.to_str())
                    .is_some_and(valid_qualifier)
                    && parts.next().is_some_and(|c| c == "media")
            })
        })
    {
        return Err(invalid("Invalid media path"));
    }
    let folder = destination
        .parent()
        .ok_or_else(|| invalid("Missing destination"))?
        .canonicalize()
        .map_err(io)?;
    let path = folder.join(
        destination
            .file_name()
            .ok_or_else(|| invalid("Missing file name"))?,
    );
    commit_bytes(
        &folder,
        &[BinaryChange {
            path,
            original: None,
            next: media_bytes(file)?,
        }],
    )
}

/// Both layers must be local images in the descriptor's own media folder.
/// A layer never resolves to another descriptor, even for malformed cycles.
pub(super) fn layered_thumbnail(path: &Path, bytes: &[u8]) -> CoreResult<super::ResourceThumbnail> {
    let folder = path
        .parent()
        .ok_or_else(|| invalid("Missing media directory"))?;
    let document: super::Value =
        json5::from_str(std::str::from_utf8(bytes).map_err(invalid)?).map_err(invalid)?;
    let mut canvas = image::RgbaImage::new(100, 100);
    for layer in ["background", "foreground"] {
        let name = document["layered-image"][layer]
            .as_str()
            .and_then(|s| s.strip_prefix("$media:"))
            .filter(|s| valid_id(s))
            .ok_or_else(|| invalid("Invalid icon layer"))?;
        let file = ["png", "jpg", "jpeg", "webp", "gif", "svg"]
            .iter()
            .map(|ext| folder.join(format!("{name}.{ext}")))
            .find(|f| f.is_file())
            .ok_or_else(|| invalid("Missing icon layer"))?;
        let thumbnail = image_thumbnail(&file, &media_bytes(&file)?)?;
        let img = image::RgbaImage::from_raw(thumbnail.width, thumbnail.height, thumbnail.rgba)
            .ok_or_else(|| invalid("Invalid icon layer"))?;
        let scaled = image::DynamicImage::ImageRgba8(img)
            .thumbnail(100, 100)
            .into_rgba8();
        image::imageops::overlay(
            &mut canvas,
            &scaled,
            i64::from((100 - scaled.width()) / 2),
            i64::from((100 - scaled.height()) / 2),
        );
    }
    Ok(super::ResourceThumbnail {
        width: 100,
        height: 100,
        rgba: canvas.into_raw(),
    })
}
