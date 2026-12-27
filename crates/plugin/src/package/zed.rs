//! Native Zed extension parsing (`extension.toml`), convention asset discovery,
//! and normalization into Open-DevEco `PluginManifest` / `Catalog` structures.
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};

use open_deveco_core::plugin::{
    Extension, GrammarQueries, IconTheme, Language, PackageFormat, SCHEMA_VERSION, Theme,
    ThemeAppearance, ZedExtensionManifest, ZedLanguageConfig, detect_package_format,
    normalize_hex_color, parse_zed_icon_theme_family, parse_zed_theme_family,
};
use serde_json::{Map, Value};

use super::languages::CORE_WASM_HEADER;
use super::{
    COMPONENT_LIMIT, GRAMMAR_LIMIT, MAX_ENTRIES, MAX_GRAMMAR_ENTRIES, PACKAGE_LIMIT, Package,
    QuotaTier, RESOURCE_LIMIT, check_resource, valid_id,
};

const COMPONENT_WASM_HEADER: &[u8; 8] = b"\0asm\x0d\0\x01\0";

static WASM_INSPECT_ENGINE: OnceLock<Option<wasmtime::Engine>> = OnceLock::new();

fn inspect_engine() -> Option<&'static wasmtime::Engine> {
    WASM_INSPECT_ENGINE
        .get_or_init(|| {
            let mut config = wasmtime::Config::new();
            config.wasm_component_model(true);
            wasmtime::Engine::new(&config).ok()
        })
        .as_ref()
}

/// Inspect a `extension.wasm` binary (if it is a WebAssembly component) for `zed:extension` imports.
pub(super) fn has_zed_wasm_import(bytes: &[u8]) -> bool {
    if !bytes.starts_with(COMPONENT_WASM_HEADER) {
        return false;
    }
    let Some(engine) = inspect_engine() else {
        return false;
    };
    let Ok(component) = wasmtime::component::Component::from_binary(engine, bytes) else {
        return false;
    };
    let ty = component.component_type();
    ty.imports(engine)
        .any(|(name, _)| name == "zed:extension" || name.starts_with("zed:extension/"))
}

/// Check optional `relative` path without following any symlinks; returns `Ok(None)` if absent.
pub(super) fn check_optional_file(base: &Path, relative: &str) -> Result<Option<PathBuf>, String> {
    let mut path = base.to_path_buf();
    for segment in relative.split('/') {
        path.push(segment);
        match fs::symlink_metadata(&path) {
            Ok(meta) if meta.is_symlink() => {
                return Err(format!("Symlink in package path {relative}"));
            }
            Ok(_) => {}
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(err) => return Err(format!("{relative}: {err}")),
        }
    }
    check_resource(base, relative).map(Some)
}

/// Reject symlinks along convention directories and detect whether Zed directory conventions exist.
fn has_zed_convention_dirs(base: &Path) -> Result<bool, String> {
    for dir in ["icon_themes", "grammars", "snippets"] {
        let candidate = base.join(dir);
        match fs::symlink_metadata(&candidate) {
            Ok(meta) if meta.is_symlink() => {
                return Err(format!("Symlink in package path {dir}"));
            }
            Ok(meta) if meta.is_dir() => return Ok(true),
            Ok(_) => {}
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
            Err(err) => return Err(format!("{dir}: {err}")),
        }
    }
    let themes_dir = base.join("themes");
    match fs::symlink_metadata(&themes_dir) {
        Ok(meta) if meta.is_symlink() => {
            return Err("Symlink in package path themes".into());
        }
        Ok(meta) if meta.is_dir() => {
            if !walk_dir_files(base, "themes", &["json"])?.is_empty() {
                return Ok(true);
            }
        }
        Ok(_) => {}
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
        Err(err) => return Err(format!("themes: {err}")),
    }
    Ok(!discover_language_dirs(base)?.is_empty())
}

pub(super) fn detect_dir_format(
    base: &Path,
    table: &toml::map::Map<String, toml::Value>,
    wasm_bytes: Option<&[u8]>,
) -> Result<PackageFormat, String> {
    let languages_is_table_array = table
        .get("languages")
        .and_then(toml::Value::as_array)
        .is_some_and(|items| items.iter().any(toml::Value::is_table));
    let has_zed_wasm = wasm_bytes.is_some_and(has_zed_wasm_import);
    let has_conventions = if table.contains_key("api_version") {
        false
    } else {
        has_zed_convention_dirs(base)?
    };
    Ok(detect_package_format(
        table.keys().map(String::as_str),
        languages_is_table_array,
        has_zed_wasm,
        has_conventions,
    ))
}

pub(super) fn normalize_zed_rel_path(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    let stripped = trimmed.strip_prefix("./").unwrap_or(trimmed);
    if stripped.is_empty()
        || stripped.contains(['\\', ':', '\0'])
        || stripped
            .split('/')
            .any(|seg| seg.is_empty() || seg == "." || seg == "..")
    {
        return Err(format!("Invalid package path {raw}"));
    }
    Ok(stripped.to_owned())
}

fn join_posix(prefix: &str, name: &str) -> String {
    if prefix.is_empty() {
        name.to_owned()
    } else {
        format!("{prefix}/{name}")
    }
}

