//! Per-syntax wrapping rules shared by the live code-style preview and the
//! ArkTS/TypeScript formatter. Defaults preserve the existing formatter
//! (OXC + Prettier-style) layout so older profiles keep their output.
use serde::{Deserialize, Serialize};

/// How a syntax construct chooses between a flat and a multiline layout.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum WrapStrategy {
    /// Keep the construct on one line even when it exceeds the hard wrap column.
    DoNotWrap,
    /// Wrap only when it no longer fits; the formatter preserves authored line
    /// breaks for objects as before.
    #[default]
    WrapIfNecessary,
    /// Collapse to one line when it fits, otherwise put every item on its own line.
    ChopDownIfLong,
    /// Always put every item on its own line.
    WrapAlways,
}

impl WrapStrategy {
    /// Shared fit decision for a construct whose flat line occupies `fits`.
    pub const fn should_wrap(self, fits: bool) -> bool {
        match self {
            Self::DoNotWrap => false,
            Self::WrapIfNecessary | Self::ChopDownIfLong => !fits,
            Self::WrapAlways => true,
        }
    }

    pub const fn valid(self) -> bool {
        true
    }
}

/// Arrays: wrapping strategy, bracket placement and alignment.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ArrayWrapping {
    pub strategy: WrapStrategy,
    /// Put the first element on a new line after `[` when wrapping.
    pub new_line_after_open_bracket: bool,
    /// Put `]` on its own line when wrapping.
    pub closing_bracket_on_new_line: bool,
    /// Align wrapped elements after `[` instead of one indent level.
    pub align_when_multiline: bool,
}

impl Default for ArrayWrapping {
    fn default() -> Self {
        Self {
            strategy: WrapStrategy::WrapIfNecessary,
            new_line_after_open_bracket: true,
            closing_bracket_on_new_line: true,
            align_when_multiline: false,
        }
    }
}

impl ArrayWrapping {
    pub const fn valid(self) -> bool {
        self.strategy.valid()
    }

    pub const fn is_default(self) -> bool {
        matches!(self.strategy, WrapStrategy::WrapIfNecessary)
            && self.new_line_after_open_bracket
            && self.closing_bracket_on_new_line
            && !self.align_when_multiline
    }
}

/// Object literals and object type members.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ObjectWrapping {
    pub strategy: WrapStrategy,
}

impl ObjectWrapping {
    pub const fn valid(self) -> bool {
        self.strategy.valid()
    }

    pub const fn is_default(self) -> bool {
        matches!(self.strategy, WrapStrategy::WrapIfNecessary)
    }
}

/// Comma-separated variable declarations (`let a = 1, b = 2`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct VariableWrapping {
    pub strategy: WrapStrategy,
}

impl VariableWrapping {
    pub const fn valid(self) -> bool {
        self.strategy.valid()
    }

    pub const fn is_default(self) -> bool {
        matches!(self.strategy, WrapStrategy::WrapIfNecessary)
    }
}

/// ES6 named import/export specifier lists.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ImportWrapping {
    pub strategy: WrapStrategy,
}

impl ImportWrapping {
    pub const fn valid(self) -> bool {
        self.strategy.valid()
    }

    pub const fn is_default(self) -> bool {
        matches!(self.strategy, WrapStrategy::WrapIfNecessary)
    }
}

/// Union and intersection type member lists.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct UnionIntersectionWrapping {
    pub strategy: WrapStrategy,
    /// Align wrapped `|`/`&` members with the first member instead of indenting
    /// one level below the declaration.
    pub align_when_multiline: bool,
}

impl UnionIntersectionWrapping {
    pub const fn valid(self) -> bool {
        self.strategy.valid()
    }

    pub const fn is_default(self) -> bool {
        matches!(self.strategy, WrapStrategy::WrapIfNecessary) && !self.align_when_multiline
    }
}

/// Render a delimited, separator-terminated list (arrays, objects, import
/// specifier braces and object type members). `base_indent` is the full line
/// indentation used for a closing delimiter on its own line; `item_indent` is
/// the full line indentation of wrapped items.
#[allow(clippy::too_many_arguments)]
pub fn render_delimited_list(
    open: &str,
    close: &str,
    items: &[String],
    separator: &str,
    flat_spacing: bool,
    wraps: bool,
    base_indent: &str,
    item_indent: &str,
    open_break: bool,
    close_break: bool,
    trailing_separator: bool,
) -> String {
    if items.is_empty() {
        return format!("{open}{close}");
    }
    if !wraps {
        let gap = if flat_spacing { " " } else { "" };
        return format!(
            "{open}{gap}{}{gap}{close}",
            items.join(&format!("{separator} "))
        );
    }
    let mut out = String::from(open);
    if open_break {
        out.push('\n');
        out.push_str(item_indent);
    }
    out.push_str(&items[0]);
    for item in &items[1..] {
        out.push_str(separator);
        out.push('\n');
        out.push_str(item_indent);
        out.push_str(item);
    }
    if trailing_separator && close_break {
        out.push_str(separator);
    }
    if close_break {
        out.push('\n');
        out.push_str(base_indent);
    }
    out.push_str(close);
    out
}

