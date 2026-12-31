//! Keep syntactic punctuation decisions in the language adapter. A comma
//! inside a quoted string, regex, comment or template is never a list marker.
use open_deveco_core::{
    CoreError, CoreResult, LanguageId,
    model::{LanguageStyle, TrailingComma},
};
use oxc_allocator::Allocator;
use oxc_formatter::{JsFormatOptions, QuoteStyle, Semicolons, TrailingCommas};
use oxc_parser::{Parser, config::TokensParserConfig};
use std::path::Path;

fn script(
    path: &Path,
    language: LanguageId,
    text: &str,
    style: LanguageStyle,
) -> CoreResult<String> {
    let options = JsFormatOptions {
        indent_width: style
            .indent_width
            .try_into()
            .map_err(|e| CoreError::InvalidInput(format!("{e}")))?,
        line_width: style
            .line_width
            .try_into()
            .map_err(|e| CoreError::InvalidInput(format!("{e}")))?,
        quote_style: if style.single_quotes {
            QuoteStyle::Single
        } else {
            QuoteStyle::Double
        },
        semicolons: if style.semicolons {
            Semicolons::Always
        } else {
            Semicolons::AsNeeded
        },
        trailing_commas: if style.trailing_comma == TrailingComma::Multiline {
            TrailingCommas::All
        } else {
            TrailingCommas::None
        },
        bracket_spacing: style.bracket_spacing.into(),
        ..Default::default()
    };
    let formatted = super::format_with_options(path, language, text, options)?;
    if style.trailing_comma != TrailingComma::Keep {
        return Ok(formatted);
    }
    Ok(keep_trailing(path, language, text, formatted))
}

fn keep_trailing(path: &Path, language: LanguageId, original: &str, mut output: String) -> String {
    let positions = |text: &str| {
        let arena = Allocator::default();
        let parsed = Parser::new(&arena, text, super::source_type(path, language))
            .with_config(TokensParserConfig)
            .parse();
        if !parsed.diagnostics.is_empty() {
            return vec![];
        }
        let mut result = Vec::new();
        let mut prev = ("", 0);
        for token in &parsed.tokens {
            let literal = &text[token.start() as usize..token.end() as usize];
            if matches!(literal, ")" | "]" | "}") {
                result.push((literal.as_bytes()[0], prev.0 == ",", prev.1));
            }
            prev = (literal, token.end() as usize);
        }
        result
    };
    let before = positions(original);
    let after = positions(&output);
    if before.len() != after.len() || before.iter().zip(&after).any(|(a, b)| a.0 != b.0) {
        return output;
    }
    for ((_, trailing, _), (_, already, at)) in before.into_iter().zip(after).rev() {
        if trailing && !already {
            output.insert(at, ',');
        }
    }
    output
}

const BLANK_LINE_MARKER: &str = "/*open_deveco_blank_line*/";

fn remove_blank_line_markers(text: &str) -> String {
    let mut output = String::with_capacity(text.len());
    let mut rest = text;
    while !rest.is_empty() {
        let (line, ending, tail) = match rest.find('\n') {
            Some(position) => {
                let end = position + 1;
                let line = &rest[..position];
                let line = line.strip_suffix('\r').unwrap_or(line);
                let ending = &rest[line.len()..end];
                (line, ending, &rest[end..])
            }
            None => (rest, "", ""),
        };
        if line.contains(BLANK_LINE_MARKER) {
            let mut cleaned = String::with_capacity(line.len());
            let mut rest_of_line = line;
            while let Some(position) = rest_of_line.find(BLANK_LINE_MARKER) {
                cleaned.push_str(&rest_of_line[..position]);
                rest_of_line = &rest_of_line[position + BLANK_LINE_MARKER.len()..];
            }
            cleaned.push_str(rest_of_line);
            if cleaned.trim().is_empty() {
                output.push_str(ending);
            } else {
                output.push_str(cleaned.trim_end());
                output.push_str(ending);
            }
        } else {
            output.push_str(line);
            output.push_str(ending);
        }
        rest = tail;
    }
    output
}

