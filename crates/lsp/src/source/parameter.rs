//! Introduce Parameter Object for ArkTS / TypeScript methods.
use super::*;
use std::collections::BTreeSet;

fn valid_ident(name: &str) -> bool {
    let mut chars = name.chars();
    chars.next().is_some_and(|c| c.is_alphabetic() || c == '_')
        && chars.all(|c| c.is_alphanumeric() || c == '_')
}

fn capitalize(text: &str) -> String {
    let mut chars = text.chars();
    match chars.next() {
        Some(first) => format!("{}{}", first.to_uppercase(), chars.as_str()),
        None => String::new(),
    }
}

fn decapitalize(text: &str) -> String {
    let mut chars = text.chars();
    match chars.next() {
        Some(first) => format!("{}{}", first.to_lowercase(), chars.as_str()),
        None => String::new(),
    }
}

fn split_params(raw: &str) -> Vec<(Range<usize>, String)> {
    let mut out = Vec::new();
    let mut depth = 0i32;
    let mut start = 0usize;
    let mut in_string: Option<char> = None;
    let mut escaped = false;
    for (idx, ch) in raw.char_indices() {
        if let Some(quote) = in_string {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == quote {
                in_string = None;
            }
            continue;
        }
        match ch {
            '\'' | '"' | '`' => in_string = Some(ch),
            '(' | '[' | '{' | '<' => depth += 1,
            ')' | ']' | '}' | '>' => depth -= 1,
            ',' if depth == 0 => {
                out.push((start..idx, raw[start..idx].to_owned()));
                start = idx + ch.len_utf8();
            }
            _ => {}
        }
    }
    if start < raw.len() {
        out.push((start..raw.len(), raw[start..].to_owned()));
    }
    out
}

struct Param {
    name: String,
    ty: String,
    optional: bool,
}

fn parse_param(raw: &str) -> CoreResult<Param> {
    let text = raw.trim();
    if text.is_empty() {
        return Err(invalid("Empty parameter"));
    }
    let cleaned = text
        .trim_start_matches("public ")
        .trim_start_matches("private ")
        .trim_start_matches("protected ")
        .trim_start_matches("readonly ")
        .trim_start_matches("...")
        .trim();
    let (head, tail) = match cleaned.split_once(':') {
        Some((head, tail)) => (head.trim(), tail.trim()),
        None => return Err(invalid("Give every parameter an explicit type")),
    };
    let optional = head.ends_with('?');
    let name = head.trim_end_matches('?').trim();
    if !valid_ident(name) {
        return Err(invalid("Parameters must use simple identifier names"));
    }
    let ty = tail
        .split('=')
        .next()
        .unwrap_or_default()
        .trim()
        .trim_end_matches(';')
        .trim();
    if ty.is_empty() {
        return Err(invalid("Give every parameter an explicit type"));
    }
    Ok(Param {
        name: name.to_owned(),
        ty: ty.to_owned(),
        optional,
    })
}

/// Replace identifier references inside a method body with `object.name`.
fn rewrite_refs(body: &str, params: &[Param], object: &str) -> String {
    let names: BTreeSet<&str> = params.iter().map(|p| p.name.as_str()).collect();
    let mut out = String::with_capacity(body.len());
    let chars: Vec<char> = body.chars().collect();
    let mut i = 0;
    let mut in_string: Option<char> = None;
    let mut escaped = false;
    let mut line_comment = false;
    let mut block_comment = false;
    let mut previous_significant: Option<char> = None;
    while i < chars.len() {
        let ch = chars[i];
        if line_comment {
            out.push(ch);
            if ch == '\n' {
                line_comment = false;
                previous_significant = Some('\n');
            }
            i += 1;
            continue;
        }
        if block_comment {
            out.push(ch);
            if ch == '*' && chars.get(i + 1) == Some(&'/') {
                out.push('/');
                i += 1;
                block_comment = false;
            }
            i += 1;
            continue;
        }
        if let Some(quote) = in_string {
            out.push(ch);
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == quote {
                in_string = None;
            }
            i += 1;
            continue;
        }
        if ch == '/' && chars.get(i + 1) == Some(&'/') {
            line_comment = true;
            out.push(ch);
            i += 1;
            continue;
        }
        if ch == '/' && chars.get(i + 1) == Some(&'*') {
            block_comment = true;
            out.push(ch);
            out.push('*');
            i += 2;
            continue;
        }
        if matches!(ch, '\'' | '"' | '`') {
            in_string = Some(ch);
            out.push(ch);
            previous_significant = Some(ch);
            i += 1;
            continue;
        }
        if ch.is_alphabetic() || ch == '_' || ch == '$' {
            let start = i;
            while i < chars.len()
                && (chars[i].is_alphanumeric() || chars[i] == '_' || chars[i] == '$')
            {
                i += 1;
            }
            let word: String = chars[start..i].iter().collect();
            let next_significant = chars[i..].iter().find(|c| !c.is_whitespace()).copied();
            let member = previous_significant == Some('.');
            let key = next_significant == Some(':');
            if names.contains(word.as_str()) && !member && !key {
                out.push_str(object);
                out.push('.');
                out.push_str(&word);
            } else {
                out.push_str(&word);
            }
            previous_significant = Some('a');
            continue;
        }
        if !ch.is_whitespace() {
            previous_significant = Some(ch);
        }
        out.push(ch);
        i += 1;
    }
    out
}

