use open_deveco_core::{SyntaxRegion, plugin::GrammarQueries};
use serde::{Deserialize, Serialize};
use std::{
    ops::{ControlFlow, Range},
    time::{Duration, Instant},
};
use tree_sitter::{
    InputEdit, Language, ParseOptions, Parser, Point, Query, QueryCursor, QueryCursorOptions,
    StreamingIterator, Tree,
};
#[cfg(not(target_env = "ohos"))]
use tree_sitter::{WasmStore, wasmtime};

#[derive(Clone, Default, Serialize, Deserialize)]
pub(crate) struct Snapshot {
    pub has_syntax_errors: bool,
    pub tokens: Vec<(Range<usize>, String)>,
    pub folds: Vec<(u32, u32)>,
    pub items: Vec<Item>,
    pub brackets: Vec<(Range<usize>, Range<usize>)>,
    pub indents: Vec<Range<usize>>,
    pub textobjects: Vec<SyntaxRegion>,
    pub runnables: Vec<SyntaxRegion>,
    pub injections: Vec<(Range<usize>, String)>,
}

#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct Item {
    pub extent: Range<usize>,
    pub name: Range<usize>,
    pub kind: String,
}

#[derive(Clone, Copy)]
enum Role {
    Highlight,
    Fold,
    Outline,
    Injection,
    Brackets,
    Indents,
    TextObjects,
    Runnables,
}

/// One grammar instance owns the parser, compiled queries, and last syntax tree.
/// The same engine runs inside the supervised child for Wasm grammars.
pub(crate) struct Engine {
    tree: Option<Tree>,
    text: String,
    queries: Vec<(Role, Query)>,
    parser: Parser,
}

impl Engine {
    pub fn native(name: &str, overrides: &GrammarQueries) -> Result<Self, String> {
        let (language, mut defaults) = super::builtin::grammar(name)?;
        for (target, source) in [
            (&mut defaults.highlights, &overrides.highlights),
            (&mut defaults.folds, &overrides.folds),
            (&mut defaults.outline, &overrides.outline),
            (&mut defaults.injections, &overrides.injections),
            (&mut defaults.brackets, &overrides.brackets),
            (&mut defaults.indents, &overrides.indents),
            (&mut defaults.textobjects, &overrides.textobjects),
            (&mut defaults.runnables, &overrides.runnables),
        ] {
            if !source.is_empty() {
                target.clone_from(source);
            }
        }
        Self::new(Parser::new(), language, &defaults)
    }

    #[cfg(not(target_env = "ohos"))]
    pub fn wasm(name: &str, queries: &GrammarQueries, module: &[u8]) -> Result<Self, String> {
        let mut store = WasmStore::new(&wasmtime::Engine::default()).map_err(|e| e.to_string())?;
        let language = store
            .load_language(&name.replace('-', "_"), module)
            .map_err(|e| e.to_string())?;
        let mut parser = Parser::new();
        parser.set_wasm_store(store).map_err(|e| e.to_string())?;
        Self::new(parser, language, queries)
    }

    fn new(
        mut parser: Parser,
        language: Language,
        source: &GrammarQueries,
    ) -> Result<Self, String> {
        parser.set_language(&language).map_err(|e| e.to_string())?;
        let mut queries = Vec::new();
        for (role, file, query) in [
            (Role::Highlight, "highlights", &source.highlights),
            (Role::Fold, "folds", &source.folds),
            (Role::Outline, "outline", &source.outline),
            (Role::Injection, "injections", &source.injections),
            (Role::Brackets, "brackets", &source.brackets),
            (Role::Indents, "indents", &source.indents),
            (Role::TextObjects, "textobjects", &source.textobjects),
            (Role::Runnables, "runnables", &source.runnables),
        ] {
            if !query.is_empty() {
                queries.push((
                    role,
                    Query::new(&language, query).map_err(|e| format!("{file}: {e}"))?,
                ));
            }
        }
        Ok(Self {
            parser,
            queries,
            tree: None,
            text: String::new(),
        })
    }

