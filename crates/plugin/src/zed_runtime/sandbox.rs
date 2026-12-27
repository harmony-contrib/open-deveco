//! Per-extension WASI 0.2 sandbox, archive confinement, and worktree containment.

use cap_fs_ext::{DirExt, FollowSymlinks, OpenOptionsFollowExt};
use cap_std::fs::{Dir, OpenOptions};
use flate2::read::GzDecoder;
use std::{
    fs,
    io::{self, Read, Write},
    path::{Component, Path, PathBuf},
};
use tar::{Archive, EntryType};
use wasmtime_wasi::{FsPerms, WasiCtx, WasiCtxBuilder, p2::pipe::MemoryOutputPipe};
use zip::ZipArchive;

use super::types::ZedDownloadedFileType;

pub(crate) const MAX_STDIO_BYTES: usize = 256 << 10;
const WORKTREE_READ_LIMIT: usize = 2 << 20;
const MAX_DOWNLOAD_FILE_BYTES: u64 = 128 << 20;
const MAX_ARCHIVE_TOTAL_BYTES: u64 = 256 << 20;
const MAX_ARCHIVE_ENTRIES: usize = 8192;
const MAX_PATH_COMPONENTS: usize = 48;

/// Validate an extension identifier before mapping it under `zed-work/<ext-id>/`.
pub(crate) fn validate_extension_id(id: &str) -> Result<(), String> {
    if id.is_empty()
        || id.len() > 128
        || !id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'))
        || matches!(id, "." | "..")
    {
        return Err(format!("Invalid Zed extension ID for sandbox: '{id}'"));
    }
    Ok(())
}

/// Canonical per-extension working directory `<plugin_dir>/zed-work/<ext-id>/`.
pub fn workdir_path(plugin_dir: &Path, extension_id: &str) -> Result<PathBuf, String> {
    validate_extension_id(extension_id)?;
    Ok(plugin_dir.join("zed-work").join(extension_id))
}

/// Ensure `<plugin_dir>/zed-work/<ext-id>/` exists and is a regular non-symlink directory.
pub(crate) fn ensure_workdir(plugin_dir: &Path, extension_id: &str) -> Result<PathBuf, String> {
    let dir = workdir_path(plugin_dir, extension_id)?;
    let zed_work = plugin_dir.join("zed-work");
    fs::create_dir_all(&zed_work).map_err(|e| format!("Failed creating zed-work root: {e}"))?;
    if let Ok(meta) = fs::symlink_metadata(&zed_work)
        && !meta.is_dir()
    {
        return Err("zed-work root is not a regular directory".into());
    }
    match fs::symlink_metadata(&dir) {
        Ok(meta) => {
            if !meta.is_dir() || meta.file_type().is_symlink() {
                return Err(format!(
                    "Zed sandbox directory for '{extension_id}' is not a regular directory"
                ));
            }
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            fs::create_dir(&dir).map_err(|err| {
                format!("Failed creating Zed sandbox for '{extension_id}': {err}")
            })?;
        }
        Err(e) => return Err(format!("Failed inspecting Zed sandbox: {e}")),
    }
    // Verify via cap-std without following a symlink at the leaf.
    Dir::open_ambient_dir(&zed_work, cap_std::ambient_authority())
        .and_then(|parent| parent.open_dir_nofollow(extension_id))
        .map_err(|e| format!("Zed sandbox directory failed capability check: {e}"))?;
    Ok(dir)
}

/// Permanently remove `<plugin_dir>/zed-work/<ext-id>/` on extension uninstall.
pub fn remove_workdir(plugin_dir: &Path, extension_id: &str) -> Result<(), String> {
    let dir = workdir_path(plugin_dir, extension_id)?;
    match fs::symlink_metadata(&dir) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Ok(meta) if meta.file_type().is_symlink() => {
            fs::remove_file(&dir).map_err(|e| e.to_string())
        }
        Ok(_) => fs::remove_dir_all(&dir).map_err(|e| e.to_string()),
        Err(e) => Err(e.to_string()),
    }
}

