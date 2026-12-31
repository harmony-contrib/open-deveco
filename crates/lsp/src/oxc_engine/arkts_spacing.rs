//! Apply ArkTS syntax-position spacing rules to formatter output. The
//! formatter runs first, then only the whitespace gaps owned by the selected
//! rules change; line breaks, comments, strings and all other syntax positions
//! stay untouched.
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

use open_deveco_core::{LanguageId, model::LanguageStyle};
use oxc_allocator::Allocator;
use oxc_ast::AstKind;
use oxc_parser::{Parser, config::TokensParserConfig};
use oxc_semantic::SemanticBuilder;
use oxc_span::GetSpan;

#[derive(Clone, Copy, PartialEq, Eq)]
enum ParenKind {
    Declaration,
    Call,
    Control,
}

pub(super) fn apply(path: &Path, source: &str, style: LanguageStyle) -> String {
    let defaults = LanguageStyle::default();
    if source.is_empty()
        || (style.space_before_declaration_parentheses
            == defaults.space_before_declaration_parentheses
            && style.space_before_call_parentheses == defaults.space_before_call_parentheses
            && style.space_before_control_parentheses == defaults.space_before_control_parentheses
            && style.space_around_operators == defaults.space_around_operators
            && style.space_before_left_brace == defaults.space_before_left_brace)
    {
        return source.to_owned();
    }

    let arena = Allocator::default();
    let parsed = Parser::new(
        &arena,
        source,
        crate::oxc_engine::source_type(path, LanguageId::ArkTs),
    )
    .with_config(TokensParserConfig)
    .parse();
    if !parsed.diagnostics.is_empty() {
        return source.to_owned();
    }
    let tokens = Tokens::new(source, &parsed.tokens);
    if tokens.is_empty() {
        return source.to_owned();
    }
    let sem = SemanticBuilder::new()
        .with_build_nodes(true)
        .build(&parsed.program)
        .semantic;
    let mates = tokens.paren_mates();

    let mut parens: BTreeMap<usize, ParenKind> = BTreeMap::new();
    let mut operators = BTreeSet::new();
    let mut braces = BTreeSet::new();

    for node in sem.nodes().iter() {
        match node.kind() {
            AstKind::Function(function) => {
                if let Some(index) = tokens.at(function.params.span.start)
                    && tokens.text(index) == "("
                {
                    parens.insert(index, ParenKind::Declaration);
                }
            }
            AstKind::ArrowFunctionExpression(arrow) => {
                let start = arrow
                    .return_type
                    .as_ref()
                    .map_or(arrow.params.span.end, |annotation| annotation.span.end);
                let end = arrow.body.span().start;
                if let Some(index) = tokens.operator_between(start, end, "=>") {
                    operators.insert(index);
                }
            }
            AstKind::CallExpression(call) => {
                let start = call
                    .type_arguments
                    .as_ref()
                    .map_or(call.callee.span().end, |types| types.span.end)
                    .max(call.callee.span().end);
                if let Some(index) = tokens.first_before(start, call.span.end, "(") {
                    parens.insert(index, ParenKind::Call);
                }
            }
            AstKind::NewExpression(expression) => {
                let start = expression
                    .type_arguments
                    .as_ref()
                    .map_or(expression.callee.span().end, |types| types.span.end)
                    .max(expression.callee.span().end);
                if let Some(index) = tokens.first_before(start, expression.span.end, "(") {
                    parens.insert(index, ParenKind::Call);
                }
            }
            AstKind::ETSNewClassInstanceExpression(expression) if expression.has_arguments => {
                let start = expression.type_annotation.span().end;
                if let Some(index) = tokens.first_before(start, expression.span.end, "(") {
                    parens.insert(index, ParenKind::Call);
                }
            }
            AstKind::ArkUIComponentExpression(component) => {
                let start = component
                    .type_arguments
                    .as_ref()
                    .map_or(component.callee.span().end, |types| types.span.end)
                    .max(component.callee.span().end);
                if let Some(open) = tokens.first_before(start, component.span.end, "(") {
                    parens.insert(open, ParenKind::Call);
                    if component.has_children
                        && let Some(close) = mates[open]
                        && let Some(brace) = tokens.index(close + 1)
                        && tokens.text(brace) == "{"
                    {
                        braces.insert(brace);
                    }
                }
            }
            AstKind::IfStatement(statement) => {
                if let Some(open) =
                    tokens.first_before(statement.span.start, statement.span.end, "(")
                {
                    parens.insert(open, ParenKind::Control);
                }
            }
            AstKind::WhileStatement(statement) => {
                if let Some(open) =
                    tokens.first_before(statement.span.start, statement.span.end, "(")
                {
                    parens.insert(open, ParenKind::Control);
                }
            }
            AstKind::DoWhileStatement(statement) => {
                let from = statement.body.span().end;
                if let Some(keyword) = tokens.first_before(from, statement.span.end, "while")
                    && let Some(open) = tokens.first_before(
                        tokens.spans[keyword].1,
                        statement.test.span().start,
                        "(",
                    )
                {
                    parens.insert(open, ParenKind::Control);
                }
            }
            AstKind::ForStatement(statement) => {
                if let Some(open) =
                    tokens.first_before(statement.span.start, statement.span.end, "(")
                {
                    parens.insert(open, ParenKind::Control);
                }
            }
            AstKind::ForInStatement(statement) => {
                if let Some(open) =
                    tokens.first_before(statement.span.start, statement.span.end, "(")
                {
                    parens.insert(open, ParenKind::Control);
                }
            }
            AstKind::ForOfStatement(statement) => {
                if let Some(open) =
                    tokens.first_before(statement.span.start, statement.span.end, "(")
                {
                    parens.insert(open, ParenKind::Control);
                }
            }
            AstKind::SwitchStatement(statement) => {
                if let Some(open) =
                    tokens.first_before(statement.span.start, statement.span.end, "(")
                {
                    parens.insert(open, ParenKind::Control);
                    if let Some(close) = mates[open]
                        && let Some(brace) = tokens.index(close + 1)
                        && tokens.text(brace) == "{"
                    {
                        braces.insert(brace);
                    }
                }
            }
            AstKind::CatchClause(statement) => {
                if let Some(parameter) = &statement.param
                    && let Some(open) =
                        tokens.first_before(statement.span.start, parameter.span.start, "(")
                {
                    parens.insert(open, ParenKind::Control);
                }
            }
            AstKind::WithStatement(statement) => {
                if let Some(open) =
                    tokens.first_before(statement.span.start, statement.span.end, "(")
                {
                    parens.insert(open, ParenKind::Control);
                }
            }
            AstKind::BinaryExpression(expression) => {
                if let Some(index) = tokens.operator_between(
                    expression.left.span().end,
                    expression.right.span().start,
                    expression.operator.as_str(),
                ) {
                    operators.insert(index);
                }
            }
            AstKind::LogicalExpression(expression) => {
                if let Some(index) = tokens.operator_between(
                    expression.left.span().end,
                    expression.right.span().start,
                    expression.operator.as_str(),
                ) {
                    operators.insert(index);
                }
            }
            AstKind::PrivateInExpression(expression) => {
                if let Some(index) = tokens.operator_between(
                    expression.left.span.end,
                    expression.right.span().start,
                    "in",
                ) {
                    operators.insert(index);
                }
            }
            AstKind::AssignmentExpression(expression) => {
                if let Some(index) = tokens.operator_between(
                    expression.left.span().end,
                    expression.right.span().start,
                    expression.operator.as_str(),
                ) {
                    operators.insert(index);
                }
            }
            AstKind::VariableDeclarator(declarator) => {
                if let Some(init) = &declarator.init
                    && let Some(index) =
                        tokens.operator_between(declarator.id.span().end, init.span().start, "=")
                {
                    operators.insert(index);
                }
            }
            AstKind::AssignmentPattern(pattern) => {
                if let Some(index) = tokens.operator_between(
                    pattern.left.span().end,
                    pattern.right.span().start,
                    "=",
                ) {
                    operators.insert(index);
                }
            }
            AstKind::AssignmentTargetWithDefault(default) => {
                if let Some(index) = tokens.operator_between(
                    default.binding.span().end,
                    default.init.span().start,
                    "=",
                ) {
                    operators.insert(index);
                }
            }
            AstKind::PropertyDefinition(property) => {
                if let Some(value) = &property.value
                    && let Some(index) =
                        tokens.operator_between(property.key.span().end, value.span().start, "=")
                {
                    operators.insert(index);
                }
            }
            AstKind::TSEnumMember(member) => {
                if let Some(initializer) = &member.initializer
                    && let Some(index) =
                        tokens.operator_between(member.id.span().end, initializer.span().start, "=")
                {
                    operators.insert(index);
                }
            }
            AstKind::TSAsExpression(expression) => {
                if let Some(index) = tokens.operator_between(
                    expression.expression.span().end,
                    expression.type_annotation.span().start,
                    "as",
                ) {
                    operators.insert(index);
                }
            }
            AstKind::TSSatisfiesExpression(expression) => {
                if let Some(index) = tokens.operator_between(
                    expression.expression.span().end,
                    expression.type_annotation.span().start,
                    "satisfies",
                ) {
                    operators.insert(index);
                }
            }
            AstKind::ETSInstanceOfExpression(expression) => {
                if let Some(index) = tokens.operator_between(
                    expression.left.span().end,
                    expression.right.span().start,
                    "instanceof",
                ) {
                    operators.insert(index);
                }
            }
            AstKind::BlockStatement(block) => {
                tokens.insert_brace(&mut braces, block.span.start);
            }
            AstKind::FunctionBody(body) => {
                tokens.insert_brace(&mut braces, body.span.start);
            }
            AstKind::ClassBody(body) => {
                tokens.insert_brace(&mut braces, body.span.start);
            }
            AstKind::StructBody(body) => {
                tokens.insert_brace(&mut braces, body.span.start);
            }
            AstKind::TSInterfaceBody(body) => {
                tokens.insert_brace(&mut braces, body.span.start);
            }
            AstKind::TSModuleBlock(block) => {
                tokens.insert_brace(&mut braces, block.span.start);
            }
            AstKind::TSEnumBody(body) => {
                tokens.insert_brace(&mut braces, body.span.start);
            }
            AstKind::AnnotationBody(body) => {
                tokens.insert_brace(&mut braces, body.span.start);
            }
            AstKind::StaticBlock(block) => {
                if let Some(brace) = tokens.first_before(block.span.start, block.span.end, "{") {
                    braces.insert(brace);
                }
            }
            _ => {}
        }
    }

    let mut decisions: BTreeMap<usize, bool> = BTreeMap::new();
    for index in operators {
        decisions.insert(index, style.space_around_operators);
        decisions.insert(index + 1, style.space_around_operators);
    }
    for (index, kind) in parens {
        let value = match kind {
            ParenKind::Declaration => style.space_before_declaration_parentheses,
            ParenKind::Call => style.space_before_call_parentheses,
            ParenKind::Control => style.space_before_control_parentheses,
        };
        decisions.insert(index, value);
    }
    // A left brace owns its preceding gap even when the previous token is an
    // arrow operator.
    for index in braces {
        decisions.insert(index, style.space_before_left_brace);
    }

    tokens.rewrite(&decisions)
}

