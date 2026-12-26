//! Editor ecosystem services: `.editorconfig` resolution, copyright headers,
//! TODO scanning, project spell dictionary persistence and unified diffs.
use globset::{GlobBuilder, GlobSetBuilder};
use ignore::WalkBuilder;
use imara_diff::{Algorithm, Diff, InternedInput};
use open_deveco_core::{
    CopyrightSettings, CopyrightUpdate, CoreError, CoreResult, EditorConfigOptions, EndOfLine,
    IndentStyle, TodoMatch, TodoPattern,
};
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::{
    fs,
    path::{Path, PathBuf},
};

const MAX_SCAN_FILE_BYTES: u64 = 1024 * 1024;
const SKIP_DIRS: &[&str] = &[
    ".git",
    "target",
    "node_modules",
    "oh_modules",
    "build",
    ".hvigor",
];

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
struct StoredConfig {
    copyright: CopyrightSettings,
    todos: Option<Vec<TodoPattern>>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    scopes: Vec<open_deveco_core::model::SearchScope>,
    spell_words: Vec<String>,
}

use open_deveco_core::model::SearchScope;

fn validate_scopes(root: &Path, scopes: &[SearchScope]) -> CoreResult<()> {
    let mut names = std::collections::BTreeSet::new();
    if root.as_os_str().is_empty()
        || root.join(".opendeveco").is_symlink()
        || config_path(root).is_symlink()
        || scopes.iter().any(|s| {
            s.name.trim().is_empty()
                || !names.insert(s.name.trim().to_lowercase())
                || s.paths.iter().any(|p| {
                    p.as_os_str().is_empty()
                        || p.components()
                            .any(|c| !matches!(c, std::path::Component::Normal(_)))
                })
        })
    {
        return Err(CoreError::InvalidInput(
            "Invalid shared search scope".into(),
        ));
    }
    Ok(())
}
pub(crate) fn shared_scopes(root: &Path) -> CoreResult<Vec<SearchScope>> {
    validate_scopes(root, &[])?;
    let scopes = read_config(root)?.scopes;
    validate_scopes(root, &scopes)?;
    Ok(scopes)
}
pub(crate) fn save_shared_scopes(
    root: &Path,
    before: &[SearchScope],
    next: &[SearchScope],
) -> CoreResult<()> {
    validate_scopes(root, next)?;
    let mut config = read_config(root)?;
    if config.scopes != before {
        return Err(CoreError::InvalidInput(
            "Shared scopes changed on disk".into(),
        ));
    }
    config.scopes = next.to_owned();
    write_config(root, &config)
}

fn config_path(root: &Path) -> PathBuf {
    root.join(".opendeveco").join("editor-support.json")
}

fn read_config(root: &Path) -> CoreResult<StoredConfig> {
    let path = config_path(root);
    let raw = match fs::read_to_string(&path) {
        Ok(raw) => raw,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(StoredConfig::default()),
        Err(e) => return Err(CoreError::Internal(format!("{}: {e}", path.display()))),
    };
    serde_json::from_str(&raw)
        .map_err(|e| CoreError::InvalidInput(format!("{}: {e}", path.display())))
}

fn write_config(root: &Path, config: &StoredConfig) -> CoreResult<()> {
    let path = config_path(root);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| CoreError::Internal(e.to_string()))?;
    }
    let json =
        serde_json::to_string_pretty(config).map_err(|e| CoreError::Internal(e.to_string()))?;
    use std::io::Write;
    let fail = |e: std::io::Error| CoreError::Internal(format!("{}: {e}", path.display()));
    let mut temp = tempfile::NamedTempFile::new_in(path.parent().unwrap()).map_err(fail)?;
    temp.write_all(json.as_bytes()).map_err(fail)?;
    temp.persist(&path).map_err(|e| fail(e.error))?;
    Ok(())
}

// ---------------------------------------------------------------------------
// EditorConfig
// ---------------------------------------------------------------------------

