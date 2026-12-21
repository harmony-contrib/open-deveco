//! Workspace-relative file operations. Validate the whole selection before
//! changing it, then publish entries with a no-replace rename.
use super::changes::{invalid, io};
use open_deveco_core::{CoreResult, path::from_posix_rel_path};
use std::{
    collections::HashSet,
    fs,
    io::ErrorKind,
    path::{Path, PathBuf},
};
use tempfile::{Builder, TempPath};

pub(super) fn directory(path: &Path) -> CoreResult<PathBuf> {
    let root = path.canonicalize().map_err(io)?;
    if !root.is_dir() {
        return Err(invalid(format!("Expected a directory: {}", path.display())));
    }
    Ok(root)
}

pub(super) fn relative(path: &Path) -> CoreResult<String> {
    let raw = path
        .to_str()
        .ok_or_else(|| invalid("Non-UTF-8 tree path"))?;
    let relative = from_posix_rel_path(Path::new(""), raw)
        .ok_or_else(|| invalid(format!("Invalid project-relative path: {raw}")))?;
    if cfg!(unix) && raw.contains('\\') {
        return Err(invalid("Backslash in project entry"));
    }
    Ok(relative.to_string_lossy().replace('\\', "/"))
}

// Do not follow a link even if its immediate target is inside this project.
// In particular a broken link is an existing destination, not a free name.
pub(super) fn resolve(root: &Path, path: &Path) -> CoreResult<PathBuf> {
    let rel = relative(path)?;
    if rel.is_empty() {
        return Err(invalid("Cannot modify the project root"));
    }
    let mut full = root.to_path_buf();
    for part in rel.split('/') {
        if part.eq_ignore_ascii_case(".git") || part.eq_ignore_ascii_case("oh_modules") {
            return Err(invalid(format!("Read-only project path: {rel}")));
        }
        full.push(part);
        match full.symlink_metadata() {
            Ok(meta) if !meta.is_file() && !meta.is_dir() => {
                return Err(invalid(format!("Unsupported project entry: {rel}")));
            }
            Ok(_) if !full.canonicalize().map_err(io)?.starts_with(root) => {
                return Err(invalid(format!("Path outside project: {rel}")));
            }
            Ok(_) => {}
            Err(e) if e.kind() == ErrorKind::NotFound => {}
            Err(e) => return Err(io(e)),
        }
    }
    Ok(full)
}

fn absent(path: &Path) -> CoreResult<()> {
    match path.symlink_metadata() {
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(()),
        Err(e) => Err(io(e)),
        Ok(_) => Err(invalid(format!(
            "Target already exists: {}",
            path.display()
        ))),
    }
}

/// This adapter also handles renaming an existing directory. Cross-directory
/// moves use transfer() with the caller's explicit workspace root.
pub fn rename_project_file(old: &Path, new: &Path) -> CoreResult<()> {
    if old == new {
        return Ok(());
    }
    let parent = old
        .parent()
        .filter(|p| Some(*p) == new.parent())
        .ok_or_else(|| invalid("Rename requires a common parent"))?;
    let from = old
        .file_name()
        .ok_or_else(|| invalid("Invalid source name"))?;
    let to = new
        .file_name()
        .ok_or_else(|| invalid("Invalid destination name"))?;
    transfer(parent, &[(from.into(), to.into())], false)
}

pub fn create_project_entry(workspace_root: &Path, path: &Path, is_dir: bool) -> CoreResult<()> {
    let root = directory(workspace_root)?;
    let full = resolve(&root, path)?;
    absent(&full)?;
    let parent = full
        .parent()
        .ok_or_else(|| invalid("Expected a parent directory"))?;
    fs::create_dir_all(parent).map_err(io)?;
    let full = resolve(&root, path)?;
    if is_dir {
        fs::create_dir(full).map_err(io)
    } else {
        fs::File::create_new(full).map(|_| ()).map_err(io)
    }
}

