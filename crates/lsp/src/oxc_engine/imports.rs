use std::path::{Path, PathBuf};

use std::collections::HashSet;

use open_deveco_core::{CompletionItem, CompletionKind, TextPosition, TextRange};

use super::constants::{HARMONY_KIT_MODULES, HARMONY_OHOS_MODULES};
use super::text::take_ident;

fn is_import_or_export_from_line(trimmed: &str) -> bool {
    trimmed.starts_with("import ")
        || trimmed.starts_with("import{")
        || trimmed.starts_with("import*")
        || trimmed
            .strip_prefix('}')
            .is_some_and(|s| s.trim_start().starts_with("from"))
        || (trimmed.starts_with("export ") && trimmed.contains("from"))
}

pub(super) fn extract_import_specifier_at(content: &str, pos: TextPosition) -> Option<String> {
    let line = content.lines().nth(pos.line as usize)?;
    if !is_import_or_export_from_line(line.trim_start()) {
        return None;
    }
    let target_byte = utf16_col_to_byte(line, pos.column);

    let bytes = line.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let q = bytes[i];
        if q == b'"' || q == b'\'' {
            let start = i + 1;
            let mut j = start;
            while j < bytes.len() {
                if bytes[j] == b'\\' {
                    j += 2;
                    continue;
                }
                if bytes[j] == q {
                    if target_byte >= i && target_byte <= j {
                        let spec = &line[start..j];
                        return (!spec.is_empty()).then(|| spec.to_owned());
                    }
                    i = j + 1;
                    break;
                }
                j += 1;
            }
            if j >= bytes.len() {
                break;
            }
        } else {
            i += 1;
        }
    }
    None
}

pub(super) fn extract_import_specifier_prefix(content: &str, pos: TextPosition) -> Option<String> {
    let line = content.lines().nth(pos.line as usize)?;
    if !is_import_or_export_from_line(line.trim_start()) {
        return None;
    }
    let byte_end = utf16_col_to_byte(line, pos.column);
    let before = &line[..byte_end];
    let bytes = before.as_bytes();

    // Find unclosed quote before cursor on an import line.
    let mut open_quote: Option<(usize, u8)> = None;
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if let Some((_, q)) = open_quote {
            if b == b'\\' {
                i += 2;
                continue;
            }
            if b == q {
                open_quote = None;
            }
        } else if b == b'"' || b == b'\'' {
            open_quote = Some((i, b));
        }
        i += 1;
    }
    let (quote_idx, _) = open_quote?;
    let prefix_before_quote = before[..quote_idx].trim_end();
    if prefix_before_quote.ends_with("from") || prefix_before_quote.ends_with("import") {
        Some(before[quote_idx + 1..].to_owned())
    } else {
        None
    }
}

pub(super) fn find_imported_specifier_for_symbol(content: &str, symbol: &str) -> Option<String> {
    for raw in content.lines() {
        let trimmed = raw.trim();
        if !trimmed.starts_with("import ") && !trimmed.starts_with("import{") {
            continue;
        }
        let Some((left, right)) = trimmed.split_once("from") else {
            continue;
        };
        let spec = right
            .trim()
            .trim_end_matches(';')
            .trim()
            .trim_matches(|c| c == '"' || c == '\'');
        if spec.is_empty() {
            continue;
        }
        let clause = left.trim_start_matches("import").trim();
        let clause = clause.strip_prefix("type ").unwrap_or(clause).trim();
        if let (Some(open), Some(close)) = (clause.find('{'), clause.rfind('}')) {
            let inside = &clause[open + 1..close];
            for part in inside.split(',') {
                let p = part
                    .trim()
                    .strip_prefix("type ")
                    .unwrap_or(part.trim())
                    .trim();
                if p == symbol {
                    return Some(spec.to_owned());
                }
                if let Some((orig, alias)) = p.split_once(" as ")
                    && (orig.trim() == symbol || alias.trim() == symbol)
                {
                    return Some(spec.to_owned());
                }
            }
        }
        if let Some(ns) = clause
            .strip_prefix('*')
            .and_then(|s| s.trim().strip_prefix("as "))
            && ns.trim() == symbol
        {
            return Some(spec.to_owned());
        }
        let default_ident = clause.split(',').next().unwrap_or("").trim();
        if default_ident == symbol {
            return Some(spec.to_owned());
        }
    }
    None
}