pub(crate) fn introduce(
    file: &Path,
    text: &str,
    sel_start: usize,
    name: &str,
) -> CoreResult<String> {
    let model = Model::parse(file, text);
    let method = model
        .method(sel_start)
        .ok_or_else(|| invalid("Place the caret inside a method or function"))?;
    let body = method
        .body
        .clone()
        .ok_or_else(|| invalid("The declaration has no body"))?;
    let raw = &text[method.name.end..body.start];
    let open = raw.find('(').ok_or_else(|| invalid("No parameter list"))?;
    let open_at = method.name.end + open;
    let mut depth = 0i32;
    let mut close_at = None;
    for (idx, ch) in text[open_at..].char_indices() {
        match ch {
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    close_at = Some(open_at + idx);
                    break;
                }
            }
            _ => {}
        }
    }
    let close_at = close_at.ok_or_else(|| invalid("Unclosed parameter list"))?;
    if close_at > body.start {
        return Err(invalid("Invalid parameter list"));
    }
    let list = split_params(&text[open_at + 1..close_at]);
    let params: Vec<Param> = list
        .iter()
        .filter(|(_, raw)| !raw.trim().is_empty())
        .map(|(_, raw)| parse_param(raw))
        .collect::<CoreResult<Vec<_>>>()?;
    if params.len() < 2 {
        return Err(invalid("Select at least two parameters"));
    }
    let base = if name.trim().is_empty() {
        "params"
    } else {
        name.trim()
    };
    let variable = decapitalize(base);
    if !valid_ident(&variable) {
        return Err(invalid("Enter a valid parameter object name"));
    }
    let type_name = capitalize(&variable);
    let mut fields = Vec::new();
    for param in &params {
        fields.push(format!(
            "  {}{}: {};",
            param.name,
            if param.optional { "?" } else { "" },
            param.ty
        ));
    }
    let iface = format!("interface {type_name} {{\n{}\n}}\n\n", fields.join("\n"));
    let new_params = format!("{variable}: {type_name}");
    let new_body = rewrite_refs(&text[body.clone()], &params, &variable);
    // Apply the later body replacement first so parameter offsets remain valid.
    let mut after = text.to_owned();
    after.replace_range(body, &new_body);
    after.replace_range(open_at + 1..close_at, &new_params);
    after.insert_str(0, &iface);
    Ok(after)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn introduces_a_parameter_object_and_rewrites_body_references() {
        let text = "class A {\n  move(x: number, y: number): number {\n    return x + y;\n  }\n}\n";
        let at = text.find("move").unwrap();
        let out = introduce(Path::new("A.ets"), text, at, "position").unwrap();
        assert!(
            out.starts_with("interface Position {\n  x: number;\n  y: number;\n}\n\n"),
            "{out}"
        );
        assert!(out.contains("move(position: Position): number"), "{out}");
        assert!(out.contains("return position.x + position.y;"), "{out}");
    }

    #[test]
    fn keeps_property_accesses_and_rejects_untyped_or_single_parameters() {
        let text = "class A {\n  p: Point = new Point();\n  move(dx: number, target: Point) {\n    this.p.x = dx + target.y;\n  }\n}\n";
        let at = text.find("move").unwrap();
        let out = introduce(Path::new("A.ets"), text, at, "delta").unwrap();
        assert!(
            out.contains("this.p.x = delta.dx + delta.target.y;"),
            "{out}"
        );
        let bad = "class A { f(a, b) { return a + b; } }";
        assert!(introduce(Path::new("A.ets"), bad, bad.find("f").unwrap(), "p").is_err());
        let one = "class A { f(a: number) { return a; } }";
        assert!(introduce(Path::new("A.ets"), one, one.find("f").unwrap(), "p").is_err());
    }

    #[test]
    fn optional_parameters_preserve_their_marker() {
        let text = "function login(user: string, remember?: boolean) { return remember; }";
        let at = text.find("login").unwrap();
        let out = introduce(Path::new("A.ts"), text, at, "options").unwrap();
        assert!(out.contains("remember?: boolean;"), "{out}");
        assert!(out.contains("login(options: Options)"), "{out}");
        assert!(out.contains("return options.remember;"), "{out}");
    }
}
