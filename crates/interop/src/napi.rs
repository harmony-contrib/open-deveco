//! Module-scoped registration linkage. A callback has two locations: the
//! descriptor's operand and the implementation, possibly in a different TU.
use super::*;
mod signature;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CppBinding {
    /// Index into the slice passed to cpp_bindings. Public names and callback
    /// references are relative to this buffer.
    pub registration: usize,
    /// Buffer index for export.definition and signature.definition.
    pub implementation: Option<usize>,
    pub reference: Range<usize>,
    /// Name literal at napi_define_class when exported via napi_set_named_property.
    pub class_name: Option<Range<usize>>,
    pub item: Item,
    pub signature: NativeSignature,
}

pub fn cpp_module(source: &str) -> Option<String> {
    if !source.contains("nm_modname") && !source.contains("napi_module") {
        return None;
    }
    static MODULE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"(?:\.nm_modname\s*=\s*|\bnapi_module\s+\w+\s*=\s*\{\s*[^,{}]+,[^,{}]+,[^,{}]+,[^,{}]+,\s*)"([\w.-]+)""#).unwrap()
    });
    let src = mask(source, false);
    let code = mask(source, true);
    let c = MODULE
        .captures_iter(&src)
        .find(|cap| code.as_bytes()[cap.get(0).unwrap().start()] != b' ')?;
    Some(c[1].into())
}

/// Resolve direct CMake sources. Never guess between multiple SHARED targets.
pub fn cpp_target(cmake: &str, relative: &str) -> Option<String> {
    static COMMAND: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"(?i)\b(add_library|target_sources)\s*\(\s*"?([\w.-]+)"?\s+([^()]*)\)"#)
            .unwrap()
    });
    let cmake = cmake
        .lines()
        .map(|s| s.split('#').next().unwrap_or_default())
        .collect::<Vec<_>>()
        .join("\n");
    let relative = relative.replace('\\', "/");
    let mut candidates = std::collections::BTreeSet::new();
    let mut used = std::collections::BTreeSet::new();
    for cap in COMMAND.captures_iter(&cmake) {
        if cap[1].eq_ignore_ascii_case("add_library")
            && cap[3]
                .split_whitespace()
                .any(|arg| arg.eq_ignore_ascii_case("SHARED"))
        {
            candidates.insert(cap[2].to_owned());
        }
        for token in cap[3].split([' ', '\t', '\n', ';']) {
            let path = token.trim_matches('"').trim_start_matches("./");
            let path = path
                .strip_prefix(concat!("$", "{CMAKE_CURRENT_SOURCE_DIR}/"))
                .unwrap_or(path);
            if path == relative {
                used.insert(cap[2].to_owned());
            }
        }
    }
    if used.is_empty() && candidates.len() == 1 {
        return candidates.pop_first();
    }
    let mut choices = candidates.intersection(&used);
    let one = choices.next()?;
    choices.next().is_none().then(|| one.clone())
}

struct Function {
    index: usize,
    name: String,
    span: Range<usize>,
    body: Range<usize>,
    private: bool,
}

fn functions(index: usize, code: &str) -> Vec<Function> {
    static DEF: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"\bnapi_value\s+((?:\w+::)*(\w+))\s*\([^;{}]*\)\s*(?:noexcept\s*)?\{").unwrap()
    });
    DEF.captures_iter(code)
        .filter_map(|c| {
            let open = c.get(0)?.end() - 1;
            let close = matching_close(code, open, b'{', b'}')?;
            let before = &code[..c.get(0)?.start()];
            let private = before
                .rsplit([';', '{', '}'])
                .next()
                .is_some_and(|s| s.split_whitespace().any(|k| k == "static"));
            Some(Function {
                index,
                name: c[1].into(),
                span: c.get(2)?.range(),
                body: open + 1..close,
                private,
            })
        })
        .collect()
}

#[derive(Clone)]
struct Descriptor {
    public: Range<usize>,
    reference: Range<usize>,
    callback: String,
    class_name: Option<Range<usize>>,
    owner: Option<String>,
    kind: ItemKind,
    is_static: bool,
}

