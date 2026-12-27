//! Import only resources named in the manifest (or Zed convention directories).
//! Installed packages are immutable copies.
mod languages;
mod zed;

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File};
use std::io::{Cursor, Read};
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

use open_deveco_core::plugin::{
    HOST_API_VERSION, IconTheme, Language, PackageFormat, SCHEMA_VERSION, Theme,
};

use sha2::{Digest, Sha256};

pub(crate) const RESOURCE_LIMIT: u64 = 512 * 1024;
pub(crate) const THEME_RESOURCE_LIMIT: u64 = 2 * 1024 * 1024;
pub(crate) const ICON_RESOURCE_LIMIT: u64 = 256 * 1024;
pub(crate) const GRAMMAR_LIMIT: u64 = 12 * 1024 * 1024;
pub(crate) const COMPONENT_LIMIT: u64 = 16 * 1024 * 1024;
pub(crate) const PACKAGE_LIMIT: u64 = 32 * 1024 * 1024;
pub(crate) const MAX_ICON_TOTAL_BYTES: u64 = 16 * 1024 * 1024;
pub(crate) const MAX_ENTRIES: usize = 256;
pub(crate) const MAX_ICON_ENTRIES: usize = 4096;
pub(crate) const MAX_GRAMMAR_ENTRIES: usize = 64;
pub(crate) const MAX_ARCHIVE_MEMBERS: usize = MAX_ICON_ENTRIES + MAX_ENTRIES + 512;

pub use open_deveco_core::plugin::PluginManifest;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum QuotaTier {
    Theme,
    Icon,
    GrammarWasm,
    ComponentWasm,
    TextResource,
}

impl QuotaTier {
    pub(crate) fn classify(relative: &str) -> Self {
        let lower = relative.to_ascii_lowercase();
        if lower == "extension.wasm" {
            Self::ComponentWasm
        } else if lower.ends_with(".wasm") {
            Self::GrammarWasm
        } else if lower.ends_with(".svg")
            || lower.ends_with(".png")
            || lower.ends_with(".webp")
            || lower.ends_with(".ico")
        {
            Self::Icon
        } else if (lower.starts_with("themes/") || lower.starts_with("icon_themes/"))
            && lower.ends_with(".json")
        {
            Self::Theme
        } else {
            Self::TextResource
        }
    }

    pub(crate) fn file_limit(self) -> u64 {
        match self {
            Self::Theme => THEME_RESOURCE_LIMIT,
            Self::Icon => ICON_RESOURCE_LIMIT,
            Self::GrammarWasm => GRAMMAR_LIMIT,
            Self::ComponentWasm => COMPONENT_LIMIT,
            Self::TextResource => RESOURCE_LIMIT,
        }
    }
}

/// Category-tiered entry and byte quotas protecting against zip bombs and runaway packages.
pub(crate) struct PackageQuota {
    core_entries: usize,
    icon_entries: usize,
    wasm_entries: usize,
    icon_bytes: u64,
    total_bytes: u64,
    total_cap: u64,
}

impl PackageQuota {
    pub(crate) fn new(total_cap: u64, initial_bytes: u64) -> Self {
        Self {
            core_entries: 0,
            icon_entries: 0,
            wasm_entries: 0,
            icon_bytes: 0,
            total_bytes: initial_bytes,
            total_cap,
        }
    }

    pub(crate) fn max_bytes_for(&self, tier: QuotaTier) -> Result<u64, String> {
        let next_core = self.core_entries + usize::from(tier != QuotaTier::Icon);
        if next_core > MAX_ENTRIES {
            return Err("Too many non-icon package entries".into());
        }
        if tier == QuotaTier::Icon && self.icon_entries + 1 > MAX_ICON_ENTRIES {
            return Err("Too many icon package entries".into());
        }
        if matches!(tier, QuotaTier::GrammarWasm | QuotaTier::ComponentWasm)
            && self.wasm_entries + 1 > MAX_GRAMMAR_ENTRIES
        {
            return Err("Too many Wasm package entries".into());
        }
        let pkg_remaining = self
            .total_cap
            .checked_sub(self.total_bytes)
            .ok_or("Package exceeds size limit")?;
        let mut allowed = tier.file_limit().min(pkg_remaining);
        if tier == QuotaTier::Icon {
            let icon_remaining = MAX_ICON_TOTAL_BYTES
                .checked_sub(self.icon_bytes)
                .ok_or("Icon assets exceed size limit")?;
            allowed = allowed.min(icon_remaining);
        }
        Ok(allowed)
    }

    pub(crate) fn record(&mut self, tier: QuotaTier, bytes_len: u64) -> Result<(), String> {
        let allowed = self.max_bytes_for(tier)?;
        if bytes_len > allowed {
            return Err("Package resource exceeds size limit".into());
        }
        if tier == QuotaTier::Icon {
            self.icon_entries += 1;
            self.icon_bytes += bytes_len;
        } else {
            self.core_entries += 1;
            if matches!(tier, QuotaTier::GrammarWasm | QuotaTier::ComponentWasm) {
                self.wasm_entries += 1;
            }
        }
        self.total_bytes += bytes_len;
        Ok(())
    }
}

pub(crate) struct Package {
    pub manifest: PluginManifest,
    pub themes: Vec<Theme>,
    pub icon_themes: Vec<IconTheme>,
    pub digest: String,
    pub grammars: BTreeMap<String, Arc<[u8]>>,
    files: BTreeMap<PathBuf, Arc<[u8]>>,
}

pub(super) fn valid_id(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 128
        && value.split('.').all(|segment| {
            !segment.is_empty()
                && segment
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        })
}

pub(super) fn check_resource(base: &Path, relative: &str) -> Result<PathBuf, String> {
    if relative.is_empty()
        || relative.contains(['\\', ':'])
        || relative
            .split('/')
            .any(|s| s.is_empty() || s == "." || s == "..")
    {
        return Err(format!("Invalid package path {relative}"));
    }
    let mut path = base.to_path_buf();
    for part in Path::new(relative).components() {
        let Component::Normal(segment) = part else {
            return Err("Expected a relative resource path".into());
        };
        path.push(segment);
        let metadata = fs::symlink_metadata(&path).map_err(|e| format!("{relative}: {e}"))?;
        if metadata.is_symlink() {
            return Err(format!("Symlink in package path {relative}"));
        }
    }
    let canonical = path.canonicalize().map_err(|e| e.to_string())?;
    if !canonical.starts_with(base) || !canonical.is_file() {
        return Err(format!("Not a package file: {relative}"));
    }
    Ok(canonical)
}

