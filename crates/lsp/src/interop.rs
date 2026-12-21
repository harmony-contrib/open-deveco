//! One resolved interop graph for navigation, diagnostics and rename. Disk
//! sources are overlaid with unsaved documents before any matching happens.
mod diagnostics;
mod graph;
mod rename;
mod script;
#[cfg(test)]
mod tests;
use crate::{LspManager, json5_validator::locate::range_of};
use graph::Graph;
use open_deveco_core::{
    CodeAction, CoreError, CoreResult, Diagnostic, DiagnosticSeverity, FileEdit, LanguageId,
    LocationLink, TextEdit, TextPosition, TextRange, WorkspaceEdit,
};
use open_deveco_interop as symbols;
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    fs,
    ops::Range,
    path::{Path, PathBuf},
};

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Symbol {
    module: String,
    public: String,
}
impl Symbol {
    fn new(module: &str, public: &str) -> Self {
        Self {
            module: module.into(),
            public: public.into(),
        }
    }
    fn member(&self, name: &str) -> Self {
        if self.public.is_empty() {
            Self::new(&self.module, name)
        } else {
            Self::new(&self.module, &format!("{}.{name}", self.public))
        }
    }
    fn leaf(&self) -> &str {
        self.public.rsplit('.').next().unwrap_or_default()
    }
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Kind {
    Body,
    Declaration,
    Registration,
    Callback,
    Import,
    Call,
    Alias,
}
struct Site {
    key: Symbol,
    file: PathBuf,
    span: Range<usize>,
    kind: Kind,
}
impl Site {
    fn new(file: &Path, key: Symbol, span: Range<usize>, kind: Kind) -> Self {
        Self {
            key,
            file: file.into(),
            span,
            kind,
        }
    }
    fn at(&self, file: &Path, at: usize) -> bool {
        self.file == file && self.span.start <= at && at <= self.span.end
    }
    fn origin(&self) -> bool {
        matches!(
            self.kind,
            Kind::Body | Kind::Declaration | Kind::Registration
        )
    }
}

fn module(spec: &str) -> Option<&str> {
    spec.strip_prefix("lib")?
        .strip_suffix(".so")
        .filter(|s| !s.is_empty() && !s.contains('/'))
}

fn declaration(path: &Path) -> bool {
    path.file_name()
        .and_then(|s| s.to_str())
        .is_some_and(|s| s.ends_with(".d.ts") || s.ends_with(".d.ets"))
}

fn native(path: &Path) -> bool {
    matches!(
        LanguageId::builtin(path),
        Some(LanguageId::Cpp | LanguageId::Cangjie | LanguageId::Rust)
    )
}

fn relevant(path: &Path, text: &str) -> bool {
    if declaration(path) {
        return true;
    }
    match LanguageId::builtin(path) {
        Some(LanguageId::ArkTs | LanguageId::TypeScript) => {
            text.contains("import") || text.contains(" from ")
        }
        Some(LanguageId::Cpp) => text.contains("napi_") || text.contains("DECLARE_NAPI"),
        Some(LanguageId::Cangjie) => text.contains("@Interop"),
        Some(LanguageId::Rust) => text.contains("napi") || text.contains("ohos_ability"),
        _ => false,
    }
}

impl LspManager {
    fn native_selection(
        &self,
        path: &Path,
        text: &str,
        pos: TextPosition,
        uses: bool,
    ) -> Option<(Graph, usize, BTreeSet<Symbol>)> {
        if !relevant(path, text) {
            return None;
        }
        let root = self
            .workspace_root_snapshot()
            .filter(|r| path.starts_with(r))?;
        let at = TextRange::byte_ranges(
            text,
            [TextRange {
                start: pos,
                end: pos,
            }],
        )
        .ok()?
        .first()?
        .start;
        let script = if !native(path) && !declaration(path) {
            let items = script::sites(path, text);
            if !items.iter().any(|s| s.at(path, at)) {
                return None;
            }
            Some(items)
        } else {
            None
        };
        // A default import in an ordinary TypeScript module must never
        // trigger a project-wide pass on an unrelated local identifier.
        let mut graph = Graph::load(self, &root, path, text)?;
        if let Some(items) = script {
            graph.add_script(items);
        }
        let keys = graph
            .sites
            .iter()
            .filter(|s| s.at(path, at))
            .map(|s| s.key.clone())
            .collect::<BTreeSet<_>>();
        if keys.is_empty()
            || !graph
                .sites
                .iter()
                .any(|s| s.origin() && keys.contains(&s.key))
        {
            return None;
        }
        if uses {
            graph.consumers(self, &root, path);
        }
        Some((graph, at, keys))
    }

    pub(super) fn native_links(
        &self,
        path: &Path,
        text: &str,
        pos: TextPosition,
        refs: Option<bool>,
    ) -> Vec<LocationLink> {
        let Some((g, at, keys)) = self.native_selection(path, text, pos, refs.is_some()) else {
            return vec![];
        };
        let mut seen = BTreeSet::new();
        let mut sites = g
            .sites
            .iter()
            .filter(|s| keys.contains(&s.key))
            .filter(|site| match refs {
                Some(false) => matches!(site.kind, Kind::Call | Kind::Alias),
                Some(true) => true,
                None => site.origin() && !site.at(path, at),
            })
            .collect::<Vec<_>>();
        sites.sort_by_key(|s| s.kind);
        sites
            .into_iter()
            .filter_map(|s| {
                let buf = g.docs.get(&s.file)?;
                seen.insert((s.file.clone(), s.span.start))
                    .then(|| LocationLink {
                        file: s.file.clone(),
                        range: range_of(buf, &s.span),
                    })
            })
            .collect()
    }
}