/// Build a strictly sandboxed WASI Preview 2 context for one Zed extension.
///
/// Only `<plugin_dir>/zed-work/<ext-id>/` is preopened (as `.` and `/`).
/// Host environment variables, CLI args, host stdin, sockets, and DNS lookup
/// remain closed/denied.
pub(crate) fn build_wasi_ctx(
    workdir: &Path,
) -> Result<(WasiCtx, MemoryOutputPipe, MemoryOutputPipe), String> {
    let stdout = MemoryOutputPipe::new(MAX_STDIO_BYTES);
    let stderr = MemoryOutputPipe::new(MAX_STDIO_BYTES);
    let mut builder = WasiCtxBuilder::new();
    builder.stdout(stdout.clone());
    builder.stderr(stderr.clone());
    builder.initial_cwd(".");
    builder
        .preopened_dir(workdir, ".", FsPerms::ReadWrite)
        .map_err(|e| format!("Failed mounting WASI '.' preopen: {e}"))?;
    builder
        .preopened_dir(workdir, "/", FsPerms::ReadWrite)
        .map_err(|e| format!("Failed mounting WASI '/' preopen: {e}"))?;
    Ok((builder.build(), stdout, stderr))
}

/// Open a directory via cap-std rejecting symlinks on the leaf directory name.
pub(crate) fn open_dir_checked(path: &Path) -> Result<Dir, String> {
    let parent = path.parent().ok_or("Invalid directory root")?;
    let name = path.file_name().ok_or("Invalid directory root")?;
    Dir::open_ambient_dir(parent, cap_std::ambient_authority())
        .and_then(|dir| dir.open_dir_nofollow(name))
        .map_err(|e| format!("Directory capability check failed: {}", e.kind()))
}

fn is_windows_reserved(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    let stem = lower.split('.').next().unwrap_or_default().trim_end();
    matches!(stem, "con" | "prn" | "aux" | "nul" | "conin$" | "conout$")
        || ["com", "lpt"].iter().any(|p| {
            stem.strip_prefix(p).is_some_and(|s| {
                s.len() == 1 && s.as_bytes()[0].is_ascii_digit() || matches!(s, "¹" | "²" | "³")
            })
        })
}

pub(crate) fn normalize_sandbox_rel(raw: &str, allow_root: bool) -> Result<Vec<String>, String> {
    if raw.len() > 1024 || raw.contains(['\0', '\\']) || raw.contains(':') {
        return Err("Invalid sandbox path".into());
    }
    let trimmed = raw.trim_start_matches('/');
    let mut parts = Vec::new();
    for seg in trimmed.split('/') {
        if seg.is_empty() || seg == "." {
            continue;
        }
        if seg == ".." || seg.chars().any(char::is_control) || is_windows_reserved(seg) {
            return Err(format!("Unsafe sandbox path component: '{seg}'"));
        }
        parts.push(seg.to_owned());
        if parts.len() > MAX_PATH_COMPONENTS {
            return Err("Sandbox path exceeds maximum depth".into());
        }
    }
    if parts.is_empty() && !allow_root {
        return Err("Expected a non-empty file path inside sandbox".into());
    }
    Ok(parts)
}

fn normalize_archive_entry(path: &Path) -> Result<Vec<String>, String> {
    let mut parts = Vec::new();
    for comp in path.components() {
        match comp {
            Component::CurDir => {}
            Component::Normal(s) => {
                let s = s.to_str().ok_or("Non-UTF-8 path in archive")?;
                if s.is_empty()
                    || s.contains(['\0', '\\', ':'])
                    || s.chars().any(char::is_control)
                    || is_windows_reserved(s)
                {
                    return Err(format!("Unsafe archive entry path: '{s}'"));
                }
                parts.push(s.to_owned());
                if parts.len() > MAX_PATH_COMPONENTS {
                    return Err("Archive path exceeds maximum depth".into());
                }
            }
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(format!(
                    "Archive entry attempts path escape: {}",
                    path.display()
                ));
            }
        }
    }
    Ok(parts)
}

