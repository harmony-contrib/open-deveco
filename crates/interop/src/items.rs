//! Extract API members without attaching a method to another class with a
//! matching name. Ranges always refer to the original, unmasked source.
use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ItemKind {
    Function,
    Class,
    Interface,
    Enum,
    Constructor,
    Method,
    Property,
}
impl ItemKind {
    pub fn callable(self) -> bool {
        matches!(self, Self::Function | Self::Method | Self::Constructor)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Item {
    pub export: Export,
    pub kind: ItemKind,
    pub is_static: bool,
    /// Interior of an exported container. For Rust / Cangjie members this
    /// is the enclosing implementation, used to resolve self-references.
    pub body: Option<Range<usize>>,
}

impl Item {
    pub(super) fn new(export: Export, kind: ItemKind) -> Self {
        Self {
            export,
            kind,
            is_static: false,
            body: None,
        }
    }
}

fn named(name: &str, span: Range<usize>) -> Export {
    Export {
        name: name.into(),
        implementation: name.into(),
        definition: Some(span.clone()),
        span,
    }
}
fn body(code: &str, open: usize) -> Option<Range<usize>> {
    matching_close(code, open, b'{', b'}').map(|end| open + 1..end)
}

/// Only accept identifiers in a container's outer scope. Comments/strings
/// were masked before this pass; nested signatures and bodies are excluded.
fn scoped(code: &str) -> String {
    let mut buf = code.as_bytes().to_vec();
    let mut depth = 0usize;
    for c in &mut buf {
        let b = *c;
        if matches!(b, b'}' | b')' | b']') {
            depth = depth.saturating_sub(1)
        }
        if depth > 0 {
            *c = b' ';
        }
        if matches!(b, b'{' | b'(' | b'[') {
            depth += 1;
        }
    }
    String::from_utf8(buf).expect("whole nested ranges replaced with spaces")
}

pub fn declaration_items(source: &str) -> Vec<Item> {
    static FUNCTION: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?m)\bexport\s+(?:default\s+)?(?:declare\s+)?(?:function\s+|(?:const|let|var)\s+)(?P<function>[A-Za-z_$][\w$]*)\s*(?::\s*)?(?:<[^;()]*>)?\s*\(").unwrap()
    });
    static CONTAINER: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"\bexport\s+(?:(?:declare|default|abstract|const)\s+)*(class|interface|enum)\s+([A-Za-z_$][\w$]*)[^;{}]*\{").unwrap()
    });
    static MEMBER: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?m)(?:^|[;}])\s*((?:(?:public|static|abstract|readonly|override|get|set)\s+)*)([A-Za-z_$][\w$]*)\s*\??\s*(?:<[^();{}]*>)?\s*([(:])").unwrap()
    });
    static ENUM: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?:^|,)\s*([A-Za-z_$][\w$]*)").unwrap());
    let code = mask(source, true);
    let mut out = entries(source, &FUNCTION, "ts")
        .into_iter()
        .map(|e| Item::new(e, ItemKind::Function))
        .collect::<Vec<_>>();
    for cap in CONTAINER.captures_iter(&code) {
        let Some(range) = body(&code, cap.get(0).unwrap().end() - 1) else {
            continue;
        };
        let kind = match &cap[1] {
            "class" => ItemKind::Class,
            "interface" => ItemKind::Interface,
            _ => ItemKind::Enum,
        };
        let class = cap.get(2).unwrap();
        let mut item = Item::new(named(class.as_str(), class.range()), kind);
        item.body = Some(range.clone());
        out.push(item);
        let flat = scoped(&code[range.clone()]);
        let re = if kind == ItemKind::Enum {
            &*ENUM
        } else {
            &*MEMBER
        };
        for hit in re.captures_iter(&flat) {
            let index = if kind == ItemKind::Enum { 1 } else { 2 };
            let id = hit.get(index).unwrap();
            let span = range.start + id.start()..range.start + id.end();
            let key = id.as_str();
            let member_kind = if kind == ItemKind::Enum {
                ItemKind::Property
            } else if key == "constructor" {
                ItemKind::Constructor
            } else if &hit[3] == "("
                || flat[hit.get(3).unwrap().end()..]
                    .trim_start()
                    .starts_with('(')
            {
                ItemKind::Method
            } else {
                ItemKind::Property
            };
            let mut val = Item::new(named(key, span), member_kind);
            val.export.name = format!("{}.{key}", class.as_str());
            val.is_static =
                kind == ItemKind::Enum || hit[1].split_whitespace().any(|k| k == "static");
            out.push(val);
        }
    }
    out.sort_by_key(|v| v.export.span.start);
    out
}