struct Tokens<'a> {
    source: &'a str,
    spans: Vec<(u32, u32)>,
    starts: Vec<u32>,
}

impl<'a> Tokens<'a> {
    fn new(source: &'a str, tokens: &[oxc_parser::Token]) -> Self {
        let spans: Vec<(u32, u32)> = tokens
            .iter()
            .filter(|token| token.start() < token.end())
            .map(|token| (token.start(), token.end()))
            .collect();
        let starts = spans.iter().map(|&(start, _)| start).collect();
        Self {
            source,
            spans,
            starts,
        }
    }

    fn is_empty(&self) -> bool {
        self.spans.is_empty()
    }

    fn index(&self, index: usize) -> Option<usize> {
        (index < self.spans.len()).then_some(index)
    }

    fn text(&self, index: usize) -> &'a str {
        let (start, end) = self.spans[index];
        &self.source[start as usize..end as usize]
    }

    fn at(&self, offset: u32) -> Option<usize> {
        self.starts.binary_search(&offset).ok()
    }

    fn first_before(&self, from: u32, limit: u32, pattern: &str) -> Option<usize> {
        let mut index = self.starts.partition_point(|&start| start < from);
        while index < self.spans.len() && self.starts[index] < limit {
            if self.text(index) == pattern {
                return Some(index);
            }
            index += 1;
        }
        None
    }

    fn operator_between(&self, from: u32, to: u32, pattern: &str) -> Option<usize> {
        let mut index = self.starts.partition_point(|&start| start < from);
        while index < self.spans.len() && self.starts[index] < to {
            if self.text(index) == pattern && self.spans[index].1 <= to {
                return Some(index);
            }
            index += 1;
        }
        None
    }

    fn insert_brace(&self, braces: &mut BTreeSet<usize>, offset: u32) {
        if let Some(index) = self.at(offset)
            && self.text(index) == "{"
        {
            braces.insert(index);
        }
    }

    fn paren_mates(&self) -> Vec<Option<usize>> {
        let mut stack = Vec::new();
        let mut mates = vec![None; self.spans.len()];
        for index in 0..self.spans.len() {
            match self.text(index) {
                "(" => stack.push(index),
                ")" => {
                    if let Some(open) = stack.pop() {
                        mates[open] = Some(index);
                        mates[index] = Some(open);
                    }
                }
                _ => {}
            }
        }
        mates
    }

    fn rewrite(&self, decisions: &BTreeMap<usize, bool>) -> String {
        if decisions.is_empty() {
            return self.source.to_owned();
        }
        let mut output = String::with_capacity(self.source.len());
        let mut cursor = 0usize;
        for index in 0..self.spans.len() {
            let Some(&space) = decisions.get(&index) else {
                continue;
            };
            if index == 0 {
                continue;
            }
            let (prev_start, prev_end) = self.spans[index - 1];
            let (next_start, next_end) = self.spans[index];
            let gap_start = prev_end as usize;
            let gap_end = next_start as usize;
            let gap = &self.source[gap_start..gap_end];
            if !gap.bytes().all(|byte| byte == b' ' || byte == b'\t') {
                // Keep line breaks and comments untouched.
                continue;
            }
            output.push_str(&self.source[cursor..gap_start]);
            if space
                || (!gap.is_empty()
                    && !safe_without_space(
                        &self.source[prev_start as usize..prev_end as usize],
                        &self.source[next_start as usize..next_end as usize],
                    ))
            {
                output.push(' ');
            }
            cursor = gap_end;
        }
        output.push_str(&self.source[cursor..]);
        output
    }
}

fn safe_without_space(previous: &str, next: &str) -> bool {
    let (Some(&last), Some(&first)) = (previous.as_bytes().last(), next.as_bytes().first()) else {
        return true;
    };
    let identifier =
        |byte: u8| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'$' || byte >= 0x80;
    if identifier(last) && identifier(first) {
        return false;
    }
    !matches!(
        (last, first),
        (b'/', b'/')
            | (b'/', b'*')
            | (b'*', b'/')
            | (b'+', b'+')
            | (b'+', b'=')
            | (b'-', b'-')
            | (b'-', b'=')
            | (b'<', b'<')
            | (b'<', b'=')
            | (b'>', b'>')
            | (b'>', b'=')
            | (b'&', b'&')
            | (b'&', b'=')
            | (b'|', b'|')
            | (b'|', b'=')
            | (b'^', b'=')
            | (b'!', b'=')
            | (b'=', b'>')
            | (b'=', b'=')
            | (b'?', b'?')
            | (b'?', b'.')
    )
}
