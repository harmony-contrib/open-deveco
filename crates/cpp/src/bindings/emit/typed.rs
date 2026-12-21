use super::*;

fn checked(check: &str) -> String {
    format!(
        "if ({check}) {{\n    napi_throw_type_error(env, nullptr, \"Invalid native arguments\");\n    return nullptr;\n}}\n"
    )
}
fn argument(i: usize, ty: &str) -> String {
    let field = format!("value{i}");
    let input = format!("argv[{i}]");
    let scalar = |cpp: &str, op: &str| {
        format!(
            "{cpp} {field} = {{}};\n{}",
            checked(&format!(
                "napi_get_value_{op}(env, {input}, &{field}) != napi_ok"
            ))
        )
    };
    match ty {
        "number" => scalar("double", "double"),
        "boolean" => scalar("bool", "bool"),
        "bigint" => format!(
            "int64_t {field} = 0;\nbool lossless{i} = false;\n{}",
            checked(&format!(
                "napi_get_value_bigint_int64(env, {input}, &{field}, &lossless{i}) != napi_ok || !lossless{i}"
            ))
        ),
        "string" => format!(
            "size_t size{i} = 0;\n{}std::vector<char> {field}(size{i} + 1);\n{}",
            checked(&format!(
                "napi_get_value_string_utf8(env, {input}, nullptr, 0, &size{i}) != napi_ok"
            )),
            checked(&format!(
                "napi_get_value_string_utf8(env, {input}, {field}.data(), {field}.size(), &size{i}) != napi_ok"
            ))
        ),
        "ArrayBuffer" => format!(
            "void *{field} = nullptr;\nsize_t size{i} = 0;\n{}",
            checked(&format!(
                "napi_get_arraybuffer_info(env, {input}, &{field}, &size{i}) != napi_ok"
            ))
        ),
        _ => format!("napi_value {field} = {input};\n(void){field};\n"),
    }
}
fn indent(body: &str) -> String {
    body.lines().map(|line| format!("    {line}\n")).collect()
}
fn result(ty: &str) -> String {
    let (ty, promise) = ty
        .strip_prefix("Promise<")
        .and_then(|s| s.strip_suffix('>'))
        .map_or((ty, false), |s| (s.trim(), true));
    let op = match ty {
        "number" => "napi_create_double(env, 0, &result)",
        "boolean" => "napi_get_boolean(env, false, &result)",
        "string" => r#"napi_create_string_utf8(env, "", 0, &result)"#,
        "bigint" => "napi_create_bigint_int64(env, 0, &result)",
        "null" => "napi_get_null(env, &result)",
        "void" | "undefined" => "napi_get_undefined(env, &result)",
        "ArrayBuffer" => "napi_create_arraybuffer(env, 0, &storage, &result)",
        ty if ty.ends_with("[]") || ty.starts_with("Array<") => "napi_create_array(env, &result)",
        _ => "napi_create_object(env, &result)",
    };
    let mut body =
        format!("napi_value result = nullptr;\nif ({op} != napi_ok) {{\n    return nullptr;\n}}\n");
    if ty == "ArrayBuffer" {
        body.insert_str(0, "void *storage = nullptr;\n");
    }
    if promise {
        body.push_str("napi_value promise = nullptr;\nnapi_deferred deferred = nullptr;\nif (napi_create_promise(env, &deferred, &promise) != napi_ok ||\n    napi_resolve_deferred(env, deferred, result) != napi_ok) {\n    return nullptr;\n}\nreturn promise;\n")
    } else {
        body.push_str("return result;\n")
    }
    body
}

pub(super) fn callback(
    callback: &str,
    source: &str,
    sig: Option<&symbols::Signature>,
    constructor: bool,
) -> CoreResult<String> {
    let mut body = String::new();
    let (params, ret) = if let Some(sig) = sig {
        if sig.max_args.is_none() || sig.params.len() > 256 {
            return Err(invalid("choose a fixed signature of at most 256 arguments"));
        }
        symbols::declaration_types(source, sig)
            .ok_or_else(|| invalid("invalid declaration signature"))?
    } else {
        (Vec::new(), String::new())
    };
    if constructor {
        body.push_str("napi_value self = nullptr;\n")
    }
    let n = params.len();
    body.push_str(&format!("size_t argc = {n};\n"));
    if n > 0 {
        body.push_str(&format!("napi_value argv[{n}] = {{}};\n"))
    }
    let target = if constructor { "&self" } else { "nullptr" };
    let argv = if n > 0 { "argv" } else { "nullptr" };
    body.push_str(&checked(&format!(
        "napi_get_cb_info(env, info, &argc, {argv}, {target}, nullptr) != napi_ok"
    )));
    if let Some(sig) = sig {
        if sig.min_args > 0 {
            body.push_str(&checked(&format!("argc < {}", sig.min_args)))
        }
        for (i, param) in params.iter().enumerate() {
            let shape = &sig.params[i];
            let mut members = param
                .split('|')
                .map(str::trim)
                .filter(|t| !matches!(*t, "null" | "undefined"));
            let first = members.next().unwrap_or(param);
            // A general union must keep its original napi_value. Picking its
            // first alternative rejects valid calls to the generated stub.
            let ty = if members.next().is_some() {
                param
            } else {
                first
            };
            let mut conversion = argument(i, ty);
            if shape.optional || shape.nullable {
                let guard = if shape.nullable {
                    " && kind != napi_null"
                } else {
                    ""
                };
                let inner = format!(
                    "napi_valuetype kind = napi_undefined;\n{}if (kind != napi_undefined{guard}) {{\n{}}}\n",
                    checked(&format!("napi_typeof(env, argv[{i}], &kind) != napi_ok")),
                    indent(&conversion)
                );
                conversion = format!("if (argc > {i}) {{\n{}}}\n", indent(&inner));
            }
            body.push_str(&conversion);
        }
    }
    if constructor {
        body.push_str("return self;\n")
    } else {
        body.push_str(&result(&ret))
    }
    Ok(format!(
        "static napi_value {callback}(napi_env env, napi_callback_info info) {{\n{}}}\n\n",
        indent(&body)
    ))
}
