//! Local imports are declarative paths only. Resolve them as language-specific
//! files within the selected workspace, preferring unsaved editor snapshots.
use super::*;
use std::{
    collections::{BTreeSet, VecDeque},
    io::Read,
    path::{Component, PathBuf},
};
use tree_sitter::Node;

const MAX_FILE: usize = 2 * 1024 * 1024;
const MAX_FILES: usize = 32;
const MAX_TOTAL: usize = 8 * 1024 * 1024;

struct Import {
    source: Range<usize>,
    declaration: Range<usize>,
    alias: Option<Range<usize>>,
}

fn unquote(text: &str, range: Range<usize>) -> Option<Range<usize>> {
    let raw = text.get(range.clone())?;
    let trimmed = raw.trim();
    let start = range.start + raw.len() - raw.trim_start().len();
    let mut result = start..start + trimmed.len();
    if let Some(q @ ('"' | '\'')) = trimmed.chars().next() {
        if !trimmed.ends_with(q) || trimmed.len() < 2 {
            return None;
        }
        result.start += 1;
        result.end -= 1;
    }
    (!result.is_empty()).then_some(result)
}

fn css_import(node: Node<'_>, text: &str) -> Option<Import> {
    let mut cursor = node.walk();
    let target = node
        .named_children(&mut cursor)
        .find(|n| n.kind() != "comment")?;
    let range = match target.kind() {
        "string_value" => target.byte_range(),
        "call_expression"
            if text[target.named_child(0)?.byte_range()].eq_ignore_ascii_case("url") =>
        {
            let args = target.named_child(1)?;
            args.start_byte() + 1..args.end_byte().checked_sub(1)?
        }
        _ => return None,
    };
    Some(Import {
        source: unquote(text, range)?,
        declaration: node.byte_range(),
        alias: None,
    })
}

fn element(node: Node<'_>, text: &str) -> Option<Import> {
    if &text[node.named_child(0)?.byte_range()] != "element" {
        return None;
    }
    let mut src = None;
    let mut alias = None;
    let mut cursor = node.walk();
    for attr in node
        .named_children(&mut cursor)
        .filter(|n| n.kind() == "attribute")
    {
        let key = &text[attr.named_child(0)?.byte_range()];
        let Some(value) = attr
            .named_child(1)
            .and_then(|n| unquote(text, n.byte_range()))
        else {
            continue;
        };
        match key {
            "src" => src = Some(value),
            "name" => alias = Some(value),
            _ => {}
        }
    }
    Some(Import {
        source: src?,
        declaration: node.byte_range(),
        alias,
    })
}

fn imports(snapshot: &syntax::Syntax, text: &str) -> Vec<Import> {
    let mut imports = vec![];
    syntax::walk(snapshot.tree.root_node(), |node| {
        if node.has_error() {
            return;
        }
        let link = match node.kind() {
            "import_statement" => css_import(node, text),
            "start_tag" | "self_closing_tag" => element(node, text),
            _ => None,
        };
        if let Some(link) = link {
            imports.push(link);
        }
    });
    imports
}

fn bounded(root: &Path, file: &Path) -> bool {
    let Ok(relative) = file.strip_prefix(root) else {
        return false;
    };
    let mut current = root.to_owned();
    if root.is_symlink() {
        return false;
    }
    for part in relative.components() {
        let Component::Normal(name) = part else {
            return false;
        };
        current.push(name);
        if current.is_symlink() {
            return false;
        }
    }
    true
}

fn resolve(root: &Path, file: &Path, name: &str, ext: &str) -> Option<PathBuf> {
    if name.is_empty() || name.contains(['\\', ':', '?', '#', '{', '}', '\0', '\r', '\n']) {
        return None;
    }
    let mut current = file.parent()?.to_owned();
    if !bounded(root, file) {
        return None;
    }
    for part in Path::new(name).components() {
        match part {
            Component::Normal(segment) => current.push(segment),
            Component::CurDir => continue,
            Component::ParentDir if current != root && current.pop() => {}
            _ => return None,
        }
    }
    if current.extension().is_none() {
        current.set_extension(ext);
    }
    (current
        .extension()
        .is_some_and(|ending| ending.eq_ignore_ascii_case(ext))
        && bounded(root, &current))
    .then_some(current)
}