pub(super) fn load_doc_text(path: &Path, open_docs: &[(PathBuf, String)]) -> Option<String> {
    if let Some((_, text)) = open_docs.iter().find(|(p, _)| p == path) {
        return Some(text.clone());
    }
    super::index::read(path)
}

pub(super) fn resolve_import_file(
    current_path: &Path,
    spec: &str,
    open_docs: &[(PathBuf, String)],
) -> Option<PathBuf> {
    if spec.starts_with("./") || spec.starts_with("../") {
        let base_dir = current_path.parent()?;
        // A document opened from memory need not exist on disk. Match
        // ./Helper and ../lib/Helper against its lexical workspace path.
        let mut raw_target = base_dir.to_owned();
        for segment in spec.split('/') {
            match segment {
                "" | "." => {}
                ".." if raw_target.file_name().is_some() => {
                    raw_target.pop();
                }
                name => raw_target.push(name),
            }
        }
        return probe_arkts_entry_file(&raw_target, open_docs);
    }

    // Walk ancestors for `oh_modules/<pkg>` or `oh_modules/.ohpm/*/oh_modules/<pkg>`.
    let mut dir = current_path.parent();
    while let Some(cur) = dir {
        if let Some(pkg_dir) = find_ohpm_pkg_dir(cur, spec) {
            if let Some(entry) = resolve_ohpm_package_entry(&pkg_dir, open_docs) {
                return Some(entry);
            }
            let pkg_manifest = pkg_dir.join("oh-package.json5");
            if pkg_manifest.exists() {
                return Some(pkg_manifest);
            }
        }
        dir = cur.parent();
    }
    None
}

fn valid_module_path(spec: &str) -> bool {
    spec.split('/').all(|s| {
        !matches!(s, "" | "." | "..")
            && !s.contains(['\\', ':'])
            && !s.chars().any(char::is_control)
    })
}

fn find_ohpm_pkg_dir(ancestor: &Path, spec: &str) -> Option<PathBuf> {
    if !valid_module_path(spec) {
        return None;
    }
    let direct = ancestor.join("oh_modules").join(spec);
    if direct.exists() {
        return Some(direct);
    }
    let store = ancestor.join("oh_modules").join(".ohpm");
    if let Ok(entries) = std::fs::read_dir(&store) {
        for entry in entries.flatten() {
            let nested = entry.path().join("oh_modules").join(spec);
            if nested.exists() {
                return Some(nested);
            }
        }
    }
    None
}

fn probe_arkts_entry_file(candidate: &Path, open_docs: &[(PathBuf, String)]) -> Option<PathBuf> {
    let exists_or_open =
        |p: &Path| -> bool { open_docs.iter().any(|(d, _)| d == p) || p.is_file() };

    if exists_or_open(candidate) {
        return Some(candidate.to_path_buf());
    }
    for ext in ["ets", "d.ets", "ts", "d.ts"] {
        let with_ext = PathBuf::from(format!("{}.{ext}", candidate.display()));
        if exists_or_open(&with_ext) {
            return Some(with_ext);
        }
    }
    for idx_name in [
        "Index.ets",
        "index.ets",
        "index.d.ets",
        "index.d.ts",
        "index.ts",
    ] {
        let child = candidate.join(idx_name);
        if exists_or_open(&child) {
            return Some(child);
        }
    }
    None
}

fn resolve_ohpm_package_entry(pkg_dir: &Path, open_docs: &[(PathBuf, String)]) -> Option<PathBuf> {
    let manifest_path = pkg_dir.join("oh-package.json5");
    if let Ok(raw) = std::fs::read_to_string(&manifest_path)
        && let Ok(val) = json5::from_str::<serde_json::Value>(&raw)
    {
        for field in ["types", "main"] {
            if let Some(rel) = val.get(field).and_then(|v| v.as_str()) {
                let candidate = pkg_dir.join(rel.trim_start_matches("./"));
                if let Some(found) = probe_arkts_entry_file(&candidate, open_docs) {
                    return Some(found);
                }
            }
        }
    }
    probe_arkts_entry_file(pkg_dir, open_docs)
}