fn walk_dir_files(base: &Path, subdir: &str, exts: &[&str]) -> Result<Vec<String>, String> {
    let root = base.join(subdir);
    match fs::symlink_metadata(&root) {
        Ok(meta) if meta.is_symlink() => return Err(format!("Symlink in package path {subdir}")),
        Ok(meta) if meta.is_dir() => {}
        Ok(_) => return Err(format!("Expected directory at {subdir}")),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(err) => return Err(format!("{subdir}: {err}")),
    }

    fn visit(
        abs_dir: &Path,
        rel_dir: &str,
        exts: &[&str],
        out: &mut Vec<String>,
    ) -> Result<(), String> {
        let mut entries = fs::read_dir(abs_dir)
            .map_err(|e| format!("{rel_dir}: {e}"))?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| format!("{rel_dir}: {e}"))?;
        entries.sort_by_key(|entry| entry.file_name());
        for entry in entries {
            let name = entry.file_name();
            let Some(name) = name.to_str() else {
                return Err(format!("Non UTF-8 file name inside {rel_dir}"));
            };
            let rel = join_posix(rel_dir, name);
            let abs = entry.path();
            let meta = fs::symlink_metadata(&abs).map_err(|e| format!("{rel}: {e}"))?;
            if meta.is_symlink() {
                return Err(format!("Symlink in package path {rel}"));
            }
            if meta.is_dir() {
                visit(&abs, &rel, exts, out)?;
            } else if meta.is_file() {
                let ext = Path::new(name)
                    .extension()
                    .and_then(|e| e.to_str())
                    .unwrap_or_default();
                if exts.is_empty()
                    || exts
                        .iter()
                        .any(|candidate| ext.eq_ignore_ascii_case(candidate))
                {
                    out.push(rel);
                }
            }
        }
        Ok(())
    }

    let mut out = Vec::new();
    visit(&root, subdir, exts, &mut out)?;
    out.sort();
    Ok(out)
}

fn discover_language_dirs(base: &Path) -> Result<Vec<String>, String> {
    let root = base.join("languages");
    match fs::symlink_metadata(&root) {
        Ok(meta) if meta.is_symlink() => return Err("Symlink in package path languages".into()),
        Ok(meta) if meta.is_dir() => {}
        Ok(_) => return Err("Expected directory at languages".into()),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(err) => return Err(format!("languages: {err}")),
    }
    let mut entries = fs::read_dir(&root)
        .map_err(|e| format!("languages: {e}"))?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| format!("languages: {e}"))?;
    entries.sort_by_key(|entry| entry.file_name());
    let mut dirs = Vec::new();
    for entry in entries {
        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            return Err("Non UTF-8 file name inside languages".into());
        };
        let rel_dir = join_posix("languages", name);
        let abs_dir = entry.path();
        let meta = fs::symlink_metadata(&abs_dir).map_err(|e| format!("{rel_dir}: {e}"))?;
        if meta.is_symlink() {
            return Err(format!("Symlink in package path {rel_dir}"));
        }
        if meta.is_dir() {
            let config_rel = join_posix(&rel_dir, "config.toml");
            if check_optional_file(base, &config_rel)?.is_some() {
                dirs.push(rel_dir);
            }
        }
    }
    dirs.sort();
    Ok(dirs)
}

fn merge_paths(explicit: &[String], discovered: Vec<String>) -> Result<Vec<String>, String> {
    let mut merged = Vec::new();
    let mut seen = BTreeSet::new();
    for raw in explicit {
        let normalized = normalize_zed_rel_path(raw)?;
        if seen.insert(normalized.to_ascii_lowercase()) {
            merged.push(normalized);
        }
    }
    for rel in discovered {
        if seen.insert(rel.to_ascii_lowercase()) {
            merged.push(rel);
        }
    }
    Ok(merged)
}

/// Strip `//` and `/* ... */` comments plus trailing commas in JSONC documents.
fn strip_jsonc(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut no_comments = String::with_capacity(text.len());
    let mut i = 0;
    let mut in_str = false;
    while i < bytes.len() {
        if in_str {
            if bytes[i] == b'\\' && i + 1 < bytes.len() {
                let end = next_char_end(text, i + 1);
                no_comments.push_str(&text[i..end]);
                i = end;
                continue;
            }
            if bytes[i] == b'"' {
                in_str = false;
            }
            let end = next_char_end(text, i);
            no_comments.push_str(&text[i..end]);
            i = end;
            continue;
        }
        if bytes[i] == b'"' {
            in_str = true;
            no_comments.push('"');
            i += 1;
        } else if bytes[i] == b'/' && bytes.get(i + 1) == Some(&b'/') {
            i += 2;
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
        } else if bytes[i] == b'/' && bytes.get(i + 1) == Some(&b'*') {
            i += 2;
            while i + 1 < bytes.len() && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
                i += 1;
            }
            i = (i + 2).min(bytes.len());
        } else {
            let end = next_char_end(text, i);
            no_comments.push_str(&text[i..end]);
            i = end;
        }
    }

    let cbytes = no_comments.as_bytes();
    let mut out = String::with_capacity(no_comments.len());
    let mut j = 0;
    in_str = false;
    while j < cbytes.len() {
        if in_str {
            if cbytes[j] == b'\\' && j + 1 < cbytes.len() {
                let end = next_char_end(&no_comments, j + 1);
                out.push_str(&no_comments[j..end]);
                j = end;
                continue;
            }
            if cbytes[j] == b'"' {
                in_str = false;
            }
            let end = next_char_end(&no_comments, j);
            out.push_str(&no_comments[j..end]);
            j = end;
            continue;
        }
        if cbytes[j] == b'"' {
            in_str = true;
            out.push('"');
            j += 1;
        } else if cbytes[j] == b',' {
            let mut k = j + 1;
            while k < cbytes.len() && cbytes[k].is_ascii_whitespace() {
                k += 1;
            }
            if matches!(cbytes.get(k), Some(b']' | b'}')) {
                j += 1;
                continue;
            }
            out.push(',');
            j += 1;
        } else {
            let end = next_char_end(&no_comments, j);
            out.push_str(&no_comments[j..end]);
            j = end;
        }
    }
    out
}