#[derive(Clone, Copy)]
enum Native {
    Rust,
    Cj,
}

fn native_items(source: &str, lang: Native) -> Vec<Item> {
    static RUST: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"#\s*\[\s*(?:\w+::)*(?:napi|ohos_ability)\b(?:[^\]]*?\b(?:js_name|name)\s*=\s*"(?P<name>\w+)")?[^\]]*\]\s*(?:#\s*\[[^\]]*\]\s*)*(?:pub(?:\([^)]*\))?\s+)?(?:async\s+|unsafe\s+|extern\s+"C"\s+)*fn\s+(?P<function>\w+)"#).unwrap()
    });
    static CJ: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"@Interop\b(?:\s*\[\s*ArkTS\s*\])?(?:\(\s*"(?P<name>\w+)"\s*\))?\s*(?:(?:public|static|foreign|unsafe|open|override)\s+)*func\s+(?P<function>\w+)"#).unwrap()
    });
    static RUST_CONTAINER: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"#\s*\[\s*(?:\w+::)*napi\b(?:[^\]]*?\b(?:js_name|name)\s*=\s*"(?P<name>\w+)")?[^\]]*\]\s*(?:#\s*\[[^\]]*\]\s*)*(?:pub(?:\([^)]*\))?\s+)?(?P<kind>struct|impl|enum)\s+(?:<[^>{}]*>\s*)?(?P<function>\w+)[^;{}]*[;{]"#).unwrap()
    });
    static CJ_CONTAINER: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"@Interop\b(?:\s*\[\s*ArkTS\s*\])?(?:\(\s*"(?P<name>\w+)"\s*\))?\s*(?:(?:public|open|abstract|sealed|foreign)\s+)*(?P<kind>class|interface|enum|struct)\s+(?P<function>\w+)[^;{}]*\{"#).unwrap()
    });
    static RUST_METHOD: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"\bpub\s+(?:async\s+)?fn\s+(\w+)\s*\(").unwrap());
    static CJ_METHOD: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"\b(?:public\s+)?(?:static\s+)?(?:func\s+(\w+)|(init))\s*\(").unwrap()
    });
    static RUST_FIELD: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"\bpub\s+(\w+)\s*:").unwrap());
    static CJ_FIELD: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"\bpublic\s+(?:let|var|prop)\s+(\w+)").unwrap());
    static ENUM: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?:^|[,|])\s*(\w+)").unwrap());
    let src = mask(source, false);
    let code = mask(source, true);
    let rust = matches!(lang, Native::Rust);
    let (function, container, method, field) = if rust {
        (&*RUST, &*RUST_CONTAINER, &*RUST_METHOD, &*RUST_FIELD)
    } else {
        (&*CJ, &*CJ_CONTAINER, &*CJ_METHOD, &*CJ_FIELD)
    };
    let mut out = entries(source, function, if rust { "rs" } else { "cj" })
        .into_iter()
        .map(|e| Item::new(e, ItemKind::Function))
        .collect::<Vec<_>>();
    let mut aliases = std::collections::BTreeMap::new();
    let mut scopes = Vec::new();
    for cap in container.captures_iter(&src) {
        let all = cap.get(0).unwrap();
        if code.as_bytes()[all.start()] == b' ' {
            continue;
        }
        let id = cap.name("function").unwrap();
        let public = cap.name("name").unwrap_or(id);
        let mut export = named(id.as_str(), id.range());
        export.name = public.as_str().into();
        export.span = public.range();
        let scope = body(&code, all.end() - 1);
        let kind = match &cap["kind"] {
            "interface" => ItemKind::Interface,
            "enum" => ItemKind::Enum,
            _ => ItemKind::Class,
        };
        let implementation = &cap["kind"] == "impl";
        if !implementation {
            aliases.insert(id.as_str(), public.as_str());
            out.push(Item {
                export,
                kind,
                is_static: false,
                body: scope.clone(),
            });
        }
        if let Some(scope) = scope {
            scopes.push((id.as_str(), kind, scope, implementation));
        }
    }
    for (class, kind, range, implementation) in scopes {
        let owner = aliases.get(class).copied().unwrap_or(class);
        let flat = scoped(&code[range.clone()]);
        let is_method = implementation || !rust && kind != ItemKind::Enum;
        let mut members = Vec::new();
        if is_method {
            members.extend(
                method
                    .captures_iter(&flat)
                    .map(|cap| (cap, ItemKind::Method)),
            )
        }
        if !implementation {
            let re = if kind == ItemKind::Enum {
                &*ENUM
            } else {
                field
            };
            members.extend(re.captures_iter(&flat).map(|cap| (cap, ItemKind::Property)));
        }
        for (cap, member_kind) in members {
            let id = cap.get(1).or_else(|| cap.get(2)).unwrap();
            let span = range.start + id.start()..range.start + id.end();
            let mut item = if let Some(i) = out
                .iter()
                .position(|e| e.export.definition.as_ref() == Some(&span))
            {
                out.remove(i)
            } else {
                let mut e = named(id.as_str(), span.clone());
                if rust && kind != ItemKind::Enum {
                    e.name = camel(id.as_str());
                }
                Item::new(e, member_kind)
            };
            let prefix = &code[range.start..span.start];
            let header = prefix.rsplit(['{', '}', ';']).next().unwrap_or_default();
            let constructor = member_kind == ItemKind::Method
                && if rust {
                    header.contains("constructor")
                } else {
                    id.as_str() == "init"
                };
            item.body = Some(range.clone());
            item.kind = if constructor {
                ItemKind::Constructor
            } else {
                member_kind
            };
            item.is_static = kind == ItemKind::Enum
                || header.split_whitespace().any(|v| v == "static")
                || rust
                    && implementation
                    && !constructor
                    && code[span.end..range.end]
                        .split(')')
                        .next()
                        .is_some_and(|args| !args.contains("self"));
            item.export.name = format!(
                "{owner}.{}",
                if constructor {
                    "constructor"
                } else {
                    &item.export.name
                }
            );
            out.push(item);
        }
        for val in out
            .iter_mut()
            .filter(|e| e.kind == ItemKind::Function && range.contains(&e.export.span.start))
        {
            val.body = Some(range.clone());
            val.kind = ItemKind::Method;
            val.export.name = format!("{owner}.{}", val.export.name);
        }
    }
    out.sort_by_key(|v| v.export.span.start);
    out
}

