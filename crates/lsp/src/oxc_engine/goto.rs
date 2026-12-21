use std::path::{Path, PathBuf};

use open_deveco_core::{LocationLink, ResourceEntry, TextPosition, TextRange};

use super::imports::{
    extract_import_specifier_at, find_imported_specifier_for_symbol, load_doc_text,
    resolve_import_file,
};
use super::resources::goto_resource;
use super::symbols::collect_workspace_symbols;
use super::text::extract_word_at;

pub fn goto_definition_local(
    current_path: &Path,
    content: &str,
    pos: TextPosition,
    open_docs: &[(PathBuf, String)],
    resources: &[ResourceEntry],
) -> Option<LocationLink> {
    let snapshot = super::index::Snapshot::buffers(open_docs, Some((current_path, content)));
    goto_indexed(current_path, content, pos, open_docs, resources, &snapshot)
}

pub(crate) fn goto_indexed(
    current_path: &Path,
    content: &str,
    pos: TextPosition,
    open_docs: &[(PathBuf, String)],
    resources: &[ResourceEntry],
    index: &super::index::Snapshot,
) -> Option<LocationLink> {
    if let Some(link) = goto_resource(content, pos, resources) {
        return Some(link);
    }
    if let Some(spec) = extract_import_specifier_at(content, pos) {
        if let Some(target_file) = index
            .resolve(current_path, &spec)
            .or_else(|| resolve_import_file(current_path, &spec, open_docs))
        {
            return Some(LocationLink {
                file: target_file,
                range: TextRange::default(),
            });
        }
        return None;
    }

    if let Some(owner) = index.at(current_path, content, pos)
        && let Some(symbol) = index.declaration(&owner)
    {
        return Some(LocationLink {
            file: owner.file,
            range: symbol.range,
        });
    }
    let word = extract_word_at(content, pos)?;
    if let Some(spec) = find_imported_specifier_for_symbol(content, &word)
        && let Some(target_file) = resolve_import_file(current_path, &spec, open_docs)
    {
        if let Some(target_text) = load_doc_text(&target_file, open_docs) {
            let target_docs = [(target_file.clone(), target_text)];
            for sym in collect_workspace_symbols(&target_docs) {
                if sym.name == word {
                    return Some(LocationLink {
                        file: sym.file,
                        range: sym.range,
                    });
                }
            }
        }
        return Some(LocationLink {
            file: target_file,
            range: TextRange::default(),
        });
    }

    let mut docs = vec![(current_path.to_path_buf(), content.to_owned())];
    for (p, c) in open_docs {
        if p != current_path {
            docs.push((p.clone(), c.clone()));
        }
    }

    for sym in collect_workspace_symbols(&docs) {
        if sym.name == word {
            return Some(LocationLink {
                file: sym.file,
                range: sym.range,
            });
        }
    }
    None
}