fn next_char_end(text: &str, start: usize) -> usize {
    start + text[start..].chars().next().map_or(1, char::len_utf8)
}

fn parse_json_lenient(bytes: &[u8], path: &str) -> Result<Value, String> {
    if let Ok(value) = serde_json::from_slice::<Value>(bytes) {
        return Ok(value);
    }
    let text = std::str::from_utf8(bytes).map_err(|e| format!("{path}: invalid UTF-8: {e}"))?;
    let stripped = strip_jsonc(text);
    serde_json::from_str::<Value>(&stripped).map_err(|e| format!("{path}: {e}"))
}

fn slugify_ident(raw: &str) -> String {
    let mut expanded = String::with_capacity(raw.len());
    for ch in raw.chars() {
        match ch {
            '+' => expanded.push('p'),
            '#' => expanded.push_str("sharp"),
            _ => expanded.push(ch),
        }
    }
    let mut out = String::with_capacity(expanded.len());
    let mut last_dash = true;
    for ch in expanded.chars() {
        if ch.is_ascii_alphanumeric() || ch == '_' {
            out.push(ch.to_ascii_lowercase());
            last_dash = false;
        } else if !last_dash {
            out.push('-');
            last_dash = true;
        }
    }
    while out.ends_with('-') {
        out.pop();
    }
    out
}

fn unique_scoped_id(prefix: &str, raw: &str, used: &mut BTreeSet<String>) -> String {
    let base_slug = slugify_ident(raw);
    let slug = if base_slug.is_empty() {
        "entry".to_owned()
    } else {
        base_slug
    };
    let mut candidate = format!("{prefix}.{slug}");
    let mut suffix = 2usize;
    while !used.insert(candidate.clone()) {
        candidate = format!("{prefix}.{slug}-{suffix}");
        suffix += 1;
    }
    candidate
}

fn parse_zed_themes(
    plugin_id: &str,
    path: &str,
    bytes: &[u8],
    used_ids: &mut BTreeSet<String>,
) -> Result<Vec<Theme>, String> {
    let value = parse_json_lenient(bytes, path)?;
    let obj = value
        .as_object()
        .ok_or_else(|| format!("{path}: expected a JSON object"))?;

    if obj.contains_key("themes") {
        return parse_zed_theme_family(plugin_id, path, obj, |theme_name| {
            unique_scoped_id(plugin_id, theme_name, used_ids)
        });
    }

    let mut theme: Theme = serde_json::from_value(value).map_err(|e| format!("{path}: {e}"))?;
    if theme.name.trim().is_empty() {
        return Err(format!("{path}: missing theme name"));
    }
    if !valid_id(&theme.id) || !theme.id.starts_with(&format!("{plugin_id}.")) {
        theme.id = unique_scoped_id(plugin_id, &theme.name, used_ids);
    } else if !used_ids.insert(theme.id.clone()) {
        return Err(format!("Invalid or duplicate theme ID: {}", theme.id));
    }
    validate_theme_colors(&theme, path)?;
    theme.plugin_id = plugin_id.to_owned();
    Ok(vec![theme])
}

pub(super) fn validate_theme_colors(theme: &Theme, source: &str) -> Result<(), String> {
    let syntax_colors = theme
        .syntax_styles
        .values()
        .flat_map(|s| s.color.iter().chain(s.background_color.iter()));
    let player_colors = theme.players.iter().flat_map(|p| {
        p.cursor
            .iter()
            .chain(p.background.iter())
            .chain(p.selection.iter())
    });
    let ansi_colors = theme.ansi.iter().filter(|s| !s.is_empty());
    for color in theme
        .colors
        .values()
        .chain(theme.syntax.values())
        .chain(syntax_colors)
        .chain(player_colors)
        .chain(ansi_colors)
        .chain(theme.accents.iter())
    {
        if normalize_hex_color(color).is_none() {
            return Err(format!("Expected #RRGGBB or #RRGGBBAA in {source}"));
        }
    }
    Ok(())
}

