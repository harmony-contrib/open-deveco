//! Lossless source positions for the OHOS IDL and Taihe dialects. The editor
//! and the SDK projection consume the same declarations, including imports.
mod parser;

use std::ops::Range;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dialect {
    Idl,
    Taihe,
}

#[derive(Debug, Clone)]
pub struct Token<'a> {
    pub text: &'a str,
    pub range: Range<usize>,
    pub scope: &'static str,
}

#[derive(Debug)]
pub struct Import<'a> {
    pub module: String,
    /// Span of the module path, excluding the imported name and alias.
    pub module_range: Range<usize>,
    pub symbol: Option<Token<'a>>,
    pub alias: Token<'a>,
}

#[derive(Debug)]
pub enum Type<'a> {
    Named(String, Range<usize>, Vec<Type<'a>>),
    Callback(Vec<(Token<'a>, Type<'a>)>, Box<Type<'a>>),
}

#[derive(Debug)]
pub struct Declaration<'a> {
    pub name: Token<'a>,
    pub kind: &'static str,
    pub range: Range<usize>,
    pub members: Vec<Declaration<'a>>,
    pub parameters: Vec<(Token<'a>, Type<'a>)>,
    pub ty: Option<Type<'a>>,
    pub bases: Vec<Type<'a>>,
    pub value: Option<String>,
    pub attributes: Vec<&'a str>,
}

impl<'a> Declaration<'a> {
    fn new(name: Token<'a>, kind: &'static str, start: usize) -> Self {
        Self {
            range: start..name.range.end,
            name,
            kind,
            members: vec![],
            parameters: vec![],
            bases: vec![],
            ty: None,
            value: None,
            attributes: vec![],
        }
    }
}

#[derive(Default, Debug)]
pub struct Schema<'a> {
    pub tokens: Vec<Token<'a>>,
    pub comments: Vec<Token<'a>>,
    pub brackets: Vec<(Range<usize>, Range<usize>)>,
    pub declarations: Vec<Declaration<'a>>,
    pub imports: Vec<Import<'a>>,
    pub errors: Vec<(Range<usize>, String)>,
}

impl<'a> Schema<'a> {
    pub fn parse(dialect: Dialect, text: &'a str) -> Self {
        let mut schema = Self::default();
        schema.scan(text);
        parser::parse(dialect, &mut schema);
        schema
    }

    pub fn items(&self) -> impl Iterator<Item = (&Declaration<'a>, Option<&Declaration<'a>>)> {
        self.declarations.iter().flat_map(|d| {
            std::iter::once((d, None)).chain(d.members.iter().map(move |m| (m, Some(d))))
        })
    }

    fn scan(&mut self, text: &'a str) {
        let mut i = 0;
        let mut stack = Vec::new();
        while i < text.len() {
            let start = i;
            let tail = &text[start..];
            let ch = tail.chars().next().unwrap();
            i += ch.len_utf8();
            let scope = match ch {
                c if c.is_whitespace() => continue,
                '/' if tail.starts_with("//") => {
                    i = start + tail.find(['\r', '\n']).unwrap_or(tail.len());
                    "comment"
                }
                '/' if tail.starts_with("/*") => {
                    if let Some(n) = tail[2..].find("*/") {
                        i = start + n + 4;
                    } else {
                        i = text.len();
                        self.errors.push((start..i, "Unclosed comment".into()));
                    }
                    "comment"
                }
                '"' | '\'' => {
                    let mut quoted = true;
                    let mut escaped = false;
                    for c in text[i..].chars() {
                        if matches!(c, '\r' | '\n') {
                            break;
                        }
                        i += c.len_utf8();
                        if !escaped && c == ch {
                            quoted = false;
                            break;
                        }
                        escaped = c == '\\' && !escaped;
                    }
                    if quoted {
                        self.errors.push((start..i, "Unclosed string".into()));
                    }
                    "string"
                }
                c if c.is_ascii_digit() => {
                    i += text.as_bytes()[i..]
                        .iter()
                        .take_while(|b| b.is_ascii_alphanumeric() || **b == b'.')
                        .count();
                    "number"
                }
                c if c.is_alphabetic() || c == '_' => {
                    for c in text[i..]
                        .chars()
                        .take_while(|c| c.is_alphanumeric() || *c == '_')
                    {
                        i += c.len_utf8();
                    }
                    match &text[start..i] {
                        "from" | "use" | "as" | "function" | "enum" | "struct" | "union"
                        | "interface" | "extends" | "type" | "const" | "callback" | "in"
                        | "out" | "inout" | "oneway" | "sequenceable" | "parcelable"
                        | "package" | "namespace" | "import" => "keyword",
                        "true" | "false" | "null" | "undefined" => "constant.builtin",
                        "void" | "short" | "int" | "unsigned" | "long" | "float" | "double"
                        | "byte" | "char" | "String" | "string" | "boolean" | "bool" | "i8"
                        | "i16" | "i32" | "i64" | "u8" | "u16" | "u32" | "u64" | "f32" | "f64"
                        | "Array" | "Map" | "Vector" | "Optional" | "List" | "Set" | "Opaque"
                        | "Object" | "Promise" => "type.builtin",
                        _ if c.is_uppercase() => "type",
                        _ => "variable",
                    }
                }
                '(' | '[' | '{' | '<' => {
                    let close = match ch {
                        '(' => ')',
                        '[' => ']',
                        '{' => '}',
                        _ => '>',
                    };
                    stack.push((close, start..i));
                    "punctuation.bracket"
                }
                '=' | '-' if text[i..].starts_with('>') => {
                    i += 1;
                    "operator"
                }
                ')' | ']' | '}' | '>' => {
                    if let Some((close, open)) = stack.pop()
                        && close == ch
                    {
                        self.brackets.push((open, start..i));
                    } else {
                        self.errors.push((start..i, format!("Unexpected '{ch}'")));
                    }
                    "punctuation.bracket"
                }
                ';' | ':' | ',' | '.' => "punctuation.delimiter",
                _ => "operator",
            };
            let token = Token {
                text: &text[start..i],
                range: start..i,
                scope,
            };
            if scope == "comment" {
                self.comments.push(token);
            } else {
                self.tokens.push(token);
            }
        }
        for (close, open) in stack {
            self.errors.push((open, format!("Expected '{close}'")));
        }
    }
}
