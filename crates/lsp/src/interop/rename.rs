//! Rename the exported API, preserving explicit local aliases and native
//! functions shared by several export names. Never edit a string by content.
use super::*;
use regex::Regex;
fn invalid(msg: impl Into<String>) -> CoreError {
    CoreError::InvalidInput(msg.into())
}
fn identifier(name: &str) -> bool {
    let mut bytes = name.bytes();
    bytes
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == b'_')
        && bytes.all(|c| c.is_ascii_alphanumeric() || c == b'_')
        && !matches!(
            name,
            "_" | "class"
                | "enum"
                | "interface"
                | "function"
                | "import"
                | "export"
                | "default"
                | "new"
                | "const"
                | "static"
                | "pub"
                | "private"
                | "public"
                | "return"
                | "fn"
                | "func"
                | "impl"
                | "struct"
                | "let"
                | "var"
                | "type"
                | "self"
                | "this"
                | "constructor"
                | "super"
                | "true"
                | "false"
                | "null"
                | "void"
                | "async"
                | "await"
                | "try"
                | "catch"
                | "throw"
                | "switch"
                | "case"
                | "if"
                | "else"
                | "loop"
                | "match"
                | "use"
                | "mod"
                | "for"
                | "while"
                | "do"
                | "break"
                | "continue"
                | "in"
                | "yield"
                | "as"
                | "crate"
                | "move"
                | "extern"
                | "unsafe"
                | "trait"
                | "ref"
                | "mut"
                | "extends"
                | "implements"
                | "Self"
                | "nullptr"
                | "delete"
                | "typeof"
                | "instanceof"
                | "package"
        )
}
fn snake(name: &str) -> String {
    let mut out = String::new();
    for c in name.chars() {
        if c.is_ascii_uppercase() && !out.is_empty() {
            out.push('_');
        }
        out.push(c.to_ascii_lowercase());
    }
    out
}
fn capital(name: &str) -> String {
    let mut chars = name.chars();
    chars.next().map_or(String::new(), |c| {
        format!("{}{}", c.to_ascii_uppercase(), chars.as_str())
    })
}

fn implementation(lang: LanguageId, public: &str, current: &str, new_name: &str) -> Option<String> {
    if public == current {
        return Some(new_name.into());
    }
    if lang == LanguageId::Rust && snake(public) == current {
        return Some(snake(new_name));
    }
    if lang == LanguageId::Cpp {
        if current == capital(public) {
            return Some(capital(new_name));
        }
        if let Some(prefix) = current
            .strip_suffix(public)
            .filter(|p| p.starts_with("NAPI_") && p.ends_with('_'))
        {
            return Some(format!("{prefix}{new_name}"));
        }
    }
    None
}
type Edits = BTreeMap<PathBuf, BTreeMap<(usize, usize), String>>;
fn add(edits: &mut Edits, path: &Path, span: &Range<usize>, name: &str) {
    edits
        .entry(path.into())
        .or_default()
        .insert((span.start, span.end), name.into());
}