struct ParsedZedIconTheme {
    name: String,
    appearances: Vec<String>,
    referenced_icons: Vec<String>,
    entries: Vec<IconTheme>,
}

fn parse_zed_icon_theme(
    plugin_id: &str,
    path: &str,
    bytes: &[u8],
    used_ids: &mut BTreeSet<String>,
) -> Result<ParsedZedIconTheme, String> {
    let value = parse_json_lenient(bytes, path)?;
    let obj = value
        .as_object()
        .ok_or_else(|| format!("{path}: expected a JSON object"))?;
    let parsed = parse_zed_icon_theme_family(plugin_id, path, obj, |theme_name| {
        unique_scoped_id(plugin_id, theme_name, used_ids)
    })?;
    let stem = Path::new(path)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("icon-theme");
    let name = parsed
        .first()
        .map(|entry| entry.family.clone())
        .filter(|s| !s.is_empty())
        .or_else(|| {
            obj.get("name")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToOwned::to_owned)
        })
        .unwrap_or_else(|| stem.to_owned());

    let mut appearances = Vec::new();
    let mut refs = BTreeSet::new();
    for entry in &parsed {
        if let Some(app) = entry.appearance {
            let label = match app {
                ThemeAppearance::Light => "light",
                ThemeAppearance::Dark => "dark",
            };
            if !appearances.iter().any(|existing| existing == label) {
                appearances.push(label.to_owned());
            }
        }
        refs.extend(entry.referenced_paths());
    }
    Ok(ParsedZedIconTheme {
        name,
        appearances,
        referenced_icons: refs.into_iter().collect(),
        entries: parsed,
    })
}

fn load_zed_languages(
    base: &Path,
    plugin_id: &str,
    lang_dirs: &[String],
    grammars: &BTreeMap<String, Arc<[u8]>>,
    files: &mut BTreeMap<PathBuf, Arc<[u8]>>,
    load: &mut impl FnMut(&str, QuotaTier) -> Result<Arc<[u8]>, String>,
) -> Result<Vec<Language>, String> {
    let mut result = Vec::new();
    let mut used_ids = BTreeSet::new();
    let single_grammar = (grammars.len() == 1)
        .then(|| grammars.keys().next().cloned())
        .flatten();

    for raw_dir in lang_dirs {
        let dir_rel = raw_dir
            .strip_suffix("/config.toml")
            .unwrap_or(raw_dir.as_str())
            .trim_end_matches('/');
        let config_rel = join_posix(dir_rel, "config.toml");
        let cfg_bytes = load(&config_rel, QuotaTier::TextResource)?;
        let cfg_text = std::str::from_utf8(&cfg_bytes)
            .map_err(|e| format!("{config_rel}: invalid UTF-8: {e}"))?;
        let cfg: ZedLanguageConfig =
            toml::from_str(cfg_text).map_err(|e| format!("{config_rel}: {e}"))?;
        files.insert(PathBuf::from(&config_rel), cfg_bytes);

        let dir_name = Path::new(dir_rel)
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("language");
        let base_slug = slugify_ident(dir_name);
        let base_id = if base_slug.is_empty() || !valid_id(&base_slug) {
            "language".to_owned()
        } else {
            base_slug
        };
        let mut lang_id = base_id.clone();
        let mut suffix = 2usize;
        while !used_ids.insert(lang_id.clone()) {
            lang_id = format!("{base_id}-{suffix}");
            suffix += 1;
        }

        let mut grammar_name = cfg
            .grammar
            .as_deref()
            .map(str::trim)
            .filter(|g| !g.is_empty())
            .map(ToOwned::to_owned)
            .unwrap_or_else(|| lang_id.clone());
        if !valid_id(&grammar_name) || grammar_name.contains('.') {
            let slug = slugify_ident(&grammar_name);
            grammar_name = if slug.is_empty() {
                lang_id.clone()
            } else {
                slug
            };
        }

        let candidate_by_grammar = format!("grammars/{grammar_name}.wasm");
        let candidate_by_dir = format!("grammars/{dir_name}.wasm");
        let grammar_wasm = if grammars.contains_key(&candidate_by_grammar) {
            candidate_by_grammar
        } else if grammars.contains_key(&candidate_by_dir) {
            candidate_by_dir
        } else if cfg.grammar.is_none() && lang_dirs.len() == 1 {
            single_grammar.clone().unwrap_or_default()
        } else {
            String::new()
        };

        let scm_paths = walk_dir_files(base, dir_rel, &["scm"])?;
        let mut query_files = GrammarQueries::default();
        let mut queries = GrammarQueries::default();
        for scm_rel in scm_paths {
            let bytes = load(&scm_rel, QuotaTier::TextResource)?;
            let text = std::str::from_utf8(&bytes)
                .map_err(|e| format!("{scm_rel}: invalid UTF-8: {e}"))?
                .to_owned();
            let file_name = Path::new(&scm_rel)
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or_default();
            match file_name {
                "highlights.scm" => {
                    query_files.highlights = scm_rel.clone();
                    queries.highlights = text;
                }
                "folds.scm" => {
                    query_files.folds = scm_rel.clone();
                    queries.folds = text;
                }
                "outline.scm" => {
                    query_files.outline = scm_rel.clone();
                    queries.outline = text;
                }
                "injections.scm" => {
                    query_files.injections = scm_rel.clone();
                    queries.injections = text;
                }
                "brackets.scm" => {
                    query_files.brackets = scm_rel.clone();
                    queries.brackets = text;
                }
                "indents.scm" => {
                    query_files.indents = scm_rel.clone();
                    queries.indents = text;
                }
                "textobjects.scm" => {
                    query_files.textobjects = scm_rel.clone();
                    queries.textobjects = text;
                }
                "runnables.scm" => {
                    query_files.runnables = scm_rel.clone();
                    queries.runnables = text;
                }
                "tasks.scm" => {
                    query_files.tasks = scm_rel.clone();
                    queries.tasks = text;
                }
                "overrides.scm" => {
                    query_files.overrides = scm_rel.clone();
                    queries.overrides = text;
                }
                "redactions.scm" => {
                    query_files.redactions = scm_rel.clone();
                    queries.redactions = text;
                }
                _ => {}
            }
            files.insert(PathBuf::from(scm_rel), bytes);
        }

        let mut language = cfg.to_language(
            lang_id,
            plugin_id.to_owned(),
            grammar_name,
            grammar_wasm,
            query_files,
        );
        language.queries = queries;
        result.push(language);
    }

    Ok(result)
}

