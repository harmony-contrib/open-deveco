//! ArkGuard WhiteScan trusted-list analysis.
//!
//! Scans ArkTS sources, module profiles, router maps and NAPI sources to find
//! properties and file names that would be renamed incorrectly by obfuscation.
use crate::{
    LspManager,
    scan_support::{self, Lines, Module},
};
use open_deveco_core::{
    CoreError, CoreResult, LanguageId, WhiteScanCategory as Category,
    WhiteScanDirective as Directive, WhiteScanEntry, WhiteScanManual, WhiteScanModuleInfo,
    WhiteScanReport, WhiteScanRequest,
};
use oxc_allocator::Allocator;
use oxc_ast::{AstKind, ast::*};
use oxc_parser::{ParseOptions, Parser};
use oxc_semantic::SemanticBuilder;
use oxc_span::{GetSpan, Span};
use regex::Regex;
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    fs,
    path::{Path, PathBuf},
    sync::{
        OnceLock,
        atomic::{AtomicBool, Ordering},
    },
    time::Instant,
};
use walkdir::WalkDir;

#[derive(Clone, Debug)]
struct Prop {
    name: String,
    line: usize,
    snippet: String,
}

#[derive(Clone, Debug)]
struct ClassInfo {
    module: String,
    file: PathBuf,
    fields: Vec<Prop>,
    methods: Vec<Prop>,
}

struct ClassRequest {
    category: Category,
    directive: Directive,
    module: String,
    class_name: String,
    reason: String,
    usage_file: PathBuf,
    usage_line: usize,
    include_methods: bool,
}

#[derive(Default)]
struct Collector {
    entries: Vec<WhiteScanEntry>,
    manual: Vec<WhiteScanManual>,
    classes: BTreeMap<String, Vec<ClassInfo>>,
    class_requests: Vec<ClassRequest>,
    scanned_files: usize,
}

impl Collector {
    #[allow(clippy::too_many_arguments)]
    fn entry(
        &mut self,
        path: &Path,
        module: &str,
        span: Span,
        lines: &Lines<'_>,
        category: Category,
        directive: Directive,
        value: impl Into<String>,
        reason: impl Into<String>,
    ) {
        let value = value.into();
        let value = value.trim();
        if value.is_empty() {
            return;
        }
        let (line, _) = lines.position(span.start as usize);
        self.entries.push(WhiteScanEntry {
            category,
            directive,
            value: value.to_owned(),
            module: module.to_owned(),
            file: Some(path.to_path_buf()),
            line,
            reason: reason.into(),
            sample: lines.snippet(line),
        });
    }

    #[allow(clippy::too_many_arguments)]
    fn request(
        &mut self,
        path: &Path,
        module: &str,
        span: Span,
        lines: &Lines<'_>,
        category: Category,
        directive: Directive,
        class_name: String,
        reason: impl Into<String>,
        include_methods: bool,
    ) {
        let (usage_line, _) = lines.position(span.start as usize);
        self.class_requests.push(ClassRequest {
            category,
            directive,
            module: module.to_owned(),
            class_name,
            reason: reason.into(),
            usage_file: path.to_path_buf(),
            usage_line,
            include_methods,
        });
    }
}

fn property_name(key: &PropertyKey<'_>) -> Option<String> {
    key.static_name()
        .and_then(|name| name.into_cow_str())
        .map(|name| name.into_owned())
}

fn literal_string(expr: &Expression<'_>, source: &str) -> Option<String> {
    match expr {
        Expression::StringLiteral(value) => value.value.as_str().map(str::to_owned),
        Expression::TemplateLiteral(value) if value.expressions.is_empty() => {
            let raw = value.span.source_text(source);
            raw.strip_prefix('`')
                .and_then(|raw| raw.strip_suffix('`'))
                .map(str::to_owned)
        }
        _ => None,
    }
}

fn type_name(ty: &TSType<'_>, source: &str) -> Option<String> {
    match ty {
        TSType::TSTypeReference(reference) => {
            let text = reference.type_name.span().source_text(source);
            let name = text.rsplit('.').next()?.trim();
            (!name.is_empty()).then(|| name.to_owned())
        }
        _ => None,
    }
}

fn ignored_type(name: &str) -> bool {
    matches!(
        name,
        "Object"
            | "object"
            | "ESObject"
            | "Record"
            | "Array"
            | "string"
            | "number"
            | "boolean"
            | "any"
            | "unknown"
            | "ObjectExpression"
    )
}

fn expression_type(
    expr: &Expression<'_>,
    source: &str,
    vars: &HashMap<String, String>,
) -> Option<String> {
    match expr {
        Expression::Identifier(id) => vars.get(id.name.as_str()).cloned(),
        Expression::NewExpression(expr) => match &expr.callee {
            Expression::Identifier(id) => Some(id.name.to_string()),
            _ => None,
        },
        Expression::TSAsExpression(ts) => type_name(&ts.type_annotation, source),
        _ => None,
    }
}

fn object_keys(object: &ObjectExpression<'_>) -> Vec<(String, Span)> {
    let mut keys = Vec::new();
    for property in &object.properties {
        let ObjectPropertyKind::ObjectProperty(property) = property else {
            continue;
        };
        if property.computed {
            continue;
        }
        if let Some(name) = property_name(&property.key) {
            keys.push((name, property.key.span()));
        }
    }
    keys
}

fn argument<'a, 'b>(call: &'a CallExpression<'b>, index: usize) -> Option<&'a Expression<'b>> {
    call.arguments.get(index).and_then(Argument::as_expression)
}

