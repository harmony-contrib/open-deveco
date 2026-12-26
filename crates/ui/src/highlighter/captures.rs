//! Project capture ranges onto NSH's sorted, non-overlapping per-line tokens.
//! NSH otherwise clips each range at the previous token's end, hiding the
//! identifier inside an interpolation or the escape inside a string.
use std::{cmp::Reverse, collections::BinaryHeap, ops::Range};

use nsh_base::editor::EditorToken;
use open_deveco_core::PluginHighlight;

use super::{ColoredRanges, Colors, SyntaxStyle, Tokens};

fn scope_token(scope: &str) -> Option<EditorToken> {
    use EditorToken::*;
    let scope = scope.trim_start_matches('@');
    let mut parts = scope.split('.');
    let primary = parts.next()?;
    let secondary = parts.next().unwrap_or_default();
    let qualifier = parts.next().unwrap_or_default();
    // Handle specific scopes before NSH's prefix matches (e.g. entity.name).
    match (primary, secondary, qualifier) {
        ("invalid" | "error" | "ERROR", _, _) => Some(Deletion),
        ("class" | "struct" | "enum" | "interface" | "typeParameter" | "macro", _, _)
        | ("function", "builtin" | "macro" | "special", _)
        | ("entity", "name", "type" | "class" | "interface" | "enum" | "struct")
        | ("support", "class", _)
        | ("storage", "type", "primitive") => Some(Built),
        (
            "decorator" | "annotation" | "enumMember" | "event" | "member" | "variant" | "embedded"
            | "primary",
            _,
            _,
        )
        | ("entity", "name", "label" | "attribute" | "constant" | "variable" | "decorator")
        | ("support", "variable" | "constant", _)
        | ("variable", _, _) => Some(Attr),
        ("modifier" | "operator" | "preproc" | "directive" | "conditional", _, _)
        | ("punctuation", "section", "interpolation" | "embedded")
        | ("punctuation", "special" | "list_marker", _)
        | ("string", "special", "symbol")
        | ("constant", "character", "escape")
        | ("string", "escape", _) => Some(Keyword),
        ("emphasis", "strong", _)
        | ("link_text", _, _)
        | ("markup", "heading", _)
        | ("text", "title", _) => Some(Title),
        ("regex" | "characterLiteral" | "link_uri", _, _)
        | ("emphasis", _, _)
        | ("markup", "raw" | "link", _)
        | ("constant", "character", _) => Some(String),
        ("literal" | "integer" | "numeric", _, _) => Some(Number),
        _ => EditorToken::from_scope(scope),
    }
}

/// TextMate can emit a stack such as "source.ts meta.call entity.name.function".
/// Walk inwards first, skipping transparent structural scopes.
pub(super) fn editor_token(scope: &str) -> Option<EditorToken> {
    scope.split_ascii_whitespace().rev().find_map(scope_token)
}

fn token_role(token: Option<EditorToken>) -> Option<&'static str> {
    Some(match token? {
        EditorToken::Keyword => "keyword",
        EditorToken::Comment => "comment",
        EditorToken::Number => "number",
        EditorToken::String => "string",
        EditorToken::Title => "type",
        EditorToken::Attr => "attribute",
        EditorToken::Built => "builtin",
        EditorToken::Deletion => "invalid",
    })
}

/// Prefer the most specific capture name, then its parents, then the
/// traditional seven theme keys. This happens only on the parser worker.
fn theme_color<'a>(
    theme: &'a Colors,
    scope: &str,
    token: Option<EditorToken>,
) -> Option<&'a SyntaxStyle> {
    if theme
        .first_key_value()
        .is_some_and(|(key, _)| key.starts_with('!'))
    {
        let name = match token {
            Some(EditorToken::Keyword) => "!keyword",
            Some(EditorToken::Comment) => "!comment",
            Some(EditorToken::Number) => "!number",
            Some(EditorToken::String) => "!string",
            Some(EditorToken::Title) => "!title",
            Some(EditorToken::Attr) => "!attribute",
            Some(EditorToken::Built) => "!type",
            _ => "",
        };
        if let Some(style) = theme.get(name) {
            return Some(style);
        }
    }
    for name in scope.split_ascii_whitespace().rev() {
        let mut key = name.trim_start_matches('@');
        loop {
            if let Some(color) = theme.get(key) {
                return Some(color);
            }
            let Some((prefix, _)) = key.rsplit_once('.') else {
                break;
            };
            key = prefix;
        }
    }
    let key = token_role(token)?;
    if let Some(style) = theme.get(key) {
        return Some(style);
    }
    match key {
        "title" => theme.get("function"),
        "builtin" => theme.get("type"),
        "attribute" => theme.get("property").or_else(|| theme.get("variable")),
        _ => None,
    }
}

