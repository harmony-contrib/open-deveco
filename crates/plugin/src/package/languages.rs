//! Language resources are part of the package digest. Only query text goes
//! into the catalog. Large parser binaries are shared by the installed entry.
use super::{Language, PACKAGE_LIMIT, QuotaTier};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    sync::Arc,
};

pub(super) const CORE_WASM_HEADER: &[u8; 8] = b"\0asm\x01\0\0\0";

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Role {
    Snippets,
    TextMate,
    Highlights,
    Folds,
    Outline,
    Injections,
    Brackets,
    Indents,
    TextObjects,
    Runnables,
    Tasks,
    Overrides,
    Redactions,
}

pub(super) fn read(
    languages: &mut [Language],
    files: &mut BTreeMap<PathBuf, Arc<[u8]>>,
    mut load: impl FnMut(&str, QuotaTier) -> Result<Arc<[u8]>, String>,
) -> Result<BTreeMap<String, Arc<[u8]>>, String> {
    let mut grammars = BTreeMap::new();
    let mut text_files = BTreeSet::new();
    let mut expanded = 0;
    for language in languages {
        let wasm = &language.grammar_wasm;
        if !wasm.is_empty() && !grammars.contains_key(wasm) {
            if Path::new(wasm).extension().is_none_or(|ext| ext != "wasm") {
                return Err(format!("{wasm}: expected a .wasm grammar"));
            }
            let bytes = load(wasm, QuotaTier::GrammarWasm)?;
            if !bytes.starts_with(CORE_WASM_HEADER) {
                return Err(format!("{wasm}: expected a core Wasm module"));
            }
            files.insert(PathBuf::from(wasm), Arc::clone(&bytes));
            grammars.insert(wasm.clone(), bytes);
        }
        // Only an identical path in the same role may bypass load's
        // case-insensitive collision and duplicate-resource checks.
        for (role, name, source) in [
            (
                Role::Snippets,
                &language.snippet_file,
                &mut language.snippet_source,
            ),
            (
                Role::TextMate,
                &language.grammar_file,
                &mut language.grammar_source,
            ),
            (
                Role::Highlights,
                &language.query_files.highlights,
                &mut language.queries.highlights,
            ),
            (
                Role::Folds,
                &language.query_files.folds,
                &mut language.queries.folds,
            ),
            (
                Role::Outline,
                &language.query_files.outline,
                &mut language.queries.outline,
            ),
            (
                Role::Injections,
                &language.query_files.injections,
                &mut language.queries.injections,
            ),
            (
                Role::Brackets,
                &language.query_files.brackets,
                &mut language.queries.brackets,
            ),
            (
                Role::Indents,
                &language.query_files.indents,
                &mut language.queries.indents,
            ),
            (
                Role::TextObjects,
                &language.query_files.textobjects,
                &mut language.queries.textobjects,
            ),
            (
                Role::Runnables,
                &language.query_files.runnables,
                &mut language.queries.runnables,
            ),
            (
                Role::Tasks,
                &language.query_files.tasks,
                &mut language.queries.tasks,
            ),
            (
                Role::Overrides,
                &language.query_files.overrides,
                &mut language.queries.overrides,
            ),
            (
                Role::Redactions,
                &language.query_files.redactions,
                &mut language.queries.redactions,
            ),
        ] {
            if name.is_empty() {
                continue;
            }
            if !matches!(role, Role::Snippets | Role::TextMate)
                && Path::new(name).extension().is_none_or(|ext| ext != "scm")
            {
                return Err(format!("{name}: expected a .scm query"));
            }
            if text_files.insert((role, name.as_str())) {
                files.insert(PathBuf::from(name), load(name, QuotaTier::TextResource)?);
            }
            let bytes = &files[Path::new(name)];
            expanded += bytes.len() as u64;
            if expanded > PACKAGE_LIMIT {
                return Err("Expanded language resources exceed 32 MiB".into());
            }
            *source = std::str::from_utf8(bytes)
                .map_err(|e| format!("{name}: invalid UTF-8: {e}"))?
                .to_owned();
        }
        language.extra_snippet_sources.clear();
        for extra in &language.extra_snippet_files {
            if extra.is_empty() {
                continue;
            }
            if text_files.insert((Role::Snippets, extra.as_str())) {
                files.insert(PathBuf::from(extra), load(extra, QuotaTier::TextResource)?);
            }
            let bytes = &files[Path::new(extra)];
            expanded += bytes.len() as u64;
            if expanded > PACKAGE_LIMIT {
                return Err("Expanded language resources exceed 32 MiB".into());
            }
            let text = std::str::from_utf8(bytes)
                .map_err(|e| format!("{extra}: invalid UTF-8: {e}"))?
                .to_owned();
            language.extra_snippet_sources.push(text);
        }
    }
    Ok(grammars)
}

/// A supplemental provider never takes ownership of the target file type.
/// The trusted native adapter bindings are compiled into the application.
pub(super) fn validate_provider(language: &Language, builtin: bool) -> Result<(), String> {
    let native = !language.adapter.is_empty();
    if native
        && (!builtin
            || !matches!(
                language.adapter.as_str(),
                "arkts-lsp" | "oxk-format" | "oxk-lint" | "clangd" | "rust-analyzer" | "LSPServer"
            )
            || language.server
            || !language.providers.is_empty()
            || language.targets.is_empty())
    {
        return Err(format!("Invalid native adapter for {}", language.id));
    }
    if !language.targets.is_empty()
        && (!language.extensions.is_empty()
            || !language.filenames.is_empty()
            || language.targets.len() > 64
            || language
                .targets
                .iter()
                .any(|id| !super::valid_id(id) || *id == language.id)
            || language.targets.iter().collect::<BTreeSet<_>>().len() != language.targets.len()
            || !native && !language.server && language.providers.is_empty()
            || !language.grammar.is_empty()
            || !language.grammar_file.is_empty()
            || !language.patterns.is_empty()
            || !language.snippet_file.is_empty()
            || !language.extra_snippet_files.is_empty()
            || !language.snippets.is_empty())
    {
        return Err(format!("Invalid auxiliary provider {}", language.id));
    }
    if !language.methods.is_empty()
        && (!native && !language.server
            || language.methods.iter().any(|name| {
                !matches!(
                    name.as_str(),
                    "completion"
                        | "diagnostics"
                        | "format"
                        | "hover"
                        | "signatureHelp"
                        | "definition"
                        | "implementation"
                        | "references"
                        | "rename"
                        | "codeAction"
                        | "inlayHint"
                        | "documentHighlight"
                        | "codeLens"
                        | "linkedEditingRange"
                        | "semanticTokens"
                        | "foldingRange"
                        | "documentSymbol"
                        | "workspaceSymbol"
                )
            }))
    {
        return Err(format!(
            "Invalid language server methods for {}",
            language.id
        ));
    }
    Ok(())
}
