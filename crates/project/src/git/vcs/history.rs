//! Pages of topologically ordered commits with real parent edges.
use super::*;
use open_deveco_core::plugin::vcs::{AuthorFilter, GitRef, GraphRow, RefKind, Snapshot};

const PAGE: usize = 150;

impl Repository<'_> {
    pub(super) fn references(&self) -> CoreResult<Vec<GitRef>> {
        self.containing_refs(None)
    }

    pub(super) fn containing_refs(&self, id: Option<&str>) -> CoreResult<Vec<GitRef>> {
        let mut args = vec!["for-each-ref"];
        if let Some(oid) = id {
            args.extend(["--contains", oid]);
        }
        args.extend([
            "--format=%(refname)%00%(symref)",
            "refs/heads/",
            "refs/remotes/",
            "refs/tags/",
        ]);
        let raw = self.git(&args)?;
        let mut items = Vec::new();
        for line in raw.lines() {
            let Some((full, "")) = line.split_once('\0') else {
                continue;
            };
            let Some((group, name)) = full.strip_prefix("refs/").and_then(|r| r.split_once('/'))
            else {
                return Err(invalid("Malformed Git ref"));
            };
            let kind = match group {
                "heads" => RefKind::Local,
                "remotes" => RefKind::Remote,
                "tags" => RefKind::Tag,
                _ => continue,
            };
            items.push(GitRef {
                kind,
                name: name.to_owned(),
            });
        }
        Ok(items)
    }

    pub(super) fn compare_branches_snapshot(
        &self,
        from: &GitRef,
        to: &GitRef,
    ) -> CoreResult<Snapshot> {
        let from_id = self.resolve_reference(from)?;
        let to_id = self.resolve_reference(to)?;
        let range = format!("{to_id}..{from_id}");
        let raw = self.git(&[
            "log",
            "--no-show-signature",
            "-n",
            "200",
            "--format=%H%x00%an%x00%aI%x00%s",
            "-z",
            &range,
            "--",
        ])?;
        let fields = raw.split_terminator('\0').collect::<Vec<_>>();
        let (records, tail) = fields.as_chunks::<4>();
        if !tail.is_empty() {
            return Err(invalid("Malformed Git log"));
        }
        let commits = records
            .iter()
            .map(|[id, author, date, message]| Commit {
                id: (*id).into(),
                author: (*author).into(),
                date: (*date).into(),
                message: (*message).into(),
            })
            .collect();
        let diff = format!("{to_id}...{from_id}");
        let files_raw = self.git(&[
            "diff",
            "--name-status",
            "-z",
            "--no-renames",
            "--no-ext-diff",
            "--no-textconv",
            &diff,
            "--",
        ])?;
        let mut files = Vec::new();
        let mut items = files_raw.split_terminator('\0');
        while let Some(code) = items.next() {
            let status = match code.trim() {
                "A" => ChangeKind::Added,
                "M" | "T" => ChangeKind::Modified,
                "D" => ChangeKind::Deleted,
                _ => return Err(invalid("Unexpected branch comparison status")),
            };
            let path = items
                .next()
                .filter(|s| valid_path(s))
                .ok_or_else(|| invalid("Unsupported branch comparison path"))?;
            files.push(VcsChange {
                path: path.into(),
                status,
                staged: false,
                previous: None,
                message: String::new(),
            });
        }
        Ok(Snapshot::CompareBranches {
            from: from.clone(),
            to: to.clone(),
            commits,
            files,
        })
    }

    pub(super) fn compare_branches_diff(
        &self,
        from: &GitRef,
        to: &GitRef,
        path: Option<&str>,
    ) -> CoreResult<Response> {
        let from_id = self.resolve_reference(from)?;
        let to_id = self.resolve_reference(to)?;
        let diff = format!("{to_id}...{from_id}");
        let mut args = vec![
            "diff",
            "--no-color",
            "--no-ext-diff",
            "--no-textconv",
            "--no-renames",
            &diff,
            "--",
        ];
        if let Some(path) = path {
            args.push(path);
        }
        Ok(Response::Diff {
            patch: self.git(&args)?,
        })
    }

    pub(super) fn compare_working_tree(&self, reference: &str) -> CoreResult<Response> {
        let hash = self.resolve(reference)?;
        let patch = self.git(&[
            "diff",
            "--no-color",
            "--no-ext-diff",
            "--no-textconv",
            "--no-renames",
            &hash,
            "--",
        ])?;
        Ok(Response::Diff { patch })
    }

    pub(super) fn graph(
        &self,
        skip: usize,
        path: Option<&str>,
        branch: Option<&GitRef>,
        filter: &open_deveco_core::plugin::vcs::LogFilter,
    ) -> CoreResult<Response> {
        let offset = skip.to_string();
        let count = (PAGE + 1).to_string();
        let search = &filter.search;
        let text = search.text.trim();
        if text.len() > 1024 || text.chars().any(char::is_control) {
            return Err(invalid("Invalid Git log search"));
        }
        let hash = (4..=64).contains(&text.len()) && text.bytes().all(|b| b.is_ascii_hexdigit());
        let resolved =
            if !text.is_empty() && (search.jump || (hash && !search.changes && !search.regex)) {
                match self.resolve(text) {
                    Ok(id) => Some(id),
                    Err(error) if search.jump => return Err(error),
                    Err(_) => None,
                }
            } else {
                None
            };
        let reference = if let Some(id) = &resolved {
            id.clone()
        } else if let Some(name) = branch {
            let namespace = match name.kind {
                RefKind::Local => "heads",
                RefKind::Remote => "remotes",
                RefKind::Tag => "tags",
            };
            let full = format!("refs/{namespace}/{}", name.name);
            self.git(&["check-ref-format", &full])?;
            full
        } else {
            "--all".into()
        };
        let mut args = vec![
            "log",
            &reference,
            "--topo-order",
            // Rewrite parent links through commits omitted by path filtering.
            "--parents",
            "--no-color",
            "--no-show-signature",
            "--decorate=short",
            "--format=%H%x00%P%x00%an%x00%aI%x00%ct%x00%D%x00%s",
            "-z",
            "--skip",
            &offset,
            "-n",
            &count,
        ];
        let author = match &filter.author {
            AuthorFilter::All => None,
            AuthorFilter::Me => {
                let email = self.run(&["config", "--get", "user.email"])?;
                if email.exit_code == Some(1) || (email.success() && email.stdout.trim().is_empty())
                {
                    return Ok(Response::Graph {
                        rows: Vec::new(),
                        more: false,
                    });
                }
                if !email.success() {
                    return Err(CoreError::ProcessFailed(email.err_summary()));
                }
                Some(format!("<{}>", email.stdout.trim()))
            }
            AuthorFilter::Text(value) => Some(value.clone()),
        };
        let author_arg;
        if let Some(author) = author {
            if author.is_empty() || author.len() > 512 || author.chars().any(char::is_control) {
                return Err(invalid("Invalid author filter"));
            }
            let author = if search.regex {
                let mut escaped = String::new();
                for c in author.chars() {
                    if r"\.*+?^$()[]{}|".contains(c) {
                        escaped.push('\\');
                    }
                    escaped.push(c);
                }
                escaped
            } else {
                author
            };
            author_arg = format!("--author={author}");
            args.push(&author_arg);
        }
        let pattern;
        if resolved.is_some() {
            args.push("--no-walk");
        } else if !text.is_empty() {
            if search.changes {
                pattern = format!("-S{text}");
                args.extend(["--no-ext-diff", "--no-textconv"]);
                if search.regex {
                    args.push("--pickaxe-regex");
                }
            } else {
                pattern = format!("--grep={text}");
            }
            args.push(&pattern);
        }
        args.push(if search.regex {
            "--extended-regexp"
        } else {
            "--fixed-strings"
        });
        if !search.match_case {
            args.push("--regexp-ignore-case");
        }
        let since;
        if let Some(days) = filter.days {
            since = format!("--since={days} days ago");
            args.push(&since);
        }
        if let Some(merges) = filter.merges {
            args.push(if merges { "--merges" } else { "--no-merges" });
        }
        args.push("--");
        args.extend(path);
        let raw = self.git(&args)?;
        let fields = raw.split_terminator('\0').collect::<Vec<_>>();
        let (records, tail) = fields.as_chunks::<7>();
        if !tail.is_empty() {
            return Err(invalid("Malformed Git log"));
        }
        let rows = records
            .iter()
            .take(PAGE)
            .map(
                |[id, parents, author, date, timestamp, refs, message]| GraphRow {
                    timestamp: timestamp.parse().unwrap_or_default(),
                    commit: Commit {
                        id: (*id).into(),
                        author: (*author).into(),
                        date: (*date).into(),
                        message: (*message).into(),
                    },
                    parents: parents
                        .split_ascii_whitespace()
                        .map(str::to_owned)
                        .collect(),
                    refs: (*refs).into(),
                },
            )
            .collect();
        Ok(Response::Graph {
            rows,
            more: records.len() > PAGE,
        })
    }

    pub(super) fn revisions(
        &self,
        id: &str,
        from: Option<&str>,
        path: Option<&str>,
        files: bool,
    ) -> CoreResult<Response> {
        for oid in std::iter::once(id).chain(from) {
            if !matches!(oid.len(), 40 | 64) || !oid.bytes().all(|b| b.is_ascii_hexdigit()) {
                return Err(invalid("Invalid Git commit ID"));
            }
        }
        let mut args = if from.is_some() {
            vec!["diff"]
        } else {
            vec![
                "show",
                "--format=",
                "--first-parent",
                "--diff-merges=first-parent",
                "--no-show-signature",
            ]
        };
        args.extend([
            "--no-color",
            "--no-ext-diff",
            "--no-textconv",
            "--no-renames",
        ]);
        if files {
            args.extend(["--name-status", "-z"]);
        }
        args.extend(from);
        args.extend([id, "--"]);
        args.extend(path);
        let raw = self.git(&args)?;
        if !files {
            return Ok(Response::Diff { patch: raw });
        }
        let mut items = vec![];
        let mut fields = raw.split_terminator('\0');
        while let Some(code) = fields.next() {
            let status = match code.trim() {
                "A" => ChangeKind::Added,
                "M" | "T" => ChangeKind::Modified,
                "D" => ChangeKind::Deleted,
                _ => return Err(invalid("Unexpected revision status")),
            };
            let path = fields
                .next()
                .filter(|s| valid_path(s))
                .ok_or_else(|| invalid("Unsupported revision path"))?;
            items.push(VcsChange {
                path: path.into(),
                status,
                staged: false,
                previous: None,
                message: String::new(),
            });
        }
        Ok(Response::CommitFiles { files: items })
    }
}
