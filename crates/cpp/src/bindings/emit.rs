use super::*;
mod typed;

static ARRAY: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\bnapi_property_descriptor\s+(\w+)\s*\[\s*\]\s*=\s*\{").unwrap());
static INIT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?m)^[\t ]*(?:extern\s+[" C]+\s*)?(?:static\s+)?napi_value\s+\w+\s*\(\s*napi_env\s+(\w+)\s*,\s*napi_value\s+(\w+)\s*\)\s*\{"#).unwrap()
});
static CLASS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"\bnapi_define_class\s*\(\s*[^,]+,\s*"([A-Za-z_$][\w$]*)"\s*,\s*[^,]+,\s*[^,]+,\s*[^,]+,\s*([^,]+),\s*(\w+)\s*,"#).unwrap()
});
static GLOBAL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\bnapi_define_properties\s*\([^,]+,[^,]+,\s*([^,]+),\s*(\w+)\s*\)").unwrap()
});

fn closing(src: &str, start: usize) -> CoreResult<usize> {
    let mut depth = 1;
    src[start..]
        .bytes()
        .position(|b| {
            match b {
                b'{' => depth += 1,
                b'}' => depth -= 1,
                _ => {}
            }
            depth == 0
        })
        .map(|n| n + start)
        .ok_or_else(|| invalid("unclosed registration block"))
}

type Patch = (std::ops::Range<usize>, String);

fn extend_descriptors(
    src: &str,
    code: &str,
    owner: Option<&str>,
    rows: &[String],
    edits: &mut Vec<Patch>,
) -> CoreResult<()> {
    let clean = mask(src, false);
    let mut matches = if let Some(class) = owner {
        CLASS
            .captures_iter(&clean)
            .filter(|c| &c[1] == class && code.as_bytes()[c.get(0).unwrap().start()] != b' ')
            .map(|c| (c.get(2).unwrap(), c.get(3).unwrap()))
            .collect::<Vec<_>>()
    } else {
        GLOBAL
            .captures_iter(code)
            .map(|c| (c.get(1).unwrap(), c.get(2).unwrap()))
            .collect::<Vec<_>>()
    };
    if matches.len() != 1 {
        return Err(invalid("expected a single matching registration table"));
    }
    let (count, name) = matches.remove(0);
    let nl = eol(src);
    let lines = rows.join(&format!("{nl}        "));
    if let Some(owner) = owner
        && count.as_str().trim() == "0"
        && matches!(name.as_str(), "nullptr" | "NULL" | "0")
    {
        let array = format!("NAPI_{owner}_properties");
        if code.contains(&array) {
            return Err(invalid("descriptor name already exists"));
        }
        let call = code[..count.start()]
            .rfind("napi_define_class")
            .ok_or_else(|| invalid("missing class registration"))?;
        let at = code[..call].rfind('\n').map_or(0, |n| n + 1);
        if !matches!(code[at..call].trim(), "" | "if (" | "if(") {
            return Err(invalid(
                "an inline class registration needs a separate descriptor array",
            ));
        }
        edits.push((
            at..at,
            format!(
                "    napi_property_descriptor {array}[] = {{{nl}        {lines}{nl}    }};{nl}"
            ),
        ));
        edits.push((
            count.start()..name.end(),
            format!("sizeof({array}) / sizeof({array}[0]), {array}"),
        ));
        return Ok(());
    }
    let head = ARRAY
        .captures_iter(&code[..count.start()])
        .filter(|c| &c[1] == name.as_str())
        .last()
        .ok_or_else(|| invalid("expected a descriptor array"))?
        .get(0)
        .unwrap();
    let end = closing(code, head.end())?;
    let body = &code[head.end()..end];
    let insert = head.end() + body.trim_end().len();
    if let Ok(n) = count.as_str().trim().parse::<usize>() {
        let total = n
            .checked_add(rows.len())
            .ok_or_else(|| invalid("invalid descriptor count"))?;
        edits.push((count.range(), total.to_string()));
    } else if !(count.as_str().contains(name.as_str())
        && (count.as_str().contains("sizeof") || count.as_str().contains("size(")))
    {
        return Err(invalid("cannot safely adjust a computed descriptor count"));
    }
    let comma = if !body.trim().is_empty() && !body.trim_end().ends_with(',') {
        ","
    } else {
        ""
    };
    let end = if src[insert..end].contains('\n') {
        String::new()
    } else {
        format!("{nl}    ")
    };
    edits.push((insert..insert, format!("{comma}{nl}        {lines}{end}")));
    Ok(())
}

