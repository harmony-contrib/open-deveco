//! Cross-locale checks share a module index between editor and project lint.
//! A file can move a row without changing its value. Keep findings by key,
//! and resolve ranges against the latest set of source spans at presentation.
mod document;
mod language;
mod rules;
#[cfg(test)]
mod tests;

use document::Document;
pub(crate) use document::resource;
pub(crate) use language::rtl_directory;
use language::{Language, locale};
use rules::{Comparison, Finding};

use crate::{
    LspManager,
    oxc_engine::policy::{Policy, Rule},
};
use open_deveco_core::{
    CodeAction, CoreError, CoreResult, Diagnostic, FileEdit, TextEdit, TextRange, WorkspaceEdit,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};
use walkdir::WalkDir;

#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd)]
struct Key {
    kind: String,
    name: String,
}

#[derive(Default)]
pub(crate) struct Cache {
    catalogs: Mutex<BTreeMap<PathBuf, Arc<Mutex<Catalog>>>>,
    rtl: std::sync::atomic::AtomicBool,
}

impl Cache {
    pub fn reset(&self) {
        self.catalogs
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clear();
        self.update(&[]);
    }

    pub fn update(&self, entries: &[open_deveco_core::ResourceEntry]) {
        let qualifiers = entries
            .iter()
            .map(|e| e.qualifier.as_str())
            .collect::<BTreeSet<_>>();
        self.rtl.store(
            qualifiers.into_iter().any(language::rtl),
            std::sync::atomic::Ordering::Relaxed,
        );
    }
}

pub(crate) enum Request {
    Diagnostics,
    QuickFix(TextRange),
    Batch,
}

#[derive(Default)]
struct Catalog {
    files: BTreeMap<PathBuf, Document>,
    qualifiers: BTreeSet<String>,
    stamps: BTreeMap<PathBuf, (std::time::SystemTime, u64)>,
    findings: BTreeMap<Key, Vec<Finding>>,
    policy: Option<Arc<Policy>>,
    #[cfg(test)]
    evaluated: usize,
}

impl Catalog {
    fn refresh(
        &mut self,
        sources: BTreeMap<PathBuf, Option<String>>,
        qualifiers: BTreeSet<String>,
        policy: &Arc<Policy>,
    ) {
        let mut rebuild = self.policy.as_ref().is_none_or(|p| !Arc::ptr_eq(p, policy))
            || self.files.keys().ne(sources.keys())
            || self.qualifiers != qualifiers;
        self.qualifiers = qualifiers;
        self.policy = Some(policy.clone());
        self.files.retain(|p, _| sources.contains_key(p));
        let mut changed = BTreeSet::new();
        for (path, text) in sources {
            let Some(text) = text else { continue };
            let previous = self.files.get(&path);
            if previous.is_some_and(|d| d.text == text) {
                continue;
            }
            let doc = Document::read(text);
            if let Some(old) = previous {
                rebuild |= old.data.is_object() != doc.data.is_object()
                    || old.data.as_object().map(|o| o.keys().collect::<Vec<_>>())
                        != doc.data.as_object().map(|o| o.keys().collect::<Vec<_>>());
                if !rebuild {
                    for key in old.rows.keys().chain(doc.rows.keys()) {
                        if old.row(key) != doc.row(key) {
                            changed.insert(key.clone());
                        }
                    }
                }
            }
            self.files.insert(path, doc);
        }
        if rebuild {
            self.findings.clear();
            changed.extend(self.files.values().flat_map(|d| d.rows.keys().cloned()));
        }
        if changed.is_empty() {
            return;
        }

        let mut groups: BTreeMap<&str, Vec<_>> = BTreeMap::new();
        for qualifier in &self.qualifiers {
            groups.entry(qualifier).or_default();
        }
        for (file, doc) in &self.files {
            if let Some((_, qualifier)) = resource(file) {
                groups.entry(qualifier).or_default().push((file, doc));
            }
        }
        let Some(base_files) = groups.remove("base") else {
            return;
        };
        // A partially typed source must never turn all translations into redundant ones.
        if base_files.is_empty() || base_files.iter().any(|(_, d)| !d.data.is_object()) {
            return;
        }
        let languages = groups
            .into_iter()
            .filter(|(_, files)| files.iter().all(|(_, d)| d.data.is_object()))
            .filter_map(|(q, files)| Some((q, Language::new(locale(q)?), files)))
            .collect::<Vec<_>>();
        for key in changed {
            #[cfg(test)]
            {
                self.evaluated += 1;
            }
            let mut findings = Vec::new();
            let base = base_files
                .iter()
                .find_map(|(file, doc)| Some((*file, doc.row(&key)?)));
            for (qualifier, language, files) in &languages {
                // A resource kind can span multiple files, but adding a string
                // to color.json or a plural to string.json would break its schema.
                let selected = files
                    .iter()
                    .filter(|(path, doc)| {
                        doc.has_kind(&key.kind)
                            || (doc.data.as_object().is_some_and(|o| o.is_empty())
                                && path
                                    .file_stem()
                                    .is_some_and(|stem| stem == key.kind.as_str()))
                    })
                    .min_by_key(|(path, doc)| {
                        (
                            doc.row(&key).is_none(),
                            base.is_none_or(|(source, _)| path.file_name() != source.file_name()),
                        )
                    });
                let (file, target) = if let Some((file, doc)) = selected {
                    (*file, doc.row(&key))
                } else if let Some((source, _)) = base {
                    let Some((root, _)) = resource(source) else {
                        continue;
                    };
                    let dest = root
                        .join(qualifier)
                        .join("element")
                        .join(format!("{}.json", key.kind));
                    if !policy.accepts(&dest) || self.files.contains_key(&dest) {
                        continue;
                    }
                    (source, None)
                } else {
                    continue;
                };
                if !policy.accepts(file) {
                    continue;
                }
                Comparison {
                    file,
                    qualifier,
                    key: &key,
                    language,
                    policy,
                }
                .inspect(base.map(|(_, row)| row), target, &mut findings);
            }
            if findings.is_empty() {
                self.findings.remove(&key);
            } else {
                self.findings.insert(key, findings);
            }
        }
    }