/// Render union (`|`) or intersection (`&`) members. When `aligned_indent` is
/// present wrapped members align with the first member; otherwise they use one
/// extra indentation level. `operator_at_end` matches the native trailing `&`
/// layout for intersections, while unions keep the leading `|` layout.
#[allow(clippy::too_many_arguments)]
pub fn render_union_members(
    operator: &str,
    items: &[String],
    wraps: bool,
    leading_space: bool,
    operator_at_end: bool,
    item_indent: &str,
    aligned_indent: Option<&str>,
) -> String {
    if items.is_empty() {
        return String::new();
    }
    if !wraps {
        let mut out = String::new();
        if leading_space {
            out.push(' ');
        }
        out.push_str(&items.join(&format!(" {operator} ")));
        return out;
    }
    let mut out = String::new();
    if operator_at_end {
        if leading_space {
            out.push(' ');
        }
        out.push_str(&items[0]);
        for item in &items[1..] {
            out.push(' ');
            out.push_str(operator);
            out.push('\n');
            out.push_str(aligned_indent.unwrap_or(item_indent));
            out.push_str(item);
        }
        return out;
    }
    if let Some(aligned) = aligned_indent {
        if leading_space {
            out.push(' ');
        }
        out.push_str(&items[0]);
        for item in &items[1..] {
            out.push('\n');
            out.push_str(aligned);
            out.push_str(operator);
            out.push(' ');
            out.push_str(item);
        }
        return out;
    }
    for item in items {
        out.push('\n');
        out.push_str(item_indent);
        out.push_str(operator);
        out.push(' ');
        out.push_str(item);
    }
    out
}

/// Render a comma-separated variable declaration list with an optional
/// keyword/decorator prefix and semicolon suffix.
pub fn render_variable_declarators(
    prefix: &str,
    items: &[String],
    suffix: &str,
    wraps: bool,
    indent: &str,
) -> String {
    if items.is_empty() {
        return format!("{prefix}{suffix}");
    }
    if !wraps {
        return format!("{prefix}{}{suffix}", items.join(", "));
    }
    let mut out = String::from(prefix);
    out.push_str(&items[0]);
    for item in &items[1..] {
        out.push(',');
        out.push('\n');
        out.push_str(indent);
        out.push_str(item);
    }
    out.push_str(suffix);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wrapping_rules_are_validated_and_have_stable_defaults() {
        let array = ArrayWrapping::default();
        assert!(array.valid());
        assert!(array.is_default());
        assert!(array.new_line_after_open_bracket);
        assert!(array.closing_bracket_on_new_line);
        assert!(!array.align_when_multiline);
        assert_eq!(array.strategy, WrapStrategy::WrapIfNecessary);
        assert!(ObjectWrapping::default().valid());
        assert!(VariableWrapping::default().valid());
        assert!(ImportWrapping::default().valid());
        let union = UnionIntersectionWrapping::default();
        assert!(union.valid());
        assert!(!union.align_when_multiline);

        assert!(!WrapStrategy::DoNotWrap.should_wrap(false));
        assert!(!WrapStrategy::DoNotWrap.should_wrap(true));
        assert!(WrapStrategy::WrapIfNecessary.should_wrap(false));
        assert!(!WrapStrategy::WrapIfNecessary.should_wrap(true));
        assert!(WrapStrategy::ChopDownIfLong.should_wrap(false));
        assert!(!WrapStrategy::ChopDownIfLong.should_wrap(true));
        assert!(WrapStrategy::WrapAlways.should_wrap(true));
    }

    #[test]
    fn wrapping_rules_reject_unknown_strategy_names() {
        assert!(serde_json::from_str::<ArrayWrapping>(r#"{"strategy":"Sideways"}"#).is_err());
        assert!(
            serde_json::from_str::<UnionIntersectionWrapping>(r#"{"strategy":"Sideways"}"#)
                .is_err()
        );
    }

    #[test]
    fn shared_renderers_match_preview_and_formatter_layouts() {
        let items = vec!["alpha".to_owned(), "beta".to_owned()];
        assert_eq!(
            render_delimited_list(
                "[", "]", &items, ",", false, false, "", "", true, true, false
            ),
            "[alpha, beta]"
        );
        assert_eq!(
            render_delimited_list(
                "[", "]", &items, ",", false, true, "", "  ", true, true, true
            ),
            "[\n  alpha,\n  beta,\n]"
        );
        assert_eq!(
            render_delimited_list(
                "[", "]", &items, ",", false, true, "", "  ", false, false, false
            ),
            "[alpha,\n  beta]"
        );
        assert_eq!(
            render_delimited_list(
                "{", "}", &items, ",", true, false, "", "", true, true, false
            ),
            "{ alpha, beta }"
        );
        let types = vec!["Alpha".to_owned(), "Beta".to_owned()];
        assert_eq!(
            render_union_members("|", &types, false, true, false, "  ", None),
            " Alpha | Beta"
        );
        assert_eq!(
            render_union_members("|", &types, true, true, false, "  ", None),
            "\n  | Alpha\n  | Beta"
        );
        assert_eq!(
            render_union_members("|", &types, true, true, false, "", Some("      ")),
            " Alpha\n      | Beta"
        );
        assert_eq!(
            render_union_members("&", &types, true, true, true, "  ", None),
            " Alpha &\n  Beta"
        );
        assert_eq!(
            render_union_members("&", &types, true, true, true, "", Some("      ")),
            " Alpha &\n      Beta"
        );
        assert_eq!(
            render_variable_declarators("let ", &items, ";", false, "  "),
            "let alpha, beta;"
        );
        assert_eq!(
            render_variable_declarators("let ", &items, ";", true, "  "),
            "let alpha,\n  beta;"
        );
    }
}