impl LspManager {
    pub(super) fn companion(&self, path: &Path) -> Option<String> {
        let root = self
            .workspace_root_snapshot()
            .or_else(|| path.parent().map(Path::to_owned))?;
        if !bounded(&root, path) {
            return None;
        }
        if let Some(doc) = self
            .docs
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .get(path)
        {
            return (doc.content.len() <= MAX_FILE).then(|| doc.content.clone());
        }
        let meta = path.symlink_metadata().ok()?;
        if !meta.is_file() || meta.len() > MAX_FILE as u64 {
            return None;
        }
        let mut source = String::new();
        std::fs::File::open(path)
            .ok()?
            .take((MAX_FILE + 1) as u64)
            .read_to_string(&mut source)
            .ok()?;
        (source.len() <= MAX_FILE).then_some(source)
    }

    pub(super) fn lite_import(
        &self,
        path: &Path,
        language: LanguageId,
        text: &str,
        offset: usize,
        snapshot: &syntax::Syntax,
    ) -> Option<LocationLink> {
        let root = self
            .workspace_root_snapshot()
            .or_else(|| path.parent().map(Path::to_owned))?;
        let css = language == LanguageId::Css;
        let references = imports(snapshot, text);
        let at = syntax::at(snapshot.tree.root_node(), offset);
        let alias = at
            .filter(|n| n.kind() == "tag_name")
            .map(|node| &text[node.byte_range()]);
        let link = references.into_iter().find(|link| {
            link.source.contains(&offset)
                || link.source.end == offset
                || css
                    && link.declaration.contains(&offset)
                    && at.is_some_and(|n| n.kind() == "@import")
                || link.alias.as_ref().is_some_and(|span| {
                    span.contains(&offset) || Some(&text[span.clone()]) == alias
                })
        })?;
        let target = resolve(
            &root,
            path,
            &text[link.source],
            if css { "css" } else { "hml" },
        )?;
        let source = self.companion(&target)?;
        let start = source.len() - source.trim_start().len();
        Some(LocationLink {
            file: target,
            range: range_of(&source, &(start..start)),
        })
    }

    pub(super) fn visit_styles(
        &self,
        path: &Path,
        class: bool,
        mut accept: impl FnMut(&Path, &str, Range<usize>) -> bool,
    ) {
        let Some(root) = self
            .workspace_root_snapshot()
            .or_else(|| path.parent().map(Path::to_owned))
        else {
            return;
        };
        if !bounded(&root, path) {
            return;
        }
        let first = path.with_extension("css");
        let mut queue = VecDeque::from([first.clone()]);
        let mut seen = BTreeSet::from([first]);
        let mut remaining = MAX_TOTAL;
        while let Some(file) = queue.pop_front() {
            let Some(text) = self.companion(&file) else {
                continue;
            };
            let Some(budget) = remaining.checked_sub(text.len()) else {
                break;
            };
            remaining = budget;
            let Ok(tree) = syntax::parse(LanguageId::Css, &text) else {
                continue;
            };
            if selectors(&text, &tree, true, class)
                .into_iter()
                .any(|span| accept(&file, &text, span))
            {
                return;
            }
            if seen.len() >= MAX_FILES {
                continue;
            }
            for link in imports(&tree, &text) {
                if let Some(import) = resolve(&root, &file, &text[link.source], "css")
                    && seen.insert(import.clone())
                {
                    queue.push_back(import);
                    if seen.len() >= MAX_FILES {
                        break;
                    }
                }
            }
        }
    }
}
