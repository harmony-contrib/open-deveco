//! Materialize just the reviewed hunks in a private index. Leave existing
//! staged files alone, including staged hunks not selected for this action.
use super::*;
use crate::git::vcs::{REVIEW_BYTES, workflows::format_patch};
use crate::git::{
    GIT_CMD_TIMEOUT, GitOverride, run_git_configured,
    vcs::{changes::hunks, editor_hunk::ranges},
};
use open_deveco_core::change_lists::{Action, PreparedSources, Review};
use open_deveco_core::plugin::vcs::CommitSource;
use sha2::{Digest, Sha256};

struct Diff {
    preamble: String,
    parts: Vec<(Block, String)>,
}

fn only<'a>(changes: &'a [VcsChange], path: &str) -> CoreResult<&'a VcsChange> {
    let mut matching = changes.iter().filter(|c| c.path == path);
    let file = matching
        .next()
        .ok_or_else(|| invalid("File is no longer modified"))?;
    if matching.next().is_some() {
        return Err(invalid(&format!(
            "Stage or unstage the mixed changes in {path} before splitting, shelving, or committing it"
        )));
    }
    Ok(file)
}

fn diff(
    repo: &Repository<'_>,
    changes: &[VcsChange],
    path: &str,
    owner: &Assignment,
) -> CoreResult<Diff> {
    repo.check_path(path)?;
    let change = only(changes, path)?;
    if change.status != ChangeKind::Modified {
        return Err(invalid("Only modified text files can be split"));
    }
    let patch = repo.line_patch(path, change.staged)?;
    let offsets = hunks(&patch);
    if offsets.is_empty() || offsets.len() > MAX_CHANGES {
        return Err(invalid("Select a text file with independent changes"));
    }
    let mut occurrences = BTreeMap::<String, usize>::new();
    let mut parts = Vec::new();
    for (i, &start) in offsets.iter().enumerate() {
        let end = offsets.get(i + 1).copied().unwrap_or(patch.len());
        let part = &patch[start..end];
        let (header, body) = part
            .split_once('\n')
            .ok_or_else(|| invalid("Invalid Git hunk"))?;
        // Ignore line numbers: committing an earlier hunk may shift all the
        // remaining ranges. Repeated edits get distinct ordinal identities.
        let hash = format!("{:x}", Sha256::digest(body));
        let ordinal = occurrences.entry(hash.clone()).or_default();
        let id = format!("{hash}:{ordinal}");
        *ordinal += 1;
        let list = owner.blocks.get(&id).copied().unwrap_or(owner.list);
        let preview = body
            .lines()
            .take(4)
            .collect::<Vec<_>>()
            .join("\n")
            .chars()
            .take(360)
            .collect();
        parts.push((
            Block {
                id,
                header: header.into(),
                list,
                preview,
            },
            part.to_owned(),
        ));
    }
    Ok(Diff {
        preamble: patch[..offsets[0]].to_owned(),
        parts,
    })
}

pub(super) fn blocks(
    repo: &Repository<'_>,
    changes: &[VcsChange],
    path: &str,
    owner: &Assignment,
) -> CoreResult<Vec<Block>> {
    Ok(diff(repo, changes, path, owner)?
        .parts
        .into_iter()
        .map(|(b, _)| b)
        .collect())
}

impl Diff {
    fn materialize(&self, list: u64, invert: bool) -> CoreResult<String> {
        let mut patch = String::new();
        let mut delta = 0i64;
        for (block, part) in &self.parts {
            if (block.list == list) == invert {
                continue;
            }
            if patch.is_empty() {
                patch.push_str(&self.preamble)
            }
            let ((start, removed), (_, added)) =
                ranges(part).ok_or_else(|| invalid("Invalid diff range"))?;
            let before = i64::from(start) + i64::from(removed != 0);
            let after = i64::from(start) + delta + i64::from(added != 0);
            let (_, body) = part
                .split_once('\n')
                .ok_or_else(|| invalid("Invalid diff"))?;
            patch.push_str(&format!(
                "@@ -{before},{removed} +{after},{added} @@\n{body}"
            ));
            delta += i64::from(added) - i64::from(removed);
        }
        Ok(patch)
    }
}