fn descriptors(src: &str, code: &str) -> Vec<Descriptor> {
    static DESC: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"(?:\{\s*(?:\.utf8name\s*=\s*)?|DECLARE_NAPI_(?:FUNCTION|METHOD|STATIC_FUNCTION)\s*\(\s*)"([A-Za-z_$][\w$]*)"\s*,\s*(?:(?:\.name\s*=\s*)?(?:nullptr|NULL|0)\s*,\s*)?(?:\.method\s*=\s*)?&?\s*((?:\w+::)*(\w+))\s*[,)]"#).unwrap()
    });
    static CLASS: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"\bnapi_define_class\s*\(\s*[^,()]+,\s*"([A-Za-z_$][\w$]*)"\s*,\s*[^,]+,\s*&?\s*((?:\w+::)*(\w+))\s*,"#).unwrap()
    });
    static ARRAY: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"\bnapi_property_descriptor\s+(\w+)\s*\[[^\]]*\]\s*=\s*\{").unwrap()
    });
    static SET: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"\bnapi_set_named_property\s*\(\s*[^,]+,\s*[^,]+,\s*"([A-Za-z_$][\w$]*)"\s*,\s*(\w+)\s*\)"#).unwrap()
    });
    let clean = mask(src, false);
    let mut classes = Vec::new();
    let mut out = Vec::new();
    for c in CLASS.captures_iter(&clean) {
        let m = c.get(0).unwrap();
        if code.as_bytes()[m.start()] == b' ' {
            continue;
        }
        let Some(open) = code[m.start()..].find('(').map(|i| i + m.start()) else {
            continue;
        };
        let Some(close) = matching_close(code, open, b'(', b')') else {
            continue;
        };
        let args = split_top_level(&clean[open + 1..close]);
        let Some(properties) = args.get(6) else {
            continue;
        };
        let target = args.get(7).and_then(|s| s.strip_prefix('&')).map(str::trim);
        let exposed = SET
            .captures_iter(&clean[close..])
            .find(|s| {
                Some(&s[2]) == target && code.as_bytes()[close + s.get(0).unwrap().start()] != b' '
            })
            .and_then(|s| s.get(1))
            .map(|s| close + s.start()..close + s.end());
        let class = c.get(1).unwrap().range();
        let public = exposed.clone().unwrap_or_else(|| class.clone());
        if let Some(array) = ARRAY
            .captures_iter(&code[..m.start()])
            .filter(|a| &a[1] == *properties)
            .last()
        {
            let begin = array.get(0).unwrap().end() - 1;
            if let Some(end) = matching_close(code, begin, b'{', b'}') {
                classes.push((begin..end, src[public.clone()].to_string()));
            }
        }
        out.push(Descriptor {
            public,
            reference: c.get(3).unwrap().range(),
            class_name: exposed.map(|_| class),
            callback: c[2].to_string(),
            owner: None,
            kind: ItemKind::Class,
            is_static: false,
        });
    }
    for c in DESC.captures_iter(&clean) {
        let m = c.get(0).unwrap();
        if code.as_bytes()[m.start()] == b' ' || matches!(&c[3], "nullptr" | "NULL" | "0") {
            continue;
        }
        let owner = classes
            .iter()
            .find(|(range, _)| range.contains(&m.start()))
            .map(|v| v.1.clone());
        let kind = if owner.is_some() {
            ItemKind::Method
        } else {
            ItemKind::Function
        };
        let is_static = owner.is_some()
            && (m.as_str().starts_with("DECLARE_NAPI_STATIC")
                || code[m.start()..]
                    .split(['}', ';'])
                    .next()
                    .is_some_and(|v| v.contains("napi_static")));
        out.push(Descriptor {
            public: c.get(1).unwrap().range(),
            reference: c.get(3).unwrap().range(),
            callback: c[2].to_owned(),
            class_name: None,
            owner,
            kind,
            is_static,
        });
    }
    out.sort_by_key(|d| d.public.start);
    out
}

