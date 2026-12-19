//! Ghostty detects the span. Only indexed local files can be opened.
use std::path::{Component, Path, PathBuf};

fn location(target: &str) -> Option<(&str, u32, u32)> {
    let target = target.trim_end_matches(':');
    if target.contains("://") || target.chars().any(char::is_control) {
        return None;
    }
    let (prefix, last) = target.rsplit_once(':')?;
    let last = last.parse::<u32>().ok().filter(|v| *v > 0)?;
    let (path, line, column) = if let Some((path, line)) = prefix.rsplit_once(':')
        && let Ok(line) = line.parse::<u32>()
    {
        (path, line, last)
    } else {
        (prefix, last, 1)
    };
    (!path.is_empty() && line > 0).then_some((path, line, column))
}

fn resolve(cwd: &Path, name: &str) -> Option<PathBuf> {
    let mut path = PathBuf::new();
    for part in cwd.join(name).components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir if !path.pop() => return None,
            Component::ParentDir => {}
            _ => path.push(part.as_os_str()),
        }
    }
    Some(path)
}
pub(super) fn open(target: &str, cwd: &Path, pwd: &str) {
    use crate::store;
    let Some((name, line, column)) = location(target) else {
        return;
    };
    let root = store::current_project_root();
    for base in [Path::new(pwd), cwd, &root] {
        if base.is_absolute()
            && let Some(path) = resolve(base, name)
            && store::search_file_index(&path).is_some()
        {
            store::open_diagnostic_location(path, line, column);
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn compiler_links_keep_drive_colons_and_reject_remote_urls() {
        assert_eq!(
            location("src/Index.ets:42:7:"),
            Some(("src/Index.ets", 42, 7))
        );
        assert_eq!(
            location(r"C:\code\lib.rs:15"),
            Some((r"C:\code\lib.rs", 15, 1))
        );
        assert_eq!(location("https://example.org:88"), None);
        assert_eq!(location("file:///private/test:1:2"), None);
        assert_eq!(location("lib.rs:0:1"), None);
        assert_eq!(
            resolve(Path::new("proj/src"), ".././file.rs"),
            Some(PathBuf::from("proj/file.rs"))
        );
    }
}