pub(super) fn read_ohpm_package_summary(current_path: &Path, spec: &str) -> Option<String> {
    let mut dir = current_path.parent();
    while let Some(cur) = dir {
        if let Some(pkg_dir) = find_ohpm_pkg_dir(cur, spec) {
            let mod_manifest = pkg_dir.join("oh-package.json5");
            if let Ok(raw) = std::fs::read_to_string(&mod_manifest)
                && let Ok(val) = json5::from_str::<serde_json::Value>(&raw)
            {
                let ver = val
                    .get("version")
                    .and_then(|v| v.as_str())
                    .unwrap_or("unknown");
                let desc = val
                    .get("description")
                    .and_then(|v| v.as_str())
                    .unwrap_or("OHPM package");
                return Some(format!("{spec}@{ver} — {desc}"));
            }
        }
        let manifest = cur.join("oh-package.json5");
        if let Ok(raw) = std::fs::read_to_string(&manifest)
            && let Ok(val) = json5::from_str::<serde_json::Value>(&raw)
        {
            for section in [
                "dependencies",
                "devDependencies",
                "dynamicDependencies",
                "overrides",
            ] {
                if let Some(ver) = val
                    .get(section)
                    .and_then(|d| d.get(spec))
                    .and_then(|v| v.as_str())
                {
                    return Some(format!("{spec} ({ver}) declared in {}", manifest.display()));
                }
            }
        }
        let lock_path = cur.join("oh-package-lock.json5");
        if let Ok(raw) = std::fs::read_to_string(&lock_path)
            && let Ok(val) = json5::from_str::<serde_json::Value>(&raw)
            && let Some(pkgs) = val.get("packages").and_then(|p| p.as_object())
        {
            for (key, entry) in pkgs {
                if lock_key_pkg_name(key) == Some(spec) {
                    let ver = entry
                        .get("version")
                        .and_then(|v| v.as_str())
                        .unwrap_or("locked");
                    return Some(format!("{spec}@{ver} (oh-package-lock.json5)"));
                }
            }
        }
        dir = cur.parent();
    }
    None
}

fn lock_key_pkg_name(key: &str) -> Option<&str> {
    let at_idx = key.rfind('@')?;
    if at_idx == 0 {
        None
    } else {
        Some(&key[..at_idx])
    }
}

fn scan_oh_modules_dir(
    oh_modules: &Path,
    seen: &mut std::collections::HashSet<String>,
    out: &mut Vec<(String, String)>,
) {
    let Ok(entries) = std::fs::read_dir(oh_modules) else {
        return;
    };
    for entry in entries.flatten() {
        let fname = entry.file_name().to_string_lossy().to_string();
        if fname.starts_with('.') {
            continue;
        }
        if fname.starts_with('@') {
            if let Ok(sub) = std::fs::read_dir(entry.path()) {
                for child in sub.flatten() {
                    let pkg = format!("{fname}/{}", child.file_name().to_string_lossy());
                    if seen.insert(pkg.clone()) {
                        out.push((pkg, "oh_modules".to_owned()));
                    }
                }
            }
        } else if seen.insert(fname.clone()) {
            out.push((fname, "oh_modules".to_owned()));
        }
    }
}