/// Resolve effective `.editorconfig` properties for `file` under `root`.
/// Walks upward from `file.parent()` to `root` and stops at `root = true`.
pub fn resolve_editorconfig(root: &Path, file: &Path) -> EditorConfigOptions {
    let mut dirs = Vec::new();
    let mut current = file.parent();
    while let Some(dir) = current {
        dirs.push(dir.to_path_buf());
        if dir == root {
            break;
        }
        current = dir.parent();
    }
    // Parse nearest-first to discover `root = true`, then apply outermost-first.
    let mut configs = Vec::new();
    for dir in dirs {
        let candidate = dir.join(".editorconfig");
        if let Ok(text) = fs::read_to_string(&candidate) {
            let parsed = parse_editorconfig(&text);
            let stop = parsed.is_root;
            configs.push((dir, parsed));
            if stop {
                break;
            }
        }
    }
    configs.reverse();

    let mut effective = EditorConfigOptions::default();
    let mut pending_indent_tab = false;
    for (dir, parsed) in configs {
        let rel = file
            .strip_prefix(&dir)
            .unwrap_or(file)
            .to_string_lossy()
            .replace('\\', "/");
        let file_name = file
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default();
        for section in parsed.sections {
            if !section_matches(&section.pattern, &rel, file_name) {
                continue;
            }
            for (key, value) in section.pairs {
                match key.as_str() {
                    "indent_style" => match value.as_str() {
                        "tab" => effective.indent_style = Some(IndentStyle::Tab),
                        "space" => effective.indent_style = Some(IndentStyle::Space),
                        _ => {}
                    },
                    "indent_size" => {
                        if value == "tab" {
                            pending_indent_tab = true;
                            effective.indent_size = effective.tab_width;
                        } else if let Ok(n) = value.parse::<u32>() {
                            pending_indent_tab = false;
                            effective.indent_size = Some(n.clamp(1, 16));
                        }
                    }
                    "tab_width" => {
                        if let Ok(n) = value.parse::<u32>() {
                            effective.tab_width = Some(n.clamp(1, 16));
                        }
                    }
                    "end_of_line" => match value.as_str() {
                        "lf" => effective.end_of_line = Some(EndOfLine::Lf),
                        "crlf" => effective.end_of_line = Some(EndOfLine::Crlf),
                        "cr" => effective.end_of_line = Some(EndOfLine::Cr),
                        _ => {}
                    },
                    "charset" => {
                        if !value.is_empty() && value != "unset" {
                            effective.charset = Some(value);
                        }
                    }
                    "trim_trailing_whitespace" => match value.as_str() {
                        "true" => effective.trim_trailing_whitespace = Some(true),
                        "false" => effective.trim_trailing_whitespace = Some(false),
                        _ => {}
                    },
                    "insert_final_newline" => match value.as_str() {
                        "true" => effective.insert_final_newline = Some(true),
                        "false" => effective.insert_final_newline = Some(false),
                        _ => {}
                    },
                    "max_line_length" => {
                        if value == "off" {
                            effective.max_line_length = None;
                        } else if let Ok(n) = value.parse::<u32>() {
                            effective.max_line_length = Some(n);
                        }
                    }
                    _ => {}
                }
            }
        }
    }
    if pending_indent_tab
        || (effective.indent_style == Some(IndentStyle::Tab) && effective.indent_size.is_none())
    {
        effective.indent_size = effective.tab_width;
    }
    if effective.tab_width.is_none() && effective.indent_size.is_some() {
        effective.tab_width = effective.indent_size;
    }
    effective
}

struct ParsedEditorConfig {
    is_root: bool,
    sections: Vec<EditorConfigSection>,
}

struct EditorConfigSection {
    pattern: String,
    pairs: Vec<(String, String)>,
}

fn parse_editorconfig(text: &str) -> ParsedEditorConfig {
    let mut is_root = false;
    let mut sections: Vec<EditorConfigSection> = Vec::new();
    let mut current: Option<EditorConfigSection> = None;

    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
            continue;
        }
        if let Some(inner) = line.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
            if let Some(sec) = current.take() {
                sections.push(sec);
            }
            current = Some(EditorConfigSection {
                pattern: inner.trim().to_owned(),
                pairs: Vec::new(),
            });
            continue;
        }
        let Some((k, v)) = line.split_once('=').or_else(|| line.split_once(':')) else {
            continue;
        };
        let key = k.trim().to_ascii_lowercase();
        let value = v.trim().to_ascii_lowercase();
        if let Some(sec) = current.as_mut() {
            sec.pairs.push((key, value));
        } else if key == "root" && value == "true" {
            is_root = true;
        }
    }
    if let Some(sec) = current {
        sections.push(sec);
    }
    ParsedEditorConfig { is_root, sections }
}

fn expand_numeric_ranges(pattern: &str) -> Vec<String> {
    let re = Regex::new(r"\{(-?\d+)\.\.(-?\d+)\}").expect("valid range regex");
    let Some(caps) = re.captures(pattern) else {
        return vec![pattern.to_owned()];
    };
    let (Ok(start), Ok(end)) = (caps[1].parse::<i64>(), caps[2].parse::<i64>()) else {
        return vec![pattern.to_owned()];
    };
    if (end - start).unsigned_abs() > 64 {
        return vec![pattern.to_owned()];
    }
    let full = caps.get(0).unwrap();
    let mut out = Vec::new();
    let range: Vec<i64> = if start <= end {
        (start..=end).collect()
    } else {
        (end..=start).rev().collect()
    };
    for n in range {
        let replaced = format!("{}{n}{}", &pattern[..full.start()], &pattern[full.end()..]);
        out.extend(expand_numeric_ranges(&replaced));
    }
    out
}

fn section_matches(pattern: &str, rel_path: &str, file_name: &str) -> bool {
    let patterns = expand_numeric_ranges(pattern);
    for pat in patterns {
        let has_slash = pat.contains('/');
        let normalized = if has_slash {
            pat.trim_start_matches('/').to_owned()
        } else {
            pat.clone()
        };
        let target = if has_slash { rel_path } else { file_name };
        let Ok(glob) = GlobBuilder::new(&normalized)
            .literal_separator(false)
            .build()
        else {
            continue;
        };
        if glob.compile_matcher().is_match(target) {
            return true;
        }
    }
    false
}

// ---------------------------------------------------------------------------
// Copyright headers
// ---------------------------------------------------------------------------

pub fn load_copyright(root: &Path) -> CoreResult<CopyrightSettings> {
    Ok(read_config(root)?.copyright)
}

pub fn save_copyright(root: &Path, settings: &CopyrightSettings) -> CoreResult<()> {
    let mut cfg = read_config(root)?;
    cfg.copyright = settings.clone();
    write_config(root, &cfg)
}

fn expand_copyright_template(
    settings: &CopyrightSettings,
    project_name: &str,
    year: u32,
) -> String {
    settings
        .template
        .replace("{year}", &year.to_string())
        .replace("{author}", &settings.author)
        .replace("{project}", project_name)
}