pub(crate) fn read_bounded(path: &Path, limit: u64) -> Result<Vec<u8>, String> {
    let mut bytes = Vec::new();
    let file = File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    file.take(limit + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() as u64 > limit {
        return Err(format!("{} exceeds size limit", path.display()));
    }
    Ok(bytes)
}

pub(super) fn compute_digest(files: &BTreeMap<PathBuf, Arc<[u8]>>) -> Result<String, String> {
    let mut hash = Sha256::new();
    for (path, bytes) in files {
        let name = path
            .to_str()
            .ok_or("Non UTF-8 manifest path")?
            .replace('\\', "/");
        hash.update((name.len() as u64).to_le_bytes());
        hash.update(name.as_bytes());
        hash.update((bytes.len() as u64).to_le_bytes());
        hash.update(bytes);
    }
    Ok(format!("{:x}", hash.finalize()))
}

pub(crate) fn read_manifest_dir(directory: &Path) -> Result<PluginManifest, String> {
    let directory = directory
        .canonicalize()
        .map_err(|e| format!("{}: {e}", directory.display()))?;
    zed::read_manifest_file(&directory)
}

fn sanitize_archive_rel_path(
    name: &str,
    is_dir: bool,
    allow_dot_slash: bool,
) -> Result<Option<(String, PathBuf)>, String> {
    if name.starts_with('/') || name.contains([':', '\\', '\0']) {
        return Err("Invalid package archive path".into());
    }
    if allow_dot_slash && is_dir && matches!(name.trim_end_matches('/'), "" | ".") {
        return Ok(None);
    }
    let stripped = if allow_dot_slash {
        name.strip_prefix("./").unwrap_or(name)
    } else {
        name
    };
    let trimmed = if is_dir {
        stripped.trim_end_matches('/')
    } else {
        stripped
    };
    if trimmed.is_empty()
        || trimmed
            .split('/')
            .any(|s| s.is_empty() || matches!(s, "." | "..") || s.ends_with([' ', '.']))
    {
        return Err("Invalid package archive path or directory segment".into());
    }
    let mut rel = PathBuf::new();
    for segment in trimmed.split('/') {
        rel.push(segment);
    }
    Ok(Some((trimmed.to_owned(), rel)))
}

fn common_wrapper_prefix<'a>(paths: impl Iterator<Item = &'a str>) -> Option<String> {
    let mut candidate: Option<String> = None;
    let mut count = 0usize;
    for raw in paths {
        count += 1;
        if count > MAX_ARCHIVE_MEMBERS {
            return None;
        }
        let stripped = raw.strip_prefix("./").unwrap_or(raw);
        let trimmed = stripped.trim_end_matches('/');
        if trimmed.is_empty() || trimmed == "." || trimmed == "__MACOSX" {
            continue;
        }
        let Some((top, _)) = trimmed.split_once('/') else {
            match &candidate {
                Some(existing) if existing == trimmed => continue,
                None if raw.ends_with('/') => {
                    candidate = Some(trimmed.to_owned());
                    continue;
                }
                _ => return None,
            }
        };
        if top == "__MACOSX" {
            continue;
        }
        match &candidate {
            Some(existing) if existing != top => return None,
            None => candidate = Some(top.to_owned()),
            _ => {}
        }
    }
    candidate.map(|dir| format!("{dir}/"))
}

fn classify_for_archive(normalized: &str, wrapper_prefix: Option<&str>) -> QuotaTier {
    let effective = wrapper_prefix
        .and_then(|prefix| normalized.strip_prefix(prefix))
        .unwrap_or(normalized);
    QuotaTier::classify(effective)
}

/// Unpack a ZIP archive into `root` while strictly forbidding zip-slip, symlinks,
/// encrypted members, and tiered quota exhaustion / zip bombs.
pub(crate) fn unpack_zip(bytes: Vec<u8>, root: &Path, total_slack: u64) -> Result<(), String> {
    unpack_zip_inner(bytes, root, total_slack, false)
}

fn unpack_zip_inner(
    bytes: Vec<u8>,
    root: &Path,
    total_slack: u64,
    allow_single_wrapper: bool,
) -> Result<(), String> {
    let mut zip = zip::ZipArchive::new(Cursor::new(bytes)).map_err(|e| e.to_string())?;
    if zip.len() > MAX_ARCHIVE_MEMBERS {
        return Err("Too many package archive members".into());
    }
    let wrapper_prefix = if allow_single_wrapper {
        zip.file_names()
            .collect::<Result<Vec<_>, _>>()
            .ok()
            .and_then(|names| common_wrapper_prefix(names.iter().map(|s| s.as_ref())))
    } else {
        None
    };
    let mut quota = PackageQuota::new(PACKAGE_LIMIT + total_slack, 0);
    for i in 0..zip.len() {
        let mut item = zip.by_index(i).map_err(|e| e.to_string())?;
        let path = item.enclosed_name().ok_or("Invalid ZIP member")?;
        let name = item.name().map_err(|e| e.to_string())?;
        let non_regular_unix = item.unix_mode().is_some_and(|mode| {
            let file_type = mode & 0o170000;
            file_type != 0 && file_type != 0o100000 && file_type != 0o040000
        });
        if item.is_symlink() || item.encrypted() || non_regular_unix {
            return Err("Invalid package ZIP path or file type".into());
        }
        let Some((normalized, _)) = sanitize_archive_rel_path(&name, item.is_dir(), false)? else {
            continue;
        };
        if item.is_dir() {
            continue;
        }
        if !item.is_file() {
            return Err("Package archive entry is not a regular file".into());
        }
        let tier = classify_for_archive(&normalized, wrapper_prefix.as_deref());
        let allowed = quota.max_bytes_for(tier)?;
        if item.size() > allowed {
            return Err("Package resource size or count rejected".into());
        }
        let dest = root.join(path);
        fs::create_dir_all(dest.parent().ok_or("Invalid ZIP target")?)
            .map_err(|e| e.to_string())?;
        let mut out = File::create_new(&dest).map_err(|e| e.to_string())?;
        let written = std::io::copy(&mut item.by_ref().take(allowed + 1), &mut out)
            .map_err(|e| e.to_string())?;
        quota.record(tier, written)?;
    }
    Ok(())
}

fn tar_stream_limit(total_slack: u64) -> u64 {
    PACKAGE_LIMIT + total_slack + (MAX_ARCHIVE_MEMBERS as u64) * 1536 + 2048
}