fn collect_ohpm_package_names(current_path: &Path) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut seen = std::collections::HashSet::new();
    let mut dir = current_path.parent();
    while let Some(cur) = dir {
        let manifest = cur.join("oh-package.json5");
        if let Ok(raw) = std::fs::read_to_string(&manifest)
            && let Ok(val) = json5::from_str::<serde_json::Value>(&raw)
        {
            for section in [
                "dependencies",
                "devDependencies",
                "dynamicDependencies",
                "overrides",
            ] {
                if let Some(obj) = val.get(section).and_then(|d| d.as_object()) {
                    for (name, ver) in obj {
                        if seen.insert(name.clone()) {
                            let v = ver.as_str().unwrap_or("*").to_owned();
                            out.push((name.clone(), v));
                        }
                    }
                }
            }
        }
        let lock_path = cur.join("oh-package-lock.json5");
        if let Ok(raw) = std::fs::read_to_string(&lock_path)
            && let Ok(val) = json5::from_str::<serde_json::Value>(&raw)
            && let Some(pkgs) = val.get("packages").and_then(|p| p.as_object())
        {
            for (key, entry) in pkgs {
                if let Some(name) = lock_key_pkg_name(key)
                    && seen.insert(name.to_owned())
                {
                    let v = entry
                        .get("version")
                        .and_then(|x| x.as_str())
                        .unwrap_or("locked")
                        .to_owned();
                    out.push((name.to_owned(), v));
                }
            }
        }
        let oh_modules = cur.join("oh_modules");
        scan_oh_modules_dir(&oh_modules, &mut seen, &mut out);
        if let Ok(entries) = std::fs::read_dir(oh_modules.join(".ohpm")) {
            for entry in entries.flatten() {
                scan_oh_modules_dir(&entry.path().join("oh_modules"), &mut seen, &mut out);
            }
        }
        dir = cur.parent();
    }
    out
}

pub(super) fn complete_import_specifiers(current_path: &Path, prefix: &str) -> Vec<CompletionItem> {
    let mut items = Vec::new();
    let q = prefix.to_ascii_lowercase();

    if prefix.starts_with("./") || prefix.starts_with("../") {
        if let Some(base_dir) = current_path.parent() {
            let (rel_dir, file_prefix) = match prefix.rsplit_once('/') {
                Some((d, f)) => (d, f.to_ascii_lowercase()),
                None => (".", String::new()),
            };
            let scan_dir = base_dir.join(rel_dir);
            if let Ok(entries) = std::fs::read_dir(&scan_dir) {
                for entry in entries.flatten() {
                    let path = entry.path();
                    let name = entry.file_name().to_string_lossy().to_string();
                    if name.starts_with('.') {
                        continue;
                    }
                    if path.is_dir() {
                        if file_prefix.is_empty()
                            || name.to_ascii_lowercase().starts_with(&file_prefix)
                        {
                            let label = format!("{rel_dir}/{name}");
                            items.push(CompletionItem {
                                additional_text_edits: Vec::new(),
                                resolve_id: None,
                                label,
                                kind: CompletionKind::Interface,
                                detail: Some("Directory".to_owned()),
                                documentation: None,
                                insert_text: None,
                                range: None,
                                filter_text: None,
                                sort_text: None,
                            });
                        }
                    } else if let Some(stem) = name
                        .strip_suffix(".d.ets")
                        .or_else(|| name.strip_suffix(".ets"))
                        .or_else(|| name.strip_suffix(".d.ts"))
                        .or_else(|| name.strip_suffix(".ts"))
                        && (file_prefix.is_empty()
                            || stem.to_ascii_lowercase().starts_with(&file_prefix))
                    {
                        let label = format!("{rel_dir}/{stem}");
                        items.push(CompletionItem {
                            additional_text_edits: Vec::new(),
                            resolve_id: None,
                            label,
                            kind: CompletionKind::Interface,
                            detail: Some(format!("Module ({name})")),
                            documentation: None,
                            insert_text: None,
                            range: None,
                            filter_text: None,
                            sort_text: None,
                        });
                    }
                }
            }
        }
        items.truncate(40);
        return items;
    }

    for (pkg, ver) in collect_ohpm_package_names(current_path) {
        if q.is_empty() || pkg.to_ascii_lowercase().contains(&q) {
            items.push(CompletionItem {
                additional_text_edits: Vec::new(),
                resolve_id: None,
                label: pkg,
                kind: CompletionKind::Interface,
                detail: Some(format!("OHPM Package ({ver})")),
                documentation: Some(
                    "Dependency declared in oh-package.json5 or oh_modules.".to_owned(),
                ),
                insert_text: None,
                range: None,
                filter_text: None,
                sort_text: None,
            });
        }
    }

    for (name, detail, doc) in HARMONY_KIT_MODULES
        .iter()
        .chain(HARMONY_OHOS_MODULES.iter())
    {
        if q.is_empty() || name.to_ascii_lowercase().contains(&q) {
            items.push(CompletionItem {
                additional_text_edits: Vec::new(),
                resolve_id: None,
                label: (*name).to_owned(),
                kind: CompletionKind::Interface,
                detail: Some((*detail).to_owned()),
                documentation: Some((*doc).to_owned()),
                insert_text: None,
                range: None,
                filter_text: None,
                sort_text: None,
            });
        }
    }

    items.truncate(40);
    items
}