fn native_uses(
    graph: &Graph,
    key: &Symbol,
    edits: &mut Edits,
    body: &Site,
    old: &str,
    name: &str,
) -> CoreResult<()> {
    let lang = LanguageId::builtin(&body.file).ok_or_else(|| invalid("Missing language"))?;
    let occurrences =
        Regex::new(&format!(r"\b{}\b", regex::escape(old))).map_err(|e| invalid(e.to_string()))?;
    let collision = Regex::new(&format!(
        r"\b(?:fn|func|class|struct|enum|napi_value)\s+{}\b",
        regex::escape(name)
    ))
    .map_err(|e| invalid(e.to_string()))?;
    for (file, module) in &graph.modules {
        if module != &key.module || LanguageId::builtin(file) != Some(lang) {
            continue;
        }
        let text = &graph.docs[file];
        let code = symbols::mask(text, true);
        if collision.is_match(&code) {
            return Err(invalid(format!(
                "Native name {name} already exists in {}",
                file.display()
            )));
        }
        let owner = key.public.split_once('.').map(|(owner, _)| owner);
        let scopes = if let Some(owner) = owner {
            let items = match lang {
                LanguageId::Rust => symbols::rust_items(text),
                LanguageId::Cangjie => symbols::cangjie_items(text),
                _ => vec![],
            };
            items
                .into_iter()
                .filter(|i| {
                    i.export
                        .name
                        .split_once('.')
                        .is_some_and(|(p, _)| p == owner)
                })
                .filter_map(|i| i.body)
                .collect::<Vec<_>>()
        } else {
            vec![]
        };
        for hit in occurrences.find_iter(&code) {
            if edits
                .get(file)
                .is_some_and(|set| set.contains_key(&(hit.start(), hit.end())))
            {
                continue;
            }
            let before = code[..hit.start()].trim_end();
            let after = code[hit.end()..].trim_start();
            let head = before
                .rsplit(|c: char| !c.is_alphanumeric() && c != '_')
                .next()
                .unwrap_or_default();
            let safe = match lang {
                LanguageId::Cpp => head == "napi_value" && after.starts_with('('),
                LanguageId::Rust | LanguageId::Cangjie if owner.is_some() => {
                    let receiver = before
                        .strip_suffix("::")
                        .or_else(|| before.strip_suffix('.'))
                        .and_then(|prefix| {
                            prefix
                                .rsplit(|c: char| !c.is_alphanumeric() && c != '_')
                                .next()
                        });
                    let within = scopes.iter().any(|r| r.contains(&hit.start()));
                    if !within && matches!(receiver, Some("self" | "this" | "Self")) {
                        continue;
                    }
                    receiver == owner
                        || within && matches!(receiver, Some("self" | "this" | "Self"))
                }
                LanguageId::Rust | LanguageId::Cangjie => {
                    head == "impl"
                        || after.starts_with("::")
                        || after.starts_with('{')
                        || after.starts_with('(') && !before.ends_with('.')
                        || before.ends_with(':')
                        || before.ends_with("->")
                }
                _ => false,
            };
            if safe {
                if graph
                    .sites
                    .iter()
                    .any(|s| s.file == *file && s.span == hit.range() && s.key != *key)
                {
                    return Err(invalid("Ambiguous native use"));
                }
                add(edits, file, &hit.range(), name);
            } else if after.starts_with('(') && head != "napi_value" && !before.ends_with('.') {
                return Err(invalid(format!(
                    "Resolve an ambiguous native reference in {}",
                    file.display()
                )));
            }
        }
    }
    Ok(())
}