struct Index(tempfile::TempDir);
impl Index {
    fn run(&self, repo: &Repository<'_>, args: &[&str], input: Option<&str>) -> CoreResult<String> {
        if input.is_some_and(|s| s.len() > REVIEW_BYTES) {
            return Err(invalid("Changelist exceeds the review limit"));
        }
        let out = run_git_configured(
            Some(repo.0),
            args,
            GIT_CMD_TIMEOUT,
            Some(REVIEW_BYTES),
            input,
            None,
            Some(GitOverride::Index(&self.0.path().join("index"))),
        )?;
        if !out.success() {
            return Err(CoreError::ProcessFailed(out.err_summary()));
        }
        Ok(out.stdout)
    }
    fn reset(&self, repo: &Repository<'_>, head: &str) -> CoreResult<()> {
        self.run(
            repo,
            &["read-tree", if head.is_empty() { "--empty" } else { head }],
            None,
        )?;
        Ok(())
    }
    fn stage(&self, repo: &Repository<'_>, paths: &str) -> CoreResult<()> {
        if !paths.is_empty() {
            self.run(
                repo,
                &[
                    "add",
                    "--all",
                    "--pathspec-from-file=-",
                    "--pathspec-file-nul",
                ],
                Some(paths),
            )?;
        }
        Ok(())
    }
    fn tree(&self, repo: &Repository<'_>) -> CoreResult<String> {
        Ok(self.run(repo, &["write-tree"], None)?.trim().into())
    }
}

pub(super) struct Plan {
    pub review: Review,
    index: Index,
    tree: String,
    formatting: String,
    // Only unstaged paths need index updates after committing. Only staged
    // paths need index updates when moving a list onto the shelf.
    update: String,
    remaining: BTreeMap<String, Assignment>,
}

fn index_update(repo: &Repository<'_>, patch: &str, reverse: bool, check: bool) -> CoreResult<()> {
    if patch.is_empty() {
        return Ok(());
    }
    let mut args = vec!["apply", "--cached", "--whitespace=nowarn"];
    if reverse {
        args.push("--reverse");
    }
    if check {
        args.push("--check");
    }
    args.push("-");
    repo.with_input(&args, patch)?;
    Ok(())
}