fn wrap_comment(path: &Path, body: &str) -> Option<String> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();
    let lines: Vec<&str> = body.lines().collect();
    if lines.is_empty() {
        return None;
    }
    let wrapped = match ext.as_str() {
        "ets" | "ts" | "tsx" | "mts" | "cts" | "js" | "jsx" | "mjs" | "cjs" | "rs" | "c" | "h"
        | "cpp" | "cc" | "cxx" | "hpp" | "hh" | "hxx" | "java" | "go" | "cj" | "json5"
        | "jsonc" => lines
            .into_iter()
            .map(|l| {
                if l.is_empty() {
                    "//".to_owned()
                } else {
                    format!("// {l}")
                }
            })
            .collect::<Vec<_>>()
            .join("\n"),
        "css" => {
            if lines.len() == 1 {
                format!("/* {} */", lines[0])
            } else {
                let mut out = vec!["/*".to_owned()];
                out.extend(lines.into_iter().map(|l| format!(" * {l}")));
                out.push(" */".to_owned());
                out.join("\n")
            }
        }
        "py" | "sh" | "bash" | "yaml" | "yml" | "toml" | "cmake" => lines
            .into_iter()
            .map(|l| {
                if l.is_empty() {
                    "#".to_owned()
                } else {
                    format!("# {l}")
                }
            })
            .collect::<Vec<_>>()
            .join("\n"),
        "html" | "htm" | "hml" | "xml" | "md" | "markdown" => {
            if lines.len() == 1 {
                format!("<!-- {} -->", lines[0])
            } else {
                let mut out = vec!["<!--".to_owned()];
                out.extend(lines.into_iter().map(|l| l.to_owned()));
                out.push("-->".to_owned());
                out.join("\n")
            }
        }
        _ => return None,
    };
    Some(format!("{wrapped}\n\n"))
}

pub fn format_copyright_header(
    path: &Path,
    settings: &CopyrightSettings,
    project_name: &str,
    year: u32,
) -> Option<String> {
    if !settings.enabled || settings.template.trim().is_empty() {
        return None;
    }
    let body = expand_copyright_template(settings, project_name, year);
    wrap_comment(path, &body)
}

fn scope_matcher(scope: &[String]) -> Option<globset::GlobSet> {
    if scope.is_empty() {
        return None;
    }
    let mut builder = GlobSetBuilder::new();
    for raw in scope {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Ok(glob) = GlobBuilder::new(trimmed).build() {
            builder.add(glob);
        }
    }
    builder.build().ok()
}

fn refresh_copyright_year(content: &str, year: u32) -> Option<String> {
    let re = Regex::new(r"(?i)(copyright\s+(?:\(c\)\s+|©\s*)?)(\d{4})(?:\s*[-–]\s*(\d{4}))?")
        .expect("valid copyright regex");
    let head_len = content
        .lines()
        .take(20)
        .map(|l| l.len() + 1)
        .sum::<usize>()
        .min(content.len());
    let head = &content[..head_len];
    let caps = re.captures(head)?;
    let start_year: u32 = caps[2].parse().ok()?;
    let end_year: u32 = caps
        .get(3)
        .and_then(|m| m.as_str().parse().ok())
        .unwrap_or(start_year);
    if end_year >= year {
        return None;
    }
    let replacement = if start_year == year {
        format!("{}{year}", &caps[1])
    } else {
        format!("{}{start_year}-{year}", &caps[1])
    };
    let full = caps.get(0).unwrap();
    let mut updated = String::with_capacity(content.len() + 8);
    updated.push_str(&content[..full.start()]);
    updated.push_str(&replacement);
    updated.push_str(&content[full.end()..]);
    Some(updated)
}

pub fn update_copyright_headers(
    root: &Path,
    settings: &CopyrightSettings,
    year: u32,
) -> CoreResult<CopyrightUpdate> {
    let matcher = scope_matcher(&settings.scope);
    let mut updated = Vec::new();
    let walker = WalkBuilder::new(root)
        .hidden(false)
        .filter_entry(|entry| {
            if entry.file_type().is_some_and(|ft| ft.is_dir()) {
                let name = entry.file_name().to_string_lossy();
                return !SKIP_DIRS.contains(&name.as_ref());
            }
            true
        })
        .build();
    for entry in walker.flatten() {
        if !entry.file_type().is_some_and(|ft| ft.is_file()) {
            continue;
        }
        let path = entry.path();
        if let Some(m) = matcher.as_ref() {
            let rel = path.strip_prefix(root).unwrap_or(path);
            if !m.is_match(rel) {
                continue;
            }
        }
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        if meta.len() > MAX_SCAN_FILE_BYTES {
            continue;
        }
        let Ok(content) = fs::read_to_string(path) else {
            continue;
        };
        if let Some(next) = refresh_copyright_year(&content, year) {
            fs::write(path, next).map_err(|e| CoreError::Internal(e.to_string()))?;
            updated.push(path.to_path_buf());
        }
    }
    Ok(CopyrightUpdate { updated })
}

// ---------------------------------------------------------------------------
// TODO scanning
// ---------------------------------------------------------------------------

pub fn load_todo_patterns(root: &Path) -> CoreResult<Vec<TodoPattern>> {
    Ok(read_config(root)?
        .todos
        .unwrap_or_else(TodoPattern::defaults))
}

pub fn save_todo_patterns(root: &Path, patterns: &[TodoPattern]) -> CoreResult<()> {
    compile_todos(patterns)?;
    let mut cfg = read_config(root)?;
    cfg.todos = Some(patterns.to_vec());
    write_config(root, &cfg)
}