pub(crate) fn template_targets(
    root: &Path,
    files: &[PathBuf],
) -> CoreResult<(PathBuf, Vec<PathBuf>)> {
    let root = directory(root)?;
    if files.is_empty() || files.len() > 32 {
        return Err(invalid("Expected between one and 32 template files"));
    }
    let parent = resolve(&root, &files[0])?
        .parent()
        .ok_or_else(|| invalid("Expected a parent directory"))?
        .to_owned();
    let mut names = HashSet::new();
    let mut targets = Vec::new();
    if !parent.is_dir() {
        return Err(invalid("Expected an existing parent directory"));
    }
    for relative in files {
        let target = resolve(&root, relative)?;
        let name = target
            .file_name()
            .and_then(|v| v.to_str())
            .ok_or_else(|| invalid("Invalid output name"))?;
        if target.parent() != Some(&parent)
            || !names.insert(name.to_lowercase())
            || name.contains(':')
            || name.chars().any(char::is_control)
        {
            return Err(invalid("Invalid or duplicate template sibling"));
        }
        absent(&target)?;
        targets.push(target);
    }
    Ok((parent, targets))
}

pub(crate) fn create_template_files(root: &Path, files: &[(PathBuf, String)]) -> CoreResult<()> {
    if files.len() > 32
        || files
            .iter()
            .any(|(_, text)| text.contains('\0') || text.len() > 1024 * 1024)
    {
        return Err(invalid("Invalid template content"));
    }
    let names = files
        .iter()
        .map(|(path, _)| path.clone())
        .collect::<Vec<_>>();
    let (parent, targets) = template_targets(root, &names)?;
    let staging = Builder::new()
        .prefix(".ode-template-")
        .tempdir_in(parent)
        .map_err(io)?;
    let mut staged = Vec::new();
    for (i, (target, (_, text))) in targets.into_iter().zip(files).enumerate() {
        let path = staging.path().join(i.to_string());
        fs::write(&path, text).map_err(io)?;
        staged.push((path, target));
    }
    publish(&staged)
}

#[cfg(test)]
fn delete_project_entry(root: &Path, path: &Path) -> CoreResult<()> {
    delete(root, &[path.to_owned()])
}

fn sources<'a>(root: &Path, paths: impl Iterator<Item = &'a PathBuf>) -> CoreResult<Vec<PathBuf>> {
    let mut names = HashSet::new();
    let mut out = Vec::new();
    for path in paths {
        let src = resolve(root, path)?;
        let real = src.canonicalize().map_err(io)?;
        if !names.insert(real) {
            return Err(invalid(format!("Duplicate source: {}", path.display())));
        }
        out.push(src);
    }
    for path in &names {
        if path.ancestors().skip(1).any(|p| names.contains(p)) {
            return Err(invalid(format!(
                "Overlapping selection: {}",
                path.display()
            )));
        }
    }
    Ok(out)
}

/// While copying a directory, inspect every entry, including hidden files.
/// Do not follow links or open special devices as binary data.
fn copy_entry(source: &Path, destination: &Path) -> CoreResult<()> {
    let mut pending = vec![(source.to_path_buf(), destination.to_path_buf())];
    while let Some((from, to)) = pending.pop() {
        let kind = from.symlink_metadata().map_err(io)?.file_type();
        if kind.is_dir() {
            fs::create_dir(&to).map_err(io)?;
            for item in fs::read_dir(&from).map_err(io)? {
                let item = item.map_err(io)?;
                pending.push((item.path(), to.join(item.file_name())));
            }
        } else if kind.is_file() {
            fs::copy(&from, &to).map_err(io)?;
        } else {
            return Err(invalid(format!(
                "Unsupported entry in copy: {}",
                from.display()
            )));
        }
    }
    Ok(())
}

pub(super) fn relocate(from: &Path, to: &Path) -> CoreResult<()> {
    // TempPath uses the platform's no-replace primitive. These paths can
    // contain user data, so a failed operation must never delete its source.
    let mut source = TempPath::try_from_path(from).map_err(io)?;
    source.disable_cleanup(true);
    source.persist_noclobber(to).map_err(|error| {
        io(format!(
            "{} -> {}: {}",
            from.display(),
            to.display(),
            error.error
        ))
    })
}