#[derive(Default)]
pub(super) struct Captures {
    pub(super) tokens: Tokens,
    pub(super) colors: ColoredRanges,
    cursor: usize,
}

impl Captures {
    pub(super) fn new(source: &str, spans: Vec<PluginHighlight>, theme: Option<&Colors>) -> Self {
        let mut captures = Vec::with_capacity(spans.len());
        for (order, span) in spans.into_iter().enumerate() {
            if span.range.is_empty() || source.get(span.range.clone()).is_none() {
                continue;
            }
            let token = editor_token(&span.scope);
            let color = theme.and_then(|theme| theme_color(theme, &span.scope, token));
            // A theme may address a capture NSH has no built-in token for.
            if token.is_some() || color.is_some() {
                captures.push((span.range, token, order, color));
            }
        }
        captures.sort_unstable_by_key(|(range, ..)| range.start);
        let mut tokens: Tokens = Vec::with_capacity(captures.len());
        // The narrowest capture wins. The later query wins an exact tie.
        // Each capture enters and leaves the heap once, including pathological
        // overlapping queries. We never expand a multiline span per line.
        let mut colors = ColoredRanges::new();
        let mut active = BinaryHeap::new();
        let mut next = 0;
        let mut at = 0;
        while next < captures.len() || !active.is_empty() {
            while let Some((range, _, order, _)) = captures.get(next)
                && range.start <= at
            {
                active.push((Reverse(range.len()), *order, next));
                next += 1;
            }
            let upcoming = captures.get(next).map_or(source.len(), |(r, ..)| r.start);
            let Some(&(_, _, index)) = active.peek() else {
                at = upcoming;
                continue;
            };
            let (range, token, _, color) = &captures[index];
            if range.end <= at {
                active.pop();
                continue;
            }
            let end = range.end.min(upcoming);
            if let Some(color) = *color {
                if let Some((previous, previous_color)) = colors.last_mut()
                    && previous.end == at
                    && previous_color == color
                {
                    previous.end = end;
                } else {
                    colors.push((at..end, *color));
                }
            }
            if let Some(token) = token {
                if let Some((last, kind)) = tokens.last_mut()
                    && *kind == *token
                    && last.end == at
                {
                    last.end = end;
                } else {
                    tokens.push((at..end, *token));
                }
            }
            at = end;
        }
        Self {
            tokens,
            colors,
            cursor: 0,
        }
    }

