//! Local expression type inference for Type Info.
use std::collections::HashMap;

use super::index::Snapshot;
use super::source_type;
use open_deveco_core::{LanguageId, TextPosition, TypeInfo};
use oxc_allocator::Allocator;
use oxc_ast::AstKind;
use oxc_ast::ast::{ArrayExpressionElement, Expression, TSType, VariableDeclarator};
use oxc_parser::Parser;
use oxc_semantic::{Semantic, SemanticBuilder};
use oxc_span::{GetSpan, Span};

#[derive(Default)]
struct TypeDef {
    fields: HashMap<String, String>,
    methods: HashMap<String, String>,
}

#[derive(Default)]
struct Env {
    symbol_types: HashMap<(u32, u32), String>,
    named: HashMap<String, String>,
    types: HashMap<String, TypeDef>,
    type_bodies: Vec<((u32, u32), String)>,
    functions: HashMap<String, Vec<String>>,
}

fn span_key(span: Span) -> (u32, u32) {
    (span.start, span.end)
}

fn range_key(range: std::ops::Range<usize>) -> (u32, u32) {
    (range.start as u32, range.end as u32)
}

fn annotation_text(text: &str, annotation: &oxc_ast::ast::TSTypeAnnotation<'_>) -> String {
    text.get(annotation.span.start as usize..annotation.span.end as usize)
        .unwrap_or_default()
        .trim()
        .trim_start_matches(':')
        .trim()
        .to_owned()
}

fn ts_type_text(text: &str, ty: &TSType<'_>) -> String {
    text.get(ty.span().start as usize..ty.span().end as usize)
        .unwrap_or_default()
        .trim()
        .to_owned()
}

impl Env {
    fn owner_at(&self, offset: u32) -> Option<&str> {
        self.type_bodies
            .iter()
            .filter(|((start, end), _)| *start <= offset && offset <= *end)
            .min_by_key(|((start, end), _)| *end - *start)
            .map(|(_, name)| name.as_str())
    }

    fn resolve_identifier(
        &self,
        semantic: &Semantic<'_>,
        reference: Option<oxc_semantic::ReferenceId>,
    ) -> Option<String> {
        let reference = reference?;
        let symbol = semantic.scoping().get_reference(reference).symbol_id()?;
        let span = span_key(semantic.scoping().symbol_span(symbol));
        self.symbol_types.get(&span).cloned()
    }

    fn member_type(
        &self,
        object_type: &str,
        property: &str,
        owner: Option<&str>,
    ) -> Option<String> {
        // Builtin primitive and collection members.
        let base = object_type.trim();
        if base == "string" {
            return match property {
                "length" => Some("number".into()),
                "toUpperCase" | "toLowerCase" | "trim" | "trimStart" | "trimEnd" | "slice"
                | "substring" | "substr" | "replace" | "replaceAll" | "padStart" | "padEnd"
                | "charAt" | "concat" => Some("string".into()),
                "split" => Some("string[]".into()),
                "indexOf" | "lastIndexOf" | "charCodeAt" | "localeCompare" => Some("number".into()),
                "startsWith" | "endsWith" | "includes" => Some("boolean".into()),
                _ => None,
            };
        }
        if base == "number" {
            return match property {
                "toFixed" | "toString" | "toPrecision" | "toExponential" => Some("string".into()),
                "toLocaleString" => Some("string".into()),
                _ => None,
            };
        }
        if base == "boolean" {
            return (property == "toString").then(|| "string".into());
        }
        if let Some(element) = base.strip_suffix("[]") {
            return match property {
                "length" | "indexOf" | "lastIndexOf" | "findIndex" | "push" | "unshift" => {
                    Some("number".into())
                }
                "join" => Some("string".into()),
                "slice" | "concat" | "filter" | "reverse" | "sort" => Some(base.to_owned()),
                "map" => None,
                "pop" | "shift" | "find" | "at" => Some(element.to_owned()),
                "includes" | "some" | "every" => Some("boolean".into()),
                _ => None,
            };
        }
        if let Some(inner) = base
            .strip_prefix("Array<")
            .and_then(|s| s.strip_suffix('>'))
        {
            return self.member_type(&format!("{inner}[]"), property, owner);
        }
        if base == "Promise" || base.starts_with("Promise<") {
            return None;
        }
        let type_name = base.split('<').next().unwrap_or(base);
        if let Some(definition) = self.types.get(type_name) {
            if let Some(field) = definition.fields.get(property) {
                return Some(field.clone());
            }
            if let Some(method) = definition.methods.get(property) {
                return Some(method.clone());
            }
        }
        if let Some(owner) = owner
            && let Some(definition) = self.types.get(owner)
        {
            if let Some(field) = definition.fields.get(property) {
                return Some(field.clone());
            }
            if let Some(method) = definition.methods.get(property) {
                return Some(method.clone());
            }
        }
        None
    }
}

