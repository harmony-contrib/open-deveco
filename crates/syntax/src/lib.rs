//! Tree-sitter highlighting, folds and symbols. The editor can use this service
//! before opening a project, starting a server or installing any extensions.
mod builtin;
mod engine;
mod gutter;
mod interfaces;
mod semantic;
mod structure;
#[cfg(test)]
mod tests;
mod textmate;
#[cfg(not(target_env = "ohos"))]
mod worker;

use engine::{Engine, Snapshot, normalize_ranges};
use open_deveco_core::{
    CoreError, CoreResult, LexicalRanges, PluginHighlight, SyntaxService, SyntaxStructure,
    plugin::{
        Language, NoPlugins, PluginService,
        host::{
            PsiNodeInfo, PsiQueryResult, PsiSubtree, SyntaxNodeAtOptions, SyntaxQueryOptions,
            SyntaxSubtreeOptions,
        },
        psi::{validate_query_result, validate_subtree},
    },
};
#[cfg(not(target_env = "ohos"))]
use std::path::PathBuf;
use std::{
    collections::VecDeque,
    ops::Range,
    path::Path,
    sync::{Arc, Mutex, OnceLock},
};
#[cfg(not(target_env = "ohos"))]
pub use worker::serve as serve_worker;

enum Parser {
    Native(Engine),
    Interface(open_deveco_interop::idl::Dialect),
    #[cfg(not(target_env = "ohos"))]
    Guest(worker::Worker),
    TextMate(textmate::Grammar),
    Empty,
}

struct Document {
    parser: Parser,
    last: Option<(String, Arc<Snapshot>)>,
}

impl Document {
    fn ensure_tree(&mut self, text: &str) -> Result<(), String> {
        if let Some((previous, _)) = &self.last
            && previous == text
        {
            return Ok(());
        }
        match &mut self.parser {
            Parser::Native(engine) => engine.ensure_tree(text),
            #[cfg(not(target_env = "ohos"))]
            Parser::Guest(worker) => worker.ensure_tree(text),
            _ => Err("No Tree-sitter grammar registered".into()),
        }
    }

    fn parse(&mut self, text: &str) -> Result<Arc<Snapshot>, String> {
        if let Some((previous, snapshot)) = &self.last
            && previous == text
        {
            return Ok(snapshot.clone());
        }
        let output = match &mut self.parser {
            Parser::Native(engine) => engine.parse(text)?,
            Parser::Interface(dialect) => interfaces::snapshot(*dialect, text),
            #[cfg(not(target_env = "ohos"))]
            Parser::Guest(worker) => worker.parse(text)?,
            Parser::TextMate(grammar) => Snapshot {
                tokens: grammar
                    .scan(text)?
                    .into_iter()
                    .map(|v| (v.range, v.scope))
                    .collect(),
                ..Default::default()
            },
            Parser::Empty => Snapshot::default(),
        };
        let snapshot = Arc::new(output);
        self.last = Some((text.into(), snapshot.clone()));
        Ok(snapshot)
    }
}

#[derive(Default)]
struct CacheEntry {
    language: String,
    generation: Option<u64>,
    document: OnceLock<Result<Mutex<Document>, String>>,
}

pub struct SyntaxManager {
    plugins: Arc<dyn PluginService>,
    #[cfg(not(target_env = "ohos"))]
    worker: Option<PathBuf>,
    cache: Mutex<VecDeque<Arc<CacheEntry>>>,
}

impl Default for SyntaxManager {
    fn default() -> Self {
        Self::new(Arc::new(NoPlugins))
    }
}

fn inactive() -> CoreError {
    CoreError::InvalidInput("Inactive plugin language".into())
}

impl SyntaxManager {
    pub fn new(plugins: Arc<dyn PluginService>) -> Self {
        Self {
            plugins,
            #[cfg(not(target_env = "ohos"))]
            worker: None,
            cache: Mutex::default(),
        }
    }

