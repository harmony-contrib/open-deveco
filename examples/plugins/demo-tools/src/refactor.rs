//! Intentionally narrow transformations for the sample TypeScript dialect.
//! Reject ambiguous bindings rather than replacing arbitrary matching tokens.
use open_deveco_plugin_sdk::{
    PsiEditor, Request,
    host::{self, SyntaxNode as Node},
    refactor::{CURRENT, Change, Input, Plan},
};

pub(super) fn plan(request: Request, input: Input) -> Result<Plan, String> {
    let source = &request.text;
    let tree = host::syntax_tree(&input.syntax)?;
    let name = &input.parameter;
    if !name.is_empty()
        && (!name.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
            || !name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
            || reserved(name)
            || occupied(source, &tree, name))
    {
        return Ok(Plan::conflict("Choose an unused identifier"));
    }
    let op = request.command.rsplit('.').next().unwrap_or_default();
    if matches!(op, "extract" | "extractFunction") {
        return extract(source, &tree, &input, op == "extractFunction");
    }
    let Some(current) = tree.iter().position(|n| {
        n.kind == "identifier" && n.start <= input.selection.start && input.selection.end <= n.end
    }) else {
        return Ok(Plan::conflict("Place the cursor on an identifier"));
    };
    let old = tree[current].text(source).ok_or("Invalid identifier")?;
    if op == "inline" {
        return inline(source, &tree, old);
    }
    if !matches!(op, "renameFunction" | "swapParameters") {
        return Err("Unknown refactoring".into());
    }

    let mut plan = Plan::default();
    let mut declarations = 0;
    let mut update = |uri: &str, text: &str, tree: &[Node]| -> Result<(), String> {
        if !name.is_empty() && occupied(text, tree, name) {
            return Err("The name is used in another document".into());
        }
        let mut editor = PsiEditor::new(text, tree);
        let mut modified = false;
        for (i, node) in tree.iter().enumerate() {
            if node.text(text) != Some(old) {
                continue;
            }
            if node.kind == "shorthand_property_identifier"
                || node.kind == "shorthand_property_identifier_pattern"
            {
                return Err("Ambiguous shorthand property".into());
            }
            if node.kind != "identifier" {
                continue;
            }
            let (parent, container) = host::ancestors(tree, i).next().ok_or("Missing context")?;
            let field = match (container.kind.as_str(), node.field.as_deref()) {
                ("function_declaration", Some("name")) if container.parent == Some(0) => {
                    declarations += 1;
                    "parameters"
                }
                ("call_expression", Some("function")) => "arguments",
                _ => {
                    return Err(
                        "Only a single top-level function and its direct calls are supported"
                            .into(),
                    );
                }
            };
            if op == "swapParameters" {
                let (list, _) = host::children(tree, parent)
                    .find(|(_, n)| n.field.as_deref() == Some(field))
                    .ok_or("Missing parameter or argument list")?;
                let entries = host::children(tree, list).collect::<Vec<_>>();
                let [(a, left), (b, right)] = entries.as_slice() else {
                    return Err("Exactly two parameters and arguments required".into());
                };
                for n in [left, right] {
                    if field == "parameters" {
                        if n.kind != "required_parameter"
                            || n.text(text).unwrap_or_default().contains(['=', '[', '{'])
                        {
                            return Err("Only simple, required parameters can be reordered".into());
                        }
                    } else if !matches!(
                        n.kind.as_str(),
                        "number" | "string" | "true" | "false" | "null"
                    ) {
                        return Err(
                            "Only literal arguments can be reordered safely in this example".into(),
                        );
                    }
                }
                editor = editor
                    .replace(*a, right.text(text).ok_or("Invalid argument")?)
                    .replace(*b, left.text(text).ok_or("Invalid argument")?);
            } else {
                editor = editor.replace(i, name);
            }
            modified = true;
        }
        if modified {
            plan.changes.push(Change::nodes(uri, editor.finish()?));
        }
        Ok(())
    };
    if let Err(e) = update(CURRENT, source, &tree) {
        return Ok(Plan::conflict(e));
    }
    for d in &input.documents {
        let other = host::document_syntax_tree(&d.syntax, &d.uri)?;
        if let Err(e) = update(&d.uri, &d.text, &other) {
            return Ok(Plan::conflict(e));
        }
    }
    if declarations != 1 {
        return Ok(Plan::conflict(
            "Expected one top-level function declaration",
        ));
    }
    Ok(plan)
}