pub(super) fn native(
    src: &str,
    ts: &str,
    missing: &[&symbols::Item],
) -> CoreResult<(String, TextPosition)> {
    let code = mask(src, true);
    let mut initializers = INIT.captures_iter(&code);
    let init = initializers
        .next()
        .ok_or_else(|| invalid("choose a module initializer"))?;
    if initializers.next().is_some() {
        return Err(invalid("multiple module initializers"));
    }
    let head = init.get(0).unwrap();
    closing(&code, head.end())?;
    let env = &init[1];
    let exports = &init[2];
    let nl = eol(src);
    let signatures = symbols::declaration_signatures(ts);
    let mut functions = String::new();
    let mut rows = BTreeMap::<Option<&str>, Vec<String>>::new();
    let mut classes = BTreeMap::new();
    let mut names = BTreeSet::new();
    for &item in missing {
        let key = item.export.name.as_str();
        let (owner, name) = key
            .split_once('.')
            .map_or((None, key), |(a, b)| (Some(a), b));
        if !key
            .bytes()
            .all(|b| b == b'_' || b.is_ascii_alphanumeric() || b == b'.')
        {
            return Err(invalid("invalid callback name"));
        }
        let constructor = item.kind == ItemKind::Class;
        let callback = if constructor {
            format!("NAPI_{name}_constructor")
        } else if let Some(parent) = owner {
            format!("NAPI_{parent}_{name}")
        } else {
            format!("NAPI_Global_{name}")
        };
        if !names.insert(callback.clone())
            || code
                .split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
                .any(|word| word == callback)
        {
            return Err(invalid("callback name is already in use"));
        }
        let target = if constructor {
            format!("{key}.constructor")
        } else {
            key.into()
        };
        let mut candidates = signatures.iter().filter(|s| s.name == target);
        let sig = candidates.next();
        if candidates.next().is_some() {
            return Err(invalid(
                "a single stub cannot represent overloaded declarations",
            ));
        }
        if sig.is_none() && !constructor {
            return Err(invalid("missing callback signature"));
        }
        functions.push_str(&typed::callback(&callback, ts, sig, constructor)?);
        if constructor {
            classes.insert(name, callback);
        } else {
            let attributes = if item.is_static {
                "napi_static"
            } else {
                "napi_default"
            };
            rows.entry(owner).or_default().push(format!("{{\"{name}\", nullptr, {callback}, nullptr, nullptr, nullptr, {attributes}, nullptr}},"));
        }
    }
    if functions.contains("std::vector<") && !code.contains("#include <vector>") {
        functions.insert_str(0, "#include <vector>\n\n");
    }
    let mut edits = Vec::new();
    let mut registration = String::new();
    for (class, ctor) in classes {
        let values = rows.remove(&Some(class)).unwrap_or_default();
        let (array, count) = if values.is_empty() {
            ("nullptr".into(), "0".into())
        } else {
            let array = format!("NAPI_{class}_properties");
            if code.contains(&array) {
                return Err(invalid("descriptor name already exists"));
            }
            registration.push_str(&format!(
                "    napi_property_descriptor {array}[] = {{\n        {}\n    }};\n",
                values.join("\n        ")
            ));
            let count = format!("sizeof({array}) / sizeof({array}[0])");
            (array, count)
        };
        let local = format!("NAPI_{class}_value");
        if code.contains(&local) {
            return Err(invalid("class binding name already exists"));
        }
        registration.push_str(&format!("    napi_value {local} = nullptr;\n    if (napi_define_class({env}, \"{class}\", NAPI_AUTO_LENGTH, {ctor}, nullptr, {count}, {array}, &{local}) != napi_ok ||\n        napi_set_named_property({env}, {exports}, \"{class}\", {local}) != napi_ok) {{\n        return nullptr;\n    }}\n"));
    }
    if GLOBAL.find(&code).is_none()
        && let Some(globals) = rows.remove(&None)
    {
        if code.contains("napi_define_properties") || code.contains("napi_global_descriptors") {
            return Err(invalid("cannot safely extend the existing registration"));
        }
        registration.push_str(&format!(
            "    napi_property_descriptor napi_global_descriptors[] = {{
        {}
    }};
    if (napi_define_properties({env}, {exports}, sizeof(napi_global_descriptors) / sizeof(napi_global_descriptors[0]), napi_global_descriptors) != napi_ok) {{
        return nullptr;
    }}
",
            globals.join("\n        ")
        ));
    }
    if !registration.is_empty() {
        edits.push((
            head.end()..head.end(),
            format!("\n{registration}").replace('\n', nl),
        ))
    }
    for (owner, lines) in rows {
        extend_descriptors(src, &code, owner, &lines, &mut edits)?;
    }
    edits.sort_by_key(|(span, _)| span.start);
    let mut out = src.to_owned();
    for (span, value) in edits.into_iter().rev() {
        out.replace_range(span, &value)
    }
    let functions = functions.replace('\n', nl);
    let first = functions
        .find(&format!("{{{nl}    "))
        .ok_or_else(|| invalid("empty callback"))?
        + 1
        + nl.len()
        + 4;
    // File-scope descriptors need the new callback declared before the array.
    let at = ARRAY.find(&code[..head.start()]).map_or(head.start(), |m| {
        code[..m.start()].rfind('\n').map_or(0, |i| i + 1)
    });
    out.insert_str(at, &functions);
    let pos = cursor(&out, at + first);
    Ok((out, pos))
}

