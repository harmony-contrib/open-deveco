use super::{
    changes::{Change, commit, invalid, io},
    files::should_skip_entry,
};
use globset::{GlobBuilder, GlobSet, GlobSetBuilder};
use open_deveco_core::{
    CoreResult, ProjectService, WorkspaceFilePreview, WorkspaceReplacePreview as Preview,
    WorkspaceReplaceReport, WorkspaceReplaceRequest as Request, WorkspaceSearchMatch as Hit,
    WorkspaceSearchOptions as Options,
};
use regex::{Regex, RegexBuilder};
use sha2::{Digest, Sha256};
use std::{
    fs,
    path::{Path, PathBuf},
};

const MAX_SEARCH_FILE_BYTES: u64 = 2 * 1024 * 1024;

fn globs(patterns: &[String]) -> CoreResult<GlobSet> {
    let mut set = GlobSetBuilder::new();
    for pattern in patterns.iter().map(|s| s.trim()).filter(|s| !s.is_empty()) {
        let glob = if pattern.contains('/') {
            pattern
                .trim_start_matches("./")
                .trim_start_matches('/')
                .to_owned()
        } else {
            format!("**/{pattern}")
        };
        set.add(
            GlobBuilder::new(&glob)
                .literal_separator(true)
                .build()
                .map_err(invalid)?,
        );
    }
    set.build().map_err(invalid)
}

fn pattern(options: &Options) -> CoreResult<Regex> {
    let mut query = if options.use_regex {
        options.query.clone()
    } else {
        regex::escape(&options.query)
    };
    if options.whole_word {
        query = format!(r"\b(?:{query})\b");
    }
    RegexBuilder::new(&query)
        .case_insensitive(!options.case_sensitive)
        .multi_line(true)
        .crlf(true)
        .build()
        .map_err(invalid)
}

pub(super) fn paths(root: &Path, options: &Options) -> CoreResult<Vec<PathBuf>> {
    if !root.is_dir() {
        return Err(invalid("Expected a project directory"));
    }
    let includes = globs(&options.include_globs)?;
    let excludes = globs(&options.exclude_globs)?;
    let walker = ignore::WalkBuilder::new(root)
        .standard_filters(false)
        .require_git(false)
        .git_ignore(options.respect_gitignore)
        .git_exclude(options.respect_gitignore)
        .follow_links(false)
        .filter_entry(|entry| {
            let Some(kind) = entry.file_type() else {
                return false;
            };
            entry.depth() == 0
                || (!kind.is_symlink()
                    && !should_skip_entry(&entry.file_name().to_string_lossy(), kind.is_dir()))
        })
        .build();
    let mut found = Vec::new();
    for entry in walker {
        let entry = entry.map_err(io)?;
        if !entry.file_type().is_some_and(|ty| ty.is_file())
            || is_likely_binary_extension(entry.path())
        {
            continue;
        }
        let relative = entry.path().strip_prefix(root).map_err(invalid)?;
        if relative.to_str().is_none()
            || (!includes.is_empty() && !includes.is_match(relative))
            || excludes.is_match(relative)
        {
            continue;
        }
        found.push(entry.into_path());
    }
    found.sort_unstable();
    Ok(found)
}

pub(super) fn read(path: &Path) -> CoreResult<Option<String>> {
    let meta = path.symlink_metadata().map_err(io)?;
    if !meta.is_file() || meta.len() == 0 || meta.len() > MAX_SEARCH_FILE_BYTES {
        return Ok(None);
    }
    let bytes = fs::read(path).map_err(io)?;
    if bytes.contains(&0) {
        return Ok(None);
    }
    Ok(String::from_utf8(bytes).ok())
}

fn snippet(text: &str, at: usize) -> String {
    let left = &text[..at];
    let from = left
        .char_indices()
        .rev()
        .take(55)
        .take_while(|(_, c)| *c != '\n')
        .last()
        .map_or(at, |(i, _)| i);
    let mut s: String = text[from..]
        .chars()
        .take_while(|c| *c != '\n')
        .take(160)
        .collect();
    if text[from + s.len()..].starts_with(|c| c != '\n') {
        s.push_str("...");
    }
    if from > 0 && !text[..from].ends_with('\n') {
        s.insert_str(0, "...");
    }
    s.trim().to_owned()
}

#[derive(Default)]
struct Position {
    offset: usize,
    line: u32,
    column: u32,
}
impl Position {
    fn hit(&mut self, root: &Path, path: &Path, text: &str, at: usize) -> Hit {
        let gap = &text[self.offset..at];
        self.line += gap.bytes().filter(|b| *b == b'\n').count() as u32;
        if let Some((_, tail)) = gap.rsplit_once('\n') {
            self.column = tail.encode_utf16().count() as u32;
        } else {
            self.column += gap.encode_utf16().count() as u32;
        }
        self.offset = at;
        Hit {
            relative_path: path
                .strip_prefix(root)
                .expect("scanned root")
                .to_string_lossy()
                .replace('\\', "/"),
            full_path: path.into(),
            line: self.line + 1,
            column: self.column + 1,
            preview: snippet(text, at),
        }
    }
}