// The TypeScript grammar accepts contextual identifiers in some binding
// positions. Check the sample dialect's restricted names before emitting edits.
fn reserved(name: &str) -> bool {
    const WORDS: &str = "arguments await break case catch class const continue debugger default delete do else enum eval export extends false finally for function if implements import in instanceof interface let new null package private protected public return static super switch this throw true try typeof var void while with yield";
    WORDS.split_ascii_whitespace().any(|word| word == name)
}

fn occupied(text: &str, tree: &[Node], name: &str) -> bool {
    tree.iter()
        .any(|n| n.kind.ends_with("identifier") && n.text(text) == Some(name))
}

fn extract(text: &str, tree: &[Node], input: &Input, function: bool) -> Result<Plan, String> {
    let name = &input.parameter;
    let Some(i) = tree.iter().position(|n| {
        (n.start..n.end) == input.selection
            && matches!(
                n.kind.as_str(),
                "identifier"
                    | "number"
                    | "string"
                    | "binary_expression"
                    | "parenthesized_expression"
                    | "call_expression"
            )
    }) else {
        return Ok(Plan::conflict("Select one complete expression"));
    };
    let mut parents = host::ancestors(tree, i);
    let Some((index, statement)) = parents.next().filter(|(_, n)| n.kind == "return_statement")
    else {
        return Ok(Plan::conflict(
            "Select the entire expression following return",
        ));
    };
    if parents
        .next()
        .is_none_or(|(_, n)| n.kind != "statement_block")
    {
        return Ok(Plan::conflict("A statement block is required"));
    }
    let value = tree[i].text(text).ok_or("Invalid expression")?;
    let prefix = &text[..statement.start];
    let indent = prefix
        .rsplit('\n')
        .next()
        .filter(|s| s.trim().is_empty())
        .unwrap_or("");
    let eol = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let (value, replacement) = if function {
        (format!("() => ({value})"), format!("{name}()"))
    } else {
        (value.to_string(), name.to_string())
    };
    let edits = PsiEditor::new(text, tree)
        .insert_before(index, format!("const {name} = {value};{eol}{indent}"))
        .replace(i, replacement)
        .finish()?;
    Ok(Plan::current(edits))
}

fn inline(text: &str, tree: &[Node], name: &str) -> Result<Plan, String> {
    let mut binding = None;
    let mut uses = Vec::new();
    for (index, node) in tree
        .iter()
        .enumerate()
        .filter(|(_, n)| n.kind.ends_with("identifier") && n.text(text) == Some(name))
    {
        let mut parents = host::ancestors(tree, index);
        let (parent, p) = parents.next().ok_or("Invalid binding")?;
        if node.kind != "identifier" {
            return Ok(Plan::conflict("Ambiguous identifier"));
        }
        if p.kind == "variable_declarator" && node.field.as_deref() == Some("name") {
            let (statement, decl) = parents.next().ok_or("Missing declaration")?;
            let (scope, block) = parents.next().ok_or("Missing block")?;
            if binding.is_some()
                || decl.kind != "lexical_declaration"
                || block.kind != "statement_block"
                || !decl.text(text).is_some_and(|s| s.starts_with("const "))
                || host::children(tree, statement).count() != 1
            {
                return Ok(Plan::conflict("Select a unique local const declaration"));
            }
            let Some(value) = host::children(tree, parent)
                .find(|(_, n)| {
                    n.field.as_deref() == Some("value")
                        && matches!(
                            n.kind.as_str(),
                            "number" | "string" | "true" | "false" | "null"
                        )
                })
                .and_then(|(_, n)| n.text(text))
            else {
                return Ok(Plan::conflict("Only literal constants can be inlined"));
            };
            binding = Some((statement, scope, value));
        } else if let Some((_, scope, _)) = binding
            && matches!(
                p.kind.as_str(),
                "binary_expression" | "return_statement" | "arguments" | "parenthesized_expression"
            )
            && parents.any(|(ancestor, _)| ancestor == scope)
        {
            uses.push(index);
        } else {
            return Ok(Plan::conflict(
                "The constant has an unsupported reference or shadowing binding",
            ));
        }
    }
    let Some((statement, _, value)) = binding.filter(|_| !uses.is_empty()) else {
        return Ok(Plan::conflict("No uses of a local constant found"));
    };
    let mut editor = PsiEditor::new(text, tree).delete(statement);
    for i in uses {
        editor = editor.replace(i, value);
    }
    Ok(Plan::current(editor.finish()?))
}