    /// Only the host chooses this executable. No program path comes from a plugin.
    #[cfg(not(target_env = "ohos"))]
    pub fn with_worker(mut self, executable: PathBuf) -> Self {
        self.worker = Some(executable);
        self
    }

    pub fn refresh_plugins(&self) {
        self.cache
            .lock()
            .unwrap()
            .retain(|entry| entry.generation.is_none());
    }

    fn parser(
        &self,
        language: &str,
        registered: Option<(&Language, u64)>,
    ) -> Result<Parser, String> {
        let Some((entry, generation)) = registered else {
            use open_deveco_interop::idl::Dialect;
            let grammar = match language {
                "idl" => return Ok(Parser::Interface(Dialect::Idl)),
                "taihe" => return Ok(Parser::Interface(Dialect::Taihe)),
                "cangjie" => include_str!("../queries/cangjie/grammar.json"),
                "cmake" => include_str!("../queries/cmake/grammar.json"),
                _ => return Engine::native(language, &Default::default()).map(Parser::Native),
            };
            return textmate::Grammar::compile(&Language {
                grammar_source: grammar.into(),
                ..Default::default()
            })
            .map(Parser::TextMate);
        };
        if !entry.grammar_wasm.is_empty() {
            #[cfg(target_env = "ohos")]
            {
                let _ = generation;
                Err("Wasm syntax workers require a desktop host".into())
            }
            #[cfg(not(target_env = "ohos"))]
            {
                let path = self
                    .worker
                    .as_deref()
                    .ok_or("No isolated syntax worker configured")?;
                let bytes = self.plugins.grammar_bytes(generation, &entry.id)?;
                worker::Worker::start(path, &entry.grammar, &entry.queries, &bytes)
                    .map(Parser::Guest)
            }
        } else if !entry.grammar.is_empty() {
            Engine::native(&entry.grammar, &entry.queries).map(Parser::Native)
        } else if !entry.grammar_source.is_empty() || !entry.patterns.is_empty() {
            textmate::Grammar::compile(entry).map(Parser::TextMate)
        } else {
            Ok(Parser::Empty)
        }
    }

    // Never hold the cache lock during compilation, IPC or parsing. A concurrent
    // lookup of the same grammar waits for its initializer only.
    fn snapshot(&self, language: &str, text: &str) -> CoreResult<Arc<Snapshot>> {
        self.with_document(language, text, |_, snapshot| Ok(snapshot))
    }

    /// Return only named nodes of the currently supplied source. The worker
    /// and its last parsed document stay locked together across both requests.
    pub fn syntax_tree(
        &self,
        language: &str,
        text: &str,
    ) -> CoreResult<Vec<open_deveco_core::plugin::host::SyntaxNode>> {
        self.with_document_tree(language, text, |parser| {
            let nodes = match parser {
                Parser::Native(engine) => engine.nodes()?,
                #[cfg(not(target_env = "ohos"))]
                Parser::Guest(worker) => worker.nodes()?,
                _ => return Err("No Tree-sitter grammar registered".into()),
            };
            if nodes.len() > 4096
                || nodes.iter().enumerate().any(|(i, n)| {
                    n.kind.len() > 128
                        || n.field.as_ref().is_some_and(|f| f.len() > 128)
                        || text.get(n.start..n.end).is_none()
                        || n.parent.is_some_and(|p| {
                            let p = p as usize;
                            p >= i || nodes[p].start > n.start || nodes[p].end < n.end
                        })
                })
            {
                return Err("Invalid syntax node sequence".into());
            }
            Ok(nodes)
        })
    }

    pub fn syntax_query(
        &self,
        language: &str,
        text: &str,
        options: &SyntaxQueryOptions,
    ) -> CoreResult<PsiQueryResult> {
        let result = self.with_document_tree(language, text, |parser| match parser {
            Parser::Native(engine) => engine.syntax_query(options),
            #[cfg(not(target_env = "ohos"))]
            Parser::Guest(worker) => worker.syntax_query(options),
            _ => Err("No Tree-sitter grammar registered".into()),
        })?;
        validate_query_result(text, &result).map_err(CoreError::ProcessFailed)?;
        Ok(result)
    }