fn descend_create_nofollow(mut dir: Dir, components: &[String]) -> Result<Dir, String> {
    for seg in components {
        match dir.symlink_metadata(seg) {
            Ok(meta) => {
                if !meta.is_dir() || meta.is_symlink() {
                    return Err(format!("Refusing symlink or non-directory at '{seg}'"));
                }
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                dir.create_dir(seg).map_err(|err| err.to_string())?;
            }
            Err(e) => return Err(e.to_string()),
        }
        dir = dir
            .open_dir_nofollow(seg)
            .map_err(|e| format!("Sandbox directory error at '{seg}': {}", e.kind()))?;
    }
    Ok(dir)
}

fn write_sandbox_file_from_reader(
    parent: &Dir,
    name: &str,
    reader: impl Read,
    executable: bool,
    max_bytes: u64,
) -> Result<u64, String> {
    match parent.symlink_metadata(name) {
        Ok(meta) if meta.is_symlink() || meta.is_dir() => {
            return Err(format!(
                "Refusing to overwrite symlink or directory '{name}'"
            ));
        }
        _ => {}
    }
    let mut opts = OpenOptions::new();
    opts.write(true)
        .create(true)
        .truncate(true)
        .follow(FollowSymlinks::No);
    #[cfg(unix)]
    {
        use cap_std::fs::OpenOptionsExt;
        opts.mode(if executable { 0o755 } else { 0o644 });
    }
    #[cfg(not(unix))]
    let _ = executable;

    let mut file = parent
        .open_with(name, &opts)
        .map_err(|e| format!("Failed creating sandbox file '{name}': {}", e.kind()))?;
    let mut limited = reader.take(max_bytes + 1);
    let written = io::copy(&mut limited, &mut file)
        .map_err(|e| format!("Failed writing sandbox file '{name}': {e}"))?;
    if written > max_bytes {
        let _ = parent.remove_file(name);
        return Err(format!("File '{name}' exceeds maximum size limit"));
    }
    file.flush().map_err(|e| e.to_string())?;

    #[cfg(unix)]
    if executable {
        use cap_std::fs::PermissionsExt;
        let perms = cap_std::fs::Permissions::from_mode(0o755);
        let _ = file.set_permissions(perms);
    }
    Ok(written)
}

/// Extract or save downloaded payload strictly within the extension's workdir.
pub(crate) fn extract_downloaded_payload(
    workdir: &Path,
    guest_file_path: &str,
    file_type: ZedDownloadedFileType,
    bytes: &[u8],
) -> Result<(), String> {
    let base_parts = normalize_sandbox_rel(guest_file_path, true)?;
    let root_dir = open_dir_checked(workdir)?;

    match file_type {
        ZedDownloadedFileType::Uncompressed => {
            if base_parts.is_empty() {
                return Err("download-file requires a target file path".into());
            }
            let (parents, file_name) = base_parts.split_at(base_parts.len() - 1);
            let parent = descend_create_nofollow(root_dir, parents)?;
            write_sandbox_file_from_reader(
                &parent,
                &file_name[0],
                bytes,
                false,
                MAX_DOWNLOAD_FILE_BYTES,
            )?;
            Ok(())
        }
        ZedDownloadedFileType::Gzip => {
            if base_parts.is_empty() {
                return Err("download-file requires a target file path".into());
            }
            let (parents, file_name) = base_parts.split_at(base_parts.len() - 1);
            let parent = descend_create_nofollow(root_dir, parents)?;
            let decoder = GzDecoder::new(bytes);
            write_sandbox_file_from_reader(
                &parent,
                &file_name[0],
                decoder,
                false,
                MAX_DOWNLOAD_FILE_BYTES,
            )?;
            Ok(())
        }
        ZedDownloadedFileType::GzipTar => {
            let base_dir = descend_create_nofollow(root_dir, &base_parts)?;
            extract_tar_reader(&base_dir, GzDecoder::new(bytes))
        }
        ZedDownloadedFileType::Zip => {
            let base_dir = descend_create_nofollow(root_dir, &base_parts)?;
            extract_zip_bytes(&base_dir, bytes)
        }
        ZedDownloadedFileType::Bzip2 | ZedDownloadedFileType::Bzip2Tar => {
            Err("bzip2/bzip2-tar archive decoding is not supported in this build".into())
        }
    }
}

