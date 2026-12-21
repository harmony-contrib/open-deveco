//! Incremental, disk-change-aware workspace symbol & module-graph index for ArkTS/TS.
//! Tracks exported bindings, re-exports (`export * from` / `export { ... } from`),
//! imports, and class/struct/interface inheritance so unopened files participate in
//! references, rename, and type/call hierarchy without an external sidecar.
use std::collections::{BTreeSet, HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use open_deveco_core::LanguageId;
use oxc_allocator::Allocator;
use oxc_ast::ast::{
    Declaration, ExportDefaultDeclarationKind, ImportDeclarationSpecifier, Statement,
};
use oxc_parser::Parser;

use super::imports::resolve_import_file;

#[derive(Clone, Debug, PartialEq, Eq)]
struct FileStamp {
    len: u64,
    modified: Option<SystemTime>,
}

impl FileStamp {
    fn from_path(path: &Path) -> Option<Self> {
        let meta = fs::metadata(path).ok()?;
        Some(Self {
            len: meta.len(),
            modified: meta.modified().ok(),
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ReexportEntry {
    pub exported: String,
    pub local: String,
    pub specifier: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ImportEntry {
    pub local: String,
    pub imported: String,
    pub specifier: String,
    pub is_default: bool,
    pub is_namespace: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct TypeEdge {
    pub name: String,
    pub parents: Vec<String>,
    pub exported: bool,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct FileSummary {
    /// Local declarations exported directly by this file (`exported_name -> local_name`).
    pub exports: HashMap<String, String>,
    /// Named re-exports (`export { a as b } from './x'`).
    pub reexports: Vec<ReexportEntry>,
    /// Wildcard re-exports (`export * from './x'`).
    pub star_reexports: Vec<String>,
    /// Named/default/namespace imports in this file.
    pub imports: Vec<ImportEntry>,
    /// Declared classes, structs, and interfaces with their `extends`/`implements` parents.
    pub types: Vec<TypeEdge>,
}

impl FileSummary {
    pub(crate) fn parse(path: &Path, text: &str) -> Self {
        let mut summary = Self::default();
        let lang = LanguageId::builtin(path).unwrap_or(LanguageId::TypeScript);
        let alloc = Allocator::default();
        let parsed = Parser::new(&alloc, text, super::source_type(path, lang)).parse();
        if parsed.fatal_error {
            return summary;
        }
        let parents_from_slice = |start: u32, end: u32| -> Vec<String> {
            let s = start as usize;
            let e = (end as usize).min(text.len());
            if s >= e {
                return Vec::new();
            }
            text[s..e]
                .split([' ', '\n', '\r', '\t', ','])
                .skip_while(|tok| !matches!(*tok, "implements" | "extends"))
                .filter(|tok| !tok.is_empty() && !matches!(*tok, "extends" | "implements"))
                .map(|tok| tok.split('<').next().unwrap_or(tok).to_owned())
                .filter(|tok| !tok.is_empty())
                .collect()
        };

        let record_decl =
            |summary: &mut FileSummary, decl: &Declaration<'_>, exported: bool| match decl {
                Declaration::FunctionDeclaration(f) => {
                    if exported && let Some(id) = &f.id {
                        let name = id.name.to_string();
                        summary.exports.insert(name.clone(), name);
                    }
                }
                Declaration::VariableDeclaration(v) => {
                    if exported {
                        for d in &v.declarations {
                            if let Some(id) = d.id.get_binding_identifier() {
                                let name = id.name.to_string();
                                summary.exports.insert(name.clone(), name);
                            }
                        }
                    }
                }
                Declaration::ClassDeclaration(c) => {
                    if let Some(id) = &c.id {
                        let name = id.name.to_string();
                        let parents = parents_from_slice(id.span.end, c.body.span.start);
                        if exported {
                            summary.exports.insert(name.clone(), name.clone());
                        }
                        summary.types.push(TypeEdge {
                            name,
                            parents,
                            exported,
                        });
                    }
                }
                Declaration::StructStatement(st) => {
                    let name = st.id.name.to_string();
                    let parents = parents_from_slice(st.id.span.end, st.body.span.start);
                    if exported {
                        summary.exports.insert(name.clone(), name.clone());
                    }
                    summary.types.push(TypeEdge {
                        name,
                        parents,
                        exported,
                    });
                }
                Declaration::TSInterfaceDeclaration(itf) => {
                    let name = itf.id.name.to_string();
                    let parents = parents_from_slice(itf.id.span.end, itf.body.span.start);
                    if exported {
                        summary.exports.insert(name.clone(), name.clone());
                    }
                    summary.types.push(TypeEdge {
                        name,
                        parents,
                        exported,
                    });
                }
                Declaration::TSTypeAliasDeclaration(t) => {
                    if exported {
                        let name = t.id.name.to_string();
                        summary.exports.insert(name.clone(), name);
                    }
                }
                Declaration::TSEnumDeclaration(en) if exported => {
                    let name = en.id.name.to_string();
                    summary.exports.insert(name.clone(), name);
                }
                _ => {}
            };

        for stmt in &parsed.program.body {
            match stmt {
                Statement::ImportDeclaration(imp) => {
                    let Some(spec) = imp.source.value.as_str() else {
                        continue;
                    };
                    let Some(specifiers) = &imp.specifiers else {
                        continue;
                    };
                    for sp in specifiers {
                        match sp {
                            ImportDeclarationSpecifier::ImportSpecifier(named) => {
                                summary.imports.push(ImportEntry {
                                    local: named.local.name.to_string(),
                                    imported: named.imported.name().to_string(),
                                    specifier: spec.to_owned(),
                                    is_default: false,
                                    is_namespace: false,
                                });
                            }
                            ImportDeclarationSpecifier::ImportDefaultSpecifier(def) => {
                                summary.imports.push(ImportEntry {
                                    local: def.local.name.to_string(),
                                    imported: "default".to_owned(),
                                    specifier: spec.to_owned(),
                                    is_default: true,
                                    is_namespace: false,
                                });
                            }
                            ImportDeclarationSpecifier::ImportNamespaceSpecifier(ns) => {
                                summary.imports.push(ImportEntry {
                                    local: ns.local.name.to_string(),
                                    imported: "*".to_owned(),
                                    specifier: spec.to_owned(),
                                    is_default: false,
                                    is_namespace: true,
                                });
                            }
                        }
                    }
                }
                Statement::ExportDeclaration(exp) => {
                    record_decl(&mut summary, &exp.declaration, true);
                }
                Statement::ExportNamedDeclaration(exp) => {
                    for sp in &exp.specifiers {
                        summary
                            .exports
                            .insert(sp.exported.name().to_string(), sp.local.name().to_string());
                    }
                }
                Statement::ExportFromDeclaration(exp) => {
                    let Some(spec) = exp.source.value.as_str() else {
                        continue;
                    };
                    for sp in &exp.specifiers {
                        summary.reexports.push(ReexportEntry {
                            exported: sp.exported.name().to_string(),
                            local: sp.local.name().to_string(),
                            specifier: spec.to_owned(),
                        });
                    }
                }
                Statement::ExportAllDeclaration(exp) => {
                    if let Some(spec) = exp.source.value.as_str() {
                        summary.star_reexports.push(spec.to_owned());
                    }
                }
                Statement::ExportDefaultDeclaration(exp) => match &exp.declaration {
                    ExportDefaultDeclarationKind::FunctionDeclaration(f) => {
                        if let Some(id) = &f.id {
                            summary
                                .exports
                                .insert("default".to_owned(), id.name.to_string());
                        }
                    }
                    ExportDefaultDeclarationKind::ClassDeclaration(c) => {
                        if let Some(id) = &c.id {
                            let name = id.name.to_string();
                            let parents = parents_from_slice(id.span.end, c.body.span.start);
                            summary.exports.insert("default".to_owned(), name.clone());
                            summary.types.push(TypeEdge {
                                name,
                                parents,
                                exported: true,
                            });
                        }
                    }
                    ExportDefaultDeclarationKind::TSInterfaceDeclaration(itf) => {
                        let name = itf.id.name.to_string();
                        let parents = parents_from_slice(itf.id.span.end, itf.body.span.start);
                        summary.exports.insert("default".to_owned(), name.clone());
                        summary.types.push(TypeEdge {
                            name,
                            parents,
                            exported: true,
                        });
                    }
                    ExportDefaultDeclarationKind::Identifier(id) => {
                        summary
                            .exports
                            .insert("default".to_owned(), id.name.to_string());
                    }
                    _ => {}
                },
                other => {
                    if let Some(decl) = other.as_declaration() {
                        record_decl(&mut summary, decl, false);
                    }
                }
            }
        }
        summary
    }
}

#[derive(Default)]
struct CachedFile {
    stamp: Option<FileStamp>,
    summary: FileSummary,
}

#[derive(Default)]
pub(crate) struct WorkspaceIndex {
    root: Option<PathBuf>,
    files: HashMap<PathBuf, CachedFile>,
}

impl WorkspaceIndex {
    /// Incrementally refresh disk summaries for ArkTS/TS files under `root`.
    /// Files unchanged on disk (same size + mtime) reuse their cached summary.
    pub(crate) fn refresh(&mut self, root: &Path) -> Vec<PathBuf> {
        if self.root.as_deref() != Some(root) {
            self.root = Some(root.to_owned());
            self.files.clear();
        }
        let discovered = open_deveco_toolchain::discover(root, false, |name| {
            name.ends_with(".ets") || name.ends_with(".ts")
        });
        let active: HashSet<&Path> = discovered.iter().map(PathBuf::as_path).collect();
        self.files.retain(|path, _| active.contains(path.as_path()));
        for path in &discovered {
            let stamp = FileStamp::from_path(path);
            let unchanged = self
                .files
                .get(path)
                .is_some_and(|entry| stamp.is_some() && entry.stamp == stamp);
            if unchanged {
                continue;
            }
            if let Ok(text) = fs::read_to_string(path) {
                let summary = FileSummary::parse(path, &text);
                self.files
                    .insert(path.clone(), CachedFile { stamp, summary });
            }
        }
        discovered
    }

    /// Reuse disk summaries without cloning the workspace for every edit.
    /// An open (possibly unsaved) buffer shadows the disk version.
    pub(crate) fn unique_export(
        &self,
        root: &Path,
        current: &Path,
        name: &str,
        docs: &[(PathBuf, String)],
    ) -> Option<PathBuf> {
        let present = |s: &FileSummary| {
            s.exports.contains_key(name) || s.reexports.iter().any(|entry| entry.exported == name)
        };
        let eligible = |path: &Path| {
            path != current
                && path.starts_with(root)
                && !path
                    .components()
                    .any(|c| c == std::path::Component::ParentDir)
                && !path.to_string_lossy().ends_with(".d.ts")
                && !path.to_string_lossy().ends_with(".d.ets")
        };
        let buffers: HashSet<&Path> = docs.iter().map(|(p, _)| p.as_path()).collect();
        let mut candidates = self
            .files
            .iter()
            .filter(|(path, file)| {
                eligible(path) && !buffers.contains(path.as_path()) && present(&file.summary)
            })
            .map(|(path, _)| path)
            .chain(
                docs.iter()
                    .filter(|(path, text)| {
                        eligible(path) && present(&FileSummary::parse(path, text))
                    })
                    .map(|(path, _)| path),
            );
        let only = candidates.next()?;
        candidates.next().is_none().then(|| only.clone())
    }

    pub(crate) fn snapshot_summaries(
        &self,
        open_docs: &[(PathBuf, String)],
    ) -> HashMap<PathBuf, FileSummary> {
        let mut out: HashMap<PathBuf, FileSummary> = self
            .files
            .iter()
            .map(|(p, c)| (p.clone(), c.summary.clone()))
            .collect();
        for (path, text) in open_docs {
            if matches!(
                LanguageId::builtin(path),
                Some(LanguageId::ArkTs | LanguageId::TypeScript)
            ) {
                out.insert(path.clone(), FileSummary::parse(path, text));
            }
        }
        out
    }
}

/// Follow `export { X as Y } from '...'` and `export * from '...'` chains to find
/// the defining `(file, exported_name)` for a symbol imported/re-exported from `file`.
pub(crate) fn resolve_export_owner(
    file: &Path,
    name: &str,
    summaries: &HashMap<PathBuf, FileSummary>,
    open_docs: &[(PathBuf, String)],
) -> Option<(PathBuf, String)> {
    let mut visited = HashSet::new();
    resolve_export_owner_inner(file, name, summaries, open_docs, &mut visited)
}

fn resolve_export_owner_inner(
    file: &Path,
    name: &str,
    summaries: &HashMap<PathBuf, FileSummary>,
    open_docs: &[(PathBuf, String)],
    visited: &mut HashSet<(PathBuf, String)>,
) -> Option<(PathBuf, String)> {
    if !visited.insert((file.to_path_buf(), name.to_owned())) {
        return None;
    }
    let summary = summaries.get(file)?;
    if let Some(local) = summary.exports.get(name) {
        return Some((file.to_path_buf(), local.clone()));
    }
    for reexp in &summary.reexports {
        if reexp.exported == name
            && let Some(target) = resolve_import_file(file, &reexp.specifier, open_docs)
            && let Some(owner) =
                resolve_export_owner_inner(&target, &reexp.local, summaries, open_docs, visited)
        {
            return Some(owner);
        }
    }
    for spec in &summary.star_reexports {
        if let Some(target) = resolve_import_file(file, spec, open_docs)
            && let Some(owner) =
                resolve_export_owner_inner(&target, name, summaries, open_docs, visited)
        {
            return Some(owner);
        }
    }
    None
}

/// Collect candidate files (opened or unopened) that participate in referencing `owner_file::owner_name`.
pub(crate) fn related_files(
    owner_file: &Path,
    owner_name: &str,
    summaries: &HashMap<PathBuf, FileSummary>,
    open_docs: &[(PathBuf, String)],
) -> BTreeSet<PathBuf> {
    let mut out = BTreeSet::new();
    out.insert(owner_file.to_path_buf());
    let target = (owner_file.to_path_buf(), owner_name.to_owned());
    for (file, summary) in summaries {
        if file == owner_file {
            continue;
        }
        let imports_owner = summary.imports.iter().any(|imp| {
            !imp.is_namespace
                && resolve_import_file(file, &imp.specifier, open_docs)
                    .and_then(|src| resolve_export_owner(&src, &imp.imported, summaries, open_docs))
                    .as_ref()
                    == Some(&target)
        });
        let reexports_owner = summary.reexports.iter().any(|re| {
            resolve_import_file(file, &re.specifier, open_docs)
                .and_then(|src| resolve_export_owner(&src, &re.local, summaries, open_docs))
                .as_ref()
                == Some(&target)
        });
        if imports_owner || reexports_owner {
            out.insert(file.clone());
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use crate::LspManager;
    use open_deveco_core::{LspService, TextPosition};
    use std::fs;

    #[test]
    fn references_and_rename_update_unopened_files_through_index_reexports() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let lib = root.join("library");
        let app = root.join("entry/src/main/ets/pages");
        fs::create_dir_all(lib.join("src/main/ets")).unwrap();
        fs::create_dir_all(&app).unwrap();

        let def_file = lib.join("src/main/ets/Greet.ets");
        let barrel = lib.join("Index.ets");
        let star_barrel = lib.join("All.ets");
        let consumer_named = app.join("Home.ets");
        let consumer_star = app.join("Detail.ets");

        fs::write(
            &def_file,
            "export function greetUser(name: string): string { return name; }\n",
        )
        .unwrap();
        fs::write(
            &barrel,
            "export { greetUser } from './src/main/ets/Greet';\n",
        )
        .unwrap();
        fs::write(&star_barrel, "export * from './src/main/ets/Greet';\n").unwrap();
        fs::write(
            &consumer_named,
            "import { greetUser } from '../../../../../library/Index';\nconst msg = greetUser('hi');\n",
        )
        .unwrap();
        fs::write(
            &consumer_star,
            "import { greetUser } from '../../../../../library/All';\nconst msg2 = greetUser('ok');\n",
        )
        .unwrap();

        let lsp = LspManager::in_process();
        lsp.configure_workspace(root, &Default::default());
        let content = fs::read_to_string(&def_file).unwrap();
        let pos = TextPosition {
            line: 0,
            column: "export function ".len() as u32,
        };
        // No files opened via open_document — consumers and barrels are unopened on disk.
        let refs = lsp.references(&def_file, &content, pos, true).unwrap();
        let ref_files: std::collections::BTreeSet<_> = refs.iter().map(|l| &l.file).collect();
        assert!(ref_files.contains(&def_file), "{refs:?}");
        assert!(ref_files.contains(&barrel), "{refs:?}");
        assert!(ref_files.contains(&consumer_named), "{refs:?}");
        assert!(ref_files.contains(&consumer_star), "{refs:?}");

        let edit = lsp
            .rename(&def_file, &content, pos, "formatGreeting")
            .unwrap()
            .expect("rename should produce workspace edit");
        let edited_files: std::collections::BTreeSet<_> =
            edit.file_edits.iter().map(|f| &f.file).collect();
        assert!(edited_files.contains(&def_file));
        assert!(edited_files.contains(&barrel));
        assert!(edited_files.contains(&consumer_named));
        assert!(edited_files.contains(&consumer_star));
    }
}