    pub fn syntax_node_at(
        &self,
        language: &str,
        text: &str,
        options: &SyntaxNodeAtOptions,
    ) -> CoreResult<PsiNodeInfo> {
        let node = self.with_document_tree(language, text, |parser| match parser {
            Parser::Native(engine) => engine.syntax_node_at(options),
            #[cfg(not(target_env = "ohos"))]
            Parser::Guest(worker) => worker.syntax_node_at(options),
            _ => Err("No Tree-sitter grammar registered".into()),
        })?;
        if node.kind.is_empty() || node.slice(text).is_none() {
            return Err(CoreError::ProcessFailed(
                "Invalid syntax node offset".into(),
            ));
        }
        Ok(node)
    }

    pub fn syntax_subtree(
        &self,
        language: &str,
        text: &str,
        options: &SyntaxSubtreeOptions,
    ) -> CoreResult<PsiSubtree> {
        let subtree = self.with_document_tree(language, text, |parser| match parser {
            Parser::Native(engine) => engine.syntax_subtree(options),
            #[cfg(not(target_env = "ohos"))]
            Parser::Guest(worker) => worker.syntax_subtree(options),
            _ => Err("No Tree-sitter grammar registered".into()),
        })?;
        validate_subtree(text, &subtree).map_err(CoreError::ProcessFailed)?;
        Ok(subtree)
    }

    fn with_document_tree<T>(
        &self,
        language: &str,
        text: &str,
        read: impl FnOnce(&mut Parser) -> Result<T, String>,
    ) -> CoreResult<T> {
        self.with_parser(language, text, false, |parser, _| read(parser))
    }

    fn with_document<T>(
        &self,
        language: &str,
        text: &str,
        read: impl FnOnce(&mut Parser, Arc<Snapshot>) -> Result<T, String>,
    ) -> CoreResult<T> {
        self.with_parser(language, text, true, |parser, snapshot| {
            read(parser, snapshot.expect("snapshot requested"))
        })
    }

    fn with_cached_document<T>(
        &self,
        language: &str,
        read: impl FnOnce(&mut Document) -> Result<T, String>,
    ) -> CoreResult<T> {
        let catalog = self.plugins.catalog();
        let registration = if let Some(id) = language.strip_prefix("plugin:") {
            let item = catalog
                .languages
                .iter()
                .find(|lang| lang.id == id)
                .ok_or_else(inactive)?;
            Some((item, catalog.generation))
        } else {
            None
        };
        let generation = registration.map(|(_, g)| g);
        let entry = {
            let mut cache = self.cache.lock().unwrap();
            cache.retain(|item| item.generation.is_none_or(|g| g == catalog.generation));
            let old = cache
                .iter()
                .position(|item| item.language == language && item.generation == generation)
                .and_then(|i| cache.remove(i));
            let current = old.unwrap_or_else(|| {
                Arc::new(CacheEntry {
                    language: language.into(),
                    generation,
                    ..Default::default()
                })
            });
            cache.push_front(current.clone());
            cache.truncate(12);
            current
        };
        let document = entry
            .document
            .get_or_init(|| {
                self.parser(language, registration)
                    .map(|parser| Mutex::new(Document { parser, last: None }))
            })
            .as_ref()
            .map_err(|error| CoreError::InvalidInput(error.clone()))?;
        let mut document = document.lock().unwrap();
        let output = read(&mut document).map_err(CoreError::ProcessFailed)?;
        drop(document);
        if generation.is_some_and(|g| g != self.plugins.catalog().generation) {
            return Err(inactive());
        }
        Ok(output)
    }