fn detect_tar_wrapper_prefix(bytes: &[u8], total_slack: u64) -> Result<Option<String>, String> {
    let total_cap = PACKAGE_LIMIT + total_slack;
    let gz = flate2::read::GzDecoder::new(Cursor::new(bytes)).take(tar_stream_limit(total_slack));
    let mut archive = tar::Archive::new(gz);
    let entries = archive.entries().map_err(|e| e.to_string())?;
    let mut paths = Vec::new();
    let mut running_total = 0u64;
    for next in entries {
        if paths.len() >= MAX_ARCHIVE_MEMBERS {
            return Err("Too many package archive members".into());
        }
        let entry = next.map_err(|e| e.to_string())?;
        let entry_type = entry.header().entry_type();
        if entry_type.is_pax_global_extensions() || entry_type.is_pax_local_extensions() {
            continue;
        }
        if entry_type.is_symlink() || entry_type.is_hard_link() {
            return Err("Symlink or hardlink rejected in tar archive".into());
        }
        if !entry_type.is_dir() && !entry_type.is_file() {
            return Err("Package archive entry is not a regular file".into());
        }
        if entry_type.is_file() {
            let declared_size = entry.header().size().map_err(|e| e.to_string())?;
            if declared_size > COMPONENT_LIMIT {
                return Err("Package resource size or count rejected".into());
            }
            running_total = running_total
                .checked_add(declared_size)
                .ok_or("Package exceeds size limit")?;
            if running_total > total_cap {
                return Err("Package exceeds size limit".into());
            }
        }
        let raw_path = entry.path().map_err(|e| e.to_string())?;
        let raw_name = raw_path.to_str().ok_or("Invalid tar member path")?;
        let owned = if entry_type.is_dir() && !raw_name.ends_with('/') {
            format!("{raw_name}/")
        } else {
            raw_name.to_owned()
        };
        paths.push(owned);
    }
    Ok(common_wrapper_prefix(paths.iter().map(String::as_str)))
}

/// Unpack a `.tar.gz` archive into `root` while strictly forbidding path traversal,
/// symlinks, hardlinks, special files, and gzip/tar decompression bombs.
pub(crate) fn unpack_tar_gz(bytes: &[u8], root: &Path, total_slack: u64) -> Result<(), String> {
    let wrapper_prefix = detect_tar_wrapper_prefix(bytes, total_slack)?;
    let gz = flate2::read::GzDecoder::new(Cursor::new(bytes)).take(tar_stream_limit(total_slack));
    let mut archive = tar::Archive::new(gz);
    let mut quota = PackageQuota::new(PACKAGE_LIMIT + total_slack, 0);
    let mut members = 0usize;

    let entries = archive.entries().map_err(|e| e.to_string())?;
    for next in entries {
        members += 1;
        if members > MAX_ARCHIVE_MEMBERS {
            return Err("Too many package archive members".into());
        }
        let mut entry = next.map_err(|e| e.to_string())?;
        let entry_type = entry.header().entry_type();
        if entry_type.is_pax_global_extensions() || entry_type.is_pax_local_extensions() {
            continue;
        }
        if entry_type.is_symlink() || entry_type.is_hard_link() {
            return Err("Symlink or hardlink rejected in tar archive".into());
        }
        if !entry_type.is_dir() && !entry_type.is_file() {
            return Err("Package archive entry is not a regular file".into());
        }
        let raw_path = entry.path().map_err(|e| e.to_string())?;
        let raw_name = raw_path.to_str().ok_or("Invalid tar member path")?;
        let Some((normalized, rel_path)) =
            sanitize_archive_rel_path(raw_name, entry_type.is_dir(), true)?
        else {
            continue;
        };
        if entry_type.is_dir() {
            let dest_dir = root.join(&rel_path);
            fs::create_dir_all(&dest_dir).map_err(|e| e.to_string())?;
            continue;
        }
        let declared_size = entry.header().size().map_err(|e| e.to_string())?;
        let tier = classify_for_archive(&normalized, wrapper_prefix.as_deref());
        let allowed = quota.max_bytes_for(tier)?;
        if declared_size > allowed {
            return Err("Package resource size or count rejected".into());
        }
        let dest = root.join(&rel_path);
        fs::create_dir_all(dest.parent().ok_or("Invalid tar target")?)
            .map_err(|e| e.to_string())?;
        let mut out = File::create_new(&dest).map_err(|e| e.to_string())?;
        let written = std::io::copy(&mut entry.by_ref().take(allowed + 1), &mut out)
            .map_err(|e| e.to_string())?;
        quota.record(tier, written)?;
    }
    Ok(())
}

/// Unpack either a gzip tarball (`.tar.gz`) or ZIP package into `root` using bounded quotas.
pub(crate) fn unpack_archive(bytes: Vec<u8>, root: &Path, total_slack: u64) -> Result<(), String> {
    if bytes.starts_with(&[0x1f, 0x8b]) {
        unpack_tar_gz(&bytes, root, total_slack)
    } else if bytes.starts_with(b"PK") {
        unpack_zip_inner(bytes, root, total_slack, true)
    } else {
        Err("Unsupported package archive format (expected .tar.gz or .zip)".into())
    }
}

/// Locate the package root inside an unpacked archive directory, unwrapping at most
/// one single top-level wrapper folder (such as `<repo>-<rev>/extension.toml`).
pub(crate) fn resolve_unpacked_root(dir: &Path) -> Result<PathBuf, String> {
    let manifest_at_root = dir.join("extension.toml");
    if let Ok(meta) = fs::symlink_metadata(&manifest_at_root)
        && !meta.is_symlink()
        && meta.is_file()
    {
        return dir.canonicalize().map_err(|e| e.to_string());
    }
    let mut subdirs = Vec::new();
    let mut root_files = false;
    for entry in fs::read_dir(dir).map_err(|e| e.to_string())? {
        let entry = entry.map_err(|e| e.to_string())?;
        let name = entry.file_name();
        let lossy = name.to_string_lossy();
        if matches!(lossy.as_ref(), "__MACOSX" | ".DS_Store") {
            continue;
        }
        let meta = fs::symlink_metadata(entry.path()).map_err(|e| e.to_string())?;
        if meta.is_symlink() {
            return Err("Symlink found at unpacked archive root".into());
        }
        if meta.is_dir() {
            subdirs.push(entry.path());
        } else {
            root_files = true;
        }
    }
    if !root_files && subdirs.len() == 1 {
        let candidate = &subdirs[0];
        let nested_manifest = candidate.join("extension.toml");
        if let Ok(meta) = fs::symlink_metadata(&nested_manifest)
            && !meta.is_symlink()
            && meta.is_file()
        {
            return candidate.canonicalize().map_err(|e| e.to_string());
        }
    }
    Err("extension.toml: missing package manifest in unpacked archive".into())
}

