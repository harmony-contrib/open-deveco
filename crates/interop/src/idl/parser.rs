use super::{Declaration, Dialect, Import, Schema, Token, Type};
use std::{collections::HashSet, ops::Range};

struct Parser<'s, 'a> {
    schema: &'s mut Schema<'a>,
    cursor: usize,
    dialect: Dialect,
}

pub(super) fn parse(dialect: Dialect, schema: &mut Schema<'_>) {
    let mut parser = Parser {
        schema,
        cursor: 0,
        dialect,
    };
    let mut names = HashSet::new();
    while !parser.peek().is_empty() {
        let start = parser.cursor;
        match parser.declaration() {
            Ok(Some(item)) => {
                if item.kind != "forward" && !names.insert(item.name.text) {
                    parser.schema.errors.push((
                        item.name.range.clone(),
                        format!("Duplicate declaration '{}'", item.name.text),
                    ));
                }
                parser.schema.declarations.push(item);
            }
            Ok(None) => {}
            Err(message) => {
                let tokens = &parser.schema.tokens;
                let at = tokens
                    .get(parser.cursor)
                    .unwrap_or_else(|| tokens.last().unwrap());
                parser.schema.errors.push((at.range.clone(), message));
                parser.cursor = parser.cursor.max(start + 1);
                while !matches!(
                    parser.peek(),
                    "" | "struct"
                        | "function"
                        | "enum"
                        | "interface"
                        | "union"
                        | "use"
                        | "from"
                        | ";"
                ) {
                    parser.cursor += 1;
                }
                parser.eat(";");
            }
        }
    }
}