pub(super) fn read_zed_package(
    base: &Path,
    raw_manifest: Vec<u8>,
    optional_wasm: Option<Arc<[u8]>>,
    files: &mut BTreeMap<PathBuf, Arc<[u8]>>,
    load: &mut impl FnMut(&str, QuotaTier) -> Result<Arc<[u8]>, String>,
) -> Result<Package, String> {
    let zed: ZedExtensionManifest =
        toml::from_slice(&raw_manifest).map_err(|e| format!("extension.toml: {e}"))?;
    let mut manifest = zed.into_plugin_manifest()?;
    manifest.schema_version = SCHEMA_VERSION;

    if !valid_id(&manifest.id) || manifest.name.trim().is_empty() || manifest.name.len() > 128 {
        return Err("Invalid plugin id or name".into());
    }
    if manifest.repository.len() > 1024 || manifest.repository.chars().any(char::is_control) {
        return Err("Invalid plugin release metadata".into());
    }
    semver::Version::parse(&manifest.version).map_err(|e| format!("Plugin version: {e}"))?;

    let mut used_ext_ids: BTreeSet<String> = manifest
        .extensions
        .iter()
        .map(|ext| ext.id.clone())
        .collect();

    // 1. Themes (`themes` array + `themes/*.json`)
    let discovered_themes = walk_dir_files(base, "themes", &["json"])?;
    let theme_paths = merge_paths(&zed.themes, discovered_themes)?;
    manifest.themes = theme_paths.clone();
    let mut themes = Vec::new();
    let mut used_theme_ids = BTreeSet::new();
    for path in &theme_paths {
        let bytes = load(path, QuotaTier::Theme)?;
        themes.extend(parse_zed_themes(
            &manifest.id,
            path,
            &bytes,
            &mut used_theme_ids,
        )?);
        files.insert(PathBuf::from(path), bytes);
    }

    // 2. Icon themes (`icon_themes` + `icon_themes/*.json`) + `icons/**` assets
    let discovered_icon_themes = walk_dir_files(base, "icon_themes", &["json"])?;
    let icon_theme_paths = merge_paths(&zed.icon_themes, discovered_icon_themes)?;
    let discovered_icons = walk_dir_files(base, "icons", &["svg", "png", "webp", "ico"])?;
    let mut icon_assets: BTreeSet<String> = discovered_icons.into_iter().collect();
    let mut icon_themes = Vec::new();
    let mut used_icon_theme_ids = BTreeSet::new();

    for path in &icon_theme_paths {
        let bytes = load(path, QuotaTier::Theme)?;
        let ParsedZedIconTheme {
            name: icon_name,
            appearances,
            referenced_icons,
            entries: parsed_entries,
        } = parse_zed_icon_theme(&manifest.id, path, &bytes, &mut used_icon_theme_ids)?;
        for ref_icon in &referenced_icons {
            if check_optional_file(base, ref_icon)?.is_some() {
                icon_assets.insert(ref_icon.clone());
            }
        }
        icon_themes.extend(parsed_entries);
        let stem = Path::new(path)
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("icon-theme");
        let id = unique_scoped_id(
            &manifest.id,
            &format!("icon-theme-{stem}"),
            &mut used_ext_ids,
        );
        let mut config = Map::new();
        config.insert("name".into(), Value::String(icon_name));
        config.insert("path".into(), Value::String(path.clone()));
        config.insert(
            "appearances".into(),
            Value::Array(appearances.into_iter().map(Value::String).collect()),
        );
        config.insert(
            "referenced_icons".into(),
            Value::Array(referenced_icons.into_iter().map(Value::String).collect()),
        );
        manifest.extensions.push(Extension {
            plugin_id: manifest.id.clone(),
            id,
            point: "zed.iconTheme".into(),
            version: 1,
            config: Value::Object(config),
            executable: false,
        });
        files.insert(PathBuf::from(path), bytes);
    }

    let mut seen_icons = BTreeSet::new();
    for icon_path in icon_assets {
        if !files.contains_key(Path::new(&icon_path))
            && icon_path != "extension.wasm"
            && seen_icons.insert(icon_path.to_ascii_lowercase())
        {
            let bytes = load(&icon_path, QuotaTier::Icon)?;
            files.insert(PathBuf::from(icon_path), bytes);
        }
    }
    for icon_theme in &mut icon_themes {
        for rel in icon_theme.referenced_paths() {
            if let Some(bytes) = files.get(Path::new(&rel)) {
                icon_theme.assets.insert(rel, Arc::clone(bytes));
            }
        }
    }

    // 3. Grammars (`grammars/*.wasm`)
    let discovered_grammars = walk_dir_files(base, "grammars", &["wasm"])?;
    let mut grammars = BTreeMap::new();
    for wasm_path in discovered_grammars {
        let bytes = load(&wasm_path, QuotaTier::GrammarWasm)?;
        if !bytes.starts_with(CORE_WASM_HEADER) {
            return Err(format!("{wasm_path}: expected a core Wasm module"));
        }
        files.insert(PathBuf::from(&wasm_path), Arc::clone(&bytes));
        grammars.insert(wasm_path.clone(), bytes);

        let stem = Path::new(&wasm_path)
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("grammar")
            .to_owned();
        let id = unique_scoped_id(&manifest.id, &format!("grammar-{stem}"), &mut used_ext_ids);
        let mut config = Map::new();
        config.insert("grammar".into(), Value::String(stem.clone()));
        config.insert("path".into(), Value::String(wasm_path));
        if let Some(meta) = zed.grammars.get(&stem) {
            config.insert("repository".into(), Value::String(meta.repository.clone()));
            config.insert("rev".into(), Value::String(meta.rev.clone()));
            if let Some(subpath) = &meta.path {
                config.insert("subpath".into(), Value::String(subpath.clone()));
            }
        }
        manifest.extensions.push(Extension {
            plugin_id: manifest.id.clone(),
            id,
            point: "zed.grammar".into(),
            version: 1,
            config: Value::Object(config),
            executable: false,
        });
    }
    let mut seen_cached = BTreeSet::new();
    for (grammar_name, meta) in &zed.grammars {
        let wasm_path = format!("grammars/{grammar_name}.wasm");
        if grammars.contains_key(&wasm_path)
            || !valid_id(grammar_name)
            || grammar_name.contains('.')
        {
            continue;
        }
        let Some(bytes) = crate::grammar_cache::lookup_default_cached(grammar_name, meta)? else {
            continue;
        };
        if !seen_cached.insert(wasm_path.to_ascii_lowercase())
            || files
                .keys()
                .any(|existing| existing.to_string_lossy().eq_ignore_ascii_case(&wasm_path))
        {
            return Err(format!("Duplicate resource: {wasm_path}"));
        }
        account_cached_grammar(&grammars, &optional_wasm, files, bytes.len() as u64)?;
        files.insert(PathBuf::from(&wasm_path), Arc::clone(&bytes));
        grammars.insert(wasm_path.clone(), bytes);
        let id = unique_scoped_id(
            &manifest.id,
            &format!("grammar-{grammar_name}"),
            &mut used_ext_ids,
        );
        let mut config = Map::new();
        config.insert("grammar".into(), Value::String(grammar_name.clone()));
        config.insert("path".into(), Value::String(wasm_path));
        config.insert("repository".into(), Value::String(meta.repository.clone()));
        config.insert("rev".into(), Value::String(meta.rev.clone()));
        if let Some(subpath) = &meta.path {
            config.insert("subpath".into(), Value::String(subpath.clone()));
        }
        config.insert("cached".into(), Value::Bool(true));
        manifest.extensions.push(Extension {
            plugin_id: manifest.id.clone(),
            id,
            point: "zed.grammar".into(),
            version: 1,
            config: Value::Object(config),
            executable: false,
        });
    }

    // 4. Languages (`languages/*/config.toml` + `*.scm`)
    let discovered_lang_dirs = discover_language_dirs(base)?;
    let explicit_lang_dirs: Vec<String> = zed
        .languages
        .iter()
        .map(|raw| {
            normalize_zed_rel_path(raw).map(|rel| {
                rel.strip_suffix("/config.toml")
                    .unwrap_or(&rel)
                    .trim_end_matches('/')
                    .to_owned()
            })
        })
        .collect::<Result<Vec<_>, _>>()?;
    let lang_dirs = merge_paths(&explicit_lang_dirs, discovered_lang_dirs)?;
    manifest.languages =
        load_zed_languages(base, &manifest.id, &lang_dirs, &grammars, files, load)?;

    // 5. Snippets (`snippets` field + `snippets/**/*.json`)
    let explicit_snippets: Vec<String> =
        zed.snippet_paths().into_iter().map(str::to_owned).collect();
    let discovered_snippets = walk_dir_files(base, "snippets", &["json"])?;
    let snippet_paths = merge_paths(&explicit_snippets, discovered_snippets)?;
    for snippet_path in snippet_paths {
        let bytes = load(&snippet_path, QuotaTier::TextResource)?;
        let parsed = parse_json_lenient(&bytes, &snippet_path)?;
        let normalized_json =
            serde_json::to_string(&parsed).map_err(|e| format!("{snippet_path}: {e}"))?;
        let stem = Path::new(&snippet_path)
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("snippets");
        let id = unique_scoped_id(&manifest.id, &format!("snippets-{stem}"), &mut used_ext_ids);
        let mut config = Map::new();
        config.insert("path".into(), Value::String(snippet_path.clone()));
        manifest.extensions.push(Extension {
            plugin_id: manifest.id.clone(),
            id,
            point: "zed.snippets".into(),
            version: 1,
            config: Value::Object(config),
            executable: false,
        });
        let matched_idx = manifest
            .languages
            .iter()
            .position(|lang| lang.id.eq_ignore_ascii_case(stem));
        if let Some(idx) = matched_idx {
            let lang = &mut manifest.languages[idx];
            if lang.snippet_file.is_empty() {
                lang.snippet_file = snippet_path.clone();
                lang.snippet_source = normalized_json;
            } else {
                lang.extra_snippet_files.push(snippet_path.clone());
                lang.extra_snippet_sources.push(normalized_json);
            }
        } else {
            for lang in &mut manifest.languages {
                if lang.snippet_file.is_empty() {
                    lang.snippet_file = snippet_path.clone();
                    lang.snippet_source = normalized_json.clone();
                } else {
                    lang.extra_snippet_files.push(snippet_path.clone());
                    lang.extra_snippet_sources.push(normalized_json.clone());
                }
            }
        }
        files.insert(PathBuf::from(snippet_path), bytes);
    }

    // 5b. Debug adapter schemas (`[debug_adapters.<name>].schema_path`)
    for adapter in zed.debug_adapters.values() {
        let Some(raw_schema) = adapter
            .schema_path
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            continue;
        };
        let normalized = raw_schema.strip_prefix("./").unwrap_or(raw_schema);
        if normalized.contains('\\')
            || Path::new(normalized)
                .components()
                .any(|c| !matches!(c, std::path::Component::Normal(_)))
        {
            return Err(format!("Invalid debug adapter schema_path: {raw_schema}"));
        }
        if check_optional_file(base, normalized)?.is_some() {
            let bytes = load(normalized, QuotaTier::TextResource)?;
            serde_json::from_slice::<Value>(&bytes)
                .map_err(|e| format!("{normalized}: invalid JSON schema: {e}"))?;
            files.insert(PathBuf::from(normalized), bytes);
        }
    }

    // 6. Optional Wasm component (`extension.wasm` or built `target/wasm32-wasip2/release/<crate>.wasm`)
    if let Some(wasm_bytes) = optional_wasm {
        if !(wasm_bytes.starts_with(CORE_WASM_HEADER)
            || wasm_bytes.starts_with(COMPONENT_WASM_HEADER))
        {
            return Err("extension.wasm: expected a WebAssembly module or component".into());
        }
        let checked = if check_optional_file(base, "extension.wasm")?.is_some() {
            load("extension.wasm", QuotaTier::ComponentWasm)?
        } else if wasm_bytes.len() as u64 <= COMPONENT_LIMIT {
            wasm_bytes
        } else {
            return Err("extension.wasm exceeds size limit".into());
        };
        files.insert(PathBuf::from("extension.wasm"), checked);
        manifest.component = Some("extension.wasm".into());
    }

    // Pure Tree-sitter Wasm grammars and query packs run strictly inside the
    // isolated `--syntax-worker` child process and need no document permissions.

    verify_package_totals(&grammars, manifest.component.is_some(), files)?;
    let digest = super::compute_digest(files)?;
    Ok(Package {
        manifest,
        themes,
        icon_themes,
        digest,
        grammars,
        files: files.clone(),
    })
}

