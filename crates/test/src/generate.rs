//! Generate a test for the selected exported declaration and register it in List.test.ets.
use super::{failure, invalid};
use open_deveco_core::{CoreResult, ProjectInfo, TestKind, path::canonicalize_clean};
use oxc_allocator::Allocator;
use oxc_ast::ast::{
    Class, ClassElement, Declaration, ExportDefaultDeclarationKind as DefaultDecl, Function,
    MethodDefinitionKind, Statement, TSAccessibility,
};
use oxc_parser::Parser;
use oxc_span::{GetSpan, SourceType};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
};
use tempfile::NamedTempFile;

struct Target {
    name: String,
    default: bool,
    methods: Vec<(String, String, Option<String>)>,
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
// Only reproduce self-contained type annotations in generated executable code.
// A referenced project-specific type needs a user-selected import.
fn mock_signature(f: &Function<'_>, src: &str) -> Option<String> {
    if f.params.rest.is_some() || f.type_parameters.is_some() || f.this_param.is_some() {
        return None;
    }
    let mut params = Vec::new();
    for item in &f.params.items {
        let name = item.pattern.span().source_text(src);
        if !valid_name(name) || item.initializer.is_some() {
            return None;
        }
        let ty = item
            .type_annotation
            .as_ref()?
            .type_annotation
            .span()
            .source_text(src);
        if !matches!(ty, "number" | "string" | "boolean") {
            return None;
        }
        let suffix = if item.optional { "?" } else { "" };
        params.push(format!("{name}{suffix}: {ty}"));
    }
    let ty = f
        .return_type
        .as_ref()?
        .type_annotation
        .span()
        .source_text(src);
    if !matches!(ty, "number" | "string" | "boolean" | "void") {
        return None;
    }
    Some(format!("({}): {ty}", params.join(", ")))
}
fn function(f: &Function<'_>, src: &str, default: bool) -> Option<Target> {
    let name = f.id.as_ref()?.name.to_string();
    f.body.as_ref()?;
    Some(Target {
        name: name.clone(),
        default,
        methods: vec![(name, signature(f, src), mock_signature(f, src))],
    })
}

fn class(c: &Class<'_>, src: &str, default: bool) -> Option<Target> {
    let name = c.id.as_ref()?.name.to_string();
    let mut methods = Vec::new();
    for member in &c.body.body {
        if let ClassElement::MethodDefinition(m) = member
            && m.kind == MethodDefinitionKind::Method
            && m.value.body.is_some()
            && !m.computed
            && matches!(m.accessibility, None | Some(TSAccessibility::Public))
        {
            let key = m.key.span().source_text(src);
            if valid_name(key) && !methods.iter().any(|(n, _, _)| n == key) {
                methods.push((
                    key.to_string(),
                    signature(&m.value, src),
                    mock_signature(&m.value, src),
                ));
            }
        }
    }
    if methods.is_empty() {
        methods.push((name.clone(), "()".to_owned(), None));
    }
    Some(Target {
        name,
        default,
        methods,
    })
}

fn valid_name(s: &str) -> bool {
    !s.is_empty() && s.chars().all(|c| c.is_alphanumeric() || c == '_')
}

fn target(src: &str, line: u32) -> CoreResult<Target> {
    let allocator = Allocator::default();
    let parsed = Parser::new(&allocator, src, SourceType::ets()).parse();
    if !parsed.diagnostics.is_empty() {
        return Err(invalid("Correct the ArkTS syntax before generating tests"));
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
                _ => None,
            },
            Statement::ExportDefaultDeclaration(e) => match &e.declaration {
                DefaultDecl::FunctionDeclaration(f) => function(f, src, true),
                DefaultDecl::ClassDeclaration(c) => class(c, src, true),
                _ => None,
            },
            _ => None,
        };
        if let Some(t) = target
            && valid_name(&t.name)
        {
            return Ok(t);
        }
    }
    Err(invalid("Select a named exported ArkTS function or class"))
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
            for (method, sig, typed) in &self.methods {
                out.push_str(&format!("  {method}Calls: number = 0;\n"));
                if let Some(signature) = typed {
                    out.push_str(&format!("  {method}{signature} {{\n    this.{method}Calls += 1;\n    throw new Error('Mock{name}.{method}');\n  }}\n"));
                } else {
                    out.push_str(&format!("  // TODO implement {method}{sig}\n"));
                }
            }
            out.push_str("}\n\n");
        }
        out.push_str(&format!(
            "export default function {suite}() {{\n  describe('{suite}', () => {{\n"
        ));
        for (method, sig, _) in &self.methods {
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
            out.insert_str(body.span.start as usize + 1, &format!("\n  {suite}();"));
            out.insert_str(0, &format!("import {suite} from './{suite}.test';\n"));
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

pub(super) fn create(
    project: &ProjectInfo,
    file: &Path,
    line: u32,
    kind: TestKind,
    mock: bool,
) -> CoreResult<PathBuf> {
    let root = canonicalize_clean(&project.root).map_err(failure)?;
    let path = canonicalize_clean(&root.join(file)).map_err(failure)?;
    let module = project
        .modules
        .iter()
        .filter_map(|m| canonicalize_clean(&m.root).ok())
        .find(|p| p.starts_with(&root) && path.starts_with(p.join("src/main")))
        .ok_or_else(|| invalid("Select a file under src/main"))?;
    let source = path
        .strip_prefix(module.join("src/main"))
        .unwrap()
        .to_string_lossy()
        .replace('\\', "/");
    let source = source
        .strip_suffix(".ets")
        .filter(|s| !s.chars().any(|c| c.is_control() || c == '\'' || c == '\\'))
        .ok_or_else(|| invalid("Invalid ArkTS source path"))?;
    let target = target(&super::reports::load(&path)?, line)?;
    let suite = format!("{}{}Test", target.name, if mock { "Mock" } else { "" });
    let (parts, prefix): (&[&str], &str) = match kind {
        TestKind::LocalTest => (&["src", "test"], "../main"),
        TestKind::OhosInstrumentTest if module.join("src/ohosTest/List.test.ets").is_file() => {
            (&["src", "ohosTest"], "../main")
        }
        TestKind::OhosInstrumentTest => (&["src", "ohosTest", "ets", "test"], "../../../main"),
    };
    let source = format!("{prefix}/{source}");
    let dir = directory(&module, parts)?;
    let file = dir.join(format!("{suite}.test.ets"));
    let list = dir.join("List.test.ets");
    let existing = list.try_exists().map_err(failure)?;
    let before = if existing {
        if !list.symlink_metadata().map_err(failure)?.is_file() {
            return Err(invalid("Invalid List.test.ets"));
        }
        super::reports::load(&list)?
    } else {
        "export default function tests() {\n}\n".into()
    };
    let updated = register(&before, &suite)?;
    let mut index = NamedTempFile::new_in(&dir).map_err(failure)?;
    if existing {
        index
            .as_file()
            .set_permissions(list.metadata().map_err(failure)?.permissions())
            .map_err(failure)?;
    }
    index.write_all(updated.as_bytes()).map_err(failure)?;
    let mut test = NamedTempFile::new_in(&dir).map_err(failure)?;
    test.write_all(target.render(&source, &suite, mock).as_bytes())
        .map_err(failure)?;
    test.persist_noclobber(&file).map_err(failure)?;
    let result = if existing {
        super::reports::load(&list).and_then(|s| {
            if s != before {
                return Err(invalid("List.test.ets changed while generating tests"));
            }
            index.persist(&list).map_err(failure)
        })
    } else {
        index.persist_noclobber(&list).map_err(failure)
    };
    if let Err(e) = result {
        fs::remove_file(&file).map_err(failure)?;
        return Err(e);
    }
    Ok(file)
}
