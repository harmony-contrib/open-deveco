//! Explicit non-fast-forward merge and conflict editor support. The working
//! file and all three index stages are bound to the resolution review.
mod binary;
mod words;

use super::*;
use open_deveco_core::plugin::vcs::{ConflictRegion, MergeDocument, MergeResult};
use std::io::{Read, Write};

fn marker(line: &str, symbol: char) -> bool {
    let tail = line
        .trim_end_matches(['\r', '\n'])
        .trim_start_matches(symbol);
    let width = line.trim_end_matches(['\r', '\n']).len() - tail.len();
    width >= 7 && (tail.is_empty() || tail.starts_with(' '))
}

pub(super) fn unresolved(text: &str) -> bool {
    text.lines()
        .any(|line| ['<', '|', '=', '>'].iter().any(|&c| marker(line, c)))
}

fn parse(working: &str) -> Vec<ConflictRegion> {
    let mut regions = vec![];
    let mut offset = 0;
    let mut start = None;
    let mut base = None;
    let mut separator = None;
    for line in working.split_inclusive('\n') {
        let end = offset + line.len();
        if marker(line, '<') {
            start = Some((offset, end));
            base = None;
            separator = None;
        } else if marker(line, '|') && start.is_some() && separator.is_none() {
            base = Some((offset, end));
        } else if marker(line, '=') && start.is_some() {
            separator = Some((offset, end));
        } else if marker(line, '>')
            && let (Some((begin, left)), Some((mid, right))) = (start, separator)
        {
            let left_end = base.map_or(mid, |(at, _)| at);
            regions.push(ConflictRegion {
                edits: Default::default(),
                range: begin..end,
                ours: working[left..left_end].into(),
                theirs: working[right..offset].into(),
                base: base.map(|(_, b)| working[b..mid].into()),
            });
            start = None;
        }
        offset = end;
    }
    regions
}

