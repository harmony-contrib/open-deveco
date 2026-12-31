//! Multi-context live-template runtime.
//!
//! Templates are plain text expanded into an immutable snapshot. Variables
//! are substituted once; replacement values are never parsed as template
//! syntax again. Numbered placeholders become ordered tabstops.
use open_deveco_core::model::{
    LiveTemplateVariable, effective_template_variables, valid_template_variable_name,
};
use open_deveco_core::{
    ExpandedTemplate, LiveTemplateItem, LiveTemplateVariables, TemplateContext, TemplateTabstop,
    TextPosition,
};
use std::path::Path;

use crate::text::offset_at;

fn variable(name: &str, vars: &LiveTemplateVariables) -> Option<String> {
    match name {
        "SELECTION" => Some(vars.selection.clone()),
        "CLASS_NAME" => Some(vars.class_name.clone()),
        "FILE_NAME" => Some(vars.file_name.clone()),
        "NAME" => Some(vars.file_name.clone()),
        "PROJECT_NAME" => Some(vars.project_name.clone()),
        _ => None,
    }
}

fn push_utf16(out: &mut String, units: &mut usize, text: &str) {
    *units += text.encode_utf16().count();
    out.push_str(text);
}

type UserVariables = std::collections::BTreeMap<String, (u32, String)>;

fn user_variables(definitions: &[LiveTemplateVariable]) -> UserVariables {
    let mut map = UserVariables::new();
    for variable in definitions {
        if !valid_template_variable_name(&variable.name) || map.contains_key(&variable.name) {
            continue;
        }
        let index = map.len() as u32 + 1;
        map.insert(variable.name.clone(), (index, variable.default.clone()));
    }
    map
}

/// Expand one live template with the supplied runtime variables.
///
/// Supports `$SELECTION$`, `$CLASS_NAME$`, `$FILE_NAME$`, `$PROJECT_NAME$`,
/// `${NAME}`, `$END$`, `$0`, `$N`, `${N:default}` and `$$` escapes.
pub fn expand_template(template: &str, vars: &LiveTemplateVariables) -> ExpandedTemplate {
    expand_template_with_variables(template, vars, &std::collections::BTreeMap::new(), &[])
}

/// Expand one live template with runtime variables plus dynamic plugin-supplied values.
pub fn expand_template_with_extras(
    template: &str,
    vars: &LiveTemplateVariables,
    extra: &std::collections::BTreeMap<String, String>,
) -> ExpandedTemplate {
    expand_template_with_variables(template, vars, extra, &[])
}

