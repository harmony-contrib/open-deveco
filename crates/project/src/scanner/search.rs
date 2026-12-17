use std::cmp::Ordering;
use std::fs;
use std::path::{Path, PathBuf};

use open_deveco_core::{CoreError, CoreResult, WorkspaceSearchMatch};

use super::files::{MAX_SCAN_DEPTH, should_skip_entry};

const MAX_SEARCH_FILE_BYTES: u64 = 2 * 1024 * 1024;

/// 在工作区内安全全文检索文本文件（跳过构建/依赖缓存与二进制/大文件）。
pub fn search_workspace_text(
    workspace_root: &Path,
    query: &str,
    case_sensitive: bool,
    limit: usize,
) -> CoreResult<Vec<WorkspaceSearchMatch>> {
    if !workspace_root.exists() || !workspace_root.is_dir() {
        return Err(CoreError::InvalidInput(format!(
            "project directory does not exist: {}",
            workspace_root.display()
        )));
    }
    if query.is_empty() || limit == 0 {
        return Ok(Vec::new());
    }

    let root = fs::canonicalize(workspace_root).unwrap_or_else(|_| workspace_root.to_path_buf());
    let mut matches = Vec::new();
    search_dir_recursive(&root, None, 0, query, case_sensitive, limit, &mut matches)?;
    Ok(matches)
}

fn search_dir_recursive(
    dir_path: &Path,
    parent_rel: Option<&str>,
    depth: usize,
    query: &str,
    case_sensitive: bool,
    limit: usize,
    out: &mut Vec<WorkspaceSearchMatch>,
) -> CoreResult<()> {
    if depth >= MAX_SCAN_DEPTH || out.len() >= limit {
        return Ok(());
    }
    let Ok(read_dir) = fs::read_dir(dir_path) else {
        return Ok(());
    };

    let mut entries: Vec<(PathBuf, String, bool)> = Vec::new();
    for entry_res in read_dir {
        let Ok(entry) = entry_res else {
            continue;
        };
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if file_type.is_symlink() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().to_string();
        let is_dir = file_type.is_dir();
        if should_skip_entry(&name, is_dir) {
            continue;
        }
        entries.push((entry.path(), name, is_dir));
    }

    entries.sort_by(|a, b| match (a.2, b.2) {
        (true, false) => Ordering::Less,
        (false, true) => Ordering::Greater,
        _ => a.1.to_lowercase().cmp(&b.1.to_lowercase()),
    });

    for (path, name, is_dir) in entries {
        if out.len() >= limit {
            break;
        }
        let rel = match parent_rel {
            Some(parent) => format!("{parent}/{name}"),
            None => name,
        };
        if is_dir {
            search_dir_recursive(
                &path,
                Some(&rel),
                depth + 1,
                query,
                case_sensitive,
                limit,
                out,
            )?;
        } else {
            search_single_file(&path, &rel, query, case_sensitive, limit, out);
        }
    }
    Ok(())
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

fn search_single_file(
    path: &Path,
    relative_path: &str,
    query: &str,
    case_sensitive: bool,
    limit: usize,
    out: &mut Vec<WorkspaceSearchMatch>,
) {
    if out.len() >= limit || is_likely_binary_extension(path) {
        return;
    }
    let Ok(meta) = fs::metadata(path) else {
        return;
    };
    if !meta.is_file() || meta.len() == 0 || meta.len() > MAX_SEARCH_FILE_BYTES {
        return;
    }
    let Ok(bytes) = fs::read(path) else {
        return;
    };
    if bytes.contains(&0) {
        return;
    }
    let Ok(text) = String::from_utf8(bytes) else {
        return;
    };

    let query_char_len = query.chars().count().max(1);
    for (line_idx, line) in text.lines().enumerate() {
        if out.len() >= limit {
            break;
        }
        let cols = find_line_match_char_indices(line, query, case_sensitive);
        for char_idx in cols {
            if out.len() >= limit {
                break;
            }
            out.push(WorkspaceSearchMatch {
                relative_path: relative_path.to_owned(),
                full_path: path.to_path_buf(),
                line: (line_idx + 1) as u32,
                column: (char_idx + 1) as u32,
                preview: format_search_preview(line, char_idx, query_char_len),
            });
        }
    }
}

fn find_line_match_char_indices(line: &str, query: &str, case_sensitive: bool) -> Vec<usize> {
    let mut out = Vec::new();
    if case_sensitive {
        let mut start_byte = 0;
        while let Some(rel) = line[start_byte..].find(query) {
            let match_byte = start_byte + rel;
            out.push(line[..match_byte].chars().count());
            start_byte = match_byte + query.len();
        }
        return out;
    }

    if line.is_ascii() && query.is_ascii() {
        let lower_line = line.to_ascii_lowercase();
        let lower_query = query.to_ascii_lowercase();
        let mut start = 0;
        while let Some(rel) = lower_line[start..].find(&lower_query) {
            let idx = start + rel;
            out.push(idx);
            start = idx + lower_query.len();
        }
        return out;
    }

    let query_lower: Vec<char> = query.chars().flat_map(char::to_lowercase).collect();
    if query_lower.is_empty() {
        return out;
    }
    let mut lowered: Vec<(usize, char)> = Vec::new();
    for (orig_idx, ch) in line.chars().enumerate() {
        for lc in ch.to_lowercase() {
            lowered.push((orig_idx, lc));
        }
    }
    let mut i = 0;
    while i + query_lower.len() <= lowered.len() {
        if lowered[i..i + query_lower.len()]
            .iter()
            .zip(query_lower.iter())
            .all(|((_, a), b)| a == b)
        {
            out.push(lowered[i].0);
            i += query_lower.len();
        } else {
            i += 1;
        }
    }
    out
}

fn format_search_preview(line: &str, match_char_idx: usize, query_char_len: usize) -> String {
    const MAX_PREVIEW_CHARS: usize = 160;
    let trimmed = line.trim();
    let total_trimmed_chars = trimmed.chars().count();
    if total_trimmed_chars <= MAX_PREVIEW_CHARS {
        return trimmed.to_owned();
    }
    let leading_ws_chars = line.chars().take_while(|c| c.is_whitespace()).count();
    let rel_match = match_char_idx.saturating_sub(leading_ws_chars);
    let context_before = (MAX_PREVIEW_CHARS.saturating_sub(query_char_len)) / 2;
    let start = rel_match.saturating_sub(context_before);
    let end = (start + MAX_PREVIEW_CHARS).min(total_trimmed_chars);
    let start = end.saturating_sub(MAX_PREVIEW_CHARS);
    let snippet: String = trimmed.chars().skip(start).take(end - start).collect();
    let mut out = String::new();
    if start > 0 {
        out.push_str("...");
    }
    out.push_str(&snippet);
    if end < total_trimmed_chars {
        out.push_str("...");
    }
    out
}
