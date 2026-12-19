//! Resolve an explicit lib*.so import through its declaration and registration.
//! Prefer unsaved buffers. Do not cross libraries on a coincidental method name.
use crate::{LspManager, json5_validator::locate::range_of};
use open_deveco_core::{LanguageId, LocationLink, TextPosition, TextRange};
use open_deveco_interop as symbols;
use regex::Regex;
use std::{
    collections::{BTreeSet, HashMap},
    fs,
    ops::Range,
    path::Path,
    sync::LazyLock,
};

static IMPORT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?m)\bimport\s+([^;'"]+?)\s+from\s*['"]lib([\w.-]+)\.so['"]"#).unwrap()
});
static CALL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\b([A-Za-z_$][\w$]*)(?:\s*\??\.\s*([\w$]+))?\s*(?:<[^<>\n;]+>)?\s*\(").unwrap()
});
static MODULE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"\.nm_modname\s*=\s*"([\w.-]+)""#).unwrap());
static CMAKE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"(?i)\badd_library\s*\(\s*"?([\w.-]+)"?\s+SHARED\b"#).unwrap());

#[derive(Clone, Debug, PartialEq, Eq)]
struct Symbol {
    module: String,
    public: String,
}

fn calls(text: &str) -> Vec<(Symbol, Range<usize>)> {
    if !text.contains(".so") {
        return vec![];
    }
    let tokens = symbols::mask(text, true);
    let mut namespaces = HashMap::new();
    let mut direct = HashMap::new();
    let imports = symbols::mask(text, false);
    for import in IMPORT.captures_iter(&imports) {
        if tokens.as_bytes()[import.get(0).unwrap().start()] == b' ' {
            continue;
        }
        let module = import.get(2).unwrap().as_str();
        let spec = import.get(1).unwrap().as_str();
        let (head, named) = spec.split_once('{').unwrap_or((spec, ""));
        for name in head.split(',').map(str::trim).filter(|s| !s.is_empty()) {
            namespaces.insert(name.strip_prefix("* as ").unwrap_or(name), module);
        }
        for item in named.trim_end_matches('}').split(',') {
            let words = item.split_whitespace().collect::<Vec<_>>();
            if let (Some(public), Some(local)) = (words.first(), words.last()) {
                direct.insert(*local, (module, *public));
            }
        }
    }
    let mut out = vec![];
    for call in CALL.captures_iter(&tokens) {
        let obj = call.get(1).unwrap();
        if tokens[..obj.start()].trim_end().ends_with('.') {
            continue;
        }
        let (module, public, span) = if let Some(member) = call.get(2) {
            let Some(module) = namespaces.get(obj.as_str()) else {
                continue;
            };
            (*module, member.as_str(), member.range())
        } else {
            let Some((module, public)) = direct.get(obj.as_str()) else {
                continue;
            };
            (*module, *public, obj.range())
        };
        out.push((
            Symbol {
                module: module.to_string(),
                public: public.to_string(),
            },
            span,
        ));
    }
    out
}