fn utf16_col_to_byte(line: &str, column: u32) -> usize {
    let target = column as usize;
    let mut utf16 = 0usize;
    for (idx, ch) in line.char_indices() {
        if utf16 >= target {
            return idx;
        }
        utf16 += ch.len_utf16();
    }
    line.len()
}

fn byte_to_utf16_col(line: &str, byte: usize) -> u32 {
    line[..byte.min(line.len())]
        .chars()
        .map(char::len_utf16)
        .sum::<usize>() as u32
}

struct QuoteSpan {
    open: usize,
    close: Option<usize>,
}

fn quoted_spans(line: &str) -> Vec<QuoteSpan> {
    let bytes = line.as_bytes();
    let mut out = Vec::new();
    let mut i = 0usize;
    while i < bytes.len() {
        let b = bytes[i];
        if b == b'\'' || b == b'"' {
            let open = i;
            let mut j = i + 1;
            let mut close = None;
            while j < bytes.len() {
                if bytes[j] == b'\\' {
                    j += 2;
                    continue;
                }
                if bytes[j] == b {
                    close = Some(j);
                    break;
                }
                j += 1;
            }
            out.push(QuoteSpan { open, close });
            if let Some(c) = close {
                i = c + 1;
            } else {
                break;
            }
        } else {
            i += 1;
        }
    }
    out
}

fn keyword_boundary_before(before: &str, kw: &str) -> bool {
    let trimmed = before.trim_end();
    if !trimmed.ends_with(kw) {
        return false;
    }
    let idx = trimmed.len() - kw.len();
    idx == 0
        || !trimmed[..idx]
            .chars()
            .next_back()
            .is_some_and(|c| c.is_alphanumeric() || c == '_' || c == '$')
}

pub(super) enum ImportCompletionContext {
    Specifier {
        prefix: String,
        range: TextRange,
    },
    NamedSymbol {
        prefix: String,
        range: TextRange,
        specifier: String,
    },
}

pub(super) fn import_completion_context(
    content: &str,
    pos: TextPosition,
) -> Option<ImportCompletionContext> {
    let line = content.lines().nth(pos.line as usize)?;
    if !is_import_or_export_from_line(line.trim_start()) {
        return continued_clause(content, pos);
    }
    let cursor = utf16_col_to_byte(line, pos.column);
    let spans = quoted_spans(line);
    let spec_span = spans.iter().rev().find(|span| {
        let before = &line[..span.open];
        keyword_boundary_before(before, "from") || keyword_boundary_before(before, "import")
    })?;
    let inner_start = spec_span.open + 1;
    let inner_end = spec_span.close.unwrap_or(line.len());
    let spec_text = line.get(inner_start..inner_end).unwrap_or("").to_owned();
    if cursor >= inner_start && cursor <= inner_end {
        let prefix = line
            .get(inner_start..cursor.min(inner_end))
            .unwrap_or("")
            .to_owned();
        let range = TextRange {
            start: TextPosition {
                line: pos.line,
                column: byte_to_utf16_col(line, inner_start),
            },
            end: TextPosition {
                line: pos.line,
                column: byte_to_utf16_col(line, inner_end),
            },
        };
        return Some(ImportCompletionContext::Specifier { prefix, range });
    }
    if cursor < spec_span.open {
        let open_brace = line[..cursor].rfind('{')?;
        if line[open_brace + 1..cursor].contains('}') {
            return None;
        }
        let between = &line[cursor..spec_span.open];
        let has_from = between
            .split(|c: char| !(c.is_alphanumeric() || c == '_' || c == '$'))
            .any(|word| word == "from");
        if !has_from || spec_text.is_empty() {
            return None;
        }
        let mut word_start = cursor;
        while word_start > open_brace + 1 {
            let Some(prev) = line[..word_start].chars().next_back() else {
                break;
            };
            if prev.is_alphanumeric() || prev == '_' || prev == '$' {
                word_start -= prev.len_utf8();
            } else {
                break;
            }
        }
        let prefix = line.get(word_start..cursor).unwrap_or("").to_owned();
        let range = TextRange {
            start: TextPosition {
                line: pos.line,
                column: byte_to_utf16_col(line, word_start),
            },
            end: TextPosition {
                line: pos.line,
                column: byte_to_utf16_col(line, cursor),
            },
        };
        return Some(ImportCompletionContext::NamedSymbol {
            prefix,
            range,
            specifier: spec_text,
        });
    }
    None
}

