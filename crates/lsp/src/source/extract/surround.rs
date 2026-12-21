//! Compute choices from complete source nodes, and repeat the same validation
//! when previewing a choice. A stale menu cannot wrap a different selection.
use super::*;

const STATEMENTS: &[(&str, &str)] = &[
    ("if", "if"),
    ("else", "if / else"),
    ("while", "while"),
    ("do", "do / while"),
    ("for", "for"),
    ("try", "try / catch"),
    ("finally", "try / finally"),
    ("both", "try / catch / finally"),
    ("block", "{ }"),
    ("fold", "<editor-fold...>"),
    ("region", "region...endregion"),
];
const CONTAINERS: &[(&str, &str)] = &[("Column", "Column"), ("Row", "Row"), ("Stack", "Stack")];
const EXPRESSIONS: &[(&str, &str)] = &[("paren", "(expr)"), ("not", "!(expr)")];

pub(super) fn options(
    file: &Path,
    text: &str,
    sel: Range<usize>,
) -> CoreResult<Vec<RefactorOption>> {
    if sel.is_empty() {
        return Err(invalid("Select an expression or statements"));
    }
    Model::analyze(file, text, |model, sem| {
        let expression = selection::expression(sem, &sel, false).is_ok() || model.ui.contains(&sel);
        let statement = sem.nodes().iter().any(|n| match n.kind() {
            AstKind::Program(p) => selection::statements(&p.body, &sel).is_some(),
            AstKind::FunctionBody(b) => selection::statements(&b.statements, &sel).is_some(),
            AstKind::BlockStatement(b) => selection::statements(&b.body, &sel).is_some(),
            _ => false,
        }) || model.expressions.contains(&sel);
        let ui = model.method(sel.start).is_some_and(|m| {
            (&text[m.name.clone()] == "build"
                && model.owner(m.name.start).is_some_and(|t| t.component))
                || text[m.full.clone()].trim_start().starts_with("@Builder")
        }) && (statement || model.ui.contains(&sel));
        let escapes = model
            .references
            .iter()
            .any(|(usage, id)| sel.contains(&id.start) && !sel.contains(&usage.start));
        let mut choices = Vec::new();
        if expression {
            choices.extend_from_slice(EXPRESSIONS);
        }
        if statement || ui {
            choices.extend(
                STATEMENTS
                    .iter()
                    .copied()
                    .filter(|(key, _)| !escapes || matches!(*key, "fold" | "region")),
            );
        }
        if ui && !escapes {
            choices.extend_from_slice(CONTAINERS);
        }
        if choices.is_empty() {
            return Err(invalid("Select complete statements or an expression"));
        }
        Ok(choices
            .into_iter()
            .map(|(key, label)| RefactorOption {
                key: key.into(),
                label: label.into(),
                field: false,
                group: String::new(),
            })
            .collect())
    })
}

pub(super) fn apply(file: &Path, text: &str, sel: Range<usize>, key: &str) -> CoreResult<String> {
    if !options(file, text, sel.clone())?
        .iter()
        .any(|opt| opt.key == key)
    {
        return Err(invalid("Wrapper does not apply to this selection"));
    }
    let pad = indent(text, sel.start);
    let code = &text[sel.clone()];
    let body = code
        .lines()
        .map(|line| format!("{pad}  {}", line.strip_prefix(pad).unwrap_or(line)))
        .collect::<Vec<_>>()
        .join("\n");
    let block = format!("{{\n{body}\n{pad}}}");
    let blank = format!("{{\n{pad}  \n{pad}}}");
    let catch = format!("catch (error) {{\n{pad}  throw error\n{pad}}}");
    let wrapped = match key {
        "if" => format!("if (true) {block}"),
        "else" => format!("if (true) {block} else {blank}"),
        "while" => format!("while (false) {block}"),
        "do" => format!("do {block} while (false)"),
        "for" => {
            let mut id = "i".to_owned();
            while code
                .split(|c: char| !c.is_alphanumeric() && c != '_')
                .any(|s| s == id)
            {
                id.push('_')
            }
            format!("for (let {id} = 0; {id} < 1; {id}++) {block}")
        }
        "try" => format!("try {block} {catch}"),
        "finally" => format!("try {block} finally {blank}"),
        "both" => format!("try {block} {catch} finally {blank}"),
        "block" => block,
        "fold" => format!("// <editor-fold>\n{pad}{code}\n{pad}// </editor-fold>"),
        "region" => format!("// region\n{pad}{code}\n{pad}// endregion"),
        "paren" => format!("({code})"),
        "not" => format!("!({code})"),
        "Column" | "Row" | "Stack" => format!("{key}() {block}"),
        _ => return Err(invalid("Unknown wrapper")),
    };
    let mut after = text.to_owned();
    after.replace_range(sel, &wrapped);
    Ok(after)
}
