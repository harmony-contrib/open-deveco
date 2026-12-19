//! Edit a validated JSON5 document in place. Keep original byte ranges for
//! untouched values (including unknown Hvigor options), comments and trivia.
use std::ops::Range;
use std::sync::LazyLock;

use regex::Regex;
use serde_json::Value;

type EditResult<T> = Result<T, &'static str>;

static TOKEN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
    r#"(?s)//[^\r\n\x{2028}\x{2029}]*|/\*.*?\*/|"(?:\\.|[^"\\])*"|'(?:\\.|[^'\\])*'|[{}\[\],:]|[^\s{}\[\],:/"'\x{feff}]+"#
).unwrap()
});

struct Editor<'a> {
    input: &'a str,
    tokens: Vec<Range<usize>>,
    index: usize,
    changes: Vec<(Range<usize>, String)>,
}

impl<'a> Editor<'a> {
    fn peek(&self) -> &'a str {
        self.tokens
            .get(self.index)
            .map_or("", |range| &self.input[range.clone()])
    }

    fn offset(&self) -> usize {
        self.tokens
            .get(self.index)
            .map_or(self.input.len(), |t| t.start)
    }

    fn consume(&mut self, expected: &str) -> EditResult<()> {
        if self.peek() != expected {
            return Err("Unexpected JSON5 token");
        }
        self.index += 1;
        Ok(())
    }

    fn skip(&mut self) -> EditResult<()> {
        let mut depth = 0;
        loop {
            match self.peek() {
                "{" | "[" => depth += 1,
                "}" | "]" if depth > 0 => depth -= 1,
                "" | "}" | "]" | "," | ":" if depth == 0 => {
                    return Err("Missing JSON5 value");
                }
                "" => return Err("Unclosed JSON5 value"),
                _ => {}
            }
            self.index += 1;
            if depth == 0 {
                return Ok(());
            }
        }
    }

    fn edit(&mut self, old: &Value, new: &Value) -> EditResult<()> {
        if old == new {
            return self.skip();
        }
        let mut add = Vec::new();
        let opening = self.offset();
        let close = match (old, new) {
            (Value::Object(before), Value::Object(after)) => {
                self.consume("{")?;
                while self.peek() != "}" {
                    let start = self.offset();
                    let key: String = if self.peek().starts_with(['\'', '"']) {
                        json5::from_str(self.peek()).map_err(|_| "Invalid JSON5 field")?
                    } else {
                        self.peek().into()
                    };
                    self.index += 1;
                    self.consume(":")?;
                    let original = before.get(&key).ok_or("Unknown JSON5 field encoding")?;
                    self.member(start, original, after.get(&key))?;
                }
                for (key, value) in after {
                    if !before.contains_key(key) {
                        add.push(format!("{}: {value:#}", Value::String(key.clone())))
                    }
                }
                "}"
            }
            // Appending also supports scalar entries such as page routes.
            (Value::Array(before), Value::Array(after)) if after.starts_with(before) => {
                self.consume("[")?;
                for v in before {
                    self.member(self.offset(), v, Some(v))?;
                }
                add.extend(after[before.len()..].iter().map(|v| format!("{v:#}")));
                "]"
            }
            // Skills, URIs and scalar lists have no unique name. Keep matching
            // neighbors in place when a row is removed, including their comments.
            (Value::Array(before), Value::Array(after)) => {
                self.consume("[")?;
                let removed = before.len().saturating_sub(after.len());
                let prefix = before.iter().zip(after).take_while(|(a, b)| a == b).count();
                let contiguous = removed > 0 && before[prefix + removed..] == after[prefix..];
                let mut next = after.iter();
                for (i, value) in before.iter().enumerate() {
                    let deleted = if contiguous {
                        (prefix..prefix + removed).contains(&i)
                    } else {
                        // Keep stable anchors for non-contiguous named removals.
                        removed > 0
                            && before.len() - i > next.len()
                            && value
                                .get("name")
                                .and_then(Value::as_str)
                                .is_some_and(|name| !after.iter().any(|row| row["name"] == name))
                    };
                    self.member(
                        self.offset(),
                        value,
                        if deleted { None } else { next.next() },
                    )?;
                }
                add.extend(next.map(|v| format!("{v:#}")));
                "]"
            }
            _ => {
                let start = self.offset();
                self.skip()?;
                self.changes
                    .push((start..self.tokens[self.index - 1].end, new.to_string()));
                return Ok(());
            }
        };
        if add.is_empty()
            && self.index > 0
            && &self.input[self.tokens[self.index - 1].clone()] != ","
            && let Some(last) = self.tokens[..self.index].iter().rev().find(|t| {
                !self
                    .changes
                    .iter()
                    .any(|(span, s)| s.is_empty() && span.contains(&t.start))
            })
            && &self.input[last.clone()] == ","
        {
            // Removing the final member must not turn strict JSON into JSON5.
            self.changes.push((last.clone(), String::new()));
        }
        if !add.is_empty() {
            // Insert before the closing token. Deleted members
            // may include their following comma, so use the last live token.
            let prev = self.tokens[..self.index]
                .iter()
                .rev()
                .find(|t| {
                    !self
                        .changes
                        .iter()
                        .any(|(span, s)| s.is_empty() && span.contains(&t.start))
                })
                .unwrap();
            let at = self.offset();
            let last = &self.input[prev.clone()];
            // Keep a comma next to its value, before any trailing // comment.
            if !matches!(last, "[" | "{" | ",") {
                self.changes.push((prev.end..prev.end, ",".into()));
            }
            let line = self.input[..at].rsplit('\n').next().unwrap_or_default();
            let multiline =
                self.input[opening..at].contains('\n') || add.iter().any(|s| s.contains('\n'));
            let inserted = if multiline {
                let eol = if self.input.contains("\r\n") {
                    "\r\n"
                } else {
                    "\n"
                };
                let indent = line
                    .chars()
                    .take_while(|c| c.is_whitespace())
                    .collect::<String>();
                let unit = if indent.contains('\t') { "\t" } else { "  " };
                let next = format!("{eol}{indent}{unit}");
                let prefix = if line.trim().is_empty() {
                    unit
                } else {
                    next.as_str()
                };
                let body = add.join(",\n").replace('\n', &next);
                format!("{prefix}{body}{eol}{indent}")
            } else {
                let space = if matches!(last, "[" | "{") { "" } else { " " };
                format!("{space}{}", add.join(", "))
            };
            self.changes.push((at..at, inserted));
        }
        self.consume(close)
    }

    fn member(&mut self, start: usize, old: &Value, new: Option<&Value>) -> EditResult<()> {
        if let Some(new) = new {
            self.edit(old, new)?
        } else {
            self.skip()?
        }
        if self.peek() == "," {
            self.index += 1
        }
        if new.is_none() {
            self.changes
                .push((start..self.tokens[self.index - 1].end, String::new()));
        }
        Ok(())
    }
}