/// Expand one live template with runtime variables, plugin values and
/// user-defined `$NAME$` defaults. Definition order becomes tabstop order;
/// repeated variables share the same tabstop index.
pub fn expand_template_with_variables(
    template: &str,
    vars: &LiveTemplateVariables,
    extra: &std::collections::BTreeMap<String, String>,
    definitions: &[LiveTemplateVariable],
) -> ExpandedTemplate {
    let user = user_variables(definitions);
    let chars: Vec<char> = template.chars().collect();
    let mut out = String::new();
    let mut units = 0usize;
    let mut stops = Vec::new();
    let mut end = None;
    let mut i = 0;
    while i < chars.len() {
        let ch = chars[i];
        if ch == '\\' && i + 1 < chars.len() && matches!(chars[i + 1], '$' | '\\' | '}') {
            push_utf16(&mut out, &mut units, &chars[i + 1].to_string());
            i += 2;
            continue;
        }
        if ch != '$' {
            push_utf16(&mut out, &mut units, &ch.to_string());
            i += 1;
            continue;
        }
        if i + 1 < chars.len() && chars[i + 1] == '$' {
            push_utf16(&mut out, &mut units, "$");
            i += 2;
            continue;
        }
        let braced = i + 1 < chars.len() && chars[i + 1] == '{';
        let j = if braced { i + 2 } else { i + 1 };
        if j >= chars.len() {
            push_utf16(&mut out, &mut units, "$");
            i += 1;
            continue;
        }
        // Named variable: $NAME$ or ${NAME}
        let name_end = ident_end(&chars, j);
        if name_end > j {
            let name: String = chars[j..name_end].iter().collect();
            let closed = if braced {
                chars.get(name_end) == Some(&'}')
            } else {
                chars.get(name_end) == Some(&'$')
            };
            if closed {
                if let Some(value) = extra.get(&name).cloned().or_else(|| variable(&name, vars)) {
                    push_utf16(&mut out, &mut units, &value);
                    i = name_end + 1;
                    continue;
                }
                if !braced && name == "END" {
                    end.get_or_insert(units);
                    i = name_end + 1;
                    continue;
                }
                if let Some((index, default)) = user.get(&name) {
                    let start = units;
                    let rendered = render_default(default, vars, extra, &user);
                    push_utf16(&mut out, &mut units, &rendered);
                    stops.push(TemplateTabstop {
                        index: *index,
                        start,
                        end: units,
                    });
                    i = name_end + 1;
                    continue;
                }
            }
        }
        // Numeric tabstop: $N, $0, ${N}, ${N:default}
        let mut digits = String::new();
        let mut k = j;
        while k < chars.len() && chars[k].is_ascii_digit() {
            digits.push(chars[k]);
            k += 1;
        }
        if digits.is_empty() {
            push_utf16(&mut out, &mut units, "$");
            i += 1;
            continue;
        }
        let Ok(index) = digits.parse::<u32>() else {
            push_utf16(&mut out, &mut units, "$");
            i += 1;
            continue;
        };
        let mut default = String::new();
        if braced {
            if k < chars.len() && chars[k] == '}' {
                k += 1;
            } else if k < chars.len() && chars[k] == ':' {
                k += 1;
                let mut depth = 0usize;
                while k < chars.len() {
                    if chars[k] == '{' {
                        depth += 1;
                    } else if chars[k] == '}' {
                        if depth == 0 {
                            break;
                        }
                        depth -= 1;
                    }
                    default.push(chars[k]);
                    k += 1;
                }
                if k < chars.len() && chars[k] == '}' {
                    k += 1;
                } else {
                    // Unterminated placeholder: keep text literal.
                    default.clear();
                    k = i + 1;
                }
            } else {
                // Not a tabstop token after all.
                push_utf16(&mut out, &mut units, "$");
                i += 1;
                continue;
            }
        }
        if index == 0 {
            end.get_or_insert(units);
            let rendered = render_default(&default, vars, extra, &user);
            push_utf16(&mut out, &mut units, &rendered);
        } else {
            let start = units;
            let rendered = render_default(&default, vars, extra, &user);
            push_utf16(&mut out, &mut units, &rendered);
            stops.push(TemplateTabstop {
                index,
                start,
                end: units,
            });
        }
        i = k.max(i + 1);
    }
    stops.sort_by_key(|stop| stop.index);
    let end = end.unwrap_or(units);
    ExpandedTemplate {
        text: out,
        tabstops: stops,
        end,
    }
}

fn ident_end(chars: &[char], start: usize) -> usize {
    let Some(first) = chars.get(start) else {
        return start;
    };
    if !(first.is_ascii_alphabetic() || *first == '_') {
        return start;
    }
    let mut k = start + 1;
    while k < chars.len() && (chars[k].is_ascii_alphanumeric() || chars[k] == '_') {
        k += 1;
    }
    k
}

/// Placeholder defaults may contain variable references but not new tabstops.
fn render_default(
    default: &str,
    vars: &LiveTemplateVariables,
    extra: &std::collections::BTreeMap<String, String>,
    user: &UserVariables,
) -> String {
    let mut out = String::new();
    let chars: Vec<char> = default.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '\\' && i + 1 < chars.len() && matches!(chars[i + 1], '$' | '\\' | '}') {
            out.push(chars[i + 1]);
            i += 2;
            continue;
        }
        if chars[i] == '$' {
            if i + 1 < chars.len() && chars[i + 1] == '$' {
                out.push('$');
                i += 2;
                continue;
            }
            let braced = i + 1 < chars.len() && chars[i + 1] == '{';
            let start = if braced { i + 2 } else { i + 1 };
            let end = ident_end(&chars, start);
            if end > start {
                let name: String = chars[start..end].iter().collect();
                let closed = if braced {
                    chars.get(end) == Some(&'}')
                } else {
                    chars.get(end) == Some(&'$')
                };
                if closed {
                    if let Some(value) = extra.get(&name).cloned().or_else(|| variable(&name, vars))
                    {
                        out.push_str(&value);
                        i = end + 1;
                        continue;
                    }
                    if let Some((_, value)) = user.get(&name) {
                        out.push_str(value);
                        i = end + 1;
                        continue;
                    }
                }
            }
        }
        out.push(chars[i]);
        i += 1;
    }
    out
}