    fn with_parser<T>(
        &self,
        language: &str,
        text: &str,
        collect_snapshot: bool,
        read: impl FnOnce(&mut Parser, Option<Arc<Snapshot>>) -> Result<T, String>,
    ) -> CoreResult<T> {
        let limit = if language.starts_with("plugin:") {
            512 * 1024
        } else {
            2 * 1024 * 1024
        };
        if text.len() > limit {
            return Err(CoreError::InvalidInput(
                "Syntax input exceeds document size limit".into(),
            ));
        }
        self.with_cached_document(language, |document| {
            let snapshot = if collect_snapshot {
                Some(document.parse(text)?)
            } else {
                document.ensure_tree(text)?;
                None
            };
            read(&mut document.parser, snapshot)
        })
    }

    /// Comment and string literal ranges for workspace search scope filters.
    /// Returns `None` when the document's language has no lexical grammar.
    pub fn lexical_ranges(&self, path: &Path, text: &str) -> CoreResult<Option<LexicalRanges>> {
        let Some(language) = self.language_for_content(path, text) else {
            return Ok(None);
        };
        let limit = if language.starts_with("plugin:") {
            512 * 1024
        } else {
            2 * 1024 * 1024
        };
        if text.len() > limit {
            return Ok(None);
        }
        let ranges =
            self.with_cached_document(&language, |document| match &mut document.parser {
                Parser::Native(engine) => {
                    engine.ensure_tree(text)?;
                    engine.lexical_ranges()
                }
                #[cfg(not(target_env = "ohos"))]
                Parser::Guest(worker) => {
                    worker.ensure_tree(text)?;
                    worker.lexical_ranges()
                }
                Parser::TextMate(grammar) => {
                    let tokens = grammar.scan(text)?;
                    Ok(lexical_ranges_from_scopes(
                        tokens.into_iter().map(|token| (token.range, token.scope)),
                    ))
                }
                Parser::Interface(dialect) => {
                    let snapshot = interfaces::snapshot(*dialect, text);
                    Ok(lexical_ranges_from_scopes(snapshot.tokens))
                }
                Parser::Empty => Ok(LexicalRanges::default()),
            })?;
        Ok(Some(ranges))
    }

    fn scopes(
        &self,
        language: &str,
        text: &str,
        offset: usize,
        depth: u8,
        budget: &mut usize,
        output: &mut Vec<PluginHighlight>,
    ) -> CoreResult<()> {
        let snapshot = self.snapshot(language, text)?;
        for (range, scope) in &snapshot.tokens {
            if output.len() == 32_768 {
                break;
            }
            if text.get(range.clone()).is_some() {
                output.push(PluginHighlight {
                    range: offset + range.start..offset + range.end,
                    scope: scope.clone(),
                });
            }
        }
        if depth < 3 {
            let catalog = self.plugins.catalog();
            for (range, raw_id) in &snapshot.injections {
                if *budget == 0 || output.len() == 32_768 {
                    break;
                }
                let Some(target) = resolve_injection_target(raw_id, &catalog) else {
                    continue;
                };
                if target == language && range.start == 0 && range.end == text.len() {
                    continue;
                }
                if let Some(inner) = text.get(range.clone()) {
                    *budget -= 1;
                    self.scopes(
                        &target,
                        inner,
                        offset + range.start,
                        depth + 1,
                        budget,
                        output,
                    )?;
                }
            }
            for group in &snapshot.combined_injections {
                if *budget == 0 || output.len() == 32_768 {
                    break;
                }
                let Some(target) = resolve_injection_target(&group.language, &catalog) else {
                    continue;
                };
                if target == language
                    && group.ranges.len() == 1
                    && group.ranges[0].start == 0
                    && group.ranges[0].end == text.len()
                {
                    continue;
                }
                let max_bytes = if target.starts_with("plugin:") {
                    512 * 1024
                } else {
                    2 * 1024 * 1024
                };
                let mut combined = String::new();
                let mut segments = Vec::with_capacity(group.ranges.len());
                for range in &group.ranges {
                    let Some(piece) = text.get(range.clone()) else {
                        continue;
                    };
                    let sep = usize::from(!combined.is_empty());
                    if combined.len() + sep + piece.len() > max_bytes {
                        break;
                    }
                    if sep == 1 {
                        combined.push('\n');
                    }
                    let start = combined.len();
                    combined.push_str(piece);
                    segments.push((start..combined.len(), range.start));
                }
                if combined.is_empty() {
                    continue;
                }
                *budget -= 1;
                let mut inner_tokens = Vec::new();
                self.scopes(&target, &combined, 0, depth + 1, budget, &mut inner_tokens)?;
                for token in inner_tokens {
                    if output.len() == 32_768 {
                        break;
                    }
                    for (seg_range, orig_start) in &segments {
                        let start = token.range.start.max(seg_range.start);
                        let end = token.range.end.min(seg_range.end);
                        if start < end {
                            let mapped_start = offset + orig_start + (start - seg_range.start);
                            let mapped_end = offset + orig_start + (end - seg_range.start);
                            output.push(PluginHighlight {
                                range: mapped_start..mapped_end,
                                scope: token.scope.clone(),
                            });
                            if output.len() == 32_768 {
                                break;
                            }
                        }
                    }
                }
            }
        }
        Ok(())
    }