impl LspManager {
    pub(crate) fn native_rename(
        &self,
        path: &Path,
        text: &str,
        pos: TextPosition,
        new_name: &str,
    ) -> CoreResult<Option<WorkspaceEdit>> {
        let Some((graph, _, keys)) = self.native_selection(path, text, pos, true) else {
            return Ok(None);
        };
        if graph.incomplete {
            return Err(invalid("Some project sources were unavailable for rename"));
        }
        if !identifier(new_name) {
            return Err(invalid("Enter a valid cross-language identifier"));
        }
        if keys.len() != 1 {
            return Err(invalid(
                "This callback has multiple public names; select a declaration or registration instead",
            ));
        }
        let key = keys.first().unwrap();
        let old = key.leaf();
        if old == new_name {
            return Err(invalid("The public name is unchanged"));
        }
        if old == "constructor" {
            return Err(invalid("Rename the class instead of its constructor"));
        }
        let next = key.public.rsplit_once('.').map_or_else(
            || new_name.to_owned(),
            |(owner, _)| format!("{owner}.{new_name}"),
        );
        if graph
            .sites
            .iter()
            .any(|s| s.origin() && s.key.module == key.module && s.key.public == next)
        {
            return Err(invalid(format!("An export named {next} already exists")));
        }
        let selected = graph
            .sites
            .iter()
            .filter(|s| s.key == *key)
            .collect::<Vec<_>>();
        let mut origins = HashMap::<LanguageId, usize>::new();
        for site in selected.iter().filter(|s| s.kind == Kind::Body) {
            if let Some(lang) = LanguageId::builtin(&site.file) {
                *origins.entry(lang).or_default() += 1;
            }
        }
        if origins.values().any(|n| *n > 1) {
            return Err(invalid(
                "More than one implementation in a language matches the export",
            ));
        }
        let mut edits = Edits::new();
        let mut bodies = Vec::new();
        for site in selected {
            let source = &graph.docs[&site.file];
            let token = &source[site.span.clone()];
            match site.kind {
                Kind::Alias => continue,
                Kind::Body | Kind::Callback => {
                    if site.kind == Kind::Body
                        && graph
                            .sites
                            .iter()
                            .any(|s| s.file == site.file && s.span == site.span && s.key != *key)
                    {
                        continue;
                    }
                    // A shared callback or an explicit native alias has its own
                    // private name. Changing that implementation is unnecessary.
                    if site.kind == Kind::Callback
                        && !graph.sites.iter().any(|s| {
                            s.key == *key
                                && s.kind == Kind::Body
                                && graph.docs[&s.file][s.span.clone()] == *token
                                && !graph.sites.iter().any(|other| {
                                    other.file == s.file
                                        && other.span == s.span
                                        && other.key != *key
                                })
                        })
                    {
                        continue;
                    }
                    let lang = LanguageId::builtin(&site.file)
                        .ok_or_else(|| invalid("Unknown native language"))?;
                    if let Some(replacement) = implementation(lang, old, token, new_name) {
                        add(&mut edits, &site.file, &site.span, &replacement);
                        if site.kind == Kind::Body {
                            bodies.push((site, token, replacement));
                        }
                    } else if site.kind == Kind::Body
                        && lang != LanguageId::Cpp
                        && !graph.sites.iter().any(|s| {
                            s.kind == Kind::Registration && s.key == *key && s.file == site.file
                        })
                    {
                        return Err(invalid("Cannot infer a safe native identifier"));
                    }
                }
                Kind::Import | Kind::Declaration | Kind::Registration | Kind::Call => {
                    if token != old {
                        continue;
                    }
                    if site.kind == Kind::Import {
                        let info = crate::oxc_engine::index::FileSummary::parse(&site.file, source);
                        if info.imports.iter().any(|i| i.local == new_name)
                            || info.declarations.iter().any(|i| i.name == new_name)
                        {
                            return Err(invalid(format!(
                                "Conflicting binding in {}",
                                site.file.display()
                            )));
                        }
                    }
                    if site.kind == Kind::Declaration && !key.public.contains('.') {
                        let pos = range_of(source, &site.span).start;
                        for usage in
                            crate::oxc_engine::references_local(&site.file, source, pos, false, &[])
                        {
                            let bytes = TextRange::byte_ranges(source, [usage.range])?;
                            if &source[bytes[0].clone()] == old {
                                add(&mut edits, &site.file, &bytes[0], new_name)
                            }
                        }
                    }
                    add(&mut edits, &site.file, &site.span, new_name);
                }
            }
        }
        for (site, token, replacement) in bodies {
            native_uses(&graph, key, &mut edits, site, token, &replacement)?;
        }
        if edits.is_empty() {
            return Err(invalid("No safely editable public name"));
        }
        let mut file_edits = Vec::new();
        for (file, spans) in edits {
            let src = &graph.docs[&file];
            let edits = spans
                .into_iter()
                .map(|((a, b), new_text)| TextEdit {
                    range: range_of(src, &(a..b)),
                    new_text,
                })
                .collect();
            file_edits.push(FileEdit { file, edits });
        }
        Ok(Some(WorkspaceEdit {
            file_edits,
            snapshot: None,
        }))
    }
}