    fn report(&self, path: Option<&Path>, policy: &Policy) -> Report {
        let mut report = Report::default();
        for (key, findings) in &self.findings {
            for finding in findings {
                if path.is_some_and(|p| p != finding.file) {
                    continue;
                }
                let Some(setting) = policy.rule(finding.rule) else {
                    continue;
                };
                let doc = &self.files[&finding.file];
                let range = doc.location(key, finding.anchor);
                let title = match finding.rule {
                    Rule::Missing => "Translation not provided",
                    Rule::Redundant => "Redundant translation",
                    Rule::FormatArgs => "Inconsistent formatting arguments",
                    Rule::Quantity => "Quantity translation",
                    Rule::ArrayLength => "Inconsistent number of array elements",
                    Rule::Hybrid => "Hybrid string",
                    _ => continue,
                };
                report.diagnostics.push(Diagnostic {
                    file: finding.file.clone(),
                    line: range.start.line + 1,
                    column: range.start.column + 1,
                    code: Some(setting.code.to_string()),
                    severity: setting.level,
                    range: Some(range),
                    message: format!("{title} · {}", finding.detail),
                });
            }
        }
        report
            .diagnostics
            .sort_by(|a, b| (&a.file, a.line, a.column).cmp(&(&b.file, b.line, b.column)));
        report
    }

    fn edits(&self, path: &Path, range: Option<TextRange>) -> CoreResult<Report> {
        let mut report = Report::default();
        let Some(doc) = self.files.get(path) else {
            return Ok(report);
        };
        let mut updated = doc.data.clone();
        for (key, findings) in &self.findings {
            for finding in findings.iter().filter(|f| f.file == path) {
                let Some(change) = &finding.change else {
                    continue;
                };
                if let Some(selection) = range {
                    let here = doc.location(key, finding.anchor);
                    let point = |p: open_deveco_core::TextPosition| (p.line, p.column);
                    if point(selection.start) > point(here.end)
                        || point(selection.end) < point(here.start)
                    {
                        continue;
                    }
                    if let rules::Change::Create(file, data) = change {
                        let Some((_, qualifier)) = resource(file) else {
                            continue;
                        };
                        let text = serde_json::to_string_pretty(data)
                            .map_err(|e| CoreError::InvalidInput(e.to_string()))?;
                        report.actions.push(CodeAction {
                            title: format!("Create translation · {qualifier} · {}", key.name),
                            kind: Some("quickfix.i18n.create".into()),
                            is_preferred: true,
                            edit: Some(WorkspaceEdit {
                                file_edits: vec![FileEdit {
                                    file: file.clone(),
                                    edits: vec![TextEdit {
                                        range: TextRange::default(),
                                        new_text: text + "\n",
                                    }],
                                }],
                                ..Default::default()
                            }),
                        });
                        continue;
                    }
                    let verb = match finding.rule {
                        Rule::Missing => "Insert placeholder translation",
                        Rule::Redundant => "Remove redundant translation",
                        Rule::Quantity => "Add missing plural categories",
                        _ => continue,
                    };
                    let mut data = doc.data.clone();
                    change.apply(&mut data, key);
                    let file = FileEdit {
                        file: path.into(),
                        edits: vec![doc.edit(&data)?],
                    };
                    report.actions.push(CodeAction {
                        title: format!("{verb} · {}", key.name),
                        kind: Some("quickfix.i18n".into()),
                        is_preferred: true,
                        edit: Some(WorkspaceEdit {
                            file_edits: vec![file],
                            ..Default::default()
                        }),
                    });
                } else {
                    change.apply(&mut updated, key);
                }
            }
        }
        if updated != doc.data {
            report.fixes.push(doc.edit(&updated)?);
        }
        Ok(report)
    }
}

