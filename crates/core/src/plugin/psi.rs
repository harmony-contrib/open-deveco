//! Declarative edits over a single immutable syntax tree. The host must first
//! verify the document identity, generation, revision and complete original
//! text, then reparse that text with the approved grammar before calling
//! [`resolve`]. No plugin-supplied byte offset is used as an edit coordinate.

use super::host::SyntaxNode;
use serde::{Deserialize, Serialize};
use std::ops::Range;

const DOCUMENT_LIMIT: usize = 512 << 10;
/// A move may produce two text edits.
pub const MAX_EDITS: usize = 256;

/// A node identity and the exact source the plugin observed at that node.
/// The host compares both to its own tree. The snapshot does not grant access.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PsiNode {
    pub index: u32,
    pub expected: SyntaxNode,
    pub text: String,
}

/// The source is `PsiEdit::node`. Move and copy destinations belong to the
/// same tree. All operations observe the original document simultaneously.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "camelCase", deny_unknown_fields)]
pub enum PsiAction {
    Replace { text: String },
    Delete {},
    InsertBefore { text: String },
    InsertAfter { text: String },
    Wrap { prefix: String, suffix: String },
    MoveBefore { target: PsiNode },
    MoveAfter { target: PsiNode },
    CopyBefore { target: PsiNode },
    CopyAfter { target: PsiNode },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PsiEdit {
    pub node: PsiNode,
    pub action: PsiAction,
}

impl PsiNode {
    /// Capture a nonempty node for a later plan. The receiver must still
    /// validate the entire tree and recheck both the descriptor and text.
    pub fn capture(text: &str, nodes: &[SyntaxNode], index: usize) -> Result<Self, String> {
        let node = nodes.get(index).ok_or("Unknown PSI node")?;
        if index >= 4096 || text.len() > DOCUMENT_LIMIT {
            return Err("PSI document or node limit exceeded".into());
        }
        let source = node
            .text(text)
            .filter(|s| !s.is_empty())
            .ok_or("Invalid or empty PSI node")?;
        Ok(Self {
            index: index as u32,
            expected: node.clone(),
            text: source.into(),
        })
    }

