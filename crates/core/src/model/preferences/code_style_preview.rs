//! Pure code-style sample shared by the settings live preview and the
//! formatter parity tests. It never invokes project formatters or tools.
use super::wrapping::{
    UnionIntersectionWrapping, WrapStrategy, render_delimited_list, render_union_members,
    render_variable_declarators,
};
use super::{LanguageStyle, TrailingComma};
use crate::LanguageId;

fn columns(text: &str) -> usize {
    text.chars().count()
}

fn trailing_comma(style: LanguageStyle) -> bool {
    style.trailing_comma != TrailingComma::Remove
}

fn script_example(language: LanguageId, s: LanguageStyle) -> String {
    let unit = if s.spaces {
        " ".repeat(s.indent_width as usize)
    } else {
        "\t".to_string()
    };
    let indent = unit.clone();
    let q = if s.single_quotes { "'" } else { "\"" };
    let semi = if s.semicolons { ";" } else { "" };
    let gap = if s.bracket_spacing { " " } else { "" };
    let blank = if s.keep_indents_on_empty_lines {
        format!("{indent}\n")
    } else {
        String::new()
    };
    let width = usize::from(s.line_width);
    let trailing = trailing_comma(s);

    // ES6 import declarations
    let import_rule = s.import_wrapping;
    let mut modules = ["./zeta", "./alpha"];
    if s.import_sort {
        modules.sort_unstable();
    }
    let mut imports = Vec::new();
    if language == LanguageId::ArkTs || language == LanguageId::TypeScript {
        for module in modules {
            let name = module.trim_start_matches("./");
            let flat_line = format!("import {{{gap}{name}{gap}}} from {q}{module}{q}{semi}");
            let wraps = import_rule
                .strategy
                .should_wrap(columns(&flat_line) <= width);
            let braces = render_delimited_list(
                "{",
                "}",
                &[name.to_owned()],
                ",",
                s.bracket_spacing,
                wraps,
                "",
                &unit,
                true,
                true,
                trailing,
            );
            imports.push(format!("import {braces} from {q}{module}{q}{semi}"));
        }
    }
    let prefix = if imports.is_empty() {
        String::new()
    } else {
        format!("{}\n\n", imports.join("\n"))
    };

    if language == LanguageId::Json5 {
        let value = format!("{{{gap}name: {q}HarmonyOS{q}{gap}}}");
        let second = format!("{{{gap}name: {q}OpenHarmony{q}{gap}}}");
        let comma = if s.trailing_comma == TrailingComma::Remove {
            ""
        } else {
            ","
        };
        let row = if width < 65 {
            format!("{value},\n{indent}{indent}{second}")
        } else {
            format!("{value}, {second}")
        };
        return format!(
            "{prefix}{{\n{blank}{indent}devices: [\n{indent}{indent}{row}{comma}\n{indent}]{comma}\n}}"
        );
    }

    // Union and intersection types
    let union_rule: UnionIntersectionWrapping = s.union_wrapping;
    let union_prefix = "type Result =";
    let union_members = [
        "pending",
        "running",
        "succeeded",
        "failed",
        "cancelled",
        "deferred",
        "suspended",
    ]
    .into_iter()
    .map(|value| format!("{q}{value}{q}"))
    .collect::<Vec<_>>();
    let union_flat = format!("{union_prefix} {}{semi}", union_members.join(" | "));
    let union_wraps = union_rule
        .strategy
        .should_wrap(columns(&union_flat) <= width);
    let union_item_indent = unit.clone();
    let union_aligned = union_rule
        .align_when_multiline
        .then(|| " ".repeat(columns(union_prefix) + 1));
    let union = render_union_members(
        "|",
        &union_members,
        union_wraps,
        true,
        false,
        &union_item_indent,
        union_aligned.as_deref(),
    );

    let intersection_prefix = "type Combined =";
    let intersection_members = [
        "Configuration",
        "Environment",
        "Platform",
        "Deployment",
        "Telemetry",
        "Permission",
        "Resource",
        "Lifecycle",
    ]
    .into_iter()
    .map(str::to_owned)
    .collect::<Vec<_>>();
    let intersection_flat = format!(
        "{intersection_prefix} {}{semi}",
        intersection_members.join(" & ")
    );
    let intersection_wraps = union_rule
        .strategy
        .should_wrap(columns(&intersection_flat) <= width);
    let intersection_aligned = union_rule
        .align_when_multiline
        .then(|| " ".repeat(columns(intersection_prefix) + 1));
    let intersection = render_union_members(
        "&",
        &intersection_members,
        intersection_wraps,
        true,
        true,
        &union_item_indent,
        intersection_aligned.as_deref(),
    );

    // Variable declarations
    let variable_items = ["first = 1", "second = 2", "third = 3", "fourth = 4"].map(str::to_owned);
    let variable_flat = format!("let {}{semi}", variable_items.join(", "));
    let variable_wraps = match s.variable_wrapping.strategy {
        // OXC breaks initializer lists with several declarators even when they fit.
        WrapStrategy::WrapIfNecessary => variable_items.len() > 1,
        strategy => strategy.should_wrap(columns(&variable_flat) <= width),
    };
    let variables =
        render_variable_declarators("let ", &variable_items, semi, variable_wraps, &unit);

    // Object literal inside the function body.
    let object_items = [
        format!("name: {q}HarmonyOS{q}"),
        format!("target: {q}OpenHarmony{q}"),
        format!("mode: {q}release{q}"),
        "strict: true".to_owned(),
        "retries: 3".to_owned(),
    ];
    let object_prefix = format!("{indent}const config = ");
    let object_flat_line = format!(
        "{object_prefix}{{{gap}{}{gap}}}{semi}",
        object_items.join(", ")
    );
    let object_wraps = s
        .object_wrapping
        .strategy
        .should_wrap(columns(&object_flat_line) <= width);
    let object = render_delimited_list(
        "{",
        "}",
        &object_items,
        ",",
        s.bracket_spacing,
        object_wraps,
        &indent,
        &format!("{indent}{unit}"),
        true,
        true,
        trailing,
    );

    // Array literal returned from the function.
    let array_items = [
        format!("{{{gap}name: {q}HarmonyOS{q}{gap}}}"),
        format!("{{{gap}name: {q}OpenHarmony{q}{gap}}}"),
        format!("{{{gap}name: {q}ArkUI{q}{gap}}}"),
        format!("{{{gap}name: {q}Stage{q}{gap}}}"),
        format!("{{{gap}name: {q}ArkUI-X{q}{gap}}}"),
    ];
    let array_prefix = format!("{indent}return ");
    let array_flat_line = format!("{array_prefix}[{}{semi}", array_items.join(", "));
    let array_wraps = s
        .array_wrapping
        .strategy
        .should_wrap(columns(&array_flat_line) <= width);
    let (array_base, array_item_indent) = if s.array_wrapping.align_when_multiline {
        let open_col = columns(&array_prefix);
        (" ".repeat(open_col), " ".repeat(open_col + 1))
    } else {
        (indent.clone(), format!("{indent}{unit}"))
    };
    let array = render_delimited_list(
        "[",
        "]",
        &array_items,
        ",",
        false,
        array_wraps,
        &array_base,
        &array_item_indent,
        s.array_wrapping.new_line_after_open_bracket,
        s.array_wrapping.closing_bracket_on_new_line,
        trailing,
    );

    format!(
        "{prefix}{union_prefix}{union}{semi}\n{intersection_prefix}{intersection}{semi}\n{variables}\nfunction devices() {{\n{blank}{object_prefix}{object}{semi}\n{array_prefix}{array}{semi}\n}}"
    )
}

