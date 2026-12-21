//! ArkTS declarations for SDKs that ship the ABI generator separately from
//! the ANI bridge. The SDK still validates the source before publication.
use open_deveco_core::{CoreError, CoreResult};
use open_deveco_interop::idl::{Declaration, Dialect, Schema, Token, Type};
use std::collections::HashSet;
use std::fmt::Write;
use std::ops::Range;
use std::path::Path;

fn builtin(name: &str) -> Option<&'static str> {
    Some(match name {
        "u8" | "i8" | "u16" | "i16" | "u32" | "i32" | "i64" | "u64" | "f32" | "f64" | "number" => {
            "number"
        }
        "bool" | "boolean" => "boolean",
        "string" | "String" => "string",
        "void" => "void",
        "Opaque" | "Object" => "Object",
        "Array" | "Vector" | "List" => "Array",
        "Optional" => "Optional",
        "Map" => "Map",
        "Set" => "Set",
        "Promise" => "Promise",
        "null" => "null",
        "undefined" => "undefined",
        "BigInt" | "bigint" => "bigint",
        _ => return None,
    })
}

pub(super) fn type_errors(schema: &Schema<'_>) -> Vec<(Range<usize>, String)> {
    let mut errors = vec![];
    let names: HashSet<_> = schema
        .declarations
        .iter()
        .map(|d| d.name.text)
        .chain(schema.imports.iter().map(|i| i.alias.text))
        .collect();
    // Only inspect parsed type positions, never parameter names, annotations,
    // comments or enum initializers.
    for (item, _) in schema.items() {
        let mut todo: Vec<_> = item
            .ty
            .iter()
            .chain(&item.bases)
            .chain(item.parameters.iter().map(|(_, ty)| ty))
            .collect();
        while let Some(ty) = todo.pop() {
            match ty {
                Type::Callback(params, result) => {
                    todo.push(result);
                    todo.extend(params.iter().map(|(_, t)| t));
                }
                Type::Named(name, span, args) => {
                    let root = name.split('.').next().unwrap_or(name);
                    let bad = if let Some(ty) = builtin(name) {
                        let expected = match ty {
                            "Map" => 2,
                            "Optional" | "Set" | "Array" | "Promise" => 1,
                            _ => 0,
                        };
                        (args.len() != expected)
                            .then(|| format!("Expected {expected} type arguments for '{name}'"))
                    } else if !names.contains(root) {
                        Some(format!("Unknown type '{name}'"))
                    } else {
                        None
                    };
                    if let Some(message) = bad {
                        errors.push((span.clone(), message));
                    }
                    todo.extend(args);
                }
            }
        }
    }
    errors
}

fn parameters(params: &[(Token<'_>, Type<'_>)]) -> String {
    params
        .iter()
        .map(|(n, ty)| format!("{}: {}", n.text, render_type(ty)))
        .collect::<Vec<_>>()
        .join(", ")
}

fn render_type(ty: &Type<'_>) -> String {
    match ty {
        Type::Callback(params, result) => {
            format!("(({}) => {})", parameters(params), render_type(result))
        }
        Type::Named(name, _, args) => {
            let name = builtin(name).unwrap_or(name);
            if args.is_empty() {
                return name.into();
            }
            let values = args.iter().map(render_type).collect::<Vec<_>>().join(", ");
            if name == "Optional" {
                format!("{values} | undefined")
            } else {
                format!("{name}<{values}>")
            }
        }
    }
}

fn result(item: &Declaration<'_>) -> String {
    item.ty.as_ref().map_or_else(|| "void".into(), render_type)
}

