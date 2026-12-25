//! Semantic spans belong to a specific revision in a specific editor group.
use super::*;
use nsh_base::editor::{EditorDecoration, EditorPosition, EditorRange, EditorToken};
use nsh_core::element::StyleRefinement;

#[derive(Default, Clone)]
struct Tokens(std::collections::HashMap<GroupId, Vec<SemanticToken>>);

pub(crate) fn watch_semantics(split: impl Into<GroupId>) {
    let split = split.into();
    let lane = if split.is_primary() {
        Query::SemanticPrimary
    } else {
        Query::SemanticSplit
    };
    let snapshot = computed(move || {
        let f = plugin_file(pane_file_index(split)?)?;
        let text = f
            .content
            .filter(|text| !text.is_empty() && text.len() <= 1024 * 1024)?;
        Some((f.full_path, text))
    });
    effect(move || {
        let next = snapshot.get();
        untracked(|| {
            lane.cancel();
            let publish = move |tokens| {
                crate::projects::local::<Tokens>().update(|d| {
                    d.0.insert(split, tokens);
                })
            };
            publish(Vec::new());
            let Some((path, text)) = next else { return };
            let lsp = app_services().lsp;
            lane.schedule(
                move |_, ticket| {
                    let text = super::super::format::display(text);
                    lsp.semantic_tokens(&path, &text, ticket.flag())
                        .map_err(|e| e.to_string())
                },
                move |result| match result {
                    Ok(items) => publish(items),
                    Err(e) => log::debug!("Semantic tokens: {e}"),
                },
            );
        });
    });
}

fn decorate(token: &SemanticToken) -> Option<EditorDecoration> {
    use EditorToken::*;
    let has = |s: &str| token.modifiers.iter().any(|m| m == s);
    let muted = matches!(
        token.token_type.as_str(),
        "inactiveCode" | "inactive" | "comment.inactive"
    ) || has("inactive")
        || has("inactiveCode")
        || has("unused")
        || has("unnecessary");
    let mut d = EditorDecoration::default();
    let pos = |p: TextPosition| EditorPosition::new(p.line, p.column);
    d.range = EditorRange::new(pos(token.range.start), pos(token.range.end));
    d.token = if muted {
        Some(Comment)
    } else {
        match token.token_type.as_str() {
            "type" | "class" | "interface" | "enum" | "struct" | "typeParameter" | "namespace" => {
                Some(Built)
            }
            "function" | "method" | "macro" => Some(Title),
            "keyword" | "modifier" => Some(Keyword),
            "number" | "enumMember" => Some(Number),
            "string" | "regexp" => Some(String),
            "comment" => Some(Comment),
            "decorator" | "property" | "event" | "parameter" => Some(Attr),
            "variable" if has("readonly") || has("static") => Some(Attr),
            _ => None,
        }
    };
    let mut style = StyleRefinement::default();
    let mut styled = false;
    if muted {
        style = style.text_color(nsh_base::theme().muted_foreground);
        styled = true;
    }
    if has("deprecated") {
        style = style.line_through();
        styled = true;
    }
    if !muted && !has("readonly") && (has("modification") || has("mutable")) {
        style = style.underline();
        styled = true;
    }
    if styled {
        d.style = Some(style.into())
    }
    (styled || d.token.is_some()).then_some(d)
}

pub(crate) fn semantic_decorations(split: impl Into<GroupId>) -> Vec<EditorDecoration> {
    let split = split.into();
    crate::projects::local::<Tokens>().with(|d| {
        d.0.get(&split)
            .map(|tokens| tokens.iter().filter_map(decorate).collect())
            .unwrap_or_default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn server_roles_and_modifiers_preserve_the_exact_utf16_span() {
        let mut token = SemanticToken {
            range: TextRange {
                start: TextPosition { line: 4, column: 3 },
                end: TextPosition { line: 4, column: 8 },
            },
            token_type: "method".into(),
            modifiers: vec!["deprecated".into()],
        };
        let mark = decorate(&token).unwrap();
        assert_eq!(mark.range.start, EditorPosition::new(4, 3));
        assert_eq!(mark.range.end, EditorPosition::new(4, 8));
        assert_eq!(mark.token, Some(EditorToken::Title));
        assert!(mark.style.is_some());
        token.token_type = "variable".into();
        token.modifiers.clear();
        assert!(decorate(&token).is_none());
        token.modifiers.push("mutable".into());
        assert!(decorate(&token).unwrap().style.is_some());
        token.modifiers.push("readonly".into());
        assert!(decorate(&token).unwrap().style.is_none());
    }
}