impl<'a> Parser<'_, 'a> {
    fn peek(&self) -> &'a str {
        self.schema.tokens.get(self.cursor).map_or("", |t| t.text)
    }

    fn eat(&mut self, text: &str) -> bool {
        if self.peek() == text {
            self.cursor += 1;
            true
        } else {
            false
        }
    }

    fn need(&mut self, text: &str) -> Result<(), String> {
        if self.eat(text) {
            Ok(())
        } else {
            Err(format!("Expected '{text}'"))
        }
    }

    fn ident(&mut self, scope: &'static str) -> Result<Token<'a>, String> {
        if !self
            .peek()
            .starts_with(|c: char| c == '_' || c.is_alphabetic())
        {
            return Err("Expected identifier".into());
        }
        let token = &mut self.schema.tokens[self.cursor];
        if !scope.is_empty() {
            token.scope = scope;
        }
        self.cursor += 1;
        Ok(token.clone())
    }

    fn qualified(&mut self) -> Result<(String, Token<'a>, Range<usize>), String> {
        let mut token = self.ident("")?;
        let start = token.range.start;
        let mut path = token.text.to_owned();
        while self.eat(".") {
            token = self.ident("")?;
            path.push('.');
            path.push_str(token.text);
        }
        let span = start..token.range.end;
        Ok((path, token, span))
    }

    fn balanced(&mut self, open: &str, close: &str) -> Result<(), String> {
        self.need(open)?;
        let mut depth = 1;
        while depth > 0 {
            if self.eat(open) {
                depth += 1;
            } else if self.eat(close) {
                depth -= 1;
            } else if self.peek().is_empty() {
                return Err(format!("Expected '{close}'"));
            } else {
                self.cursor += 1;
            }
        }
        Ok(())
    }

    fn attributes(&mut self) -> Result<Vec<&'a str>, String> {
        let mut attrs = vec![];
        loop {
            if self.peek() == "[" && self.dialect == Dialect::Idl {
                self.balanced("[", "]")?;
            } else if self.eat("@") {
                self.eat("!");
                let name = self.ident("attribute")?;
                attrs.push(name.text);
                if self.peek() == "(" {
                    self.balanced("(", ")")?;
                }
            } else {
                break;
            }
        }
        Ok(attrs)
    }

    fn declaration(&mut self) -> Result<Option<Declaration<'a>>, String> {
        let start = self.schema.tokens[self.cursor].range.start;
        let attrs = self.attributes()?;
        if self.eat(";") || self.peek().is_empty() {
            return Ok(None);
        }
        if self.peek() == "use" || self.peek() == "from" {
            self.imports()?;
            return Ok(None);
        }
        if matches!(
            self.peek(),
            "package" | "namespace" | "import" | "sequenceable" | "parcelable"
        ) {
            self.cursor += 1;
            let (module, alias, module_range) = self.qualified()?;
            self.need(";")?;
            self.schema.imports.push(Import {
                module,
                module_range,
                symbol: None,
                alias,
            });
            return Ok(None);
        }
        self.eat("oneway");
        let kind = match self.peek() {
            "interface" => "interface",
            "struct" => "struct",
            "enum" => "enum",
            "union" => "union",
            "function" => "function",
            "type" => "type",
            "const" => "const",
            _ => return Err("Expected interface declaration".into()),
        };
        self.cursor += 1;
        let (_, mut name, _) = self.qualified()?;
        name.scope = if kind == "function" {
            "function"
        } else {
            "type"
        };
        self.schema.tokens[self.cursor - 1].scope = name.scope;
        let mut decl = Declaration::new(name, kind, start);
        decl.attributes = attrs;
        match kind {
            "function" => {
                self.signature(&mut decl)?;
            }
            "type" => {
                self.need("=")?;
                decl.ty = Some(self.ty(0)?);
                self.need(";")?;
            }
            "const" => {
                if self.eat(":") {
                    decl.ty = Some(self.ty(0)?);
                }
                self.need("=")?;
                decl.value = Some(self.literal()?);
                self.need(";")?;
            }
            _ if self.dialect == Dialect::Idl && self.eat(";") => decl.kind = "forward",
            _ => {
                if self.eat("extends") || self.eat(":") {
                    loop {
                        decl.bases.push(self.ty(0)?);
                        if !self.eat(",") {
                            break;
                        }
                    }
                }
                self.need("{")?;
                let mut fields = HashSet::new();
                while !self.eat("}") {
                    let member = self.member(kind)?;
                    if member.kind != "method" && !fields.insert(member.name.text) {
                        self.schema.errors.push((
                            member.name.range.clone(),
                            format!("Duplicate member '{}'", member.name.text),
                        ));
                    }
                    decl.members.push(member);
                }
                self.eat(";");
            }
        }
        decl.range.end = self.schema.tokens[self.cursor - 1].range.end;
        Ok(Some(decl))
    }

    fn imports(&mut self) -> Result<(), String> {
        let from = if self.eat("from") {
            let (module, _, span) = self.qualified()?;
            Some((module, span))
        } else {
            None
        };
        self.need("use")?;
        loop {
            let (path, name, span) = self.qualified()?;
            let alias = if self.eat("as") {
                self.ident("")?
            } else {
                name.clone()
            };
            let (module, module_range) = from.clone().unwrap_or((path, span));
            self.schema.imports.push(Import {
                module,
                module_range,
                symbol: from.as_ref().map(|_| name),
                alias,
            });
            if !self.eat(",") {
                break;
            }
        }
        self.need(";")
    }

    fn literal(&mut self) -> Result<String, String> {
        let minus = self.eat("-");
        let Some(token) = self.schema.tokens.get(self.cursor) else {
            return Err("Expected literal".into());
        };
        if !matches!(
            token.scope,
            "string" | "number" | "constant.builtin" | "variable" | "type"
        ) {
            return Err("Expected literal".into());
        }
        self.cursor += 1;
        Ok(format!("{}{}", if minus { "-" } else { "" }, token.text))
    }

    fn member(&mut self, parent: &str) -> Result<Declaration<'a>, String> {
        let start = self
            .schema
            .tokens
            .get(self.cursor)
            .ok_or("Expected '}'")?
            .range
            .start;
        let attrs = self.attributes()?;
        let mut member = if parent == "enum" {
            let mut value = Declaration::new(self.ident("constant")?, "constant", start);
            if self.eat("=") {
                value.value = Some(self.literal()?);
            }
            if self.peek() != "}" && !self.eat(",") {
                self.need(";")?;
            }
            value
        } else if self.dialect == Dialect::Idl {
            self.eat("oneway");
            self.eat("const");
            let first = self.ty(0)?;
            let name = if self.peek() == "(" {
                self.schema.tokens[self.cursor - 1].clone()
            } else {
                self.ident("property")?
            };
            let mut field = Declaration::new(name, "field", start);
            field.ty = Some(first);
            if self.peek() == "(" {
                self.schema.tokens[self.cursor - 1].scope = "function.method";
                field.kind = "method";
                field.parameters = self.parameters(0)?;
            } else if self.eat("=") {
                field.value = Some(self.literal()?);
            }
            self.need(";")?;
            field
        } else {
            self.eat("function");
            let name = self.ident("property")?;
            let mut field = Declaration::new(name, "field", start);
            if self.peek() == "(" {
                self.schema.tokens[self.cursor - 1].scope = "function.method";
                field.kind = "method";
                self.signature(&mut field)?;
            } else {
                if self.eat(":") {
                    field.ty = Some(self.ty(0)?);
                } else if parent != "union" {
                    return Err("Expected ':' after member name".into());
                }
                if !self.eat(",") {
                    self.need(";")?;
                }
            }
            field
        };
        member.attributes = attrs;
        member.range.end = self.schema.tokens[self.cursor - 1].range.end;
        Ok(member)
    }

    fn signature(&mut self, d: &mut Declaration<'a>) -> Result<(), String> {
        d.parameters = self.parameters(0)?;
        if self.eat(":") {
            d.ty = Some(self.ty(0)?);
        }
        self.need(";")
    }

    fn parameters(&mut self, depth: usize) -> Result<Vec<(Token<'a>, Type<'a>)>, String> {
        self.need("(")?;
        let mut params = vec![];
        while self.peek() != ")" {
            if self.dialect == Dialect::Idl {
                if self.eat("[") {
                    if !matches!(self.peek(), "in" | "out" | "inout") {
                        return Err("Expected in, out or inout".into());
                    }
                    self.cursor += 1;
                    self.need("]")?;
                }
                let ty = self.ty(depth)?;
                let name = self.ident("variable.parameter")?;
                params.push((name, ty));
            } else {
                self.attributes()?;
                let name = self.ident("variable.parameter")?;
                self.need(":")?;
                params.push((name, self.ty(depth)?));
            }
            if !self.eat(",") {
                break;
            }
        }
        self.need(")")?;
        Ok(params)
    }

    fn ty(&mut self, depth: usize) -> Result<Type<'a>, String> {
        if depth >= 64 {
            return Err("Type nesting limit exceeded".into());
        }
        self.attributes()?;
        if self.peek() == "(" {
            let ps = self.parameters(depth + 1)?;
            if !self.eat("=>") && !self.eat("->") {
                self.need(":")?;
            }
            return Ok(Type::Callback(ps, Box::new(self.ty(depth + 1)?)));
        }
        self.eat("unsigned");
        let (name, _, _) = self.qualified()?;
        let token = &mut self.schema.tokens[self.cursor - 1];
        if token.scope == "variable" {
            token.scope = "type";
        }
        let span = token.range.clone();
        let mut args = vec![];
        if self.eat("<") {
            loop {
                args.push(self.ty(depth + 1)?);
                if !self.eat(",") {
                    break;
                }
            }
            self.need(">")?;
        }
        let mut ty = Type::Named(name, span.clone(), args);
        let mut dimensions = depth;
        while self.eat("[") {
            dimensions += 1;
            if dimensions >= 64 {
                return Err("Array nesting limit exceeded".into());
            }
            self.need("]")?;
            ty = Type::Named("Array".into(), span.clone(), vec![ty]);
        }
        Ok(ty)
    }
}