// The line containing the caret need not contain either the import
// keyword or the module string. Keep edits confined to the current word.
fn continued_clause(content: &str, pos: TextPosition) -> Option<ImportCompletionContext> {
    let cursor = crate::text::offset_at(content, pos);
    let open = content[..cursor].rfind([';', '{', '}'])?;
    if !content[open..].starts_with('{') {
        return None;
    }
    let header = content[..open].rsplit('\n').next()?.trim_start();
    if !header.starts_with("import") && !header.starts_with("export") {
        return None;
    }
    let (clause, after) = content[cursor..].split_once('}')?;
    if clause.contains([';', '{']) {
        return None;
    }
    let after = after.trim_start().strip_prefix("from")?.trim_start();
    let quote = after.chars().next().filter(|c| matches!(c, '\'' | '"'))?;
    let (spec, _) = after[1..].split_once(quote)?;
    if spec.is_empty() || spec.contains(['\r', '\n']) {
        return None;
    }
    let ident = |c: char| c.is_alphanumeric() || matches!(c, '_' | '$');
    let prefix = content[open..cursor].rsplit(|c| !ident(c)).next()?;
    let tail = clause.split(|c| !ident(c)).next()?;
    Some(ImportCompletionContext::NamedSymbol {
        prefix: prefix.into(),
        specifier: spec.into(),
        range: crate::text::range_of(content, &(cursor - prefix.len()..cursor + tail.len())),
    })
}

fn resolve_sdk_module_file(
    spec: &str,
    sdk_ets_dirs: &[PathBuf],
    open_docs: &[(PathBuf, String)],
) -> Option<PathBuf> {
    if !valid_module_path(spec) {
        return None;
    }
    for ets in sdk_ets_dirs {
        for sub in ["api", "kits", "arkts", "component"] {
            let base = ets.join(sub).join(spec);
            if let Some(found) = probe_arkts_entry_file(&base, open_docs) {
                return Some(found);
            }
        }
    }
    None
}

pub(super) fn resolve_import_file_with_sdk(
    current_path: &Path,
    spec: &str,
    open_docs: &[(PathBuf, String)],
    sdk_ets_dirs: &[PathBuf],
) -> Option<PathBuf> {
    resolve_import_file(current_path, spec, open_docs)
        .or_else(|| resolve_sdk_module_file(spec, sdk_ets_dirs, open_docs))
}

fn is_ident(name: &str) -> bool {
    let mut chars = name.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    (first.is_alphabetic() || first == '_' || first == '$')
        && chars.all(|c| c.is_alphanumeric() || c == '_' || c == '$')
}

fn push_export(
    out: &mut Vec<(String, CompletionKind)>,
    seen: &mut HashSet<String>,
    name: &str,
    kind: CompletionKind,
) {
    if is_ident(name) && seen.insert(name.to_owned()) {
        out.push((name.to_owned(), kind));
    }
}

