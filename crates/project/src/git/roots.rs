//! Explicit folders, containing worktrees and nested repositories.
use super::*;
use crate::scanner::files::should_skip_entry;
use std::collections::BTreeSet;

// Repository discovery is independent of the exhaustive project file inventory.
const MAX_REPOSITORY_DEPTH: usize = 10;

fn marker(path: &Path) -> bool {
    path.join(".git")
        .symlink_metadata()
        .is_ok_and(|m| m.is_dir() || m.is_file())
}

fn walk(
    dir: &Path,
    level: usize,
    seen: &mut BTreeSet<PathBuf>,
    candidates: &mut BTreeSet<PathBuf>,
) {
    if !seen.insert(dir.to_owned()) {
        return;
    }
    if marker(dir) {
        candidates.insert(dir.to_owned());
    }
    if level >= MAX_REPOSITORY_DEPTH {
        return;
    }
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(e) => {
            log::warn!("Cannot enumerate {}: {e}", dir.display());
            return;
        }
    };
    for entry in entries.flatten() {
        if entry.file_type().is_ok_and(|t| t.is_dir())
            && !should_skip_entry(&entry.file_name().to_string_lossy(), true)
        {
            walk(&entry.path(), level + 1, seen, candidates);
        }
    }
}

pub(crate) fn discover(folders: &[PathBuf]) -> CoreResult<Vec<PathBuf>> {
    let mut seen = BTreeSet::new();
    let mut candidates = BTreeSet::new();
    for folder in folders {
        let root = validate_workspace_dir(folder)?;
        if let Some(parent) = root.ancestors().find(|p| marker(p)) {
            candidates.insert(parent.to_owned());
        }
        walk(&root, 0, &mut seen, &mut candidates);
    }
    let mut result = Vec::new();
    for root in candidates {
        let out = run_git_inner(
            Some(&root),
            ["rev-parse", "--show-toplevel"],
            GIT_CMD_TIMEOUT,
            Some(16384),
        )?;
        if out.success()
            && Path::new(out.stdout.trim_end_matches(['\r', '\n']))
                .canonicalize()
                .as_ref()
                .ok()
                == Some(&root)
        {
            result.push(root);
        } else {
            log::warn!(
                "Unusable Git metadata at {}: {}",
                root.display(),
                out.err_summary()
            );
        }
    }
    Ok(result)
}

pub(crate) fn init(folder: &Path) -> CoreResult<()> {
    let root = validate_workspace_dir(folder)?;
    if root != folder
        || root
            .ancestors()
            .any(|p| p.join(".git").symlink_metadata().is_ok())
    {
        return Err(CoreError::InvalidInput(
            "Folder changed or already belongs to a repository".into(),
        ));
    }
    let out = run_git_inner(
        Some(&root),
        ["init", "--quiet", "-b", "main"],
        GIT_CMD_TIMEOUT,
        Some(16384),
    )?;
    if !out.success() {
        return Err(CoreError::ProcessFailed(out.err_summary()));
    }
    Ok(())
}

#[test]
fn multiple_folders_nested_and_containing_repos_are_distinct() {
    let base = tempfile::tempdir().unwrap();
    let base = base.path().canonicalize().unwrap();
    let a = base.join("one");
    let b = base.join("two");
    let c = a.join("module");
    let sub = c.join("src");
    let build = a.join("node_modules/ignored");
    for dir in [&sub, &b, &build] {
        fs::create_dir_all(dir).unwrap();
    }
    assert!(discover(&[a.clone(), b.clone()]).unwrap().is_empty());
    for dir in [&c, &build, &a, &b] {
        init(dir).unwrap();
    }
    assert!(init(&sub).is_err());
    assert!(init(&a).is_err());
    assert_eq!(
        discover(&[a.clone(), b.clone(), sub.clone()]).unwrap(),
        [a, c.clone(), b]
    );
    assert_eq!(discover(&[sub]).unwrap(), [c]);
}

#[test]
fn initialization_keeps_files_and_discovers_the_linked_worktree_as_a_separate_root() {
    let temp = tempfile::tempdir().unwrap();
    let parent = temp.path().canonicalize().unwrap();
    let main = parent.join("main");
    let linked = parent.join("linked");
    fs::create_dir(&main).unwrap();
    fs::write(main.join("existing.txt"), "keep me").unwrap();
    init(&main).unwrap();
    let git = |args: &[&str]| {
        let output = run_git_inner(
            Some(&main),
            args.iter().copied(),
            GIT_CMD_TIMEOUT,
            Some(16384),
        )
        .unwrap();
        assert!(output.success(), "{}", output.err_summary());
        output.stdout
    };
    assert_eq!(git(&["symbolic-ref", "--short", "HEAD"]).trim(), "main");
    assert_eq!(git(&["status", "--porcelain"]).trim(), "?? existing.txt");
    assert_eq!(
        fs::read_to_string(main.join("existing.txt")).unwrap(),
        "keep me"
    );
    git(&[
        "-c",
        "user.name=Worktree Test",
        "-c",
        "user.email=test@example.invalid",
        "-c",
        "commit.gpgsign=false",
        "-c",
        "core.hooksPath=disabled-hooks",
        "commit",
        "--allow-empty",
        "-m",
        "Initial",
    ]);
    git(&[
        "-c",
        "core.hooksPath=disabled-hooks",
        "worktree",
        "add",
        "-b",
        "topic",
        "../linked",
    ]);
    assert!(linked.join(".git").is_file());
    assert_eq!(discover(&[parent, linked.clone()]).unwrap(), [linked, main]);
}