    /// Resolve a file or extensionless first-line buffer (`#!` / `first_line_pattern`) to a syntax target.
    pub fn language_for_content(&self, path: &Path, text: &str) -> Option<String> {
        let catalog = self.plugins.catalog();
        if let Some(plugin_lang) = catalog.language_for_path(path)
            && (plugin_lang.is_highlighted() || builtin::for_path(path).is_none())
        {
            return Some(format!("plugin:{}", plugin_lang.id));
        }
        if let Some(id) = builtin::for_path(path) {
            return Some(id.to_owned());
        }
        let first_line = first_line_prefix(text)?;
        if let Some(plugin_lang) = catalog.languages.iter().find(|l| {
            l.targets.is_empty()
                && !l.first_line_pattern.is_empty()
                && first_line_matches(&l.first_line_pattern, first_line)
        }) {
            return Some(format!("plugin:{}", plugin_lang.id));
        }
        builtin_first_line(first_line).map(str::to_owned)
    }
}

fn lexical_ranges_from_scopes(
    tokens: impl IntoIterator<Item = (Range<usize>, String)>,
) -> LexicalRanges {
    let mut comments = Vec::new();
    let mut strings = Vec::new();
    for (range, scope) in tokens {
        if range.is_empty() {
            continue;
        }
        if scope == "comment" || scope.starts_with("comment.") {
            comments.push(range);
        } else if scope == "string" || scope.starts_with("string.") {
            strings.push(range);
        }
    }
    LexicalRanges {
        comments: normalize_ranges(comments),
        strings: normalize_ranges(strings),
    }
}

fn first_line_prefix(text: &str) -> Option<&str> {
    let raw = text.lines().next()?.trim_end_matches('\r');
    if raw.is_empty() {
        return None;
    }
    let cap = raw
        .char_indices()
        .take_while(|(idx, _)| *idx < 1024)
        .last()
        .map_or(0, |(idx, ch)| idx + ch.len_utf8());
    let slice = &raw[..cap];
    (!slice.is_empty()).then_some(slice)
}

fn first_line_matches(pattern: &str, line: &str) -> bool {
    if pattern.is_empty() || pattern.len() > 512 {
        return false;
    }
    onig::Regex::new(pattern).is_ok_and(|re| re.is_match(line))
}