#[derive(Default)]
pub(crate) struct Report {
    pub diagnostics: Vec<Diagnostic>,
    pub fixes: Vec<TextEdit>,
    pub actions: Vec<CodeAction>,
}

impl LspManager {
    pub(crate) fn resource_report(
        &self,
        root: &Path,
        policy: &Arc<Policy>,
        current: Option<(&Path, &str)>,
        request: Request,
    ) -> CoreResult<Report> {
        // Script snapshots omit JSON documents. Read only open element buffers
        // belonging to this source set so a dirty base file wins over disk.
        let open = self
            .docs
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .filter(|(path, _)| path.starts_with(root) && resource(path).is_some())
            .map(|(path, doc)| (path.clone(), doc.content.clone()))
            .collect::<BTreeMap<_, _>>();
        let catalog = self
            .i18n
            .catalogs
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .entry(root.into())
            .or_default()
            .clone();
        let mut catalog = catalog.lock().unwrap_or_else(|e| e.into_inner());
        let mut sources = BTreeMap::new();
        let mut qualifiers = BTreeSet::new();
        let mut stamps = BTreeMap::new();
        for entry in WalkDir::new(root)
            .min_depth(1)
            .max_depth(3)
            .follow_root_links(false)
            .into_iter()
            .filter_entry(|e| {
                if e.depth() == 1 {
                    return e
                        .file_name()
                        .to_str()
                        .is_some_and(|s| s == "base" || locale(s).is_some());
                }
                e.depth() != 2 || e.file_name() == "element"
            })
        {
            let entry = entry.map_err(|err| CoreError::ProcessFailed(err.to_string()))?;
            let path = entry.path();
            if entry.depth() == 1
                && entry.file_type().is_dir()
                && let Some(q) = entry.file_name().to_str()
            {
                qualifiers.insert(q.to_owned());
            }
            if !entry.file_type().is_file() || resource(path).is_none() {
                continue;
            }
            // Ignore patterns limit reporting, not the reference data: excluding
            // one base file must not label its translations as redundant.
            let content = if let Some((_, text)) = current.filter(|(p, _)| *p == path) {
                Some(text.to_owned())
            } else if let Some(text) = open.get(path) {
                Some(text.clone())
            } else {
                let stamp = entry
                    .metadata()
                    .ok()
                    .and_then(|m| Some((m.modified().ok()?, m.len())));
                if let Some(stamp) = stamp {
                    stamps.insert(path.to_owned(), stamp);
                }
                if matches!(request, Request::Diagnostics)
                    && stamp.is_some()
                    && catalog.stamps.get(path) == stamp.as_ref()
                {
                    None
                } else {
                    Some(fs::read_to_string(path).map_err(|e| {
                        CoreError::ProcessFailed(format!("{}: {e}", path.display()))
                    })?)
                }
            };
            sources.insert(path.to_owned(), content);
        }
        catalog.refresh(sources, qualifiers, policy);
        catalog.stamps = stamps;
        match (current, request) {
            (Some((path, _)), Request::QuickFix(range)) => catalog.edits(path, Some(range)),
            (Some((path, _)), Request::Batch) => catalog.edits(path, None),
            _ => Ok(catalog.report(current.map(|(path, _)| path), policy)),
        }
    }

    pub(crate) fn resource_document(
        &self,
        path: &Path,
        text: &str,
        request: Request,
    ) -> CoreResult<Report> {
        let Some((root, _)) = resource(path) else {
            return Ok(Report::default());
        };
        if !root.is_dir() {
            return Ok(Report::default());
        }
        self.resource_report(root, &self.policy_for(path)?, Some((path, text)), request)
    }

    pub(crate) fn rtl_project(&self, path: &Path) -> bool {
        if path.extension().is_none_or(|s| s != "ets") {
            return false;
        }
        if self.i18n.rtl.load(std::sync::atomic::Ordering::Relaxed) {
            return true;
        }
        // Standalone LSP hosts may omit the index. Limit discovery to the source set.
        path.ancestors()
            .skip(1)
            .map(|p| p.join("resources"))
            .find(|p| p.is_dir())
            .and_then(|dir| fs::read_dir(dir).ok())
            .is_some_and(|mut dirs| dirs.any(|e| e.is_ok_and(|d| rtl_directory(&d.path()))))
    }
}