    /// Called in increasing line order, excluding the line terminator.
    pub(super) fn line(
        &mut self,
        line: Range<usize>,
    ) -> impl Iterator<Item = (Range<usize>, EditorToken)> + '_ {
        while self
            .tokens
            .get(self.cursor)
            .is_some_and(|(r, _)| r.end <= line.start)
        {
            self.cursor += 1;
        }
        self.tokens[self.cursor..]
            .iter()
            .take_while(move |(r, _)| r.start < line.end)
            .filter_map(move |(r, token)| {
                let range = r.start.saturating_sub(line.start)..r.end.min(line.end) - line.start;
                (!range.is_empty()).then_some((range, *token))
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nsh_core::prelude::Hsla;

    fn capture(range: Range<usize>, scope: &str) -> PluginHighlight {
        PluginHighlight {
            range,
            scope: scope.into(),
        }
    }

    #[test]
    fn nested_and_crossing_scopes_restore_outer_tokens_at_utf8_boundaries() {
        let src = "aébcdefgh";
        let spans = vec![
            capture(3..7, "keyword"),
            capture(0..src.len(), "string"),
            capture(5..8, "function"),
            capture(4..5, "number"),
            capture(4..5, "@variable.member"),
            capture(2..3, "invalid"), // inside é
            capture(0..99, "invalid"),
            capture(6..6, "invalid"),
        ];
        let mut tokens = Captures::new(src, spans, None);
        let actual = tokens
            .line(0..src.len())
            .map(|(r, t)| (&src[r], t))
            .collect::<Vec<_>>();
        assert_eq!(
            actual,
            vec![
                ("aé", EditorToken::String),
                ("b", EditorToken::Keyword),
                ("c", EditorToken::Attr),
                ("def", EditorToken::Title),
                ("gh", EditorToken::String)
            ]
        );
    }

    #[test]
    fn themes_see_exact_names_parent_scopes_and_scopes_without_editor_tokens() {
        let tint = |i| SyntaxStyle::from(Hsla::parse_hex(&format!("#{i:06x}")).unwrap());
        let colors = Colors::from([
            ("function".into(), tint(1)),
            ("function.method".into(), tint(2)),
            ("punctuation.bracket".into(), tint(3)),
            ("attribute".into(), tint(4)),
        ]);
        let parsed = Captures::new(
            "f(x)",
            vec![
                capture(0..4, "function.method.call"),
                capture(1..2, "@punctuation.bracket"),
                capture(2..3, "@variable.parameter"),
                capture(3..4, "function"),
            ],
            Some(&colors),
        );
        assert_eq!(
            parsed.colors,
            vec![
                (0..1, tint(2)),
                (1..2, tint(3)),
                (2..3, tint(4)),
                (3..4, tint(1))
            ]
        );
    }

    #[test]
    fn exact_colors_extend_beyond_the_first_512_ranges() {
        let tint = SyntaxStyle::from(Hsla::parse_hex("#11335580").unwrap());
        let theme = Colors::from([("function.method".into(), tint)]);
        let spans = (0..1024)
            .map(|line| capture(line * 2..line * 2 + 1, "function.method"))
            .collect();
        let captures = Captures::new(&"x\n".repeat(1024), spans, Some(&theme));
        assert_eq!(captures.colors.len(), 1024);
        assert_eq!(captures.colors[1023], (2046..2047, tint));
    }

    #[test]
    fn multiline_scopes_skip_newlines_and_empty_rows() {
        let src = "a\n\n中文\nz";
        let mut tokens = Captures::new(
            src,
            vec![capture(0..src.len(), "comment"), capture(3..6, "@type")],
            None,
        );
        assert_eq!(
            tokens.line(0..1).collect::<Tokens>(),
            vec![(0..1, EditorToken::Comment)]
        );
        assert_eq!(tokens.line(2..2).count(), 0);
        assert_eq!(
            tokens.line(3..9).collect::<Tokens>(),
            vec![(0..3, EditorToken::Built), (3..6, EditorToken::Comment)]
        );
        assert_eq!(
            tokens.line(10..11).collect::<Tokens>(),
            vec![(0..1, EditorToken::Comment)]
        );
    }

    #[test]
    fn tree_sitter_textmate_and_semantic_scopes_share_the_editor_palette() {
        use EditorToken::*;
        for (scope, expected) in [
            ("source.test meta.call entity.name.function.test", Title),
            ("@function.method.call", Title),
            ("@type.builtin", Built),
            ("@class", Built),
            ("entity.name.type.class.ts", Built),
            ("keyword.control.loop", Keyword),
            ("constant.character.escape.js", Keyword),
            ("comment.block.documentation", Comment),
            ("@variable.other.member", Attr),
            ("@variable.parameter", Attr),
            ("support.type.property-name.css", Attr),
            ("constant.numeric.hex", Number),
            ("regexp", String),
            ("@ERROR", Deletion),
        ] {
            assert_eq!(editor_token(scope), Some(expected), "{scope}");
        }
        assert_eq!(editor_token("source.test meta.block.test"), None);
    }

    #[test]
    fn zed_captures_aliases_and_large_span_counts_preserve_all_styles() {
        let mut italic_comment = SyntaxStyle::from(Hsla::parse_hex("#6c7086").unwrap());
        italic_comment.italic = true;
        let mut bold_keyword = SyntaxStyle::from(Hsla::parse_hex("#cba6f7").unwrap());
        bold_keyword.bold = true;
        let punct = SyntaxStyle::from(Hsla::parse_hex("#9399b2").unwrap());
        let fn_tint = SyntaxStyle::from(Hsla::parse_hex("#89b4fa").unwrap());
        let type_tint = SyntaxStyle::from(Hsla::parse_hex("#f9e2af").unwrap());
        let prop_tint = SyntaxStyle::from(Hsla::parse_hex("#74c7ec").unwrap());

        let theme = Colors::from([
            ("comment".into(), italic_comment),
            ("keyword".into(), bold_keyword),
            ("punctuation".into(), punct),
            ("function".into(), fn_tint),
            ("type".into(), type_tint),
            ("property".into(), prop_tint),
        ]);

        // Dotted fallback (punctuation.delimiter -> punctuation, keyword.control -> keyword)
        // plus role aliases (link_text -> Title -> function, variant -> Attr -> property,
        // function.special -> Built -> type) and extended Zed captures.
        let src = "fn_a(),var+Ty*b*//c";
        let spans = vec![
            capture(0..4, "@function.method"),
            capture(4..5, "@punctuation.bracket"),
            capture(5..6, "@punctuation.delimiter"),
            capture(6..7, "@punctuation.list_marker"),
            capture(7..10, "@variant"),
            capture(10..11, "@operator"),
            capture(11..13, "@type.interface"),
            capture(13..16, "@link_text"),
            capture(16..19, "@comment.doc"),
        ];
        let parsed = Captures::new(src, spans, Some(&theme));
        assert_eq!(parsed.colors[0], (0..4, fn_tint));
        assert_eq!(parsed.colors[1], (4..7, punct));
        assert_eq!(parsed.colors[2], (7..10, prop_tint));
        assert_eq!(parsed.colors[3], (10..11, bold_keyword));
        assert_eq!(parsed.colors[4], (11..16, type_tint));
        assert_eq!(parsed.colors[5], (16..19, italic_comment));

        // When a theme omits `punctuation`, list_marker/special fall back to `keyword`.
        let no_punct = Colors::from([("keyword".into(), bold_keyword)]);
        let fallback = Captures::new(
            "-!",
            vec![
                capture(0..1, "@punctuation.list_marker"),
                capture(1..2, "@punctuation.special"),
            ],
            Some(&no_punct),
        );
        assert_eq!(fallback.colors, vec![(0..2, bold_keyword)]);

        for (scope, expected) in [
            ("@embedded", EditorToken::Attr),
            ("@emphasis", EditorToken::String),
            ("@emphasis.strong", EditorToken::Title),
            ("@enum", EditorToken::Built),
            ("@function.special", EditorToken::Built),
            ("@link_text", EditorToken::Title),
            ("@link_uri", EditorToken::String),
            ("@preproc", EditorToken::Keyword),
            ("@primary", EditorToken::Attr),
            ("@punctuation.list_marker", EditorToken::Keyword),
            ("@type.super", EditorToken::Built),
            ("@variable.special", EditorToken::Attr),
            ("@variant", EditorToken::Attr),
        ] {
            assert_eq!(editor_token(scope), Some(expected), "{scope}");
        }

        // Verify >40,000 captures (past both 512 and previous 32,768 cutoff) are NOT truncated.
        let total = 40_960usize;
        let large_src = "fn();\n".repeat(total / 3);
        let mut many_spans = Vec::with_capacity(total);
        for line in 0..(total / 3) {
            let base = line * 6;
            many_spans.push(capture(base..base + 2, "@keyword.function"));
            many_spans.push(capture(base + 2..base + 4, "@punctuation.bracket"));
            many_spans.push(capture(base + 4..base + 5, "@punctuation.delimiter"));
        }
        let full = Captures::new(&large_src, many_spans, Some(&theme));
        assert_eq!(full.colors.len(), (total / 3) * 2);
        let last_base = (total / 3 - 1) * 6;
        assert_eq!(
            full.colors.last().cloned(),
            Some((last_base + 2..last_base + 5, punct))
        );
    }
}