/// Return the live code-style preview sample for `language`.
pub fn code_style_preview(language: LanguageId, style: LanguageStyle) -> String {
    let indent = if style.spaces {
        " ".repeat(style.indent_width as usize)
    } else {
        "\t".to_string()
    };
    let q = if style.single_quotes { "'" } else { "\"" };
    let semi = if style.semicolons { ";" } else { "" };
    let blank = if style.keep_indents_on_empty_lines {
        format!("{indent}\n")
    } else {
        String::new()
    };
    match language {
        LanguageId::Css => {
            let sep = if style.brace_next_line { "\n" } else { " " };
            format!(
                ".card{sep}{{\n{blank}{indent}color: {q}HarmonyOS{q}{semi}\n{indent}padding: 8px{semi}\n}}"
            )
        }
        LanguageId::Hml => {
            format!(
                "<resources>\n{blank}{indent}<string name={q}app_name{q}>{q}OpenHarmony{q}</string>\n{indent}<color name={q}primary{q}>{q}#1759c1{q}</color>\n</resources>"
            )
        }
        LanguageId::Cpp => {
            let sep = if style.brace_next_line { "\n" } else { " " };
            let width = style.line_width as usize;
            let param = if width < 60 {
                format!("\n{indent}{indent}int minimum, int maximum")
            } else {
                "int minimum, int maximum".to_owned()
            };
            format!(
                "int clampValue(int value, {param}){sep}{{\n{blank}{indent}return std::clamp(value, minimum, maximum);\n}}"
            )
        }
        LanguageId::ArkTs | LanguageId::TypeScript | LanguageId::Json5 => {
            script_example(language, style)
        }
        _ => script_example(LanguageId::TypeScript, style),
    }
}