const TEMPLATES: &[(&str, &str, &str, &[TemplateContext])] = &[
    (
        "entry",
        "ArkUI page entry component",
        "@Entry\n@Component\nstruct ${1:${CLASS_NAME}} {\n  @State ${2:message}: string = '${3:Hello}'\n\n  build() {\n    ${4:Column}() {\n      ${5:Text}(this.${2:message})\n    }\n    .width('100%')\n    .height('100%')\n  }\n}$END$",
        &[TemplateContext::ArkUiPage],
    ),
    (
        "entryv2",
        "ArkUI V2 page entry component",
        "@Entry\n@ComponentV2\nstruct ${1:${CLASS_NAME}} {\n  @Local ${2:message}: string = '${3:Hello}'\n\n  build() {\n    Column() {\n      Text(this.${2:message})\n    }\n  }\n}$END$",
        &[TemplateContext::ArkUiPage],
    ),
    (
        "page",
        "ArkUI page skeleton",
        "@Entry\n@Component\nstruct ${1:Index} {\n  build() {\n    ${2:Column}() {\n      ${3}\n    }\n  }\n}$END$",
        &[TemplateContext::ArkUiPage],
    ),
    (
        "comp",
        "ArkUI custom component",
        "@Component\nstruct ${1:${CLASS_NAME}} {\n  build() {\n    ${2:Column}() {\n      ${3}\n    }\n  }\n}$END$",
        &[TemplateContext::ArkUiComponent],
    ),
    (
        "compv2",
        "ArkUI V2 custom component",
        "@ComponentV2\nstruct ${1:${CLASS_NAME}} {\n  @Param ${2:title}: string = ''\n\n  build() {\n    Text(this.${2:title})\n  }\n}$END$",
        &[TemplateContext::ArkUiComponent],
    ),
    (
        "build",
        "Component build method",
        "build() {\n  ${1:Column}() {\n    ${2}\n  }\n}$END$",
        &[TemplateContext::ArkUiComponent],
    ),
    (
        "aboutToAppear",
        "Component lifecycle callback",
        "aboutToAppear(): void {\n  ${1}\n}$END$",
        &[TemplateContext::ArkUiComponent],
    ),
    (
        "builder",
        "ArkUI @Builder function",
        "@Builder\nfunction ${1:MyBuilder}() {\n  ${2:Column}() {\n    ${3}\n  }\n}$END$",
        &[
            TemplateContext::ArkUiComponent,
            TemplateContext::ArkTsFunction,
        ],
    ),
    (
        "builderparam",
        "ArkUI @BuilderParam property",
        "@BuilderParam ${1:builder}: () => void = this.${2:defaultBuilder}$END$",
        &[TemplateContext::ArkUiComponent, TemplateContext::ArkTsClass],
    ),
    (
        "state",
        "ArkUI @State property",
        "@State ${1:value}: ${2:string} = ${3:''};$END$",
        &[TemplateContext::ArkUiComponent, TemplateContext::ArkTsClass],
    ),
    (
        "prop",
        "ArkUI @Prop property",
        "@Prop ${1:value}: ${2:string} = ${3:''};$END$",
        &[TemplateContext::ArkUiComponent, TemplateContext::ArkTsClass],
    ),
    (
        "link",
        "ArkUI @Link property",
        "@Link ${1:value}: ${2:string};$END$",
        &[TemplateContext::ArkUiComponent, TemplateContext::ArkTsClass],
    ),
    (
        "foreach",
        "ArkUI ForEach loop",
        "ForEach(${1:items}, (${2:item}: ${3:string}) => {\n  ${4:Text}(${2:item})\n}, (${2:item}: ${3:string}) => ${2:item})$END$",
        &[TemplateContext::ArkUiComponent, TemplateContext::ArkUiPage],
    ),
    (
        "lazyforeach",
        "ArkUI LazyForEach loop",
        "LazyForEach(${1:dataSource}, (${2:item}: ${3:string}) => {\n  ${4:ListItem}() {\n    ${5:Text}(${2:item})\n  }\n}, (${2:item}: ${3:string}) => ${2:item})$END$",
        &[TemplateContext::ArkUiComponent, TemplateContext::ArkUiPage],
    ),
    (
        "class",
        "Class declaration",
        "class ${1:${CLASS_NAME}} {\n  ${2}\n}$END$",
        &[TemplateContext::ArkTsClass, TemplateContext::TypeScript],
    ),
    (
        "classv2",
        "Observable V2 class",
        "@ObservedV2\nclass ${1:Model} {\n  @Trace ${2:value}: ${3:number} = ${4:0}\n}$END$",
        &[TemplateContext::ArkTsClass],
    ),
    (
        "constructor",
        "Class constructor",
        "constructor(${1:value}: ${2:string}) {\n  ${3}\n}$END$",
        &[TemplateContext::ArkTsClass, TemplateContext::TypeScript],
    ),
    (
        "getter",
        "Property getter",
        "get ${1:name}(): ${2:string} {\n  return ${3:this.value}\n}$END$",
        &[TemplateContext::ArkTsClass, TemplateContext::TypeScript],
    ),
    (
        "setter",
        "Property setter",
        "set ${1:name}(value: ${2:string}) {\n  ${3:this._name = value}\n}$END$",
        &[TemplateContext::ArkTsClass, TemplateContext::TypeScript],
    ),
    (
        "iface",
        "Interface declaration",
        "interface ${1:${CLASS_NAME}} {\n  ${2}\n}$END$",
        &[TemplateContext::ArkTsInterface, TemplateContext::TypeScript],
    ),
    (
        "iproperty",
        "Interface property",
        "${1:name}: ${2:string};$END$",
        &[TemplateContext::ArkTsInterface],
    ),
    (
        "imethod",
        "Interface method",
        "${1:run}(): ${2:void};$END$",
        &[TemplateContext::ArkTsInterface],
    ),
    (
        "fn",
        "Function declaration",
        "function ${1:${NAME}}(${2}): ${3:void} {\n  ${4}\n}$END$",
        &[TemplateContext::ArkTsFunction, TemplateContext::TypeScript],
    ),
    (
        "afn",
        "Async function declaration",
        "async function ${1:${NAME}}(${2}): Promise<${3:void}> {\n  ${4}\n}$END$",
        &[TemplateContext::ArkTsFunction, TemplateContext::TypeScript],
    ),
    (
        "arrow",
        "Arrow function",
        "(${1:value}) => {\n  ${2}\n}$END$",
        &[
            TemplateContext::ArkTsFunction,
            TemplateContext::ArkTsExpression,
            TemplateContext::TypeScript,
        ],
    ),
    (
        "trycatch",
        "Try/catch statement",
        "try {\n  ${1}\n} catch (error) {\n  ${2:throw error}\n}$END$",
        &[TemplateContext::ArkTsStatement, TemplateContext::TypeScript],
    ),
    (
        "for",
        "For loop",
        "for (let ${1:i} = 0; ${1:i} < ${2:count}; ${1:i}++) {\n  ${3}\n}$END$",
        &[TemplateContext::ArkTsStatement, TemplateContext::TypeScript],
    ),
    (
        "forof",
        "For..of loop",
        "for (const ${1:item} of ${2:items}) {\n  ${3}\n}$END$",
        &[TemplateContext::ArkTsStatement, TemplateContext::TypeScript],
    ),
    (
        "fori",
        "Indexed for loop",
        "for (let ${1:i} = 0; ${1:i} < ${2:n}; ${1:i}++) {\n  ${3}\n}$END$",
        &[TemplateContext::ArkTsStatement, TemplateContext::TypeScript],
    ),
    (
        "if",
        "If statement",
        "if (${1:condition}) {\n  ${2}\n}$END$",
        &[TemplateContext::ArkTsStatement, TemplateContext::TypeScript],
    ),
    (
        "switch",
        "Switch statement",
        "switch (${1:value}) {\n  case ${2:key}:\n    ${3}\n    break\n  default:\n    break\n}$END$",
        &[TemplateContext::ArkTsStatement, TemplateContext::TypeScript],
    ),
    (
        "log",
        "Console log",
        "console.log(${1:value});$END$",
        &[
            TemplateContext::ArkTsStatement,
            TemplateContext::ArkTsExpression,
            TemplateContext::TypeScript,
        ],
    ),
    (
        "ternary",
        "Conditional expression",
        "(${1:condition}) ? ${2:whenTrue} : ${3:whenFalse}$END$",
        &[
            TemplateContext::ArkTsExpression,
            TemplateContext::TypeScript,
        ],
    ),
    (
        "not",
        "Negated expression",
        "!(${1:value})$END$",
        &[
            TemplateContext::ArkTsExpression,
            TemplateContext::TypeScript,
        ],
    ),
    (
        "nn",
        "Not null guard",
        "if (${1:value} != null) {\n  ${2}\n}$END$",
        &[TemplateContext::ArkTsStatement, TemplateContext::TypeScript],
    ),
    (
        "clog",
        "Console log",
        "console.log(${1:value});$END$",
        &[TemplateContext::TypeScript],
    ),
    (
        "import",
        "Named import",
        "import { ${1:symbol} } from '${2:module}';$END$",
        &[TemplateContext::TypeScript, TemplateContext::ArkTsFunction],
    ),
    (
        "ifsel",
        "Surround selection with if",
        "if (${1:condition}) {\n  $SELECTION$\n}$END$",
        &[TemplateContext::ArkTsStatement, TemplateContext::TypeScript],
    ),
    (
        "forofsel",
        "Surround selection with for..of",
        "for (const ${1:item} of ${2:items}) {\n  $SELECTION$\n}$END$",
        &[TemplateContext::ArkTsStatement, TemplateContext::TypeScript],
    ),
    (
        "trysel",
        "Surround selection with try/catch",
        "try {\n  $SELECTION$\n} catch (${1:error}) {\n  ${2:throw error}\n}$END$",
        &[TemplateContext::ArkTsStatement, TemplateContext::TypeScript],
    ),
    (
        "colsel",
        "Surround selection with Column",
        "Column() {\n  $SELECTION$\n}$END$",
        &[TemplateContext::ArkUiComponent, TemplateContext::ArkUiPage],
    ),
];