fn publish(paths: &[(PathBuf, PathBuf)]) -> CoreResult<()> {
    for (position, (from, to)) in paths.iter().enumerate() {
        if let Err(error) = relocate(from, to) {
            let mut failures = Vec::new();
            for (previous, current) in paths[..position].iter().rev() {
                if let Err(e) = relocate(current, previous) {
                    failures.push(e.to_string());
                }
            }
            return if failures.is_empty() {
                Err(error)
            } else {
                Err(io(format!(
                    "{error}. Could not restore: {}",
                    failures.join(", ")
                )))
            };
        }
    }
    Ok(())
}

pub(crate) fn transfer(
    workspace: &Path,
    entries: &[(PathBuf, PathBuf)],
    copy: bool,
) -> CoreResult<()> {
    let root = directory(workspace)?;
    let sources = sources(&root, entries.iter().map(|(from, _)| from))?;
    let selected = sources
        .iter()
        .map(|path| path.canonicalize().map_err(io))
        .collect::<CoreResult<HashSet<_>>>()?;
    let mut targets = HashSet::new();
    let mut paths = Vec::new();
    for (source, (_, to)) in sources.into_iter().zip(entries) {
        let destination = resolve(&root, to)?;
        absent(&destination)?;
        let parent = directory(
            destination
                .parent()
                .ok_or_else(|| invalid("Missing destination directory"))?,
        )?;
        if parent.ancestors().any(|p| selected.contains(p)) {
            return Err(invalid(format!(
                "Target inside selected source: {}",
                to.display()
            )));
        }
        if !targets.insert(destination.clone()) {
            return Err(invalid(format!("Duplicate destination: {}", to.display())));
        }
        paths.push((source, destination));
    }
    if !copy || paths.is_empty() {
        return publish(&paths);
    }
    // All copies must finish before any final path becomes visible.
    let staging = Builder::new()
        .prefix(".ode-copy-")
        .tempdir_in(&root)
        .map_err(io)?;
    for (i, (from, _)) in paths.iter_mut().enumerate() {
        let temporary = staging.path().join(i.to_string());
        copy_entry(from, &temporary)?;
        *from = temporary;
    }
    publish(&paths)
}

#[cfg(test)]
fn delete(workspace: &Path, entries: &[PathBuf]) -> CoreResult<()> {
    delete_with_history(workspace, entries, |_, _| Ok(()))
}

