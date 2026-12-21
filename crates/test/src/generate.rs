//! Generate and register a Hypium suite as a single operation.
mod files;
mod mock;
#[cfg(test)]
mod tests;
mod ui;
use super::{failure, invalid};
use files::{Change, read};
use open_deveco_core::path::to_posix_rel_path;
use open_deveco_core::{CoreResult, ProjectInfo, TestKind, path::canonicalize_clean};
use oxc_allocator::Allocator;
use oxc_ast::ast::{
    Class, ClassElement, Declaration, ExportDefaultDeclarationKind as DefaultDecl, Expression,
    Function, MethodDefinitionKind, Statement, StructElement, StructStatement, TSAccessibility,
};
use oxc_parser::Parser;
use oxc_span::{GetSpan, SourceType};
use std::{
    fs,
    path::{Path, PathBuf},
};

#[derive(PartialEq, Eq)]
enum Kind {
    Function,
    Class,
    Component,
}

struct Method {
    name: String,
    signature: String,
    stub: mock::Stub,
    is_static: bool,
}

struct Target {
    kind: Kind,
    selector: Option<String>,
    has_default: bool,
    passthrough: bool,
    name: String,
    default: bool,
    methods: Vec<Method>,
}

fn signature(f: &Function<'_>, src: &str) -> String {
    let result = f
        .return_type
        .as_ref()
        .map_or("", |t| t.span.source_text(src));
    format!("{}{result}", f.params.span.source_text(src))
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}
fn method(name: String, f: &Function<'_>, src: &str, is_static: bool) -> Method {
    Method {
        name,
        signature: signature(f, src),
        stub: mock::Stub::new(f, src),
        is_static,
    }
}

fn function(f: &Function<'_>, src: &str, default: bool) -> Option<Target> {
    let name = f.id.as_ref()?.name.to_string();
    f.body.as_ref()?;
    Some(Target {
        name: name.clone(),
        default,
        methods: vec![method(name, f, src, false)],
        kind: Kind::Function,
        has_default: false,
        passthrough: false,
        selector: None,
    })
}

