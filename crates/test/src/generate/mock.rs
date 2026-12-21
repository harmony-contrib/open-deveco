//! Hamock replaces a method on an object. Give tests an isolated control
//! object even for a free function or a component with no public constructor.
use super::{Change, CoreResult, Function, GetSpan, Kind, Path, Target, directory, invalid, read};
use serde_json::{Value, json};

pub(super) struct Stub {
    params: Vec<(String, String)>,
    result: String,
}

// Do not put a project's private type names or parameter initializers into a
// standalone source file. Keep scalar/collection/async shapes when possible.
fn portable(ty: &str) -> String {
    match ty.trim() {
        "number" | "string" | "boolean" | "number[]" | "string[]" | "boolean[]" => ty.trim().into(),
        name if name.ends_with("[]") => "Object[]".into(),
        _ => "Object".into(),
    }
}

fn example(ty: &str) -> String {
    match ty {
        "number" => "42".into(),
        "boolean" => "true".into(),
        "string" => "'sample'".into(),
        ty if ty.ends_with("[]") => format!("[{}]", example(&ty[..ty.len() - 2])),
        ty if ty.starts_with("Promise<") => {
            format!("Promise.resolve({})", example(&ty[8..ty.len() - 1]))
        }
        _ => "new Object()".into(),
    }
}

impl Stub {
    pub(super) fn empty() -> Self {
        Self {
            params: vec![],
            result: "Object".into(),
        }
    }

    pub(super) fn new(f: &Function<'_>, src: &str) -> Self {
        let params = f
            .params
            .items
            .iter()
            .enumerate()
            .map(|(index, p)| {
                let raw = p.pattern.span().source_text(src);
                let name = if super::valid_name(raw) {
                    raw.to_string()
                } else {
                    format!("arg{index}")
                };
                let ty = p
                    .type_annotation
                    .as_ref()
                    .map_or("", |t| t.type_annotation.span().source_text(src));
                (name, portable(ty))
            })
            .collect();
        let raw = f
            .return_type
            .as_ref()
            .map_or("", |t| t.type_annotation.span().source_text(src));
        let result = match raw
            .strip_prefix("Promise<")
            .and_then(|s| s.strip_suffix('>'))
        {
            Some(inner) => format!("Promise<{}>", portable(inner)),
            None if f.r#async => format!("Promise<{}>", portable(raw)),
            None => portable(raw),
        };
        Self { params, result }
    }

    pub(super) fn signature(&self) -> String {
        let params = self
            .params
            .iter()
            .map(|(name, ty)| format!("{name}: {ty}"))
            .collect::<Vec<_>>()
            .join(", ");
        format!("({params}): {}", self.result)
    }
}

fn mock_code(target: &Target, original: &str) -> String {
    let name = &target.name;
    let mut out = String::new();
    if target.passthrough {
        out.push_str(&format!("export * from '{original}';\n"));
    }
    if target.has_default && (!target.default || target.kind == Kind::Component) {
        out.push_str(&format!("export {{ default }} from '{original}';\n"));
    }
    out.push_str(&format!("export class Mock{name} {{\n"));
    for m in &target.methods {
        let method = &m.name;
        let sig = m.stub.signature();
        out.push_str(&format!(
            "  // {method}{}\n  {method}{sig} {{\n    throw new Error('Configure Mock{name}.{method} before calling it');\n  }}\n",
            m.signature
        ));
        if m.is_static {
            let args = m
                .stub
                .params
                .iter()
                .map(|(name, _)| name.as_str())
                .collect::<Vec<_>>()
                .join(", ");
            out.push_str(&format!(
                "  static {method}{sig} {{\n    return mock{name}.{method}({args});\n  }}\n"
            ));
        }
    }
    out.push_str("}\n");
    if target.kind == Kind::Function || target.methods.iter().any(|m| m.is_static) {
        out.push_str(&format!("export const mock{name} = new Mock{name}();\n"));
    }
    match target.kind {
        Kind::Function => {
            let m = &target.methods[0];
            let sig = m.stub.signature();
            let args = m
                .stub
                .params
                .iter()
                .map(|(name, _)| name.as_str())
                .collect::<Vec<_>>()
                .join(", ");
            let default = if target.default { "default " } else { "" };
            out.push_str(&format!(
                "export {default}function {name}{sig} {{\n  return mock{name}.{name}({args});\n}}\n"
            ));
        }
        Kind::Class if target.default => out.push_str(&format!("export default Mock{name};\n")),
        Kind::Class => out.push_str(&format!("export {{ Mock{name} as {name} }};\n")),
        // A component may only be constructed in a UI context. Keep its UI
        // export intact. The local suite exercises the isolated callback API.
        Kind::Component => {}
    }
    out
}

