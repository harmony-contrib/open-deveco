//! Infer only what is evidenced by N-API conversions. An unread argument is
//! not a type mismatch, nor is an unrecognized native result.
use super::*;
use std::collections::BTreeMap;

fn input(op: &str) -> Option<&'static str> {
    match op {
        "bool" => Some("boolean"),
        "int32" | "uint32" | "int64" | "double" => Some("number"),
        "bigint_int64" | "bigint_uint64" | "bigint_words" => Some("bigint"),
        "string_latin1" | "string_utf8" | "string_utf16" => Some("string"),
        "arraybuffer_info" => Some("ArrayBuffer"),
        "buffer_info" => Some("Buffer"),
        "typedarray_info" => Some("TypedArray"),
        _ => None,
    }
}
fn result(body: &str) -> Option<String> {
    static RETURN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\breturn\s+(\w+)\s*;").unwrap());
    static CREATE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"\bnapi_(?:create_|get_)(\w+)\s*\([^;]*?,\s*&\s*(\w+)\s*\)").unwrap()
    });
    let mut outputs = BTreeMap::new();
    for cap in CREATE.captures_iter(body) {
        let ty = match &cap[1] {
            "undefined" => "void",
            "null" => "null",
            "array" | "array_with_length" => "Object[]",
            "object" => "Object",
            "boolean" => "boolean",
            "arraybuffer" => "ArrayBuffer",
            op => {
                let Some(ty) = input(op) else { continue };
                ty
            }
        };
        outputs.insert(cap.get(2).unwrap().as_str(), ty);
    }
    if body.contains("napi_create_promise") {
        static RESOLVE: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(r"\bnapi_resolve_deferred\s*\([^,]+,[^,]+,\s*(\w+)\s*\)").unwrap()
        });
        let mut values = RESOLVE
            .captures_iter(body)
            .map(|c| outputs.get(&c[1]).copied());
        let first = values.next()??;
        return values
            .all(|ty| ty == Some(first))
            .then(|| format!("Promise<{first}>"));
    }
    let mut types = RETURN
        .captures_iter(body)
        .filter(|c| !matches!(&c[1], "nullptr" | "NULL" | "0"))
        .map(|c| outputs.get(&c[1]).copied());
    let first = types.next()??;
    types.all(|ty| ty == Some(first)).then(|| first.into())
}

pub(super) fn infer(export: &Export, body: Option<&str>) -> NativeSignature {
    static ARGC: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"\b(?:size_t|uint32_t|int|auto)\s+(\w+)\s*=\s*(\d+)\w*\s*;").unwrap()
    });
    static INFO: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"\bnapi_get_cb_info\s*\([^,]+,[^,]+,\s*&\s*(\w+)\s*,\s*(\w+)").unwrap()
    });
    static MIN: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"\bif\s*\(\s*(\w+)\s*<\s*(\d+)\s*\)").unwrap());
    static OPTIONAL: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"\bif\s*\(\s*(\w+)\s*>\s*0\s*\)").unwrap());
    static GET: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"\bnapi_get_(?:value_)?(\w+)\s*\([^,;]+,\s*(\w+)\s*\[\s*(\d+)\s*\]").unwrap()
    });
    let mut argc = None;
    let mut min_args = None;
    let mut types = BTreeMap::new();
    if let Some(src) = body
        && let Some(info) = INFO.captures(src)
    {
        argc = ARGC
            .captures_iter(src)
            .find(|v| v[1] == info[1])
            .and_then(|v| v[2].parse::<usize>().ok())
            .filter(|n| *n <= 1024);
        for hit in GET.captures_iter(src).filter(|v| v[2] == info[2]) {
            if let Ok(index) = hit[3].parse::<usize>()
                && index < 1024
                && let Some(ty) = input(&hit[1])
            {
                types
                    .entry(index)
                    .and_modify(|prior| {
                        if *prior != ty {
                            *prior = "Object"
                        }
                    })
                    .or_insert(ty);
            }
        }
        if argc.is_none() && matches!(&info[2], "nullptr" | "NULL") {
            argc = Some(0)
        }
        if let Some(n) = argc {
            min_args = Some(
                MIN.captures_iter(src)
                    .find(|c| c[1] == info[1])
                    .and_then(|c| c[2].parse::<usize>().ok())
                    .unwrap_or_else(|| {
                        if OPTIONAL.captures_iter(src).any(|c| c[1] == info[1]) {
                            0
                        } else {
                            n
                        }
                    })
                    .min(n),
            );
        }
    }
    let params = (0..argc.unwrap_or_default())
        .map(|i| Param {
            name: format!("arg{i}"),
            optional: i >= min_args.unwrap_or_default(),
            nullable: false,
        })
        .collect::<Vec<_>>();
    let ts_params = argc.map(|_| {
        params
            .iter()
            .enumerate()
            .map(|(i, p)| {
                format!(
                    "{}{}: {}",
                    p.name,
                    if p.optional { "?" } else { "" },
                    types.get(&i).copied().unwrap_or("Object")
                )
            })
            .collect::<Vec<_>>()
            .join(", ")
    });
    let returns_promise = body.and_then(|src| {
        if src.contains("napi_create_promise") {
            Some(true)
        } else if src.contains("napi_async_work") || src.contains("napi_queue_async_work") {
            None
        } else {
            Some(false)
        }
    });
    let ts_return = body
        .and_then(result)
        .or_else(|| (returns_promise == Some(true)).then(|| "Promise<Object>".into()));
    NativeSignature {
        name: export.name.clone(),
        implementation: export.implementation.clone(),
        span: export.span.clone(),
        definition: export.definition.clone(),
        argc,
        min_args,
        params,
        returns_promise,
        return_nullable: None,
        ts_params,
        ts_return,
    }
}