    /// Pre-order traversal of named nodes. Keep it iterative for deeply nested input.
    /// Requested separately so highlighting never pays for serializing an AST.
    pub fn nodes(&self) -> Result<Vec<open_deveco_core::plugin::host::SyntaxNode>, String> {
        let tree = self.tree.as_ref().ok_or("Missing syntax tree")?;
        let mut cursor = tree.walk();
        let mut parents = Vec::new();
        let mut nodes = Vec::new();
        let deadline = Instant::now() + Duration::from_millis(100);
        loop {
            if nodes.len() >= 4096 || Instant::now() >= deadline {
                return Err("Syntax tree exceeds node or time limit".into());
            }
            let node = cursor.node();
            if node.is_named() {
                let kind = node.kind();
                let field = cursor.field_name();
                if kind.len() > 128 || field.is_some_and(|f| f.len() > 128) {
                    return Err("Invalid syntax node label".into());
                }
                let id = nodes.len() as u32;
                nodes.push(open_deveco_core::plugin::host::SyntaxNode {
                    parent: parents.last().copied(),
                    kind: kind.into(),
                    field: field.map(str::to_owned),
                    start: node.start_byte(),
                    end: node.end_byte(),
                });
                if cursor.goto_first_child() {
                    parents.push(id);
                    continue;
                }
            }
            while !cursor.goto_next_sibling() {
                if !cursor.goto_parent() {
                    return Ok(nodes);
                }
                parents.pop();
            }
        }
    }

    /// Last parsed Tree-sitter tree for cached, incremental gutter queries.
    pub(crate) fn tree(&self) -> Option<&Tree> {
        self.tree.as_ref()
    }

    pub fn parse(&mut self, text: &str) -> Result<Snapshot, String> {
        let deadline = Instant::now() + Duration::from_millis(750);
        if let Some(tree) = self.tree.as_mut() {
            tree.edit(&change(&self.text, text));
        }
        let mut progress = |_: &tree_sitter::ParseState| check_time(deadline);
        self.tree = self.parser.parse_with_options(
            &mut |offset, _| text.as_bytes().get(offset..).unwrap_or_default(),
            self.tree.as_ref(),
            Some(ParseOptions::new().progress_callback(&mut progress)),
        );
        let Some(tree) = &self.tree else {
            self.parser.reset();
            return Err("Tree-sitter parse cancelled".into());
        };
        text.clone_into(&mut self.text);
        let mut output = Snapshot {
            has_syntax_errors: tree.root_node().has_error(),
            ..Default::default()
        };
        for (role, query) in &self.queries {
            output.collect(*role, query, tree, text, deadline)?;
        }
        Ok(output)
    }
}

fn check_time(deadline: Instant) -> ControlFlow<()> {
    if Instant::now() >= deadline {
        ControlFlow::Break(())
    } else {
        ControlFlow::Continue(())
    }
}

fn position(source: &str) -> Point {
    let row = source.bytes().filter(|&b| b == b'\n').count();
    let column = source
        .rsplit_once('\n')
        .map_or(source.len(), |(_, tail)| tail.len());
    Point::new(row, column)
}

/// Tree-sitter columns count bytes. The common prefix and suffix must each
/// stop on a scalar boundary, even for edits between similar CJK characters.
fn change(old: &str, new: &str) -> InputEdit {
    let start = old
        .chars()
        .zip(new.chars())
        .take_while(|(a, b)| a == b)
        .map(|(c, _)| c.len_utf8())
        .sum::<usize>();
    let tail = old[start..]
        .chars()
        .rev()
        .zip(new[start..].chars().rev())
        .take_while(|(a, b)| a == b)
        .map(|(c, _)| c.len_utf8())
        .sum::<usize>();
    let left = old.len() - tail;
    let right = new.len() - tail;
    InputEdit {
        start_byte: start,
        old_end_byte: left,
        new_end_byte: right,
        start_position: position(&old[..start]),
        old_end_position: position(&old[..left]),
        new_end_position: position(&new[..right]),
    }
}