pub(super) fn camel(name: &str) -> String {
    let mut parts = name.split('_');
    let mut public = parts.next().unwrap_or_default().to_string();
    for p in parts {
        let mut s = p.chars();
        if let Some(c) = s.next() {
            public.push(c.to_ascii_uppercase());
            public.push_str(s.as_str());
        }
    }
    public
}
pub fn rust_items(source: &str) -> Vec<Item> {
    native_items(source, Native::Rust)
}
pub fn cangjie_items(source: &str) -> Vec<Item> {
    native_items(source, Native::Cj)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exported_types_own_their_members_and_do_not_leak_parameter_names() {
        let src = "export class Counter { constructor(start:number); tick(by:number): number; } export interface Value { name:string; tick():void; } export enum Unit { One = 1, Two }";
        let items = declaration_items(src);
        assert_eq!(
            items
                .iter()
                .map(|v| v.export.name.as_str())
                .collect::<Vec<_>>(),
            [
                "Counter",
                "Counter.constructor",
                "Counter.tick",
                "Value",
                "Value.name",
                "Value.tick",
                "Unit",
                "Unit.One",
                "Unit.Two"
            ]
        );
        let sigs = declaration_signatures(src);
        assert_eq!(sigs.len(), 3);
        assert_eq!(
            declaration_types(src, &sigs[1]),
            Some((vec!["number".into()], "number".into()))
        );
    }
    #[test]
    fn annotations_keep_member_names_scoped() {
        let rs = "#[napi(js_name=\"Api\")] pub struct Engine { pub start_count:u32 }\n#[napi] impl Engine { #[napi(constructor)] pub fn new() -> Self {todo!()} #[napi] pub fn get_count(&self) -> i32 {0} }";
        assert_eq!(
            rust(rs).iter().map(|v| v.name.as_str()).collect::<Vec<_>>(),
            ["Api", "Api.startCount", "Api.constructor", "Api.getCount"]
        );
        let cj = "@Interop[ArkTS] public class Example { public func count():Int32 {0} }";
        assert_eq!(
            cangjie(cj)
                .iter()
                .map(|v| v.name.as_str())
                .collect::<Vec<_>>(),
            ["Example", "Example.count"]
        );
    }
}