pub(super) fn prepare(
    repo: &Repository<'_>,
    db: &Lists,
    changes: &[VcsChange],
    list: u64,
    action: &Action,
) -> CoreResult<Plan> {
    db.list(list)?;
    repo.idle_checkout()?;
    if changes.iter().any(|c| c.status == ChangeKind::Conflicted) {
        return Err(invalid("Resolve conflicts first"));
    }
    let amend = if let Action::CommitWithOptions {
        message, options, ..
    } = action
    {
        review::commit_args(message, None, options)?;
        options.amend
    } else {
        false
    };
    if let Action::Commit { message } | Action::CommitWithOptions { message, .. } = action
        && (message.trim().is_empty() || message.len() > 8192 || message.contains('\0'))
    {
        return Err(invalid("Enter a commit message"));
    }
    let shelf = matches!(action, Action::Shelve);
    let head = repo.head()?;
    if amend && head.is_empty() {
        return Err(invalid("No commit to amend"));
    }
    let mut files = String::new();
    let mut partial = String::new();
    let mut updates = Vec::new();
    let mut selected = BTreeSet::new();
    let mut remaining = BTreeMap::new();
    for (path, owner) in &db.files {
        if owner.list != list && !owner.blocks.values().any(|id| *id == list) {
            continue;
        }
        let change = only(changes, path)?;
        let split = !owner.blocks.is_empty();
        if split {
            let diff = diff(repo, changes, path, owner)?;
            if owner
                .blocks
                .keys()
                .any(|id| !diff.parts.iter().any(|(b, _)| &b.id == id))
            {
                return Err(invalid(
                    "Some assigned changes moved. Reassign the file before continuing",
                ));
            }
            if !diff.parts.iter().any(|(b, _)| b.list == list) {
                continue;
            }
            partial.push_str(&diff.materialize(list, shelf)?);
            if partial.len() > REVIEW_BYTES {
                return Err(invalid("Changelist exceeds the review limit"));
            }
            // Promote the first retained hunk's list to file owner once its
            // previous default has been committed or shelved.
            let mut rest = diff
                .parts
                .into_iter()
                .map(|(b, _)| b)
                .filter(|b| b.list != list);
            if let Some(first) = rest.next() {
                let mut left = Assignment {
                    list: first.list,
                    ..Default::default()
                };
                for b in rest.filter(|b| b.list != first.list) {
                    left.blocks.insert(b.id, b.list);
                }
                remaining.insert(path.clone(), left);
            }
        }
        let old = change
            .previous
            .as_ref()
            .filter(|_| change.status == ChangeKind::Renamed);
        for name in std::iter::once(path).chain(old) {
            repo.check_path(name)?;
            if !selected.insert(name)
                || Path::new(name)
                    .ancestors()
                    .skip(1)
                    .any(|d| !d.as_os_str().is_empty() && repo.0.join(d).join(".git").exists())
            {
                return Err(invalid("Overlapping paths or nested Git repository"));
            }
            if change.staged == shelf {
                updates.push(name.as_str())
            }
            if !split || shelf {
                files.push_str(name);
                files.push('\0');
            }
        }
    }
    if selected.is_empty() && !amend {
        return Err(invalid("No changes selected"));
    }
    let index = Index(tempfile::tempdir().map_err(io)?);
    index.reset(repo, &head)?;
    let base = index.tree(repo)?;
    index.stage(repo, &files)?;
    // A shelf patch must apply against the other retained edits, including
    // adjacent edits within Git's default three lines of context.
    let full = if shelf {
        let tree = index.tree(repo)?;
        index.reset(repo, &head)?;
        Some(tree)
    } else {
        None
    };
    if !partial.is_empty() {
        index.run(
            repo,
            &[
                "apply",
                "--cached",
                "--unidiff-zero",
                "--whitespace=nowarn",
                "-",
            ],
            Some(&partial),
        )?;
    }
    let tree = index.tree(repo)?;
    let (from, to) = match &full {
        Some(all) => (&tree, all),
        None => (&base, &tree),
    };
    let mut args = vec![
        "diff",
        "--binary",
        "--full-index",
        "--no-color",
        "--no-textconv",
        "--no-ext-diff",
        "--no-renames",
        "--src-prefix=a/",
        "--dst-prefix=b/",
        from,
        to,
        "--",
    ];
    let patch = repo.git(&args)?;
    if patch.is_empty() && !amend {
        return Err(invalid("No changes selected"));
    }
    if shelf {
        repo.check_patch(&patch, true)?;
    }
    let update = if updates.is_empty() {
        String::new()
    } else if updates.len() == selected.len() {
        patch.clone()
    } else {
        args.extend(updates);
        repo.git(&args)?
    };
    index_update(repo, &update, shelf, true)?;
    let revision = format!(
        "{}\n{}\n{}\n{tree}\n{:x}\n{:x}",
        repo.0.display(),
        repo.branch()?,
        head,
        Sha256::digest(&update),
        Sha256::digest(serde_json::to_vec(db).map_err(|e| CoreError::Internal(e.to_string()))?)
    );
    let mut plan = Plan {
        review: Review {
            list,
            action: action.clone(),
            revision,
            patch,
        },
        index,
        tree,
        update,
        remaining,
        formatting: String::new(),
    };
    if let Action::CommitWithOptions {
        prepared: Some(prepared),
        ..
    } = action
    {
        if prepared.revision != plan.review.revision {
            return Err(invalid("Changelist changed during commit checks"));
        }
        let before = plan.sources(repo)?;
        let patch = format_patch(&before.files, &prepared.files)?;
        if !patch.is_empty() {
            // Never reformat across unrelated split hunks. Verify the full
            // transformation on both the private index and the worktree.
            for (old, new) in before.files.iter().zip(&prepared.files) {
                if old.text != new.text
                    && db
                        .files
                        .get(&old.path)
                        .is_some_and(|owner| !owner.blocks.is_empty())
                {
                    return Err(invalid(
                        "Format the file before splitting hunks between changelists",
                    ));
                }
            }
            repo.check_patch(&patch, false)?;
            plan.index.run(
                repo,
                &["apply", "--cached", "--whitespace=nowarn", "-"],
                Some(&patch),
            )?;
            plan.tree = plan.index.tree(repo)?;
            plan.review.patch = repo.git(&[
                "diff",
                "--binary",
                "--full-index",
                "--no-color",
                "--no-textconv",
                "--no-ext-diff",
                "--no-renames",
                &base,
                &plan.tree,
                "--",
            ])?;
            plan.formatting = patch;
        }
    }
    Ok(plan)
}