impl Snapshot {
    fn collect(
        &mut self,
        role: Role,
        query: &Query,
        tree: &Tree,
        text: &str,
        deadline: Instant,
    ) -> Result<(), String> {
        let mut cursor = QueryCursor::new();
        cursor.set_match_limit(4096);
        let mut progress = |_: &tree_sitter::QueryCursorState| check_time(deadline);
        let mut results = cursor.matches_with_options(
            query,
            tree.root_node(),
            text.as_bytes(),
            QueryCursorOptions::new().progress_callback(&mut progress),
        );
        while let Some(m) = results.next() {
            if check_time(deadline).is_break() {
                return Err("Tree-sitter query timed out".into());
            }
            let property = |key: &str| {
                query
                    .property_settings(m.pattern_index)
                    .iter()
                    .find(|p| p.key.as_ref() == key)
                    .and_then(|p| p.value.as_deref())
            };
            let capture = |key: &str| {
                m.captures()
                    .iter()
                    .find(|c| query.capture_names()[c.index as usize] == key)
                    .map(|c| c.node.byte_range())
            };
            let injected = capture("injection.language")
                .and_then(|r| text.get(r))
                .or_else(|| property("injection.language"));
            for c in m.captures() {
                let scope = query.capture_names()[c.index as usize];
                let range = c.node.byte_range();
                if range.is_empty() || scope.starts_with('_') {
                    continue;
                }
                match role {
                    Role::Highlight if self.tokens.len() < 32_768 && scope.len() <= 128 => {
                        self.tokens.push((range, scope.to_owned()))
                    }
                    Role::Fold if scope == "fold" && self.folds.len() < 4096 => {
                        let start = c.node.start_position().row;
                        let end = c.node.end_position().row;
                        if start < end {
                            self.folds.push((start as u32, end as u32));
                        }
                    }
                    Role::Outline
                        if scope == "name" && self.items.len() < 4096 && range.len() <= 1024 =>
                    {
                        let kind = property("kind")
                            .filter(|s| s.len() <= 64)
                            .unwrap_or("symbol");
                        self.items.push(Item {
                            extent: capture("item").unwrap_or_else(|| range.clone()),
                            name: range,
                            kind: kind.into(),
                        });
                    }
                    Role::Brackets if scope == "open" && self.brackets.len() < 8192 => {
                        if let Some(close) =
                            capture("close").filter(|r| r.start >= range.end && !r.is_empty())
                        {
                            self.brackets.push((range, close));
                        }
                    }
                    Role::Indents if scope == "indent" && self.indents.len() < 4096 => {
                        let end = capture("end")
                            .or_else(|| capture("outdent"))
                            .map_or(range.end, |r| r.start);
                        if end > range.start {
                            self.indents.push(range.start..end);
                        }
                    }
                    Role::TextObjects
                        if self.textobjects.len() < 4096
                            && scope.len() <= 128
                            && (scope.ends_with(".inside") || scope.ends_with(".around")) =>
                    {
                        self.textobjects.push(SyntaxRegion {
                            range,
                            kind: scope.into(),
                            name: String::new(),
                        });
                    }
                    Role::Runnables if scope == "run" && self.runnables.len() < 256 => {
                        if let Some(id) =
                            property("command").filter(|s| !s.is_empty() && s.len() <= 128)
                        {
                            let name = capture("run.name")
                                .or_else(|| capture("name"))
                                .and_then(|r| text.get(r))
                                .filter(|s| s.len() <= 256 && !s.chars().any(char::is_control))
                                .unwrap_or_default();
                            self.runnables.push(SyntaxRegion {
                                range,
                                kind: id.into(),
                                name: name.into(),
                            });
                        }
                    }
                    Role::Injection
                        if scope == "injection.content" && self.injections.len() < 64 =>
                    {
                        if let Some(id) = injected.filter(|s| s.len() <= 128) {
                            self.injections.push((range, id.into()));
                        }
                    }
                    _ => {}
                }
            }
        }
        drop(results);
        if cursor.did_exceed_match_limit() || check_time(deadline).is_break() {
            return Err("Tree-sitter query exceeded its budget".into());
        }
        Ok(())
    }
}