fn account_cached_grammar(
    grammars: &BTreeMap<String, Arc<[u8]>>,
    optional_wasm: &Option<Arc<[u8]>>,
    files: &BTreeMap<PathBuf, Arc<[u8]>>,
    bytes_len: u64,
) -> Result<(), String> {
    if bytes_len > GRAMMAR_LIMIT {
        return Err("Package resource exceeds size limit".into());
    }
    let wasm_entries = grammars.len() + usize::from(optional_wasm.is_some());
    if wasm_entries + 1 > MAX_GRAMMAR_ENTRIES {
        return Err("Too many Wasm package entries".into());
    }
    let non_icon_entries = files
        .keys()
        .filter(|path| QuotaTier::classify(&path.to_string_lossy()) != QuotaTier::Icon)
        .count();
    if non_icon_entries + 1 > MAX_ENTRIES {
        return Err("Too many non-icon package entries".into());
    }
    let total_bytes: u64 = files.values().map(|b| b.len() as u64).sum();
    if total_bytes
        .checked_add(bytes_len)
        .is_none_or(|sum| sum > PACKAGE_LIMIT)
    {
        return Err("Package exceeds size limit".into());
    }
    Ok(())
}

fn verify_package_totals(
    grammars: &BTreeMap<String, Arc<[u8]>>,
    has_component: bool,
    files: &BTreeMap<PathBuf, Arc<[u8]>>,
) -> Result<(), String> {
    if grammars.len() + usize::from(has_component) > MAX_GRAMMAR_ENTRIES {
        return Err("Too many Wasm package entries".into());
    }
    let non_icon_entries = files
        .keys()
        .filter(|path| QuotaTier::classify(&path.to_string_lossy()) != QuotaTier::Icon)
        .count();
    if non_icon_entries > MAX_ENTRIES {
        return Err("Too many non-icon package entries".into());
    }
    let total_bytes = files
        .values()
        .try_fold(0u64, |acc, b| acc.checked_add(b.len() as u64))
        .ok_or_else(|| "Package exceeds size limit".to_owned())?;
    if total_bytes > PACKAGE_LIMIT {
        return Err("Package exceeds size limit".into());
    }
    Ok(())
}