    fn locate(&self, text: &str, nodes: &[SyntaxNode]) -> Result<Range<usize>, String> {
        let node = nodes.get(self.index as usize).ok_or("Unknown PSI node")?;
        if node != &self.expected
            || self.text.is_empty()
            || node.text(text) != Some(self.text.as_str())
        {
            return Err(format!("Stale or mismatched PSI node {}", self.index));
        }
        Ok(node.start..node.end)
    }
}

fn validate_tree(text: &str, nodes: &[SyntaxNode]) -> Result<(), String> {
    if text.len() > DOCUMENT_LIMIT || nodes.is_empty() || nodes.len() > 4096 {
        return Err("Invalid PSI document or tree size".into());
    }
    // Parents precede children. Checking sibling order separately allows
    // identical ranges along a parent chain, e.g. single-child wrappers.
    let mut last_end = vec![0; nodes.len()];
    for (index, node) in nodes.iter().enumerate() {
        if node.kind.is_empty() || node.text(text).is_none() {
            return Err(format!("Invalid PSI node {index}"));
        }
        match node.parent {
            None if index == 0 => (),
            Some(parent) if (parent as usize) < index => {
                let parent = parent as usize;
                if node.start < nodes[parent].start
                    || node.end > nodes[parent].end
                    || node.start < last_end[parent]
                {
                    return Err(format!("Invalid PSI child range at node {index}"));
                }
                last_end[parent] = node.end;
            }
            _ => return Err(format!("Invalid PSI parent at node {index}")),
        }
    }
    Ok(())
}

/// Validate host-produced PSI query results against `text` without enforcing the legacy 4096-node whole-tree cap.
pub fn validate_query_result(
    text: &str,
    result: &super::host::PsiQueryResult,
) -> Result<(), String> {
    for m in &result.matches {
        for cap in &m.captures {
            let n = &cap.node;
            if n.kind.is_empty() || n.slice(text).is_none() {
                return Err(format!("Invalid PSI capture `{}` range", cap.name));
            }
        }
    }
    Ok(())
}

/// Validate a bounded CST/PSI subtree slice against `text`, checking parent ordering without whole-document truncation.
pub fn validate_subtree(text: &str, subtree: &super::host::PsiSubtree) -> Result<(), String> {
    let mut last_end = vec![0usize; subtree.nodes.len()];
    for (index, node) in subtree.nodes.iter().enumerate() {
        if node.kind.is_empty() || node.slice(text).is_none() {
            return Err(format!("Invalid PSI subtree node {index}"));
        }
        match node.parent {
            None if index == 0 => (),
            Some(parent) if (parent as usize) < index => {
                let p = parent as usize;
                if node.start < subtree.nodes[p].start
                    || node.end > subtree.nodes[p].end
                    || node.start < last_end[p]
                {
                    return Err(format!("Invalid PSI subtree child range at node {index}"));
                }
                last_end[p] = node.end;
            }
            _ => return Err(format!("Invalid PSI subtree parent at node {index}")),
        }
    }
    Ok(())
}

/// Resolve against a newly acquired, trusted syntax tree. The returned ranges
/// are sorted by ascending start and operate on the *original* UTF-8 text.
/// Apply in reverse order after preview and another revision check. There is
/// no partial success. Insertions at a replacement boundary are ambiguous and
/// must be folded into the replacement by the proposal author.
pub fn resolve(
    text: &str,
    nodes: &[SyntaxNode],
    edits: &[PsiEdit],
) -> Result<Vec<(Range<usize>, String)>, String> {
    if edits.is_empty() {
        return Ok(vec![]);
    }
    if edits.len() > MAX_EDITS {
        return Err("Too many PSI operations".into());
    }
    validate_tree(text, nodes)?;
    let mut changes = Vec::with_capacity(edits.len());
    let mut inserted = 0usize;
    // Bound each allocation before copying any plugin-supplied or source text.
    let mut add = |range: Range<usize>, replacement: &str| -> Result<(), String> {
        inserted = inserted.saturating_add(replacement.len());
        if inserted > DOCUMENT_LIMIT {
            return Err("PSI replacements exceed 512 KiB".into());
        }
        if &text[range.clone()] == replacement {
            return Err("PSI operation would not change the document".into());
        }
        changes.push((range, replacement.to_owned()));
        Ok(())
    };
    for edit in edits {
        use PsiAction::*;
        let src = edit.node.locate(text, nodes)?;
        match &edit.action {
            Replace { text } => add(src, text)?,
            Delete {} => add(src, "")?,
            InsertBefore { text } => add(src.start..src.start, text)?,
            InsertAfter { text } => add(src.end..src.end, text)?,
            Wrap { prefix, suffix } => {
                if prefix
                    .len()
                    .saturating_add(suffix.len())
                    .saturating_add(src.len())
                    > DOCUMENT_LIMIT
                {
                    return Err("Wrapped PSI node exceeds 512 KiB".into());
                }
                let original = &text[src.clone()];
                add(src, &format!("{prefix}{original}{suffix}"))?;
            }
            MoveBefore { target }
            | MoveAfter { target }
            | CopyBefore { target }
            | CopyAfter { target } => {
                let dest = target.locate(text, nodes)?;
                if src.start < dest.end && dest.start < src.end {
                    return Err(
                        "PSI source and destination must be distinct non-nested nodes".into(),
                    );
                }
                let offset = if matches!(edit.action, MoveBefore { .. } | CopyBefore { .. }) {
                    dest.start
                } else {
                    dest.end
                };
                add(offset..offset, &text[src.clone()])?;
                if matches!(edit.action, MoveBefore { .. } | MoveAfter { .. }) {
                    add(src, "")?;
                }
            }
        }
    }
    changes.sort_unstable_by_key(|(range, _)| (range.start, range.end));
    for pair in changes.windows(2) {
        let (left, right) = (&pair[0].0, &pair[1].0);
        if left.end > right.start
            || left.end == right.start && (left.is_empty() || right.is_empty())
        {
            return Err(format!(
                "Conflicting PSI operations at byte {}",
                right.start
            ));
        }
    }
    let removed: usize = changes.iter().map(|(r, _)| r.len()).sum();
    if text.len() - removed + inserted > DOCUMENT_LIMIT {
        return Err("Resulting PSI document exceeds 512 KiB".into());
    }
    Ok(changes)
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEXT: &str = "中 a b";

    fn tree() -> Vec<SyntaxNode> {
        let node = |parent, kind: &str, start, end| SyntaxNode {
            parent,
            kind: kind.into(),
            field: None,
            start,
            end,
        };
        vec![
            node(None, "root", 0, 7),
            node(Some(0), "id", 0, 3),
            node(Some(0), "pair", 4, 7),
            node(Some(2), "id", 4, 5),
            node(Some(2), "id", 6, 7),
        ]
    }

    fn at(i: usize) -> PsiNode {
        PsiNode::capture(TEXT, &tree(), i).unwrap()
    }

    #[test]
    fn move_and_wrap_resolve_from_a_single_snapshot() {
        let edits = vec![
            PsiEdit {
                node: at(4),
                action: PsiAction::Wrap {
                    prefix: "(".into(),
                    suffix: ")".into(),
                },
            },
            PsiEdit {
                node: at(1),
                action: PsiAction::MoveAfter { target: at(3) },
            },
        ];
        let bytes = serde_json::to_vec(&edits).unwrap();
        let parsed: Vec<PsiEdit> = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(parsed, edits);
        assert_eq!(
            resolve(TEXT, &tree(), &parsed).unwrap(),
            vec![
                (0..3, String::new()),
                (5..5, "中".to_owned()),
                (6..7, "(b)".to_owned())
            ]
        );
    }

    #[test]
    fn rejects_stale_or_forged_anchors_and_invalid_destinations() {
        let edit = PsiEdit {
            node: at(1),
            action: PsiAction::CopyAfter { target: at(3) },
        };
        let edits = std::slice::from_ref(&edit);
        for source in ["文 a b", "中 c b"] {
            assert!(resolve(source, &tree(), edits).is_err());
        }
        let check = |node| {
            resolve(
                TEXT,
                &tree(),
                &[PsiEdit {
                    node,
                    action: edit.action.clone(),
                }],
            )
        };
        let mut forged = at(1);
        forged.expected.end = 2;
        assert!(check(forged).is_err());
        let mut forged = at(1);
        forged.expected.parent = Some(2);
        assert!(check(forged).is_err());
        let mut forged = at(1);
        forged.expected.kind = "another".into();
        assert!(check(forged).is_err());
        let mut forged = at(1);
        forged.index = u32::MAX;
        assert!(check(forged).is_err());
        assert!(check(at(2)).is_err(), "copy into own child");
        assert!(check(at(3)).is_err(), "copy onto self");
    }

    #[test]
    fn invalid_tree_or_conflicting_operations_reject_the_entire_plan() {
        let delete = |i| PsiEdit {
            node: at(i),
            action: PsiAction::Delete {},
        };
        let first = delete(1);
        for (index, parent, start, end) in [
            (0, Some(1), 0, 7),
            (1, Some(0), 1, 3),
            (2, Some(0), 0, 7),
            (3, Some(2), 0, 3),
            (3, Some(2), 4, usize::MAX),
            (3, Some(2), 5, 4),
            (3, None, 4, 5),
            (3, Some(4), 4, 5),
            (4, Some(2), 4, 7),
        ] {
            let mut invalid = tree();
            invalid[index].parent = parent;
            invalid[index].start = start;
            invalid[index].end = end;
            assert!(resolve(TEXT, &invalid, std::slice::from_ref(&first)).is_err());
        }
        assert!(resolve(TEXT, &tree(), &[first.clone(), delete(2), delete(3)]).is_err());
        let before = PsiEdit {
            node: at(3),
            action: PsiAction::InsertBefore { text: "x".into() },
        };
        assert!(resolve(TEXT, &tree(), &[before.clone(), before.clone()]).is_err());
        assert!(resolve(TEXT, &tree(), &[before, delete(3)]).is_err());
        assert!(
            resolve(TEXT, &tree(), &vec![first; MAX_EDITS + 1])
                .unwrap_err()
                .contains("Too many")
        );
        let oversized = PsiEdit {
            node: at(3),
            action: PsiAction::InsertAfter {
                text: "x".repeat(DOCUMENT_LIMIT),
            },
        };
        assert!(
            resolve(TEXT, &tree(), &[oversized])
                .unwrap_err()
                .contains("Resulting")
        );
    }
}