/// Read an optional `README.md` from an unpacked extension directory without modifying package digest.
pub(crate) fn read_optional_readme(base: &Path) -> Option<String> {
    for candidate in ["README.md", "readme.md", "Readme.md"] {
        if let Ok(Some(path)) = zed::check_optional_file(base, candidate)
            && let Ok(bytes) = read_bounded(&path, RESOURCE_LIMIT)
            && let Ok(text) = String::from_utf8(bytes)
        {
            return Some(text);
        }
    }
    None
}

impl Package {
    pub fn read(base: &Path) -> Result<Self, String> {
        let base = base.canonicalize().map_err(|e| e.to_string())?;
        let raw = read_bounded(&check_resource(&base, "extension.toml")?, RESOURCE_LIMIT)?;
        let table: toml::map::Map<String, toml::Value> =
            toml::from_slice(&raw).map_err(|e| format!("extension.toml: {e}"))?;
        let optional_wasm = if table.contains_key("api_version") {
            None
        } else {
            zed::read_optional_extension_wasm(&base, Some(&table))?
        };
        let format = zed::detect_dir_format(&base, &table, optional_wasm.as_deref())?;

        let mut quota = PackageQuota::new(PACKAGE_LIMIT, raw.len() as u64);
        let mut files = BTreeMap::from([(
            PathBuf::from("extension.toml"),
            Arc::<[u8]>::from(raw.clone()),
        )]);
        let mut seen = BTreeSet::from(["extension.toml".to_owned()]);
        let mut load = |name: &str, tier: QuotaTier| -> Result<Arc<[u8]>, String> {
            let path = check_resource(&base, name)?;
            if !seen.insert(name.to_ascii_lowercase()) {
                return Err(format!("Duplicate resource: {name}"));
            }
            let allowed = quota.max_bytes_for(tier)?;
            let bytes = read_bounded(&path, allowed)?;
            quota.record(tier, bytes.len() as u64)?;
            Ok(bytes.into())
        };

        if format == PackageFormat::Zed {
            return zed::read_zed_package(&base, raw, optional_wasm, &mut files, &mut load);
        }

        let mut manifest: PluginManifest =
            toml::from_slice(&raw).map_err(|e| format!("extension.toml: {e}"))?;
        manifest.validate(false)?;
        let mut themes = Vec::new();
        let mut ids = BTreeSet::new();
        for name in &manifest.themes {
            let bytes = load(name, QuotaTier::TextResource)?;
            let mut theme: Theme =
                serde_json::from_slice(&bytes).map_err(|e| format!("{name}: {e}"))?;
            if !valid_id(&theme.id)
                || !theme.id.starts_with(&format!("{}.", manifest.id))
                || !ids.insert(theme.id.clone())
                || theme.name.trim().is_empty()
            {
                return Err(format!("Invalid or duplicate theme ID: {}", theme.id));
            }
            zed::validate_theme_colors(&theme, name)?;
            theme.plugin_id = manifest.id.clone();
            themes.push(theme);
            files.insert(PathBuf::from(name), bytes);
        }
        let grammars = languages::read(&mut manifest.languages, &mut files, &mut load)?;
        if let Some(name) = &manifest.component {
            let bytes = load(name, QuotaTier::ComponentWasm)?;
            files.insert(PathBuf::from(name), bytes);
        }
        let digest = compute_digest(&files)?;
        Ok(Self {
            manifest,
            themes,
            icon_themes: Vec::new(),
            grammars,
            digest,
            files,
        })
    }

    #[cfg(test)]
    pub(crate) fn read_zip(bytes: Vec<u8>) -> Result<Self, String> {
        let temp = tempfile::tempdir().map_err(|e| e.to_string())?;
        unpack_zip(bytes, temp.path(), 0)?;
        Self::read(temp.path())
    }

    pub fn component(&self) -> Option<&[u8]> {
        self.manifest
            .component
            .as_ref()
            .map(|name| self.files[Path::new(name)].as_ref())
    }

    pub fn persist(&self, packages: &Path) -> Result<(), String> {
        let path = packages.join(&self.digest);
        if path.exists() {
            if Self::read(&path)?.digest != self.digest {
                return Err("Corrupt installed copy".into());
            }
            return Ok(());
        }
        let staging = tempfile::tempdir_in(packages).map_err(|e| e.to_string())?;
        for (relative, bytes) in &self.files {
            let dest = staging.path().join(relative);
            fs::create_dir_all(dest.parent().ok_or("Missing package directory")?)
                .map_err(|e| e.to_string())?;
            fs::write(dest, bytes).map_err(|e| e.to_string())?;
        }
        fs::rename(staging.path(), path).map_err(|e| e.to_string())
    }
}

pub(super) trait ValidateManifest: Sized {
    fn validate_schema(&self) -> Result<(), String>;
    fn builtin(source: &str) -> Result<Self, String>;
    fn validate(&mut self, builtin: bool) -> Result<(), String>;
}
impl ValidateManifest for PluginManifest {
    fn validate_schema(&self) -> Result<(), String> {
        let mut keys = BTreeSet::new();
        if self.settings.len() > 64 {
            return Err("At most 64 settings per plugin".into());
        }
        for field in &self.settings {
            let choices: BTreeSet<_> = field.choices.iter().collect();
            if !valid_id(&field.key)
                || !keys.insert(&field.key)
                || field.title.trim().is_empty()
                || field.title.len() > 256
                || field
                    .titles
                    .values()
                    .any(|s| s.trim().is_empty() || s.len() > 256)
                || field.description.len() > 4096
                || field.section.len() > 128
                || field.subsection.len() > 128
                || field
                    .section_titles
                    .values()
                    .any(|s| s.trim().is_empty() || s.len() > 128)
                || field
                    .subsection_titles
                    .values()
                    .any(|s| s.trim().is_empty() || s.len() > 128)
                || field.section_titles.len() > 64
                || field.subsection_titles.len() > 64
                || choices.len() != field.choices.len()
                || choices.len() > 32
                || choices.iter().any(|s| s.is_empty() || s.len() > 4096)
            {
                return Err(format!(
                    "Invalid or duplicate plugin setting: {}",
                    field.key
                ));
            }
            if !field.section.is_empty() && !valid_id(&field.section) {
                return Err(format!("Invalid setting section: {}", field.section));
            }
            field.validate_schema()?;
        }
        Ok(())
    }

    /// Native adapters are a host privilege. No path from the install index
    /// or an extension package can select this validation mode.
    fn builtin(source: &str) -> Result<Self, String> {
        let mut manifest: Self =
            toml::from_str(source).map_err(|e| format!("Embedded plugin: {e}"))?;
        manifest.validate(true)?;
        if manifest.languages.is_empty()
            || manifest.languages.iter().any(|l| l.adapter.is_empty())
            || manifest.component.is_some()
            || !manifest.permissions.is_empty()
            || !manifest.dependencies.is_empty()
            || !manifest.commands.is_empty()
            || !manifest.extensions.is_empty()
            || !manifest.settings.is_empty()
            || !manifest.themes.is_empty()
        {
            return Err("Embedded language manifests may only register native adapters".into());
        }
        Ok(manifest)
    }

