//! Offline, document-local code intelligence. Bound names use OXC's symbol IDs.
//! A class or ArkUI struct owns its own this-members, independently of locals.
use std::{collections::HashMap, path::Path};

use open_deveco_core::{
    CodeLens, CoreError, CoreResult, DocumentHighlight, HighlightKind, LanguageId, LensAction,
    TextPosition, TextRange,
};
use oxc_allocator::Allocator;
use oxc_ast::{AstKind, ast::*};
use oxc_parser::Parser;
use oxc_semantic::{NodeId, Semantic, SemanticBuilder, SymbolId};
use oxc_span::{GetSpan, Span};

pub(super) struct Lines<'a> {
    text: &'a str,
    starts: Vec<usize>,
}
impl<'a> Lines<'a> {
    pub(super) fn new(text: &'a str) -> Self {
        Self {
            text,
            starts: std::iter::once(0)
                .chain(text.match_indices('\n').map(|(i, _)| i + 1))
                .collect(),
        }
    }
    fn byte(&self, pos: TextPosition) -> Option<u32> {
        let start = *self.starts.get(pos.line as usize)?;
        let mut column = 0;
        let mut end = start;
        for ch in self.text[start..]
            .chars()
            .take_while(|ch| !matches!(ch, '\n' | '\r'))
        {
            if column >= pos.column {
                break;
            }
            column += ch.len_utf16() as u32;
            end += ch.len_utf8();
        }
        (column == pos.column).then_some(end as u32)
    }
    pub(super) fn range(&self, span: Span) -> TextRange {
        let pos = |byte: u32| {
            let offset = byte as usize;
            let line = self.starts.partition_point(|&i| i <= offset) - 1;
            TextPosition {
                line: line as u32,
                column: self.text[self.starts[line]..offset].encode_utf16().count() as u32,
            }
        };
        TextRange {
            start: pos(span.start),
            end: pos(span.end),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Symbol<'a> {
    Binding(SymbolId),
    Unresolved(&'a str),
    Member(NodeId, bool, &'a str),
}

fn owner(sem: &Semantic<'_>, node: NodeId) -> Option<(NodeId, bool)> {
    let mut is_static = false;
    for (ancestor, node) in sem.nodes().ancestors_enumerated(node) {
        match node.kind() {
            AstKind::Class(_) | AstKind::StructStatement(_) => return Some((ancestor, is_static)),
            AstKind::MethodDefinition(m) => is_static = m.r#static,
            AstKind::PropertyDefinition(p) => is_static = p.r#static,
            AstKind::StaticBlock(_) => is_static = true,
            // Arrows capture this. An ordinary nested function introduces a new receiver.
            AstKind::Function(_)
                if !matches!(
                    sem.nodes().parent_kind(ancestor),
                    AstKind::MethodDefinition(_)
                ) =>
            {
                return None;
            }
            _ => {}
        }
    }
    None
}

fn writes_member(sem: &Semantic<'_>, node: NodeId, span: Span) -> bool {
    match sem.nodes().parent_kind(node) {
        AstKind::AssignmentExpression(assignment) => assignment.left.span() == span,
        AstKind::UpdateExpression(update) => update.argument.span() == span,
        AstKind::UnaryExpression(unary) => unary.operator.is_delete(),
        AstKind::ForOfStatement(loop_) => loop_.left.span() == span,
        AstKind::ForInStatement(loop_) => loop_.left.span() == span,
        _ => false,
    }
}

struct Occurrence<'a> {
    name: Symbol<'a>,
    span: Span,
    role: HighlightKind,
    definition: bool,
    lens: bool,
    implementation: Option<Span>,
}

fn occurrences<'a>(sem: &Semantic<'_>, text: &'a str) -> Vec<Occurrence<'a>> {
    let mut result = Vec::new();
    for (id, node) in sem.nodes().iter_enumerated() {
        let mut lens = false;
        let mut implementation = None;
        let mut definition = false;
        let mut write = false;
        let (name, span) = match node.kind() {
            AstKind::BindingIdentifier(binding) => {
                let Some(symbol) = binding.symbol_id.get() else {
                    continue;
                };
                definition = true;
                lens = match sem.nodes().parent_kind(id) {
                    AstKind::Function(f) => f.is_function_declaration(),
                    AstKind::Class(_)
                    | AstKind::StructStatement(_)
                    | AstKind::TSInterfaceDeclaration(_) => true,
                    AstKind::VariableDeclarator(decl) => matches!(
                        decl.init,
                        Some(
                            Expression::ArrowFunctionExpression(_)
                                | Expression::FunctionExpression(_)
                        )
                    ),
                    _ => false,
                };
                (Symbol::Binding(symbol), binding.span)
            }
            AstKind::IdentifierReference(reference) => {
                let Some(reference_id) = reference.reference_id.get() else {
                    continue;
                };
                let r = sem.scoping().get_reference(reference_id);
                write = r.is_write();
                let is_heritage = match sem.nodes().parent_kind(id) {
                    AstKind::TSClassImplements(_) | AstKind::TSInterfaceHeritage(_) => true,
                    AstKind::Class(c) => c
                        .heritage
                        .as_ref()
                        .is_some_and(|h| h.expression.span() == reference.span),
                    AstKind::StructStatement(s) => s
                        .super_class
                        .as_ref()
                        .is_some_and(|e| e.span() == reference.span),
                    _ => false,
                };
                if is_heritage {
                    // The reference is the base name. The implementation is the
                    // enclosing class/struct/interface that inherits from it.
                    implementation = sem.nodes().ancestors_enumerated(id).find_map(
                        |(_, ancestor)| match ancestor.kind() {
                            AstKind::Class(c) => {
                                Some(c.id.as_ref().map_or(reference.span, |id| id.span))
                            }
                            AstKind::StructStatement(s) => Some(s.id.span),
                            AstKind::TSInterfaceDeclaration(i) => Some(i.id.span),
                            _ => None,
                        },
                    );
                }
                (
                    r.symbol_id()
                        .map(Symbol::Binding)
                        .unwrap_or_else(|| Symbol::Unresolved(reference.span.source_text(text))),
                    reference.span,
                )
            }
            AstKind::PropertyDefinition(_) | AstKind::MethodDefinition(_) => {
                let (key, static_) = match node.kind() {
                    AstKind::MethodDefinition(m) => {
                        lens = true;
                        (&m.key, m.r#static)
                    }
                    AstKind::PropertyDefinition(p) => (&p.key, p.r#static),
                    _ => continue,
                };
                let span = match key {
                    PropertyKey::StaticIdentifier(key) => key.span,
                    PropertyKey::StringLiteral(key) if key.span.size() > 2 => key.span.shrink(1),
                    _ => continue,
                };
                let Some((class, _)) = owner(sem, id) else {
                    continue;
                };
                definition = true;
                (Symbol::Member(class, static_, span.source_text(text)), span)
            }
            AstKind::StaticMemberExpression(_) | AstKind::ComputedMemberExpression(_) => {
                let span = match node.kind() {
                    AstKind::StaticMemberExpression(access)
                        if matches!(access.object, Expression::ThisExpression(_)) =>
                    {
                        access.property.span
                    }
                    AstKind::ComputedMemberExpression(access)
                        if matches!(access.object, Expression::ThisExpression(_))
                            && matches!(access.expression, Expression::StringLiteral(_))
                            && access.expression.span().size() > 2 =>
                    {
                        access.expression.span().shrink(1)
                    }
                    _ => continue,
                };
                let Some((class, static_)) = owner(sem, id) else {
                    continue;
                };
                write = writes_member(sem, id, node.kind().span());
                (Symbol::Member(class, static_, span.source_text(text)), span)
            }
            _ => continue,
        };
        result.push(Occurrence {
            name,
            span,
            definition,
            lens,
            implementation,
            role: if write {
                HighlightKind::Write
            } else {
                HighlightKind::Read
            },
        });
    }
    result
}

fn analyze<T>(
    path: &Path,
    language: LanguageId,
    text: &str,
    request: impl FnOnce(&Semantic<'_>) -> T,
) -> Option<T> {
    if !matches!(language, LanguageId::ArkTs | LanguageId::TypeScript) {
        return None;
    }
    let arena = Allocator::default();
    let parsed = Parser::new(&arena, text, super::source_type(path, language)).parse();
    if parsed.fatal_error {
        return None;
    }
    let info = SemanticBuilder::new()
        .with_build_nodes(true)
        .build(&parsed.program);
    Some(request(&info.semantic))
}

pub(crate) fn unresolved(
    path: &Path,
    language: LanguageId,
    text: &str,
    pos: TextPosition,
) -> Option<String> {
    let offset = Lines::new(text).byte(pos)?;
    analyze(path, language, text, |sem| {
        occurrences(sem, text)
            .into_iter()
            .find_map(|hit| match hit.name {
                Symbol::Unresolved(name)
                    if hit.role == HighlightKind::Read && hit.span.end == offset =>
                {
                    Some(name.to_owned())
                }
                _ => None,
            })
    })
    .flatten()
}

pub(crate) fn highlights(
    path: &Path,
    language: LanguageId,
    text: &str,
    pos: TextPosition,
) -> Vec<DocumentHighlight> {
    let lines = Lines::new(text);
    let Some(cursor) = lines.byte(pos) else {
        return vec![];
    };
    analyze(path, language, text, |sem| {
        let hits = occurrences(sem, text);
        let Some(selected) = hits
            .iter()
            .find(|hit| hit.span.start <= cursor && cursor <= hit.span.end)
        else {
            return vec![];
        };
        let mut rows: Vec<_> = hits
            .iter()
            .filter(|hit| hit.name == selected.name)
            .map(|hit| DocumentHighlight {
                range: lines.range(hit.span),
                kind: hit.role,
            })
            .collect();
        rows.sort_unstable_by_key(|row| (row.range.start.line, row.range.start.column));
        rows.dedup();
        rows
    })
    .unwrap_or_default()
}

fn implicit_callback(sem: &Semantic<'_>, id: NodeId, name: &str, text: &str) -> bool {
    let component = matches!(
        name,
        "build"
            | "aboutToAppear"
            | "aboutToDisappear"
            | "aboutToReuse"
            | "aboutToRecycle"
            | "onDidBuild"
            | "onWillApplyTheme"
            | "onPageShow"
            | "onPageHide"
            | "onBackPress"
            | "onFormRecycle"
            | "onFormRecover"
    );
    let ability = matches!(
        name,
        "onCreate"
            | "onDestroy"
            | "onNewWant"
            | "onForeground"
            | "onBackground"
            | "onWindowStageCreate"
            | "onWindowStageDestroy"
            | "onWindowStageRestore"
            | "onConfigurationUpdate"
            | "onMemoryLevel"
            | "onSaveState"
            | "onContinue"
    );
    if !component && !ability {
        return false;
    }
    let Some((owner, _)) = owner(sem, id) else {
        return false;
    };
    match sem.nodes().kind(owner) {
        AstKind::StructStatement(_) => component,
        AstKind::Class(class) if ability => class.heritage.as_ref().is_some_and(|h| {
            h.expression.span().source_text(text).rsplit('.').next() == Some("UIAbility")
        }),
        _ => false,
    }
}

// Keep the navigation range intact. Local and server-supplied lenses share
// the same presentation, including decorators with multi-line arguments.
fn align_lenses(sem: &Semantic<'_>, lines: &Lines<'_>, lenses: &mut Vec<CodeLens>) {
    let mut sites = HashMap::new();
    for (id, node) in sem.nodes().iter_enumerated() {
        let (name, decorators, callback) = match node.kind() {
            AstKind::StructStatement(s) => (s.id.span, &s.decorators, false),
            AstKind::Class(c) => {
                let Some(name) = &c.id else { continue };
                (name.span, &c.decorators, false)
            }
            AstKind::Function(f) => {
                let Some(name) = &f.id else { continue };
                (name.span, &f.decorators, false)
            }
            AstKind::MethodDefinition(m) => {
                let key = m.key.span();
                let callback = !m.r#static
                    && implicit_callback(sem, id, key.source_text(lines.text), lines.text);
                (key, &m.decorators, callback)
            }
            AstKind::PropertyDefinition(p) => (p.key.span(), &p.decorators, false),
            _ => continue,
        };
        if decorators.is_empty() && !callback {
            continue;
        }
        let symbol = lines.range(name).start;
        let display = decorators
            .first()
            .map(|d| lines.range(d.span).start.line)
            .filter(|&line| line < symbol.line);
        sites.insert(symbol, (display, callback));
        // Some servers anchor the lens at the start of the declaration line.
        let start = lines.starts[symbol.line as usize];
        if !lines.text[start..name.start as usize].contains(['{', '}', ';']) {
            sites
                .entry(TextPosition {
                    line: symbol.line,
                    column: 0,
                })
                .or_insert((display, callback));
        }
    }
    lenses.retain_mut(|lens| {
        let Some(&(line, callback)) = sites.get(&lens.range.start) else {
            return true;
        };
        lens.display_line = line;
        !callback || lens.action != LensAction::References(0)
    });
}

pub(crate) fn align_remote_lenses(
    path: &Path,
    language: LanguageId,
    text: &str,
    lenses: &mut Vec<CodeLens>,
) {
    if !lenses.is_empty() && (language == LanguageId::ArkTs || text.contains('@')) {
        analyze(path, language, text, |sem| {
            align_lenses(sem, &Lines::new(text), lenses)
        });
    }
}

pub(crate) fn lenses(path: &Path, language: LanguageId, text: &str) -> Vec<CodeLens> {
    analyze(path, language, text, |sem| {
        let lines = Lines::new(text);
        let symbols = occurrences(sem, text);
        // Record only symbols with a visible lens. Counts and navigation
        // share one set of positions, including the zero-usage case.
        let mut targets: HashMap<_, (Vec<TextRange>, Vec<TextRange>)> = symbols
            .iter()
            .filter(|hit| hit.lens)
            .map(|decl| (decl.name, Default::default()))
            .collect();
        for hit in symbols.iter().filter(|hit| !hit.definition) {
            let Some((references, implementations)) = targets.get_mut(&hit.name) else {
                continue;
            };
            references.push(lines.range(hit.span));
            if let Some(span) = hit.implementation {
                implementations.push(lines.range(span));
            }
        }
        let mut lenses = Vec::new();
        for decl in symbols.iter().filter(|hit| hit.lens) {
            let Some((references, implementations)) = targets.remove(&decl.name) else {
                continue;
            };
            let range = lines.range(decl.span);
            lenses.push(CodeLens {
                range,
                display_line: None,
                action: LensAction::References(references.len()),
                targets: Some(references),
            });
            if !implementations.is_empty() {
                lenses.push(CodeLens {
                    range,
                    display_line: None,
                    action: LensAction::Implementations(implementations.len()),
                    targets: Some(implementations),
                });
            }
        }
        align_lenses(sem, &lines, &mut lenses);
        lenses
    })
    .unwrap_or_default()
}

/// A group may be sorted only within uninterrupted import declarations.
/// Bare imports and declarations with comments or attributes are barriers.
struct Import<'a> {
    source: &'a str,
    literal: &'a str,
    type_only: bool,
    default: Option<&'a str>,
    namespace: Option<&'a str>,
    named: Vec<&'a str>,
    semicolon: bool,
}
impl<'a> Import<'a> {
    fn collect(
        decl: &ImportDeclaration<'_>,
        sem: &Semantic<'_>,
        text: &'a str,
        jsx: bool,
    ) -> Option<Self> {
        let specifiers = decl.specifiers.as_ref()?;
        if specifiers.is_empty()
            || decl.phase.is_some()
            || decl.with_clause.is_some()
            || sem.has_comments_between(decl.span)
        {
            return None;
        }
        let before = &text[..decl.span.start as usize];
        let after = &text[decl.span.end as usize..];
        let line = after.split('\n').next().unwrap_or_default().trim();
        if line.starts_with("//")
            || line.starts_with("/*")
            || before.lines().next_back().is_some_and(|line| {
                line.trim_end().ends_with("*/") || line.trim_start().starts_with("//")
            })
        {
            return None;
        }
        let literal = decl.source.span.source_text(text);
        let mut import = Self {
            source: literal.get(1..literal.len().checked_sub(1)?)?,
            literal,
            type_only: decl.import_kind == ImportOrExportKind::Type,
            default: None,
            namespace: None,
            named: Vec::new(),
            semicolon: decl.span.source_text(text).ends_with(';'),
        };
        for spec in specifiers {
            let binding = spec.local();
            // An unresolved or multiply declared binding is not safe to remove.
            let symbol = binding.symbol_id.get()?;
            if !sem.scoping().symbol_redeclarations(symbol).is_empty() {
                return None;
            }
            if sem.scoping().symbol_is_unused(symbol)
                && !(jsx && matches!(binding.name.as_str(), "React" | "h" | "Fragment"))
            {
                continue;
            }
            let raw = spec.span().source_text(text);
            match spec {
                ImportDeclarationSpecifier::ImportSpecifier(_) => import.named.push(raw),
                ImportDeclarationSpecifier::ImportDefaultSpecifier(_) => import.default = Some(raw),
                ImportDeclarationSpecifier::ImportNamespaceSpecifier(_) => {
                    import.namespace = Some(raw)
                }
            }
        }
        Some(import)
    }
    fn empty(&self) -> bool {
        self.default.is_none() && self.namespace.is_none() && self.named.is_empty()
    }
    fn compatible(&self, other: &Self) -> bool {
        self.source == other.source
            && self.type_only == other.type_only
            && self.namespace.is_none()
            && other.namespace.is_none()
            && !(self.default.is_some() && other.default.is_some())
            && !(self.type_only && (self.default.is_some() || other.default.is_some()))
    }
    fn render(mut self) -> String {
        let mut bindings = Vec::new();
        if let Some(default) = self.default {
            bindings.push(default.to_owned())
        }
        if let Some(namespace) = self.namespace {
            bindings.push(namespace.to_owned())
        }
        if !self.named.is_empty() {
            self.named.sort_by(|a, b| {
                a.trim_start_matches("type ")
                    .cmp(b.trim_start_matches("type "))
            });
            bindings.push(format!("{{ {} }}", self.named.join(", ")));
        }
        format!(
            "import {}{} from {}{}",
            if self.type_only { "type " } else { "" },
            bindings.join(", "),
            self.literal,
            if self.semicolon { ";" } else { "" }
        )
    }
}

fn replacement(group: Vec<Import<'_>>, eol: &str) -> String {
    let mut sorted: Vec<_> = group.into_iter().filter(|i| !i.empty()).collect();
    sorted.sort_by_key(|i| (i.source, i.type_only));
    let mut merged: Vec<Import<'_>> = Vec::new();
    for import in sorted {
        if let Some(prior) = merged.last_mut()
            && prior.compatible(&import)
        {
            prior.default = prior.default.or(import.default);
            prior.named.extend(import.named);
        } else {
            merged.push(import);
        }
    }
    merged
        .into_iter()
        .map(Import::render)
        .collect::<Vec<_>>()
        .join(eol)
}

pub(crate) fn organize(path: &Path, language: LanguageId, text: &str) -> CoreResult<String> {
    if !matches!(language, LanguageId::ArkTs | LanguageId::TypeScript) {
        return Ok(text.to_owned());
    }
    let source_type = super::source_type(path, language);
    let arena = Allocator::default();
    let parsed = Parser::new(&arena, text, source_type).parse();
    if let Some(error) = parsed.diagnostics.first() {
        return Err(CoreError::InvalidInput(error.to_string()));
    }
    let info = SemanticBuilder::new()
        .with_build_nodes(true)
        .build(&parsed.program);
    let sem = &info.semantic;
    let jsx = sem.nodes().iter().any(|node| {
        matches!(
            node.kind(),
            AstKind::JSXElement(_) | AstKind::JSXFragment(_)
        )
    });
    let eol = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let mut edits: Vec<(std::ops::Range<usize>, Vec<Import<'_>>)> = Vec::new();
    for statement in &parsed.program.body {
        let Statement::ImportDeclaration(decl) = statement else {
            continue;
        };
        let Some(import) = Import::collect(decl, sem, text, jsx) else {
            continue;
        };
        let span = decl.span.start as usize..decl.span.end as usize;
        if let Some((range, group)) = edits.last_mut() {
            let gap = &text[range.end..span.start];
            if gap.trim().is_empty() && gap.matches('\n').count() <= 1 {
                group.push(import);
                range.end = span.end;
                continue;
            }
        }
        edits.push((span, vec![import]));
    }
    let mut output = text.to_owned();
    for (mut range, group) in edits.into_iter().rev() {
        let updated = replacement(group, eol);
        if updated.is_empty() && text[range.end..].starts_with(eol) {
            range.end += eol.len()
        }
        output.replace_range(range, &updated);
    }
    if output != text
        && let Some(error) = Parser::new(&arena, &output, source_type)
            .parse()
            .diagnostics
            .first()
    {
        return Err(CoreError::InvalidInput(error.to_string()));
    }
    Ok(output)
}

#[cfg(test)]
mod tests {
    use super::*;
    use HighlightKind::{Read, Write};
    const ETS: &str = r#"import { unused, label } from '../model/Counter'
import { increment } from '../model/Counter'

@Entry
@Component
struct Index {
  @State count: number = 0
  build() {
    Column({ space: 16 }) {
      Text(label(this.count))
      Button('Increment').onClick(() => {
        this.count = increment(this.count)
      })
    }
  }
}"#;

    fn at(text: &str, needle: &str) -> TextPosition {
        let byte = text.find(needle).unwrap() as u32;
        Lines::new(text).range(Span::new(byte, byte)).start
    }

    #[test]
    fn state_field_and_callback_share_reads_and_writes() {
        let path = Path::new("Index.ets");
        let source = format!(
            "{ETS}\n@Component struct Other {{ @State count:number=0; build() {{ Text(this.count) }} }}"
        );
        let field = at(&source, "count: number");
        let rows = highlights(path, LanguageId::ArkTs, &source, field);
        assert_eq!(
            rows.iter()
                .map(|row| (row.range.start.line, row.kind))
                .collect::<Vec<_>>(),
            [(6, Read), (9, Read), (11, Write), (11, Read)]
        );
        assert_eq!(
            rows,
            highlights(
                path,
                LanguageId::ArkTs,
                &source,
                at(&source, "count = increment")
            )
        );
        let code = organize(path, LanguageId::ArkTs, ETS).unwrap();
        assert!(
            code.starts_with("import { increment, label } from '../model/Counter'\n\n@Entry"),
            "{code}"
        );
        assert_eq!(organize(path, LanguageId::ArkTs, &code).unwrap(), code);
    }

    #[test]
    fn lexical_shadowing_comments_and_unicode_offsets() {
        let text = "let count = 0;\nfunction change(count: number) { count++; }\n'😀'; count += 1;\nconsume(count); // count";
        let path = Path::new("counter.ts");
        let rows = highlights(path, LanguageId::TypeScript, text, at(text, "count +="));
        assert_eq!(
            rows.iter().map(|r| r.kind).collect::<Vec<_>>(),
            [Read, Write, Read]
        );
        assert_eq!(rows[1].range.start.column, 6);
        let shadowed = highlights(path, LanguageId::TypeScript, text, at(text, "count++"));
        assert_eq!(
            shadowed.iter().map(|r| r.kind).collect::<Vec<_>>(),
            [Read, Write]
        );
        assert!(
            highlights(
                path,
                LanguageId::TypeScript,
                text,
                TextPosition {
                    line: 3,
                    column: 21
                }
            )
            .is_empty()
        );
    }

    #[test]
    fn ordinary_functions_do_not_inherit_the_receiver() {
        let text = r#"class Example {
            count=1;
            add(count:number){ this.count++; other.count = count; function f(){ this.count=4; } }
            read=()=>this.count;
        }"#;
        let rows = highlights(
            Path::new("counter.ts"),
            LanguageId::TypeScript,
            text,
            at(text, "count=1"),
        );
        assert_eq!(
            rows.iter().map(|r| r.kind).collect::<Vec<_>>(),
            [Read, Write, Read]
        );
    }

    #[test]
    fn static_and_instance_members_have_distinct_receivers() {
        let text = r#"class Foo {
            static count = 1;
            static { this.count++; }
            ['count']?: number;
            reset() { this['count'] = 1; delete this.count; }
        }"#;
        let kinds = |needle| {
            highlights(
                Path::new("foo.ts"),
                LanguageId::TypeScript,
                text,
                at(text, needle),
            )
            .into_iter()
            .map(|r| r.kind)
            .collect::<Vec<_>>()
        };
        assert_eq!(kinds("count = 1"), [Read, Write]);
        assert_eq!(kinds("count'] ="), [Read, Write, Write]);
    }

    #[test]
    fn lenses_keep_symbol_targets_and_hide_only_implicit_zero_counts() {
        let text = r#"@Entry
@Component
struct Page {
  aboutToAppear() { this.refresh() }
  refresh() { this.aboutToDisappear() }
  aboutToDisappear() {}
  build() { Text('Hello') }
}
class Helper { build() {} }
class Main extends UIAbility { onCreate() {} }"#;
        let path = Path::new("Page.ets");
        let found = lenses(path, LanguageId::ArkTs, text);
        let refs = |name: &str| found.iter().find(|l| l.range.start == at(text, name));
        let page = refs("Page").unwrap();
        assert_eq!(page.display_line, Some(0));
        assert_eq!(page.range.start.line, 2);
        assert!(refs("build() { Text").is_none());
        assert!(refs("aboutToAppear").is_none());
        assert!(refs("onCreate").is_none());
        assert_eq!(
            refs("aboutToDisappear() {}").unwrap().action,
            LensAction::References(1)
        );
        assert_eq!(
            refs("build() {}").unwrap().action,
            LensAction::References(0)
        );

        let remote = |line| CodeLens {
            range: TextRange {
                start: TextPosition { line, column: 0 },
                end: TextPosition { line, column: 1 },
            },
            display_line: None,
            action: LensAction::References(0),
            targets: None,
        };
        let mut result = vec![remote(2), remote(6)];
        align_remote_lenses(path, LanguageId::ArkTs, text, &mut result);
        assert_eq!(result.len(), 1);
        assert_eq!(result[0].display_line, Some(0));
        assert_eq!(result[0].range.start.line, 2);
    }

    #[test]
    fn references_and_implementations_follow_binding_ids() {
        let text = r#"interface Reader { read():void }
class A implements Reader { read(){ use(); } }
function use() {}
function scope(){ const use=()=>42; return use(); }
use();
const again:Reader = new A();"#;
        let lenses = lenses(Path::new("index.ts"), LanguageId::TypeScript, text);
        let has = |needle, action| {
            lenses
                .iter()
                .any(|lens| lens.range.start == at(text, needle) && lens.action == action)
        };
        assert!(
            has("Reader { read():void", LensAction::Implementations(1)),
            "{lenses:?}"
        );
        assert!(has("use() {}", LensAction::References(2)), "{lenses:?}");
        assert!(has("use=()=>", LensAction::References(1)), "{lenses:?}");
        assert!(has("A implements", LensAction::References(1)));
        let targets = |name, action| {
            let lens = lenses
                .iter()
                .find(|l| l.range.start == at(text, name) && l.action == action)
                .unwrap();
            lens.targets
                .as_ref()
                .unwrap()
                .iter()
                .map(|r| r.start)
                .collect::<Vec<_>>()
        };
        assert_eq!(
            targets("Reader { read():void", LensAction::Implementations(1)),
            [at(text, "A implements")]
        );
        assert_eq!(
            targets("Reader { read():void", LensAction::References(2)),
            [at(text, "Reader { read(){"), at(text, "Reader = new A")]
        );
        assert_eq!(
            targets("use() {}", LensAction::References(2))
                .iter()
                .map(|p| p.line)
                .collect::<Vec<_>>(),
            [1, 4]
        );
        assert!(targets("scope()", LensAction::References(0)).is_empty());
    }

    #[test]
    fn imports_keep_types_aliases_and_barriers_and_preserve_line_endings() {
        let source = r#"import 'setup';
import type { Unused, Destination } from 'models';
import { type Input, convert as map, skipped } from 'conversions';
import { identity } from 'conversions';
import { /* keep */ metadata } from './decorators';
import {} from './effects';
import { absent } from 'absent';
import { enabled } from './flags'; // retained
import * as data from './data';
export function run(x: Input): Destination { return identity(map(data.read(x))); }
"#
        .replace('\n', "\r\n");
        let path = Path::new("example.ts");
        let result = organize(path, LanguageId::TypeScript, &source).unwrap();
        for kept in [
            "import 'setup';\r\n",
            "import type { Destination } from 'models';",
            "type Input",
            "convert as map",
            "identity",
            "import { /* keep */ metadata } from './decorators';",
            "import {} from './effects';",
            "import { enabled } from './flags'; // retained",
            "import * as data from './data';",
        ] {
            assert!(result.contains(kept), "{kept:?} missing: {result}")
        }
        for deleted in ["Unused", "skipped", "absent"] {
            assert!(!result.contains(deleted), "{result}")
        }
        assert_eq!(result.matches("from 'conversions'").count(), 1);
        assert_eq!(
            organize(path, LanguageId::TypeScript, &result).unwrap(),
            result
        );
    }

    #[test]
    fn imports_sort_js_modules_retain_reexports_and_reject_broken_input() {
        let text = "import {z} from './z';\nimport x from './a';\nimport { b, y } from './a';\nexport { x, y, z };";
        let path = Path::new("app.js");
        let organized = organize(path, LanguageId::TypeScript, text).unwrap();
        assert_eq!(
            organized,
            "import x, { y } from './a';\nimport { z } from './z';\nexport { x, y, z };"
        );
        assert!(organize(path, LanguageId::TypeScript, "import { x from 'broken'").is_err());
    }

    #[test]
    #[ignore = "Measures repeated local requests on generated ArkTS code"]
    fn benchmark_local_vision() {
        use std::{hint::black_box, time::Instant};
        let path = Path::new("Bench.ets");
        let code = format!(
            "{ETS}\n{}",
            (0..500)
                .map(|i| format!("function step{i}(x: number): number {{ return x + {i} }}\n"))
                .collect::<String>()
        );
        let cursor = at(&code, "count: number");
        let started = Instant::now();
        assert_eq!(highlights(path, LanguageId::ArkTs, &code, cursor).len(), 4);
        let cold = started.elapsed();
        let start = Instant::now();
        for _ in 0..50 {
            black_box(highlights(path, LanguageId::ArkTs, &code, cursor));
        }
        let warm = start.elapsed() / 50;
        let start = Instant::now();
        for _ in 0..50 {
            black_box(lenses(path, LanguageId::ArkTs, &code));
        }
        let lens = start.elapsed() / 50;
        let start = Instant::now();
        for _ in 0..50 {
            black_box(organize(path, LanguageId::ArkTs, &code).unwrap());
        }
        eprintln!(
            "{} bytes, {} lines, initial highlight {cold:?}, mean of 50: highlight {warm:?}, code lenses {lens:?}, optimize imports {:?}",
            code.len(),
            code.lines().count(),
            start.elapsed() / 50
        );
    }
}
