//! Interactive rebase uses Git's own sequencer. Only a reviewed permutation
//! of pick/drop/edit/fixup instructions can reach the native sequence editor.
use super::super::super::{GitOverride, run_git_configured};
use super::*;
use std::collections::BTreeSet;
use std::io::Write;

impl Repository<'_> {
    pub(super) fn replay(&self, target: &str) -> CoreResult<Vec<Commit>> {
        let range = format!("{target}..HEAD");
        let raw = self.git(&[
            "log",
            "--no-show-signature",
            "--reverse",
            "-n",
            "201",
            "--no-merges",
            "--format=%H%x00%an%x00%aI%x00%s",
            "-z",
            &range,
            "--",
        ])?;
        let fields = raw.split_terminator('\0').collect::<Vec<_>>();
        let (records, rest) = fields.as_chunks::<4>();
        if !rest.is_empty() || records.is_empty() || records.len() > 200 {
            return Err(invalid("Select a base with 1–200 commits to replay"));
        }
        Ok(records
            .iter()
            .map(|[id, author, date, message]| Commit {
                id: (*id).into(),
                author: (*author).into(),
                date: (*date).into(),
                message: (*message).into(),
            })
            .collect())
    }

    pub(super) fn replay_plan(&self, target: &str, steps: &[ReplayStep]) -> CoreResult<String> {
        let ids = self
            .replay(target)?
            .into_iter()
            .map(|commit| commit.id)
            .collect::<BTreeSet<_>>();
        if steps.len() != ids.len()
            || steps.iter().map(|s| s.id.clone()).collect::<BTreeSet<_>>() != ids
        {
            return Err(invalid("Rebase commits changed. Select the base again."));
        }
        let mut text = String::new();
        let mut kept = false;
        for step in steps {
            let verb = match step.action {
                ReplayAction::Pick => "pick",
                ReplayAction::Edit => "edit",
                ReplayAction::Drop => "drop",
                ReplayAction::Fixup if kept => "fixup",
                ReplayAction::Fixup => return Err(invalid("Fixup needs a prior commit")),
            };
            kept |= step.action != ReplayAction::Drop;
            text.push_str(&format!("{verb} {}\n", step.id));
        }
        Ok(text)
    }

    pub(super) fn interactive_rebase(
        &self,
        target: &str,
        steps: &[ReplayStep],
    ) -> CoreResult<String> {
        let plan = self.replay_plan(target, steps)?;
        let result = run_git_configured(
            Some(self.0),
            [
                "-c",
                "rebase.abbreviateCommands=false",
                "-c",
                "core.abbrev=40",
                "rebase",
                "--interactive",
                "--no-autostash",
                "--no-autosquash",
                "--no-update-refs",
                "--no-rebase-merges",
                "--reapply-cherry-picks",
                target,
            ],
            GIT_CMD_TIMEOUT,
            Some(MAX_BYTES),
            None,
            None,
            Some(GitOverride::Sequence(&plan)),
        )?;
        if result.success()
            || (result.exit_code == Some(1) && self.progress()? == Some(Progress::Rebasing))
        {
            Ok(result.stdout)
        } else {
            Err(CoreError::ProcessFailed(result.err_summary()))
        }
    }
}

/// Dispatch only when Git has invoked the IDE as its private sequence editor.
pub fn edit_rebase_sequence() -> Option<CoreResult<()>> {
    let plan = std::env::var("OPEN_DEVECO_REBASE_PLAN").ok()?;
    let file = std::env::args_os().nth(1)?;
    Some(write_sequence(Path::new(&file), &plan))
}

fn write_sequence(file: &Path, plan: &str) -> CoreResult<()> {
    if !file.ends_with("rebase-merge/git-rebase-todo")
        || !file.symlink_metadata().map_err(io)?.is_file()
    {
        return Err(invalid("Expected Git's rebase todo file"));
    }
    let mut expected = BTreeSet::new();
    let original = std::fs::read_to_string(file).map_err(io)?;
    for line in original
        .lines()
        .filter(|s| !s.is_empty() && !s.starts_with('#'))
    {
        let mut words = line.split_ascii_whitespace();
        if words.next() != Some("pick") {
            return Err(invalid("Unexpected Git sequencer operation"));
        }
        expected.insert(words.next().ok_or_else(|| invalid("Missing rebase ID"))?);
    }
    for line in plan.lines() {
        let (verb, id) = line
            .split_once(' ')
            .ok_or_else(|| invalid("Invalid rebase action"))?;
        if !matches!(verb, "pick" | "drop" | "edit" | "fixup")
            || !matches!(id.len(), 40 | 64)
            || !id.bytes().all(|b| b.is_ascii_hexdigit())
            || !expected.remove(&id[..40])
        {
            return Err(invalid("Git replay list changed"));
        }
    }
    if !expected.is_empty() || plan.is_empty() {
        return Err(invalid("Incomplete replay list"));
    }
    std::fs::OpenOptions::new()
        .write(true)
        .truncate(true)
        .open(file)
        .map_err(io)?
        .write_all(plan.as_bytes())
        .map_err(io)
}

#[test]
fn sequence_editor_rejects_missing_or_injected_commands_before_writing() {
    let dir = tempfile::tempdir().unwrap();
    let base = dir.path().join("rebase-merge");
    std::fs::create_dir(&base).unwrap();
    let file = base.join("git-rebase-todo");
    let a = "a".repeat(40);
    let b = "b".repeat(40);
    let old = format!("pick {a} alpha\npick {b} beta\n\n# Comments\n");
    std::fs::write(&file, &old).unwrap();
    for bad in [
        format!("drop {a}\n"),
        format!("pick {b}\nexec {a}\n"),
        format!("pick {a}\nfixup {a}\n"),
    ] {
        assert!(write_sequence(&file, &bad).is_err());
        assert_eq!(std::fs::read_to_string(&file).unwrap(), old);
    }
    let plan = format!("edit {b}\npick {a}\n");
    write_sequence(&file, &plan).unwrap();
    assert_eq!(std::fs::read_to_string(&file).unwrap(), plan);
}