/// Sources must belong to a single library. Prefer a unique local definition,
/// otherwise accept exactly one matching non-static implementation.
pub fn cpp_bindings(sources: &[&str]) -> Vec<CppBinding> {
    let masked = sources.iter().map(|s| mask(s, true)).collect::<Vec<_>>();
    let definitions = masked
        .iter()
        .enumerate()
        .flat_map(|(i, s)| functions(i, s))
        .collect::<Vec<_>>();
    let mut result = vec![];
    for (index, src) in sources.iter().enumerate() {
        for item in descriptors(src, &masked[index]) {
            let matches = |local| {
                let mut found = definitions.iter().filter(|f| {
                    f.name == item.callback
                        && if local {
                            f.index == index
                        } else {
                            f.index != index && !f.private
                        }
                });
                let first = found.next()?;
                Some(if found.next().is_none() {
                    Some(first)
                } else {
                    None
                })
            };
            let def = matches(true).or_else(|| matches(false)).flatten();
            let mut name = src[item.public.clone()].to_owned();
            if let Some(owner) = item.owner {
                name = format!("{owner}.{name}")
            }
            let export = Export {
                name,
                span: item.public,
                implementation: src[item.reference.clone()].into(),
                definition: def.map(|f| f.span.clone()),
            };
            let body = def.map(|f| &masked[f.index][f.body.clone()]);
            let mut signature = signature::infer(&export, body);
            if item.kind == ItemKind::Class {
                signature.name.push_str(".constructor");
            }
            result.push(CppBinding {
                registration: index,
                implementation: def.map(|f| f.index),
                reference: item.reference,
                class_name: item.class_name,
                item: Item {
                    export,
                    kind: item.kind,
                    is_static: item.is_static,
                    body: None,
                },
                signature,
            });
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_link_visible_unambiguous_implementations() {
        let reg = r#"DECLARE_NAPI_FUNCTION("add", Add)"#;
        let body = "napi_value Add(napi_env env,napi_callback_info info){return nullptr;}";
        assert_eq!(cpp_bindings(&[reg, body])[0].implementation, Some(1));
        assert!(
            cpp_bindings(&[reg, &format!("static {body}")])[0]
                .implementation
                .is_none()
        );
        assert!(cpp_bindings(&[reg, body, body])[0].implementation.is_none());
        assert!(cpp_bindings(&["// DECLARE_NAPI_FUNCTION(\"add\", Add)", body]).is_empty());
        assert_eq!(cpp_target("add_library(calc SHARED a.cpp)\ntarget_sources(calc PRIVATE b.cpp)\nadd_library(other SHARED c.cpp)","b.cpp").as_deref(),Some("calc"));
        assert!(
            cpp_target(
                "add_library(a SHARED shared.cpp)\nadd_library(b SHARED shared.cpp)",
                "shared.cpp"
            )
            .is_none()
        );
    }
    #[test]
    fn typed_methods_read_original_callbacks_and_keep_byte_positions() {
        let src = r#"/* 中文 */ napi_property_descriptor p[]={{"greet",nullptr,Greet,nullptr,nullptr,nullptr,napi_static,nullptr}};
            napi_define_class(env, "Widget", NAPI_AUTO_LENGTH, Create, nullptr, sizeof(p)/sizeof(p[0]), p, &value);
            napi_set_named_property(env,exports,"Widget",value);"#;
        let body = r#"napi_value Greet(napi_env env,napi_callback_info info) {
            size_t n=2; napi_get_cb_info(env,info,&n,values,nullptr,nullptr);
            if(n<1){return nullptr;}
            napi_get_value_string_utf8(env,values[0],buf,len,&n);
            napi_get_value_bool(env,values[1],&flag);
            napi_create_string_utf8(env,buf,n,&out);
            return out;
        }"#;
        let regs = cpp_bindings(&[src, body]);
        assert_eq!(regs.len(), 2);
        let method = &regs[0];
        assert_eq!(method.item.export.name, "Widget.greet");
        assert_eq!(&src[method.reference.clone()], "Greet");
        assert!(method.item.is_static);
        assert_eq!(
            method.signature.ts_params.as_deref(),
            Some("arg0: string, arg1?: boolean")
        );
        assert_eq!(method.signature.ts_return.as_deref(), Some("string"));
        assert_eq!(regs[1].signature.name, "Widget.constructor");
    }
}
