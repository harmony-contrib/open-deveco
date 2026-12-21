//! Only follow static Hypium bindings. Discovery must never import or execute a test.
use super::selection::{LEVELS, SIZES, TYPES};
use open_deveco_core::TestCase;
use std::collections::BTreeMap;
use tree_sitter::Node;

pub(super) fn children(node: Node<'_>) -> impl DoubleEndedIterator<Item = Node<'_>> {
    (0..node.named_child_count())
        .filter_map(move |i| node.named_child(i as u32))
        .filter(|n| n.kind() != "comment")
}

struct Local<'a> {
    scope: Node<'a>,
    value: Option<Node<'a>>,
}

pub(super) struct Bindings<'a> {
    src: &'a str,
    aliases: BTreeMap<&'a str, &'a str>,
    locals: BTreeMap<&'a str, Vec<Local<'a>>>,
    pub imported: bool,
}

fn enclosing(node: Node<'_>, parameter: bool) -> Option<Node<'_>> {
    let mut owner = node.parent()?;
    loop {
        let owns = if parameter {
            matches!(
                owner.kind(),
                "arrow_function"
                    | "function_declaration"
                    | "function_expression"
                    | "method_definition"
            )
        } else {
            matches!(owner.kind(), "statement_block" | "program")
        };
        if owns {
            return Some(owner);
        }
        owner = owner.parent()?;
    }
}

pub(super) struct Call<'a> {
    pub name: &'a str,
    pub title: String,
    pub args: Vec<Node<'a>>,
}

