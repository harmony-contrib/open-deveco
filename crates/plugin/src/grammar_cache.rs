//! Optional local compilation cache for Zed `[grammars.<name>]` source specs.
use std::{
    fs,
    path::{Component, Path, PathBuf},
    process::Command,
    sync::Arc,
};

use open_deveco_core::plugin::ZedGrammarManifest;
use sha2::{Digest, Sha256};

const CORE_WASM_HEADER: &[u8; 8] = b"\0asm\x01\0\0\0";
const MAX_GRAMMAR_BYTES: usize = 12 * 1024 * 1024;

pub(crate) fn cache_root() -> Option<PathBuf> {
    if let Some(custom) = std::env::var_os("OPEN_DEVECO_GRAMMAR_CACHE")
        && !custom.is_empty()
    {
        return Some(PathBuf::from(custom));
    }
    if let Some(home) = std::env::var_os("OPEN_DEVECO_HOME")
        && !home.is_empty()
    {
        return Some(PathBuf::from(home).join("cache").join("grammars"));
    }
    user_cache_dir().map(|dir| dir.join("open-deveco").join("grammars"))
}

fn user_cache_dir() -> Option<PathBuf> {
    #[cfg(target_os = "macos")]
    {
        std::env::var_os("HOME")
            .filter(|v| !v.is_empty())
            .map(|home| PathBuf::from(home).join("Library").join("Caches"))
    }
    #[cfg(target_os = "windows")]
    {
        std::env::var_os("LOCALAPPDATA")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        std::env::var_os("XDG_CACHE_HOME")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .or_else(|| {
                std::env::var_os("HOME")
                    .filter(|v| !v.is_empty())
                    .map(|home| PathBuf::from(home).join(".cache"))
            })
    }
}

fn valid_grammar_name(name: &str) -> Result<(), String> {
    if name.is_empty()
        || name.len() > 128
        || !name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
    {
        return Err(format!("Invalid grammar identifier: {name}"));
    }
    Ok(())
}

fn normalize_subpath(raw: Option<&str>) -> Result<String, String> {
    let Some(raw) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(String::new());
    };
    let normalized = raw.replace('\\', "/");
    let mut parts = Vec::new();
    for component in Path::new(&normalized).components() {
        match component {
            Component::CurDir => {}
            Component::Normal(part) => {
                let s = part
                    .to_str()
                    .ok_or_else(|| format!("Invalid UTF-8 grammar subpath: {raw}"))?;
                parts.push(s.to_owned());
            }
            _ => return Err(format!("Unsafe grammar subpath: {raw}")),
        }
    }
    Ok(parts.join("/"))
}

pub(crate) fn cache_key(name: &str, meta: &ZedGrammarManifest) -> Result<String, String> {
    valid_grammar_name(name)?;
    let repo = meta.repository.trim();
    let rev = meta.rev.trim();
    if rev.is_empty() || rev.len() > 256 || rev.chars().any(char::is_control) {
        return Err(format!("Invalid grammar revision for {name}"));
    }
    let subpath = normalize_subpath(meta.path.as_deref())?;
    let mut hasher = Sha256::new();
    hasher.update(name.as_bytes());
    hasher.update(b"\0");
    hasher.update(repo.as_bytes());
    hasher.update(b"\0");
    hasher.update(rev.as_bytes());
    hasher.update(b"\0");
    hasher.update(subpath.as_bytes());
    let digest = hasher.finalize();
    let hex: String = digest[..8].iter().map(|b| format!("{b:02x}")).collect();
    Ok(format!("{name}-{hex}"))
}

fn read_verified_wasm(path: &Path) -> Result<Option<Arc<[u8]>>, String> {
    let meta = match fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(err) => return Err(format!("{}: {err}", path.display())),
    };
    if meta.file_type().is_symlink() || !meta.is_file() {
        return Err(format!(
            "{}: cached grammar must be a regular file",
            path.display()
        ));
    }
    if meta.len() > MAX_GRAMMAR_BYTES as u64 {
        return Err(format!(
            "{}: cached grammar exceeds 12 MiB limit",
            path.display()
        ));
    }
    let bytes = fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    verify_wasm_bytes(&bytes, path)?;
    Ok(Some(Arc::from(bytes)))
}

