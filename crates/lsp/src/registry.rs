//! A generation-scoped routing table shared by document synchronization and
//! requests. Entries keep indexes into the immutable catalog, never cloned
//! grammar sources, executable paths or a borrowed plugin host lock.
use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::{Arc, LazyLock};

use open_deveco_core::{
    LanguageId, PluginLspServerSpec,
    plugin::{Catalog, Language},
};
use serde::Deserialize;

use crate::manager::LspManager;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) enum Adapter {
    Arkts,
    Clangd,
    Rust,
    Cangjie,
    Formatter,
    Linter,
}

impl Adapter {
    // Native command construction stays host-owned. A package can never
    // convert an adapter name or a language ID into a command line.
    fn trusted(owner: &str, adapter: &str) -> Option<Self> {
        match (owner, adapter) {
            ("open-deveco.arkts", "arkts-lsp") => Some(Self::Arkts),
            ("open-deveco.arkts", "oxk-format") => Some(Self::Formatter),
            ("open-deveco.arkts", "oxk-lint") => Some(Self::Linter),
            ("open-deveco.cpp", "clangd") => Some(Self::Clangd),
            ("open-deveco.rust", "rust-analyzer") => Some(Self::Rust),
            ("open-deveco.cangjie", "LSPServer") => Some(Self::Cangjie),
            _ => None,
        }
    }

    pub(crate) fn enabled(self, oxk: bool) -> bool {
        oxk || !matches!(self, Self::Formatter | Self::Linter)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Method {
    Completion,
    Diagnostics,
    Format,
    Hover,
    SignatureHelp,
    Definition,
    Implementation,
    References,
    Rename,
    CodeAction,
    InlayHint,
    DocumentHighlight,
    CodeLens,
    LinkedEditingRange,
    SemanticTokens,
    FoldingRange,
    DocumentSymbol,
    WorkspaceSymbol,
}

impl Method {
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Completion => "completion",
            Self::Diagnostics => "diagnostics",
            Self::Format => "format",
            Self::Hover => "hover",
            Self::SignatureHelp => "signatureHelp",
            Self::Definition => "definition",
            Self::Implementation => "implementation",
            Self::References => "references",
            Self::Rename => "rename",
            Self::CodeAction => "codeAction",
            Self::InlayHint => "inlayHint",
            Self::DocumentHighlight => "documentHighlight",
            Self::CodeLens => "codeLens",
            Self::LinkedEditingRange => "linkedEditingRange",
            Self::SemanticTokens => "semanticTokens",
            Self::FoldingRange => "foldingRange",
            Self::DocumentSymbol => "documentSymbol",
            Self::WorkspaceSymbol => "workspaceSymbol",
        }
    }
}

#[derive(Deserialize)]
struct Manifest {
    id: String,
    languages: Vec<Language>,
}

// Detached, headless users of LspManager get the same shipped declarations
// as the desktop. A managed catalog never falls back to a disabled package.
static SHIPPED: LazyLock<Vec<Language>> = LazyLock::new(|| {
    [
        include_str!("../../../plugins/arkts/extension.toml"),
        include_str!("../../../plugins/cpp/extension.toml"),
        include_str!("../../../plugins/cangjie/extension.toml"),
        include_str!("../../../plugins/rust/extension.toml"),
    ]
    .into_iter()
    .flat_map(|source| {
        let manifest: Manifest = toml::from_str(source).expect("invalid shipped language manifest");
        manifest.languages.into_iter().map(move |mut language| {
            language.plugin_id = manifest.id.clone();
            language
        })
    })
    .collect()
});

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Source {
    Native(Adapter),
    Extension(usize),
    PluginServer(usize),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) struct Binding {
    pub(crate) source: Source,
    pub(crate) exclusive: bool,
    priority: i32,
    order: usize,
}

impl Binding {
    fn rank(&self) -> (Reverse<i32>, bool, usize) {
        (
            Reverse(self.priority),
            matches!(self.source, Source::Native(_)),
            self.order,
        )
    }
}

#[derive(Default)]
struct Entries {
    methods: BTreeMap<&'static str, Vec<Binding>>,
}

#[derive(Default)]
pub(crate) struct Registry {
    pub(crate) catalog: Arc<Catalog>,
    pub(crate) servers: Vec<PluginLspServerSpec>,
    entries: BTreeMap<String, Entries>,
    pub(crate) adapters: BTreeMap<String, BTreeSet<Adapter>>,
    pub(crate) workspace: Vec<Binding>,
}