/// Read an `extension.wasm` binary if present inside `base`, or locate a built
/// Rust component artifact at `target/wasm32-wasip2/release/<crate>.wasm` without symlinks.
pub(super) fn read_optional_extension_wasm(
    base: &Path,
    table: Option<&toml::map::Map<String, toml::Value>>,
) -> Result<Option<Arc<[u8]>>, String> {
    if let Some(path) = check_optional_file(base, "extension.wasm")? {
        let bytes = super::read_bounded(&path, COMPONENT_LIMIT)?;
        return Ok(Some(bytes.into()));
    }
    let has_rust_lib = table
        .and_then(|t| t.get("lib"))
        .and_then(toml::Value::as_table)
        .is_some();
    if !has_rust_lib {
        return Ok(None);
    }
    let Some(cargo_path) = check_optional_file(base, "Cargo.toml")? else {
        return Ok(None);
    };
    let cargo_raw = super::read_bounded(&cargo_path, RESOURCE_LIMIT)?;
    let Ok(cargo_toml) = toml::from_slice::<toml::map::Map<String, toml::Value>>(&cargo_raw) else {
        return Ok(None);
    };
    let Some(pkg_name) = cargo_toml
        .get("package")
        .and_then(toml::Value::as_table)
        .and_then(|pkg| pkg.get("name"))
        .and_then(toml::Value::as_str)
    else {
        return Ok(None);
    };
    let lib_stem = pkg_name.trim().replace('-', "_");
    if !valid_id(&lib_stem) {
        return Ok(None);
    }
    let rel = format!("target/wasm32-wasip2/release/{lib_stem}.wasm");
    let Some(target_path) = check_optional_file(base, &rel)? else {
        return Ok(None);
    };
    let bytes = super::read_bounded(&target_path, COMPONENT_LIMIT)?;
    Ok(Some(bytes.into()))
}

