//! Descend using directory capabilities. A path checked on disk is not a
//! capability: every subsequent open must also reject symbolic links.
use crate::api::host::DirEntry;
use cap_fs_ext::{DirExt, FollowSymlinks, MetadataExt, OpenOptionsFollowExt};
use cap_std::fs::{Dir, File, OpenOptions};
use std::{
    io::{self, Read, Write},
    path::Path,
};

const FILE_LIMIT: usize = 256 << 10;

fn io_error(error: io::Error) -> String {
    format!("Workspace operation failed: {}", error.kind())
}

fn valid_name(name: &str) -> bool {
    if name.is_empty()
        || name.len() > 255
        || name.starts_with('.')
        || name.ends_with([' ', '.'])
        || name.contains(['/', '\\', ':', '?', '*', '<', '>', '|', '"', '~'])
        || name.chars().any(char::is_control)
    {
        return false;
    }
    let lower = name.to_ascii_lowercase();
    let stem = lower.split('.').next().unwrap_or_default().trim_end();
    !matches!(stem, "con" | "prn" | "aux" | "nul" | "conin$" | "conout$")
        && !["com", "lpt"].iter().any(|p| {
            stem.strip_prefix(p).is_some_and(|s| {
                s.len() == 1 && s.as_bytes()[0].is_ascii_digit() || matches!(s, "¹" | "²" | "³")
            })
        })
        && !matches!(
            lower.as_str(),
            "node_modules"
                | "oh_modules"
                | "target"
                | "credentials"
                | "id_rsa"
                | "id_ed25519"
                | "local.properties"
                | "key.properties"
        )
        && !matches!(
            lower.rsplit('.').next(),
            Some("pem" | "key" | "p12" | "pfx" | "jks" | "keystore")
        )
}

pub(super) fn validate_path(path: &str) -> Result<(), String> {
    if path.len() > 1024 || path.split('/').count() > 32 || !path.split('/').all(valid_name) {
        return Err("Expected a non-sensitive relative workspace path".into());
    }
    Ok(())
}

pub(super) fn open_workspace(path: &Path) -> Result<Dir, String> {
    // The embedding application supplies the workspace's parent. Refuse to
    // open an entire volume or a symlink in place of the project directory.
    let parent = path.parent().ok_or("Invalid workspace root")?;
    let root = path.file_name().ok_or("Invalid workspace root")?;
    Dir::open_ambient_dir(parent, cap_std::ambient_authority())
        .and_then(|dir| dir.open_dir_nofollow(root))
        .map_err(io_error)
}

fn descend(mut dir: Dir, roots: &[String], path: &str) -> Result<Dir, String> {
    validate_path(path)?;
    if !roots.iter().any(|root| Path::new(path).starts_with(root)) {
        return Err("Directory outside approved workspace scopes".into());
    }
    for part in path.split('/') {
        dir = dir.open_dir_nofollow(part).map_err(io_error)?;
    }
    Ok(dir)
}

pub(super) fn list(dir: Dir, roots: &[String], path: &str) -> Result<Vec<DirEntry>, String> {
    let dir = descend(dir, roots, path)?;
    let mut entries = Vec::new();
    for (n, entry) in dir.entries().map_err(io_error)?.enumerate() {
        if n >= 512 {
            return Err("Directory exceeds 512 entries".into());
        }
        let entry = entry.map_err(io_error)?;
        let Ok(name) = entry.file_name().into_string() else {
            continue;
        };
        let kind = entry.file_type().map_err(io_error)?;
        if valid_name(&name) && (kind.is_dir() || kind.is_file()) && !kind.is_symlink() {
            entries.push(DirEntry {
                name,
                is_dir: kind.is_dir(),
            });
        }
    }
    entries.sort_unstable_by(|a, b| a.name.cmp(&b.name));
    Ok(entries)
}

fn split<'a>(dir: Dir, roots: &[String], path: &'a str) -> Result<(Dir, &'a str), String> {
    validate_path(path)?;
    let (parent, name) = path
        .rsplit_once('/')
        .ok_or("Expected a file under an approved directory")?;
    Ok((descend(dir, roots, parent)?, name))
}

pub(super) fn read(dir: Dir, roots: &[String], path: &str) -> Result<String, String> {
    let (dir, name) = split(dir, roots, path)?;
    if !dir.symlink_metadata(name).map_err(io_error)?.is_file() {
        return Err("Expected a regular workspace file".into());
    }
    let mut options = OpenOptions::new();
    options.read(true).follow(FollowSymlinks::No);
    #[cfg(unix)]
    {
        use cap_std::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NONBLOCK | libc::O_NOCTTY);
    }
    let file = dir.open_with(name, &options).map_err(io_error)?;
    let metadata = file.metadata().map_err(io_error)?;
    if !metadata.is_file() || metadata.nlink() != 1 || metadata.len() > FILE_LIMIT as u64 {
        return Err(
            "Expected a regular workspace file with no additional hard links, up to 256 KiB".into(),
        );
    }
    let mut result = String::new();
    file.take(FILE_LIMIT as u64 + 1)
        .read_to_string(&mut result)
        .map_err(io_error)?;
    if result.len() > FILE_LIMIT {
        return Err("Workspace file exceeds 256 KiB".into());
    }
    Ok(result)
}