fn normalize_plugin_server_targets(spec: &PluginLspServerSpec, catalog: &Catalog) -> Vec<String> {
    let mut targets = Vec::new();
    let mut seen = BTreeSet::new();
    let mut push = |value: String| {
        if !value.is_empty() && seen.insert(value.clone()) {
            targets.push(value);
        }
    };
    let mut candidates: Vec<&str> = spec.languages.iter().map(String::as_str).collect();
    for key in spec.language_ids.keys() {
        if !candidates.contains(&key.as_str()) {
            candidates.push(key.as_str());
        }
    }
    for raw in candidates {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            continue;
        }
        for lang in &catalog.languages {
            if lang.id.eq_ignore_ascii_case(trimmed) || lang.name.eq_ignore_ascii_case(trimmed) {
                push(lang.id.clone());
                for t in &lang.targets {
                    push(t.clone());
                }
            }
        }
        let lower = trimmed.to_ascii_lowercase();
        let canonical = match lower.as_str() {
            "arkts" | "ets" => Some("arkts"),
            "typescript" | "ts" => Some("typescript"),
            "tsx" | "typescriptreact" | "typescript.tsx" => Some("typescriptreact"),
            "javascript" | "js" => Some("javascript"),
            "jsx" | "javascriptreact" | "javascript.jsx" => Some("javascriptreact"),
            "c++" | "cpp" => Some("cpp"),
            "c" => Some("c"),
            "json" => Some("json"),
            "json5" | "jsonc" => Some("json5"),
            "rust" => Some("rust"),
            "cangjie" => Some("cangjie"),
            "css" => Some("css"),
            "hml" => Some("hml"),
            "idl" => Some("idl"),
            "cmake" => Some("cmake"),
            "taihe" => Some("taihe"),
            _ => None,
        };
        if let Some(id) = canonical {
            push(id.to_owned());
        } else {
            push(lower);
            push(trimmed.to_owned());
        }
    }
    targets
}

impl Registry {
    pub(crate) fn build_with_servers(
        catalog: Arc<Catalog>,
        mut servers: Vec<PluginLspServerSpec>,
    ) -> Self {
        servers.sort_by(|a, b| {
            a.plugin_id
                .cmp(&b.plugin_id)
                .then_with(|| a.server_name.cmp(&b.server_name))
        });
        let mut out = Self {
            catalog: catalog.clone(),
            servers,
            ..Self::default()
        };
        let mut languages = catalog.languages.iter().enumerate().collect::<Vec<_>>();
        languages.sort_by_key(|(_, l)| &l.id);
        for (order, (idx, language)) in languages.into_iter().enumerate() {
            if language.adapter.is_empty() {
                out.register(language, Source::Extension(idx), order);
            } else if catalog.builtin_languages
                && let Some(adapter) = Adapter::trusted(&language.plugin_id, &language.adapter)
            {
                out.register(language, Source::Native(adapter), order);
            }
        }
        if !catalog.builtin_languages {
            for (idx, language) in SHIPPED.iter().enumerate() {
                if let Some(adapter) = Adapter::trusted(&language.plugin_id, &language.adapter) {
                    out.register(language, Source::Native(adapter), idx);
                }
            }
        }
        let server_offset = catalog.languages.len() + SHIPPED.len();
        for spec_idx in 0..out.servers.len() {
            let targets = normalize_plugin_server_targets(&out.servers[spec_idx], &catalog);
            out.register_plugin_server(spec_idx, &targets, server_offset + spec_idx);
        }
        out.workspace.sort_by_key(Binding::rank);
        out.workspace.dedup_by_key(|binding| binding.source);
        for entry in out.entries.values_mut() {
            for chain in entry.methods.values_mut() {
                chain.sort_by_key(Binding::rank);
            }
        }
        out
    }

    fn register_plugin_server(&mut self, spec_idx: usize, targets: &[String], order: usize) {
        use Method::*;
        let binding = Binding {
            source: Source::PluginServer(spec_idx),
            order,
            priority: 0,
            exclusive: false,
        };
        for target in targets {
            let entry = self.entries.entry(target.clone()).or_default();
            for method in [
                Completion,
                Diagnostics,
                Format,
                Hover,
                SignatureHelp,
                Definition,
                Implementation,
                References,
                Rename,
                CodeAction,
                InlayHint,
                DocumentHighlight,
                CodeLens,
                LinkedEditingRange,
                SemanticTokens,
                FoldingRange,
                DocumentSymbol,
                WorkspaceSymbol,
            ] {
                entry
                    .methods
                    .entry(method.name())
                    .or_default()
                    .push(binding);
                if method == WorkspaceSymbol {
                    self.workspace.push(binding);
                }
            }
        }
    }