struct CompiledTodo {
    name: String,
    regex: Regex,
}

fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

fn compile_todos(patterns: &[TodoPattern]) -> CoreResult<Vec<CompiledTodo>> {
    patterns
        .iter()
        .map(|p| {
            let trimmed = p.pattern.trim();
            if trimmed.is_empty() {
                return Err(CoreError::InvalidInput("Empty TODO pattern".into()));
            }
            let expr = if p.regex {
                trimmed.to_owned()
            } else {
                // `\b` only matches between a word character and a non-word
                // character, so punctuation at either end of a literal marker
                // (for example `CHECK:` or `[REVIEW]`) cannot use a boundary.
                let leading = trimmed.chars().next().is_some_and(is_word_char);
                let trailing = trimmed.chars().next_back().is_some_and(is_word_char);
                format!(
                    "(?i){}{}{}",
                    if leading { r"\b" } else { "" },
                    regex::escape(trimmed),
                    if trailing { r"\b" } else { "" },
                )
            };
            let regex = Regex::new(&expr).map_err(|e| CoreError::InvalidInput(e.to_string()))?;
            Ok(CompiledTodo {
                name: if p.name.trim().is_empty() {
                    trimmed
                } else {
                    p.name.trim()
                }
                .to_owned(),
                regex,
            })
        })
        .collect()
}

fn cmp_todo_match(a: &TodoMatch, b: &TodoMatch) -> std::cmp::Ordering {
    a.path
        .cmp(&b.path)
        .then(a.line.cmp(&b.line))
        .then(a.column.cmp(&b.column))
}

fn scan_text(
    path: &Path,
    content: &str,
    compiled: &[CompiledTodo],
    multiline: bool,
    out: &mut Vec<TodoMatch>,
) {
    let mut continuation: Vec<(usize, u32)> = Vec::new();
    for (line_idx, line) in content.lines().enumerate() {
        let previous = std::mem::take(&mut continuation);
        let mut candidates: Vec<(usize, usize, usize)> = Vec::new();
        for (rule_idx, pat) in compiled.iter().enumerate() {
            for m in pat.regex.find_iter(line) {
                if m.start() == m.end() {
                    continue;
                }
                candidates.push((m.start(), m.end(), rule_idx));
            }
        }
        candidates.sort_by_key(|&(start, end, rule_idx)| (start, rule_idx, end));
        let mut deduped: Vec<(usize, usize, usize)> = Vec::with_capacity(candidates.len());
        for span in candidates {
            let dominated = deduped.iter().any(|&(prev_start, prev_end, _)| {
                (prev_start == span.0 && prev_end == span.1)
                    || (prev_start <= span.0
                        && span.1 <= prev_end
                        && !line[prev_start..span.0].chars().any(char::is_whitespace))
            });
            if !dominated {
                deduped.push(span);
            }
        }
        for (i, &(start, _, rule_idx)) in deduped.iter().enumerate() {
            let next_start = deduped[i + 1..]
                .iter()
                .find(|&&(other_start, _, _)| other_start > start)
                .map_or(line.len(), |&(other_start, _, _)| other_start);
            let col = line[..start].encode_utf16().count() as u32 + 1;
            if multiline {
                continuation.push((out.len(), col));
            }
            out.push(TodoMatch {
                path: path.to_path_buf(),
                line: line_idx as u32 + 1,
                column: col,
                name: compiled[rule_idx].name.clone(),
                text: line[start..next_start].trim().chars().take(160).collect(),
            });
        }
        // Another marker always starts a new item. Continuations must be
        // indented further than the original marker, including comment prefixes.
        if continuation.is_empty() && !previous.is_empty() {
            let body = line.trim_start();
            let body = ["//", "*", "#", "--"]
                .iter()
                .find_map(|prefix| body.strip_prefix(prefix))
                .unwrap_or(body)
                .trim_start();
            if !body.is_empty() {
                let indent_units = line[..line.len() - body.len()].encode_utf16().count();
                if let Some(&(index, col)) = previous
                    .iter()
                    .rfind(|&&(_, col)| indent_units >= col as usize)
                {
                    let item = &mut out[index].text;
                    let left = 1024usize.saturating_sub(item.chars().count());
                    if left > 1 {
                        item.push('\n');
                        item.extend(body.trim_end().chars().take(left - 1));
                        continuation.push((index, col));
                    }
                }
            }
        }
    }
}

fn scan_todo_file(
    path: &Path,
    compiled: &[CompiledTodo],
    multiline: bool,
    out: &mut Vec<TodoMatch>,
) -> CoreResult<()> {
    // The persisted list contains the markers themselves. Never index it.
    if compiled.is_empty() || path.ends_with(".opendeveco/editor-support.json") {
        return Ok(());
    }
    let fail = |e: std::io::Error| CoreError::Internal(format!("{}: {e}", path.display()));
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.is_file() && meta.len() <= MAX_SCAN_FILE_BYTES => {}
        Ok(_) => return Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(fail(e)),
    }
    match fs::read_to_string(path) {
        Ok(text) if !text.contains('\0') => scan_text(path, &text, compiled, multiline, out),
        Ok(_) => {}
        Err(e)
            if matches!(
                e.kind(),
                std::io::ErrorKind::NotFound | std::io::ErrorKind::InvalidData
            ) => {}
        Err(e) => return Err(fail(e)),
    }
    Ok(())
}