pub(crate) fn delete_with_history(
    workspace: &Path,
    entries: &[PathBuf],
    backup: impl FnOnce(&Path, &[(PathBuf, PathBuf)]) -> CoreResult<()>,
) -> CoreResult<()> {
    if entries.is_empty() {
        return Ok(());
    }
    let root = directory(workspace)?;
    let selected = sources(&root, entries.iter())?;
    // Keep ownership of the staging directory on failure. An automatic
    // TempDir destructor must never erase a source that failed to roll back.
    let staging = Builder::new()
        .prefix(".ode-delete-")
        .tempdir_in(&root)
        .map_err(io)?
        .keep();
    let pairs = selected
        .into_iter()
        .enumerate()
        .map(|(i, path)| (path, staging.join(i.to_string())))
        .collect::<Vec<_>>();
    if let Err(error) = publish(&pairs) {
        if let Err(e) = fs::remove_dir(&staging) {
            return Err(io(format!(
                "{error}. Recovery directory {}: {e}",
                staging.display()
            )));
        }
        return Err(error);
    }
    // Snapshot the exact entries that will be removed. If persistence
    // fails, put them back without clobbering newly created paths.
    if let Err(error) = backup(&root, &pairs) {
        let undo = pairs
            .into_iter()
            .map(|(original, staged)| (staged, original))
            .collect::<Vec<_>>();
        if let Err(rollback) = publish(&undo) {
            return Err(io(format!(
                "{error}. Rollback failed: {rollback}. Recovery directory: {}",
                staging.display()
            )));
        }
        fs::remove_dir(&staging).map_err(|e| io(format!("{error}. {}: {e}", staging.display())))?;
        return Err(error);
    }
    fs::remove_dir_all(&staging).map_err(|e| {
        io(format!(
            "Could not remove staged entries in {}: {e}",
            staging.display()
        ))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pair(from: &str, to: &str) -> (PathBuf, PathBuf) {
        (from.into(), to.into())
    }

    #[test]
    fn copy_move_rename_and_delete_include_binary_files_and_hidden_contents() {
        let workspace = tempfile::tempdir().unwrap();
        let root = workspace.path();
        create_project_entry(root, Path::new("src/nested"), true).unwrap();
        fs::write(root.join("src/nested/.config"), "keep").unwrap();
        fs::write(root.join("media.png"), [0xff, 0, 1]).unwrap();
        fs::create_dir(root.join("res")).unwrap();
        transfer(
            root,
            &[pair("src", "res/src"), pair("media.png", "res/media.png")],
            true,
        )
        .unwrap();
        assert_eq!(fs::read(root.join("res/media.png")).unwrap(), [0xff, 0, 1]);
        fs::write(root.join("media.png"), [0]).unwrap();
        assert_eq!(fs::read(root.join("res/media.png")).unwrap(), [0xff, 0, 1]);
        assert_eq!(
            fs::read(root.join("res/src/nested/.config")).unwrap(),
            b"keep"
        );
        rename_project_file(&root.join("src"), &root.join("module")).unwrap();
        transfer(
            root,
            &[
                pair("module", "res/module"),
                pair("media.png", "res/new.png"),
            ],
            false,
        )
        .unwrap();
        assert!(!root.join("module").exists());
        assert!(!root.join("media.png").exists());
        assert!(root.join("res/module/nested/.config").is_file());
        delete(root, &["res/module".into(), "res/new.png".into()]).unwrap();
        assert!(!root.join("res/module").exists());
        assert!(!root.join("res/new.png").exists());
        assert!(root.join("res/src/nested/.config").is_file());
    }

    #[test]
    fn preflight_rejects_overlapping_escaping_and_conflicting_batches_without_changes() {
        let workspace = tempfile::tempdir().unwrap();
        let root = workspace.path();
        fs::create_dir_all(root.join("src/sub")).unwrap();
        fs::write(root.join("src/sub/a.cpp"), "a").unwrap();
        fs::write(root.join("b.rs"), "b").unwrap();
        fs::write(root.join("existing"), "keep").unwrap();
        let outside = tempfile::tempdir().unwrap();
        for copy in [true, false] {
            for second in [
                pair("src", "existing"),
                pair("src", "new"),
                pair("src", "src/sub/dest"),
                pair("src", "missing/dir"),
                pair("src", "../escape"),
                pair("../escape", "out"),
                pair("src", ".git/out"),
                pair("src", "oh_modules/out"),
                pair(".", "out"),
                pair("b.rs", "out"),
                ("src".into(), outside.path().join("out")),
            ] {
                assert!(transfer(root, &[pair("b.rs", "new"), second], copy).is_err());
                assert!(!root.join("new").exists());
            }
            assert!(transfer(root, &[pair("src", "dest"), pair("src/sub", "out")], copy).is_err());
        }
        assert!(delete(root, &["src".into(), "missing".into()]).is_err());
        assert!(delete_project_entry(root, Path::new("")).is_err());
        assert!(create_project_entry(root, Path::new("b.rs"), false).is_err());
        assert_eq!(fs::read(root.join("src/sub/a.cpp")).unwrap(), b"a");
        assert_eq!(fs::read(root.join("b.rs")).unwrap(), b"b");
        assert_eq!(fs::read(root.join("existing")).unwrap(), b"keep");
        assert!(!outside.path().join("out").exists());
    }

    #[test]
    fn collision_at_publish_time_restores_previous_moves_and_preserves_both_files() {
        let workspace = tempfile::tempdir().unwrap();
        let root = workspace.path();
        fs::create_dir(root.join("folder")).unwrap();
        fs::write(root.join("folder/file"), "first").unwrap();
        fs::write(root.join("file"), "second").unwrap();
        fs::write(root.join("occupied"), "original").unwrap();
        let moves = [
            (root.join("folder"), root.join("moved")),
            (root.join("file"), root.join("occupied")),
        ];
        assert!(publish(&moves).is_err());
        assert!(!root.join("moved").exists());
        assert_eq!(fs::read(root.join("folder/file")).unwrap(), b"first");
        assert_eq!(fs::read(root.join("file")).unwrap(), b"second");
        assert_eq!(fs::read(root.join("occupied")).unwrap(), b"original");
    }

    #[cfg(unix)]
    #[test]
    fn links_cannot_redirect_file_operations_or_leak_data_during_staging() {
        use std::os::unix::fs::symlink;
        let workspace = tempfile::tempdir().unwrap();
        let root = workspace.path();
        let external = tempfile::tempdir().unwrap();
        fs::write(external.path().join("secret"), "keep").unwrap();
        fs::write(root.join("ok"), "ok").unwrap();
        fs::create_dir(root.join("src")).unwrap();
        symlink(external.path(), root.join("src/escape")).unwrap();
        symlink("missing", root.join("broken")).unwrap();
        assert!(create_project_entry(root, Path::new("src/escape/new"), false).is_err());
        assert!(delete_project_entry(root, Path::new("src/escape/secret")).is_err());
        assert!(transfer(root, &[pair("ok", "src/escape/out")], false).is_err());
        assert!(transfer(root, &[pair("src/escape", "out")], false).is_err());
        assert!(transfer(root, &[pair("ok", "broken")], false).is_err());
        assert!(transfer(root, &[pair("ok", "first"), pair("src", "next")], true).is_err());
        assert!(root.join("ok").exists());
        assert!(!root.join("first").exists());
        assert!(!root.join("next").exists());
        assert!(!external.path().join("new").exists());
        assert_eq!(fs::read(external.path().join("secret")).unwrap(), b"keep");
    }
}

#[cfg(test)]
mod template_tests {
    use super::*;

    #[test]
    fn template_siblings_require_a_common_safe_directory_and_never_replace_existing_files() {
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path();
        let mut files = vec![
            (PathBuf::from("A.cpp"), "source".to_string()),
            (PathBuf::from("A.h"), "header".to_string()),
        ];
        fs::write(root.join("A.h"), "mine").unwrap();
        assert!(create_template_files(root, &files).is_err());
        assert!(!root.join("A.cpp").exists());
        assert_eq!(fs::read_to_string(root.join("A.h")).unwrap(), "mine");
        for path in ["../bad", "elsewhere/A.h", "A.cpp", "A.CPP", "A:stream"] {
            files[1].0 = path.into();
            assert!(create_template_files(root, &files).is_err());
            assert!(!root.join("A.cpp").exists());
        }
        files[1].0 = "A.hpp".into();
        create_template_files(root, &files).unwrap();
        assert_eq!(fs::read_to_string(root.join("A.cpp")).unwrap(), "source");
        assert_eq!(fs::read_to_string(root.join("A.hpp")).unwrap(), "header");
    }
    #[cfg(unix)]
    #[test]
    fn template_preflight_and_publication_both_refuse_a_linked_directory() {
        let folder = tempfile::tempdir().unwrap();
        let external = tempfile::tempdir().unwrap();
        let root = folder.path();
        let dir = root.join("src");
        let relative = PathBuf::from("src/Item.ets");
        fs::create_dir(&dir).unwrap();
        assert!(template_targets(root, std::slice::from_ref(&relative)).is_ok());
        fs::remove_dir(&dir).unwrap();
        std::os::unix::fs::symlink(external.path(), &dir).unwrap();
        assert!(template_targets(root, std::slice::from_ref(&relative)).is_err());
        assert!(create_template_files(root, &[(relative, "ignored".into())]).is_err());
        assert!(!external.path().join("Item.ets").exists());
    }
}