fn extract_tar_reader<R: Read>(base_dir: &Dir, reader: R) -> Result<(), String> {
    let mut archive = Archive::new(reader);
    let mut total_bytes: u64 = 0;
    let entries = archive
        .entries()
        .map_err(|e| format!("Invalid tar archive: {e}"))?;
    for (idx, entry) in entries.enumerate() {
        if idx >= MAX_ARCHIVE_ENTRIES {
            return Err("Tar archive exceeds maximum entry count".into());
        }
        let mut entry = entry.map_err(|e| format!("Malformed tar entry: {e}"))?;
        let kind = entry.header().entry_type();
        let entry_path = entry
            .path()
            .map_err(|e| format!("Invalid tar entry path: {e}"))?
            .into_owned();
        let rel = normalize_archive_entry(&entry_path)?;
        if rel.is_empty() {
            continue;
        }
        match kind {
            EntryType::Directory => {
                let dir = base_dir
                    .try_clone()
                    .map_err(|e| format!("Sandbox clone error: {e}"))?;
                descend_create_nofollow(dir, &rel)?;
            }
            EntryType::Regular => {
                let (parents, file_name) = rel.split_at(rel.len() - 1);
                let dir = base_dir
                    .try_clone()
                    .map_err(|e| format!("Sandbox clone error: {e}"))?;
                let parent = descend_create_nofollow(dir, parents)?;
                let executable = entry.header().mode().is_ok_and(|mode| mode & 0o111 != 0);
                let remaining = MAX_ARCHIVE_TOTAL_BYTES
                    .saturating_sub(total_bytes)
                    .min(MAX_DOWNLOAD_FILE_BYTES);
                let written = write_sandbox_file_from_reader(
                    &parent,
                    &file_name[0],
                    &mut entry,
                    executable,
                    remaining,
                )?;
                total_bytes = total_bytes
                    .checked_add(written)
                    .ok_or("Archive total size overflow")?;
            }
            _ => {
                return Err(format!(
                    "Tar archive contains unsupported/unsafe entry type at {}",
                    entry_path.display()
                ));
            }
        }
    }
    Ok(())
}

fn extract_zip_bytes(base_dir: &Dir, bytes: &[u8]) -> Result<(), String> {
    let cursor = io::Cursor::new(bytes);
    let mut archive = ZipArchive::new(cursor).map_err(|e| format!("Invalid zip archive: {e}"))?;
    if archive.len() > MAX_ARCHIVE_ENTRIES {
        return Err("Zip archive exceeds maximum entry count".into());
    }
    let mut total_bytes: u64 = 0;
    for i in 0..archive.len() {
        let mut entry = archive
            .by_index(i)
            .map_err(|e| format!("Malformed zip entry: {e}"))?;
        let name = entry
            .name()
            .map(std::borrow::Cow::into_owned)
            .unwrap_or_else(|_| "<zip-entry>".into());
        if entry.is_symlink() {
            return Err(format!("Zip archive contains disallowed symlink: {name}"));
        }
        let Some(safe_path) = entry.enclosed_name() else {
            return Err(format!("Zip entry has unsafe path: {name}"));
        };
        let rel = normalize_archive_entry(&safe_path)?;
        if rel.is_empty() {
            continue;
        }
        if entry.is_dir() {
            let dir = base_dir
                .try_clone()
                .map_err(|e| format!("Sandbox clone error: {e}"))?;
            descend_create_nofollow(dir, &rel)?;
            continue;
        }
        let (parents, file_name) = rel.split_at(rel.len() - 1);
        let dir = base_dir
            .try_clone()
            .map_err(|e| format!("Sandbox clone error: {e}"))?;
        let parent = descend_create_nofollow(dir, parents)?;
        let executable = entry.unix_mode().is_some_and(|mode| mode & 0o111 != 0);
        let remaining = MAX_ARCHIVE_TOTAL_BYTES
            .saturating_sub(total_bytes)
            .min(MAX_DOWNLOAD_FILE_BYTES);
        let written = write_sandbox_file_from_reader(
            &parent,
            &file_name[0],
            &mut entry,
            executable,
            remaining,
        )?;
        total_bytes = total_bytes
            .checked_add(written)
            .ok_or("Zip archive total size overflow")?;
    }
    Ok(())
}