fn verify_wasm_bytes(bytes: &[u8], origin: &Path) -> Result<(), String> {
    if bytes.len() > MAX_GRAMMAR_BYTES || !bytes.starts_with(CORE_WASM_HEADER) {
        return Err(format!(
            "{}: invalid or oversized Tree-sitter Wasm grammar",
            origin.display()
        ));
    }
    Ok(())
}

/// Look up a precompiled `.wasm` grammar in `root` for `[grammars.<name>]`.
pub(crate) fn lookup_cached(
    root: &Path,
    name: &str,
    meta: &ZedGrammarManifest,
) -> Result<Option<Arc<[u8]>>, String> {
    let key = cache_key(name, meta)?;
    let primary = root.join(name).join(format!("{key}.wasm"));
    if let Some(bytes) = read_verified_wasm(&primary)? {
        return Ok(Some(bytes));
    }
    let rev = meta.rev.trim();
    if meta.path.as_deref().unwrap_or("").trim().is_empty()
        && !rev.is_empty()
        && !matches!(rev, "." | "..")
        && rev
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
    {
        let fallback = root.join(name).join(format!("{rev}.wasm"));
        return read_verified_wasm(&fallback);
    }
    Ok(None)
}

/// Look up cached `.wasm` bytes using the process default grammar cache directory.
pub(crate) fn lookup_default_cached(
    name: &str,
    meta: &ZedGrammarManifest,
) -> Result<Option<Arc<[u8]>>, String> {
    let Some(root) = cache_root() else {
        return Ok(None);
    };
    lookup_cached(&root, name, meta)
}

/// Stage any missing `grammars/<name>.wasm` declared under `[grammars.<name>]`
/// from `cache_root` or a local checkout (`grammars/<name>` / local `repository` path).
pub(crate) fn stage_zed_grammars(
    directory: &Path,
    zed: &open_deveco_core::plugin::ZedExtensionManifest,
    cache_dir: &Path,
) -> Result<Vec<PathBuf>, String> {
    let mut staged = Vec::new();
    for (name, meta) in &zed.grammars {
        valid_grammar_name(name)?;
        let out_dir = directory.join("grammars");
        let output = out_dir.join(format!("{name}.wasm"));
        if output.is_file() {
            continue;
        }
        let bundled_src = out_dir.join(name);
        let repo_path = Path::new(meta.repository.trim());
        let local_source = if bundled_src.is_dir() {
            Some(bundled_src.as_path())
        } else if repo_path.is_dir() {
            Some(repo_path)
        } else {
            None
        };
        if let Some(bytes) = resolve_or_compile_local(cache_dir, name, meta, local_source)? {
            fs::create_dir_all(&out_dir).map_err(|e| format!("{}: {e}", out_dir.display()))?;
            let mut temp = tempfile::NamedTempFile::new_in(&out_dir)
                .map_err(|e| format!("{}: {e}", out_dir.display()))?;
            std::io::Write::write_all(&mut temp, &bytes)
                .map_err(|e| format!("{}: {e}", output.display()))?;
            temp.persist(&output)
                .map_err(|e| format!("{}: {}", output.display(), e.error))?;
            staged.push(output);
        }
    }
    Ok(staged)
}