    fn validate(&mut self, builtin: bool) -> Result<(), String> {
        if self.schema_version != SCHEMA_VERSION {
            return Err(format!(
                "Unsupported plugin schema {}, expected {SCHEMA_VERSION}",
                self.schema_version
            ));
        }
        let requirement = semver::VersionReq::parse(&self.api_version)
            .map_err(|error| format!("Invalid plugin API version requirement: {error}"))?;
        if !requirement
            .matches(&semver::Version::parse(HOST_API_VERSION).expect("valid host version"))
        {
            return Err(format!(
                "Plugin requires API {requirement}, host provides {HOST_API_VERSION}"
            ));
        }
        self.validate_schema()?;
        for (labels, limit) in [(&self.names, 128), (&self.descriptions, 4096)] {
            if labels.len() > 64
                || labels.iter().any(|(key, label)| {
                    !valid_id(key) || label.trim().is_empty() || label.len() > limit
                })
            {
                return Err("Invalid localized plugin metadata".into());
            }
        }
        if !valid_id(&self.id) || self.name.trim().is_empty() || self.name.len() > 128 {
            return Err("Invalid plugin id or name".into());
        }
        for (label, limit) in [
            (&self.publisher, 128),
            (&self.category, 128),
            (&self.license, 256),
            (&self.repository, 1024),
        ] {
            if label.len() > limit || label.chars().any(char::is_control) {
                return Err("Invalid plugin release metadata".into());
            }
        }
        semver::Version::parse(&self.version).map_err(|e| format!("Plugin version: {e}"))?;
        if self.themes.len()
            + self.dependencies.len()
            + self.commands.len()
            + self.menus.len()
            + self.action_groups.len()
            + self.languages.len()
            + self.extensions.len()
            + self.settings.len()
            > MAX_ENTRIES
        {
            return Err("Too many plugin contributions".into());
        }
        let mut declared = BTreeSet::new();
        for dep in &self.dependencies {
            if !valid_id(&dep.id) || dep.id == self.id || !declared.insert(&dep.id) {
                return Err(format!("Invalid, duplicate or self dependency: {}", dep.id));
            }
            semver::VersionReq::parse(&dep.version)
                .map_err(|e| format!("Invalid version requirement for {}: {e}", dep.id))?;
        }
        self.permissions.sort();
        self.permissions.dedup();
        for permission in &self.permissions {
            if !matches!(
                permission.as_str(),
                "editor.read-selection"
                    | "editor.replace-selection"
                    | "editor.read-document"
                    | "editor.edit-document"
                    | "process.language-server"
                    | "storage.private"
                    | "storage.secrets"
                    | "host.progress"
                    | "host.notifications"
                    | "syntax.read"
                    | "syntax.write"
                    | "vcs.read"
                    | "vcs.write"
                    | "project.read"
                    | "workspace.read"
                    | "workspace.write"
                    | "network.https"
                    | "host.events"
                    | "host.context"
                    | "editor.read-workspace"
                    | "editor.edit-workspace"
                    | "editor.index-workspace"
                    | "lsp.read"
            ) && !permission
                .strip_prefix("service.call.")
                .is_some_and(|id| self.dependencies.iter().any(|dep| dep.id == id))
                && !permission
                    .strip_prefix("extension.")
                    .is_some_and(|point| self.extensions.iter().any(|ext| ext.point == point))
            {
                return Err(format!("Unsupported permission: {permission}"));
            }
        }
        crate::host_api::validate(&self.host, &self.permissions)?;
        if self.host != Default::default() && self.component.is_none() {
            return Err("Host capabilities require a Wasm component".into());
        }
        let require = |perm: &str| {
            if self.permissions.iter().any(|p| p == perm) {
                Ok(())
            } else {
                Err(format!("Missing permission: {perm}"))
            }
        };
        let prefix = format!("{}.", self.id);
        if self
            .permissions
            .iter()
            .any(|p| p == "editor.index-workspace")
            && !self.languages.iter().any(|lang| lang.index_workspace)
        {
            return Err("editor.index-workspace requires an indexed workspace language".into());
        }
        let mut ids = BTreeSet::new();
        let mut register = |id: &str| {
            if !valid_id(id) || !id.starts_with(&prefix) || !ids.insert(id.to_owned()) {
                return Err(format!("Duplicate or unqualified contribution ID: {id}"));
            }
            Ok(())
        };
        for command in &mut self.commands {
            register(&command.id)?;
            if command.title.trim().is_empty()
                || command.title.len() > 128
                || command.titles.len() > 64
                || command
                    .titles
                    .values()
                    .any(|label| label.trim().is_empty() || label.len() > 128)
                || command.description.len() > 1024
                || command.descriptions.len() > 64
                || command
                    .descriptions
                    .values()
                    .any(|label| label.trim().is_empty() || label.len() > 1024)
                || !command.icon.is_empty()
                    && (command.icon.len() > 64
                        || !command
                            .icon
                            .bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b == b'-'))
            {
                return Err(format!("Invalid command metadata: {}", command.id));
            }
            command.plugin_id = self.id.clone();
        }
        if self.permissions.iter().any(|p| p == "syntax.read") {
            require("editor.read-document")?;
        }
        let mut group_ids = BTreeSet::new();
        for group in &mut self.action_groups {
            register(&group.id)?;
            if !group_ids.insert(group.id.clone())
                || group.title.trim().is_empty()
                || group.title.len() > 128
                || group.titles.len() > 64
                || group
                    .titles
                    .values()
                    .any(|label| label.trim().is_empty() || label.len() > 128)
                || group.location.len() > 128
                || !valid_id(&group.location)
                || group.group.len() > 128
                || group.parent.len() > 128
                || !group.icon.is_empty()
                    && (group.icon.len() > 64
                        || !group
                            .icon
                            .bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b == b'-'))
            {
                return Err(format!("Invalid action group: {}", group.id));
            }
            group.plugin_id = self.id.clone();
        }
        for group in &self.action_groups {
            if group.parent.is_empty() {
                continue;
            }
            if group.parent == group.id
                || !group_ids.contains(&group.parent)
                || self
                    .action_groups
                    .iter()
                    .find(|parent| parent.id == group.parent)
                    .is_some_and(|parent| parent.location != group.location)
            {
                return Err(format!("Invalid parent group for {}", group.id));
            }
            let mut cursor = group.parent.as_str();
            for _ in 0..=self.action_groups.len() {
                let Some(parent) = self.action_groups.iter().find(|item| item.id == cursor) else {
                    break;
                };
                if parent.parent == group.id {
                    return Err("Action group cycle is not allowed".into());
                }
                if parent.parent.is_empty() {
                    break;
                }
                cursor = parent.parent.as_str();
            }
        }
        let mut locations = BTreeSet::new();
        for menu in &self.menus {
            // Hosts can expose additional named menu locations without an SDK change.
            if !valid_id(&menu.location)
                || !locations.insert((&menu.location, &menu.command))
                || !self.commands.iter().any(|cmd| cmd.id == menu.command)
                || (!menu.parent.is_empty() && !group_ids.contains(&menu.parent))
                || menu.title.len() > 128
                || menu.titles.len() > 64
                || menu
                    .titles
                    .values()
                    .any(|label| label.trim().is_empty() || label.len() > 128)
            {
                return Err(format!(
                    "Invalid menu entry {} at {}",
                    menu.command, menu.location
                ));
            }
        }
        let mut executable = !self.commands.is_empty();
        for ext in &mut self.extensions {
            register(&ext.id)?;
            if !valid_id(&ext.point) || ext.version == 0 {
                return Err("Invalid extension point or version".into());
            }
            if (ext.point == "project.template"
                && match ext.version {
                    1 => ext.project_template().is_none(),
                    2 => ext.project_template_v2().is_none(),
                    _ => true,
                })
                || (ext.point == "project.fileTemplate" && ext.file_template_group().is_none())
                || (ext.point == "json5.schema" && ext.json5_schema().is_none())
            {
                return Err(format!("Invalid declarative extension {}", ext.id));
            }
            if ext.point == "test.runner"
                && ext.version == 1
                && ["cases", "coverage"].iter().any(|key| {
                    ext.config
                        .get(*key)
                        .is_some_and(|value| !value.is_boolean() || !ext.executable)
                })
            {
                return Err(
                    "test.runner cases/coverage requires an executable and a boolean".into(),
                );
            }
            if ext.point == "vcs.provider" {
                require("extension.vcs.provider")?;
                if ext.config["git"] == true {
                    require("vcs.read")?;
                }
                if open_deveco_core::plugin::vcs::validate_provider(ext)? {
                    require("vcs.write")?;
                }
            }
            if ext.point == "refactor.provider" {
                require("editor.read-document")?;
                require("editor.edit-document")?;
                require("syntax.read")?;
                require("syntax.write")?;
                crate::refactor::validate(ext, &self.languages)?;
            }
            if ext.point == "ui.editorAnnotations" {
                require("editor.read-document")?;
                crate::annotations::validate(ext)?;
            }
            if ext.point == "ui.projectViewDecorator" {
                require("extension.ui.projectViewDecorator")?;
                crate::ui::validate_decorator(ext)?;
            }
            if ext.point == "ui.treeProvider" {
                require("extension.ui.treeProvider")?;
                crate::ui::validate_tree_provider(ext)?;
            }
            if ext.point == "ui.searchEverywhere" {
                require("extension.ui.searchEverywhere")?;
                crate::ui::validate_search(ext)?;
            }
            if ext.point == "ui.toolWindow" {
                crate::ui::validate_tool_window(ext, &self.commands)?;
            }
            if ext.point == "ui.statusBarWidget" {
                crate::ui::validate_status_bar_widget(ext, &self.commands)?;
            }
            if ext.point == "ui.editorBanner" {
                crate::ui::validate_editor_banner(ext)?;
            }
            if ext.point == "plugin.events" {
                require("extension.plugin.events")?;
                crate::events::validate_plugin(ext, &self.dependencies)?;
            }
            if ext.point == "ide.events" && ext.version == 1 {
                require("extension.ide.events")?;
                crate::events::validate(ext)?;
            }
            if ext.point == "ui.editor" && ext.version == 1 {
                crate::editor::validate(ext, require)?;
            }
            if ext.point == "plugin.service" && ext.version == 1 {
                crate::service::validate(ext)?;
            }
            ext.plugin_id = self.id.clone();
            executable |= ext.executable;
        }
        for language in &mut self.languages {
            language.plugin_id = self.id.clone();
            if !valid_id(&language.id)
                || language.name.trim().is_empty()
                || !(1..=8).contains(&language.tab_size)
                || language.targets.is_empty()
                    && language.extensions.is_empty()
                    && language.filenames.is_empty()
                || language
                    .extensions
                    .iter()
                    .any(|s| !valid_id(s) || s.contains('.'))
                || language
                    .filenames
                    .iter()
                    .any(|s| s.is_empty() || s.contains(['/', '\\']))
            {
                return Err(format!("Invalid language {}", language.id));
            }
            languages::validate_provider(language, builtin)?;
            if !language.grammar.is_empty()
                && (!valid_id(&language.grammar) || language.grammar.contains('.'))
            {
                return Err(format!("Invalid grammar name for {}", language.id));
            }
            if !language.query_files.runnables.is_empty() {
                require("editor.read-document")?;
            }
            if !language.grammar_wasm.is_empty() {
                if language.grammar.is_empty() {
                    return Err(format!("Missing grammar name for {}", language.id));
                }
                require("editor.read-document")?;
            }
            if !language.grammar.is_empty()
                && (!language.grammar_file.is_empty() || !language.patterns.is_empty())
            {
                return Err(format!("Choose one syntax engine for {}", language.id));
            }
            if language.query_files != Default::default() && language.grammar.is_empty() {
                return Err(format!(
                    "Queries require a Tree-sitter grammar for {}",
                    language.id
                ));
            }
            if language.workspace {
                require("editor.read-workspace")?;
                if language
                    .providers
                    .iter()
                    .any(|p| matches!(p.as_str(), "rename" | "refactor"))
                {
                    require("editor.edit-workspace")?;
                }
            }
            if language.index_workspace {
                if !language.workspace {
                    return Err("index_workspace requires workspace=true".into());
                }
                require("editor.index-workspace")?;
                require("editor.read-document")?;
            }
            if language.server {
                require("process.language-server")?;
            }
            for provider in &language.providers {
                executable = true;
                require("editor.read-document")?;
                match provider.as_str() {
                    "format" | "rename" | "codeAction" | "refactor" => {
                        require("editor.edit-document")?
                    }
                    "completion" | "diagnostics" | "hover" | "definition" | "references"
                    | "signatureHelp" | "inlayHint" | "foldingRange" | "semanticTokens"
                    | "documentSymbol" => {}
                    _ => return Err(format!("Unknown provider: {provider}")),
                }
            }
        }
        if executable != self.component.is_some() {
            return Err(
                "A Wasm component and executable contributions must be declared together".into(),
            );
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use zip::CompressionMethod;
    use zip::ZipWriter;
    use zip::write::SimpleFileOptions;

    fn build_zip(entries: &[(&str, &[u8], SimpleFileOptions)]) -> Vec<u8> {
        let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
        for (name, bytes, opts) in entries {
            writer.start_file(*name, *opts).unwrap();
            writer.write_all(bytes).unwrap();
        }
        writer.finish().unwrap().into_inner()
    }

    #[test]
    fn zed_icon_theme_zip_supports_over_300_svgs_and_tiered_quotas() {
        let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
        let manifest =
            b"id = \"zed.icons\"\nname = \"Zed Icons\"\nversion = \"1.0.0\"\nauthors = [\"Zed\"]\n";
        let icon_theme = br#"{
          // JSONC comments allowed in Zed themes
          "name": "Zed File Icons",
          "themes": [
            {
              "name": "Zed Dark Icons",
              "appearance": "dark",
              "file_icons": {
                "default": { "path": "./icons/icon_000.svg" },
                "rust": { "path": "./icons/icon_001.svg" },
              },
            },
          ],
        }"#;
        let svg_paths: Vec<String> = (0..350).map(|i| format!("icons/icon_{i:03}.svg")).collect();
        let svg_body = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><circle cx="8" cy="8" r="6"/></svg>"#;

        let mut entries: Vec<(&str, &[u8], SimpleFileOptions)> = vec![
            ("extension.toml", manifest, opts),
            ("icon_themes/zed-icons.json", icon_theme, opts),
        ];
        for path in &svg_paths {
            entries.push((path.as_str(), svg_body, opts));
        }

        let pkg =
            Package::read_zip(build_zip(&entries)).expect("350+ SVG Zed icon zip should unpack");
        assert_eq!(pkg.manifest.format, PackageFormat::Zed);
        assert_eq!(pkg.manifest.publisher, "Zed");
        assert!(pkg.manifest.permissions.is_empty());
        assert_eq!(pkg.files.len(), 352);
        let ext = pkg
            .manifest
            .extensions
            .iter()
            .find(|ext| ext.point == "zed.iconTheme")
            .expect("missing zed.iconTheme extension");
        assert_eq!(ext.config["name"], "Zed File Icons");
        assert_eq!(ext.config["appearances"], serde_json::json!(["dark"]));
    }

    #[test]
    fn zed_component_wasm_sets_format_publisher_and_component_on_package() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(
            dir.path().join("extension.toml"),
            "id = \"zed.comp\"\nname = \"Zed Comp\"\nversion = \"0.1.0\"\nschema_version = 1\nauthors = [\"A\", \"B\"]\nrepository = \"https://github.com/zed/comp\"\n",
        )
        .unwrap();
        let wasm = wat::parse_str(
            r#"(component
                (import "zed:extension/platform@0.1.0" (instance)))"#,
        )
        .unwrap();
        fs::write(dir.path().join("extension.wasm"), &wasm).unwrap();

        let pkg = Package::read(dir.path()).unwrap();
        assert_eq!(pkg.manifest.format, PackageFormat::Zed);
        assert_eq!(pkg.manifest.publisher, "A, B");
        assert_eq!(pkg.manifest.component.as_deref(), Some("extension.wasm"));
        assert_eq!(pkg.component(), Some(wasm.as_slice()));
        assert_eq!(
            pkg.manifest.zed.as_ref().unwrap().repository.as_deref(),
            Some("https://github.com/zed/comp")
        );
    }

    #[test]
    fn unpack_zip_rejects_traversal_symlinks_and_zip_bombs() {
        let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
        for bad_path in [
            "../escape.svg",
            "icons/../../escape.svg",
            r"icons\nested.svg",
            "/etc/passwd",
        ] {
            let root = tempfile::tempdir().unwrap();
            let bytes = build_zip(&[(bad_path, b"payload", opts)]);
            assert!(
                unpack_zip(bytes, root.path(), 0).is_err(),
                "expected rejection for zip entry {bad_path}"
            );
            assert!(
                root.path().read_dir().unwrap().next().is_none(),
                "unexpected file written for rejected path {bad_path}"
            );
        }

        #[cfg(unix)]
        {
            let root = tempfile::tempdir().unwrap();
            let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
            writer
                .add_symlink("icons/link.svg", "/etc/passwd", opts)
                .unwrap();
            let bytes = writer.finish().unwrap().into_inner();
            assert!(unpack_zip(bytes, root.path(), 0).is_err());
        }

        // Deflated payload exceeding single icon cap (256 KiB).
        let root = tempfile::tempdir().unwrap();
        let bomb_payload = vec![b'A'; (ICON_RESOURCE_LIMIT as usize) + 1];
        let bomb_zip = build_zip(&[("icons/bomb.svg", &bomb_payload, opts)]);
        assert!(unpack_zip(bomb_zip, root.path(), 0).is_err());
    }

    #[test]
    fn package_quota_enforces_tiered_limits() {
        let mut core_quota = PackageQuota::new(PACKAGE_LIMIT, 0);
        for _ in 0..MAX_ENTRIES {
            core_quota.record(QuotaTier::TextResource, 8).unwrap();
        }
        assert!(core_quota.record(QuotaTier::TextResource, 8).is_err());

        let mut icon_quota = PackageQuota::new(PACKAGE_LIMIT, 0);
        for _ in 0..MAX_ICON_ENTRIES {
            icon_quota.record(QuotaTier::Icon, 8).unwrap();
        }
        assert!(icon_quota.record(QuotaTier::Icon, 8).is_err());

        let mut icon_bytes_quota = PackageQuota::new(PACKAGE_LIMIT, 0);
        for _ in 0..64 {
            icon_bytes_quota
                .record(QuotaTier::Icon, ICON_RESOURCE_LIMIT)
                .unwrap();
        }
        assert!(icon_bytes_quota.record(QuotaTier::Icon, 1).is_err());

        let mut wasm_quota = PackageQuota::new(PACKAGE_LIMIT, 0);
        for _ in 0..MAX_GRAMMAR_ENTRIES {
            wasm_quota.record(QuotaTier::GrammarWasm, 8).unwrap();
        }
        assert!(wasm_quota.record(QuotaTier::GrammarWasm, 8).is_err());

        let mut theme_quota = PackageQuota::new(PACKAGE_LIMIT, 0);
        assert!(
            theme_quota
                .record(QuotaTier::Theme, THEME_RESOURCE_LIMIT + 1)
                .is_err()
        );
    }

    fn build_tar_gz(builder_fn: impl FnOnce(&mut tar::Builder<Vec<u8>>)) -> Vec<u8> {
        let mut tar_buf = tar::Builder::new(Vec::new());
        builder_fn(&mut tar_buf);
        let tar_bytes = tar_buf.into_inner().unwrap();
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        std::io::Write::write_all(&mut gz, &tar_bytes).unwrap();
        gz.finish().unwrap()
    }

    fn append_tar_file(builder: &mut tar::Builder<Vec<u8>>, path: &str, bytes: &[u8]) {
        let mut header = tar::Header::new_gnu();
        header.set_entry_type(tar::EntryType::Regular);
        header.set_size(bytes.len() as u64);
        header.set_mode(0o644);
        header.set_cksum();
        builder.append_data(&mut header, path, bytes).unwrap();
    }

    #[test]
    fn unpack_tar_gz_unwraps_github_wrapper_and_reads_zed_package() {
        let manifest = b"id = \"zed.sample\"\nname = \"Zed Sample\"\nversion = \"0.3.0\"\nauthors = [\"Zed\"]\n";
        let theme = br#"{"name":"Sample","themes":[{"name":"Sample Light","appearance":"light","style":{}}]}"#;
        let bytes = build_tar_gz(|tar| {
            append_tar_file(tar, "./sample-main/extension.toml", manifest);
            append_tar_file(tar, "./sample-main/themes/sample.json", theme);
            append_tar_file(tar, "./sample-main/README.md", b"# Sample\nHello");
        });

        let root = tempfile::tempdir().unwrap();
        unpack_archive(bytes, root.path(), 0).unwrap();
        let pkg_dir = resolve_unpacked_root(root.path()).unwrap();
        let pkg = Package::read(&pkg_dir).unwrap();
        assert_eq!(pkg.manifest.id, "zed.sample");
        assert_eq!(pkg.themes.len(), 1);
        assert!(read_optional_readme(&pkg_dir).unwrap().contains("# Sample"));
    }

    #[test]
    fn unpack_tar_gz_rejects_traversal_symlinks_hardlinks_and_gz_bombs() {
        for bad_path in ["../escape.toml", "sub/../../escape.toml", "/etc/passwd"] {
            let mut header = tar::Header::new_gnu();
            header.set_entry_type(tar::EntryType::Regular);
            header.set_size(4);
            header.set_mode(0o644);
            header.set_cksum();
            let raw_hdr = header.as_mut_bytes();
            let name_bytes = bad_path.as_bytes();
            raw_hdr[..name_bytes.len()].copy_from_slice(name_bytes);
            header.set_cksum();
            let mut tar_data = Vec::from(header.as_bytes());
            tar_data.extend_from_slice(b"evil");
            tar_data.resize(512 * 4, 0);
            let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
            std::io::Write::write_all(&mut gz, &tar_data).unwrap();
            let gz_bytes = gz.finish().unwrap();

            let root = tempfile::tempdir().unwrap();
            assert!(
                unpack_tar_gz(&gz_bytes, root.path(), 0).is_err(),
                "expected rejection for {bad_path}"
            );
            assert!(root.path().read_dir().unwrap().next().is_none());
        }

        // Reject symlink and hardlink tar entries.
        for link_type in [tar::EntryType::Symlink, tar::EntryType::Link] {
            let bytes = build_tar_gz(|tar| {
                let mut header = tar::Header::new_gnu();
                header.set_entry_type(link_type);
                header.set_size(0);
                header.set_mode(0o777);
                header
                    .set_link_name("/etc/passwd")
                    .expect("valid link target");
                header.set_cksum();
                tar.append_data(&mut header, "bad-link", std::io::empty())
                    .unwrap();
            });
            let root = tempfile::tempdir().unwrap();
            assert!(unpack_tar_gz(&bytes, root.path(), 0).is_err());
        }

        // Reject oversized text payload (compression bomb beyond RESOURCE_LIMIT).
        let oversized = vec![b'x'; (RESOURCE_LIMIT as usize) + 1];
        let gz_bomb = build_tar_gz(|tar| {
            append_tar_file(tar, "README.md", &oversized);
        });
        let root = tempfile::tempdir().unwrap();
        assert!(unpack_tar_gz(&gz_bomb, root.path(), 0).is_err());

        // Strict root quota: nested <dir>/extension.wasm in a signed zip does NOT get ComponentWasm limit (16 MiB).
        assert_eq!(
            QuotaTier::classify("extension.wasm"),
            QuotaTier::ComponentWasm
        );
        assert_eq!(
            QuotaTier::classify("nested/extension.wasm"),
            QuotaTier::GrammarWasm
        );
        assert_eq!(QuotaTier::classify("themes/dark.json"), QuotaTier::Theme);
        assert_eq!(
            QuotaTier::classify("nested/themes/dark.json"),
            QuotaTier::TextResource
        );

        // Forged huge tar header (30 GiB) must be rejected immediately at header inspection
        // before attempting to decompress body bytes.
        let mut huge_hdr = tar::Header::new_gnu();
        huge_hdr.set_entry_type(tar::EntryType::Regular);
        huge_hdr.set_path("extension.wasm").unwrap();
        huge_hdr.set_size(30 * 1024 * 1024 * 1024);
        huge_hdr.set_mode(0o644);
        huge_hdr.set_cksum();
        let mut huge_tar = Vec::from(huge_hdr.as_bytes());
        huge_tar.resize(1024, 0);
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        std::io::Write::write_all(&mut gz, &huge_tar).unwrap();
        let huge_gz = gz.finish().unwrap();
        let root = tempfile::tempdir().unwrap();
        let started = std::time::Instant::now();
        assert!(unpack_tar_gz(&huge_gz, root.path(), 0).is_err());
        assert!(started.elapsed() < std::time::Duration::from_secs(1));
    }

    #[test]
    fn lsp_read_permission_is_accepted_by_manifest_validation() {
        let mut valid: PluginManifest = toml::from_str(&format!(
            r#"
schema_version = {SCHEMA_VERSION}
api_version = "^{HOST_API_VERSION}"
id = "demo.lsp_reader"
name = "LSP Reader"
version = "0.1.0"
permissions = ["lsp.read"]
"#
        ))
        .expect("parse valid manifest");
        assert!(valid.validate(false).is_ok());

        let mut unknown: PluginManifest = toml::from_str(&format!(
            r#"
schema_version = {SCHEMA_VERSION}
api_version = "^{HOST_API_VERSION}"
id = "demo.lsp_reader"
name = "LSP Reader"
version = "0.1.0"
permissions = ["lsp.write"]
"#
        ))
        .expect("parse unknown permission manifest");
        let err = unknown.validate(false).unwrap_err();
        assert_eq!(err, "Unsupported permission: lsp.write");
    }
}