/// Parse `extension.toml` for CLI inspection without loading the full archive tree.
pub(super) fn read_manifest_file(directory: &Path) -> Result<super::PluginManifest, String> {
    let path = check_resource(directory, "extension.toml")?;
    let raw = super::read_bounded(&path, RESOURCE_LIMIT)?;
    let table: toml::map::Map<String, toml::Value> =
        toml::from_slice(&raw).map_err(|e| format!("extension.toml: {e}"))?;
    match detect_dir_format(
        directory,
        &table,
        read_optional_extension_wasm(directory, Some(&table))?.as_deref(),
    )? {
        PackageFormat::OpenDevEco => {
            toml::from_slice(&raw).map_err(|e| format!("{}: {e}", path.display()))
        }
        PackageFormat::Zed => {
            let zed: ZedExtensionManifest =
                toml::from_slice(&raw).map_err(|e| format!("{}: {e}", path.display()))?;
            zed.into_plugin_manifest()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cached_zed_grammars_respect_package_quota_limits() {
        let mut grammars = BTreeMap::new();
        let mut files = BTreeMap::new();
        assert!(
            account_cached_grammar(&grammars, &None, &files, GRAMMAR_LIMIT + 1)
                .unwrap_err()
                .contains("size limit")
        );
        for idx in 0..MAX_GRAMMAR_ENTRIES {
            grammars.insert(
                format!("grammars/g{idx}.wasm"),
                Arc::<[u8]>::from(b"\0asm\x01\0\0\0".as_slice()),
            );
        }
        assert!(
            account_cached_grammar(&grammars, &None, &files, 8)
                .unwrap_err()
                .contains("Wasm package entries")
        );
        grammars.clear();
        files.insert(
            PathBuf::from("big.bin"),
            Arc::from(vec![0u8; PACKAGE_LIMIT as usize - 4]),
        );
        assert!(
            account_cached_grammar(&grammars, &None, &files, 8)
                .unwrap_err()
                .contains("size limit")
        );
        assert!(
            verify_package_totals(&grammars, false, &files).is_ok(),
            "within 32 MiB limit"
        );
        files.insert(PathBuf::from("extra.bin"), Arc::from(vec![0u8; 8]));
        assert!(
            verify_package_totals(&grammars, false, &files)
                .unwrap_err()
                .contains("size limit")
        );
    }
}
