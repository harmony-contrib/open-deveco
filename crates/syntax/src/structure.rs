use crate::Snapshot;
use open_deveco_core::{
    CompletionKind, FoldingRange, OutlineSymbol, SyntaxStructure, TextPosition, TextRange,
    WorkspaceSymbol,
};
use std::path::Path;

impl Snapshot {
    pub fn structure(&self, path: &Path, text: &str) -> SyntaxStructure {
        let mut structure = SyntaxStructure {
            has_syntax_errors: self.has_syntax_errors,
            ..Default::default()
        };
        let valid =
            |range: &std::ops::Range<usize>| !range.is_empty() && text.get(range.clone()).is_some();
        structure.brackets.extend(
            self.brackets
                .iter()
                .filter(|(a, b)| valid(a) && valid(b) && a.end <= b.start)
                .cloned(),
        );
        structure
            .indents
            .extend(self.indents.iter().filter(|r| valid(r)).cloned());
        for (target, source) in [
            (&mut structure.textobjects, &self.textobjects),
            (&mut structure.runnables, &self.runnables),
            (&mut structure.overrides, &self.overrides),
        ] {
            target.extend(
                source
                    .iter()
                    .filter(|region| {
                        valid(&region.range) && region.kind.len() <= 128 && region.name.len() <= 256
                    })
                    .cloned(),
            );
        }
        structure
            .redactions
            .extend(self.redactions.iter().filter(|r| valid(r)).cloned());
        let lines: Vec<_> = std::iter::once(0)
            .chain(text.match_indices('\n').map(|(i, _)| i + 1))
            .collect();
        let position = |byte| {
            let row = lines.partition_point(|&offset| offset <= byte) - 1;
            TextPosition {
                line: row as u32,
                column: text[lines[row]..byte].encode_utf16().count() as u32,
            }
        };
        for &(start_line, end_line) in &self.folds {
            if start_line < end_line && (end_line as usize) < lines.len() {
                structure.folds.push(FoldingRange {
                    start_line,
                    end_line,
                    kind: None,
                });
            }
        }
        structure.folds.sort_by_key(|f| (f.start_line, f.end_line));
        structure.folds.dedup();

        let mut items: Vec<_> = self.items.iter().collect();
        items.sort_by_key(|i| (i.extent.start, std::cmp::Reverse(i.extent.end)));
        let mut stack: Vec<(usize, &str)> = vec![];
        for item in items {
            let Some(name) = text.get(item.name.clone()) else {
                continue;
            };
            if name.is_empty()
                || text.get(item.extent.clone()).is_none()
                || item.name.start < item.extent.start
                || item.name.end > item.extent.end
            {
                continue;
            }
            while stack
                .last()
                .is_some_and(|&(end, _)| end < item.extent.end || end <= item.extent.start)
            {
                stack.pop();
            }
            let start = position(item.extent.start);
            let end = position(item.extent.end);
            let end_line = if end.column == 0 && end.line > start.line {
                end.line
            } else {
                end.line + 1
            };
            let range = TextRange {
                start: position(item.name.start),
                end: position(item.name.end),
            };
            structure.outline.push(OutlineSymbol {
                name: name.into(),
                kind: item.kind.clone(),
                line: range.start.line + 1,
                depth: stack.len(),
                start_line: Some(start.line + 1),
                end_line: Some(end_line),
                range_exact: true,
            });
            structure.symbols.push(WorkspaceSymbol {
                name: name.into(),
                kind: match item.kind.as_str() {
                    "function" => CompletionKind::Function,
                    "class" | "type" | "impl" => CompletionKind::Class,
                    "method" => CompletionKind::Method,
                    "struct" | "enum" => CompletionKind::Struct,
                    "property" | "field" | "table" | "heading" => CompletionKind::Property,
                    "interface" | "trait" => CompletionKind::Interface,
                    "variable" | "constant" => CompletionKind::Variable,
                    "module" | "mod" => CompletionKind::Keyword,
                    _ => CompletionKind::Text,
                },
                container: stack.last().map(|&(_, n)| n.to_owned()),
                file: path.into(),
                range,
            });
            stack.push((item.extent.end, name));
        }
        structure
    }
}
