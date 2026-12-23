//! Binding identity is the defining file and local name, independent of
//! the spelling chosen by each barrel, importer or namespace.
use super::{ImportEntry, Snapshot, symbols::Definition};
use open_deveco_core::{TextPosition, TextRange};
use std::{
    collections::{BTreeSet, HashSet},
    path::{Path, PathBuf},
};

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Owner {
    pub file: PathBuf,
    pub name: String,
    pub parent: Option<String>,
}

impl Owner {
    pub(crate) fn local(file: &Path, name: &str) -> Self {
        Self {
            file: file.into(),
            name: name.into(),
            parent: None,
        }
    }
}

pub(crate) fn contains(range: TextRange, point: TextPosition) -> bool {
    let key = |p: TextPosition| (p.line, p.column);
    key(range.start) <= key(point) && key(point) <= key(range.end)
}

pub(crate) fn word_at(text: &str, pos: TextPosition) -> Option<(&str, usize)> {
    let at = crate::text::offset_at(text, pos);
    let other = |c: char| !c.is_alphanumeric() && !matches!(c, '_' | '$');
    let left = at - text[..at].rsplit(other).next()?.len();
    let right = at + text[at..].split(other).next()?.len();
    (left < right).then_some((&text[left..right], left))
}

pub(crate) fn receiver(text: &str, start: usize) -> Option<(&str, usize)> {
    let left = text[..start]
        .trim_end()
        .strip_suffix('.')?
        .trim_end_matches('?')
        .trim_end();
    let name = left
        .rsplit(|c: char| !c.is_alphanumeric() && !matches!(c, '_' | '$'))
        .next()?;
    (!name.is_empty()).then_some((name, left.len() - name.len()))
}

impl Snapshot {
    pub(crate) fn declaration(&self, id: &Owner) -> Option<&Definition> {
        self.file(&id.file)?
            .declarations
            .iter()
            .find(|d| d.name == id.name && d.parent == id.parent)
    }

    /// Resolve a declaration whose identifier range contains `pos` in `file`.
    pub(crate) fn declaration_at(&self, file: &Path, pos: TextPosition) -> Option<Owner> {
        let summary = self.file(file)?;
        let declaration = summary
            .declarations
            .iter()
            .filter(|d| contains(d.range, pos))
            .min_by_key(|d| {
                (d.range.end.line - d.range.start.line) * 1024
                    + d.range.end.column.saturating_sub(d.range.start.column)
            })?;
        Some(Owner {
            file: file.into(),
            name: declaration.name.clone(),
            parent: declaration.parent.clone(),
        })
    }

    /// All declarations sharing a name under the same parent (overload sets).
    pub(crate) fn overloads<'a>(
        &'a self,
        file: &'a Path,
        name: &str,
        parent: Option<&str>,
    ) -> Vec<&'a Definition> {
        self.file(file)
            .into_iter()
            .flat_map(|summary| summary.declarations.iter())
            .filter(|d| d.name == name && d.parent.as_deref() == parent)
            .collect()
    }

    pub(crate) fn owner(&self, file: &Path, exported: &str) -> Option<Owner> {
        self.follow(file, exported, &mut HashSet::new())
    }

    fn follow(
        &self,
        file: &Path,
        exported: &str,
        seen: &mut HashSet<(PathBuf, String)>,
    ) -> Option<Owner> {
        if seen.len() >= 256 || !seen.insert((file.into(), exported.into())) {
            return None;
        }
        let summary = self.file(file)?;
        if let Some(local) = summary.exports.get(exported) {
            if let Some(import) = summary
                .imports
                .iter()
                .find(|i| i.local == *local && !i.is_namespace)
            {
                let source = self.resolve(file, &import.specifier)?;
                return self.follow(&source, &import.imported, seen);
            }
            return Some(Owner::local(file, local));
        }
        for item in &summary.reexports {
            if item.exported == exported {
                let source = self.resolve(file, &item.specifier)?;
                return self.follow(&source, &item.local, seen);
            }
        }
        if exported != "default" {
            for spec in &summary.star_reexports {
                if let Some(source) = self.resolve(file, spec)
                    && let Some(owner) = self.follow(&source, exported, seen)
                {
                    return Some(owner);
                }
            }
        }
        None
    }

    pub(super) fn exported(&self, file: &Path) -> BTreeSet<String> {
        let mut out = BTreeSet::new();
        let mut next = vec![file.to_path_buf()];
        let mut seen = HashSet::new();
        while let Some(path) = next.pop() {
            if seen.len() >= 256 || !seen.insert(path.clone()) {
                continue;
            }
            let Some(summary) = self.file(&path) else {
                continue;
            };
            out.extend(
                summary
                    .exports
                    .keys()
                    .chain(summary.reexports.iter().map(|item| &item.exported))
                    .filter(|name| path == file || *name != "default")
                    .cloned(),
            );
            next.extend(
                summary
                    .star_reexports
                    .iter()
                    .filter_map(|spec| self.resolve(&path, spec)),
            );
        }
        out
    }

    pub(crate) fn imported(
        &self,
        file: &Path,
        import: &ImportEntry,
        member: Option<&str>,
    ) -> Option<Owner> {
        let module = self.resolve(file, &import.specifier)?;
        if import.is_namespace {
            return self.owner(&module, member?);
        }
        let mut owner = self.owner(&module, &import.imported)?;
        if let Some(member) = member {
            owner.parent = Some(std::mem::replace(&mut owner.name, member.into()));
            self.declaration(&owner)?;
        }
        Some(owner)
    }

    pub(crate) fn external_at(&self, file: &Path, text: &str, pos: TextPosition) -> Option<Owner> {
        let summary = self.file(file)?;
        let (word, start) = word_at(text, pos)?;
        for item in &summary.reexports {
            if contains(item.original, pos) || contains(item.alias, pos) {
                return self.owner(&self.resolve(file, &item.specifier)?, &item.local);
            }
        }
        if let Some((receiver, at)) = receiver(text, start) {
            let import = summary.imports.iter().find(|i| i.local == receiver)?;
            if !super::super::references::import_binding(file, text, receiver, at) {
                return None;
            }
            return self.imported(file, import, Some(word));
        }
        let import = summary
            .imports
            .iter()
            .find(|i| i.local == word || contains(i.original, pos))?;
        if !contains(import.original, pos)
            && !contains(import.alias, pos)
            && !super::super::references::import_binding(file, text, word, start)
        {
            return None;
        }
        self.imported(file, import, None)
    }
}

impl Snapshot {
    pub(crate) fn at(&self, file: &Path, text: &str, pos: TextPosition) -> Option<Owner> {
        if let Some(owner) = self.external_at(file, text, pos) {
            return Some(owner);
        }
        let (word, at) = word_at(text, pos)?;
        if receiver(text, at).is_some() {
            return None;
        }
        let local = Owner::local(file, word);
        if self.declaration(&local).is_some() {
            return Some(local);
        }
        let lang = open_deveco_core::LanguageId::builtin(file)?;
        let end = crate::text::position_at(text, at + word.len());
        if super::super::vision::unresolved(file, lang, text, end).as_deref() == Some(word) {
            return self.unambiguous_owner(file, word);
        }
        None
    }
}