/// All built-in live templates across the eight context groups.
pub fn builtin_templates() -> Vec<LiveTemplateItem> {
    TEMPLATES
        .iter()
        .map(|(abbr, desc, body, contexts)| LiveTemplateItem {
            abbreviation: (*abbr).into(),
            description: (*desc).into(),
            body: (*body).into(),
            contexts: contexts.to_vec(),
            variables: Vec::new(),
            reformat: false,
        })
        .collect()
}

/// Detect the template contexts that apply at `pos`.
pub fn detect_contexts(path: &Path, content: &str, pos: TextPosition) -> Vec<TemplateContext> {
    let mut contexts = Vec::new();
    let extension = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    let script = matches!(
        extension.as_str(),
        "ets" | "ts" | "js" | "mts" | "cts" | "tsx" | "jsx"
    );
    if !script {
        return contexts;
    }
    let offset = offset_at(content, pos);
    let prefix = &content[..offset.min(content.len())];
    let mut stack: Vec<(char, String)> = Vec::new();
    let mut header = String::new();
    let mut in_string: Option<char> = None;
    let mut escaped = false;
    let mut line_comment = false;
    let mut block_comment = false;
    let mut chars = prefix.char_indices().peekable();
    while let Some((_, ch)) = chars.next() {
        if line_comment {
            if ch == '\n' {
                line_comment = false;
                header.clear();
            }
            continue;
        }
        if block_comment {
            if ch == '*' && chars.peek().is_some_and(|(_, c)| *c == '/') {
                chars.next();
                block_comment = false;
            }
            continue;
        }
        if let Some(quote) = in_string {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == quote {
                in_string = None;
            }
            header.push(ch);
            continue;
        }
        if ch == '/' && chars.peek().is_some_and(|(_, c)| *c == '/') {
            line_comment = true;
            continue;
        }
        if ch == '/' && chars.peek().is_some_and(|(_, c)| *c == '*') {
            block_comment = true;
            continue;
        }
        if matches!(ch, '\'' | '"' | '`') {
            in_string = Some(ch);
            header.push(ch);
            continue;
        }
        match ch {
            '{' => {
                stack.push(('{', header.clone()));
                header.clear();
            }
            '(' | '[' => {
                stack.push((ch, String::new()));
            }
            '}' => {
                stack.pop();
                header.clear();
            }
            ')' | ']' => {
                stack.pop();
            }
            ';' => header.clear(),
            '\n' => {
                let trimmed = header.trim();
                if !trimmed.ends_with(',')
                    && !trimmed.ends_with('+')
                    && !trimmed.ends_with('=')
                    && !trimmed.ends_with('(')
                {
                    header.clear();
                }
            }
            _ => header.push(ch),
        }
    }

    let mut in_component = false;
    let mut in_build = false;
    let mut in_page = false;
    for (_, open) in &stack {
        let trimmed = open.trim();
        if trimmed.starts_with("struct ") || trimmed.contains("struct ") {
            in_component = true;
            let before_struct = content[..content.find("struct ").unwrap_or(0)].trim_end();
            if before_struct.ends_with("@Entry")
                || before_struct.contains("@Entry\n")
                || before_struct.contains("@Entry\r\n")
            {
                in_page = true;
            }
        }
        if (trimmed.starts_with("class ") || trimmed.starts_with("export class "))
            && !contexts.contains(&TemplateContext::ArkTsClass)
        {
            contexts.push(TemplateContext::ArkTsClass);
        }
        if (trimmed.starts_with("interface ") || trimmed.starts_with("export interface "))
            && !contexts.contains(&TemplateContext::ArkTsInterface)
        {
            contexts.push(TemplateContext::ArkTsInterface);
        }
        if trimmed.starts_with("enum ") && !contexts.contains(&TemplateContext::ArkTsClass) {
            contexts.push(TemplateContext::ArkTsClass);
        }
        if trimmed == "build()" || trimmed.starts_with("build(") {
            in_build = true;
        }
        if trimmed.contains('(')
            && !trimmed.starts_with("if ")
            && !trimmed.starts_with("for ")
            && !trimmed.starts_with("while ")
            && !trimmed.starts_with("switch ")
            && !trimmed.starts_with("catch ")
            && !trimmed.starts_with("function ")
            && !trimmed.starts_with("struct ")
            && !trimmed.starts_with("class ")
            && !trimmed.starts_with("interface ")
            && !trimmed.starts_with("constructor(")
            && !contexts.contains(&TemplateContext::ArkTsFunction)
        {
            contexts.push(TemplateContext::ArkTsFunction);
        }
        if (trimmed.starts_with("function ") || trimmed.contains("=>"))
            && !contexts.contains(&TemplateContext::ArkTsFunction)
        {
            contexts.push(TemplateContext::ArkTsFunction);
        }
    }
    if extension == "ets" {
        if in_component {
            if in_page && !contexts.contains(&TemplateContext::ArkUiPage) {
                contexts.push(TemplateContext::ArkUiPage);
            }
            if !contexts.contains(&TemplateContext::ArkUiComponent) {
                contexts.push(TemplateContext::ArkUiComponent);
            }
        }
        if in_build || in_component {
            if !contexts.contains(&TemplateContext::ArkTsStatement) {
                contexts.push(TemplateContext::ArkTsStatement);
            }
            if !contexts.contains(&TemplateContext::ArkTsExpression) {
                contexts.push(TemplateContext::ArkTsExpression);
            }
        }
    }
    if matches!(
        extension.as_str(),
        "ts" | "js" | "mts" | "cts" | "tsx" | "jsx"
    ) {
        contexts.push(TemplateContext::TypeScript);
    }
    let trimmed = header.trim_end();
    let expression_tail = trimmed.ends_with([
        '=', ',', '(', '[', '?', ':', '+', '-', '*', '/', '&', '|', '!',
    ]) || trimmed.ends_with("return");
    if expression_tail && !contexts.contains(&TemplateContext::ArkTsExpression) {
        contexts.push(TemplateContext::ArkTsExpression);
    }
    if !stack.is_empty() || !trimmed.is_empty() {
        if !contexts.contains(&TemplateContext::ArkTsStatement)
            && extension == "ets"
            && contexts.contains(&TemplateContext::ArkTsFunction)
        {
            contexts.push(TemplateContext::ArkTsStatement);
        }
        if !contexts.contains(&TemplateContext::ArkTsStatement)
            && matches!(
                extension.as_str(),
                "ts" | "js" | "mts" | "cts" | "tsx" | "jsx"
            )
        {
            contexts.push(TemplateContext::ArkTsStatement);
        }
    }
    if contexts.is_empty() {
        if extension == "ets" {
            contexts.push(TemplateContext::ArkUiPage);
            contexts.push(TemplateContext::ArkUiComponent);
            contexts.push(TemplateContext::ArkTsStatement);
            contexts.push(TemplateContext::ArkTsExpression);
        } else {
            contexts.push(TemplateContext::TypeScript);
        }
    }
    contexts
}