/// Apply field edits, named list updates and array appends to a validated JSON5 source.
pub fn patch(input: &str, old: &Value, new: &Value) -> EditResult<String> {
    let mut editor = Editor {
        input,
        index: 0,
        changes: Vec::new(),
        tokens: TOKEN
            .find_iter(input)
            .filter(|t| !t.as_str().starts_with('/'))
            .map(|t| t.range())
            .collect(),
    };
    editor.edit(old, new)?;
    editor
        .changes
        .sort_by_key(|(span, _)| (span.start, span.end));
    let mut result = input.to_owned();
    for (span, replacement) in editor.changes.into_iter().rev() {
        result.replace_range(span, &replacement);
    }
    if json5::from_str::<Value>(&result).ok().as_ref() != Some(new) {
        return Err("Cannot safely update JSON5");
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn deleting_or_editing_anonymous_rows_keeps_strict_json_and_neighbor_comments() {
        let input = r#"{"skills":[{"actions":["a","b"]},{"actions":["c"]}],"keep":true}"#;
        let old: Value = serde_json::from_str(input).unwrap();
        let new = json!({"skills":[{"actions":["a"]}]});
        let out = patch(input, &old, &new).unwrap();
        assert_eq!(serde_json::from_str::<Value>(&out).unwrap(), new);
        let input = "{skills:[{actions:['a']}, /* stay */ {actions:['b']}, {actions:['c']}]}";
        let old: Value = json5::from_str(input).unwrap();
        let out = patch(
            input,
            &old,
            &json!({"skills":[{"actions":["b"]},{"actions":["c"]}]}),
        )
        .unwrap();
        assert!(out.contains("/* stay */ {actions:['b']}"));
    }

    #[test]
    fn appending_preserves_end_of_line_comments_and_indentation() {
        let input = "{\r\n  app: {\r\n    name: 'demo' // stay here\r\n  }\r\n}";
        let old = json5::from_str::<Value>(input).unwrap();
        let mut new = old.clone();
        new["app"]["signingConfigs"] = json!([]);
        let result = patch(input, &old, &new).unwrap();
        assert!(result.contains("name: 'demo', // stay here\r\n    \"signingConfigs\": []\r\n  }"));
    }
}
