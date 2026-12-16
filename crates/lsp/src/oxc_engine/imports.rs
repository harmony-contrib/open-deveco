use std::path::{Path, PathBuf};

use open_deveco_core::{CompletionItem, CompletionKind, TextPosition};

use super::constants::{HARMONY_KIT_MODULES, HARMONY_OHOS_MODULES};

fn is_import_or_export_from_line(trimmed: &str) -> bool {
    trimmed.starts_with("import ")
        || trimmed.starts_with("import{")
        || trimmed.starts_with("import*")
        || (trimmed.starts_with("export ") && trimmed.contains("from"))
}

pub(super) fn extract_import_specifier_at(content: &str, pos: TextPosition) -> Option<String> {
    let line = content.lines().nth(pos.line as usize)?;
    if !is_import_or_export_from_line(line.trim_start()) {
        return None;
    }
    let chars: Vec<(usize, char)> = line.char_indices().collect();
    let target_col = pos.column as usize;
    let target_byte = chars
        .get(target_col)
        .map(|(b, _)| *b)
        .unwrap_or(line.len());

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
    let chars: Vec<(usize, char)> = line.char_indices().collect();
    let byte_end = chars
        .get(pos.column as usize)
        .map(|(b, _)| *b)
        .unwrap_or(line.len());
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
                let p = part.trim().strip_prefix("type ").unwrap_or(part.trim()).trim();
                if p == symbol {
                    return Some(spec.to_owned());
                }
                if let Some((orig, alias)) = p.split_once(" as ") {
                    if orig.trim() == symbol || alias.trim() == symbol {
                        return Some(spec.to_owned());
                    }
                }
            }
        }
        if let Some(ns) = clause.strip_prefix('*').and_then(|s| s.trim().strip_prefix("as ")) {
            if ns.trim() == symbol {
                return Some(spec.to_owned());
            }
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
    std::fs::read_to_string(path).ok()
}