pub(super) struct Target<'a> {
    parent: Dir,
    name: &'a str,
}

impl Target<'_> {
    pub(super) fn create(&self) -> Result<File, String> {
        let mut options = OpenOptions::new();
        options
            .write(true)
            .create_new(true)
            .follow(FollowSymlinks::No);
        #[cfg(unix)]
        {
            use cap_std::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        self.parent.open_with(self.name, &options).map_err(io_error)
    }
}

pub(super) fn target<'a>(
    dir: Dir,
    roots: &[String],
    path: &'a str,
    text: &str,
) -> Result<Target<'a>, String> {
    let (parent, name) = split(dir, roots, path)?;
    let lower = name.to_ascii_lowercase();
    let extension = lower.rsplit_once('.').map(|(_, ext)| ext);
    if text.len() > FILE_LIMIT
        || text.contains('\0')
        || !matches!(
            extension,
            Some(
                "txt"
                    | "md"
                    | "ets"
                    | "ts"
                    | "tsx"
                    | "js"
                    | "jsx"
                    | "rs"
                    | "c"
                    | "cpp"
                    | "h"
                    | "hpp"
                    | "cj"
                    | "java"
                    | "kt"
                    | "json"
                    | "json5"
                    | "yaml"
                    | "yml"
                    | "xml"
                    | "css"
                    | "csv"
            )
        )
        || matches!(
            lower.as_str(),
            "package.json"
                | "oh-package.json5"
                | "build-profile.json5"
                | "tsconfig.json"
                | "build.rs"
                | "hvigorfile.ts"
                | "hvigorfile.js"
                | "module.json5"
        )
    {
        return Err("Expected a new source or resource file up to 256 KiB".into());
    }
    Ok(Target { parent, name })
}

pub(super) fn write(mut file: File, text: &str) -> Result<(), String> {
    file.write_all(text.as_bytes()).map_err(io_error)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn paths_are_scoped_and_portable_and_only_source_files_are_creatable() {
        let root = tempfile::tempdir().unwrap();
        fs::create_dir(root.path().join("src")).unwrap();
        let dir = || open_workspace(root.path()).unwrap();
        let roots = ["src".to_owned()];
        for path in [
            "/src/a.ts",
            "C:/src/a.ts",
            "src/..",
            "src/../a.ts",
            "src/.env",
            "src//a.ts",
            "src/./a.ts",
            "src/a.ts:stream",
            "src/CON.ts",
            "src/secret.pem",
            "src/dir\\a.ts",
            "src/./",
            "src/hidden. ",
            "src/\0.ts",
            "src/$/.git/hooks/script",
        ] {
            assert!(validate_path(path).is_err(), "{path}");
        }
        for path in [
            "src-extra/code.ts",
            "src/package.json",
            "src/build.rs",
            "src/test.sh",
            "src/test.exe",
        ] {
            assert!(target(dir(), &roots, path, "").is_err(), "{path}");
        }
        let path = "src/新文件.ets";
        let create = || target(dir(), &roots, path, "hello").unwrap().create();
        write(create().unwrap(), "hello").unwrap();
        assert!(create().is_err());
        assert_eq!(read(dir(), &roots, path).unwrap(), "hello");
        fs::write(root.path().join(path), vec![0; FILE_LIMIT + 1]).unwrap();
        assert!(read(dir(), &roots, path).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn symlinks_and_hard_links_cannot_grant_authority() {
        let root = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        let external = outside.path().join("file.txt");
        fs::write(&external, "outside").unwrap();
        let src = root.path().join("src");
        fs::create_dir(&src).unwrap();
        let dir = || open_workspace(root.path()).unwrap();
        let roots = ["src".to_owned()];
        std::os::unix::fs::symlink(outside.path(), src.join("dir")).unwrap();
        std::os::unix::fs::symlink(&external, src.join("soft")).unwrap();
        fs::hard_link(&external, src.join("hard")).unwrap();
        for path in ["src/dir/file.txt", "src/soft", "src/hard"] {
            assert!(read(dir(), &roots, path).is_err(), "{path}");
        }
        assert!(list(dir(), &roots, "src/dir").is_err());
        assert!(target(dir(), &roots, "src/dir/out.ts", "x").is_err());
        assert!(!outside.path().join("out.ts").exists());
    }
}