fn builtin_call(name: &str) -> Option<String> {
    Some(
        match name {
            "String" => "string",
            "Number" | "parseInt" | "parseFloat" => "number",
            "Boolean" => "boolean",
            "Array" => "any[]",
            "Object" => "Object",
            "Symbol" => "symbol",
            "BigInt" => "bigint",
            _ => return None,
        }
        .into(),
    )
}

fn member_name(expression: &Expression<'_>) -> Option<String> {
    match expression {
        Expression::Identifier(identifier) => Some(identifier.name.to_string()),
        Expression::StaticMemberExpression(member) => Some(member.property.name.to_string()),
        _ => None,
    }
}

fn infer_call(
    callee: &Expression<'_>,
    text: &str,
    env: &Env,
    semantic: &Semantic<'_>,
    offset: u32,
) -> Option<String> {
    match callee {
        Expression::Identifier(identifier) => {
            let name = identifier.name.as_str();
            if let Some(builtin) = builtin_call(name) {
                return Some(builtin);
            }
            if let Some(reference) = identifier.reference_id.get()
                && let Some(symbol) = semantic.scoping().get_reference(reference).symbol_id()
            {
                let span = span_key(semantic.scoping().symbol_span(symbol));
                if let Some(found) = env.symbol_types.get(&span)
                    && (found.starts_with('(') || found.contains("=>"))
                {
                    return function_return(found);
                }
            }
            if let Some(returns) = env.functions.get(name) {
                return returns.first().cloned();
            }
            None
        }
        Expression::StaticMemberExpression(member) => {
            let property = member.property.name.as_str();
            let object_type = infer_expression(&member.object, text, env, semantic, offset);
            if let Some(object_type) = object_type {
                if let Some(result) = env.member_type(&object_type, property, env.owner_at(offset))
                {
                    return Some(result);
                }
                if let Some(inner) = object_type
                    .strip_prefix("Promise<")
                    .and_then(|s| s.strip_suffix('>'))
                    && matches!(property, "then" | "catch" | "finally")
                {
                    return Some(format!("Promise<{inner}>"));
                }
            }
            // Fall back to a unique local method return type.
            env.types
                .values()
                .find_map(|definition| definition.methods.get(property).cloned())
                .or_else(|| {
                    env.functions
                        .get(property)
                        .and_then(|returns| returns.first().cloned())
                })
        }
        _ => {
            let ty = infer_expression(callee, text, env, semantic, offset)?;
            function_return(&ty)
        }
    }
}

fn function_return(ty: &str) -> Option<String> {
    let ty = ty.trim();
    if let Some((_, rest)) = ty.rsplit_once("=>") {
        return Some(rest.trim().trim_start_matches(':').trim().to_owned());
    }
    if ty.starts_with('(')
        && let Some((_, after)) = ty.rsplit_once("):")
    {
        return Some(after.trim().to_owned());
    }
    None
}

fn strip_promise(ty: &str) -> String {
    let ty = ty.trim();
    if let Some(inner) = ty
        .strip_prefix("Promise<")
        .and_then(|s| s.strip_suffix('>'))
        .or_else(|| ty.strip_prefix("Promise.").map(|s| s.trim()))
    {
        return inner.trim().to_owned();
    }
    ty.to_owned()
}