fn builtin_first_line(line: &str) -> Option<&'static str> {
    let rest = line.strip_prefix("#!")?.trim_start();
    let token = if let Some(after_env) = rest.strip_prefix("/usr/bin/env") {
        after_env
            .split_whitespace()
            .find(|part| !part.starts_with('-'))?
    } else {
        rest.split_whitespace()
            .next()?
            .rsplit('/')
            .next()
            .unwrap_or_default()
    };
    Some(match token.to_ascii_lowercase().as_str() {
        "sh" | "bash" | "zsh" | "ash" | "dash" => "bash",
        "python" | "python3" | "python2" => "python",
        "node" | "nodejs" => "javascript",
        "ts-node" | "tsx" => "typescript",
        _ => return None,
    })
}

fn resolve_injection_target(
    raw: &str,
    catalog: &open_deveco_core::plugin::Catalog,
) -> Option<String> {
    let candidate = raw.trim();
    if candidate.is_empty() {
        return None;
    }
    let first_word = candidate
        .split(|c: char| c.is_ascii_whitespace() || matches!(c, ',' | ';' | ':'))
        .next()
        .unwrap_or(candidate)
        .trim();
    for probe in [candidate, first_word] {
        if probe.is_empty() {
            continue;
        }
        if let Some(id) = probe.strip_prefix("plugin:") {
            if catalog
                .languages
                .iter()
                .any(|l| l.id == id && l.is_highlighted())
            {
                return Some(format!("plugin:{id}"));
            }
            continue;
        }
        if let Some(lang) = catalog.languages.iter().find(|l| {
            l.targets.is_empty()
                && l.is_highlighted()
                && (l.id.eq_ignore_ascii_case(probe)
                    || (!l.code_fence_block_name.is_empty()
                        && l.code_fence_block_name.eq_ignore_ascii_case(probe))
                    || l.name.eq_ignore_ascii_case(probe)
                    || l.extensions.iter().any(|e| e.eq_ignore_ascii_case(probe)))
        }) {
            return Some(format!("plugin:{}", lang.id));
        }
        let canonical = match probe.to_ascii_lowercase().as_str() {
            "c++" | "cxx" => "cpp",
            "js" => "javascript",
            "ts" => "typescript",
            "sh" | "shell" | "zsh" => "bash",
            "py" => "python",
            "yml" => "yaml",
            "md" => "markdown",
            "htm" => "html",
            "ets" => "arkts",
            other => {
                if let Some(&builtin) = builtin::LANGUAGES.iter().find(|b| **b == other) {
                    builtin
                } else if other == "markdown_inline" {
                    "markdown_inline"
                } else {
                    continue;
                }
            }
        };
        return Some(canonical.into());
    }
    None
}

impl SyntaxService for SyntaxManager {
    fn syntax_tree(
        &self,
        language: &str,
        text: &str,
    ) -> CoreResult<Vec<open_deveco_core::plugin::host::SyntaxNode>> {
        SyntaxManager::syntax_tree(self, language, text)
    }

    fn syntax_query(
        &self,
        language: &str,
        text: &str,
        options: &SyntaxQueryOptions,
    ) -> CoreResult<PsiQueryResult> {
        SyntaxManager::syntax_query(self, language, text, options)
    }

    fn syntax_node_at(
        &self,
        language: &str,
        text: &str,
        options: &SyntaxNodeAtOptions,
    ) -> CoreResult<PsiNodeInfo> {
        SyntaxManager::syntax_node_at(self, language, text, options)
    }

    fn syntax_subtree(
        &self,
        language: &str,
        text: &str,
        options: &SyntaxSubtreeOptions,
    ) -> CoreResult<PsiSubtree> {
        SyntaxManager::syntax_subtree(self, language, text, options)
    }