/// Store verified `.wasm` bytes atomically into the local grammar cache.
pub(crate) fn store_cached(
    root: &Path,
    name: &str,
    meta: &ZedGrammarManifest,
    bytes: &[u8],
) -> Result<PathBuf, String> {
    let key = cache_key(name, meta)?;
    let dir = root.join(name);
    fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let target = dir.join(format!("{key}.wasm"));
    verify_wasm_bytes(bytes, &target)?;
    let mut temp =
        tempfile::NamedTempFile::new_in(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    std::io::Write::write_all(&mut temp, bytes)
        .map_err(|e| format!("{}: {e}", target.display(), e = e))?;
    temp.persist(&target)
        .map_err(|e| format!("{}: {}", target.display(), e.error))?;
    Ok(target)
}

/// Resolve and optionally compile a Zed `[grammars.<name>]` entry from a local
/// directory checkout (or cached Wasm) into `cache_root`.
pub(crate) fn resolve_or_compile_local(
    root: &Path,
    name: &str,
    meta: &ZedGrammarManifest,
    local_source: Option<&Path>,
) -> Result<Option<Arc<[u8]>>, String> {
    if let Some(hit) = lookup_cached(root, name, meta)? {
        return Ok(Some(hit));
    }
    let Some(src_root) = local_source else {
        return Ok(None);
    };
    let subpath = normalize_subpath(meta.path.as_deref())?;
    let work_dir = if subpath.is_empty() {
        src_root.to_path_buf()
    } else {
        src_root.join(&subpath)
    };
    if !work_dir.is_dir() {
        return Err(format!(
            "Grammar source path not found for {name}: {}",
            work_dir.display()
        ));
    }
    let temp = tempfile::tempdir().map_err(|e| e.to_string())?;
    let out_wasm = temp.path().join(format!("{name}.wasm"));
    if !work_dir.join("src/parser.c").is_file() && work_dir.join("grammar.js").is_file() {
        let status = Command::new("tree-sitter")
            .current_dir(&work_dir)
            .args(["generate", "--abi", "14", "--no-bindings"])
            .status()
            .map_err(|e| format!("tree-sitter generate ({name}): {e}"))?;
        if !status.success() {
            return Err(format!("tree-sitter generate failed for {name}: {status}"));
        }
    }
    let status = Command::new("tree-sitter")
        .current_dir(&work_dir)
        .args(["build", "--wasm", "-o"])
        .arg(&out_wasm)
        .status()
        .map_err(|e| format!("tree-sitter build --wasm ({name}): {e}"))?;
    if !status.success() {
        return Err(format!(
            "tree-sitter build --wasm failed for {name}: {status}"
        ));
    }
    let bytes = fs::read(&out_wasm).map_err(|e| format!("{}: {e}", out_wasm.display()))?;
    store_cached(root, name, meta, &bytes)?;
    Ok(Some(Arc::from(bytes)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cache_stores_reads_and_validates_zed_grammar_wasm() {
        let dir = tempfile::tempdir().unwrap();
        let meta = ZedGrammarManifest {
            repository: "https://github.com/tree-sitter/tree-sitter-toml".into(),
            rev: "abc123def".into(),
            path: Some("grammars/toml".into()),
        };
        assert!(lookup_cached(dir.path(), "toml", &meta).unwrap().is_none());

        let wasm = b"\0asm\x01\0\0\0toml-cached";
        let stored = store_cached(dir.path(), "toml", &meta, wasm).unwrap();
        assert!(stored.is_file());
        let hit = lookup_cached(dir.path(), "toml", &meta).unwrap().unwrap();
        assert_eq!(hit.as_ref(), wasm);

        let rev_fallback = ZedGrammarManifest {
            repository: "https://example.com/demo".into(),
            rev: "v1.2.3".into(),
            path: None,
        };
        let fallback_dir = dir.path().join("demo");
        fs::create_dir_all(&fallback_dir).unwrap();
        let demo_wasm = b"\0asm\x01\0\0\0demo-fallback";
        fs::write(fallback_dir.join("v1.2.3.wasm"), demo_wasm).unwrap();
        assert_eq!(
            lookup_cached(dir.path(), "demo", &rev_fallback)
                .unwrap()
                .unwrap()
                .as_ref(),
            demo_wasm
        );

        let bad_subpath = ZedGrammarManifest {
            repository: "https://example.com/bad".into(),
            rev: "main".into(),
            path: Some("../escape".into()),
        };
        assert!(lookup_cached(dir.path(), "bad", &bad_subpath).is_err());
        assert!(store_cached(dir.path(), "toml", &meta, b"not-wasm").is_err());
    }
}