fn emit(out: &mut String, item: &Declaration<'_>) {
    let name = item.name.text;
    match item.kind {
        "function" => writeln!(
            out,
            "export function {name}({}): {};",
            parameters(&item.parameters),
            result(item)
        )
        .unwrap(),
        "const" => writeln!(
            out,
            "export const {name}: {};",
            item.ty
                .as_ref()
                .map_or_else(|| item.value.clone().unwrap_or_default(), render_type)
        )
        .unwrap(),
        "type" => writeln!(out, "export type {name} = {};", result(item)).unwrap(),
        "union" => {
            let variants = item
                .members
                .iter()
                .map(|m| {
                    m.ty.as_ref()
                        .map_or_else(|| "undefined".into(), render_type)
                })
                .collect::<Vec<_>>();
            writeln!(
                out,
                "export type {name} = {};",
                if variants.is_empty() {
                    "never".into()
                } else {
                    variants.join(" | ")
                }
            )
            .unwrap();
        }
        "enum" => {
            writeln!(out, "export enum {name} {{").unwrap();
            for member in &item.members {
                let value = member
                    .value
                    .as_ref()
                    .map_or_else(String::new, |v| format!(" = {v}"));
                writeln!(out, "  {}{},", member.name.text, value).unwrap();
            }
            out.push_str("}\n");
        }
        _ => {
            write!(out, "export interface {name}").unwrap();
            let bases: Vec<_> = item
                .bases
                .iter()
                .map(render_type)
                .chain(
                    item.members
                        .iter()
                        .filter(|m| m.attributes.contains(&"extends"))
                        .map(result),
                )
                .collect();
            if !bases.is_empty() {
                write!(out, " extends {}", bases.join(", ")).unwrap();
            }
            out.push_str(" {\n");
            for member in &item.members {
                let name = member.name.text;
                if member.kind == "method" {
                    writeln!(
                        out,
                        "  {name}({}): {};",
                        parameters(&member.parameters),
                        result(member)
                    )
                    .unwrap();
                } else if !member.attributes.contains(&"extends") {
                    let prefix = if member.attributes.contains(&"readonly") {
                        "readonly "
                    } else {
                        ""
                    };
                    writeln!(out, "  {prefix}{name}: {};", result(member)).unwrap();
                }
            }
            out.push_str("}\n");
        }
    }
}

/// The path is computed between two compiler inputs, never from a string
/// literal in the schema. Preserve module dots (e.g. api.model.taihe).
fn module_path(file: &Path, target: &Path) -> CoreResult<String> {
    let mut base = file.parent().unwrap();
    let mut prefix = String::new();
    while !target.starts_with(base) {
        base = base
            .parent()
            .ok_or_else(|| CoreError::InvalidInput("Invalid module path".into()))?;
        prefix.push_str("../");
    }
    if prefix.is_empty() {
        prefix.push_str("./");
    }
    let path = target.strip_prefix(base).unwrap().with_extension("");
    prefix.push_str(&path.to_string_lossy().replace('\\', "/"));
    Ok(prefix)
}

pub(super) fn declarations(root: &Path, file: &Path, text: &str) -> CoreResult<String> {
    let schema = Schema::parse(Dialect::Taihe, text);
    if let Some((_, message)) = schema.errors.first() {
        return Err(CoreError::InvalidInput(message.clone()));
    }
    if let Some((_, message)) = type_errors(&schema).into_iter().next() {
        return Err(CoreError::InvalidInput(message));
    }
    let mut output = String::new();
    for import in &schema.imports {
        let module = if let Some(target) = super::module_file(root, file, &import.module) {
            module_path(file, &target)?
        } else {
            import.module.clone()
        };
        let path = serde_json::to_string(&module).map_err(open_deveco_toolchain::failure)?;
        let alias = import.alias.text;
        if let Some(symbol) = &import.symbol {
            let rename = if symbol.text == alias {
                String::new()
            } else {
                format!(" as {alias}")
            };
            writeln!(output, "import {{ {}{rename} }} from {path};", symbol.text).unwrap();
        } else {
            writeln!(output, "import * as {alias} from {path};").unwrap();
        }
    }
    for decl in &schema.declarations {
        emit(&mut output, decl);
    }
    if output.is_empty() {
        return Err(CoreError::InvalidInput("Empty Taihe schema".into()));
    }
    Ok(output)
}
