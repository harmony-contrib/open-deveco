use open_deveco_core::{
    LexicalRanges, SyntaxRegion,
    plugin::{
        GrammarQueries,
        host::{
            PsiNodeInfo, PsiQueryCapture, PsiQueryMatch, PsiQueryResult, PsiSubtree,
            SyntaxNodeAtOptions, SyntaxQueryOptions, SyntaxSubtreeOptions,
        },
    },
};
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

#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
pub(crate) struct CombinedInjection {
    pub language: String,
    pub ranges: Vec<Range<usize>>,
}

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
    pub tasks: Vec<SyntaxRegion>,
    pub overrides: Vec<SyntaxRegion>,
    pub redactions: Vec<Range<usize>>,
    pub injections: Vec<(Range<usize>, String)>,
    pub combined_injections: Vec<CombinedInjection>,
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
    Tasks,
    Overrides,
    Redactions,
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
            (&mut defaults.tasks, &overrides.tasks),
            (&mut defaults.overrides, &overrides.overrides),
            (&mut defaults.redactions, &overrides.redactions),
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
            (Role::Tasks, "tasks", &source.tasks),
            (Role::Overrides, "overrides", &source.overrides),
            (Role::Redactions, "redactions", &source.redactions),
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

    /// Comment and string literal ranges for workspace text search filters.
    /// Template substitutions and other interpolations stay code so matches
    /// inside executable expressions are classified separately.
    pub fn lexical_ranges(&self) -> Result<LexicalRanges, String> {
        let tree = self.tree.as_ref().ok_or("Missing syntax tree")?;
        let deadline = Instant::now() + Duration::from_millis(1500);
        let mut comments = Vec::new();
        let mut strings = Vec::new();
        let mut stack = vec![tree.root_node()];
        while let Some(node) = stack.pop() {
            if check_time(deadline).is_break() {
                return Err("Lexical range scan timed out".into());
            }
            let kind = node.kind();
            if is_comment_kind(kind) {
                push_range(&mut comments, node.byte_range());
                continue;
            }
            if is_string_kind(kind) {
                let mut holes = Vec::new();
                for index in 0..node.named_child_count() {
                    if let Some(child) = node.named_child(index as u32)
                        && is_interpolation_kind(child.kind())
                    {
                        holes.push(child);
                    }
                }
                if holes.is_empty() {
                    push_range(&mut strings, node.byte_range());
                    continue;
                }
                holes.sort_by_key(|child| (child.start_byte(), child.end_byte()));
                let mut cursor_pos = node.start_byte();
                for hole in &holes {
                    if hole.start_byte() > cursor_pos {
                        push_range(&mut strings, cursor_pos..hole.start_byte());
                    }
                    cursor_pos = cursor_pos.max(hole.end_byte());
                    stack.push(*hole);
                }
                if cursor_pos < node.end_byte() {
                    push_range(&mut strings, cursor_pos..node.end_byte());
                }
                continue;
            }
            for index in (0..node.named_child_count()).rev() {
                if let Some(child) = node.named_child(index as u32) {
                    stack.push(child);
                }
            }
        }
        Ok(LexicalRanges {
            comments: normalize_ranges(comments),
            strings: normalize_ranges(strings),
        })
    }

    /// Ensure the syntax tree matches `text` using incremental parsing when available,
    /// without running full highlight/outline query passes.
    pub fn ensure_tree(&mut self, text: &str) -> Result<(), String> {
        if self.tree.is_some() && self.text == text {
            return Ok(());
        }
        let deadline = Instant::now() + Duration::from_millis(1500);
        if let Some(tree) = self.tree.as_mut() {
            tree.edit(&change(&self.text, text));
        }
        let mut progress = |_: &tree_sitter::ParseState| check_time(deadline);
        self.tree = self.parser.parse_with_options(
            &mut |offset, _| text.as_bytes().get(offset..).unwrap_or_default(),
            self.tree.as_ref(),
            Some(ParseOptions::new().progress_callback(&mut progress)),
        );
        if self.tree.is_none() {
            self.parser.reset();
            return Err("Tree-sitter parse cancelled".into());
        }
        text.clone_into(&mut self.text);
        Ok(())
    }

    /// Execute a host-side Tree-sitter query over optional byte range without
    /// hitting whole-tree serialization limits.
    pub fn syntax_query(&self, opts: &SyntaxQueryOptions) -> Result<PsiQueryResult, String> {
        let tree = self.tree.as_ref().ok_or("Missing syntax tree")?;
        if opts.query.is_empty() || opts.query.len() > 64 * 1024 {
            return Err("Invalid syntax query length".into());
        }
        let start = opts.start.unwrap_or(0).min(self.text.len());
        let end = opts.end.unwrap_or(self.text.len()).min(self.text.len());
        if start > end {
            return Err("Invalid syntax query byte range".into());
        }
        let query = Query::new(&tree.language(), &opts.query)
            .map_err(|e| format!("Invalid syntax query: {e}"))?;
        let max_matches = opts.max_matches.unwrap_or(4096).clamp(1, 32_768) as usize;
        let deadline = Instant::now() + Duration::from_millis(1500);
        let mut cursor = QueryCursor::new();
        cursor.set_byte_range(start..end);
        cursor.set_match_limit(max_matches.saturating_mul(2).min(65_536) as u32);
        let mut progress = |_: &tree_sitter::QueryCursorState| check_time(deadline);
        let capture_names = query.capture_names();
        let mut results = cursor.matches_with_options(
            &query,
            tree.root_node(),
            self.text.as_bytes(),
            QueryCursorOptions::new().progress_callback(&mut progress),
        );
        let mut matches = Vec::new();
        let mut truncated = false;
        while let Some(m) = results.next() {
            if check_time(deadline).is_break() {
                drop(results);
                return Err("Tree-sitter query timed out".into());
            }
            if matches.len() >= max_matches {
                truncated = true;
                break;
            }
            let mut captures = Vec::with_capacity(m.captures().len());
            for c in m.captures() {
                let name = capture_names
                    .get(c.index as usize)
                    .copied()
                    .unwrap_or_default();
                let node = node_info(c.node, None, None, &self.text, 1024)?;
                captures.push(PsiQueryCapture {
                    name: name.into(),
                    node,
                });
            }
            matches.push(PsiQueryMatch {
                pattern_index: m.pattern_index as u32,
                captures,
            });
        }
        drop(results);
        if check_time(deadline).is_break() {
            return Err("Tree-sitter query timed out".into());
        }
        Ok(PsiQueryResult {
            matches,
            truncated,
            match_limit_hit: cursor.did_exceed_match_limit(),
        })
    }

    /// Look up the deepest CST/AST node at UTF-8 byte `offset`, with optional
    /// unnamed token and whitespace/comment trivia support.
    pub fn syntax_node_at(&self, opts: &SyntaxNodeAtOptions) -> Result<PsiNodeInfo, String> {
        let tree = self.tree.as_ref().ok_or("Missing syntax tree")?;
        if opts.offset > self.text.len() {
            return Err("Syntax offset out of bounds".into());
        }
        let mut cursor = tree.walk();
        let probe = if opts.offset == self.text.len() && !self.text.is_empty() {
            opts.offset - 1
        } else {
            opts.offset
        };
        let mut landed_in_gap = None;
        loop {
            let parent = cursor.node();
            let prev_count = cursor.goto_first_child_for_byte(probe);
            if prev_count.is_none() {
                // Offset may lie after the last child inside `parent` (trailing trivia).
                if opts.include_trivia && parent.child_count() > 0 {
                    let last = parent.child(parent.child_count() - 1);
                    if let Some(last) = last
                        && opts.offset >= last.end_byte()
                        && opts.offset <= parent.end_byte()
                        && last.end_byte() < parent.end_byte()
                        && self
                            .text
                            .get(last.end_byte()..parent.end_byte())
                            .is_some_and(|s| s.chars().all(char::is_whitespace))
                    {
                        landed_in_gap = Some((last.end_byte(), parent.end_byte()));
                    }
                }
                break;
            }
            let child = cursor.node();
            if probe < child.start_byte() {
                // `probe` falls between previous sibling/parent start and `child`.
                if opts.include_trivia {
                    let gap_start = child
                        .prev_sibling()
                        .map_or_else(|| parent.start_byte(), |p| p.end_byte());
                    let gap_end = child.start_byte();
                    if gap_start < gap_end
                        && self
                            .text
                            .get(gap_start..gap_end)
                            .is_some_and(|s| s.chars().all(char::is_whitespace))
                    {
                        landed_in_gap = Some((gap_start, gap_end));
                    }
                }
                cursor.goto_parent();
                break;
            }
            if !opts.include_trivia && is_comment_or_extra(child) {
                cursor.goto_parent();
                break;
            }
        }
        if let Some((start, end)) = landed_in_gap {
            return Ok(PsiNodeInfo {
                id: 0,
                parent: None,
                kind: "trivia".into(),
                field: None,
                named: false,
                is_error: false,
                is_missing: false,
                start,
                end,
                child_count: 0,
                text: self
                    .text
                    .get(start..end)
                    .filter(|s| s.len() <= 4096)
                    .map(str::to_owned),
            });
        }
        if !opts.include_unnamed {
            while !cursor.node().is_named() {
                if !cursor.goto_parent() {
                    break;
                }
            }
        }
        node_info(cursor.node(), None, cursor.field_name(), &self.text, 1024)
    }

    /// Collect a bounded pre-order CST/AST subtree anchored by node ID or byte range.
    pub fn syntax_subtree(&self, opts: &SyntaxSubtreeOptions) -> Result<PsiSubtree, String> {
        let tree = self.tree.as_ref().ok_or("Missing syntax tree")?;
        let root_node = if let Some(target_id) = opts.node_id {
            find_node_by_id(tree, target_id, opts.start)?
                .ok_or_else(|| "Unknown syntax node id".to_owned())?
        } else if opts.start.is_some() || opts.end.is_some() {
            let s = opts.start.unwrap_or(0).min(self.text.len());
            let e = opts
                .end
                .unwrap_or(self.text.len())
                .clamp(s, self.text.len());
            let found = if opts.include_unnamed {
                tree.root_node().descendant_for_byte_range(s, e)
            } else {
                tree.root_node().named_descendant_for_byte_range(s, e)
            };
            found.ok_or_else(|| "Syntax range outside tree".to_owned())?
        } else {
            tree.root_node()
        };

        let max_depth = opts.depth.unwrap_or(u32::MAX);
        let max_nodes = opts.max_nodes.unwrap_or(4096).clamp(1, 65_536) as usize;
        let deadline = Instant::now() + Duration::from_millis(1000);
        enum Frame<'t> {
            Visit {
                node: tree_sitter::Node<'t>,
                field: Option<&'t str>,
                parent: Option<u32>,
                depth: u32,
            },
            Trivia {
                parent: u32,
                start: usize,
                end: usize,
            },
        }
        let mut nodes = Vec::new();
        let mut truncated = false;
        let mut stack = vec![Frame::Visit {
            node: root_node,
            field: None,
            parent: None,
            depth: 0,
        }];
        while let Some(frame) = stack.pop() {
            if check_time(deadline).is_break() {
                return Err("Syntax subtree walk timed out".into());
            }
            if nodes.len() >= max_nodes {
                truncated = true;
                break;
            }
            match frame {
                Frame::Trivia { parent, start, end } => {
                    nodes.push(PsiNodeInfo {
                        id: 0,
                        parent: Some(parent),
                        kind: "trivia".into(),
                        field: None,
                        named: false,
                        is_error: false,
                        is_missing: false,
                        start,
                        end,
                        child_count: 0,
                        text: self
                            .text
                            .get(start..end)
                            .filter(|s| s.len() <= 4096)
                            .map(str::to_owned),
                    });
                }
                Frame::Visit {
                    node,
                    field,
                    parent,
                    depth,
                } => {
                    let local_idx = nodes.len() as u32;
                    nodes.push(node_info(node, parent, field, &self.text, 512)?);
                    if depth >= max_depth || node.child_count() == 0 {
                        continue;
                    }
                    let mut children = Vec::new();
                    let mut cursor = node.walk();
                    let mut pos = node.start_byte();
                    if cursor.goto_first_child() {
                        loop {
                            let child = cursor.node();
                            let child_field = cursor.field_name();
                            if opts.include_trivia && pos < child.start_byte() {
                                let gap = &self.text[pos..child.start_byte()];
                                if !gap.is_empty() && gap.chars().all(char::is_whitespace) {
                                    children.push(Frame::Trivia {
                                        parent: local_idx,
                                        start: pos,
                                        end: child.start_byte(),
                                    });
                                }
                            }
                            let is_comment = is_comment_or_extra(child);
                            let keep = if is_comment {
                                opts.include_trivia
                            } else {
                                child.is_named() || opts.include_unnamed
                            };
                            if keep {
                                children.push(Frame::Visit {
                                    node: child,
                                    field: child_field,
                                    parent: Some(local_idx),
                                    depth: depth + 1,
                                });
                            }
                            pos = child.end_byte();
                            if !cursor.goto_next_sibling() {
                                break;
                            }
                        }
                    }
                    if opts.include_trivia && pos < node.end_byte() {
                        let gap = &self.text[pos..node.end_byte()];
                        if !gap.is_empty() && gap.chars().all(char::is_whitespace) {
                            children.push(Frame::Trivia {
                                parent: local_idx,
                                start: pos,
                                end: node.end_byte(),
                            });
                        }
                    }
                    for item in children.into_iter().rev() {
                        stack.push(item);
                    }
                }
            }
        }
        Ok(PsiSubtree { nodes, truncated })
    }

    pub fn parse(&mut self, text: &str) -> Result<Snapshot, String> {
        let deadline = Instant::now() + Duration::from_millis(1500);
        if self.tree.is_none() || self.text != text {
            if let Some(tree) = self.tree.as_mut() {
                tree.edit(&change(&self.text, text));
            }
            let mut progress = |_: &tree_sitter::ParseState| check_time(deadline);
            self.tree = self.parser.parse_with_options(
                &mut |offset, _| text.as_bytes().get(offset..).unwrap_or_default(),
                self.tree.as_ref(),
                Some(ParseOptions::new().progress_callback(&mut progress)),
            );
            if self.tree.is_none() {
                self.parser.reset();
                return Err("Tree-sitter parse cancelled".into());
            }
            text.clone_into(&mut self.text);
        }
        let tree = self.tree.as_ref().expect("parsed tree");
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
    let ob = old.as_bytes();
    let nb = new.as_bytes();
    let mut start = ob.iter().zip(nb.iter()).take_while(|(a, b)| a == b).count();
    while start > 0 && (!old.is_char_boundary(start) || !new.is_char_boundary(start)) {
        start -= 1;
    }
    let old_tail = &ob[start..];
    let new_tail = &nb[start..];
    let mut tail = old_tail
        .iter()
        .rev()
        .zip(new_tail.iter().rev())
        .take_while(|(a, b)| a == b)
        .count();
    while tail > 0
        && (!old.is_char_boundary(old.len() - tail) || !new.is_char_boundary(new.len() - tail))
    {
        tail -= 1;
    }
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
        cursor.set_match_limit(65_536);
        let mut progress = |_: &tree_sitter::QueryCursorState| check_time(deadline);
        let mut results = cursor.matches_with_options(
            query,
            tree.root_node(),
            text.as_bytes(),
            QueryCursorOptions::new().progress_callback(&mut progress),
        );
        let mut combined_groups: std::collections::BTreeMap<(usize, String), Vec<Range<usize>>> =
            std::collections::BTreeMap::new();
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
            let has_property = |key: &str| {
                query
                    .property_settings(m.pattern_index)
                    .iter()
                    .any(|p| p.key.as_ref() == key)
            };
            let capture_node = |key: &str| {
                m.captures()
                    .iter()
                    .find(|c| query.capture_names()[c.index as usize] == key)
                    .map(|c| c.node)
            };
            let capture = |key: &str| capture_node(key).map(|node| node.byte_range());
            if matches!(role, Role::Outline) {
                if self.items.len() < 4096 {
                    let name_node = capture_node("name");
                    let item_node = capture_node("item");
                    if name_node.is_some() || item_node.is_some() {
                        let name_range = name_node.map(|n| n.byte_range()).or_else(|| {
                            item_node.and_then(|item| outline_name_fallback(item, text))
                        });
                        if let Some(name_range) = name_range
                            && !name_range.is_empty()
                            && name_range.len() <= 1024
                        {
                            let extent = item_node
                                .map(|n| n.byte_range())
                                .filter(|r| !r.is_empty())
                                .unwrap_or_else(|| name_range.clone());
                            if name_range.start >= extent.start && name_range.end <= extent.end {
                                let contexts: Vec<&str> = m
                                    .captures()
                                    .iter()
                                    .filter_map(|c| {
                                        let cap_name = query.capture_names()[c.index as usize];
                                        matches!(cap_name, "context" | "context.extra")
                                            .then(|| text.get(c.node.byte_range()))
                                            .flatten()
                                    })
                                    .collect();
                                let kind = property("kind")
                                    .filter(|s| !s.is_empty() && s.len() <= 64)
                                    .unwrap_or_else(|| {
                                        infer_outline_kind(item_node, name_node, &contexts)
                                    });
                                self.items.push(Item {
                                    extent,
                                    name: name_range,
                                    kind: kind.into(),
                                });
                            }
                        }
                    }
                }
                continue;
            }
            let injected = capture("injection.language")
                .or_else(|| capture("language"))
                .and_then(|r| text.get(r))
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .or_else(|| property("injection.language").or_else(|| property("language")));
            let combined = has_property("injection.combined") || has_property("combined");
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
                    Role::Outline => {}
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
                    Role::Runnables | Role::Tasks
                        if scope == "run"
                            && matches!(role, Role::Runnables)
                                .then(|| self.runnables.len())
                                .unwrap_or(self.tasks.len())
                                < 256 =>
                    {
                        let id = property("command")
                            .or_else(|| property("tags"))
                            .or_else(|| property("tag"))
                            .or_else(|| property("task"))
                            .filter(|s| !s.is_empty() && s.len() <= 128)
                            .or_else(|| matches!(role, Role::Tasks).then_some("task"));
                        if let Some(id) = id {
                            let name = capture("run.name")
                                .or_else(|| capture("name"))
                                .or_else(|| capture("title"))
                                .and_then(|r| text.get(r))
                                .filter(|s| s.len() <= 256 && !s.chars().any(char::is_control))
                                .unwrap_or_default();
                            let target = match role {
                                Role::Tasks => &mut self.tasks,
                                _ => &mut self.runnables,
                            };
                            target.push(SyntaxRegion {
                                range,
                                kind: id.into(),
                                name: name.into(),
                            });
                        }
                    }
                    Role::Overrides if scope.len() <= 128 && self.overrides.len() < 8192 => {
                        self.overrides.push(SyntaxRegion {
                            range,
                            kind: scope.into(),
                            name: String::new(),
                        });
                    }
                    Role::Redactions
                        if matches!(scope, "redact" | "redaction")
                            && self.redactions.len() < 4096 =>
                    {
                        self.redactions.push(range);
                    }
                    Role::Injection if matches!(scope, "injection.content" | "content") => {
                        if let Some(id) = injected.filter(|s| s.len() <= 128) {
                            if combined {
                                let total: usize = combined_groups.values().map(Vec::len).sum();
                                if total < 1024 && combined_groups.len() < 64 {
                                    combined_groups
                                        .entry((m.pattern_index, id.to_owned()))
                                        .or_default()
                                        .push(range);
                                }
                            } else if self.injections.len() < 64 {
                                self.injections.push((range, id.into()));
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
        drop(results);
        if !combined_groups.is_empty() {
            for ((_, language), mut ranges) in combined_groups {
                ranges.sort_by_key(|r| (r.start, r.end));
                let mut filtered: Vec<Range<usize>> = Vec::with_capacity(ranges.len());
                for range in ranges {
                    if let Some(last) = filtered.last()
                        && range.start < last.end
                    {
                        continue;
                    }
                    filtered.push(range);
                }
                if !filtered.is_empty() && self.combined_injections.len() < 64 {
                    self.combined_injections.push(CombinedInjection {
                        language,
                        ranges: filtered,
                    });
                }
            }
        }
        if cursor.did_exceed_match_limit() || check_time(deadline).is_break() {
            return Err("Tree-sitter query exceeded its budget".into());
        }
        Ok(())
    }
}

fn outline_name_fallback(item: tree_sitter::Node<'_>, text: &str) -> Option<Range<usize>> {
    if let Some(named) = item.child_by_field_name("name") {
        let range = named.byte_range();
        if !range.is_empty() && range.len() <= 1024 {
            return Some(range);
        }
    }
    let full = item.byte_range();
    let slice = text.get(full.clone())?;
    let first_line = slice.lines().next().unwrap_or(slice);
    let trimmed = first_line.trim();
    if trimmed.is_empty() {
        return None;
    }
    let rel_start = first_line.len() - first_line.trim_start().len();
    let rel_end = (rel_start + trimmed.len()).min(rel_start + 128);
    let start = full.start + rel_start;
    let end = if text.is_char_boundary(full.start + rel_end) {
        full.start + rel_end
    } else {
        text[..full.start + rel_end]
            .char_indices()
            .next_back()
            .map(|(idx, ch)| idx + ch.len_utf8())
            .filter(|&e| e > start)
            .unwrap_or(start)
    };
    (end > start && text.get(start..end).is_some()).then_some(start..end)
}

fn infer_outline_kind(
    item: Option<tree_sitter::Node<'_>>,
    name: Option<tree_sitter::Node<'_>>,
    contexts: &[&str],
) -> &'static str {
    for raw in contexts {
        for word in raw.split(|c: char| !c.is_alphanumeric() && c != '_') {
            match word.to_ascii_lowercase().as_str() {
                "fn" | "func" | "function" | "def" => return "function",
                "method" => return "method",
                "struct" => return "struct",
                "class" | "impl" => return "class",
                "interface" | "protocol" | "trait" => return "interface",
                "enum" => return "enum",
                "mod" | "module" | "namespace" => return "module",
                "type" => return "type",
                "const" => return "constant",
                "let" | "var" => return "variable",
                "section" | "table" => return "table",
                _ => {}
            }
        }
    }
    let kind = item
        .map(|n| n.kind())
        .or_else(|| name.and_then(|n| n.parent()).map(|n| n.kind()))
        .unwrap_or_default()
        .to_ascii_lowercase();
    if kind.contains("method") {
        "method"
    } else if kind.contains("function") || kind.contains("func") || kind.contains("lambda") {
        "function"
    } else if kind.contains("struct") {
        "struct"
    } else if kind.contains("interface") || kind.contains("trait") || kind.contains("protocol") {
        "interface"
    } else if kind.contains("enum") {
        "enum"
    } else if kind.contains("class") || kind.contains("impl") {
        "class"
    } else if kind.contains("mod") || kind.contains("namespace") {
        "module"
    } else if kind.contains("type") {
        "type"
    } else if kind.contains("heading") || kind.contains("section") {
        "heading"
    } else if kind.contains("table") {
        "table"
    } else if kind.contains("const") {
        "constant"
    } else if kind.contains("field") || kind.contains("property") || kind.contains("pair") {
        "property"
    } else if kind.contains("var") || kind.contains("let") {
        "variable"
    } else {
        "symbol"
    }
}

fn is_comment_or_extra(node: tree_sitter::Node<'_>) -> bool {
    node.is_extra()
        || matches!(
            node.kind(),
            "comment" | "line_comment" | "block_comment" | "doc_comment"
        )
}

pub(crate) fn is_comment_kind(kind: &str) -> bool {
    matches!(
        kind,
        "comment"
            | "line_comment"
            | "block_comment"
            | "doc_comment"
            | "html_comment"
            | "js_comment"
            | "hash_bang_line"
    ) || kind.ends_with("_comment")
}

fn is_string_kind(kind: &str) -> bool {
    matches!(
        kind,
        "string"
            | "string_literal"
            | "raw_string_literal"
            | "interpreted_string_literal"
            | "template_string"
            | "template_literal_type"
            | "double_quote_scalar"
            | "single_quote_scalar"
            | "block_scalar"
            | "string_scalar"
            | "string_value"
            | "raw_string"
            | "translated_string"
            | "ansi_c_string"
    ) || (kind.ends_with("_string_literal") && kind != "concatenated_string")
}

fn is_interpolation_kind(kind: &str) -> bool {
    matches!(
        kind,
        "template_substitution" | "interpolation" | "string_interpolation" | "template_expression"
    )
}

fn push_range(ranges: &mut Vec<Range<usize>>, range: Range<usize>) {
    if range.start < range.end {
        ranges.push(range);
    }
}

pub(crate) fn normalize_ranges(mut ranges: Vec<Range<usize>>) -> Vec<Range<usize>> {
    ranges.retain(|range| range.start < range.end);
    ranges.sort_by_key(|range| (range.start, range.end));
    let mut merged: Vec<Range<usize>> = Vec::with_capacity(ranges.len());
    for range in ranges {
        if let Some(last) = merged.last_mut()
            && range.start <= last.end
        {
            last.end = last.end.max(range.end);
        } else {
            merged.push(range);
        }
    }
    merged
}

fn node_info(
    node: tree_sitter::Node<'_>,
    parent: Option<u32>,
    field: Option<&str>,
    text: &str,
    text_cap: usize,
) -> Result<PsiNodeInfo, String> {
    let kind = node.kind();
    if kind.is_empty() || kind.len() > 256 || field.is_some_and(|f| f.len() > 256) {
        return Err("Invalid syntax node label".into());
    }
    let start = node.start_byte();
    let end = node.end_byte();
    let snippet = (end.saturating_sub(start) <= text_cap)
        .then(|| text.get(start..end).map(str::to_owned))
        .flatten();
    Ok(PsiNodeInfo {
        id: node.id() as u64,
        parent,
        kind: kind.into(),
        field: field.map(str::to_owned),
        named: node.is_named(),
        is_error: node.is_error(),
        is_missing: node.is_missing(),
        start,
        end,
        child_count: node.child_count(),
        text: snippet,
    })
}

fn find_node_by_id<'t>(
    tree: &'t Tree,
    target_id: u64,
    hint_start: Option<usize>,
) -> Result<Option<tree_sitter::Node<'t>>, String> {
    if let Some(byte) = hint_start {
        let mut cursor = tree.walk();
        loop {
            if cursor.node().id() as u64 == target_id {
                return Ok(Some(cursor.node()));
            }
            if cursor.goto_first_child_for_byte(byte).is_none() {
                break;
            }
        }
    }
    let mut stack = vec![tree.root_node()];
    let deadline = Instant::now() + Duration::from_millis(500);
    while let Some(node) = stack.pop() {
        if check_time(deadline).is_break() {
            return Err("Syntax node lookup timed out".into());
        }
        if node.id() as u64 == target_id {
            return Ok(Some(node));
        }
        let mut cursor = node.walk();
        if cursor.goto_first_child() {
            loop {
                stack.push(cursor.node());
                if !cursor.goto_next_sibling() {
                    break;
                }
            }
        }
    }
    Ok(None)
}
