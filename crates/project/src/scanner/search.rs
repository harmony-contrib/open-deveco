use super::{
    changes::{Change, commit, invalid, io},
    files::should_skip_entry,
};
use globset::{GlobBuilder, GlobSet, GlobSetBuilder};
use open_deveco_core::{
    CoreResult, LexicalRanges, ProjectService, SearchLexicalScope, SyntaxService,
    WorkspaceFilePreview, WorkspaceReplacePreview as Preview, WorkspaceReplaceReport,
    WorkspaceReplaceRequest as Request, WorkspaceSearchMatch as Hit,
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

fn document_lexical_ranges(
    syntax: Option<&dyn SyntaxService>,
    path: &Path,
    text: &str,
    scope: SearchLexicalScope,
) -> CoreResult<Option<LexicalRanges>> {
    if !scope.requires_lexical_ranges() {
        return Ok(None);
    }
    let Some(syntax) = syntax else {
        return Ok(None);
    };
    syntax.lexical_ranges(path, text)
}

fn scope_includes(
    scope: SearchLexicalScope,
    ranges: Option<&LexicalRanges>,
    matched: std::ops::Range<usize>,
) -> bool {
    if !scope.requires_lexical_ranges() {
        return true;
    }
    // Files without language support have no known comments or strings and
    // are treated as plain code for every scope filter.
    let (in_comments, in_strings) =
        ranges.map_or((false, false), |ranges| ranges.classify(matched));
    scope.matches(in_comments, in_strings)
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
    if let Some(scope) = &options.scope {
        if scope.is_empty() {
            return Ok(Vec::new());
        }
        if scope.iter().any(|p| {
            p.components()
                .any(|c| !matches!(c, std::path::Component::Normal(_)))
        }) {
            return Err(invalid("Scope paths must be relative to the project"));
        }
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
        if options.scope.as_ref().is_some_and(|scope| {
            if options.direct_children {
                !relative
                    .parent()
                    .is_some_and(|parent| scope.contains(parent))
            } else {
                !relative.ancestors().any(|part| scope.contains(part))
            }
        }) || relative.to_str().is_none()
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

// The editor treats the initial BOM as encoding metadata. Keep a slice of
// the original bytes so regex capture ranges remain valid for replacement.
fn body(text: &str) -> &str {
    text.strip_prefix('\u{feff}').unwrap_or(text)
}

fn snippet(text: &str, at: usize) -> String {
    let left = &text[..at];
    let from = left
        .char_indices()
        .rev()
        .take(55)
        .take_while(|(_, c)| !matches!(c, '\r' | '\n'))
        .last()
        .map_or(at, |(i, _)| i);
    let mut s: String = text[from..]
        .chars()
        .take_while(|c| !matches!(c, '\r' | '\n'))
        .take(160)
        .collect();
    if text[from + s.len()..].starts_with(|c| !matches!(c, '\r' | '\n')) {
        s.push_str("...");
    }
    if from > 0 && !text[..from].ends_with(['\r', '\n']) {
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
    fn advance(&mut self, text: &str, at: usize) {
        // Count a CRLF pair only at its LF, even when a regex match splits
        // the pair across two calls. Lone CR and LF both terminate a line.
        for (index, c) in text[self.offset..at].char_indices() {
            match c {
                '\r' if text.as_bytes().get(self.offset + index + 1) == Some(&b'\n') => {}
                '\r' | '\n' => {
                    self.line += 1;
                    self.column = 0;
                }
                _ => self.column += c.len_utf16() as u32,
            }
        }
        self.offset = at;
    }

    fn hit(&mut self, root: &Path, path: &Path, text: &str, at: usize) -> Hit {
        self.advance(text, at);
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

/// Resolve on demand. Keeping the full source line in every hit would
/// duplicate a whole 2 MiB line for every match in a generated file.
pub(crate) fn matched_line(
    root: &Path,
    options: &Options,
    hit: &Hit,
    buffer: Option<&str>,
    syntax: Option<&dyn SyntaxService>,
) -> CoreResult<Option<String>> {
    let root = root.canonicalize().map_err(io)?;
    let path = &hit.full_path;
    if options.query.is_empty()
        || !path.starts_with(&root)
        || root.join(&hit.relative_path) != *path
        || path
            .ancestors()
            .take_while(|p| *p != root)
            .any(Path::is_symlink)
        || path
            .components()
            .any(|p| p == std::path::Component::ParentDir)
    {
        return Ok(None);
    }
    let disk;
    let text = if let Some(content) = buffer {
        if content.len() > MAX_SEARCH_FILE_BYTES as usize || content.contains('\0') {
            return Ok(None);
        }
        content
    } else {
        if !path.try_exists().map_err(io)? {
            return Ok(None);
        }
        let Some(content) = read(path)? else {
            return Ok(None);
        };
        disk = content;
        &disk
    };
    let text = body(text);
    let ranges = document_lexical_ranges(syntax, path, text, options.lexical_scope)?;
    let mut position = Position::default();
    for m in pattern(options)?.find_iter(text) {
        if !scope_includes(options.lexical_scope, ranges.as_ref(), m.start()..m.end()) {
            continue;
        }
        let at = m.start();
        position.advance(text, at);
        let current = (position.line + 1, position.column + 1);
        if current < (hit.line, hit.column) {
            continue;
        }
        if current != (hit.line, hit.column) || snippet(text, at) != hit.preview {
            return Ok(None);
        }
        let start = text[..at].rfind(['\r', '\n']).map_or(0, |i| i + 1);
        let end = text[at..].find(['\r', '\n']).map_or(text.len(), |i| i + at);
        return Ok(Some(text[start..end].to_owned()));
    }
    Ok(None)
}

pub(crate) fn search(
    root: &Path,
    options: &Options,
    syntax: Option<&dyn SyntaxService>,
) -> CoreResult<Vec<Hit>> {
    with_buffers(root, options, &Default::default(), syntax)
}

pub(crate) fn with_buffers(
    root: &Path,
    options: &Options,
    buffers: &std::collections::BTreeMap<PathBuf, String>,
    syntax: Option<&dyn SyntaxService>,
) -> CoreResult<Vec<Hit>> {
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
                    let text = if let Some(buffer) = buffers.get(path) {
                        if buffer.len() > MAX_SEARCH_FILE_BYTES as usize || buffer.contains('\0') {
                            continue;
                        }
                        std::borrow::Cow::Borrowed(buffer.as_str())
                    } else {
                        let Some(text) = read(path)? else { continue };
                        std::borrow::Cow::Owned(text)
                    };
                    let text = body(&text);
                    let ranges =
                        document_lexical_ranges(syntax, path, text, options.lexical_scope)?;
                    let mut position = Position::default();
                    for m in matcher.find_iter(text) {
                        if !scope_includes(
                            options.lexical_scope,
                            ranges.as_ref(),
                            m.start()..m.end(),
                        ) {
                            continue;
                        }
                        rows.push(position.hit(root, path, text, m.start()));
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

fn plan(
    root: &Path,
    request: &Request,
    apply: bool,
    syntax: Option<&dyn SyntaxService>,
) -> CoreResult<(Preview, Vec<Change>)> {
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
        let source = body(&text);
        let prefix = text.len() - source.len();
        let ranges = document_lexical_ranges(syntax, &path, source, options.lexical_scope)?;
        let mut next = String::from(&text[..prefix]);
        let mut last = 0;
        let mut count = 0;
        let mut first = None;
        let mut position = Position::default();
        for caps in matcher.captures_iter(source) {
            let m = caps.get(0).expect("complete capture");
            if !scope_includes(options.lexical_scope, ranges.as_ref(), m.start()..m.end()) {
                continue;
            }
            if let Some(selected) = &request.selection
                && position.hit(root, &path, source, m.start()) != *selected
            {
                continue;
            }
            next.push_str(&source[last..m.start()]);
            first.get_or_insert_with(|| position.hit(root, &path, source, m.start()));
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
        next.push_str(&source[last..]);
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
            after: snippet(&next[prefix..], position.offset),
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

pub(crate) fn preview(
    root: &Path,
    request: &Request,
    syntax: Option<&dyn SyntaxService>,
) -> CoreResult<Preview> {
    plan(&root.canonicalize().map_err(io)?, request, false, syntax).map(|(preview, _)| preview)
}
pub(crate) fn replace(
    service: &dyn ProjectService,
    root: &Path,
    request: &Request,
    preview: &Preview,
    syntax: Option<&dyn SyntaxService>,
) -> CoreResult<WorkspaceReplaceReport> {
    let root = root.canonicalize().map_err(io)?;
    let (current, changes) = plan(&root, request, true, syntax)?;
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

#[cfg(test)]
mod scoped_tests {
    use super::*;
    use std::collections::BTreeSet;
    #[test]
    fn pending_buffer_replaces_disk_matches_but_cannot_bypass_scope() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let file = root.join("Page.ets");
        fs::write(&file, "item on disk").unwrap();
        let options = Options {
            query: "item".into(),
            ..Default::default()
        };
        let mut buffers = std::collections::BTreeMap::from([
            (file.clone(), "no matches".to_string()),
            (root.join("missing.ets"), "item".to_string()),
        ]);
        assert!(
            with_buffers(&root, &options, &buffers, None)
                .unwrap()
                .is_empty()
        );
        buffers.insert(file.clone(), "Hello\n🌳 item updated".into());
        let result = with_buffers(&root, &options, &buffers, None).unwrap();
        assert_eq!(result.len(), 1);
        assert_eq!((result[0].line, result[0].column), (2, 4));
        assert_eq!(result[0].preview, "🌳 item updated");
        assert_eq!(fs::read_to_string(file).unwrap(), "item on disk");
    }

    #[test]
    fn scopes_match_path_components_and_replace_all_is_independent_of_the_page() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        for name in ["entry/pages", "entry2", "shared"] {
            fs::create_dir_all(root.join(name)).unwrap();
        }
        fs::write(root.join("entry/Index.ets"), "item\n".repeat(1101)).unwrap();
        for path in [
            "entry/pages/Page.ets",
            "entry2/Other.ets",
            "shared/Index.ets",
        ] {
            fs::write(root.join(path), "item").unwrap();
        }
        let mut opts = Options {
            query: "item".into(),
            scope: Some(BTreeSet::from(["entry".into()])),
            ..Default::default()
        };
        let first = search(&root, &opts, None).unwrap();
        assert!(first.len() > 200);
        assert_eq!(first.len(), opts.limit);
        opts.limit = 2001;
        let all = search(&root, &opts, None).unwrap();
        assert_eq!(all.len(), 1102);
        assert!(all.iter().all(|m| m.relative_path.starts_with("entry/")));
        opts.direct_children = true;
        assert_eq!(search(&root, &opts, None).unwrap().len(), 1101);
        opts.limit = 2;
        let request = Request {
            options: opts.clone(),
            replacement: "value".into(),
            selection: None,
        };
        let plan = preview(&root, &request, None).unwrap();
        assert_eq!(plan.occurrences, 1101);
        let manager = crate::ProjectManager::with_db_path(root.join("local.db"));
        assert_eq!(
            replace(&manager, &root, &request, &plan, None)
                .unwrap()
                .replacements,
            1101
        );
        for path in [
            "entry/pages/Page.ets",
            "entry2/Other.ets",
            "shared/Index.ets",
        ] {
            assert_eq!(fs::read_to_string(root.join(path)).unwrap(), "item");
        }
        opts.direct_children = false;
        opts.scope = Some(BTreeSet::new());
        assert!(search(&root, &opts, None).unwrap().is_empty());
        opts.scope = Some(BTreeSet::from(["../shared".into()]));
        assert!(search(&root, &opts, None).is_err());
        opts.scope = Some(BTreeSet::from(["shared/Index.ets".into()]));
        assert_eq!(
            search(&root, &opts, None).unwrap()[0].relative_path,
            "shared/Index.ets"
        );
    }
}
