use std::path::{Path, PathBuf};

use open_deveco_core::{
    DocLink, DocumentationInfo, HoverInfo, ParameterInfo, ResourceEntry, TextPosition, TextRange,
};

use super::constants::{
    ARKTS_DECORATORS, ARKTS_KEYWORDS, ARKUI_CHAIN_METHODS, ARKUI_COMPONENTS, find_harmony_kit,
};
use super::imports::{
    extract_import_specifier_at, find_imported_specifier_for_symbol, load_doc_text,
    read_ohpm_package_summary, resolve_import_file,
};
use super::index::Snapshot;
use super::resources::hover_resource;
use super::symbols::collect_workspace_symbols;
use super::text::extract_word_at;
use crate::source::docs::{doc_comment_before, doc_links, parse_doc_comment};

pub fn hover_arkts(
    current_path: &Path,
    content: &str,
    pos: TextPosition,
    open_docs: &[(PathBuf, String)],
    resources: &[ResourceEntry],
) -> Option<HoverInfo> {
    let snapshot = Snapshot::buffers(open_docs, Some((current_path, content)));
    hover_indexed(current_path, content, pos, open_docs, resources, &snapshot)
}

pub(crate) fn hover_indexed(
    current_path: &Path,
    content: &str,
    pos: TextPosition,
    open_docs: &[(PathBuf, String)],
    resources: &[ResourceEntry],
    index: &Snapshot,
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

    if let Some(doc) = resolve_declaration_doc(current_path, content, pos, open_docs, index) {
        let mut contents = doc.contents.clone();
        let metadata = &doc.metadata;
        for (tag, value) in [
            ("since", &metadata.since),
            ("syscap", &metadata.syscap),
            ("permission", &metadata.permission),
            ("deprecated", &metadata.deprecated),
        ] {
            if !value.is_empty() {
                if !contents.is_empty() {
                    contents.push_str("\n\n");
                }
                contents.push_str(&format!("@{tag} {value}"));
            }
        }
        for (tag, enabled) in [
            ("atomicservice", metadata.atomicservice),
            ("form", metadata.form),
            ("crossplatform", metadata.crossplatform),
        ] {
            if enabled {
                if !contents.is_empty() {
                    contents.push_str("\n\n");
                }
                contents.push_str(&format!("@{tag}"));
            }
        }
        return Some(HoverInfo {
            contents,
            range: doc.range,
        });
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
                let target_docs = [(target_file.clone(), target_text.clone())];
                for sym in collect_workspace_symbols(&target_docs) {
                    if sym.name == word {
                        let snapshot =
                            Snapshot::buffers(&target_docs, Some((&target_file, &target_text)));
                        if let Some(owner) = snapshot.declaration_at(&target_file, sym.range.start)
                            && let Some(decl) = snapshot.declaration(&owner)
                            && let Some(doc) = declaration_info(
                                current_path,
                                content,
                                pos,
                                &target_file,
                                &target_text,
                                decl,
                            )
                        {
                            return Some(HoverInfo {
                                contents: doc.contents,
                                range: Some(sym.range),
                            });
                        }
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

/// Structured documentation for Quick Documentation, sharing declaration
/// resolution and ArkTSDoc parsing with mouse hover.
pub(crate) fn documentation_indexed(
    current_path: &Path,
    content: &str,
    pos: TextPosition,
    open_docs: &[(PathBuf, String)],
    resources: &[ResourceEntry],
    index: &Snapshot,
) -> Option<DocumentationInfo> {
    if hover_resource(content, pos, resources).is_some()
        || extract_import_specifier_at(content, pos).is_some()
    {
        return hover_indexed(current_path, content, pos, open_docs, resources, index)
            .map(DocumentationInfo::from_hover);
    }
    if let Some(doc) = resolve_declaration_doc(current_path, content, pos, open_docs, index) {
        return Some(doc);
    }
    hover_indexed(current_path, content, pos, open_docs, resources, index)
        .map(DocumentationInfo::from_hover)
}

fn resolve_declaration_doc(
    current_path: &Path,
    content: &str,
    pos: TextPosition,
    open_docs: &[(PathBuf, String)],
    index: &Snapshot,
) -> Option<DocumentationInfo> {
    let owner = index
        .at(current_path, content, pos)
        .filter(|owner| index.declaration(owner).is_some())
        .or_else(|| index.declaration_at(current_path, pos))?;
    let decl = index.declaration(&owner)?;
    let text = source_text(&owner.file, current_path, content, open_docs)?;
    declaration_info(current_path, content, pos, &owner.file, &text, decl)
}

fn declaration_info(
    current_path: &Path,
    content: &str,
    pos: TextPosition,
    file: &Path,
    text: &str,
    decl: &super::index::symbols::Definition,
) -> Option<DocumentationInfo> {
    let signature = decl
        .signature
        .trim()
        .trim_end_matches('{')
        .trim_end()
        .to_owned();
    let mut summary = String::new();
    let mut metadata = open_deveco_core::DocMetadata::default();
    let mut parameters = Vec::new();
    let mut example = String::new();
    let mut links: Vec<DocLink> = Vec::new();
    let docs = TextRange::byte_ranges(text, [decl.full])
        .ok()
        .and_then(|bytes| doc_comment_before(text, bytes[0].start))
        .map(parse_doc_comment)
        .unwrap_or_default();
    if !docs.summary.is_empty()
        || !docs.metadata.is_empty()
        || !docs.parameters.is_empty()
        || !docs.example.is_empty()
    {
        summary = docs.summary_markdown();
        metadata = docs.metadata.clone();
        parameters = docs
            .parameters
            .iter()
            .map(|(name, detail)| ParameterInfo {
                label: name.clone(),
                documentation: (!detail.is_empty()).then(|| docs.parameter_markdown(detail)),
            })
            .collect();
        example = docs.example.trim_end().to_owned();
        links = docs.links(&decl.name);
    }
    if links.is_empty() {
        let extra: Vec<String> = parameters
            .iter()
            .filter_map(|p| p.documentation.clone())
            .collect();
        let mut texts = vec![signature.as_str()];
        texts.extend(extra.iter().map(String::as_str));
        links = doc_links(&texts, &decl.name);
    }
    let range = if current_path == file {
        super::index::owners::word_at(content, pos)
            .map(|(word, start)| crate::text::range_of(content, &(start..start + word.len())))
    } else {
        None
    };
    let language = if file.to_string_lossy().ends_with(".d.ts") {
        "typescript"
    } else {
        "arkts"
    };
    let mut contents = signature.clone();
    if current_path != file {
        if !contents.is_empty() {
            contents.push('\n');
        }
        contents.push_str(&file.display().to_string());
    }
    if !summary.is_empty() {
        if !contents.is_empty() {
            contents.push_str("\n\n");
        }
        contents.push_str(&summary);
    }
    if !parameters.is_empty() {
        contents.push('\n');
        for parameter in &parameters {
            let detail = parameter.documentation.as_deref().unwrap_or_default();
            if detail.is_empty() {
                contents.push_str(&format!("- `{}`\n", parameter.label));
            } else {
                contents.push_str(&format!("- `{}` — {detail}\n", parameter.label));
            }
        }
    }
    if !example.is_empty() {
        contents.push_str(&format!("\n\n```{language}\n{example}\n```"));
    }
    Some(DocumentationInfo {
        contents,
        title: decl.name.clone(),
        signature,
        summary,
        metadata,
        parameters,
        example,
        range,
        location: Some(open_deveco_core::LocationLink {
            file: file.to_path_buf(),
            range: decl.range,
        }),
        links,
    })
}

fn source_text(
    path: &Path,
    current_path: &Path,
    content: &str,
    open_docs: &[(PathBuf, String)],
) -> Option<String> {
    if path == current_path {
        return Some(content.to_owned());
    }
    if let Some((_, text)) = open_docs.iter().find(|(file, _)| file.as_path() == path) {
        return Some(text.clone());
    }
    super::index::read(path)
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