pub(super) fn declaration(
    src: &str,
    missing: &[&CppBinding],
) -> CoreResult<(String, TextPosition)> {
    let items = symbols::declaration_items(src);
    let nl = eol(src);
    let mut append = String::new();
    let mut classes = BTreeMap::<String, Vec<String>>::new();
    for b in missing {
        let name = &b.item.export.name;
        let params = b
            .signature
            .ts_params
            .as_deref()
            .unwrap_or("...args: Object[]");
        let ret = b
            .signature
            .ts_return
            .as_deref()
            .unwrap_or("Object | undefined");
        match b.item.kind {
            ItemKind::Class => classes
                .entry(name.clone())
                .or_default()
                .insert(0, format!("  constructor({params});")),
            ItemKind::Method => {
                let (owner, key) = name
                    .split_once('.')
                    .ok_or_else(|| invalid("missing class"))?;
                let modifier = if b.item.is_static { "static " } else { "" };
                classes
                    .entry(owner.into())
                    .or_default()
                    .push(format!("  {modifier}{key}({params}): {ret};"));
            }
            ItemKind::Function => {
                append.push_str(&format!("export const {name}: ({params}) => {ret};{nl}"))
            }
            _ => return Err(invalid("unsupported native export")),
        }
    }
    let mut edits = Vec::new();
    for (owner, lines) in classes {
        let contents = lines.join(nl);
        if let Some(item) = items.iter().find(|v| v.export.name == owner) {
            if !matches!(item.kind, ItemKind::Class | ItemKind::Interface) {
                return Err(invalid("export already has a different kind"));
            }
            let at = item
                .body
                .as_ref()
                .ok_or_else(|| invalid("unclosed declaration"))?
                .end;
            edits.push((at, format!("{nl}{contents}{nl}")));
        } else {
            append.push_str(&format!("export class {owner} {{{nl}{contents}{nl}}}{nl}"));
        }
    }
    if !append.is_empty() {
        if !src.is_empty() && !src.ends_with('\n') {
            append.insert_str(0, nl)
        }
        edits.push((src.len(), append));
    }
    edits.sort_by_key(|(at, _)| *at);
    let mut out = src.to_owned();
    let first = edits[0].0;
    for (at, value) in edits.into_iter().rev() {
        out.insert_str(at, &value)
    }
    let pos = cursor(&out, first);
    Ok((out, pos))
}