/// Mark a regular file inside `workdir` executable (POSIX `+x`, no-op on Windows).
pub(crate) fn make_file_executable(workdir: &Path, filepath: &str) -> Result<(), String> {
    let parts = normalize_sandbox_rel(filepath, false)?;
    let (parents, name) = parts.split_at(parts.len() - 1);
    let mut dir = open_dir_checked(workdir)?;
    for seg in parents {
        let meta = dir
            .symlink_metadata(seg)
            .map_err(|e| format!("Path missing '{seg}': {}", e.kind()))?;
        if !meta.is_dir() || meta.is_symlink() {
            return Err(format!("Refusing symlink directory '{seg}'"));
        }
        dir = dir
            .open_dir_nofollow(seg)
            .map_err(|e| format!("Failed opening '{seg}': {}", e.kind()))?;
    }
    let meta = dir
        .symlink_metadata(&name[0])
        .map_err(|e| format!("File not found '{}': {}", name[0], e.kind()))?;
    if !meta.is_file() || meta.is_symlink() {
        return Err(
            "make-file-executable requires a regular non-symlink file inside sandbox".into(),
        );
    }
    #[cfg(unix)]
    {
        use cap_std::fs::PermissionsExt;
        let mut opts = OpenOptions::new();
        opts.read(true).follow(FollowSymlinks::No);
        let file = dir
            .open_with(&name[0], &opts)
            .map_err(|e| format!("Failed opening '{}': {}", name[0], e.kind()))?;
        let mode = file
            .metadata()
            .map_err(|e| e.to_string())?
            .permissions()
            .mode();
        let next = mode | ((mode & 0o444) >> 2) | 0o100;
        file.set_permissions(cap_std::fs::Permissions::from_mode(next))
            .map_err(|e| format!("Failed setting executable bit: {e}"))?;
    }
    Ok(())
}

fn is_sensitive_worktree_segment(seg: &str) -> bool {
    let lower = seg.to_ascii_lowercase();
    matches!(
        lower.as_str(),
        ".ssh"
            | "id_rsa"
            | "id_ed25519"
            | "credentials"
            | "local.properties"
            | "key.properties"
            | ".env"
    ) || lower.starts_with(".env.")
        || matches!(
            lower.rsplit('.').next(),
            Some("pem" | "key" | "p12" | "pfx" | "jks" | "keystore")
        )
}

/// Read a UTF-8 text file strictly confined inside `worktree_root`.
pub(crate) fn read_worktree_text_file(
    worktree_root: &Path,
    rel_path: &str,
) -> Result<String, String> {
    if rel_path.is_empty()
        || rel_path.len() > 1024
        || rel_path.starts_with(['/', '\\'])
        || rel_path.contains(['\0', '\\', ':'])
    {
        return Err("Worktree read-text-file expects a relative workspace path".into());
    }
    let mut parts = Vec::new();
    for seg in rel_path.split('/') {
        if seg.is_empty() || seg == "." || seg == ".." || seg.chars().any(char::is_control) {
            return Err("Invalid worktree relative file path".into());
        }
        if is_windows_reserved(seg) || is_sensitive_worktree_segment(seg) {
            return Err(format!("Access denied to protected workspace path '{seg}'"));
        }
        parts.push(seg);
        if parts.len() > MAX_PATH_COMPONENTS {
            return Err("Worktree path exceeds maximum depth".into());
        }
    }
    let (parents, leaf) = parts.split_at(parts.len() - 1);
    let mut dir = open_dir_checked(worktree_root)?;
    for seg in parents {
        let meta = dir
            .symlink_metadata(seg)
            .map_err(|e| format!("Workspace path error: {}", e.kind()))?;
        if !meta.is_dir() || meta.is_symlink() {
            return Err("Refusing to traverse symlink outside workspace".into());
        }
        dir = dir
            .open_dir_nofollow(seg)
            .map_err(|e| format!("Workspace path error: {}", e.kind()))?;
    }
    let leaf = leaf[0];
    let meta = dir
        .symlink_metadata(leaf)
        .map_err(|e| format!("Workspace file error: {}", e.kind()))?;
    if !meta.is_file() || meta.is_symlink() {
        return Err("Expected a regular non-symlink file inside workspace".into());
    }
    let mut opts = OpenOptions::new();
    opts.read(true).follow(FollowSymlinks::No);
    #[cfg(unix)]
    {
        use cap_std::fs::OpenOptionsExt;
        opts.custom_flags(libc::O_NONBLOCK | libc::O_NOCTTY);
    }
    let file = dir
        .open_with(leaf, &opts)
        .map_err(|e| format!("Workspace file read error: {}", e.kind()))?;
    let file_meta = file.metadata().map_err(|e| e.to_string())?;
    if !file_meta.is_file() || file_meta.len() > WORKTREE_READ_LIMIT as u64 {
        return Err("Workspace file exceeds 2 MiB limit".into());
    }
    let mut text = String::new();
    file.take(WORKTREE_READ_LIMIT as u64 + 1)
        .read_to_string(&mut text)
        .map_err(|e| format!("Failed reading UTF-8 file '{rel_path}': {e}"))?;
    if text.len() > WORKTREE_READ_LIMIT {
        return Err("Workspace file exceeds 2 MiB limit".into());
    }
    Ok(text)
}

