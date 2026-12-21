//! Both dialects have punctuation and declarations that are not TypeScript.
use crate::engine::{Item, Snapshot};
use open_deveco_interop::idl::{Dialect, Schema};

pub(super) fn snapshot(dialect: Dialect, text: &str) -> Snapshot {
    let schema = Schema::parse(dialect, text);
    let lines: Vec<_> = text.match_indices('\n').map(|(i, _)| i).collect();
    let line = |byte| lines.partition_point(|&end| end < byte) as u32;
    let mut out = Snapshot {
        has_syntax_errors: !schema.errors.is_empty(),
        tokens: schema
            .tokens
            .iter()
            .chain(&schema.comments)
            .map(|t| (t.range.clone(), t.scope.into()))
            .collect(),
        items: schema
            .items()
            .map(|(item, _)| Item {
                extent: item.range.clone(),
                name: item.name.range.clone(),
                kind: item.kind.into(),
            })
            .collect(),
        ..Default::default()
    };
    out.tokens.sort_by_key(|(span, _)| span.start);
    for (start, end) in &schema.brackets {
        if &text[start.clone()] == "{" {
            out.indents.push(start.start..end.end);
            out.folds.push((line(start.start), line(end.start)));
        }
    }
    for comment in &schema.comments {
        out.folds
            .push((line(comment.range.start), line(comment.range.end)));
    }
    out.brackets = schema.brackets;
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::SyntaxManager;
    use open_deveco_core::SyntaxService;
    use std::path::Path;

    #[test]
    fn dialects_preserve_native_syntax_and_member_scopes() {
        let manager = SyntaxManager::default();
        for (lang, text, keyword, member) in [
            (
                "idl",
                "sequenceable org.demo.Record;\ninterface org.demo.IApi {\n int Read([in] int key, [out] Record result);\n}",
                "out",
                "Read",
            ),
            (
                "taihe",
                "from api.model use Item;\nstruct Page {\n items: Array<Item>;\n}\nunion Result { page: Page; error: String; }",
                "use",
                "items",
            ),
        ] {
            let path = Path::new("test").with_extension(lang);
            let tree = manager.structure(lang, &path, text).unwrap();
            assert!(!tree.has_syntax_errors);
            assert_eq!(tree.outline[1].name, member);
            assert_eq!(tree.outline[1].depth, 1);
            assert_eq!(tree.folds.len(), 1);
            assert!(
                manager
                    .highlight(lang, text)
                    .unwrap()
                    .iter()
                    .any(|t| &text[t.range.clone()] == keyword && t.scope == "keyword")
            );
        }
        assert!(snapshot(Dialect::Taihe, "struct Broken { name: ; }").has_syntax_errors);
    }
}
