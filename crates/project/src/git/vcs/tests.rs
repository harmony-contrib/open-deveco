use super::*;
use std::process::Command;

struct Repo(std::path::PathBuf);

impl Drop for Repo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

impl Repo {
    fn new(label: &str) -> Self {
        let root = std::env::temp_dir().join(format!(
            "ode-vcs-{label}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir(&root).unwrap();
        let repo = Self(root);
        repo.git(&["init", "-b", "main"]);
        repo.git(&["config", "user.name", "Open DevEco Test"]);
        repo.git(&["config", "user.email", "test@example.invalid"]);
        repo.git(&["config", "commit.gpgsign", "false"]);
        repo.git(&["config", "core.hooksPath", "disabled-hooks"]);
        repo
    }

    fn git(&self, args: &[&str]) {
        let out = Command::new("git")
            .args(args)
            .current_dir(&self.0)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }

    fn read(&self, operation: Operation) -> Response {
        execute(&self.0, &request(operation)).unwrap()
    }

    fn apply(&self, operation: Operation) {
        let Response::Preview(preview) = self.read(operation.clone()) else {
            panic!("Missing preview");
        };
        let mut action = request(operation);
        action.confirmation = Some(preview);
        assert!(matches!(
            execute(&self.0, &action).unwrap(),
            Response::Applied { .. }
        ));
    }
}

fn request(operation: Operation) -> Request {
    Request {
        provider: String::new(),
        generation: 1,
        operation,
        git: None,
        confirmation: None,
    }
}

#[test]
fn reviews_exact_paths_and_rejects_stale_worktree_and_index() {
    let repo = Repo::new("changes");
    let path = "--literal [sample].txt".to_string();
    let file = repo.0.join(&path);
    std::fs::write(&file, "one\n").unwrap();
    let stage = Operation::Stage { path: path.clone() };
    let unstage = Operation::Unstage { path: path.clone() };
    let commit = Operation::Commit {
        message: "initial".into(),
    };
    let Response::Preview(plan) = repo.read(stage.clone()) else {
        panic!()
    };
    assert!(plan.detail.contains("+one"));
    assert!(
        matches!(repo.read(Operation::Status),Response::Status{changes,..} if changes[0].status==ChangeKind::Untracked)
    );
    std::fs::write(&file, "two\n").unwrap();
    let mut stale = request(stage.clone());
    stale.confirmation = Some(plan);
    assert!(execute(&repo.0, &stale).is_err());
    repo.apply(stage.clone());
    repo.apply(unstage.clone());
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "two\n");
    repo.apply(stage.clone());
    let Response::Preview(preview) = repo.read(commit.clone()) else {
        panic!()
    };
    assert!(preview.detail.contains("+two"));
    std::fs::write(&file, "three\n").unwrap();
    assert!(
        matches!(repo.read(Operation::Status),Response::Status{changes,..} if changes.len()==2)
    );
    repo.apply(stage.clone());
    let mut stale = request(commit.clone());
    stale.confirmation = Some(preview);
    assert!(execute(&repo.0, &stale).is_err());
    repo.apply(commit);
    assert!(
        matches!(repo.read(Operation::History{path:Some(path.clone())}),Response::History{commits} if commits.len()==1 && commits[0].message=="initial")
    );
    std::fs::write(&file, "four\n").unwrap();
    repo.apply(stage);
    assert!(
        matches!(repo.read(Operation::Diff{path:path.clone(),staged:true}),Response::Diff{patch} if patch.contains("+four"))
    );
    repo.apply(unstage);
    assert!(
        matches!(repo.read(Operation::Diff{path,staged:false}),Response::Diff{patch} if patch.contains("-three"))
    );
    for path in [
        "../outside",
        "/etc/passwd",
        ".git/config",
        ":(glob)*",
        "a/.git/config",
    ] {
        assert!(execute(&repo.0, &request(Operation::Stage { path: path.into() })).is_err());
    }
    std::fs::create_dir(repo.0.join("nested")).unwrap();
    assert!(execute(&repo.0.join("nested"), &request(Operation::Status)).is_err());
}

#[test]
fn branches_and_conflicts_preserve_manual_resolutions() {
    let repo = Repo::new("conflict");
    let file = repo.0.join("conflict.txt");
    let path = "conflict.txt".to_string();
    std::fs::write(&file, "base\n").unwrap();
    repo.git(&["add", "--", &path]);
    repo.git(&["commit", "-m", "base"]);
    repo.apply(Operation::CreateBranch {
        name: "topic".into(),
    });
    assert!(
        matches!(repo.read(Operation::Branches),Response::Branches{current,names} if current=="main" && names.contains(&"topic".to_string()))
    );
    let switch = Operation::SwitchBranch {
        name: "topic".into(),
    };
    std::fs::write(&file, "ours\n").unwrap();
    assert!(execute(&repo.0, &request(switch.clone())).is_err());
    repo.git(&["commit", "-am", "ours"]);
    repo.apply(switch);
    std::fs::write(&file, "theirs\n").unwrap();
    repo.git(&["commit", "-am", "theirs"]);
    repo.apply(Operation::SwitchBranch {
        name: "main".into(),
    });
    let output = Command::new("git")
        .args(["merge", "--no-edit", "topic"])
        .current_dir(&repo.0)
        .output()
        .unwrap();
    assert!(!output.status.success());
    let Response::Conflict { base, ours, theirs } =
        repo.read(Operation::Conflict { path: path.clone() })
    else {
        panic!()
    };
    assert_eq!(base.as_deref(), Some("base\n"));
    assert_eq!(ours.as_deref(), Some("ours\n"));
    assert_eq!(theirs.as_deref(), Some("theirs\n"));
    let resolve = Operation::Resolve { path: path.clone() };
    assert!(execute(&repo.0, &request(resolve.clone())).is_err());
    assert!(execute(&repo.0, &request(Operation::Stage { path })).is_err());
    std::fs::write(&file, "merged\n").unwrap();
    repo.apply(resolve);
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "merged\n");
    assert!(
        matches!(repo.read(Operation::Status),Response::Status{changes,..} if changes.len()==1 && changes[0].staged)
    );
}