pub(crate) fn format_styled(
    path: &Path,
    language: LanguageId,
    text: &str,
    style: LanguageStyle,
) -> CoreResult<String> {
    if language != LanguageId::Json5 {
        let scripts = matches!(language, LanguageId::ArkTs | LanguageId::TypeScript);
        let prepared = scripts.then(|| {
            open_deveco_core::encode_blank_lines(
                text,
                style.keep_blank_lines_in_code,
                BLANK_LINE_MARKER,
            )
        });
        let input = prepared.as_deref().unwrap_or(text);
        let mut formatted = script(path, language, input, style)?;
        if scripts {
            formatted = remove_blank_line_markers(&formatted);
        }
        if style.import_sort && scripts {
            formatted = super::sort_imports::sort_imports(path, language, &formatted);
        }
        if scripts {
            formatted =
                open_deveco_core::normalize_blank_lines(&formatted, &style.blank_line_rules());
        }
        if language == LanguageId::ArkTs {
            formatted = super::arkts_spacing::apply(path, &formatted, style);
        }
        if scripts {
            return super::wrapping::apply_wrapping(path, language, &formatted, style);
        }
        return Ok(formatted);
    }
    if path
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("json"))
    {
        // Never introduce JSON5 extensions in strict JSON files.
        use serde::Serialize;
        let data: serde_json::Value =
            serde_json::from_str(text).map_err(|e| CoreError::InvalidInput(e.to_string()))?;
        let indent = " ".repeat(style.indent_width.into());
        let mut bytes = vec![];
        data.serialize(&mut serde_json::Serializer::with_formatter(
            &mut bytes,
            serde_json::ser::PrettyFormatter::with_indent(indent.as_bytes()),
        ))
        .map_err(|e| CoreError::InvalidInput(e.to_string()))?;
        bytes.push(b'\n');
        return String::from_utf8(bytes).map_err(|e| CoreError::Internal(e.to_string()));
    }
    let parse = |text: &str| {
        json5::from_str::<serde_json::Value>(text)
            .map_err(|e| CoreError::InvalidInput(e.to_string()))
    };
    let original = parse(text)?;
    let input = format!("const data = {text}\n;");
    let formatted = script(
        Path::new("settings.ts"),
        LanguageId::TypeScript,
        &input,
        LanguageStyle {
            semicolons: true,
            ..style
        },
    )?;
    let body = formatted
        .trim_end()
        .strip_prefix("const data =")
        .ok_or_else(|| CoreError::Internal("unexpected JSON5 wrapper".into()))?
        .trim();
    let body = body.strip_suffix(';').unwrap_or(body).trim_end();
    if parse(body)? != original {
        return Err(CoreError::InvalidInput(
            "formatting would change JSON5 values".into(),
        ));
    }
    Ok(format!("{body}\n"))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn punctuation_uses_tokens_and_never_rewrites_string_contents() {
        let style = LanguageStyle {
            single_quotes: false,
            semicolons: false,
            bracket_spacing: false,
            ..Default::default()
        };
        let output = format_styled(
            Path::new("x.ts"),
            LanguageId::TypeScript,
            "const x = { key: 'a,]', };",
            style,
        )
        .unwrap();
        assert_eq!(output.trim(), r#"const x = {key: "a,]",}"#);
        let out = format_styled(
            Path::new("x.ts"),
            LanguageId::TypeScript,
            "const x = [1,2,];",
            LanguageStyle {
                trailing_comma: TrailingComma::Remove,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(out.trim(), "const x = [1, 2];");
    }
    #[test]
    fn import_sort_matches_the_preview_and_preserves_side_effects() {
        let source = concat!(
            "import { zeta } from './zeta';\n",
            "import { alpha } from './alpha';\n",
            "\n",
            "function devices() {\n",
            "  return [];\n",
            "}\n",
        );
        let off_style = LanguageStyle::default();
        let on_style = LanguageStyle {
            import_sort: true,
            ..Default::default()
        };
        let imports = |text: &str| {
            text.lines()
                .filter(|line| line.starts_with("import "))
                .map(str::to_owned)
                .collect::<Vec<_>>()
        };
        for (name, language) in [
            ("x.ts", LanguageId::TypeScript),
            ("Index.ets", LanguageId::ArkTs),
        ] {
            let path = Path::new(name);
            let off = format_styled(path, language, source, off_style).unwrap();
            let on = format_styled(path, language, source, on_style).unwrap();
            assert_eq!(
                imports(&off),
                [
                    "import { zeta } from './zeta';",
                    "import { alpha } from './alpha';",
                ],
                "{name}"
            );
            assert_eq!(
                imports(&on),
                [
                    "import { alpha } from './alpha';",
                    "import { zeta } from './zeta';",
                ],
                "{name}"
            );
            assert_eq!(format_styled(path, language, &on, on_style).unwrap(), on);
        }
        let side_effects = concat!(
            "import './first';\n",
            "import { zeta } from './zeta';\n",
            "import './second';\n",
            "import { alpha } from './alpha';\n",
        );
        let output = format_styled(
            Path::new("x.ts"),
            LanguageId::TypeScript,
            side_effects,
            on_style,
        )
        .unwrap();
        assert_eq!(
            output,
            concat!(
                "import './first';\n",
                "import { alpha } from './alpha';\n",
                "import './second';\n",
                "import { zeta } from './zeta';\n",
            )
        );
        let json5 = format_styled(
            Path::new("x.json5"),
            LanguageId::Json5,
            "{ zeta: 1, alpha: 2 }",
            LanguageStyle {
                import_sort: true,
                ..Default::default()
            },
        )
        .unwrap();
        assert!(!json5.contains("import "));
    }

    #[test]
    fn json_profiles_distinguish_strict_and_json5_syntax() {
        let style = LanguageStyle {
            tab_width: 8,
            indent_width: 4,
            ..Default::default()
        };
        let strict = format_styled(
            Path::new("x.json"),
            LanguageId::Json5,
            r#"{"label":"abc"}"#,
            style,
        )
        .unwrap();
        assert!(strict.contains("    \"label\": \"abc\""));
        assert!(!strict.contains("        \"label\""));
        let json5 = format_styled(
            Path::new("x.json5"),
            LanguageId::Json5,
            "{ label: \"abc\", /* note */ }",
            style,
        )
        .unwrap();
        assert!(json5.contains("'abc'") && json5.contains("/* note */"));
    }

    #[test]
    fn arkts_spacing_rules_are_independent_by_syntax_position() {
        let source = concat!(
            "@Component\n",
            "struct Panel {\n",
            "  build() {\n",
            "    Column() {\n",
            "      Text('Hi')\n",
            "    }\n",
            "    if (this.ready) {\n",
            "      foo(1 + 2)\n",
            "    }\n",
            "  }\n",
            "}\n",
            "function foo(value: number) {\n",
            "  let box = { name: 'HarmonyOS' };\n",
            "  return value > 0 ? box : { name: 'Other' };\n",
            "}\n",
        );
        let format = |style| {
            format_styled(Path::new("Index.ets"), LanguageId::ArkTs, source, style).unwrap()
        };
        let base = LanguageStyle::default();
        let output = format(base);
        for expected in [
            "function foo(value: number) {",
            "build() {",
            "Column() {",
            "foo(1 + 2)",
            "if (this.ready) {",
            "let box = { name: 'HarmonyOS' };",
            "value > 0",
        ] {
            assert!(output.contains(expected), "{expected}: {output}");
        }

        let declaration = format(LanguageStyle {
            space_before_declaration_parentheses: true,
            ..base
        });
        assert!(
            declaration.contains("function foo (value: number) {"),
            "{declaration}"
        );
        assert!(declaration.contains("build () {"), "{declaration}");
        assert!(declaration.contains("Column() {"), "{declaration}");
        assert!(declaration.contains("foo(1 + 2)"), "{declaration}");
        assert!(declaration.contains("if (this.ready) {"), "{declaration}");

        let call = format(LanguageStyle {
            space_before_call_parentheses: true,
            ..base
        });
        assert!(call.contains("Column () {"), "{call}");
        assert!(call.contains("foo (1 + 2)"), "{call}");
        assert!(call.contains("Text ('Hi')"), "{call}");
        assert!(call.contains("function foo(value: number) {"), "{call}");
        assert!(call.contains("build() {"), "{call}");
        assert!(call.contains("if (this.ready) {"), "{call}");

        let control = format(LanguageStyle {
            space_before_control_parentheses: false,
            ..base
        });
        assert!(control.contains("if(this.ready) {"), "{control}");
        assert!(
            control.contains("function foo(value: number) {"),
            "{control}"
        );
        assert!(control.contains("foo(1 + 2)"), "{control}");
        assert!(control.contains("Column() {"), "{control}");

        let operators = format(LanguageStyle {
            space_around_operators: false,
            ..base
        });
        assert!(operators.contains("foo(1+2)"), "{operators}");
        assert!(
            operators.contains("let box={ name: 'HarmonyOS' };"),
            "{operators}"
        );
        assert!(operators.contains("value>0"), "{operators}");
        assert!(operators.contains("if (this.ready) {"), "{operators}");
        assert!(
            operators.contains("function foo(value: number) {"),
            "{operators}"
        );
        assert!(operators.contains("Column() {"), "{operators}");

        let brace = format(LanguageStyle {
            space_before_left_brace: false,
            ..base
        });
        assert!(brace.contains("function foo(value: number){"), "{brace}");
        assert!(brace.contains("build(){"), "{brace}");
        assert!(brace.contains("Column(){"), "{brace}");
        assert!(brace.contains("if (this.ready){"), "{brace}");
        assert!(brace.contains("struct Panel{"), "{brace}");
        assert!(
            brace.contains("let box = { name: 'HarmonyOS' };"),
            "{brace}"
        );

        let object_literal = format(LanguageStyle {
            bracket_spacing: false,
            ..base
        });
        assert!(
            object_literal.contains("let box = {name: 'HarmonyOS'};"),
            "{object_literal}"
        );
        assert!(object_literal.contains("Column() {"), "{object_literal}");
        assert!(
            object_literal.contains("function foo(value: number) {"),
            "{object_literal}"
        );

        for style in [
            LanguageStyle {
                space_before_declaration_parentheses: true,
                ..base
            },
            LanguageStyle {
                space_before_call_parentheses: true,
                ..base
            },
            LanguageStyle {
                space_before_control_parentheses: false,
                ..base
            },
            LanguageStyle {
                space_around_operators: false,
                ..base
            },
            LanguageStyle {
                space_before_left_brace: false,
                ..base
            },
        ] {
            let once = format(style);
            let twice =
                format_styled(Path::new("Index.ets"), LanguageId::ArkTs, &once, style).unwrap();
            assert_eq!(once, twice);
        }
    }

    #[test]
    fn arkts_spacing_leaves_other_languages_strings_and_comments_unchanged() {
        let base = LanguageStyle::default();
        let changed = LanguageStyle {
            space_before_declaration_parentheses: true,
            space_before_call_parentheses: true,
            space_before_control_parentheses: false,
            space_around_operators: false,
            space_before_left_brace: false,
            ..base
        };
        let typescript = concat!(
            "function helper(value: number) {\n",
            "  if (value > 0) {\n",
            "    return helper(value + 1);\n",
            "  }\n",
            "}\n",
        );
        assert_eq!(
            format_styled(
                Path::new("helper.ts"),
                LanguageId::TypeScript,
                typescript,
                base
            )
            .unwrap(),
            format_styled(
                Path::new("helper.ts"),
                LanguageId::TypeScript,
                typescript,
                changed
            )
            .unwrap()
        );

        let arkts = concat!(
            "function helper() {\n",
            "  // keep if (x) and a + b and {\n",
            "  return 'if (x) a + b { }';\n",
            "}\n",
            "function clamp(a: number, b: number) {\n",
            "  return a - -b;\n",
            "}\n",
        );
        let output =
            format_styled(Path::new("helper.ets"), LanguageId::ArkTs, arkts, changed).unwrap();
        assert!(
            output.contains("// keep if (x) and a + b and {"),
            "{output}"
        );
        assert!(output.contains("'if (x) a + b { }'"), "{output}");
        assert!(output.contains("function helper (){"), "{output}");
        assert!(output.contains("a- -b"), "{output}");
        let again =
            format_styled(Path::new("helper.ets"), LanguageId::ArkTs, &output, changed).unwrap();
        assert_eq!(output, again);
    }

    #[test]
    fn indentation_uses_indent_width_not_tab_width() {
        let style = LanguageStyle {
            tab_width: 4,
            indent_width: 2,
            ..Default::default()
        };
        let output = format_styled(
            Path::new("x.ts"),
            LanguageId::TypeScript,
            "function f() { return 1; }",
            style,
        )
        .unwrap();
        assert!(output.contains("\n  return 1;"), "{output}");
        assert!(!output.contains("\n    return 1;"), "{output}");
    }
}