    fn register(&mut self, language: &Language, source: Source, order: usize) {
        use Method::*;
        let binding = Binding {
            source,
            order,
            priority: language.priority,
            exclusive: language.exclusive,
        };
        let targets = if language.targets.is_empty() {
            std::slice::from_ref(&language.id)
        } else {
            language.targets.as_slice()
        };
        for target in targets {
            if let Source::Native(adapter) = source {
                self.adapters
                    .entry(target.clone())
                    .or_default()
                    .insert(adapter);
            }
            let entry = self.entries.entry(target.clone()).or_default();
            for method in [
                Completion,
                Diagnostics,
                Format,
                Hover,
                SignatureHelp,
                Definition,
                Implementation,
                References,
                Rename,
                CodeAction,
                InlayHint,
                DocumentHighlight,
                CodeLens,
                LinkedEditingRange,
                SemanticTokens,
                FoldingRange,
                DocumentSymbol,
                WorkspaceSymbol,
            ] {
                let name = method.name();
                let server = (language.server || matches!(source, Source::Native(_)))
                    && (language.methods.is_empty() || language.methods.iter().any(|s| s == name));
                let declarative = match method {
                    Completion => {
                        !language.snippets.is_empty()
                            || !language.snippet_source.is_empty()
                            || !language.keywords.is_empty()
                    }
                    FoldingRange => !language.queries.folds.is_empty(),
                    DocumentSymbol => !language.queries.outline.is_empty(),
                    _ => false,
                };
                if server || declarative || language.providers.iter().any(|s| s == name) {
                    entry.methods.entry(name).or_default().push(binding);
                    if method == WorkspaceSymbol {
                        self.workspace.push(binding);
                    }
                }
            }
        }
    }

    pub(crate) fn chain(&self, path: &Path, kind: LanguageId, method: Method) -> Vec<Binding> {
        let Some((base, alias)) = targets(path, kind, &self.catalog) else {
            return Vec::new();
        };
        let get = |name: &str| {
            self.entries
                .get(name)
                .and_then(|e| e.methods.get(method.name()))
        };
        let mut chain = get(base).cloned().unwrap_or_default();
        if let Some(other) = alias.and_then(get) {
            chain.extend(other);
            chain.sort_by_key(Binding::rank);
            chain.dedup();
        }
        // A primary contribution never owns an existing host language, even
        // if its identifier happens to collide with a built-in wire ID.
        let mut guest_count = 0;
        chain.retain(|binding| match binding.source {
            Source::Native(_) => kind != LanguageId::Plugin,
            Source::Extension(index) => {
                let language = &self.catalog.languages[index];
                if language.targets.is_empty()
                    && (kind != LanguageId::Plugin
                        || !self
                            .catalog
                            .language_for_path(path)
                            .is_some_and(|l| std::ptr::eq(l, language)))
                {
                    return false;
                }
                guest_count += 1;
                guest_count <= 32
            }
            Source::PluginServer(_) => {
                guest_count += 1;
                guest_count <= 32
            }
        });
        chain
    }

    pub(crate) fn native(&self, path: &Path, kind: LanguageId) -> BTreeSet<Adapter> {
        if kind == LanguageId::Plugin {
            return BTreeSet::new();
        }
        let Some((base, alias)) = targets(path, kind, &self.catalog) else {
            return BTreeSet::new();
        };
        let mut result = self.adapters.get(base).cloned().unwrap_or_default();
        if let Some(extra) = alias.and_then(|id| self.adapters.get(id)) {
            result.extend(extra);
        }
        result
    }
}

/// Host language families match the editor. Specific wire IDs can narrow a
/// contribution, e.g. javascriptreact without affecting TypeScript buffers.
pub(crate) fn targets<'a>(
    path: &Path,
    kind: LanguageId,
    catalog: &'a Catalog,
) -> Option<(&'a str, Option<&'a str>)> {
    let (base, alias) = catalog.language_targets(path, kind)?;
    Some((base, (alias != base).then_some(alias)))
}

impl LspManager {
    pub(crate) fn registry(&self) -> Arc<Registry> {
        let catalog = self.plugins.service.as_ref().map(|s| s.catalog());
        let generation = catalog.as_ref().map_or(0, |c| c.generation);
        if let Some(registry) = self
            .registry
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
            && registry.catalog.generation == generation
        {
            return registry.clone();
        }
        let cat = catalog.unwrap_or_default();
        let servers = self
            .plugins
            .lsp_provider
            .as_ref()
            .map(|provider| provider.language_servers(&cat))
            .unwrap_or_default();
        let registry = Arc::new(Registry::build_with_servers(cat, servers));
        *self.registry.write().unwrap_or_else(|e| e.into_inner()) = Some(registry.clone());
        registry
    }
}

#[cfg(test)]
mod tests;
