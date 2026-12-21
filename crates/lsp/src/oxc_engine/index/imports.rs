//! Match exported bindings without ever inserting a filename obtained
//! from a dependency manifest unless resolving it leads back to that file.
use super::{
    Snapshot,
    layout::Layout,
    owners::{Owner, word_at},
};
use crate::oxc_engine::{
    imports::{ImportCompletionContext, import_completion_context},
    text::extract_completion_prefix,
    vision,
};
use open_deveco_core::{
    CodeAction, CompletionItem, CompletionKind, FileEdit, LanguageId, TextEdit, TextPosition,
    TextRange, WorkspaceEdit,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

struct Offer {
    origin: Owner,
    spec: String,
    name: String,
    default: bool,
    existing: bool,
}

impl Offer {
    fn score(&self) -> (bool, bool, bool, usize, &str) {
        (
            !self.existing,
            !self.spec.starts_with("@kit."),
            self.spec.starts_with('.'),
            self.spec.len(),
            &self.spec,
        )
    }
}

fn item(label: String, kind: CompletionKind, range: TextRange, detail: String) -> CompletionItem {
    CompletionItem {
        insert_text: Some(label.clone()),
        label,
        kind,
        detail: Some(detail),
        documentation: None,
        range: Some(range),
        filter_text: None,
        sort_text: None,
        additional_text_edits: Vec::new(),
        resolve_id: None,
    }
}

impl Snapshot {
    /// Collapse public barrels and declarations of the same symbol. Keep
    /// distinct origins separate so on-the-fly imports never guess.
    fn offers(&self, file: &Path, prefix: &str, exact: bool) -> Vec<Offer> {
        let Some(here) = self.file(file) else {
            return vec![];
        };
        let matches = |name: &str| {
            if exact {
                name == prefix
            } else {
                name.get(..prefix.len())
                    .is_some_and(|s| s.eq_ignore_ascii_case(prefix))
            }
        };
        let mut by_owner = BTreeMap::<(String, Owner), Offer>::new();
        let imports: Vec<_> = here
            .imports
            .iter()
            .filter_map(|i| Some((self.resolve(file, &i.specifier)?, i)))
            .collect();
        for (path, source) in self.files() {
            if file == path {
                continue;
            }
            // Avoid resolving paths and building full dependency graphs until
            // an exported spelling has actually matched this prefix.
            if source.star_reexports.is_empty()
                && !source
                    .exports
                    .iter()
                    .any(|(k, v)| matches(if k == "default" { v } else { k }))
                && !source.reexports.iter().any(|e| matches(&e.exported))
            {
                continue;
            }
            let already = imports
                .iter()
                .find(|(p, _)| p == path)
                .map(|(_, i)| i.specifier.clone());
            let Some(spec) = already.clone().or_else(|| self.specifier(file, path)) else {
                continue;
            };
            for exported in self.exported(path) {
                let default = exported == "default";
                if !default && !matches(&exported) {
                    continue;
                }
                let Some(origin) = self.owner(path, &exported) else {
                    continue;
                };
                let name = if default {
                    origin.name.clone()
                } else {
                    exported
                };
                if !matches(&name)
                    || origin.file == file
                    || here
                        .declarations
                        .iter()
                        .any(|d| d.parent.is_none() && d.name == name)
                    || here.imports.iter().any(|i| i.local == name)
                {
                    continue;
                }
                if here.imports.iter().any(|i| {
                    !i.is_namespace && self.imported(file, i, None).as_ref() == Some(&origin)
                }) {
                    continue;
                }
                let offer = Offer {
                    spec: spec.clone(),
                    origin: origin.clone(),
                    name: name.clone(),
                    default,
                    existing: already.is_some(),
                };
                let key = (name, origin);
                if by_owner
                    .get(&key)
                    .is_none_or(|other| offer.score() < other.score())
                {
                    by_owner.insert(key, offer);
                }
            }
        }
        let mut result: Vec<_> = by_owner.into_values().collect();
        result.sort_by(|a, b| {
            (a.name != prefix, a.score(), &a.name).cmp(&(b.name != prefix, b.score(), &b.name))
        });
        result
    }

    pub(super) fn unambiguous_owner(&self, path: &Path, name: &str) -> Option<Owner> {
        let mut offers = self.offers(path, name, true).into_iter();
        let first = offers.next()?;
        offers.next().is_none().then_some(first.origin)
    }

    pub(crate) fn automatic(&self, path: &Path, text: &str, name: &str) -> Option<TextEdit> {
        if !self.editable(path) {
            return None;
        }
        let mut candidates = self.offers(path, name, true).into_iter();
        let only = candidates.next()?;
        if candidates.next().is_some() {
            return None;
        }
        Layout::new(path, text).plan(name, &only.spec, only.default)
    }

    pub(crate) fn actions(&self, path: &Path, text: &str, range: TextRange) -> Vec<CodeAction> {
        if !self.editable(path) {
            return vec![];
        }
        let Some((word, start)) = word_at(text, range.start) else {
            return vec![];
        };
        let Some(lang) = LanguageId::builtin(path) else {
            return vec![];
        };
        let end = crate::text::position_at(text, start + word.len());
        if vision::unresolved(path, lang, text, end).as_deref() != Some(word) {
            return vec![];
        }
        let layout = Layout::new(path, text);
        self.offers(path, word, true)
            .into_iter()
            .filter_map(|offer| {
                let edit = layout.plan(word, &offer.spec, offer.default)?;
                let binding = if offer.default {
                    word.to_owned()
                } else {
                    format!("{{ {word} }}")
                };
                Some(CodeAction {
                    title: format!("Import '{binding}' from '{}'", offer.spec),
                    kind: Some("quickfix".into()),
                    is_preferred: false,
                    edit: Some(WorkspaceEdit {
                        snapshot: None,
                        file_edits: vec![FileEdit {
                            file: path.into(),
                            edits: vec![edit],
                        }],
                    }),
                })
            })
            .collect()
    }

    pub(crate) fn augment(
        &self,
        path: &Path,
        text: &str,
        pos: TextPosition,
        items: &mut Vec<CompletionItem>,
    ) {
        if let Some(ctx) = import_completion_context(text, pos) {
            self.modules(path, ctx, items);
            return;
        }
        let (prefix, trigger) = extract_completion_prefix(text, pos);
        if trigger.is_some() || prefix.is_empty() || !self.editable(path) {
            return;
        }
        let Some(lang) = LanguageId::builtin(path) else {
            return;
        };
        if vision::unresolved(path, lang, text, pos).as_deref() != Some(prefix.as_str()) {
            return;
        }
        let Some(column) = pos.column.checked_sub(prefix.encode_utf16().count() as u32) else {
            return;
        };
        let range = TextRange {
            start: TextPosition {
                line: pos.line,
                column,
            },
            end: pos,
        };
        let layout = Layout::new(path, text);
        let mut found = Vec::new();
        for offer in self.offers(path, &prefix, false).into_iter().take(80) {
            let Some(edit) = layout.plan(&offer.name, &offer.spec, offer.default) else {
                continue;
            };
            let decl = self.declaration(&offer.origin);
            let mut candidate = item(
                offer.name,
                decl.map_or(CompletionKind::Variable, |d| d.kind),
                range,
                format!("Import from '{}'", offer.spec),
            );
            candidate.documentation = decl.map(|d| d.signature.clone());
            candidate.additional_text_edits.push(edit);
            found.push(candidate);
        }
        items.retain(|i| !found.iter().any(|x| x.label == i.label));
        items.append(&mut found);
    }

    fn modules(&self, path: &Path, ctx: ImportCompletionContext, items: &mut Vec<CompletionItem>) {
        let mut seen: BTreeSet<_> = items.iter().map(|i| i.label.clone()).collect();
        match ctx {
            ImportCompletionContext::NamedSymbol {
                prefix,
                range,
                specifier,
            } => {
                let Some(target) = self.resolve(path, &specifier) else {
                    return;
                };
                let prefix = prefix.to_lowercase();
                for name in self.exported(&target) {
                    if name == "default"
                        || !name.to_lowercase().starts_with(&prefix)
                        || !seen.insert(name.clone())
                    {
                        continue;
                    }
                    let kind = self
                        .owner(&target, &name)
                        .and_then(|owner| self.declaration(&owner))
                        .map_or(CompletionKind::Variable, |d| d.kind);
                    items.push(item(
                        name,
                        kind,
                        range,
                        format!("Import from '{specifier}'"),
                    ));
                }
            }
            ImportCompletionContext::Specifier { prefix, range } => {
                if prefix.starts_with('.') || prefix.is_empty() {
                    return;
                }
                let prefix = prefix.to_ascii_lowercase();
                for (target, _) in self.files() {
                    if let Some(spec) = self.specifier(path, target)
                        && spec.to_ascii_lowercase().starts_with(&prefix)
                        && seen.insert(spec.clone())
                    {
                        items.push(item(
                            spec,
                            CompletionKind::Interface,
                            range,
                            target.display().to_string(),
                        ));
                    }
                }
            }
        }
    }
}
