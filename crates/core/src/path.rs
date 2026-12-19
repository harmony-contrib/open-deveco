//! Shared paths for workspace identity, protocol transport and display.
mod app;
mod uri;
pub use app::AppPaths;
pub use uri::{file_uri_to_path, path_to_file_uri};

use std::{
    env,
    ffi::OsString,
    fs, io,
    path::{Component, Path, PathBuf},
};

fn drive(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':'
}

// Only filesystem drive and UNC paths lose the verbatim prefix. Device
// namespaces and ordinary Unix paths (including backslashes) are distinct.
fn windows_path(raw: &str) -> Option<String> {
    if !raw.starts_with(r"\\") && !(drive(raw) && raw[2..].starts_with(['/', '\\'])) {
        return None;
    }
    let replaced = raw.replace('\\', "/");
    let mut s = if let Some(unc) = replaced.strip_prefix("//?/UNC/") {
        format!("//{unc}")
    } else if let Some(dos) = replaced.strip_prefix("//?/").filter(|s| drive(s)) {
        dos.to_owned()
    } else {
        replaced
    };
    if drive(&s) {
        s[..1].make_ascii_uppercase();
    }
    Some(s)
}

fn clean(path: &Path) -> PathBuf {
    if let Some(dos) = path.to_str().and_then(windows_path) {
        return dos.replace('/', "\\").into();
    }
    path.to_owned()
}

/// Resolve symlinks for identity. Never use this to choose a process argv[0].
pub fn canonicalize_clean(path: &Path) -> io::Result<PathBuf> {
    fs::canonicalize(path).map(|p| clean(&p))
}

/// Resolve the longest existing ancestor so that new and deleted paths
/// still address the same project when a parent is a symlink.
pub fn normalize_workspace_path(path: &Path) -> PathBuf {
    if !cfg!(windows) && path.to_str().and_then(windows_path).is_some() {
        return clean(path);
    }
    let absolute = std::path::absolute(path).unwrap_or_else(|_| path.to_owned());
    for base in absolute.ancestors() {
        if let Ok(mut real) = canonicalize_clean(base) {
            for part in absolute.strip_prefix(base).expect("ancestor").components() {
                match part {
                    Component::ParentDir => {
                        real.pop();
                    }
                    Component::Normal(s) => real.push(s),
                    _ => {}
                }
            }
            return real;
        }
    }
    clean(&absolute)
}

/// Validate a portable workspace-relative name before joining. This is a
/// lexical check. Callers writing through symlinks still check containment.
pub fn from_posix_rel_path(root: &Path, rel: &str) -> Option<PathBuf> {
    if rel.starts_with(['/', '\\']) || rel.contains('\0') {
        return None;
    }
    let mut out = root.to_owned();
    for part in rel.split(['/', '\\']) {
        match part {
            "" | "." => continue,
            ".." => return None,
            _ if drive(part) => return None,
            _ => out.push(part),
        }
    }
    Some(out)
}