    fn languages(&self) -> &'static [&'static str] {
        builtin::LANGUAGES
    }

    fn language_for_path(&self, path: &Path) -> Option<&'static str> {
        builtin::for_path(path)
    }

    fn language_for_content(&self, path: &Path, text: &str) -> Option<String> {
        SyntaxManager::language_for_content(self, path, text)
    }

    fn lexical_ranges(&self, path: &Path, text: &str) -> CoreResult<Option<LexicalRanges>> {
        SyntaxManager::lexical_ranges(self, path, text)
    }

    fn highlight(&self, language: &str, text: &str) -> CoreResult<Vec<PluginHighlight>> {
        let mut tokens = Vec::new();
        let catalog = self.plugins.catalog();
        self.scopes(language, text, 0, 0, &mut 64, &mut tokens)?;
        // Large native files can still be highlighted locally. Keep all
        // guest document transfers within the same limit as plugin grammars.
        if text.len() > 512 * 1024 {
            return Ok(tokens);
        }
        let id = language.strip_prefix("plugin:").unwrap_or(language);
        let (family, specific) = match language {
            "arkts" => ("arkts", "ets"),
            "javascript" => ("typescript", "javascript"),
            "tsx" => ("typescript", "typescriptreact"),
            "jsx" => ("typescript", "javascriptreact"),
            "c" => ("cpp", "c"),
            "json" => ("json5", "json"),
            _ => (id, id),
        };
        let mut providers: Vec<_> = catalog
            .languages
            .iter()
            .filter(|l| {
                (language.starts_with("plugin:") && l.id == id
                    || l.targets.iter().any(|t| t == family || t == specific))
                    && l.providers.iter().any(|p| p == "semanticTokens")
            })
            .collect();
        providers.sort_by(|a, b| b.priority.cmp(&a.priority).then_with(|| a.id.cmp(&b.id)));
        let mut seen = std::collections::HashSet::new();
        for provider in providers {
            if self.plugins.catalog().generation != catalog.generation {
                return Err(inactive());
            }
            match self.semantic_tokens(catalog.generation, &provider.id, id, text) {
                Ok(items) => {
                    let stop = provider.exclusive && !items.is_empty();
                    tokens.extend(
                        items
                            .into_iter()
                            .filter(|t| seen.len() < 32768 && seen.insert(t.range.clone())),
                    );
                    if stop || seen.len() >= 32768 {
                        break;
                    }
                }
                Err(_) if self.plugins.catalog().generation != catalog.generation => {
                    return Err(inactive());
                }
                Err(e) if provider.targets.is_empty() && tokens.is_empty() => return Err(e),
                Err(e) => log::warn!("Semantic tokens from {}: {e}", provider.id),
            }
        }
        Ok(tokens)
    }

    fn gutter_tests(
        &self,
        path: &Path,
        content: &str,
    ) -> CoreResult<Vec<open_deveco_core::GutterTestMarker>> {
        gutter::tests(self, path, content)
    }

    fn gutter_previews(
        &self,
        path: &Path,
        content: &str,
    ) -> CoreResult<Vec<open_deveco_core::GutterPreviewMarker>> {
        gutter::previews(self, path, content)
    }

    fn structure(&self, language: &str, path: &Path, text: &str) -> CoreResult<SyntaxStructure> {
        let catalog = self.plugins.catalog();
        let snapshot = self.snapshot(language, text)?;
        let mut tree = snapshot.structure(path, text);
        let owner = language
            .strip_prefix("plugin:")
            .and_then(|id| catalog.languages.iter().find(|l| l.id == id));
        tree.runnables.retain(|region| {
            owner.is_some_and(|l| {
                catalog
                    .commands
                    .iter()
                    .any(|c| c.id == region.kind && c.plugin_id == l.plugin_id)
            })
        });
        for task in &snapshot.tasks {
            if tree.runnables.len() >= 256 {
                break;
            }
            if !task.range.is_empty()
                && text.get(task.range.clone()).is_some()
                && !task.kind.is_empty()
                && task.kind.len() <= 128
                && task.name.len() <= 256
            {
                tree.runnables.push(task.clone());
            }
        }
        if owner.is_some() && self.plugins.catalog().generation != catalog.generation {
            return Err(inactive());
        }
        Ok(tree)
    }
}
