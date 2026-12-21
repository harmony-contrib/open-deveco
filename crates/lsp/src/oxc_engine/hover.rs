use std::path::{Path, PathBuf};

use open_deveco_core::{HoverInfo, ResourceEntry, TextPosition};

use super::constants::{
    ARKTS_DECORATORS, ARKTS_KEYWORDS, ARKUI_CHAIN_METHODS, ARKUI_COMPONENTS, find_harmony_kit,
};
use super::imports::{
    extract_import_specifier_at, find_imported_specifier_for_symbol, load_doc_text,
    read_ohpm_package_summary, resolve_import_file,
};
use super::resources::hover_resource;
use super::symbols::collect_workspace_symbols;
use super::text::extract_word_at;

pub fn hover_arkts(
    current_path: &Path,
    content: &str,
    pos: TextPosition,
    open_docs: &[(PathBuf, String)],
    resources: &[ResourceEntry],
) -> Option<HoverInfo> {
    let snapshot = super::index::Snapshot::buffers(open_docs, Some((current_path, content)));
    hover_indexed(current_path, content, pos, open_docs, resources, &snapshot)
}

pub(crate) fn hover_indexed(
    current_path: &Path,
    content: &str,
    pos: TextPosition,
    open_docs: &[(PathBuf, String)],
    resources: &[ResourceEntry],
    index: &super::index::Snapshot,
) -> Option<HoverInfo> {
    if let Some(info) = hover_resource(content, pos, resources) {
        return Some(info);
    }
    if let Some(spec) = extract_import_specifier_at(content, pos) {
        let mut info = describe_import_specifier(current_path, &spec, open_docs);
        if let Some(file) = index.resolve(current_path, &spec) {
            let resolved = file.display().to_string();
            if !info.contents.contains(&resolved) {
                info.contents.push_str(&format!("\n{resolved}"));
            }
        }
        return Some(info);
    }

    if let Some(owner) = index.at(current_path, content, pos)
        && let Some(decl) = index.declaration(&owner)
    {
        let contents = if owner.file == current_path {
            decl.signature.clone()
        } else {
            format!("{}\n{}", decl.signature, owner.file.display())
        };
        let range = super::index::owners::word_at(content, pos)
            .map(|(word, start)| crate::text::range_of(content, &(start..start + word.len())));
        return Some(HoverInfo { contents, range });
    }
    let word = extract_word_at(content, pos)?;
    for (label, doc) in ARKTS_DECORATORS {
        if label.trim_start_matches('@') == word || *label == word {
            return Some(HoverInfo {
                contents: format!("{label} — {doc}"),
                range: None,
            });
        }
    }
    for (label, detail, doc) in ARKUI_COMPONENTS {
        if *label == word {
            return Some(HoverInfo {
                contents: format!("{label} ({detail})\n{doc}"),
                range: None,
            });
        }
    }
    for (label, _, doc) in ARKUI_CHAIN_METHODS {
        if *label == word {
            return Some(HoverInfo {
                contents: format!(".{label}() — {doc}"),
                range: None,
            });
        }
    }
    if let Some(spec) = find_imported_specifier_for_symbol(content, &word) {
        if let Some(target_file) = resolve_import_file(current_path, &spec, open_docs) {
            if let Some(target_text) = load_doc_text(&target_file, open_docs) {
                let target_docs = [(target_file.clone(), target_text)];
                for sym in collect_workspace_symbols(&target_docs) {
                    if sym.name == word {
                        return Some(HoverInfo {
                            contents: format!(
                                "{} (from \"{}\")\n{}",
                                sym.signature,
                                spec,
                                target_file.display()
                            ),
                            range: Some(sym.range),
                        });
                    }
                }
            }
            return Some(HoverInfo {
                contents: format!(
                    "import {{ {word} }} from \"{spec}\"\nResolved: {}",
                    target_file.display()
                ),
                range: None,
            });
        }
        let kit_extra = find_harmony_kit(&spec)
            .map(|(detail, doc)| format!("\n{detail}: {doc}"))
            .unwrap_or_default();
        return Some(HoverInfo {
            contents: format!("import {{ {word} }} from \"{spec}\"{kit_extra}"),
            range: None,
        });
    }
    for sym in collect_workspace_symbols(open_docs) {
        if sym.name == word {
            return Some(HoverInfo {
                contents: sym.signature,
                range: Some(sym.range),
            });
        }
    }
    for (kw, doc) in ARKTS_KEYWORDS {
        if *kw == word {
            return Some(HoverInfo {
                contents: format!("{kw} (ArkTS Keyword)\n{doc}"),
                range: None,
            });
        }
    }
    None
}

fn describe_import_specifier(
    current_path: &Path,
    spec: &str,
    open_docs: &[(PathBuf, String)],
) -> HoverInfo {
    if let Some((detail, doc)) = find_harmony_kit(spec) {
        return HoverInfo {
            contents: format!("{spec} ({detail})\n{doc}"),
            range: None,
        };
    }

    if let Some(resolved) = resolve_import_file(current_path, spec, open_docs) {
        if let Some(pkg_info) = read_ohpm_package_summary(current_path, spec) {
            return HoverInfo {
                contents: format!("{pkg_info}\nEntry: {}", resolved.display()),
                range: None,
            };
        }
        return HoverInfo {
            contents: format!("Module \"{spec}\"\nResolved: {}", resolved.display()),
            range: None,
        };
    }

    if let Some(pkg_info) = read_ohpm_package_summary(current_path, spec) {
        return HoverInfo {
            contents: pkg_info,
            range: None,
        };
    }

    HoverInfo {
        contents: format!("Module specifier \"{spec}\""),
        range: None,
    }
}