fn tests(target: &Target, suite: &str, original: &str) -> String {
    let name = &target.name;
    let source = format!("../mock/{name}.mock");
    let import = if target.kind == Kind::Function {
        if target.default {
            format!("invoke, {{ mock{name} }}")
        } else {
            format!("{{ {name} as invoke, mock{name} }}")
        }
    } else if target.methods.iter().any(|m| m.is_static) {
        format!("{{ Mock{name}, mock{name} }}")
    } else {
        format!("{{ Mock{name} }}")
    };
    let mut out = format!(
        "import {{ describe, it, expect }} from '@ohos/hypium';\nimport {{ MockKit, when }} from '@ohos/hamock';\nimport {import} from '{source}';\n"
    );
    if target.kind != Kind::Component {
        let imported = if target.default {
            "mapped".to_owned()
        } else {
            format!("{{ {name} as mapped }}")
        };
        out.push_str(&format!("import {imported} from '{original}';\n"));
    }
    out.push_str(&format!(
        "\nexport default function {suite}() {{\n  describe('{suite}', () => {{\n"
    ));
    if target.kind != Kind::Component {
        let controller = if target.kind == Kind::Function {
            "invoke".to_owned()
        } else {
            format!("Mock{name}")
        };
        // Verify the original import resolves to the mocked module. Never
        // instantiate or call user code if the build ignored mock-config.
        out.push_str(&format!("    it('local import mapping', 0, () => {{\n      expect(mapped).assertEqual({controller});\n    }});\n"));
    }
    for m in &target.methods {
        let method = &m.name;
        let (subject, call) = if target.kind == Kind::Function {
            (format!("mock{name}"), "invoke".into())
        } else if m.is_static {
            (format!("mock{name}"), format!("Mock{name}.{method}"))
        } else {
            (format!("new Mock{name}()"), format!("subject.{method}"))
        };
        out.push_str(&format!("    it('{method}', 0, () => {{\n      const mocker = new MockKit();\n      const subject = {subject};\n      const mocked = mocker.mockFunc(subject, subject.{method});\n"));
        let mut args = vec![];
        for (index, (_, ty)) in m.stub.params.iter().enumerate() {
            let v = format!("arg{index}");
            out.push_str(&format!("      const {v}: {ty} = {};\n", example(ty)));
            args.push(v);
        }
        let args = args.join(", ");
        let ty = &m.stub.result;
        out.push_str(&format!("      const expected: {ty} = {};\n      when(mocked)({args}).afterReturn(expected);\n      expect({call}({args})).assertEqual(expected);\n    }});\n",example(ty)));
    }
    out.push_str("  });\n}\n");
    out
}

fn object(text: &str) -> CoreResult<Value> {
    let parsed: Value = json5::from_str(text).map_err(invalid)?;
    if !parsed.is_object() {
        return Err(invalid("Expected a JSON5 object"));
    }
    Ok(parsed)
}

fn dependency(root: &Path, module: &Path, changes: &mut Vec<Change>) -> CoreResult<()> {
    const PACKAGE: &str = "@ohos/hamock";
    let mut manifest = None;
    for base in [root, module] {
        let path = base.join("oh-package.json5");
        if let Some(before) = read(root, &path)? {
            let data = object(&before)?;
            if ["dependencies", "devDependencies"]
                .iter()
                .any(|&key| data[key].get(PACKAGE).is_some())
            {
                return Ok(());
            }
            manifest.get_or_insert((path, before, data));
        }
    }
    if let Some((path, before, current)) = manifest {
        let mut next = current.clone();
        if let Some(dependencies) = next.get("devDependencies")
            && !dependencies.is_object()
        {
            return Err(invalid("Expected devDependencies to be an object"));
        }
        next["devDependencies"][PACKAGE] = json!("1.0.0");
        let text = open_deveco_json5_edit::patch(&before, &current, &next).map_err(invalid)?;
        changes.push(Change::new(path, Some(before), text));
    }
    Ok(())
}

pub(super) fn render(
    root: &Path,
    module: &Path,
    target: &Target,
    suite: &str,
    key: &str,
    changes: &mut Vec<Change>,
) -> CoreResult<String> {
    let dir = directory(module, &["src", "mock"])?;
    let config = dir.join("mock-config.json5");
    let before = read(root, &config)?;
    let text = before.as_deref().unwrap_or("{}\n");
    let current = object(text)?;
    if current.get(key).is_some() {
        return Err(invalid(format!(
            "Already mapped in mock-config.json5: {key}"
        )));
    }
    let filename = format!("{}.mock.ets", target.name);
    let mut next = current.clone();
    next[key] = json!({"source":format!("src/mock/{filename}")});
    let updated = open_deveco_json5_edit::patch(text, &current, &next).map_err(invalid)?;
    let (base, _) = key
        .rsplit_once('.')
        .ok_or_else(|| invalid("Missing source extension"))?;
    let original = format!("../main/ets/{base}");
    let code = mock_code(target, &original);
    changes.push(Change::new(dir.join(filename), None, code));
    changes.push(Change::new(config, before, updated));
    dependency(root, module, changes)?;
    Ok(tests(target, suite, &original))
}
