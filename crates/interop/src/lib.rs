//! Pure source-level links shared by native generators and language navigation.
//! All spans are byte offsets into the original UTF-8 buffer.
use regex::Regex;
use std::{ops::Range, sync::LazyLock};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Export {
    pub name: String,
    pub span: Range<usize>,
    pub implementation: String,
    pub definition: Option<Range<usize>>,
}

static TRIVIA: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?s)/\*.*?\*/|//[^\r\n]*|"(?:\\.|[^"\\])*"|'(?:\\.|[^'\\\n])*'|\x60(?:\\.|[^\x60\\])*\x60"#).unwrap()
});

/// Preserve line breaks and byte positions while masking comments and optionally literals.
pub fn mask(src: &str, literals: bool) -> String {
    let mut bytes = src.as_bytes().to_vec();
    for m in TRIVIA.find_iter(src) {
        if literals || m.as_str().starts_with('/') {
            for b in &mut bytes[m.range()] {
                if *b != b'\n' && *b != b'\r' {
                    *b = b' ';
                }
            }
        }
    }
    String::from_utf8(bytes).expect("mask replaces whole UTF-8 tokens with ASCII")
}

fn entries(source: &str, re: &Regex, lang: &str) -> Vec<Export> {
    let trimmed = mask(source, false);
    let code = mask(source, true);
    let mut out = Vec::new();
    for caps in re.captures_iter(&trimmed) {
        let full = caps.get(0).unwrap();
        if code.as_bytes()[full.start()] == b' ' {
            continue;
        }
        let function = caps.name("function").unwrap();
        let exported = caps.name("name").unwrap_or(function);
        let name = exported.as_str();
        let name = if lang == "rs" && caps.name("name").is_none() {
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
        } else {
            name.to_owned()
        };
        if matches!(name.as_str(), "nullptr" | "NULL") {
            continue;
        }
        out.push(Export {
            name,
            span: exported.range(),
            implementation: function.as_str().to_owned(),
            definition: Some(function.range()),
        });
    }
    out
}

pub fn declarations(source: &str) -> Vec<Export> {
    static DECL: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?m)\bexport\s+(?:declare\s+)?(?:function\s+|(?:const|let|var)\s+)(?P<function>[A-Za-z_$][\w$]*)\s*(?::\s*)?(?:<[^;()]*>)?\s*\(").unwrap()
    });
    entries(source, &DECL, "ts")
}

pub fn cpp(source: &str) -> Vec<Export> {
    static DESCRIPTOR: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"(?:\{\s*(?:\.utf8name\s*=\s*)?|DECLARE_NAPI_(?:FUNCTION|METHOD)\s*\(\s*)"(?P<name>[A-Za-z_$][\w$]*)"\s*,\s*(?:(?:\.name\s*=\s*)?(?:nullptr|NULL|0)\s*,\s*)?(?:\.method\s*=\s*)?&?\s*(?:\w+::)*(?P<function>\w+)\s*[,)]"#).unwrap()
    });
    static DEF: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"\bnapi_value\s+(?:\w+::)*(\w+)\s*\([^;{}]*\)\s*(?:noexcept\s*)?\{").unwrap()
    });
    let text = mask(source, true);
    let mut defs = std::collections::HashMap::new();
    for c in DEF.captures_iter(&text) {
        let m = c.get(1).unwrap();
        defs.insert(m.as_str(), m.range());
    }
    let mut out = entries(source, &DESCRIPTOR, "cpp");
    for e in &mut out {
        e.definition = defs.get(e.implementation.as_str()).cloned();
    }
    out
}

pub fn rust(source: &str) -> Vec<Export> {
    static RUST: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"#\s*\[\s*(?:\w+::)*(?:napi|ohos_ability)\b(?:[^\]]*?\b(?:js_name|name)\s*=\s*"(?P<name>\w+)")?[^\]]*\]\s*(?:#\s*\[[^\]]*\]\s*)*(?:pub(?:\([^)]*\))?\s+)?(?:async\s+|unsafe\s+|extern\s+"C"\s+)*fn\s+(?P<function>\w+)"#).unwrap()
    });
    entries(source, &RUST, "rs")
}

pub fn cangjie(source: &str) -> Vec<Export> {
    static CJ: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"@Interop\s*\[\s*ArkTS\s*\](?:\(\s*"(?P<name>\w+)"\s*\))?\s*(?:(?:public|static|foreign|unsafe)\s+)*func\s+(?P<function>\w+)"#).unwrap()
    });
    entries(source, &CJ, "cj")
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn callbacks_map_to_bodies_and_ignore_examples() {
        let src = r#"// DECLARE_NAPI_FUNCTION("fake",Ignored)
napi_value Sum(napi_env env,napi_callback_info info){return nullptr;}
napi_property_descriptor d[]={{"add", nullptr, &Sum, nullptr, nullptr, nullptr, napi_default, nullptr},
DECLARE_NAPI_FUNCTION("sum", Sum)};"#;
        let out = cpp(src);
        assert_eq!(out.len(), 2);
        for e in out {
            assert_eq!(&src[e.span], e.name);
            assert_eq!(&src[e.definition.unwrap()], "Sum");
        }
        assert!(declarations("/* export function fake(): void; */").is_empty());
        assert_eq!(
            declarations(
                "export declare const sum: (n: number) => number; export function add():void;"
            )
            .len(),
            2
        );
    }
    #[test]
    fn attributes_preserve_aliases() {
        let names = rust(
            "#[napi] pub fn get_value() {} #[napi(js_name = \"sum\")] pub fn add() {} #[ohos_ability] fn init(){}",
        );
        assert_eq!(
            names.iter().map(|n| n.name.as_str()).collect::<Vec<_>>(),
            ["getValue", "sum", "init"]
        );
        assert_eq!(
            cangjie("@Interop[ArkTS]\npublic func next(){}")[0].name,
            "next"
        );
    }
}
