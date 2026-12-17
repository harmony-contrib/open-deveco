//! Build a proposal over one immutable syntax tree. Operations use indices
//! from that tree, including both ends of moves and copies. Nothing is applied
//! while building the plan. Return the finished edits to the refactoring host
//! for independent validation and preview.
//!
//! ```no_run
//! use open_deveco_plugin_sdk::{Request, host, psi::{PsiEdit, PsiEditor}};
//!
//! fn propose(request: &Request) -> Result<Vec<PsiEdit>, String> {
//!     let tree = host::syntax_tree("arkts")?;
//!     let index = tree.iter().position(|node| {
//!         node.kind == "identifier" && node.text(&request.text) == Some("count")
//!     }).ok_or("Identifier not found")?;
//!     PsiEditor::new(&request.text, &tree).replace(index, "total").finish()
//! }
//! ```

pub use crate::api::psi::{PsiAction, PsiEdit, PsiNode};
use crate::{api::psi, host::SyntaxNode};

/// A chainable, single-document plan builder. All indices address the same
/// original snapshot. [`Self::finish`] returns the first construction error
/// or validates the whole plan, including overlapping operations.
#[must_use = "call finish() to validate a PSI proposal"]
pub struct PsiEditor<'a> {
    source: &'a str,
    tree: &'a [SyntaxNode],
    edits: Vec<PsiEdit>,
    error: Option<String>,
    bytes: usize,
}

impl<'a> PsiEditor<'a> {
    pub fn new(source: &'a str, tree: &'a [SyntaxNode]) -> Self {
        Self {
            source,
            tree,
            edits: Vec::new(),
            error: None,
            bytes: 0,
        }
    }

    /// Replace a node including all of its descendants.
    pub fn replace(self, index: usize, text: impl Into<String>) -> Self {
        self.edit(index, |_| Ok(PsiAction::Replace { text: text.into() }))
    }

    /// Remove only the selected node. Separators and trivia outside it remain.
    pub fn delete(self, index: usize) -> Self {
        self.edit(index, |_| Ok(PsiAction::Delete {}))
    }

    pub fn insert_before(self, index: usize, text: impl Into<String>) -> Self {
        self.edit(index, |_| Ok(PsiAction::InsertBefore { text: text.into() }))
    }

    pub fn insert_after(self, index: usize, text: impl Into<String>) -> Self {
        self.edit(index, |_| Ok(PsiAction::InsertAfter { text: text.into() }))
    }

    /// Keep the original source between the supplied prefix and suffix.
    pub fn wrap(self, index: usize, prefix: impl Into<String>, suffix: impl Into<String>) -> Self {
        self.edit(index, |_| {
            Ok(PsiAction::Wrap {
                prefix: prefix.into(),
                suffix: suffix.into(),
            })
        })
    }

    /// Move a node to the start of a disjoint node, preserving its exact text.
    pub fn move_before(self, index: usize, target: usize) -> Self {
        self.edit(index, |editor| {
            Ok(PsiAction::MoveBefore {
                target: editor.node(target)?,
            })
        })
    }

    pub fn move_after(self, index: usize, target: usize) -> Self {
        self.edit(index, |editor| {
            Ok(PsiAction::MoveAfter {
                target: editor.node(target)?,
            })
        })
    }

    pub fn copy_before(self, index: usize, target: usize) -> Self {
        self.edit(index, |editor| {
            Ok(PsiAction::CopyBefore {
                target: editor.node(target)?,
            })
        })
    }

    pub fn copy_after(self, index: usize, target: usize) -> Self {
        self.edit(index, |editor| {
            Ok(PsiAction::CopyAfter {
                target: editor.node(target)?,
            })
        })
    }

    fn node(&self, index: usize) -> Result<PsiNode, String> {
        PsiNode::capture(self.source, self.tree, index)
    }

    fn edit(mut self, index: usize, make: impl FnOnce(&Self) -> Result<PsiAction, String>) -> Self {
        if self.error.is_none() {
            let result = self.node(index).and_then(|node| {
                let action = make(&self)?;
                use PsiAction::*;
                let extra = match &action {
                    Replace { text } | InsertBefore { text } | InsertAfter { text } => text.len(),
                    Wrap { prefix, suffix } => prefix.len() + suffix.len(),
                    MoveBefore { target }
                    | MoveAfter { target }
                    | CopyBefore { target }
                    | CopyAfter { target } => target.text.len(),
                    Delete {} => 0,
                };
                // Bound retained source copies even for overlapping proposals.
                self.bytes += node.text.len() + extra;
                if self.edits.len() >= psi::MAX_EDITS || self.bytes > 4 << 20 {
                    return Err("PSI proposal exceeds the operation or payload limit".to_owned());
                }
                self.edits.push(PsiEdit { node, action });
                Ok(())
            });
            self.error = result.err();
        }
        self
    }

    /// Return the validated node operations, never untrusted raw byte ranges.
    pub fn finish(self) -> Result<Vec<PsiEdit>, String> {
        if let Some(error) = self.error {
            return Err(error);
        }
        psi::resolve(self.source, self.tree, &self.edits)?;
        Ok(self.edits)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SOURCE: &str = "α β γ";

    fn nodes() -> Vec<SyntaxNode> {
        let node = |parent, start, end| SyntaxNode {
            parent,
            kind: "identifier".into(),
            field: None,
            start,
            end,
        };
        vec![
            node(None, 0, 8),
            node(Some(0), 0, 2),
            node(Some(0), 3, 5),
            node(Some(0), 6, 8),
        ]
    }

    fn preview(editor: PsiEditor<'_>) -> String {
        let plan = editor.finish().unwrap();
        let mut result = SOURCE.to_string();
        for (range, text) in psi::resolve(SOURCE, &nodes(), &plan)
            .unwrap()
            .into_iter()
            .rev()
        {
            result.replace_range(range, &text);
        }
        result
    }

    #[test]
    fn edit_chains_keep_original_utf8_indices() {
        let tree = nodes();
        let editor = || PsiEditor::new(SOURCE, &tree);
        assert_eq!(
            preview(editor().wrap(3, "[", "]").replace(1, "first").delete(2)),
            "first  [γ]"
        );
        assert_eq!(
            preview(editor().insert_before(1, "{").insert_after(3, "}")),
            "{α β γ}"
        );
        assert_eq!(preview(editor().copy_before(3, 1)), "γα β γ");
        assert_eq!(preview(editor().copy_after(1, 3)), "α β γα");
        assert_eq!(preview(editor().move_before(3, 1)), "γα β ");
        assert_eq!(preview(editor().move_after(1, 3)), " β γα");
    }

    #[test]
    fn invalid_operations_fail_before_returning_a_partial_plan() {
        let tree = nodes();
        let editor = || PsiEditor::new(SOURCE, &tree);
        assert!(editor().delete(0).replace(1, "x").finish().is_err());
        assert!(editor().copy_after(1, usize::MAX).finish().is_err());
        assert!(
            editor()
                .replace(1, "x")
                .delete(400)
                .delete(2)
                .finish()
                .is_err()
        );
        assert!(editor().move_after(0, 1).finish().is_err());
        assert!(editor().wrap(2, "", "").finish().is_err());
    }
}