fn collect_module_exports(text: &str) -> Vec<(String, CompletionKind)> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for raw in text.lines() {
        let trimmed = raw.trim();
        if trimmed.is_empty()
            || trimmed.starts_with("//")
            || trimmed.starts_with('*')
            || trimmed.starts_with("/*")
        {
            continue;
        }
        let Some(rest) = trimmed.strip_prefix("export ") else {
            continue;
        };
        let rest = rest.trim_start();
        if rest.starts_with("default ") || rest == "default" {
            continue;
        }
        if let Some(brace_rest) = rest.strip_prefix('{') {
            if let Some(close) = brace_rest.find('}') {
                let inside = &brace_rest[..close];
                for part in inside.split(',') {
                    let part = part.trim().trim_start_matches("type ").trim();
                    if part.is_empty() {
                        continue;
                    }
                    if let Some((orig, alias)) = part.split_once(" as ") {
                        let alias = alias.trim();
                        push_export(&mut out, &mut seen, alias, CompletionKind::Variable);
                        let _ = orig;
                    } else {
                        push_export(&mut out, &mut seen, part, CompletionKind::Variable);
                    }
                }
            }
            continue;
        }
        let rest = rest.strip_prefix("declare ").unwrap_or(rest).trim_start();
        let rest = rest.strip_prefix("async ").unwrap_or(rest).trim_start();
        let rest = rest.strip_prefix("abstract ").unwrap_or(rest).trim_start();
        let kind = if rest.starts_with("function ") || rest.starts_with("function*") {
            Some(CompletionKind::Function)
        } else if rest.starts_with("class ") {
            Some(CompletionKind::Class)
        } else if rest.starts_with("struct ") {
            Some(CompletionKind::Struct)
        } else if rest.starts_with("interface ") {
            Some(CompletionKind::Interface)
        } else if rest.starts_with("enum ") {
            Some(CompletionKind::Class)
        } else if rest.starts_with("type ")
            || rest.starts_with("namespace ")
            || rest.starts_with("module ")
        {
            Some(CompletionKind::Interface)
        } else if rest.starts_with("const ") || rest.starts_with("let ") || rest.starts_with("var ")
        {
            Some(CompletionKind::Variable)
        } else {
            None
        };
        let Some(kind) = kind else {
            continue;
        };
        let after_kw = rest
            .split_once(char::is_whitespace)
            .map(|(_, tail)| tail)
            .unwrap_or("");
        let name_part = after_kw.trim_start_matches('*').trim_start();
        if let Some(ident) = take_ident(name_part) {
            push_export(&mut out, &mut seen, ident, kind);
        }
    }
    out
}

pub(super) fn complete_import_symbol_items(
    current_path: &Path,
    spec: &str,
    prefix: &str,
    range: TextRange,
    open_docs: &[(PathBuf, String)],
    sdk_ets_dirs: &[PathBuf],
) -> Vec<CompletionItem> {
    let Some(target) = resolve_import_file_with_sdk(current_path, spec, open_docs, sdk_ets_dirs)
    else {
        return Vec::new();
    };
    let Some(text) = load_doc_text(&target, open_docs) else {
        return Vec::new();
    };
    let q = prefix.to_ascii_lowercase();
    let mut items: Vec<CompletionItem> = collect_module_exports(&text)
        .into_iter()
        .filter(|(name, _)| {
            let lower = name.to_ascii_lowercase();
            q.is_empty() || lower.starts_with(&q) || lower.contains(&q)
        })
        .map(|(name, kind)| CompletionItem {
            additional_text_edits: Vec::new(),
            resolve_id: None,
            label: name,
            kind,
            detail: Some(format!("import from '{spec}'")),
            documentation: None,
            insert_text: None,
            range: Some(range),
            filter_text: None,
            sort_text: None,
        })
        .collect();
    items.sort_by_key(|item| {
        (
            !item.label.to_ascii_lowercase().starts_with(&q),
            item.label.to_ascii_lowercase(),
        )
    });
    items.truncate(80);
    items
}
