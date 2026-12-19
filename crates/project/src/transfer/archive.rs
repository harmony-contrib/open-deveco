//! Directory and archive sources use the same portable path and size limits.
//! ZIP entries are inspected in memory before any workspace file is created.
use super::{CoreResult, check_cancel, invalid, io};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File},
    io::{Cursor, Read, Write},
    path::Path,
    sync::atomic::AtomicBool,
};
use zip::{ZipArchive, ZipWriter, write::SimpleFileOptions};
pub(super) type Files = BTreeMap<String, Vec<u8>>;
const LIMIT: u64 = 128 << 20;
const MEMBERS: usize = 8192;

pub(super) fn safe(path: &str) -> CoreResult<()> {
    if path.len() > 2048
        || path.split('/').count() > 64
        || path.split('/').any(|s| {
            let key = s.split('.').next().unwrap_or_default().to_ascii_lowercase();
            s.is_empty()
                || s.ends_with([' ', '.'])
                || s.chars().any(char::is_control)
                || s.contains(['\\', ':', '*', '?', '"', '<', '>', '|'])
                || s.eq_ignore_ascii_case(".git")
                || matches!(key.as_str(), "aux" | "nul" | "con" | "prn")
                || (key.len() == 4
                    && (key.starts_with("com") || key.starts_with("lpt"))
                    && key.as_bytes()[3].is_ascii_digit())
        })
    {
        return Err(invalid(format!("Unsupported transfer path: {path}")));
    }
    Ok(())
}

fn excluded(path: &str) -> bool {
    path.split('/').any(|s| {
        let name = s.to_ascii_lowercase();
        matches!(
            name.as_str(),
            ".idea"
                | ".hvigor"
                | ".git"
                | ".cxx"
                | "build"
                | "oh_modules"
                | "node_modules"
                | "local.properties"
                | ".npmrc"
                | ".ohpmrc"
                | ".env"
                | ".ds_store"
                | "__macosx"
        ) || name.starts_with(".env.")
            || name.ends_with(".p12")
            || name.ends_with(".pfx")
            || name.ends_with(".jks")
    })
}

struct Intake<'a> {
    files: Files,
    seen: BTreeSet<String>,
    left: u64,
    cancel: &'a AtomicBool,
}

impl Intake<'_> {
    fn add(&mut self, name: String, reader: impl Read) -> CoreResult<()> {
        check_cancel(self.cancel)?;
        if self.files.len() >= MEMBERS || !self.seen.insert(name.to_lowercase()) {
            return Err(invalid(format!("Too many or colliding entries: {name}")));
        }
        let mut data = Vec::new();
        reader
            .take(self.left + 1)
            .read_to_end(&mut data)
            .map_err(io)?;
        self.left = self
            .left
            .checked_sub(data.len() as u64)
            .ok_or_else(|| invalid("Project transfer exceeds 128 MiB"))?;
        self.files.insert(name, data);
        Ok(())
    }

    fn walk(&mut self, root: &Path, prefix: &str) -> CoreResult<()> {
        for entry in fs::read_dir(root).map_err(io)? {
            check_cancel(self.cancel)?;
            let entry = entry.map_err(io)?;
            let name = entry
                .file_name()
                .into_string()
                .map_err(|_| invalid("Expected UTF-8 file name"))?;
            let name = format!("{prefix}{name}");
            if excluded(&name) {
                continue;
            }
            safe(&name)?;
            let kind = entry.file_type().map_err(io)?;
            if kind.is_dir() {
                self.walk(&entry.path(), &format!("{name}/"))?;
            } else if kind.is_file() {
                self.add(name, File::open(entry.path()).map_err(io)?)?;
            } else {
                return Err(invalid(format!("Expected regular file: {name}")));
            }
        }
        Ok(())
    }

    fn unzip(&mut self, path: &Path) -> CoreResult<()> {
        let input = File::open(path).map_err(io)?;
        if input.metadata().map_err(io)?.len() > LIMIT + (8 << 20) {
            return Err(invalid("Archive exceeds size limit"));
        }
        let mut archive = ZipArchive::new(input).map_err(invalid)?;
        if archive.len() > MEMBERS {
            return Err(invalid("Too many archive entries"));
        }
        for index in 0..archive.len() {
            check_cancel(self.cancel)?;
            let item = archive.by_index(index).map_err(invalid)?;
            let name = item
                .name()
                .strip_suffix('/')
                .unwrap_or(item.name())
                .to_owned();
            safe(&name)?;
            if item.enclosed_name().is_none() || item.is_symlink() || item.encrypted() {
                return Err(invalid(format!("Invalid archive entry: {name}")));
            }
            if item.is_dir() || excluded(&name) {
                continue;
            }
            if !item.is_file() || item.size() > self.left {
                return Err(invalid(format!("Invalid member type or size: {name}")));
            }
            self.add(name, item)?;
        }
        Ok(())
    }
}

pub(super) fn collect(path: &Path, cancel: &AtomicBool) -> CoreResult<Files> {
    let meta = path.symlink_metadata().map_err(io)?;
    let mut input = Intake {
        files: Files::new(),
        seen: BTreeSet::new(),
        left: LIMIT,
        cancel,
    };
    if meta.is_dir() {
        input.walk(path, "")?;
    } else if meta.is_file() && zip_name(path) {
        input.unzip(path)?;
    } else {
        return Err(invalid("Select a directory or ZIP file"));
    }
    if input.files.is_empty() {
        return Err(invalid("Empty project transfer"));
    }
    Ok(input.files)
}

/// A ZIP may contain the module itself or a single parent directory.
pub(super) fn unwrapped(files: Files, markers: &[&str]) -> CoreResult<Files> {
    if markers.iter().any(|m| files.contains_key(*m)) {
        return Ok(files);
    }
    let dir = files
        .keys()
        .next()
        .and_then(|k| k.split_once('/'))
        .map(|(dir, _)| format!("{dir}/"))
        .ok_or_else(|| invalid("Missing module or AppScope descriptor"))?;
    if !markers
        .iter()
        .any(|m| files.contains_key(&format!("{dir}{m}")))
        || !files.keys().all(|k| k.starts_with(&dir))
    {
        return Err(invalid("Select a single module or AppScope"));
    }
    Ok(files
        .into_iter()
        .map(|(name, data)| (name[dir.len()..].to_owned(), data))
        .collect())
}

pub(super) fn zip_name(path: &Path) -> bool {
    path.extension()
        .is_some_and(|v| v.eq_ignore_ascii_case("zip"))
}

pub(super) fn zip(files: &Files, cancel: &AtomicBool) -> CoreResult<Vec<u8>> {
    let mut out = ZipWriter::new(Cursor::new(Vec::new()));
    let opts = SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated)
        .unix_permissions(0o600);
    for (path, data) in files {
        check_cancel(cancel)?;
        safe(path)?;
        out.start_file(path, opts).map_err(io)?;
        out.write_all(data).map_err(io)?;
    }
    Ok(out.finish().map_err(io)?.into_inner())
}