pub(super) fn resolve_import_file(
    current_path: &Path,
    spec: &str,
    open_docs: &[(PathBuf, String)],
) -> Option<PathBuf> {
    if spec.starts_with("./") || spec.starts_with("../") {
        let base_dir = current_path.parent()?;
        let raw_target = base_dir.join(spec);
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

fn find_ohpm_pkg_dir(ancestor: &Path, spec: &str) -> Option<PathBuf> {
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
    let exists_or_open = |p: &Path| -> bool {
        open_docs.iter().any(|(d, _)| d == p) || p.is_file()
    };

    if exists_or_open(candidate) {
        return Some(candidate.to_path_buf());
    }
    for ext in ["ets", "d.ets", "ts", "d.ts"] {
        let with_ext = PathBuf::from(format!("{}.{ext}", candidate.display()));
        if exists_or_open(&with_ext) {
            return Some(with_ext);
        }
    }
    for idx_name in ["Index.ets", "index.ets", "index.d.ets", "index.d.ts", "index.ts"] {
        let child = candidate.join(idx_name);
        if exists_or_open(&child) {
            return Some(child);
        }
    }
    None
}

fn resolve_ohpm_package_entry(pkg_dir: &Path, open_docs: &[(PathBuf, String)]) -> Option<PathBuf> {
    let manifest_path = pkg_dir.join("oh-package.json5");
    if let Ok(raw) = std::fs::read_to_string(&manifest_path) {
        if let Ok(val) = json5::from_str::<serde_json::Value>(&raw) {
            for field in ["types", "main"] {
                if let Some(rel) = val.get(field).and_then(|v| v.as_str()) {
                    let candidate = pkg_dir.join(rel.trim_start_matches("./"));
                    if let Some(found) = probe_arkts_entry_file(&candidate, open_docs) {
                        return Some(found);
                    }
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
            if let Ok(raw) = std::fs::read_to_string(&mod_manifest) {
                if let Ok(val) = json5::from_str::<serde_json::Value>(&raw) {
                    let ver = val.get("version").and_then(|v| v.as_str()).unwrap_or("unknown");
                    let desc = val
                        .get("description")
                        .and_then(|v| v.as_str())
                        .unwrap_or("OHPM package");
                    return Some(format!("{spec}@{ver} — {desc}"));
                }
            }
        }
        let manifest = cur.join("oh-package.json5");
        if let Ok(raw) = std::fs::read_to_string(&manifest) {
            if let Ok(val) = json5::from_str::<serde_json::Value>(&raw) {
                for section in ["dependencies", "devDependencies", "dynamicDependencies", "overrides"] {
                    if let Some(ver) = val
                        .get(section)
                        .and_then(|d| d.get(spec))
                        .and_then(|v| v.as_str())
                    {
                        return Some(format!(
                            "{spec} ({ver}) declared in {}",
                            manifest.display()
                        ));
                    }
                }
            }
        }
        let lock_path = cur.join("oh-package-lock.json5");
        if let Ok(raw) = std::fs::read_to_string(&lock_path) {
            if let Ok(val) = json5::from_str::<serde_json::Value>(&raw) {
                if let Some(pkgs) = val.get("packages").and_then(|p| p.as_object()) {
                    for (key, entry) in pkgs {
                        if lock_key_pkg_name(key) == Some(spec) {
                            let ver = entry.get("version").and_then(|v| v.as_str()).unwrap_or("locked");
                            return Some(format!("{spec}@{ver} (oh-package-lock.json5)"));
                        }
                    }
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

fn scan_oh_modules_dir(oh_modules: &Path, seen: &mut std::collections::HashSet<String>, out: &mut Vec<(String, String)>) {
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
        if let Ok(raw) = std::fs::read_to_string(&manifest) {
            if let Ok(val) = json5::from_str::<serde_json::Value>(&raw) {
                for section in ["dependencies", "devDependencies", "dynamicDependencies", "overrides"] {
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
        }
        let lock_path = cur.join("oh-package-lock.json5");
        if let Ok(raw) = std::fs::read_to_string(&lock_path) {
            if let Ok(val) = json5::from_str::<serde_json::Value>(&raw) {
                if let Some(pkgs) = val.get("packages").and_then(|p| p.as_object()) {
                    for (key, entry) in pkgs {
                        if let Some(name) = lock_key_pkg_name(key) {
                            if seen.insert(name.to_owned()) {
                                let v = entry
                                    .get("version")
                                    .and_then(|x| x.as_str())
                                    .unwrap_or("locked")
                                    .to_owned();
                                out.push((name.to_owned(), v));
                            }
                        }
                    }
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
                        if file_prefix.is_empty() || name.to_ascii_lowercase().starts_with(&file_prefix) {
                            let label = format!("{rel_dir}/{name}");
                            items.push(CompletionItem {
                                label,
                                kind: CompletionKind::Interface,
                                detail: Some("Directory".to_owned()),
                                documentation: None,
                                insert_text: None,
                            });
                        }
                    } else if let Some(stem) = name
                        .strip_suffix(".d.ets")
                        .or_else(|| name.strip_suffix(".ets"))
                        .or_else(|| name.strip_suffix(".d.ts"))
                        .or_else(|| name.strip_suffix(".ts"))
                    {
                        if file_prefix.is_empty() || stem.to_ascii_lowercase().starts_with(&file_prefix) {
                            let label = format!("{rel_dir}/{stem}");
                            items.push(CompletionItem {
                                label,
                                kind: CompletionKind::Interface,
                                detail: Some(format!("Module ({name})")),
                                documentation: None,
                                insert_text: None,
                            });
                        }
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
                label: pkg,
                kind: CompletionKind::Interface,
                detail: Some(format!("OHPM Package ({ver})")),
                documentation: Some("Dependency declared in oh-package.json5 or oh_modules.".to_owned()),
                insert_text: None,
            });
        }
    }

    for (name, detail, doc) in HARMONY_KIT_MODULES.iter().chain(HARMONY_OHOS_MODULES.iter()) {
        if q.is_empty() || name.to_ascii_lowercase().contains(&q) {
            items.push(CompletionItem {
                label: (*name).to_owned(),
                kind: CompletionKind::Interface,
                detail: Some((*detail).to_owned()),
                documentation: Some((*doc).to_owned()),
                insert_text: None,
            });
        }
    }

    items.truncate(40);
    items
}