fn string_argument(call: &CallExpression<'_>, index: usize, source: &str) -> Option<String> {
    argument(call, index).and_then(|expr| literal_string(expr, source))
}

fn reflection_member(call: &CallExpression<'_>) -> Option<(String, String)> {
    let Expression::StaticMemberExpression(member) = &call.callee else {
        return None;
    };
    let Expression::Identifier(object) = &member.object else {
        return None;
    };
    let property = member.property.name.as_str();
    match (object.name.as_str(), property) {
        ("Reflect", "get" | "set" | "has" | "deleteProperty" | "getOwnPropertyDescriptor") => {
            Some((object.name.to_string(), property.to_owned()))
        }
        (
            "Object",
            "defineProperty"
            | "defineProperties"
            | "getOwnPropertyDescriptor"
            | "getOwnPropertyNames"
            | "keys"
            | "values"
            | "entries",
        ) => Some((
            "Object".to_string(),
            match property {
                "defineProperty" => "defineProperty",
                "defineProperties" => "defineProperties",
                "getOwnPropertyDescriptor" => "getOwnPropertyDescriptor",
                "getOwnPropertyNames" => "getOwnPropertyNames",
                "keys" => "keys",
                "values" => "values",
                _ => "entries",
            }
            .to_owned(),
        )),
        _ => None,
    }
}

