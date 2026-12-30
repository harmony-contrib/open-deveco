use std::path::Path;

use open_deveco_core::{
    Diagnostic, DiagnosticSeverity, LanguageId, TextEdit, TextPosition, TextRange,
};
use oxc_allocator::Allocator;
use oxc_ast::{AstKind, ast::*};
use oxc_parser::{ParseOptions, Parser};
use oxc_semantic::{IsGlobalReference, Semantic, SemanticBuilder};
use oxc_span::{GetSpan, Span};

use super::policy::{Policy, Rule};

mod arkui;
mod native;
mod security;
pub(crate) mod suppress;

pub(crate) struct Fix {
    pub code: String,
    pub title: &'static str,
    pub edit: TextEdit,
    pub automatic: bool,
}

#[derive(Default)]
pub(crate) struct Inspection {
    pub directives: suppress::Directives,
    pub diagnostics: Vec<Diagnostic>,
    pub fixes: Vec<Fix>,
}

pub fn lint_arkts_or_ts(path: &Path, language: LanguageId, content: &str) -> Vec<Diagnostic> {
    inspect(path, language, content, &Policy::default(), true).diagnostics
}

struct Checker<'s> {
    path: &'s Path,
    text: &'s str,
    policy: &'s Policy,
    lines: Vec<usize>,
    out: Inspection,
    ark: bool,
    rtl: bool,
}

pub(crate) fn inspect(
    path: &Path,
    language: LanguageId,
    content: &str,
    policy: &Policy,
    syntax: bool,
) -> Inspection {
    inspect_with_rtl(path, language, content, policy, syntax, false)
}

pub(crate) fn inspect_with_rtl(
    path: &Path,
    language: LanguageId,
    content: &str,
    policy: &Policy,
    syntax: bool,
    rtl: bool,
) -> Inspection {
    let mut check = Checker {
        path,
        text: content,
        policy,
        ark: language == LanguageId::ArkTs,
        rtl,
        lines: std::iter::once(0)
            .chain(content.match_indices('\n').map(|(i, _)| i + 1))
            .collect(),
        out: Inspection::default(),
    };
    if matches!(language, LanguageId::Cpp | LanguageId::Json5) {
        if policy.accepts(path) {
            if language == LanguageId::Cpp {
                check.native()
            } else {
                check.abilities()
            }
        }
        check.out.diagnostics.sort_by_key(|d| (d.line, d.column));
        return check.out;
    }
    let allocator = Allocator::default();
    let parsed = Parser::new(&allocator, content, super::source_type(path, language))
        .with_options(ParseOptions {
            parse_regular_expression: true,
            ..Default::default()
        })
        .parse();
    if syntax {
        for err in &parsed.diagnostics {
            let offset = err.labels.first().map_or(0, |l| l.offset());
            let (pos, col) = check.position(offset);
            check.out.diagnostics.push(Diagnostic {
                file: path.to_owned(),
                line: pos.line + 1,
                column: col + 1,
                severity: DiagnosticSeverity::Error,
                code: Some(if err.code.is_some() {
                    err.code.to_string()
                } else {
                    "oxc-parse".into()
                }),
                message: err.to_string(),
                range: None,
            });
        }
    }
    if !parsed.fatal_error && policy.accepts(path) {
        let semantic = SemanticBuilder::new()
            .with_build_nodes(true)
            .build(&parsed.program)
            .semantic;
        check.run(&semantic);
    }
    if !parsed.diagnostics.is_empty() {
        check.out.fixes.clear();
    }
    check.out.diagnostics.sort_by_key(|d| (d.line, d.column));
    check
        .out
        .fixes
        .sort_by_key(|f| (f.edit.range.start.line, f.edit.range.start.column));
    check.out
}