pub fn to_posix_rel_path(root: &Path, path: &Path) -> Option<String> {
    if let Some(root) = root.to_str().and_then(windows_path) {
        let file = windows_path(path.to_str()?)?;
        let base = root.trim_end_matches('/');
        let suffix = file.strip_prefix(base)?;
        let relative = if suffix.is_empty() {
            ""
        } else {
            suffix.strip_prefix('/')?
        };
        return to_posix_rel_path(Path::new(""), Path::new(relative));
    }
    let sub = path.strip_prefix(root).ok()?;
    let safe = from_posix_rel_path(Path::new(""), sub.to_str()?)?;
    Some(safe.to_str()?.replace('\\', "/"))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PathKind {
    Folder,
    File,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PathValidation {
    Empty,
    Ready,
    PathCommand,
    Missing,
}

impl PathKind {
    pub fn validate(self, raw: &str) -> PathValidation {
        let path = expand_user_input_path(raw);
        if path.as_os_str().is_empty() {
            return PathValidation::Empty;
        }
        match self {
            Self::Folder if path.is_dir() => PathValidation::Ready,
            Self::File if !raw.contains(['/', '\\']) => {
                if resolve_executable(&path, &[]).is_some() {
                    PathValidation::PathCommand
                } else {
                    PathValidation::Missing
                }
            }
            Self::File if path.is_file() => PathValidation::Ready,
            _ => PathValidation::Missing,
        }
    }
}

/// Keep typed command names intact until the toolchain resolver can search PATH.
pub fn expand_user_input_path(value: &str) -> PathBuf {
    let mut s = value.trim();
    for quote in ['"', '\''] {
        if let Some(inner) = s.strip_prefix(quote).and_then(|v| v.strip_suffix(quote)) {
            s = inner;
            break;
        }
    }
    if (s == "~" || s.starts_with("~/") || (cfg!(windows) && s.starts_with(r"~\")))
        && let Some(mut home) = dirs::home_dir()
    {
        let tail = s[1..].trim_start_matches(std::path::is_separator);
        if !tail.is_empty() {
            home.push(tail);
        }
        return home;
    }
    s.into()
}

/// Preserve the executable basename. Dispatchers such as Volta select
/// their command by that name, even when several links share a target.
pub fn resolve_executable(path: &Path, extra: &[PathBuf]) -> Option<PathBuf> {
    let mut names = vec![path.as_os_str().to_owned()];
    if cfg!(windows) && path.extension().is_none() {
        for ext in [".exe", ".cmd", ".bat"] {
            let mut name = OsString::from(path);
            name.push(ext);
            names.push(name);
        }
    }
    let find = |base: &Path| {
        names
            .iter()
            .map(|name| base.join(name))
            .find(|p| p.is_file())
            .and_then(|p| std::path::absolute(p).ok())
    };
    if path.components().count() != 1 || path.has_root() {
        return find(Path::new(""));
    }
    extra.iter().find_map(|dir| find(dir)).or_else(|| {
        env::split_paths(&env::var_os("PATH")?)
            .filter(|p| p.is_absolute())
            .find_map(|dir| find(&dir))
    })
}

pub fn display_path(path: &Path) -> String {
    static HOME: std::sync::LazyLock<Option<PathBuf>> = std::sync::LazyLock::new(dirs::home_dir);
    format_path_for_display(path, HOME.as_deref())
}

pub fn format_path_for_display(path: &Path, home_dir: Option<&Path>) -> String {
    if let Some(home) = home_dir.filter(|p| !p.as_os_str().is_empty())
        && let Ok(rel) = path.strip_prefix(home)
    {
        return if rel.as_os_str().is_empty() {
            "~".into()
        } else {
            Path::new("~").join(rel).display().to_string()
        };
    }
    clean(path).display().to_string()
}

/// Keep both ends visible without splitting a UTF-8 character.
pub fn elide_middle(text: &str, limit: usize) -> String {
    let len = text.chars().count();
    if len <= limit {
        return text.into();
    }
    if limit == 0 {
        return String::new();
    }
    let left = (limit - 1) / 3;
    let right = limit - 1 - left;
    text.chars()
        .take(left)
        .chain(['…'])
        .chain(text.chars().skip(len - right))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn workspace_identity_and_relative_paths() {
        assert_eq!(
            normalize_workspace_path(Path::new(r"\\?\c:\src\demo")),
            PathBuf::from(r"C:\src\demo")
        );
        assert_eq!(
            to_posix_rel_path(Path::new(r"c:\SDK"), Path::new(r"\\?\C:\SDK\src\main.ets"))
                .as_deref(),
            Some("src/main.ets")
        );
        let base = env::temp_dir();
        let file = base.join("目录").join("one two.ets");
        assert_eq!(
            to_posix_rel_path(&base, &file).as_deref(),
            Some("目录/one two.ets")
        );
        assert_eq!(from_posix_rel_path(&base, r"目录\one two.ets"), Some(file));
        for bad in [
            "..",
            "../x",
            "a/../b",
            r"c:\temp",
            "/etc",
            r"\\share\foo",
            "dir/C:/file",
        ] {
            assert!(from_posix_rel_path(&base, bad).is_none(), "{bad}");
        }
    }

    #[test]
    fn quoted_tilde_and_home_display_are_component_aware() {
        let home = Path::new("/example/user");
        assert_eq!(format_path_for_display(home, Some(home)), "~");
        let other = Path::new("/example/user-two");
        assert_eq!(
            format_path_for_display(other, Some(home)),
            other.display().to_string()
        );
        if let Some(real) = dirs::home_dir() {
            assert_eq!(expand_user_input_path("  \"~/SDK 1\" "), real.join("SDK 1"));
        }
        assert_eq!(
            elide_middle("D:/工作空间/多个模块/Index.ets", 14),
            "D:/工…Index.ets"
        );
    }
}