fn collect<'a, 'ast: 'a>(
    name: String,
    src: &str,
    default: bool,
    kind: Kind,
    members: impl Iterator<Item = &'a oxc_ast::ast::MethodDefinition<'ast>>,
) -> Target {
    let mut methods: Vec<Method> = Vec::new();
    let mut selector = None;
    for m in members {
        if m.kind != MethodDefinitionKind::Method
            || m.value.body.is_none()
            || m.computed
            || !matches!(m.accessibility, None | Some(TSAccessibility::Public))
        {
            continue;
        }
        let key = m.key.span().source_text(src);
        if kind == Kind::Component && key == "build" {
            selector = ui::selector(&m.value);
        }
        if valid_name(key) && !methods.iter().any(|p| p.name == key) {
            methods.push(method(key.to_owned(), &m.value, src, m.r#static));
        }
    }
    if methods.is_empty() {
        methods.push(Method {
            name: name.clone(),
            signature: "()".into(),
            stub: mock::Stub::empty(),
            is_static: false,
        });
    }
    Target {
        name,
        default,
        methods,
        kind,
        selector,
        has_default: false,
        passthrough: false,
    }
}

fn class(c: &Class<'_>, src: &str, default: bool) -> Option<Target> {
    Some(collect(
        c.id.as_ref()?.name.to_string(),
        src,
        default,
        Kind::Class,
        c.body.body.iter().filter_map(|m| match m {
            ClassElement::MethodDefinition(m) => Some(m.as_ref()),
            _ => None,
        }),
    ))
}

fn component(c: &StructStatement<'_>, src: &str, default: bool) -> Option<Target> {
    if !c.decorators.iter().any(|d| ["Component","ComponentV2"].into_iter().any(|name|
        d.expression.is_specific_id(name) || matches!(&d.expression,Expression::CallExpression(call) if call.callee.is_specific_id(name)))) {
        return None;
    }
    Some(collect(
        c.id.name.to_string(),
        src,
        default,
        Kind::Component,
        c.body.body.iter().filter_map(|m| match m {
            StructElement::MethodDefinition(m) => Some(m.as_ref()),
            _ => None,
        }),
    ))
}

fn valid_name(s: &str) -> bool {
    s.starts_with(|c: char| c.is_alphabetic() || c == '_')
        && s.chars().all(|c| c.is_alphanumeric() || c == '_')
}

fn target(src: &str, line: u32, ty: SourceType) -> CoreResult<Target> {
    let allocator = Allocator::default();
    let parsed = Parser::new(&allocator, src, ty).parse();
    if !parsed.diagnostics.is_empty() {
        return Err(invalid(
            "Correct the ArkTS or TypeScript syntax before generating tests",
        ));
    }
    let mut lines = src.split_inclusive('\n');
    let offset = lines
        .by_ref()
        .take(line.saturating_sub(1) as usize)
        .map(str::len)
        .sum::<usize>();
    let end = offset + lines.next().unwrap_or_default().len();
    for stmt in &parsed.program.body {
        let span = stmt.span();
        if line == 0 || span.start as usize >= end || span.end as usize <= offset {
            continue;
        }
        let target = match stmt {
            Statement::ExportDeclaration(e) => match &e.declaration {
                Declaration::FunctionDeclaration(f) => function(f, src, e.ets_default),
                Declaration::ClassDeclaration(c) => class(c, src, e.ets_default),
                Declaration::StructStatement(c) => component(c, src, e.ets_default),
                _ => None,
            },
            Statement::ExportDefaultDeclaration(e) => match &e.declaration {
                DefaultDecl::FunctionDeclaration(f) => function(f, src, true),
                DefaultDecl::ClassDeclaration(c) => class(c, src, true),
                DefaultDecl::StructStatement(c) => component(c, src, true),
                _ => None,
            },
            Statement::StructStatement(c) => component(c, src, false),
            _ => None,
        };
        if let Some(mut t) = target
            && valid_name(&t.name)
        {
            t.has_default = parsed.program.body.iter().any(|stmt| {
                matches!(stmt, Statement::ExportDefaultDeclaration(_))
                    || matches!(stmt, Statement::ExportDeclaration(e) if e.ets_default)
            });
            t.passthrough = parsed.program.body.iter().any(|s| {
                (t.kind == Kind::Component || s.span() != span)
                    && matches!(
                        s,
                        Statement::ExportDeclaration(_)
                            | Statement::ExportNamedDeclaration(_)
                            | Statement::ExportFromDeclaration(_)
                            | Statement::ExportAllDeclaration(_)
                    )
            });
            return Ok(t);
        }
    }
    Err(invalid(
        "Select an exported function, class, or ArkUI component",
    ))
}

impl Target {
    fn render(&self, source: &str, suite: &str, mock: bool) -> String {
        let name = &self.name;
        let import = if self.default {
            name.clone()
        } else {
            format!("{{ {name} }}")
        };
        let mut out = format!(
            "import {{ describe, it, expect }} from '@ohos/hypium';\nimport {import} from '{source}';\n\n"
        );
        if mock {
            out.push_str(&format!("export class Mock{name} {{\n"));
            for m in &self.methods {
                let method = &m.name;
                let signature = m.stub.signature();
                out.push_str(&format!("  {method}Calls: number = 0;\n"));
                out.push_str(&format!("  {method}{signature} {{\n    this.{method}Calls += 1;\n    throw new Error('Mock{name}.{method}');\n  }}\n"));
            }
            out.push_str("}\n\n");
        }
        out.push_str(&format!(
            "export default function {suite}() {{\n  describe('{suite}', () => {{\n"
        ));
        for m in &self.methods {
            let (method, sig) = (&m.name, &m.signature);
            out.push_str(&format!("    it('{method}', 0, () => {{\n      // TODO exercise {method}{sig} and assert its result.\n"));
            if mock {
                out.push_str(&format!("      const mock = new Mock{name}();\n      expect(mock.{method}Calls).assertEqual(0);\n"));
            }
            out.push_str(&format!(
                "      expect({name}).not().assertUndefined();\n    }});\n"
            ));
        }
        out.push_str("  });\n}\n");
        out
    }
}

fn register(src: &str, suite: &str) -> CoreResult<String> {
    let allocator = Allocator::default();
    let parsed = Parser::new(&allocator, src, SourceType::ets()).parse();
    if !parsed.diagnostics.is_empty()
        || src
            .split(|ch: char| !(ch.is_alphanumeric() || ch == '_'))
            .any(|n| n == suite)
    {
        return Err(invalid("Invalid or conflicting List.test.ets"));
    }
    for stmt in &parsed.program.body {
        if let Statement::ExportDefaultDeclaration(e) = stmt
            && let DefaultDecl::FunctionDeclaration(f) = &e.declaration
            && let Some(body) = &f.body
        {
            let mut out = src.to_owned();
            let eol = if src.contains("\r\n") { "\r\n" } else { "\n" };
            out.insert_str(body.span.start as usize + 1, &format!("{eol}  {suite}();"));
            let start = usize::from(src.starts_with('\u{feff}')) * '\u{feff}'.len_utf8();
            out.insert_str(
                start,
                &format!("import {suite} from './{suite}.test';{eol}"),
            );
            return Ok(out);
        }
    }
    Err(invalid("List.test.ets needs a default exported function"))
}

pub(super) fn directory(root: &Path, components: &[&str]) -> CoreResult<PathBuf> {
    let mut path = root.to_owned();
    for folder in components {
        path.push(folder);
        if !path.try_exists().map_err(failure)? {
            fs::create_dir(&path).map_err(failure)?;
        }
        if !path.symlink_metadata().map_err(failure)?.is_dir() {
            return Err(invalid("Test output must stay inside the project"));
        }
    }
    Ok(path)
}

pub(super) fn create_ui(project: &ProjectInfo, file: &Path, line: u32) -> CoreResult<PathBuf> {
    generate(
        project,
        file,
        line,
        TestKind::OhosInstrumentTest,
        false,
        true,
    )
}

pub(super) fn create(
    project: &ProjectInfo,
    file: &Path,
    line: u32,
    kind: TestKind,
    mock: bool,
) -> CoreResult<PathBuf> {
    generate(project, file, line, kind, mock, false)
}

fn generate(
    project: &ProjectInfo,
    file: &Path,
    line: u32,
    kind: TestKind,
    mock: bool,
    ui: bool,
) -> CoreResult<PathBuf> {
    let root = canonicalize_clean(&project.root).map_err(failure)?;
    let path = canonicalize_clean(&root.join(file)).map_err(failure)?;
    let (module, info) = project
        .modules
        .iter()
        .filter_map(|m| canonicalize_clean(&m.root).ok().map(|p| (p, m)))
        .filter(|(p, _)| p.starts_with(&root) && path.starts_with(p.join("src/main")))
        .max_by_key(|(p, _)| p.components().count())
        .ok_or_else(|| invalid("Select a file under src/main"))?;
    let relative = to_posix_rel_path(&module.join("src/main"), &path)
        .filter(|s| {
            !s.chars()
                .any(|c| c.is_control() || matches!(c, '\'' | '\\' | '\u{2028}' | '\u{2029}'))
        })
        .ok_or_else(|| invalid("Invalid test source path"))?;
    let (source, ty) = relative
        .strip_suffix(".ets")
        .map(|s| (s, SourceType::ets()))
        .or_else(|| relative.strip_suffix(".ts").map(|s| (s, SourceType::ts())))
        .filter(|(s, _)| !s.ends_with(".d"))
        .ok_or_else(|| invalid("Select an ArkTS or TypeScript implementation"))?;
    let text = read(&root, &path)?.ok_or_else(|| invalid("Missing test source"))?;
    let target = target(&text, line, ty)?;
    let ui = ui || kind == TestKind::OhosInstrumentTest && target.kind == Kind::Component && !mock;
    if target.kind == Kind::Component && !ui && !(mock && kind == TestKind::LocalTest) {
        return Err(invalid(
            "Use Create UI Test or Create Mock Test for ArkUI components",
        ));
    }
    let suite = format!(
        "{}{}Test",
        target.name,
        if ui {
            "UI"
        } else if mock {
            "Mock"
        } else {
            ""
        }
    );
    let (parts, prefix): (&[&str], &str) = match kind {
        TestKind::LocalTest => (&["src", "test"], "../main"),
        TestKind::OhosInstrumentTest
            if read(&root, &module.join("src/ohosTest/List.test.ets"))?.is_some() =>
        {
            (&["src", "ohosTest"], "../main")
        }
        TestKind::OhosInstrumentTest => (&["src", "ohosTest", "ets", "test"], "../../../main"),
    };
    let source = format!("{prefix}/{source}");
    let dir = directory(&module, parts)?;
    let file = dir.join(format!("{suite}.test.ets"));
    let list = dir.join("List.test.ets");
    let before = read(&root, &list)?;
    let updated = register(
        before
            .as_deref()
            .unwrap_or("export default function tests() {\n}\n"),
        &suite,
    )?;
    let mut changes = vec![];
    let code = if ui {
        ui::render(&root, &module, info, &target, &suite)?
    } else if mock && kind == TestKind::LocalTest {
        let key = relative
            .strip_prefix("ets/")
            .ok_or_else(|| invalid("Local import mocks require a source under src/main/ets"))?;
        mock::render(&root, &module, &target, &suite, key, &mut changes)?
    } else {
        target.render(&source, &suite, mock)
    };
    changes.insert(0, Change::new(file.clone(), None, code));
    changes.push(Change::new(list, before, updated));
    if read(&root, &path)?.as_deref() != Some(text.as_str()) {
        return Err(invalid("Source changed during test generation"));
    }
    files::publish(&root, &changes)?;
    Ok(file)
}