fn json_operation(call: &CallExpression<'_>, source: &str) -> Option<&'static str> {
    let Expression::StaticMemberExpression(member) = &call.callee else {
        return None;
    };
    let object = member.object.span().source_text(source).trim();
    if !matches!(object, "JSON" | "ArkTSUtils.ASON" | "ASON") {
        return None;
    }
    match member.property.name.as_str() {
        "parse" => Some("parse"),
        "stringify" => Some("stringify"),
        _ => None,
    }
}

fn json_parse_target(
    semantic: &oxc_semantic::Semantic<'_>,
    node_id: oxc_semantic::NodeId,
    source: &str,
) -> Option<String> {
    for kind in semantic.nodes().ancestor_kinds(node_id).take(6) {
        match kind {
            AstKind::TSAsExpression(ts) => {
                if let Some(name) = type_name(&ts.type_annotation, source)
                    && !ignored_type(&name)
                {
                    return Some(name);
                }
            }
            AstKind::VariableDeclarator(decl) => {
                if let Some(annotation) = &decl.type_annotation
                    && let Some(name) = type_name(&annotation.type_annotation, source)
                    && !ignored_type(&name)
                {
                    return Some(name);
                }
            }
            AstKind::Function(_) | AstKind::ArrowFunctionExpression(_) | AstKind::Program(_) => {
                break;
            }
            _ => {}
        }
    }
    None
}

#[allow(clippy::too_many_arguments)]
fn queue_keys_or_class(
    collector: &mut Collector,
    path: &Path,
    module: &str,
    lines: &Lines<'_>,
    expr: &Expression<'_>,
    source: &str,
    vars: &HashMap<String, String>,
    span: Span,
    category: Category,
    reason: &str,
) {
    if let Expression::ObjectExpression(object) = expr {
        for (name, key_span) in object_keys(object) {
            collector.entry(
                path,
                module,
                key_span,
                lines,
                category,
                Directive::KeepPropertyName,
                name,
                reason,
            );
        }
        return;
    }
    if let Some(class_name) = expression_type(expr, source, vars) {
        if !ignored_type(&class_name) {
            collector.request(
                path,
                module,
                span,
                lines,
                category,
                Directive::KeepPropertyName,
                class_name,
                reason,
                false,
            );
        }
        return;
    }
    let expression = expr.span().source_text(source).trim();
    if !expression.is_empty() {
        let (line, _) = lines.position(span.start as usize);
        collector.manual.push(WhiteScanManual {
            category,
            expression: expression.to_owned(),
            module: module.to_owned(),
            file: Some(path.to_path_buf()),
            line,
            message: "Resolve this dynamic expression and add the required name manually.".into(),
        });
    }
}

fn scan_arkts_file(
    collector: &mut Collector,
    module: &str,
    path: &Path,
    source: &str,
    main_export: Option<&str>,
) {
    let Some(kind) = LanguageId::builtin(path) else {
        return;
    };
    if !matches!(kind, LanguageId::ArkTs | LanguageId::TypeScript) {
        return;
    }
    let allocator = Allocator::default();
    let parsed = Parser::new(
        &allocator,
        source,
        crate::oxc_engine::source_type(path, kind),
    )
    .with_options(ParseOptions {
        parse_regular_expression: true,
        ..Default::default()
    })
    .parse();
    if parsed.fatal_error {
        return;
    }
    collector.scanned_files += 1;
    let lines = Lines::new(source);
    let semantic = SemanticBuilder::new()
        .with_build_nodes(true)
        .build(&parsed.program)
        .semantic;

    // First pass: classes, local string constants, annotated variables.
    let mut var_types = HashMap::<String, String>::new();
    let mut string_consts = HashMap::<String, String>::new();
    let mut record_vars = HashMap::<String, Category>::new();
    for node in semantic.nodes().iter() {
        match node.kind() {
            AstKind::Class(class) => {
                let Some(id) = &class.id else {
                    continue;
                };
                let mut fields = Vec::new();
                let mut methods = Vec::new();
                for element in &class.body.body {
                    let (key, span, computed, is_method, is_constructor) = match element {
                        ClassElement::PropertyDefinition(property) => (
                            &property.key,
                            property.key.span(),
                            property.computed,
                            false,
                            false,
                        ),
                        ClassElement::AccessorProperty(property) => (
                            &property.key,
                            property.key.span(),
                            property.computed,
                            false,
                            false,
                        ),
                        ClassElement::MethodDefinition(method) => {
                            let constructor = method.kind == MethodDefinitionKind::Constructor;
                            (
                                &method.key,
                                method.key.span(),
                                method.computed,
                                true,
                                constructor,
                            )
                        }
                        _ => continue,
                    };
                    if computed {
                        continue;
                    }
                    let Some(name) = property_name(key) else {
                        continue;
                    };
                    let (line, _) = lines.position(span.start as usize);
                    let prop = Prop {
                        name,
                        line,
                        snippet: lines.snippet(line),
                    };
                    if is_method {
                        if !is_constructor {
                            methods.push(prop);
                        }
                    } else {
                        fields.push(prop);
                    }
                }
                collector
                    .classes
                    .entry(id.name.to_string())
                    .or_default()
                    .push(ClassInfo {
                        module: module.to_owned(),
                        file: path.to_path_buf(),
                        fields,
                        methods,
                    });
            }
            AstKind::VariableDeclarator(decl) => {
                let Some(id) = decl.id.get_binding_identifier() else {
                    continue;
                };
                let name = id.name.as_str().to_owned();
                if let Some(init) = &decl.init
                    && let Some(value) = literal_string(init, source)
                {
                    string_consts.insert(name.clone(), value);
                }
                let annotation = decl
                    .type_annotation
                    .as_ref()
                    .map(|annotation| annotation.span.source_text(source))
                    .unwrap_or("");
                let mut ty = decl
                    .type_annotation
                    .as_ref()
                    .and_then(|annotation| type_name(&annotation.type_annotation, source));
                if ty.is_none()
                    && let Some(init) = &decl.init
                {
                    ty = expression_type(init, source, &var_types);
                }
                if let Some(ty) = &ty {
                    var_types.insert(name.clone(), ty.clone());
                }
                let bucket =
                    ty.as_deref() == Some("ValuesBucket") || annotation.contains("ValuesBucket");
                let record = ty.as_deref() == Some("Record") || annotation.contains("Record<");
                if !bucket && !record {
                    continue;
                }
                let category = if bucket {
                    Category::ValueBucket
                } else {
                    Category::RecordProperty
                };
                record_vars.insert(name.clone(), category);
                if let Some(Expression::ObjectExpression(object)) = &decl.init {
                    for (key, key_span) in object_keys(object) {
                        collector.entry(
                            path,
                            module,
                            key_span,
                            &lines,
                            category,
                            Directive::KeepPropertyName,
                            key,
                            "Property of a Record/ValuesBucket value",
                        );
                    }
                }
            }
            _ => {}
        }
    }

    // HAR/HSP entry exports and index file names.
    if let Some(main) = main_export {
        let normalized = main.trim_start_matches("./").replace('\\', "/");
        collector.entry(
            path,
            module,
            Span::new(0, 0),
            &lines,
            Category::HarExport,
            Directive::KeepFileName,
            normalized.clone(),
            "HAR/HSP entry file",
        );
        collector.entry(
            path,
            module,
            Span::new(0, 0),
            &lines,
            Category::HarExport,
            Directive::KeepFile,
            format!("./{normalized}"),
            "HAR/HSP entry file",
        );
        let mut exported = Vec::<(String, Span, Option<String>)>::new();
        for statement in &parsed.program.body {
            match statement {
                Statement::ExportDeclaration(exp) => match &exp.declaration {
                    Declaration::FunctionDeclaration(function) => {
                        if let Some(id) = &function.id {
                            exported.push((id.name.to_string(), id.span, None));
                        }
                    }
                    Declaration::VariableDeclaration(variable) => {
                        for declarator in &variable.declarations {
                            if let Some(id) = declarator.id.get_binding_identifier() {
                                exported.push((id.name.to_string(), id.span, None));
                            }
                        }
                    }
                    Declaration::ClassDeclaration(class) => {
                        if let Some(id) = &class.id {
                            let name = id.name.to_string();
                            exported.push((name.clone(), id.span, Some(name)));
                        }
                    }
                    Declaration::TSEnumDeclaration(decl) => {
                        exported.push((decl.id.name.to_string(), decl.id.span, None));
                    }
                    _ => {}
                },
                Statement::ExportDefaultDeclaration(exp) => match &exp.declaration {
                    ExportDefaultDeclarationKind::FunctionDeclaration(function) => {
                        if let Some(id) = &function.id {
                            exported.push((id.name.to_string(), id.span, None));
                        }
                    }
                    ExportDefaultDeclarationKind::ClassDeclaration(class) => {
                        if let Some(id) = &class.id {
                            let name = id.name.to_string();
                            exported.push((name.clone(), id.span, Some(name)));
                        }
                    }
                    ExportDefaultDeclarationKind::Identifier(id) => {
                        exported.push((id.name.to_string(), id.span, None));
                    }
                    _ => {}
                },
                Statement::ExportNamedDeclaration(exp) => {
                    for specifier in &exp.specifiers {
                        exported.push((
                            specifier.exported.name().to_string(),
                            specifier.span,
                            None,
                        ));
                    }
                }
                _ => {}
            }
        }
        for (name, span, class_name) in exported {
            collector.entry(
                path,
                module,
                span,
                &lines,
                Category::HarExport,
                Directive::KeepGlobalName,
                name,
                "Public export of a HAR/HSP module",
            );
            if let Some(class_name) = class_name {
                collector.request(
                    path,
                    module,
                    span,
                    &lines,
                    Category::HarExport,
                    Directive::KeepPropertyName,
                    class_name,
                    "Public class member of a HAR/HSP module",
                    true,
                );
            }
        }
    }

    // Second pass: dynamic access, reflection, JSON/ASON usage, namespaces.
    for node in semantic.nodes().iter() {
        match node.kind() {
            AstKind::ComputedMemberExpression(member) => {
                let resolved = match &member.expression {
                    Expression::StringLiteral(literal) => literal.value.as_str().map(str::to_owned),
                    Expression::Identifier(id) => string_consts.get(id.name.as_str()).cloned(),
                    _ => None,
                };
                if let Some(value) = resolved {
                    collector.entry(
                        path,
                        module,
                        member.expression.span(),
                        &lines,
                        Category::StringAccess,
                        Directive::KeepPropertyName,
                        value,
                        "Property accessed with a string key",
                    );
                    continue;
                }
                let object_type = expression_type(&member.object, source, &var_types);
                if let Some(class_name) = object_type.filter(|name| !ignored_type(name)) {
                    collector.request(
                        path,
                        module,
                        member.span,
                        &lines,
                        Category::StringAccess,
                        Directive::KeepPropertyName,
                        class_name,
                        "Dynamic property access on a typed object",
                        false,
                    );
                } else {
                    let expression = member.span.source_text(source).trim().to_owned();
                    if !expression.is_empty() {
                        let (line, _) = lines.position(member.span.start as usize);
                        collector.manual.push(WhiteScanManual {
                            category: Category::StringAccess,
                            expression,
                            module: module.to_owned(),
                            file: Some(path.to_path_buf()),
                            line,
                            message: "Resolve this dynamic property key and add it manually."
                                .into(),
                        });
                    }
                }
            }
            AstKind::AssignmentExpression(assignment) => {
                if let AssignmentTarget::StaticMemberExpression(member) = &assignment.left
                    && let Expression::Identifier(object) = &member.object
                    && let Some(category) = record_vars.get(object.name.as_str())
                {
                    collector.entry(
                        path,
                        module,
                        member.property.span,
                        &lines,
                        *category,
                        Directive::KeepPropertyName,
                        member.property.name.to_string(),
                        "Property assigned on a Record/ValuesBucket value",
                    );
                }
            }
            AstKind::ImportExpression(import) => {
                if let Expression::StringLiteral(literal) = &import.source
                    && let Some(value) = literal.value.as_str()
                {
                    collector.entry(
                        path,
                        module,
                        literal.span,
                        &lines,
                        Category::DynamicImport,
                        Directive::KeepFileName,
                        value,
                        "Dynamic import path",
                    );
                }
            }
            AstKind::TSNamespaceDeclaration(namespace) => {
                collector.entry(
                    path,
                    module,
                    namespace.id.span,
                    &lines,
                    Category::NamespaceExport,
                    Directive::KeepGlobalName,
                    namespace.id.name.to_string(),
                    "Namespace declaration",
                );
            }
            AstKind::CallExpression(call) => {
                if let Some(operation) = json_operation(call, source) {
                    if operation == "parse" {
                        if let Some(class_name) =
                            json_parse_target(&semantic, call.node_id.get(), source)
                        {
                            collector.request(
                                path,
                                module,
                                call.span,
                                &lines,
                                Category::JsonModel,
                                Directive::KeepPropertyName,
                                class_name,
                                "Model parsed with JSON/ASON.parse",
                                false,
                            );
                        }
                    } else if let Some(arg) = argument(call, 0) {
                        if let Expression::ObjectExpression(object) = arg {
                            for (name, key_span) in object_keys(object) {
                                collector.entry(
                                    path,
                                    module,
                                    key_span,
                                    &lines,
                                    Category::JsonModel,
                                    Directive::KeepPropertyName,
                                    name,
                                    "Object literal serialized with JSON/ASON.stringify",
                                );
                            }
                        } else if let Some(class_name) = expression_type(arg, source, &var_types) {
                            if !ignored_type(&class_name) {
                                collector.request(
                                    path,
                                    module,
                                    call.span,
                                    &lines,
                                    Category::JsonModel,
                                    Directive::KeepPropertyName,
                                    class_name,
                                    "Model serialized with JSON/ASON.stringify",
                                    false,
                                );
                            }
                        } else if !matches!(arg, Expression::Identifier(_)) {
                            let expression = arg.span().source_text(source).trim().to_owned();
                            if !expression.is_empty() {
                                let (line, _) = lines.position(call.span.start as usize);
                                collector.manual.push(WhiteScanManual {
                                    category: Category::JsonModel,
                                    expression,
                                    module: module.to_owned(),
                                    file: Some(path.to_path_buf()),
                                    line,
                                    message: "Resolve the serialized model type manually.".into(),
                                });
                            }
                        }
                    }
                    continue;
                }
                let Some((object, property)) = reflection_member(call) else {
                    continue;
                };
                match (object.as_str(), property.as_str()) {
                    ("Reflect", "get" | "set" | "has" | "deleteProperty")
                    | ("Reflect", "getOwnPropertyDescriptor")
                    | ("Object", "defineProperty")
                    | ("Object", "getOwnPropertyDescriptor") => {
                        if let Some(key) = string_argument(call, 1, source) {
                            collector.entry(
                                path,
                                module,
                                call.span,
                                &lines,
                                Category::Reflection,
                                Directive::KeepPropertyName,
                                key,
                                format!("{object}.{property} uses a string property name"),
                            );
                        } else {
                            let expression = call.span.source_text(source).trim().to_owned();
                            let (line, _) = lines.position(call.span.start as usize);
                            collector.manual.push(WhiteScanManual {
                                category: Category::Reflection,
                                expression,
                                module: module.to_owned(),
                                file: Some(path.to_path_buf()),
                                line,
                                message: "Resolve the reflected property name manually.".into(),
                            });
                        }
                    }
                    ("Object", "defineProperties") => {
                        if let Some(Expression::ObjectExpression(object)) = argument(call, 1) {
                            for (name, key_span) in object_keys(object) {
                                collector.entry(
                                    path,
                                    module,
                                    key_span,
                                    &lines,
                                    Category::Reflection,
                                    Directive::KeepPropertyName,
                                    name,
                                    "Object.defineProperties descriptor key",
                                );
                            }
                        } else {
                            let expression = call.span.source_text(source).trim().to_owned();
                            let (line, _) = lines.position(call.span.start as usize);
                            collector.manual.push(WhiteScanManual {
                                category: Category::Reflection,
                                expression,
                                module: module.to_owned(),
                                file: Some(path.to_path_buf()),
                                line,
                                message: "Resolve the defined property names manually.".into(),
                            });
                        }
                    }
                    ("Object", "keys" | "values" | "entries" | "getOwnPropertyNames") => {
                        if let Some(arg) = argument(call, 0) {
                            queue_keys_or_class(
                                collector,
                                path,
                                module,
                                &lines,
                                arg,
                                source,
                                &var_types,
                                call.span,
                                Category::Reflection,
                                "Object enumeration exposes property names",
                            );
                        }
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }
}

fn module_info(module: &Module, mode: &str) -> WhiteScanModuleInfo {
    let rule_files = scan_support::module_rule_files(&module.root, mode);
    let mut combined = String::new();
    for file in &rule_files {
        let candidate = file.trim_start_matches("./");
        if let Ok(text) = fs::read_to_string(module.root.join(candidate)) {
            combined.push_str(&text);
            combined.push('\n');
        }
    }
    WhiteScanModuleInfo {
        name: module.name.clone(),
        path: module.root.clone(),
        kind: module.kind.clone(),
        property_obfuscation: combined.contains("-enable-property-obfuscation"),
        filename_obfuscation: combined.contains("-enable-filename-obfuscation"),
        export_obfuscation: combined.contains("-enable-export-obfuscation"),
        toplevel_obfuscation: combined.contains("-enable-toplevel-obfuscation"),
        rule_files,
    }
}

fn profile_strings(value: &Value, path: &[&str]) -> Vec<String> {
    let mut node = value;
    for part in path {
        node = &node[*part];
    }
    node.as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .filter(|value| !value.trim().is_empty())
        .map(str::to_owned)
        .collect()
}

fn push_profile_entries(
    collector: &mut Collector,
    module: &Module,
    profile: &Value,
    mode: &str,
    category: Category,
) {
    let file = module.root.join("build-profile.json5");
    let Ok(text) = fs::read_to_string(&file) else {
        return;
    };
    let lines = Lines::new(&text);
    let variant = profile["buildOptionSet"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|item| item["name"].as_str() == Some(mode));
    let mut values = BTreeSet::new();
    let keys: &[&str] = match category {
        Category::Worker => &["sourceOption", "workers"],
        _ => &["arkOptions", "runtimeOnly", "sources"],
    };
    for node in [Some(&profile["buildOption"]), variant]
        .into_iter()
        .flatten()
    {
        values.extend(profile_strings(node, keys));
    }
    let reason = match category {
        Category::Worker => "Worker script path in build-profile.json5",
        _ => "Dynamic loading path in build-profile.json5",
    };
    for value in values {
        let line = lines.find_line(&value);
        collector.entries.push(WhiteScanEntry {
            category,
            directive: Directive::KeepFileName,
            value,
            module: module.name.clone(),
            file: Some(file.clone()),
            line,
            reason: reason.into(),
            sample: lines.snippet(line),
        });
    }
}

fn push_router_entries(collector: &mut Collector, module: &Module, profile: &Value) {
    let Some(router_map) = profile["module"]["routerMap"].as_str() else {
        return;
    };
    let name = router_map
        .split_once(':')
        .map(|(_, name)| name)
        .unwrap_or(router_map)
        .trim();
    if name.is_empty() {
        return;
    }
    let route_path = module
        .root
        .join("src/main/resources/base/profile")
        .join(format!("{name}.json"));
    let Ok(text) = fs::read_to_string(&route_path) else {
        return;
    };
    let Ok(value) = json5::from_str::<Value>(&text) else {
        return;
    };
    let lines = Lines::new(&text);
    for item in value["routerMap"].as_array().into_iter().flatten() {
        let Some(source) = item["pageSourceFile"].as_str() else {
            continue;
        };
        let line = lines.find_line(source);
        collector.entries.push(WhiteScanEntry {
            category: Category::NavigationRoute,
            directive: Directive::KeepFileName,
            value: source.to_owned(),
            module: module.name.clone(),
            file: Some(route_path.clone()),
            line,
            reason: "Page path in route_map.json".into(),
            sample: lines.snippet(line),
        });
    }
}

fn napi_patterns() -> &'static (Regex, Regex, Regex) {
    static PATTERNS: OnceLock<(Regex, Regex, Regex)> = OnceLock::new();
    PATTERNS.get_or_init(|| {
        (
            Regex::new(r#"DECLARE_NAPI_(?:PROPERTY|FUNCTION)\s*\(\s*"([^"]+)""#)
                .expect("valid NAPI macro regex"),
            Regex::new(r#"napi_(?:get|set|has|delete)_named_property\s*\([^;]*?"([^"]+)""#)
                .expect("valid NAPI named property regex"),
            Regex::new(
                r#"napi_(?:get_property_names|set_property|get_property|has_property|delete_property|has_own_property|define_properties|get_all_property_names)"#,
            )
            .expect("valid NAPI dynamic API regex"),
        )
    })
}

fn scan_napi_file(collector: &mut Collector, module: &str, path: &Path, source: &str) {
    collector.scanned_files += 1;
    let (declare, named, dynamic) = napi_patterns();
    for (index, line) in source.lines().enumerate() {
        let line_number = index + 1;
        let snippet = line.trim().chars().take(200).collect::<String>();
        let mut matched = false;
        for regex in [declare, named] {
            for capture in regex.captures_iter(line) {
                let Some(value) = capture.get(1) else {
                    continue;
                };
                matched = true;
                collector.entries.push(WhiteScanEntry {
                    category: Category::NapiExport,
                    directive: Directive::KeepPropertyName,
                    value: value.as_str().to_owned(),
                    module: module.to_owned(),
                    file: Some(path.to_path_buf()),
                    line: line_number,
                    reason: "NAPI exported property or function name".into(),
                    sample: snippet.clone(),
                });
            }
        }
        if !matched && dynamic.is_match(line) {
            collector.manual.push(WhiteScanManual {
                category: Category::NapiExport,
                expression: snippet,
                module: module.to_owned(),
                file: Some(path.to_path_buf()),
                line: line_number,
                message: "NAPI dynamic property access requires manual trust list review.".into(),
            });
        }
    }
}

pub(crate) fn scan(
    manager: &LspManager,
    request: &WhiteScanRequest,
    cancel: &AtomicBool,
) -> CoreResult<WhiteScanReport> {
    if !request.root.is_dir() {
        return Err(CoreError::InvalidInput(format!(
            "Not a project directory: {}",
            request.root.display()
        )));
    }
    let started = Instant::now();
    let mode = if request.mode.trim().is_empty() {
        "release"
    } else {
        request.mode.trim()
    };
    let modules = scan_support::discover_modules(&request.root);
    let mut selected: Vec<&Module> = modules
        .iter()
        .filter(|module| request.modules.is_empty() || request.modules.contains(&module.name))
        .collect();
    let mut warnings = Vec::new();
    if selected.is_empty() {
        warnings.push("No matching HarmonyOS modules were found for WhiteScan.".into());
    }
    for requested in &request.modules {
        if !modules.iter().any(|module| &module.name == requested) {
            warnings.push(format!("Unknown module for WhiteScan: {requested}"));
        }
    }
    selected.sort_by(|a, b| a.name.cmp(&b.name));
    let mut collector = Collector::default();
    let mut infos = Vec::new();

    for module in &selected {
        if cancel.load(Ordering::Acquire) {
            return Err(CoreError::ProcessFailed("WhiteScan cancelled".into()));
        }
        let info = module_info(module, mode);
        let main_export = if matches!(
            module.kind.as_deref(),
            Some("har" | "shared" | "hsp" | "HAR" | "HSP")
        ) {
            let package = scan_support::read_json5(&module.root.join("oh-package.json5"));
            package
                .as_ref()
                .and_then(|value| value["main"].as_str())
                .map(|main| main.trim_start_matches("./").to_owned())
                .or_else(|| {
                    ["Index.ets", "index.ets", "Index.ts", "index.ts"]
                        .into_iter()
                        .find(|name| module.root.join(name).is_file())
                        .map(str::to_owned)
                })
        } else {
            None
        };
        let main_path = main_export.as_ref().map(|main| module.root.join(main));
        let mut main_seen = false;

        let profile = scan_support::module_profile(&module.root);
        if let Some((_, _, value)) = &profile {
            push_router_entries(&mut collector, module, value);
        }
        if let Some(profile) = scan_support::module_build_profile(&module.root) {
            push_profile_entries(&mut collector, module, &profile, mode, Category::Worker);
            push_profile_entries(
                &mut collector,
                module,
                &profile,
                mode,
                Category::DynamicImport,
            );
        }

        for entry in WalkDir::new(&module.root)
            .sort_by_file_name()
            .into_iter()
            .filter_entry(|entry| {
                entry.depth() == 0
                    || !entry.file_type().is_dir()
                    || entry
                        .file_name()
                        .to_str()
                        .is_none_or(|name| !scan_support::default_ignored_dir(name))
            })
            .flatten()
        {
            if cancel.load(Ordering::Acquire) {
                return Err(CoreError::ProcessFailed("WhiteScan cancelled".into()));
            }
            if !entry.file_type().is_file() {
                continue;
            }
            let path = entry.path();
            let Some(kind) = LanguageId::builtin(path) else {
                continue;
            };
            if kind == LanguageId::Cpp {
                if let Some(source) = scan_support::read_source(manager, path) {
                    scan_napi_file(&mut collector, &module.name, path, &source);
                }
                continue;
            }
            if !matches!(kind, LanguageId::ArkTs | LanguageId::TypeScript) {
                continue;
            }
            let Some(source) = scan_support::read_source(manager, path) else {
                continue;
            };
            let is_main = main_path.as_deref() == Some(path);
            if is_main {
                main_seen = true;
            }
            scan_arkts_file(
                &mut collector,
                &module.name,
                path,
                &source,
                if is_main {
                    main_export.as_deref()
                } else {
                    None
                },
            );
        }
        if main_path.is_some() && !main_seen {
            warnings.push(format!(
                "{}: HAR/HSP entry file was not scanned.",
                module.name
            ));
        }
        infos.push(info);
    }

    for request_item in std::mem::take(&mut collector.class_requests) {
        let candidates = collector.classes.get(&request_item.class_name);
        let class = candidates.and_then(|candidates| {
            candidates
                .iter()
                .find(|info| info.module == request_item.module)
                .or_else(|| (candidates.len() == 1).then(|| &candidates[0]))
        });
        let Some(class) = class else {
            let reason = format!(
                "Class {} was not found; add its properties manually.",
                request_item.class_name
            );
            collector.manual.push(WhiteScanManual {
                category: request_item.category,
                expression: request_item.class_name.clone(),
                module: request_item.module.clone(),
                file: Some(request_item.usage_file.clone()),
                line: request_item.usage_line,
                message: reason,
            });
            continue;
        };
        let usage = request_item
            .usage_file
            .strip_prefix(&request.root)
            .map(scan_support::relative_text)
            .unwrap_or_else(|_| request_item.usage_file.display().to_string());
        let reason = format!(
            "{} · {}:{}",
            request_item.reason, usage, request_item.usage_line
        );
        let mut properties = class.fields.clone();
        if request_item.include_methods {
            properties.extend(class.methods.clone());
        }
        for prop in properties {
            collector.entries.push(WhiteScanEntry {
                category: request_item.category,
                directive: request_item.directive,
                value: prop.name,
                module: request_item.module.clone(),
                file: Some(class.file.clone()),
                line: prop.line,
                reason: reason.clone(),
                sample: prop.snippet,
            });
        }
    }

    collector.entries.sort_by(|a, b| {
        (
            a.category,
            a.directive,
            a.module.as_str(),
            a.value.as_str(),
            &a.file,
            a.line,
        )
            .cmp(&(
                b.category,
                b.directive,
                b.module.as_str(),
                b.value.as_str(),
                &b.file,
                b.line,
            ))
    });
    let mut seen = BTreeSet::new();
    collector.entries.retain(|entry| {
        seen.insert((
            entry.category,
            entry.directive,
            entry.module.clone(),
            entry.value.clone(),
        ))
    });
    collector.manual.sort_by(|a, b| {
        (
            a.category,
            a.module.as_str(),
            &a.file,
            a.line,
            a.expression.as_str(),
        )
            .cmp(&(
                b.category,
                b.module.as_str(),
                &b.file,
                b.line,
                b.expression.as_str(),
            ))
    });
    collector.manual.dedup_by(|a, b| {
        (a.category, &a.module, a.line, &a.expression)
            == (b.category, &b.module, b.line, &b.expression)
    });

    Ok(WhiteScanReport {
        root: request.root.clone(),
        engine: "built-in-static".into(),
        duration_ms: started.elapsed().as_millis() as u64,
        scanned_files: collector.scanned_files,
        entries: collector.entries,
        manual: collector.manual,
        modules: infos,
        warnings,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use open_deveco_core::LspService;
    use std::sync::atomic::AtomicBool;

    fn values(report: &WhiteScanReport, category: Category) -> Vec<&str> {
        report
            .entries
            .iter()
            .filter(|entry| entry.category == category)
            .map(|entry| entry.value.as_str())
            .collect()
    }

    fn fixture() -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_path_buf();
        fs::write(
            root.join("build-profile.json5"),
            "{ modules: [{ name: 'entry', srcPath: './entry' }] }",
        )
        .unwrap();
        let module = root.join("entry");
        fs::create_dir_all(module.join("src/main/ets/model")).unwrap();
        fs::create_dir_all(module.join("src/main/ets/pages")).unwrap();
        fs::create_dir_all(module.join("src/main/ets/workers")).unwrap();
        fs::create_dir_all(module.join("src/main/resources/base/profile")).unwrap();
        fs::write(
            module.join("src/main/module.json5"),
            "{ module: { name: 'entry', type: 'entry', routerMap: '$profile:route_map' } }",
        )
        .unwrap();
        fs::write(
            module.join("build-profile.json5"),
            "{ buildOption: { sourceOption: { workers: ['./src/main/ets/workers/Job.ets'] }, arkOptions: { runtimeOnly: { sources: ['./src/main/ets/pages/Index.ets'] }, obfuscation: { ruleOptions: { enable: true, files: ['./obfuscation-rules.txt'] } } } } }",
        )
        .unwrap();
        fs::write(
            module.join("obfuscation-rules.txt"),
            "-enable-property-obfuscation\n-enable-filename-obfuscation\n",
        )
        .unwrap();
        fs::write(
            module.join("src/main/resources/base/profile/route_map.json"),
            r#"{ routerMap: [{ name: 'detail', pageSourceFile: 'src/main/ets/pages/Index.ets', buildFunction: 'buildDetail' }] }"#,
        )
        .unwrap();
        fs::write(
            module.join("src/main/ets/model/User.ets"),
            r#"
export class User {
  id: number = 0;
  nickName: string = '';
  isActive: boolean = false;
}
"#,
        )
        .unwrap();
        fs::write(
            module.join("src/main/ets/pages/Index.ets"),
            r#"
import { User } from '../model/User';

const field = 'dynamicField';

function read(source: string) {
  const user: User = JSON.parse(source) as User;
  const key = 'nickName';
  console.log(user[key], user[field]);
  return user;
}

const table: Record<string, number> = { hits: 1 };
table.extra = 2;
Reflect.get(read('{}'), 'isActive');
"#,
        )
        .unwrap();
        (dir, root)
    }

    #[test]
    fn finds_dynamic_json_model_router_and_worker_trust_entries() -> CoreResult<()> {
        let (_dir, root) = fixture();
        let lsp = LspManager::in_process();
        let report = lsp.scan_whitescan(
            &WhiteScanRequest {
                root: root.clone(),
                modules: Vec::new(),
                mode: "release".into(),
            },
            &AtomicBool::new(false),
        )?;
        let string_access = values(&report, Category::StringAccess);
        assert!(string_access.contains(&"nickName"), "{string_access:?}");
        assert!(string_access.contains(&"dynamicField"), "{string_access:?}");
        let json = values(&report, Category::JsonModel);
        for field in ["id", "nickName", "isActive"] {
            assert!(json.contains(&field), "missing {field}: {json:?}");
        }
        let routes = values(&report, Category::NavigationRoute);
        assert!(routes.contains(&"src/main/ets/pages/Index.ets"));
        let workers = values(&report, Category::Worker);
        assert!(workers.contains(&"./src/main/ets/workers/Job.ets"));
        let imports = values(&report, Category::DynamicImport);
        assert!(imports.contains(&"./src/main/ets/pages/Index.ets"));
        assert!(values(&report, Category::RecordProperty).contains(&"hits"));
        assert!(values(&report, Category::RecordProperty).contains(&"extra"));
        assert!(values(&report, Category::Reflection).contains(&"isActive"));
        let info = &report.modules[0];
        assert!(info.property_obfuscation && info.filename_obfuscation);
        assert!(!info.export_obfuscation);
        assert!(report.manual.is_empty());
        Ok(())
    }

    #[test]
    fn scans_har_exports_and_namespaces() -> CoreResult<()> {
        let (_dir, root) = fixture();
        let module = root.join("library");
        fs::create_dir_all(module.join("src/main/ets")).unwrap();
        fs::write(
            module.join("src/main/module.json5"),
            "{ module: { name: 'library', type: 'har' } }",
        )
        .unwrap();
        fs::write(
            module.join("oh-package.json5"),
            "{ name: 'library', main: 'Index.ets' }",
        )
        .unwrap();
        fs::write(
            module.join("Index.ets"),
            r#"
export class ApiModel {
  public label: string = '';
  public run() {}
}
export function helper() {}
export namespace Utils {
  export const value = 1;
}
"#,
        )
        .unwrap();
        fs::write(
            root.join("build-profile.json5"),
            "{ modules: [{ name: 'library', srcPath: './library' }] }",
        )
        .unwrap();
        let report = LspManager::in_process().scan_whitescan(
            &WhiteScanRequest {
                root,
                modules: vec!["library".into()],
                mode: "release".into(),
            },
            &AtomicBool::new(false),
        )?;
        let har: Vec<_> = report
            .entries
            .iter()
            .filter(|entry| entry.category == Category::HarExport)
            .collect();
        assert!(
            har.iter()
                .any(|e| e.value == "Index.ets" && e.directive == Directive::KeepFileName)
        );
        assert!(
            har.iter()
                .any(|e| e.value == "./Index.ets" && e.directive == Directive::KeepFile)
        );
        assert!(
            har.iter()
                .any(|e| e.value == "ApiModel" && e.directive == Directive::KeepGlobalName)
        );
        assert!(har.iter().any(|e| e.value == "helper"));
        assert!(
            har.iter()
                .any(|e| e.value == "label" && e.directive == Directive::KeepPropertyName)
        );
        assert!(har.iter().any(|e| e.value == "run"));
        assert!(
            report
                .entries
                .iter()
                .any(|e| e.category == Category::NamespaceExport && e.value == "Utils")
        );
        Ok(())
    }

    #[test]
    fn scans_napi_literals_and_reports_dynamic_napi_usage() -> CoreResult<()> {
        let (_dir, root) = fixture();
        let cpp = root.join("entry/src/main/cpp");
        fs::create_dir_all(&cpp).unwrap();
        fs::write(
            cpp.join("native.cpp"),
            "DECLARE_NAPI_PROPERTY(\"nativeValue\", GetValue);\nnapi_set_named_property(env, obj, \"nativeName\", value);\nnapi_get_property_names(env, obj, &names);\n",
        )
        .unwrap();
        let report = LspManager::in_process().scan_whitescan(
            &WhiteScanRequest {
                root,
                modules: Vec::new(),
                mode: "release".into(),
            },
            &AtomicBool::new(false),
        )?;
        let values: Vec<_> = report
            .entries
            .iter()
            .filter(|entry| entry.category == Category::NapiExport)
            .map(|entry| entry.value.as_str())
            .collect();
        assert!(values.contains(&"nativeValue"), "{values:?}");
        assert!(values.contains(&"nativeName"), "{values:?}");
        assert!(
            report
                .manual
                .iter()
                .any(|item| item.category == Category::NapiExport)
        );
        Ok(())
    }

    #[test]
    fn cancellation_and_missing_project_are_explicit() {
        let (_dir, root) = fixture();
        let cancel = AtomicBool::new(true);
        let error = LspManager::in_process()
            .scan_whitescan(
                &WhiteScanRequest {
                    root: root.clone(),
                    modules: Vec::new(),
                    mode: "release".into(),
                },
                &cancel,
            )
            .unwrap_err();
        assert!(error.to_string().contains("cancelled"));
        let missing = LspManager::in_process().scan_whitescan(
            &WhiteScanRequest {
                root: root.join("missing"),
                modules: Vec::new(),
                mode: "release".into(),
            },
            &AtomicBool::new(false),
        );
        assert!(missing.is_err());
    }
}