fn types_module(file: &Path) -> Option<String> {
    if !file.ends_with("index.d.ts") {
        return None;
    }
    let folder = file.parent()?;
    if !folder.parent()?.ends_with("types") {
        return None;
    }
    Some(
        folder
            .file_name()?
            .to_str()?
            .trim_end_matches(".so")
            .strip_prefix("lib")?
            .to_owned(),
    )
}
fn source_module(root: &Path, file: &Path, text: &str, lang: LanguageId) -> Option<String> {
    if lang == LanguageId::Cpp
        && let Some(c) = MODULE.captures(&symbols::mask(text, false))
    {
        return Some(c[1].to_string());
    }
    for parent in file.ancestors().skip(1).take_while(|p| p.starts_with(root)) {
        if lang == LanguageId::Cpp {
            if let Ok(s) = fs::read_to_string(parent.join("CMakeLists.txt"))
                && let Some(c) = CMAKE.captures(&s)
            {
                return Some(c[1].to_string());
            }
            if parent.ends_with("cpp")
                && let Some(module) = parent.ancestors().nth(3).and_then(Path::file_name)
            {
                return module.to_str().map(str::to_owned);
            }
        } else {
            let file = parent.join(if lang == LanguageId::Rust {
                "Cargo.toml"
            } else {
                "cjpm.toml"
            });
            if let Ok(s) = fs::read_to_string(file)
                && let Ok(manifest) = toml::from_str::<toml::Table>(&s)
            {
                for section in ["lib", "package"] {
                    if let Some(name) = manifest
                        .get(section)
                        .and_then(|s| s.get("name"))
                        .and_then(|s| s.as_str())
                    {
                        return Some(if lang == LanguageId::Rust {
                            name.replace('-', "_")
                        } else {
                            name.into()
                        });
                    }
                }
            }
        }
    }
    None
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Call,
    Declaration,
    Registration,
    Body,
}
struct Site {
    key: Symbol,
    span: Range<usize>,
    kind: Kind,
}
fn sites(root: &Path, path: &Path, text: &str) -> Vec<Site> {
    if let Some(module) = types_module(path) {
        return symbols::declarations(text)
            .into_iter()
            .map(|e| Site {
                key: Symbol {
                    module: module.clone(),
                    public: e.name,
                },
                span: e.span,
                kind: Kind::Declaration,
            })
            .collect();
    }
    let Some(lang) = LanguageId::builtin(path) else {
        return vec![];
    };
    let exports = match lang {
        LanguageId::ArkTs | LanguageId::TypeScript => {
            return calls(text)
                .into_iter()
                .map(|(key, span)| Site {
                    key,
                    span,
                    kind: Kind::Call,
                })
                .collect();
        }
        LanguageId::Cpp if text.contains("napi_") || text.contains("DECLARE_NAPI") => {
            symbols::cpp(text)
        }
        LanguageId::Cangjie if text.contains("@Interop") => symbols::cangjie(text),
        LanguageId::Rust if text.contains("napi") || text.contains("ohos_ability") => {
            symbols::rust(text)
        }
        _ => return vec![],
    };
    if exports.is_empty() {
        return vec![];
    }
    let Some(module) = source_module(root, path, text, lang) else {
        return vec![];
    };
    let mut result = vec![];
    for e in exports {
        let key = Symbol {
            module: module.clone(),
            public: e.name,
        };
        if e.definition.as_ref() != Some(&e.span) {
            result.push(Site {
                key: key.clone(),
                span: e.span,
                kind: Kind::Registration,
            });
        }
        if let Some(span) = e.definition {
            result.push(Site {
                key,
                span,
                kind: Kind::Body,
            })
        }
    }
    result
}

impl LspManager {
    pub(super) fn native_links(
        &self,
        path: &Path,
        text: &str,
        pos: TextPosition,
        refs: Option<bool>,
    ) -> Vec<LocationLink> {
        let Some(root) = self
            .workspace_root_snapshot()
            .filter(|r| path.starts_with(r))
        else {
            return vec![];
        };
        let active = sites(&root, path, text);
        if active.is_empty() {
            return vec![];
        }
        let Ok(ranges) = TextRange::byte_ranges(
            text,
            [TextRange {
                start: pos,
                end: pos,
            }],
        ) else {
            return vec![];
        };
        let at = ranges[0].start;
        let selected = active
            .iter()
            .filter(|s| s.span.start <= at && at <= s.span.end)
            .collect::<Vec<_>>();
        if selected.is_empty() {
            return vec![];
        }
        let mut files = open_deveco_toolchain::discover(&root, false, |name| {
            let p = Path::new(name);
            matches!(
                LanguageId::builtin(p),
                Some(LanguageId::Cpp | LanguageId::Rust | LanguageId::Cangjie)
            ) || name == "index.d.ts"
                || (refs.is_some()
                    && matches!(
                        LanguageId::builtin(p),
                        Some(LanguageId::ArkTs | LanguageId::TypeScript)
                    ))
        })
        .into_iter()
        .collect::<BTreeSet<_>>();
        files.extend(
            self.docs
                .read()
                .unwrap_or_else(|e| e.into_inner())
                .keys()
                .filter(|p| p.starts_with(&root))
                .cloned(),
        );
        let mut results = vec![];
        for file in files {
            let current = if file == path {
                Some(text.to_owned())
            } else {
                self.docs
                    .read()
                    .unwrap_or_else(|e| e.into_inner())
                    .get(&file)
                    .map(|d| d.content.clone())
            };
            let Some(content) = current.or_else(|| fs::read_to_string(&file).ok()) else {
                continue;
            };
            for site in sites(&root, &file, &content) {
                if !selected.iter().any(|s| s.key == site.key) {
                    continue;
                }
                if refs == Some(false) && site.kind != Kind::Call {
                    continue;
                }
                if refs.is_none()
                    && (site.kind == Kind::Call || file == path && site.span.contains(&at))
                {
                    continue;
                }
                let rank = match site.kind {
                    Kind::Body => 0,
                    Kind::Declaration => 1,
                    Kind::Registration => 2,
                    Kind::Call => 3,
                };
                results.push((
                    rank,
                    LocationLink {
                        file: file.clone(),
                        range: range_of(&content, &site.span),
                    },
                ));
            }
        }
        results.sort_by_key(|(rank, _)| *rank);
        // Different exported names can share one native callback.
        let mut seen = BTreeSet::new();
        results
            .into_iter()
            .map(|(_, v)| v)
            .filter(|v| seen.insert((v.file.clone(), v.range.start.line, v.range.start.column)))
            .collect()
    }
}