fn infer_array(
    elements: &[ArrayExpressionElement<'_>],
    text: &str,
    env: &Env,
    semantic: &Semantic<'_>,
    offset: u32,
) -> Option<String> {
    let mut element_type: Option<String> = None;
    for element in elements {
        let Some(expression) = element.as_expression() else {
            continue;
        };
        let Some(ty) = infer_expression(expression, text, env, semantic, offset) else {
            continue;
        };
        match &element_type {
            None => element_type = Some(ty),
            Some(first) if first == &ty => {}
            Some(_) => return Some("any[]".into()),
        }
    }
    Some(match element_type {
        Some(ty) => format!("{ty}[]"),
        None => "any[]".into(),
    })
}

fn infer_binary(operator: &str, left: Option<String>, right: Option<String>) -> Option<String> {
    match operator {
        "+" => {
            if left.as_deref() == Some("string") || right.as_deref() == Some("string") {
                Some("string".into())
            } else if left.as_deref() == Some("number") || right.as_deref() == Some("number") {
                Some("number".into())
            } else {
                left.or(right)
            }
        }
        "-" | "*" | "/" | "%" | "**" | "&" | "|" | "^" | "<<" | ">>" | ">>>" => {
            Some("number".into())
        }
        "==" | "===" | "!=" | "!==" | "<" | ">" | "<=" | ">=" | "in" | "instanceof" => {
            Some("boolean".into())
        }
        _ => left.or(right),
    }
}

fn infer_expression(
    expression: &Expression<'_>,
    text: &str,
    env: &Env,
    semantic: &Semantic<'_>,
    offset: u32,
) -> Option<String> {
    match expression {
        Expression::StringLiteral(_)
        | Expression::TemplateLiteral(_)
        | Expression::TaggedTemplateExpression(_) => Some("string".into()),
        Expression::NumericLiteral(_) => Some("number".into()),
        Expression::BigIntLiteral(_) => Some("bigint".into()),
        Expression::BooleanLiteral(_) => Some("boolean".into()),
        Expression::NullLiteral(_) => Some("null".into()),
        Expression::RegExpLiteral(_) => Some("RegExp".into()),
        Expression::Identifier(identifier) => {
            if identifier.name.as_str() == "undefined" {
                return Some("undefined".into());
            }
            env.resolve_identifier(semantic, identifier.reference_id.get())
                .or_else(|| env.named.get(identifier.name.as_str()).cloned())
                .or_else(|| {
                    env.types
                        .contains_key(identifier.name.as_str())
                        .then(|| identifier.name.to_string())
                })
        }
        Expression::ThisExpression(_) => env.owner_at(offset).map(str::to_owned),
        Expression::StaticMemberExpression(member) => {
            let object_type = infer_expression(&member.object, text, env, semantic, offset)?;
            env.member_type(
                &object_type,
                member.property.name.as_str(),
                env.owner_at(offset),
            )
        }
        Expression::ComputedMemberExpression(member) => {
            let object_type = infer_expression(&member.object, text, env, semantic, offset)?;
            if let Expression::StringLiteral(index) = &member.expression
                && let Some(property) = index.value.as_str()
            {
                env.member_type(&object_type, property, env.owner_at(offset))
            } else if let Some(element) = object_type.strip_suffix("[]") {
                Some(element.to_owned())
            } else {
                object_type
                    .strip_prefix("Record<")
                    .and_then(|s| s.strip_suffix('>'))
                    .and_then(|s| s.split_once(','))
                    .map(|(_, value)| value.trim().to_owned())
            }
        }
        Expression::CallExpression(call) => infer_call(&call.callee, text, env, semantic, offset),
        Expression::NewExpression(new) => member_name(&new.callee),
        Expression::ArrayExpression(array) => {
            infer_array(&array.elements, text, env, semantic, offset)
        }
        Expression::ObjectExpression(_) => Some("object".into()),
        Expression::ParenthesizedExpression(parenthesized) => {
            infer_expression(&parenthesized.expression, text, env, semantic, offset)
        }
        Expression::BinaryExpression(binary) => infer_binary(
            binary.operator.as_str(),
            infer_expression(&binary.left, text, env, semantic, offset),
            infer_expression(&binary.right, text, env, semantic, offset),
        ),
        Expression::LogicalExpression(logical) => {
            infer_expression(&logical.left, text, env, semantic, offset)
                .or_else(|| infer_expression(&logical.right, text, env, semantic, offset))
        }
        Expression::UnaryExpression(unary) => Some(
            match unary.operator.as_str() {
                "!" | "delete" => "boolean",
                "typeof" => "string",
                "void" => "undefined",
                _ => "number",
            }
            .into(),
        ),
        Expression::ConditionalExpression(conditional) => {
            infer_expression(&conditional.consequent, text, env, semantic, offset)
                .or_else(|| infer_expression(&conditional.alternate, text, env, semantic, offset))
        }
        Expression::AssignmentExpression(assignment) => {
            infer_expression(&assignment.right, text, env, semantic, offset)
        }
        Expression::AwaitExpression(await_expression) => {
            infer_expression(&await_expression.argument, text, env, semantic, offset)
                .map(|ty| strip_promise(&ty))
        }
        Expression::TSAsExpression(cast) => Some(ts_type_text(text, &cast.type_annotation)),
        Expression::TSSatisfiesExpression(cast) => Some(ts_type_text(text, &cast.type_annotation)),
        Expression::TSTypeAssertion(cast) => Some(ts_type_text(text, &cast.type_annotation)),
        Expression::TSNonNullExpression(non_null) => {
            infer_expression(&non_null.expression, text, env, semantic, offset)
        }
        Expression::ChainExpression(chain) => match &chain.expression {
            oxc_ast::ast::ChainElement::CallExpression(call) => {
                infer_call(&call.callee, text, env, semantic, offset)
            }
            oxc_ast::ast::ChainElement::StaticMemberExpression(member) => {
                let object_type = infer_expression(&member.object, text, env, semantic, offset)?;
                env.member_type(
                    &object_type,
                    member.property.name.as_str(),
                    env.owner_at(offset),
                )
            }
            oxc_ast::ast::ChainElement::TSNonNullExpression(non_null) => {
                infer_expression(&non_null.expression, text, env, semantic, offset)
            }
            _ => None,
        },
        Expression::ArrowFunctionExpression(arrow) => arrow
            .return_type
            .as_ref()
            .map(|return_type| annotation_text(text, return_type)),
        Expression::FunctionExpression(function) => function
            .return_type
            .as_ref()
            .map(|ty| annotation_text(text, ty)),
        _ => None,
    }
}

fn is_supported_kind(kind: &AstKind<'_>) -> bool {
    matches!(
        kind,
        AstKind::StringLiteral(_)
            | AstKind::NumericLiteral(_)
            | AstKind::BigIntLiteral(_)
            | AstKind::BooleanLiteral(_)
            | AstKind::NullLiteral(_)
            | AstKind::RegExpLiteral(_)
            | AstKind::TemplateLiteral(_)
            | AstKind::TaggedTemplateExpression(_)
            | AstKind::IdentifierReference(_)
            | AstKind::ThisExpression(_)
            | AstKind::StaticMemberExpression(_)
            | AstKind::ComputedMemberExpression(_)
            | AstKind::CallExpression(_)
            | AstKind::NewExpression(_)
            | AstKind::ArrayExpression(_)
            | AstKind::ObjectExpression(_)
            | AstKind::ParenthesizedExpression(_)
            | AstKind::BinaryExpression(_)
            | AstKind::LogicalExpression(_)
            | AstKind::UnaryExpression(_)
            | AstKind::ConditionalExpression(_)
            | AstKind::AssignmentExpression(_)
            | AstKind::AwaitExpression(_)
            | AstKind::TSAsExpression(_)
            | AstKind::TSSatisfiesExpression(_)
            | AstKind::TSTypeAssertion(_)
            | AstKind::TSNonNullExpression(_)
            | AstKind::ChainExpression(_)
            | AstKind::ArrowFunctionExpression(_)
    )
}

fn infer_kind(
    kind: &AstKind<'_>,
    text: &str,
    env: &Env,
    semantic: &Semantic<'_>,
    offset: u32,
) -> Option<String> {
    match kind {
        AstKind::StringLiteral(_)
        | AstKind::TemplateLiteral(_)
        | AstKind::TaggedTemplateExpression(_) => Some("string".into()),
        AstKind::NumericLiteral(_) => Some("number".into()),
        AstKind::BigIntLiteral(_) => Some("bigint".into()),
        AstKind::BooleanLiteral(_) => Some("boolean".into()),
        AstKind::NullLiteral(_) => Some("null".into()),
        AstKind::RegExpLiteral(_) => Some("RegExp".into()),
        AstKind::IdentifierReference(identifier) => {
            if identifier.name.as_str() == "undefined" {
                return Some("undefined".into());
            }
            env.resolve_identifier(semantic, identifier.reference_id.get())
                .or_else(|| env.named.get(identifier.name.as_str()).cloned())
                .or_else(|| {
                    env.types
                        .contains_key(identifier.name.as_str())
                        .then(|| identifier.name.to_string())
                })
        }
        AstKind::ThisExpression(_) => env.owner_at(offset).map(str::to_owned),
        AstKind::StaticMemberExpression(member) => {
            let object_type = infer_expression(&member.object, text, env, semantic, offset)?;
            env.member_type(
                &object_type,
                member.property.name.as_str(),
                env.owner_at(offset),
            )
        }
        AstKind::ComputedMemberExpression(member) => {
            let object_type = infer_expression(&member.object, text, env, semantic, offset)?;
            if let Expression::StringLiteral(index) = &member.expression
                && let Some(property) = index.value.as_str()
            {
                env.member_type(&object_type, property, env.owner_at(offset))
            } else if let Some(element) = object_type.strip_suffix("[]") {
                Some(element.to_owned())
            } else if let Some((_, value)) = object_type
                .strip_prefix("Record<")
                .and_then(|s| s.strip_suffix('>'))
                .and_then(|s| s.split_once(','))
            {
                Some(value.trim().to_owned())
            } else {
                None
            }
        }
        AstKind::CallExpression(call) => infer_call(&call.callee, text, env, semantic, offset),
        AstKind::NewExpression(new) => member_name(&new.callee),
        AstKind::ArrayExpression(array) => {
            infer_array(&array.elements, text, env, semantic, offset)
        }
        AstKind::ObjectExpression(_) => Some("object".into()),
        AstKind::ParenthesizedExpression(parenthesized) => {
            infer_expression(&parenthesized.expression, text, env, semantic, offset)
        }
        AstKind::BinaryExpression(binary) => infer_binary(
            binary.operator.as_str(),
            infer_expression(&binary.left, text, env, semantic, offset),
            infer_expression(&binary.right, text, env, semantic, offset),
        ),
        AstKind::LogicalExpression(logical) => {
            infer_expression(&logical.left, text, env, semantic, offset)
                .or_else(|| infer_expression(&logical.right, text, env, semantic, offset))
        }
        AstKind::UnaryExpression(unary) => Some(
            match unary.operator.as_str() {
                "!" | "delete" => "boolean",
                "typeof" => "string",
                "void" => "undefined",
                _ => "number",
            }
            .into(),
        ),
        AstKind::ConditionalExpression(conditional) => {
            infer_expression(&conditional.consequent, text, env, semantic, offset)
                .or_else(|| infer_expression(&conditional.alternate, text, env, semantic, offset))
        }
        AstKind::AssignmentExpression(assignment) => {
            infer_expression(&assignment.right, text, env, semantic, offset)
        }
        AstKind::AwaitExpression(await_expression) => {
            infer_expression(&await_expression.argument, text, env, semantic, offset)
                .map(|ty| strip_promise(&ty))
        }
        AstKind::TSAsExpression(cast) => Some(ts_type_text(text, &cast.type_annotation)),
        AstKind::TSSatisfiesExpression(cast) => Some(ts_type_text(text, &cast.type_annotation)),
        AstKind::TSTypeAssertion(cast) => Some(ts_type_text(text, &cast.type_annotation)),
        AstKind::TSNonNullExpression(non_null) => {
            infer_expression(&non_null.expression, text, env, semantic, offset)
        }
        AstKind::ChainExpression(chain) => match &chain.expression {
            oxc_ast::ast::ChainElement::CallExpression(call) => {
                infer_call(&call.callee, text, env, semantic, offset)
            }
            oxc_ast::ast::ChainElement::StaticMemberExpression(member) => {
                let object_type = infer_expression(&member.object, text, env, semantic, offset)?;
                env.member_type(
                    &object_type,
                    member.property.name.as_str(),
                    env.owner_at(offset),
                )
            }
            oxc_ast::ast::ChainElement::TSNonNullExpression(non_null) => {
                infer_expression(&non_null.expression, text, env, semantic, offset)
            }
            _ => None,
        },
        AstKind::ArrowFunctionExpression(arrow) => arrow
            .return_type
            .as_ref()
            .map(|ty| annotation_text(text, ty)),
        AstKind::Function(function) => function
            .return_type
            .as_ref()
            .map(|ty| annotation_text(text, ty)),
        _ => None,
    }
}

fn collect_env(semantic: &Semantic<'_>, text: &str) -> Env {
    let mut env = Env::default();
    // First pass: named types and function return types.
    for node in semantic.nodes().iter() {
        match node.kind() {
            AstKind::Class(class) => {
                if let Some(id) = &class.id {
                    let name = id.name.to_string();
                    env.types.entry(name.clone()).or_default();
                    env.type_bodies.push((
                        range_key(class.body.span.start as usize..class.body.span.end as usize),
                        name,
                    ));
                }
            }
            AstKind::StructStatement(structure) => {
                let name = structure.id.name.to_string();
                env.types.entry(name.clone()).or_default();
                env.type_bodies.push((
                    range_key(structure.body.span.start as usize..structure.body.span.end as usize),
                    name,
                ));
            }
            AstKind::TSInterfaceDeclaration(interface) => {
                let name = interface.id.name.to_string();
                env.types.entry(name.clone()).or_default();
                env.type_bodies.push((
                    range_key(interface.body.span.start as usize..interface.body.span.end as usize),
                    name,
                ));
            }
            AstKind::Function(function) => {
                let return_type = function
                    .return_type
                    .as_ref()
                    .map(|ty| annotation_text(text, ty));
                if let (Some(id), Some(return_type)) = (&function.id, return_type) {
                    env.functions
                        .entry(id.name.to_string())
                        .or_default()
                        .push(return_type);
                }
            }
            _ => {}
        }
    }
    // Second pass: functions/methods return types, then bindings.
    for node in semantic.nodes().iter() {
        match node.kind() {
            AstKind::MethodDefinition(method) => {
                let return_type = method
                    .value
                    .return_type
                    .as_ref()
                    .map(|ty| annotation_text(text, ty))
                    .unwrap_or_else(|| "void".into());
                let name = text
                    .get(method.key.span().start as usize..method.key.span().end as usize)
                    .unwrap_or_default()
                    .trim_matches(['"', '\''])
                    .to_owned();
                if name.is_empty() {
                    continue;
                }
                env.functions
                    .entry(name.clone())
                    .or_default()
                    .push(return_type.clone());
                if let Some(owner) = env.owner_at(method.key.span().start).map(str::to_owned)
                    && let Some(definition) = env.types.get_mut(&owner)
                {
                    definition.methods.insert(name, return_type);
                }
            }
            AstKind::Function(function) => {
                if let Some(id) = &function.id {
                    let return_type = function
                        .return_type
                        .as_ref()
                        .map(|ty| annotation_text(text, ty))
                        .unwrap_or_else(|| "void".into());
                    if let Some(owner) = env.owner_at(id.span.start).map(str::to_owned)
                        && let Some(definition) = env.types.get_mut(&owner)
                    {
                        definition.methods.insert(id.name.to_string(), return_type);
                    }
                }
            }
            AstKind::Class(class) => {
                if let Some(id) = &class.id {
                    let name = id.name.to_string();
                    env.symbol_types.insert(span_key(id.span), name.clone());
                    env.named.insert(name.clone(), name);
                }
            }
            AstKind::StructStatement(structure) => {
                let name = structure.id.name.to_string();
                env.symbol_types
                    .insert(span_key(structure.id.span), name.clone());
                env.named.insert(name.clone(), name);
            }
            AstKind::TSInterfaceDeclaration(interface) => {
                let name = interface.id.name.to_string();
                env.symbol_types
                    .insert(span_key(interface.id.span), name.clone());
                env.named.insert(name.clone(), name);
            }
            _ => {}
        }
    }
    for node in semantic.nodes().iter() {
        match node.kind() {
            AstKind::VariableDeclarator(declarator) => {
                collect_binding(declarator, text, &mut env, semantic, true);
            }
            AstKind::FormalParameter(parameter) => {
                if let Some(id) = parameter.pattern.get_binding_identifier() {
                    let ty = parameter
                        .type_annotation
                        .as_ref()
                        .map(|ty| annotation_text(text, ty))
                        .or_else(|| {
                            parameter.initializer.as_ref().and_then(|init| {
                                infer_expression(init, text, &env, semantic, init.span().start)
                            })
                        });
                    if let Some(ty) = ty {
                        env.symbol_types.insert(span_key(id.span), ty.clone());
                        env.named.insert(id.name.to_string(), ty);
                    }
                }
            }
            AstKind::PropertyDefinition(field) => {
                let ty = field
                    .type_annotation
                    .as_ref()
                    .map(|ty| annotation_text(text, ty))
                    .or_else(|| {
                        field.value.as_ref().and_then(|init| {
                            infer_expression(init, text, &env, semantic, init.span().start)
                        })
                    });
                let name = text
                    .get(field.key.span().start as usize..field.key.span().end as usize)
                    .unwrap_or_default()
                    .trim_matches(['"', '\''])
                    .to_owned();
                if let Some(ty) = ty {
                    if !name.is_empty() {
                        env.named.insert(name.clone(), ty.clone());
                    }
                    if let Some(owner) = env.owner_at(field.key.span().start).map(str::to_owned)
                        && let Some(definition) = env.types.get_mut(&owner)
                    {
                        definition.fields.insert(name, ty);
                    }
                }
            }
            AstKind::TSPropertySignature(field) => {
                let Some(ty) = field
                    .type_annotation
                    .as_ref()
                    .map(|ty| annotation_text(text, ty))
                else {
                    continue;
                };
                let name = text
                    .get(field.key.span().start as usize..field.key.span().end as usize)
                    .unwrap_or_default()
                    .trim_matches(['"', '\''])
                    .to_owned();
                if let Some(owner) = env.owner_at(field.key.span().start).map(str::to_owned)
                    && let Some(definition) = env.types.get_mut(&owner)
                {
                    definition.fields.insert(name, ty);
                }
            }
            AstKind::TSTypeAliasDeclaration(alias) => {
                let name = alias.id.name.to_string();
                let ty = ts_type_text(text, &alias.type_annotation);
                env.symbol_types.insert(span_key(alias.id.span), ty.clone());
                env.named.insert(name, ty);
            }
            _ => {}
        }
    }
    env
}

fn collect_binding(
    declarator: &VariableDeclarator<'_>,
    text: &str,
    env: &mut Env,
    semantic: &Semantic<'_>,
    named: bool,
) {
    let Some(id) = declarator.id.get_binding_identifier() else {
        return;
    };
    let ty = declarator
        .type_annotation
        .as_ref()
        .map(|ty| annotation_text(text, ty))
        .or_else(|| {
            declarator
                .init
                .as_ref()
                .and_then(|init| infer_expression(init, text, env, semantic, init.span().start))
        });
    if let Some(ty) = ty {
        env.symbol_types.insert(span_key(id.span), ty.clone());
        if named {
            env.named.insert(id.name.to_string(), ty);
        }
    }
}

/// Infer the expression type at `pos`. Returns the expression text and range.
pub(crate) fn type_info_indexed(
    current_path: &std::path::Path,
    content: &str,
    pos: TextPosition,
    _open_docs: &[(std::path::PathBuf, String)],
    _index: &Snapshot,
) -> Option<TypeInfo> {
    let offset = crate::text::offset_at(content, pos) as u32;
    let allocator = Allocator::default();
    let language = LanguageId::builtin(current_path).unwrap_or(LanguageId::TypeScript);
    let program = Parser::new(&allocator, content, source_type(current_path, language))
        .parse()
        .program;
    let semantic = SemanticBuilder::new()
        .with_build_nodes(true)
        .build(&program)
        .semantic;
    let env = collect_env(&semantic, content);
    let mut best: Option<((u32, u32), AstKind<'_>)> = None;
    for node in semantic.nodes().iter() {
        let kind = node.kind();
        if !is_supported_kind(&kind) {
            continue;
        }
        let span = kind.span();
        if span.start <= offset && offset <= span.end {
            let key = (span.start, span.end);
            let better = best.is_none_or(|(current, _)| (key.1 - key.0) < (current.1 - current.0));
            if better {
                best = Some((key, kind));
            }
        }
    }
    let ((start, end), kind) = best?;
    let ty = infer_kind(&kind, content, &env, &semantic, offset)?;
    let ty = ty.trim();
    if ty.is_empty() {
        return None;
    }
    let expression = content
        .get(start as usize..end as usize)
        .unwrap_or_default()
        .trim()
        .to_owned();
    let range = crate::text::range_of(content, &(start as usize..end as usize));
    Some(TypeInfo {
        expression,
        type_name: ty.to_owned(),
        signature: None,
        documentation: None,
        range: Some(range),
    })
}

/// Return type annotation from a declaration signature such as
/// `function pushUrl(options: RouterOptions): Promise<void>`.
pub(crate) fn return_type_from_signature(signature: &str) -> Option<String> {
    let chars: Vec<char> = signature.chars().collect();
    let mut depth = 0i32;
    let mut close = None;
    let mut started = false;
    for (i, ch) in chars.iter().enumerate() {
        match ch {
            '(' => {
                depth += 1;
                started = true;
            }
            ')' if started => {
                depth -= 1;
                if depth == 0 {
                    close = Some(i);
                    break;
                }
            }
            _ => {}
        }
    }
    let close = close?;
    let rest: String = chars[close + 1..].iter().collect();
    let rest = rest.trim_start();
    let annotation = rest.strip_prefix(':').unwrap_or(rest).trim_start();
    let annotation = annotation
        .split(['{', ';', '\n'])
        .next()
        .unwrap_or(annotation)
        .trim();
    (!annotation.is_empty() && !annotation.starts_with('{')).then(|| annotation.to_owned())
}

/// Dotted identifier/call expression text around `pos` for fallback Type Info.
pub(crate) fn expression_text_at(content: &str, pos: TextPosition) -> String {
    let offset = crate::text::offset_at(content, pos);
    let is_char = |c: char| c.is_alphanumeric() || c == '_' || c == '$';
    let mut start = offset.min(content.len());
    while start > 0 {
        let Some(prev) = content[..start].chars().next_back() else {
            break;
        };
        if is_char(prev) || prev == '.' {
            start -= prev.len_utf8();
        } else {
            break;
        }
    }
    let mut end = offset.min(content.len());
    while end < content.len() {
        let Some(next) = content[end..].chars().next() else {
            break;
        };
        if is_char(next) || next == '.' {
            end += next.len_utf8();
        } else {
            break;
        }
    }
    let slice = content.get(start..end).unwrap_or_default().trim();
    let slice = slice.trim_start_matches('.').trim_end_matches('.');
    slice.to_owned()
}