/// Safe PATH executable lookup without spawning external shells.
pub(crate) fn which_in_path(binary_name: &str) -> Option<String> {
    if binary_name.is_empty()
        || binary_name.contains(['/', '\\', '\0'])
        || binary_name.chars().any(char::is_control)
    {
        return None;
    }
    let path_var = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path_var) {
        let candidate = dir.join(binary_name);
        if is_executable_file(&candidate) {
            return candidate.to_str().map(str::to_owned);
        }
        #[cfg(windows)]
        if let Some(ext_var) = std::env::var_os("PATHEXT") {
            for ext in ext_var.to_string_lossy().split(';') {
                let ext = ext.trim();
                if ext.is_empty() {
                    continue;
                }
                let with_ext = dir.join(format!("{binary_name}{ext}"));
                if is_executable_file(&with_ext) {
                    return with_ext.to_str().map(str::to_owned);
                }
            }
        }
    }
    None
}

#[cfg(unix)]
fn has_executable_permission(meta: &fs::Metadata) -> bool {
    use std::os::unix::fs::PermissionsExt;
    (meta.permissions().mode() & 0o111) != 0
}

#[cfg(not(unix))]
fn has_executable_permission(_meta: &fs::Metadata) -> bool {
    true
}

fn is_executable_file(path: &Path) -> bool {
    fs::metadata(path).is_ok_and(|meta| meta.is_file() && has_executable_permission(&meta))
}

fn resolve_command_inner(
    workdir: &Path,
    raw: &str,
    allow_host_path: bool,
) -> Result<String, String> {
    if raw.is_empty() || raw.len() > 2048 || raw.contains('\0') || raw.chars().any(char::is_control)
    {
        return Err("Invalid plugin executable path".into());
    }
    let raw_path = Path::new(raw);
    if raw_path.is_absolute() || (!allow_host_path && raw.starts_with(['/', '\\'])) {
        if !allow_host_path {
            return Err(format!(
                "Resolved sandbox executable '{raw}' cannot be an absolute host path"
            ));
        }
        if is_executable_file(raw_path) {
            return Ok(raw.to_owned());
        }
        return Err(format!(
            "Resolved LSP executable '{raw}' does not exist or is not executable"
        ));
    }
    // Check inside the per-extension workdir for bare names or relative paths.
    let normalized = raw.replace('\\', "/");
    if let Ok(parts) = normalize_sandbox_rel(&normalized, false) {
        let candidate = parts
            .iter()
            .fold(workdir.to_path_buf(), |p, seg| p.join(seg));
        if candidate.exists() {
            let canonical_workdir = fs::canonicalize(workdir)
                .map_err(|e| format!("Failed resolving extension sandbox: {e}"))?;
            let canonical_candidate = fs::canonicalize(&candidate)
                .map_err(|e| format!("Failed resolving plugin executable '{raw}': {e}"))?;
            if !canonical_candidate.starts_with(&canonical_workdir) {
                return Err(format!(
                    "Resolved relative plugin executable '{raw}' escapes extension sandbox"
                ));
            }
            if is_executable_file(&canonical_candidate) {
                return candidate
                    .to_str()
                    .map(str::to_owned)
                    .ok_or_else(|| "Non-UTF-8 plugin executable path".into());
            }
        }
    } else if raw.contains(['/', '\\']) {
        return Err(format!("Unsafe relative plugin executable path '{raw}'"));
    }
    if allow_host_path
        && !raw.contains(['/', '\\'])
        && let Some(resolved) = which_in_path(raw)
    {
        return Ok(resolved);
    }
    if allow_host_path {
        Err(format!(
            "Resolved LSP executable '{raw}' was not found in extension workdir or PATH"
        ))
    } else {
        Err(format!(
            "Resolved sandbox executable '{raw}' was not found in extension directory"
        ))
    }
}