impl Repository<'_> {
    pub(super) fn merge_head(&self) -> CoreResult<Option<String>> {
        let out = self.run(&["rev-parse", "--verify", "--quiet", "MERGE_HEAD"])?;
        match out.exit_code {
            Some(0) => Ok(Some(out.stdout.trim().into())),
            Some(1) => Ok(None),
            _ => Err(CoreError::ProcessFailed(out.err_summary())),
        }
    }

    pub(super) fn start_merge(&self, target: &str) -> CoreResult<String> {
        let out = self.run(&[
            "merge",
            "--no-ff",
            "--no-commit",
            "--no-squash",
            "--no-edit",
            "--no-autostash",
            "--no-overwrite-ignore",
            target,
        ])?;
        if out.success()
            || (out.exit_code == Some(1)
                && self.merge_head()?.as_deref() == Some(target)
                && self
                    .status()?
                    .iter()
                    .any(|c| c.status == ChangeKind::Conflicted))
        {
            return Ok(out.stdout);
        }
        Err(CoreError::ProcessFailed(out.err_summary()))
    }

    pub(super) fn merge_document(&self, path: &str) -> CoreResult<MergeDocument> {
        let incoming_hash = match self.progress()? {
            Some(open_deveco_core::plugin::vcs::Progress::Rebasing) => {
                Some(self.resolve("REBASE_HEAD")?)
            }
            Some(open_deveco_core::plugin::vcs::Progress::CherryPicking) => {
                Some(self.resolve("CHERRY_PICK_HEAD")?)
            }
            Some(open_deveco_core::plugin::vcs::Progress::Reverting) => {
                Some(self.resolve("REVERT_HEAD")?)
            }
            _ => self.merge_head()?,
        };
        let binary::Inputs {
            blobs: [base, ours, theirs],
            working,
            binary,
        } = self.merge_inputs(path, incoming_hash.as_deref())?;
        let mut regions = working.as_deref().map(parse).unwrap_or_default();
        if regions.iter().any(|r| r.base.is_none())
            && let (Some(a), Some(b), Some(c)) = (&ours, &base, &theirs)
        {
            self.recover_base(&mut regions, [a, b, c])?;
        }
        for r in &mut regions {
            r.edits = words::analyze(r);
        }
        let incoming = if let Some(hash) = incoming_hash {
            let refs = self.git(&[
                "for-each-ref",
                "--points-at",
                &hash,
                "--format=%(refname:short)",
                "refs/heads/",
                "refs/remotes/",
            ])?;
            refs.lines()
                .next()
                .map(str::to_owned)
                .unwrap_or_else(|| hash.chars().take(8).collect())
        } else {
            String::new()
        };
        Ok(MergeDocument {
            binary,
            current: self.branch()?,
            incoming,
            ours,
            base,
            theirs,
            working,
            regions,
        })
    }

    /// Default Git markers omit the ancestor. Recreate diff3 from the three
    /// original blobs in isolation. Never overwrite an edited working file or
    /// pair a manually modified conflict with an unrelated base fragment.
    fn recover_base(&self, regions: &mut [ConflictRegion], blobs: [&str; 3]) -> CoreResult<()> {
        let dir = tempfile::tempdir().map_err(|e| invalid(&e.to_string()))?;
        for (name, text) in ["ours", "base", "theirs"].into_iter().zip(blobs) {
            std::fs::write(dir.path().join(name), text).map_err(|e| invalid(&e.to_string()))?;
        }
        let out = Repository(dir.path()).run(&[
            "merge-file",
            "-p",
            "--diff3",
            "ours",
            "base",
            "theirs",
        ])?;
        if !matches!(out.exit_code, Some(0..=127)) {
            return Err(CoreError::ProcessFailed(out.err_summary()));
        }
        let parsed = parse(&out.stdout);
        if regions.len() == parsed.len() {
            for (r, p) in regions.iter_mut().zip(parsed) {
                if r.base.is_none() && r.ours == p.ours && r.theirs == p.theirs {
                    r.base = p.base;
                }
            }
        }
        Ok(())
    }

    pub(super) fn review_resolution(
        &self,
        path: &str,
        source: &MergeDocument,
        result: &MergeResult,
    ) -> CoreResult<String> {
        if &self.merge_document(path)? != source {
            return Err(invalid("The conflict changed. Reopen it before resolving."));
        }
        if let Some(binary) = &source.binary {
            let (version, side) = match result {
                MergeResult::Yours => (&binary.ours, "Yours"),
                MergeResult::Theirs => (&binary.theirs, "Theirs"),
                MergeResult::Text(_) => {
                    return Err(invalid("Select a reviewed side of a binary conflict"));
                }
            };
            return Ok(match version {
                Some(v) => format!("{path}\n{side} · {} B · {}", v.bytes, v.oid),
                None => format!("Delete {path}"),
            });
        }
        if let Some(text) = text_result(source, result) {
            if text.len() > MAX_BYTES || text.contains('\0') || unresolved(text) {
                return Err(invalid(
                    "Remove the remaining conflict markers before saving",
                ));
            }
            Ok(format!("{path}\n\n{text}"))
        } else {
            Ok(format!("Delete {path}"))
        }
    }

    pub(super) fn save_resolution(
        &self,
        path: &str,
        source: &MergeDocument,
        result: &MergeResult,
    ) -> CoreResult<String> {
        if let Some(binary) = &source.binary {
            let (flag, version) = match result {
                MergeResult::Yours => ("--ours", &binary.ours),
                MergeResult::Theirs => ("--theirs", &binary.theirs),
                MergeResult::Text(_) => {
                    return Err(invalid("Binary resolution requires a Git stage"));
                }
            };
            if version.is_some() {
                self.git(&["checkout", flag, "--", path])?;
                return self.git(&["add", "--", path]);
            }
        }
        let result = text_result(source, result);
        let full = self.0.join(path);
        if let Some(text) = result {
            let mut tmp = tempfile::NamedTempFile::new_in(
                full.parent().ok_or_else(|| invalid("Missing parent"))?,
            )
            .map_err(|e| CoreError::ProcessFailed(e.to_string()))?;
            if let Ok(meta) = full.metadata() {
                tmp.as_file()
                    .set_permissions(meta.permissions())
                    .map_err(|e| CoreError::ProcessFailed(e.to_string()))?;
            }
            tmp.write_all(text.as_bytes())
                .map_err(|e| CoreError::ProcessFailed(e.to_string()))?;
            tmp.persist(&full)
                .map_err(|e| CoreError::ProcessFailed(e.to_string()))?;
        } else if full.try_exists().map_err(|e| invalid(&e.to_string()))? {
            std::fs::remove_file(full).map_err(|e| CoreError::ProcessFailed(e.to_string()))?;
        }
        self.git(&["add", "--", path])
    }
}

fn text_result<'a>(source: &'a MergeDocument, result: &'a MergeResult) -> Option<&'a str> {
    match result {
        MergeResult::Yours => source.ours.as_deref(),
        MergeResult::Theirs => source.theirs.as_deref(),
        MergeResult::Text(text) => Some(text),
    }
}

#[test]
fn parses_diff3_regions_with_crlf_and_context() {
    let s = "start\r\n<<<<<<< HEAD\r\nmine\r\n||||||| base\r\nold\r\n=======\r\ntheirs\r\n>>>>>>> feature\r\nend";
    let regions = parse(s);
    assert_eq!(regions[0].ours, "mine\r\n");
    assert_eq!(regions[0].theirs, "theirs\r\n");
    assert_eq!(regions[0].base.as_deref(), Some("old\r\n"));
    assert_eq!(&s[regions[0].range.end..], "end");
}