/// Alias for `expand_template`.
pub fn expand_live_template(template: &str, vars: &LiveTemplateVariables) -> ExpandedTemplate {
    expand_template(template, vars)
}

fn catalog_language(path: &Path) -> &'static str {
    match path
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        Some("ets") => "arkts",
        Some("ts" | "mts" | "cts" | "tsx") => "typescript",
        Some("js" | "jsx" | "mjs" | "cjs") => "javascript",
        Some("c" | "cc" | "cpp" | "cxx" | "h" | "hh" | "hpp" | "hxx" | "inl") => "cpp",
        Some("json" | "json5" | "jsonc") => "json5",
        Some("css") => "css",
        Some("hml") => "hml",
        Some("rs") => "rust",
        Some("cj") => "cangjie",
        Some("idl") => "idl",
        Some("taihe") => "taihe",
        Some("cmake") => "cmake",
        _ => "arkts",
    }
}

/// Live templates offered at `pos`, filtered to detected contexts and merged
/// with user templates from preferences.
pub fn live_template_catalog(
    path: &Path,
    content: &str,
    pos: TextPosition,
    custom: &[open_deveco_core::model::LiveTemplate],
) -> Vec<LiveTemplateItem> {
    let contexts = detect_contexts(path, content, pos);
    let mut items: Vec<LiveTemplateItem> = builtin_templates()
        .into_iter()
        .filter(|item| item.contexts.iter().any(|ctx| contexts.contains(ctx)))
        .collect();
    if items.is_empty() {
        items = builtin_templates();
    }
    let language = catalog_language(path);
    for template in custom.iter().filter(|t| {
        t.enabled && !t.abbreviation.is_empty() && !t.text.is_empty() && t.applies_to(language)
    }) {
        items.push(LiveTemplateItem {
            abbreviation: template.abbreviation.clone(),
            description: template.description.clone(),
            body: template.text.clone(),
            contexts: contexts.clone(),
            variables: effective_template_variables(&template.text, &template.variables),
            reformat: template.reformat,
        });
    }
    items.sort_by(|a, b| a.abbreviation.cmp(&b.abbreviation));
    items.dedup_by(|a, b| a.abbreviation == b.abbreviation && a.body == b.body);
    items
}

