//! Generate an ArkTSDoc comment for the declaration at the caret.
use super::*;

fn split_params(raw: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut depth = 0i32;
    let mut current = String::new();
    let mut in_string: Option<char> = None;
    let mut escaped = false;
    for ch in raw.chars() {
        if let Some(quote) = in_string {
            current.push(ch);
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
            '\'' | '"' | '`' => {
                in_string = Some(ch);
                current.push(ch);
            }
            '(' | '[' | '{' | '<' => {
                depth += 1;
                current.push(ch);
            }
            ')' | ']' | '}' | '>' => {
                depth -= 1;
                current.push(ch);
            }
            ',' if depth == 0 => {
                let trimmed = current.trim();
                if !trimmed.is_empty() {
                    out.push(trimmed.to_owned());
                }
                current.clear();
            }
            _ => current.push(ch),
        }
    }
    let trimmed = current.trim();
    if !trimmed.is_empty() {
        out.push(trimmed.to_owned());
    }
    out
}

struct DocTarget {
    name: String,
    params: Vec<(String, String)>,
    returns: Option<String>,
    insert_at: usize,
    indent: String,
}

fn line_start(text: &str, at: usize) -> usize {
    text[..at].rfind('\n').map_or(0, |i| i + 1)
}

/// Move above decorators so the doc documents the declaration itself.
fn declaration_start(text: &str, at: usize) -> (usize, String) {
    let mut start = line_start(text, at);
    loop {
        if start == 0 {
            break;
        }
        let previous_end = start - 1;
        let previous_start = text[..previous_end].rfind('\n').map_or(0, |i| i + 1);
        let line = text[previous_start..previous_end].trim();
        if line.starts_with('@') && !line.starts_with("@param") {
            start = previous_start;
            continue;
        }
        break;
    }
    let indent = text[start..]
        .chars()
        .take_while(|c| *c == ' ' || *c == '\t')
        .collect::<String>();
    (start, indent)
}

fn documented(text: &str, insert_at: usize) -> bool {
    text[..insert_at].trim_end().ends_with("*/")
}

fn method_params(
    text: &str,
    method: &Method,
    sig_end: usize,
) -> (Vec<(String, String)>, Option<String>) {
    let raw = &text[method.name.end..sig_end];
    let Some(open) = raw.find('(') else {
        return (Vec::new(), None);
    };
    let mut depth = 0i32;
    let mut close = None;
    for (idx, ch) in raw[open..].char_indices() {
        match ch {
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    close = Some(open + idx);
                    break;
                }
            }
            _ => {}
        }
    }
    let Some(close) = close else {
        return (Vec::new(), None);
    };
    let mut params = Vec::new();
    for part in split_params(&raw[open + 1..close]) {
        let part = part.trim();
        if part.is_empty() {
            continue;
        }
        let cleaned = part
            .trim_start_matches("public ")
            .trim_start_matches("private ")
            .trim_start_matches("protected ")
            .trim_start_matches("readonly ")
            .trim_start_matches("...")
            .trim();
        let (head, ty) = match cleaned.split_once(':') {
            Some((head, ty)) => (head.trim(), ty.trim()),
            None => (cleaned, ""),
        };
        let name = head
            .split('=')
            .next()
            .unwrap_or_default()
            .trim()
            .trim_end_matches('?')
            .trim();
        if name.is_empty() {
            continue;
        }
        params.push((name.to_owned(), ty.trim_end_matches(';').trim().to_owned()));
    }
    let after = raw[close + 1..].trim();
    let returns = after
        .strip_prefix(':')
        .map(|rest| {
            rest.trim()
                .split(['{', ';'])
                .next()
                .unwrap_or_default()
                .trim()
        })
        .filter(|s| !s.is_empty() && *s != "void")
        .map(str::to_owned);
    (params, returns)
}

fn target_at(file: &Path, text: &str, at: usize, model: &Model) -> CoreResult<DocTarget> {
    let _ = file;
    if let Some(method) = model.method(at) {
        let end = method
            .body
            .clone()
            .map_or(method.full.end, |body| body.start);
        let (params, returns) = method_params(text, method, end);
        let (insert_at, indent) = declaration_start(text, method.full.start);
        return Ok(DocTarget {
            name: text[method.name.clone()].to_owned(),
            params,
            returns,
            insert_at,
            indent,
        });
    }
    if let Some(field) = model.fields.iter().find(|field| contains(&field.full, at)) {
        let (insert_at, indent) = declaration_start(text, field.full.start);
        return Ok(DocTarget {
            name: text[field.name.clone()].to_owned(),
            params: Vec::new(),
            returns: None,
            insert_at,
            indent,
        });
    }
    if let Some(ty) = model
        .types
        .iter()
        .find(|ty| ty.name.start <= at && at <= ty.body.start)
    {
        let (insert_at, indent) = declaration_start(text, ty.name.start);
        return Ok(DocTarget {
            name: text[ty.name.clone()].to_owned(),
            params: Vec::new(),
            returns: None,
            insert_at,
            indent,
        });
    }
    Err(invalid(
        "Place the caret on a class, interface, method or property",
    ))
}

pub(crate) fn generate(file: &Path, text: &str, at: usize) -> CoreResult<String> {
    let model = Model::parse(file, text);
    let target = target_at(file, text, at, &model)?;
    if documented(text, target.insert_at) {
        return Err(invalid("The declaration is already documented"));
    }
    let indent = target.indent;
    let mut comment = format!("{indent}/**\n{indent} * {}\n", target.name);
    for (name, ty) in &target.params {
        if ty.is_empty() {
            comment.push_str(&format!("{indent} * @param {name}\n"));
        } else {
            comment.push_str(&format!("{indent} * @param {name} {ty}\n"));
        }
    }
    if let Some(returns) = &target.returns {
        comment.push_str(&format!("{indent} * @returns {returns}\n"));
    }
    comment.push_str(&format!("{indent} */\n"));
    let mut after = text.to_owned();
    after.insert_str(target.insert_at, &comment);
    Ok(after)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generates_arktsdoc_with_params_and_return_type() {
        let text = "class A {\n  add(a: number, b: number): number {\n    return a + b;\n  }\n}\n";
        let at = text.find("add").unwrap();
        let out = generate(Path::new("A.ets"), text, at).unwrap();
        assert!(
            out.contains(
                "/**\n   * add\n   * @param a number\n   * @param b number\n   * @returns number\n   */"
            ),
            "{out}"
        );
        assert_eq!(out.matches("/**").count(), 1);
        let again = out.find("add").unwrap();
        assert!(generate(Path::new("A.ets"), &out, again).is_err());
    }

    #[test]
    fn documents_components_below_decorators_and_properties() {
        let text = "@Component\nstruct Card {\n  title: string = ''\n  build() {}\n}\n";
        let out = generate(Path::new("Card.ets"), text, text.find("Card").unwrap()).unwrap();
        assert!(out.starts_with("/**\n * Card\n */\n@Component"), "{out}");
        let out = generate(Path::new("Card.ets"), text, text.find("title").unwrap()).unwrap();
        assert!(out.contains("  /**\n   * title\n   */\n  title:"), "{out}");
    }
}