pub(crate) fn search(root: &Path, options: &Options) -> CoreResult<Vec<Hit>> {
    if options.query.is_empty() || options.limit == 0 {
        return Ok(vec![]);
    }
    let root = root.canonicalize().map_err(io)?;
    let regex = pattern(options)?;
    let files = paths(&root, options)?;
    // Bound parallel disk reads. Each ordered shard keeps at most the display limit.
    let mut results = Vec::new();
    std::thread::scope(|scope| -> CoreResult<()> {
        let mut workers = Vec::new();
        for chunk in files.chunks(files.len().div_ceil(4).max(1)) {
            let matcher = regex.clone();
            let root = &root;
            workers.push(scope.spawn(move || -> CoreResult<Vec<Hit>> {
                let mut rows = vec![];
                for path in chunk {
                    let Some(text) = read(path)? else { continue };
                    let mut position = Position::default();
                    for m in matcher.find_iter(&text) {
                        rows.push(position.hit(root, path, &text, m.start()));
                        if rows.len() >= options.limit {
                            return Ok(rows);
                        }
                    }
                }
                Ok(rows)
            }));
        }
        for worker in workers {
            let rows = worker.join().map_err(|_| io("Search worker failed"))??;
            results.extend(rows.into_iter().take(options.limit - results.len()));
        }
        Ok(())
    })?;
    Ok(results)
}

fn plan(root: &Path, request: &Request, apply: bool) -> CoreResult<(Preview, Vec<Change>)> {
    let options = &request.options;
    if options.query.is_empty() {
        return Err(invalid("Empty search query"));
    }
    let matcher = pattern(options)?;
    let mut preview = Preview::default();
    let mut changes = vec![];
    let mut total_size = 0usize;
    for path in paths(root, options)? {
        if request
            .selection
            .as_ref()
            .is_some_and(|s| s.full_path != path)
        {
            continue;
        }
        let Some(text) = read(&path)? else { continue };
        let mut next = String::new();
        let mut last = 0;
        let mut count = 0;
        let mut first = None;
        let mut position = Position::default();
        for caps in matcher.captures_iter(&text) {
            let m = caps.get(0).expect("complete capture");
            if let Some(selected) = &request.selection
                && position.hit(root, &path, &text, m.start()) != *selected
            {
                continue;
            }
            next.push_str(&text[last..m.start()]);
            first.get_or_insert_with(|| position.hit(root, &path, &text, m.start()));
            if options.use_regex {
                caps.expand(&request.replacement, &mut next)
            } else {
                next.push_str(&request.replacement)
            }
            if next.len() > 4 * 1024 * 1024 {
                return Err(invalid("Replacement exceeds the editor file size limit"));
            }
            last = m.end();
            count += 1;
            if request.selection.is_some() {
                break;
            }
        }
        let Some(hit) = first else { continue };
        next.push_str(&text[last..]);
        if next == text {
            continue;
        }
        if next.len() > 4 * 1024 * 1024 {
            return Err(invalid("Replacement exceeds the editor file size limit"));
        }
        total_size += text.len() + next.len();
        if total_size > 128 * 1024 * 1024 {
            return Err(invalid(
                "Narrow the search to replace less than 128 MiB at once",
            ));
        }
        let mut hash = Sha256::new();
        hash.update((text.len() as u64).to_le_bytes());
        hash.update(text.as_bytes());
        hash.update(next.as_bytes());
        preview.occurrences += count;
        preview.files.push(WorkspaceFilePreview {
            relative_path: hit.relative_path,
            occurrences: count,
            before: hit.preview,
            after: snippet(&next, position.offset),
            fingerprint: hash.finalize().into(),
        });
        if apply {
            changes.push(Change {
                path,
                original: Some(text),
                next,
            });
        }
    }
    Ok((preview, changes))
}

pub(crate) fn preview(root: &Path, request: &Request) -> CoreResult<Preview> {
    plan(&root.canonicalize().map_err(io)?, request, false).map(|(preview, _)| preview)
}
pub(crate) fn replace(
    service: &dyn ProjectService,
    root: &Path,
    request: &Request,
    preview: &Preview,
) -> CoreResult<WorkspaceReplaceReport> {
    let root = root.canonicalize().map_err(io)?;
    let (current, changes) = plan(&root, request, true)?;
    if current != *preview {
        return Err(invalid(
            "Search results changed. Preview the replacement again.",
        ));
    }
    commit(service, &root, &changes, "Replace in Files")?;
    Ok(WorkspaceReplaceReport {
        changed_files: current.files.into_iter().map(|f| f.relative_path).collect(),
        replacements: current.occurrences,
    })
}
fn is_likely_binary_extension(path: &Path) -> bool {
    let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
        return false;
    };
    matches!(
        ext.to_ascii_lowercase().as_str(),
        "png"
            | "jpg"
            | "jpeg"
            | "gif"
            | "webp"
            | "bmp"
            | "ico"
            | "mp3"
            | "mp4"
            | "wav"
            | "ogg"
            | "flac"
            | "zip"
            | "tar"
            | "gz"
            | "bz2"
            | "xz"
            | "7z"
            | "rar"
            | "hap"
            | "hsp"
            | "har"
            | "app"
            | "so"
            | "a"
            | "o"
            | "obj"
            | "dll"
            | "exe"
            | "dylib"
            | "wasm"
            | "class"
            | "jar"
            | "pdf"
            | "db"
            | "sqlite"
            | "sqlite3"
            | "ttf"
            | "otf"
            | "woff"
            | "woff2"
            | "p12"
            | "cer"
            | "p7b"
            | "bin"
    )
}
