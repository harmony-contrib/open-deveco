use open_deveco_core::{CoreError, CoreResult, LanguageId};
use oxc_allocator::Allocator;
use oxc_formatter::{JsFormatOptions, QuoteStyle, Semicolons};

/// Use the OHOS formatter for ArkTS and the JS/TS family, including comments.
pub fn format_source_code(
    path: &std::path::Path,
    language: LanguageId,
    content: &str,
) -> CoreResult<String> {
    if matches!(language, LanguageId::ArkTs | LanguageId::TypeScript) {
        let options = if language == LanguageId::ArkTs {
            JsFormatOptions {
                quote_style: QuoteStyle::Single,
                semicolons: Semicolons::AsNeeded,
                ..Default::default()
            }
        } else {
            JsFormatOptions::default()
        };
        return format_with_options(path, language, content, options);
    }

    Err(CoreError::NotImplemented("non-script formatter"))
}

pub(crate) fn format_with_options(
    path: &std::path::Path,
    language: LanguageId,
    content: &str,
    options: JsFormatOptions,
) -> CoreResult<String> {
    let allocator = Allocator::default();
    let source_type = super::source_type(path, language);
    let formatted = oxc_formatter::format(&allocator, content, source_type, options)
        .map_err(|error| CoreError::InvalidInput(error.to_string()))?;
    formatted
        .print()
        .map(|printed| printed.into_code())
        .map_err(|error| CoreError::Internal(error.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn offline_ets_preserves_decorators_comments_and_arkui_chains() {
        let path = Path::new("Main.ets");
        let language = LanguageId::ArkTs;
        let source = r#"@Entry
@Component
struct Main {
  @State title: string = 'struct 示例'
  build() {
    Column() {
      // 保留说明
      Text(this.title).fontSize(18)
    }.padding(4)
  }
}
"#;
        assert!(super::super::source_type(path, language).is_arkui());
        let formatted = format_source_code(path, language, source).unwrap();
        for token in [
            "struct Main",
            "@State",
            "'struct 示例'",
            "// 保留说明",
            ".padding(4)",
            ".fontSize(18)",
        ] {
            assert!(formatted.contains(token), "{token}: {formatted}");
        }
        assert!(super::super::lint_arkts_or_ts(path, language, &formatted).is_empty());
        assert_eq!(
            format_source_code(path, language, &formatted).unwrap(),
            formatted
        );
        let broken = source.replace("Text(this.title)", "Text(this.title + )");
        assert!(format_source_code(path, language, &broken).is_err());
        assert!(!super::super::lint_arkts_or_ts(path, language, &broken).is_empty());
    }

    #[test]
    fn offline_parser_keeps_jsx_and_typescript_syntax() {
        for (name, source) in [
            (
                "page.tsx",
                "const element: JSX.Element = <Card name='你好' />;",
            ),
            ("page.jsx", "const element = <Card name='你好' />;"),
        ] {
            let path = Path::new(name);
            let lang = LanguageId::builtin(path).unwrap();
            let formatted = format_source_code(path, lang, source).unwrap();
            assert!(formatted.contains("<Card"));
            assert!(super::super::lint_arkts_or_ts(path, lang, &formatted).is_empty());
        }
    }
}