#[test]
fn fast_forward_is_bound_to_both_heads_and_never_creates_a_commit() {
    let repo = Repo::new("merge");
    let path = "file.txt".to_string();
    let file = repo.0.join(&path);
    std::fs::write(&file, "first\nsecond\n").unwrap();
    repo.git(&["add", "--", &path]);
    repo.git(&["commit", "-m", "base"]);
    repo.git(&["checkout", "-b", "topic"]);
    std::fs::write(&file, "first\nchanged\n").unwrap();
    repo.git(&["commit", "-am", "change line 2"]);
    repo.git(&["checkout", "main"]);
    let merge = Operation::MergeBranch {
        name: "topic".into(),
    };
    let Response::Preview(review) = repo.read(merge.clone()) else {
        panic!()
    };
    assert!(review.detail.contains("change line 2") && review.detail.contains("+changed"));
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "first\nsecond\n");
    let mut stale = request(merge.clone());
    stale.confirmation = Some(review);
    std::fs::write(repo.0.join("untracked"), "pending").unwrap();
    assert!(execute(&repo.0, &stale).is_err());
    std::fs::remove_file(repo.0.join("untracked")).unwrap();
    repo.git(&["checkout", "topic"]);
    std::fs::write(&file, "first\nchanged again\n").unwrap();
    repo.git(&["commit", "-am", "advanced topic"]);
    repo.git(&["checkout", "main"]);
    assert!(execute(&repo.0, &stale).is_err());
    let Response::Preview(review) = repo.read(merge.clone()) else {
        panic!()
    };
    let target = review.target_revision.unwrap();
    // A local preference for squashing cannot change fast-forward semantics.
    repo.git(&["config", "branch.main.mergeOptions", "--squash"]);
    repo.apply(merge.clone());
    let Response::History { commits } = repo.read(Operation::History { path: None }) else {
        panic!()
    };
    assert_eq!(commits.len(), 3);
    assert_eq!(commits[0].id, target);
    assert!(execute(&repo.0, &request(merge.clone())).is_err());
    let Response::Blame { lines } = repo.read(Operation::Blame { path: path.clone() }) else {
        panic!()
    };
    assert_eq!(lines.len(), 2);
    assert_eq!(lines[0].summary, "base");
    assert_eq!(lines[1].line, 2);
    assert_eq!(lines[1].commit, target);
    assert_eq!(lines[1].text, "changed again");
    // Divergence must not produce a merge commit, stash or conflict.
    std::fs::write(&file, "local\n").unwrap();
    repo.git(&["commit", "-am", "local"]);
    repo.git(&["checkout", "topic"]);
    std::fs::write(&file, "topic\n").unwrap();
    repo.git(&["commit", "-am", "remote"]);
    repo.git(&["checkout", "main"]);
    assert!(execute(&repo.0, &request(merge)).is_err());
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "local\n");
    assert!(
        matches!(repo.read(Operation::Status),Response::Status{changes,..} if changes.is_empty())
    );
}