impl Plan {
    pub(super) fn sources(&self, repo: &Repository<'_>) -> CoreResult<PreparedSources> {
        let paths = self.index.run(
            repo,
            &[
                "diff",
                "--cached",
                "--name-only",
                "--diff-filter=ACMR",
                "-z",
                "--",
            ],
            None,
        )?;
        let mut files = Vec::new();
        let mut bytes = 0;
        for path in paths.split_terminator('\0').filter(|path| {
            [".ets", ".ts", ".js", ".json", ".json5"]
                .iter()
                .any(|ext| path.ends_with(ext))
        }) {
            repo.check_path(path)?;
            let text = self
                .index
                .run(repo, &["cat-file", "blob", &format!(":{path}")], None)?;
            bytes += text.len();
            if bytes > REVIEW_BYTES || text.contains('\0') {
                return Err(invalid("Commit sources exceed the review limit"));
            }
            files.push(CommitSource {
                path: path.to_owned(),
                text,
            });
        }
        Ok(PreparedSources {
            revision: self.review.revision.clone(),
            files,
        })
    }

    pub(super) fn apply(self, repo: &Repository<'_>, db: &mut Lists) -> CoreResult<()> {
        let review = &self.review;
        match &review.action {
            Action::Commit { message } | Action::CommitWithOptions { message, .. } => {
                let args = match &review.action {
                    Action::CommitWithOptions { options, .. } => {
                        review::commit_args(message, None, options)?
                    }
                    _ => vec!["commit", "--message", message],
                };
                self.index.run(repo, &args, None)?;
                if repo.git(&["rev-parse", "HEAD^{tree}"])?.trim() != self.tree {
                    return Err(invalid(
                        "Commit changed by a hook. Review HEAD and the index",
                    ));
                }
            }
            Action::Shelve => {
                repo.shelve_patch(&db.list(review.list)?.name, &review.patch)?;
            }
        }
        index_update(
            repo,
            &self.update,
            matches!(review.action, Action::Shelve),
            false,
        )
        .map_err(|e| {
            CoreError::ProcessFailed(format!(
                "Changelist applied but index changed. Review the index: {e}"
            ))
        })?;
        if !self.formatting.is_empty() {
            // Applying the selected hunks with --cached clears their stat
            // information. Apply the reviewed transformation to each side
            // explicitly without refreshing unrelated worktree entries.
            index_update(repo, &self.formatting, false, false)
                .and_then(|()| {
                    repo.with_input(&["apply", "--whitespace=nowarn", "-"], &self.formatting)
                })
                .map_err(|e| {
                    CoreError::ProcessFailed(format!(
                        "Committed formatted files but index or worktree changed: {e}"
                    ))
                })?;
        }
        db.files.extend(self.remaining);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use crate::git::vcs::change_lists::execute;
    use open_deveco_core::change_lists::{Action, Item, Request};
    use std::process::Command;

    struct TestRepo(std::path::PathBuf);

    impl Drop for TestRepo {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    impl TestRepo {
        fn new(label: &str) -> Self {
            let root = std::env::temp_dir().join(format!(
                "ode-changelist-sel-{label}-{}-{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos()
            ));
            std::fs::create_dir(&root).unwrap();
            let repo = Self(root);
            repo.git(&["init", "-b", "main"]);
            repo.git(&["config", "core.autocrlf", "false"]);
            repo.git(&["config", "user.name", "Open DevEco Test"]);
            repo.git(&["config", "user.email", "test@example.invalid"]);
            repo.git(&["config", "commit.gpgsign", "false"]);
            repo.git(&["config", "core.hooksPath", "disabled-hooks"]);
            repo
        }

        fn git(&self, args: &[&str]) -> String {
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
            String::from_utf8_lossy(&out.stdout).into_owned()
        }
    }

    #[test]
    fn mixed_mm_and_am_reject_split_and_list_operations_without_mutating_index() {
        let r = TestRepo::new("mixed");
        std::fs::write(r.0.join("mm.ets"), "a\nb\n").unwrap();
        r.git(&["add", "mm.ets"]);
        r.git(&["commit", "-m", "initial"]);

        std::fs::write(r.0.join("mm.ets"), "A\nb\n").unwrap();
        r.git(&["add", "mm.ets"]);
        std::fs::write(r.0.join("mm.ets"), "A\nB\n").unwrap();

        std::fs::write(r.0.join("am.ets"), "first\n").unwrap();
        r.git(&["add", "am.ets"]);
        std::fs::write(r.0.join("am.ets"), "first\nsecond\n").unwrap();

        std::fs::write(r.0.join("clean.ets"), "clean\n").unwrap();

        let other = execute(
            &r.0,
            &Request::Create {
                name: "Clean".into(),
                comment: String::new(),
                activate: false,
                item: Some(Item {
                    path: "clean.ets".into(),
                    block: None,
                }),
            },
        )
        .unwrap()
        .lists
        .into_iter()
        .find(|l| l.name == "Clean")
        .unwrap()
        .id;

        let index_before = r.git(&["ls-files", "--stage"]);
        let cached_before = r.git(&["diff", "--cached"]);
        let worktree_before = r.git(&["diff"]);
        let mixed_index_before = r.git(&["ls-files", "--stage", "--", "am.ets", "mm.ets"]);
        let mixed_cached_before = r.git(&["diff", "--cached", "--", "am.ets", "mm.ets"]);
        let mixed_worktree_before = r.git(&["diff", "--", "am.ets", "mm.ets"]);

        for path in ["mm.ets", "am.ets"] {
            let err = execute(&r.0, &Request::Blocks(path.into())).unwrap_err();
            let text = err.to_string();
            assert!(text.contains(path), "{text}");
            assert!(text.contains("Stage or unstage"), "{text}");
        }

        for action in [
            Action::Commit {
                message: "Should reject mixed".into(),
            },
            Action::Shelve,
        ] {
            let err = execute(&r.0, &Request::Preview { list: 0, action }).unwrap_err();
            let text = err.to_string();
            assert!(text.contains("Stage or unstage"), "{text}");
        }

        // Switching active list or moving a whole mixed file must not touch the index.
        execute(
            &r.0,
            &Request::Move {
                item: Item {
                    path: "am.ets".into(),
                    block: None,
                },
                list: other,
                activate: true,
            },
        )
        .unwrap();
        execute(&r.0, &Request::Activate(0)).unwrap();
        assert_eq!(r.git(&["ls-files", "--stage"]), index_before);
        assert_eq!(r.git(&["diff", "--cached"]), cached_before);
        assert_eq!(r.git(&["diff"]), worktree_before);

        // Move am.ets back to list 0 so Clean list can commit independently.
        execute(
            &r.0,
            &Request::Move {
                item: Item {
                    path: "am.ets".into(),
                    block: None,
                },
                list: 0,
                activate: false,
            },
        )
        .unwrap();
        let review = execute(
            &r.0,
            &Request::Preview {
                list: other,
                action: Action::Commit {
                    message: "Only clean".into(),
                },
            },
        )
        .unwrap()
        .review
        .unwrap();
        execute(&r.0, &Request::Apply(review)).unwrap();
        assert_eq!(r.git(&["show", "HEAD:clean.ets"]), "clean\n");
        assert_eq!(
            r.git(&["ls-files", "--stage", "--", "am.ets", "mm.ets"]),
            mixed_index_before
        );
        assert_eq!(
            r.git(&["diff", "--cached", "--", "am.ets", "mm.ets"]),
            mixed_cached_before
        );
        assert_eq!(
            r.git(&["diff", "--", "am.ets", "mm.ets"]),
            mixed_worktree_before
        );
    }
}