pub fn scan_todos_in_file(path: &Path, patterns: &[TodoPattern]) -> CoreResult<Vec<TodoMatch>> {
    scan_todo_patterns(path, true, patterns, false)
}

pub fn scan_todos(root: &Path, patterns: &[TodoPattern]) -> CoreResult<Vec<TodoMatch>> {
    scan_todo_patterns(root, false, patterns, false)
}

pub(crate) fn scan_todo_buffer(
    path: &Path,
    text: &str,
    patterns: &[TodoPattern],
    multiline: bool,
) -> CoreResult<Vec<TodoMatch>> {
    let mut matches = Vec::new();
    if !path.ends_with(".opendeveco/editor-support.json")
        && !text.contains('\0')
        && text.len() as u64 <= MAX_SCAN_FILE_BYTES
    {
        scan_text(
            path,
            text,
            &compile_todos(patterns)?,
            multiline,
            &mut matches,
        );
    }
    Ok(matches)
}

pub(crate) fn scan_todo_patterns(
    root: &Path,
    file: bool,
    patterns: &[TodoPattern],
    multiline: bool,
) -> CoreResult<Vec<TodoMatch>> {
    let compiled = compile_todos(patterns)?;
    if compiled.is_empty() {
        return Ok(Vec::new());
    }
    let mut matches = Vec::new();
    if file {
        scan_todo_file(root, &compiled, multiline, &mut matches)?;
        return Ok(matches);
    }
    let walker = WalkBuilder::new(root)
        .hidden(false)
        .filter_entry(|entry| {
            if entry.file_type().is_some_and(|ft| ft.is_dir()) {
                let name = entry.file_name().to_string_lossy();
                return !SKIP_DIRS.contains(&name.as_ref());
            }
            true
        })
        .build();
    for entry in walker {
        let entry = entry.map_err(|e| CoreError::Internal(e.to_string()))?;
        if entry.file_type().is_some_and(|ft| ft.is_file()) {
            scan_todo_file(entry.path(), &compiled, multiline, &mut matches)?;
        }
    }
    matches.sort_by(cmp_todo_match);
    Ok(matches)
}

// ---------------------------------------------------------------------------
// Spell-check dictionary persistence
// ---------------------------------------------------------------------------

pub fn load_spell_dictionary(root: &Path) -> CoreResult<Vec<String>> {
    Ok(read_config(root)?.spell_words)
}

pub fn save_spell_dictionary(root: &Path, words: &[String]) -> CoreResult<()> {
    let mut cfg = read_config(root)?;
    let mut cleaned: Vec<String> = words
        .iter()
        .map(|w| w.trim().to_ascii_lowercase())
        .filter(|w| !w.is_empty())
        .collect();
    cleaned.sort();
    cleaned.dedup();
    cfg.spell_words = cleaned;
    write_config(root, &cfg)
}

// ---------------------------------------------------------------------------
// Unified diff
// ---------------------------------------------------------------------------

pub fn unified_diff(left_label: &str, left: &str, right_label: &str, right: &str) -> String {
    let input = InternedInput::new(left, right);
    let mut diff = Diff::compute(Algorithm::Histogram, &input);
    diff.postprocess_lines(&input);
    let hunks: Vec<_> = diff.hunks().collect();
    if hunks.is_empty() {
        return String::new();
    }
    let before: Vec<&str> = left.lines().collect();
    let after: Vec<&str> = right.lines().collect();
    let context = 3usize;
    let mut out = format!("--- {left_label}\n+++ {right_label}\n");
    for hunk in hunks {
        let b_start = (hunk.before.start as usize).saturating_sub(context);
        let b_end = ((hunk.before.end as usize) + context).min(before.len());
        let a_start = (hunk.after.start as usize).saturating_sub(context);
        let a_end = ((hunk.after.end as usize) + context).min(after.len());
        out.push_str(&format!(
            "@@ -{},{} +{},{} @@\n",
            b_start + 1,
            b_end.saturating_sub(b_start),
            a_start + 1,
            a_end.saturating_sub(a_start),
        ));
        for line in &before[b_start..hunk.before.start as usize] {
            out.push(' ');
            out.push_str(line);
            out.push('\n');
        }
        for line in &before[hunk.before.start as usize..hunk.before.end as usize] {
            out.push('-');
            out.push_str(line);
            out.push('\n');
        }
        for line in &after[hunk.after.start as usize..hunk.after.end as usize] {
            out.push('+');
            out.push_str(line);
            out.push('\n');
        }
        for line in &before[hunk.before.end as usize..b_end] {
            out.push(' ');
            out.push_str(line);
            out.push('\n');
        }
    }
    out
}

/// Recursively compare two directories by relative path and content.
pub fn compare_directories(
    left: &Path,
    right: &Path,
) -> open_deveco_core::CoreResult<open_deveco_core::diff::DirectoryComparison> {
    open_deveco_core::diff::compare_directories(left, right)
}