impl Checker<'_> {
    fn abilities(&mut self) {
        use crate::json5_validator::locate::{Segment, scan_objects};
        if self.policy.rule_for(self.path, Rule::Ability).is_none()
            || self.path.file_name().is_none_or(|f| f != "module.json5")
        {
            return;
        }
        let Ok(config) = json5::from_str::<serde_json::Value>(self.text) else {
            return;
        };
        for property in scan_objects(self.text) {
            let [
                Segment::Key(module),
                Segment::Key(group),
                Segment::Index(index),
                Segment::Key(key),
            ] = property.path.as_slice()
            else {
                continue;
            };
            if module != "module"
                || !matches!(group.as_str(), "abilities" | "extensionAbilities")
                || key != "exported"
            {
                continue;
            }
            let entry = &config["module"][group][*index];
            if entry["exported"] == true
                && !entry["permissions"].as_array().is_some_and(|a| {
                    a.iter()
                        .any(|v| v.as_str().is_some_and(|s| !s.trim().is_empty()))
                })
            {
                let range = property.key.unwrap_or(property.value);
                self.emit(Rule::Ability, Span::new(range.start as u32,range.end as u32),
                    "Review the exported ability. Declare permissions or verify callers if access should be restricted.",None);
            }
        }
    }

    fn position(&self, offset: u32) -> (TextPosition, u32) {
        let offset = self
            .text
            .floor_char_boundary((offset as usize).min(self.text.len()));
        let line = self.lines.partition_point(|&i| i <= offset) - 1;
        let prefix = &self.text[self.lines[line]..offset];
        (
            TextPosition {
                line: line as u32,
                column: prefix.encode_utf16().count() as u32,
            },
            prefix.chars().count() as u32,
        )
    }

    fn emit(
        &mut self,
        rule: Rule,
        span: Span,
        message: &'static str,
        fix: Option<(&'static str, &'static str, bool)>,
    ) {
        let Some(setting) = self.policy.rule_for(self.path, rule) else {
            return;
        };
        let (start, col) = self.position(span.start);
        if !self.out.directives.allows(start.line, &setting.code) {
            return;
        }
        let range = TextRange {
            start,
            end: self.position(span.end).0,
        };
        self.out.diagnostics.push(Diagnostic {
            file: self.path.into(),
            line: start.line + 1,
            column: col + 1,
            severity: setting.level,
            code: Some(setting.code.to_string()),
            message: message.into(),
            range: Some(range),
        });
        if let Some((title, replacement, automatic)) = fix {
            self.out.fixes.push(Fix {
                code: setting.code.to_string(),
                title,
                edit: TextEdit {
                    range,
                    new_text: replacement.into(),
                },
                automatic,
            });
        }
    }

    fn run(&mut self, sem: &Semantic<'_>) {
        for comment in sem.comments() {
            self.out
                .directives
                .record(self.text, &self.lines, comment.span);
            let text = comment.span.source_text(self.text);
            if let Some(start) = text.find("@ts-ignore") {
                let from = comment.span.start + start as u32;
                self.emit(
                    Rule::Ignore,
                    Span::new(from, from + 10),
                    "Avoid suppressing type checks with @ts-ignore.",
                    Some(("Remove '@ts-ignore'", "", false)),
                );
            }
        }
        let components = if self.ark {
            arkui::Components::collect(sem)
        } else {
            arkui::Components::default()
        };
        for node in sem.nodes().iter() {
            if self.ark {
                self.check_ui(sem, node.kind(), &components);
            }
            match node.kind() {
                AstKind::ImportDeclaration(it) => self.check_compliance_import(it),
                AstKind::VariableDeclaration(decl) => self.declaration(sem, decl),
                AstKind::TSAnyKeyword(it) if self.ark || self.policy.configured => self.emit(
                    Rule::Any,
                    it.span,
                    "Replace explicit 'any' with a concrete type.",
                    Some(("Replace 'any' with 'Object'", "Object", false)),
                ),
                AstKind::TSUnknownKeyword(it) if self.ark => self.emit(
                    Rule::Unknown,
                    it.span,
                    "Use a concrete ArkTS type instead of 'unknown'.",
                    None,
                ),
                AstKind::TSNonNullExpression(it) if !self.ark || !arkui::v2::two_way(sem, it) => {
                    self.emit(
                        Rule::NonNull,
                        Span::new(it.span.end - 1, it.span.end),
                        "Narrow the type instead of using a non-null assertion.",
                        None,
                    )
                }
                AstKind::TSIntersectionType(it) if self.ark => self.emit(
                    Rule::Intersection,
                    it.span,
                    "Declare an interface instead of an intersection type.",
                    None,
                ),
                AstKind::TSTypeLiteral(it) if self.ark => self.emit(
                    Rule::TypeLiteral,
                    it.span,
                    "Define a named class or interface for this object type.",
                    None,
                ),
                AstKind::TSMappedType(it) if self.ark => self.emit(
                    Rule::Mapped,
                    it.span,
                    "Declare explicit properties instead of a mapped type.",
                    None,
                ),
                AstKind::TSSymbolKeyword(it) if self.ark => self.emit(
                    Rule::Symbol,
                    it.span,
                    "Use a concrete ArkTS key type instead of symbol.",
                    None,
                ),
                AstKind::DebuggerStatement(it) => {
                    let keyword = Span::new(it.span.start, it.span.start + 8);
                    let replacement = if it.span.source_text(self.text).ends_with(';') {
                        ""
                    } else {
                        ";"
                    };
                    self.emit(
                        Rule::Debugger,
                        keyword,
                        "Remove the debugger statement.",
                        Some(("Remove debugger", replacement, true)),
                    );
                }
                AstKind::WithStatement(it) => self.emit(
                    Rule::With,
                    it.span,
                    "Avoid dynamic name resolution with 'with'.",
                    None,
                ),
                AstKind::ForInStatement(it) if self.ark => self.emit(
                    Rule::ForIn,
                    it.span,
                    "Iterate typed keys instead of using for-in.",
                    None,
                ),
                AstKind::UnaryExpression(it) if self.ark && it.operator.as_str() == "delete" => {
                    self.emit(
                        Rule::Delete,
                        it.span,
                        "Avoid deleting ArkTS object properties.",
                        None,
                    )
                }
                AstKind::BinaryExpression(it) if matches!(it.operator.as_str(), "==" | "!=") => {
                    self.equality(sem, it)
                }
                AstKind::StructStatement(it) => self.component(it),
                AstKind::NewExpression(it) => {
                    if it.arguments.is_empty()
                        && it.type_arguments.is_none()
                        && (it.callee.is_specific_id("Array")
                            || (!self.ark && it.callee.is_specific_id("Object")))
                        && it.callee.is_global_reference(sem.scoping())
                        && !it.span.source_text(self.text).contains('/')
                    {
                        if it.callee.is_specific_id("Array") {
                            self.emit(
                                Rule::EmptyArray,
                                it.span,
                                "Prefer an empty array literal.",
                                Some(("Use an array literal", "[]", !self.ark)),
                            );
                        } else {
                            self.emit(
                                Rule::EmptyObject,
                                it.span,
                                "Prefer an empty object literal.",
                                Some(("Use an object literal", "({})", true)),
                            );
                        }
                    }
                    if it.callee.is_specific_id("Function")
                        && it.callee.is_global_reference(sem.scoping())
                    {
                        self.emit(
                            Rule::NewFunction,
                            it.span,
                            "Avoid constructing executable code from strings.",
                            None,
                        );
                    }
                    if self.ark && in_build(sem, node.id()) {
                        self.emit(
                            Rule::NewInBuild,
                            it.span,
                            "Move object construction out of build() to avoid repeated allocations.",
                            None,
                        );
                    }
                }
                AstKind::CallExpression(it) => {
                    self.call(sem, it);
                    self.check_compliance_call(sem, it);
                }
                AstKind::ArkUIComponentExpression(it)
                    if it.callee.is_specific_id("ForEach") && in_build(sem, node.id()) =>
                {
                    self.iteration(it.callee.span(), it.arguments.len());
                }
                AstKind::ObjectProperty(it)
                    if !it.computed
                        && it.key.is_specific_static_name("rejectUnauthorized")
                        && security::guards::tls_option(sem, it)
                        && let Expression::BooleanLiteral(enabled) = &it.value
                        && !enabled.value =>
                {
                    self.emit(
                        Rule::InsecureTls,
                        enabled.span,
                        "Verify the server certificate before connecting.",
                        Some(("Enable TLS certificate verification", "true", true)),
                    );
                }
                AstKind::ObjectProperty(it) if sensitive(&it.key) => self.credential(&it.value),
                AstKind::PropertyDefinition(it)
                    if let Some(value) = &it.value
                        && sensitive(&it.key) =>
                {
                    self.credential(value)
                }
                _ => {}
            }
        }
    }

    fn equality(&mut self, sem: &Semantic<'_>, it: &BinaryExpression<'_>) {
        let op = it.operator.as_str();
        let between = Span::new(it.left.span().end, it.right.span().start);
        if let Some(index) = between
            .source_text(self.text)
            .match_indices(op)
            .map(|(i, _)| between.start + i as u32)
            .find(|&i| !sem.is_inside_comment(i))
        {
            let replacement = if op == "==" { "===" } else { "!==" };
            // A loose null check also tests undefined. Leave that choice to the user.
            let automatic = ![&it.left, &it.right]
                .iter()
                .any(|e| e.without_parentheses().is_null_or_undefined());
            self.emit(
                Rule::Equality,
                Span::new(index, index + 2),
                "Prefer strict equality to avoid implicit conversion.",
                Some(("Use strict equality", replacement, automatic)),
            );
        }
    }

    fn component(&mut self, it: &StructStatement<'_>) {
        let Some(entry) = it.decorators.iter().find(|d| {
            d.expression.is_specific_id("Entry")
                || matches!(&d.expression, Expression::CallExpression(call)
                    if call.callee.is_specific_id("Entry"))
        }) else {
            return;
        };
        let has_build = it.body.body.iter().any(|el| {
            matches!(el, StructElement::MethodDefinition(m)
                if m.key.is_specific_static_name("build") && m.value.body.is_some())
        });
        if !has_build {
            self.emit(
                Rule::Entry,
                entry.span,
                "An @Entry component must define its own build() method.",
                None,
            );
        }
    }

    fn call(&mut self, sem: &Semantic<'_>, it: &CallExpression<'_>) {
        let callee = &it.callee;
        if callee.is_specific_id("eval") && callee.is_global_reference(sem.scoping()) {
            self.emit(
                Rule::Eval,
                callee.span(),
                "Avoid executing strings as code.",
                None,
            );
        }
        if (callee.is_specific_id("setTimeout") || callee.is_specific_id("setInterval"))
            && matches!(it.arguments.first(), Some(Argument::StringLiteral(_)))
            && callee.is_global_reference(sem.scoping())
        {
            self.emit(
                Rule::ImpliedEval,
                callee.span(),
                "Pass a callback to the timer instead of a string.",
                None,
            );
        }
        if self.ark && callee.is_specific_id("ForEach") && in_build(sem, it.node_id.get()) {
            self.iteration(callee.span(), it.arguments.len());
        }
        if self.ark
            && let Expression::StaticMemberExpression(m) = callee
            && matches!(
                m.property.name.as_str(),
                "readSync" | "readTextSync" | "writeSync" | "openSync" | "getPreferencesSync"
            )
            && in_build(sem, it.node_id.get())
        {
            self.emit(
                Rule::SyncInBuild,
                callee.span(),
                "Avoid synchronous I/O while building the UI.",
                None,
            );
        }
        if callee.is_specific_member_access("Math", "random")
            && let Expression::StaticMemberExpression(member) = callee
            && member.object.is_global_reference(sem.scoping())
            && sem
                .nodes()
                .ancestor_kinds(it.node_id.get())
                .take_while(|kind| {
                    !matches!(
                        kind,
                        AstKind::Function(_) | AstKind::ArrowFunctionExpression(_)
                    )
                })
                .any(|kind| match kind {
                    AstKind::VariableDeclarator(d) => {
                        d.id.get_binding_identifier()
                            .is_some_and(|id| arkui::random_key(id.name.as_str()))
                    }
                    AstKind::ObjectProperty(p) => p
                        .key
                        .static_name()
                        .and_then(|k| k.into_cow_str())
                        .is_some_and(|k| arkui::random_key(&k)),
                    AstKind::AssignmentExpression(a) => arkui::random_key(
                        a.left
                            .span()
                            .source_text(self.text)
                            .rsplit('.')
                            .next()
                            .unwrap_or_default(),
                    ),
                    _ => false,
                })
        {
            self.emit(
                Rule::Random,
                callee.span(),
                "Use a secure random source for a token, nonce or credential.",
                None,
            );
        }
        if self.ark
            && self.rtl
            && let Expression::StaticMemberExpression(m) = callee
        {
            self.layout(m.property.name.as_str(), it.arguments.first());
        }
        self.crypto(callee, &it.arguments);
    }

    fn layout(&mut self, method: &str, arg: Option<&Argument<'_>>) {
        if !matches!(
            method,
            "margin" | "padding" | "align" | "alignRules" | "position" | "offset" | "textAlign"
        ) {
            return;
        }
        if let Some(Argument::StaticMemberExpression(m)) = arg
            && matches!(method, "align" | "textAlign")
        {
            if matches!(
                m.property.name.as_str(),
                "Left" | "Right" | "TopLeft" | "TopRight" | "BottomLeft" | "BottomRight"
            ) {
                self.emit(
                    Rule::LeftRight,
                    m.property.span,
                    "Use start/end for right-to-left layouts.",
                    match (method, m.property.name.as_str()) {
                        ("textAlign", "Left") if m.object.is_specific_id("TextAlign") => {
                            Some(("Use logical alignment", "Start", true))
                        }
                        ("textAlign", "Right") if m.object.is_specific_id("TextAlign") => {
                            Some(("Use logical alignment", "End", true))
                        }
                        _ => None,
                    },
                );
            }
            return;
        }
        let Some(Argument::ObjectExpression(obj)) = arg else {
            return;
        };
        let mut sides = [None, None];
        let mut dynamic = false;
        for prop in &obj.properties {
            let ObjectPropertyKind::ObjectProperty(prop) = prop else {
                dynamic = true;
                continue;
            };
            if prop.computed {
                dynamic = true;
                continue;
            }
            let Some(key) = prop.key.static_name() else {
                continue;
            };
            let index = match key.as_str() {
                Some("left") => 0,
                Some("right") => 1,
                _ => continue,
            };
            self.emit(
                Rule::LeftRight,
                prop.key.span(),
                "Use start/end for right-to-left layouts.",
                None,
            );
            sides[index] = Some(prop.value.span().source_text(self.text));
        }
        if matches!(method, "margin" | "padding")
            && !dynamic
            && sides[0].unwrap_or("0") != sides[1].unwrap_or("0")
        {
            self.emit(
                Rule::Symmetry,
                obj.span,
                "Check padding and margin symmetry for right-to-left layouts.",
                None,
            );
        }
    }

    fn iteration(&mut self, span: Span, count: usize) {
        self.emit(
            Rule::ForEach,
            span,
            "Consider LazyForEach for large collections in build().",
            None,
        );
        if count == 2 {
            self.emit(
                Rule::Key,
                span,
                "Supply a stable key generator to ForEach.",
                None,
            );
        }
    }

    fn credential(&mut self, value: &Expression<'_>) {
        if matches!(value, Expression::StringLiteral(s) if !s.value.is_empty())
            || matches!(value, Expression::TemplateLiteral(t) if t.expressions.is_empty() && t.span.size() > 2)
        {
            self.emit(
                Rule::Credential,
                value.span(),
                "Move hardcoded credentials to secure storage.",
                None,
            );
        }
    }

    fn crypto(&mut self, callee: &Expression<'_>, args: &[Argument<'_>]) {
        let Expression::StaticMemberExpression(member) = callee else {
            return;
        };
        if matches!(
            member.property.name.as_str(),
            "createMd" | "createHash" | "digest" | "createCipher" | "createMac"
        ) && let Some(Argument::StringLiteral(s)) = args.first()
            && let Some(algorithm) = s.value.as_str()
            && matches!(
                algorithm.to_ascii_uppercase().split('|').next(),
                Some("MD5" | "SHA1" | "SHA-1" | "DES" | "RC4")
            )
        {
            self.emit(
                Rule::Crypto,
                s.span,
                "Replace this deprecated cryptographic algorithm.",
                None,
            );
        }
    }

    fn declaration(&mut self, sem: &Semantic<'_>, decl: &VariableDeclaration<'_>) {
        if decl.declare {
            return;
        }
        let scoping = sem.scoping();
        let mut constant = true;
        let mut lexical = matches!(
            sem.nodes().parent_kind(decl.node_id.get()),
            AstKind::Program(_) | AstKind::FunctionBody(_)
        );
        for binding in &decl.declarations {
            let Some(id) = binding.id.get_binding_identifier() else {
                constant = false;
                lexical = false;
                continue;
            };
            if let Some(value) = &binding.init
                && secret_key(id.name.as_str())
            {
                self.credential(value);
            }
            let Some(symbol) = id.symbol_id.get() else {
                constant = false;
                lexical = false;
                continue;
            };
            constant &= binding.init.is_some() && !scoping.symbol_is_mutated(symbol);
            lexical &= scoping.symbol_redeclarations(symbol).is_empty()
                && scoping.get_resolved_references(symbol).all(|r| {
                    sem.nodes().get_node(r.node_id()).kind().span().start >= decl.span.end
                });
            if scoping.symbol_is_unused(symbol)
                && !id.name.starts_with('_')
                && !matches!(
                    sem.nodes().parent_kind(decl.node_id.get()),
                    AstKind::ExportNamedDeclaration(_)
                )
            {
                self.emit(
                    Rule::Unused,
                    id.span,
                    "This variable is never referenced.",
                    None,
                );
            }
        }
        let keyword = Span::new(decl.span.start, decl.span.start + 3);
        match decl.kind {
            VariableDeclarationKind::Var => {
                let new = if constant && self.policy.rule_for(self.path, Rule::Const).is_some() {
                    "const"
                } else {
                    "let"
                };
                self.emit(
                    Rule::Var,
                    keyword,
                    "Use 'let' or 'const' instead of 'var'.",
                    lexical.then_some(("Replace 'var' with a block-scoped declaration", new, true)),
                );
            }
            VariableDeclarationKind::Let if constant => self.emit(
                Rule::Const,
                keyword,
                "This binding is never reassigned.",
                Some(("Use 'const'", "const", true)),
            ),
            _ => {}
        }
    }
}

fn sensitive(key: &PropertyKey<'_>) -> bool {
    key.static_name()
        .is_some_and(|k| k.into_cow_str().is_some_and(|s| secret_key(&s)))
}

fn secret_key(key: &str) -> bool {
    matches!(
        key.to_ascii_lowercase().as_str(),
        "password"
            | "passwd"
            | "secret"
            | "apikey"
            | "api_key"
            | "accesstoken"
            | "access_token"
            | "clientsecret"
            | "client_secret"
            | "privatekey"
            | "private_key"
            | "token"
    )
}

fn in_build(sem: &Semantic<'_>, node: oxc_semantic::NodeId) -> bool {
    for parent in sem.nodes().ancestor_kinds(node) {
        match parent {
            AstKind::ArrowFunctionExpression(_) => return false,
            AstKind::MethodDefinition(m) => {
                return m.key.is_specific_static_name("build")
                    && matches!(
                        sem.nodes().parent_kind(m.node_id.get()),
                        AstKind::StructBody(_)
                    );
            }
            AstKind::Function(f)
                if !matches!(
                    sem.nodes().parent_kind(f.node_id.get()),
                    AstKind::MethodDefinition(_)
                ) =>
            {
                return false;
            }
            _ => {}
        }
    }
    false
}