impl<'a> Bindings<'a> {
    fn text(&self, n: Node<'a>) -> &'a str {
        &self.src[n.byte_range()]
    }

    pub fn read(root: Node<'a>, src: &'a str, conventional: bool) -> Self {
        let mut this = Self {
            src,
            aliases: BTreeMap::new(),
            locals: BTreeMap::new(),
            imported: false,
        };
        if conventional {
            for name in [
                "describe",
                "xdescribe",
                "it",
                "xit",
                "TestType",
                "Size",
                "Level",
            ] {
                this.aliases.insert(name, name);
            }
        }
        let mut stack = vec![root];
        while let Some(n) = stack.pop() {
            stack.extend(children(n));
            if n.kind() == "import_statement" {
                let hypium = n.child_by_field_name("source").is_some_and(|v| {
                    matches!(
                        this.text(v).trim_matches(['\'', '"']),
                        "@ohos/hypium" | "hypium"
                    )
                }) && !this.text(n).starts_with("import type");
                let Some(clause) = children(n).find(|i| i.kind() == "import_clause") else {
                    continue;
                };
                for group in children(clause) {
                    match group.kind() {
                        "named_imports" => {
                            for spec in children(group).filter(|s| s.kind() == "import_specifier") {
                                let Some(name) = spec.child_by_field_name("name") else {
                                    continue;
                                };
                                let local =
                                    this.text(spec.child_by_field_name("alias").unwrap_or(name));
                                if hypium && !this.text(spec).starts_with("type ") {
                                    this.imported = true;
                                    this.aliases.insert(local, this.text(name));
                                } else {
                                    this.aliases.remove(local);
                                }
                            }
                        }
                        "namespace_import" => {
                            if let Some(id) = children(group).last() {
                                if hypium {
                                    this.imported = true;
                                    this.aliases.insert(this.text(id), "*");
                                } else {
                                    this.aliases.remove(this.text(id));
                                }
                            }
                        }
                        "identifier" => {
                            this.aliases.remove(this.text(group));
                        }
                        _ => {}
                    }
                }
                continue;
            }
            let (name, parameter, value) = match n.kind() {
                "variable_declarator" => (
                    n.child_by_field_name("name"),
                    false,
                    if n.parent()
                        .is_some_and(|p| this.text(p).starts_with("const "))
                    {
                        n.child_by_field_name("value")
                    } else {
                        None
                    },
                ),
                "function_declaration" | "class_declaration" => {
                    (n.child_by_field_name("name"), false, None)
                }
                "required_parameter" | "optional_parameter" => (
                    n.child_by_field_name("pattern")
                        .or_else(|| children(n).next()),
                    true,
                    None,
                ),
                "identifier"
                    if n.parent().is_some_and(|p| {
                        p.kind() == "arrow_function"
                            && p.child_by_field_name("parameter") == Some(n)
                    }) =>
                {
                    (Some(n), true, None)
                }
                _ => continue,
            };
            if let (Some(name), Some(scope)) = (name, enclosing(n, parameter)) {
                let name = this.text(name);
                this.locals
                    .entry(name)
                    .or_default()
                    .push(Local { scope, value });
            }
        }
        this
    }
    fn local(&self, n: Node<'a>) -> Option<&Local<'a>> {
        self.locals
            .get(self.text(n))?
            .iter()
            .filter(|l| l.scope.byte_range().contains(&n.start_byte()))
            .min_by_key(|l| l.scope.byte_range().len())
    }
    fn binding(&self, n: Node<'a>) -> Option<&'a str> {
        if n.kind() == "member_expression" {
            let obj = n.child_by_field_name("object")?;
            if obj.kind() == "identifier"
                && self.local(obj).is_none()
                && self.aliases.get(self.text(obj)) == Some(&"*")
            {
                return Some(self.text(n.child_by_field_name("property")?));
            }
        }
        if n.kind() != "identifier" || self.local(n).is_some() {
            return None;
        }
        self.aliases.get(self.text(n)).copied()
    }
    fn expand(&self, mut n: Node<'a>) -> Option<Node<'a>> {
        // Bounded resolution also handles cyclic or self-referential constants.
        for _ in 0..12 {
            n = match n.kind() {
                "identifier" => self.local(n)?.value?,
                "parenthesized_expression" | "as_expression" | "satisfies_expression" => {
                    children(n).next()?
                }
                _ => return Some(n),
            }
        }
        None
    }
    fn title(&self, n: Node<'a>) -> Option<String> {
        let n = self.expand(n)?;
        let text = self.text(n);
        let name = match n.kind() {
            "string" => json5::from_str::<String>(text).ok()?,
            "template_string" if !text.contains("${") => {
                text.strip_prefix('`')?.strip_suffix('`')?.to_owned()
            }
            _ => return None,
        };
        (!name.trim().is_empty()).then_some(name)
    }
    pub fn call(&self, n: Node<'a>) -> Option<Call<'a>> {
        if n.kind() != "call_expression" {
            return None;
        }
        let callee = n.child_by_field_name("function")?;
        let name = if callee.kind() == "call_expression" {
            let method = callee.child_by_field_name("function")?;
            if self.text(method.child_by_field_name("property")?) != "reason" {
                return None;
            }
            self.binding(method.child_by_field_name("object")?)?
        } else {
            self.binding(callee)?
        };
        if !matches!(name, "describe" | "xdescribe" | "it" | "xit") {
            return None;
        }
        let args = children(n.child_by_field_name("arguments")?).collect::<Vec<_>>();
        let title = args
            .first()
            .and_then(|v| self.title(*v))
            .unwrap_or_default();
        Some(Call { name, title, args })
    }
    pub fn tags(&self, expr: Node<'a>, case: &mut TestCase) {
        let mut stack = vec![expr];
        let mut seen = std::collections::BTreeSet::new();
        let mut bits = 0u32;
        while let Some(n) = stack.pop() {
            let Some(n) = self.expand(n) else { continue };
            if !seen.insert(n.id()) {
                continue;
            }
            match n.kind() {
                "binary_expression"
                    if n.child_by_field_name("operator")
                        .is_some_and(|o| self.text(o) == "|") =>
                {
                    stack.extend(children(n));
                }
                "member_expression" => {
                    let Some(kind) = n
                        .child_by_field_name("object")
                        .and_then(|o| self.binding(o))
                    else {
                        continue;
                    };
                    let Some(prop) = n.child_by_field_name("property") else {
                        continue;
                    };
                    let key = self.text(prop).to_ascii_lowercase();
                    let (choices, shift, name) = match kind {
                        "TestType" => (TYPES, 0, key.as_str()),
                        "Size" => (SIZES, 16, key.strip_suffix("test").unwrap_or("")),
                        "Level" => (LEVELS, 24, key.strip_prefix("level").unwrap_or("")),
                        _ => continue,
                    };
                    if let Some(i) = choices.iter().position(|v| *v == name) {
                        bits |= 1 << (i + shift)
                    }
                }
                "number" => {
                    let raw = self.text(n).replace('_', "").to_ascii_lowercase();
                    bits |= if let Some(raw) = raw.strip_prefix("0x") {
                        u32::from_str_radix(raw, 16)
                    } else if let Some(raw) = raw.strip_prefix("0b") {
                        u32::from_str_radix(raw, 2)
                    } else {
                        raw.parse()
                    }
                    .unwrap_or_default();
                }
                _ => {}
            }
        }
        let read = |names: &[&str], shift: usize| {
            let tags = names
                .iter()
                .enumerate()
                .filter_map(|(i, name)| (bits & (1 << (i + shift)) != 0).then_some(*name))
                .collect::<Vec<_>>();
            (!tags.is_empty()).then(|| tags.join(","))
        };
        case.test_type = read(TYPES, 0);
        case.size = read(SIZES, 16);
        case.level = read(LEVELS, 24);
    }
}