/// Safely resolve a command returned by a Zed or plugin LSP resolver to an
/// existing executable file on disk without shell invocation.
pub(crate) fn resolve_command_binary(workdir: &Path, raw: &str) -> Result<String, String> {
    resolve_command_inner(workdir, raw, true)
}

/// Resolve an executable strictly inside `workdir` without absolute host paths or `$PATH` fallback.
pub(crate) fn resolve_sandbox_command_binary(workdir: &Path, raw: &str) -> Result<String, String> {
    resolve_command_inner(workdir, raw, false)
}

/// Safely remove stale entries in `parent_dir` (opened with nofollow) except `keep_name`.
pub(crate) fn prune_sandbox_entries(
    parent_dir: &Path,
    keep_name: Option<&str>,
) -> Result<(), String> {
    let dir = match open_dir_checked(parent_dir) {
        Ok(dir) => dir,
        Err(_) if fs::symlink_metadata(parent_dir).is_err() => return Ok(()),
        Err(err) => return Err(err),
    };
    let entries = dir
        .entries()
        .map_err(|e| format!("Failed listing sandbox directory: {e}"))?;
    for entry in entries {
        let entry = entry.map_err(|e| format!("Failed reading sandbox directory entry: {e}"))?;
        let name = entry.file_name();
        let Some(name_str) = name.to_str() else {
            continue;
        };
        if keep_name.is_some_and(|keep| keep == name_str) {
            continue;
        }
        let meta = dir
            .symlink_metadata(&name)
            .map_err(|e| format!("Failed inspecting sandbox entry '{name_str}': {e}"))?;
        if meta.is_symlink() || !meta.is_dir() {
            dir.remove_file(&name)
                .map_err(|e| format!("Failed removing stale sandbox file '{name_str}': {e}"))?;
        } else {
            dir.remove_dir_all(&name)
                .map_err(|e| format!("Failed removing stale sandbox dir '{name_str}': {e}"))?;
        }
    }
    Ok(())
}

/// Filter sensitive credential/secret variables before returning `shell-env`.
pub(crate) fn sanitized_shell_env(custom: &[(String, String)]) -> Vec<(String, String)> {
    const SAFE_HOST_VARS: &[&str] = &[
        "PATH",
        "HOME",
        "USER",
        "LOGNAME",
        "SHELL",
        "TERM",
        "LANG",
        "LC_ALL",
        "LC_CTYPE",
        "TMPDIR",
        "TEMP",
        "TMP",
        "SYSTEMROOT",
        "WINDIR",
        "PATHEXT",
        "COMSPEC",
        "CARGO_HOME",
        "RUSTUP_HOME",
        "GOPATH",
        "JAVA_HOME",
        "NODE_PATH",
        "NVM_DIR",
        "VIRTUAL_ENV",
    ];
    let mut out = Vec::new();
    if custom.is_empty() {
        for key in SAFE_HOST_VARS {
            if let Ok(val) = std::env::var(key) {
                out.push(((*key).to_owned(), val));
            }
        }
        return out;
    }
    for (k, v) in custom {
        let upper = k.to_ascii_uppercase();
        if upper.contains("SECRET")
            || upper.contains("TOKEN")
            || upper.contains("PASSWORD")
            || upper.contains("PRIVATE_KEY")
            || upper.contains("API_KEY")
        {
            continue;
        }
        out.push((k.clone(), v.clone()));
    }
    out
}