/// Copy a compared file or directory tree to the other side.
pub fn sync_comparison_entry(source: &Path, target: &Path) -> open_deveco_core::CoreResult<()> {
    open_deveco_core::diff::sync_comparison_entry(source, target)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn unsaved_markers_use_the_same_rules_without_touching_disk() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("page.ets");
        let tags = super::TodoPattern::defaults();
        let results = super::scan_todo_buffer(
            &path,
            "😃 // TODO text\n        more\n// FIXME",
            &tags,
            true,
        )
        .unwrap();
        assert_eq!(results.len(), 2);
        assert_eq!(results[0].column, 7);
        assert_eq!(results[0].text, "TODO text\nmore");
        assert!(!path.exists());
        assert!(
            super::scan_todo_buffer(
                &tmp.path().join(".opendeveco/editor-support.json"),
                "TODO",
                &tags,
                false
            )
            .unwrap()
            .is_empty()
        );
    }

    #[test]
    fn dictionary_and_copyright_share_a_file_and_refuse_to_overwrite_malformed_data() {
        let dir = tempdir().unwrap();
        let root = dir.path();
        let copyright = CopyrightSettings {
            enabled: true,
            author: "Studio".into(),
            ..Default::default()
        };
        save_copyright(root, &copyright).unwrap();
        save_spell_dictionary(root, &["DevEco".into(), "deveco".into()]).unwrap();
        assert_eq!(load_spell_dictionary(root).unwrap(), vec!["deveco"]);
        assert_eq!(load_copyright(root).unwrap(), copyright);
        let path = config_path(root);
        fs::write(&path, "{invalid").unwrap();
        assert!(load_copyright(root).is_err());
        assert!(save_spell_dictionary(root, &[]).is_err());
        assert_eq!(fs::read_to_string(path).unwrap(), "{invalid");
    }

    #[test]
    fn resolves_editorconfig_hierarchy_root_flag_and_globs() {
        let dir = tempdir().unwrap();
        let root = dir.path();
        fs::write(
            root.join(".editorconfig"),
            "root = true\n[*]\nindent_style = space\nindent_size = 4\nend_of_line = lf\ntrim_trailing_whitespace = true\ninsert_final_newline = true\n[*.md]\ntrim_trailing_whitespace = false\n",
        )
        .unwrap();
        let sub = root.join("src");
        fs::create_dir_all(&sub).unwrap();
        fs::write(
            sub.join(".editorconfig"),
            "[*.{ets,ts}]\nindent_style = tab\ntab_width = 2\nindent_size = tab\n",
        )
        .unwrap();

        let ets = resolve_editorconfig(root, &sub.join("Index.ets"));
        assert_eq!(ets.indent_style, Some(IndentStyle::Tab));
        assert_eq!(ets.tab_width, Some(2));
        assert_eq!(ets.indent_size, Some(2));
        assert_eq!(ets.end_of_line, Some(EndOfLine::Lf));
        assert_eq!(ets.insert_final_newline, Some(true));

        let md = resolve_editorconfig(root, &root.join("README.md"));
        assert_eq!(md.indent_style, Some(IndentStyle::Space));
        assert_eq!(md.indent_size, Some(4));
        assert_eq!(md.trim_trailing_whitespace, Some(false));
    }

    #[test]
    fn expands_copyright_header_and_updates_years_idempotently() {
        let settings = CopyrightSettings {
            enabled: true,
            template: "Copyright (c) {year} {author} - {project}".into(),
            author: "Open-DevEco".into(),
            scope: vec!["**/*.ets".into()],
        };
        let header =
            format_copyright_header(Path::new("Index.ets"), &settings, "Demo", 2026).unwrap();
        assert_eq!(header, "// Copyright (c) 2026 Open-DevEco - Demo\n\n");
        let md_header =
            format_copyright_header(Path::new("README.md"), &settings, "Demo", 2026).unwrap();
        assert_eq!(
            md_header,
            "<!-- Copyright (c) 2026 Open-DevEco - Demo -->\n\n"
        );

        let dir = tempdir().unwrap();
        let file = dir.path().join("Main.ets");
        fs::write(&file, "// Copyright (c) 2023 Open-DevEco\nexport {}\n").unwrap();
        let report = update_copyright_headers(dir.path(), &settings, 2026).unwrap();
        assert_eq!(report.updated, vec![file.clone()]);
        assert_eq!(
            fs::read_to_string(&file).unwrap(),
            "// Copyright (c) 2023-2026 Open-DevEco\nexport {}\n"
        );
        // Second run is a no-op.
        assert!(
            update_copyright_headers(dir.path(), &settings, 2026)
                .unwrap()
                .updated
                .is_empty()
        );
    }

    #[test]
    fn multiline_todos_stop_at_a_new_marker_and_unindented_text() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("Task.ets");
        fs::write(
            &path,
            "// TODO first\n//   detail\n//   TODO second\n// outside\n//     ignored",
        )
        .unwrap();
        let rules = [TodoPattern {
            name: "Task".into(),
            pattern: r"\bTODO\b.*".into(),
            regex: true,
        }];
        let items = scan_todo_patterns(dir.path(), false, &rules, true).unwrap();
        assert_eq!(
            items,
            scan_todo_patterns(&path, true, &rules, true).unwrap()
        );
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].text, "TODO first\ndetail");
        assert_eq!(items[1].text, "TODO second");
        assert_eq!(
            scan_todos(dir.path(), &rules).unwrap()[0].text,
            "TODO first"
        );
    }

    #[test]
    fn todo_validation_preserves_config_and_incremental_scans_remove_deleted_files() {
        let dir = tempdir().unwrap();
        let root = dir.path();
        let mut patterns = TodoPattern::defaults();
        assert_eq!(load_todo_patterns(root).unwrap(), patterns);
        // Existing projects may contain the former four defaults, including
        // HACK and XXX. A new default must never replace a saved list.
        patterns.extend(["HACK", "XXX"].map(|name| TodoPattern {
            name: name.into(),
            pattern: name.into(),
            regex: false,
        }));
        save_todo_patterns(root, &patterns).unwrap();
        let invalid = [TodoPattern {
            name: "TODO".into(),
            pattern: "(".into(),
            regex: true,
        }];
        assert!(save_todo_patterns(root, &invalid).is_err());
        assert_eq!(load_todo_patterns(root).unwrap(), patterns);
        assert!(scan_todos(root, &invalid).is_err());
        assert!(scan_todos(&root.join("missing"), &patterns).is_err());
        let path = root.join("Index.ets");
        assert!(scan_todos_in_file(&path, &invalid).is_err());
        fs::write(&path, "// TODO verify").unwrap();
        fs::write(root.join("image"), [0xff, 0xf0]).unwrap();
        let all = scan_todos(root, &patterns).unwrap();
        assert_eq!(all.len(), 1);
        assert_eq!(all, scan_todos_in_file(&path, &patterns).unwrap());
        fs::remove_file(&path).unwrap();
        assert!(scan_todos_in_file(&path, &patterns).unwrap().is_empty());
        save_todo_patterns(root, &[]).unwrap();
        assert!(load_todo_patterns(root).unwrap().is_empty());
    }

    #[test]
    fn literal_todo_markers_accept_punctuation_and_keep_word_boundaries() {
        let dir = tempdir().unwrap();
        let file = dir.path().join("Review.ets");
        fs::write(
            &file,
            "// CHECK: review\n// [REVIEW] cleanup\n// TODO: plain\n// TODOS: not a marker\n// check: lower\n// BUG-42 fix\n// #TODO tagged\n",
        )
        .unwrap();
        let patterns = vec![
            TodoPattern {
                name: "CHECK".into(),
                pattern: "CHECK:".into(),
                regex: false,
            },
            TodoPattern {
                name: "REVIEW".into(),
                pattern: "[REVIEW]".into(),
                regex: false,
            },
            TodoPattern {
                name: "TAG".into(),
                pattern: "#TODO".into(),
                regex: false,
            },
            TodoPattern {
                name: "TODO".into(),
                pattern: "TODO".into(),
                regex: false,
            },
            TodoPattern {
                name: "BUG".into(),
                pattern: r"BUG-\d+".into(),
                regex: true,
            },
        ];
        save_todo_patterns(dir.path(), &patterns).unwrap();
        let found = scan_todos(dir.path(), &patterns).unwrap();
        let lines: Vec<(u32, &str)> = found.iter().map(|m| (m.line, m.name.as_str())).collect();
        assert_eq!(
            lines,
            vec![
                (1, "CHECK"),
                (2, "REVIEW"),
                (3, "TODO"),
                (5, "CHECK"),
                (6, "BUG"),
                (7, "TAG"),
            ]
        );
    }

    #[test]
    fn scans_literal_and_regex_todos_and_builds_unified_diff() {
        let dir = tempdir().unwrap();
        let file = dir.path().join("app.ets");
        fs::write(
            &file,
            "let x = 1; // TODO: clean up\n// BUG-42: fix crash\n",
        )
        .unwrap();
        let patterns = vec![
            TodoPattern {
                name: "TODO".into(),
                pattern: "TODO".into(),
                regex: false,
            },
            TodoPattern {
                name: "BUG".into(),
                pattern: r"BUG-\d+".into(),
                regex: true,
            },
        ];
        let found = scan_todos(dir.path(), &patterns).unwrap();
        assert_eq!(found.len(), 2);
        assert_eq!((found[0].line, found[0].name.as_str()), (1, "TODO"));
        assert_eq!((found[1].line, found[1].name.as_str()), (2, "BUG"));

        let diff = unified_diff("a.txt", "hello\nworld\n", "b.txt", "hello\narkui\n");
        assert!(diff.contains("--- a.txt"));
        assert!(diff.contains("-world"));
        assert!(diff.contains("+arkui"));
    }

    #[test]
    fn todo_columns_and_continuations_use_utf16_code_units() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("emoji_todo.ets");
        let content = concat!(
            "// 😀 TODO demo\n",
            "// 🚀🔥🧪 FIXME check\n",
            "// 中文说明 TODO demo\n",
            "// TODO demo\n",
            "/* 😀 TODO block */\n",
            "𝄞 𐍈 😀 TODO chars\n",
            "😃 // TODO wrapped\n",
            "       same_col\n",
            "      shorter\n",
        );
        // UTF-8 without BOM.
        fs::write(&path, content.as_bytes()).unwrap();
        let patterns = TodoPattern::defaults();

        let disk = scan_todo_patterns(&path, true, &patterns, true).unwrap();
        let buffer = scan_todo_buffer(&path, content, &patterns, true).unwrap();
        assert_eq!(disk, buffer);

        let cols: Vec<(u32, u32, &str, &str)> = disk
            .iter()
            .map(|m| (m.line, m.column, m.name.as_str(), m.text.as_str()))
            .collect();
        assert_eq!(
            cols,
            vec![
                (1, 7, "TODO", "TODO demo"),
                (2, 11, "FIXME", "FIXME check"),
                (3, 9, "TODO", "TODO demo"),
                (4, 4, "TODO", "TODO demo"),
                (5, 7, "TODO", "TODO block */"),
                (6, 10, "TODO", "TODO chars"),
                (7, 7, "TODO", "TODO wrapped\nsame_col"),
            ]
        );
    }

    #[test]
    fn same_line_multi_markers_collect_sort_dedup_and_attach_continuations() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("MultiMarker.ets");
        let content = concat!(
            "// FIXME first; TODO second\n",
            "// TODO alpha; TODO beta\n",
            "// 🚀 TODO emoji; 😀 FIXME tail\n",
            "// FIXME base; TODO inner\n",
            "//                  sub_todo\n",
            "//     sub_ignored\n",
        );
        fs::write(&path, content.as_bytes()).unwrap();

        let defaults = TodoPattern::defaults();
        let items = scan_todos_in_file(&path, &defaults).unwrap();
        assert_eq!(
            items,
            scan_todo_buffer(&path, content, &defaults, false).unwrap()
        );
        let rows: Vec<(u32, u32, &str, &str)> = items
            .iter()
            .map(|m| (m.line, m.column, m.name.as_str(), m.text.as_str()))
            .collect();
        assert_eq!(
            rows,
            vec![
                (1, 4, "FIXME", "FIXME first;"),
                (1, 17, "TODO", "TODO second"),
                (2, 4, "TODO", "TODO alpha;"),
                (2, 16, "TODO", "TODO beta"),
                (3, 7, "TODO", "TODO emoji; 😀"),
                (3, 22, "FIXME", "FIXME tail"),
                (4, 4, "FIXME", "FIXME base;"),
                (4, 16, "TODO", "TODO inner"),
            ]
        );

        // Greedy `TodoRule`-style patterns on the same line also split summaries cleanly.
        let greedy = vec![
            TodoPattern {
                name: "TODO".into(),
                pattern: r"(?i:\btodo\b.*)".into(),
                regex: true,
            },
            TodoPattern {
                name: "FIXME".into(),
                pattern: r"(?i:\bfixme\b.*)".into(),
                regex: true,
            },
        ];
        let greedy_items =
            scan_todo_buffer(&path, "// FIXME first; TODO second", &greedy, false).unwrap();
        assert_eq!(
            greedy_items
                .iter()
                .map(|m| (m.column, m.name.as_str(), m.text.as_str()))
                .collect::<Vec<_>>(),
            vec![(4, "FIXME", "FIXME first;"), (17, "TODO", "TODO second")]
        );

        // Multiline continuations attach deterministically to the last satisfying marker on the line.
        let multi = scan_todo_buffer(&path, content, &defaults, true).unwrap();
        assert_eq!(multi[6].text, "FIXME base;");
        assert_eq!(multi[7].text, "TODO inner\nsub_todo");
        let early_cont = scan_todo_buffer(
            &path,
            "// FIXME base; TODO inner\n//    only_fixme",
            &defaults,
            true,
        )
        .unwrap();
        assert_eq!(early_cont[0].text, "FIXME base;\nonly_fixme");
        assert_eq!(early_cont[1].text, "TODO inner");

        // Identical (start, end) spans keep rule priority order, overlapping token-contained
        // matches (e.g. `TODO!` vs `TODO`, `#TODO` vs `TODO`) do not duplicate, distinct
        // spans preserve order, and zero-length regex matches never duplicate or loop.
        let overlap_rules = vec![
            TodoPattern {
                name: "URGENT".into(),
                pattern: "TODO!".into(),
                regex: false,
            },
            TodoPattern {
                name: "PRIMARY".into(),
                pattern: "TODO".into(),
                regex: false,
            },
            TodoPattern {
                name: "DUPLICATE".into(),
                pattern: r"(?i)\btodo\b".into(),
                regex: true,
            },
            TodoPattern {
                name: "EMPTY".into(),
                pattern: "(?:)".into(),
                regex: true,
            },
        ];
        let overlap =
            scan_todo_buffer(&path, "// TODO same; TODO! bang", &overlap_rules, false).unwrap();
        assert_eq!(
            overlap
                .iter()
                .map(|m| (m.column, m.name.as_str(), m.text.as_str()))
                .collect::<Vec<_>>(),
            vec![(4, "PRIMARY", "TODO same;"), (15, "URGENT", "TODO! bang")]
        );
        let mut with_hash_rule = overlap_rules;
        with_hash_rule.push(TodoPattern {
            name: "HASH_TAG".into(),
            pattern: "#TODO".into(),
            regex: false,
        });
        let subsumed =
            scan_todo_buffer(&path, "// TODO same; #TODO tag", &with_hash_rule, false).unwrap();
        assert_eq!(
            subsumed
                .iter()
                .map(|m| (m.column, m.name.as_str(), m.text.as_str()))
                .collect::<Vec<_>>(),
            vec![(4, "PRIMARY", "TODO same;"), (15, "HASH_TAG", "#TODO tag")]
        );
    }
}

#[cfg(test)]
mod scope_tests {
    use super::*;

    #[test]
    fn sharing_scopes_preserves_other_tools_and_rejects_stale_or_escaping_edits() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let scope = SearchScope {
            name: "Views".into(),
            paths: ["entry/pages".into()].into_iter().collect(),
        };
        let words = vec!["arkui".to_owned()];
        save_spell_dictionary(root, &words).unwrap();
        save_shared_scopes(root, &[], std::slice::from_ref(&scope)).unwrap();
        assert_eq!(shared_scopes(root).unwrap(), vec![scope.clone()]);
        assert_eq!(load_spell_dictionary(root).unwrap(), words);
        assert!(save_shared_scopes(root, &[], &[]).is_err());
        let outside = SearchScope {
            name: "Outside".into(),
            paths: ["../private".into()].into_iter().collect(),
        };
        assert!(save_shared_scopes(root, std::slice::from_ref(&scope), &[outside]).is_err());
        assert_eq!(shared_scopes(root).unwrap(), vec![scope]);
    }
}