/// Find the name of the class or struct enclosing the caret.
pub fn enclosing_class_name(content: &str, offset: usize) -> String {
    let mut valid = offset.min(content.len());
    while valid > 0 && !content.is_char_boundary(valid) {
        valid -= 1;
    }
    let name_in = |text: &str| -> Option<String> {
        let mut found = None;
        for raw in text.lines() {
            let line = raw.trim_start();
            let line = line.strip_prefix("export ").unwrap_or(line);
            let line = line.strip_prefix("default ").unwrap_or(line);
            let line = line.strip_prefix("abstract ").unwrap_or(line);
            for keyword in ["struct ", "class ", "interface "] {
                if let Some(rest) = line.strip_prefix(keyword) {
                    let name: String = rest
                        .trim_start()
                        .chars()
                        .take_while(|c| c.is_alphanumeric() || *c == '_' || *c == '$')
                        .collect();
                    if !name.is_empty() {
                        found = Some(name);
                    }
                    break;
                }
            }
        }
        found
    };
    name_in(&content[..valid])
        .or_else(|| name_in(content))
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vars() -> LiveTemplateVariables {
        LiveTemplateVariables {
            selection: "selected".into(),
            file_name: "Index.ets".into(),
            class_name: "Home".into(),
            project_name: "Demo".into(),
        }
    }

    #[test]
    fn expands_named_variables_and_escaped_dollars_once() {
        let expanded = expand_template(
            "$CLASS_NAME$ in $FILE_NAME$ from ${PROJECT_NAME}: $SELECTION$ $$ $END$tail",
            &vars(),
        );
        assert_eq!(
            expanded.text,
            "Home in Index.ets from Demo: selected $ tail"
        );
        assert_eq!(expanded.end, expanded.text.encode_utf16().count() - 4);
    }

    #[test]
    fn tabstops_are_ordered_and_zero_places_the_final_caret() {
        let expanded = expand_template("for (const ${2:item} of ${1:items}) {\n  $0\n}", &vars());
        assert_eq!(expanded.text, "for (const item of items) {\n  \n}");
        let first = expanded.tabstops[0];
        assert_eq!(first.index, 1);
        assert_eq!(&expanded.text[..0], "");
        let text_line = &expanded.text;
        let start = text_line.char_indices().map(|(i, _)| i).next().unwrap_or(0);
        let _ = start;
        assert_eq!(expanded.tabstops.len(), 2);
        assert_eq!(expanded.tabstops[0].index, 1);
        assert_eq!(expanded.tabstops[1].index, 2);
        let stop = |s: TemplateTabstop| -> String {
            // UTF-16 offsets -> string slice for ASCII test content.
            text_line[s.start..s.end].to_owned()
        };
        assert_eq!(stop(expanded.tabstops[0]), "items");
        assert_eq!(stop(expanded.tabstops[1]), "item");
        let before_end = text_line[..expanded.end].chars().last();
        assert_eq!(before_end, Some(' '));
        assert!(text_line[expanded.end..].starts_with('\n'));
    }

    #[test]
    fn mirror_tabstops_and_unknown_variables_are_handled() {
        let expanded = expand_template("${1:name} = ${1:name}; $UNKNOWN$", &vars());
        assert_eq!(expanded.text, "name = name; $UNKNOWN$");
        assert_eq!(expanded.tabstops.len(), 2);
        assert!(expanded.tabstops.iter().all(|s| s.index == 1));
    }

    #[test]
    fn user_variable_defaults_and_order_become_tabstops() {
        let definitions = vec![
            LiveTemplateVariable {
                name: "GREET".into(),
                default: "Hello".into(),
            },
            LiveTemplateVariable {
                name: "WHO".into(),
                default: "Dev".into(),
            },
        ];
        let expanded = expand_template_with_variables(
            "$WHO$: $GREET$ $GREET$$END$",
            &vars(),
            &std::collections::BTreeMap::new(),
            &definitions,
        );
        assert_eq!(expanded.text, "Dev: Hello Hello");
        assert_eq!(expanded.end, expanded.text.encode_utf16().count());
        assert_eq!(expanded.tabstops.len(), 3);
        // Configured order (GREET then WHO) wins over body order.
        assert_eq!(expanded.tabstops[0].index, 1);
        assert_eq!(expanded.tabstops[1].index, 1);
        assert_eq!(expanded.tabstops[2].index, 2);
        let text = &expanded.text;
        assert_eq!(
            &text[expanded.tabstops[0].start..expanded.tabstops[0].end],
            "Hello"
        );
        assert_eq!(
            &text[expanded.tabstops[2].start..expanded.tabstops[2].end],
            "Dev"
        );
        // Escaped dollars stay literal and do not consume variable slots.
        let escaped = expand_template_with_variables(
            r"\$GREET$ $$WHO$ $WHO$",
            &vars(),
            &std::collections::BTreeMap::new(),
            &definitions,
        );
        assert_eq!(escaped.text, "$GREET$ $WHO$ Dev");
        assert_eq!(escaped.tabstops.len(), 1);
        assert_eq!(escaped.tabstops[0].index, 2);
    }

    #[test]
    fn catalogs_cover_eight_context_groups_with_more_than_twenty_templates() {
        let all = builtin_templates();
        assert!(all.len() >= 21);
        for context in TemplateContext::ALL {
            assert!(
                all.iter().any(|item| item.contexts.contains(&context)),
                "missing templates for {}",
                context.id()
            );
        }
    }

    #[test]
    fn component_context_selects_page_specific_templates() {
        let source = "@Entry\n@Component\nstruct Index {\n  build() {\n    Column() {\n      \n    }\n  }\n}\n";
        let offset = source.find("      \n").unwrap() + 6;
        let pos = crate::text::position_at(source, offset);
        let contexts = detect_contexts(Path::new("Index.ets"), source, pos);
        assert!(
            contexts.contains(&TemplateContext::ArkUiPage),
            "{contexts:?}"
        );
        assert!(
            contexts.contains(&TemplateContext::ArkUiComponent),
            "{contexts:?}"
        );
        assert_eq!(enclosing_class_name(source, offset), "Index");
    }

    #[test]
    fn custom_templates_are_filtered_by_contexts() {
        let template = |contexts: Vec<&str>, abbreviation: &str, text: &str| {
            open_deveco_core::model::LiveTemplate {
                group: "Custom".into(),
                contexts: contexts.into_iter().map(str::to_owned).collect(),
                abbreviation: abbreviation.into(),
                description: "custom".into(),
                text: text.into(),
                enabled: true,
                key: None,
                reformat: true,
                variables: Vec::new(),
            }
        };
        let custom = vec![
            template(vec!["arkts", "typescript"], "mine", "console.log($END$)"),
            template(vec!["rust"], "nope", "println!()"),
            template(vec![], "unset", "nothing()"),
            template(
                vec![open_deveco_core::model::EVERYWHERE_CONTEXT],
                "every",
                "every()",
            ),
        ];
        let source = "function f() {\n  \n}\n";
        let pos = TextPosition { line: 1, column: 2 };
        let ets = live_template_catalog(Path::new("Main.ets"), source, pos, &custom);
        assert!(ets.iter().any(|t| t.abbreviation == "mine"));
        assert!(
            ets.iter()
                .find(|t| t.abbreviation == "mine")
                .is_some_and(|t| t.reformat)
        );
        assert!(ets.iter().any(|t| t.abbreviation == "every"));
        assert!(!ets.iter().any(|t| t.abbreviation == "nope"));
        assert!(!ets.iter().any(|t| t.abbreviation == "unset"));
        let ts = live_template_catalog(Path::new("Main.ts"), source, pos, &custom);
        assert!(ts.iter().any(|t| t.abbreviation == "mine"));
        let js = live_template_catalog(Path::new("Main.js"), source, pos, &custom);
        assert!(js.iter().any(|t| t.abbreviation == "every"));
        assert!(!js.iter().any(|t| t.abbreviation == "mine"));
    }
}
