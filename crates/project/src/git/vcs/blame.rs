//! Only source text, commit ID, author name, summary and commit timing are
//! exported. In particular, never forward author emails or filesystem
//! metadata to Wasm.
use super::*;
use open_deveco_core::plugin::vcs::{
    AnnotateMovement, AnnotateOptions, AnnotatedRevision, BlameLine,
};

fn blame_args<'a>(
    path: &'a str,
    revision: Option<&'a str>,
    buffer: bool,
    options: &'a AnnotateOptions,
) -> Vec<&'a str> {
    let mut args = vec!["blame", "--line-porcelain", "--no-textconv"];
    if options.ignore_whitespace {
        args.push("-w");
    }
    match options.movement {
        AnnotateMovement::None => {}
        AnnotateMovement::WithinFile => args.push("-M"),
        AnnotateMovement::AcrossFiles => args.extend(["-M", "-C"]),
    }
    if buffer {
        args.extend(["--contents", "-"]);
    }
    if let Some(revision) = revision {
        args.push(revision);
    }
    args.extend(["--", path]);
    args
}

impl Repository<'_> {
    pub(super) fn blame(&self, path: &str) -> CoreResult<Vec<BlameLine>> {
        self.blame_with(path, None, None, &AnnotateOptions::default())
    }

    pub(super) fn blame_with(
        &self,
        path: &str,
        revision: Option<&str>,
        buffer: Option<&str>,
        options: &AnnotateOptions,
    ) -> CoreResult<Vec<BlameLine>> {
        let args = blame_args(path, revision, buffer.is_some(), options);
        let data = match buffer {
            Some(text) => self.with_input(&args, text)?,
            None => self.git(&args)?,
        };
        Self::parse_blame(&data)
    }

    pub(super) fn parse_blame(data: &str) -> CoreResult<Vec<BlameLine>> {
        if data.contains('\0') {
            return Err(invalid("Cannot annotate binary content"));
        }
        let mut records = data.lines();
        let mut result = Vec::new();
        while let Some(header) = records.next() {
            let mut fields = header.split_whitespace();
            let commit = fields
                .next()
                .filter(|id| {
                    matches!(id.len(), 40 | 64) && id.bytes().all(|b| b.is_ascii_hexdigit())
                })
                .ok_or_else(|| invalid("Invalid blame object ID"))?;
            let line = fields
                .nth(1)
                .and_then(|n| n.parse::<u32>().ok())
                .ok_or_else(|| invalid("Invalid blame line"))?;
            if line as usize != result.len() + 1 || result.len() >= 4096 {
                return Err(invalid("Invalid or excessive blame output"));
            }
            let mut author = String::new();
            let mut summary = String::new();
            let mut timestamp = 0;
            let mut commit_timestamp = 0;
            let mut previous = None;
            let mut previous_path = None;
            let mut filename = String::new();
            let text = loop {
                let next = records
                    .next()
                    .ok_or_else(|| invalid("Truncated blame record"))?;
                if let Some(text) = next.strip_prefix('\t') {
                    break text.to_owned();
                }
                if let Some(value) = next.strip_prefix("author ") {
                    author = value.to_owned();
                } else if let Some(value) = next.strip_prefix("summary ") {
                    summary = value.to_owned();
                } else if let Some(value) = next.strip_prefix("author-time ") {
                    timestamp = value
                        .parse()
                        .map_err(|_| invalid("Invalid blame author time"))?;
                } else if let Some(value) = next.strip_prefix("committer-time ") {
                    commit_timestamp = value
                        .parse()
                        .map_err(|_| invalid("Invalid blame commit time"))?;
                } else if let Some(value) = next.strip_prefix("previous ") {
                    let (id, path) = value
                        .split_once(' ')
                        .ok_or_else(|| invalid("Invalid previous blame revision"))?;
                    if !matches!(id.len(), 40 | 64) || !id.bytes().all(|b| b.is_ascii_hexdigit()) {
                        return Err(invalid("Invalid previous blame object ID"));
                    }
                    if !path.is_empty() {
                        previous = Some(id.to_owned());
                        previous_path = Some(path.to_owned());
                    }
                } else if let Some(value) = next.strip_prefix("filename ") {
                    filename = value.to_owned();
                }
            };
            result.push(BlameLine {
                line,
                commit: commit.into(),
                author,
                summary,
                text,
                timestamp,
                commit_timestamp,
                previous,
                previous_path,
                filename,
            });
        }
        Ok(result)
    }
}

pub(crate) fn annotate_revision(
    workspace: &Path,
    path: &str,
    revision: &str,
    options: &AnnotateOptions,
) -> CoreResult<AnnotatedRevision> {
    if !matches!(revision.len(), 40 | 64) || !revision.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(invalid("Invalid Git commit ID"));
    }
    let root = repository_root(workspace)?;
    let repo = Repository(&root);
    repo.check_path(path)?;
    let content = repo.git(&["show", &format!("{revision}:{path}")])?;
    if content.len() > MAX_BYTES || content.contains('\0') {
        return Err(invalid("Select a text buffer of at most 1 MiB"));
    }
    let lines = repo.blame_with(path, Some(revision), None, options)?;
    Ok(AnnotatedRevision {
        path: path.into(),
        revision: revision.into(),
        content,
        lines,
    })
}
